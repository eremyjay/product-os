//! Unit tests for engine types and errors.

use product_os_voice::{AudioFormat, VoiceError, VoiceOptions};

#[test]
fn voice_options_default() {
    let opts = VoiceOptions::default();
    assert_eq!(opts.sample_rate, Some(22050));
    assert!(matches!(opts.format, AudioFormat::Wav));
}

#[test]
fn voice_error_display() {
    let e = VoiceError::InvalidOption("test".into());
    assert!(e.to_string().contains("invalid option"));
    let e = VoiceError::UnknownEngine("foo".into());
    assert!(e.to_string().contains("foo"));
}
