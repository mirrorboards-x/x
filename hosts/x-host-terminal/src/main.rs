//! The program `x`: the terminal host. It starts the system's simple ports, mounts the routers,
//! builds the command line from their contracts and runs one command (x-spec, "Terminal").

use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use x_core::Cancellation;
use x_flow::CallFlow;
use x_host_terminal::networks::{configuration_directory, data_directory, known_networks};
use x_host_terminal::program::{TerminalHost, run_program};
use x_host_terminal::show::ExitStatus;
use x_host_terminal::terminal::Terminal;
use x_ports::port_set::SimplePorts;
use x_ports::signer::Signer;
use x_ports_system::{SystemClock, SystemNetwork, SystemNetworkOptions};
use x_router_account::XAccountRouter;
use x_router_chain::XChainRouter;
use x_router_identity::XIdentityRouter;
use x_router_key::XKeyRouter;
use x_router_service::XServiceRouter;

fn main() -> ExitCode {
    let terminal = Terminal::of_this_process();

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            terminal.tell(&format!("x: the runtime did not start: {error}\n"));
            return ExitStatus::Error.into();
        }
    };

    let networks = match known_networks(configuration_directory().as_deref()) {
        Ok(networks) => networks,
        Err(problem) => {
            terminal.tell(&format!("x: {problem}\n"));
            return ExitStatus::Error.into();
        }
    };

    let network = match SystemNetwork::new(SystemNetworkOptions::default()) {
        Ok(network) => network,
        Err(failure) => {
            terminal.tell(&format!("x: the network port did not start: {failure}\n"));
            return ExitStatus::Error.into();
        }
    };

    let Some(data_directory) = data_directory() else {
        terminal.tell("x: neither XDG_DATA_HOME nor HOME is set, so x has no place for its data\n");
        return ExitStatus::Error.into();
    };
    let signer = signer_of(&data_directory, &networks);

    // The routers of this program, one line each.
    let flow = CallFlow::new(
        SimplePorts {
            network: Rc::new(network),
            clock: Arc::new(SystemClock::new()),
            signer,
        },
        networks,
    )
    .mount::<XChainRouter>()
    .mount::<XKeyRouter>()
    .mount::<XAccountRouter>()
    .mount::<XIdentityRouter>()
    .mount::<XServiceRouter>();
    let host = TerminalHost { flow };

    // Ctrl-C cancels the call; every wait of a port ends with `cancelled`.
    let cancellation = Cancellation::new();
    let cancels = cancellation.clone();
    runtime.spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            cancels.cancel();
        }
    });

    let arguments = std::env::args_os().collect();
    let status = runtime.block_on(run_program(&host, arguments, &terminal, cancellation));

    status.into()
}

/// The localnet keys in `<data>/localnet-keys`, for the chains of the local networks (X-13).
#[cfg(feature = "localnet-keys")]
fn signer_of(data_directory: &std::path::Path, networks: &[x_core::Network]) -> Rc<dyn Signer> {
    let local_chain_ids = networks
        .iter()
        .filter(|network| network.kind == x_core::NetworkKind::Local)
        .map(|network| network.chain_id.clone())
        .collect();

    Rc::new(x_ports_localnet_keys::LocalnetKeys::new(
        data_directory.join("localnet-keys"),
        local_chain_ids,
    ))
}

/// Without the localnet keys this x holds no key.
#[cfg(not(feature = "localnet-keys"))]
fn signer_of(_data_directory: &std::path::Path, _networks: &[x_core::Network]) -> Rc<dyn Signer> {
    Rc::new(x_host_terminal::no_signer::NoSigner)
}
