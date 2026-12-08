//! The ports of the router, with the signer it must not take.

use std::rc::Rc;

use x_ports::port_set::PortSetRead;
use x_ports::signer::SignerRead;

pub struct IdentityPortsRead {
    pub signer: Rc<dyn SignerRead>,
}

/// The whole port set, with the signer in it.
pub struct IdentityPorts {
    pub all: Rc<PortSetRead>,
}
