//! The local test server of the connection's suite: HTTP/2 over TLS 1.3 on `127.0.0.1`, with a
//! self-signed certificate made for the run, which the port under test pins as a client does the
//! certificate of a gateway (MS-44). An endpoint behaves as a [`TestEndpoint`] says and records
//! what it saw ([`Observed`]); a second listener takes TCP connections and never answers them,
//! and a closed port is the refused connection.
//!
//! Like [`crate::test_server`], this module touches the computer: it listens on sockets and
//! serves on a thread with a runtime of its own. It exists only natively and only for the tests
//! of a connection port, so the lists of decision X-8 are lifted here and nowhere else.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use bytes::Bytes;
use h2::server::SendResponse;
use h2::{RecvStream, SendStream};
use http::{Request, Response};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio_rustls::TlsAcceptor;
use x_ports::connection::{ConnectionRequest, MAX_CHUNK_BYTES};

use crate::connection::{ANSWER_HEADER, ANSWER_VALUE, OPENING_HEADER, Observed, TestEndpoint};

/// The window the server gives a client for what it sends: 64 KiB, the protocol's default.
const WINDOW_BYTES: u32 = 65_535;

/// How long the server waits before it breaks a connection it has sent its bytes on.
const BREAK_AFTER: std::time::Duration = std::time::Duration::from_millis(200);

/// How long the server waits between the end of its stream and the reset that follows it.
const CLOSE_AFTER: std::time::Duration = std::time::Duration::from_millis(20);

/// The size of the pieces the server sends when it sends a prepared answer.
const PIECE_BYTES: usize = 4096;

struct Endpoint {
    behaviour: TestEndpoint,
    observed: Observed,
    /// After it opened, the server stops serving the connection altogether: no pong to a ping,
    /// no byte read or sent. A dead path, as far as the client can tell.
    freezes: bool,
}

type Endpoints = Arc<Mutex<BTreeMap<String, Endpoint>>>;

/// How the server's secure channel is wrong, or not: what the client's pin must refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posture {
    /// TLS 1.3, ALPN `h2`, the certificate and its own key.
    Gateway,
    /// The pinned certificate, presented with another key, which cannot sign for it.
    PinnedCertificateWithAnotherKey,
    /// TLS 1.2 only.
    Tls12Only,
    /// TLS 1.3, but no `h2` among the protocols it speaks.
    NoH2,
}

/// What a connection to the server negotiated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Negotiated {
    pub alpn: Option<String>,
    pub version: String,
}

/// A test server for connections on a free port of `127.0.0.1`; it serves until the program
/// ends.
#[derive(Clone)]
pub struct ConnectionServer {
    authority: String,
    blackhole_authority: String,
    certificate: Vec<u8>,
    endpoints: Endpoints,
    negotiated: Arc<Mutex<Vec<Negotiated>>>,
}

/// Presents one certificate with a key of its own, whatever the client asks.
#[derive(Debug)]
struct Presents(Arc<rustls::sign::CertifiedKey>);

impl rustls::server::ResolvesServerCert for Presents {
    fn resolve(
        &self,
        _client_hello: rustls::server::ClientHello<'_>,
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(self.0.clone())
    }
}

impl ConnectionServer {
    pub fn start() -> Self {
        Self::start_with(Posture::Gateway)
    }

    /// The server with the secure channel as `posture` says.
    pub fn start_with(posture: Posture) -> Self {
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
            .expect("a self-signed certificate is made");
        let certificate = certified.cert.der().to_vec();
        let key = certified.signing_key.serialize_der();

        let provider = Arc::new(ring_provider());
        let versions: &[&'static rustls::SupportedProtocolVersion] = match posture {
            Posture::Tls12Only => &[&rustls::version::TLS12],
            _ => &[&rustls::version::TLS13],
        };
        let builder = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(versions)
            .expect("the protocol version is available")
            .with_no_client_auth();
        let mut tls = match posture {
            Posture::PinnedCertificateWithAnotherKey => {
                let other = rcgen::KeyPair::generate().expect("another key is made");
                let signing = rustls::crypto::ring::sign::any_supported_type(&PrivateKeyDer::from(
                    PrivatePkcs8KeyDer::from(other.serialize_der()),
                ))
                .expect("the key signs");
                let presented = rustls::sign::CertifiedKey::new(
                    vec![CertificateDer::from(certificate.clone())],
                    signing,
                );

                builder.with_cert_resolver(Arc::new(Presents(Arc::new(presented))))
            }
            _ => builder
                .with_single_cert(
                    vec![CertificateDer::from(certificate.clone())],
                    PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key)),
                )
                .expect("the certificate and its key fit"),
        };
        tls.alpn_protocols = match posture {
            Posture::NoH2 => vec![b"http/1.1".to_vec()],
            _ => vec![b"h2".to_vec()],
        };

        let endpoints = Endpoints::default();
        let (listening, listened) = std::sync::mpsc::channel();
        let serving = endpoints.clone();
        let negotiated = Arc::new(Mutex::new(Vec::new()));
        let negotiating = negotiated.clone();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the test server's runtime starts");
            runtime.block_on(async move {
                let listener = bind().await;
                let blackhole = bind().await;
                listening
                    .send((address_of(&listener), address_of(&blackhole)))
                    .expect("the server's addresses are told");

                tokio::spawn(hold_connections(blackhole));
                serve(
                    listener,
                    TlsAcceptor::from(Arc::new(tls)),
                    serving,
                    negotiating,
                )
                .await;
            });
        });
        let (authority, blackhole_authority) =
            listened.recv().expect("the server tells where it listens");

        Self {
            authority,
            blackhole_authority,
            certificate,
            endpoints,
            negotiated,
        }
    }

    /// What every connection that completed the secure channel negotiated, in order.
    pub fn negotiated(&self) -> Vec<Negotiated> {
        self.negotiated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The request to a new endpoint that behaves as `endpoint`: the server's certificate
    /// pinned, and the header [`OPENING_HEADER`] set.
    pub fn endpoint(&self, endpoint: TestEndpoint) -> ConnectionRequest {
        let mut endpoints = self.lock();
        let path = format!("/aura/mesh/v1/client-tunnels/endpoint-{}", endpoints.len());
        endpoints.insert(
            path.clone(),
            Endpoint {
                behaviour: endpoint,
                observed: Observed::default(),
                freezes: false,
            },
        );

        self.request(&self.authority, &path)
    }

    /// The request to a new endpoint that opens the connection and then stops serving it at all,
    /// so that nothing answers a ping: a path that died.
    pub fn freezing_endpoint(&self) -> ConnectionRequest {
        let request = self.endpoint(TestEndpoint::Silent);
        let path = request
            .address
            .split_once(&self.authority)
            .map_or("", |(_, path)| path);
        if let Some(endpoint) = self.lock().get_mut(path) {
            endpoint.freezes = true;
        }

        request
    }

    /// The request to a port where the server takes the TCP connection and says nothing.
    pub fn blackhole(&self) -> ConnectionRequest {
        self.request(&self.blackhole_authority, "/aura/mesh/v1/client-tunnels")
    }

    /// The request to a port nothing listens on: a free port a moment ago.
    pub fn unreachable(&self) -> ConnectionRequest {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port is found");
        let address = listener.local_addr().expect("it has an address");
        drop(listener);

        self.request(&address.to_string(), "/aura/mesh/v1/client-tunnels")
    }

    /// What the endpoint of `request` saw.
    pub fn observed(&self, request: &ConnectionRequest) -> Observed {
        let path = request
            .address
            .split_once(&self.authority)
            .map_or("", |(_, path)| path);

        self.lock()
            .get(path)
            .map(|endpoint| endpoint.observed.clone())
            .unwrap_or_default()
    }

    fn request(&self, authority: &str, path: &str) -> ConnectionRequest {
        ConnectionRequest {
            address: format!("https://{authority}{path}"),
            headers: vec![(OPENING_HEADER.to_owned(), "the suite".to_owned())],
            pinned_certificate: self.certificate.clone(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Endpoint>> {
        self.endpoints
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// The ring provider, as the client under test has it. rustls deprecates its default for lack of
/// post-quantum key exchange, which ring cannot give; the channel's trust is the pin, and what
/// the tunnel carries is a Noise channel of its own (MS-44).
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

async fn bind() -> TcpListener {
    TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the test server listens")
}

fn address_of(listener: &TcpListener) -> String {
    listener
        .local_addr()
        .map(|address: SocketAddr| address.to_string())
        .expect("it has an address")
}

/// Takes TCP connections and keeps them open, unanswered, until the program ends.
async fn hold_connections(listener: TcpListener) {
    let mut held = Vec::new();
    while let Ok((stream, _)) = listener.accept().await {
        held.push(stream);
    }
}

async fn serve(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    endpoints: Endpoints,
    negotiated: Arc<Mutex<Vec<Negotiated>>>,
) {
    while let Ok((stream, _)) = listener.accept().await {
        tokio::spawn(serve_connection(
            stream,
            acceptor.clone(),
            endpoints.clone(),
            negotiated.clone(),
        ));
    }
}

async fn serve_connection(
    stream: TcpStream,
    acceptor: TlsAcceptor,
    endpoints: Endpoints,
    negotiated: Arc<Mutex<Vec<Negotiated>>>,
) {
    let Ok(tls) = acceptor.accept(stream).await else {
        return;
    };
    {
        let (_, connection) = tls.get_ref();
        negotiated
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Negotiated {
                alpn: connection
                    .alpn_protocol()
                    .map(|alpn| String::from_utf8_lossy(alpn).into_owned()),
                version: connection
                    .protocol_version()
                    .map_or_else(String::new, |version| format!("{version:?}")),
            });
    }
    let Ok(mut connection) = h2::server::Builder::new()
        .initial_window_size(WINDOW_BYTES)
        .initial_connection_window_size(WINDOW_BYTES)
        .handshake::<_, Bytes>(tls)
        .await
    else {
        return;
    };

    let freeze = Arc::new(Notify::new());
    loop {
        let frozen = freeze.notified();
        futures::pin_mut!(frozen);
        let accepting = connection.accept();
        futures::pin_mut!(accepting);
        match futures::future::select(accepting, frozen).await {
            futures::future::Either::Left((Some(Ok((request, respond))), _)) => {
                tokio::spawn(answer(request, respond, endpoints.clone(), freeze.clone()));
            }
            futures::future::Either::Left(_) => break,
            // The connection is held and never polled again: it answers nothing.
            futures::future::Either::Right(_) => std::future::pending::<()>().await,
        }
    }
}

fn record(endpoints: &Endpoints, path: &str, change: impl FnOnce(&mut Observed)) {
    if let Some(endpoint) = endpoints
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(path)
    {
        change(&mut endpoint.observed);
    }
}

async fn answer(
    request: Request<RecvStream>,
    mut respond: SendResponse<Bytes>,
    endpoints: Endpoints,
    freeze: Arc<Notify>,
) {
    let path = request.uri().path().to_owned();
    let headers: Vec<(String, String)> = request
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect();
    let method = request.method().as_str().to_owned();
    let freezes = endpoints
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&path)
        .is_some_and(|endpoint| endpoint.freezes);
    let Some(behaviour) = ({
        let mut endpoints = endpoints.lock().unwrap_or_else(PoisonError::into_inner);
        endpoints.get_mut(&path).map(|endpoint| {
            endpoint.observed.openings += 1;
            endpoint.observed.opening_headers = headers;
            endpoint.observed.closed_by_client = false;
            endpoint.observed.closed_cleanly = false;
            endpoint.observed.received_bytes = 0;
            endpoint.observed.method = method;
            endpoint.behaviour.clone()
        })
    }) else {
        let _ = respond.send_response(status(404), true);
        return;
    };
    let mut body = request.into_body();

    let closed = || {
        record(&endpoints, &path, |observed| {
            observed.closed_by_client = true
        })
    };
    let ended_cleanly = || {
        record(&endpoints, &path, |observed| {
            observed.closed_by_client = true;
            observed.closed_cleanly = true;
        });
    };
    let received = |bytes: usize| {
        record(&endpoints, &path, |observed| {
            observed.received_bytes += bytes as u64;
        });
    };
    let sent = |bytes: usize| {
        record(&endpoints, &path, |observed| {
            observed.sent_bytes += bytes as u64;
        });
    };

    match behaviour {
        TestEndpoint::Refuses {
            status: code,
            headers,
            body,
        } => {
            let mut response = Response::builder().status(code);
            for (name, value) in headers {
                response = response.header(name, value);
            }
            let response = response.body(()).expect("a refusal is a response");
            if let Ok(mut send) = respond.send_response(response, false) {
                let _ = send.send_data(Bytes::from(body), true);
            }
        }
        TestEndpoint::NeverAnswers => {
            let _ = std::future::poll_fn(|task| respond.poll_reset(task)).await;
            closed();
        }
        TestEndpoint::Echoes => {
            let Ok(mut send) = respond.send_response(opened(), false) else {
                return;
            };
            let mut clean = false;
            loop {
                match body.data().await {
                    Some(Ok(data)) => {
                        received(data.len());
                        let _ = body.flow_control().release_capacity(data.len());
                        if send_all(&mut send, data, &sent).await.is_err() {
                            break;
                        }
                    }
                    Some(Err(_)) => break,
                    None => {
                        clean = true;
                        break;
                    }
                }
            }
            if clean {
                ended_cleanly();
            } else {
                closed();
            }
            let _ = send.send_data(Bytes::new(), true);
        }
        TestEndpoint::SendsThenCloses { bytes } => {
            let Ok(mut send) = respond.send_response(opened(), false) else {
                return;
            };
            let mut bytes = Bytes::from(bytes);
            while !bytes.is_empty() {
                let piece = bytes.split_to(PIECE_BYTES.min(bytes.len()));
                if send_all(&mut send, piece, &sent).await.is_err() {
                    closed();
                    return;
                }
            }
            // As the mesh's gateway closes: the end of the stream, then a reset with no error,
            // once what was sent is on the wire.
            let _ = send.send_data(Bytes::new(), true);
            tokio::time::sleep(CLOSE_AFTER).await;
            send.send_reset(h2::Reason::NO_ERROR);
        }
        TestEndpoint::SendsThenBreaks { bytes } => {
            let Ok(mut send) = respond.send_response(opened(), false) else {
                return;
            };
            let mut bytes = Bytes::from(bytes);
            while !bytes.is_empty() {
                let piece = bytes.split_to(PIECE_BYTES.min(bytes.len()));
                if send_all(&mut send, piece, &sent).await.is_err() {
                    return;
                }
            }
            // A reset right behind the headers can overtake them; the client reads the bytes
            // first when the server waits a moment.
            tokio::time::sleep(BREAK_AFTER).await;
            send.send_reset(h2::Reason::INTERNAL_ERROR);
        }
        TestEndpoint::SendsThenCutsShort { bytes } => {
            let Ok(mut send) = respond.send_response(opened(), false) else {
                return;
            };
            let mut bytes = Bytes::from(bytes);
            while !bytes.is_empty() {
                let piece = bytes.split_to(PIECE_BYTES.min(bytes.len()));
                if send_all(&mut send, piece, &sent).await.is_err() {
                    return;
                }
            }
            tokio::time::sleep(BREAK_AFTER).await;
            send.send_reset(h2::Reason::NO_ERROR);
        }
        TestEndpoint::Silent => {
            let Ok(mut send) = respond.send_response(opened(), false) else {
                return;
            };
            if freezes {
                // Let the answer's head go out, then stop serving the connection.
                tokio::time::sleep(CLOSE_AFTER * 5).await;
                freeze.notify_one();
            }
            let _ = std::future::poll_fn(|task| send.poll_reset(task)).await;
            closed();
        }
        TestEndpoint::Floods => {
            let Ok(mut send) = respond.send_response(opened(), false) else {
                return;
            };
            while send_all(&mut send, Bytes::from(vec![7; MAX_CHUNK_BYTES]), &sent)
                .await
                .is_ok()
            {}
            closed();
        }
    }
}

fn status(code: u16) -> Response<()> {
    Response::builder()
        .status(code)
        .body(())
        .expect("a status is a response")
}

fn opened() -> Response<()> {
    Response::builder()
        .status(200)
        .header(ANSWER_HEADER, ANSWER_VALUE)
        .body(())
        .expect("a response is built")
}

/// Sends `data` as the window takes it, waiting for room; `sent` hears of every piece.
async fn send_all(
    send: &mut SendStream<Bytes>,
    mut data: Bytes,
    sent: &impl Fn(usize),
) -> Result<(), h2::Error> {
    while !data.is_empty() {
        send.reserve_capacity(data.len());
        let room = std::future::poll_fn(|task| send.poll_capacity(task))
            .await
            .unwrap_or_else(|| Err(h2::Reason::CANCEL.into()))?;
        let piece = data.split_to(room.min(data.len()));
        let length = piece.len();
        send.send_data(piece, false)?;
        sent(length);
    }

    Ok(())
}
