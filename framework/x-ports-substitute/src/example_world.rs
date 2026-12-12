//! The one state every example of the routers describes (decision X-19): a substitute node of
//! the built-in `localnet` with Aura's modules, the test keys `alice` and `bob`, the delegated
//! key `release`, and what the examples read. A router's scenarios and the terminal's tests run every example on it, with
//! the network [`ExampleWorld::NETWORK`] and, where an operation takes a key,
//! [`ExampleWorld::KEY`].
//!
//! | Thing | State |
//! |-------|-------|
//! | node | `aura-local-1` at height 1200 |
//! | `alice` | account 7, sequence 3, 1000000000 uakt; control and active key of `acme` |
//! | `bob` | account 8, sequence 0, 25000000 uakt |
//! | hosting account of `acme` | account 9, [`ExampleWorld::HOSTING_FUNDS`] uakt, funded as an organization funds it before it creates services (SV-9, ID-73); `globex` has an empty one |
//! | `release` | the delegated key of `acme` that may create services (decision X-29): `alice` grants it `MsgCreateService` until revoked and an allowance of 5000000 uakt for its `MsgExec`, without a term; its account, created by the grant, holds nothing |
//! | `acme` | identity 1, top level |
//! | `xs3`, `bme` | no bucket, no swap; `uakt` at a dollar, the params of the genesis |
//! | `acme:public` | service 1, kind `xmcp`, capabilities hash [`ExampleWorld::CAPABILITIES_HASH`] |
//! | `globex` | identity 2, top level, of keys nobody holds here; offers `alice` its control key |

use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1::TransferMode;
use std::sync::Arc;

use x_core::network::LOCALNET;
use x_core::{Delegation, Network};
use x_ports::port_set::SimplePorts;

use crate::aura::SubstituteAura;
use crate::bme::SubstituteBme;
use crate::chain_node::{NodeAccount, SubstituteNode};
use crate::clock::SteeredClock;
use crate::connection::SubstituteConnection;
use crate::files::SubstituteFiles;
use crate::network::SubstituteNetwork;
use crate::randomness::SeededRandomness;
use crate::signer::{SubstituteSigner, substitute_public_key};
use crate::xs3::SubstituteXs3;

/// The substitute ports and the chain behind them, in the state of the examples.
pub struct ExampleWorld {
    pub network: Rc<SubstituteNetwork>,
    pub node: Rc<SubstituteNode>,
    pub aura: SubstituteAura,
    pub bme: SubstituteBme,
    pub xs3: SubstituteXs3,
    pub clock: SteeredClock,
    pub files: SubstituteFiles,
    pub connection: SubstituteConnection,
    pub randomness: Arc<SeededRandomness>,
    pub signer: Rc<SubstituteSigner>,
}

impl ExampleWorld {
    /// The network every example is called on.
    pub const NETWORK: &'static str = LOCALNET;

    /// The seed of the world's randomness.
    pub const RANDOMNESS_SEED: u64 = 1;

    /// The key every example that takes one acts with.
    pub const KEY: &'static str = "alice";

    /// The delegated key of `acme` in the signer of the examples.
    pub const DELEGATED_KEY: &'static str = "release";

    /// The type of the messages the delegated key may send for `acme`.
    pub const DELEGATED_MESSAGE: &'static str = "/aura.service.v1.MsgCreateService";

    /// The delegated key of `acme` whose scope holds `MsgHostingExec`, in the signer of the
    /// examples.
    pub const HOSTING_KEY: &'static str = "hosting";

    /// The types of the messages the hosting key's `MsgHostingExec` may execute, ascending.
    pub const HOSTING_EXEC_MESSAGES: [&'static str; 2] = [
        "/aura.deployment.v1beta4.MsgCloseDeployment",
        "/aura.market.v1beta5.MsgCreateLease",
    ];

    /// What the hosting account of `acme` holds in uakt: the deposits of a few services (SV-9).
    pub const HOSTING_FUNDS: u128 = 10_000_000;

    /// The spend limit of the allowance `alice` gives the delegated key, in uakt.
    pub const DELEGATED_SPEND_LIMIT: u128 = 5_000_000;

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
            NodeAccount::base(7, 3, vec![("uakt".to_owned(), 1_000_000_000)]),
        );
        node.set_account(
            &bob,
            NodeAccount::base(8, 0, vec![("uakt".to_owned(), 25_000_000)]),
        );

        let aura = SubstituteAura::mount_on(&node);
        let bme = SubstituteBme::mount_on(&node, &aura);
        let xs3 = SubstituteXs3::mount_on(&node, &aura);
        aura.add_identity("acme", &alice, &alice);
        node.set_account(
            &x_ports::chain::identity::hosting_account(1),
            NodeAccount::base(9, 0, vec![("uakt".to_owned(), Self::HOSTING_FUNDS)]),
        );
        let capabilities_hash =
            hex::decode(Self::CAPABILITIES_HASH).expect("the capabilities hash is hex");
        aura.add_service("acme", "public", "xmcp", &capabilities_hash);
        aura.add_identity(
            "globex",
            &substitute_public_key("globex-control").address(),
            &substitute_public_key("globex-active").address(),
        );
        aura.offer_control_key("globex", &alice, TransferMode::Rotate, None, None);
        let release = substitute_public_key(Self::DELEGATED_KEY).address();
        node.set_grant(&alice, &release, Self::DELEGATED_MESSAGE, None);
        node.set_allowance(
            &alice,
            &release,
            &[("uakt", Self::DELEGATED_SPEND_LIMIT)],
            None,
            &[x_ports::chain::grants::exec_type_url()],
        );

        let files = SubstituteFiles::with_clock(clock.clone());
        let network = Rc::new(SubstituteNetwork::with_clock(clock.clone()));
        network.place(&localnet.rpc, node.clone());

        Self {
            network,
            node,
            aura,
            bme,
            xs3,
            clock,
            files,
            connection: SubstituteConnection::new(),
            randomness: Arc::new(SeededRandomness::new(Self::RANDOMNESS_SEED)),
            signer: Rc::new(
                SubstituteSigner::with_keys(&["alice", "bob"])
                    .delegating(
                        Self::DELEGATED_KEY,
                        Delegation {
                            identity: "acme".to_owned(),
                            messages: vec![Self::DELEGATED_MESSAGE.to_owned()],
                            hosting_exec_messages: Vec::new(),
                        },
                    )
                    .delegating(
                        Self::HOSTING_KEY,
                        Delegation {
                            identity: "acme".to_owned(),
                            messages: vec!["/aura.identity.v1.MsgHostingExec".to_owned()],
                            hosting_exec_messages: Self::HOSTING_EXEC_MESSAGES
                                .map(str::to_owned)
                                .to_vec(),
                        },
                    ),
            ),
        }
    }

    /// The simple ports of the world, for a call flow.
    pub fn simple_ports(&self) -> SimplePorts {
        SimplePorts {
            network: self.network.clone(),
            clock: Arc::new(self.clock.clone()),
            files: Rc::new(self.files.clone()),
            connection: Rc::new(self.connection.clone()),
            randomness: self.randomness.clone(),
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
