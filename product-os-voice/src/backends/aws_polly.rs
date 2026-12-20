//! AWS Polly TTS backend (cloud API).
//!
//! Requires AWS credentials (env vars or explicit config) and network access.
//! Uses the AWS SDK for Rust; synthesis is performed synchronously via an internal runtime.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::sync::OnceLock;

/// Configuration for the AWS Polly backend.
#[derive(Clone, Debug, Default)]
pub struct PollyConfig {
    /// AWS region (e.g. "us-east-1"). Defaults to AWS_REGION env if not set.
    pub region: Option<String>,
    /// Optional explicit access key (prefer AWS_ACCESS_KEY_ID env in production).
    pub access_key_id: Option<String>,
    /// Optional explicit secret key (prefer AWS_SECRET_ACCESS_KEY env in production).
    pub secret_access_key: Option<String>,
}

/// AWS Polly TTS engine (cloud).
pub struct PollyEngine {
    config: PollyConfig,
    runtime: OnceLock<Result<tokio::runtime::Runtime, String>>,
}

impl PollyEngine {
    /// Create a new Polly engine with default config (region and credentials from env).
    pub fn new() -> Self {
        Self::with_config(PollyConfig::default())
    }

    /// Create a new Polly engine with the given config.
    pub fn with_config(config: PollyConfig) -> Self {
        Self {
            config,
            runtime: OnceLock::new(),
        }
    }

    fn runtime(&self) -> Result<&tokio::runtime::Runtime, VoiceError> {
        let r = self.runtime.get_or_init(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
        });
        r.as_ref().map_err(|s| VoiceError::BackendError(s.clone()))
    }

    fn synthesize_async(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        let config = self.config.clone();
        let text = text.to_string();
        let voice_id = options
            .voice_id
            .clone()
            .unwrap_or_else(|| "Joanna".to_string());
        let output_format = match &options.format {
            AudioFormat::Wav | AudioFormat::Pcm { .. } => aws_sdk_polly::types::OutputFormat::Pcm,
        };

        self.runtime()?.block_on(async move {
            use aws_config::defaults;
            use aws_sdk_polly::config::Region;

            let mut loader = defaults(aws_config::BehaviorVersion::latest());

            if let Some(region) = config.region.as_deref() {
                loader = loader.region(Region::new(region.to_string()));
            }

            if let (Some(ak), Some(sk)) = (&config.access_key_id, &config.secret_access_key) {
                let creds =
                    aws_credential_types::Credentials::new(ak, sk, None, None, "product-os-voice");
                loader = loader.credentials_provider(creds);
            }

            let sdk_config = loader.load().await;
            let client = aws_sdk_polly::Client::new(&sdk_config);

            let output = client
                .synthesize_speech()
                .text(&text)
                .voice_id(aws_sdk_polly::types::VoiceId::from(voice_id.as_str()))
                .output_format(output_format)
                .send()
                .await
                .map_err(|e| VoiceError::BackendError(e.to_string()))?;

            let bytes = output
                .audio_stream
                .collect()
                .await
                .map_err(|e| VoiceError::BackendError(e.to_string()))?
                .into_bytes()
                .to_vec();

            Ok(bytes)
        })
    }
}

impl Default for PollyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine for PollyEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }

        let mut bytes = self.synthesize_async(text, options)?;

        // Polly returns raw PCM (16-bit LE, 16 kHz mono). Always use 16 kHz for WAV header.
        if matches!(&options.format, AudioFormat::Wav) {
            const POLLY_SAMPLE_RATE: u32 = 16000;
            bytes = crate::engine::pcm_to_wav(&bytes, POLLY_SAMPLE_RATE);
        }
        // If Pcm, return as-is (already raw PCM from Polly)

        Ok(bytes)
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        let config = self.config.clone();
        self.runtime()?.block_on(async move {
            use aws_config::defaults;

            let mut loader = defaults(aws_config::BehaviorVersion::latest());
            if let Some(region) = config.region.as_deref() {
                loader = loader.region(aws_sdk_polly::config::Region::new(region.to_string()));
            }
            if let (Some(ak), Some(sk)) = (&config.access_key_id, &config.secret_access_key) {
                let creds =
                    aws_credential_types::Credentials::new(ak, sk, None, None, "product-os-voice");
                loader = loader.credentials_provider(creds);
            }
            let sdk_config = loader.load().await;
            let client = aws_sdk_polly::Client::new(&sdk_config);

            let out = client
                .describe_voices()
                .send()
                .await
                .map_err(|e| VoiceError::BackendError(e.to_string()))?;

            let voices = out
                .voices()
                .iter()
                .map(|v| VoiceInfo {
                    id: v.id().map(|s| s.to_string()).unwrap_or_default(),
                    name: v.name().map(|s| s.to_string()).unwrap_or_default(),
                    language: v
                        .language_name()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "en-US".to_string()),
                })
                .collect();
            Ok(voices)
        })
    }
}
