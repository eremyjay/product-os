//! Stdio framing: newline-delimited JSON and Content-Length headers.

use std::io::{BufRead, Write};

use serde_json::Value;

use crate::error::{FramingFailure, JsonRpcError, Result};

const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 8 * 1024;

/// Framing mode detected or selected for a stdio connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StdioFraming {
    /// One JSON object per line.
    #[default]
    NewlineDelimited,
    /// MCP-style Content-Length header framing.
    ContentLength,
}

/// Read one framed JSON-RPC message from a buffered reader.
pub fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<(String, StdioFraming)>> {
    let mut first_line = Vec::new();
    loop {
        first_line.clear();
        let read = read_bounded_line(reader, &mut first_line, MAX_MESSAGE_BYTES)?;
        if read == 0 {
            return Ok(None);
        }
        let trimmed = trim_line_ending(&first_line);
        if trimmed.is_empty() {
            continue;
        }
        let first_line_text = std::str::from_utf8(trimmed)
            .map_err(|_| JsonRpcError::Framing(FramingFailure::InvalidUtf8))?;
        if first_line_text
            .to_ascii_lowercase()
            .starts_with("content-length:")
        {
            if first_line.len() > MAX_HEADER_BYTES {
                return Err(JsonRpcError::Framing(FramingFailure::HeaderTooLarge));
            }
            let len = first_line_text
                .split_once(':')
                .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                .ok_or_else(|| JsonRpcError::Framing(FramingFailure::InvalidContentLength))?;
            if len > MAX_MESSAGE_BYTES {
                return Err(JsonRpcError::Framing(FramingFailure::MessageTooLarge));
            }
            let mut header_bytes = first_line.len();
            loop {
                let mut header_line = Vec::new();
                let read = read_bounded_line(reader, &mut header_line, MAX_HEADER_BYTES)?;
                if read == 0 {
                    return Err(JsonRpcError::Framing(FramingFailure::TruncatedHeaders));
                }
                header_bytes = header_bytes.saturating_add(header_line.len());
                if header_bytes > MAX_HEADER_BYTES {
                    return Err(JsonRpcError::Framing(FramingFailure::HeaderTooLarge));
                }
                if trim_line_ending(&header_line).is_empty() {
                    break;
                }
            }
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf)?;
            let msg = String::from_utf8(buf)
                .map_err(|_| JsonRpcError::Framing(FramingFailure::InvalidUtf8))?;
            return Ok(Some((msg, StdioFraming::ContentLength)));
        }
        let message = std::str::from_utf8(trimmed)
            .map_err(|_| JsonRpcError::Framing(FramingFailure::InvalidUtf8))?;
        return Ok(Some((message.to_string(), StdioFraming::NewlineDelimited)));
    }
}

fn trim_line_ending(line: &[u8]) -> &[u8] {
    let end = line
        .iter()
        .rposition(|byte| *byte != b'\r' && *byte != b'\n')
        .map_or(0, |index| index + 1);
    &line[..end]
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    line: &mut Vec<u8>,
    limit: usize,
) -> Result<usize> {
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(line.len());
        }
        let count = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |index| index + 1);
        if line.len().saturating_add(count) > limit {
            return Err(JsonRpcError::Framing(FramingFailure::LineTooLarge));
        }
        let line_ends = available[count - 1] == b'\n';
        line.extend_from_slice(&available[..count]);
        reader.consume(count);
        if line_ends {
            return Ok(line.len());
        }
    }
}

/// Write one framed JSON-RPC message.
pub fn write_message<W: Write>(writer: &mut W, value: &Value, framing: StdioFraming) -> Result<()> {
    let body = serde_json::to_string(value)?;
    match framing {
        StdioFraming::ContentLength => {
            write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
        }
        StdioFraming::NewlineDelimited => {
            writer.write_all(body.as_bytes())?;
            writer.write_all(b"\n")?;
        }
    }
    writer.flush()?;
    Ok(())
}

/// Write a newline-delimited message (client default).
pub fn write_line<W: Write>(writer: &mut W, value: &Value) -> Result<()> {
    write_message(writer, value, StdioFraming::NewlineDelimited)
}

/// Read lines until a response with the requested numeric id arrives.
pub fn read_until_id<R: BufRead>(reader: &mut R, want: u64) -> Result<Value> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Err(JsonRpcError::UnexpectedEof);
        }
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(line.trim())?;
        let id = v.get("id").and_then(|id| id.as_u64());
        if id == Some(want) {
            if let Some(err) = v.get("error") {
                let code = err.get("code").and_then(|value| value.as_i64());
                let msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("json-rpc error");
                return Err(JsonRpcError::RemoteResponse {
                    code,
                    message: msg.to_string(),
                });
            }
            return v
                .get("result")
                .cloned()
                .ok_or_else(|| JsonRpcError::Client("missing result".into()));
        }
    }
}
