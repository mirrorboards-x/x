//! A host that goes past the call flow.

use korea_core::neutral::query;

pub fn reach() {
    let _ = x_router_chain::routes::_query::show::handler;
    let _ = query;
}

/// The same inside macro calls.
pub fn reach_through_macros() {
    assert!(korea_core::neutral::command().is_ok());
}
