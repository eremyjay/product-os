//! VM-local SOCKS5 adapter for the Product OS Relay workload TUN.
//!
//! TCP CONNECT is forwarded to the host-owned authenticated SOCKS agent. UDP
//! ASSOCIATE is translated to the agent's authenticated framed capture channel,
//! allowing a guest TUN to carry DNS and QUIC without making a host UDP socket
//! reachable from the guest network.

use std::io::{self, Error, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const CAPTURE_MAGIC: &[u8] = b"RPU\x02";
const CAPTURE_DATAGRAM: u8 = 1;
const CAPTURE_RESPONSE: u8 = 0x81;
static NEXT_FLOW_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct Upstream {
    endpoint: String,
    token: String,
    application_id: String,
}

fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidInput, message)
}

fn required(name: &str) -> Result<String, Error> {
    std::env::var(name).map_err(|_| invalid("missing required relay adapter configuration"))
}

fn parse_upstream(url: &str) -> Result<(String, String), Error> {
    let authority = url
        .strip_prefix("socks5://")
        .ok_or_else(|| invalid("upstream proxy must be socks5://"))?;
    let (credentials, endpoint) = authority
        .rsplit_once('@')
        .ok_or_else(|| invalid("upstream proxy must be authenticated"))?;
    let (_, token) = credentials
        .split_once(':')
        .ok_or_else(|| invalid("upstream proxy credential is malformed"))?;
    if endpoint.is_empty() || token.is_empty() {
        return Err(invalid("upstream proxy credential is malformed"));
    }
    Ok((endpoint.into(), token.into()))
}

fn read_exact(stream: &mut TcpStream, length: usize) -> Result<Vec<u8>, Error> {
    let mut value = vec![0; length];
    stream.read_exact(&mut value)?;
    Ok(value)
}

fn socks_address(stream: &mut TcpStream, atyp: u8) -> Result<Vec<u8>, Error> {
    let mut value = vec![atyp];
    match atyp {
        1 => value.extend(read_exact(stream, 6)?),
        4 => value.extend(read_exact(stream, 18)?),
        3 => {
            let length = read_exact(stream, 1)?[0] as usize;
            if length == 0 {
                return Err(invalid("SOCKS hostname is empty"));
            }
            value.push(length as u8);
            value.extend(read_exact(stream, length + 2)?);
        }
        _ => return Err(invalid("unsupported SOCKS address type")),
    }
    Ok(value)
}

fn socks_reply(stream: &mut TcpStream, status: u8, address: SocketAddr) -> Result<(), Error> {
    let mut reply = vec![5, status, 0];
    match address.ip() {
        std::net::IpAddr::V4(ip) => {
            reply.push(1);
            reply.extend(ip.octets());
        }
        std::net::IpAddr::V6(ip) => {
            reply.push(4);
            reply.extend(ip.octets());
        }
    }
    reply.extend(address.port().to_be_bytes());
    stream.write_all(&reply)
}

fn upstream_socks(mut upstream: TcpStream, source: &Upstream) -> Result<TcpStream, Error> {
    upstream.write_all(&[5, 1, 2])?;
    if read_exact(&mut upstream, 2)? != [5, 2] {
        return Err(Error::new(ErrorKind::PermissionDenied, "upstream SOCKS authentication unavailable"));
    }
    let application = source.application_id.as_bytes();
    let token = source.token.as_bytes();
    if application.is_empty() || application.len() > 255 || token.is_empty() || token.len() > 255 {
        return Err(invalid("relay application identity or credential is invalid"));
    }
    upstream.write_all(&[1, application.len() as u8])?;
    upstream.write_all(application)?;
    upstream.write_all(&[token.len() as u8])?;
    upstream.write_all(token)?;
    if read_exact(&mut upstream, 2)? != [1, 0] {
        return Err(Error::new(ErrorKind::PermissionDenied, "upstream SOCKS credential rejected"));
    }
    Ok(upstream)
}

fn bridge_tcp(mut client: TcpStream, request: Vec<u8>, source: Upstream) -> Result<(), Error> {
    let upstream = TcpStream::connect(&source.endpoint)?;
    let mut upstream = upstream_socks(upstream, &source)?;
    upstream.write_all(&request)?;
    let header = read_exact(&mut upstream, 4)?;
    let address = socks_address(&mut upstream, header[3])?;
    client.write_all(&header)?;
    client.write_all(&address)?;
    if header[1] != 0 {
        return Ok(());
    }
    let mut client_reader = client.try_clone()?;
    let mut upstream_writer = upstream.try_clone()?;
    let uplink = thread::spawn(move || io::copy(&mut client_reader, &mut upstream_writer));
    let _ = io::copy(&mut upstream, &mut client);
    let _ = uplink.join();
    Ok(())
}

fn write_capture(stream: &mut TcpStream, frame: &[u8]) -> Result<(), Error> {
    if frame.is_empty() || frame.len() > 65_535 {
        return Err(invalid("invalid relay UDP frame"));
    }
    stream.write_all(&(frame.len() as u32).to_be_bytes())?;
    stream.write_all(frame)?;
    stream.flush()
}

fn read_capture(stream: &mut TcpStream) -> Result<Vec<u8>, Error> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > 65_535 {
        return Err(invalid("invalid relay UDP response"));
    }
    read_exact(stream, length)
}

fn bridge_udp(mut control: TcpStream, source: Upstream) -> Result<(), Error> {
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    udp.set_read_timeout(Some(Duration::from_millis(250)))?;
    socks_reply(&mut control, 0, udp.local_addr()?)?;

    let mut capture = TcpStream::connect(&source.endpoint)?;
    let application = source.application_id.as_bytes();
    let token = source.token.as_bytes();
    if application.is_empty() || application.len() > 255 || token.is_empty() || token.len() > 255 {
        return Err(invalid("relay application identity or credential is invalid"));
    }
    capture.write_all(CAPTURE_MAGIC)?;
    capture.write_all(&[application.len() as u8])?;
    capture.write_all(application)?;
    capture.write_all(&[token.len() as u8])?;
    capture.write_all(token)?;
    if read_exact(&mut capture, 1)? != [0] {
        return Err(Error::new(ErrorKind::PermissionDenied, "relay UDP credential rejected"));
    }

    let flow_id = NEXT_FLOW_ID.fetch_add(1, Ordering::Relaxed);
    let response_udp = udp.try_clone()?;
    let mut response_capture = capture.try_clone()?;
    let client_address = Arc::new(Mutex::new(None::<SocketAddr>));
    let response_client_address = Arc::clone(&client_address);
    let responses = thread::spawn(move || -> Result<(), Error> {
        loop {
            let frame = read_capture(&mut response_capture)?;
            if frame.len() < 10 || frame[0] != CAPTURE_RESPONSE || frame[1..9] != flow_id.to_be_bytes() {
                return Err(invalid("unexpected relay UDP response"));
            }
            if let Some(destination) = *response_client_address
                .lock()
                .map_err(|_| Error::other("relay UDP client address lock poisoned"))?
            {
                response_udp.send_to(&frame[9..], destination)?;
            }
        }
    });

    // SOCKS UDP clients and the adapter share one network namespace. Keeping
    // the selected client address means no other local process can receive
    // replies from this association.
    let mut client = None::<SocketAddr>;
    let mut packet = [0_u8; 65_535];
    control.set_nonblocking(true)?;
    loop {
        match udp.recv_from(&mut packet) {
            Ok((length, address)) => {
                if client.is_some_and(|known| known != address) {
                    continue;
                }
                client = Some(address);
                *client_address
                    .lock()
                    .map_err(|_| Error::other("relay UDP client address lock poisoned"))? = client;
                let mut frame = Vec::with_capacity(9 + length);
                frame.push(CAPTURE_DATAGRAM);
                frame.extend(flow_id.to_be_bytes());
                frame.extend(&packet[..length]);
                write_capture(&mut capture, &frame)?;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock || error.kind() == ErrorKind::TimedOut => {
                let mut probe = [0_u8; 1];
                match control.peek(&mut probe) {
                    Ok(0) => break,
                    Ok(_) => return Err(invalid("unexpected SOCKS UDP control data")),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {},
                    Err(error) => return Err(error),
                }
            }
            Err(error) => return Err(error),
        }
        if responses.is_finished() {
            return Err(Error::new(ErrorKind::ConnectionAborted, "relay UDP response channel closed"));
        }
    }
    let _ = responses.join();
    Ok(())
}

fn bridge(mut client: TcpStream, source: Upstream) -> Result<(), Error> {
    let greeting = read_exact(&mut client, 2)?;
    if greeting[0] != 5 || !read_exact(&mut client, greeting[1] as usize)?.contains(&0) {
        client.write_all(&[5, 0xff])?;
        return Err(invalid("VM adapter requires SOCKS5 no-auth"));
    }
    client.write_all(&[5, 0])?;
    let mut header = [0_u8; 4];
    client.read_exact(&mut header)?;
    if header[0] != 5 || !matches!(header[1], 1 | 3) {
        client.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0])?;
        return Err(invalid("unsupported SOCKS command"));
    }
    let address = socks_address(&mut client, header[3])?;
    let mut request = header.to_vec();
    // `header` already contains ATYP. `socks_address` retains ATYP so it can
    // also be used to copy an upstream response; omit it here.
    request.extend_from_slice(&address[1..]);
    match request[1] {
        1 => bridge_tcp(client, request, source),
        3 => bridge_udp(client, source),
        _ => unreachable!(),
    }
}

fn run() -> Result<(), Error> {
    let (endpoint, token) = parse_upstream(&required("PRODUCT_OS_VM_SOCKS5_PROXY")?)?;
    let application_id = std::env::var("PRODUCT_OS_VM_SOURCE_APPLICATION_ID")
        .unwrap_or_else(|_| "com.productos.vm.workload".into());
    let source = Upstream { endpoint, token, application_id };
    let listener = TcpListener::bind("127.0.0.1:1080")?;
    eprintln!("product-os-vm: local TCP/UDP relay adapter listening on 127.0.0.1:1080");
    for client in listener.incoming() {
        let source = source.clone();
        thread::spawn(move || {
            if let Err(error) = client.and_then(|socket| bridge(socket, source)) {
                eprintln!("product-os-vm: local relay adapter connection closed: {error}");
            }
        });
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("product-os-vm: local relay adapter failed: {error}");
        std::process::exit(1);
    }
}
