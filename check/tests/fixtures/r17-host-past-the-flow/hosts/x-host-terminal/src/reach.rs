//! A host that goes past the call flow.

use korea_core::neutral::query;
use x_core::{CallContext, CallContextOptions};

pub fn reach() {
    let context = CallContext::new(CallContextOptions { network: None });
    let _ = x_router_chain::routes::_query::show::handler;
    let _ = (context, query);
}
