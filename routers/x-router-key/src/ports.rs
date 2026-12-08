//! The ports of the router `key`: it only reads, so it has no command ports (decision X-7).

use std::rc::Rc;

use x_ports::port_set::{FromPortSetRead, PortSetRead};
use x_ports::signer::SignerRead;

/// The ports of the queries.
pub struct KeyPortsRead {
    pub signer: Rc<dyn SignerRead>,
}

impl FromPortSetRead for KeyPortsRead {
    fn from_port_set_read(ports: &PortSetRead) -> Self {
        Self {
            signer: ports.signer.clone(),
        }
    }
}
