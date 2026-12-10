//! The ports of the router `grant`, in two types (decision X-7): the queries and plans read the
//! chain, the host's clock, against which a term must lie ahead, and the signer's list of keys,
//! where a delegated key's scope lies; the commands also send a transaction, which the call's chain port signs with a key the call names, for the call's
//! chain (decision X-11).

use std::rc::Rc;
use std::sync::Arc;

use x_ports::chain::{Chain, ChainRead};
use x_ports::clock::Clock;
use x_ports::port_set::{CallPorts, CallPortsRead, FromCallPorts, FromCallPortsRead};
use x_ports::signer::SignerRead;

/// The ports of the queries and plans.
pub struct GrantPortsRead {
    pub chain: Rc<ChainRead>,
    pub clock: Arc<dyn Clock>,
    pub signer: Rc<dyn SignerRead>,
}

impl FromCallPortsRead for GrantPortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self {
        Self {
            chain: ports.chain.clone(),
            clock: ports.clock.clone(),
            signer: ports.signer.clone(),
        }
    }
}

/// The ports of the commands.
pub struct GrantPorts {
    pub chain: Rc<Chain>,
    pub clock: Arc<dyn Clock>,
    pub signer: Rc<dyn SignerRead>,
}

impl FromCallPorts for GrantPorts {
    fn from_call_ports(ports: &CallPorts) -> Self {
        Self {
            chain: ports.chain.clone(),
            clock: ports.clock.clone(),
            signer: ports.signer.clone(),
        }
    }
}
