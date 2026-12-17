//! The ports of the router `s3`, in two types (decision X-7): the queries and plans read the
//! chain, and the command also sends transactions, which the call's chain port signs with a key
//! the call names, for the call's chain (decision X-11). A host that cannot reach a chain has
//! none to give, and the call ends before the router runs.

use std::rc::Rc;
use std::sync::Arc;

use x_ports::chain::{Chain, ChainRead};
use x_ports::data_keys::CallDataKeys;
use x_ports::files::{CallFiles, CallFilesRead};
use x_ports::port_set::{CallPorts, CallPortsRead, FromCallPorts, FromCallPortsRead};
use x_ports::randomness::Randomness;
use xs3_client::http::HttpTransport;

use crate::transport::NoTunnel;

/// The ports of the queries and plans, and the channel to a bucket's objects.
///
/// The channel is no port of the host: the only channel of a release is the mesh tunnel, and until
/// it is built it is [`NoTunnel`], which every request meets with `tunnel_not_available`
/// ([`crate::transport`]). The field is public so that a test of the router gives it another one,
/// an XS3 server inside the process of the test; no host does, and the crates of that server are
/// development dependencies that R-14 keeps out of a release.
pub struct S3PortsRead {
    pub chain: Rc<ChainRead>,
    /// The source of randomness of the format (X-35), for the client of XS3.
    pub randomness: Arc<dyn Randomness>,
    /// The channel to a bucket's server, under the transport of the client.
    pub channel: Rc<dyn HttpTransport>,
    /// The files, to look at: what a download's plan reads of the target, its part and its state.
    pub files: Rc<CallFilesRead>,
    /// The keys of XS3 the call opened (X-6), which only the framework puts.
    pub data_keys: Rc<CallDataKeys>,
}

impl FromCallPortsRead for S3PortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self {
        Self {
            chain: ports.chain.clone(),
            randomness: ports.randomness.clone(),
            channel: Rc::new(NoTunnel),
            files: ports.files.clone(),
            data_keys: ports.data_keys.clone(),
        }
    }
}

/// The ports of the commands, and of the streams that change.
pub struct S3Ports {
    pub chain: Rc<Chain>,
    pub randomness: Arc<dyn Randomness>,
    /// The channel to a bucket's server, as in [`S3PortsRead`].
    pub channel: Rc<dyn HttpTransport>,
    /// The files, to write: the part file and the state of a download, and the target.
    pub files: Rc<CallFiles>,
    pub data_keys: Rc<CallDataKeys>,
}

impl S3Ports {
    /// The same ports in their reading versions, as the call's own do.
    pub fn reading(&self) -> S3PortsRead {
        S3PortsRead {
            chain: self.chain.reading(),
            randomness: self.randomness.clone(),
            channel: self.channel.clone(),
            files: self.files.reading(),
            data_keys: self.data_keys.clone(),
        }
    }
}

impl FromCallPorts for S3Ports {
    fn from_call_ports(ports: &CallPorts) -> Self {
        Self {
            chain: ports.chain.clone(),
            randomness: ports.randomness.clone(),
            channel: Rc::new(NoTunnel),
            files: ports.files.clone(),
            data_keys: ports.data_keys.clone(),
        }
    }
}
