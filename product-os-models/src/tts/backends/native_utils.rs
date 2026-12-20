use crate::tts::TtsError;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn temp_wav_path(prefix: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{}-{nanos}.wav", std::process::id()))
}

pub fn require_any(path: &Path, candidates: &[&str], backend: &str) -> Result<PathBuf, TtsError> {
    for name in candidates {
        let p = path.join(name);
        if p.exists() {
            return Ok(p);
        }
    }
    Err(TtsError::Model(format!(
        "{backend}: missing required asset; expected one of [{}] under {}",
        candidates.join(", "),
        path.display()
    )))
}

pub fn run_native_tts(
    binary: &str,
    args: &[String],
    output_wav: &Path,
    backend: &str,
) -> Result<(), TtsError> {
    let output = Command::new(binary)
        .args(args)
        .output()
        .map_err(|e| {
            TtsError::Model(format!(
                "{backend}: failed to start runtime '{binary}': {e}. Install '{binary}' and ensure it is on PATH."
            ))
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(TtsError::Synthesis(format!(
            "{backend}: runtime '{binary}' exited with {}: {}",
            output.status,
            stderr.trim()
        )));
    }
    if !output_wav.exists() {
        return Err(TtsError::Synthesis(format!(
            "{backend}: runtime completed but output wav missing: {}",
            output_wav.display()
        )));
    }
    Ok(())
}

/// Parse WAV file as f32 mono samples and return (samples, sample_rate).
///
/// Supports PCM16 and IEEE float32 wav files.
pub fn read_wav_f32(path: &Path) -> Result<(Vec<f32>, u32), TtsError> {
    let bytes = std::fs::read(path)
        .map_err(|e| TtsError::Synthesis(format!("read wav {}: {e}", path.display())))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(TtsError::Synthesis(format!(
            "invalid wav output: {}",
            path.display()
        )));
    }
    let sample_rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let channels = u16::from_le_bytes([bytes[22], bytes[23]]) as usize;
    let format = u16::from_le_bytes([bytes[20], bytes[21]]);

    // Simple "data" chunk lookup.
    let mut idx = 12usize;
    let mut data_offset = None;
    let mut data_size = 0usize;
    while idx + 8 <= bytes.len() {
        let chunk_id = &bytes[idx..idx + 4];
        let sz = u32::from_le_bytes([
            bytes[idx + 4],
            bytes[idx + 5],
            bytes[idx + 6],
            bytes[idx + 7],
        ]) as usize;
        let chunk_data_start = idx + 8;
        if chunk_id == b"data" {
            data_offset = Some(chunk_data_start);
            data_size = sz.min(bytes.len().saturating_sub(chunk_data_start));
            break;
        }
        idx = chunk_data_start.saturating_add(sz);
    }
    let start = data_offset.ok_or_else(|| TtsError::Synthesis("wav missing data chunk".into()))?;
    let data = &bytes[start..start + data_size];

    if channels == 0 {
        return Err(TtsError::Synthesis("wav has zero channels".into()));
    }

    let samples = match format {
        // PCM16
        1 => {
            let frame_size = channels * 2;
            if frame_size == 0 {
                return Err(TtsError::Synthesis("invalid pcm frame size".into()));
            }
            data.chunks_exact(frame_size)
                .map(|frame| {
                    let v = i16::from_le_bytes([frame[0], frame[1]]);
                    v as f32 / 32768.0
                })
                .collect()
        }
        // IEEE float32
        3 => {
            let frame_size = channels * 4;
            if frame_size == 0 {
                return Err(TtsError::Synthesis("invalid float frame size".into()));
            }
            data.chunks_exact(frame_size)
                .map(|frame| f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]))
                .collect()
        }
        other => {
            return Err(TtsError::Synthesis(format!(
                "unsupported wav format code {other}"
            )));
        }
    };
    Ok((samples, sample_rate))
}
