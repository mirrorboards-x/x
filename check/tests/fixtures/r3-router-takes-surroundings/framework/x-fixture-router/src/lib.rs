//! The call flow, the one place that builds a call context.

use x_core::{CallContext, CallContextOptions};

pub fn call(network: Option<String>) -> CallContext {
    CallContext::new(CallContextOptions { network })
}
