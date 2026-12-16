//! The `xs3` module of Aura on the substitute node, in memory, as stage Ł4a has it (xs3-spec,
//! "Wiadomości" and "Zapytania", XS-5, XS-6, XS-54 to XS-59; `aura-node-modules/xs3`, the
//! keeper on `main` after C7): the buckets of the identities of an organization, their keys and
//! their deposits, with the keeper's checks in the keeper's order and with its codes. The messages
//! are `MsgCreateBucket`, `MsgUpdateBucket`, `MsgDeleteBucket`, `MsgRotateBucketKey`,
//! `MsgAddWrappedKeys`, `MsgDeclareReplica` and `MsgSuspendReplica`, and the queries `Bucket`, `BucketByAddress`,
//! `BucketByRef`, `BucketByLease`, `Buckets`, `BucketsByIdentity`, `BucketsByOrganization`,
//! `OrganizationFunds`, `Replicas`, `ReplicasByProvider`, `EpochKey`, `EpochKeys`, `WrappedKeys`
//! and `Params`.
//!
//! What the module does that `x` sees:
//!
//! - a bucket is created by the hosting account of the organization of its identity (XS-59): the
//!   message is `MsgHostingExec`'s, and the node runs it there ([`crate::hosting::Hosted`]) with
//!   the hosting account as the signer. The deposit of the params leaves that account; the name
//!   is unique in the organization, whichever identity of it asks; a platform bucket starts at
//!   epoch 1, an owner bucket at epoch 0 with no key (XS-56); the `ref` is that of XS-68, from the
//!   chain id, the bytes of the transaction and the identifier, so the same message in another
//!   transaction makes another ref;
//! - the manager is the identity of the bucket, found by its active key; the organization's key is
//!   the active key of its top-level identity (XS-55): an owner rotation and the wrapped keys are
//!   signed by it, and ID-67 keeps them out of `x/authz` (the ante handler of the node, which
//!   reads the message's `owner_key`, `is_outside_authz`);
//! - a bucket is stale when its `control_epoch` is not the counter of its organization now
//!   (XS-57); the node refuses the `IDENTITY` takeover that raises the counter, so a test
//!   raises it ([`SubstituteAura::set_control_epoch`]);
//! - `MsgDeleteBucket` makes every replica LEARNING or VOTING leave (`leave`, XS-7, XS-10): at
//!   term 0 it disappears and its reserve goes back to the hosting account, above it is RETAINED
//!   until the grace period from the block ends. A bucket with no replica with data (a leader once
//!   and a replica left, `bucketHasData`) is destroyed at once: its deposit goes back to the
//!   hosting account, its name is free, and it is queued for the cleanup; any other is `deleted`
//!   until the end of the grace period of its last replica. The end of a block runs the retention
//!   (a replica RETAINED whose time has come is removed and its reserve goes to the provider of its
//!   lease, `destroyReady` destroys a bucket with a leader that is left without a replica) and then
//!   removes the epoch records and wrapped keys of the destroyed, at most 100 records a block in
//!   the order of the queue (`cleanUp`), so a bucket with more keys than that keeps the rest for
//!   the blocks after; the tombstone stays for the queries by identifier, ref and identity. The
//!   close of a lease of the market, by whatever means, runs the same `leave` (`OnLeaseClosed`).
//!   A bucket at term 0 has no leader to keep the data, so a test that wants a leader scripts the
//!   term ([`SubstituteXs3::script_settings`], [`SubstituteXs3::script_replicas`]);
//! - an identity holds what a bucket that is not a tombstone is (ID-35): `MsgDeleteIdentity`
//!   refuses it with `ErrIdentityHoldsObjects`.
//!
//! The substitute answers the module's non-nullable fields as the chain writes them: present and
//! empty (`retention`, `primary`, `leader`, `deposit`, the key records, the wrapped keys of an
//! owner bucket before its first key, `{epoch: 0, wrapped_keys: []}`).
//!
//! The replicas (xs3-spec 03-lancuch, XS-7 to XS-12, XS-15, XS-59, XS-75), as far as `x` sees them:
//!
//! - `MsgDeclareReplica` runs inside `MsgHostingExec` (ID-74), and the node runs the keeper's
//!   checks in the keeper's order: the bucket, the signer is the hosting account of the bucket's
//!   organization, the lease's owner is that account, the lease lasts and is not reclaiming, the
//!   group and the deployment's hash (XS-8, XS-12), a reclamation window of 7 days, a lease no
//!   other replica holds (a replica RETAINED of the bucket comes back), one replica of the bucket
//!   for each provider, and at most 8 replicas LEARNING or VOTING. The reserve, the lease's price
//!   times `grace_reserve_blocks` rounded up to a whole unit, goes from the hosting account to
//!   the account of the module ([`MODULE_ACCOUNT`]), and the replica is LEARNING;
//! - the XS3 server of the lease's provider learns the bucket and confirms the replica (the
//!   `MsgConfirmReplica` stub, [`SubstituteXs3::script_confirmation`]): the replica LEARNING of a
//!   lease that lasts is VOTING in the block that is the scripted number of blocks above the
//!   block that declared it, or never;
//! - `MsgUpdateBucket` sets a `primary` that is a replica of the bucket LEARNING or VOTING in
//!   the mode SYNC;
//! - `MsgSuspendReplica` (XS-23, `SuspendReplica` of the keeper) sets a replica VOTING back to
//!   LEARNING, keeping its `voting_since`, in the keeper's order: the bucket (not destroyed, not
//!   stale), the replica of the lease (`ErrReplicaNotFound`), its state (`ErrReplicaState` unless
//!   VOTING) and the signer, who is the manager. The replica's own provider, which the keeper lets
//!   suspend a replica when another leading replica stays, is not modelled, since `x` is never that
//!   signer. A suspension does not touch the leader, as in the keeper, so the replica that was
//!   suspended may stay the bucket's leader here, where the chain elects the next one at the end
//!   of the block; a bucket of a term that loses its last leading replica reads only from the
//!   block of the suspension (`settleReadOnly`), and the leader stays then on the chain too; the
//!   manager may
//!   suspend the last leading replica, so no `ErrNoLeadingReplica` arises. Its reserve and its
//!   lease do not move, and the substitute does not confirm the replica again by itself (the
//!   script of a provider confirms a replica once after its declaration, which the suspension forgets).
//!
//! Not modelled, and so a drift from the chain: the leader's election and the term (a bucket
//! stays at term 0 unless a test scripts a term, whose confirmation needs no certificate, and
//! the leader queue: the retention clears the leader of a replica it removes, and the read-only
//! state follows `settleReadOnly`, but nothing elects a leader, so after a suspension of the leader
//! the substitute keeps it as the leader and the term as they were, where the chain elects another
//! leading replica and raises the term), the certificate of a confirmation and the checks of `MsgConfirmReplica`
//! on the bucket (`existingBucket`), its `replaces` (the replica that is replaced leaves) and its
//! statuses; `MsgSetReplicaMode` and `MsgRemoveReplica`; the provider's own `MsgSuspendReplica`
//! and the leader queue that the keeper's suspension joins; the
//! refund address of a stale bucket (`refundAddress`: the substitute pays the hosting account, and
//! the deletion of a stale bucket is refused before); the counters of the keeper (`uncountDeleted`,
//! `lowerReserve`) and its events; `BlockedAddr` of a provider; the revival of a
//! deleted bucket by a declaration (XS-10); the canonical form of a lease (`Lease.Canonical()`),
//! which the substitute reads as it is given; `bme`'s `act_dest`, which on the chain lets a
//! reserve of `uact` go to the module's account; the retention queue's order for replicas with
//! equal times beyond (time, bucket, lease path), and its limit of 100 a block. A
//! test can script what the messages cannot make, for the reads of a router
//! ([`SubstituteXs3::script_bucket`], [`SubstituteXs3::script_keys`],
//! [`SubstituteXs3::script_replicas`]); `MsgUpdateParams`, which the governance module sends (a
//! test sets the params, [`SubstituteXs3::set_params`]); the events; the identifier limit of
//! 2^64 - 1; the counters 0x0B, 0x0D and 0x0F of the store, which the substitute reads from the
//! buckets themselves.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1::{Custody, IdentityStatus};
use aura_chain_sdk::aura::xs3::v1::{
    Bucket, BucketEntry, BucketFunds, EpochKey, ExpiryRule, LeaseId, MsgAddWrappedKeys,
    MsgAddWrappedKeysResponse, MsgCreateBucket, MsgCreateBucketResponse, MsgDeclareReplica,
    MsgDeclareReplicaResponse, MsgDeleteBucket, MsgDeleteBucketResponse, MsgRotateBucketKey,
    MsgRotateBucketKeyResponse, MsgSuspendReplica, MsgSuspendReplicaResponse, MsgUpdateBucket,
    MsgUpdateBucketResponse, OwnerEpochKey, Params, QueryBucketByAddressResponse,
    QueryBucketByLeaseResponse, QueryBucketByRefResponse, QueryBucketResponse,
    QueryBucketsByIdentityResponse, QueryBucketsByOrganizationResponse, QueryBucketsResponse,
    QueryEpochKeyResponse, QueryEpochKeysResponse, QueryOrganizationFundsResponse,
    QueryParamsResponse, QueryReplicasByProviderResponse, QueryReplicasResponse,
    QueryWrappedKeysResponse, Replica, ReplicaMode, ReplicaState, Retention, WrappedKey,
    WrappedKeys,
};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use pbjson_types::{Duration, Timestamp};
use sha2::{Digest, Sha256};
use x_core::Address;
use x_ports::chain::identity::{hosting_account, is_label, is_top_level_name};
use x_ports::chain::xs3 as chain;
use x_ports::clock::UnixTime;

use crate::aura::{DENOM, IDENTITY_DISABLED, IDENTITY_NOT_FOUND, Registry, SubstituteAura};
use crate::chain_node::{
    Bank, GrpcCode, NodeError, NodeRefusal, RestoreState, SDK_INVALID_ADDRESS, SDK_INVALID_REQUEST,
    SubstituteNode, paginate, sdk_address,
};
use crate::hosting::mount_message;
use crate::market::{ReplicaLease, SubstituteMarket};

/// An error of the `xs3` module, with the gRPC code `errors.go` registers it with.
const fn error(registered: x_ports::chain::RegisteredError, grpc: GrpcCode) -> NodeError {
    NodeError { registered, grpc }
}

pub const BUCKET_NOT_FOUND: NodeError = error(chain::BUCKET_NOT_FOUND, GrpcCode::NotFound);
pub const BUCKET_NAME_TAKEN: NodeError = error(chain::BUCKET_NAME_TAKEN, GrpcCode::AlreadyExists);
pub const INVALID_BUCKET: NodeError = error(chain::INVALID_BUCKET, GrpcCode::InvalidArgument);
pub const ADDRESS_TOO_LONG: NodeError = error(chain::ADDRESS_TOO_LONG, GrpcCode::InvalidArgument);
pub const BUCKET_DESTROYED: NodeError =
    error(chain::BUCKET_DESTROYED, GrpcCode::FailedPrecondition);
pub const BUCKET_DELETED: NodeError = error(chain::BUCKET_DELETED, GrpcCode::FailedPrecondition);
pub const REPLICA_NOT_FOUND: NodeError = error(chain::REPLICA_NOT_FOUND, GrpcCode::NotFound);
pub const REPLICA_STATE: NodeError = error(chain::REPLICA_STATE, GrpcCode::FailedPrecondition);
pub const LEASE_TAKEN: NodeError = error(chain::LEASE_TAKEN, GrpcCode::AlreadyExists);
pub const PROVIDER_HAS_REPLICA: NodeError =
    error(chain::PROVIDER_HAS_REPLICA, GrpcCode::FailedPrecondition);
pub const NOT_REPLICA_DEPLOYMENT: NodeError =
    error(chain::NOT_REPLICA_DEPLOYMENT, GrpcCode::FailedPrecondition);
pub const RECLAMATION_TOO_SHORT: NodeError =
    error(chain::RECLAMATION_TOO_SHORT, GrpcCode::FailedPrecondition);
pub const LEASE_CLOSED: NodeError = error(chain::LEASE_CLOSED, GrpcCode::FailedPrecondition);
pub const TOO_MANY_REPLICAS: NodeError =
    error(chain::TOO_MANY_REPLICAS, GrpcCode::ResourceExhausted);
pub const LEASE_RECLAIMING: NodeError =
    error(chain::LEASE_RECLAIMING, GrpcCode::FailedPrecondition);
pub const REPLICA_MODE: NodeError = error(chain::REPLICA_MODE, GrpcCode::FailedPrecondition);
pub const NO_LEADING_REPLICA: NodeError =
    error(chain::NO_LEADING_REPLICA, GrpcCode::FailedPrecondition);
pub const EPOCH_MISMATCH: NodeError = error(chain::EPOCH_MISMATCH, GrpcCode::FailedPrecondition);
pub const NOT_ALLOWED: NodeError = error(chain::NOT_ALLOWED, GrpcCode::PermissionDenied);
pub const INVALID_OWNER_KEY: NodeError = error(chain::INVALID_OWNER_KEY, GrpcCode::InvalidArgument);
pub const TOO_MANY_RECIPIENTS: NodeError =
    error(chain::TOO_MANY_RECIPIENTS, GrpcCode::ResourceExhausted);
pub const CUSTODY_MISMATCH: NodeError =
    error(chain::CUSTODY_MISMATCH, GrpcCode::FailedPrecondition);
pub const BUCKET_STALE: NodeError = error(chain::BUCKET_STALE, GrpcCode::FailedPrecondition);
pub const BUCKET_REF_TAKEN: NodeError = error(chain::BUCKET_REF_TAKEN, GrpcCode::AlreadyExists);
pub const EPOCH_KEY_NOT_FOUND: NodeError = error(chain::EPOCH_KEY_NOT_FOUND, GrpcCode::NotFound);

/// The limits of `buckets.go` and `ownerkeys.go` of the SDK.
const MAX_NONCURRENT_VERSIONS: u32 = 10_000;
const MAX_NONCURRENT_DAYS: u32 = 3650;
/// The count and the byte bound of a prefix in each of the three fields, as the keeper has them.
/// The substitute plays the chain and keeps its own check, tested against the vectors of
/// `xs3-format` (X-5, R-3).
const APPEND_ONLY_MOST: usize = 16;
const APPEND_ONLY_PREFIX_MOST: usize = 1024;
const EXPIRY_MOST: usize = 16;
const EXPIRY_PREFIX_MOST: usize = 1024;
const NOTIFICATION_MOST: usize = 16;
/// `KEY_MAX` less the `.xs3-events` suffix of 11 bytes.
const NOTIFICATION_PREFIX_MOST: usize = 1013;
const MIN_EXPIRY_DAYS: u32 = 1;
const MAX_EXPIRY_DAYS: u32 = 3650;
const MIN_COPIES: u32 = 1;
const MAX_COPIES: u32 = 2;
/// `MaxActiveReplicas` and `MaxReplicas` (XS-9).
const MAX_ACTIVE_REPLICAS: usize = 8;
const MAX_REPLICAS: usize = 32;
/// The shortest reclamation window of the lease of a replica (XS-9): 7 days.
const MIN_RECLAMATION_WINDOW: std::time::Duration =
    std::time::Duration::from_secs(7 * 24 * 60 * 60);
/// The largest volume of a replica, 32 TiB (`MaxReplicaVolumeBytes`).
const MAX_REPLICA_VOLUME_BYTES: u64 = 32 << 40;
/// The account of the module: the first 20 bytes of SHA-256 of `xs3` (`ModuleName`) in bech32
/// with the prefix `aura`, which a reserve is paid to (`SendCoinsFromAccountToModule`, XS-15).
pub const MODULE_ACCOUNT: &str = "aura14x272j6nkyuc0mnuuafyq5v6nydpv278l95u65";
/// The atoms of a `DecCoin`: 18 places.
const ATOMS: u128 = 1_000_000_000_000_000_000;
const REPLICA_DOMAIN: &[u8] = b"aura/xs3/replica/v1";
const KEY_CHECK_SIZE: usize = 32;
const PREVIOUS_SIZE: usize = 72;
const WRAPPED_KEY_ENC_SIZE: usize = 32;
const WRAPPED_KEY_CIPHERTEXT_SIZE: usize = 48;
const WRAPPED_KEY_TAG_SIZE: usize = 16;
/// `MaxMaxRecipients`: the most `max_recipients` may be, and the most wrapped keys one message
/// carries.
const MAX_MAX_RECIPIENTS: usize = 1024;

/// The prefix of a ref: the letter `b`.
const REF_PREFIX: char = 'b';

/// The longest address of a bucket, as long as the name of an S3 bucket (XS-5): the chain's own
/// limit, written here as the keeper writes it.
const MAX_ADDRESS_LENGTH: usize = 63;

/// The length of a ref: the letter `b` and 24 characters (XS-68).
const REF_LENGTH: usize = 25;
/// The domain of the hash a ref comes from (`refDomain`).
const REF_DOMAIN: &[u8] = b"aura/xs3/bucket-ref/v1";

/// The params of the genesis the localnet starts with, `DefaultParams` of the SDK: a deposit of
/// 1 AKT, a grace period of 30 days, 432000 blocks of grace reserve, 256 recipients.
pub fn default_params() -> Params {
    Params {
        bucket_deposit: Some(ChainCoin {
            denom: DENOM.to_owned(),
            amount: "1000000".to_owned(),
        }),
        grace_period: Some(Duration {
            seconds: 30 * 24 * 60 * 60,
            nanos: 0,
        }),
        grace_reserve_blocks: 432_000,
        max_recipients: 256,
    }
}

/// The ref of the bucket `bucket_id` created by the transaction `tx_bytes` on `chain_id`
/// (`BucketRef` of the SDK, XS-68): the letter `b` and the first 24 characters of the lowercase
/// base32 of a SHA-256 over the domain, the length and the text of the chain id, the SHA-256 of
/// the transaction and the identifier.
pub fn bucket_ref(chain_id: &str, tx_bytes: &[u8], bucket_id: u64) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    assert!(
        chain_id.len() <= 255,
        "a chain id of {} bytes",
        chain_id.len()
    );

    let mut hash = Sha256::new();
    hash.update(REF_DOMAIN);
    hash.update([(chain_id.len() & 0xff) as u8]);
    hash.update(chain_id.as_bytes());
    hash.update(Sha256::digest(tx_bytes));
    hash.update(bucket_id.to_be_bytes());
    let digest = hash.finalize();

    let mut encoded = String::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in digest {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            encoded.push(char::from(ALPHABET[((buffer >> bits) & 31) as usize]));
        }
    }

    format!("{REF_PREFIX}{}", &encoded[..REF_LENGTH - 1])
}

/// The state of the module.
#[derive(Clone)]
struct State {
    params: Params,
    /// The identifier the next bucket gets.
    next_id: u64,
    buckets: BTreeMap<u64, Bucket>,
    /// The names of the buckets that are not tombstones, by organization (`0x03`).
    names: BTreeMap<(u64, String), u64>,
    refs: BTreeMap<String, u64>,
    epoch_keys: BTreeMap<(u64, u64), EpochKey>,
    wrapped_keys: BTreeMap<u64, WrappedKeys>,
    /// The replicas of each bucket: those `MsgDeclareReplica` made and those a test scripted
    /// ([`SubstituteXs3::script_replicas`]).
    replicas: BTreeMap<u64, Vec<Replica>>,
    /// The buckets of an identity, tombstones included (`0x10`).
    by_identity: BTreeSet<(u64, u64)>,
    /// The destroyed buckets whose keys the `EndBlocker` has still to remove (`0x0A`).
    cleanup: BTreeSet<u64>,
    /// When the provider's server confirms a replica declared at its lease
    /// ([`SubstituteXs3::script_confirmation`]), by the provider's address.
    confirmations: BTreeMap<String, Option<u64>>,
    /// The height of the block that declared each replica a message declared, by bucket and
    /// lease path: only these replicas are confirmed by a script.
    declared_at: BTreeMap<(u64, String), u64>,
}

impl State {
    fn new() -> Self {
        Self {
            params: default_params(),
            next_id: 1,
            buckets: BTreeMap::new(),
            names: BTreeMap::new(),
            refs: BTreeMap::new(),
            epoch_keys: BTreeMap::new(),
            wrapped_keys: BTreeMap::new(),
            replicas: BTreeMap::new(),
            by_identity: BTreeSet::new(),
            cleanup: BTreeSet::new(),
            confirmations: BTreeMap::new(),
            declared_at: BTreeMap::new(),
        }
    }
}

/// The module with what it reads of the identities.
#[derive(Clone)]
struct Module {
    state: Rc<RefCell<State>>,
    registry: Rc<RefCell<Registry>>,
    /// The leases of `x/market`, which the keeper reads through `LeaseKeeper`.
    market: SubstituteMarket,
}

/// The `xs3` module, mounted on one node.
#[derive(Clone)]
pub struct SubstituteXs3 {
    module: Module,
}

impl SubstituteXs3 {
    /// The module with no bucket, answering on `node`, reading the identities of `aura` and the
    /// leases of `market`. Its `MsgCreateBucket` and `MsgDeclareReplica` run inside a
    /// `MsgHostingExec` as well, and an identity with a bucket is not deleted.
    pub fn mount_on(
        node: &SubstituteNode,
        aura: &SubstituteAura,
        market: &SubstituteMarket,
    ) -> Self {
        let xs3 = Self {
            module: Module {
                state: Rc::new(RefCell::new(State::new())),
                registry: aura.registry(),
                market: market.clone(),
            },
        };

        let state = xs3.module.state.clone();
        node.keep_module_state(move || -> RestoreState {
            let saved = state.borrow().clone();
            let state = state.clone();

            Box::new(move || *state.borrow_mut() = saved)
        });
        // The `EndBlocker`'s steps in the keeper's order: the retention of the replicas that left
        // (step 2) and the buckets left without a replica of data (step 3), then the cleanup of the
        // keys of the destroyed (step 4).
        let module = xs3.module.clone();
        node.on_end_block(move |_height, bank| module.retention_due(bank));
        let state = xs3.module.state.clone();
        node.on_end_block(move |_height, _bank| clean_up(&mut state.borrow_mut(), 100));
        // The XS3 servers of the providers learn the replicas declared at their leases and
        // confirm them, as the script of each says.
        let module = xs3.module.clone();
        node.on_end_block(move |height, _bank| module.confirm_due(height));
        let module = xs3.module.clone();
        node.commit_blocks_while(move |height| module.confirmation_waits(height));
        // The payment hook of the application: a closed lease takes its replica out of the bucket.
        let module = xs3.module.clone();
        market.on_lease_closed(move |bank, lease| module.on_lease_closed(bank, lease));
        xs3.mount_queries(node);
        xs3.mount_messages(node, aura);

        let state = xs3.module.state.clone();
        aura.add_holder(move |identity_id, control_epoch| {
            state.borrow().buckets.values().any(|bucket| {
                bucket.identity_id == identity_id
                    && !bucket.destroyed
                    && bucket.control_epoch == control_epoch
            })
        });

        xs3
    }

    /// Sets the params, as a governance proposal's `MsgUpdateParams` does.
    ///
    /// # Panics
    ///
    /// When the params are none of the module's (`Params.Validate`).
    pub fn set_params(&self, params: Params) {
        if let Err(refusal) = validate_params(&params) {
            panic!("params that the module refuses: {}", refusal.text());
        }
        self.module.state.borrow_mut().params = params;
    }

    /// The bucket `id`, a tombstone included.
    pub fn bucket(&self, id: u64) -> Option<Bucket> {
        self.module.state.borrow().buckets.get(&id).cloned()
    }

    /// Puts `bucket` of the identity `identity` in the state as it is, with the next identifier,
    /// which it returns: the fields a message of the module would set (`term`, the leader, the
    /// state) stay as given. The identity's `control_epoch` is the counter of its organization
    /// now; the deposit is not taken from anywhere. Scripting only: no message of the module
    /// makes a bucket that has a leader, a term or a replica yet.
    ///
    /// # Panics
    ///
    /// When the identity does not exist, the name is taken in its organization, or the ref is
    /// none of XS-68 (the letter `b` and 24 characters `a-z` and `2-7`) or is taken.
    pub fn script_bucket(&self, identity: &str, mut bucket: Bucket) -> u64 {
        let registry = self.module.registry.borrow();
        let owner = registry
            .identity_by_name(identity)
            .unwrap_or_else(|| panic!("the identity {identity} does not exist"));
        let organization = registry
            .organization_of(owner)
            .unwrap_or_else(|| panic!("the identity {identity} has no organization"));
        let mut state = self.module.state.borrow_mut();

        if let Err(refusal) = validate_ref(&bucket.r#ref) {
            panic!("a scripted bucket needs a ref of XS-68: {refusal:?}");
        }
        assert!(
            !state.refs.contains_key(&bucket.r#ref),
            "the ref {} is taken",
            bucket.r#ref
        );
        let name = (organization.id, bucket.name.clone());
        if !bucket.destroyed {
            assert!(
                !state.names.contains_key(&name),
                "the name {} is taken in {}",
                bucket.name,
                organization.name
            );
        }
        bucket.id = state.next_id;
        bucket.identity_id = owner.id;
        bucket.control_epoch = registry.control_epoch_of(owner);
        state.next_id += 1;
        if !bucket.destroyed {
            state.names.insert(name, bucket.id);
        }
        state.refs.insert(bucket.r#ref.clone(), bucket.id);
        state.by_identity.insert((owner.id, bucket.id));
        let id = bucket.id;
        state.buckets.insert(id, bucket);

        id
    }

    /// Sets the records of the epochs and the wrapped keys of the current epoch of the owner
    /// bucket `bucket_id`, as its rotations left them. Scripting only.
    ///
    /// # Panics
    ///
    /// When the bucket does not exist.
    pub fn script_keys(&self, bucket_id: u64, epoch_keys: Vec<EpochKey>, wrapped: WrappedKeys) {
        let mut state = self.module.state.borrow_mut();
        assert!(
            state.buckets.contains_key(&bucket_id),
            "no bucket {bucket_id}"
        );
        for record in epoch_keys {
            state.epoch_keys.insert((bucket_id, record.epoch), record);
        }
        state.wrapped_keys.insert(bucket_id, wrapped);
    }

    /// Makes the XS3 server of `provider` confirm a replica declared at its lease `after_blocks`
    /// blocks after the declaration (`MsgConfirmReplica`), or never (`None`). The chain cannot
    /// confirm a replica in the block that declares it, so 0 is taken as 1, as a scripted bid's
    /// 0 blocks after its order is.
    pub fn script_confirmation(&self, provider: &Address, after_blocks: Option<u64>) {
        self.module.state.borrow_mut().confirmations.insert(
            provider.to_string(),
            after_blocks.map(|blocks| blocks.max(1)),
        );
    }

    /// Changes the bucket `bucket_id` with `change`, as a manager's `MsgUpdateBucket` would have
    /// made its settings (retention, prefixes, expiry rules) between two steps of a router.
    /// Scripting only: nothing is checked, so what `change` leaves is what the chain holds.
    ///
    /// # Panics
    ///
    /// When the bucket does not exist.
    pub fn script_settings(&self, bucket_id: u64, change: impl FnOnce(&mut Bucket)) {
        let mut state = self.module.state.borrow_mut();
        change(
            state
                .buckets
                .get_mut(&bucket_id)
                .unwrap_or_else(|| panic!("no bucket {bucket_id}")),
        );
    }

    /// Sets the replicas of the bucket `bucket_id`, in the order the query answers them, in place
    /// of the ones it has. Scripting only, for what the messages do not make: a replica RETAINED,
    /// one in the mode ASYNC, one of a bucket with a leader.
    ///
    /// # Panics
    ///
    /// When the bucket does not exist.
    pub fn script_replicas(&self, bucket_id: u64, replicas: Vec<Replica>) {
        let mut state = self.module.state.borrow_mut();
        assert!(
            state.buckets.contains_key(&bucket_id),
            "no bucket {bucket_id}"
        );
        state.replicas.insert(bucket_id, replicas);
    }

    fn mount_queries(&self, node: &SubstituteNode) {
        let module = self.module.clone();
        node.answer_query(chain::PARAMS, move |_request| {
            Ok(QueryParamsResponse {
                params: Some(module.state.borrow().params.clone()),
            })
        });

        let module = self.module.clone();
        node.answer_query(chain::BUCKET, move |request| {
            let bucket = module.bucket(request.bucket_id)?;
            let stale = module.is_stale(&bucket);

            Ok(QueryBucketResponse {
                bucket: Some(bucket),
                stale,
            })
        });

        // The address resolves the name of the organization through the identity module. A name
        // of no organization and a name of no bucket are the same `bucket not found`.
        let module = self.module.clone();
        node.answer_query(chain::BUCKET_BY_ADDRESS, move |request| {
            let (name, organization_name) = split_address(&request.address)?;
            let not_found = || BUCKET_NOT_FOUND.wrap(format!("address {}", request.address));
            let organization_id = module
                .registry
                .borrow()
                .identity_by_name(organization_name)
                .map(|organization| organization.id)
                .ok_or_else(not_found)?;
            let id = module
                .state
                .borrow()
                .names
                .get(&(organization_id, name.to_owned()))
                .copied()
                .ok_or_else(not_found)?;
            let bucket = module.bucket(id)?;
            let stale = module.is_stale(&bucket);

            Ok(QueryBucketByAddressResponse {
                bucket: Some(bucket),
                stale,
            })
        });

        let module = self.module.clone();
        node.answer_query(chain::BUCKET_BY_REF, move |request| {
            validate_ref(&request.r#ref)?;
            let id = module
                .state
                .borrow()
                .refs
                .get(&request.r#ref)
                .copied()
                .ok_or_else(|| BUCKET_NOT_FOUND.wrap(format!("ref {}", request.r#ref)))?;
            let bucket = module.bucket(id)?;
            let stale = module.is_stale(&bucket);

            Ok(QueryBucketByRefResponse {
                bucket: Some(bucket),
                stale,
            })
        });

        // The bucket of the replica of a lease, never a tombstone.
        let module = self.module.clone();
        node.answer_query(chain::BUCKET_BY_LEASE, move |request| {
            let lease = request.lease.unwrap_or_default();
            validate_lease(&lease).map_err(NodeRefusal::input_error)?;
            let not_found = || REPLICA_NOT_FOUND.wrap(format!("lease {}", lease_path(&lease)));
            let id = module.bucket_of_lease(&lease).ok_or_else(not_found)?;
            let bucket = module.bucket(id)?;
            if bucket.destroyed {
                return Err(not_found());
            }
            let stale = module.is_stale(&bucket);

            Ok(QueryBucketByLeaseResponse {
                bucket: Some(bucket),
                stale,
            })
        });

        let module = self.module.clone();
        node.answer_query(chain::BUCKETS, move |request| {
            let entries = module.entries(|_| true);
            let (entries, page) = paginate(&entries, request.pagination.as_ref())?;

            Ok(QueryBucketsResponse {
                entries,
                pagination: Some(page),
            })
        });

        let module = self.module.clone();
        node.answer_query(chain::BUCKETS_BY_IDENTITY, move |request| {
            let entries = module.entries(|bucket| bucket.identity_id == request.identity_id);
            let (entries, page) = paginate(&entries, request.pagination.as_ref())?;

            Ok(QueryBucketsByIdentityResponse {
                entries,
                pagination: Some(page),
            })
        });

        // The index of the names holds exactly the buckets that are not tombstones, and walks
        // them by name.
        let module = self.module.clone();
        node.answer_query(chain::BUCKETS_BY_ORGANIZATION, move |request| {
            let state = module.state.borrow();
            let ids: Vec<u64> = state
                .names
                .range((request.organization_id, String::new())..)
                .take_while(|((organization_id, _), _)| *organization_id == request.organization_id)
                .map(|(_, id)| *id)
                .collect();
            drop(state);
            let entries: Vec<BucketEntry> = ids
                .into_iter()
                .filter_map(|id| module.state.borrow().buckets.get(&id).cloned())
                .map(|bucket| module.entry(bucket))
                .collect();
            let (entries, page) = paginate(&entries, request.pagination.as_ref())?;

            Ok(QueryBucketsByOrganizationResponse {
                entries,
                pagination: Some(page),
            })
        });

        let module = self.module.clone();
        node.answer_query(chain::ORGANIZATION_FUNDS, move |request| {
            let funds = module.funds(request.organization_id)?;

            Ok(QueryOrganizationFundsResponse { funds: Some(funds) })
        });

        let module = self.module.clone();
        node.answer_query(chain::EPOCH_KEY, move |request| {
            module.owner_bucket(request.bucket_id)?;
            let record = module
                .state
                .borrow()
                .epoch_keys
                .get(&(request.bucket_id, request.epoch))
                .cloned()
                .ok_or_else(|| {
                    EPOCH_KEY_NOT_FOUND.wrap(format!(
                        "epoch {} of bucket {}",
                        request.epoch, request.bucket_id
                    ))
                })?;

            Ok(QueryEpochKeyResponse {
                epoch_key: Some(record),
            })
        });

        let module = self.module.clone();
        node.answer_query(chain::EPOCH_KEYS, move |request| {
            module.owner_bucket(request.bucket_id)?;
            let records: Vec<EpochKey> = module
                .state
                .borrow()
                .epoch_keys
                .range((request.bucket_id, 0)..=(request.bucket_id, u64::MAX))
                .map(|(_, record)| record.clone())
                .collect();
            let (epoch_keys, page) = paginate(&records, request.pagination.as_ref())?;

            Ok(QueryEpochKeysResponse {
                epoch_keys,
                pagination: Some(page),
            })
        });

        // Before the first key the answer is `{epoch: 0, wrapped_keys: []}`, never null.
        let module = self.module.clone();
        node.answer_query(chain::WRAPPED_KEYS, move |request| {
            module.owner_bucket(request.bucket_id)?;
            let keys = module
                .state
                .borrow()
                .wrapped_keys
                .get(&request.bucket_id)
                .cloned()
                .unwrap_or_default();

            Ok(QueryWrappedKeysResponse {
                wrapped_keys: Some(keys),
            })
        });

        // A bucket that exists, a tombstone included, has the replicas a test scripted, none
        // otherwise.
        let module = self.module.clone();
        node.answer_query(chain::REPLICAS, move |request| {
            module.bucket(request.bucket_id)?;
            let replicas = module
                .state
                .borrow()
                .replicas
                .get(&request.bucket_id)
                .cloned()
                .unwrap_or_default();

            Ok(QueryReplicasResponse { replicas })
        });

        let module = self.module.clone();
        node.answer_query(chain::REPLICAS_BY_PROVIDER, move |request| {
            sdk_address(&request.provider).map_err(|reason| {
                SDK_INVALID_ADDRESS
                    .wrap(format!("provider: {reason}"))
                    .input_error()
            })?;
            let replicas: Vec<Replica> = module
                .state
                .borrow()
                .replicas
                .values()
                .flatten()
                .filter(|replica| {
                    replica
                        .lease
                        .as_ref()
                        .is_some_and(|lease| lease.provider == request.provider)
                })
                .cloned()
                .collect();
            let (replicas, page) = paginate(&replicas, request.pagination.as_ref())?;

            Ok(QueryReplicasByProviderResponse {
                replicas,
                pagination: Some(page),
            })
        });
    }

    fn mount_messages(&self, node: &SubstituteNode, aura: &SubstituteAura) {
        let module = &self.module;
        // The messages of the hosting account, `MsgCreateBucket` and `MsgDeclareReplica` (XS-59,
        // ID-74): the account signs nothing itself, so only `MsgHostingExec` reaches them.
        mount_message(
            node,
            Some(aura.hosted()),
            module,
            |message: &MsgCreateBucket| message.signer.clone(),
            validate_create_bucket,
            Module::create_bucket,
        );
        mount_message(
            node,
            Some(aura.hosted()),
            module,
            |message: &MsgDeclareReplica| message.signer.clone(),
            validate_declare_replica,
            Module::declare_replica,
        );
        mount_message(
            node,
            None,
            module,
            |message: &MsgUpdateBucket| message.signer.clone(),
            validate_update_bucket,
            Module::update_bucket,
        );
        mount_message(
            node,
            None,
            module,
            |message: &MsgSuspendReplica| message.signer.clone(),
            validate_suspend_replica,
            Module::suspend_replica,
        );
        mount_message(
            node,
            None,
            module,
            |message: &MsgDeleteBucket| message.signer.clone(),
            |message| validate_signer(&message.signer),
            Module::delete_bucket,
        );
        mount_message(
            node,
            None,
            module,
            |message: &MsgRotateBucketKey| message.signer.clone(),
            validate_rotate_bucket_key,
            Module::rotate_bucket_key,
        );
        mount_message(
            node,
            None,
            module,
            |message: &MsgAddWrappedKeys| message.signer.clone(),
            validate_add_wrapped_keys,
            Module::add_wrapped_keys,
        );
    }
}

impl Module {
    /// The bucket `id`, a tombstone included, or `ErrBucketNotFound` (`Bucket`).
    fn bucket(&self, id: u64) -> Result<Bucket, NodeRefusal> {
        self.state
            .borrow()
            .buckets
            .get(&id)
            .cloned()
            .ok_or_else(|| BUCKET_NOT_FOUND.wrap(format!("bucket {id}")))
    }

    /// Whether `bucket` belongs to the seller of its organization after a takeover in the
    /// `IDENTITY` mode: its `control_epoch` is not the counter of the organization now (XS-57).
    fn is_stale(&self, bucket: &Bucket) -> bool {
        let registry = self.registry.borrow();

        registry
            .identity_by_id(bucket.identity_id)
            .is_none_or(|identity| registry.control_epoch_of(identity) != bucket.control_epoch)
    }

    fn entry(&self, bucket: Bucket) -> BucketEntry {
        let stale = self.is_stale(&bucket);

        BucketEntry {
            bucket: Some(bucket),
            stale,
        }
    }

    /// The entries of the buckets `wanted` says, in the order of the identifiers.
    fn entries(&self, wanted: impl Fn(&Bucket) -> bool) -> Vec<BucketEntry> {
        let buckets: Vec<Bucket> = self
            .state
            .borrow()
            .buckets
            .values()
            .filter(|bucket| wanted(bucket))
            .cloned()
            .collect();

        buckets
            .into_iter()
            .map(|bucket| self.entry(bucket))
            .collect()
    }

    /// The deposits of the buckets of the organization `organization_id` that are not tombstones,
    /// under its counter now (`OrganizationFunds`): `ErrIdentityNotFound` for an identity that
    /// does not exist. The reserves are those of the replicas the messages made or a test scripted.
    fn funds(&self, organization_id: u64) -> Result<BucketFunds, NodeRefusal> {
        let registry = self.registry.borrow();
        let identity = registry
            .identity_by_id(organization_id)
            .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("identity {organization_id}")))?;
        let epoch = registry.control_epoch_of(identity);

        let mut deposits: BTreeMap<String, u128> = BTreeMap::new();
        let mut reserves: BTreeMap<String, u128> = BTreeMap::new();
        let state = self.state.borrow();
        for bucket in state.buckets.values() {
            let in_organization = registry
                .identity_by_id(bucket.identity_id)
                .and_then(|owner| registry.organization_of(owner))
                .is_some_and(|organization| organization.id == organization_id);
            if !in_organization || bucket.destroyed || bucket.control_epoch != epoch {
                continue;
            }
            if let Some(deposit) = &bucket.deposit {
                let amount = deposit.amount.parse::<u128>().unwrap_or(0);
                if amount > 0 {
                    *deposits.entry(deposit.denom.clone()).or_default() += amount;
                }
            }
            for replica in state.replicas.get(&bucket.id).into_iter().flatten() {
                if let Some(reserve) = &replica.reserve {
                    let amount = reserve.amount.parse::<u128>().unwrap_or(0);
                    if amount > 0 {
                        *reserves.entry(reserve.denom.clone()).or_default() += amount;
                    }
                }
            }
        }
        let coins = |sums: BTreeMap<String, u128>| -> Vec<ChainCoin> {
            sums.into_iter()
                .map(|(denom, amount)| ChainCoin {
                    denom,
                    amount: amount.to_string(),
                })
                .collect()
        };

        Ok(BucketFunds {
            deposits: coins(deposits),
            reserves: coins(reserves),
        })
    }

    /// The bucket `id` for a query of keys: it exists, a tombstone included, and has custody
    /// `owner`, otherwise `ErrCustodyMismatch` (`checkOwnerBucket`, XS-54).
    fn owner_bucket(&self, id: u64) -> Result<Bucket, NodeRefusal> {
        let bucket = self.bucket(id)?;
        if bucket.custody != Custody::Owner as i32 {
            return Err(CUSTODY_MISMATCH.wrap(format!(
                "bucket {id} has custody {}",
                custody_name(bucket.custody)
            )));
        }

        Ok(bucket)
    }

    /// The condition "bucket exists" of the spec (XS-57, `existingBucket`): the record is there,
    /// it is not a tombstone and its `control_epoch` is the counter of its organization.
    fn existing_bucket(&self, id: u64) -> Result<Bucket, NodeRefusal> {
        let bucket = self.bucket(id)?;
        if bucket.destroyed {
            return Err(BUCKET_DESTROYED.wrap(format!("bucket {id}")));
        }
        if self.is_stale(&bucket) {
            return Err(BUCKET_STALE.wrap(format!("bucket {id}")));
        }

        Ok(bucket)
    }

    /// The condition "the signer is the manager": the signer is the active key of an enabled
    /// identity (the identity module's errors, unwrapped) and it is the bucket's (`ErrNotAllowed`).
    fn check_manager(&self, bucket: &Bucket, signer: &Address) -> Result<(), NodeRefusal> {
        let registry = self.registry.borrow();
        let identity = registry.identity_by_active_key(signer.as_str())?;
        if identity.id != bucket.identity_id {
            return Err(NOT_ALLOWED.wrap(format!("{signer} does not manage bucket {}", bucket.id)));
        }

        Ok(())
    }

    /// The condition "the signer is the key of the organization": the active key of the top-level
    /// identity of the bucket's namespace (`ErrNotAllowed`, XS-55).
    fn check_organization_key(&self, bucket: &Bucket, signer: &Address) -> Result<(), NodeRefusal> {
        let registry = self.registry.borrow();
        let organization = registry
            .identity_by_id(bucket.identity_id)
            .and_then(|identity| registry.organization_of(identity))
            .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("identity {}", bucket.identity_id)))?;
        if organization.active_key.is_empty() || organization.active_key != signer.as_str() {
            return Err(NOT_ALLOWED.wrap(format!(
                "{signer} is not the active key of the organization of bucket {}",
                bucket.id
            )));
        }

        Ok(())
    }

    /// `CreateBucket`: a bucket of an identity of the organization of the hosting account that
    /// signs, which pays the deposit (XS-5, XS-6, XS-30, XS-56, XS-59).
    fn create_bucket(
        &self,
        signer: &Address,
        bank: &Bank<'_>,
        message: MsgCreateBucket,
    ) -> Result<MsgCreateBucketResponse, NodeRefusal> {
        let registry = self.registry.borrow();
        let identity = registry
            .identity_by_id(message.identity_id)
            .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("identity {}", message.identity_id)))?;
        match identity.status {
            status if status == IdentityStatus::Deleted as i32 => {
                return Err(
                    IDENTITY_NOT_FOUND.wrap(format!("identity {} is a tombstone", identity.id))
                );
            }
            status if status == IdentityStatus::Disabled as i32 => {
                return Err(IDENTITY_DISABLED.wrap(format!("identity {}", identity.id)));
            }
            _ => {}
        }

        let organization = registry
            .organization_of(identity)
            .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("identity {}", identity.owner_id)))?;
        let hosting = hosting_account(organization.id);
        if signer != &hosting {
            return Err(NOT_ALLOWED.wrap(format!(
                "{signer} is not the hosting account of organization {}",
                organization.id
            )));
        }

        let address = format!("{}.{}", message.name, organization.name);
        if address.len() > MAX_ADDRESS_LENGTH {
            return Err(ADDRESS_TOO_LONG.wrap(format!(
                "{address} has {} characters; S3 allows {MAX_ADDRESS_LENGTH}",
                address.len()
            )));
        }

        let mut state = self.state.borrow_mut();
        if state
            .names
            .contains_key(&(organization.id, message.name.clone()))
        {
            return Err(BUCKET_NAME_TAKEN.wrap(format!(
                "{} in organization {}",
                message.name, organization.id
            )));
        }

        let id = state.next_id;
        if id == u64::MAX {
            return Err(SDK_INVALID_REQUEST.wrap(format!("identifiers are exhausted at {id}")));
        }

        let deposit = state.params.bucket_deposit.clone().unwrap_or_default();
        let amount = deposit.amount.parse::<u128>().unwrap_or(0);
        if amount > 0 {
            bank.take(&hosting, &deposit.denom, amount)?;
        }

        // The ref comes after the deposit, as in the spec: a message that cannot pay reports the
        // bank's error first.
        let control_epoch = registry.control_epoch_of(identity);
        let r#ref = bucket_ref(&bank.chain_id(), &bank.tx_bytes(), id);
        if state.refs.contains_key(&r#ref) {
            return Err(BUCKET_REF_TAKEN.wrap(r#ref));
        }

        let custody = message.custody;
        let bucket = Bucket {
            id,
            r#ref: r#ref.clone(),
            identity_id: identity.id,
            name: message.name.clone(),
            custody,
            require_tee: message.require_tee.unwrap_or_default(),
            control_epoch,
            retention: Some(message.retention.unwrap_or_default()),
            min_copies: message.min_copies,
            append_only_prefixes: message.append_only_prefixes,
            expiry: message.expiry,
            notification_prefixes: message.notification_prefixes,
            // A platform bucket starts at epoch 1; an owner bucket has no key until its first
            // rotation (XS-56).
            epoch: u64::from(custody == Custody::Platform as i32),
            primary: Some(LeaseId::default()),
            leader: Some(LeaseId::default()),
            deposit: Some(deposit),
            ..Default::default()
        };

        state.next_id = id + 1;
        state
            .names
            .insert((organization.id, bucket.name.clone()), id);
        state.refs.insert(r#ref, id);
        state.by_identity.insert((bucket.identity_id, id));
        state.buckets.insert(id, bucket);

        Ok(MsgCreateBucketResponse { bucket_id: id })
    }

    /// `UpdateBucket`: the settings the manager may replace (XS-6, XS-36, XS-75, XS-79, XS-81,
    /// XS-84). A `primary` is empty or a replica of the bucket LEARNING or VOTING in the mode
    /// SYNC, and `min_copies` stays or changes only while the bucket is not read-only and still
    /// has a leading replica after the change.
    fn update_bucket(
        &self,
        signer: &Address,
        _bank: &Bank<'_>,
        message: MsgUpdateBucket,
    ) -> Result<MsgUpdateBucketResponse, NodeRefusal> {
        let mut bucket = self.existing_bucket(message.bucket_id)?;
        self.check_manager(&bucket, signer)?;

        let primary = message.primary.unwrap_or_default();
        let replicas = self
            .state
            .borrow()
            .replicas
            .get(&bucket.id)
            .cloned()
            .unwrap_or_default();
        if primary != LeaseId::default() {
            let replica = replicas
                .iter()
                .find(|replica| replica.lease.as_ref() == Some(&primary))
                .ok_or_else(|| {
                    REPLICA_NOT_FOUND.wrap(format!(
                        "primary {} is no replica of bucket {}",
                        lease_path(&primary),
                        bucket.id
                    ))
                })?;
            if !is_active(replica) {
                return Err(REPLICA_STATE.wrap(format!(
                    "primary {} is {}",
                    lease_path(&primary),
                    replica.state
                )));
            }
            if replica.mode != ReplicaMode::Sync as i32 {
                return Err(REPLICA_MODE.wrap(format!(
                    "primary {} has the mode {}",
                    lease_path(&primary),
                    replica.mode
                )));
            }
        }

        if message.min_copies != bucket.min_copies {
            let mut after = bucket.clone();
            after.min_copies = message.min_copies;
            let leading = replicas.iter().any(|replica| is_leading(&after, replica));
            if bucket.read_only_since.is_some() || (bucket.term > 0 && !leading) {
                return Err(NO_LEADING_REPLICA.wrap(format!(
                    "bucket {} would be read-only with min_copies {}",
                    bucket.id, message.min_copies
                )));
            }
        }

        bucket.primary = Some(primary);
        bucket.retention = Some(message.retention.unwrap_or_default());
        bucket.min_copies = message.min_copies;
        bucket.append_only_prefixes = message.append_only_prefixes;
        bucket.expiry = message.expiry;
        bucket.notification_prefixes = message.notification_prefixes;
        self.state.borrow_mut().buckets.insert(bucket.id, bucket);

        Ok(MsgUpdateBucketResponse {})
    }

    /// `SuspendReplica` (XS-23): the manager sets a replica VOTING back to LEARNING, which keeps its
    /// `voting_since`. The keeper's order is the bucket, the replica of the lease, its state and
    /// the signer. A bucket of a term that has no leading replica after it reads only from this
    /// block (`settleReadOnly`). The leader and the term stay: a suspension does not touch them, and
    /// the substitute elects none.
    fn suspend_replica(
        &self,
        signer: &Address,
        bank: &Bank<'_>,
        message: MsgSuspendReplica,
    ) -> Result<MsgSuspendReplicaResponse, NodeRefusal> {
        let mut bucket = self.existing_bucket(message.bucket_id)?;
        let lease = message.lease.unwrap_or_default();
        let mut replicas = self
            .state
            .borrow()
            .replicas
            .get(&bucket.id)
            .cloned()
            .unwrap_or_default();
        let i = replicas
            .iter()
            .position(|replica| replica.lease.as_ref() == Some(&lease))
            .ok_or_else(|| {
                REPLICA_NOT_FOUND.wrap(format!(
                    "lease {} in bucket {}",
                    lease_path(&lease),
                    bucket.id
                ))
            })?;
        if replicas[i].state != ReplicaState::Voting as i32 {
            return Err(REPLICA_STATE.wrap(format!(
                "replica {} is {}",
                lease_path(&lease),
                replicas[i].state
            )));
        }
        self.check_manager(&bucket, signer)?;

        let had_leading = replicas.iter().any(|replica| is_leading(&bucket, replica));
        replicas[i].state = ReplicaState::Learning as i32;
        settle_read_only(&mut bucket, &replicas, had_leading, bank.block_time());
        let mut state = self.state.borrow_mut();
        // The script confirms a replica once, after its declaration: a suspended one stays
        // LEARNING, since the substitute's servers do not confirm it again by themselves.
        state.declared_at.remove(&(bucket.id, lease_path(&lease)));
        state.replicas.insert(bucket.id, replicas);
        state.buckets.insert(bucket.id, bucket);

        Ok(MsgSuspendReplicaResponse {})
    }

    /// `DeclareReplica` (XS-7, XS-8, XS-9, XS-12, XS-15, XS-59, XS-75): binds a lease of the
    /// hosting account to a bucket as a replica LEARNING and takes its reserve, in the order of
    /// the keeper's checks. The replica RETAINED of the same lease comes back to LEARNING with
    /// its reserve (XS-10).
    fn declare_replica(
        &self,
        signer: &Address,
        bank: &Bank<'_>,
        message: MsgDeclareReplica,
    ) -> Result<MsgDeclareReplicaResponse, NodeRefusal> {
        let bucket = self.existing_bucket(message.bucket_id)?;
        let hosting = self.hosting_account_of(&bucket)?;
        if signer != &hosting {
            return Err(NOT_ALLOWED.wrap(format!(
                "{signer} is not the hosting account of the organization of bucket {}",
                bucket.id
            )));
        }
        let lease = message.lease.unwrap_or_default();
        let replaces = message.replaces.unwrap_or_default();
        if lease.owner != signer.as_str() {
            return Err(NOT_REPLICA_DEPLOYMENT.wrap(format!(
                "the owner of the lease is {}, not the hosting account {signer}",
                lease.owner
            )));
        }

        let info = self.market.replica_lease(&lease);
        if !info.found || !info.lasts {
            return Err(LEASE_CLOSED.wrap(format!("lease {}", lease_path(&lease))));
        }
        if info.reclaiming {
            return Err(LEASE_RECLAIMING.wrap(format!("lease {}", lease_path(&lease))));
        }
        check_replica_group(bucket.id, &lease, &info)?;
        if info.reclaim_window < MIN_RECLAMATION_WINDOW {
            return Err(RECLAMATION_TOO_SHORT.wrap(format!(
                "window {:?}, at least {MIN_RECLAMATION_WINDOW:?}",
                info.reclaim_window
            )));
        }

        // The condition "the lease is no replica of another bucket and no replica LEARNING or
        // VOTING of this one"; a replica RETAINED of this bucket comes back.
        let mut state = self.state.borrow_mut();
        let grace = u128::from(state.params.grace_reserve_blocks);
        let holder = state.replicas.iter().find_map(|(id, replicas)| {
            replicas
                .iter()
                .find(|replica| replica.lease.as_ref() == Some(&lease))
                .map(|replica| (*id, replica.state))
        });
        let returning = match holder {
            None => false,
            Some((id, held)) if id == bucket.id && held == ReplicaState::Retained as i32 => true,
            Some((id, _)) => {
                return Err(LEASE_TAKEN.wrap(format!(
                    "lease {} is a replica of bucket {id}",
                    lease_path(&lease)
                )));
            }
        };
        let replicas = state.replicas.entry(bucket.id).or_default();
        if replaces != LeaseId::default()
            && !replicas
                .iter()
                .any(|replica| replica.lease.as_ref() == Some(&replaces) && is_active(replica))
        {
            return Err(REPLICA_NOT_FOUND.wrap(format!(
                "replaces {} is not a replica LEARNING or VOTING of bucket {}",
                lease_path(&replaces),
                bucket.id
            )));
        }
        let mut active = 0;
        for replica in replicas.iter().filter(|replica| is_active(replica)) {
            active += 1;
            let held = replica.lease.clone().unwrap_or_default();
            if held != lease && held.provider == lease.provider && held != replaces {
                return Err(PROVIDER_HAS_REPLICA.wrap(format!(
                    "provider {} has replica {} of bucket {}",
                    lease.provider,
                    lease_path(&held),
                    bucket.id
                )));
            }
        }
        if active + 1 > MAX_ACTIVE_REPLICAS || (!returning && replicas.len() + 1 > MAX_REPLICAS) {
            return Err(TOO_MANY_REPLICAS.wrap(format!(
                "bucket {} has {} replicas, {active} LEARNING or VOTING",
                bucket.id,
                replicas.len()
            )));
        }

        if returning {
            let held = replicas
                .iter_mut()
                .find(|replica| replica.lease.as_ref() == Some(&lease))
                .expect("the lease is a replica of the bucket");
            held.state = ReplicaState::Learning as i32;
            held.mode = message.mode;
            held.replaces = Some(replaces);
            held.retained_until = None;
            held.replaced_by = Some(LeaseId::default());
        } else {
            // The reserve of the grace: the lease's price times `grace_reserve_blocks`, rounded
            // up to a whole unit (XS-15), from the hosting account to the module.
            let (denom, atoms) = info.price;
            let amount = (atoms * grace).div_ceil(ATOMS);
            if amount > 0 {
                bank.send(signer, MODULE_ACCOUNT, &denom, amount)?;
            }
            let replica = Replica {
                bucket_id: bucket.id,
                lease: Some(lease.clone()),
                state: ReplicaState::Learning as i32,
                mode: message.mode,
                replaces: Some(replaces),
                voting_since: 0,
                retained_until: None,
                replaced_by: Some(LeaseId::default()),
                reserve: Some(ChainCoin {
                    denom,
                    amount: amount.to_string(),
                }),
            };
            state.replicas.entry(bucket.id).or_default().push(replica);
        }
        // The node raises the height in the block's `begin_block`, before its messages run, so
        // the height they see is the declaring block's own; a server confirms in a later one.
        state
            .declared_at
            .insert((bucket.id, lease_path(&lease)), bank.height());

        Ok(MsgDeclareReplicaResponse {})
    }

    /// The hosting account of the organization of `bucket`.
    fn hosting_account_of(&self, bucket: &Bucket) -> Result<Address, NodeRefusal> {
        let registry = self.registry.borrow();
        let organization = registry
            .identity_by_id(bucket.identity_id)
            .and_then(|identity| registry.organization_of(identity))
            .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("identity {}", bucket.identity_id)))?;

        Ok(hosting_account(organization.id))
    }

    /// The bucket whose replica holds `lease`.
    fn bucket_of_lease(&self, lease: &LeaseId) -> Option<u64> {
        self.state
            .borrow()
            .replicas
            .iter()
            .find(|(_, replicas)| {
                replicas
                    .iter()
                    .any(|replica| replica.lease.as_ref() == Some(lease))
            })
            .map(|(id, _)| *id)
    }

    /// The `MsgConfirmReplica` of the providers' servers that are due at the block `height`: the
    /// replica LEARNING that a message declared goes to VOTING when its provider's script says
    /// the server confirms by now and its lease lasts. A bucket at term 0, which needs no
    /// certificate (`checkCertificate`), is the only one modelled.
    fn confirm_due(&self, height: u64) {
        let mut state = self.state.borrow_mut();
        let State {
            replicas,
            confirmations,
            declared_at,
            ..
        } = &mut *state;
        for (bucket_id, held) in replicas.iter_mut() {
            for replica in held.iter_mut() {
                let lease = replica.lease.clone().unwrap_or_default();
                let due = declared_at
                    .get(&(*bucket_id, lease_path(&lease)))
                    .zip(confirmations.get(&lease.provider).copied().flatten())
                    .is_some_and(|(declared, after)| declared + after <= height);
                if replica.state == ReplicaState::Learning as i32
                    && due
                    && self.market.replica_lease(&lease).lasts
                {
                    replica.state = ReplicaState::Voting as i32;
                    replica.voting_since = i64::try_from(height).unwrap_or(i64::MAX);
                }
            }
        }
    }

    /// Whether a server of a provider has yet to confirm a replica after the block `height`: the
    /// node commits the blocks of the seconds a caller waits while it does.
    fn confirmation_waits(&self, height: u64) -> bool {
        let state = self.state.borrow();

        state.replicas.iter().any(|(bucket_id, replicas)| {
            replicas.iter().any(|replica| {
                let lease = replica.lease.clone().unwrap_or_default();

                replica.state == ReplicaState::Learning as i32
                    && state
                        .declared_at
                        .get(&(*bucket_id, lease_path(&lease)))
                        .zip(state.confirmations.get(&lease.provider).copied().flatten())
                        .is_some_and(|(declared, after)| height < declared + after)
                    && self.market.replica_lease(&lease).lasts
            })
        })
    }

    /// `DeleteBucket` (XS-10, XS-57): every replica LEARNING or VOTING leaves (`leave`): at term 0
    /// it disappears with its reserve paid back to the hosting account, above it is RETAINED until
    /// the grace period from this block ends. A bucket with no replica with data (`bucketHasData`:
    /// a leader once and a replica left) is destroyed at once (`destroyBucket`): its deposit goes
    /// back to the hosting account, its name is free and its keys are cleaned up; any other is
    /// `deleted` and the grace period of its replicas ends it.
    fn delete_bucket(
        &self,
        signer: &Address,
        bank: &Bank<'_>,
        message: MsgDeleteBucket,
    ) -> Result<MsgDeleteBucketResponse, NodeRefusal> {
        let mut bucket = self.existing_bucket(message.bucket_id)?;
        self.check_manager(&bucket, signer)?;
        if bucket.deleted {
            return Err(BUCKET_DELETED.wrap(format!("bucket {}", bucket.id)));
        }

        let refund = self.hosting_account_of(&bucket)?;
        let params = self.state.borrow().params.clone();
        let mut replicas = self
            .state
            .borrow()
            .replicas
            .get(&bucket.id)
            .cloned()
            .unwrap_or_default();
        let had_leading = replicas.iter().any(|replica| is_leading(&bucket, replica));
        for i in (0..replicas.len()).rev() {
            if is_active(&replicas[i]) {
                self.leave(bank, &params, &refund, &mut bucket, &mut replicas, i);
            }
        }
        self.state
            .borrow_mut()
            .replicas
            .insert(bucket.id, replicas.clone());
        if !(bucket.term > 0 && !replicas.is_empty()) {
            self.destroy_bucket(bank, bucket, true)?;

            return Ok(MsgDeleteBucketResponse {});
        }

        bucket.deleted = true;
        settle_read_only(&mut bucket, &replicas, had_leading, bank.block_time());
        self.state.borrow_mut().buckets.insert(bucket.id, bucket);

        Ok(MsgDeleteBucketResponse {})
    }

    /// `leave` (XS-7, XS-10): the replica at `i`, LEARNING or VOTING, leaves the bucket. The
    /// primary is cleared when it was this replica. A replica of a bucket that had a leader (term
    /// above 0) goes to RETAINED until the end of the grace period from this block; one of a bucket
    /// without a leader disappears and its reserve goes back to `refund` (XS-59).
    fn leave(
        &self,
        bank: &Bank<'_>,
        params: &Params,
        refund: &Address,
        bucket: &mut Bucket,
        replicas: &mut Vec<Replica>,
        i: usize,
    ) {
        if bucket.primary.is_some() && bucket.primary == replicas[i].lease {
            bucket.primary = Some(LeaseId::default());
        }
        if bucket.term > 0 {
            let now = bank.block_time();
            let grace = params
                .grace_period
                .as_ref()
                .map_or(0, |grace| grace.seconds);
            replicas[i].state = ReplicaState::Retained as i32;
            replicas[i].retained_until = Some(Timestamp {
                seconds: now.seconds.saturating_add(grace),
                nanos: i32::try_from(now.nanoseconds).unwrap_or(0),
            });
            replicas[i].replaced_by = Some(LeaseId::default());

            return;
        }
        pay_reserve(bank, refund.as_str(), &replicas[i]);
        self.state.borrow_mut().declared_at.remove(&(
            bucket.id,
            lease_path(&replicas[i].lease.clone().unwrap_or_default()),
        ));
        replicas.remove(i);
    }

    /// `destroyBucket`: the deposit goes back to the hosting account, the name is free, the keys
    /// are queued for the cleanup and the record is a tombstone (`deleting` for `MsgDeleteBucket`,
    /// which marks it deleted too).
    fn destroy_bucket(
        &self,
        bank: &Bank<'_>,
        mut bucket: Bucket,
        deleting: bool,
    ) -> Result<(), NodeRefusal> {
        let registry = self.registry.borrow();
        let organization = registry
            .identity_by_id(bucket.identity_id)
            .and_then(|identity| registry.organization_of(identity))
            .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("identity {}", bucket.identity_id)))?;
        // The bucket is not stale, so the refund goes to the hosting account, not to the refund
        // address of a seller.
        let refund = hosting_account(organization.id);
        let organization_id = organization.id;
        drop(registry);

        if let Some(deposit) = &bucket.deposit {
            let amount = deposit.amount.parse::<u128>().unwrap_or(0);
            if amount > 0 {
                bank.pay(refund.as_str(), &deposit.denom, amount);
            }
        }
        bucket.destroyed = true;
        bucket.deleted = bucket.deleted || deleting;
        bucket.leader = Some(LeaseId::default());
        bucket.primary = Some(LeaseId::default());
        bucket.read_only_since = None;
        let mut state = self.state.borrow_mut();
        state.names.remove(&(organization_id, bucket.name.clone()));
        state.cleanup.insert(bucket.id);
        state.buckets.insert(bucket.id, bucket);

        Ok(())
    }

    /// `OnLeaseClosed`, the hook of the application's payment close: a replica LEARNING or VOTING
    /// at the lease leaves its bucket (`leave`) and the bucket may become read-only; any other lease
    /// is skipped, so the hook is idempotent. A drift: the node runs it where the market closes the
    /// lease, and `x`'s reads see the same state.
    fn on_lease_closed(&self, bank: &Bank<'_>, lease: &LeaseId) {
        let Some(bucket_id) = self.bucket_of_lease(lease) else {
            return;
        };
        let (mut bucket, mut replicas, params) = {
            let state = self.state.borrow();
            (
                state.buckets[&bucket_id].clone(),
                state.replicas.get(&bucket_id).cloned().unwrap_or_default(),
                state.params.clone(),
            )
        };
        let Some(i) = replicas
            .iter()
            .position(|replica| replica.lease.as_ref() == Some(lease))
        else {
            return;
        };
        if !is_active(&replicas[i]) {
            return;
        }
        let refund = self
            .hosting_account_of(&bucket)
            .expect("a bucket of a replica has an organization");
        let had_leading = replicas.iter().any(|replica| is_leading(&bucket, replica));

        self.leave(bank, &params, &refund, &mut bucket, &mut replicas, i);
        settle_read_only(&mut bucket, &replicas, had_leading, bank.block_time());
        let mut state = self.state.borrow_mut();
        state.buckets.insert(bucket_id, bucket);
        state.replicas.insert(bucket_id, replicas);
    }

    /// The `EndBlocker`'s retention (step 2) and destruction (step 3): a replica RETAINED whose
    /// time has come is removed and its reserve goes to the provider of its lease, and does not
    /// come back; a bucket with a leader that is left without a replica is destroyed (`destroyReady`).
    fn retention_due(&self, bank: &Bank<'_>) {
        let now = bank.block_time();
        let mut due: Vec<((i64, i32), u64, String)> = Vec::new();
        for (bucket_id, replicas) in &self.state.borrow().replicas {
            for replica in replicas {
                if let (true, Some(until)) = (
                    replica.state == ReplicaState::Retained as i32,
                    &replica.retained_until,
                ) && (until.seconds, i64::from(until.nanos))
                    <= (now.seconds, i64::from(now.nanoseconds))
                {
                    due.push((
                        (until.seconds, until.nanos),
                        *bucket_id,
                        lease_path(&replica.lease.clone().unwrap_or_default()),
                    ));
                }
            }
        }
        due.sort();
        let mut ready: Vec<u64> = Vec::new();
        for (_, bucket_id, path) in due {
            let mut state = self.state.borrow_mut();
            let Some(replicas) = state.replicas.get_mut(&bucket_id) else {
                continue;
            };
            let Some(i) = replicas
                .iter()
                .position(|replica| lease_path(&replica.lease.clone().unwrap_or_default()) == path)
            else {
                continue;
            };
            let replica = replicas.remove(i);
            let empty = replicas.is_empty();
            let provider = replica.lease.clone().unwrap_or_default().provider;
            pay_reserve(bank, &provider, &replica);
            let bucket = state
                .buckets
                .get_mut(&bucket_id)
                .expect("the replica's bucket");
            if bucket.leader == replica.lease {
                bucket.leader = Some(LeaseId::default());
            }
            if bucket.term > 0 && empty && !ready.contains(&bucket_id) {
                ready.push(bucket_id);
            }
        }
        for bucket_id in ready {
            let bucket = self.state.borrow().buckets[&bucket_id].clone();
            self.destroy_bucket(bank, bucket, false)
                .expect("a bucket of a replica has an organization");
        }
    }

    /// `RotateBucketKey` (XS-31, XS-54, XS-55, XS-56): with custody `platform` the manager rotates
    /// and nothing else changes; with custody `owner` the key of the organization rotates, the
    /// record of the new epoch is stored and the wrapped keys of the old epoch are replaced.
    fn rotate_bucket_key(
        &self,
        signer: &Address,
        _bank: &Bank<'_>,
        message: MsgRotateBucketKey,
    ) -> Result<MsgRotateBucketKeyResponse, NodeRefusal> {
        let max_recipients = self.state.borrow().params.max_recipients as usize;
        if let Some(key) = &message.owner_key
            && key.wrapped_keys.len() > max_recipients
        {
            return Err(INVALID_OWNER_KEY.wrap(format!(
                "{} wrapped keys, max_recipients is {max_recipients}",
                key.wrapped_keys.len()
            )));
        }

        let mut bucket = self.existing_bucket(message.bucket_id)?;
        let owner = bucket.custody == Custody::Owner as i32;
        if owner != message.owner_key.is_some() {
            return Err(CUSTODY_MISMATCH.wrap(format!(
                "bucket {} has custody {} and the message {} an owner_key",
                bucket.id,
                custody_name(bucket.custody),
                if message.owner_key.is_some() {
                    "has"
                } else {
                    "lacks"
                }
            )));
        }

        if let (true, Some(key)) = (owner, &message.owner_key) {
            check_previous(&bucket, key)?;
            self.check_organization_key(&bucket, signer)?;
        } else {
            self.check_manager(&bucket, signer)?;
        }

        if message.expected_epoch != bucket.epoch || bucket.epoch == u64::MAX {
            return Err(EPOCH_MISMATCH.wrap(format!(
                "bucket {} has epoch {}, the message expects {}",
                bucket.id, bucket.epoch, message.expected_epoch
            )));
        }

        bucket.epoch += 1;
        let mut state = self.state.borrow_mut();
        if let Some(key) = message.owner_key {
            state.epoch_keys.insert(
                (bucket.id, bucket.epoch),
                EpochKey {
                    epoch: bucket.epoch,
                    key_check: key.key_check,
                    previous: key.previous,
                    previous_epoch: key.previous_epoch,
                },
            );
            state.wrapped_keys.insert(
                bucket.id,
                WrappedKeys {
                    epoch: bucket.epoch,
                    wrapped_keys: key.wrapped_keys,
                },
            );
        }
        let epoch = bucket.epoch;
        state.buckets.insert(bucket.id, bucket);

        Ok(MsgRotateBucketKeyResponse { epoch })
    }

    /// `AddWrappedKeys` (XS-54, XS-55): wrapped keys appended to the list of the current epoch of
    /// a bucket with custody `owner`, which the key of the organization signs.
    fn add_wrapped_keys(
        &self,
        signer: &Address,
        _bank: &Bank<'_>,
        message: MsgAddWrappedKeys,
    ) -> Result<MsgAddWrappedKeysResponse, NodeRefusal> {
        let max_recipients = self.state.borrow().params.max_recipients as usize;
        if message.wrapped_keys.len() > max_recipients {
            return Err(INVALID_OWNER_KEY.wrap(format!(
                "{} wrapped keys, max_recipients is {max_recipients}",
                message.wrapped_keys.len()
            )));
        }

        let bucket = self.existing_bucket(message.bucket_id)?;
        if bucket.custody != Custody::Owner as i32 {
            return Err(CUSTODY_MISMATCH.wrap(format!(
                "bucket {} has custody {}",
                bucket.id,
                custody_name(bucket.custody)
            )));
        }
        self.check_organization_key(&bucket, signer)?;

        if message.epoch != bucket.epoch || bucket.epoch < 1 {
            return Err(EPOCH_MISMATCH.wrap(format!(
                "bucket {} has epoch {}, the message names {}",
                bucket.id, bucket.epoch, message.epoch
            )));
        }

        let mut state = self.state.borrow_mut();
        let list = state.wrapped_keys.entry(bucket.id).or_default();
        if list.wrapped_keys.len() + message.wrapped_keys.len() > max_recipients {
            return Err(TOO_MANY_RECIPIENTS.wrap(format!(
                "bucket {} has {} wrapped keys, max_recipients is {max_recipients}",
                bucket.id,
                list.wrapped_keys.len()
            )));
        }
        list.wrapped_keys.extend(message.wrapped_keys);

        Ok(MsgAddWrappedKeysResponse {})
    }
}

/// Whether a replica is LEARNING or VOTING (`isActiveState`).
/// A reserve out of the module's account: to the account `to` (`refundReserve`, or the provider
/// at the end of the retention).
fn pay_reserve(bank: &Bank<'_>, to: &str, replica: &Replica) {
    let Some(reserve) = &replica.reserve else {
        return;
    };
    let amount = reserve.amount.parse::<u128>().unwrap_or(0);
    if amount > 0 {
        let module = Address::parse(MODULE_ACCOUNT).expect("the module account is an address");
        bank.send(&module, to, &reserve.denom, amount)
            .expect("the module's account holds the reserves it was paid");
    }
}

/// `settleReadOnly`: a bucket with a leader that lost its last leading replica in this message
/// takes reads only from now.
fn settle_read_only(bucket: &mut Bucket, replicas: &[Replica], had_leading: bool, now: UnixTime) {
    if bucket.term > 0
        && !bucket.destroyed
        && had_leading
        && !replicas.iter().any(|replica| is_leading(bucket, replica))
    {
        bucket.read_only_since = Some(Timestamp {
            seconds: now.seconds,
            nanos: i32::try_from(now.nanoseconds).unwrap_or(0),
        });
    }
}

fn is_active(replica: &Replica) -> bool {
    replica.state == ReplicaState::Learning as i32 || replica.state == ReplicaState::Voting as i32
}

/// Whether a replica is a leading replica of `bucket` (XS-11, `isLeading`): VOTING in the mode
/// SYNC, and in a bucket of `min_copies` 1 in the mode ASYNC too.
fn is_leading(bucket: &Bucket, replica: &Replica) -> bool {
    replica.state == ReplicaState::Voting as i32
        && (replica.mode == ReplicaMode::Sync as i32 || bucket.min_copies == 1)
}

/// The hash of the deployment of a replica of the bucket `bucket_id` (XS-8,
/// `ReplicaDeploymentHash`): SHA-256 of the domain and the identifier as 8 bytes, big-endian.
fn replica_deployment_hash(bucket_id: u64) -> Vec<u8> {
    Sha256::new()
        .chain_update(REPLICA_DOMAIN)
        .chain_update(bucket_id.to_be_bytes())
        .finalize()
        .to_vec()
}

/// `checkReplicaGroup` (XS-8, XS-12): bseq 0, the hash of the deployment, the requirement
/// `capabilities/aura/xs3=true`, one unit of count 1 with one persistent volume of the class `xs3`
/// of 1 byte to 32 TiB, and a price in `uact`. The CPU and the memory are not checked.
fn check_replica_group(
    bucket_id: u64,
    lease: &LeaseId,
    info: &ReplicaLease,
) -> Result<(), NodeRefusal> {
    let wrong = |reason: String| Err(NOT_REPLICA_DEPLOYMENT.wrap(reason));
    if lease.bseq != 0 {
        return wrong(format!(
            "the lease of a replica has bseq 0, not {}",
            lease.bseq
        ));
    }
    if info.deployment_hash != replica_deployment_hash(bucket_id) {
        return wrong(format!(
            "the deployment has not the hash of the replicas of bucket {bucket_id}"
        ));
    }
    if !info
        .requirements
        .iter()
        .any(|(key, value)| key == "capabilities/aura/xs3" && value == "true")
    {
        return wrong("the group does not require capabilities/aura/xs3=true".to_owned());
    }
    let [(1, volumes)] = info.resources.as_slice() else {
        return wrong("the group has not one resource unit of count 1 with one volume".to_owned());
    };
    let [volume] = volumes.as_slice() else {
        return wrong("the group has not one resource unit of count 1 with one volume".to_owned());
    };
    if volume.class != "xs3"
        || !volume.persistent
        || volume.size == 0
        || volume.size > MAX_REPLICA_VOLUME_BYTES
    {
        return wrong(format!(
            "the volume is class {:?}, persistent {}, {} bytes",
            volume.class, volume.persistent, volume.size
        ));
    }
    if info.price.0 != "uact" {
        return wrong(format!("the price is in {:?}, not uact", info.price.0));
    }

    Ok(())
}

/// Step 4 of the `EndBlocker` (`cleanUp`): removes, in the order of the queue and in at most
/// `limit` operations, the epoch records and the wrapped keys of the destroyed buckets, and takes
/// a bucket off the queue when nothing of it is left. An operation is the removal of one record:
/// an epoch record, the list of wrapped keys or the queue entry.
fn clean_up(state: &mut State, limit: usize) {
    let mut budget = limit;
    for id in state.cleanup.iter().copied().collect::<Vec<_>>() {
        let epochs: Vec<(u64, u64)> = state
            .epoch_keys
            .range((id, 0)..=(id, u64::MAX))
            .map(|(key, _)| *key)
            .collect();
        for key in epochs.iter().take(budget) {
            state.epoch_keys.remove(key);
        }
        if epochs.len() >= budget {
            return;
        }
        budget -= epochs.len();

        if state.wrapped_keys.contains_key(&id) {
            if budget == 0 {
                return;
            }
            state.wrapped_keys.remove(&id);
            budget -= 1;
        }
        if budget == 0 {
            return;
        }
        state.cleanup.remove(&id);
        budget -= 1;
    }
}

/// The check of the `previous` of a rotation of an owner bucket: empty exactly when the bucket has
/// no key yet (epoch 0), otherwise pointing at an epoch not above the current one (XS-54).
fn check_previous(bucket: &Bucket, key: &OwnerEpochKey) -> Result<(), NodeRefusal> {
    if key.previous.is_empty() != (bucket.epoch == 0) {
        return Err(INVALID_OWNER_KEY.wrap(format!(
            "bucket {} has epoch {} and the key has previous of {} bytes",
            bucket.id,
            bucket.epoch,
            key.previous.len()
        )));
    }
    if !key.previous.is_empty() && key.previous_epoch > bucket.epoch {
        return Err(INVALID_OWNER_KEY.wrap(format!(
            "previous_epoch {} is above the epoch {} of bucket {}",
            key.previous_epoch, bucket.epoch, bucket.id
        )));
    }

    Ok(())
}

fn custody_name(custody: i32) -> &'static str {
    Custody::try_from(custody).map_or("CUSTODY_UNSPECIFIED", |custody| custody.as_str_name())
}

/// The path of a lease (`LeaseID.Path`).
fn lease_path(lease: &LeaseId) -> String {
    format!(
        "{}/{}/{}/{}/{}/{}",
        lease.owner, lease.dseq, lease.gseq, lease.oseq, lease.provider, lease.bseq
    )
}

/// `LeaseID.Validate`: two addresses that are not one, and a sequence of each kind above 0.
fn validate_lease(lease: &LeaseId) -> Result<(), NodeRefusal> {
    let owner = sdk_address(&lease.owner)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("lease.owner: {reason}")))?;
    let provider = sdk_address(&lease.provider)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("lease.provider: {reason}")))?;
    if owner == provider {
        return Err(SDK_INVALID_REQUEST.wrap(format!("lease owner and provider are both {owner}")));
    }
    if lease.dseq == 0 || lease.gseq == 0 || lease.oseq == 0 {
        return Err(SDK_INVALID_REQUEST.wrap(format!(
            "lease dseq {}, gseq {} and oseq {} must be above 0",
            lease.dseq, lease.gseq, lease.oseq
        )));
    }

    Ok(())
}

/// `SplitAddress`: everything before the first dot is the name, a label; the rest a top-level name.
fn split_address(address: &str) -> Result<(&str, &str), NodeRefusal> {
    match address.split_once('.') {
        Some((name, organization)) if is_label(name) && is_top_level_name(organization) => {
            Ok((name, organization))
        }
        _ => Err(INVALID_BUCKET.wrap(format!("{address:?} is not a bucket address"))),
    }
}

/// `ValidateRef`: the letter `b` and 24 characters `a-z` and `2-7`.
fn validate_ref(text: &str) -> Result<(), NodeRefusal> {
    let bytes = text.as_bytes();
    let base32 = |byte: &u8| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(byte);
    if bytes.len() != REF_LENGTH || bytes[0] != b'b' {
        return Err(INVALID_BUCKET.wrap(format!(
            "ref {text:?} is not the letter b and 24 characters of base32"
        )));
    }
    if let Some(bad) = bytes[1..].iter().find(|byte| !base32(byte)) {
        return Err(INVALID_BUCKET.wrap(format!(
            "ref {text:?} has the character {:?} outside a-z and 2-7",
            char::from(*bad)
        )));
    }

    Ok(())
}

/// `identityv1.ValidateAddress`: the signer is an address of the chain.
fn validate_signer(signer: &str) -> Result<(), NodeRefusal> {
    Address::parse(signer)
        .map(|_| ())
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("signer: {reason}")))
}

/// `ValidateBasic` of `MsgCreateBucket`: the signer, the identity, the name of ID-25, a known
/// custody, a given `require_tee` and the settings, in that order.
fn validate_create_bucket(message: &MsgCreateBucket) -> Result<(), NodeRefusal> {
    validate_signer(&message.signer)?;
    if message.identity_id == 0 {
        return Err(INVALID_BUCKET.wrap("identity_id 0"));
    }
    if !is_label(&message.name) {
        return Err(INVALID_BUCKET.wrap(format!("name {:?} is not a label", message.name)));
    }
    if message.custody != Custody::Platform as i32 && message.custody != Custody::Owner as i32 {
        return Err(INVALID_BUCKET.wrap(format!(
            "custody {} is unknown",
            custody_name(message.custody)
        )));
    }
    if message.require_tee.is_none() {
        return Err(INVALID_BUCKET.wrap("require_tee is not given"));
    }

    validate_settings(
        message.retention.as_ref(),
        message.min_copies,
        &message.append_only_prefixes,
        &message.expiry,
        &message.notification_prefixes,
    )
}

/// `ValidateBasic` of `MsgUpdateBucket`: the signer, a `primary` that is empty or a lease, the
/// settings.
fn validate_update_bucket(message: &MsgUpdateBucket) -> Result<(), NodeRefusal> {
    validate_signer(&message.signer)?;
    if let Some(primary) = &message.primary
        && *primary != LeaseId::default()
    {
        validate_lease(primary)
            .map_err(|refusal| INVALID_BUCKET.wrap(format!("primary: {}", refusal.text())))?;
    }

    validate_settings(
        message.retention.as_ref(),
        message.min_copies,
        &message.append_only_prefixes,
        &message.expiry,
        &message.notification_prefixes,
    )
}

/// `ValidateBasic` of `MsgDeclareReplica`: the signer, the lease, `replaces` that is empty or a
/// lease, and the mode, which is SYNC in stage 1a.
fn validate_declare_replica(message: &MsgDeclareReplica) -> Result<(), NodeRefusal> {
    validate_signer(&message.signer)?;
    let lease = message.lease.clone().unwrap_or_default();
    validate_lease(&lease)
        .map_err(|refusal| INVALID_BUCKET.wrap(format!("lease: {}", refusal.text())))?;
    if let Some(replaces) = &message.replaces
        && *replaces != LeaseId::default()
    {
        validate_lease(replaces)
            .map_err(|refusal| INVALID_BUCKET.wrap(format!("replaces: {}", refusal.text())))?;
    }
    if message.mode != ReplicaMode::Sync as i32 {
        return Err(INVALID_BUCKET.wrap(format!("mode {}: in stage 1a only SYNC", message.mode)));
    }

    Ok(())
}

/// `ValidateBasic` of `MsgSuspendReplica`: the signer and the lease.
fn validate_suspend_replica(message: &MsgSuspendReplica) -> Result<(), NodeRefusal> {
    validate_signer(&message.signer)?;
    let lease = message.lease.clone().unwrap_or_default();

    validate_lease(&lease)
        .map_err(|refusal| INVALID_BUCKET.wrap(format!("lease: {}", refusal.text())))
}

/// `ValidateBasic` of `MsgRotateBucketKey`: the signer, and an `owner_key` that is none or has
/// the shape of XS-54.
fn validate_rotate_bucket_key(message: &MsgRotateBucketKey) -> Result<(), NodeRefusal> {
    validate_signer(&message.signer)?;

    message
        .owner_key
        .as_ref()
        .map_or(Ok(()), validate_owner_key)
}

/// `ValidateBasic` of `MsgAddWrappedKeys`: the signer and from 1 to 1024 wrapped keys of the shape
/// of XS-28.
fn validate_add_wrapped_keys(message: &MsgAddWrappedKeys) -> Result<(), NodeRefusal> {
    validate_signer(&message.signer)?;

    validate_wrapped_keys(&message.wrapped_keys)
}

/// `Params.Validate`.
fn validate_params(params: &Params) -> Result<(), NodeRefusal> {
    const INVALID_PARAMS: NodeError = error(chain::INVALID_PARAMS, GrpcCode::InvalidArgument);
    let refuse = |message: String| Err(INVALID_PARAMS.wrap(message));

    let deposit = params.bucket_deposit.clone().unwrap_or_default();
    if deposit.denom.is_empty() || deposit.amount.parse::<u128>().is_err() {
        return refuse(format!("bucket_deposit: {deposit:?}"));
    }
    // `DepositDenom` of the SDK: `uakt` alone (C-3), whatever the amount, 0 included.
    if deposit.denom != DENOM {
        return refuse(format!(
            "bucket_deposit {}{} is not in {DENOM}",
            deposit.amount, deposit.denom
        ));
    }
    let grace = params.grace_period.unwrap_or_default();
    if !(60..=90 * 24 * 60 * 60).contains(&grace.seconds) {
        return refuse(format!(
            "grace_period {}s is outside [1m, 90d]",
            grace.seconds
        ));
    }
    if !(1..=1_296_000).contains(&params.grace_reserve_blocks) {
        return refuse(format!(
            "grace_reserve_blocks {} is outside [1, 1296000]",
            params.grace_reserve_blocks
        ));
    }
    if !(1..=MAX_MAX_RECIPIENTS as u32).contains(&params.max_recipients) {
        return refuse(format!(
            "max_recipients {} is outside [1, {MAX_MAX_RECIPIENTS}]",
            params.max_recipients
        ));
    }

    Ok(())
}

/// `ValidateSettings`: the retention, `min_copies` of 1 or 2, the prefixes of each list, the
/// expiry rules that overlap no append-only prefix. The substitute checks the prefixes of the
/// expiry list before the days of any rule, so with several faults the message may differ from
/// the keeper's, though the verdict is the same.
fn validate_settings(
    retention: Option<&Retention>,
    min_copies: u32,
    append_only: &[String],
    expiry: &[ExpiryRule],
    notification: &[String],
) -> Result<(), NodeRefusal> {
    let retention = retention.cloned().unwrap_or_default();
    if retention.noncurrent_versions > MAX_NONCURRENT_VERSIONS {
        return Err(INVALID_BUCKET.wrap(format!(
            "noncurrent_versions {} is above {MAX_NONCURRENT_VERSIONS}",
            retention.noncurrent_versions
        )));
    }
    if retention.noncurrent_days > MAX_NONCURRENT_DAYS {
        return Err(INVALID_BUCKET.wrap(format!(
            "noncurrent_days {} is above {MAX_NONCURRENT_DAYS}",
            retention.noncurrent_days
        )));
    }
    if !(MIN_COPIES..=MAX_COPIES).contains(&min_copies) {
        return Err(INVALID_BUCKET.wrap(format!(
            "min_copies {min_copies} is not {MIN_COPIES} or {MAX_COPIES}"
        )));
    }

    validate_prefixes(
        "append_only_prefixes",
        append_only.iter().map(String::as_str),
        APPEND_ONLY_MOST,
        APPEND_ONLY_PREFIX_MOST,
    )?;
    validate_prefixes(
        "expiry",
        expiry.iter().map(|rule| rule.prefix.as_str()),
        EXPIRY_MOST,
        EXPIRY_PREFIX_MOST,
    )?;
    for rule in expiry {
        if !(MIN_EXPIRY_DAYS..=MAX_EXPIRY_DAYS).contains(&rule.days) {
            return Err(INVALID_BUCKET.wrap(format!(
                "expiry days {} is outside [{MIN_EXPIRY_DAYS}, {MAX_EXPIRY_DAYS}]",
                rule.days
            )));
        }
        for prefix in append_only {
            if rule.prefix.starts_with(prefix.as_str()) || prefix.starts_with(rule.prefix.as_str())
            {
                return Err(INVALID_BUCKET.wrap(format!(
                    "expiry prefix {:?} overlaps the append-only prefix {prefix:?}",
                    rule.prefix
                )));
            }
        }
    }

    validate_prefixes(
        "notification_prefixes",
        notification.iter().map(String::as_str),
        NOTIFICATION_MOST,
        NOTIFICATION_PREFIX_MOST,
    )
}

/// One list of prefixes: at most `most` of them, each of 1 to `prefix_most` bytes, ending in `/`,
/// with no segment `.` or `..`, no C0 control character (U+0000 to U+001F) and no DEL (U+007F), and
/// none twice (identical bytes, no normalisation).
fn validate_prefixes<'a>(
    field: &str,
    prefixes: impl Iterator<Item = &'a str>,
    most: usize,
    prefix_most: usize,
) -> Result<(), NodeRefusal> {
    let prefixes: Vec<&str> = prefixes.collect();
    if prefixes.len() > most {
        return Err(INVALID_BUCKET.wrap(format!(
            "{field}: {} prefixes, at most {most}",
            prefixes.len()
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    for prefix in prefixes {
        let segments_ok = prefix
            .split('/')
            .all(|segment| segment != "." && segment != "..");
        let has_control = prefix.bytes().any(|byte| byte < 0x20 || byte == 0x7f);
        if prefix.is_empty()
            || prefix.len() > prefix_most
            || !prefix.ends_with('/')
            || !segments_ok
            || has_control
        {
            return Err(INVALID_BUCKET.wrap(format!(
                "{field}: the prefix {prefix:?} must have 1 to {prefix_most} bytes, end with /, have no . or .. segment and have no control character"
            )));
        }
        if !seen.insert(prefix) {
            return Err(INVALID_BUCKET.wrap(format!("{field}: the prefix {prefix:?} is repeated")));
        }
    }

    Ok(())
}

/// `OwnerEpochKey.Validate`: a check of 32 bytes, a `previous` and its epoch that agree, and the
/// wrapped keys.
fn validate_owner_key(key: &OwnerEpochKey) -> Result<(), NodeRefusal> {
    if key.key_check.len() != KEY_CHECK_SIZE {
        return Err(INVALID_OWNER_KEY.wrap(format!(
            "key_check has {} bytes, want {KEY_CHECK_SIZE}",
            key.key_check.len()
        )));
    }
    match (key.previous.len(), key.previous_epoch) {
        (0, 0) => {}
        (0, epoch) => {
            return Err(
                INVALID_OWNER_KEY.wrap(format!("previous_epoch {epoch} with an empty previous"))
            );
        }
        (PREVIOUS_SIZE, 0) => {
            return Err(INVALID_OWNER_KEY.wrap("previous_epoch 0 with a previous"));
        }
        (PREVIOUS_SIZE, _) => {}
        (length, _) => {
            return Err(INVALID_OWNER_KEY
                .wrap(format!("previous has {length} bytes, want {PREVIOUS_SIZE}")));
        }
    }

    validate_wrapped_keys(&key.wrapped_keys)
}

/// `ValidateWrappedKeys`: from 1 to 1024, each of the sizes of XS-28.
fn validate_wrapped_keys(keys: &[WrappedKey]) -> Result<(), NodeRefusal> {
    if keys.is_empty() || keys.len() > MAX_MAX_RECIPIENTS {
        return Err(INVALID_OWNER_KEY.wrap(format!(
            "{} wrapped keys, want from 1 to {MAX_MAX_RECIPIENTS}",
            keys.len()
        )));
    }
    for (index, key) in keys.iter().enumerate() {
        if key.enc.len() != WRAPPED_KEY_ENC_SIZE
            || key.ciphertext.len() != WRAPPED_KEY_CIPHERTEXT_SIZE
            || key.tag.len() != WRAPPED_KEY_TAG_SIZE
        {
            return Err(INVALID_OWNER_KEY.wrap(format!(
                "wrapped key {index} has enc, ciphertext and tag of {}, {} and {} bytes, want \
                 {WRAPPED_KEY_ENC_SIZE}, {WRAPPED_KEY_CIPHERTEXT_SIZE} and {WRAPPED_KEY_TAG_SIZE}",
                key.enc.len(),
                key.ciphertext.len(),
                key.tag.len()
            )));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The module on a node with the identity `acme`, for a scripted bucket.
    fn module_of_acme() -> SubstituteXs3 {
        let node = SubstituteNode::new("aura-local-1", 1);
        let aura = SubstituteAura::mount_on(&node);
        let key = Address::from_bytes(&[1; 20]);
        aura.add_identity("acme", &key, &key);

        let market = SubstituteMarket::mount_on(&node, &aura);

        SubstituteXs3::mount_on(&node, &aura, &market)
    }

    fn scripted_with_ref(r#ref: &str) {
        module_of_acme().script_bucket(
            "acme",
            Bucket {
                name: "docs".to_owned(),
                r#ref: r#ref.to_owned(),
                ..Bucket::default()
            },
        );
    }

    /// A ref of 26 characters, one of the wrong alphabet and an empty one are none of XS-68, so
    /// no scripted bucket carries a ref x-ports would not parse.
    #[test]
    fn a_scripted_bucket_with_a_ref_that_is_none_panics() {
        for wrong in [
            "bnegativenegativenegativen",
            "b1111111111111111111111111",
            "",
        ] {
            let outcome = std::panic::catch_unwind(|| scripted_with_ref(wrong));

            assert!(outcome.is_err(), "{wrong:?}");
        }
        scripted_with_ref("bdocsdocsdocsdocsdocsdocs");
    }

    /// A state with one destroyed bucket, queued for the cleanup, with `epochs` epoch records and
    /// a list of wrapped keys.
    fn destroyed_with(epochs: u64) -> State {
        let mut state = State::new();
        for epoch in 1..=epochs {
            state.epoch_keys.insert((7, epoch), EpochKey::default());
        }
        state.wrapped_keys.insert(7, WrappedKeys::default());
        state.cleanup.insert(7);

        state
    }

    /// 98 epoch records, the list of wrapped keys and the queue entry are 100 operations: the
    /// block of 100 does all of them.
    #[test]
    fn a_bucket_of_98_epochs_is_cleaned_in_one_block() {
        let mut state = destroyed_with(98);

        clean_up(&mut state, 100);

        assert!(state.epoch_keys.is_empty());
        assert!(state.wrapped_keys.is_empty());
        assert!(state.cleanup.is_empty());
    }

    /// 99 epoch records and the list are 100 operations: the queue entry is the 101st and stays
    /// for the next block, which removes it.
    #[test]
    fn a_bucket_of_99_epochs_keeps_its_queue_entry_for_the_next_block() {
        let mut state = destroyed_with(99);

        clean_up(&mut state, 100);

        assert!(state.epoch_keys.is_empty());
        assert!(state.wrapped_keys.is_empty());
        assert_eq!(state.cleanup.len(), 1);
        clean_up(&mut state, 100);
        assert!(state.cleanup.is_empty());
    }

    /// The operations a block has left after one bucket go on to the next in the queue, and none
    /// are left after a bucket that used all of them: with 98 epochs, the list and the queue entry
    /// the first bucket takes the 100 operations and the second stays whole.
    #[test]
    fn the_next_bucket_in_the_queue_gets_only_what_is_left() {
        let mut state = destroyed_with(98);
        for epoch in 1..=5 {
            state.epoch_keys.insert((9, epoch), EpochKey::default());
        }
        state.cleanup.insert(9);

        clean_up(&mut state, 100);

        assert_eq!(state.cleanup.iter().copied().collect::<Vec<_>>(), [9]);
        assert_eq!(state.epoch_keys.len(), 5, "the second bucket is untouched");
    }

    /// More epoch records than a block does stay for the blocks after, and the wrapped keys with
    /// them, in the order of the epochs.
    #[test]
    fn a_bucket_of_more_epochs_than_a_block_is_cleaned_over_blocks() {
        let mut state = destroyed_with(250);

        clean_up(&mut state, 100);
        assert_eq!(state.epoch_keys.len(), 150);
        assert_eq!(state.epoch_keys.keys().next(), Some(&(7, 101)));
        assert!(!state.wrapped_keys.is_empty());
        clean_up(&mut state, 100);
        assert_eq!(state.epoch_keys.len(), 50);
        clean_up(&mut state, 100);
        assert!(state.epoch_keys.is_empty() && state.wrapped_keys.is_empty());
        assert!(state.cleanup.is_empty());
    }
}
