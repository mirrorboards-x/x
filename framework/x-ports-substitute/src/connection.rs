//! Connections in memory, for a test: the connection port of a test that touches no network
//! (decisions X-19 and X-36), and the other side of it, which the test drives. A test places a
//! server at an address ([`SubstituteConnection::place`]): one that answers by script
//! ([`SubstituteGateway`]) or one the test plays itself ([`SubstituteGateway::Opens`], then
//! [`SubstituteConnection::peer`]).
//!
//! The substitute keeps what the real port keeps: chunks of at most [`MAX_CHUNK_BYTES`], a queue
//! of [`QUEUE_CHUNKS`] chunks each way so a sender and a server wait for each other, the
//! pinned certificate compared with the placed one, the limits of the host, and the effect of a
//! changing connection. It has no clock of the real kind: its time is a number that
//! [`SubstituteConnection::advance`] moves, which a pause of the conformance suite does in steps,
//! so a limit passes in no real time.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use async_trait::async_trait;
use futures::{Sink, Stream};
use x_core::{CallContext, Cancellation, Failure};
use x_ports::connection::effects::report_connection_opened;
use x_ports::connection::failures::{
    CONNECTION_BROKEN, CONNECTION_CERTIFICATE_NOT_PINNED, CONNECTION_CLOSED, CONNECTION_IDLE,
    CONNECTION_TIMED_OUT, CONNECTION_UNREACHABLE,
};
use x_ports::connection::{
    Connection, ConnectionRead, ConnectionRefusal, ConnectionRequest, MAX_CHUNK_BYTES,
    OpenConnection, OpeningAnswer, REFUSAL_BODY_BYTES,
};

/// How many chunks wait between the two sides each way before the one that fills the queue
/// waits for the other.
pub const QUEUE_CHUNKS: usize = 4;

/// The size of the pieces a scripted server sends.
const PIECE_BYTES: usize = 4096;

/// The step in which a pause moves the substitute's time.
const STEP: Duration = Duration::from_millis(10);

/// The limits of the substitute connection, as the host's port has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubstituteLimits {
    /// How long a server that never completes the secure channel is waited for.
    pub connect_timeout: Duration,
    /// How long a server that never answers the opening is waited for.
    pub answer_timeout: Duration,
    /// How long a connection may be silent both ways.
    pub idle_timeout: Duration,
}

impl Default for SubstituteLimits {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            answer_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(300),
        }
    }
}

/// How a placed server answers an opening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubstituteGateway {
    /// Opens the connection and leaves the rest to the test, which plays the server through
    /// [`SubstituteConnection::peer`].
    Opens,
    /// Opens, and sends back every chunk it receives, in order.
    Echoes,
    /// Opens, sends the bytes in pieces and closes.
    SendsThenCloses(Vec<u8>),
    /// Opens, sends the bytes in pieces and breaks the connection.
    SendsThenBreaks(Vec<u8>),
    /// Opens and neither reads nor sends.
    Silent,
    /// Opens and sends chunks of [`MAX_CHUNK_BYTES`] for as long as the queue takes them.
    Floods,
    /// Answers the opening with `status` and `body` and opens nothing.
    Refuses {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// Takes the opening and never answers it.
    NeverAnswers,
    /// Never completes the secure channel: the request does not leave.
    ConnectHangs,
}

/// What a placed server saw.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubstituteObserved {
    /// The openings that reached the server.
    pub openings: usize,
    /// The headers of the latest opening, names in lower case.
    pub opening_headers: Vec<(String, String)>,
    /// The bytes the server managed to put in the queue to the client, over its latest
    /// connection.
    pub sent_bytes: u64,
    /// Whether the client's side of the latest connection ended.
    pub closed_by_client: bool,
    /// Whether the client ended the request body cleanly, by closing the sender.
    pub closed_cleanly: bool,
    /// The bytes the server took from the client over its latest connection.
    pub received_bytes: u64,
    /// The method of the latest opening: `POST`.
    pub method: String,
}

/// One connection between the client and the server, as the queues of both sides.
struct Link {
    gateway: SubstituteGateway,
    to_server: VecDeque<Vec<u8>>,
    to_client: VecDeque<Vec<u8>>,
    /// What a scripted server still has to send before it closes.
    script: VecDeque<Vec<u8>>,
    sent_bytes: u64,
    received_bytes: u64,
    client_closed: bool,
    client_closed_cleanly: bool,
    server_closed: bool,
    /// The server reset the connection, once the queue to the client is empty.
    server_broke: bool,
    last_activity: Duration,
    reader_waker: Option<Waker>,
    sender_waker: Option<Waker>,
}

impl Link {
    fn wake(&mut self) {
        for waker in [self.reader_waker.take(), self.sender_waker.take()]
            .into_iter()
            .flatten()
        {
            waker.wake();
        }
    }

    /// Lets a scripted server do what it can with the queues as they are.
    fn pump(&mut self) {
        if self.client_closed {
            return;
        }

        match self.gateway.clone() {
            SubstituteGateway::Echoes => {
                while self.to_client.len() < QUEUE_CHUNKS {
                    let Some(chunk) = self.to_server.pop_front() else {
                        break;
                    };
                    self.sent_bytes += chunk.len() as u64;
                    self.to_client.push_back(chunk);
                }
            }
            SubstituteGateway::SendsThenCloses(_) | SubstituteGateway::SendsThenBreaks(_) => {
                while self.to_client.len() < QUEUE_CHUNKS {
                    let Some(piece) = self.script.pop_front() else {
                        break;
                    };
                    self.sent_bytes += piece.len() as u64;
                    self.to_client.push_back(piece);
                }
                if self.script.is_empty() {
                    match self.gateway {
                        SubstituteGateway::SendsThenBreaks(_) => self.server_broke = true,
                        _ => self.server_closed = true,
                    }
                }
            }
            SubstituteGateway::Floods => {
                while self.to_client.len() < QUEUE_CHUNKS {
                    self.sent_bytes += MAX_CHUNK_BYTES as u64;
                    self.to_client.push_back(vec![7; MAX_CHUNK_BYTES]);
                }
            }
            _ => {}
        }
        self.wake();
    }
}

struct Server {
    address: String,
    certificate: Vec<u8>,
    gateway: SubstituteGateway,
    answer_headers: Vec<(String, String)>,
    openings: usize,
    opening_headers: Vec<(String, String)>,
    latest: Option<Rc<RefCell<Link>>>,
}

struct State {
    limits: SubstituteLimits,
    now: Duration,
    servers: Vec<Server>,
    /// Every link still held by a half of a connection or by a server's latest: the rest are
    /// gone from here, so a test that opens many connections does not grow the substitute.
    links: Vec<Weak<RefCell<Link>>>,
    timers: Vec<Waker>,
}

/// The substitute connection port. A clone shares its servers and its time.
#[derive(Clone)]
pub struct SubstituteConnection {
    state: Rc<RefCell<State>>,
}

impl Default for SubstituteConnection {
    fn default() -> Self {
        Self::with_limits(SubstituteLimits::default())
    }
}

impl SubstituteConnection {
    pub fn new() -> Self {
        Self::default()
    }

    /// The connection port with `limits`.
    pub fn with_limits(limits: SubstituteLimits) -> Self {
        Self {
            state: Rc::new(RefCell::new(State {
                limits,
                now: Duration::ZERO,
                servers: Vec::new(),
                links: Vec::new(),
                timers: Vec::new(),
            })),
        }
    }

    /// Places a server at `address`, which presents `certificate` and answers as `gateway` says.
    pub fn place(&self, address: &str, certificate: &[u8], gateway: SubstituteGateway) {
        self.state.borrow_mut().servers.push(Server {
            address: address.to_owned(),
            certificate: certificate.to_vec(),
            gateway,
            answer_headers: Vec::new(),
            openings: 0,
            opening_headers: Vec::new(),
            latest: None,
        });
    }

    /// Makes the server at `address` answer its openings with `headers`.
    pub fn answer_with(&self, address: &str, headers: Vec<(String, String)>) {
        if let Some(server) = self
            .state
            .borrow_mut()
            .servers
            .iter_mut()
            .find(|server| server.address == address)
        {
            server.answer_headers = headers;
        }
    }

    /// What the server at `address` saw; nothing for an address nobody placed a server at.
    pub fn observed(&self, address: &str) -> SubstituteObserved {
        let state = self.state.borrow();
        let Some(server) = state
            .servers
            .iter()
            .find(|server| server.address == address)
        else {
            return SubstituteObserved::default();
        };
        let latest = server.latest.as_ref().map(|link| link.borrow());

        SubstituteObserved {
            openings: server.openings,
            opening_headers: server.opening_headers.clone(),
            sent_bytes: latest.as_ref().map_or(0, |link| link.sent_bytes),
            closed_by_client: latest.as_ref().is_some_and(|link| link.client_closed),
            closed_cleanly: latest
                .as_ref()
                .is_some_and(|link| link.client_closed_cleanly),
            received_bytes: latest.as_ref().map_or(0, |link| link.received_bytes),
            method: if server.openings > 0 {
                "POST".to_owned()
            } else {
                String::new()
            },
        }
    }

    /// The server's side of the latest connection opened at `address`, for a test that plays
    /// the server.
    pub fn peer(&self, address: &str) -> Option<SubstitutePeer> {
        let state = self.state.borrow();
        let server = state
            .servers
            .iter()
            .find(|server| server.address == address)?;

        server.latest.clone().map(|link| SubstitutePeer { link })
    }

    /// Moves the connection's time forward by `duration` and wakes everything that waits, so
    /// a limit that has passed is seen.
    pub fn advance(&self, duration: Duration) {
        let (timers, links) = {
            let mut state = self.state.borrow_mut();
            state.now += duration;

            state.links.retain(|link| link.strong_count() > 0);

            (
                std::mem::take(&mut state.timers),
                state
                    .links
                    .iter()
                    .filter_map(Weak::upgrade)
                    .collect::<Vec<_>>(),
            )
        };
        for timer in timers {
            timer.wake();
        }
        for link in links {
            link.borrow_mut().wake();
        }
    }

    /// Lets `duration` of the connection's time pass, in steps of ten milliseconds, giving
    /// every task its turn between them: what the conformance suite's pause is.
    pub async fn pass(&self, duration: Duration) {
        let mut left = duration;
        while !left.is_zero() {
            let step = left.min(STEP);
            self.advance(step);
            left -= step;
            yield_once().await;
        }
    }

    fn now(&self) -> Duration {
        self.state.borrow().now
    }

    /// Waits `duration` of the connection's time.
    async fn sleep(&self, duration: Duration) {
        let deadline = self.now() + duration;

        std::future::poll_fn(|task| {
            if self.now() >= deadline {
                return Poll::Ready(());
            }
            let mut state = self.state.borrow_mut();
            if !state
                .timers
                .iter()
                .any(|timer| timer.will_wake(task.waker()))
            {
                state.timers.push(task.waker().clone());
            }

            Poll::Pending
        })
        .await;
    }

    /// The connection the request asks for, if the server takes it.
    async fn open(
        &self,
        changing: Option<&CallContext>,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        request.check()?;

        let limits = self.state.borrow().limits;
        let (gateway, certificate_matches, answer_headers) = {
            let state = self.state.borrow();
            let Some(server) = state
                .servers
                .iter()
                .find(|server| server.address == request.address)
            else {
                return Err(CONNECTION_UNREACHABLE.failure(format!(
                    "{} cannot be reached; nothing was sent",
                    request.address
                )));
            };

            (
                server.gateway.clone(),
                server.certificate == request.pinned_certificate,
                server.answer_headers.clone(),
            )
        };
        if !certificate_matches {
            return Err(CONNECTION_CERTIFICATE_NOT_PINNED.failure(format!(
                "{} presented a certificate other than the pinned one; nothing was sent",
                request.address
            )));
        }
        if gateway == SubstituteGateway::ConnectHangs {
            self.sleep(limits.connect_timeout).await;

            return Err(CONNECTION_TIMED_OUT.failure(format!(
                "{} did not set up the secure channel in {:?}; nothing was sent",
                request.address, limits.connect_timeout
            )));
        }

        // From here the request has left.
        self.note_opening(&request);
        if gateway == SubstituteGateway::NeverAnswers {
            if let Some(context) = changing {
                report_connection_opened(context, &request.address);
            }
            self.sleep(limits.answer_timeout).await;

            return Err(CONNECTION_TIMED_OUT.failure(format!(
                "{} did not answer the opening in {:?}",
                request.address, limits.answer_timeout
            )));
        }
        if let SubstituteGateway::Refuses {
            status,
            headers,
            body,
        } = &gateway
        {
            return Ok(OpeningAnswer::Refused(ConnectionRefusal {
                status: *status,
                headers: headers.clone(),
                body: body.iter().copied().take(REFUSAL_BODY_BYTES).collect(),
            }));
        }
        if let Some(context) = changing {
            report_connection_opened(context, &request.address);
        }

        let link = Rc::new(RefCell::new(Link {
            script: match &gateway {
                SubstituteGateway::SendsThenCloses(bytes)
                | SubstituteGateway::SendsThenBreaks(bytes) => {
                    bytes.chunks(PIECE_BYTES).map(<[u8]>::to_vec).collect()
                }
                _ => VecDeque::new(),
            },
            gateway,
            to_server: VecDeque::new(),
            to_client: VecDeque::new(),
            sent_bytes: 0,
            received_bytes: 0,
            client_closed: false,
            client_closed_cleanly: false,
            server_closed: false,
            server_broke: false,
            last_activity: self.now(),
            reader_waker: None,
            sender_waker: None,
        }));
        {
            let mut state = self.state.borrow_mut();
            state.links.retain(|link| link.strong_count() > 0);
            state.links.push(Rc::downgrade(&link));
            if let Some(server) = state
                .servers
                .iter_mut()
                .find(|server| server.address == request.address)
            {
                server.latest = Some(link.clone());
            }
        }
        link.borrow_mut().pump();

        let raw = OpenConnection {
            answer_headers,
            sender: Box::pin(RawSender {
                connection: self.clone(),
                link: link.clone(),
            }),
            chunks: Box::pin(RawChunks {
                connection: self.clone(),
                link,
            }),
        };

        Ok(OpeningAnswer::Opened(raw))
    }

    fn note_opening(&self, request: &ConnectionRequest) {
        let mut state = self.state.borrow_mut();
        if let Some(server) = state
            .servers
            .iter_mut()
            .find(|server| server.address == request.address)
        {
            server.openings += 1;
            server.opening_headers = request
                .headers
                .iter()
                .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
                .collect();
        }
    }

    /// `connection_idle` when the connection was silent both ways for the idle limit.
    fn idle(&self, link: &Link) -> Option<Failure> {
        let state = self.state.borrow();
        let silent = state.now.saturating_sub(link.last_activity);

        (silent >= state.limits.idle_timeout).then(|| {
            CONNECTION_IDLE.failure(format!(
                "no byte went either way for {:?}",
                state.limits.idle_timeout
            ))
        })
    }
}

async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|task| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        task.waker().wake_by_ref();

        Poll::Pending
    })
    .await;
}

/// The client's receiving half.
struct RawChunks {
    connection: SubstituteConnection,
    link: Rc<RefCell<Link>>,
}

impl Stream for RawChunks {
    type Item = Result<Vec<u8>, Failure>;

    fn poll_next(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let now = self.connection.now();
        let mut link = self.link.borrow_mut();
        link.pump();

        if let Some(chunk) = link.to_client.pop_front() {
            link.last_activity = now;
            link.pump();

            return Poll::Ready(Some(Ok(chunk)));
        }
        if link.server_closed {
            return Poll::Ready(None);
        }
        if link.server_broke {
            return Poll::Ready(Some(Err(
                CONNECTION_BROKEN.failure("the server reset the connection")
            )));
        }
        if let Some(idle) = self.connection.idle(&link) {
            return Poll::Ready(Some(Err(idle)));
        }
        link.reader_waker = Some(task.waker().clone());

        Poll::Pending
    }
}

impl Drop for RawChunks {
    fn drop(&mut self) {
        close_by_client(&self.link);
    }
}

/// The client's sending half.
struct RawSender {
    connection: SubstituteConnection,
    link: Rc<RefCell<Link>>,
}

impl Sink<Vec<u8>> for RawSender {
    type Error = Failure;

    fn poll_ready(self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        let mut link = self.link.borrow_mut();
        link.pump();

        if link.server_broke {
            return Poll::Ready(Err(
                CONNECTION_BROKEN.failure("the server reset the connection")
            ));
        }
        if link.server_closed || link.client_closed {
            return Poll::Ready(Err(CONNECTION_CLOSED.failure("the connection is closed")));
        }
        if let Some(idle) = self.connection.idle(&link) {
            return Poll::Ready(Err(idle));
        }
        if link.to_server.len() < QUEUE_CHUNKS {
            return Poll::Ready(Ok(()));
        }
        link.sender_waker = Some(task.waker().clone());

        Poll::Pending
    }

    fn start_send(self: Pin<&mut Self>, chunk: Vec<u8>) -> Result<(), Failure> {
        let now = self.connection.now();
        let mut link = self.link.borrow_mut();

        link.last_activity = now;
        link.received_bytes += chunk.len() as u64;
        link.to_server.push_back(chunk);
        link.pump();

        Ok(())
    }

    fn poll_flush(self: Pin<&mut Self>, _task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        Poll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _task: &mut Context<'_>) -> Poll<Result<(), Failure>> {
        self.link.borrow_mut().client_closed_cleanly = true;
        close_by_client(&self.link);

        Poll::Ready(Ok(()))
    }
}

impl Drop for RawSender {
    fn drop(&mut self) {
        close_by_client(&self.link);
    }
}

fn close_by_client(link: &Rc<RefCell<Link>>) {
    let mut link = link.borrow_mut();
    link.client_closed = true;
    link.wake();
}

#[async_trait(?Send)]
impl ConnectionRead for SubstituteConnection {
    async fn open_reading(
        &self,
        cancellation: &Cancellation,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        cancellation.until_cancelled(self.open(None, request)).await
    }
}

#[async_trait(?Send)]
impl Connection for SubstituteConnection {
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

/// The server's side of a connection, for a test that plays the server
/// ([`SubstituteGateway::Opens`]): it sends and receives chunks, and closes.
pub struct SubstitutePeer {
    link: Rc<RefCell<Link>>,
}

impl SubstitutePeer {
    /// Sends `chunk` to the client; `false` when its queue is full or the connection is closed.
    pub fn send(&self, chunk: Vec<u8>) -> bool {
        let mut link = self.link.borrow_mut();
        if link.client_closed
            || link.server_closed
            || link.server_broke
            || link.to_client.len() >= QUEUE_CHUNKS
        {
            return false;
        }
        link.sent_bytes += chunk.len() as u64;
        link.to_client.push_back(chunk);
        link.wake();

        true
    }

    /// The next chunk the client sent.
    pub fn receive(&self) -> Option<Vec<u8>> {
        let mut link = self.link.borrow_mut();
        let chunk = link.to_server.pop_front();
        link.wake();

        chunk
    }

    /// Closes the connection from the server's side, after the chunks already sent.
    pub fn close(&self) {
        let mut link = self.link.borrow_mut();
        link.server_closed = true;
        link.wake();
    }

    /// Whether the client closed the connection or dropped it.
    pub fn closed_by_client(&self) -> bool {
        self.link.borrow().client_closed
    }
}
