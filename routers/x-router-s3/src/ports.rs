//! The ports of the router `s3`, in two types (decision X-7): the queries and plans read the
//! chain, and the command also sends transactions, which the call's chain port signs with a key
//! the call names, for the call's chain (decision X-11). A host that cannot reach a chain has
//! none to give, and the call ends before the router runs.

use std::rc::Rc;

use x_ports::chain::{Chain, ChainRead};
use x_ports::port_set::{CallPorts, CallPortsRead, FromCallPorts, FromCallPortsRead};

/// The ports of the queries and plans.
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

/// The ports of the commands.
pub struct S3Ports {
    pub chain: Rc<Chain>,
}

impl FromCallPorts for S3Ports {
    fn from_call_ports(ports: &CallPorts) -> Self {
        Self {
            chain: ports.chain.clone(),
        }
    }
}
