//! The ports of the router `identity`, in two types (decision X-7): the queries and plans read
//! the chain; the commands also send transactions, which the chain port has the signer approve
//! with a key the call names. The router takes no signer port (R-23): the keys a call names are
//! in its context.

use std::rc::Rc;

use x_ports::chain::{Chain, ChainRead};
use x_ports::port_set::{FromPortSet, FromPortSetRead, PortSet, PortSetRead};

/// The ports of the queries and plans.
pub struct IdentityPortsRead {
    pub chain: Rc<ChainRead>,
}

impl FromPortSetRead for IdentityPortsRead {
    fn from_port_set_read(ports: &PortSetRead) -> Self {
        Self {
            chain: ports.chain.clone(),
        }
    }
}

/// The ports of the commands.
pub struct IdentityPorts {
    pub chain: Rc<Chain>,
}

impl FromPortSet for IdentityPorts {
    fn from_port_set(ports: &PortSet) -> Self {
        Self {
            chain: ports.chain.clone(),
        }
    }
}
