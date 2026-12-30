#![no_main]

use libfuzzer_sys::fuzz_target;
use product_os_escp_parser::ESCParser;

fuzz_target!(|data: &[u8]| {
    let mut parser = ESCParser::new();
    let mut input = data.to_vec();

    let _ = parser.process_instructions(&mut input);
    let _ = parser.text();
    let _ = parser.debug();
});
