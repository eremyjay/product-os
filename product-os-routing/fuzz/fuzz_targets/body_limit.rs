#![no_main]

use futures_util::stream;
use http_body_util::BodyExt as _;
use libfuzzer_sys::fuzz_target;
use product_os_routing::shared::{apply_body_limit, Body, Bytes, Request};
use std::sync::OnceLock;

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
    })
}

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(64 * 1024)];
    let (limit, body) = match data.split_first_chunk::<2>() {
        Some((bytes, body)) => (usize::from(u16::from_le_bytes(*bytes)), body),
        None => (0, data),
    };
    let chunk_size = (body.len() / 8).max(1);
    let chunks: Vec<_> = body
        .chunks(chunk_size)
        .map(Bytes::copy_from_slice)
        .collect();
    let body = Body::new_stream(stream::iter(
        chunks.into_iter().map(Ok::<_, std::io::Error>),
    ));
    let request = Request::new(body);

    runtime().block_on(async move {
        if let Ok(request) = apply_body_limit(request, limit).await {
            let collected = request.into_body().collect().await.unwrap();
            assert!(collected.to_bytes().len() <= limit);
        }
    });
});
