//! The ports of the router `identity`, in two types (decision X-7): the queries and plans read
//! the chain and find a key of the signer by its label; the command also sends transactions,
//! which the chain port has the signer approve.

use std::rc::Rc;

use x_ports::chain::{Chain, ChainRead};
use x_ports::port_set::{FromPortSet, FromPortSetRead, PortSet, PortSetRead};
use x_ports::signer::SignerRead;

/// The ports of the queries and plans.
pub struct IdentityPortsRead {
    pub chain: Rc<ChainRead>,
    pub signer: Rc<dyn SignerRead>,
}

impl FromPortSetRead for IdentityPortsRead {
    fn from_port_set_read(ports: &PortSetRead) -> Self {
        Self {
            chain: ports.chain.clone(),
            signer: ports.signer.clone(),
        }
    }
}

/// The ports of the commands. The signer is read only: an approval goes through the chain port.
pub struct IdentityPorts {
    pub chain: Rc<Chain>,
    pub signer: Rc<dyn SignerRead>,
}

impl FromPortSet for IdentityPorts {
    fn from_port_set(ports: &PortSet) -> Self {
        Self {
            chain: ports.chain.clone(),
            signer: ports.read().signer,
        }
    }
}
