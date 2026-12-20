// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Codificación y decodificación acotadas para paquetes UDP de Kad (Ping, Pong, Hello, HelloAnswer, Bootstrap, Req/Res).

pub use super::decoder::KadDecoder;
pub use super::encoder::KadEncoder;
pub use super::opcodes::*;
pub use super::types::*;

use crate::ed2k::Ed2kParseError;
use bytes::Bytes;

/// Fachada de códec unificada que mantiene la compatibilidad completa con versiones anteriores.
pub struct KadCodec;

impl KadCodec {
    /// Decodifica un paquete UDP en bruto en un `KadMessage`.
    #[inline]
    pub fn decode(raw: &[u8]) -> Result<KadMessage, Ed2kParseError> {
        KadDecoder::decode(raw)
    }

    /// Codifica un paquete de petición `KadPing`.
    #[inline]
    pub fn encode_ping(kad_id: &KadIdBytes, udp_port: u16) -> Bytes {
        KadEncoder::encode_ping(kad_id, udp_port)
    }

    /// Codifica un paquete de respuesta `KadPong`.
    #[inline]
    pub fn encode_pong(client_port: u16) -> Bytes {
        KadEncoder::encode_pong(client_port)
    }

    /// Codifica un paquete de petición Kad2 Hello.
    ///
    /// `misc_options`: byte `KADMISCOPTIONS` de eMule (bit 0 = UDP tras cortafuegos,
    /// bit 1 = TCP tras cortafuegos, bit 2 = solicitar `HELLO_RES_ACK`) — se envía solo para
    /// Kad >= 8; pasar `None` para omitirlo.
    #[inline]
    pub fn encode_hello_req(
        kad_id: &KadIdBytes,
        udp_port: u16,
        version: u8,
        tcp_port: u16,
        misc_options: Option<u8>,
    ) -> Bytes {
        KadEncoder::encode_hello_req(kad_id, udp_port, version, tcp_port, misc_options)
    }

    /// Codifica un paquete de respuesta Kad2 Hello (mismo diseño que la solicitud).
    #[inline]
    pub fn encode_hello_res(
        kad_id: &KadIdBytes,
        udp_port: u16,
        version: u8,
        tcp_port: u16,
        misc_options: Option<u8>,
    ) -> Bytes {
        KadEncoder::encode_hello_res(kad_id, udp_port, version, tcp_port, misc_options)
    }

    /// Codifica un `KADEMLIA2_HELLO_RES_ACK` (0x22): `[kadID 16][tag_count u8][tags]`.
    #[inline]
    pub fn encode_hello_res_ack(kad_id: &KadIdBytes) -> Bytes {
        KadEncoder::encode_hello_res_ack(kad_id)
    }

    /// Codifica un `KADEMLIA_FIREWALLED_REQ` (0x50): `[tcp_port u16 LE]`
    /// (forma heredada para contactos anteriores a la versión 7 de Kad).
    #[inline]
    pub fn encode_firewalled_req(tcp_port: u16) -> Bytes {
        KadEncoder::encode_firewalled_req(tcp_port)
    }

    /// Codifica un `KADEMLIA_FIREWALLED2_REQ` (0x53):
    /// `[tcp_port u16][user_hash 16][connect_options u8]` (Kad ≥ 7).
    #[inline]
    pub fn encode_firewalled2_req(
        tcp_port: u16,
        user_hash: &[u8; 16],
        connect_options: u8,
    ) -> Bytes {
        KadEncoder::encode_firewalled2_req(tcp_port, user_hash, connect_options)
    }

    /// Codifica un `KADEMLIA_FIREWALLED_RES` (0x58): `[ip u32 LE]`.
    #[inline]
    pub fn encode_firewalled_res(ip: u32) -> Bytes {
        KadEncoder::encode_firewalled_res(ip)
    }

    /// Codifica un paquete de petición Kad2 Bootstrap (0x01).
    #[inline]
    pub fn encode_bootstrap_req(kad_id: &KadIdBytes, udp_port: u16) -> Bytes {
        KadEncoder::encode_bootstrap_req(kad_id, udp_port)
    }

    /// Codifica un paquete de respuesta Kad2 Bootstrap (0x09) con una lista de contactos.
    ///
    /// `tcp_port` es el puerto **TCP** eD2K del respondedor (eMule
    /// `thePrefs.GetPort()` en la cabecera de la respuesta).
    #[inline]
    pub fn encode_bootstrap_res(
        bootstrap_id: &KadIdBytes,
        tcp_port: u16,
        version: u8,
        contacts: &[KadContactWire],
    ) -> Bytes {
        KadEncoder::encode_bootstrap_res(bootstrap_id, tcp_port, version, contacts)
    }

    /// Codifica un paquete de petición Kad2 Find Node.
    #[inline]
    pub fn encode_find_node_req(target_id: &KadIdBytes, receiver_id: &KadIdBytes) -> Bytes {
        KadEncoder::encode_find_node_req(target_id, receiver_id)
    }

    /// Codifica un paquete de respuesta Kad2 Find Node (0x29).
    #[inline]
    pub fn encode_find_node_res(target_id: &KadIdBytes, contacts: &[KadContactWire]) -> Bytes {
        KadEncoder::encode_find_node_res(target_id, contacts)
    }

    /// Codifica un paquete de petición Kad2 Search Source (0x34).
    /// Formato oficial: [target_file_hash 16] [start_pos u16] [file_size u64]
    #[inline]
    pub fn encode_search_source_req(
        target_file_hash: &KadIdBytes,
        start_pos: u16,
        file_size: u64,
    ) -> Bytes {
        KadEncoder::encode_search_source_req(target_file_hash, start_pos, file_size)
    }

    /// Codifica un paquete de respuesta Kad2 Search Source (0x3B, respuesta de búsqueda unificada).
    #[inline]
    pub fn encode_search_source_res(
        target_file_hash: &KadIdBytes,
        sources: &[KadSourceWire],
    ) -> Bytes {
        KadEncoder::encode_search_source_res(target_file_hash, sources)
    }

    /// Divide una respuesta de búsqueda de fuentes en datagramas `KADEMLIA2_SEARCH_RES`
    /// consecutivos, cada uno por debajo de `UDP_KAD_MAXFRAGMENT`
    /// (eMule `CIndexed::SendValidSourceResult`, `Indexed.cpp:688`).
    #[inline]
    pub fn encode_search_source_res_fragmented(
        target_file_hash: &KadIdBytes,
        sources: &[KadSourceWire],
    ) -> Vec<Bytes> {
        KadEncoder::encode_search_source_res_fragmented(target_file_hash, sources)
    }

    /// Codifica un paquete de petición Kad2 Publish Source (0x44).
    #[inline]
    pub fn encode_publish_source_req(
        target_file_hash: &KadIdBytes,
        contact: &KadContactWire,
        file_size: u64,
        connect_options: u8,
    ) -> Bytes {
        KadEncoder::encode_publish_source_req(target_file_hash, contact, file_size, connect_options)
    }

    /// Codifica un paquete de respuesta Kad2 Publish Source (0x4B, respuesta de publicación unificada).
    #[inline]
    pub fn encode_publish_source_res(target_file_hash: &KadIdBytes, status: u8) -> Bytes {
        KadEncoder::encode_publish_source_res(target_file_hash, status)
    }

    /// Codifica un paquete de petición Kad2 Search Keyword (0x33):
    /// `[keyword_hash 16][start_pos u16]`; `start_pos` lleva el indicador `0x8000`
    /// de búsqueda restrictiva.
    #[inline]
    pub fn encode_search_keyword_req(keyword_hash: &KadIdBytes, start_pos: u16) -> Bytes {
        KadEncoder::encode_search_keyword_req(keyword_hash, start_pos)
    }

    /// Codifica un paquete de respuesta Kad2 Search Keyword (0x3B, respuesta de búsqueda unificada).
    #[inline]
    pub fn encode_search_keyword_res(
        keyword_hash: &KadIdBytes,
        entries: &[KadKeywordEntryWire],
    ) -> Bytes {
        KadEncoder::encode_search_keyword_res(keyword_hash, entries)
    }

    /// Divide una respuesta de búsqueda por palabra clave en datagramas `KADEMLIA2_SEARCH_RES`
    /// consecutivos, cada uno por debajo de `UDP_KAD_MAXFRAGMENT`
    /// (eMule `CIndexed::SendValidKeywordResult`, `Indexed.cpp:601`).
    #[inline]
    pub fn encode_search_keyword_res_fragmented(
        keyword_hash: &KadIdBytes,
        entries: &[KadKeywordEntryWire],
    ) -> Vec<Bytes> {
        KadEncoder::encode_search_keyword_res_fragmented(keyword_hash, entries)
    }

    /// Codifica un paquete de petición Kad2 Publish Keyword (0x43).
    #[inline]
    pub fn encode_publish_keyword_req(
        keyword_hash: &KadIdBytes,
        entries: &[KadKeywordEntryWire],
    ) -> Bytes {
        KadEncoder::encode_publish_keyword_req(keyword_hash, entries)
    }

    /// Codifica un paquete de respuesta Kad2 Publish Keyword (0x4B, respuesta de publicación unificada).
    #[inline]
    pub fn encode_publish_keyword_res(keyword_hash: &KadIdBytes, status: u8) -> Bytes {
        KadEncoder::encode_publish_keyword_res(keyword_hash, status)
    }

    /// Codifica un paquete de prueba `KADEMLIA2_FIREWALLUDP` (0x62).
    #[inline]
    pub fn encode_firewall_udp(error_code: u8, udp_port: u16) -> Bytes {
        KadEncoder::encode_firewall_udp(error_code, udp_port)
    }

    /// Codifica un paquete `KADEMLIA_FINDBUDDY_REQ` (0x51).
    #[inline]
    pub fn encode_findbuddy_req(
        buddy_id: &KadIdBytes,
        user_id: &KadIdBytes,
        tcp_port: u16,
    ) -> Bytes {
        KadEncoder::encode_findbuddy_req(buddy_id, user_id, tcp_port)
    }

    /// Codifica un paquete `KADEMLIA_FINDBUDDY_RES` (0x5A).
    #[inline]
    pub fn encode_findbuddy_res(
        buddy_id: &KadIdBytes,
        client_id: &KadIdBytes,
        tcp_port: u16,
        connect_options: u8,
    ) -> Bytes {
        KadEncoder::encode_findbuddy_res(buddy_id, client_id, tcp_port, connect_options)
    }

    /// Codifica un paquete `KADEMLIA_CALLBACK_REQ` (0x52).
    #[inline]
    pub fn encode_callback_req(
        buddy_id: &KadIdBytes,
        file_id: &KadIdBytes,
        tcp_port: u16,
    ) -> Bytes {
        KadEncoder::encode_callback_req(buddy_id, file_id, tcp_port)
    }

    /// Codifica un paquete `KADEMLIA2_SEARCH_NOTES_REQ` (0x35).
    #[inline]
    pub fn encode_search_notes_req(target_file_hash: &KadIdBytes, file_size: u64) -> Bytes {
        super::encoder::encode_search_notes_req_payload(target_file_hash, file_size)
    }

    /// Codifica una respuesta de búsqueda de notas (forma unificada 0x3B).
    #[inline]
    pub fn encode_search_notes_res(
        sender_id: &KadIdBytes,
        target_file_hash: &KadIdBytes,
        notes: &[KadNoteWire],
    ) -> Option<Bytes> {
        super::encoder::encode_search_notes_res(sender_id, target_file_hash, notes)
    }

    /// Codifica un paquete `KADEMLIA2_PUBLISH_NOTES_REQ` (0x45).
    #[inline]
    pub fn encode_publish_notes_req(
        target_file_hash: &KadIdBytes,
        source_id: &KadIdBytes,
        tags: &[crate::ed2k::tags::Ed2kTag],
    ) -> Option<Bytes> {
        super::encoder::encode_publish_notes_req(target_file_hash, source_id, tags)
    }

    /// Codifica una respuesta de notas `KADEMLIA2_PUBLISH_RES` (0x4B).
    #[inline]
    pub fn encode_publish_notes_res(target_file_hash: &KadIdBytes, load: u8) -> Bytes {
        super::encoder::encode_publish_notes_res(target_file_hash, load)
    }

    /// Vuelve a decodificar una carga útil de datagrama en bruto como respuesta de búsqueda de notas:
    /// se usa cuando el contexto de transacción pendiente indica que la respuesta `0x3B` pertenece a
    /// una búsqueda de notas (el decodificador genérico no puede distinguirla de una
    /// respuesta de palabras clave solo por su contenido).
    #[inline]
    pub fn decode_search_notes_res(
        protocol: u8,
        opcode: u8,
        payload: &[u8],
    ) -> Result<KadMessage, Ed2kParseError> {
        super::decoder::decode_search_notes_res(protocol, opcode, payload)
    }
}
