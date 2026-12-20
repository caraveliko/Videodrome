// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Decodificadores para fuentes y respuestas de búsqueda de Kad.

use crate::ed2k::limits::Ed2kLimits;
use crate::ed2k::tags::{
    Ed2kTag, TagName, TagReader, TagValue, TAG_SPECIAL_FILESIZE, TAG_SPECIAL_NAME, TAG_SPECIAL_PORT,
};
use crate::ed2k::{Ed2kErrorKind, Ed2kParseError};
use crate::kad::opcodes::*;
use crate::kad::types::*;
use bytes::Buf;

/// Etiquetas calculadas por el nodo extraídas de la lista de etiquetas de una entrada de
/// palabra clave; nunca forman parte de la lista de etiquetas almacenada del publicador (`CEntry::m_listTag`).
#[derive(Default)]
struct KwExtractedTags {
    /// `TAG_KADAICHHASHPUB` (0x36): hash raíz AICH del publicador (solo en publicación).
    aich_pub: Option<[u8; AICH_ROOT_HASH_SIZE]>,
    /// `TAG_KADAICHHASHRESULT` (0x37): histograma de popularidad AICH.
    aich_votes: Vec<AichHashVote>,
    /// `TAG_PUBLISHINFO` (0x33): `<names u8><publishers u8><trust u16>`.
    publish_info: Option<u32>,
}

/// Analiza una carga útil BSOB `TAG_KADAICHHASHRESULT` —
/// `<u8 count>{<u8 popularity><20B root>}` — con validación estricta de longitud
/// (eMule descarta todo el vector de votos ante cargas útiles malformadas,
/// `ProcessResultKeyword`). Las entradas con popularidad cero se omiten.
fn parse_aich_result_bsob(data: &[u8]) -> Vec<AichHashVote> {
    let Some(&count) = data.first() else {
        return Vec::new();
    };
    let count = count as usize;
    if data.len() != 1 + count * (1 + AICH_ROOT_HASH_SIZE) {
        return Vec::new();
    }
    data[1..]
        .as_chunks::<{ 1 + AICH_ROOT_HASH_SIZE }>()
        .0
        .iter()
        .filter_map(|c| {
            let popularity = c[0];
            if popularity == 0 {
                return None;
            }
            let mut root = [0u8; AICH_ROOT_HASH_SIZE];
            root.copy_from_slice(&c[1..]);
            Some(AichHashVote { popularity, root })
        })
        .collect()
}

/// Elimina caracteres de control solo si existen, evitando reasignar un `String` limpio.
#[inline]
fn strip_control_chars(s: String) -> String {
    if s.chars().any(char::is_control) {
        s.chars().filter(|c| !c.is_control()).collect()
    } else {
        s
    }
}

/// Clasifica una etiqueta decodificada en una sola pasada sin clonar: extrae los campos
/// computados por nodo (`TAG_KADAICHHASHPUB`, `TAG_KADAICHHASHRESULT`, `TAG_PUBLISHINFO`)
/// y descarta `TAG_FILENAME` / `TAG_FILESIZE`; el resto se conserva en `kept`.
fn route_kw_wire_tag(tag: Ed2kTag, kept: &mut Vec<Ed2kTag>, ext: &mut KwExtractedTags) {
    match tag.name {
        TagName::Id(TAG_SPECIAL_NAME) | TagName::Id(TAG_SPECIAL_FILESIZE) => {}
        TagName::Id(TAG_KADAICHHASH_PUB) => {
            if ext.aich_pub.is_none() {
                if let TagValue::Blob(b) = &tag.value {
                    if b.len() == AICH_ROOT_HASH_SIZE {
                        let mut root = [0u8; AICH_ROOT_HASH_SIZE];
                        root.copy_from_slice(b);
                        ext.aich_pub = Some(root);
                    }
                }
            }
        }
        TagName::Id(TAG_KADAICHHASH_RESULT) => {
            if ext.aich_votes.is_empty() {
                if let TagValue::Blob(b) = &tag.value {
                    ext.aich_votes = parse_aich_result_bsob(b);
                }
            }
        }
        TagName::Id(TAG_PUBLISHINFO) => {
            if ext.publish_info.is_none() {
                if let TagValue::UInt32(v) = tag.value {
                    ext.publish_info = Some(v);
                }
            }
        }
        _ => kept.push(tag),
    }
}

/// Decodifica una carga útil `OP_KADEMLIA2_SEARCH_SOURCE_REQ`.
/// Formato oficial de eMule: [target_hash 16] [start_pos u16] [file_size u64] (26 bytes).
pub fn decode_search_source_req(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 18 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadSearchSourceReq",
            Ed2kErrorKind::UnexpectedEof {
                needed: 18,
                available: payload.len(),
            },
        ));
    }
    let mut target_file_hash = [0u8; 16];
    payload.copy_to_slice(&mut target_file_hash);
    let start_pos = payload.get_u16_le();
    let file_size = if payload.len() >= 8 {
        payload.get_u64_le()
    } else {
        0
    };
    let mut sender_id = [0u8; 16];
    if payload.len() >= 16 {
        payload.copy_to_slice(&mut sender_id);
    }
    Ok(KadMessage::SearchSourceReq(KadSearchSourceReq {
        target_file_hash,
        sender_id,
        start_pos,
        file_size,
    }))
}

/// Decodifica una carga útil `OP_KADEMLIA2_SEARCH_RES`.
pub fn decode_search_res(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    let raw_bytes = payload;
    let limits = Ed2kLimits::default();

    let mut taglist_result: Option<KadMessage> = None;
    if raw_bytes.len() >= 34 {
        let mut _sender_id = [0u8; 16];
        _sender_id.copy_from_slice(&raw_bytes[0..16]);
        let mut target_hash = [0u8; 16];
        target_hash.copy_from_slice(&raw_bytes[16..32]);
        let count = u16::from_le_bytes([raw_bytes[32], raw_bytes[33]]) as usize;

        if count <= MAX_KAD_SEARCH_KEYWORDS {
            let mut cursor = 34;
            // Reserva perezosa: solo reservamos el vector del tipo que realmente contenga el datagrama.
            let mut keyword_entries: Vec<KadKeywordEntryWire> = Vec::new();
            let mut source_entries: Vec<KadSourceWire> = Vec::new();
            let mut is_source_res = false;
            let mut parse_ok = true;

            for _ in 0..count {
                if cursor + 17 > raw_bytes.len() {
                    parse_ok = false;
                    break;
                }
                let mut answer_hash = [0u8; 16];
                answer_hash.copy_from_slice(&raw_bytes[cursor..cursor + 16]);
                cursor += 16;
                let tag_count = raw_bytes[cursor];
                cursor += 1;

                let mut file_name = String::new();
                let mut file_size = 0u64;
                let mut source_count = 0u32;
                let mut ip = [0u8; 4];
                let mut udp_port = 0u16;
                let mut tcp_port = 0u16;
                let mut encryption = 0u8;
                let mut buddy_id: Option<KadIdBytes> = None;
                let mut entry_is_source = false;
                let mut kept_tags: Vec<Ed2kTag> = Vec::new();
                let mut ext = KwExtractedTags::default();

                let mut reader = TagReader::new(raw_bytes, cursor, protocol, Some(opcode));
                for _ in 0..tag_count {
                    match reader.read_tag(&limits) {
                        Ok((Some(tag), _)) => {
                            match &tag.name {
                                TagName::Id(TAG_SPECIAL_NAME) => {
                                    if let TagValue::String(s) = tag.value {
                                        file_name = strip_control_chars(s);
                                    }
                                    continue;
                                }
                                TagName::Id(TAG_SPECIAL_FILESIZE) => {
                                    match tag.value {
                                        TagValue::UInt32(v) => file_size = v as u64,
                                        TagValue::UInt64(v) => file_size = v,
                                        TagValue::UInt16(v) => file_size = v as u64,
                                        TagValue::UInt8(v) => file_size = v as u64,
                                        _ => {}
                                    }
                                    continue;
                                }
                                TagName::Id(0x15) => {
                                    // FT_SOURCES (0x15)
                                    match tag.value {
                                        TagValue::UInt32(v) => source_count = v,
                                        TagValue::UInt16(v) => source_count = v as u32,
                                        TagValue::UInt8(v) => source_count = v as u32,
                                        _ => {}
                                    }
                                }
                                TagName::Id(TAG_PUBLISHINFO) => {
                                    // FT_PUBLISHINFO (0x33): (uNames << 24) | (uPublishers << 16) | uTrust
                                    if let TagValue::UInt32(v) = tag.value {
                                        let pubs = (v >> 16) & 0xFF;
                                        if pubs > 0 && source_count == 0 {
                                            source_count = pubs;
                                        }
                                        if ext.publish_info.is_none() {
                                            ext.publish_info = Some(v);
                                        }
                                    }
                                    continue;
                                }
                                TagName::Id(0xFF) => {
                                    // FT_SOURCETYPE (0xFF)
                                    entry_is_source = true;
                                }
                                TagName::Id(0xFD) | TagName::Id(TAG_SPECIAL_PORT) => {
                                    // FT_SOURCEPORT (0xFD)
                                    entry_is_source = true;
                                    match tag.value {
                                        TagValue::UInt16(p) => tcp_port = p,
                                        TagValue::UInt32(p) => tcp_port = p as u16,
                                        _ => {}
                                    }
                                }
                                TagName::Id(0xFE) => {
                                    // FT_SOURCEIP (0xFE)
                                    entry_is_source = true;
                                    if let TagValue::UInt32(ip_val) = tag.value {
                                        ip = ip_val.to_be_bytes();
                                    }
                                }
                                TagName::Id(0xFC) => {
                                    // FT_SOURCEUPORT (0xFC)
                                    entry_is_source = true;
                                    match tag.value {
                                        TagValue::UInt16(p) => udp_port = p,
                                        TagValue::UInt32(p) => udp_port = p as u16,
                                        _ => {}
                                    }
                                }
                                TagName::Id(0xF3) => {
                                    // FT_ENCRYPTION (0xF3)
                                    entry_is_source = true;
                                    match tag.value {
                                        TagValue::UInt8(e) => encryption = e,
                                        TagValue::UInt16(e) => encryption = e as u8,
                                        TagValue::UInt32(e) => encryption = e as u8,
                                        _ => {}
                                    }
                                }
                                TagName::Id(0xFA) => {
                                    // FT_SERVERPORT (0xFA)
                                    entry_is_source = true;
                                    if udp_port == 0 {
                                        match tag.value {
                                            TagValue::UInt16(p) => udp_port = p,
                                            TagValue::UInt32(p) => udp_port = p as u16,
                                            _ => {}
                                        }
                                    }
                                }
                                TagName::Id(0xFB) => {
                                    // FT_SERVERIP (0xFB)
                                    entry_is_source = true;
                                    if ip == [0, 0, 0, 0] {
                                        if let TagValue::UInt32(ip_val) = tag.value {
                                            ip = ip_val.to_be_bytes();
                                        }
                                    }
                                }
                                TagName::Id(0xF8) => {
                                    // FT_BUDDYHASH (0xF8)
                                    entry_is_source = true;
                                    if let TagValue::String(s) = &tag.value {
                                        let s = s.trim();
                                        if s.len() == 32 {
                                            let mut id = [0u8; 16];
                                            let mut ok = true;
                                            for i in 0..16 {
                                                match u8::from_str_radix(&s[i * 2..i * 2 + 2], 16) {
                                                    Ok(b) => id[i] = b,
                                                    Err(_) => {
                                                        ok = false;
                                                        break;
                                                    }
                                                }
                                            }
                                            if ok {
                                                buddy_id = Some(id);
                                            }
                                        }
                                    }
                                }
                                TagName::Text(name) => {
                                    if name.eq_ignore_ascii_case("name")
                                        || name.eq_ignore_ascii_case("filename")
                                    {
                                        if let TagValue::String(s) = &tag.value {
                                            file_name = strip_control_chars(s.clone());
                                        }
                                    } else if name.eq_ignore_ascii_case("size")
                                        || name.eq_ignore_ascii_case("filesize")
                                    {
                                        match tag.value {
                                            TagValue::UInt32(v) => file_size = v as u64,
                                            TagValue::UInt64(v) => file_size = v,
                                            TagValue::UInt16(v) => file_size = v as u64,
                                            TagValue::UInt8(v) => file_size = v as u64,
                                            _ => {}
                                        }
                                    } else if name.eq_ignore_ascii_case("sources") {
                                        match tag.value {
                                            TagValue::UInt32(v) => source_count = v,
                                            TagValue::UInt16(v) => source_count = v as u32,
                                            TagValue::UInt8(v) => source_count = v as u32,
                                            _ => {}
                                        }
                                    } else if name.eq_ignore_ascii_case("port")
                                        || name.eq_ignore_ascii_case("sourceport")
                                    {
                                        entry_is_source = true;
                                        match tag.value {
                                            TagValue::UInt16(p) => tcp_port = p,
                                            TagValue::UInt32(p) => tcp_port = p as u16,
                                            _ => {}
                                        }
                                    } else if name.eq_ignore_ascii_case("ip")
                                        || name.eq_ignore_ascii_case("sourceip")
                                    {
                                        entry_is_source = true;
                                        if let TagValue::UInt32(ip_val) = tag.value {
                                            ip = ip_val.to_be_bytes();
                                        }
                                    } else if name.eq_ignore_ascii_case("sourceuport")
                                        || name.eq_ignore_ascii_case("udpport")
                                    {
                                        entry_is_source = true;
                                        match tag.value {
                                            TagValue::UInt16(p) => udp_port = p,
                                            TagValue::UInt32(p) => udp_port = p as u16,
                                            _ => {}
                                        }
                                    } else if name.eq_ignore_ascii_case("encryption") {
                                        entry_is_source = true;
                                        match tag.value {
                                            TagValue::UInt8(e) => encryption = e,
                                            TagValue::UInt16(e) => encryption = e as u8,
                                            TagValue::UInt32(e) => encryption = e as u8,
                                            _ => {}
                                        }
                                    }
                                }
                                _ => {}
                            }
                            if !entry_is_source {
                                route_kw_wire_tag(tag, &mut kept_tags, &mut ext);
                            }
                        }
                        Ok((None, _)) => {}
                        Err(_) => {
                            parse_ok = false;
                            break;
                        }
                    }
                }

                if !parse_ok {
                    break;
                }
                cursor = reader.pos();

                if entry_is_source {
                    is_source_res = true;
                    if source_entries.is_empty() {
                        source_entries.reserve(count);
                    }
                    source_entries.push(KadSourceWire {
                        kad_id: answer_hash,
                        ip,
                        udp_port,
                        tcp_port,
                        encryption,
                        buddy_id,
                    });
                } else {
                    if keyword_entries.is_empty() {
                        keyword_entries.reserve(count);
                    }
                    keyword_entries.push(KadKeywordEntryWire {
                        file_hash: answer_hash,
                        file_name,
                        file_size,
                        source_count,
                        tags: kept_tags,
                        aich_pub: None,
                        aich_votes: ext.aich_votes,
                        publish_info: ext.publish_info,
                    });
                }
            }

            if (parse_ok || !source_entries.is_empty() || !keyword_entries.is_empty())
                && cursor <= raw_bytes.len()
            {
                if is_source_res || !source_entries.is_empty() {
                    taglist_result = Some(KadMessage::SearchSourceRes(KadSearchSourceRes {
                        target_file_hash: target_hash,
                        sources: source_entries,
                    }));
                } else {
                    taglist_result = Some(KadMessage::SearchKeywordRes(KadSearchKeywordRes {
                        keyword_hash: target_hash,
                        entries: keyword_entries,
                    }));
                }
            }
        }
    }

    if let Some(msg) = taglist_result {
        return Ok(msg);
    }

    // Para paquetes Kad2 o paquetes con cabecera de 34 bytes o más, nunca se recurre a la
    // decodificación Kad1: los bytes 16..18 contienen bytes arbitrarios del hash de destino, no un recuento.
    if (raw_bytes.len() >= 34 || protocol == PR_KADEMLIA || protocol == PR_KADEMLIA_PACKED)
        && raw_bytes.len() >= 32
    {
        let mut target_hash = [0u8; 16];
        target_hash.copy_from_slice(&raw_bytes[16..32]);
        return Ok(KadMessage::SearchSourceRes(KadSearchSourceRes {
            target_file_hash: target_hash,
            sources: Vec::new(),
        }));
    }

    if payload.len() < 18 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadSearchSourceRes",
            Ed2kErrorKind::UnexpectedEof {
                needed: 18,
                available: payload.len(),
            },
        ));
    }
    let mut target_file_hash = [0u8; 16];
    payload.copy_to_slice(&mut target_file_hash);
    let count = payload.get_u16_le() as usize;

    if count > MAX_KAD_SEARCH_SOURCES {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            18,
            "KadSearchSourceRes::sources",
            Ed2kErrorKind::FrameTooLarge {
                size: count,
                limit: MAX_KAD_SEARCH_SOURCES,
            },
        ));
    }

    let needed_bytes = count * 25;
    if payload.len() < needed_bytes {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            18,
            "KadSearchSourceRes::sources",
            Ed2kErrorKind::UnexpectedEof {
                needed: needed_bytes,
                available: payload.len(),
            },
        ));
    }

    let mut sources = Vec::with_capacity(count);
    for _ in 0..count {
        let mut kad_id = [0u8; 16];
        payload.copy_to_slice(&mut kad_id);
        let mut raw_ip = [0u8; 4];
        payload.copy_to_slice(&mut raw_ip);
        let ip = [raw_ip[3], raw_ip[2], raw_ip[1], raw_ip[0]];
        let udp_port = payload.get_u16_le();
        let tcp_port = payload.get_u16_le();
        let encryption = payload.get_u8();
        sources.push(KadSourceWire {
            kad_id,
            ip,
            udp_port,
            tcp_port,
            encryption,
            buddy_id: None,
        });
    }

    Ok(KadMessage::SearchSourceRes(KadSearchSourceRes {
        target_file_hash,
        sources,
    }))
}

/// Decodifica una carga útil `OP_KADEMLIA2_PUBLISH_SOURCE_REQ`.
pub fn decode_publish_source_req(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 33 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadPublishSourceReq",
            Ed2kErrorKind::UnexpectedEof {
                needed: 33,
                available: payload.len(),
            },
        ));
    }

    // Se prueba primero el formato oficial de eMule: [target_hash 16] [kad_id 16] [tag_count 1] [tags...]
    if payload.len() >= 33 && payload[32] <= 30 {
        let mut target_file_hash = [0u8; 16];
        target_file_hash.copy_from_slice(&payload[..16]);
        let mut kad_id = [0u8; 16];
        kad_id.copy_from_slice(&payload[16..32]);
        let tag_count = payload[32];

        let mut ip = [0u8; 4];
        let mut udp_port = 0u16;
        let mut tcp_port = 0u16;
        let mut file_size = 0u64;
        let mut encryption = 0u8;
        let limits = Ed2kLimits::default();
        let mut reader = TagReader::new(payload, 33, protocol, Some(opcode));
        let mut parse_ok = true;

        for _ in 0..tag_count {
            match reader.read_tag(&limits) {
                Ok((Some(tag), _)) => match &tag.name {
                    TagName::Id(0xFD) | TagName::Id(TAG_SPECIAL_PORT) => match tag.value {
                        TagValue::UInt16(p) => tcp_port = p,
                        TagValue::UInt32(p) => tcp_port = p as u16,
                        _ => {}
                    },
                    TagName::Id(0xFC) => match tag.value {
                        TagValue::UInt16(p) => udp_port = p,
                        TagValue::UInt32(p) => udp_port = p as u16,
                        _ => {}
                    },
                    TagName::Id(TAG_SPECIAL_FILESIZE) => match tag.value {
                        TagValue::UInt32(v) => file_size = v as u64,
                        TagValue::UInt64(v) => file_size = v,
                        TagValue::UInt16(v) => file_size = v as u64,
                        TagValue::UInt8(v) => file_size = v as u64,
                        _ => {}
                    },
                    TagName::Id(0xFE) => {
                        if let TagValue::UInt32(ip_val) = tag.value {
                            ip = ip_val.to_be_bytes();
                        }
                    }
                    TagName::Id(0xF3) => match tag.value {
                        TagValue::UInt8(e) => encryption = e,
                        TagValue::UInt16(e) => encryption = e as u8,
                        TagValue::UInt32(e) => encryption = e as u8,
                        _ => {}
                    },
                    TagName::Text(name) => {
                        let lower = name.to_lowercase();
                        if lower == "port" || lower == "sourceport" {
                            match tag.value {
                                TagValue::UInt16(p) => tcp_port = p,
                                TagValue::UInt32(p) => tcp_port = p as u16,
                                _ => {}
                            }
                        } else if lower == "sourceuport" || lower == "udpport" {
                            match tag.value {
                                TagValue::UInt16(p) => udp_port = p,
                                TagValue::UInt32(p) => udp_port = p as u16,
                                _ => {}
                            }
                        } else if lower == "size" || lower == "filesize" {
                            match tag.value {
                                TagValue::UInt32(v) => file_size = v as u64,
                                TagValue::UInt64(v) => file_size = v,
                                _ => {}
                            }
                        } else if lower == "ip" || lower == "sourceip" {
                            if let TagValue::UInt32(ip_val) = tag.value {
                                ip = ip_val.to_be_bytes();
                            }
                        } else if lower == "encryption" {
                            match tag.value {
                                TagValue::UInt8(e) => encryption = e,
                                TagValue::UInt16(e) => encryption = e as u8,
                                TagValue::UInt32(e) => encryption = e as u8,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                },
                Ok((None, _)) => {}
                Err(_) => {
                    parse_ok = false;
                    break;
                }
            }
        }

        if parse_ok {
            let contact = KadContactWire {
                kad_id,
                ip,
                udp_port,
                tcp_port,
                version: 2,
            };
            return Ok(KadMessage::PublishSourceReq(KadPublishSourceReq {
                target_file_hash,
                contact,
                file_size,
                encryption,
            }));
        }
    }

    // Reserva: formato binario plano [target_hash 16] [kad_id 16] [ip 4] [udp_port 2] [tcp_port 2] [version 1] [file_size 8]
    if payload.len() < 49 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadPublishSourceReq",
            Ed2kErrorKind::UnexpectedEof {
                needed: 49,
                available: payload.len(),
            },
        ));
    }
    let mut target_file_hash = [0u8; 16];
    payload.copy_to_slice(&mut target_file_hash);

    let mut kad_id = [0u8; 16];
    payload.copy_to_slice(&mut kad_id);
    let mut raw_ip = [0u8; 4];
    payload.copy_to_slice(&mut raw_ip);
    let ip = [raw_ip[3], raw_ip[2], raw_ip[1], raw_ip[0]];
    let udp_port = payload.get_u16_le();
    let tcp_port = payload.get_u16_le();
    let version = payload.get_u8();
    let file_size = payload.get_u64_le();

    let contact = KadContactWire {
        kad_id,
        ip,
        udp_port,
        tcp_port,
        version,
    };

    Ok(KadMessage::PublishSourceReq(KadPublishSourceReq {
        target_file_hash,
        contact,
        file_size,
        // El formato plano histórico no lleva el byte de opciones.
        encryption: 0,
    }))
}

/// Decodifica una carga útil `OP_KADEMLIA2_PUBLISH_SOURCE_RES`.
pub fn decode_publish_source_res(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 17 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadPublishSourceRes",
            Ed2kErrorKind::UnexpectedEof {
                needed: 17,
                available: payload.len(),
            },
        ));
    }
    let mut target_file_hash = [0u8; 16];
    payload.copy_to_slice(&mut target_file_hash);
    let status = payload.get_u8();
    // eMule `Process_KADEMLIA2_PUBLISH_RES`: tras el cuerpo de 17 bytes puede seguir un
    // byte de opciones final opcional; el bit 0 solicita de vuelta un
    // datagrama `KADEMLIA2_PUBLISH_RES_ACK` («para uso futuro»).
    let request_ack = payload.first().is_some_and(|options| options & 0x01 != 0);
    Ok(KadMessage::PublishSourceRes(KadPublishSourceRes {
        target_file_hash,
        status,
        request_ack,
    }))
}

/// Decodifica una carga útil `OP_KADEMLIA2_SEARCH_KEYWORD_REQ`.
pub fn decode_search_keyword_req(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 18 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadSearchKeywordReq",
            Ed2kErrorKind::UnexpectedEof {
                needed: 18,
                available: payload.len(),
            },
        ));
    }
    let mut keyword_hash = [0u8; 16];
    payload.copy_to_slice(&mut keyword_hash);
    // eMule `Process_KADEMLIA2_SEARCH_KEY_REQ` (`KademliaUDPListener.cpp:1057`):
    // el bit 15 de start_pos marca un árbol de expresión de búsqueda restrictiva; los
    // bits restantes son el desplazamiento de paginación. Los bytes finales son la
    // expresión `SSearchTerm` serializada (se conserva en bruto para el llamador).
    let raw_start = payload.get_u16_le();
    let restrictive = (raw_start & 0x8000) != 0;
    let start_pos = raw_start & 0x7FFF;
    let search_expression = if restrictive && !payload.is_empty() {
        Some(payload.to_vec())
    } else {
        None
    };
    Ok(KadMessage::SearchKeywordReq(KadSearchKeywordReq {
        keyword_hash,
        restrictive,
        start_pos,
        search_expression,
    }))
}

/// Decodifica una carga útil `OP_KADEMLIA2_SEARCH_KEYWORD_RES_LEGACY`.
pub fn decode_search_keyword_res_legacy(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 18 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadSearchKeywordResLegacy",
            Ed2kErrorKind::UnexpectedEof {
                needed: 18,
                available: payload.len(),
            },
        ));
    }
    let mut keyword_hash = [0u8; 16];
    payload.copy_to_slice(&mut keyword_hash);
    let count = (payload.get_u16_le() as usize).min(MAX_KAD_SEARCH_KEYWORDS);

    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        if payload.len() < 16 + 2 + 8 + 4 {
            break;
        }
        let mut file_hash = [0u8; 16];
        payload.copy_to_slice(&mut file_hash);
        let name_len = payload.get_u16_le() as usize;
        if payload.len() < name_len + 8 + 4 {
            break;
        }
        let name_bytes = payload.copy_to_bytes(name_len);
        let capped_len = name_bytes.len().min(255);
        let file_name: String = String::from_utf8_lossy(&name_bytes[..capped_len])
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        let file_size = payload.get_u64_le();
        let source_count = payload.get_u32_le();
        entries.push(KadKeywordEntryWire {
            file_hash,
            file_name,
            file_size,
            source_count,
            tags: Vec::new(),
            aich_pub: None,
            aich_votes: Vec::new(),
            publish_info: None,
        });
    }

    Ok(KadMessage::SearchKeywordRes(KadSearchKeywordRes {
        keyword_hash,
        entries,
    }))
}

/// Decodifica una carga útil `OP_KADEMLIA2_PUBLISH_KEYWORD_REQ`.
pub fn decode_publish_keyword_req(
    protocol: u8,
    opcode: u8,
    payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 18 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadPublishKeywordReq",
            Ed2kErrorKind::UnexpectedEof {
                needed: 18,
                available: payload.len(),
            },
        ));
    }
    let mut keyword_hash = [0u8; 16];
    keyword_hash.copy_from_slice(&payload[..16]);
    let count =
        (u16::from_le_bytes([payload[16], payload[17]]) as usize).min(MAX_KAD_SEARCH_KEYWORDS);
    let mut cursor = 18;

    let mut entries = Vec::with_capacity(count);
    let limits = Ed2kLimits::default();

    for _ in 0..count {
        if cursor + 16 > payload.len() {
            break;
        }
        let mut file_hash = [0u8; 16];
        file_hash.copy_from_slice(&payload[cursor..cursor + 16]);
        cursor += 16;

        if cursor >= payload.len() {
            break;
        }

        // Comprueba si el siguiente byte es tag_count (formato de lista de etiquetas de eMule)
        let tag_count = payload[cursor];
        if tag_count <= 30 && cursor + 1 + (tag_count as usize) <= payload.len() {
            cursor += 1;
            let mut file_name = String::new();
            let mut file_size = 0u64;
            let mut source_count = 1u32;
            let mut kept_tags: Vec<Ed2kTag> = Vec::new();
            let mut ext = KwExtractedTags::default();
            let mut reader = TagReader::new(payload, cursor, protocol, Some(opcode));
            let mut parse_ok = true;

            for _ in 0..tag_count {
                match reader.read_tag(&limits) {
                    Ok((Some(tag), _)) => {
                        match &tag.name {
                            TagName::Id(TAG_SPECIAL_NAME) => {
                                if let TagValue::String(s) = tag.value {
                                    file_name = strip_control_chars(s);
                                }
                                continue;
                            }
                            TagName::Id(TAG_SPECIAL_FILESIZE) => {
                                match tag.value {
                                    TagValue::UInt32(v) => file_size = v as u64,
                                    TagValue::UInt64(v) => file_size = v,
                                    TagValue::UInt16(v) => file_size = v as u64,
                                    TagValue::UInt8(v) => file_size = v as u64,
                                    _ => {}
                                }
                                continue;
                            }
                            TagName::Id(0x15) => match tag.value {
                                TagValue::UInt32(v) => source_count = v,
                                TagValue::UInt16(v) => source_count = v as u32,
                                TagValue::UInt8(v) => source_count = v as u32,
                                _ => {}
                            },
                            TagName::Text(name) => {
                                if name.eq_ignore_ascii_case("name")
                                    || name.eq_ignore_ascii_case("filename")
                                {
                                    if let TagValue::String(s) = &tag.value {
                                        file_name = strip_control_chars(s.clone());
                                    }
                                } else if name.eq_ignore_ascii_case("size")
                                    || name.eq_ignore_ascii_case("filesize")
                                {
                                    match tag.value {
                                        TagValue::UInt32(v) => file_size = v as u64,
                                        TagValue::UInt64(v) => file_size = v,
                                        _ => {}
                                    }
                                } else if name.eq_ignore_ascii_case("sources") {
                                    if let TagValue::UInt32(v) = tag.value {
                                        source_count = v;
                                    }
                                }
                            }
                            _ => {}
                        }
                        route_kw_wire_tag(tag, &mut kept_tags, &mut ext);
                    }
                    Ok((None, _)) => {}
                    Err(_) => {
                        parse_ok = false;
                        break;
                    }
                }
            }

            if parse_ok {
                cursor = reader.pos();
                entries.push(KadKeywordEntryWire {
                    file_hash,
                    file_name,
                    file_size,
                    source_count,
                    tags: kept_tags,
                    aich_pub: ext.aich_pub,
                    aich_votes: Vec::new(),
                    publish_info: None,
                });
                continue;
            }
        }

        // Reserva: formato binario plano [name_len u16] [name_bytes] [file_size u64] [source_count u32]
        if cursor + 2 > payload.len() {
            break;
        }
        let name_len = u16::from_le_bytes([payload[cursor], payload[cursor + 1]]) as usize;
        cursor += 2;
        if cursor + name_len + 8 + 4 > payload.len() {
            break;
        }
        let name_bytes = &payload[cursor..cursor + name_len];
        cursor += name_len;
        let capped_len = name_bytes.len().min(255);
        let file_name: String = String::from_utf8_lossy(&name_bytes[..capped_len])
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        let mut fs_bytes = [0u8; 8];
        fs_bytes.copy_from_slice(&payload[cursor..cursor + 8]);
        let file_size = u64::from_le_bytes(fs_bytes);
        cursor += 8;
        let mut sc_bytes = [0u8; 4];
        sc_bytes.copy_from_slice(&payload[cursor..cursor + 4]);
        let source_count = u32::from_le_bytes(sc_bytes);
        cursor += 4;

        entries.push(KadKeywordEntryWire {
            file_hash,
            file_name,
            file_size,
            source_count,
            tags: Vec::new(),
            aich_pub: None,
            aich_votes: Vec::new(),
            publish_info: None,
        });
    }

    Ok(KadMessage::PublishKeywordReq(KadPublishKeywordReq {
        keyword_hash,
        entries,
    }))
}

/// Decodifica una carga útil `OP_KADEMLIA2_PUBLISH_KEYWORD_RES`.
pub fn decode_publish_keyword_res(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 17 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadPublishKeywordRes",
            Ed2kErrorKind::UnexpectedEof {
                needed: 17,
                available: payload.len(),
            },
        ));
    }
    let mut keyword_hash = [0u8; 16];
    payload.copy_to_slice(&mut keyword_hash);
    let status = payload.get_u8();
    Ok(KadMessage::PublishKeywordRes(KadPublishKeywordRes {
        keyword_hash,
        status,
    }))
}

// ---------------------------------------------------------------------------
// Notas Kad (comentarios / valoraciones de archivos)
// ---------------------------------------------------------------------------

/// Lee una lista acotada de etiquetas de notas (`tag_count:u8` y después las etiquetas),
/// conservando tanto las etiquetas tipadas como las etiquetas sin procesar desconocidas: los datos
/// de notas no son confiables y son solo para visualización (eMule `CDataIO::ReadTagList` con semántica `bOptACP`).
fn read_note_taglist(
    raw: &[u8],
    mut cursor: usize,
    protocol: u8,
    opcode: u8,
) -> Result<
    (
        Vec<crate::ed2k::tags::Ed2kTag>,
        Vec<crate::ed2k::tags::RawTag>,
        usize,
    ),
    Ed2kParseError,
> {
    if cursor >= raw.len() {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            cursor,
            "note_tag_count",
            Ed2kErrorKind::UnexpectedEof {
                needed: cursor + 1,
                available: raw.len(),
            },
        ));
    }
    let tag_count = raw[cursor] as usize;
    cursor += 1;
    if tag_count > MAX_NOTE_TAG_COUNT {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            cursor - 1,
            "note_tag_count",
            Ed2kErrorKind::MalformedField {
                message: format!("el recuento de etiquetas de nota {tag_count} excede {MAX_NOTE_TAG_COUNT}"),
            },
        ));
    }
    let limits = Ed2kLimits::default();
    let mut reader = TagReader::new(raw, cursor, protocol, Some(opcode));
    let mut tags = Vec::with_capacity(tag_count);
    let mut unknown_tags = Vec::new();
    for _ in 0..tag_count {
        match reader.read_tag(&limits) {
            Ok((Some(tag), _)) => tags.push(tag),
            Ok((None, Some(raw_tag))) => unknown_tags.push(raw_tag),
            Ok((None, None)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok((tags, unknown_tags, reader.pos()))
}

/// Decodifica un bloque persistido de lista de etiquetas de notas (`[tag_count:u8][tags]`), el
/// fragmento exacto que consume `read_note_taglist`. Devuelve `None` ante datos malformados;
/// se usa para rehidratar el índice de notas desde el almacenamiento.
pub fn decode_note_tags_blob(
    blob: &[u8],
) -> Option<(
    Vec<crate::ed2k::tags::Ed2kTag>,
    Vec<crate::ed2k::tags::RawTag>,
)> {
    if blob.is_empty() || blob.len() > 64 * 1024 {
        return None;
    }
    read_note_taglist(blob, 0, PR_KADEMLIA, KADEMLIA2_PUBLISH_NOTES_REQ)
        .ok()
        .map(|(tags, unknown, _)| (tags, unknown))
}

/// Decodifica una carga útil `KADEMLIA2_SEARCH_NOTES_REQ` (0x35):
/// `[target_file_hash:16][file_size:u64]`
/// (eMule `Process_KADEMLIA2_SEARCH_NOTES_REQ`).
pub fn decode_search_notes_req(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 24 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadSearchNotesReq",
            Ed2kErrorKind::UnexpectedEof {
                needed: 24,
                available: payload.len(),
            },
        ));
    }
    let mut target_file_hash = [0u8; 16];
    payload.copy_to_slice(&mut target_file_hash);
    let file_size = payload.get_u64_le();
    Ok(KadMessage::SearchNotesReq(KadSearchNotesReq {
        target_file_hash,
        file_size,
    }))
}

/// Decodifica una carga útil `KADEMLIA2_PUBLISH_NOTES_REQ` (0x45):
/// `[target_file_hash:16][source_id:16][tag_count:u8][tags]`
/// (eMule `Process_KADEMLIA2_PUBLISH_NOTES_REQ`).
pub fn decode_publish_notes_req(
    protocol: u8,
    opcode: u8,
    mut payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    if payload.len() < 33 {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            2,
            "KadPublishNotesReq",
            Ed2kErrorKind::UnexpectedEof {
                needed: 33,
                available: payload.len(),
            },
        ));
    }
    let mut target_file_hash = [0u8; 16];
    target_file_hash.copy_from_slice(&payload[..16]);
    payload.advance(16);
    let mut source_id = [0u8; 16];
    source_id.copy_from_slice(&payload[..16]);

    let (tags, unknown_tags, _) = read_note_taglist(payload, 16, protocol, opcode)?;
    Ok(KadMessage::PublishNotesReq(KadPublishNotesReq {
        target_file_hash,
        source_id,
        tags,
        unknown_tags,
    }))
}

/// Decodifica una carga útil de respuesta de búsqueda de notas. Existen dos formas en el cable:
///
/// - `KADEMLIA2_SEARCH_RES` (0x3B): `[sender_id:16][target:16][count:u16]`
///   y después `count` × `[source_id:16][tag_count:u8][tags]` — la envía eMule
///   `CIndexed::SendValidNoteResult` incluso para búsquedas de notas Kad2.
/// - `KADEMLIA_SEARCH_NOTES_RES` (0x3A, Kad1 heredado): `[target:16][count:u16]`
///   y después la misma lista de entradas (sin id de emisor).
pub fn decode_search_notes_res(
    protocol: u8,
    opcode: u8,
    payload: &[u8],
) -> Result<KadMessage, Ed2kParseError> {
    // Tamaño de cabecera: 0x3B lleva sender_id (34 bytes); 0x3A no (18 bytes).
    let (sender_id, hdr) = if opcode == KADEMLIA2_SEARCH_RES {
        if payload.len() < 34 {
            return Err(Ed2kParseError::new(
                protocol,
                Some(opcode),
                2,
                "KadSearchNotesRes",
                Ed2kErrorKind::UnexpectedEof {
                    needed: 34,
                    available: payload.len(),
                },
            ));
        }
        let mut s = [0u8; 16];
        s.copy_from_slice(&payload[..16]);
        (s, 34usize)
    } else {
        if payload.len() < 18 {
            return Err(Ed2kParseError::new(
                protocol,
                Some(opcode),
                2,
                "KadSearchNotesRes",
                Ed2kErrorKind::UnexpectedEof {
                    needed: 18,
                    available: payload.len(),
                },
            ));
        }
        ([0u8; 16], 18usize)
    };

    let mut target_file_hash = [0u8; 16];
    target_file_hash.copy_from_slice(&payload[hdr - 18..hdr - 2]);
    let count = u16::from_le_bytes([payload[hdr - 2], payload[hdr - 1]]) as usize;
    if count > MAX_NOTE_SEARCH_RESULTS {
        return Err(Ed2kParseError::new(
            protocol,
            Some(opcode),
            hdr,
            "KadSearchNotesRes::count",
            Ed2kErrorKind::MalformedField {
                message: format!("el recuento de resultados de notas {count} excede {MAX_NOTE_SEARCH_RESULTS}"),
            },
        ));
    }

    let mut cursor = hdr;
    let mut notes = Vec::with_capacity(count.min(16));
    for _ in 0..count {
        if cursor + 17 > payload.len() {
            return Err(Ed2kParseError::new(
                protocol,
                Some(opcode),
                cursor,
                "KadSearchNotesRes::entry",
                Ed2kErrorKind::UnexpectedEof {
                    needed: cursor + 17,
                    available: payload.len(),
                },
            ));
        }
        let mut source_id = [0u8; 16];
        source_id.copy_from_slice(&payload[cursor..cursor + 16]);
        cursor += 16;
        let (tags, unknown_tags, next) = read_note_taglist(payload, cursor, protocol, opcode)?;
        cursor = next;
        notes.push(KadNoteWire {
            source_id,
            tags,
            unknown_tags,
        });
    }

    Ok(KadMessage::SearchNotesRes(KadSearchNotesRes {
        sender_id,
        target_file_hash,
        notes,
    }))
}
