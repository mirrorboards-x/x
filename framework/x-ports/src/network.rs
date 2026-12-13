//! The network port: HTTP calls to a chain node and later to services (decision X-9).
//!
//! It comes in two interfaces (decision X-7). [`NetworkRead`] reads and pauses; queries get it.
//! [`Network`] extends it with a changing call, which only a command gets.
//!
//! The port knows no addresses and does not understand the content. A call carries the extra TLS
//! roots of its network (`tls_roots`, decision X-10), which the host's port trusts for that call
//! besides its own roots.
//!
//! The host sets its time limits and the largest answer in one place; the port itself retries a
//! reading call that failed transiently, so a router writes no retry loop. A changing call is sent
//! once and never repeated, and it reports its effect ([`effects`]). The port's failures are in
//! [`failures`].
//!
//! A router never gets the host's port. It gets the network port of its call, [`CallNetworkRead`]
//! and [`CallNetwork`], which the port set builds for the call
//! ([`PortSet::for_call`](crate::port_set::PortSet::for_call)): a call to it takes no context and
//! goes to the host's port with the call's own, so it reacts to the call's cancellation and
//! reports its effect to the call. It cannot pause: only the chain port waits for time. Once the
//! call has ended, it is `call_ended` before anything is sent.

pub mod effects;
pub mod failures;

use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use x_core::{CallContext, Failure};

use crate::port_set::BoundCall;

/// The HTTP method of a reading call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    /// A body that reads, e.g. a JSON-RPC query of a node.
    Post,
}

impl HttpMethod {
    pub fn name(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

/// One HTTP call that reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRead {
    pub method: HttpMethod,
    /// The whole address, e.g. `http://localhost:26657`.
    pub address: String,
    /// The body's media type, e.g. `application/json`; ignored without a body.
    pub content_type: String,
    /// Headers beside the body; usually none.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The extra TLS trust roots of the call's network (`Network::tls_roots`, decision X-10): PEM
    /// text the port trusts for this call besides the webpki roots, never instead of them. A
    /// call of a network without the field has none.
    pub tls_roots: Option<String>,
}

/// One HTTP call that changes: a body sent by POST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpCommand {
    pub address: String,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// The extra TLS trust roots of the call's network (`Network::tls_roots`, decision X-10): PEM
    /// text the port trusts for this call besides the webpki roots, never instead of them. A
    /// call of a network without the field has none.
    pub tls_roots: Option<String>,
}

/// The server's answer. A refusal is an answer with its status, not a failure; a failure means
/// that no answer came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpAnswer {
    pub status: u16,
    pub body: Vec<u8>,
}

#[async_trait(?Send)]
pub trait NetworkRead {
    /// One reading HTTP call (GET, or POST that reads); retried by the port when it failed
    /// transiently before an answer came.
    async fn read(&self, request: HttpRead) -> Result<HttpAnswer, Failure>;

    /// Waits `duration`: the only way the framework waits for time (the chain port uses it).
    async fn pause(&self, duration: Duration);
}

#[async_trait(?Send)]
pub trait Network: NetworkRead {
    /// One changing HTTP call; sent once, never retried. Checks the cancellation of `context`
    /// right before the request leaves, with no wait between: a call cancelled by then sends
    /// nothing, reports nothing and ends with `cancelled`; once the request left, it is not
    /// aborted. Reports [`effects::COMMAND_SENT`] to `context` once the call may have reached
    /// the server: with its status when an answer came, without one when the answer never came.
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, Failure>;
}

/// The network port of a call, reading: the host's port with the call's context.
pub struct CallNetworkRead {
    network: Rc<dyn NetworkRead>,
    call: Rc<BoundCall>,
}

impl CallNetworkRead {
    /// The port of the call `call`; only the port set builds one.
    pub(crate) fn bound(network: Rc<dyn NetworkRead>, call: Rc<BoundCall>) -> Self {
        Self { network, call }
    }

    /// One reading HTTP call ([`NetworkRead::read`]): `call_ended` once the call ended, and
    /// `cancelled` as soon as the call is cancelled.
    pub async fn read(&self, request: HttpRead) -> Result<HttpAnswer, Failure> {
        self.call.refuse_an_ended_call()?;

        self.call
            .context()
            .until_cancelled(self.network.read(request))
            .await
    }
}

/// The network port of a call, full: the reading port and the host's changing call, with the
/// call's context.
pub struct CallNetwork {
    read: Rc<CallNetworkRead>,
    network: Rc<dyn Network>,
}

impl CallNetwork {
    /// The port on the reading port `read`, whose call it shares; only the port set builds one.
    pub(crate) fn bound(read: Rc<CallNetworkRead>, network: Rc<dyn Network>) -> Self {
        Self { read, network }
    }

    /// The reading port this one is built on.
    pub fn reading(&self) -> Rc<CallNetworkRead> {
        self.read.clone()
    }

    /// One changing HTTP call ([`Network::command`]) with the call's context, which gets its
    /// effect and whose cancellation the host's port checks before the call leaves:
    /// `call_ended` once the call ended, before anything is sent.
    pub async fn command(&self, request: HttpCommand) -> Result<HttpAnswer, Failure> {
        let call = &self.read.call;
        call.refuse_an_ended_call()?;

        self.network.command(call.context(), request).await
    }
}
