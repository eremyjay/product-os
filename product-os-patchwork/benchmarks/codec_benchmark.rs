use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    env,
    io::{Read, Write},
    time::Instant,
};

const ENVELOPE_MAGIC: &[u8; 8] = b"PWBENCH\0";
const ENVELOPE_VERSION: u8 = 1;
const ENVELOPE_HEADER_BYTES: usize = 50;
const MAX_RAW_SWATCH_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Codec {
    Zstandard,
    Brotli,
}

#[derive(Serialize)]
struct Observation {
    codec: &'static str,
    compressed_bytes: u64,
    encode_ms: f64,
    encode_cpu_ms: f64,
    decode_ms: f64,
    decode_cpu_ms: f64,
    exact_materialization: bool,
    stable_swatch_id: bool,
}

#[derive(Serialize)]
struct Pair {
    index: usize,
    input_order: [&'static str; 2],
    raw_bytes: usize,
    observations: Vec<Observation>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("patchwork-codec-benchmark: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    let mut profile = "mixed".to_owned();
    let mut files = 1000usize;
    let mut bytes_per_file = 4096usize;
    let mut pairs = 20usize;
    let mut seed = 20261025u64;
    let mut args = env::args().skip(1);
    while let Some(argument) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("{argument} requires a value"))?;
        match argument.as_str() {
            "--profile" => profile = value,
            "--files" => files = value.parse().map_err(|_| "invalid --files".to_owned())?,
            "--bytes" => {
                bytes_per_file = value.parse().map_err(|_| "invalid --bytes".to_owned())?
            }
            "--pairs" => pairs = value.parse().map_err(|_| "invalid --pairs".to_owned())?,
            "--seed" => seed = value.parse().map_err(|_| "invalid --seed".to_owned())?,
            _ => return Err(format!("unknown argument '{argument}'")),
        }
    }
    if !matches!(profile.as_str(), "text" | "mixed" | "binary") {
        return Err("--profile must be text, mixed, or binary".into());
    }
    if files == 0 || bytes_per_file == 0 || bytes_per_file > MAX_RAW_SWATCH_BYTES {
        return Err("workload must have files and each swatch must be at most 64 MiB".into());
    }
    if pairs < 20 {
        return Err("acceptance runs require at least 20 paired trials".into());
    }

    let mut trials = Vec::with_capacity(pairs);
    for pair_index in 0..pairs {
        let inputs = (0..files)
            .map(|file_index| {
                content(
                    seed.wrapping_add(file_index as u64),
                    bytes_per_file,
                    &profile,
                )
            })
            .collect::<Vec<_>>();
        let (first, second) = if pair_index % 2 == 0 {
            (Codec::Zstandard, Codec::Brotli)
        } else {
            (Codec::Brotli, Codec::Zstandard)
        };
        let observations = vec![observe(first, &inputs)?, observe(second, &inputs)?];
        trials.push(Pair {
            index: pair_index,
            input_order: [first.name(), second.name()],
            raw_bytes: inputs.iter().map(Vec::len).sum(),
            observations,
        });
    }
    let zstd_bytes = trials
        .iter()
        .map(|pair| metric(pair, "zstandard", |row| row.compressed_bytes as f64))
        .collect::<Vec<_>>();
    let brotli_bytes = trials
        .iter()
        .map(|pair| metric(pair, "brotli", |row| row.compressed_bytes as f64))
        .collect::<Vec<_>>();
    let result = serde_json::json!({
        "schema_version": 1,
        "benchmark": "patchwork-benchmark-only-swatch-codecs",
        "workload": {"profile":profile,"files":files,"bytes_per_file":bytes_per_file,"seed":seed,"pairs":pairs},
        "codec_settings": {"zstandard":{"crate":"zstd 0.13","level":1},"brotli":{"crate":"brotli 8.0.4","quality":4,"lgwin":22}},
        "format": {"envelope_magic":"PWBENCH\\0","version":1,"header_bytes":ENVELOPE_HEADER_BYTES,"swatch_identity":"SHA-256 over Patchwork file domain prefix and raw bytes","decompression_limit_bytes":MAX_RAW_SWATCH_BYTES},
        "summary": {
            "zstandard": summarize_observations(&trials, "zstandard", &zstd_bytes),
            "brotli": summarize_observations(&trials, "brotli", &brotli_bytes),
            "interpretation": "benchmark-only codec and envelope result; not an end-to-end Patchwork repository or release-budget acceptance run"
        },
        "process_peak_rss_bytes": peak_rss_bytes()?,
        "trials": trials
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn observe(codec: Codec, inputs: &[Vec<u8>]) -> Result<Observation, String> {
    let mut encoded = Vec::with_capacity(inputs.len());
    let cpu_before = cpu_time_ms()?;
    let start = Instant::now();
    for input in inputs {
        encoded.push(encode(codec, input)?);
    }
    let encode_ms = start.elapsed().as_secs_f64() * 1000.0;
    let encode_cpu_ms = (cpu_time_ms()? - cpu_before).max(0.0);
    let compressed_bytes = encoded.iter().map(|value| value.len() as u64).sum();
    let cpu_before = cpu_time_ms()?;
    let start = Instant::now();
    for (input, envelope) in inputs.iter().zip(&encoded) {
        let (decoded, id) = decode(codec, envelope)?;
        if decoded != *input || id != swatch_id(input) {
            return Err(format!(
                "{} failed byte or identity verification",
                codec.name()
            ));
        }
    }
    let decode_ms = start.elapsed().as_secs_f64() * 1000.0;
    let decode_cpu_ms = (cpu_time_ms()? - cpu_before).max(0.0);
    Ok(Observation {
        codec: codec.name(),
        compressed_bytes,
        encode_ms,
        encode_cpu_ms,
        decode_ms,
        decode_cpu_ms,
        exact_materialization: true,
        stable_swatch_id: true,
    })
}

fn encode(codec: Codec, raw: &[u8]) -> Result<Vec<u8>, String> {
    if raw.len() > MAX_RAW_SWATCH_BYTES {
        return Err("input exceeds benchmark decompression limit".into());
    }
    let compressed = match codec {
        Codec::Zstandard => zstd::bulk::compress(raw, 1).map_err(|e| e.to_string())?,
        Codec::Brotli => {
            let mut writer = brotli::CompressorWriter::new(Vec::new(), 4096, 4, 22);
            writer.write_all(raw).map_err(|e| e.to_string())?;
            writer.into_inner()
        }
    };
    let mut result = Vec::with_capacity(ENVELOPE_HEADER_BYTES + compressed.len());
    result.extend_from_slice(ENVELOPE_MAGIC);
    result.push(ENVELOPE_VERSION);
    result.push(match codec {
        Codec::Zstandard => 1,
        Codec::Brotli => 2,
    });
    result.extend_from_slice(&(raw.len() as u64).to_le_bytes());
    result.extend_from_slice(&swatch_id(raw));
    result.extend_from_slice(&compressed);
    Ok(result)
}

fn decode(codec: Codec, envelope: &[u8]) -> Result<(Vec<u8>, [u8; 32]), String> {
    if envelope.len() < ENVELOPE_HEADER_BYTES
        || &envelope[..8] != ENVELOPE_MAGIC
        || envelope[8] != ENVELOPE_VERSION
    {
        return Err("invalid benchmark envelope".into());
    }
    let expected_codec = match codec {
        Codec::Zstandard => 1,
        Codec::Brotli => 2,
    };
    if envelope[9] != expected_codec {
        return Err("benchmark envelope codec mismatch".into());
    }
    let raw_length = usize::try_from(u64::from_le_bytes(envelope[10..18].try_into().unwrap()))
        .map_err(|_| "benchmark envelope raw length does not fit this platform".to_owned())?;
    if raw_length > MAX_RAW_SWATCH_BYTES {
        return Err("benchmark envelope exceeds decompression limit".into());
    }
    let expected_id: [u8; 32] = envelope[18..50].try_into().unwrap();
    let payload = &envelope[ENVELOPE_HEADER_BYTES..];
    let decoded = match codec {
        Codec::Zstandard => {
            zstd::bulk::decompress(payload, raw_length).map_err(|e| e.to_string())?
        }
        Codec::Brotli => {
            let mut reader = brotli::Decompressor::new(payload, 4096).take(raw_length as u64 + 1);
            let mut bytes = Vec::with_capacity(raw_length.min(1024 * 1024));
            reader.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() != raw_length {
                return Err("Brotli output length differs from bounded envelope length".into());
            }
            bytes
        }
    };
    if decoded.len() != raw_length || swatch_id(&decoded) != expected_id {
        return Err("benchmark envelope content identity mismatch".into());
    }
    Ok((decoded, expected_id))
}

fn content(seed: u64, size: usize, profile: &str) -> Vec<u8> {
    if profile == "binary" || (profile == "mixed" && seed % 2 == 1) {
        let mut state = seed.wrapping_add(1);
        return (0..size)
            .map(|_| {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                (state >> 32) as u8
            })
            .collect();
    }
    let line = format!("// deterministic Patchwork codec fixture {seed}\npub fn workload() {{}}\n");
    line.as_bytes().iter().copied().cycle().take(size).collect()
}

fn swatch_id(raw: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"patchwork-object\0v1\0file\0");
    hash.update(raw);
    hash.finalize().into()
}

fn metric(pair: &Pair, codec: &str, pick: impl Fn(&Observation) -> f64) -> f64 {
    pick(
        pair.observations
            .iter()
            .find(|row| row.codec == codec)
            .unwrap(),
    )
}

fn summarize(values: &[f64]) -> serde_json::Value {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let p95_index = ((sorted.len() as f64 * 0.95).ceil() as usize).saturating_sub(1);
    serde_json::json!({
        "median": sorted[sorted.len() / 2],
        "nearest_rank_p95": sorted[p95_index],
        "min": sorted[0],
        "max": sorted[sorted.len() - 1]
    })
}

fn summarize_observations(trials: &[Pair], codec: &str, sizes: &[f64]) -> serde_json::Value {
    let observations = trials
        .iter()
        .map(|pair| {
            pair.observations
                .iter()
                .find(|row| row.codec == codec)
                .unwrap()
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "compressed_bytes": summarize(sizes),
        "encode_wall_ms": summarize(&observations.iter().map(|row| row.encode_ms).collect::<Vec<_>>()),
        "encode_cpu_ms": summarize(&observations.iter().map(|row| row.encode_cpu_ms).collect::<Vec<_>>()),
        "decode_wall_ms": summarize(&observations.iter().map(|row| row.decode_ms).collect::<Vec<_>>()),
        "decode_cpu_ms": summarize(&observations.iter().map(|row| row.decode_cpu_ms).collect::<Vec<_>>()),
        "exact_materialization": observations.iter().all(|row| row.exact_materialization),
        "stable_swatch_id": observations.iter().all(|row| row.stable_swatch_id)
    })
}

fn cpu_time_ms() -> Result<f64, String> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage initializes the structure when it succeeds.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err("getrusage failed while measuring codec CPU".into());
    }
    let usage = unsafe { usage.assume_init() };
    let user = usage.ru_utime.tv_sec as f64 * 1000.0 + usage.ru_utime.tv_usec as f64 / 1000.0;
    let system = usage.ru_stime.tv_sec as f64 * 1000.0 + usage.ru_stime.tv_usec as f64 / 1000.0;
    Ok(user + system)
}

fn peak_rss_bytes() -> Result<u64, String> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: getrusage initializes the structure when it succeeds.
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err("getrusage failed while measuring codec RSS".into());
    }
    let rss = unsafe { usage.assume_init().ru_maxrss.max(0) as u64 };
    Ok(if cfg!(target_os = "macos") {
        rss
    } else {
        rss.saturating_mul(1024)
    })
}

impl Codec {
    fn name(self) -> &'static str {
        match self {
            Self::Zstandard => "zstandard",
            Self::Brotli => "brotli",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, encode, Codec, ENVELOPE_HEADER_BYTES, MAX_RAW_SWATCH_BYTES};

    #[test]
    fn benchmark_codecs_preserve_canonical_file_identity_and_bytes() {
        let input = b"a Patchwork file swatch with repeated repeated repeated text";
        for codec in [Codec::Zstandard, Codec::Brotli] {
            let envelope = encode(codec, input).unwrap();
            let (actual, id) = decode(codec, &envelope).unwrap();
            assert_eq!(actual, input);
            assert_eq!(id, super::swatch_id(input));
        }
    }

    #[test]
    fn benchmark_envelope_rejects_unsupported_versions_and_expansion() {
        let input = b"bounded";
        let mut envelope = encode(Codec::Brotli, input).unwrap();
        envelope[8] = 2;
        assert!(decode(Codec::Brotli, &envelope)
            .unwrap_err()
            .contains("invalid benchmark envelope"));

        let mut oversized = vec![0; ENVELOPE_HEADER_BYTES];
        oversized[..8].copy_from_slice(b"PWBENCH\0");
        oversized[8] = 1;
        oversized[9] = 2;
        oversized[10..18].copy_from_slice(&((MAX_RAW_SWATCH_BYTES as u64) + 1).to_le_bytes());
        assert!(decode(Codec::Brotli, &oversized)
            .unwrap_err()
            .contains("decompression limit"));
    }
}
