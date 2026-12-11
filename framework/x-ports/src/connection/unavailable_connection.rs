//! The connection port of a host that has none (decision X-6): every call ends with
//! `port_unavailable`, naming the port and the host, before an address is looked at or a byte is
//! sent.

use async_trait::async_trait;
use x_core::{CallContext, Cancellation, Failure};

use super::{Connection, ConnectionRead, ConnectionRequest, OpeningAnswer};
use crate::port_set::failures::port_unavailable;

/// The name of the port in the refusal.
const PORT: &str = "connection";

/// The refusal in the place of the connection port, e.g. the browser's until XS3 1b gives it
/// the WebSocket entry of the gateway (decision X-36, MS-76).
pub struct UnavailableConnection {
    host: &'static str,
}

impl UnavailableConnection {
    /// The refusal of the host `host`, as the person knows it: `browser`.
    pub fn new(host: &'static str) -> Self {
        Self { host }
    }

    fn refusal(&self) -> Failure {
        port_unavailable(PORT, self.host)
    }
}

#[async_trait(?Send)]
impl ConnectionRead for UnavailableConnection {
    async fn open_reading(
        &self,
        _cancellation: &Cancellation,
        _request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        Err(self.refusal())
    }
}

#[async_trait(?Send)]
impl Connection for UnavailableConnection {
    async fn open_changing(
        &self,
        _context: &CallContext,
        _request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        Err(self.refusal())
    }
}
