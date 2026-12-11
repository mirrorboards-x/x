//! The conformance suite of the connection port ([`x_ports::connection::Connection`], with
//! [`x_ports::connection::ConnectionRead`]).
//!
//! The suite talks to a test server on the same computer, never to a live gateway: the
//! implementation's [`ConnectionUnderTest`] gives requests to endpoints that behave as a
//! [`TestEndpoint`] says and tells what reached them ([`Observed`]). The system port runs it
//! against the server of [`crate::connection_server`] in its own process, over TLS 1.3 and
//! HTTP/2 with the server's certificate pinned; the substitute port scripts the same behaviour
//! in memory.
//!
//! The suite checks the promises of the port's module: bytes both ways in order, whole and in
//! chunks of at most [`MAX_CHUNK_BYTES`]; a close by either side, and the drop of the
//! connection, ends both directions and the peer sees it; the cancellation of the call ends the
//! connection, also while it waits to open, to receive or to send; a sender that waits for a
//! server that takes nothing and a reader that is not asked for bytes hold a bounded number of
//! them; the limits of the host give their failures; and a changing connection reports its
//! effect exactly once and a reading one none.
//!
//! The suite measures no time of its own: it asks the implementation to wait
//! ([`ConnectionUnderTest::pauses`]), which a system port does in real time and the substitute
//! in steps of a clock it owns. The refusal in the place of a port (decision X-6) is no
//! implementation of this port to run it on: its checks are in `x-ports`.

use std::future::Future;
use std::pin::pin;
use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use futures::future::{Either, LocalBoxFuture, join, select};
use futures::stream::StreamExt as _;
use futures::{Sink, SinkExt as _};
use x_core::{CallContext, CallContextOptions, Cancellation, Failure};
use x_ports::connection::effects::CONNECTION_OPENED;
use x_ports::connection::failures::{
    CONNECTION_BROKEN, CONNECTION_CERTIFICATE_NOT_PINNED, CONNECTION_CHUNK_EMPTY,
    CONNECTION_CHUNK_TOO_LARGE, CONNECTION_CLOSED, CONNECTION_IDLE, CONNECTION_REQUEST_INVALID,
    CONNECTION_TIMED_OUT, CONNECTION_UNREACHABLE,
};
use x_ports::connection::{
    Connection, ConnectionRequest, MAX_CHUNK_BYTES, OpenConnection, OpeningAnswer,
    REFUSAL_BODY_BYTES, ending_with_the_call,
};

use crate::promises::{Broken, PortNotConforming, Suite, expect, expect_equal};

/// The time the port under test gives itself to open a connection: the server is reached and
/// the secure channel is set up.
pub const CONNECT_LIMIT: Duration = Duration::from_millis(500);

/// The time the port under test waits for the server's answer to the opening, once the request
/// left.
pub const ANSWER_LIMIT: Duration = Duration::from_millis(500);

/// The time a connection of the port under test may be silent both ways.
pub const IDLE_LIMIT: Duration = Duration::from_millis(600);

/// How long a call that must end may take, in the port's own time, before the suite calls it
/// hung: an order of magnitude past every limit above.
const HANG_LIMIT: Duration = Duration::from_secs(10);

/// How long the suite waits at a time for the server to notice something, and how many times.
const SETTLE_STEP: Duration = Duration::from_millis(20);
const SETTLE_STEPS: usize = 250;

/// How long a send must stay unready before the suite calls the sender full.
const FULL_AFTER: Duration = Duration::from_millis(100);

/// What a sender may take from a server that reads nothing before it makes the caller wait: 512
/// KiB, a few chunks and the window of the transport.
pub const SEND_BOUND_BYTES: usize = 512 * 1024;

/// What a server may push at a reader that is not asked for bytes: 1 MiB, a few chunks and the
/// transport's windows.
pub const RECEIVE_BOUND_BYTES: u64 = 1024 * 1024;

/// The size of the large transfer: 8 MiB, in both directions at once.
const LARGE_TRANSFER_BYTES: usize = 8 * 1024 * 1024;

/// The value the server answers the opening with, in the header [`ANSWER_HEADER`].
pub const ANSWER_VALUE: &str = "echo";
pub const ANSWER_HEADER: &str = "x-test-answer";
/// The header of the opening the suite sets, which the server records.
pub const OPENING_HEADER: &str = "x-test-opening";

/// A way to wait: the port's own time.
pub type Pauses = Rc<dyn Fn(Duration) -> LocalBoxFuture<'static, ()>>;

/// How an endpoint of the test server behaves. Every one but the last two answers the opening
/// with status 200 and the header [`ANSWER_HEADER`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestEndpoint {
    /// Sends back every byte it receives, in order, and closes when the client does.
    Echoes,
    /// Sends `bytes`, then closes.
    SendsThenCloses { bytes: Vec<u8> },
    /// Sends `bytes`, then breaks the connection: a reset, not a close.
    SendsThenBreaks { bytes: Vec<u8> },
    /// Sends `bytes`, then resets the stream with no error but without having ended it: an
    /// answer cut short.
    SendsThenCutsShort { bytes: Vec<u8> },
    /// Opens the connection and neither reads nor sends.
    Silent,
    /// Sends chunks of [`MAX_CHUNK_BYTES`] for as long as the transport takes them, and reads
    /// nothing.
    Floods,
    /// Answers the opening with `status` and `body`, and opens nothing.
    Refuses {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
    /// Takes the opening and never answers it.
    NeverAnswers,
}

/// What an endpoint saw.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Observed {
    /// The openings that reached the server with a request it could read.
    pub openings: usize,
    /// The headers of the latest opening, names in lower case.
    pub opening_headers: Vec<(String, String)>,
    /// The bytes the server managed to send to the client.
    pub sent_bytes: u64,
    /// Whether the client's side of the latest connection ended: it closed it, dropped it, or
    /// reset it.
    pub closed_by_client: bool,
    /// Whether it ended the request body cleanly, with the end of the stream, and not with a
    /// reset: what a close does and a cancellation, an idle end or a break do not.
    pub closed_cleanly: bool,
    /// The bytes the server took from the client over its latest connection.
    pub received_bytes: u64,
    /// The method of the latest opening: `POST`.
    pub method: String,
}

/// What the suite needs of a connection implementation.
#[async_trait(?Send)]
pub trait ConnectionUnderTest {
    /// A fresh port with the limits [`CONNECT_LIMIT`], [`ANSWER_LIMIT`] and [`IDLE_LIMIT`].
    fn connection(&mut self) -> Rc<dyn Connection>;

    /// A request to a new endpoint that behaves as `endpoint`, with the server's certificate
    /// pinned. The request carries the header [`OPENING_HEADER`] with the value `opening`.
    async fn endpoint(&mut self, endpoint: TestEndpoint) -> ConnectionRequest;

    /// A request to an address nothing listens on, with a certificate pinned.
    async fn unreachable(&mut self) -> ConnectionRequest;

    /// A request to a server that takes the connection and never sets up the secure channel.
    async fn blackhole(&mut self) -> ConnectionRequest;

    /// What the endpoint of `request` has seen so far.
    async fn observed(&mut self, request: &ConnectionRequest) -> Observed;

    /// The port's own time: waits `duration` of it.
    fn pauses(&mut self) -> Pauses;
}

/// Checks every promise of the connection port.
pub async fn check_connection(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), PortNotConforming> {
    let mut suite = Suite::new("connection");

    suite.record(
        "bytes_arrive_in_order_both_ways",
        bytes_arrive_in_order_both_ways(under_test).await,
    );
    suite.record(
        "a_large_transfer_arrives_whole_in_bounded_chunks",
        a_large_transfer_arrives_whole_in_bounded_chunks(under_test).await,
    );
    suite.record(
        "the_servers_last_bytes_arrive_before_its_close_ends_the_stream",
        the_servers_last_bytes_arrive_before_its_close_ends_the_stream(under_test).await,
    );
    suite.record(
        "a_connection_the_server_breaks_ends_the_stream_with_connection_broken",
        a_connection_the_server_breaks_ends_the_stream_with_connection_broken(under_test).await,
    );
    suite.record(
        "an_answer_cut_short_without_its_end_is_connection_broken",
        an_answer_cut_short_without_its_end_is_connection_broken(under_test).await,
    );
    suite.record(
        "dropping_the_sender_alone_closes_the_connection",
        dropping_the_sender_alone_closes_the_connection(under_test).await,
    );
    suite.record(
        "the_servers_bytes_survive_a_send_after_its_close_and_the_stream_ends_with_none",
        the_servers_bytes_survive_a_send_after_its_close_and_the_stream_ends_with_none(under_test)
            .await,
    );
    suite.record(
        "bytes_sent_just_before_a_close_reach_the_server",
        bytes_sent_just_before_a_close_reach_the_server(under_test).await,
    );
    suite.record(
        "closing_the_sender_closes_both_directions",
        closing_the_sender_closes_both_directions(under_test).await,
    );
    suite.record(
        "dropping_the_connection_closes_it_for_the_server",
        dropping_the_connection_closes_it_for_the_server(under_test).await,
    );
    suite.record(
        "cancelling_the_call_closes_the_connection_while_it_waits_for_bytes",
        cancelling_the_call_closes_the_connection_while_it_waits_for_bytes(under_test).await,
    );
    suite.record(
        "cancelling_the_call_aborts_the_request_body_it_does_not_end_it_cleanly",
        cancelling_the_call_aborts_the_request_body_it_does_not_end_it_cleanly(under_test).await,
    );
    suite.record(
        "cancelling_an_opening_the_server_never_answers_reports_its_effect_once",
        cancelling_an_opening_the_server_never_answers_reports_its_effect_once(under_test).await,
    );
    suite.record(
        "cancelling_the_call_ends_a_send_that_waits",
        cancelling_the_call_ends_a_send_that_waits(under_test).await,
    );
    suite.record(
        "cancelling_the_call_ends_an_opening_that_waits",
        cancelling_the_call_ends_an_opening_that_waits(under_test).await,
    );
    suite.record(
        "a_chunk_of_no_bytes_is_refused_and_nothing_is_sent",
        a_chunk_of_no_bytes_is_refused_and_nothing_is_sent(under_test).await,
    );
    suite.record(
        "a_chunk_over_the_bound_is_refused_and_nothing_is_sent",
        a_chunk_over_the_bound_is_refused_and_nothing_is_sent(under_test).await,
    );
    suite.record(
        "a_sender_waits_for_a_server_that_reads_nothing",
        a_sender_waits_for_a_server_that_reads_nothing(under_test).await,
    );
    suite.record(
        "a_server_is_held_back_by_a_reader_that_reads_nothing",
        a_server_is_held_back_by_a_reader_that_reads_nothing(under_test).await,
    );
    suite.record(
        "a_reader_that_reads_a_little_still_holds_the_server_back",
        a_reader_that_reads_a_little_still_holds_the_server_back(under_test).await,
    );
    suite.record(
        "a_connection_nobody_writes_to_or_reads_from_is_closed_as_idle",
        a_connection_nobody_writes_to_or_reads_from_is_closed_as_idle(under_test).await,
    );
    suite.record(
        "a_send_that_waits_for_a_server_that_reads_nothing_ends_connection_idle",
        a_send_that_waits_for_a_server_that_reads_nothing_ends_connection_idle(under_test).await,
    );
    suite.record(
        "bytes_keep_a_connection_from_idling",
        bytes_keep_a_connection_from_idling(under_test).await,
    );
    suite.record(
        "a_refused_connection_is_connection_unreachable",
        a_refused_connection_is_connection_unreachable(under_test).await,
    );
    suite.record(
        "a_server_that_never_sets_up_the_channel_is_a_connect_timeout",
        a_server_that_never_sets_up_the_channel_is_a_connect_timeout(under_test).await,
    );
    suite.record(
        "an_opening_that_is_never_answered_times_out_and_may_have_changed_something",
        an_opening_that_is_never_answered_times_out_and_may_have_changed_something(under_test)
            .await,
    );
    suite.record(
        "an_answer_other_than_200_is_a_refusal_with_its_status_headers_and_body",
        an_answer_other_than_200_is_a_refusal_with_its_status_headers_and_body(under_test).await,
    );
    suite.record(
        "another_certificate_than_the_pinned_one_is_refused_before_anything_is_sent",
        another_certificate_than_the_pinned_one_is_refused_before_anything_is_sent(under_test)
            .await,
    );
    suite.record(
        "a_request_no_host_takes_is_refused_before_anything_is_sent",
        a_request_no_host_takes_is_refused_before_anything_is_sent(under_test).await,
    );
    suite.record(
        "the_openings_headers_reach_the_server_and_its_answers_come_back",
        the_openings_headers_reach_the_server_and_its_answers_come_back(under_test).await,
    );
    suite.record(
        "a_changing_connection_reports_its_effect_once_and_a_reading_one_none",
        a_changing_connection_reports_its_effect_once_and_a_reading_one_none(under_test).await,
    );
    suite.record(
        "a_connection_that_failed_to_open_reports_no_effect",
        a_connection_that_failed_to_open_reports_no_effect(under_test).await,
    );

    suite.end()
}

// ---------------------------------------------------------------------------------------------
// What the promises share.

fn new_context() -> (Rc<CallContext>, Cancellation) {
    let cancellation = Cancellation::new();
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: cancellation.clone(),
    }));

    (context, cancellation)
}

/// One opening, as the suite reads it: the connection, a failure of the port, or the server's
/// refusal as a failure with the code `refused_<status>`.
async fn opening(
    port: &dyn Connection,
    context: &CallContext,
    changing: bool,
    request: ConnectionRequest,
) -> Result<OpenConnection, Failure> {
    let answer = if changing {
        port.open_changing(context, request).await?
    } else {
        port.open_reading(context.cancellation(), request).await?
    };

    // What a router gets is the port's connection under the one guard of the call port: the
    // suite drives that shape, so a host port that guards on its own would show here.
    match answer {
        OpeningAnswer::Opened(open) => Ok(ending_with_the_call(
            open,
            context.cancellation().clone(),
            || Ok(()),
        )),
        OpeningAnswer::Refused(refusal) => Err(Failure::new(
            x_core::ErrorKind::BadGateway,
            format!("refused_{}", refusal.status),
            "the server refused the opening",
        )),
    }
}

/// A connection the suite opened and the call it belongs to.
struct Opened {
    open: OpenConnection,
    context: Rc<CallContext>,
    cancellation: Cancellation,
}

async fn open_changing(
    port: &dyn Connection,
    request: &ConnectionRequest,
) -> Result<Opened, Failure> {
    let (context, cancellation) = new_context();
    let open = opening(port, &context, true, request.clone()).await?;

    Ok(Opened {
        open,
        context,
        cancellation,
    })
}

async fn open_reading(
    port: &dyn Connection,
    request: &ConnectionRequest,
) -> Result<Opened, Failure> {
    let (context, cancellation) = new_context();
    let open = opening(port, &context, false, request.clone()).await?;

    Ok(Opened {
        open,
        context,
        cancellation,
    })
}

/// `future`, or a broken promise when it does not end within [`HANG_LIMIT`] of the port's time.
async fn within<T>(
    pauses: &Pauses,
    what: &str,
    future: impl Future<Output = T>,
) -> Result<T, Broken> {
    match select(pin!(future), pauses(HANG_LIMIT)).await {
        Either::Left((value, _)) => Ok(value),
        Either::Right(_) => Err(Broken::new(format!(
            "{what} did not end within {HANG_LIMIT:?}"
        ))),
    }
}

/// What a port may take over a limit of its own: twice the limit, and a moment for the work
/// around it. A port that ignores the limit takes far longer.
fn twice(limit: Duration) -> Duration {
    2 * limit + Duration::from_millis(200)
}

/// `future`, or a broken promise when it does not end within `bound` of the port's time.
async fn within_bound<T>(
    pauses: &Pauses,
    what: &str,
    bound: Duration,
    future: impl Future<Output = T>,
) -> Result<T, Broken> {
    match select(pin!(future), pauses(bound)).await {
        Either::Left((value, _)) => Ok(value),
        Either::Right(_) => Err(Broken::new(format!("{what} did not end within {bound:?}"))),
    }
}

/// Waits, in steps, until `looked_at` shows what the suite expects of the server.
async fn eventually(
    under_test: &mut dyn ConnectionUnderTest,
    request: &ConnectionRequest,
    what: &str,
    expected: impl Fn(&Observed) -> bool,
) -> Result<Observed, Broken> {
    let pauses = under_test.pauses();

    for _ in 0..SETTLE_STEPS {
        let observed = under_test.observed(request).await;
        if expected(&observed) {
            return Ok(observed);
        }
        pauses(SETTLE_STEP).await;
    }

    Err(Broken::new(format!(
        "the server did not see that {what}: {:?}",
        under_test.observed(request).await
    )))
}

/// A byte pattern with no run of equal bytes and a different byte at every multiple of 251.
fn pattern(offset: usize) -> u8 {
    (offset.wrapping_mul(2_654_435_761) >> 13) as u8 ^ (offset / 251) as u8
}

fn pattern_bytes(offset: usize, length: usize) -> Vec<u8> {
    (offset..offset + length).map(pattern).collect()
}

/// Sends `chunks` and, at the same time, receives as many bytes as were sent; gives the chunks
/// as they arrived. The server echoes.
async fn echoed(open: &mut OpenConnection, chunks: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, Failure> {
    let total: usize = chunks.iter().map(Vec::len).sum();
    let OpenConnection {
        sender,
        chunks: received,
        ..
    } = open;

    let sending = async {
        for chunk in chunks {
            sender.send(chunk.clone()).await?;
        }

        Ok::<(), Failure>(())
    };
    let receiving = async {
        let mut arrived = Vec::new();
        let mut bytes = 0;
        while bytes < total {
            match received.next().await {
                Some(Ok(chunk)) => {
                    bytes += chunk.len();
                    arrived.push(chunk);
                }
                Some(Err(failure)) => return Err(failure),
                None => break,
            }
        }

        Ok(arrived)
    };
    let (sent, arrived) = join(sending, receiving).await;
    sent?;

    arrived
}

fn expect_bytes(what: &str, seen: &[u8], expected: &[u8]) -> Result<(), Broken> {
    if seen == expected {
        return Ok(());
    }

    let first_difference = seen
        .iter()
        .zip(expected)
        .position(|(seen, expected)| seen != expected);

    Err(Broken::new(format!(
        "{what}: expected {} bytes, seen {}; the first difference is at {first_difference:?}",
        expected.len(),
        seen.len()
    )))
}

fn expect_code<T>(what: &str, outcome: Result<T, Failure>, code: &str) -> Result<(), Broken> {
    match outcome {
        Ok(_) => Err(Broken::new(format!(
            "{what}: expected the failure `{code}`, seen success"
        ))),
        Err(failure) => expect_equal(what, failure.code.as_str(), code),
    }
}

/// Every chunk of `chunks` is 1 to [`MAX_CHUNK_BYTES`] bytes.
fn expect_bounded(chunks: &[Vec<u8>]) -> Result<(), Broken> {
    for chunk in chunks {
        expect(
            !chunk.is_empty() && chunk.len() <= MAX_CHUNK_BYTES,
            &format!(
                "a chunk is 1 to {MAX_CHUNK_BYTES} bytes, not {}",
                chunk.len()
            ),
        )?;
    }

    Ok(())
}

/// Sends chunks of [`MAX_CHUNK_BYTES`] until the sender makes the caller wait, as long as it
/// is ready within [`FULL_AFTER`]; the bytes it took. A sender that is still ready after
/// [`SEND_BOUND_BYTES`] holds more than it should.
async fn fill(
    sender: &mut x_ports::connection::ConnectionSender,
    pauses: &Pauses,
) -> Result<usize, Broken> {
    let mut taken = 0;

    while taken <= SEND_BOUND_BYTES {
        let ready = futures::future::poll_fn(|task| Sink::poll_ready(sender.as_mut(), task));
        match select(pin!(ready), pauses(FULL_AFTER)).await {
            Either::Left((ready, _)) => ready?,
            Either::Right(_) => return Ok(taken),
        }
        Sink::start_send(sender.as_mut(), pattern_bytes(taken, MAX_CHUNK_BYTES))?;
        taken += MAX_CHUNK_BYTES;
    }

    Err(Broken::new(format!(
        "the sender took {taken} bytes from a server that reads nothing, and never made the \
         caller wait"
    )))
}

// ---------------------------------------------------------------------------------------------
// Bytes.

/// Chunks of many sizes arrive in the order they left, in both directions: the server sends back
/// what it got, so a reorder either way shows.
pub async fn bytes_arrive_in_order_both_ways(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_changing(&*port, &request).await?;

    let mut offset = 0;
    let chunks: Vec<Vec<u8>> = (1..=200)
        .map(|index| {
            let chunk = pattern_bytes(offset, (index * 37) % 1500 + 1);
            offset += chunk.len();
            chunk
        })
        .collect();
    let sent: Vec<u8> = chunks.concat();

    let arrived = within(&pauses, "the exchange", echoed(&mut opened.open, &chunks)).await??;

    expect_bounded(&arrived)?;
    expect_bytes("the bytes that came back", &arrived.concat(), &sent)
}

/// 8 MiB go to the server and come back at once, in chunks of at most the bound, whole.
pub async fn a_large_transfer_arrives_whole_in_bounded_chunks(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_reading(&*port, &request).await?;

    let chunks: Vec<Vec<u8>> = (0..LARGE_TRANSFER_BYTES / MAX_CHUNK_BYTES)
        .map(|index| pattern_bytes(index * MAX_CHUNK_BYTES, MAX_CHUNK_BYTES))
        .collect();

    let arrived = within(&pauses, "the transfer", echoed(&mut opened.open, &chunks)).await??;

    expect_bounded(&arrived)?;
    expect_bytes(
        "the bytes that came back",
        &arrived.concat(),
        &chunks.concat(),
    )
}

/// What the server sends before it closes arrives whole, and then the stream ends with `None`, not
/// with a failure; a send after that is `connection_closed`.
pub async fn the_servers_last_bytes_arrive_before_its_close_ends_the_stream(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let bytes = pattern_bytes(0, 3 * MAX_CHUNK_BYTES + 17);
    let request = under_test
        .endpoint(TestEndpoint::SendsThenCloses {
            bytes: bytes.clone(),
        })
        .await;
    let mut opened = open_reading(&*port, &request).await?;

    let mut arrived = Vec::new();
    let end = within(&pauses, "the stream", async {
        while let Some(chunk) = opened.open.chunks.next().await {
            arrived.push(chunk?);
        }

        Ok::<(), Failure>(())
    })
    .await?;
    end?;

    expect_bounded(&arrived)?;
    expect_bytes("the bytes the server sent", &arrived.concat(), &bytes)?;
    expect(
        opened.open.chunks.next().await.is_none(),
        "a stream that ended stays ended",
    )?;
    expect_code(
        "a send after the server closed",
        opened.open.sender.send(vec![1]).await,
        CONNECTION_CLOSED.code,
    )
}

/// A connection the server resets is not a close: the bytes it sent before arrive, then the
/// stream ends with `connection_broken`, and a send is `connection_broken` too.
pub async fn a_connection_the_server_breaks_ends_the_stream_with_connection_broken(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let bytes = pattern_bytes(0, MAX_CHUNK_BYTES + 100);
    let endpoint = TestEndpoint::SendsThenBreaks {
        bytes: bytes.clone(),
    };

    ends_with_connection_broken(under_test, endpoint, &bytes).await
}

/// An answer the server cut short, with a reset with no error but without its end, is not a
/// close: the bytes it sent arrive, then the stream ends with `connection_broken`.
pub async fn an_answer_cut_short_without_its_end_is_connection_broken(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let bytes = pattern_bytes(0, 5000);
    let endpoint = TestEndpoint::SendsThenCutsShort {
        bytes: bytes.clone(),
    };

    ends_with_connection_broken(under_test, endpoint, &bytes).await
}

async fn ends_with_connection_broken(
    under_test: &mut dyn ConnectionUnderTest,
    endpoint: TestEndpoint,
    bytes: &[u8],
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(endpoint).await;
    let mut opened = open_reading(&*port, &request).await?;

    let mut arrived = Vec::new();
    let end = within(&pauses, "the stream", async {
        loop {
            match opened.open.chunks.next().await {
                Some(Ok(chunk)) => arrived.extend_from_slice(&chunk),
                Some(Err(failure)) => return Some(failure),
                None => return None,
            }
        }
    })
    .await?;

    expect_bytes("the bytes the server sent first", &arrived, bytes)?;
    match end {
        Some(failure) => {
            expect_equal("the failure", failure.code.as_str(), CONNECTION_BROKEN.code)?;
        }
        None => {
            return Err(Broken::new(
                "a connection the server reset ended as if it had been closed",
            ));
        }
    }
    expect(
        opened.open.chunks.next().await.is_none(),
        "the stream ends after the failure",
    )?;
    expect_code(
        "a send after the break",
        opened.open.sender.send(vec![1]).await,
        CONNECTION_BROKEN.code,
    )
}

/// Dropping the sender alone closes the connection: the server sees the client gone, though the
/// reader is still held.
pub async fn dropping_the_sender_alone_closes_the_connection(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let request = under_test.endpoint(TestEndpoint::Silent).await;
    let opened = open_reading(&*port, &request).await?;
    let OpenConnection { sender, chunks, .. } = opened.open;

    drop(sender);

    let seen = eventually(under_test, &request, "the client was gone", |seen| {
        seen.closed_by_client
    })
    .await
    .map(|_| ());
    drop(chunks);

    seen
}

/// What the server sent before it closed (END_STREAM, then a reset with no error, as the mesh's
/// gateway closes) is not lost to the client's own sends: a send after the close fails with
/// `connection_closed`, and the stream still gives every byte, then `None`.
pub async fn the_servers_bytes_survive_a_send_after_its_close_and_the_stream_ends_with_none(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let bytes = pattern_bytes(0, 10_000);
    let request = under_test
        .endpoint(TestEndpoint::SendsThenCloses {
            bytes: bytes.clone(),
        })
        .await;
    let mut opened = open_changing(&*port, &request).await?;

    // The first send goes, or finds the server gone already; either way the bytes are owed.
    let _ = opened.open.sender.send(b"first".to_vec()).await;
    pauses(5 * SETTLE_STEP).await;
    let late = opened.open.sender.send(b"late".to_vec()).await;
    expect_code(
        "a send after the server closed",
        late,
        CONNECTION_CLOSED.code,
    )?;

    let mut arrived = Vec::new();
    let end = within(&pauses, "the stream", async {
        while let Some(chunk) = opened.open.chunks.next().await {
            arrived.push(chunk?);
        }

        Ok::<(), Failure>(())
    })
    .await?;
    end?;

    expect_bounded(&arrived)?;
    expect_bytes("the bytes the server sent", &arrived.concat(), &bytes)
}

/// Bytes sent just before a close reach the server: a close ends the request body after what was
/// queued, it does not drop it.
pub async fn bytes_sent_just_before_a_close_reach_the_server(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_changing(&*port, &request).await?;

    let mut sent = 0;
    for index in 0..3 {
        let chunk = pattern_bytes(sent, 1000 + index);
        sent += chunk.len();
        opened.open.sender.send(chunk).await?;
    }
    opened.open.sender.close().await?;

    let observed = eventually(under_test, &request, "all the bytes arrived", |seen| {
        seen.received_bytes == sent as u64
    })
    .await?;

    expect(
        observed.closed_cleanly,
        "a close ends the request body cleanly",
    )
}

// ---------------------------------------------------------------------------------------------
// Closing.

/// Closing the sender closes the whole connection: the stream ends cleanly, a send is
/// `connection_closed`, and the server sees the client gone.
pub async fn closing_the_sender_closes_both_directions(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_changing(&*port, &request).await?;

    let arrived = within(
        &pauses,
        "the exchange",
        echoed(&mut opened.open, &[b"hello".to_vec()]),
    )
    .await??;
    expect_bytes("the echo", &arrived.concat(), b"hello")?;

    opened.open.sender.close().await?;

    let end = within(&pauses, "the stream", opened.open.chunks.next()).await?;
    expect(
        end.is_none(),
        "the stream of a closed connection ends cleanly",
    )?;
    expect_code(
        "a send after the close",
        opened.open.sender.send(vec![1]).await,
        CONNECTION_CLOSED.code,
    )?;

    eventually(under_test, &request, "the client closed", |seen| {
        seen.closed_by_client
    })
    .await
    .map(|_| ())
}

/// Dropping the connection, both halves, is closing it.
pub async fn dropping_the_connection_closes_it_for_the_server(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let request = under_test.endpoint(TestEndpoint::Silent).await;
    let opened = open_reading(&*port, &request).await?;

    drop(opened);

    eventually(under_test, &request, "the client was gone", |seen| {
        seen.closed_by_client
    })
    .await
    .map(|_| ())
}

// ---------------------------------------------------------------------------------------------
// Cancellation.

/// A call cancelled while the stream waits for bytes ends it with `cancelled`, at once; the
/// connection is closed on both sides.
pub async fn cancelling_the_call_closes_the_connection_while_it_waits_for_bytes(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Silent).await;
    let mut opened = open_changing(&*port, &request).await?;
    let cancellation = opened.cancellation.clone();

    let waiting = opened.open.chunks.next();
    let cancelling = async {
        pauses(SETTLE_STEP).await;
        cancellation.cancel();
    };
    let (next, ()) = within(&pauses, "the wait for bytes", join(waiting, cancelling)).await?;

    match next {
        Some(Err(failure)) => expect_equal("the failure", failure.code.as_str(), "cancelled")?,
        other => {
            return Err(Broken::new(format!(
                "a stream that waited for bytes when the call was cancelled gave {other:?}, \
                 not `cancelled`"
            )));
        }
    }
    expect(
        opened.open.chunks.next().await.is_none(),
        "the stream ends after the failure",
    )?;
    expect_code(
        "a send after the cancellation",
        opened.open.sender.send(vec![1]).await,
        "cancelled",
    )?;

    eventually(under_test, &request, "the client was gone", |seen| {
        seen.closed_by_client
    })
    .await
    .map(|_| ())
}

/// A cancelled call aborts the request body: the server sees a reset, never a clean end that
/// looks like a request the client finished.
pub async fn cancelling_the_call_aborts_the_request_body_it_does_not_end_it_cleanly(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_changing(&*port, &request).await?;

    let arrived = within(
        &pauses,
        "the exchange",
        echoed(&mut opened.open, &[b"hello".to_vec()]),
    )
    .await??;
    expect_bytes("the echo", &arrived.concat(), b"hello")?;
    opened.cancellation.cancel();
    let _ = within(&pauses, "the stream", opened.open.chunks.next()).await?;

    let observed = eventually(under_test, &request, "the client was gone", |seen| {
        seen.closed_by_client
    })
    .await?;

    expect(
        !observed.closed_cleanly,
        "a cancellation aborts the request body, it does not end it",
    )
}

/// A call cancelled after the secure channel is up, while the server has not answered the
/// opening, reports the effect of a changing connection exactly once: the request left. (A
/// cancellation while the channel is not up reports none: see the opening that waits.)
pub async fn cancelling_an_opening_the_server_never_answers_reports_its_effect_once(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::NeverAnswers).await;
    let (context, cancellation) = new_context();

    let opening = opening(&*port, &context, true, request.clone());
    let cancelling = async {
        pauses(ANSWER_LIMIT / 4).await;
        cancellation.cancel();
    };
    let (opened, ()) = within(&pauses, "the opening", join(opening, cancelling)).await?;

    expect_code("the opening", opened.map(|_| ()), "cancelled")?;
    expect_equal(
        "the effects",
        context.effects_as_json(),
        vec![serde_json::json!({"kind": CONNECTION_OPENED.kind, "address": request.address})],
    )
}

/// A call cancelled while a send waits for the server to take bytes ends the send with
/// `cancelled`.
pub async fn cancelling_the_call_ends_a_send_that_waits(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Silent).await;
    let mut opened = open_reading(&*port, &request).await?;
    let cancellation = opened.cancellation.clone();

    fill(&mut opened.open.sender, &pauses).await?;

    let waiting = opened.open.sender.send(vec![1; 10]);
    let cancelling = async {
        pauses(SETTLE_STEP).await;
        cancellation.cancel();
    };
    let (sent, ()) = within(&pauses, "the send", join(waiting, cancelling)).await?;

    expect_code("the send that waited", sent, "cancelled")?;

    eventually(under_test, &request, "the client was gone", |seen| {
        seen.closed_by_client
    })
    .await
    .map(|_| ())
}

/// A call cancelled while the connection is still opening ends the opening with `cancelled` and
/// reports no effect: nothing was open.
pub async fn cancelling_the_call_ends_an_opening_that_waits(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.blackhole().await;
    let (context, cancellation) = new_context();

    let opening = opening(&*port, &context, true, request);
    let cancelling = async {
        pauses(SETTLE_STEP).await;
        cancellation.cancel();
    };
    let (opened, ()) = within(&pauses, "the opening", join(opening, cancelling)).await?;

    expect_code("the opening", opened.map(|_| ()), "cancelled")?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())
}

// ---------------------------------------------------------------------------------------------
// Bounds.

/// A chunk of no bytes is `connection_chunk_empty`, nothing is sent, and the connection stays
/// usable.
pub async fn a_chunk_of_no_bytes_is_refused_and_nothing_is_sent(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_changing(&*port, &request).await?;

    expect_code(
        "an empty chunk",
        opened.open.sender.send(Vec::new()).await,
        CONNECTION_CHUNK_EMPTY.code,
    )?;

    let arrived = within(
        &pauses,
        "the exchange",
        echoed(&mut opened.open, &[b"after".to_vec()]),
    )
    .await??;

    expect_bytes("what came back", &arrived.concat(), b"after")
}

/// A chunk over the bound is `connection_chunk_too_large`, nothing of it goes out, and the
/// connection stays usable.
pub async fn a_chunk_over_the_bound_is_refused_and_nothing_is_sent(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_changing(&*port, &request).await?;

    expect_code(
        "a chunk one byte over the bound",
        opened
            .open
            .sender
            .send(pattern_bytes(0, MAX_CHUNK_BYTES + 1))
            .await,
        CONNECTION_CHUNK_TOO_LARGE.code,
    )?;

    let arrived = within(
        &pauses,
        "the exchange",
        echoed(&mut opened.open, &[b"after".to_vec()]),
    )
    .await??;

    expect_bytes(
        "what came back: nothing of the refused chunk",
        &arrived.concat(),
        b"after",
    )
}

/// A server that reads nothing makes the sender wait after a bounded number of bytes.
pub async fn a_sender_waits_for_a_server_that_reads_nothing(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Silent).await;
    let mut opened = open_changing(&*port, &request).await?;

    let taken = fill(&mut opened.open.sender, &pauses).await?;

    expect(
        taken <= SEND_BOUND_BYTES,
        &format!("a sender holds at most {SEND_BOUND_BYTES} bytes, not {taken}"),
    )
}

/// A reader that reads one chunk and then no more holds the server back as well: what the server
/// pushes stays bounded.
pub async fn a_reader_that_reads_a_little_still_holds_the_server_back(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Floods).await;
    let mut opened = open_reading(&*port, &request).await?;

    let first = within(&pauses, "the first chunk", opened.open.chunks.next()).await?;
    expect(
        matches!(first, Some(Ok(_))),
        "a flooding server gives its first chunk",
    )?;
    pauses(IDLE_LIMIT / 2).await;
    let observed = under_test.observed(&request).await;

    expect(
        observed.sent_bytes <= RECEIVE_BOUND_BYTES,
        &format!(
            "a server pushes at most {RECEIVE_BOUND_BYTES} bytes at a reader that read one \
             chunk, not {}",
            observed.sent_bytes
        ),
    )
}

/// A reader that asks for no bytes holds the server back: it pushes a bounded number of bytes
/// and no more.
pub async fn a_server_is_held_back_by_a_reader_that_reads_nothing(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Floods).await;
    let opened = open_reading(&*port, &request).await?;

    pauses(IDLE_LIMIT / 2).await;
    let observed = under_test.observed(&request).await;

    expect(
        observed.sent_bytes <= RECEIVE_BOUND_BYTES,
        &format!(
            "a server pushes at most {RECEIVE_BOUND_BYTES} bytes at a reader that asks for \
             none, not {}",
            observed.sent_bytes
        ),
    )?;

    drop(opened);

    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Limits.

/// A connection with no byte either way for the idle limit ends with `connection_idle`, and the
/// server sees it closed.
pub async fn a_connection_nobody_writes_to_or_reads_from_is_closed_as_idle(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Silent).await;
    let mut opened = open_reading(&*port, &request).await?;

    let next = within_bound(
        &pauses,
        "the idle stream",
        twice(IDLE_LIMIT),
        opened.open.chunks.next(),
    )
    .await?;
    match next {
        Some(Err(failure)) => {
            expect_equal("the failure", failure.code.as_str(), CONNECTION_IDLE.code)?;
        }
        other => {
            return Err(Broken::new(format!(
                "a stream idle for {IDLE_LIMIT:?} gave {other:?}, not `connection_idle`"
            )));
        }
    }
    expect(
        opened.open.chunks.next().await.is_none(),
        "the stream ends after the failure",
    )?;
    expect_code(
        "a send after the idle failure",
        opened.open.sender.send(vec![1]).await,
        CONNECTION_IDLE.code,
    )?;

    eventually(under_test, &request, "the client was gone", |seen| {
        seen.closed_by_client
    })
    .await
    .map(|_| ())
}

/// A send that waits for a server that reads nothing is not a reason to stay open: the idle
/// time runs while the sender is blocked, and the send ends with `connection_idle` within about
/// twice the limit.
pub async fn a_send_that_waits_for_a_server_that_reads_nothing_ends_connection_idle(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Silent).await;
    let mut opened = open_changing(&*port, &request).await?;

    fill(&mut opened.open.sender, &pauses).await?;
    let blocked = within_bound(
        &pauses,
        "the blocked send",
        twice(IDLE_LIMIT),
        opened.open.sender.send(vec![1; 10]),
    )
    .await?;

    expect_code("the blocked send", blocked, CONNECTION_IDLE.code)?;
    eventually(under_test, &request, "the client was gone", |seen| {
        seen.closed_by_client
    })
    .await
    .map(|_| ())
}

/// Bytes either way start the idle time again: a byte now and then keeps a connection open for
/// more than twice the idle limit.
pub async fn bytes_keep_a_connection_from_idling(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;
    let mut opened = open_changing(&*port, &request).await?;

    for round in 0..7_u8 {
        pauses(IDLE_LIMIT / 3).await;
        let arrived = within(
            &pauses,
            "the exchange",
            echoed(&mut opened.open, &[vec![round]]),
        )
        .await?
        .map_err(|failure| {
            Broken::new(format!(
                "round {round}, after {} idle limits: the port failed: {failure}",
                f64::from(round) / 3.0
            ))
        })?;
        expect_bytes("the echo", &arrived.concat(), &[round])?;
    }

    Ok(())
}

/// A server nobody listens at is `connection_unreachable`.
pub async fn a_refused_connection_is_connection_unreachable(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.unreachable().await;

    let reading = within(&pauses, "the opening", open_reading(&*port, &request)).await?;
    let changing = within(&pauses, "the opening", open_changing(&*port, &request)).await?;

    expect_code("a reading opening", reading, CONNECTION_UNREACHABLE.code)?;
    expect_code("a changing opening", changing, CONNECTION_UNREACHABLE.code)
}

/// A server that takes the connection and never sets up the secure channel is
/// `connection_timed_out`, within the host's limit.
pub async fn a_server_that_never_sets_up_the_channel_is_a_connect_timeout(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.blackhole().await;

    let reading = within_bound(
        &pauses,
        "the opening",
        twice(CONNECT_LIMIT),
        open_reading(&*port, &request),
    )
    .await?;

    expect_code("a reading opening", reading, CONNECTION_TIMED_OUT.code)
}

/// A server that takes the opening and never answers it is `connection_timed_out` too, and a
/// changing connection reports its effect, because the request left and may have been acted on.
pub async fn an_opening_that_is_never_answered_times_out_and_may_have_changed_something(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::NeverAnswers).await;

    let (context, _) = new_context();
    let changing = within_bound(
        &pauses,
        "the opening",
        twice(ANSWER_LIMIT),
        opening(&*port, &context, true, request.clone()),
    )
    .await?;
    expect_code(
        "a changing opening",
        changing.map(|_| ()),
        CONNECTION_TIMED_OUT.code,
    )?;
    expect_equal(
        "the effects of the opening that may have reached the server",
        context.effects_as_json(),
        vec![serde_json::json!({"kind": CONNECTION_OPENED.kind, "address": request.address})],
    )?;

    let (context, _) = new_context();
    let reading = within_bound(
        &pauses,
        "the opening",
        twice(ANSWER_LIMIT),
        opening(&*port, &context, false, request.clone()),
    )
    .await?;
    expect_code(
        "a reading opening",
        reading.map(|_| ()),
        CONNECTION_TIMED_OUT.code,
    )?;
    expect_equal(
        "the effects of a reading opening",
        context.effects_as_json(),
        Vec::new(),
    )
}

/// A server that answers the opening with another status than 200 opens nothing: the answer is
/// its refusal as data, with the status, the headers (`retry-after`) and at most
/// [`REFUSAL_BODY_BYTES`] of its body, however long, and no effect.
pub async fn an_answer_other_than_200_is_a_refusal_with_its_status_headers_and_body(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test
        .endpoint(TestEndpoint::Refuses {
            status: 503,
            headers: vec![("retry-after".to_owned(), "7".to_owned())],
            body: br#"{"error":"still_waking","retry_after":7}"#.to_vec(),
        })
        .await;

    let (context, _) = new_context();
    let answer = within(
        &pauses,
        "the opening",
        port.open_changing(&context, request.clone()),
    )
    .await??;
    let OpeningAnswer::Refused(refusal) = answer else {
        return Err(Broken::new("a refused opening gave a connection"));
    };

    expect_equal("the status", refusal.status, 503)?;
    expect(
        refusal
            .headers
            .contains(&("retry-after".to_owned(), "7".to_owned())),
        &format!("the headers {:?} hold retry-after: 7", refusal.headers),
    )?;
    expect_bytes(
        "the body",
        &refusal.body,
        br#"{"error":"still_waking","retry_after":7}"#,
    )?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    expect_equal(
        "the openings the server took",
        under_test.observed(&request).await.openings,
        1,
    )?;

    let long = under_test
        .endpoint(TestEndpoint::Refuses {
            status: 500,
            headers: Vec::new(),
            body: vec![b'x'; 4 * REFUSAL_BODY_BYTES],
        })
        .await;
    let answer = within(
        &pauses,
        "the opening",
        port.open_reading(&Cancellation::new(), long),
    )
    .await??;
    let OpeningAnswer::Refused(refusal) = answer else {
        return Err(Broken::new("a refused opening gave a connection"));
    };

    expect(
        refusal.body.len() <= REFUSAL_BODY_BYTES,
        &format!(
            "a refusal's body is at most {REFUSAL_BODY_BYTES} bytes, not {}",
            refusal.body.len()
        ),
    )
}

/// A server whose certificate is not the pinned one is `connection_certificate_not_pinned`; the
/// request never reaches it, so it sees no opening, and a changing connection reports nothing.
pub async fn another_certificate_than_the_pinned_one_is_refused_before_anything_is_sent(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let mut request = under_test.endpoint(TestEndpoint::Echoes).await;
    if let Some(byte) = request.pinned_certificate.last_mut() {
        *byte ^= 0xff;
    }

    let (context, _) = new_context();
    let opened = within(
        &pauses,
        "the opening",
        opening(&*port, &context, true, request.clone()),
    )
    .await?;

    expect_code(
        "the opening",
        opened.map(|_| ()),
        CONNECTION_CERTIFICATE_NOT_PINNED.code,
    )?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    expect_equal(
        "the openings the server took",
        under_test.observed(&request).await.openings,
        0,
    )
}

/// An address that is no `https://host[:port]/path`, a header the opening may not carry and an
/// empty pin are `connection_request_invalid`, before anything is sent.
pub async fn a_request_no_host_takes_is_refused_before_anything_is_sent(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let good = under_test.endpoint(TestEndpoint::Echoes).await;
    let authority = good
        .address
        .strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or_default()
        .to_owned();
    let path = good
        .address
        .split_once(&authority)
        .map_or("", |(_, path)| path)
        .to_owned();

    let bad_addresses = [
        String::new(),
        authority.clone(),
        format!("http://{authority}{path}"),
        format!("wss://{authority}{path}"),
        format!("ftp://{authority}{path}"),
        format!("HTTPS://{authority}{path}"),
        "https://".to_owned(),
        format!("https:///{path}"),
        "https://:443/x".to_owned(),
        "https://host:0/x".to_owned(),
        "https://host:65536/x".to_owned(),
        "https://host:port/x".to_owned(),
        "https://user@host/x".to_owned(),
        "https://ho st/x".to_owned(),
        "https://host_name/x".to_owned(),
        format!("https://{authority}{path}?query=1"),
        format!("https://{authority}{path}#fragment"),
        "https://[::1/x".to_owned(),
        "https://host/\u{7f}".to_owned(),
    ];
    let mut bad_requests: Vec<(String, ConnectionRequest)> = bad_addresses
        .into_iter()
        .map(|address| {
            (
                format!("the address {address:?}"),
                ConnectionRequest {
                    address,
                    ..good.clone()
                },
            )
        })
        .collect();
    for header in [
        ("host", "elsewhere"),
        ("content-length", "5"),
        ("transfer-encoding", "chunked"),
        ("connection", "close"),
        ("te", "trailers"),
        (":path", "/"),
        ("", "value"),
        ("bad name", "value"),
        ("x-newline", "a\r\nb: c"),
        ("x-nul", "a\0b"),
    ] {
        let mut headers = good.headers.clone();
        headers.push((header.0.to_owned(), header.1.to_owned()));
        bad_requests.push((
            format!("the header {header:?}"),
            ConnectionRequest {
                headers,
                ..good.clone()
            },
        ));
    }
    bad_requests.push((
        "an empty pin".to_owned(),
        ConnectionRequest {
            pinned_certificate: Vec::new(),
            ..good.clone()
        },
    ));

    for (what, request) in bad_requests {
        let (context, _) = new_context();
        let reading = within(
            &pauses,
            "the opening",
            opening(&*port, &context, false, request.clone()),
        )
        .await?;
        expect_code(
            &format!("a reading opening with {what}"),
            reading.map(|_| ()),
            CONNECTION_REQUEST_INVALID.code,
        )?;
        let changing = within(
            &pauses,
            "the opening",
            opening(&*port, &context, true, request),
        )
        .await?;
        expect_code(
            &format!("a changing opening with {what}"),
            changing.map(|_| ()),
            CONNECTION_REQUEST_INVALID.code,
        )?;
        expect_equal("the effects", context.effects_as_json(), Vec::new())?;
    }

    expect_equal(
        "the openings the server took",
        under_test.observed(&good).await.openings,
        0,
    )
}

/// The headers of the opening reach the server, and the server's answer headers come back, names
/// in lower case.
pub async fn the_openings_headers_reach_the_server_and_its_answers_come_back(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;

    let opened = open_reading(&*port, &request).await?;
    let observed = under_test.observed(&request).await;

    expect_equal("the openings", observed.openings, 1)?;
    expect_equal(
        "the method of the opening",
        observed.method.as_str(),
        "POST",
    )?;
    expect(
        request
            .headers
            .iter()
            .all(|header| observed.opening_headers.contains(header)),
        &format!(
            "the server saw the headers {:?} of the opening, not {:?}",
            request.headers, observed.opening_headers
        ),
    )?;
    expect(
        opened
            .open
            .answer_headers
            .contains(&(ANSWER_HEADER.to_owned(), ANSWER_VALUE.to_owned())),
        &format!(
            "the answer headers {:?} hold {ANSWER_HEADER}: {ANSWER_VALUE}",
            opened.open.answer_headers
        ),
    )
}

// ---------------------------------------------------------------------------------------------
// Effects.

/// A changing connection reports `connection_opened` once, with its address, however much goes
/// through it and however it ends; a reading connection reports nothing.
pub async fn a_changing_connection_reports_its_effect_once_and_a_reading_one_none(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let request = under_test.endpoint(TestEndpoint::Echoes).await;

    let mut changing = open_changing(&*port, &request).await?;
    let opened_effect =
        vec![serde_json::json!({"kind": CONNECTION_OPENED.kind, "address": request.address})];
    expect_equal(
        "the effects of a changing connection once it is open",
        changing.context.effects_as_json(),
        opened_effect.clone(),
    )?;
    within(
        &pauses,
        "the exchange",
        echoed(&mut changing.open, &[b"one".to_vec(), b"two".to_vec()]),
    )
    .await??;
    changing.open.sender.close().await?;
    expect_equal(
        "the effects of a changing connection that was used and closed",
        changing.context.effects_as_json(),
        opened_effect,
    )?;

    let mut reading = open_reading(&*port, &request).await?;
    within(
        &pauses,
        "the exchange",
        echoed(&mut reading.open, &[b"one".to_vec()]),
    )
    .await??;
    reading.open.sender.close().await?;
    expect_equal(
        "the effects of a reading connection",
        reading.context.effects_as_json(),
        Vec::new(),
    )
}

/// A connection that did not open because the request was invalid, the server could not be
/// reached or it answered with a refusal reports no effect.
pub async fn a_connection_that_failed_to_open_reports_no_effect(
    under_test: &mut dyn ConnectionUnderTest,
) -> Result<(), Broken> {
    let port = under_test.connection();
    let pauses = under_test.pauses();
    let unreachable = under_test.unreachable().await;
    let blackhole = under_test.blackhole().await;
    let refusing = under_test
        .endpoint(TestEndpoint::Refuses {
            status: 403,
            headers: Vec::new(),
            body: Vec::new(),
        })
        .await;

    for (what, request) in [
        ("an unreachable server", unreachable),
        ("a server that never sets up the channel", blackhole),
        ("a refusal", refusing),
    ] {
        let (context, _) = new_context();
        let opened = within(
            &pauses,
            "the opening",
            opening(&*port, &context, true, request),
        )
        .await?;

        expect(opened.is_err(), &format!("{what} opens no connection"))?;
        expect_equal(
            &format!("the effects after {what}"),
            context.effects_as_json(),
            Vec::new(),
        )?;
    }

    Ok(())
}
