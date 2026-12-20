#![no_main]

use libfuzzer_sys::fuzz_target;
use product_os_routing::{
    shared::{Body, HeaderMap, HeaderName, HeaderValue, Request},
    CsrfConfig, CsrfToken,
};
use std::sync::OnceLock;

static CSRF: OnceLock<CsrfConfig> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(16 * 1024)];
    let split = data.len() / 2;
    let (name_bytes, value_bytes) = data.split_at(split);

    if let (Ok(name), Ok(value)) = (
        HeaderName::from_bytes(name_bytes),
        HeaderValue::from_bytes(value_bytes),
    ) {
        let mut headers = HeaderMap::new();
        headers.append(name.clone(), value.clone());
        headers.append(name.clone(), value);
        let _ = headers.get_all(&name).iter().count();
        let _ = headers.remove(name);
    }

    let mut cookie = b"Csrf_Token=".to_vec();
    cookie.extend_from_slice(data);
    if let Ok(value) = HeaderValue::from_bytes(&cookie) {
        let mut request = Request::new(Body::empty());
        request.headers_mut().insert("cookie", value);
        CSRF.get_or_init(CsrfConfig::default)
            .prepare_request(&mut request);
        if let Some(token) = request.extensions().get::<CsrfToken>() {
            let _ = token.verify(&String::from_utf8_lossy(data));
            let authentic = token.authenticity_token().unwrap();
            assert!(token.verify(&authentic).is_ok());
        }
    }
});
