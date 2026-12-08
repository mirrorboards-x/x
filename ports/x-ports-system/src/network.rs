//! The network port over reqwest with rustls. The host sets the time limits and the largest
//! answer here, in one place ([`SystemNetworkOptions`]). A reading call that failed before an
//! answer came is tried again, at most [`READ_ATTEMPTS`] times; a changing call is sent once,
//! unless the call was cancelled before it left.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Client, Method, Response, redirect};
use x_core::{CallContext, Failure};
use x_ports::network::effects::report_command_sent;
use x_ports::network::failures::{
    ADDRESS_INVALID, ANSWER_TOO_LARGE, CONNECTION_FAILED, HTTP_CLIENT_UNAVAILABLE,
    REDIRECT_NOT_FOLLOWED, REQUEST_FAILED, REQUEST_TIMED_OUT,
};
use x_ports::network::{HttpAnswer, HttpCommand, HttpMethod, HttpRead, Network, NetworkRead};

/// How many times a reading call is tried before its failure is given back.
pub const READ_ATTEMPTS: usize = 3;

/// The pause before a reading call is tried again.
const RETRY_PAUSE: Duration = Duration::from_millis(200);

/// The limits of the network port, set by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemNetworkOptions {
    /// How long a connection may take to open.
    pub connect_timeout: Duration,
    /// How long a whole call may take.
    pub request_timeout: Duration,
    /// The largest answer taken, in bytes.
    pub answer_limit_bytes: usize,
}

impl Default for SystemNetworkOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            answer_limit_bytes: 16 * 1024 * 1024,
        }
    }
}

/// The network port of the operating system.
pub struct SystemNetwork {
    client: Client,
    answer_limit_bytes: usize,
}

/// One call, read or command, as the client sends it.
struct Call<'a> {
    method: Method,
    address: &'a str,
    content_type: &'a str,
    headers: &'a [(String, String)],
    body: &'a [u8],
}

impl SystemNetwork {
    pub fn new(options: SystemNetworkOptions) -> Result<Self, Failure> {
        let client = Client::builder()
            .connect_timeout(options.connect_timeout)
            .timeout(options.request_timeout)
            .redirect(redirect::Policy::none())
            .build()
            .map_err(|error| HTTP_CLIENT_UNAVAILABLE.failure(error.to_string()))?;

        Ok(Self {
            client,
            answer_limit_bytes: options.answer_limit_bytes,
        })
    }

    /// One attempt of `call`: the answer's status once it arrived, and the whole answer or the
    /// failure. A failure after the status (a body that broke off or is too large) still gives
    /// the status, so a command reports it.
    async fn send(&self, call: &Call<'_>) -> (Option<u16>, Result<HttpAnswer, Failure>) {
        let is_http = call.address.starts_with("http://") || call.address.starts_with("https://");
        if !is_http {
            let invalid = ADDRESS_INVALID.failure(format!(
                "{:?} is no http:// or https:// address",
                call.address
            ));

            return (None, Err(invalid));
        }

        let mut request = self.client.request(call.method.clone(), call.address);
        for (name, value) in call.headers {
            request = request.header(name, value);
        }
        if !call.body.is_empty() {
            request = request
                .header("content-type", call.content_type)
                .body(call.body.to_vec());
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => return (None, Err(failure_of(call.address, &error))),
        };
        let status = response.status().as_u16();
        if response.status().is_redirection() {
            let redirect = REDIRECT_NOT_FOLLOWED.failure(format!(
                "{} answered with the redirect {status}, which x does not follow",
                call.address
            ));

            return (Some(status), Err(redirect));
        }

        (Some(status), self.answer_of(call.address, response).await)
    }

    async fn answer_of(
        &self,
        address: &str,
        mut response: Response,
    ) -> Result<HttpAnswer, Failure> {
        let status = response.status().as_u16();
        let mut body = Vec::new();

        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| failure_of(address, &error))?
        {
            if body.len() + chunk.len() > self.answer_limit_bytes {
                return Err(ANSWER_TOO_LARGE.failure(format!(
                    "the answer of {address} is larger than {} bytes",
                    self.answer_limit_bytes
                )));
            }
            body.extend_from_slice(&chunk);
        }

        Ok(HttpAnswer { status, body })
    }
}

/// The port's failure for an error of the client.
fn failure_of(address: &str, error: &reqwest::Error) -> Failure {
    if error.is_timeout() {
        return REQUEST_TIMED_OUT.failure(format!("{address} did not answer in time"));
    }
    if error.is_connect() {
        return CONNECTION_FAILED.failure(format!("{address} cannot be reached: {error}"));
    }

    REQUEST_FAILED.failure(format!("the call to {address} failed: {error}"))
}

/// A failure after which a reading call is tried again.
fn is_transient(failure: &Failure) -> bool {
    failure.code == CONNECTION_FAILED.code || failure.code == REQUEST_FAILED.code
}

#[async_trait(?Send)]
impl NetworkRead for SystemNetwork {
    async fn read(&self, request: HttpRead) -> Result<HttpAnswer, Failure> {
        let method = match request.method {
            HttpMethod::Get => Method::GET,
            HttpMethod::Post => Method::POST,
        };
        let call = Call {
            method,
            address: &request.address,
            content_type: &request.content_type,
            headers: &request.headers,
            body: &request.body,
        };

        let mut attempt = 1;
        loop {
            let (_status, outcome) = self.send(&call).await;
            match outcome {
                Err(failure) if is_transient(&failure) && attempt < READ_ATTEMPTS => {
                    attempt += 1;
                    tokio::time::sleep(RETRY_PAUSE).await;
                }
                outcome => return outcome,
            }
        }
    }

    async fn pause(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

#[async_trait(?Send)]
impl Network for SystemNetwork {
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, Failure> {
        // Ctrl-C up to here sends nothing: the call's cancellation is checked right before the
        // connection is made and the request leaves, with no wait between.
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        let call = Call {
            method: Method::POST,
            address: &request.address,
            content_type: &request.content_type,
            headers: &request.headers,
            body: &request.body,
        };

        let (status, outcome) = self.send(&call).await;

        // A call that failed before it left (no connection, no http address) reached nothing;
        // any other may have reached the server, with the status when it arrived.
        let never_left = outcome.as_ref().is_err_and(|failure| {
            failure.code == CONNECTION_FAILED.code || failure.code == ADDRESS_INVALID.code
        });
        if !never_left {
            report_command_sent(context, &request.address, status);
        }

        outcome
    }
}
