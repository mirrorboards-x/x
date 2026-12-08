//! The ports of the router `account`: it only reads, so it has no command ports (decision X-7).

use std::rc::Rc;

use x_ports::chain::ChainRead;
use x_ports::port_set::{FromPortSetRead, PortSetRead};

/// The ports of the queries.
pub struct AccountPortsRead {
    pub chain: Rc<ChainRead>,
}

impl FromPortSetRead for AccountPortsRead {
    fn from_port_set_read(ports: &PortSetRead) -> Self {
        Self {
            chain: ports.chain.clone(),
        }
    }
}
