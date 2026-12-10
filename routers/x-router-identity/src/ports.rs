//! The ports of the router `identity`, in two types (decision X-7): the queries and plans read
//! the chain and the signer's list of keys, whose delegated keys a key replacement moves the
//! grants of; the commands also send transactions, which the call's chain port signs with a key
//! the call names, for the call's chain (decision X-11).

use std::rc::Rc;

use x_ports::chain::{Chain, ChainRead};
use x_ports::port_set::{CallPorts, CallPortsRead, FromCallPorts, FromCallPortsRead};
use x_ports::signer::SignerRead;

/// The ports of the queries and plans.
pub struct IdentityPortsRead {
    pub chain: Rc<ChainRead>,
    pub signer: Rc<dyn SignerRead>,
}

impl FromCallPortsRead for IdentityPortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self {
        Self {
            chain: ports.chain.clone(),
            signer: ports.signer.clone(),
        }
    }
}

/// The ports of the commands.
pub struct IdentityPorts {
    pub chain: Rc<Chain>,
    pub signer: Rc<dyn SignerRead>,
}

impl FromCallPorts for IdentityPorts {
    fn from_call_ports(ports: &CallPorts) -> Self {
        Self {
            chain: ports.chain.clone(),
            signer: ports.signer.clone(),
        }
    }
}
