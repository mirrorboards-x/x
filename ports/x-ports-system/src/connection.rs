//! The connection port over h2 and rustls: the transport of the entry without a sidecar (MS-44,
//! XS-43). A connection is an HTTP/2 POST over TLS 1.3 whose request body carries the bytes that
//! are sent and whose response body the bytes that are received, to a server whose certificate
//! is pinned: the certificate is the whole check of the channel, as the Go client of the mesh
//! pins the gateway's (`PinnedClient`), and no chain and no name are verified. The port speaks
//! HTTP/2 itself, over a TLS stream it sets up, because it must reset a stream the moment a
//! call is cancelled or a connection idles out, also while the request body waits for the
//! server's window; an HTTP client library cannot.
//!
//! The host sets the limits in one place ([`SystemConnectionOptions`], beside the network's
//! [`SystemNetworkOptions`]): a time to connect, a time to wait for the server's answer to the
//! opening, an idle time and the HTTP/2 keepalive. The port reads from the network only when
//! its stream is polled (the windows, four chunks, hold the server back) and sends from a queue
//! of one chunk, so what it holds is a few chunks and the transport's windows, never the
//! connection.
//!
//! Posture of the secure channel: rustls on the ring provider, which has no post-quantum key
//! exchange; the trust is the pin and the TLS 1.3 CertificateVerify that proves the server holds
//! the pinned certificate's key, and what the tunnel carries is its own Noise X25519 channel
//! (MS-44).

use std::cell::{Cell, RefCell};
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures::Sink;
use futures::stream::{self};
use h2::client::SendRequest;
use h2::{Reason, RecvStream, SendStream};
use rustls::DigitallySignedStruct;
use rustls::SignatureScheme;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio::net::TcpStream;
use tokio::time::{Instant, Sleep};
use tokio_rustls::TlsConnector;
use x_core::{CallContext, Cancellation, Failure};
use x_ports::connection::effects::report_connection_opened;
use x_ports::connection::failures::{
    CONNECTION_BROKEN, CONNECTION_CERTIFICATE_NOT_PINNED, CONNECTION_CLIENT_UNAVAILABLE,
    CONNECTION_CLOSED, CONNECTION_IDLE, CONNECTION_TIMED_OUT, CONNECTION_UNREACHABLE,
};
use x_ports::connection::{
    Connection, ConnectionChunks, ConnectionRead, ConnectionRefusal, ConnectionRequest,
    MAX_CHUNK_BYTES, OpenConnection, OpeningAnswer, REFUSAL_BODY_BYTES,
};

use crate::network::SystemNetworkOptions;

/// The HTTP/2 windows of a connection, in bytes: four chunks.
const WINDOW_BYTES: u32 = 4 * MAX_CHUNK_BYTES as u32;

/// The largest header list the port takes from a server, in bytes: 64 KiB.
const MAX_HEADER_LIST_BYTES: u32 = 64 * 1024;

/// The limits of the connection port, set by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemConnectionOptions {
    /// How long the server may take to be reached and to set up the secure channel. The
    /// network port's limit with the same name, and the same number.
    pub connect_timeout: Duration,
    /// How long the server may take to answer the opening once the secure channel is up. The
    /// gateway holds the tunnel of a sleeping service up to 30 s and then answers `still_waking`
    /// (MS-21), so the port waits longer, 35 s, and the client reads that answer instead of a
    /// timeout of its own.
    pub answer_timeout: Duration,
    /// How long a connection may be silent both ways before the port closes it: five minutes,
    /// the time after which the gateway closes a tunnel in which no byte flowed (MS-32).
    pub idle_timeout: Duration,
    /// How often an idle HTTP/2 connection is pinged, 30 s as the Go client of the mesh does.
    pub keep_alive_interval: Duration,
    /// How long a ping may go unanswered before the connection is broken, 15 s as in Go.
    pub keep_alive_timeout: Duration,
}

impl Default for SystemConnectionOptions {
    fn default() -> Self {
        let network = SystemNetworkOptions::default();

        Self {
            connect_timeout: network.connect_timeout,
            answer_timeout: Duration::from_secs(35),
            idle_timeout: Duration::from_secs(300),
            keep_alive_interval: Duration::from_secs(30),
            keep_alive_timeout: Duration::from_secs(15),
        }
    }
}

/// The connection port of the operating system.
pub struct SystemConnection {
    options: SystemConnectionOptions,
}

/// Trusts the one certificate that was pinned, and nothing else; it still checks that the server
/// holds the key of the certificate.
#[derive(Debug)]
struct Pinned {
    certificate: Vec<u8>,
    algorithms: WebPkiSupportedAlgorithms,
    handshake: Arc<Handshake>,
}

/// What the secure channel's handshake has shown so far.
#[derive(Debug, Default)]
struct Handshake {
    /// The server presented another certificate: the error of the handshake does not say it by
    /// its type.
    mismatched: AtomicBool,
    /// The server presented the pinned certificate and proved it holds its key: from here the
    /// request may leave, so a changing opening may have effect.
    verified: AtomicBool,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if end_entity.as_ref() == self.certificate.as_slice() {
            return Ok(ServerCertVerified::assertion());
        }
        self.handshake.mismatched.store(true, Ordering::SeqCst);

        Err(rustls::Error::General(
            "the server presented a certificate other than the pinned one".to_owned(),
        ))
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General(
            "the connection port speaks TLS 1.3 only".to_owned(),
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let valid = verify_tls13_signature(message, cert, dss, &self.algorithms)?;
        self.handshake.verified.store(true, Ordering::SeqCst);

        Ok(valid)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// The ring provider, the one reqwest's rustls runs on. rustls deprecates its default for lack of
/// post-quantum key exchange, which ring cannot give; the channel's trust is the pin, and what
/// the tunnel carries is a Noise channel of its own (MS-44).
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

impl SystemConnection {
    pub fn new(options: SystemConnectionOptions) -> Result<Self, Failure> {
        Ok(Self { options })
    }

    /// The TLS connector that trusts the pinned certificate and nothing else, speaks TLS 1.3 and
    /// offers `h2` only.
    fn connector_pinning(
        certificate: &[u8],
        handshake: Arc<Handshake>,
    ) -> Result<TlsConnector, Failure> {
        let unavailable = |what: String| CONNECTION_CLIENT_UNAVAILABLE.failure(what);

        let provider = Arc::new(ring_provider());
        let verifier = Pinned {
            certificate: certificate.to_vec(),
            algorithms: provider.signature_verification_algorithms,
            handshake,
        };
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|error| unavailable(error.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"h2".to_vec()];

        Ok(TlsConnector::from(Arc::new(tls)))
    }

    /// The secure channel to the server: reached and set up within the connect time.
    async fn secure_channel(
        &self,
        target: &Target,
        connector: &TlsConnector,
        handshake: &Handshake,
    ) -> Result<tokio_rustls::client::TlsStream<TcpStream>, Failure> {
        let address = &target.address;
        let connecting = async {
            let tcp = TcpStream::connect((target.host.as_str(), target.port)).await?;
            tcp.set_nodelay(true)?;

            connector.connect(target.server_name.clone(), tcp).await
        };
        let tls = match tokio::time::timeout(self.options.connect_timeout, connecting).await {
            Err(_) => {
                return Err(CONNECTION_TIMED_OUT.failure(format!(
                    "{address} did not set up the secure channel in {:?}; nothing was sent",
                    self.options.connect_timeout
                )));
            }
            Ok(Err(error)) if handshake.mismatched.load(Ordering::SeqCst) => {
                let _ = error;

                return Err(CONNECTION_CERTIFICATE_NOT_PINNED.failure(format!(
                    "{address} presented a certificate other than the pinned one; nothing was \
                     sent"
                )));
            }
            Ok(Err(error)) => {
                return Err(CONNECTION_UNREACHABLE.failure(format!(
                    "{address} cannot be reached: {error}; nothing was sent"
                )));
            }
            Ok(Ok(tls)) => tls,
        };
        if tls.get_ref().1.alpn_protocol() != Some(b"h2") {
            return Err(CONNECTION_UNREACHABLE
                .failure(format!("{address} does not speak HTTP/2; nothing was sent")));
        }

        Ok(tls)
    }

    async fn open(
        &self,
        changing: Option<&CallContext>,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        request.check()?;
        let target = Target::of(&request)?;

        let handshake = Arc::new(Handshake::default());
        let mut effect = OpeningEffect {
            context: changing,
            address: &request.address,
            handshake: handshake.clone(),
        };
        let connector = Self::connector_pinning(&request.pinned_certificate, handshake.clone())?;
        let tls = self.secure_channel(&target, &connector, &handshake).await?;
        // The channel is up and the server is the pinned one: the request may leave from here, and
        // the server has `answer_timeout` to answer it.
        handshake.verified.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + self.options.answer_timeout;

        let answering = self.answer(&request, tls);
        let (send_request, response, send) =
            match tokio::time::timeout_at(deadline, answering).await {
                Ok(answer) => answer?,
                Err(_) => {
                    return Err(CONNECTION_TIMED_OUT.failure(format!(
                        "{} did not answer the opening in {:?} after the secure channel was set up",
                        request.address, self.options.answer_timeout
                    )));
                }
            };
        let (head, mut body) = response.into_parts();

        if head.status != http::StatusCode::OK {
            effect.disarm();

            return Ok(OpeningAnswer::Refused(
                refusal_of(&head, &mut body, deadline).await,
            ));
        }

        let activity = Rc::new(Cell::new(Instant::now()));
        let body = Rc::new(RefCell::new(Some(body)));
        let raw = OpenConnection {
            answer_headers: headers_of(&head.headers),
            sender: Box::pin(SystemSender {
                send,
                pending: Bytes::new(),
                closed: false,
                closing: None,
                body: body.clone(),
                idle: Idle::new(activity.clone(), self.options.idle_timeout),
                _connection: send_request,
            }),
            chunks: chunks_of(
                request.address.clone(),
                body,
                activity,
                self.options.idle_timeout,
            ),
        };

        Ok(OpeningAnswer::Opened(raw))
    }

    /// The HTTP/2 handshake over the secure channel, the request and the response's head.
    async fn answer(
        &self,
        request: &ConnectionRequest,
        tls: tokio_rustls::client::TlsStream<TcpStream>,
    ) -> Result<
        (
            SendRequest<Bytes>,
            http::Response<RecvStream>,
            SendStream<Bytes>,
        ),
        Failure,
    > {
        let address = &request.address;
        let broken = |error: h2::Error| {
            CONNECTION_BROKEN.failure(format!("the opening of {address} failed: {error}"))
        };

        let (send_request, mut connection) = h2::client::Builder::new()
            .initial_window_size(WINDOW_BYTES)
            .initial_connection_window_size(WINDOW_BYTES)
            .max_header_list_size(MAX_HEADER_LIST_BYTES)
            .enable_push(false)
            .handshake::<_, Bytes>(tls)
            .await
            .map_err(broken)?;
        let pings = connection.ping_pong();
        tokio::spawn(drive(connection, pings, self.options));

        let mut http_request = http::Request::post(address.as_str());
        for (name, value) in &request.headers {
            http_request = http_request.header(name, value);
        }
        let http_request = http_request
            .body(())
            .map_err(|error| CONNECTION_BROKEN.failure(format!("the request failed: {error}")))?;

        let mut ready = send_request.clone().ready().await.map_err(broken)?;
        let (response, send) = ready.send_request(http_request, false).map_err(broken)?;

        Ok((send_request, response.await.map_err(broken)?, send))
    }
}

/// Where a request goes: the parts of its address.
struct Target {
    address: String,
    host: String,
    port: u16,
    server_name: ServerName<'static>,
}

impl Target {
    fn of(request: &ConnectionRequest) -> Result<Self, Failure> {
        let invalid = |what: String| {
            x_ports::connection::failures::CONNECTION_REQUEST_INVALID
                .failure(format!("{what}; nothing was sent"))
        };
        let uri: http::Uri = request
            .address
            .parse()
            .map_err(|error| invalid(format!("{:?} is no address: {error}", request.address)))?;
        let host = uri
            .host()
            .ok_or_else(|| invalid(format!("{:?} has no host", request.address)))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let server_name = ServerName::try_from(host.clone())
            .map_err(|error| invalid(format!("{host:?} is no server name: {error}")))?;

        Ok(Self {
            address: request.address.clone(),
            host,
            port: uri.port_u16().unwrap_or(443),
            server_name,
        })
    }
}

/// Drives the HTTP/2 connection until it ends, and pings it while it is idle as the Go client
/// does: a ping every `keep_alive_interval`, and the connection is dropped, which breaks its
/// streams, when a pong does not come within `keep_alive_timeout`.
async fn drive(
    connection: h2::client::Connection<tokio_rustls::client::TlsStream<TcpStream>, Bytes>,
    pings: Option<h2::PingPong>,
    options: SystemConnectionOptions,
) {
    let keeping_alive = async {
        let Some(mut pings) = pings else {
            return std::future::pending::<()>().await;
        };
        loop {
            tokio::time::sleep(options.keep_alive_interval).await;
            let pong = pings.ping(h2::Ping::opaque());
            if !matches!(
                tokio::time::timeout(options.keep_alive_timeout, pong).await,
                Ok(Ok(_))
            ) {
                return;
            }
        }
    };

    futures::pin_mut!(connection, keeping_alive);
    futures::future::select(connection, keeping_alive).await;
}

/// The effect of a changing opening, reported when the opening ends, however it ends: when the
/// server was proven to be the pinned one, the request may have left, so the connection may be
/// open and the effect is owed, also when the call was cancelled and the opening dropped, and
/// also when the answer never came. A refusal disarms it: nothing was opened.
struct OpeningEffect<'a> {
    context: Option<&'a CallContext>,
    address: &'a str,
    handshake: Arc<Handshake>,
}

impl OpeningEffect<'_> {
    fn disarm(&mut self) {
        self.context = None;
    }
}

impl Drop for OpeningEffect<'_> {
    fn drop(&mut self) {
        let verified = self.handshake.verified.load(Ordering::SeqCst);
        if let Some(context) = self.context.filter(|_| verified) {
            report_connection_opened(context, self.address);
        }
    }
}

/// The refusal the server answered the opening with: its status, its headers and the start of
/// its answer, read only as long as the answer's time lasts.
async fn refusal_of(
    head: &http::response::Parts,
    body: &mut RecvStream,
    deadline: Instant,
) -> ConnectionRefusal {
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout_at(deadline, async {
        while bytes.len() < REFUSAL_BODY_BYTES {
            match body.data().await {
                Some(Ok(chunk)) => {
                    let _ = body.flow_control().release_capacity(chunk.len());
                    bytes.extend_from_slice(&chunk);
                }
                Some(Err(_)) | None => break,
            }
        }
    })
    .await;
    bytes.truncate(REFUSAL_BODY_BYTES);

    ConnectionRefusal {
        status: head.status.as_u16(),
        headers: headers_of(&head.headers),
        body: bytes,
    }
}

/// The headers whose values are text, names in lower case.
fn headers_of(headers: &http::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect()
}

/// How long a close waits for the server to end its side before the stream is let go of (and
/// reset): the Go client's `CloseTimeout` (3 s).
const CLOSE_WAIT: Duration = Duration::from_secs(3);

/// The response body, which the two halves share: the reader reads it, and a close waits on it
/// for the server to end its side. A half borrows it for the length of one poll only.
type SharedBody = Rc<RefCell<Option<RecvStream>>>;

/// What the stream of received chunks holds between two polls.
struct Receiving {
    address: String,
    body: SharedBody,
    /// The rest of a body frame larger than the bound.
    rest: Bytes,
    activity: Rc<Cell<Instant>>,
    idle_timeout: Duration,
}

/// The next frame of the response body, when it comes.
fn next_frame(body: &SharedBody) -> impl Future<Output = Option<Result<Bytes, h2::Error>>> + '_ {
    poll_fn(|task| match body.borrow_mut().as_mut() {
        Some(body) => body.poll_data(task),
        None => Poll::Ready(None),
    })
}

/// The received bytes as chunks of at most [`MAX_CHUNK_BYTES`], read from the network only when
/// the stream is polled, with the window given back as a chunk is handed on; the first failure
/// ends the stream. The server's reset with no error after its end is the end; before its end it
/// is an answer cut short, and `connection_broken`.
fn chunks_of(
    address: String,
    body: SharedBody,
    activity: Rc<Cell<Instant>>,
    idle_timeout: Duration,
) -> ConnectionChunks {
    let receiving = Receiving {
        address,
        body,
        rest: Bytes::new(),
        activity,
        idle_timeout,
    };

    Box::pin(stream::unfold(Some(receiving), |receiving| async move {
        let mut receiving = receiving?;

        loop {
            if !receiving.rest.is_empty() {
                let length = receiving.rest.len().min(MAX_CHUNK_BYTES);
                let chunk = receiving.rest.split_to(length);
                if let Some(body) = receiving.body.borrow_mut().as_mut() {
                    let _ = body.flow_control().release_capacity(length);
                }
                receiving.activity.set(Instant::now());

                return Some((Ok(chunk.to_vec()), Some(receiving)));
            }

            let deadline = receiving.activity.get() + receiving.idle_timeout;
            match tokio::time::timeout_at(deadline, next_frame(&receiving.body)).await {
                Ok(Some(Ok(frame))) => receiving.rest = frame,
                Ok(None) => return None,
                Ok(Some(Err(error))) => {
                    let ended = receiving
                        .body
                        .borrow()
                        .as_ref()
                        .is_some_and(RecvStream::is_end_stream);
                    if error.reason() == Some(Reason::NO_ERROR) && ended {
                        return None;
                    }
                    let broken = CONNECTION_BROKEN.failure(format!(
                        "the connection to {} broke: {error}",
                        receiving.address
                    ));

                    return Some((Err(broken), None));
                }
                Err(_) if receiving.activity.get() + receiving.idle_timeout <= Instant::now() => {
                    return Some((Err(idle_failure(receiving.idle_timeout)), None));
                }
                // A send moved the idle time on while this read waited.
                Err(_) => {}
            }
        }
    }))
}

fn idle_failure(idle_timeout: Duration) -> Failure {
    CONNECTION_IDLE.failure(format!(
        "no byte went either way for {idle_timeout:?}; the connection was closed"
    ))
}

/// The idle time of a connection, which the two halves share: every byte either way moves it on,
/// and each half waits for it with a timer of its own, since a timer wakes one task.
struct Idle {
    activity: Rc<Cell<Instant>>,
    timeout: Duration,
    sleep: Pin<Box<Sleep>>,
}

impl Idle {
    fn new(activity: Rc<Cell<Instant>>, timeout: Duration) -> Self {
        let deadline = activity.get() + timeout;

        Self {
            activity,
            timeout,
            sleep: Box::pin(tokio::time::sleep_until(deadline)),
        }
    }

    /// Ready once the connection has been silent both ways for the idle time; waits for it
    /// otherwise, and wakes the task then.
    fn poll_idle(&mut self, task: &mut Context<'_>) -> Poll<()> {
        loop {
            let deadline = self.activity.get() + self.timeout;
            if self.sleep.deadline() != deadline {
                self.sleep.as_mut().reset(deadline);
            }
            if self.sleep.as_mut().poll(task).is_pending() {
                return Poll::Pending;
            }
            if deadline <= Instant::now() {
                return Poll::Ready(());
            }
        }
    }
}

/// The sending half: one chunk waits in front of the stream's flow control, which the server's
/// window empties. Closing it ends the request body after what is queued (END_STREAM); the
/// caller's close then lets go of the response, which resets the stream (RST_STREAM with
/// CANCEL), and the data that was queued is sent first. Dropping it any other way, on a
/// cancellation, an idle end or a break, resets the stream at once, also while the window is
/// shut.
struct SystemSender {
    send: SendStream<Bytes>,
    /// The chunk that is not yet in the stream's flow control.
    pending: Bytes,
    closed: bool,
    /// The wait of a close for the server to end its side.
    closing: Option<Pin<Box<Sleep>>>,
    body: SharedBody,
    idle: Idle,
    /// Keeps the connection's handle while the stream lives.
    _connection: SendRequest<Bytes>,
}

impl SystemSender {
    /// Moves the pending chunk into the stream as the server's window takes it.
    fn poll_pending(&mut self, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        while !self.pending.is_empty() {
            self.send.reserve_capacity(self.pending.len());
            match self.send.poll_capacity(task) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => return Poll::Ready(Err(closed())),
                Poll::Ready(Some(Err(error))) => return Poll::Ready(Err(send_failure(&error))),
                Poll::Ready(Some(Ok(room))) => {
                    let piece = self.pending.split_to(room.min(self.pending.len()));
                    self.send
                        .send_data(piece, false)
                        .map_err(|error| send_failure(&error))?;
                }
            }
        }

        Poll::Ready(Ok(()))
    }
}

impl Drop for SystemSender {
    fn drop(&mut self) {
        if !self.closed {
            self.send.send_reset(Reason::CANCEL);
        }
    }
}

/// What a failure of the stream's sending side is: the server's close, or its reset with no error,
/// is a closed connection; any other reset, or a failure of the transport, is a broken one, the
/// same failure the reader gets.
fn send_failure(error: &h2::Error) -> Failure {
    match error.reason() {
        Some(Reason::NO_ERROR) => closed(),
        Some(reason) => {
            CONNECTION_BROKEN.failure(format!("the server reset the connection: {reason}"))
        }
        None if error.is_io() => {
            CONNECTION_BROKEN.failure(format!("the connection failed: {error}"))
        }
        None => closed(),
    }
}

fn closed() -> Failure {
    CONNECTION_CLOSED.failure("the connection is closed")
}

impl Sink<Vec<u8>> for SystemSender {
    type Error = Failure;

    fn poll_ready(mut self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        if self.idle.poll_idle(task).is_ready() {
            return Poll::Ready(Err(idle_failure(self.idle.timeout)));
        }

        self.poll_pending(task)
    }

    fn start_send(mut self: Pin<&mut Self>, chunk: Vec<u8>) -> Result<(), Failure> {
        self.idle.activity.set(Instant::now());
        self.pending = Bytes::from(chunk);

        Ok(())
    }

    fn poll_flush(mut self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        if self.idle.poll_idle(task).is_ready() {
            return Poll::Ready(Err(idle_failure(self.idle.timeout)));
        }

        self.poll_pending(task)
    }

    fn poll_close(mut self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        // The close waits three seconds in all: for the window to take the chunk handed over, and
        // for the server to end its side. When the time is out the stream is let go of, and
        // dropped without a clean end it is reset.
        let wait = self
            .closing
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(CLOSE_WAIT)));
        if wait.as_mut().poll(task).is_ready() {
            return Poll::Ready(Ok(()));
        }
        if !self.closed {
            if self.idle.poll_idle(task).is_ready() {
                return Poll::Ready(Err(idle_failure(self.idle.timeout)));
            }
            match self.poll_pending(task) {
                Poll::Ready(Ok(())) => {}
                other => return other,
            }
            self.send
                .send_data(Bytes::new(), true)
                .map_err(|error| send_failure(&error))?;
            self.closed = true;
        }

        // The request body is ended: wait, for no longer than the close wait, for the server to
        // end its side, so the stream is not reset behind what is still on its way, and a
        // process that exits right after the close has flushed the end of the body.
        loop {
            let frame = match self.body.borrow_mut().as_mut() {
                Some(body) => body.poll_data(task),
                None => Poll::Ready(None),
            };
            match frame {
                Poll::Ready(Some(Ok(frame))) => {
                    if let Some(body) = self.body.borrow_mut().as_mut() {
                        let _ = body.flow_control().release_capacity(frame.len());
                    }
                }
                Poll::Ready(_) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[async_trait(?Send)]
impl ConnectionRead for SystemConnection {
    async fn open_reading(
        &self,
        cancellation: &Cancellation,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        cancellation.until_cancelled(self.open(None, request)).await
    }
}

#[async_trait(?Send)]
impl Connection for SystemConnection {
    async fn open_changing(
        &self,
        context: &CallContext,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        context
            .until_cancelled(self.open(Some(context), request))
            .await
    }
}
