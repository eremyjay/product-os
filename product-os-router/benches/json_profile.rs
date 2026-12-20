//! Compare JSON parsing with the input copy required by the Flow SIMD extractor.
use serde::Deserialize;
use std::{hint::black_box, time::Instant};

#[derive(Deserialize)]
struct Payload {
    text: String,
    values: Vec<u64>,
}

fn consume(payload: Payload) {
    black_box((payload.text.len(), payload.values.len()));
    black_box(payload);
}

fn main() {
    println!("bytes,parser,iterations,megabytes_per_second");
    for (count, iterations) in [(16, 20_000), (1024, 2_000), (16_384, 150)] {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "text": "representative JSON text ".repeat(4),
            "values": (0..count).collect::<Vec<u64>>()
        }))
        .unwrap();
        for parser in ["serde_json", "simd_json_with_copy"] {
            let start = Instant::now();
            for _ in 0..iterations {
                if parser == "serde_json" {
                    consume(serde_json::from_slice(black_box(&bytes)).unwrap());
                } else {
                    let mut input = black_box(&bytes).to_vec();
                    consume(simd_json::from_slice(&mut input).unwrap());
                }
            }
            let mbps = bytes.len() as f64 * iterations as f64
                / start.elapsed().as_secs_f64()
                / 1_000_000.0;
            println!("{},{parser},{iterations},{mbps:.2}", bytes.len());
        }
    }
}
