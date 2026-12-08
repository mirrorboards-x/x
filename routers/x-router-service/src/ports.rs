//! The ports of the router `service`, in two types (decision X-7): the queries and plans read
//! the chain; the command also sends a transaction.

use std::rc::Rc;

use x_ports::chain::{Chain, ChainRead};
use x_ports::port_set::{FromPortSet, FromPortSetRead, PortSet, PortSetRead};

/// The ports of the queries and plans.
pub struct ServicePortsRead {
    pub chain: Rc<ChainRead>,
}

impl FromPortSetRead for ServicePortsRead {
    fn from_port_set_read(ports: &PortSetRead) -> Self {
        Self {
            chain: ports.chain.clone(),
        }
    }
}

/// The ports of the command.
pub struct ServicePorts {
    pub chain: Rc<Chain>,
}

impl FromPortSet for ServicePorts {
    fn from_port_set(ports: &PortSet) -> Self {
        Self {
            chain: ports.chain.clone(),
        }
    }
}
