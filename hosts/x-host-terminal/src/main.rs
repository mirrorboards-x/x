//! The program `x`: the terminal host. It catches Ctrl-C, starts the system's network, clock, files
//! and randomness and runs one command; the configuration and the data are read only by a command
//! that needs them (x-spec, "Terminal").

use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use x_core::Cancellation;
use x_host_terminal::networks::{configuration_directory, data_directory, known_networks};
use x_host_terminal::program::{Configuration, TerminalHost, run_program};
use x_host_terminal::show::ExitStatus;
use x_host_terminal::terminal::{Terminal, cancel_on_interrupt};
use x_ports::signer::Signer;
use x_ports_delegated_key::DelegatedKeyFileSigner;
use x_ports_system::{
    SystemClock, SystemConnection, SystemConnectionOptions, SystemFiles, SystemNetwork,
    SystemNetworkOptions, SystemRandomness,
};
use x_ports_xvault::XvaultSigner;
use xvault_client::Client;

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

    // Ctrl-C cancels the call from here on, at once, from a thread of its own: every wait, a
    // question to the person and the signer's question included, ends with `cancelled`, and a
    // request about to leave is not sent.
    let cancellation = Cancellation::new();
    if let Err(error) = cancel_on_interrupt(cancellation.clone()) {
        terminal.tell(&format!("x: Ctrl-C cannot be caught: {error}\n"));
        return ExitStatus::Error.into();
    }

    let (network, connection) = {
        let _inside = runtime.enter();
        let network = match SystemNetwork::new(SystemNetworkOptions::default()) {
            Ok(network) => network,
            Err(failure) => {
                terminal.tell(&format!("x: the network port did not start: {failure}\n"));
                return ExitStatus::Error.into();
            }
        };
        let connection = match SystemConnection::new(SystemConnectionOptions::default()) {
            Ok(connection) => connection,
            Err(failure) => {
                terminal.tell(&format!(
                    "x: the connection port did not start: {failure}\n"
                ));
                return ExitStatus::Error.into();
            }
        };

        (network, connection)
    };

    let host = TerminalHost {
        network: Rc::new(network),
        clock: Arc::new(SystemClock::new()),
        files: Rc::new(SystemFiles::new()),
        connection: Rc::new(connection),
        randomness: Arc::new(SystemRandomness::new()),
        routers: x_host_terminal::with_the_terminals_routers,
        configure: Box::new(configuration),
    };

    let arguments = std::env::args_os().collect();
    let status = runtime.block_on(run_program(&host, arguments, &terminal, cancellation));

    status.into()
}

/// The variable of the environment that names the file of a delegated key to sign with alone
/// (X-32).
const DELEGATED_KEY_FILE: &str = "X_DELEGATED_KEY_FILE";

/// The networks of the built-in list and of `networks.toml`, and the signer: the delegated key
/// of the file `X_DELEGATED_KEY_FILE` names, alone (X-32); without it the vault, whose daemon's
/// socket the environment gives, and with the cargo feature `localnet-keys` the localnet keys on
/// the data directory beside it.
fn configuration() -> Result<Configuration, String> {
    let networks = known_networks(configuration_directory().as_deref())?;
    // Set and empty is a mistake, which the file's signer refuses on every call, never a silent
    // fall back to the vault.
    if let Some(path) = std::env::var_os(DELEGATED_KEY_FILE) {
        let signer: Rc<dyn Signer> = Rc::new(DelegatedKeyFileSigner::new(path.into()));

        return Ok(Configuration { networks, signer });
    }
    let data_directory = data_directory().ok_or(
        "neither XDG_DATA_HOME nor HOME is set, so x has no place for its data".to_owned(),
    )?;
    let vault = Client::from_environment()
        .map_err(|error| format!("x cannot find the vault's socket: {}", error.message))?;
    let signer = signer_of(XvaultSigner::new(vault), &data_directory, &networks);

    Ok(Configuration { networks, signer })
}

/// The vault and the localnet keys in `<data>/localnet-keys`, for the chains of the local
/// networks, as two sources of keys (X-13, X-27).
#[cfg(feature = "localnet-keys")]
fn signer_of(
    vault: XvaultSigner,
    data_directory: &std::path::Path,
    networks: &[x_core::Network],
) -> Rc<dyn Signer> {
    let local_chain_ids = networks
        .iter()
        .filter(|network| network.kind == x_core::NetworkKind::Local)
        .map(|network| network.chain_id.clone())
        .collect();
    let localnet_keys = x_ports_localnet_keys::LocalnetKeys::new(
        data_directory.join("localnet-keys"),
        local_chain_ids,
    );

    Rc::new(x_ports_xvault::TwoSources::new(
        vault,
        Rc::new(localnet_keys),
        "the localnet keys",
    ))
}

/// Without the localnet keys this x signs with the vault alone (X-26).
#[cfg(not(feature = "localnet-keys"))]
fn signer_of(
    vault: XvaultSigner,
    _data_directory: &std::path::Path,
    _networks: &[x_core::Network],
) -> Rc<dyn Signer> {
    Rc::new(vault)
}
