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
//! | hosting account of `acme` | account 9, [`ExampleWorld::HOSTING_FUNDS`] uakt and [`ExampleWorld::HOSTING_ACT`] uact, funded as an organization funds it before it creates services (SV-9, ID-73); `globex` has an empty one |
//! | `release` | the delegated key of `acme` that may create services (decision X-29): `alice` grants it `MsgCreateService` until revoked and an allowance of 5000000 uakt for its `MsgExec`, without a term; its account, created by the grant, holds nothing |
//! | `acme` | identity 1, top level |
//! | `bme` | no swap; `uakt` at a dollar |
//! | `market` | four providers: `provider-a` (which runs `acme:public`), `provider-b` and `provider-c` of XS3, which bid on a replica's order in the next block for 9, 8 and 7 `uact` a block with a window of 7 days, and `provider-d`, which is none of XS3 (a bid of 1 `uact` that no order of XS3 takes); the least deposit of a deployment is [`crate::market::MIN_DEPOSIT`] |
//! | `xs3` | the params of the genesis, and four buckets, scripted (none in [`ExampleWorld::without_buckets`]), three of `acme`: `docs.acme` (1, platform, led by one of its two voting replicas), `vault.acme` (2, owner, at epoch 2 with its two records and two wrapped keys, led by its one voting replica) and `archive.acme` (3, platform, read-only since [`ExampleWorld::ARCHIVE_READ_ONLY_SINCE`], its one replica retained through the grace period); and `notes.acme` (4, platform, of `acme/xyz`, with no leader yet) |
//! | opening | the signer opens `vault.acme`: epoch 2 and 1, whose checks the records hold |
//! | `acme:public` | service 1, kind `xmcp`, capabilities hash [`ExampleWorld::CAPABILITIES_HASH`]; its one live binding is the lease 11 at `provider-a` |
//! | `globex` | identity 2, top level, of keys nobody holds here; offers `alice` its control key |
//! | `acme/xyz` | identity 3, in the space of `acme`; its active key is held by nobody here |

use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1::{Custody, TransferMode};
use aura_chain_sdk::aura::xs3::v1::{
    Bucket, EpochKey, ExpiryRule, LeaseId, Replica, ReplicaMode, ReplicaState, Retention,
    WrappedKey, WrappedKeys,
};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use pbjson_types::Timestamp;
use std::sync::Arc;

use x_core::network::LOCALNET;
use x_core::{Delegation, Network};
use x_ports::data_keys::{BucketId, DataKeyId, Epoch};
use x_ports::port_set::SimplePorts;

use crate::aura::SubstituteAura;
use crate::bme::SubstituteBme;
use crate::chain_node::{NodeAccount, SubstituteNode};
use crate::clock::SteeredClock;
use crate::connection::SubstituteConnection;
use crate::files::SubstituteFiles;
use crate::market::{ScriptedBid, SubstituteMarket};
use crate::network::SubstituteNetwork;
use crate::randomness::SeededRandomness;
use crate::signer::{ScriptedOpening, StubKeyCheck, SubstituteSigner, substitute_public_key};
use crate::xs3::SubstituteXs3;

/// The substitute ports and the chain behind them, in the state of the examples.
pub struct ExampleWorld {
    pub network: Rc<SubstituteNetwork>,
    pub node: Rc<SubstituteNode>,
    pub aura: SubstituteAura,
    pub bme: SubstituteBme,
    pub xs3: SubstituteXs3,
    pub market: SubstituteMarket,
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

    /// What the hosting account of `acme` holds in uact: the deposits and reserves of a few
    /// replicas (XS-12, XS-15).
    pub const HOSTING_ACT: u128 = 20_000_000;

    /// The spend limit of the allowance `alice` gives the delegated key, in uakt.
    pub const DELEGATED_SPEND_LIMIT: u128 = 5_000_000;

    /// When `archive.acme` became read-only, in seconds since the Unix epoch: 2026-12-08T12:00:00Z.
    pub const ARCHIVE_READ_ONLY_SINCE: i64 = 1_796_731_200;

    /// The capabilities hash of `acme:public`, hex.
    pub const CAPABILITIES_HASH: &'static str =
        "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    /// The world of the examples, with the three buckets of `acme` its table lists.
    pub fn new() -> Self {
        Self::built(true)
    }

    /// The world of the examples without a bucket, for the scenarios of the `xs3` module that
    /// create the first ones themselves, and count them.
    pub fn without_buckets() -> Self {
        Self::built(false)
    }

    fn built(with_buckets: bool) -> Self {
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
        let market = SubstituteMarket::mount_on(&node, &aura);
        let xs3 = SubstituteXs3::mount_on(&node, &aura, &market);
        script_providers(&market, &xs3);
        aura.add_identity("acme", &alice, &alice);
        if with_buckets {
            script_buckets(&xs3, &localnet.chain_id);
            script_docs_deployments(&market);
        }
        node.set_account(
            &x_ports::chain::identity::hosting_account(1),
            NodeAccount::base(
                9,
                0,
                vec![
                    ("uakt".to_owned(), Self::HOSTING_FUNDS),
                    ("uact".to_owned(), Self::HOSTING_ACT),
                ],
            ),
        );
        let capabilities_hash =
            hex::decode(Self::CAPABILITIES_HASH).expect("the capabilities hash is hex");
        let public = aura.add_service("acme", "public", "xmcp", &capabilities_hash);
        aura.add_binding(public, service_lease(11, "provider-a"));
        aura.add_identity(
            "globex",
            &substitute_public_key("globex-control").address(),
            &substitute_public_key("globex-active").address(),
        );
        aura.offer_control_key("globex", &alice, TransferMode::Rotate, None, None);
        aura.add_owned_identity(
            "acme/xyz",
            "acme",
            &substitute_public_key("xyz-active").address(),
        );
        if with_buckets {
            xs3.script_bucket(
                "acme/xyz",
                bucket("notes", "bnotesnotesnotesnotesnote", Custody::Platform),
            );
        }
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
            market,
            clock,
            files,
            connection: SubstituteConnection::new(),
            randomness: Arc::new(SeededRandomness::new(Self::RANDOMNESS_SEED)),
            signer: Rc::new(
                SubstituteSigner::with_keys(&["alice", "bob"])
                    .opening(
                        BucketId::new(VAULT_BUCKET),
                        ScriptedOpening {
                            chain_id: localnet.chain_id.clone(),
                            keys: vec![(2, vault_key(2)), (1, vault_key(1))],
                        },
                    )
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

// The three buckets of `acme` in the world of the examples, which the reads of the router `s3`
// show. The chain has no message yet that makes a bucket with a leader, a term or replicas, so
// they are scripted ([`SubstituteXs3::script_bucket`]).

/// The seconds of the grace period of the genesis, 30 days.
const GRACE_SECONDS: i64 = 30 * 24 * 60 * 60;

fn lease(dseq: u64, provider: &str) -> LeaseId {
    LeaseId {
        owner: x_ports::chain::identity::hosting_account(1).to_string(),
        dseq,
        gseq: 1,
        oseq: 1,
        provider: substitute_public_key(provider).address().to_string(),
        bseq: 0,
    }
}

/// The lease of the module `service`, which a binding holds: the same as [`lease`].
fn service_lease(dseq: u64, provider: &str) -> aura_chain_sdk::aura::service::v1::LeaseId {
    let lease = lease(dseq, provider);

    aura_chain_sdk::aura::service::v1::LeaseId {
        owner: lease.owner,
        dseq: lease.dseq,
        gseq: lease.gseq,
        oseq: lease.oseq,
        provider: lease.provider,
        bseq: lease.bseq,
    }
}

fn replica(bucket_id: u64, lease: LeaseId, state: ReplicaState, mode: ReplicaMode) -> Replica {
    Replica {
        bucket_id,
        lease: Some(lease),
        state: state as i32,
        mode: mode as i32,
        replaces: Some(LeaseId::default()),
        voting_since: 1100,
        retained_until: None,
        replaced_by: Some(LeaseId::default()),
        reserve: Some(ChainCoin {
            denom: "uact".to_owned(),
            amount: "0".to_owned(),
        }),
    }
}

fn bucket(name: &str, r#ref: &str, custody: Custody) -> Bucket {
    Bucket {
        name: name.to_owned(),
        r#ref: r#ref.to_owned(),
        custody: custody as i32,
        require_tee: true,
        min_copies: 1,
        retention: Some(Retention::default()),
        primary: Some(LeaseId::default()),
        leader: Some(LeaseId::default()),
        deposit: Some(ChainCoin {
            denom: "uakt".to_owned(),
            amount: "1000000".to_owned(),
        }),
        ..Bucket::default()
    }
}

fn wrapped_key(fill: u8) -> WrappedKey {
    WrappedKey {
        enc: vec![fill; 32].into(),
        ciphertext: vec![fill; 48].into(),
        tag: vec![fill; 16].into(),
    }
}

/// The key of epoch `epoch` of `vault.acme`, which the signer of the world opens: 32 bytes of the epoch's number.
fn vault_key(epoch: u8) -> [u8; 32] {
    [epoch; 32]
}

/// The bucket number of `vault.acme`.
const VAULT_BUCKET: u64 = 2;

fn vault_check(chain_id: &str, epoch: u8) -> Vec<u8> {
    let id = DataKeyId::new(
        BucketId::new(VAULT_BUCKET),
        Epoch::new(u64::from(epoch)).expect("an epoch of the vault is from 1"),
    );

    StubKeyCheck::of(chain_id, id, &vault_key(epoch))
        .expect("the chain id of the localnet is one of the format")
        .to_vec()
}

/// The deployments and leases of the two replicas of `docs.acme` (lease 11 at `provider-a`, 12 at
/// `provider-b`), as the chain holds them for a bucket `mb` made: the deployment of each carries
/// the hash of the bucket (XS-8) and the name of its place, its lease draws 9 and 8 `uact` a block,
/// and its escrow holds 20 000 000 `uact` as the last settlement left it.
fn script_docs_deployments(market: &SubstituteMarket) {
    use aura_chain_sdk::aura::deployment::v1beta4::GroupSpec;
    use aura_chain_sdk::aura::market::v1::{Lease, lease};
    use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;
    use sha2::{Digest, Sha256};

    let hash = Sha256::new()
        .chain_update(b"aura/xs3/replica/v1")
        .chain_update(1_u64.to_be_bytes())
        .finalize()
        .to_vec();
    for (place, dseq, provider, price) in [
        ("primary", 11, "provider-a", 9),
        ("backup-1", 12, "provider-b", 8),
    ] {
        let id = lease(dseq, provider);
        market.add_deployment_of(
            &id.owner,
            dseq,
            9,
            hash.clone(),
            GroupSpec {
                name: place.to_owned(),
                ..GroupSpec::default()
            },
        );
        market.deposit_entry(
            &id.owner,
            dseq,
            crate::escrow::EscrowEntry::of_balance(&id.owner, 20_000_000, 9),
        );
        market.script_lease(Lease {
            id: Some(aura_chain_sdk::aura::market::v1::LeaseId {
                owner: id.owner,
                dseq: id.dseq,
                gseq: id.gseq,
                oseq: id.oseq,
                provider: id.provider,
                bseq: id.bseq,
            }),
            state: lease::State::Active as i32,
            price: Some(DecCoin {
                denom: "uact".to_owned(),
                amount: (price * crate::escrow::ATOMS).to_string(),
            }),
            created_at: 9,
            ..Lease::default()
        });
    }
}

fn script_buckets(xs3: &SubstituteXs3, chain_id: &str) {
    let docs = xs3.script_bucket(
        "acme",
        Bucket {
            epoch: 1,
            term: 3,
            primary: Some(lease(11, "provider-a")),
            leader: Some(lease(11, "provider-a")),
            ..bucket("docs", "bdocsdocsdocsdocsdocsdocs", Custody::Platform)
        },
    );
    xs3.script_replicas(
        docs,
        vec![
            replica(
                docs,
                lease(11, "provider-a"),
                ReplicaState::Voting,
                ReplicaMode::Sync,
            ),
            replica(
                docs,
                lease(12, "provider-b"),
                ReplicaState::Voting,
                ReplicaMode::Sync,
            ),
        ],
    );

    let vault = xs3.script_bucket(
        "acme",
        Bucket {
            epoch: 2,
            term: 1,
            primary: Some(lease(14, "provider-a")),
            leader: Some(lease(14, "provider-a")),
            expiry: vec![ExpiryRule {
                prefix: "runs/".to_owned(),
                days: 8,
            }],
            ..bucket("vault", "bvaultvaultvaultvaultvaul", Custody::Owner)
        },
    );
    assert_eq!(vault, VAULT_BUCKET, "the vault is the second bucket");
    xs3.script_replicas(
        vault,
        vec![replica(
            vault,
            lease(14, "provider-a"),
            ReplicaState::Voting,
            ReplicaMode::Sync,
        )],
    );
    xs3.script_keys(
        vault,
        vec![
            EpochKey {
                epoch: 1,
                key_check: vault_check(chain_id, 1).into(),
                previous: Vec::new().into(),
                previous_epoch: 0,
            },
            EpochKey {
                epoch: 2,
                key_check: vault_check(chain_id, 2).into(),
                previous: vec![2; 72].into(),
                previous_epoch: 1,
            },
        ],
        WrappedKeys {
            epoch: 2,
            wrapped_keys: vec![wrapped_key(0xa1), wrapped_key(0xb2)],
        },
    );

    let archive = xs3.script_bucket(
        "acme",
        Bucket {
            epoch: 1,
            term: 2,
            read_only_since: Some(Timestamp {
                seconds: ExampleWorld::ARCHIVE_READ_ONLY_SINCE,
                nanos: 0,
            }),
            ..bucket("archive", "boldoldoldoldoldoldoldold", Custody::Platform)
        },
    );
    xs3.script_replicas(
        archive,
        vec![Replica {
            retained_until: Some(Timestamp {
                seconds: ExampleWorld::ARCHIVE_READ_ONLY_SINCE + GRACE_SECONDS,
                nanos: 0,
            }),
            ..replica(
                archive,
                lease(13, "provider-a"),
                ReplicaState::Retained,
                ReplicaMode::Sync,
            )
        }],
    );
}

/// The providers of the world and what they bid: those of XS3 offer the capabilities of XS-13.
fn script_providers(market: &SubstituteMarket, xs3: &SubstituteXs3) {
    const XS3: [(&str, &str); 4] = [
        ("capabilities/aura/xs3", "true"),
        ("capabilities/storage/1/class", "xs3"),
        ("capabilities/storage/1/persistent", "true"),
        ("capabilities/aura/mesh", "true"),
    ];
    let bid = |price| ScriptedBid {
        price,
        window: Some(std::time::Duration::from_secs(7 * 24 * 60 * 60)),
        fraction: 0,
        after_blocks: Some(1),
    };

    for (label, price) in [("provider-a", 9), ("provider-b", 8), ("provider-c", 7)] {
        let provider = substitute_public_key(label).address();
        market.add_provider(&provider, &XS3);
        market.script_bid(&provider, bid(price));
        // Its XS3 server confirms a replica declared at its lease a block after the declaration.
        xs3.script_confirmation(&provider, Some(1));
    }
    let other = substitute_public_key("provider-d").address();
    market.add_provider(&other, &[("capabilities/aura/hosting", "true")]);
    market.script_bid(&other, bid(1));
}
