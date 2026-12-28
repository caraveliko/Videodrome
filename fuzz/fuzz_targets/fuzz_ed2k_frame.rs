#![no_main]

use bytes::BytesMut;
use libfuzzer_sys::fuzz_target;
use mule_protocol::PacketCodec;

fuzz_target!(|data: &[u8]| {
    let codec = PacketCodec::default();
    let mut buf = BytesMut::from(data);
    let _ = codec.decode(&mut buf);
});
