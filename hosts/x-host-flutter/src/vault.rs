//! The engine's signing port: the vault of the same process, over the memory link (decisions
//! X-63 and X-26, xvault-spec XV-73).

use x_ports_xvault::XvaultSigner;
use xvault_client::Client;
use xvault_client::memory::MemoryConnector;

/// The signer of the vault behind `connector`: the messages of the daemon's socket, over memory.
/// It lists the vault's keys, asks the vault to approve and opens an owner bucket's keys, all
/// through the one client, as the terminal's signer does over the socket. A vault that stopped
/// is `daemon_not_running` in the reply of the call that needs it.
pub fn vault_signer(connector: MemoryConnector) -> XvaultSigner {
    XvaultSigner::new(Client::memory(connector))
}
