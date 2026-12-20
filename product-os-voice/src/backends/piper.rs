//! Piper TTS backend (subprocess integration).
//!
//! Requires the [Piper](https://github.com/rhasspy/piper) binary on PATH and an ONNX model file.
//! Piper reads text from stdin line-by-line and writes raw 16-bit LE PCM to stdout when using `--output_raw`.
//!
//! **Progress:** Piper's stderr is piped and forwarded to our stderr so you see its log output (e.g. model
//! loading, "Loaded voice in X second(s)") in real time. First run can take 1–2 minutes while the ONNX model loads.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::io::ErrorKind;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

/// Returns whether the **normal** (subprocess) Piper CLI binary is available.
///
/// If `binary_path` is `Some(p)`, runs `p` with `--help`; otherwise runs `"piper"` on PATH.
/// Returns `true` only if the process exits successfully. Swallows all errors (e.g. not found).
#[cfg(feature = "piper")]
pub fn is_piper_available(binary_path: Option<&Path>) -> bool {
    let path = binary_path.unwrap_or_else(|| Path::new("piper"));
    Command::new(path)
        .arg("--help")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Piper TTS engine (subprocess).
///
/// Synthesizes speech by invoking the `piper` CLI with text on stdin and reading
/// raw PCM from stdout, then optionally wrapping in a WAV header.
pub struct PiperEngine {
    /// Path to the piper binary (default: "piper" on PATH).
    binary_path: PathBuf,
    /// Path to the .onnx model file (required for synthesis).
    model_path: Option<PathBuf>,
}

impl PiperEngine {
    /// Create a new Piper engine using the default binary name and no model.
    ///
    /// You must call `with_model()` before synthesis, or synthesis will return an error.
    pub fn new() -> Self {
        Self {
            binary_path: PathBuf::from("piper"),
            model_path: None,
        }
    }

    /// Set the path to the piper binary.
    pub fn with_binary(mut self, path: PathBuf) -> Self {
        self.binary_path = path;
        self
    }

    /// Set the path to the ONNX model file.
    pub fn with_model(mut self, path: PathBuf) -> Self {
        self.model_path = Some(path);
        self
    }

    /// Return the sample rate to use (from options or default 22050).
    fn sample_rate(options: &VoiceOptions) -> u32 {
        options.sample_rate.unwrap_or(22050)
    }
}

impl Default for PiperEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// True when the Piper binary is under our voice data dir or has libespeak-ng next to it (rpath already set).
fn dylib_next_to_binary_or_managed(binary_path: &Path) -> bool {
    if let Some(parent) = binary_path.parent() {
        if parent.join("libespeak-ng.1.dylib").exists() {
            return true;
        }
    }
    let base = crate::config::voice_data_dir();
    binary_path.starts_with(&base)
}

impl VoiceEngine for PiperEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        let model_path = self.model_path.as_ref().ok_or_else(|| {
            VoiceError::InvalidOption("Piper requires a model path; use with_model()".into())
        })?;

        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }

        // When we control the binary (dylib next to it or under voice_data_dir), rpath is set; skip DYLD_* for SIP-safe behavior.
        let skip_dyld = dylib_next_to_binary_or_managed(&self.binary_path);
        let mut cmd = Command::new(&self.binary_path);
        cmd.arg("--model").arg(model_path).arg("--output_raw");
        // Do not pass --quiet / -q so Piper's default spdlog output (e.g. "Loaded voice in X second(s)") is visible.
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if !skip_dyld {
            for (k, v) in crate::platform::piper_subprocess_env(&self.binary_path) {
                cmd.env(k, v);
            }
        }
        // Encourage Piper's spdlog to show progress (e.g. "Loaded voice in X s"); may be ignored if Piper doesn't read it.
        cmd.env("SPDLOG_LEVEL", "info");
        let mut child = cmd.spawn().map_err(|e| {
            let msg = format!("failed to spawn piper: {}", e);
            let hint = if e.kind() == ErrorKind::NotFound
                || msg.contains("No such file")
                || msg.contains("no such file")
            {
                " The library auto-installs the Piper binary and voice when you call create_engine(\"piper\", None). Ensure curl is available; on macOS, brew and install_name_tool are also required for setup."
            } else {
                ""
            };
            VoiceError::BackendError(format!("{}{}", msg, hint))
        })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes()).map_err(VoiceError::Io)?;
            stdin.write_all(b"\n").map_err(VoiceError::Io)?;
            stdin.flush().map_err(VoiceError::Io)?;
        }
        // Dropping stdin closes the pipe. Piper reads line-by-line; the newline ensures it starts processing.
        eprintln!("[piper] Piper subprocess started. Forwarding Piper output below (model load can take 1–2 min on first run).");
        let _ = std::io::stderr().flush();

        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| VoiceError::BackendError("piper stderr".into()))?;
        thread::spawn(move || {
            let mut buf = [0u8; 1024];
            let mut out = std::io::stderr();
            let mut total: usize = 0;
            let mut first = true;
            while match std::io::Read::read(&mut stderr, &mut buf) {
                Ok(0) => false,
                Ok(n) => {
                    if first {
                        let _ = writeln!(
                            out,
                            "[piper] Piper stderr: receiving output (forwarding below)."
                        );
                        let _ = out.flush();
                        first = false;
                    }
                    total += n;
                    let _ = out.write_all(&buf[..n]);
                    let _ = out.flush();
                    true
                }
                Err(_) => false,
            } {}
            if total == 0 {
                let _ = writeln!(out, "[piper] Piper stderr: closed (0 bytes). Piper may buffer when stderr is a pipe; run the binary directly in a terminal to see its logs.");
            } else {
                let _ = writeln!(out, "[piper] Piper stderr: closed ({} bytes total).", total);
            }
            let _ = out.flush();
        });

        let mut pcm = Vec::new();
        child
            .stdout
            .take()
            .ok_or_else(|| VoiceError::BackendError("piper stdout".into()))?
            .read_to_end(&mut pcm)
            .map_err(VoiceError::Io)?;
        let status = child.wait().map_err(VoiceError::Io)?;

        if !status.success() {
            return Err(VoiceError::SynthesisFailed(format!(
                "piper exited with {} (Piper output was shown above)",
                status
            )));
        }
        if pcm.is_empty() {
            return Err(VoiceError::SynthesisFailed(
                "piper produced no audio output".into(),
            ));
        }

        let sample_rate = Self::sample_rate(options);
        match &options.format {
            AudioFormat::Wav => Ok(crate::engine::pcm_to_wav(&pcm, sample_rate)),
            AudioFormat::Pcm { .. } => Ok(pcm),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        // Piper voices are model files; without a model we cannot list.
        // Return a placeholder or empty; callers can document that voices are model paths.
        Ok(vec![VoiceInfo {
            id: "default".into(),
            name: "Default (use with_model() to set .onnx file)".into(),
            language: "en-US".into(),
        }])
    }
}
