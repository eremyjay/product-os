//! Compare the current SIMD copy with a small-payload serde fast path.
use product_os_router::Bytes;
use serde::Deserialize;
use std::{hint::black_box, time::Instant};

#[derive(Debug, Deserialize, PartialEq)]
struct Payload {
    text: String,
    values: Vec<u64>,
}

#[derive(Debug, PartialEq)]
enum Rejection {
    Data,
    Syntax,
}

fn current(input: &[u8]) -> Result<Payload, Rejection> {
    let mut copy = input.to_vec();
    simd_json::from_slice(&mut copy).map_err(|_| {
        if serde_json::from_slice::<Payload>(input).is_err_and(|e| e.is_data()) {
            Rejection::Data
        } else {
            Rejection::Syntax
        }
    })
}

fn candidate(input: &[u8]) -> Result<Payload, Rejection> {
    if input.len() <= 1024 {
        if let Ok(value) = serde_json::from_slice(input) {
            return Ok(value);
        }
    }
    current(input)
}

fn main() {
    println!("bytes,case,parser,iterations,ns_per_operation");
    for (count, iterations) in [(16, 20_000), (1024, 2_000), (16_384, 150)] {
        let value = serde_json::json!({
            "text": "representative \"quoted\" JSON\\text\n".repeat(4),
            "values": (0..count).collect::<Vec<u64>>()
        });
        let valid = serde_json::to_vec(&value).unwrap();
        let mut syntax = valid.clone();
        syntax.pop();
        let mut data_value = value;
        data_value["text"] = serde_json::json!(42);
        let data = serde_json::to_vec(&data_value).unwrap();
        for (case, input) in [("valid", &valid), ("syntax", &syntax), ("data", &data)] {
            assert_eq!(current(input), candidate(input));
            for (parser, parse) in [
                (
                    "current",
                    current as fn(&[u8]) -> Result<Payload, Rejection>,
                ),
                ("small_serde", candidate),
            ] {
                let start = Instant::now();
                for _ in 0..iterations {
                    let _ = black_box(parse(black_box(input)));
                }
                println!(
                    "{},{case},{parser},{iterations},{:.2}",
                    input.len(),
                    start.elapsed().as_nanos() as f64 / iterations as f64
                );
            }
            // The body collector may already own a unique Bytes allocation.
            // Prepare it outside the timed region to model that best case.
            let owned: Vec<_> = (0..iterations)
                .map(|_| Bytes::copy_from_slice(input))
                .collect();
            let start = Instant::now();
            for bytes in owned {
                let mut data = bytes.try_into_mut().expect("unique body");
                let _ = black_box(simd_json::from_slice::<Payload>(&mut data));
            }
            println!(
                "{},{case},owned_mutable,{iterations},{:.2}",
                input.len(),
                start.elapsed().as_nanos() as f64 / iterations as f64
            );
            let mut sample = input.clone();
            let _ = simd_json::from_slice::<Payload>(&mut sample);
            eprintln!("{case}: input modified={}", sample != *input);
        }
    }
}
