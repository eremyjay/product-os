//! Local HTTP fixture for Hyper integration tests.
#![allow(dead_code)] // Each integration test binary uses a different subset.
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Debug)]
#[allow(dead_code)] // Each integration test binary uses a different subset.
pub struct RecordedRequest {
    pub line: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub struct HttpFixture {
    address: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    responses: Arc<Mutex<BTreeMap<String, (u16, Vec<(String, String)>)>>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl HttpFixture {
    pub fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let responses = Arc::new(Mutex::new(
            BTreeMap::<String, (u16, Vec<(String, String)>)>::new(),
        ));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_requests = Arc::clone(&requests);
        let worker_responses = Arc::clone(&responses);
        let worker_stop = Arc::clone(&stop);
        let worker = thread::spawn(move || {
            while !worker_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        // Accepted sockets can inherit nonblocking mode on some platforms.
                        socket.set_nonblocking(false).unwrap();
                        socket
                            .set_read_timeout(Some(Duration::from_secs(2)))
                            .unwrap();
                        let mut reader = BufReader::new(socket.try_clone().unwrap());
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            continue;
                        }
                        let mut headers = Vec::new();
                        loop {
                            let mut header = String::new();
                            if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                                break;
                            }
                            if let Some((key, value)) = header.split_once(':') {
                                headers.push((key.to_ascii_lowercase(), value.trim().to_owned()));
                            }
                        }
                        let length = headers
                            .iter()
                            .find(|(key, _)| key == "content-length")
                            .and_then(|(_, value)| value.parse::<usize>().ok())
                            .unwrap_or(0);
                        let mut body = vec![0; length];
                        if headers.iter().any(|(key, value)| {
                            key == "transfer-encoding" && value.eq_ignore_ascii_case("chunked")
                        }) {
                            loop {
                                let mut size = String::new();
                                if reader.read_line(&mut size).unwrap_or(0) == 0 {
                                    break;
                                }
                                let length = usize::from_str_radix(
                                    size.trim().split(';').next().unwrap_or(""),
                                    16,
                                )
                                .unwrap_or(0);
                                if length == 0 {
                                    let mut trailer = String::new();
                                    let _ = reader.read_line(&mut trailer);
                                    break;
                                }
                                let start = body.len();
                                body.resize(start + length, 0);
                                if reader.read_exact(&mut body[start..]).is_err() {
                                    break;
                                }
                                let mut crlf = [0; 2];
                                if reader.read_exact(&mut crlf).is_err() {
                                    break;
                                }
                            }
                        } else if reader.read_exact(&mut body).is_err() {
                            continue;
                        }
                        let route = line.split_whitespace().nth(1).unwrap_or("").to_owned();
                        let is_head = line.starts_with("HEAD ");
                        worker_requests.lock().unwrap().push(RecordedRequest {
                            line,
                            headers,
                            body,
                        });
                        if route == "/delay" {
                            thread::sleep(Duration::from_millis(150));
                        }
                        let configured = worker_responses.lock().unwrap().get(&route).cloned();
                        if let Some((status, headers)) = configured {
                            let extra: String = headers
                                .iter()
                                .map(|(name, value)| format!("{name}: {value}\r\n"))
                                .collect();
                            let response = format!("HTTP/1.1 {status} Test\r\n{extra}Content-Length: 2\r\nConnection: close\r\n\r\n");
                            let _ = socket.write_all(response.as_bytes());
                            if !is_head {
                                let _ = socket.write_all(b"ok");
                            }
                            continue;
                        }
                        let extra = match route.as_str() {
                            "/redirect/2" => "Location: /redirect/1\r\n",
                            "/redirect/1" => "Location: /get\r\n",
                            "/redirect-to" => "Location: /cookie/set\r\n",
                            "/cookie/set" => "Set-Cookie: fulltest=working; Path=/\r\n",
                            _ => "",
                        };
                        let status = if extra.starts_with("Location:") {
                            "302 Found"
                        } else {
                            "200 OK"
                        };
                        let body = r#"{"ok":true}"#;
                        let response = format!("HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                        let _ = socket.write_all(response.as_bytes());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(error) => panic!("fixture accept failed: {error}"),
                }
            }
        });
        Self {
            address,
            requests,
            responses,
            stop,
            worker: Some(worker),
        }
    }

    pub fn url(&self, route: &str) -> String {
        format!("http://{}{route}", self.address)
    }

    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn respond(&self, route: &str, status: u16, headers: &[(&str, &str)]) {
        self.responses.lock().unwrap().insert(
            route.to_owned(),
            (
                status,
                headers
                    .iter()
                    .map(|(name, value)| (name.to_string(), value.to_string()))
                    .collect(),
            ),
        );
    }
}

impl Drop for HttpFixture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.join().unwrap();
        }
    }
}

pub mod scripted;
