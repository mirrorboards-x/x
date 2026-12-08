//! The ports of one host: the simple ports it implements and the composed chain port the
//! framework builds from them, here and nowhere else (decision X-6).
//!
//! [`PortSet`] holds the full versions, and [`PortSet::read`] gives [`PortSetRead`], the same
//! ports in their reading versions only (decision X-7). A router states the ports it needs as
//! two types of its own: `<Scope>PortsRead`, filled from [`PortSetRead`]
//! ([`FromPortSetRead`]), and `<Scope>Ports`, filled from [`PortSet`] ([`FromPortSet`]). A
//! router without commands has none, and Korea's `NoCommandPorts` stands in for it.

use std::rc::Rc;
use std::sync::Arc;

use korea_core::neutral::NoCommandPorts;

use crate::chain::{Chain, ChainLimits, ChainRead};
use crate::clock::Clock;
use crate::network::{Network, NetworkRead};
use crate::signer::{Signer, SignerRead};

/// What a host implements, in the full versions; the reading ones are the same values.
pub struct SimplePorts {
    pub network: Rc<dyn Network>,
    pub clock: Arc<dyn Clock>,
    pub signer: Rc<dyn Signer>,
}

/// Every port on one host in the full versions: the ports of commands. A clone shares them.
#[derive(Clone)]
pub struct PortSet {
    pub network: Rc<dyn Network>,
    pub clock: Arc<dyn Clock>,
    pub signer: Rc<dyn Signer>,
    pub chain: Rc<Chain>,
}

/// Every port on one host in the reading versions: the ports of queries. No value here has a
/// call that changes anything.
#[derive(Clone)]
pub struct PortSetRead {
    pub network: Rc<dyn NetworkRead>,
    pub clock: Arc<dyn Clock>,
    pub signer: Rc<dyn SignerRead>,
    pub chain: Rc<ChainRead>,
}

impl PortSet {
    /// The one constructor of the chain port, with the default limits of its waits.
    pub fn new(simple: SimplePorts) -> Self {
        Self::with_chain_limits(simple, ChainLimits::default())
    }

    /// The ports with the chain's waits limited by `limits`, which the host sets in one place.
    pub fn with_chain_limits(simple: SimplePorts, limits: ChainLimits) -> Self {
        let network: Rc<dyn NetworkRead> = simple.network.clone();
        let chain_read = Rc::new(ChainRead::new(network, simple.clock.clone(), limits));
        let chain = Chain::new(chain_read, simple.network.clone(), simple.signer.clone());

        Self {
            network: simple.network,
            clock: simple.clock,
            signer: simple.signer,
            chain: Rc::new(chain),
        }
    }

    /// The same ports in their reading versions.
    pub fn read(&self) -> PortSetRead {
        PortSetRead {
            network: self.network.clone(),
            clock: self.clock.clone(),
            signer: self.signer.clone(),
            chain: self.chain.reading(),
        }
    }
}

/// The ports of a router's queries, `<Scope>PortsRead`: only what they need, taken from the
/// reading set when the router is mounted.
pub trait FromPortSetRead {
    fn from_port_set_read(ports: &PortSetRead) -> Self;
}

/// The ports of a router's commands, `<Scope>Ports`: only what they need, taken from the full
/// set when the router is mounted.
pub trait FromPortSet {
    fn from_port_set(ports: &PortSet) -> Self;
}

/// The command ports of a router without commands take nothing.
impl FromPortSet for NoCommandPorts {
    fn from_port_set(_ports: &PortSet) -> Self {
        NoCommandPorts
    }
}
