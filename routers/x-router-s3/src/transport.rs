//! The transport of `xs3-client` over the channel the router gets from its call (decision X-48).
//!
//! [`CallTransport`] is the [`HttpTransport`] that `HttpApi` calls. It sends nothing itself: it
//! hands each request to the call's channel, which is another [`HttpTransport`], and adds the two
//! rules the router keeps, whatever the channel is:
//!
//! - the method decides read or change (X-7): a query's transport sends GET and HEAD and refuses
//!   any other method before anything is sent, with [`CHANNEL_NOT_READ`], which is a defect of x
//!   and never a failure of the wire;
//! - `x` may send a GET or a HEAD again (X-8, the agreement with xs3 of 2026-12-15): when the
//!   channel could not be made or closed before an answer, a read is tried again, up to
//!   [`READ_ATTEMPTS`] times in all. A PUT, a POST or a DELETE is sent once. Any other failure ends
//!   the call, and so does dropping the future (the call's cancellation).
//!
//! The channel is one trait, and a binary has exactly one implementation of it in its release: the
//! mesh tunnel of a later step. Until then [`NoTunnel`], the one channel of the shipped binary,
//! answers every request with `tunnel_not_available` and falls back to nothing. A test gives the
//! router another channel, the transport over an XS3 server inside the process, through
//! [`crate::ports::S3PortsRead::channel`]; the crates of that server are development
//! dependencies, which R-14 sees to.

use std::rc::Rc;

use async_trait::async_trait;
use x_core::Failure;
use xs3_client::TransportFailure;
use xs3_client::TransportKind;
use xs3_client::http::{HttpRequest, HttpResponse, HttpTransport, Method};

use crate::failures::{CHANNEL_NOT_READ, TUNNEL_NOT_AVAILABLE};

/// How many times in all a read is sent when the channel closes before an answer.
pub const READ_ATTEMPTS: u32 = 3;

/// What the call may send through its channel (X-7): the queries read, and the commands change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// GET and HEAD.
    Read,
    /// Every method.
    Change,
}

/// The transport the client gets: the call's channel with the rules of [`Access`] and of the retry.
pub struct CallTransport {
    channel: Rc<dyn HttpTransport>,
    access: Access,
}

impl CallTransport {
    pub fn new(channel: Rc<dyn HttpTransport>, access: Access) -> Self {
        Self { channel, access }
    }
}

/// Whether `method` only reads: GET and HEAD.
fn reads(method: &Method) -> bool {
    *method == Method::GET || *method == Method::HEAD
}

/// Whether a failure of the channel may be tried again: a channel that could not be made or was
/// closed before an answer. A refusal of the host, a malformed answer and a cancel are not.
fn may_be_tried_again(failure: &TransportFailure) -> bool {
    match failure.kind {
        TransportKind::Closed => true,
        TransportKind::Cut
        | TransportKind::Cancelled
        | TransportKind::Malformed
        | TransportKind::Host => false,
    }
}

#[async_trait(?Send)]
impl HttpTransport for CallTransport {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportFailure> {
        let is_read = reads(&request.method);
        if self.access == Access::Read && !is_read {
            let failure = CHANNEL_NOT_READ.failure(format!(
                "a query asked its channel to send {} {}",
                request.method, request.uri
            ));
            return Err(TransportFailure::host(failure.message.clone(), failure));
        }

        // A change is sent once, and its request is moved: only a read, which may be sent again,
        // is copied.
        if !is_read {
            return self.channel.send(request).await;
        }
        let mut attempt = 1;
        loop {
            match self.channel.send(request.clone()).await {
                Err(failure) if attempt < READ_ATTEMPTS && may_be_tried_again(&failure) => {
                    attempt += 1;
                }
                answer => return answer,
            }
        }
    }
}

/// The one channel of the shipped binary until the mesh tunnel exists: every request is answered
/// with `tunnel_not_available`, which the call ends with; nothing is sent and nothing replaces it.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTunnel;

#[async_trait(?Send)]
impl HttpTransport for NoTunnel {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportFailure> {
        let failure: Failure = TUNNEL_NOT_AVAILABLE.failure(format!(
            "{} {} needs the mesh tunnel to the bucket, which a later step (x-mesh, plan step 18) \
             brings; this build has no channel to a bucket yet and tries no other",
            request.method, request.uri
        ));

        Err(TransportFailure::host(failure.message.clone(), failure))
    }
}
