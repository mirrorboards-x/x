//! The terminal installs the key check of the s3 router in its port set (decisions X-5 and X-6),
//! so that the opening of a bucket's keys is not `port_unavailable` on it: `fixture open`, the
//! test router's opening through the call's own ports, opens the keys of `vault.acme` of the
//! world of the examples, which the substitute signer holds and whose records the key check of
//! the format confirms. A host that mounts nothing of the terminal's routers has no key check,
//! and the same opening is refused before anything is read.

mod common;

use serde_json::{Value, json};
use x_core::Cancellation;
use x_fixture_router::XFixtureRouter;
use x_flow::CallFlow;
use x_host_terminal::program::TerminalHost;
use x_host_terminal::show::ExitStatus;
use x_ports_substitute::ExampleWorld;

use common::{host_on, host_with_streams, run_host};

const OPEN_THE_VAULT: [&str; 6] = ["fixture", "open", "2", "--network", "localnet", "-o"];

fn open_the_vault(host: &TerminalHost) -> common::Run {
    let mut arguments = OPEN_THE_VAULT.to_vec();
    arguments.push("json");

    run_host(host, &arguments, None, Cancellation::new())
}

fn only_the_test_router(flow: CallFlow) -> CallFlow {
    flow.mount::<XFixtureRouter>()
}

#[test]
fn the_terminals_routers_install_the_key_check_and_the_opening_works() {
    let printed = open_the_vault(&host_with_streams(&ExampleWorld::new()));

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    let response: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(response, json!({"epochs": [2, 1]}));
}

#[test]
fn a_host_without_the_terminals_routers_has_no_key_check_and_the_opening_is_port_unavailable() {
    let world = ExampleWorld::new();
    let host = TerminalHost {
        routers: only_the_test_router,
        ..host_on(&world)
    };

    let printed = open_the_vault(&host);

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert!(
        printed.standard_error.contains("port_unavailable")
            || printed.standard_output.contains("port_unavailable"),
        "{printed:?}"
    );
}
