#![no_main]

use libfuzzer_sys::fuzz_target;
use product_os_urlencoding::{decode, decode_to_bytes, encode, encode_binary};

fuzz_target!(|data: &[u8]| {
    let input = String::from_utf8_lossy(data);
    let encoded_text = encode(input.as_ref());
    let decoded_text = decode(&encoded_text).expect("encoding valid UTF-8 must decode");
    assert_eq!(decoded_text, input.as_ref());

    let encoded_bytes = encode_binary(data);
    assert_eq!(decode_to_bytes(&encoded_bytes), data);

    let _ = decode(input.as_ref());
    let _ = decode_to_bytes(input.as_ref());
});
