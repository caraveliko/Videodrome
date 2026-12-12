// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};

use crate::interval::{coalesce_compact_ranges, CompactRange, FilterRange};
use crate::parser::{parse_ipfilter, ParseError, ParseReport, MAX_FILE_SIZE};

/// Ventana deslizante (en segundos) para la detección de inundación (flood) de conexiones por IP.
pub const FLOOD_WINDOW_SECS: u64 = 10;
/// Ventana deslizante (en segundos) para la acumulación de anomalías protocolarias por IP.
pub const STRIKE_WINDOW_SECS: u64 = 300;
/// Número máximo de nuevas conexiones entrantes toleradas por IP en `FLOOD_WINDOW_SECS`.
pub const MAX_CONNS_PER_FLOOD_WINDOW: u32 = 24;
/// Número máximo de errores protocolarios / paquetes corruptos antes del baneo automático.
pub const MAX_PROTOCOL_STRIKES: u32 = 6;
/// Duración (en segundos) de un baneo automático dinámico (30 minutos).
pub const AUTO_BAN_DURATION_SECS: u64 = 1800;
/// Capacidad máxima de la tabla de seguimiento anti-flood en memoria (evita el agotamiento de RAM).
pub const MAX_TRACKED_DYNAMIC_IPS: usize = 8192;

#[derive(Debug, Clone)]
struct DynamicIpState {
    window_start: Instant,
    strike_window_start: Instant,
    conn_attempts: u32,
    protocol_strikes: u32,
    banned_until: Option<Instant>,
    ban_reason: String,
}

impl DynamicIpState {
    fn new(now: Instant) -> Self {
        Self {
            window_start: now,
            strike_window_start: now,
            conn_attempts: 0,
            protocol_strikes: 0,
            banned_until: None,
            ban_reason: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct FilterIndex {
    /// Intervalos estrictamente disjuntos de 8 bytes para búsqueda binaria exacta en vía caliente.
    disjoint: Vec<CompactRange>,
    /// Intervalos completos ordenados por `(start, end)` para consultar nivel y descripción.
    ranges: Vec<FilterRange>,
    /// Máximo prefijo de `end` hasta cada índice de `ranges` (permite búsquedas exactas con solapamientos).
    max_ends: Vec<u32>,
}

impl FilterIndex {
    fn from_ranges(ranges: Vec<FilterRange>) -> Self {
        let compact: Vec<CompactRange> = ranges
            .iter()
            .map(|r| CompactRange::new(r.start, r.end))
            .collect();
        let (disjoint, _) = coalesce_compact_ranges(compact);

        let mut max_ends = Vec::with_capacity(ranges.len());
        let mut current_max = 0u32;
        for r in &ranges {
            if r.end > current_max {
                current_max = r.end;
            }
            max_ends.push(current_max);
        }

        Self {
            disjoint,
            ranges,
            max_ends,
        }
    }

    #[inline]
    fn contains_u32(&self, ip_u32: u32) -> bool {
        self.disjoint
            .binary_search_by(|r| {
                if ip_u32 < r.start {
                    std::cmp::Ordering::Greater
                } else if ip_u32 > r.end {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    }

    fn find_u32(&self, ip_u32: u32) -> Option<&FilterRange> {
        if !self.contains_u32(ip_u32) {
            return None;
        }
        let idx = self.ranges.partition_point(|r| r.start <= ip_u32);
        let mut best: Option<&FilterRange> = None;
        for j in (0..idx).rev() {
            if self.max_ends[j] < ip_u32 {
                break;
            }
            let r = &self.ranges[j];
            if r.end >= ip_u32 {
                match best {
                    None => best = Some(r),
                    Some(prev) if r.level > prev.level => best = Some(r),
                    _ => {}
                }
            }
        }
        best
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterStats {
    pub enabled: bool,
    pub range_count: usize,
    pub hits_count: u64,
    pub last_import_report: Option<ParseReport>,
}

/// Filtro IP en memoria seguro para subprocesos basado en intervalos compactos disjuntos,
/// más una tabla acotada de baneo automático dinámico para protección anti-DDoS / flood / paquetes malformados.
/// La búsqueda es \(O(\log N)\) usando búsqueda binaria.
pub struct IpFilter {
    enabled: AtomicBool,
    index: RwLock<FilterIndex>,
    dynamic_bans: RwLock<HashMap<IpAddr, DynamicIpState>>,
    active_bans: AtomicUsize,
    hits: AtomicU64,
    last_report: RwLock<Option<ParseReport>>,
}

impl Default for IpFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl IpFilter {
    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            index: RwLock::new(FilterIndex::default()),
            dynamic_bans: RwLock::new(HashMap::new()),
            active_bans: AtomicUsize::new(0),
            hits: AtomicU64::new(0),
            last_report: RwLock::new(None),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn len(&self) -> usize {
        self.index
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .ranges
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        {
            let mut w = self.index.write().unwrap_or_else(|e| e.into_inner());
            *w = FilterIndex::default();
        }
        {
            let mut bans = self.dynamic_bans.write().unwrap_or_else(|e| e.into_inner());
            bans.clear();
            self.active_bans.store(0, Ordering::Release);
        }
        *self.last_report.write().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Comprueba si una dirección IP está exenta de baneo automático dinámico (loopback o LAN privada RFC1918).
    fn is_exempt_from_dynamic_ban(ip: IpAddr) -> bool {
        let canonical = match ip {
            IpAddr::V4(v4) => IpAddr::V4(v4),
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => IpAddr::V4(v4),
                None => IpAddr::V6(v6),
            },
        };
        match canonical {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => v6.is_loopback(),
        }
    }

    #[inline]
    fn to_ipv4_mapped(ip: IpAddr) -> Option<Ipv4Addr> {
        match ip {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(v6) => v6.to_ipv4_mapped(),
        }
    }

    /// Purga entradas dinámicas caducadas y recalcula el contador exacto de baneos activos.
    fn purge_expired_dynamic_bans(
        map: &mut HashMap<IpAddr, DynamicIpState>,
        now: Instant,
        active_bans: &AtomicUsize,
    ) {
        let flood_ttl = Duration::from_secs(FLOOD_WINDOW_SECS * 2);
        let strike_ttl = Duration::from_secs(STRIKE_WINDOW_SECS);
        map.retain(|_, st| {
            st.banned_until.is_some_and(|until| until > now)
                || now.duration_since(st.window_start) < flood_ttl
                || (st.protocol_strikes > 0
                    && now.duration_since(st.strike_window_start) < strike_ttl)
        });
        let active = map
            .values()
            .filter(|st| st.banned_until.is_some_and(|until| until > now))
            .count();
        active_bans.store(active, Ordering::Release);
    }

    /// Registra un intento de conexión entrante y activa un baneo
    /// automático si la IP supera `MAX_CONNS_PER_FLOOD_WINDOW` en `FLOOD_WINDOW_SECS`.
    /// Devuelve `true` si la IP acaba de ser baneada o ya está baneada.
    pub fn record_connection_attempt(&self, ip: IpAddr) -> bool {
        if !self.is_enabled() || Self::is_exempt_from_dynamic_ban(ip) {
            return false;
        }
        let now = Instant::now();
        let mut map = self.dynamic_bans.write().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_TRACKED_DYNAMIC_IPS && !map.contains_key(&ip) {
            Self::purge_expired_dynamic_bans(&mut map, now, &self.active_bans);
            if map.len() >= MAX_TRACKED_DYNAMIC_IPS {
                return false;
            }
        }

        let entry = map.entry(ip).or_insert_with(|| DynamicIpState::new(now));

        if let Some(until) = entry.banned_until {
            if now < until {
                self.hits.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            entry.banned_until = None;
            entry.conn_attempts = 0;
            entry.protocol_strikes = 0;
            entry.window_start = now;
            entry.strike_window_start = now;
            self.active_bans.fetch_sub(1, Ordering::Release);
        }

        if now.duration_since(entry.window_start) > Duration::from_secs(FLOOD_WINDOW_SECS) {
            entry.window_start = now;
            entry.conn_attempts = 1;
        } else {
            entry.conn_attempts += 1;
            if entry.conn_attempts > MAX_CONNS_PER_FLOOD_WINDOW {
                entry.banned_until = Some(now + Duration::from_secs(AUTO_BAN_DURATION_SECS));
                entry.ban_reason = format!(
                    "Auto-Ban DDoS/Flood ({} conns/{}s)",
                    entry.conn_attempts, FLOOD_WINDOW_SECS
                );
                self.active_bans.fetch_add(1, Ordering::Release);
                self.hits.fetch_add(1, Ordering::Relaxed);
                return true;
            }
        }
        false
    }

    /// Registra una anomalía protocolaria (paquete malformado, fallo repetido de ofuscación, inundación UDP).
    /// Devuelve `true` si la IP alcanza `MAX_PROTOCOL_STRIKES` dentro de `STRIKE_WINDOW_SECS` y es baneada automáticamente.
    pub fn record_protocol_strike(&self, ip: IpAddr, reason: &str) -> bool {
        if !self.is_enabled() || Self::is_exempt_from_dynamic_ban(ip) {
            return false;
        }
        let now = Instant::now();
        let mut map = self.dynamic_bans.write().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_TRACKED_DYNAMIC_IPS && !map.contains_key(&ip) {
            Self::purge_expired_dynamic_bans(&mut map, now, &self.active_bans);
            if map.len() >= MAX_TRACKED_DYNAMIC_IPS {
                return false;
            }
        }

        let entry = map.entry(ip).or_insert_with(|| DynamicIpState::new(now));

        if let Some(until) = entry.banned_until {
            if now < until {
                return true;
            }
            entry.banned_until = None;
            entry.protocol_strikes = 0;
            entry.strike_window_start = now;
            self.active_bans.fetch_sub(1, Ordering::Release);
        }

        if now.duration_since(entry.strike_window_start) > Duration::from_secs(STRIKE_WINDOW_SECS) {
            entry.strike_window_start = now;
            entry.protocol_strikes = 1;
        } else {
            entry.protocol_strikes += 1;
            if entry.protocol_strikes >= MAX_PROTOCOL_STRIKES {
                entry.banned_until = Some(now + Duration::from_secs(AUTO_BAN_DURATION_SECS));
                entry.ban_reason = format!("Auto-Ban Protocol Strike ({reason})");
                self.active_bans.fetch_add(1, Ordering::Release);
                self.hits.fetch_add(1, Ordering::Relaxed);
                return true;
            }
        }
        false
    }

    /// Carga y analiza rangos de filtro desde una ruta de archivo local.
    pub fn load_from_file<P: AsRef<Path>>(&self, path: P) -> Result<ParseReport, ParseError> {
        let path_ref = path.as_ref();
        let metadata = std::fs::metadata(path_ref)?;
        if metadata.len() > MAX_FILE_SIZE {
            return Err(ParseError::FileTooLarge(metadata.len()));
        }

        let file = File::open(path_ref)?;
        let reader = BufReader::new(file);
        let (ranges, report) = parse_ipfilter(reader)?;
        self.apply_loaded_ranges(ranges, report)
    }

    /// Carga y analiza rangos de filtro desde una cadena en memoria o fragmento de bytes.
    pub fn load_from_str(&self, content: &str) -> Result<ParseReport, ParseError> {
        if content.len() as u64 > MAX_FILE_SIZE {
            return Err(ParseError::FileTooLarge(content.len() as u64));
        }
        let reader = BufReader::new(Cursor::new(content.as_bytes()));
        let (ranges, report) = parse_ipfilter(reader)?;
        self.apply_loaded_ranges(ranges, report)
    }

    fn apply_loaded_ranges(
        &self,
        ranges: Vec<FilterRange>,
        report: ParseReport,
    ) -> Result<ParseReport, ParseError> {
        let built = FilterIndex::from_ranges(ranges);
        {
            let mut w = self.index.write().unwrap_or_else(|e| e.into_inner());
            *w = built;
        }
        {
            let mut lr = self.last_report.write().unwrap_or_else(|e| e.into_inner());
            *lr = Some(report.clone());
        }
        Ok(report)
    }

    /// Comprueba rápidamente si una IP está bloqueada sin clonar metadatos ni `Arc<str>`.
    pub fn is_blocked(&self, ip: IpAddr) -> bool {
        if !self.is_enabled() {
            return false;
        }

        if self.active_bans.load(Ordering::Acquire) > 0 {
            if let Some(st) = self
                .dynamic_bans
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&ip)
            {
                if let Some(until) = st.banned_until {
                    if Instant::now() < until {
                        self.hits.fetch_add(1, Ordering::Relaxed);
                        return true;
                    }
                }
            }
        }

        let Some(v4) = Self::to_ipv4_mapped(ip) else {
            return false;
        };
        let guard = self.index.read().unwrap_or_else(|e| e.into_inner());
        if guard.contains_u32(u32::from(v4)) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// Comprueba si una dirección IP está bloqueada (por baneo automático dinámico o `ipfilter.dat` estático).
    /// Admite IPv4 nativa así como IPv6 asignada a IPv4 (`::ffff:a.b.c.d`).
    pub fn check_ip(&self, ip: IpAddr) -> Option<FilterRange> {
        if !self.is_enabled() {
            return None;
        }

        // 1. Comprobación rápida de la tabla dinámica de baneo automático solo si hay baneos activos.
        if self.active_bans.load(Ordering::Acquire) > 0 {
            if let Some(st) = self
                .dynamic_bans
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&ip)
            {
                if let Some(until) = st.banned_until {
                    if Instant::now() < until {
                        self.hits.fetch_add(1, Ordering::Relaxed);
                        let v4 = Self::to_ipv4_mapped(ip).unwrap_or(Ipv4Addr::UNSPECIFIED);
                        return Some(FilterRange::new(v4, v4, 0, st.ban_reason.as_str()));
                    }
                }
            }
        }

        let v4 = Self::to_ipv4_mapped(ip)?;
        let ip_u32 = u32::from(v4);

        let guard = self.index.read().unwrap_or_else(|e| e.into_inner());
        let found = guard.find_u32(ip_u32)?;
        self.hits.fetch_add(1, Ordering::Relaxed);
        Some(found.clone())
    }

    /// Exporta los rangos IPv4 estáticos y los baneos dinámicos vigentes ordenados y
    /// deduplicados, para sincronizar listas de bloqueo con motores externos (p. ej. `librqbit`).
    pub fn export_ipv4_ranges(&self) -> Vec<(Ipv4Addr, Ipv4Addr)> {
        if !self.is_enabled() {
            return Vec::new();
        }
        let mut out = Vec::new();
        {
            let guard = self.index.read().unwrap_or_else(|e| e.into_inner());
            out.reserve(guard.disjoint.len());
            for r in &guard.disjoint {
                out.push((r.start_ip(), r.end_ip()));
            }
        }
        if self.active_bans.load(Ordering::Acquire) > 0 {
            let now = Instant::now();
            let bans = self.dynamic_bans.read().unwrap_or_else(|e| e.into_inner());
            for (ip, st) in bans.iter() {
                if let Some(until) = st.banned_until {
                    if now < until {
                        if let Some(v4) = Self::to_ipv4_mapped(*ip) {
                            out.push((v4, v4));
                        }
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn stats(&self) -> FilterStats {
        FilterStats {
            enabled: self.is_enabled(),
            range_count: self.len(),
            hits_count: self.hits.load(Ordering::Relaxed),
            last_import_report: self
                .last_report
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dynamic_auto_ban_on_connection_flood() {
        let filter = IpFilter::new();
        let attacker_ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 42));

        for _ in 0..MAX_CONNS_PER_FLOOD_WINDOW {
            assert!(!filter.record_connection_attempt(attacker_ip));
        }
        // La superación del límite activa el baneo automático
        assert!(filter.record_connection_attempt(attacker_ip));
        let rule = filter
            .check_ip(attacker_ip)
            .expect("attacker IP should be dynamically banned");
        assert!(rule.description.contains("Auto-Ban DDoS/Flood"));
    }

    #[test]
    fn test_dynamic_auto_ban_exempts_loopback_and_lan() {
        let filter = IpFilter::new();
        let lan_ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50));
        for _ in 0..(MAX_CONNS_PER_FLOOD_WINDOW * 2) {
            assert!(!filter.record_connection_attempt(lan_ip));
        }
        assert!(filter.check_ip(lan_ip).is_none());
    }

    #[test]
    fn test_export_ipv4_ranges_includes_static_and_dynamic_and_respects_enabled() {
        let filter = IpFilter::new();
        filter
            .load_from_str("203.0.113.10 - 203.0.113.20 , 000 , RangoPrueba\n")
            .unwrap();
        let flood_ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 99));
        for _ in 0..=MAX_CONNS_PER_FLOOD_WINDOW {
            let _ = filter.record_connection_attempt(flood_ip);
        }

        let exported = filter.export_ipv4_ranges();
        assert_eq!(exported.len(), 2);
        assert!(exported.contains(&(
            Ipv4Addr::new(198, 51, 100, 99),
            Ipv4Addr::new(198, 51, 100, 99),
        )));
        assert!(exported.contains(&(
            Ipv4Addr::new(203, 0, 113, 10),
            Ipv4Addr::new(203, 0, 113, 20),
        )));

        filter.set_enabled(false);
        assert!(filter.export_ipv4_ranges().is_empty());
    }
}
