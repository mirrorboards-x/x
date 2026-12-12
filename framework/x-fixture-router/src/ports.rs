//! The ports of the router `fixture`, in two types (decision X-7): the reading stream and the
//! plan read, and the stream that changes also writes a file.

use std::rc::Rc;

use x_ports::data_keys::CallDataKeys;
use x_ports::files::{CallFiles, CallFilesRead};
use x_ports::port_set::{CallPorts, CallPortsRead, FromCallPorts, FromCallPortsRead};

/// The ports of the reading streams and of the plan, and of the opening of a bucket's keys.
pub struct FixturePortsRead {
    pub files: Rc<CallFilesRead>,
    pub data_keys: Rc<CallDataKeys>,
}

impl FromCallPortsRead for FixturePortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self {
        Self {
            files: ports.files.clone(),
            data_keys: ports.data_keys.clone(),
        }
    }
}

/// The ports of the stream that changes.
pub struct FixturePorts {
    pub files: Rc<CallFiles>,
}

impl FromCallPorts for FixturePorts {
    fn from_call_ports(ports: &CallPorts) -> Self {
        Self {
            files: ports.files.clone(),
        }
    }
}
