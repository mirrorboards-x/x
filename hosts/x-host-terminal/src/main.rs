//! The program `x`: the terminal host. It catches Ctrl-C, starts the system's network and clock
//! and runs one command; the configuration and the data are read only by a command that needs
//! them (x-spec, "Terminal").

use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use x_core::Cancellation;
use x_host_terminal::networks::{configuration_directory, data_directory, known_networks};
use x_host_terminal::program::{Configuration, TerminalHost, run_program};
use x_host_terminal::show::ExitStatus;
use x_host_terminal::terminal::{Terminal, cancel_on_interrupt};
use x_ports::signer::Signer;
use x_ports_system::{SystemClock, SystemNetwork, SystemNetworkOptions};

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

    // Ctrl-C cancels the call from here on: every wait, a question to the person included,
    // ends with `cancelled`.
    let cancellation = Cancellation::new();
    if let Err(error) = cancel_on_interrupt(&runtime, cancellation.clone()) {
        terminal.tell(&format!("x: Ctrl-C cannot be caught: {error}\n"));
        return ExitStatus::Error.into();
    }

    let network = {
        let _inside = runtime.enter();
        match SystemNetwork::new(SystemNetworkOptions::default()) {
            Ok(network) => network,
            Err(failure) => {
                terminal.tell(&format!("x: the network port did not start: {failure}\n"));
                return ExitStatus::Error.into();
            }
        }
    };

    let host = TerminalHost {
        network: Rc::new(network),
        clock: Arc::new(SystemClock::new()),
        configure: Box::new(configuration),
    };

    let arguments = std::env::args_os().collect();
    let status = runtime.block_on(run_program(&host, arguments, &terminal, cancellation));

    status.into()
}

/// The networks of the built-in list and of `networks.toml`, and the signer on the data
/// directory.
fn configuration() -> Result<Configuration, String> {
    let networks = known_networks(configuration_directory().as_deref())?;
    let data_directory = data_directory().ok_or(
        "neither XDG_DATA_HOME nor HOME is set, so x has no place for its data".to_owned(),
    )?;
    let signer = signer_of(&data_directory, &networks);

    Ok(Configuration { networks, signer })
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
    Rc::new(x_ports::signer::NoSigner)
}
