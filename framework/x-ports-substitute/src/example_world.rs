//! The one state every example of the routers describes (decision X-19): a substitute node of
//! the built-in `localnet` with Aura's modules, the test keys `alice` and `bob`, and what the
//! examples read. A router's scenarios and the terminal's tests run every example on it, with
//! the network [`ExampleWorld::NETWORK`] and, where an operation takes a key,
//! [`ExampleWorld::KEY`].
//!
//! | Thing | State |
//! |-------|-------|
//! | node | `aura-local-1` at height 1200 |
//! | `alice` | account 7, sequence 3, 1000000000 uakt; control and active key of `acme` |
//! | `bob` | account 8, sequence 0, 2500000 uakt |
//! | `acme` | identity 1, top level |
//! | `acme:public` | service 1, kind `xmcp`, capabilities hash [`ExampleWorld::CAPABILITIES_HASH`] |

use std::rc::Rc;
use std::sync::Arc;

use x_core::Network;
use x_core::network::LOCALNET;
use x_ports::port_set::SimplePorts;

use crate::aura::SubstituteAura;
use crate::chain_node::{NodeAccount, SubstituteNode};
use crate::clock::SteeredClock;
use crate::network::SubstituteNetwork;
use crate::signer::{SubstituteSigner, substitute_public_key};

/// The substitute ports and the chain behind them, in the state of the examples.
pub struct ExampleWorld {
    pub network: Rc<SubstituteNetwork>,
    pub node: Rc<SubstituteNode>,
    pub aura: SubstituteAura,
    pub clock: SteeredClock,
    pub signer: Rc<SubstituteSigner>,
}

impl ExampleWorld {
    /// The network every example is called on.
    pub const NETWORK: &'static str = LOCALNET;

    /// The key every example that takes one acts with.
    pub const KEY: &'static str = "alice";

    /// The capabilities hash of `acme:public`, hex.
    pub const CAPABILITIES_HASH: &'static str =
        "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    pub fn new() -> Self {
        let localnet = Network::built_in(LOCALNET).expect("the localnet is built in");
        let clock = SteeredClock::new();

        let node = Rc::new(SubstituteNode::new(&localnet.chain_id, 1200));
        let alice = substitute_public_key("alice").address();
        let bob = substitute_public_key("bob").address();
        node.set_account(
            &alice,
            NodeAccount {
                account_number: 7,
                sequence: 3,
                balances: vec![("uakt".to_owned(), 1_000_000_000)],
            },
        );
        node.set_account(
            &bob,
            NodeAccount {
                account_number: 8,
                sequence: 0,
                balances: vec![("uakt".to_owned(), 2_500_000)],
            },
        );

        let aura = SubstituteAura::mount_on(&node);
        aura.add_identity("acme", &alice, &alice);
        let capabilities_hash =
            hex::decode(Self::CAPABILITIES_HASH).expect("the capabilities hash is hex");
        aura.add_service("acme", "public", "xmcp", &capabilities_hash);

        let network = Rc::new(SubstituteNetwork::with_clock(clock.clone()));
        network.place(&localnet.rpc, node.clone());

        Self {
            network,
            node,
            aura,
            clock,
            signer: Rc::new(SubstituteSigner::with_keys(&["alice", "bob"])),
        }
    }

    /// The simple ports of the world, for a call flow.
    pub fn simple_ports(&self) -> SimplePorts {
        SimplePorts {
            network: self.network.clone(),
            clock: Arc::new(self.clock.clone()),
            signer: self.signer.clone(),
        }
    }

    /// The networks a host of the world knows: the built-in ones.
    pub fn networks(&self) -> Vec<Network> {
        Network::built_in_networks()
    }
}

impl Default for ExampleWorld {
    fn default() -> Self {
        Self::new()
    }
}
