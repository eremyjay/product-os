//! Fixed local console producer for the opt-in visual Chromium fixture.
//!
//! This bridge intentionally talks only to the fixture's loopback DevTools
//! endpoint. It never consumes a URL, Chrome target, or command from a relay
//! request. The public side is the owner-only `<vm-id>.sock` protocol shared
//! with the relay gateway.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::env;
use std::fs;
use std::io::{Error, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

const MAXIMUM_FRAME_BYTES: usize = 1_048_576;
const DISPLAY_INTERVAL: Duration = Duration::from_millis(250);

/// Serves one fixed visual Chromium console endpoint for a registered VM.
pub(crate) fn serve(arguments: &mut impl Iterator<Item = String>) -> Result<(), Error> {
    super::no_extra_arguments(arguments)?;
    let vm_id = env::var("PRODUCT_OS_VM_VISUAL_CONSOLE_VM_ID")
        .map_err(|_| super::invalid("set PRODUCT_OS_VM_VISUAL_CONSOLE_VM_ID"))?;
    super::validate_vm_id(&vm_id)?;
    let directory = env::var_os("PRODUCT_OS_VM_CONSOLE_SOCKET_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| super::invalid("set PRODUCT_OS_VM_CONSOLE_SOCKET_DIR"))?;
    let metadata = fs::metadata(&directory).map_err(|error| {
        Error::new(
            error.kind(),
            format!("VM console socket directory is unavailable: {error}"),
        )
    })?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(super::invalid(
            "VM console socket directory must be owner-only",
        ));
    }
    let socket = directory.join(format!("{vm_id}.sock"));
    if socket.exists() {
        return Err(Error::new(
            ErrorKind::AlreadyExists,
            "VM console socket already exists; refuse to replace it",
        ));
    }
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    println!(
        "Visual Chromium console: {}\n  VM: {vm_id}\n  policy: fixed loopback DevTools endpoint and owner-only Unix socket",
        socket.display()
    );
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                thread::spawn(|| {
                    if let Err(error) = serve_client(stream) {
                        eprintln!("product-os-vm: visual console session ended: {error}");
                    }
                });
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn serve_client(mut console: UnixStream) -> Result<(), Error> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new("product_os.vm.visual_console_session", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
        console.set_nonblocking(true)?;
        let mut devtools = DevTools::connect()?;
        let mut received = Vec::new();
        let mut display_sequence = 0_u64;
        let mut next_display = Instant::now();
        let mut pointer = (0_u16, 0_u16);
        loop {
            fill(&mut console, &mut received)?;
            while let Some((kind, payload)) = take_console_frame(&mut received)? {
                dispatch_input(&mut devtools, kind, &payload, &mut pointer)?;
            }
            if Instant::now() >= next_display {
                display_sequence = display_sequence.checked_add(1).ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "VM console display sequence exhausted",
                    )
                })?;
                let jpeg = devtools.capture_jpeg()?;
                write_display(&mut console, display_sequence, &jpeg)?;
                next_display = Instant::now() + DISPLAY_INTERVAL;
            }
            thread::sleep(Duration::from_millis(10));
        }
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() { product_os_log_trace::spans::SpanOutcome::Completed } else { product_os_log_trace::spans::SpanOutcome::Failed });
        result
    }

fn fill(stream: &mut UnixStream, received: &mut Vec<u8>) -> Result<(), Error> {
    let mut buffer = [0_u8; 8192];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    "console client closed",
                ))
            }
            Ok(count) => received.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

fn take_console_frame(received: &mut Vec<u8>) -> Result<Option<(u8, Vec<u8>)>, Error> {
    if received.len() < 4 {
        return Ok(None);
    }
    let length = u32::from_be_bytes(received[..4].try_into().expect("four bytes")) as usize;
    if length == 0 || length > MAXIMUM_FRAME_BYTES {
        return Err(super::invalid("VM console input frame is invalid"));
    }
    if received.len() < 4 + length {
        return Ok(None);
    }
    let frame = received.drain(..4 + length).collect::<Vec<_>>();
    Ok(Some((frame[4], frame[5..].to_vec())))
}

fn dispatch_input(
    devtools: &mut DevTools,
    kind: u8,
    payload: &[u8],
    pointer: &mut (u16, u16),
) -> Result<(), Error> {
    if payload.len() < 8 {
        return Err(super::invalid("VM console input is malformed"));
    }
    match kind {
        1 if payload.len() == 11 => {
            let usage = u16::from_be_bytes(payload[8..10].try_into().expect("usage"));
            let pressed = match payload[10] {
                0 => false,
                1 => true,
                _ => return Err(super::invalid("VM console key state is invalid")),
            };
            // The shared protocol permits more HID usages than this small
            // Chromium fixture maps. Ignore an unsupported valid key instead
            // of closing the entire console connection.
            let Ok((key, code, key_code)) = hid_key(usage) else {
                return Ok(());
            };
            devtools.command(
                "Input.dispatchKeyEvent",
                json!({
                    "type": if pressed { "keyDown" } else { "keyUp" },
                    "key": key,
                    "code": code,
                    "windowsVirtualKeyCode": key_code,
                    "nativeVirtualKeyCode": key_code,
                }),
            )?;
        }
        2 if payload.len() == 12 => {
            let x = u16::from_be_bytes(payload[8..10].try_into().expect("x"));
            let y = u16::from_be_bytes(payload[10..12].try_into().expect("y"));
            *pointer = (x, y);
            devtools.command(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": x, "y": y }),
            )?;
        }
        3 if payload.len() == 10 => {
            let Ok(button) = devtools_mouse_button(payload[8]) else {
                return Ok(());
            };
            let pressed = match payload[9] {
                0 => false,
                1 => true,
                _ => return Err(super::invalid("VM console pointer state is invalid")),
            };
            devtools.command(
                "Input.dispatchMouseEvent",
                json!({
                    "type": if pressed { "mousePressed" } else { "mouseReleased" },
                    "x": pointer.0,
                    "y": pointer.1,
                    "button": button,
                    "clickCount": 1,
                }),
            )?;
        }
        _ => return Err(super::invalid("VM console input frame is invalid")),
    }
    Ok(())
}

fn devtools_mouse_button(button: u8) -> Result<&'static str, Error> {
    match button {
        1 => Ok("left"),
        2 => Ok("middle"),
        3 => Ok("right"),
        4 => Ok("back"),
        5 => Ok("forward"),
        _ => Err(super::invalid("VM console pointer button is invalid")),
    }
}

fn hid_key(usage: u16) -> Result<(&'static str, &'static str, u16), Error> {
    const LETTERS: [&str; 26] = [
        "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R",
        "S", "T", "U", "V", "W", "X", "Y", "Z",
    ];
    if (4..=29).contains(&usage) {
        let letter = LETTERS[usize::from(usage - 4)];
        let code = match letter {
            "A" => "KeyA",
            "B" => "KeyB",
            "C" => "KeyC",
            "D" => "KeyD",
            "E" => "KeyE",
            "F" => "KeyF",
            "G" => "KeyG",
            "H" => "KeyH",
            "I" => "KeyI",
            "J" => "KeyJ",
            "K" => "KeyK",
            "L" => "KeyL",
            "M" => "KeyM",
            "N" => "KeyN",
            "O" => "KeyO",
            "P" => "KeyP",
            "Q" => "KeyQ",
            "R" => "KeyR",
            "S" => "KeyS",
            "T" => "KeyT",
            "U" => "KeyU",
            "V" => "KeyV",
            "W" => "KeyW",
            "X" => "KeyX",
            "Y" => "KeyY",
            _ => "KeyZ",
        };
        return Ok((letter, code, u16::from(letter.as_bytes()[0])));
    }
    match usage {
        30 => Ok(("1", "Digit1", 49)),
        31 => Ok(("2", "Digit2", 50)),
        32 => Ok(("3", "Digit3", 51)),
        33 => Ok(("4", "Digit4", 52)),
        34 => Ok(("5", "Digit5", 53)),
        35 => Ok(("6", "Digit6", 54)),
        36 => Ok(("7", "Digit7", 55)),
        37 => Ok(("8", "Digit8", 56)),
        38 => Ok(("9", "Digit9", 57)),
        39 => Ok(("0", "Digit0", 48)),
        40 => Ok(("Enter", "Enter", 13)),
        41 => Ok(("Escape", "Escape", 27)),
        42 => Ok(("Backspace", "Backspace", 8)),
        43 => Ok(("Tab", "Tab", 9)),
        44 => Ok((" ", "Space", 32)),
        79 => Ok(("ArrowRight", "ArrowRight", 39)),
        80 => Ok(("ArrowLeft", "ArrowLeft", 37)),
        81 => Ok(("ArrowDown", "ArrowDown", 40)),
        82 => Ok(("ArrowUp", "ArrowUp", 38)),
        _ => Err(super::invalid("VM console keyboard usage is unsupported")),
    }
}

fn write_display(stream: &mut UnixStream, sequence: u64, jpeg: &[u8]) -> Result<(), Error> {
    if jpeg.is_empty() || jpeg.len() > MAXIMUM_FRAME_BYTES - 11 {
        return Err(super::invalid("VM console display frame is invalid"));
    }
    let length = 11 + jpeg.len();
    stream.write_all(&(length as u32).to_be_bytes())?;
    stream.write_all(&[16])?;
    stream.write_all(&sequence.to_be_bytes())?;
    stream.write_all(&[1, 1])?;
    stream.write_all(jpeg)
}

struct DevTools {
    socket: TcpStream,
    next_id: u64,
}

impl DevTools {
    fn connect() -> Result<Self, Error> {
        let port = env::var("PRODUCT_OS_VM_VISUAL_DEVTOOLS_PORT")
            .ok()
            .map(|value| value.parse::<u16>())
            .transpose()
            .map_err(|_| super::invalid("PRODUCT_OS_VM_VISUAL_DEVTOOLS_PORT must be a port"))?
            .unwrap_or(9224);
        let target = page_websocket_path(port)?;
        let mut socket = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))?;
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        socket.set_write_timeout(Some(Duration::from_secs(10)))?;
        let key = "MDEyMzQ1Njc4OWFiY2RlZg==";
        write!(
            socket,
            "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )?;
        let response = read_http_headers(&mut socket)?;
        if !response.starts_with("HTTP/1.1 101 ") {
            return Err(Error::new(
                ErrorKind::ConnectionRefused,
                "DevTools WebSocket upgrade failed",
            ));
        }
        let expected = websocket_accept(key);
        let accepted = response.lines().any(|line| {
            line.split_once(':').is_some_and(|(name, value)| {
                name.eq_ignore_ascii_case("Sec-WebSocket-Accept") && value.trim() == expected
            })
        });
        if !accepted {
            return Err(Error::new(
                ErrorKind::ConnectionRefused,
                "DevTools WebSocket handshake is invalid",
            ));
        }
        Ok(Self { socket, next_id: 1 })
    }

    fn command(&mut self, method: &str, params: Value) -> Result<Value, Error> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| Error::other("DevTools request ID exhausted"))?;
        let payload = serde_json::to_vec(&json!({ "id": id, "method": method, "params": params }))
            .map_err(|_| Error::other("could not encode DevTools command"))?;
        websocket_write(&mut self.socket, &payload)?;
        loop {
            let message = websocket_read(&mut self.socket)?;
            let response: Value = serde_json::from_slice(&message).map_err(|_| {
                Error::new(ErrorKind::InvalidData, "DevTools returned invalid JSON")
            })?;
            if response.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if response.get("error").is_some() {
                return Err(Error::other("DevTools rejected the fixed console action"));
            }
            return Ok(response);
        }
    }

    fn capture_jpeg(&mut self) -> Result<Vec<u8>, Error> {
        let response = self.command(
            "Page.captureScreenshot",
            json!({ "format": "jpeg", "quality": 65 }),
        )?;
        let encoded = response
            .pointer("/result/data")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidData,
                    "DevTools screenshot response is malformed",
                )
            })?;
        STANDARD
            .decode(encoded)
            .map_err(|_| Error::new(ErrorKind::InvalidData, "DevTools screenshot is invalid"))
    }
}

fn page_websocket_path(port: u16) -> Result<String, Error> {
    let mut socket = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))?;
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        socket,
        "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )?;
    let response = read_http_response(&mut socket)?;
    let (_, body) = response
        .split_once("\r\n\r\n")
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "DevTools HTTP response is invalid"))?;
    let targets: Value = serde_json::from_str(body)
        .map_err(|_| Error::new(ErrorKind::InvalidData, "DevTools target list is invalid"))?;
    let endpoint = targets
        .as_array()
        .and_then(|targets| {
            targets.iter().find_map(|target| {
                (target.get("type").and_then(Value::as_str) == Some("page"))
                    .then(|| target.get("webSocketDebuggerUrl").and_then(Value::as_str))
                    .flatten()
            })
        })
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "visual Chromium has no page target"))?;
    parse_loopback_websocket_path(endpoint, port)
}

fn read_http_response(stream: &mut TcpStream) -> Result<String, Error> {
    let mut received = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        received.extend_from_slice(&buffer[..count]);
        if received.len() > MAXIMUM_FRAME_BYTES {
            return Err(super::invalid("DevTools target list is too large"));
        }
    }
    String::from_utf8(received).map_err(|_| {
        Error::new(
            ErrorKind::InvalidData,
            "DevTools HTTP response is not UTF-8",
        )
    })
}

fn read_http_headers(stream: &mut TcpStream) -> Result<String, Error> {
    let mut received = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "DevTools HTTP headers ended early",
            ));
        }
        received.extend_from_slice(&buffer[..count]);
        if received.len() > 64 * 1024 {
            return Err(super::invalid("DevTools HTTP headers are too large"));
        }
        if received.windows(4).any(|window| window == b"\r\n\r\n") {
            return String::from_utf8(received).map_err(|_| {
                Error::new(
                    ErrorKind::InvalidData,
                    "DevTools HTTP headers are not UTF-8",
                )
            });
        }
    }
}

fn parse_loopback_websocket_path(endpoint: &str, port: u16) -> Result<String, Error> {
    let authority = format!("ws://127.0.0.1:{port}");
    let path = endpoint
        .strip_prefix(&authority)
        .ok_or_else(|| super::invalid("DevTools target is not the configured loopback page"))?;
    if !path.starts_with("/devtools/page/") || endpoint.contains(['\r', '\n', '\0']) {
        return Err(super::invalid(
            "DevTools target is not the configured loopback page",
        ));
    }
    Ok(path.to_owned())
}

fn websocket_accept(key: &str) -> String {
    let mut digest = Sha1::new();
    digest.update(key.as_bytes());
    digest.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    STANDARD.encode(digest.finalize())
}

fn websocket_write(stream: &mut TcpStream, payload: &[u8]) -> Result<(), Error> {
    if payload.len() > MAXIMUM_FRAME_BYTES {
        return Err(super::invalid("DevTools command is too large"));
    }
    let mut header = vec![0x81];
    match payload.len() {
        0..=125 => header.push(0x80 | payload.len() as u8),
        126..=65_535 => {
            header.push(0x80 | 126);
            header.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        _ => {
            header.push(0x80 | 127);
            header.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
    }
    let mask = [0x53, 0x72, 0x90, 0x1c];
    header.extend_from_slice(&mask);
    stream.write_all(&header)?;
    for (index, byte) in payload.iter().enumerate() {
        stream.write_all(&[*byte ^ mask[index % mask.len()]])?;
    }
    Ok(())
}

fn websocket_read(stream: &mut TcpStream) -> Result<Vec<u8>, Error> {
    let mut head = [0_u8; 2];
    stream.read_exact(&mut head)?;
    if head[0] != 0x81 || head[1] & 0x80 != 0 {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "DevTools WebSocket frame is invalid",
        ));
    }
    let length = match head[1] & 0x7f {
        value @ 0..=125 => usize::from(value),
        126 => {
            let mut bytes = [0_u8; 2];
            stream.read_exact(&mut bytes)?;
            usize::from(u16::from_be_bytes(bytes))
        }
        _ => {
            let mut bytes = [0_u8; 8];
            stream.read_exact(&mut bytes)?;
            usize::try_from(u64::from_be_bytes(bytes))
                .map_err(|_| super::invalid("DevTools frame is too large"))?
        }
    };
    if length > MAXIMUM_FRAME_BYTES {
        return Err(super::invalid("DevTools frame is too large"));
    }
    let mut payload = vec![0_u8; length];
    stream.read_exact(&mut payload)?;
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_configured_loopback_devtools_target() {
        assert_eq!(
            parse_loopback_websocket_path("ws://127.0.0.1:9224/devtools/page/a", 9224).unwrap(),
            "/devtools/page/a"
        );
        assert!(parse_loopback_websocket_path("ws://example.test/devtools/page/a", 9224).is_err());
        assert!(
            parse_loopback_websocket_path("ws://127.0.0.1:9225/devtools/page/a", 9224).is_err()
        );
    }

    #[test]
    fn limits_input_to_known_hid_keys() {
        assert_eq!(hid_key(4).unwrap(), ("A", "KeyA", 65));
        assert_eq!(hid_key(30).unwrap(), ("1", "Digit1", 49));
        assert_eq!(hid_key(40).unwrap(), ("Enter", "Enter", 13));
        assert!(hid_key(0).is_err());
    }

    #[test]
    fn uses_the_shared_one_based_pointer_button_contract() {
        assert_eq!(devtools_mouse_button(1).unwrap(), "left");
        assert_eq!(devtools_mouse_button(2).unwrap(), "middle");
        assert_eq!(devtools_mouse_button(3).unwrap(), "right");
        assert_eq!(devtools_mouse_button(4).unwrap(), "back");
        assert_eq!(devtools_mouse_button(5).unwrap(), "forward");
        assert!(devtools_mouse_button(0).is_err());
        assert!(devtools_mouse_button(6).is_err());
    }
}
