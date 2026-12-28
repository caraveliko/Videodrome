#![no_main]

use libfuzzer_sys::fuzz_target;
use mule_format::Ed2kFileLink;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = Ed2kFileLink::parse(s);
    }
});
