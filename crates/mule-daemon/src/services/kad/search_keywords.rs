// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

use futures_util::stream::StreamExt as _;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

use mule_core::kad::{extract_kad_keywords, hash_kad_keyword, KBucketTable, KadContact, KadId};
use mule_filter::IpFilter;
use mule_network_policy::{
    classify_ip, CancellationToken, IpCategory, NetworkPolicyManager, NetworkProfile,
};

use crate::services::kad_udp::KadUdpService;

/// Carga máxima devuelta en `KADEMLIA2_PUBLISH_RES` considerada como publicación aceptada (0-100 %).
pub const KAD_PUBLISH_MAX_ACCEPTED_LOAD: u8 = 100;
/// Entradas máximas de palabras clave empaquetadas por datagrama `PUBLISH_KEY_REQ`.
pub const MAX_KEYWORD_ENTRIES_PER_PACKET: usize = 50;
/// Máximo de archivos agrupados por palabra clave en una ronda de publicación por lotes (eMule).
pub const MAX_FILES_PER_KEYWORD_BATCH: usize = 150;
/// Concurrencia máxima de nodos indexadores al publicar un lote de palabra clave.
pub const KAD_KEYWORD_PUBLISH_CONCURRENCY: usize = 3;
/// Pausa de cadencia entre palabras clave durante la republicación en lote (eMule: 2 s).
pub const KAD_KEYWORD_PUBLISH_PACING_MS: u64 = 2000;
/// Número máximo de palabras clave alternativas consultadas en cascada durante una búsqueda Kad.
pub const MAX_KAD_FALLBACK_KEYWORDS: usize = 2;
/// Longitud mínima preferida para considerar una palabra clave como específica en Kad.
const MIN_SPECIFIC_KEYWORD_LEN: usize = 4;
/// Vigencia de la caché en memoria de resultados brutos Kad por hash de palabra clave.
const KAD_KEYWORD_RAW_CACHE_TTL: Duration = Duration::from_secs(45);
/// Máximo de entradas retenidas en la caché en memoria de búsquedas Kad.
const MAX_KAD_KEYWORD_CACHE_ENTRIES: usize = 64;

type RawKeywordCache =
    std::collections::HashMap<[u8; 16], (std::time::Instant, Vec<serde_json::Value>)>;

/// Caché global de resultados brutos (sin filtrar por tamaño) indexada por `KadId` de palabra clave.
static KAD_KEYWORD_RAW_CACHE: std::sync::LazyLock<std::sync::Mutex<RawKeywordCache>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Recupera de caché los resultados brutos vigentes de una palabra clave Kad, si existen.
fn get_cached_raw_entries(keyword_kad_id: &KadId) -> Option<Vec<serde_json::Value>> {
    let now = std::time::Instant::now();
    let mut cache = KAD_KEYWORD_RAW_CACHE.lock().ok()?;
    cache.retain(|_, (ts, _)| now.duration_since(*ts) < KAD_KEYWORD_RAW_CACHE_TTL);
    cache.get(&keyword_kad_id.0).map(|(_, v)| v.clone())
}

/// Guarda en caché los resultados brutos de una palabra clave Kad acotando el tamaño máximo.
fn put_cached_raw_entries(keyword_kad_id: &KadId, entries: Vec<serde_json::Value>) {
    if entries.is_empty() {
        return;
    }
    if let Ok(mut cache) = KAD_KEYWORD_RAW_CACHE.lock() {
        let now = std::time::Instant::now();
        cache.retain(|_, (ts, _)| now.duration_since(*ts) < KAD_KEYWORD_RAW_CACHE_TTL);
        if cache.len() >= MAX_KAD_KEYWORD_CACHE_ENTRIES {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, (ts, _))| *ts)
                .map(|(k, _)| *k)
            {
                cache.remove(&oldest_key);
            }
        }
        cache.insert(keyword_kad_id.0, (now, entries));
    }
}

/// Incorpora entradas brutas de Kad aplicando los filtros locales de tamaño y deduplicación por hash.
fn append_filtered_entries(
    raw_entries: &[serde_json::Value],
    min_size: Option<u64>,
    max_size: Option<u64>,
    seen_hashes: &mut std::collections::HashSet<String>,
    discovered_entries: &mut Vec<serde_json::Value>,
) {
    for entry in raw_entries {
        let file_size = entry["fileSize"].as_u64().unwrap_or(0);
        if let Some(min) = min_size {
            if file_size < min {
                continue;
            }
        }
        if let Some(max) = max_size {
            if file_size > max {
                continue;
            }
        }
        if let Some(file_hash_hex) = entry["fileHash"].as_str() {
            if seen_hashes.insert(file_hash_hex.to_string()) {
                discovered_entries.push(entry.clone());
            }
        }
    }
}

/// Elemento de archivo a indexar por palabras clave en Kad DHT.
#[derive(Debug, Clone)]
pub struct KeywordPublishItem {
    pub file_hash_hex: String,
    pub file_name: String,
    pub file_size: u64,
    pub aich_root: Option<[u8; 20]>,
}

/// Lista de etiquetas almacenada estándar publicada con cada entrada de palabra clave —
/// `PreparePacketForTags` de eMule añade `TAG_SOURCES` (y metadatos opcionales)
/// a la lista de etiquetas de publicación; `TAG_FILENAME`/`TAG_FILESIZE` son emitidos
/// por el codificador a partir de los campos de la entrada (`WriteTagListInc`), no almacenados
/// en `m_listTag`.
fn standard_keyword_tags(
    _file_name: &str,
    _file_size: u64,
    source_count: u32,
) -> Vec<mule_protocol::ed2k::tags::Ed2kTag> {
    use mule_protocol::ed2k::tags::{Ed2kTag, TagName, TagValue};
    vec![Ed2kTag {
        name: TagName::Id(0x15), // TAG_SOURCES
        value: TagValue::UInt32(source_count),
    }]
}

pub const STOP_WORDS: &[&str] = &[
    "the", "el", "la", "los", "las", "un", "una", "unos", "unas", "de", "del", "y", "and", "en",
    "in", "on", "of", "to", "for", "with", "con", "por", "para", "le", "les", "des", "du", "et",
    "who", "whom", "whose", "which", "what", "where", "when", "why", "how", "que", "qui", "donde",
    "quien", "quienes", "como", "cuando", "dans", "sur", "sous", "avec",
];

// Palabras genéricas o títulos honoríficos multilingües que no deben ser preferidos
// frente a un nombre propio más específico pero ligeramente más corto (ej.: "Monsieur Ibrahim" -> "ibrahim",
// o "The Secret of Roan Inish" -> "inish"/"roan").
pub const LOW_SPECIFICITY_WORDS: &[&str] = &[
    "monsieur",
    "madame",
    "mademoiselle",
    "senor",
    "senora",
    "senorita",
    "mister",
    "doctor",
    "docteur",
    "professor",
    "profesor",
    "captain",
    "capitan",
    "chronicles",
    "cronicas",
    "adventures",
    "aventuras",
    "histoire",
    "historia",
    "stories",
    "historias",
    "legend",
    "leyenda",
    "episode",
    "episodio",
    "temporada",
    "season",
    "chapter",
    "capitulo",
    "pelicula",
    "movie",
    "film",
    "part",
    "parte",
    "secret",
    "secrets",
    "secreto",
    "secretos",
    "dark",
    "night",
    "blood",
    "world",
    "dead",
    "love",
    "game",
    "city",
    "house",
    "time",
    "death",
    "fire",
    "water",
    "true",
    "lost",
    "black",
    "white",
    "american",
    "america",
    "americana",
    "americanos",
    "americanas",
    "south",
    "north",
    "east",
    "west",
    "espanola",
    "española",
    "french",
    "francesa",
    "british",
    "new",
    "nueva",
    "nuevo",
    "last",
    "ultimo",
    "ultima",
    "life",
    "vida",
    "man",
    "woman",
    "girl",
    "boy",
    "day",
    "days",
    "big",
    "little",
    "good",
    "bad",
    "real",
    "great",
    "first",
    "second",
    "final",
    "return",
    "returns",
    "series",
    "serie",
    "castellano",
    "spanish",
    "espanol",
    "español",
    "english",
    "dual",
    "vose",
    "1080p",
    "720p",
    "2160p",
    "bluray",
    "webrip",
    "dvdrip",
    "hdtv",
    "x264",
    "x265",
    "hevc",
];

/// Devuelve las palabras clave más discriminantes de `term` ordenadas por especificidad y longitud.
pub fn select_ranked_kad_keywords(term: &str, max_keywords: usize) -> Vec<(String, KadId)> {
    let keywords = extract_kad_keywords(term);
    let candidates: Vec<(String, KadId)> = keywords
        .iter()
        .filter(|(w, _)| {
            !STOP_WORDS.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit())
        })
        .cloned()
        .collect();

    let mut ranked: Vec<(String, KadId)> = Vec::new();
    let mut push_tier = |mut tier: Vec<&(String, KadId)>| {
        tier.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        for item in tier {
            if !ranked.iter().any(|(w, _)| w == &item.0) {
                ranked.push(item.clone());
            }
        }
    };

    // 1. Específicas de longitud suficiente, de mayor a menor longitud
    push_tier(
        candidates
            .iter()
            .filter(|(w, _)| {
                !LOW_SPECIFICITY_WORDS.contains(&w.as_str()) && w.len() >= MIN_SPECIFIC_KEYWORD_LEN
            })
            .collect(),
    );

    // 2. Específicas cortas (< 4 caracteres)
    push_tier(
        candidates
            .iter()
            .filter(|(w, _)| !LOW_SPECIFICITY_WORDS.contains(&w.as_str()))
            .collect(),
    );

    // 3. Resto de candidatas no vacías (incluidas las de baja especificidad como respaldo)
    push_tier(candidates.iter().collect());

    // 4. Último recurso: primera palabra extraída o el término completo
    if ranked.is_empty() {
        if let Some(first) = keywords.first() {
            ranked.push(first.clone());
        } else {
            ranked.push(hash_kad_keyword(term));
        }
    }

    if max_keywords > 0 {
        ranked.truncate(max_keywords);
    }
    ranked
}

/// Selecciona la palabra clave más discriminante para una búsqueda en Kad DHT.
pub fn select_best_kad_keyword(term: &str) -> (String, KadId) {
    select_ranked_kad_keywords(term, 1)
        .into_iter()
        .next()
        .unwrap_or_else(|| hash_kad_keyword(term))
}

/// Comprueba si algún nombre de archivo devuelto coincide con al menos `min_hits` palabras clave.
fn entry_matches_min_keywords(
    file_name: &str,
    ranked: &[(String, KadId)],
    min_hits: usize,
) -> bool {
    let normalized = file_name.to_lowercase();
    let hits = ranked
        .iter()
        .filter(|(w, _)| normalized.contains(w.as_str()))
        .count();
    hits >= min_hits
}

/// Consulta una única palabra clave en Kad DHT mediante convergencia iterativa y `SEARCH_KEY_REQ`.
#[allow(clippy::too_many_arguments)]
async fn query_single_kad_keyword(
    term: &str,
    norm_word: &str,
    keyword_kad_id: KadId,
    min_size: Option<u64>,
    max_size: Option<u64>,
    routing_table: &Mutex<KBucketTable>,
    policy_mgr: &NetworkPolicyManager,
    ip_filter: &Arc<IpFilter>,
    udp: &Arc<KadUdpService>,
    seen_hashes: &mut std::collections::HashSet<String>,
    discovered_entries: &mut Vec<serde_json::Value>,
) -> Result<(), String> {
    if let Some(cached) = get_cached_raw_entries(&keyword_kad_id) {
        tracing::info!(
            "Kad search_keywords: reutilizando {} entradas en caché para '{}' (kw='{}', hash={})",
            cached.len(),
            term,
            norm_word,
            keyword_kad_id.to_hex()
        );
        append_filtered_entries(&cached, min_size, max_size, seen_hashes, discovered_entries);
        return Ok(());
    }

    {
        let table = routing_table.lock().await;
        if table.find_closest(&keyword_kad_id, 1).is_empty() {
            tracing::warn!(
                "Kad search_keywords for '{}' (norm='{}'): routing table is empty (0 contacts)",
                term,
                norm_word
            );
            return Ok(());
        }
    }

    tracing::info!(
        "Kad search_keywords: starting search for '{}' (kw='{}', hash={}): performing iterative find_node convergence...",
        term,
        norm_word,
        keyword_kad_id.to_hex()
    );

    const MAX_CONVERGENCE_ROUNDS: usize = 6;
    let candidates = super::lookup::converge_closest_contacts(
        &keyword_kad_id,
        routing_table,
        policy_mgr,
        ip_filter,
        udp,
        MAX_CONVERGENCE_ROUNDS,
    )
    .await;

    let search_targets: Vec<KadContact> = candidates.into_iter().take(16).collect();
    let within_tol = search_targets
        .iter()
        .filter(|c| c.kad_id.is_within_search_tolerance(&keyword_kad_id))
        .count();

    tracing::info!(
        "Kad search_keywords: querying {} converged contacts for keyword '{}' ({} within SEARCHTOLERANCE)...",
        search_targets.len(),
        norm_word,
        within_tol
    );

    let profile = policy_mgr.profile();
    let mut futs = Vec::with_capacity(search_targets.len());
    for contact in search_targets {
        let addr = SocketAddr::new(IpAddr::V4(contact.ip), contact.udp_port);
        let cat = classify_ip(IpAddr::V4(contact.ip));
        let policy_allowed = match profile {
            NetworkProfile::LocalLab => cat == IpCategory::Loopback,
            NetworkProfile::PublicEd2kPreview | NetworkProfile::PublicEd2kKadPreview => {
                cat == IpCategory::PublicRoutable
            }
        };

        if !policy_allowed || ip_filter.check_ip(IpAddr::V4(contact.ip)).is_some() {
            continue;
        }

        let udp_c = Arc::clone(udp);
        let target_kw = keyword_kad_id.0;
        futs.push(async move {
            let res = udp_c.send_search_keyword(addr, &target_kw, 0).await;
            (addr, res)
        });
    }

    let results = futures_util::future::join_all(futs).await;
    let mut raw_entries: Vec<serde_json::Value> = Vec::new();
    let mut raw_seen = std::collections::HashSet::new();
    for (addr, res) in results {
        match res {
            Ok(wires) => {
                tracing::info!(
                    "Kad received {} keyword search entries from node {}",
                    wires.len(),
                    addr
                );
                for w in wires {
                    if !mule_network_policy::content_policy::is_allowed_video_filename(&w.file_name)
                    {
                        continue;
                    }
                    let file_hash_hex = KadId(w.file_hash).to_hash_hex();
                    if raw_seen.insert(file_hash_hex.clone()) {
                        // `ProcessResultKeyword` de eMule (Search.cpp:1165):
                        // el histograma de popularidad AICH y el u32 de información
                        // de publicación acompañan a cada resultado de palabra clave
                        // en nodos Kad >= v9.
                        raw_entries.push(serde_json::json!({
                            "fileHash": file_hash_hex,
                            "fileName": w.file_name,
                            "fileSize": w.file_size,
                            "sourceCount": w.source_count,
                            "aichVotes": w
                                .aich_votes
                                .iter()
                                .map(|v| serde_json::json!({
                                    "popularity": v.popularity,
                                    "aichRoot": hex::encode(v.root),
                                }))
                                .collect::<Vec<_>>(),
                            "publishInfo": w.publish_info,
                        }));
                    }
                }
            }
            Err(e) => {
                tracing::debug!(
                    "Kad search_keyword to {} timed out or node does not index keyword: {}",
                    addr,
                    e
                );
            }
        }
    }
    append_filtered_entries(
        &raw_entries,
        min_size,
        max_size,
        seen_hashes,
        discovered_entries,
    );
    put_cached_raw_entries(&keyword_kad_id, raw_entries);
    Ok(())
}

pub async fn search_keywords_iterative(
    term: &str,
    min_size: Option<u64>,
    max_size: Option<u64>,
    routing_table: &Mutex<KBucketTable>,
    policy_mgr: &NetworkPolicyManager,
    ip_filter: &Arc<IpFilter>,
    udp: &Arc<KadUdpService>,
) -> Result<Vec<serde_json::Value>, String> {
    let ranked = select_ranked_kad_keywords(term, MAX_KAD_FALLBACK_KEYWORDS);
    let mut discovered_entries: Vec<serde_json::Value> = Vec::new();
    let mut seen_hashes = std::collections::HashSet::new();

    if let Some((first_word, first_id)) = ranked.first() {
        query_single_kad_keyword(
            term,
            first_word,
            *first_id,
            min_size,
            max_size,
            routing_table,
            policy_mgr,
            ip_filter,
            udp,
            &mut seen_hashes,
            &mut discovered_entries,
        )
        .await?;
    }

    // Si hay varias palabras clave y la primera no devolvió ningún candidato que contenga
    // al menos dos palabras de la búsqueda, consultar la segunda palabra más discriminante.
    if ranked.len() >= 2 {
        let has_multi_word_match = discovered_entries.iter().any(|e| {
            e["fileName"]
                .as_str()
                .map(|name| entry_matches_min_keywords(name, &ranked, 2))
                .unwrap_or(false)
        });
        if !has_multi_word_match {
            let (second_word, second_id) = &ranked[1];
            tracing::info!(
                "Kad search_keywords: la palabra primaria no dio coincidencias multipalabra para '{}'; probando respaldo '{}'",
                term,
                second_word
            );
            query_single_kad_keyword(
                term,
                second_word,
                *second_id,
                min_size,
                max_size,
                routing_table,
                policy_mgr,
                ip_filter,
                udp,
                &mut seen_hashes,
                &mut discovered_entries,
            )
            .await?;
        }
    }

    tracing::info!(
        "Kad search_keywords for '{}' finished: found {} unique file results",
        term,
        discovered_entries.len()
    );

    Ok(discovered_entries)
}

/// Entrada de palabra clave pendiente de envío junto a su raíz AICH opcional.
pub(crate) type KeywordEntryWithAich = (mule_protocol::kad::KadKeywordEntryWire, Option<[u8; 20]>);
/// Lote de entradas agrupadas por identificador Kad de palabra clave.
pub(crate) type GroupedKeywordBatch = (KadId, Vec<KeywordEntryWithAich>);

/// Agrupa una colección de archivos por hash de palabra clave único, limitando cada palabra
/// clave a `MAX_FILES_PER_KEYWORD_BATCH` (150) archivos como hace eMule antes de publicar.
pub(crate) fn group_files_by_keyword(items: &[KeywordPublishItem]) -> Vec<GroupedKeywordBatch> {
    let mut grouped: BTreeMap<KadId, Vec<KeywordEntryWithAich>> = BTreeMap::new();

    for item in items {
        let Some(file_hash_kad_id) = KadId::from_hash_hex(&item.file_hash_hex) else {
            continue;
        };
        let keywords = extract_kad_keywords(&item.file_name);
        let mut seen_kw = std::collections::HashSet::with_capacity(keywords.len());
        for (_word, kw_kad_id) in keywords {
            if !seen_kw.insert(kw_kad_id) {
                continue;
            }
            let list = grouped.entry(kw_kad_id).or_default();
            if list.len() >= MAX_FILES_PER_KEYWORD_BATCH {
                continue;
            }
            let entry = mule_protocol::kad::KadKeywordEntryWire {
                file_hash: file_hash_kad_id.0,
                file_name: item.file_name.clone(),
                file_size: item.file_size,
                source_count: 1,
                // Lista de etiquetas publicada estándar (filename/filesize/sources) —
                // los indexadores remotos evalúan expresiones de búsqueda restrictivas
                // contra estas etiquetas (`WriteTagListWithPublishInfo` de eMule).
                tags: standard_keyword_tags(&item.file_name, item.file_size, 1),
                aich_pub: None,
                aich_votes: Vec::new(),
                publish_info: None,
            };
            list.push((entry, item.aich_root));
        }
    }

    grouped.into_iter().collect()
}

/// Publica entradas de palabras clave agrupadas en lotes de hasta `MAX_KEYWORD_ENTRIES_PER_PACKET`
/// entradas por palabra clave única y paquete, respetando cadencia y cancelación.
pub async fn publish_keywords_batch(
    items: &[KeywordPublishItem],
    routing_table: &Mutex<KBucketTable>,
    policy_mgr: &NetworkPolicyManager,
    ip_filter: &Arc<IpFilter>,
    udp: &Arc<KadUdpService>,
    cancel_token: &CancellationToken,
    pace_between_keywords: bool,
) -> Result<usize, String> {
    let groups = group_files_by_keyword(items);
    if groups.is_empty() {
        return Ok(0);
    }

    let groups_len = groups.len();
    let mut total_published = 0usize;

    for (idx, (kw_kad_id, entries_with_aich)) in groups.into_iter().enumerate() {
        if cancel_token.is_cancelled() {
            break;
        }
        let candidates = super::lookup::converge_closest_contacts(
            &kw_kad_id,
            routing_table,
            policy_mgr,
            ip_filter,
            udp,
            4,
        )
        .await;

        // Solo los nodos dentro de SEARCHTOLERANCE indexarán la palabra clave y responderán;
        // recurrir a los contactos convergidos más cercanos si ninguno cumple el criterio.
        let mut targets: Vec<KadContact> = candidates
            .iter()
            .filter(|c| c.kad_id.is_within_search_tolerance(&kw_kad_id))
            .take(10)
            .cloned()
            .collect();
        if targets.is_empty() {
            targets = candidates.into_iter().take(5).collect();
        }
        if targets.is_empty() {
            continue;
        }

        let kw = kw_kad_id.0;
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for packet_chunk in entries_with_aich.chunks(MAX_KEYWORD_ENTRIES_PER_PACKET) {
            if cancel_token.is_cancelled() {
                break;
            }
            let accepted_c = Arc::clone(&accepted);
            let chunk_vec = packet_chunk.to_vec();
            futures_util::stream::iter(targets.clone())
                .for_each_concurrent(KAD_KEYWORD_PUBLISH_CONCURRENCY, move |contact| {
                    let udp_c = Arc::clone(udp);
                    let accepted_inner = Arc::clone(&accepted_c);
                    let entries_c: Vec<_> = chunk_vec
                        .iter()
                        .map(|(e, aich_root)| {
                            let mut clone = e.clone();
                            // `PreparePacketForTags` de eMule (`Search.cpp:1390`): `TAG_KADAICHHASHPUB`
                            // solo se adjunta cuando el nodo destino anuncia Kad >= v9.
                            if contact.version >= mule_protocol::kad::KADEMLIA_VERSION_AICH {
                                clone.aich_pub = *aich_root;
                            }
                            clone
                        })
                        .collect();
                    async move {
                        let addr = SocketAddr::new(IpAddr::V4(contact.ip), contact.udp_port);
                        if let Ok(load) = udp_c.send_publish_keyword(addr, &kw, &entries_c).await {
                            if load <= KAD_PUBLISH_MAX_ACCEPTED_LOAD {
                                accepted_inner.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                    }
                })
                .await;
        }
        total_published += accepted.load(std::sync::atomic::Ordering::Relaxed);

        if pace_between_keywords && idx + 1 < groups_len {
            tokio::select! {
                _ = cancel_token.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(KAD_KEYWORD_PUBLISH_PACING_MS)) => {}
            }
        }
    }

    Ok(total_published)
}

/// Publica entradas de palabras clave para un archivo en los contactos Kad más cercanos.
///
/// Los nodos eMule descartan silenciosamente un `PUBLISH_KEY_REQ` cuyo hash de palabra clave
/// quede fuera de `SEARCHTOLERANCE` de su KadID, y solo los nodos activos responden —
/// por tanto los destinos de publicación se convergen primero con una búsqueda iterativa
/// `find_node`, restringiéndose luego a los contactos dentro de tolerancia.
pub async fn publish_keyword(
    file_hash_hex: &str,
    file_name: &str,
    file_size: u64,
    aich_root: Option<[u8; 20]>,
    routing_table: &Mutex<KBucketTable>,
    policy_mgr: &NetworkPolicyManager,
    ip_filter: &Arc<IpFilter>,
    udp: &Arc<KadUdpService>,
) -> Result<usize, String> {
    if KadId::from_hash_hex(file_hash_hex).is_none() {
        return Err(format!("Invalid file hash hex: {file_hash_hex}"));
    }
    let item = KeywordPublishItem {
        file_hash_hex: file_hash_hex.to_string(),
        file_name: file_name.to_string(),
        file_size,
        aich_root,
    };
    let cancel_token = CancellationToken::new();
    publish_keywords_batch(
        &[item],
        routing_table,
        policy_mgr,
        ip_filter,
        udp,
        &cancel_token,
        false,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_group_files_by_keyword_batches_shared_terms_and_caps_at_150() {
        let mut items = Vec::with_capacity(160);
        for i in 0..160u16 {
            let mut hash = [0u8; 16];
            hash[0..2].copy_from_slice(&i.to_le_bytes());
            items.push(KeywordPublishItem {
                file_hash_hex: hex::encode(hash),
                file_name: format!("Documental_Naturaleza_Ep_{i:03}.mkv"),
                file_size: 1_000_000 + u64::from(i),
                aich_root: Some([0x11u8; 20]),
            });
        }
        let groups = group_files_by_keyword(&items);
        let (_, kw_doc) = hash_kad_keyword("documental");
        let doc_entries = groups
            .iter()
            .find(|(id, _)| *id == kw_doc)
            .map(|(_, v)| v)
            .expect("la palabra clave común debe estar presente");
        assert_eq!(doc_entries.len(), MAX_FILES_PER_KEYWORD_BATCH);
    }

    #[test]
    fn test_select_best_kad_keyword_avoids_stop_words_and_low_specificity() {
        // "The Secret of Roan Inish 1994" : "the", "of" son palabras vacías, "secret" es poco específico.
        // Debe elegir "inish" (5 letras) o "roan" (4 letras), no "secret" ni "1994".
        let (kw, _) = select_best_kad_keyword("The Secret of Roan Inish 1994");
        assert_eq!(kw, "inish");

        // "Ali G: Who Iz I? 2026" : "who" es palabra vacía, 2026 es numérico.
        // No debe seleccionar "who" ni "2026".
        let (kw_ali, _) = select_best_kad_keyword("Ali G: Who Iz I? 2026");
        assert!(
            kw_ali == "ali" || kw_ali == "iz",
            "Actual kw was: {}",
            kw_ali
        );

        // "Le Voyage dans la Lune 1902" : "le", "dans", "la" son palabras vacías, "1902" numérico.
        // "voyage" tiene 6 letras, "lune" 4 letras.
        let (kw_lune, _) = select_best_kad_keyword("Le Voyage dans la Lune 1902");
        assert_eq!(kw_lune, "voyage");

        // "El secreto de la isla de las focas" : "secreto" es poco específico, "isla" 4 letras, "focas" 5 letras.
        let (kw_focas, _) = select_best_kad_keyword("El secreto de la isla de las focas");
        assert_eq!(kw_focas, "focas");

        // "American Horror Story 2011" : "american" es poco específico, debe priorizar "horror" y después "story".
        let ranked_ahs = select_ranked_kad_keywords("American Horror Story 2011", 3);
        let words: Vec<&str> = ranked_ahs.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(words, vec!["horror", "story", "american"]);
    }
}
