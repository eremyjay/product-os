//! Edge TTS backend (subprocess integration).
//!
//! Requires the [edge-tts](https://github.com/rany2/edge-tts) CLI (Python): `pip install edge-tts` or `pipx install edge-tts`.
//! Uses Microsoft Edge TTS; no API key required. Output is MP3 from the CLI and decoded to WAV/PCM in-process.

use crate::engine::{pcm_to_wav, AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Default voice when none is specified (clear, neutral US English).
const DEFAULT_VOICE: &str = "en-US-JennyNeural";

/// Returns whether the edge-tts CLI is available.
///
/// If `command_path` is `Some(p)`, runs `p` with `--help` (or `p -m edge_tts --help` if p looks like Python).
/// Otherwise tries `edge-tts --help` then `python3 -m edge_tts --help`.
#[cfg(feature = "edge_tts")]
pub fn is_edge_tts_available(command_path: Option<&Path>) -> bool {
    if let Some(p) = command_path {
        let use_module = is_python_like(p);
        let ok = if use_module {
            Command::new(p)
                .args(["-m", "edge_tts", "--help"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .output()
        } else {
            Command::new(p)
                .arg("--help")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .output()
        };
        return ok.map(|o| o.status.success()).unwrap_or(false);
    }
    if Command::new("edge-tts")
        .arg("--help")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return true;
    }
    Command::new("python3")
        .args(["-m", "edge_tts", "--help"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn is_python_like(p: &Path) -> bool {
    p.file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s == "python" || s == "python3" || s.starts_with("python"))
        .unwrap_or(false)
}

/// Resolve (executable path, use_python_module) from config and env.
pub fn resolve_edge_tts_command(
    config: Option<&crate::config::EngineConfig>,
) -> Result<(PathBuf, bool), VoiceError> {
    let (path, use_module_from_config) = match config {
        Some(crate::config::EngineConfig::EdgeTts {
            command_path: Some(p),
        }) => {
            let use_module = is_python_like(p);
            (Some(p.clone()), use_module)
        }
        _ => (None, false),
    };
    let path = path.or_else(|| std::env::var_os("EDGE_TTS_CMD").map(PathBuf::from));
    if let Some(p) = path {
        let use_module = if use_module_from_config {
            true
        } else {
            is_python_like(&p)
        };
        return Ok((p, use_module));
    }
    if Command::new("edge-tts")
        .arg("--help")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return Ok((PathBuf::from("edge-tts"), false));
    }
    if Command::new("python3")
        .args(["-m", "edge_tts", "--help"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return Ok((PathBuf::from("python3"), true));
    }
    Err(VoiceError::BackendError(
        "edge-tts not found. Install with: pip install edge-tts or pipx install edge-tts".into(),
    ))
}

/// Edge TTS engine (subprocess).
///
/// Synthesizes speech by invoking the edge-tts CLI with `--file` and `--write-media`, then decoding the MP3 to WAV/PCM.
pub struct EdgeTtsEngine {
    command_path: PathBuf,
    use_python_module: bool,
}

impl EdgeTtsEngine {
    /// Create a new Edge TTS engine. You typically use [crate::create_engine] with `"edge_tts"` instead.
    ///
    /// If `command_path` and `use_python_module` are not yet resolved, call [resolve_edge_tts_command] first.
    pub fn new(command_path: PathBuf, use_python_module: bool) -> Self {
        Self {
            command_path,
            use_python_module,
        }
    }

    fn run_edge_tts(&self, args: &[&str]) -> Result<std::process::Output, VoiceError> {
        let mut cmd = Command::new(&self.command_path);
        if self.use_python_module {
            cmd.args(["-m", "edge_tts"]);
        }
        cmd.args(args);
        cmd.stdout(Stdio::piped()).stderr(Stdio::inherit());
        cmd.output()
            .map_err(|e| VoiceError::BackendError(format!("failed to run edge-tts: {}", e)))
    }

    fn decode_mp3_to_pcm(mp3_path: &Path) -> Result<(Vec<u8>, u32), VoiceError> {
        use symphonia::core::{
            audio::SampleBuffer,
            codecs::DecoderOptions,
            errors::Error as DecodeError,
            formats::FormatOptions,
            io::{MediaSourceStream, MediaSourceStreamOptions},
            meta::MetadataOptions,
            probe::Hint,
        };

        let file = std::fs::File::open(mp3_path)
            .map_err(|e| VoiceError::BackendError(format!("failed to open MP3: {}", e)))?;
        let source = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        hint.with_extension("mp3");
        let mut format = symphonia::default::get_probe()
            .format(
                &hint,
                source,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| VoiceError::BackendError(format!("MP3 probe error: {e}")))?
            .format;
        let track = format
            .default_track()
            .ok_or_else(|| VoiceError::BackendError("MP3 has no audio track".into()))?;
        let track_id = track.id;
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| VoiceError::BackendError(format!("MP3 decoder error: {e}")))?;
        let mut pcm_bytes = Vec::new();
        let mut sample_rate: u32 = 24000;

        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(DecodeError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    break
                }
                Err(e) => return Err(VoiceError::BackendError(format!("MP3 read error: {e}"))),
            };
            if packet.track_id() != track_id {
                continue;
            }
            let decoded = decoder
                .decode(&packet)
                .map_err(|e| VoiceError::BackendError(format!("MP3 decode error: {e}")))?;
            sample_rate = decoded.spec().rate;
            let mut samples = SampleBuffer::<i16>::new(decoded.capacity() as u64, *decoded.spec());
            samples.copy_interleaved_ref(decoded);
            pcm_bytes.extend(
                samples
                    .samples()
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes()),
            );
        }

        Ok((pcm_bytes, sample_rate))
    }
}

impl Default for EdgeTtsEngine {
    fn default() -> Self {
        Self {
            command_path: PathBuf::from("edge-tts"),
            use_python_module: false,
        }
    }
}

impl VoiceEngine for EdgeTtsEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }

        let tmp_in = tempfile::NamedTempFile::new()
            .map_err(|e| VoiceError::Io(std::io::Error::new(std::io::ErrorKind::Other, e)))?;
        let tmp_out = tempfile::NamedTempFile::new()
            .map_err(|e| VoiceError::Io(std::io::Error::new(std::io::ErrorKind::Other, e)))?;
        let in_path = tmp_in.path();
        let out_path = tmp_out.path();

        std::fs::write(in_path, text)
            .map_err(|e| VoiceError::BackendError(format!("failed to write transcript: {}", e)))?;

        let voice = options.voice_id.as_deref().unwrap_or(DEFAULT_VOICE);

        let args = [
            "--file",
            in_path
                .to_str()
                .ok_or_else(|| VoiceError::BackendError("temp path not valid UTF-8".into()))?,
            "--write-media",
            out_path
                .to_str()
                .ok_or_else(|| VoiceError::BackendError("temp path not valid UTF-8".into()))?,
            "--voice",
            voice,
        ];

        let output = self.run_edge_tts(&args)?;
        if !output.status.success() {
            return Err(VoiceError::SynthesisFailed(format!(
                "edge-tts exited with {} (stderr was shown above)",
                output.status
            )));
        }

        if !out_path.exists() {
            return Err(VoiceError::SynthesisFailed(
                "edge-tts did not produce output file".into(),
            ));
        }

        let (pcm, sample_rate) = Self::decode_mp3_to_pcm(out_path)?;

        match &options.format {
            AudioFormat::Wav => Ok(pcm_to_wav(&pcm, sample_rate)),
            AudioFormat::Pcm { .. } => Ok(pcm),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        let output = self.run_edge_tts(&["--list-voices"])?;
        if !output.status.success() {
            return Err(VoiceError::BackendError(format!(
                "edge-tts --list-voices exited with {} (stderr was shown above)",
                output.status
            )));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut voices = Vec::new();
        let mut lines = stdout.lines();
        let _header = lines.next();
        let _separator = lines.next();
        for line in lines {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let cols: Vec<&str> = trimmed.split_whitespace().collect();
            let name = cols.first().map(|s| (*s).to_string()).unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let language = name.split('-').take(2).collect::<Vec<_>>().join("-");
            let language = if language.is_empty() {
                "en-US".to_string()
            } else {
                language
            };
            voices.push(VoiceInfo {
                id: name.clone(),
                name,
                language,
            });
        }
        if voices.is_empty() {
            voices.push(VoiceInfo {
                id: DEFAULT_VOICE.into(),
                name: "Jenny (en-US)".into(),
                language: "en-US".into(),
            });
        }
        Ok(voices)
    }
}
