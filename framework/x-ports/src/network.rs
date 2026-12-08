//! The network port: HTTP calls to a chain node and later to services (decision X-9).
//!
//! It comes in two interfaces (decision X-7). [`NetworkRead`] reads and pauses; queries get it.
//! [`Network`] extends it with a changing call, which only a command gets.
//!
//! The port knows no addresses and does not understand the content. The host sets its time
//! limits and the largest answer in one place; the port itself retries a reading call that
//! failed transiently, so a router writes no retry loop. A changing call is sent once and never
//! repeated, and it reports its effect ([`effects`]). The port's failures are in [`failures`].

pub mod effects;
pub mod failures;

use std::time::Duration;

use async_trait::async_trait;
use x_core::{CallContext, Failure};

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
}

/// One HTTP call that changes: a body sent by POST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpCommand {
    pub address: String,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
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
    /// One changing HTTP call; sent once, never retried. Reports [`effects::COMMAND_SENT`] to
    /// `context` once the call may have reached the server: with its status when an answer
    /// came, without one when the answer never came.
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, Failure>;
}
