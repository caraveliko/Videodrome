// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Descifrado de datagramas UDP eD2K/Kad ofuscados (eMule
//! `CEncryptedDatagramSocket::DecryptReceivedClient`, EncryptedDatagramSocket.cpp).
//!
//! eMule cifra ciertas respuestas UDP de Kad — en particular las respuestas
//! `KADEMLIA2_FIREWALLUDP` — con un flujo RC4 cuya clave es
//! `MD5(receiver_verify_key:u32 LE || random_key_part:u16 LE)`.
//! Disposición en red (todos los bytes a partir del desplazamiento 3 están cifrados con RC4):
//!
//! ```text
//! [0]     byte de protocolo semialeatorio (no es un protocolo Kad válido)
//! [1..2]  parte aleatoria de la clave (u16 LE, alimenta la clave)
//! [3..6]  u32 mágico = MAGICVALUE_UDP_SYNC_CLIENT (0x395F2EC1)
//! [7]     byte de longitud de relleno (4 bits bajos; actualmente 0)
//! [8+p..] dwReceiverKey:u32 + dwSenderKey:u32 + carga útil (paquete Kad en texto plano)
//! ```

use crate::ed2k::obfuscation::WireObfuscationCipher;
use md5::{Digest, Md5};

/// eMule `MAGICVALUE_UDP_SYNC_CLIENT`: valor mágico de validación en datagramas UDP cifrados entre clientes.
pub const MAGICVALUE_UDP_SYNC_CLIENT: u32 = 0x395F_2EC1;

/// Tamaño mínimo de un datagrama UDP cifrado válido: proto(1) + randkey(2) + magic(4) + padbyte(1) + keys(8) + >=1 payload.
const MIN_ENCRYPTED_UDP_LEN: usize = 17;
/// Tamaño máximo de relleno (4 bits bajos) + 8 bytes de claves (`receiver_key` + `sender_key`).
const MAX_PAD_AND_KEYS_LEN: usize = 15 + 8;

/// Resultado de un descifrado correcto de datagrama UDP de Kad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecryptedKadUdp {
    /// Paquete de cable descifrado (`proto + opcode + payload`), listo para `KadCodec::decode`.
    pub payload: Vec<u8>,
    /// `dwReceiverKey` transportada en el datagrama (debe coincidir con la clave de verificación usada).
    pub receiver_key: u32,
    /// `dwSenderKey` transportada en el datagrama.
    pub sender_key: u32,
}

/// Intenta descifrar `buf` como un datagrama UDP de Kad cifrado utilizando `receiver_verify_key`.
///
/// Valida primero el prefijo de 5 bytes (`magic` + `pad_len`) en la pila para descartar ruido UDP
/// o claves incorrectas con cero asignaciones en el heap y sin descifrar el resto del paquete.
pub fn decrypt_kad_udp_packet(buf: &[u8], receiver_verify_key: u32) -> Option<DecryptedKadUdp> {
    if buf.len() < MIN_ENCRYPTED_UDP_LEN || receiver_verify_key == 0 {
        return None;
    }
    let random_key_part = u16::from_le_bytes([buf[1], buf[2]]);

    let mut key_data = [0u8; 6];
    key_data[..4].copy_from_slice(&receiver_verify_key.to_le_bytes());
    key_data[4..6].copy_from_slice(&random_key_part.to_le_bytes());
    let md5_key: [u8; 16] = Md5::digest(key_data).into();
    // Ofuscación de cable de eMule (bSkipDiscard=true) → sin descarte de 1024 bytes.
    let mut cipher = WireObfuscationCipher::new(&md5_key, true);

    // Descifrar únicamente los primeros 5 bytes en pila (`magic` + `pad_len`) antes de asignar nada.
    let mut prefix = [0u8; 5];
    prefix.copy_from_slice(&buf[3..8]);
    cipher.process(&mut prefix);

    let magic = u32::from_le_bytes([prefix[0], prefix[1], prefix[2], prefix[3]]);
    if magic != MAGICVALUE_UDP_SYNC_CLIENT {
        return None;
    }

    let pad_len = (prefix[4] & 0x0F) as usize;
    let keys_end = 8 + pad_len + 8;
    if buf.len() < keys_end {
        return None;
    }

    // Descifrar relleno + `receiver_key` + `sender_key` en un búfer fijo de pila (máx. 23 bytes).
    let mut pad_and_keys = [0u8; MAX_PAD_AND_KEYS_LEN];
    let pk_len = pad_len + 8;
    pad_and_keys[..pk_len].copy_from_slice(&buf[8..keys_end]);
    cipher.process(&mut pad_and_keys[..pk_len]);

    let receiver_key = u32::from_le_bytes([
        pad_and_keys[pad_len],
        pad_and_keys[pad_len + 1],
        pad_and_keys[pad_len + 2],
        pad_and_keys[pad_len + 3],
    ]);
    let sender_key = u32::from_le_bytes([
        pad_and_keys[pad_len + 4],
        pad_and_keys[pad_len + 5],
        pad_and_keys[pad_len + 6],
        pad_and_keys[pad_len + 7],
    ]);

    // Una única asignación del tamaño exacto para la carga útil final.
    let mut payload = buf[keys_end..].to_vec();
    cipher.process(&mut payload);

    Some(DecryptedKadUdp {
        payload,
        receiver_key,
        sender_key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reproduces `CEncryptedDatagramSocket::EncryptSendClient` (Kad, reckey
    /// path, zero padding) so the decrypt path can be roundtrip-tested.
    fn encrypt_for_test(plain: &[u8], receiver_key: u32, sender_key: u32) -> Vec<u8> {
        let random_key_part: u16 = 0xBEEF;
        let mut key_data = [0u8; 6];
        key_data[..4].copy_from_slice(&receiver_key.to_le_bytes());
        key_data[4..6].copy_from_slice(&random_key_part.to_le_bytes());
        let md5_key: [u8; 16] = Md5::digest(key_data).into();
        let mut cipher = WireObfuscationCipher::new(&md5_key, true);

        let mut out = Vec::with_capacity(3 + 5 + 8 + plain.len());
        out.push(0x46u8); // semi-random proto byte (reckey marker bits)
        out.extend_from_slice(&random_key_part.to_le_bytes());
        let mut tail = Vec::new();
        tail.extend_from_slice(&MAGICVALUE_UDP_SYNC_CLIENT.to_le_bytes());
        tail.push(0); // padding length = 0
        tail.extend_from_slice(&receiver_key.to_le_bytes());
        tail.extend_from_slice(&sender_key.to_le_bytes());
        tail.extend_from_slice(plain);
        cipher.process(&mut tail);
        out.extend_from_slice(&tail);
        out
    }

    #[test]
    fn decrypt_roundtrip() {
        let plain = [0xE4u8, 0x62, 0x00, 0x42, 0x12]; // FIREWALLUDP err=0 port=0x1242
        let enc = encrypt_for_test(&plain, 0xDEAD_BEEF, 0x1234_5678);
        assert_ne!(enc[0], 0xE4);
        let d = decrypt_kad_udp_packet(&enc, 0xDEAD_BEEF).expect("should decrypt");
        assert_eq!(d.payload, plain);
        assert_eq!(d.receiver_key, 0xDEAD_BEEF);
        assert_eq!(d.sender_key, 0x1234_5678);
    }

    #[test]
    fn decrypt_wrong_key_fails() {
        let enc = encrypt_for_test(&[0xE4u8, 0x62, 0, 1, 2], 0xDEAD_BEEF, 1);
        assert!(decrypt_kad_udp_packet(&enc, 0x1111_2222).is_none());
    }

    #[test]
    fn decrypt_short_or_zero_key_fails() {
        assert!(decrypt_kad_udp_packet(&[0xAA; 8], 1).is_none());
        let enc = encrypt_for_test(&[0xE4u8, 0x62, 0, 1, 2], 1, 1);
        assert!(decrypt_kad_udp_packet(&enc, 0).is_none());
    }
}
