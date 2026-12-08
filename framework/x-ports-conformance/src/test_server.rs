//! The local test server of the network's suite: endpoints on `127.0.0.1` that behave as a
//! [`TestEndpoint`] says and record the calls that reach them. It answers CORS, so a page's
//! network port can reach it too, and the paths of [`crate::test_server_control`], so a test
//! that cannot hold the server in its own process (a browser's) sets up endpoints and reads
//! their calls over HTTP. The program `x-ports-test-server` runs it on its own.
//!
//! This module is the one place of the framework that touches the computer: it listens on a
//! socket and serves on threads. It exists only natively and only for the tests of a network
//! port, so the lists of decision X-8 are lifted here and nowhere else.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::network::{ReceivedCall, TestEndpoint};
use crate::test_server_control::{ENDPOINTS_PATH, RECEIVED_PATH, UNREACHABLE_PATH};

/// How long a silent endpoint holds a connection without answering.
const SILENCE: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Endpoints {
    behaviour: BTreeMap<String, TestEndpoint>,
    received: BTreeMap<String, Vec<ReceivedCall>>,
}

/// A test server on a free port of `127.0.0.1`; it serves until the program ends.
#[derive(Clone)]
pub struct TestServer {
    address: String,
    endpoints: Arc<Mutex<Endpoints>>,
}

impl TestServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("the test server listens");
        let address = format!(
            "http://{}",
            listener.local_addr().expect("it has an address")
        );
        let server = Self {
            address,
            endpoints: Arc::new(Mutex::new(Endpoints::default())),
        };

        let serving = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let server = serving.clone();
                std::thread::spawn(move || serve(stream, &server));
            }
        });

        server
    }

    /// The server's address, e.g. `http://127.0.0.1:50123`.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The address of a new endpoint behaving as `endpoint`.
    pub fn endpoint(&self, endpoint: TestEndpoint) -> String {
        let mut endpoints = self.lock();
        let path = format!("/endpoint-{}", endpoints.behaviour.len());
        endpoints.behaviour.insert(path.clone(), endpoint);

        format!("{}{path}", self.address)
    }

    /// The calls the endpoint at `address` received.
    pub fn received(&self, address: &str) -> Vec<ReceivedCall> {
        let path = address.strip_prefix(&self.address).unwrap_or(address);

        self.lock().received.get(path).cloned().unwrap_or_default()
    }

    /// An address nothing listens on: a port that was free a moment ago.
    pub fn unreachable_address() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port is found");
        let address = listener.local_addr().expect("it has an address");
        drop(listener);

        format!("http://{address}/nobody")
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Endpoints> {
        self.endpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn serve(stream: TcpStream, server: &TestServer) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();

    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }

    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or_default();
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }

    if method == "OPTIONS" {
        let _ = writer.write_all(
            b"HTTP/1.1 204 No Content\r\naccess-control-allow-origin: *\r\naccess-control-allow-methods: GET, POST\r\naccess-control-allow-headers: *\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        );
        return;
    }

    if let Some(answer) = control_answer(server, &method, &path, &body) {
        write_answer(&mut writer, answer);
        return;
    }

    let (behaviour, earlier_calls) = {
        let mut endpoints = server.lock();
        let behaviour = endpoints.behaviour.get(&path).cloned();
        let received = endpoints.received.entry(path).or_default();
        received.push(ReceivedCall {
            method,
            headers,
            body,
        });

        (behaviour, received.len() - 1)
    };

    let answer = match behaviour {
        None => Some((404, b"no such endpoint".to_vec())),
        Some(TestEndpoint::Answer { status, body }) => Some((status, body)),
        Some(TestEndpoint::ClosesFirstThenAnswers { body }) if earlier_calls > 0 => {
            Some((200, body))
        }
        Some(TestEndpoint::ClosesFirstThenAnswers { .. }) => None,
        Some(TestEndpoint::Silent) => {
            std::thread::sleep(SILENCE);
            None
        }
    };

    if let Some(answer) = answer {
        write_answer(&mut writer, answer);
    }
}

/// The answer to a call of the server's control; `None` for a call of an endpoint.
fn control_answer(
    server: &TestServer,
    method: &str,
    path: &str,
    body: &[u8],
) -> Option<(u16, Vec<u8>)> {
    if method == "POST" && path == ENDPOINTS_PATH {
        let answer = match serde_json::from_slice::<TestEndpoint>(body) {
            Ok(endpoint) => (200, server.endpoint(endpoint).into_bytes()),
            Err(error) => (400, format!("no endpoint: {error}").into_bytes()),
        };

        return Some(answer);
    }

    if method == "GET" && path == UNREACHABLE_PATH {
        return Some((200, TestServer::unreachable_address().into_bytes()));
    }

    let endpoint_path = path.strip_prefix(RECEIVED_PATH)?;
    if method != "GET" {
        return None;
    }
    let received = server.lock().received.get(endpoint_path).cloned();
    let calls = serde_json::to_vec(&received.unwrap_or_default()).expect("calls are JSON");

    Some((200, calls))
}

fn write_answer(writer: &mut TcpStream, (status, body): (u16, Vec<u8>)) {
    let head = format!(
        "HTTP/1.1 {status} Test\r\ncontent-length: {}\r\naccess-control-allow-origin: *\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = writer.write_all(head.as_bytes());
    let _ = writer.write_all(&body);
}
