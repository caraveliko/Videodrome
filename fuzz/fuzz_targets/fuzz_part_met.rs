#![no_main]

use libfuzzer_sys::fuzz_target;
use mule_format::PartMetFile;
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
    let mut cursor = Cursor::new(data);
    if let Ok(met) = PartMetFile::read_from(&mut cursor) {
        let _ = met.compute_completed_ranges();
    }
});
