//! The ports of the router `s3`: it only reads for now, so it has no command ports (decision
//! X-7). Every read of the chain it makes goes through the call's chain port; a host that cannot
//! reach a chain has none to give, and the call ends before the router runs.

use std::rc::Rc;

use x_ports::chain::ChainRead;
use x_ports::port_set::{CallPortsRead, FromCallPortsRead};

/// The ports of the queries.
pub struct S3PortsRead {
    pub chain: Rc<ChainRead>,
}

impl FromCallPortsRead for S3PortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self {
        Self {
            chain: ports.chain.clone(),
        }
    }
}
