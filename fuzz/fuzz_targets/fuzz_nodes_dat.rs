#![no_main]

use libfuzzer_sys::fuzz_target;
use mule_format::NodesDatFile;
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
    let _ = NodesDatFile::parse(Cursor::new(data));
});
