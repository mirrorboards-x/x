//! The ports of the router `key`, which lists the signer's keys.

use std::rc::Rc;

use x_ports::port_set::PortSetRead;
use x_ports::signer::SignerRead;

pub struct KeyPortsRead {
    pub signer: Rc<dyn SignerRead>,
}

impl KeyPortsRead {
    pub fn of(ports: &PortSetRead) -> Self {
        Self {
            signer: ports.signer.clone(),
        }
    }
}
