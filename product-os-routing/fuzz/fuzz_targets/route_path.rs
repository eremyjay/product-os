#![no_main]

use libfuzzer_sys::fuzz_target;
use product_os_routing::{
    shared::{Body, Path, RequestBuilder},
    ProductOSRouter,
};
use std::sync::OnceLock;
use tower::ServiceExt;

// Exercise the actual shared route parser without registering invalid route
// patterns, which the backend intentionally rejects during configuration.
#[path = "../../src/route_path.rs"]
mod route_path;

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
    })
}

fn fuzz_path(input: &[u8]) -> String {
    let mut path = String::with_capacity(input.len() * 3);
    for &byte in input {
        if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@%".contains(&byte) {
            path.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            write!(&mut path, "%{byte:02X}").unwrap();
        }
    }
    path
}

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(4096)];
    let pattern_len = (data.len() / 2).min(128);
    let arbitrary_pattern = String::from_utf8_lossy(&data[..pattern_len]);
    let _ = route_path::param_to_field(&arbitrary_pattern);
    let _ = route_path::percent_decode(&arbitrary_pattern);

    let mut router = ProductOSRouter::new();
    router.add_get("/capture/:value", |Path(value): Path<String>| async move {
        value
    });
    let service = router.into_service();

    let uri = format!("/capture/{}", fuzz_path(&data[pattern_len..]));
    let Ok(request) = RequestBuilder::new().uri(uri).body(Body::empty()) else {
        return;
    };

    runtime().block_on(async move {
        // URI parsing, route dispatch and one-pass parameter percent decoding
        // must reject malformed input or return a bounded response, never panic.
        let _ = service.oneshot(request).await;
    });
});
