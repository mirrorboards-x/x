//! The effect of the connection port's changing connection, the same on every host.

use serde::Serialize;
use x_core::{CallContext, EffectKind, PortName};

pub const CONNECTION_OPENED: EffectKind = EffectKind {
    port: PortName::Connection,
    kind: "connection_opened",
    description: "A changing connection was opened, or may have been: requests through it may \
                  change what the server holds.",
};

/// Every kind above.
pub const ALL: &[EffectKind] = &[CONNECTION_OPENED];

/// The facts of [`CONNECTION_OPENED`]: where the connection went. The headers and the pinned
/// certificate are not facts: the opening's headers carry a signed request.
#[derive(Debug, Serialize)]
pub struct ConnectionOpened<'a> {
    pub address: &'a str,
}

/// Reports [`CONNECTION_OPENED`] to `context`. Every implementation of
/// [`crate::connection::Connection`] calls it once per changing connection, as soon as the
/// connection may be open: never for a reading connection and never for one that failed before
/// the server could take it.
pub fn report_connection_opened(context: &CallContext, address: &str) {
    context.report_effect(CONNECTION_OPENED.effect(&ConnectionOpened { address }));
}
