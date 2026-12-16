//! The program `x`: the terminal host. It catches Ctrl-C, starts the system's network, clock, files
//! and randomness and runs one command; the configuration and the data are read only by a command
//! that needs them (x-spec, "Terminal").

use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use x_core::Cancellation;
use x_host_terminal::failures::DELEGATED_KEY_SOURCE_AMBIGUOUS;
use x_host_terminal::networks::{configuration_directory, data_directory, known_networks};
use x_host_terminal::program::{Configuration, ConfigurationError, TerminalHost, run_program};
use x_host_terminal::show::ExitStatus;
use x_host_terminal::terminal::{Terminal, cancel_on_interrupt};
use x_ports::signer::Signer;
use x_ports_delegated_key::DelegatedKeyFileSigner;
use x_ports_system::{
    SystemClock, SystemConnection, SystemConnectionOptions, SystemFiles, SystemNetwork,
    SystemNetworkOptions, SystemRandomness,
};
use x_ports_xvault::{DelegatedLabelSigner, XvaultSigner};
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

/// The variable of the environment that names the label of a delegated key of the vault to sign
/// with alone (X-41).
const DELEGATED_KEY_LABEL: &str = "X_DELEGATED_KEY_LABEL";

/// The networks of the built-in list and of `networks.toml`, and the signer: the delegated key
/// of the file `X_DELEGATED_KEY_FILE` names, alone (X-32); the vault's delegated key of the label
/// `X_DELEGATED_KEY_LABEL` names, alone (X-41); both variables together, no key at all, and every
/// call, `network list` too, `delegated_key_source_ambiguous`, before `networks.toml` is read;
/// without them the vault, whose daemon's socket the environment gives, and with the cargo
/// feature `localnet-keys` the localnet keys on the data directory beside it.
fn configuration() -> Result<Configuration, ConfigurationError> {
    let networks = || known_networks(configuration_directory().as_deref());

    // A variable set and empty is a mistake, which the signer of its source refuses on every
    // call, never a silent fall back to the vault.
    match (
        std::env::var_os(DELEGATED_KEY_FILE),
        std::env::var_os(DELEGATED_KEY_LABEL),
    ) {
        // Two sources of one delegated key end every call before the flow runs, so that nothing
        // is read, and nothing goes to the network or the vault, a call that needs no key
        // included (X-41).
        (Some(_), Some(_)) => Err(ConfigurationError::Refused(
            DELEGATED_KEY_SOURCE_AMBIGUOUS.failure(
                "X_DELEGATED_KEY_FILE and X_DELEGATED_KEY_LABEL are both set, and x signs with \
                 the delegated key of neither: unset one of them"
                    .to_owned(),
            ),
        )),
        (Some(path), None) => Ok(Configuration {
            networks: networks()?,
            signer: Rc::new(DelegatedKeyFileSigner::new(path.into())),
        }),
        (None, Some(label)) => Ok(Configuration {
            networks: networks()?,
            signer: Rc::new(DelegatedLabelSigner::new(
                XvaultSigner::new(vault_client()?),
                label.to_string_lossy().into_owned(),
            )),
        }),
        (None, None) => {
            let networks = networks()?;
            let data_directory = data_directory().ok_or(
                "neither XDG_DATA_HOME nor HOME is set, so x has no place for its data".to_owned(),
            )?;
            let signer = signer_of(
                XvaultSigner::new(vault_client()?),
                &data_directory,
                &networks,
            );

            Ok(Configuration { networks, signer })
        }
    }
}

/// The client of the vault's daemon, whose socket the environment gives (X-8).
fn vault_client() -> Result<Client, String> {
    Client::from_environment()
        .map_err(|error| format!("x cannot find the vault's socket: {}", error.message))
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
