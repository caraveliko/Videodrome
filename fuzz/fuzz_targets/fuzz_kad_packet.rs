#![no_main]

use libfuzzer_sys::fuzz_target;
use mule_protocol::kad::KadCodec;

fuzz_target!(|data: &[u8]| {
    let _ = KadCodec::decode(data);
});
