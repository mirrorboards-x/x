//! A network that answers by script and records every call, and takes answers of at most
//! [`ANSWER_LIMIT_BYTES`], the limit the network's conformance suite expects. A test places servers at addresses
//! ([`SubstituteNetwork::place`]): the substitute node, or a scripted list of answers
//! ([`SubstituteNetwork::script`]). A call to an address without a server fails as one to a
//! server that cannot be reached. A pause moves the steered clock it was given instead of
//! waiting.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use x_core::{CallContext, Failure};
use x_ports::network::effects::report_command_sent;
use x_ports::network::failures::{
    ANSWER_TOO_LARGE, CONNECTION_FAILED, REDIRECT_NOT_FOLLOWED, REQUEST_FAILED, REQUEST_TIMED_OUT,
};

/// The largest answer the substitute network takes, in bytes: the limit the network's
/// conformance suite expects of a network under test.
pub const ANSWER_LIMIT_BYTES: usize = 64 * 1024;
use x_ports::network::{HttpAnswer, HttpCommand, HttpRead, Network, NetworkRead};

use crate::clock::SteeredClock;

/// How many times a reading call is tried before its failure is given back, as in the system's
/// network port.
pub const READ_ATTEMPTS: usize = 3;

/// A call as a server received it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedCall {
    /// `GET` or `POST`.
    pub method: String,
    pub address: String,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Whether the call was the network's changing call.
    pub changing: bool,
    /// The extra TLS roots the call carried (`Network::tls_roots` of its network).
    pub tls_roots: Option<String>,
}

/// What a server does with a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerAnswer {
    Answer(HttpAnswer),
    /// Takes the call and closes the connection without an answer.
    ClosesWithoutAnswer,
    /// Takes the call and never answers; the host's time limit ends the wait.
    Silent,
    /// Takes the call and never answers, past any time limit: only the caller's cancel ends the
    /// wait, so a test sees a call that is still running.
    NeverAnswers,
}

/// A server on the substitute network.
pub trait SubstituteServer {
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer;

    /// Time passes while a caller pauses: a node commits the blocks of the seconds that went by.
    /// A server that has no time does nothing.
    fn elapse(&self, _duration: Duration) {}
}

/// A server that gives its answers in order and then repeats the last one.
pub struct ScriptedServer {
    answers: RefCell<VecDeque<ServerAnswer>>,
}

impl SubstituteServer for ScriptedServer {
    fn answer(&self, _call: &ReceivedCall) -> ServerAnswer {
        let mut answers = self.answers.borrow_mut();

        if answers.len() > 1 {
            return answers.pop_front().expect("more than one answer is left");
        }

        answers
            .front()
            .cloned()
            .unwrap_or(ServerAnswer::ClosesWithoutAnswer)
    }
}

/// The substitute network port.
#[derive(Default)]
pub struct SubstituteNetwork {
    servers: RefCell<Vec<(String, Rc<dyn SubstituteServer>)>>,
    calls: RefCell<Vec<ReceivedCall>>,
    clock: Option<SteeredClock>,
}

impl SubstituteNetwork {
    pub fn new() -> Self {
        Self::default()
    }

    /// The network whose pauses move `clock` forward instead of waiting.
    pub fn with_clock(clock: SteeredClock) -> Self {
        Self {
            clock: Some(clock),
            ..Self::default()
        }
    }

    /// Places `server` at `address`; a call goes to the server whose address it starts with.
    pub fn place(&self, address: &str, server: Rc<dyn SubstituteServer>) {
        self.servers.borrow_mut().push((address.to_owned(), server));
    }

    /// Places at `address` a server that gives `answers` in order and then repeats the last.
    pub fn script(&self, address: &str, answers: Vec<ServerAnswer>) {
        let server = ScriptedServer {
            answers: RefCell::new(answers.into()),
        };

        self.place(address, Rc::new(server));
    }

    /// Every call that reached a server, in order.
    pub fn calls(&self) -> Vec<ReceivedCall> {
        self.calls.borrow().clone()
    }

    /// The calls that reached the server at `address`.
    pub fn calls_to(&self, address: &str) -> Vec<ReceivedCall> {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call.address.starts_with(address))
            .cloned()
            .collect()
    }

    fn server_for(&self, address: &str) -> Option<Rc<dyn SubstituteServer>> {
        self.servers
            .borrow()
            .iter()
            .rev()
            .find(|(place, _)| address.starts_with(place.as_str()))
            .map(|(_, server)| server.clone())
    }

    /// One attempt of a call: the answer's status once it arrived, and the whole answer or the
    /// failure.
    async fn send(&self, call: ReceivedCall) -> (Option<u16>, Result<HttpAnswer, Failure>) {
        let Some(server) = self.server_for(&call.address) else {
            let unreachable =
                CONNECTION_FAILED.failure(format!("{} cannot be reached", call.address));

            return (None, Err(unreachable));
        };

        self.calls.borrow_mut().push(call.clone());

        match server.answer(&call) {
            ServerAnswer::Answer(answer) if (300..400).contains(&answer.status) => {
                let redirect = REDIRECT_NOT_FOLLOWED.failure(format!(
                    "{} answered with the redirect {}, which x does not follow",
                    call.address, answer.status
                ));

                (Some(answer.status), Err(redirect))
            }
            ServerAnswer::Answer(answer) if answer.body.len() > ANSWER_LIMIT_BYTES => {
                let too_large = ANSWER_TOO_LARGE.failure(format!(
                    "the answer of {} is larger than {ANSWER_LIMIT_BYTES} bytes",
                    call.address
                ));

                (Some(answer.status), Err(too_large))
            }
            ServerAnswer::Answer(answer) => (Some(answer.status), Ok(answer)),
            ServerAnswer::ClosesWithoutAnswer => {
                let failed = REQUEST_FAILED.failure(format!(
                    "{} closed the connection without an answer",
                    call.address
                ));

                (None, Err(failed))
            }
            ServerAnswer::Silent => {
                let timed_out =
                    REQUEST_TIMED_OUT.failure(format!("{} did not answer in time", call.address));

                (None, Err(timed_out))
            }
            ServerAnswer::NeverAnswers => std::future::pending().await,
        }
    }
}

/// A failure after which a reading call is tried again: the server was not reached, or the
/// connection broke before an answer came.
fn is_transient(failure: &Failure) -> bool {
    failure.code == CONNECTION_FAILED.code || failure.code == REQUEST_FAILED.code
}

#[async_trait(?Send)]
impl NetworkRead for SubstituteNetwork {
    async fn read(&self, request: HttpRead) -> Result<HttpAnswer, Failure> {
        let call = ReceivedCall {
            method: request.method.name().to_owned(),
            address: request.address,
            content_type: request.content_type,
            headers: request.headers,
            body: request.body,
            changing: false,
            tls_roots: request.tls_roots,
        };

        let mut attempt = 1;
        loop {
            let (_status, outcome) = self.send(call.clone()).await;
            match outcome {
                Err(failure) if is_transient(&failure) && attempt < READ_ATTEMPTS => attempt += 1,
                outcome => return outcome,
            }
        }
    }

    async fn pause(&self, duration: Duration) {
        if let Some(clock) = &self.clock {
            clock.advance(duration);
        }
        let servers: Vec<_> = self
            .servers
            .borrow()
            .iter()
            .map(|(_, server)| server.clone())
            .collect();
        for server in servers {
            server.elapse(duration);
        }
    }
}

#[async_trait(?Send)]
impl Network for SubstituteNetwork {
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, Failure> {
        // Ctrl-C up to here sends nothing: the call's cancellation is checked right before the
        // request leaves.
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        let call = ReceivedCall {
            method: "POST".to_owned(),
            address: request.address.clone(),
            content_type: request.content_type,
            headers: request.headers,
            body: request.body,
            changing: true,
            tls_roots: request.tls_roots,
        };

        let (status, outcome) = self.send(call).await;

        // A call to an address without a server reached nothing; any other may have reached
        // it, with the status when it arrived.
        let never_left = outcome
            .as_ref()
            .is_err_and(|failure| failure.code == CONNECTION_FAILED.code);
        if !never_left {
            report_command_sent(context, &request.address, status);
        }

        outcome
    }
}
