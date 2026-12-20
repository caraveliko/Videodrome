// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Codificador de paquetes de red UDP de Kad.

use bytes::{BufMut, Bytes, BytesMut};

use crate::ed2k::encoder::tags::encode_tag;
use crate::ed2k::limits::Ed2kLimits;

use super::opcodes::*;
use super::types::*;

/// Codificador acotado de paquetes de cable para paquetes UDP de Kad.
pub struct KadEncoder;

/// Asigna un búfer prellenado con la cabecera `[PR_KADEMLIA][opcode]`:
/// trama compartida por todos los codificadores UDP de Kad siguientes.
fn kad_buf(opcode: u8, capacity: usize) -> BytesMut {
    let mut buf = BytesMut::with_capacity(capacity);
    buf.put_u8(PR_KADEMLIA);
    buf.put_u8(opcode);
    buf
}

impl KadEncoder {
    /// Codifica un paquete de petición `KadPing`.
    pub fn encode_ping(kad_id: &KadIdBytes, udp_port: u16) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_PING, 20);
        buf.put_slice(kad_id);
        buf.put_u16_le(udp_port);
        buf.freeze()
    }

    /// Codifica un paquete de respuesta `KadPong`.
    pub fn encode_pong(client_port: u16) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_PONG, 4);
        buf.put_u16_le(client_port);
        buf.freeze()
    }

    /// Codifica un paquete de prueba `KADEMLIA2_FIREWALLUDP` (0x62):
    /// `[u8 error_code][u16 tested_udp_port]` — formato oficial de eMule
    /// (`ProcessFirewallCheckUDPRequest` en BaseClient.cpp).
    pub fn encode_firewall_udp(error_code: u8, udp_port: u16) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_FIREWALLUDP, 5);
        buf.put_u8(error_code);
        buf.put_u16_le(udp_port);
        buf.freeze()
    }

    /// Codifica un paquete `KADEMLIA_FINDBUDDY_REQ` (`0x51`):
    /// `[buddy_id:16][user_id:16][tcp_port:2]` — formato oficial eMule 0.72a.
    pub fn encode_findbuddy_req(
        buddy_id: &KadIdBytes,
        user_id: &KadIdBytes,
        tcp_port: u16,
    ) -> Bytes {
        let mut buf = kad_buf(KADEMLIA_FINDBUDDY_REQ, 36);
        buf.put_slice(buddy_id);
        buf.put_slice(user_id);
        buf.put_u16_le(tcp_port);
        buf.freeze()
    }

    /// Codifica un paquete de aceptación `KADEMLIA_FINDBUDDY_RES` (`0x5A`):
    /// `[buddy_id:16][client_id:16][tcp_port:2][connect_opts:1]` — formato oficial
    /// de eMule (respuesta `Process_KADEMLIA_FINDBUDDY_REQ`).
    pub fn encode_findbuddy_res(
        buddy_id: &KadIdBytes,
        client_id: &KadIdBytes,
        tcp_port: u16,
        connect_options: u8,
    ) -> Bytes {
        let mut buf = kad_buf(KADEMLIA_FINDBUDDY_RES, 37);
        buf.put_slice(buddy_id);
        buf.put_slice(client_id);
        buf.put_u16_le(tcp_port);
        buf.put_u8(connect_options);
        buf.freeze()
    }

    /// Codifica una petición de retransmisión `KADEMLIA_CALLBACK_REQ` (`0x52`):
    /// `[buddy_id:16][file_id:16][tcp_port:2]` — enviada sin cifrar al puerto
    /// Kad UDP del buddy (eMule `TryToConnect` `CCS_KADCALLBACK`).
    pub fn encode_callback_req(
        buddy_id: &KadIdBytes,
        file_id: &KadIdBytes,
        tcp_port: u16,
    ) -> Bytes {
        let mut buf = kad_buf(KADEMLIA_CALLBACK_REQ, 36);
        buf.put_slice(buddy_id);
        buf.put_slice(file_id);
        buf.put_u16_le(tcp_port);
        buf.freeze()
    }

    /// Codifica un paquete de petición Kad2 Hello.
    /// Codificador compartido para `KADEMLIA2_HELLO_REQ`/`RES` (eMule `SendMyDetails`).
    fn encode_hello(
        opcode: u8,
        kad_id: &KadIdBytes,
        udp_port: u16,
        version: u8,
        tcp_port: u16,
        misc_options: Option<u8>,
    ) -> Bytes {
        let tag_count = 1 + u8::from(misc_options.is_some());
        let mut buf = kad_buf(opcode, 22 + tag_count as usize * 6);
        buf.put_slice(kad_id);
        buf.put_u16_le(tcp_port);
        buf.put_u8(version);
        buf.put_u8(tag_count);

        // TAG_SOURCEUPORT (0xFC) -> TAGTYPE_UINT16 (0x08), formato antiguo de etiqueta:
        // [type][u16 name_len=1][name byte][value]
        buf.put_u8(0x08);
        buf.put_u16_le(1);
        buf.put_u8(TAG_SOURCEUPORT);
        buf.put_u16_le(udp_port);

        if let Some(misc) = misc_options {
            // TAG_KADMISCOPTIONS (0xF2) -> TAGTYPE_UINT8 (0x09)
            buf.put_u8(0x09);
            buf.put_u16_le(1);
            buf.put_u8(TAG_KADMISCOPTIONS);
            buf.put_u8(misc);
        }
        buf.freeze()
    }

    /// Codifica un paquete de petición Kad2 Hello.
    ///
    /// Diseño de eMule (`SendMyDetails`): `[kadID 16][tcp_port u16][version u8]
    /// [tag_count u8][tags]` — el puerto UDP viaja dentro de la etiqueta
    /// `TAG_SOURCEUPORT` (0xFC, u16), y `TAG_KADMISCOPTIONS` (0xF2, u8)
    /// lleva los bits de cortafuegos y solicitud de acuse para Kad >= 8.
    pub fn encode_hello_req(
        kad_id: &KadIdBytes,
        udp_port: u16,
        version: u8,
        tcp_port: u16,
        misc_options: Option<u8>,
    ) -> Bytes {
        Self::encode_hello(
            KADEMLIA2_HELLO_REQ,
            kad_id,
            udp_port,
            version,
            tcp_port,
            misc_options,
        )
    }

    /// Codifica un paquete de respuesta Kad2 Hello (mismo diseño que la solicitud).
    pub fn encode_hello_res(
        kad_id: &KadIdBytes,
        udp_port: u16,
        version: u8,
        tcp_port: u16,
        misc_options: Option<u8>,
    ) -> Bytes {
        Self::encode_hello(
            KADEMLIA2_HELLO_RES,
            kad_id,
            udp_port,
            version,
            tcp_port,
            misc_options,
        )
    }

    /// Codifica un `KADEMLIA2_HELLO_RES_ACK` (0x22): `[kadID 16][tag_count u8]`.
    ///
    /// Enviado tras un HELLO_RES que lo solicitó mediante `TAG_KADMISCOPTIONS` bit 2,
    /// lo que demuestra que nuestra IP no está falseada (eMule `Process_KADEMLIA2_HELLO_RES`).
    pub fn encode_hello_res_ack(kad_id: &KadIdBytes) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_HELLO_RES_ACK, 19);
        buf.put_slice(kad_id);
        buf.put_u8(0); // sin etiquetas
        buf.freeze()
    }

    /// Codifica un `KADEMLIA_FIREWALLED_REQ` (0x50): `[tcp_port u16]` — la
    /// forma heredada que se envía a contactos anteriores a `KADEMLIA_VERSION7_49a`
    /// (eMule `CKademliaUDPListener::FirewalledCheck`, `byKadVersion <=
    /// KADEMLIA_VERSION6_49aBETA`).
    pub fn encode_firewalled_req(tcp_port: u16) -> Bytes {
        let mut buf = kad_buf(KADEMLIA_FIREWALLED_REQ, 4);
        buf.put_u16_le(tcp_port);
        buf.freeze()
    }

    /// Codifica un `KADEMLIA_FIREWALLED2_REQ` (0x53):
    /// `[tcp_port u16][user_hash 16][connect_options u8]` — 19 bytes.
    pub fn encode_firewalled2_req(
        tcp_port: u16,
        user_hash: &[u8; 16],
        connect_options: u8,
    ) -> Bytes {
        let mut buf = kad_buf(KADEMLIA_FIREWALLED2_REQ, 21);
        buf.put_u16_le(tcp_port);
        buf.put_slice(user_hash);
        buf.put_u8(connect_options);
        buf.freeze()
    }

    /// Codifica un `KADEMLIA_FIREWALLED_RES` (0x58): `[ip u32]` que replica la
    /// dirección IPv4 pública del solicitante.
    pub fn encode_firewalled_res(ip: u32) -> Bytes {
        let mut buf = kad_buf(KADEMLIA_FIREWALLED_RES, 6);
        buf.put_u32_le(ip);
        buf.freeze()
    }

    /// Codifica un paquete de petición Kad2 Bootstrap (0x01).
    pub fn encode_bootstrap_req(_kad_id: &KadIdBytes, _udp_port: u16) -> Bytes {
        kad_buf(KADEMLIA2_BOOTSTRAP_REQ, 2).freeze()
    }

    /// Codifica un paquete de respuesta Kad2 Bootstrap (0x09).
    ///
    /// eMule `Process_KADEMLIA2_BOOTSTRAP_REQ`: el campo de puerto de la cabecera es el
    /// puerto **TCP** del respondedor (`thePrefs.GetPort()`), no el puerto UDP.
    pub fn encode_bootstrap_res(
        kad_id: &KadIdBytes,
        tcp_port: u16,
        version: u8,
        contacts: &[KadContactWire],
    ) -> Bytes {
        let count = contacts.len().min(MAX_KAD_RES_CONTACTS);
        let mut buf = kad_buf(KADEMLIA2_BOOTSTRAP_RES, 2 + 16 + 2 + 1 + 2 + count * 25);
        buf.put_slice(kad_id);
        buf.put_u16_le(tcp_port);
        buf.put_u8(version);
        buf.put_u16_le(count as u16);
        for c in &contacts[..count] {
            buf.put_slice(&c.kad_id);
            buf.put_u8(c.ip[3]);
            buf.put_u8(c.ip[2]);
            buf.put_u8(c.ip[1]);
            buf.put_u8(c.ip[0]);
            buf.put_u16_le(c.udp_port);
            buf.put_u16_le(c.tcp_port);
            buf.put_u8(c.version);
        }
        buf.freeze()
    }

    /// Codifica un paquete de respuesta Kad2 Find Node (0x29, `KADEMLIA2_RES`).
    /// Formato oficial: [target_id: 16] [count: u8] seguido de `count` registros de contacto de 25 bytes.
    pub fn encode_find_node_res(target_id: &KadIdBytes, contacts: &[KadContactWire]) -> Bytes {
        let count = contacts.len().min(MAX_KAD_RES_CONTACTS);
        let mut buf = kad_buf(KADEMLIA2_RES, 2 + 16 + 1 + count * 25);
        buf.put_slice(target_id);
        buf.put_u8(count as u8);
        for c in &contacts[..count] {
            buf.put_slice(&c.kad_id);
            buf.put_u8(c.ip[3]);
            buf.put_u8(c.ip[2]);
            buf.put_u8(c.ip[1]);
            buf.put_u8(c.ip[0]);
            buf.put_u16_le(c.udp_port);
            buf.put_u16_le(c.tcp_port);
            buf.put_u8(c.version);
        }
        buf.freeze()
    }

    /// Codifica un paquete de petición Kad2 Find Node.
    pub fn encode_find_node_req(target_id: &KadIdBytes, receiver_id: &KadIdBytes) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_REQ, 35);
        buf.put_u8(KADEMLIA_FIND_NODE);
        buf.put_slice(target_id);
        buf.put_slice(receiver_id);
        buf.freeze()
    }

    /// Codifica un paquete de petición Kad2 Search Source (0x34).
    /// Formato oficial: [target_file_hash 16] [start_pos u16] [file_size u64]
    pub fn encode_search_source_req(
        target_file_hash: &KadIdBytes,
        start_pos: u16,
        file_size: u64,
    ) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_SEARCH_SOURCE_REQ, 28);
        buf.put_slice(target_file_hash);
        buf.put_u16_le(start_pos);
        buf.put_u64_le(file_size);
        buf.freeze()
    }

    /// Codifica un paquete de respuesta Kad2 Search Source (0x3B, respuesta de búsqueda unificada).
    pub fn encode_search_source_res(
        target_file_hash: &KadIdBytes,
        sources: &[KadSourceWire],
    ) -> Bytes {
        encode_search_source_res_impl(target_file_hash, sources.len(), sources.iter())
    }

    /// eMule `CIndexed::SendValidSourceResult` (`Indexed.cpp:688`): empaqueta como máximo
    /// `MAX_KAD_SEARCH_SOURCES` entradas de forma voraz en datagramas
    /// `KADEMLIA2_SEARCH_RES` consecutivos, cada uno por debajo de
    /// `UDP_KAD_MAXFRAGMENT` — la fragmentación IP haría caer las respuestas de Kad.
    /// Devuelve al menos un paquete (posiblemente con 0 entradas cuando `sources`
    /// está vacío).
    pub fn encode_search_source_res_fragmented(
        target_file_hash: &KadIdBytes,
        sources: &[KadSourceWire],
    ) -> Vec<Bytes> {
        const HEADER: usize = 2 + 16 + 16 + 2;
        let mut packets = Vec::new();
        let mut group: Vec<&KadSourceWire> = Vec::new();
        let mut used = HEADER;
        for s in sources.iter().take(MAX_KAD_SEARCH_SOURCES) {
            let entry_len = source_entry_wire_len(s);
            if used + entry_len > UDP_KAD_MAXFRAGMENT && !group.is_empty() {
                packets.push(encode_search_source_res_refs(target_file_hash, &group));
                group.clear();
                used = HEADER;
            }
            group.push(s);
            used += entry_len;
        }
        if !group.is_empty() || packets.is_empty() {
            packets.push(encode_search_source_res_refs(target_file_hash, &group));
        }
        packets
    }

    /// Codifica un paquete de petición Kad2 Publish Source (0x44).
    pub fn encode_publish_source_req(
        target_file_hash: &KadIdBytes,
        contact: &KadContactWire,
        file_size: u64,
        connect_options: u8,
    ) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_PUBLISH_SOURCE_REQ, 2 + 32 + 1 + 5 * 10);
        buf.put_slice(target_file_hash);
        buf.put_slice(&contact.kad_id);
        buf.put_u8(5); // 5 tags

        // 1. TAG_SOURCETYPE (0xFF) -> TAGTYPE_UINT8 (0x09)
        buf.put_u8(0x09);
        buf.put_u16_le(1);
        buf.put_u8(0xFF);
        buf.put_u8(if file_size > 0xFFFFFFFF { 4 } else { 1 });

        // 2. TAG_SOURCEPORT (0xFD) -> TAGTYPE_UINT16 (0x08)
        buf.put_u8(0x08);
        buf.put_u16_le(1);
        buf.put_u8(0xFD);
        buf.put_u16_le(contact.tcp_port);

        // 3. TAG_SOURCEUPORT (0xFC) -> TAGTYPE_UINT16 (0x08)
        buf.put_u8(0x08);
        buf.put_u16_le(1);
        buf.put_u8(0xFC);
        buf.put_u16_le(contact.udp_port);

        // 4. TAG_FILESIZE (0x02) -> TAGTYPE_UINT64 (0x0B)
        buf.put_u8(0x0B);
        buf.put_u16_le(1);
        buf.put_u8(0x02);
        buf.put_u64_le(file_size);

        // 5. TAG_ENCRYPTION (0xF3) -> TAGTYPE_UINT8 (0x09) — eMule
        //    `GetMyConnectOptions(true, true)` : bits de cifrado + bit 3
        //    (callback UDP directo) cuando sea aplicable.
        buf.put_u8(0x09);
        buf.put_u16_le(1);
        buf.put_u8(0xF3);
        buf.put_u8(connect_options);

        buf.freeze()
    }

    /// Codifica un paquete de respuesta Kad2 Publish Source.
    pub fn encode_publish_source_res(target_file_hash: &KadIdBytes, status: u8) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_PUBLISH_SOURCE_RES, 19);
        buf.put_slice(target_file_hash);
        buf.put_u8(status);
        buf.freeze()
    }

    /// Codifica un paquete de petición Kad2 Search Keyword (0x33).
    /// Formato oficial: `[keyword_hash 16][start_pos u16]` — `start_pos`
    /// transporta el indicador `0x8000` de búsqueda restrictiva si está activo; después puede
    /// seguir un árbol de expresión (no producido por este cliente, igual que el
    /// solicitante de eMule, que solo activa el indicador).
    pub fn encode_search_keyword_req(keyword_hash: &KadIdBytes, start_pos: u16) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_SEARCH_KEYWORD_REQ, 20);
        buf.put_slice(keyword_hash);
        buf.put_u16_le(start_pos);
        buf.freeze()
    }

    /// Codifica un paquete de respuesta Kad2 Search Keyword con lista de etiquetas.
    pub fn encode_search_keyword_res(
        keyword_hash: &KadIdBytes,
        entries: &[KadKeywordEntryWire],
    ) -> Bytes {
        encode_search_keyword_res_impl(keyword_hash, entries.len(), entries.iter())
    }

    /// eMule `CIndexed::SendValidKeywordResult` (`Indexed.cpp:601`): el mismo
    /// empaquetado voraz con `UDP_KAD_MAXFRAGMENT` que
    /// [`encode_search_source_res_fragmented`], sobre como máximo
    /// `MAX_KAD_SEARCH_KEYWORDS` entradas.
    ///
    /// [`encode_search_source_res_fragmented`]: Self::encode_search_source_res_fragmented
    pub fn encode_search_keyword_res_fragmented(
        keyword_hash: &KadIdBytes,
        entries: &[KadKeywordEntryWire],
    ) -> Vec<Bytes> {
        const HEADER: usize = 2 + 16 + 16 + 2;
        let mut packets = Vec::new();
        let mut group: Vec<&KadKeywordEntryWire> = Vec::new();
        let mut used = HEADER;
        for e in entries.iter().take(MAX_KAD_SEARCH_KEYWORDS) {
            let entry_len = kw_entry_wire_len(e);
            if used + entry_len > UDP_KAD_MAXFRAGMENT && !group.is_empty() {
                packets.push(encode_search_keyword_res_refs(keyword_hash, &group));
                group.clear();
                used = HEADER;
            }
            group.push(e);
            used += entry_len;
        }
        if !group.is_empty() || packets.is_empty() {
            packets.push(encode_search_keyword_res_refs(keyword_hash, &group));
        }
        packets
    }

    /// Codifica un paquete de petición Kad2 Publish Keyword (0x43).
    pub fn encode_publish_keyword_req(
        keyword_hash: &KadIdBytes,
        entries: &[KadKeywordEntryWire],
    ) -> Bytes {
        let count = entries.len().min(MAX_KAD_SEARCH_KEYWORDS);
        let mut buf = kad_buf(KADEMLIA2_PUBLISH_KEYWORD_REQ, 2 + 16 + 2 + count * 64);
        buf.put_slice(keyword_hash);
        buf.put_u16_le(count as u16);
        for entry in &entries[..count] {
            write_kw_entry(&mut buf, entry);
        }
        buf.freeze()
    }

    /// Codifica un paquete de respuesta Kad2 Publish Keyword (0x4B, respuesta de publicación unificada).
    pub fn encode_publish_keyword_res(keyword_hash: &KadIdBytes, status: u8) -> Bytes {
        let mut buf = kad_buf(KADEMLIA2_PUBLISH_KEYWORD_RES, 19);
        buf.put_slice(keyword_hash);
        buf.put_u8(status);
        buf.freeze()
    }
}

// --- Escritores de entradas de resultado de búsqueda compartidos por los codificadores de paquete único y fragmentados ---

/// Tamaño exacto en cable de una entrada de fuente `KADEMLIA2_SEARCH_RES` (kad_id +
/// sourcetype + lista de etiquetas + hash de buddy opcional).
fn source_entry_wire_len(s: &KadSourceWire) -> usize {
    16 + 1 + 5 + 8 + 6 + 6 + 5 + usize::from(s.buddy_id.is_some()) * (4 + 32)
}

/// Escribe una entrada de fuente de un paquete `KADEMLIA2_SEARCH_RES` (0x3B).
fn write_source_entry(buf: &mut BytesMut, s: &KadSourceWire) {
    buf.put_slice(&s.kad_id);
    buf.put_u8(if s.buddy_id.is_some() { 6 } else { 5 });

    // 1. TAG_SOURCETYPE (0xFF) -> TAGTYPE_UINT8 (0x09)
    buf.put_u8(0x09);
    buf.put_u16_le(1);
    buf.put_u8(0xFF);
    buf.put_u8(1);

    // 2. TAG_SOURCEIP (0xFE) -> TAGTYPE_UINT32 (0x03)
    buf.put_u8(0x03);
    buf.put_u16_le(1);
    buf.put_u8(0xFE);
    buf.put_u32_le(u32::from_be_bytes(s.ip));

    // 3. TAG_SOURCEPORT (0xFD) -> TAGTYPE_UINT16 (0x08)
    buf.put_u8(0x08);
    buf.put_u16_le(1);
    buf.put_u8(0xFD);
    buf.put_u16_le(s.tcp_port);

    // 4. TAG_SOURCEUPORT (0xFC) -> TAGTYPE_UINT16 (0x08)
    buf.put_u8(0x08);
    buf.put_u16_le(1);
    buf.put_u8(0xFC);
    buf.put_u16_le(s.udp_port);

    // 5. TAG_ENCRYPTION (0xF3) -> TAGTYPE_UINT8 (0x09)
    buf.put_u8(0x09);
    buf.put_u16_le(1);
    buf.put_u8(0xF3);
    buf.put_u8(s.encryption);

    // 6. TAG_BUDDYHASH (0xF8) -> TAGTYPE_STRING (0x02), hex de 32 caracteres
    //    (eMule CKadTagStr(TAG_BUDDYHASH, md4str(buddyID))) — solo en
    //    fuentes LowID alcanzables a través de un buddy de Kad.
    if let Some(buddy) = &s.buddy_id {
        let hex_str: String = buddy.iter().map(|b| format!("{b:02X}")).collect();
        buf.put_u8(0x02);
        buf.put_u16_le(1);
        buf.put_u8(0xF8);
        buf.put_u16_le(hex_str.len() as u16);
        buf.put_slice(hex_str.as_bytes());
    }
}

/// Codifica una respuesta de fuentes `KADEMLIA2_SEARCH_RES` sobre entradas prestadas.
fn encode_search_source_res_refs(
    target_file_hash: &KadIdBytes,
    sources: &[&KadSourceWire],
) -> Bytes {
    encode_search_source_res_impl(target_file_hash, sources.len(), sources.iter().copied())
}

/// Cuerpo común de las respuestas `KADEMLIA2_SEARCH_RES` de fuentes: corta la
/// lista en `MAX_KAD_SEARCH_SOURCES` y luego serializa `[sender 0][hash][count][entries]`.
fn encode_search_source_res_impl<'a>(
    target_file_hash: &KadIdBytes,
    total: usize,
    sources: impl Iterator<Item = &'a KadSourceWire>,
) -> Bytes {
    let count = total.min(MAX_KAD_SEARCH_SOURCES);
    let mut buf = kad_buf(KADEMLIA2_SEARCH_RES, 2 + 34 + count * 64);
    buf.put_slice(&[0u8; 16]); // sender Kad ID
    buf.put_slice(target_file_hash);
    buf.put_u16_le(count as u16);
    for s in sources.take(count) {
        write_source_entry(&mut buf, s);
    }
    buf.freeze()
}

/// Tamaño exacto en cable de una entrada de palabra clave: serializa la lista de etiquetas en un
/// búfer temporal (etiquetas almacenadas + etiquetas AICH/publicación calculadas por el nodo) en lugar
/// de estimarlo, para que el empaquetador de paquetes fragmentados sea exacto.
fn kw_entry_wire_len(e: &KadKeywordEntryWire) -> usize {
    let mut tmp = BytesMut::new();
    write_kw_entry(&mut tmp, e);
    tmp.len()
}

/// Escribe una etiqueta Kad `TAGTYPE_BSOB`: `[0x0A][u16 name_len][name][u8 len][data]`
/// (eMule `CDataIO::WriteTag`/`WriteBsob`).
fn write_bsob_tag(dst: &mut Vec<u8>, name: u8, data: &[u8]) {
    debug_assert!(data.len() <= u8::MAX as usize);
    dst.push(crate::ed2k::tags::TAGTYPE_BSOB);
    dst.extend_from_slice(&1u16.to_le_bytes());
    dst.push(name);
    dst.push(data.len() as u8);
    dst.extend_from_slice(data);
}

/// Escribe `TAG_FILENAME` (0x01) y `TAG_FILESIZE` (0x02) a partir de los
/// campos de la entrada — eMule `WriteTagListInc` los emite antes de `m_listTag`
/// (el tamaño de archivo se omite cuando es cero).
fn write_kw_field_tags(tmp: &mut Vec<u8>, entry: &KadKeywordEntryWire) -> usize {
    let mut n = 0;
    let name_bytes = entry.file_name.as_bytes();
    let name_len = name_bytes.len().min(255) as u16;
    if name_len > 0 {
        tmp.push(0x02); // TAGTYPE_STRING
        tmp.extend_from_slice(&1u16.to_le_bytes());
        tmp.push(0x01);
        tmp.extend_from_slice(&name_len.to_le_bytes());
        tmp.extend_from_slice(&name_bytes[..name_len as usize]);
        n += 1;
    }
    if entry.file_size > 0 {
        tmp.push(0x0B); // TAGTYPE_UINT64
        tmp.extend_from_slice(&1u16.to_le_bytes());
        tmp.push(0x02);
        tmp.extend_from_slice(&entry.file_size.to_le_bytes());
        n += 1;
    }
    n
}

/// Escribe la lista mínima sintetizada de etiquetas (nombre/tamaño/fuentes)
/// usada para entradas de formato plano y como reserva si la lista de etiquetas almacenada
/// no se puede recodificar.
fn write_kw_synth_tags(tmp: &mut Vec<u8>, entry: &KadKeywordEntryWire) {
    write_kw_field_tags(tmp, entry);
    // TAG_SOURCES (0x15) -> TAGTYPE_UINT32 (0x03)
    tmp.push(0x03);
    tmp.extend_from_slice(&1u16.to_le_bytes());
    tmp.push(0x15);
    tmp.extend_from_slice(&entry.source_count.to_le_bytes());
}

/// Escribe una entrada de palabra clave de un paquete `KADEMLIA2_SEARCH_RES` (0x3B) o
/// `KADEMLIA2_PUBLISH_KEYWORD_REQ` (0x43).
///
/// Disposición de la lista de etiquetas (eMule `CEntry::WriteTagListInc` /
/// `CKeyEntry::WriteTagListWithPublishInfo`):
/// 1. `TAG_FILENAME` + `TAG_FILESIZE` de los campos de la entrada (la lista de
///    etiquetas almacenada — `m_listTag` — nunca las incluye),
/// 2. la lista de etiquetas del publicador almacenada tal cual (`TAG_SOURCES` sintetizada
///    para entradas de formato plano),
/// 3. `TAG_KADAICHHASHPUB` (0x36) cuando se publica nuestro propio hash raíz AICH,
/// 4. `TAG_PUBLISHINFO` (0x33) y luego `TAG_KADAICHHASHRESULT` (0x37) cuando
///    se sirven entradas almacenadas — calculadas por el nodo, nunca parte de `entry.tags`.
fn write_kw_entry(buf: &mut BytesMut, entry: &KadKeywordEntryWire) {
    buf.put_slice(&entry.file_hash);
    let limits = Ed2kLimits::default();
    let mut tmp = Vec::with_capacity(128);
    let mut n = write_kw_field_tags(&mut tmp, entry);
    // Deja margen para las etiquetas calculadas por el nodo indicadas abajo (campo de recuento u8).
    let stored = entry.tags.len().min(u8::MAX as usize - 3);
    if stored > 0 {
        for tag in &entry.tags[..stored] {
            if encode_tag(&limits, KADEMLIA2_SEARCH_RES, tag, &mut tmp).is_err() {
                tmp.clear();
                n = 0;
                break;
            }
            n += 1;
        }
    }
    if n == 0 {
        tmp.clear();
        write_kw_synth_tags(&mut tmp, entry);
        n = 3;
    } else if stored == 0 {
        // Entrada de formato plano: sintetiza la etiqueta TAG_SOURCES para
        // preservar la forma histórica en el cable.
        tmp.push(0x03); // TAGTYPE_UINT32
        tmp.extend_from_slice(&1u16.to_le_bytes());
        tmp.push(0x15);
        tmp.extend_from_slice(&entry.source_count.to_le_bytes());
        n += 1;
    }
    // `TAG_KADAICHHASHPUB` (0x36) — solo en la ruta de publicación.
    if let Some(root) = &entry.aich_pub {
        write_bsob_tag(&mut tmp, TAG_KADAICHHASH_PUB, root);
        n += 1;
    }
    // `TAG_PUBLISHINFO` (0x33): u32; en eMule `CKadTagUInt` siempre acaba en
    // TAGTYPE_UINT32 aquí porque el byte de nombres nunca es cero.
    if let Some(info) = entry.publish_info {
        tmp.push(crate::ed2k::tags::TAGTYPE_UINT32);
        tmp.extend_from_slice(&1u16.to_le_bytes());
        tmp.push(TAG_PUBLISHINFO);
        tmp.extend_from_slice(&info.to_le_bytes());
        n += 1;
    }
    // `TAG_KADAICHHASHRESULT` (0x37): BSOB `<u8 count>{<u8 pop><20B root>}`,
    // acotado a `MAX_AICH_RESULT_VOTES` (límite de 250 bytes de carga útil de eMule).
    if !entry.aich_votes.is_empty() {
        let votes: Vec<&AichHashVote> = entry
            .aich_votes
            .iter()
            .filter(|v| v.popularity > 0)
            .take(MAX_AICH_RESULT_VOTES)
            .collect();
        if !votes.is_empty() {
            let mut bsob = Vec::with_capacity(1 + 21 * votes.len());
            bsob.push(votes.len() as u8);
            for v in votes {
                bsob.push(v.popularity);
                bsob.extend_from_slice(&v.root);
            }
            write_bsob_tag(&mut tmp, TAG_KADAICHHASH_RESULT, &bsob);
            n += 1;
        }
    }
    buf.put_u8(n as u8);
    buf.put_slice(&tmp);
}

/// Codifica una respuesta de palabras clave `KADEMLIA2_SEARCH_RES` sobre entradas prestadas.
fn encode_search_keyword_res_refs(
    keyword_hash: &KadIdBytes,
    entries: &[&KadKeywordEntryWire],
) -> Bytes {
    encode_search_keyword_res_impl(keyword_hash, entries.len(), entries.iter().copied())
}

/// Cuerpo común de las respuestas `KADEMLIA2_SEARCH_RES` de palabras clave: corta la
/// lista en `MAX_KAD_SEARCH_KEYWORDS` y luego serializa `[sender 0][hash][count][entries]`.
fn encode_search_keyword_res_impl<'a>(
    keyword_hash: &KadIdBytes,
    total: usize,
    entries: impl Iterator<Item = &'a KadKeywordEntryWire>,
) -> Bytes {
    let count = total.min(MAX_KAD_SEARCH_KEYWORDS);
    let mut buf = kad_buf(KADEMLIA2_SEARCH_RES, 2 + 34 + count * 64);
    buf.put_slice(&[0u8; 16]);
    buf.put_slice(keyword_hash);
    buf.put_u16_le(count as u16);
    for entry in entries.take(count) {
        write_kw_entry(&mut buf, entry);
    }
    buf.freeze()
}

// ---------------------------------------------------------------------------
// Notas Kad (comentarios / valoraciones de archivos)
// ---------------------------------------------------------------------------

/// Codifica un `KADEMLIA2_SEARCH_NOTES_REQ` (0x35):
/// `[target_file_hash:16][file_size:u64]`.
pub fn encode_search_notes_req_payload(target_file_hash: &KadIdBytes, file_size: u64) -> Bytes {
    let mut buf = kad_buf(KADEMLIA2_SEARCH_NOTES_REQ, 26);
    buf.put_slice(target_file_hash);
    buf.put_u64_le(file_size);
    buf.freeze()
}

/// Codifica una respuesta de búsqueda de notas en la forma unificada `KADEMLIA2_SEARCH_RES`
/// (0x3B) — la forma exacta en el cable que emite eMule `CIndexed::SendValidNoteResult`:
/// `[sender_id:16][target:16][count:u16]` y después, por entrada,
/// `[source_id:16][tag_count:u8][tags]`.
///
/// Devuelve `None` si alguna etiqueta falla el codificador acotado (cadenas sobredimensionadas,
/// etc.) — el llamador simplemente no debe responder.
pub fn encode_search_notes_res(
    sender_id: &KadIdBytes,
    target_file_hash: &KadIdBytes,
    notes: &[KadNoteWire],
) -> Option<Bytes> {
    let limits = crate::ed2k::limits::Ed2kLimits::default();
    let count = notes.len().min(MAX_NOTE_SEARCH_RESULTS);
    let mut buf = kad_buf(KADEMLIA2_SEARCH_RES, 2 + 34 + count * 96);
    buf.put_slice(sender_id);
    buf.put_slice(target_file_hash);
    buf.put_u16_le(count as u16);
    for n in &notes[..count] {
        let tag_total = n.tags.len() + n.unknown_tags.len();
        if tag_total > MAX_NOTE_TAG_COUNT {
            return None;
        }
        buf.put_slice(&n.source_id);
        buf.put_u8(tag_total as u8);
        let mut tmp = Vec::new();
        for t in &n.tags {
            crate::ed2k::encoder::encode_tag(&limits, KADEMLIA2_SEARCH_RES, t, &mut tmp).ok()?;
        }
        for t in &n.unknown_tags {
            crate::ed2k::encoder::encode_raw_tag(&limits, KADEMLIA2_SEARCH_RES, t, &mut tmp)
                .ok()?;
        }
        buf.put_slice(&tmp);
    }
    Some(buf.freeze())
}

/// Codifica un `KADEMLIA2_PUBLISH_NOTES_REQ` (0x45):
/// `[target_file_hash:16][source_id:16][tag_count:u8][tags]`.
pub fn encode_publish_notes_req(
    target_file_hash: &KadIdBytes,
    source_id: &KadIdBytes,
    tags: &[crate::ed2k::tags::Ed2kTag],
) -> Option<Bytes> {
    if tags.len() > MAX_NOTE_TAG_COUNT {
        return None;
    }
    let limits = crate::ed2k::limits::Ed2kLimits::default();
    let mut buf = kad_buf(KADEMLIA2_PUBLISH_NOTES_REQ, 2 + 33 + tags.len() * 32);
    buf.put_slice(target_file_hash);
    buf.put_slice(source_id);
    buf.put_u8(tags.len() as u8);
    let mut tmp = Vec::new();
    for t in tags {
        crate::ed2k::encoder::encode_tag(&limits, KADEMLIA2_PUBLISH_NOTES_REQ, t, &mut tmp).ok()?;
    }
    buf.put_slice(&tmp);
    Some(buf.freeze())
}

/// Codifica una lista de etiquetas de notas como bloque autónomo (`[tag_count:u8][tags]`) para
/// persistencia; `decode_note_tags_blob` hace la operación inversa.
pub fn encode_note_tags_blob(
    tags: &[crate::ed2k::tags::Ed2kTag],
    unknown_tags: &[crate::ed2k::tags::RawTag],
) -> Option<Vec<u8>> {
    let total = tags.len() + unknown_tags.len();
    if total > MAX_NOTE_TAG_COUNT {
        return None;
    }
    let limits = crate::ed2k::limits::Ed2kLimits::default();
    let mut out = Vec::with_capacity(1 + total * 32);
    out.push(total as u8);
    for t in tags {
        crate::ed2k::encoder::encode_tag(&limits, KADEMLIA2_PUBLISH_NOTES_REQ, t, &mut out).ok()?;
    }
    for t in unknown_tags {
        crate::ed2k::encoder::encode_raw_tag(&limits, KADEMLIA2_PUBLISH_NOTES_REQ, t, &mut out)
            .ok()?;
    }
    Some(out)
}

/// Codifica un `KADEMLIA2_PUBLISH_RES` (0x4B) para notas:
/// `[target_file_hash:16][load:u8]`.
pub fn encode_publish_notes_res(target_file_hash: &KadIdBytes, load: u8) -> Bytes {
    let mut buf = kad_buf(KADEMLIA2_PUBLISH_RES, 19);
    buf.put_slice(target_file_hash);
    buf.put_u8(load);
    buf.freeze()
}
