//! The ports of the router `key`: it only reads, so it has no command ports (decision X-7). It
//! lists the keys of the signer, which every call's ports give only to read.

use std::rc::Rc;

use x_ports::port_set::{CallPortsRead, FromCallPortsRead};
use x_ports::signer::SignerRead;

/// The ports of the queries.
pub struct KeyPortsRead {
    pub signer: Rc<dyn SignerRead>,
}

impl FromCallPortsRead for KeyPortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self {
        Self {
            signer: ports.signer.clone(),
        }
    }
}
