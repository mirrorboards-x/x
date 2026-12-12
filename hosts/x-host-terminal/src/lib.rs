//! The terminal host of `x` (x-spec, chapter "Hosty"): everything the program does between the
//! words a person types and the operation it calls, and between the result and the text it
//! prints. Everything it knows about an operation comes from the routers' contracts; it has no
//! code for any router (decision X-17).
//!
//! 1. [`program::command_line_of`] reads the contracts the flow reports ([`contract`]) and
//!    builds the command line ([`command_line`]).
//! 2. [`program::run_program`] parses the arguments, asks for a missing field or refuses the
//!    call, and hands the call to the flow with the person's consent.
//! 3. [`show`] writes the response or the error in the chosen format.

#![forbid(unsafe_code)]

pub mod command_line;
pub mod contract;
pub mod failures;
pub mod networks;
pub mod program;
pub mod program_commands;
pub mod show;
pub mod terminal;

use std::rc::Rc;

use x_flow::CallFlow;
use x_router_account::XAccountRouter;
use x_router_chain::XChainRouter;
use x_router_grant::XGrantRouter;
use x_router_identity::XIdentityRouter;
use x_router_key::XKeyRouter;
use x_router_s3::XS3Router;
use x_router_s3::key_check::S3KeyCheck;
use x_router_service::XServiceRouter;

/// `flow` with the routers of the terminal, one line each.
pub fn with_the_terminals_routers(flow: CallFlow) -> CallFlow {
    flow.with_key_check(Rc::new(S3KeyCheck))
        .mount::<XChainRouter>()
        .mount::<XKeyRouter>()
        .mount::<XAccountRouter>()
        .mount::<XIdentityRouter>()
        .mount::<XServiceRouter>()
        .mount::<XGrantRouter>()
        .mount::<XS3Router>()
}
