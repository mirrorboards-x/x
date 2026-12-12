//! The terminal host.

pub mod command_line;

pub fn with_the_test_router(flow: x_flow::CallFlow) -> x_flow::CallFlow {
    flow.mount::<XFixtureRouter>()
}
