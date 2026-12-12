// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::RwLock;

/// Capacidad máxima de entradas por tabla de seudonimización para acotar la RAM en sesiones largas.
pub const MAX_PSEUDONYM_ENTRIES: usize = 65_536;

struct BoundedIdMap {
    map: HashMap<IpAddr, u32>,
    order: VecDeque<IpAddr>,
    next_id: u32,
}

impl BoundedIdMap {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            next_id: 1,
        }
    }

    fn get_or_insert(&mut self, ip: IpAddr) -> u32 {
        if let Some(&id) = self.map.get(&ip) {
            return id;
        }
        if self.map.len() >= MAX_PSEUDONYM_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            }
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.map.insert(ip, id);
        self.order.push_back(ip);
        id
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
        self.next_id = 1;
    }
}

/// Seudonimizador determinista de sesión para direcciones en registros de auditoría e informes.
/// Transforma `198.51.100.23:39735` en `peer-01:39735` o `server-01:39735` sin filtrar la IP real.
pub struct SessionPseudonymizer {
    peer_map: RwLock<BoundedIdMap>,
    server_map: RwLock<BoundedIdMap>,
}

impl Default for SessionPseudonymizer {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionPseudonymizer {
    pub fn new() -> Self {
        Self {
            peer_map: RwLock::new(BoundedIdMap::new()),
            server_map: RwLock::new(BoundedIdMap::new()),
        }
    }

    #[inline]
    fn resolve_id(lock: &RwLock<BoundedIdMap>, ip: IpAddr) -> u32 {
        {
            let guard = lock.read().unwrap_or_else(|p| p.into_inner());
            if let Some(&id) = guard.map.get(&ip) {
                return id;
            }
        }
        let mut guard = lock.write().unwrap_or_else(|p| p.into_inner());
        guard.get_or_insert(ip)
    }

    /// Devuelve un identificador determinista para una dirección de par, preservando el puerto.
    /// Ejemplo: `peer-01:39735`.
    pub fn pseudonymize_peer(&self, addr: SocketAddr) -> String {
        let id = Self::resolve_id(&self.peer_map, addr.ip());
        format!("peer-{id:02}:{}", addr.port())
    }

    /// Devuelve un identificador determinista para una IP pura (sin puerto),
    /// compartiendo la tabla de pares para que `peer-NN` se mantenga coherente con
    /// [`SessionPseudonymizer::pseudonymize_peer`].
    /// Ejemplo: `peer-01`.
    pub fn pseudonymize_ip(&self, ip: IpAddr) -> String {
        let id = Self::resolve_id(&self.peer_map, ip);
        format!("peer-{id:02}")
    }

    /// Devuelve un identificador determinista para una dirección de servidor, preservando el puerto.
    /// Ejemplo: `server-01:49661`.
    pub fn pseudonymize_server(&self, addr: SocketAddr) -> String {
        let id = Self::resolve_id(&self.server_map, addr.ip());
        format!("server-{id:02}:{}", addr.port())
    }

    pub fn clear(&self) {
        self.peer_map
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.server_map
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }
}
