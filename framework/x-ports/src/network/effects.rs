//! The effect of the network port's changing call, the same on every host.

use serde::Serialize;
use x_core::{CallContext, EffectKind, PortName};

pub const COMMAND_SENT: EffectKind = EffectKind {
    port: PortName::Network,
    kind: "command_sent",
    description: "A changing call reached a server, or may have: its status says whether it answered.",
};

/// Every kind above.
pub const ALL: &[EffectKind] = &[COMMAND_SENT];

/// The facts of [`COMMAND_SENT`]: where the call went and the status it got, `null` when the
/// answer never came.
#[derive(Debug, Serialize)]
pub struct CommandSent<'a> {
    pub address: &'a str,
    pub status: Option<u16>,
}

/// Reports [`COMMAND_SENT`] to `context`. Every implementation of [`crate::network::Network`]
/// calls it once per command that may have reached the server.
pub fn report_command_sent(context: &CallContext, address: &str, status: Option<u16>) {
    context.report_effect(COMMAND_SENT.effect(&CommandSent { address, status }));
}
