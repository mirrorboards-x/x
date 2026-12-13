//! The network port over the browser's `fetch`. The host sets the time limit and the largest
//! answer here, in one place ([`BrowserNetworkOptions`]); a call that runs past the limit, or
//! whose future is dropped (a cancelled call), is aborted through its `AbortController`.
//!
//! A reading call that failed before an answer came is tried again, at most [`READ_ATTEMPTS`]
//! times, as the system's port does; a changing call is sent once, unless the call was cancelled
//! before `fetch`. A browser reports every
//! failed `fetch` as the same `TypeError`, so it cannot tell a server that was never reached
//! from a connection that broke after the call went out: such a failure is `connection_failed`,
//! and a command that ends with it reports its effect without a status, because it may have
//! reached the server. A command whose answer's status arrived reports that status, also when
//! its body then broke off, passed the limit or the time limit.
//!
//! The browser decides more than a native client: a server answers a page only if it allows
//! the page's origin (CORS; the chain node's RPC allows every origin), a call carries no cookie
//! of the page, nothing is cached, and a redirect is not followed: any answer with a status
//! 300–399, and a browser's `opaqueredirect`, is `redirect_not_followed`, never tried again. A browser hides a redirect's
//! status behind `opaqueredirect`; Node's `fetch` shows it as it is.

use std::cell::Cell;
use std::future::Future;
use std::pin::pin;
use std::time::Duration;

use async_trait::async_trait;
use futures::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, Headers, ReadableStreamDefaultReader, Request, RequestCache,
    RequestCredentials, RequestInit, RequestRedirect, Response, ResponseType,
};
use x_core::{CallContext, Failure};
use x_ports::network::effects::report_command_sent;
use x_ports::network::failures::{
    ADDRESS_INVALID, ANSWER_TOO_LARGE, CONNECTION_FAILED, HTTP_CLIENT_UNAVAILABLE,
    REDIRECT_NOT_FOLLOWED, REQUEST_FAILED, REQUEST_TIMED_OUT, TLS_ROOTS_UNSUPPORTED,
};
use x_ports::network::{HttpAnswer, HttpCommand, HttpMethod, HttpRead, Network, NetworkRead};

use crate::clock::performance_now_milliseconds;

#[wasm_bindgen]
extern "C" {
    /// The global `fetch` of the window, the worker or Node this code runs in.
    #[wasm_bindgen(js_name = fetch)]
    fn fetch_with_request(request: &Request) -> js_sys::Promise;
}

/// How many times a reading call is tried before its failure is given back.
pub const READ_ATTEMPTS: usize = 3;

/// The pause before a reading call is tried again.
const RETRY_PAUSE: Duration = Duration::from_millis(200);

/// The limits of the network port, set by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserNetworkOptions {
    /// How long a whole call may take, its answer read to the end.
    pub request_timeout: Duration,
    /// The largest answer taken, in bytes.
    pub answer_limit_bytes: usize,
}

impl Default for BrowserNetworkOptions {
    /// The limits of the system's port.
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(30),
            answer_limit_bytes: 16 * 1024 * 1024,
        }
    }
}

/// The network port of a browser.
pub struct BrowserNetwork {
    options: BrowserNetworkOptions,
}

/// One call, read or command, as `fetch` sends it.
struct Call<'a> {
    method: &'static str,
    address: &'a str,
    content_type: &'a str,
    headers: &'a [(String, String)],
    body: &'a [u8],
}

impl BrowserNetwork {
    pub fn new(options: BrowserNetworkOptions) -> Self {
        Self { options }
    }

    /// One attempt of `call`, within the host's time limit: the answer's status once it arrived,
    /// and the whole answer or the failure.
    async fn send(&self, call: &Call<'_>) -> (Option<u16>, Result<HttpAnswer, Failure>) {
        let status = Cell::new(None);
        let outcome = self.attempt(call, &status).await;

        (status.get(), outcome)
    }

    async fn attempt(
        &self,
        call: &Call<'_>,
        arrived_status: &Cell<Option<u16>>,
    ) -> Result<HttpAnswer, Failure> {
        let is_http = call.address.starts_with("http://") || call.address.starts_with("https://");
        if !is_http {
            return Err(ADDRESS_INVALID.failure(format!(
                "{:?} is no http:// or https:// address",
                call.address
            )));
        }

        let abort = AbortOnDrop(AbortController::new().map_err(|error| {
            HTTP_CLIENT_UNAVAILABLE.failure(format!("no AbortController: {}", text_of(&error)))
        })?);
        let request = request_of(call, &abort.0)?;

        within(
            self.options.request_timeout,
            call.address,
            self.answer_of(call.address, request, abort, arrived_status),
        )
        .await
    }

    /// The answer to `request`, its body read to the end. Dropping the future aborts the call.
    async fn answer_of(
        &self,
        address: &str,
        request: Request,
        abort: AbortOnDrop,
        arrived_status: &Cell<Option<u16>>,
    ) -> Result<HttpAnswer, Failure> {
        let response: Response = JsFuture::from(fetch_with_request(&request))
            .await
            .map_err(|error| {
                CONNECTION_FAILED.failure(format!(
                    "{address} cannot be reached, or the connection broke before its answer: {}",
                    text_of(&error)
                ))
            })?
            .unchecked_into();

        let status = response.status();
        // A browser gives an opaque redirect the status 0: no status arrived for x.
        if status != 0 {
            arrived_status.set(Some(status));
        }
        if response.type_() == ResponseType::Opaqueredirect || is_a_redirect(status) {
            return Err(REDIRECT_NOT_FOLLOWED.failure(format!(
                "{address} answered with a redirect, which x does not follow"
            )));
        }

        let body = self.body_of(address, &response).await?;
        drop(abort);

        Ok(HttpAnswer { status, body })
    }

    /// The answer's body, read piece by piece and refused as soon as it passes the limit.
    async fn body_of(&self, address: &str, response: &Response) -> Result<Vec<u8>, Failure> {
        let Some(stream) = response.body() else {
            return Ok(Vec::new());
        };
        let reader: ReadableStreamDefaultReader = stream.get_reader().unchecked_into();
        let broke = |error: JsValue| {
            REQUEST_FAILED.failure(format!(
                "the answer of {address} broke off: {}",
                text_of(&error)
            ))
        };

        let mut body = Vec::new();
        loop {
            let piece = JsFuture::from(reader.read()).await.map_err(broke)?;

            let is_done = js_sys::Reflect::get(&piece, &JsValue::from_str("done"))
                .map_err(broke)?
                .is_truthy();
            if is_done {
                return Ok(body);
            }

            let bytes: js_sys::Uint8Array =
                js_sys::Reflect::get(&piece, &JsValue::from_str("value"))
                    .map_err(broke)?
                    .unchecked_into();
            if body.len() + bytes.length() as usize > self.options.answer_limit_bytes {
                return Err(ANSWER_TOO_LARGE.failure(format!(
                    "the answer of {address} is larger than {} bytes",
                    self.options.answer_limit_bytes
                )));
            }
            body.extend_from_slice(&bytes.to_vec());
        }
    }
}

/// The `Request` of `call`: no cookie of the page, nothing cached, no redirect followed, and
/// aborted by `abort`.
fn request_of(call: &Call<'_>, abort: &AbortController) -> Result<Request, Failure> {
    let refused = |error: JsValue| {
        ADDRESS_INVALID.failure(format!(
            "the browser refuses the call to {}: {}",
            call.address,
            text_of(&error)
        ))
    };

    let headers = Headers::new().map_err(refused)?;
    for (name, value) in call.headers {
        headers.set(name, value).map_err(refused)?;
    }

    let init = RequestInit::new();
    init.set_method(call.method);
    init.set_redirect(RequestRedirect::Manual);
    init.set_credentials(RequestCredentials::Omit);
    init.set_cache(RequestCache::NoStore);
    init.set_signal(Some(&abort.signal()));
    if !call.body.is_empty() {
        headers
            .set("content-type", call.content_type)
            .map_err(refused)?;
        init.set_body(&js_sys::Uint8Array::from(call.body));
    }
    init.set_headers(&headers);

    Request::new_with_str_and_init(call.address, &init).map_err(refused)
}

/// Waits for `answering` until `limit`; then drops it, which aborts its call.
async fn within(
    limit: Duration,
    address: &str,
    answering: impl Future<Output = Result<HttpAnswer, Failure>>,
) -> Result<HttpAnswer, Failure> {
    let answering = pin!(answering);
    let deadline = TimeoutFuture::new(milliseconds(limit));

    match select(answering, deadline).await {
        Either::Left((answer, _deadline)) => answer,
        Either::Right(((), _answering)) => {
            Err(REQUEST_TIMED_OUT.failure(format!("{address} did not answer in time")))
        }
    }
}

/// An `AbortController` that aborts its call when dropped before the answer was read whole: at
/// the time limit, or when the caller cancelled and the call's future went away.
struct AbortOnDrop(AbortController);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        // Aborting a call whose answer was read changes nothing.
        self.0.abort();
    }
}

/// A status of the redirects, 300–399.
fn is_a_redirect(status: u16) -> bool {
    (300..400).contains(&status)
}

/// The browser owns TLS and takes no extra roots (decision X-10): a call that carries `tls_roots`
/// is refused before anything is sent, never sent with the roots dropped.
fn refuse_tls_roots(tls_roots: Option<&str>, address: &str) -> Result<(), Failure> {
    match tls_roots {
        None => Ok(()),
        Some(_) => Err(TLS_ROOTS_UNSUPPORTED.failure(format!(
            "the call to {address} carries tls_roots, and the browser owns TLS"
        ))),
    }
}

/// A failure after which a reading call is tried again.
fn is_transient(failure: &Failure) -> bool {
    failure.code == CONNECTION_FAILED.code || failure.code == REQUEST_FAILED.code
}

fn milliseconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

/// What the browser said of a failure: an error's message, or the value as text.
fn text_of(error: &JsValue) -> String {
    error
        .dyn_ref::<js_sys::Error>()
        .map(|error| String::from(error.message()))
        .or_else(|| error.as_string())
        .unwrap_or_else(|| format!("{error:?}"))
}

#[async_trait(?Send)]
impl NetworkRead for BrowserNetwork {
    async fn read(&self, request: HttpRead) -> Result<HttpAnswer, Failure> {
        refuse_tls_roots(request.tls_roots.as_deref(), &request.address)?;
        let call = Call {
            method: request.method.name(),
            address: &request.address,
            content_type: &request.content_type,
            headers: &request.headers,
            body: &request.body,
        };

        let mut attempt = 1;
        loop {
            match self.send(&call).await.1 {
                Err(failure) if is_transient(&failure) && attempt < READ_ATTEMPTS => {
                    attempt += 1;
                    self.pause(RETRY_PAUSE).await;
                }
                outcome => return outcome,
            }
        }
    }

    /// Waits at least `duration` of the monotonic clock: Node's `setTimeout` may fire up to a
    /// millisecond early, so the pause waits again for what is left.
    async fn pause(&self, duration: Duration) {
        let start = performance_now_milliseconds();
        let wanted = duration.as_secs_f64() * 1_000.0;

        loop {
            let left = wanted - (performance_now_milliseconds() - start);
            if left <= 0.0 {
                return;
            }
            TimeoutFuture::new(left.ceil() as u32).await;
        }
    }
}

#[async_trait(?Send)]
impl Network for BrowserNetwork {
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, Failure> {
        refuse_tls_roots(request.tls_roots.as_deref(), &request.address)?;
        // Ctrl-C up to here sends nothing: the call's cancellation is checked right before
        // `fetch` is called, with no wait between.
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        let call = Call {
            method: HttpMethod::Post.name(),
            address: &request.address,
            content_type: &request.content_type,
            headers: &request.headers,
            body: &request.body,
        };

        let (status, outcome) = self.send(&call).await;

        // Every failure but one before `fetch` was called may come after the call reached the
        // server, with the status when it arrived.
        let never_left = outcome.as_ref().is_err_and(|failure| {
            failure.code == ADDRESS_INVALID.code || failure.code == HTTP_CLIENT_UNAVAILABLE.code
        });
        if !never_left {
            report_command_sent(context, &request.address, status);
        }

        outcome
    }
}
