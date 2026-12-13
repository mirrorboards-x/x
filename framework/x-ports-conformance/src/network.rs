//! The conformance suite of the network port ([`x_ports::network::Network`]).
//!
//! The suite talks to a test server on the same computer, never to live services: the
//! implementation's [`NetworkUnderTest`] gives addresses of endpoints that behave as a
//! [`TestEndpoint`] says and tells which calls reached them. The system's network uses the
//! server of [`crate::test_server`] in its own process; the browser's network reaches the same
//! server, started as the program `x-ports-test-server`, through [`crate::test_server_control`];
//! the substitute network scripts the same behaviour.

use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use x_core::{CallContext, CallContextOptions, Cancellation, ErrorKind};
use x_ports::network::failures::{
    ALL as NETWORK_CODES, ANSWER_TOO_LARGE, CONNECTION_FAILED, REDIRECT_NOT_FOLLOWED,
    REQUEST_TIMED_OUT,
};
use x_ports::network::{HttpCommand, HttpMethod, HttpRead, Network};

use crate::promises::{Broken, PortNotConforming, Suite, expect, expect_equal};

/// The largest answer the network under test takes, in bytes: its host's limit in the test.
pub const ANSWER_LIMIT_BYTES: usize = 64 * 1024;

/// How an endpoint of the test server behaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TestEndpoint {
    /// Answers every call with `status` and `body`.
    Answer { status: u16, body: Vec<u8> },
    /// Closes the first connection after reading the call, without an answer; then answers
    /// with status 200 and `body`.
    ClosesFirstThenAnswers { body: Vec<u8> },
    /// Takes the call and never answers; the network's time limit ends the wait.
    Silent,
}

/// A call as an endpoint received it; header names in lower case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceivedCall {
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl ReceivedCall {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What the suite needs of a network implementation.
#[async_trait(?Send)]
pub trait NetworkUnderTest {
    /// A fresh network port whose time limit is short, a few seconds at most, and whose largest
    /// answer is [`ANSWER_LIMIT_BYTES`].
    fn network(&mut self) -> Rc<dyn Network>;

    /// The address of a new endpoint that behaves as `endpoint`. Asynchronous, because a
    /// browser asks the test server for it over the network.
    async fn endpoint(&mut self, endpoint: TestEndpoint) -> String;

    /// An address nothing listens on.
    async fn unreachable_address(&mut self) -> String;

    /// The calls the endpoint at `address` received, in order.
    async fn received(&mut self, address: &str) -> Vec<ReceivedCall>;

    /// The time since an arbitrary start, by the clock the network's pauses follow.
    fn monotonic(&self) -> Duration;
}

/// Checks every promise of the network port.
pub async fn check_network(under_test: &mut dyn NetworkUnderTest) -> Result<(), PortNotConforming> {
    let mut suite = Suite::new("network");

    suite.record(
        "a_read_gives_the_answer_with_its_status",
        a_read_gives_the_answer_with_its_status(under_test).await,
    );
    suite.record(
        "a_read_sends_its_method_headers_and_body",
        a_read_sends_its_method_headers_and_body(under_test).await,
    );
    suite.record(
        "a_read_that_failed_transiently_is_tried_again",
        a_read_that_failed_transiently_is_tried_again(under_test).await,
    );
    suite.record(
        "a_command_is_sent_once_and_reports_its_effect",
        a_command_is_sent_once_and_reports_its_effect(under_test).await,
    );
    suite.record(
        "a_command_of_a_cancelled_call_is_not_sent",
        a_command_of_a_cancelled_call_is_not_sent(under_test).await,
    );
    suite.record(
        "a_command_without_an_answer_is_not_repeated",
        a_command_without_an_answer_is_not_repeated(under_test).await,
    );
    suite.record(
        "a_command_that_timed_out_is_not_sent_again_and_reports_no_status",
        a_command_that_timed_out_is_not_sent_again_and_reports_no_status(under_test).await,
    );
    suite.record(
        "an_answer_over_the_limit_is_answer_too_large",
        an_answer_over_the_limit_is_answer_too_large(under_test).await,
    );
    suite.record(
        "a_command_over_the_limit_reports_its_status",
        a_command_over_the_limit_reports_its_status(under_test).await,
    );
    suite.record(
        "a_redirect_is_not_followed",
        a_redirect_is_not_followed(under_test).await,
    );
    suite.record(
        "a_silent_server_ends_with_request_timed_out",
        a_silent_server_ends_with_request_timed_out(under_test).await,
    );
    suite.record(
        "an_unreachable_server_ends_with_connection_failed",
        an_unreachable_server_ends_with_connection_failed(under_test).await,
    );
    suite.record(
        "a_pause_waits_its_duration",
        a_pause_waits_its_duration(under_test).await,
    );

    suite.end()
}

fn get(address: &str) -> HttpRead {
    HttpRead {
        method: HttpMethod::Get,
        address: address.to_owned(),
        content_type: String::new(),
        headers: Vec::new(),
        body: Vec::new(),
        tls_roots: None,
    }
}

fn command_to(address: &str) -> HttpCommand {
    HttpCommand {
        address: address.to_owned(),
        content_type: "application/json".to_owned(),
        headers: Vec::new(),
        body: b"{\"change\":1}".to_vec(),
        tls_roots: None,
    }
}

fn context() -> CallContext {
    CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: Cancellation::new(),
    })
}

pub async fn a_read_gives_the_answer_with_its_status(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let found = under_test
        .endpoint(TestEndpoint::Answer {
            status: 200,
            body: b"hello".to_vec(),
        })
        .await;
    let missing = under_test
        .endpoint(TestEndpoint::Answer {
            status: 404,
            body: b"missing".to_vec(),
        })
        .await;

    let found = network.read(get(&found)).await?;
    let missing = network.read(get(&missing)).await?;

    expect_equal(
        "the found answer",
        (found.status, found.body),
        (200, b"hello".to_vec()),
    )?;
    expect_equal(
        "the refusal, an answer too",
        (missing.status, missing.body),
        (404, b"missing".to_vec()),
    )
}

pub async fn a_read_sends_its_method_headers_and_body(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test
        .endpoint(TestEndpoint::Answer {
            status: 200,
            body: Vec::new(),
        })
        .await;

    network
        .read(HttpRead {
            method: HttpMethod::Post,
            address: address.clone(),
            content_type: "application/json".to_owned(),
            headers: vec![("x-conformance".to_owned(), "yes".to_owned())],
            body: b"{\"read\":1}".to_vec(),
            tls_roots: None,
        })
        .await?;

    let received = under_test.received(&address).await;
    let [call] = received.as_slice() else {
        return Err(Broken::new(format!(
            "the endpoint received {} calls, not 1",
            received.len()
        )));
    };

    expect_equal("the method", call.method.as_str(), "POST")?;
    expect_equal("the header", call.header("x-conformance"), Some("yes"))?;
    expect_equal(
        "the content type",
        call.header("content-type"),
        Some("application/json"),
    )?;
    expect_equal("the body", call.body.as_slice(), b"{\"read\":1}".as_slice())
}

pub async fn a_read_that_failed_transiently_is_tried_again(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test
        .endpoint(TestEndpoint::ClosesFirstThenAnswers {
            body: b"second".to_vec(),
        })
        .await;

    let answer = network.read(get(&address)).await?;

    expect_equal(
        "the answer of the second attempt",
        answer.body,
        b"second".to_vec(),
    )?;
    expect_equal(
        "the calls received",
        under_test.received(&address).await.len(),
        2,
    )
}

pub async fn a_command_is_sent_once_and_reports_its_effect(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test
        .endpoint(TestEndpoint::Answer {
            status: 200,
            body: b"done".to_vec(),
        })
        .await;
    let context = context();

    let answer = network.command(&context, command_to(&address)).await?;

    expect_equal(
        "the answer",
        (answer.status, answer.body),
        (200, b"done".to_vec()),
    )?;
    expect_equal(
        "the calls received",
        under_test.received(&address).await.len(),
        1,
    )?;
    expect_equal(
        "the effects",
        context.effects_as_json(),
        vec![json!({"kind": "command_sent", "address": address, "status": 200})],
    )
}

/// The port checks the call's cancellation right before the request leaves: a command of a
/// cancelled call reaches nothing, reports no effect and ends with `cancelled`.
pub async fn a_command_of_a_cancelled_call_is_not_sent(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test
        .endpoint(TestEndpoint::Answer {
            status: 200,
            body: b"done".to_vec(),
        })
        .await;
    let cancellation = Cancellation::new();
    cancellation.cancel();
    let context = CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation,
    });

    let outcome = network.command(&context, command_to(&address)).await;

    match outcome {
        Ok(answer) => {
            return Err(Broken::new(format!(
                "a cancelled command was sent and answered {}",
                answer.status
            )));
        }
        Err(failure) => expect_equal("the code", failure.code.as_str(), "cancelled")?,
    }
    expect_equal(
        "the calls received",
        under_test.received(&address).await.len(),
        0,
    )?;
    expect_equal("the effects", context.effects_as_json(), Vec::new())
}

pub async fn a_command_without_an_answer_is_not_repeated(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test
        .endpoint(TestEndpoint::ClosesFirstThenAnswers {
            body: b"second".to_vec(),
        })
        .await;
    let context = context();

    let outcome = network.command(&context, command_to(&address)).await;

    expect(
        outcome.is_err(),
        "a command whose connection closed without an answer fails",
    )?;
    expect_equal(
        "the calls received",
        under_test.received(&address).await.len(),
        1,
    )?;
    expect_equal(
        "the effects",
        context.effects_as_json(),
        vec![json!({"kind": "command_sent", "address": address, "status": null})],
    )
}

pub async fn a_command_that_timed_out_is_not_sent_again_and_reports_no_status(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test.endpoint(TestEndpoint::Silent).await;
    let context = context();

    let outcome = network.command(&context, command_to(&address)).await;

    let failure = match outcome {
        Ok(answer) => {
            return Err(Broken::new(format!(
                "a silent server answered {}",
                answer.status
            )));
        }
        Err(failure) => failure,
    };
    expect_equal("the code", failure.code.as_str(), REQUEST_TIMED_OUT.code)?;
    expect_equal(
        "the calls received",
        under_test.received(&address).await.len(),
        1,
    )?;
    expect_equal(
        "the effects",
        context.effects_as_json(),
        vec![json!({"kind": "command_sent", "address": address, "status": null})],
    )
}

pub async fn an_answer_over_the_limit_is_answer_too_large(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test
        .endpoint(TestEndpoint::Answer {
            status: 200,
            body: vec![b'x'; ANSWER_LIMIT_BYTES + 1],
        })
        .await;

    let failure = match network.read(get(&address)).await {
        Ok(answer) => {
            return Err(Broken::new(format!(
                "an answer of {} bytes was taken",
                answer.body.len()
            )));
        }
        Err(failure) => failure,
    };

    expect_equal("the code", failure.code.as_str(), ANSWER_TOO_LARGE.code)?;
    expect_equal("the kind", failure.kind, ErrorKind::PayloadTooLarge)
}

/// A command whose status arrived reports it in `command_sent`, even when its body is refused
/// as too large.
pub async fn a_command_over_the_limit_reports_its_status(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test
        .endpoint(TestEndpoint::Answer {
            status: 200,
            body: vec![b'x'; ANSWER_LIMIT_BYTES + 1],
        })
        .await;
    let context = context();

    let failure = match network.command(&context, command_to(&address)).await {
        Ok(answer) => {
            return Err(Broken::new(format!(
                "an answer of {} bytes was taken",
                answer.body.len()
            )));
        }
        Err(failure) => failure,
    };

    expect_equal("the code", failure.code.as_str(), ANSWER_TOO_LARGE.code)?;
    expect_equal(
        "the effects",
        context.effects_as_json(),
        vec![json!({"kind": "command_sent", "address": address, "status": 200})],
    )
}

/// Every answer with a status 300–399 is `redirect_not_followed`, on every host: a browser hides a
/// redirect behind `opaqueredirect` or shows one without `Location` as it is, Node and the system
/// client show it as it is. A read is not tried again, and a command reports `command_sent` with
/// the redirect's status where the platform shows it and `null` where it hides it.
pub async fn a_redirect_is_not_followed(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();

    for status in [300, 301, 302, 303, 307, 308, 399] {
        let address = under_test
            .endpoint(TestEndpoint::Answer {
                status,
                body: b"moved".to_vec(),
            })
            .await;

        let failure = match network.read(get(&address)).await {
            Ok(answer) => {
                return Err(Broken::new(format!(
                    "the redirect {status} was taken as the answer {}",
                    answer.status
                )));
            }
            Err(failure) => failure,
        };
        expect_equal(
            &format!("the code of the redirect {status}"),
            failure.code.as_str(),
            REDIRECT_NOT_FOLLOWED.code,
        )?;
        expect_equal(
            &format!("the calls the redirect {status} received"),
            under_test.received(&address).await.len(),
            1,
        )?;
    }

    let address = under_test
        .endpoint(TestEndpoint::Answer {
            status: 302,
            body: b"moved".to_vec(),
        })
        .await;
    let context = context();
    let failure = match network.command(&context, command_to(&address)).await {
        Ok(answer) => {
            return Err(Broken::new(format!(
                "a command's redirect was taken as the answer {}",
                answer.status
            )));
        }
        Err(failure) => failure,
    };
    expect_equal(
        "the command's code",
        failure.code.as_str(),
        REDIRECT_NOT_FOLLOWED.code,
    )?;
    let effects = context.effects_as_json();
    let shown = vec![json!({"kind": "command_sent", "address": address, "status": 302})];
    let hidden = vec![json!({"kind": "command_sent", "address": address, "status": null})];
    expect(
        effects == shown || effects == hidden,
        &format!(
            "the command reports command_sent with the redirect's status, or null where the \
             platform hides it as a browser does; seen {effects:?}"
        ),
    )
}

pub async fn a_silent_server_ends_with_request_timed_out(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test.endpoint(TestEndpoint::Silent).await;

    let failure = match network.read(get(&address)).await {
        Ok(answer) => {
            return Err(Broken::new(format!(
                "a silent server answered {}",
                answer.status
            )));
        }
        Err(failure) => failure,
    };

    expect_equal("the code", failure.code.as_str(), REQUEST_TIMED_OUT.code)?;
    expect_equal("the kind", failure.kind, ErrorKind::Unavailable)
}

pub async fn an_unreachable_server_ends_with_connection_failed(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let address = under_test.unreachable_address().await;

    let failure = match network.read(get(&address)).await {
        Ok(answer) => {
            return Err(Broken::new(format!(
                "nothing listens, and it answered {}",
                answer.status
            )));
        }
        Err(failure) => failure,
    };

    expect_equal("the code", failure.code.as_str(), CONNECTION_FAILED.code)?;
    expect(
        NETWORK_CODES
            .iter()
            .any(|code| code.code == failure.code && code.kind == failure.kind),
        "the failure is one of the port's listed codes",
    )
}

pub async fn a_pause_waits_its_duration(
    under_test: &mut dyn NetworkUnderTest,
) -> Result<(), Broken> {
    let network = under_test.network();
    let duration = Duration::from_millis(50);

    let before = under_test.monotonic();
    network.pause(duration).await;
    let after = under_test.monotonic();

    expect(
        after.saturating_sub(before) >= duration,
        "the pause waited at least its duration",
    )
}
