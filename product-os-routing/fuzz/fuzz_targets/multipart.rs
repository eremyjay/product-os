#![no_main]

use futures_util::stream;
use libfuzzer_sys::fuzz_target;
use product_os_routing::shared::{Body, Bytes, FromRequest, Multipart, RequestBuilder};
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
    let mode = data.first().copied().unwrap_or_default();
    let boundary = format!("fuzz-{mode:02x}");
    let input = data.get(1..).unwrap_or_default();
    // Structured cases reach field parsing; raw cases exercise malformed input.
    let mut body = Vec::new();
    if mode & 1 == 0 {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"field\"\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(input);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    } else {
        body.extend_from_slice(input);
    }
    let chunk_size = (body.len() / 8).max(1);
    let chunks: Vec<_> = body
        .chunks(chunk_size)
        .map(Bytes::copy_from_slice)
        .collect();
    let body = Body::new_stream(stream::iter(
        chunks.into_iter().map(Ok::<_, std::io::Error>),
    ));
    let Ok(request) = RequestBuilder::new()
        .method("POST")
        .uri("/upload")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
    else {
        return;
    };

    runtime().block_on(async move {
        let Ok(mut multipart) = Multipart::from_request(request, &()).await else {
            return;
        };
        for _ in 0..32 {
            match multipart.next_field().await {
                Some(Ok(mut field)) => {
                    if field.chunk().await.is_err() {
                        break;
                    }
                }
                Some(Err(_)) | None => break,
            }
        }
    });
});
