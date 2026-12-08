//! The ports of one host and the ports of one call: what a host implements, and what the call
//! flow derives from it for each call, here and nowhere else (decisions X-6 and X-11).
//!
//! A host builds [`PortSet`] once from the simple ports it implements, [`SimplePorts`]. The set
//! holds the signer and gives it out only to read, through [`PortSet::signer`]: no value outside
//! this crate can approve with it. The call flow derives the ports of each call from the set,
//! [`PortSet::for_call`], bound to the call's network and to the keys it names
//! ([`CallBinding`]). Their chain port signs only with a bound key, for the bound network's
//! chain, through the bound network's node; nothing reachable from them widens or rebinds the
//! binding, and no operation gets a value from which a chain port could be built again.
//!
//! [`CallPorts`] holds the full versions, and [`CallPorts::read`] gives [`CallPortsRead`], the
//! same ports in their reading versions only (decision X-7). The signer is in both only to read:
//! listing keys signs nothing. A router states the ports it needs as two types of its own:
//! `<Scope>PortsRead`, filled from [`CallPortsRead`] ([`FromCallPortsRead`]), and
//! `<Scope>Ports`, filled from [`CallPorts`] ([`FromCallPorts`]). A router without commands has
//! none, and Korea's `NoCommandPorts` stands in for it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use korea_core::neutral::NoCommandPorts;
use x_core::{NamedKey, Network as NetworkDescription};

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

/// The ports of one host. The call flow derives the ports of each call from it; the signer it
/// holds approves only through the chain port of a call.
pub struct PortSet {
    network: Rc<dyn Network>,
    clock: Arc<dyn Clock>,
    signer: Rc<dyn Signer>,
    limits: ChainLimits,
    /// The chain id each node answered with, by the node's RPC address: read once per port set,
    /// shared by the chain ports of every call.
    node_chain_ids: Rc<RefCell<BTreeMap<String, String>>>,
}

/// What the ports of one call are bound to: the network the call talks to, `None` for a call
/// that reaches none, and every key the call names, the acting key and each key a field of its
/// request points at (decision X-11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallBinding {
    pub network: Option<NetworkDescription>,
    pub keys: Vec<NamedKey>,
}

/// The ports of one call in the full versions: the ports of commands. A clone shares them.
#[derive(Clone)]
pub struct CallPorts {
    pub network: Rc<dyn Network>,
    pub clock: Arc<dyn Clock>,
    pub signer: Rc<dyn SignerRead>,
    pub chain: Rc<Chain>,
}

/// The ports of one call in the reading versions: the ports of queries. No value here has a call
/// that changes anything.
#[derive(Clone)]
pub struct CallPortsRead {
    pub network: Rc<dyn NetworkRead>,
    pub clock: Arc<dyn Clock>,
    pub signer: Rc<dyn SignerRead>,
    pub chain: Rc<ChainRead>,
}

impl PortSet {
    /// The ports of a host, with the default limits of the chain's waits.
    pub fn new(simple: SimplePorts) -> Self {
        Self::with_chain_limits(simple, ChainLimits::default())
    }

    /// The ports with the chain's waits limited by `limits`, which the host sets in one place.
    pub fn with_chain_limits(simple: SimplePorts, limits: ChainLimits) -> Self {
        Self {
            network: simple.network,
            clock: simple.clock,
            signer: simple.signer,
            limits,
            node_chain_ids: Rc::new(RefCell::new(BTreeMap::new())),
        }
    }

    /// The signer, to read: the call flow resolves the keys a call names through it.
    pub fn signer(&self) -> Rc<dyn SignerRead> {
        self.signer.clone()
    }

    /// The ports of one call, bound to `binding`. The chain port, built here and nowhere else,
    /// signs only with a key of `binding.keys`, for the chain of `binding.network`.
    pub fn for_call(&self, binding: CallBinding) -> CallPorts {
        let network: Rc<dyn NetworkRead> = self.network.clone();
        let chain_read = Rc::new(ChainRead::bound(
            network,
            self.clock.clone(),
            self.limits,
            self.node_chain_ids.clone(),
            binding,
        ));
        let chain = Chain::bound(chain_read, self.network.clone(), self.signer.clone());

        CallPorts {
            network: self.network.clone(),
            clock: self.clock.clone(),
            signer: self.signer(),
            chain: Rc::new(chain),
        }
    }
}

impl CallPorts {
    /// The same ports in their reading versions.
    pub fn read(&self) -> CallPortsRead {
        CallPortsRead {
            network: self.network.clone(),
            clock: self.clock.clone(),
            signer: self.signer.clone(),
            chain: self.chain.reading(),
        }
    }
}

/// The ports of a router's queries, `<Scope>PortsRead`: only what they need, taken from the
/// reading ports of the call.
pub trait FromCallPortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self;
}

/// The ports of a router's commands, `<Scope>Ports`: only what they need, taken from the full
/// ports of the call.
pub trait FromCallPorts {
    fn from_call_ports(ports: &CallPorts) -> Self;
}

/// The command ports of a router without commands take nothing.
impl FromCallPorts for NoCommandPorts {
    fn from_call_ports(_ports: &CallPorts) -> Self {
        NoCommandPorts
    }
}
