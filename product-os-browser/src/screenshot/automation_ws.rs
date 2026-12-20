use product_os_utilities::ProductOSError;
use serde_json::Value;

/// Screenshot capture mode over the automation WebSocket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenshotMode {
    Viewport,
    Element,
    Full,
}

impl ScreenshotMode {
    pub fn from_query(mode: &str) -> Self {
        match mode.trim().to_ascii_lowercase().as_str() {
            "element" => Self::Element,
            "full" | "document" => Self::Full,
            _ => Self::Viewport,
        }
    }

    /// Map automation search tokens (`__full__`, `__document__`, element selector) to a mode.
    pub fn from_search_token(search: &str) -> Self {
        if search == "__full__" || search == "__document__" {
            Self::Full
        } else if !search.is_empty() {
            Self::Element
        } else {
            Self::Viewport
        }
    }

    pub fn ws_mode_str(self) -> &'static str {
        match self {
            Self::Viewport => "viewport",
            Self::Element => "element",
            Self::Full => "document_slice",
        }
    }
}

/// One viewport slice from a full-page capture.
#[derive(Debug, Clone)]
pub struct ScreenshotChunkCapture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Decoded screenshot capture from automation WebSocket `screenshot_result`.
#[derive(Debug, Clone)]
pub struct ScreenshotCapture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub mode: String,
    pub warnings: Vec<String>,
    pub capture_diagnostics: Option<ScreenshotCaptureDiagnostics>,
    /// Multiple slices for `full` mode when the page exceeds one viewport.
    pub chunks: Vec<ScreenshotChunkCapture>,
}

/// Bounded diagnostics about the in-page display capture used to produce a frame.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotCaptureDiagnostics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_media_session_reused: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_latency_ms: Option<u32>,
}

fn parse_capture_diagnostics(data: &Value) -> Option<ScreenshotCaptureDiagnostics> {
    let capture = data.get("capture")?;
    let display_media_session_reused = capture
        .get("display_media_session_reused")
        .and_then(Value::as_bool);
    let capture_latency_ms = capture
        .get("capture_latency_ms")
        .and_then(Value::as_u64)
        .filter(|value| *value <= 30_000)
        .map(|value| value as u32);
    if display_media_session_reused.is_none() && capture_latency_ms.is_none() {
        return None;
    }
    Some(ScreenshotCaptureDiagnostics {
        display_media_session_reused,
        capture_latency_ms,
    })
}

pub fn parse_screenshot_payload(data: &Value) -> Result<ScreenshotCapture, ProductOSError> {
    let mode = data
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("viewport")
        .to_string();
    let warnings = data
        .get("warnings")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|w| w.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let capture_diagnostics = parse_capture_diagnostics(data);

    if let Some(chunks_arr) = data.get("chunks").and_then(|v| v.as_array()) {
        if !chunks_arr.is_empty() {
            let mut chunks = Vec::with_capacity(chunks_arr.len());
            for chunk in chunks_arr {
                let b64 = chunk
                    .get("png_base64")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        ProductOSError::GenericError(
                            "screenshot_result chunk missing png_base64".into(),
                        )
                    })?;
                let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64)
                    .map_err(|e| {
                    ProductOSError::GenericError(format!("invalid screenshot base64: {e}"))
                })?;
                let width = chunk.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                let height = chunk.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                chunks.push(ScreenshotChunkCapture { png, width, height });
            }
            if chunks.len() == 1 {
                let only = chunks.into_iter().next().unwrap();
                return Ok(ScreenshotCapture {
                    png: only.png,
                    width: only.width,
                    height: only.height,
                    mode,
                    warnings,
                    capture_diagnostics,
                    chunks: Vec::new(),
                });
            }
            return Ok(ScreenshotCapture {
                png: Vec::new(),
                width: 0,
                height: 0,
                mode,
                warnings,
                capture_diagnostics,
                chunks,
            });
        }
    }

    let b64 = data
        .get("png_base64")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            ProductOSError::GenericError("screenshot_result missing png_base64".into())
        })?;
    let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64)
        .map_err(|e| ProductOSError::GenericError(format!("invalid screenshot base64: {e}")))?;
    let width = data.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let height = data.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    Ok(ScreenshotCapture {
        png,
        width,
        height,
        mode,
        warnings,
        capture_diagnostics,
        chunks: Vec::new(),
    })
}

#[cfg(test)]
fn decode_screenshot_payload(data: &Value) -> Result<Vec<u8>, ProductOSError> {
    Ok(parse_screenshot_payload(data)?.png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn decode_screenshot_payload_roundtrip() {
        let png = vec![0x89, 0x50, 0x4e, 0x47];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let data = serde_json::json!({ "png_base64": b64, "width": 1, "height": 1 });
        let out = decode_screenshot_payload(&data).unwrap();
        assert_eq!(out, png);
    }

    #[test]
    fn decode_screenshot_payload_missing_field() {
        let err = decode_screenshot_payload(&serde_json::json!({})).unwrap_err();
        assert!(format!("{err}").contains("png_base64"));
    }

    #[test]
    fn screenshot_capture_diagnostics_accept_only_bounded_fields() {
        let png = base64::engine::general_purpose::STANDARD.encode([0x89, 0x50, 0x4e, 0x47]);
        let payload = serde_json::json!({
            "png_base64": png,
            "width": 1,
            "height": 1,
            "capture": {
                "display_media_session_reused": true,
                "capture_latency_ms": 42,
                "pageText": "must be ignored"
            }
        });
        let parsed = parse_screenshot_payload(&payload).unwrap();
        assert_eq!(
            parsed.capture_diagnostics,
            Some(ScreenshotCaptureDiagnostics {
                display_media_session_reused: Some(true),
                capture_latency_ms: Some(42),
            })
        );

        let oversized = serde_json::json!({
            "png_base64": png,
            "capture": { "capture_latency_ms": 30_001 }
        });
        let parsed = parse_screenshot_payload(&oversized).unwrap();
        assert_eq!(parsed.capture_diagnostics, None);
    }

    #[test]
    fn parse_screenshot_payload_chunks() {
        let png = vec![0x89, 0x50, 0x4e, 0x47];
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let data = serde_json::json!({
            "mode": "full",
            "chunks": [
                { "png_base64": b64, "width": 10, "height": 20 },
                { "png_base64": b64, "width": 10, "height": 20 }
            ]
        });
        let capture = parse_screenshot_payload(&data).unwrap();
        assert_eq!(capture.chunks.len(), 2);
        assert!(capture.png.is_empty());
    }

    #[test]
    fn from_query_maps_full_and_document() {
        assert_eq!(ScreenshotMode::from_query("full"), ScreenshotMode::Full);
        assert_eq!(ScreenshotMode::from_query("document"), ScreenshotMode::Full);
        assert_eq!(
            ScreenshotMode::from_query("viewport"),
            ScreenshotMode::Viewport
        );
        assert_eq!(
            ScreenshotMode::from_query("element"),
            ScreenshotMode::Element
        );
    }

    #[test]
    fn from_search_token_maps_automation_markers() {
        assert_eq!(
            ScreenshotMode::from_search_token("__full__"),
            ScreenshotMode::Full
        );
        assert_eq!(
            ScreenshotMode::from_search_token("__document__"),
            ScreenshotMode::Full
        );
        assert_eq!(
            ScreenshotMode::from_search_token("#btn"),
            ScreenshotMode::Element
        );
        assert_eq!(
            ScreenshotMode::from_search_token(""),
            ScreenshotMode::Viewport
        );
    }
}
