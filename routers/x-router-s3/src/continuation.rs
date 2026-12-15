//! What the chain holds of a bucket that `mb` is asked to make again, and what is left of it to
//! do (X-48: an unfinished `mb` is completed by repeating the command with the same request).
//! The command keeps no memory: every repeat reads the bucket of the name in the acting
//! organization, the deployments of its hosting account that carry the bucket's hash (XS-8), the
//! leases of those deployments and the bucket's replicas, and matches each deployment to the
//! place of the request by its group's name (`primary`, `backup-1`, …).
//!
//! The reads are the chain's own: `Query/Deployments` of the owner in the state `active` (the
//! chain has no filter by hash, so the router keeps the hash it wants), `Query/Leases` of one
//! deployment in every state, `Query/Leases` of the owner in the state `insufficient_funds` (a
//! lease whose escrow ran out lies at a deployment that is closed by then), and
//! `Query/Replicas`, which has no pages.
//!
//! A lease is read as the chain's handlers treat it: `active` lasts, and `reclaiming` and
//! `insufficient_funds` are no lease a replica can be made or kept at (`replica_lease_unusable`).
//! A lease the provider closed (`MsgCloseBid` after its reclamation) closes the order and pauses
//! the group of its deployment (`OnBidClosed`): no bid can come to a paused group, so a deployment
//! whose group is `paused` and whose lease does not last is not open but to be closed and made
//! again, unless a replica sat on that lease, which is `replica_lease_unusable` too. A closed lease
//! of a group that is open leaves the deployment open for a new order (`OnLeaseClosed`).

use aura_chain_sdk::aura::deployment::v1beta4::{GroupSpec, group};
use aura_chain_sdk::aura::deployment::v1beta4::{MsgCloseDeployment, MsgCreateDeployment};
use aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit;
use aura_chain_sdk::aura::market::v1::lease;
use aura_chain_sdk::aura::market::v1beta5::MsgCreateLease;
use aura_chain_sdk::aura::xs3::v1::{LeaseId, MsgCreateBucket, MsgDeclareReplica};
use korea_core::neutral::Refused;
use prost::Name;
use serde::Serialize;
use std::collections::BTreeSet;
use utoipa::ToSchema;
use x_core::{Address, DecimalString, Failure};
use x_ports::chain::ChainRead;
use x_ports::chain::deployment::{active_deployments, deployments_of};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::market::{leases_in_state, leases_of};
use x_ports::chain::subject::organization_of;
use x_ports::chain::xs3::{BucketRecord, bucket_by_address, replicas};

use crate::bucket::{Custody, ReplicaState, identity_of};
use crate::escrow::{ReplicaEscrow, lease_at_price_zero};
use crate::price::MaxPrice;
use crate::quota;
use crate::replica::{deployment_hash, lease_of_lease, place_name};
use crate::routes::_command::mb::Error;
use crate::swap::ACT;

/// What the chain holds of one place of the request (the primary, then the backups).
#[derive(Debug, Clone, Default)]
pub struct HeldPlace {
    /// The sequence of the active deployment of the place.
    pub dseq: Option<u64>,
    /// The lease of that deployment.
    pub lease: Option<LeaseId>,
    /// The price of that lease a block, as the atoms of its `DecCoin` in `uact`: what the reserve
    /// of its replica is counted from.
    pub lease_price: Option<u128>,
    /// The state of the replica declared at that lease.
    pub replica: Option<ReplicaState>,
    /// The deployment is active and its group paused, and no lease of it lasts: the provider
    /// closed the lease, which closed the order too, so no bid will come to it.
    pub paused: bool,
    /// The escrow of that deployment as the same read of the deployments answered it, with the
    /// provider and the price of the lease that draws it when one lasts.
    pub escrow: Option<ReplicaEscrow>,
}

impl HeldPlace {
    /// Whether the place is to get a deployment: it has none, or its deployment is paused and is
    /// closed first.
    pub fn deploys(&self) -> bool {
        self.dseq.is_none() || self.paused
    }
}

/// How far a place has come, as the plan shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3MbDeploymentStatus)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentStatus {
    /// The place has no active deployment: it is to be made.
    None,
    /// The deployment is open and has no lease.
    Open,
    /// The deployment has its lease.
    Leased,
    /// The deployment is active and its group paused, since its provider closed its lease: it is
    /// to be closed and made again.
    Paused,
}

/// The place of a replica as the plan shows it: what the chain holds of it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbPlace)]
pub struct DonePlace {
    /// `primary`, `backup-1`, …: the name of the deployment's group.
    pub place: String,
    pub deployment: DeploymentStatus,
    pub dseq: Option<DecimalString>,
    /// The provider of the lease.
    pub provider: Option<String>,
    /// The state of the replica declared at the lease.
    pub replica_state: Option<ReplicaState>,
    /// Whether the bucket's primary is the lease of this place.
    pub primary: bool,
}

/// The bucket the plan found.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbDoneBucket)]
pub struct DoneBucket {
    pub id: DecimalString,
    pub r#ref: String,
}

/// What the chain holds already, which the transactions of the plan leave as it is.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbDone)]
pub struct Done {
    /// `null` while the bucket is to be made.
    pub bucket: Option<DoneBucket>,
    pub places: Vec<DonePlace>,
}

/// The state of the chain for one request.
#[derive(Debug, Clone)]
pub struct Held {
    pub bucket: Option<BucketRecord>,
    pub places: Vec<HeldPlace>,
    /// The bucket has a primary: set by this command, an earlier one or a manager, the step is
    /// done and a repeat leaves it as it is.
    pub primary_set: bool,
    /// The place whose lease is the bucket's primary, when it is one of the request's.
    pub primary_place: Option<usize>,
}

/// What is left to do, by the place's index.
#[derive(Debug, Clone, Default)]
pub struct ToDo {
    /// The bucket is to be made.
    pub create: bool,
    /// The places whose deployment is paused, which is closed before the place is deployed again.
    pub close: Vec<usize>,
    /// The places that have no deployment that can take a bid: none, or a paused one.
    pub deploy: Vec<usize>,
    /// The places whose deployment has no lease yet, once the deployments are made: each gets a
    /// lease, or a close when its provider does not bid.
    pub bid: Vec<usize>,
    /// The places whose replica is not declared.
    pub declare: Vec<usize>,
    /// The bucket's primary is to be set.
    pub primary: bool,
    /// Some replica is not voting yet, so the votes are waited for.
    pub votes: bool,
    /// The places whose escrow a repeat tops up (E1): the stored funds are under the target of
    /// `--prepay` at the lease's price. It needs the escrows, so the plan sets it, after
    /// [`ToDo::of`].
    pub top_up: Vec<usize>,
}

impl ToDo {
    pub fn of(held: &Held) -> Self {
        let places = || held.places.iter().enumerate();
        let missing = |wanted: &dyn Fn(&HeldPlace) -> bool| -> Vec<usize> {
            places()
                .filter(|(_, place)| wanted(place))
                .map(|(index, _)| index)
                .collect()
        };

        Self {
            create: held.bucket.is_none(),
            close: missing(&|place| place.paused),
            deploy: missing(&|place| place.deploys()),
            bid: missing(&|place| place.lease.is_none()),
            declare: missing(&|place| place.replica.is_none()),
            primary: !held.primary_set,
            votes: places().any(|(_, place)| place.replica != Some(ReplicaState::Voting)),
            top_up: Vec::new(),
        }
    }

    /// Whether a transaction of the hosting account is left to send.
    pub fn hosted(&self) -> bool {
        self.create
            || !self.top_up.is_empty()
            || !self.close.is_empty()
            || !self.deploy.is_empty()
            || !self.bid.is_empty()
            || !self.declare.is_empty()
    }

    /// The types of the messages the steps of the hosting account that are left run inside
    /// `MsgHostingExec`: what the grant of the acting key must list (XS-39, ID-74), and no more.
    /// The close of a deployment is a step of a lease left too, since a bid that does not come
    /// ends in one; a paused deployment has no lease, so its place is in `bid` as well.
    pub fn hosted_types(&self) -> Vec<String> {
        let mut types = Vec::new();
        if self.create {
            types.push(MsgCreateBucket::type_url());
        }
        if !self.top_up.is_empty() {
            types.push(MsgAccountDeposit::type_url());
        }
        if !self.deploy.is_empty() {
            types.push(MsgCreateDeployment::type_url());
        }
        if !self.bid.is_empty() {
            types.push(MsgCreateLease::type_url());
            types.push(MsgCloseDeployment::type_url());
        }
        if !self.declare.is_empty() {
            types.push(MsgDeclareReplica::type_url());
        }

        types
    }
}

impl Held {
    /// The state of a bucket that is not made yet.
    pub fn nothing(places: usize) -> Self {
        Self {
            bucket: None,
            places: vec![HeldPlace::default(); places],
            primary_set: false,
            primary_place: None,
        }
    }

    /// What the plan shows of it.
    pub fn done(&self) -> Done {
        Done {
            bucket: self.bucket.as_ref().map(|record| DoneBucket {
                id: DecimalString::from(record.bucket.id),
                r#ref: record.bucket.r#ref.clone(),
            }),
            places: self
                .places
                .iter()
                .enumerate()
                .map(|(index, place)| DonePlace {
                    place: place_name(index),
                    deployment: match (place.dseq, &place.lease) {
                        (None, _) => DeploymentStatus::None,
                        (Some(_), None) if place.paused => DeploymentStatus::Paused,
                        (Some(_), None) => DeploymentStatus::Open,
                        (Some(_), Some(_)) => DeploymentStatus::Leased,
                    },
                    dseq: place.dseq.map(DecimalString::from),
                    provider: place.lease.as_ref().map(|lease| lease.provider.clone()),
                    replica_state: place.replica,
                    primary: self.primary_place == Some(index),
                })
                .collect(),
        }
    }
}

/// The bucket of the address, when the chain has one that the request's repeat continues: of the
/// same organization and not deleted, and with the identity, custody, `require_tee` and
/// `min_copies` of the request. Another organization's (stale after a takeover, XS-57) or a
/// deleted one is `bucket_name_taken`; the same organization's with other settings is
/// `bucket_settings_differ`.
pub async fn bucket_of_request(
    chain: &ChainRead,
    request: &Request<'_>,
) -> Result<Option<BucketRecord>, Refused<Error>> {
    let Some(record) = bucket_by_address(chain, request.address)
        .await
        .map_err(Failure::from)?
    else {
        return Ok(None);
    };
    let taken = || Error::BucketNameTaken {
        address: request.address.to_owned(),
    };
    if record.stale || record.bucket.deleted {
        return Err(taken().into());
    }
    let owner = identity_of(chain, record.bucket.identity_id).await?;
    if organization_of(&owner.name) != request.organization {
        return Err(taken().into());
    }

    let custody = Custody::of_chain(record.bucket.custody)?;
    let mut differs = Vec::new();
    let mut compare = |field: &str, held: String, asked: String| {
        if held != asked {
            differs.push(format!("{field} {held} (the request: {asked})"));
        }
    };
    compare("identity", owner.name.clone(), request.identity.to_owned());
    compare(
        "custody",
        format!("{custody:?}"),
        format!("{:?}", request.custody),
    );
    compare(
        "require_tee",
        record.bucket.require_tee.to_string(),
        request.require_tee.to_string(),
    );
    compare(
        "min_copies",
        record.bucket.min_copies.to_string(),
        request.min_copies.to_string(),
    );
    if differs.is_empty() {
        return Ok(Some(record));
    }

    Err(Error::BucketSettingsDiffer {
        address: request.address.to_owned(),
        differs: differs.join(", "),
    }
    .into())
}

/// What the request says of the bucket it asks for.
pub struct Request<'a> {
    pub address: &'a str,
    pub organization: &'a str,
    pub identity: &'a str,
    pub custody: Custody,
    pub require_tee: bool,
    pub min_copies: u32,
}

/// What the request says of the places: the provider each is to be at (the one named, or `None`
/// for the default backup, which may be at any provider but the primary's), and what each
/// deployment's group is made of. A place is named by its order: the primary, then the backups in
/// the order of `--backup`.
pub struct Places<'a> {
    pub providers: Vec<Option<&'a str>>,
    /// The provider of the first place.
    pub primary: &'a str,
    /// The volume of each group, `--quota`.
    pub quota_bytes: u64,
    /// The price of each group, `--max-price`.
    pub price: MaxPrice,
}

/// The volume of a group the request made, in bytes: the size of the first volume of its first
/// unit, as XS-12 writes it.
fn quota_of(spec: &GroupSpec) -> Option<u64> {
    let quantity = spec
        .resources
        .first()?
        .resource
        .as_ref()?
        .storage
        .first()?
        .quantity
        .as_ref()?;

    String::from_utf8(quantity.val.to_vec()).ok()?.parse().ok()
}

/// The price of a group the request made, as the atoms of its `DecCoin` in `uact`.
fn price_of(spec: &GroupSpec) -> Option<u128> {
    let price = spec.resources.first()?.price.as_ref()?;

    (price.denom == ACT).then(|| price.amount.parse().ok())?
}

/// How the group of a deployment differs from what the request makes: the volume and the price.
fn group_differs(spec: &GroupSpec, wanted: &Places<'_>, place: &str) -> Vec<String> {
    let mut differs = Vec::new();
    let held = quota_of(spec);
    if held != Some(wanted.quota_bytes) {
        differs.push(format!(
            "quota {} at the place {place} (the request: {})",
            held.map_or("none".to_owned(), quota::text_of),
            quota::text_of(wanted.quota_bytes),
        ));
    }
    let held = price_of(spec);
    if held != Some(wanted.price.atoms()) {
        differs.push(format!(
            "max_price {} at the place {place} (the request: {})",
            held.map_or("none".to_owned(), |atoms| MaxPrice::from_atoms(atoms)
                .text()),
            wanted.price.text(),
        ));
    }

    differs
}

impl Held {
    /// What the chain holds of the places of the bucket `record` at the hosting account
    /// `hosting`: `bucket_placement_differs` when it holds a lease or a replica the request does
    /// not place there, a second deployment at a place, or a replica that is retained;
    /// `bucket_settings_differ` when the group of a deployment is another volume or price than the
    /// request's; `replica_lease_unusable` when the lease of a place is reclaiming or out of funds.
    pub async fn read(
        chain: &ChainRead,
        hosting: &Address,
        address: &str,
        record: BucketRecord,
        wanted: &Places<'_>,
    ) -> Result<Self, Refused<Error>> {
        let differs = |place: String, found: String, asked: &str| -> Refused<Error> {
            Error::BucketPlacementDiffers {
                address: address.to_owned(),
                place,
                found,
                asked: asked.to_owned(),
            }
            .into()
        };
        let unusable = |place: String, state: lease::State| -> Refused<Error> {
            Error::ReplicaLeaseUnusable {
                address: address.to_owned(),
                place,
                state: state.as_str_name().to_owned(),
            }
            .into()
        };
        let bucket_id = record.bucket.id;
        let mut places = vec![HeldPlace::default(); wanted.providers.len()];

        let hash = deployment_hash(bucket_id);
        for entry in active_deployments(chain, hosting)
            .await
            .map_err(Failure::from)?
        {
            let Some(deployment) = entry.deployment.filter(|held| *held.hash == *hash) else {
                continue;
            };
            let dseq = deployment.id.map(|id| id.dseq).unwrap_or_default();
            let paused = entry
                .groups
                .first()
                .is_some_and(|held| held.state == group::State::Paused as i32);
            let spec = entry
                .groups
                .first()
                .and_then(|group| group.group_spec.as_ref());
            let name = spec.map(|spec| spec.name.clone()).unwrap_or_default();
            let Some(index) = (0..places.len()).find(|index| place_name(*index) == name) else {
                return Err(differs(
                    name,
                    format!("the open deployment {dseq}"),
                    "has no such place",
                ));
            };
            places[index].paused = paused;
            let state = entry
                .escrow_account
                .as_ref()
                .and_then(|account| account.state.as_ref())
                .ok_or_else(|| {
                    NODE_ANSWER_UNREADABLE.failure("the chain answered no escrow of a deployment")
                })?;
            places[index].escrow = Some(ReplicaEscrow::of_state(
                dseq,
                name.clone(),
                hosting.as_str(),
                state,
            )?);
            if let Some(other) = places[index].dseq.replace(dseq) {
                return Err(differs(
                    name,
                    format!("two open deployments, {other} and {dseq}"),
                    "has one",
                ));
            }
            let settings = spec.map_or_else(Vec::new, |spec| group_differs(spec, wanted, &name));
            if !settings.is_empty() {
                return Err(Error::BucketSettingsDiffer {
                    address: address.to_owned(),
                    differs: settings.join(", "),
                }
                .into());
            }
        }

        for (index, place) in places.iter_mut().enumerate() {
            let Some(dseq) = place.dseq else { continue };
            let name = place_name(index);
            let mut open = Vec::new();
            for held in leases_of(chain, hosting, dseq)
                .await
                .map_err(Failure::from)?
            {
                let state = lease::State::try_from(held.state).map_err(|_| {
                    NODE_ANSWER_UNREADABLE.failure(format!(
                        "the chain answered the lease state {}, which the market has not",
                        held.state
                    ))
                })?;
                match state {
                    // A closed lease leaves a deployment whose group is open open, for a new order;
                    // one whose group is paused is told below, once its leases are all read.
                    lease::State::Closed => {}
                    // Payable while the provider reclaims it, and not one a replica lasts at; and
                    // one whose escrow ran out is closed as the market's hooks close it.
                    lease::State::Reclaiming | lease::State::InsufficientFunds => {
                        return Err(unusable(name, state));
                    }
                    lease::State::Active => open.push(held),
                    lease::State::Invalid => {
                        return Err(NODE_ANSWER_UNREADABLE
                            .failure("the chain answered a lease with no state")
                            .into());
                    }
                }
            }
            let held = match open.as_slice() {
                [] => continue,
                [held] => held,
                _ => {
                    return Err(differs(
                        name,
                        format!("several leases at the deployment {dseq}"),
                        "has one",
                    ));
                }
            };
            let Some(id) = held.id.as_ref() else {
                return Err(NODE_ANSWER_UNREADABLE
                    .failure("the chain answered a lease with no identifier")
                    .into());
            };
            // A lease that lasts is no lease of a paused group.
            place.paused = false;
            match (wanted.providers[index], index) {
                (Some(named), _) if named != id.provider => {
                    return Err(differs(
                        name,
                        format!("a lease at the provider {}", id.provider),
                        &format!("names the provider {named}"),
                    ));
                }
                (None, index) if index > 0 && id.provider == wanted.primary => {
                    return Err(differs(
                        name,
                        format!("a lease at the primary's provider {}", id.provider),
                        "puts the default backup at another provider",
                    ));
                }
                _ => {
                    place.lease = Some(lease_of_lease(id));
                    place.lease_price = held
                        .price
                        .as_ref()
                        .map(|price| price.amount.parse::<u128>())
                        .transpose()
                        .map_err(|_| {
                            NODE_ANSWER_UNREADABLE.failure(
                                "the chain answered a lease with a price that is no amount",
                            )
                        })?;
                    if place.lease_price == Some(0) {
                        return Err(lease_at_price_zero(dseq).into());
                    }
                    if let Some(escrow) = &mut place.escrow {
                        escrow.provider = Some(id.provider.clone());
                        escrow.price = place.lease_price;
                    }
                }
            }
        }

        // A lease whose escrow ran out lies at a deployment that is closed by then, which the read
        // above does not see: it is the place's, unless the place has another active deployment
        // since. The read of the active deployments may have been answered before the block in
        // which the escrow ran out, so a place whose active deployment is this very one is not
        // covered by it. Each deployment is looked up once.
        let mut looked_up = BTreeSet::new();
        for held in leases_in_state(
            chain,
            hosting,
            lease::State::InsufficientFunds.as_str_name(),
        )
        .await
        .map_err(Failure::from)?
        {
            let Some(dseq) = held.id.as_ref().map(|id| id.dseq) else {
                return Err(NODE_ANSWER_UNREADABLE
                    .failure("the chain answered a lease with no identifier")
                    .into());
            };
            if !looked_up.insert(dseq) {
                continue;
            }
            for entry in deployments_of(chain, hosting, dseq)
                .await
                .map_err(Failure::from)?
            {
                if entry.deployment.is_none_or(|found| *found.hash != *hash) {
                    continue;
                }
                let name = entry
                    .groups
                    .first()
                    .and_then(|group| group.group_spec.as_ref())
                    .map(|spec| spec.name.clone())
                    .unwrap_or_default();
                let covered = (0..places.len())
                    .find(|index| place_name(*index) == name)
                    .is_some_and(|index| places[index].dseq.is_some_and(|active| active != dseq));
                if !covered {
                    return Err(unusable(name, lease::State::InsufficientFunds));
                }
            }
        }

        for replica in replicas(chain, bucket_id).await.map_err(Failure::from)? {
            let lease = replica.lease.clone().unwrap_or_default();
            // A replica at the lease the provider closed stays only when the bucket had a leader
            // (RETAINED): the place cannot be made good by repeating `mb`.
            if let Some(index) = places
                .iter()
                .position(|held| held.paused && held.dseq == Some(lease.dseq))
            {
                return Err(unusable(place_name(index), lease::State::Closed));
            }
            let index = places
                .iter()
                .position(|held| held.lease.as_ref() == Some(&lease));
            let state = ReplicaState::of_chain(replica.state).ok_or_else(|| {
                NODE_ANSWER_UNREADABLE.failure(format!(
                    "the chain answered the replica state {}, which XS3 has not",
                    replica.state
                ))
            })?;
            let place = index.map_or_else(|| format!("at {}", lease.provider), place_name);
            match (index, state) {
                (_, ReplicaState::Retained) => {
                    return Err(differs(
                        place,
                        format!("a RETAINED replica at the provider {}", lease.provider),
                        "has none",
                    ));
                }
                (None, _) => {
                    return Err(differs(
                        place,
                        format!("a replica at the lease of the deployment {}", lease.dseq),
                        "places none there",
                    ));
                }
                (Some(index), state) => places[index].replica = Some(state),
            }
        }

        // The chain writes a primary that is not set as the empty lease.
        let primary = record
            .bucket
            .primary
            .as_ref()
            .filter(|primary| **primary != LeaseId::default());
        let primary_place = primary.and_then(|primary| {
            places
                .iter()
                .position(|place| place.lease.as_ref() == Some(primary))
        });
        let primary_set = primary.is_some();

        Ok(Self {
            bucket: Some(record),
            places,
            primary_set,
            primary_place,
        })
    }
}
