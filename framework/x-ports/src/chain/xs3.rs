//! The XS3 module of Aura (`xs3/v1`, SDK 93434f43) where more than one layer of `x` reads it: the
//! router `s3` reads buckets, replicas and epoch keys, the check of an envelope in a deployment
//! plan reads a bucket by its `ref` (x-spec X-67), and the substitute node answers the same
//! queries and errors. Each is declared here once, in the lowest layer that needs it:
//!
//! - the module's [`QueryMethod`]s, each with its request and response of `aura.xs3.v1`;
//! - the module's [`RegisteredError`]s, codes 2 to 30 of `xs3/v1/errors.go`, in one table
//!   ([`ERRORS`]); code 1 of every module is the SDK's own;
//! - typed reads: a bucket by identifier, address, ref or lease with its `stale` flag
//!   ([`BucketRecord`]), the buckets of an identity or an organization, replicas, epoch keys,
//!   wrapped keys, the module's parameters and an organization's funds.
//!
//! A bucket is read by the text of its address (XS-5) or of its ref (XS-68), as the chain takes
//! them. The framework does not parse either: only the router `s3` depends on `xs3-format` (X-5),
//! and its parsers (FORMAT.md §29) give the texts the readers below take.
//!
//! A read of one object gives `Ok(None)` when the chain answers that the object is not there, with
//! the module's own error and not with a refusal of the SDK that another object could also be
//! the cause of; any other refusal is the [`ChainError`] as it is, for a router to map through
//! [`ERRORS`]. [`bucket_of_ref`] is the read of a router that cannot go on without the bucket: it
//! gives the failure `bucket_not_found`.
//!
//! `EpochKey`, `EpochKeys` and `WrappedKeys` answer only for a bucket with custody `owner`; the
//! chain refuses another with [`CUSTODY_MISMATCH`] (XS-54).

pub mod failures;

use aura_chain_sdk::aura::xs3::v1::{
    Bucket, BucketEntry, BucketFunds, EpochKey, LeaseId, Params, QueryBucketByAddressRequest,
    QueryBucketByAddressResponse, QueryBucketByLeaseRequest, QueryBucketByLeaseResponse,
    QueryBucketByRefRequest, QueryBucketByRefResponse, QueryBucketRequest, QueryBucketResponse,
    QueryBucketsByIdentityRequest, QueryBucketsByIdentityResponse,
    QueryBucketsByOrganizationRequest, QueryBucketsByOrganizationResponse, QueryBucketsRequest,
    QueryBucketsResponse, QueryEpochKeyRequest, QueryEpochKeyResponse, QueryEpochKeysRequest,
    QueryEpochKeysResponse, QueryOrganizationFundsRequest, QueryOrganizationFundsResponse,
    QueryParamsRequest, QueryParamsResponse, QueryReplicasByProviderRequest,
    QueryReplicasByProviderResponse, QueryReplicasRequest, QueryReplicasResponse,
    QueryWrappedKeysRequest, QueryWrappedKeysResponse, Replica, ReplicaState, WrappedKeys,
};
use prost::Message;
use x_core::{Address, Failure};

use self::failures::BUCKET_MISSING;
use super::failures::NODE_ANSWER_UNREADABLE;
use super::{ChainError, ChainRead, QueryMethod, RegisteredError};

/// The codespace of the XS3 module.
pub const CODESPACE: &str = "xs3";

/// A bucket of an identifier, also a tombstone.
pub const BUCKET: QueryMethod<QueryBucketRequest, QueryBucketResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/Bucket");

/// The bucket that carries the name of an address now, never a tombstone (XS-5).
pub const BUCKET_BY_ADDRESS: QueryMethod<
    QueryBucketByAddressRequest,
    QueryBucketByAddressResponse,
> = QueryMethod::new("/aura.xs3.v1.Query/BucketByAddress");

/// The bucket of a ref, also a tombstone (XS-68).
pub const BUCKET_BY_REF: QueryMethod<QueryBucketByRefRequest, QueryBucketByRefResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/BucketByRef");

/// The bucket of the replica of a lease, never a tombstone.
pub const BUCKET_BY_LEASE: QueryMethod<QueryBucketByLeaseRequest, QueryBucketByLeaseResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/BucketByLease");

/// Every bucket, in pages.
pub const BUCKETS: QueryMethod<QueryBucketsRequest, QueryBucketsResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/Buckets");

/// The buckets of an identity, tombstones included, in pages.
pub const BUCKETS_BY_IDENTITY: QueryMethod<
    QueryBucketsByIdentityRequest,
    QueryBucketsByIdentityResponse,
> = QueryMethod::new("/aura.xs3.v1.Query/BucketsByIdentity");

/// The buckets of an organization that are no tombstones, in pages.
pub const BUCKETS_BY_ORGANIZATION: QueryMethod<
    QueryBucketsByOrganizationRequest,
    QueryBucketsByOrganizationResponse,
> = QueryMethod::new("/aura.xs3.v1.Query/BucketsByOrganization");

/// The sum of the deposits and reserves of an organization (XS-59).
pub const ORGANIZATION_FUNDS: QueryMethod<
    QueryOrganizationFundsRequest,
    QueryOrganizationFundsResponse,
> = QueryMethod::new("/aura.xs3.v1.Query/OrganizationFunds");

/// The replicas of a bucket.
pub const REPLICAS: QueryMethod<QueryReplicasRequest, QueryReplicasResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/Replicas");

/// The replicas of a provider, in pages.
pub const REPLICAS_BY_PROVIDER: QueryMethod<
    QueryReplicasByProviderRequest,
    QueryReplicasByProviderResponse,
> = QueryMethod::new("/aura.xs3.v1.Query/ReplicasByProvider");

/// The record of one epoch of a bucket with custody `owner` (XS-54).
pub const EPOCH_KEY: QueryMethod<QueryEpochKeyRequest, QueryEpochKeyResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/EpochKey");

/// The records of every epoch of a bucket with custody `owner`, in pages.
pub const EPOCH_KEYS: QueryMethod<QueryEpochKeysRequest, QueryEpochKeysResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/EpochKeys");

/// The wrapped keys of the current epoch of a bucket with custody `owner`.
pub const WRAPPED_KEYS: QueryMethod<QueryWrappedKeysRequest, QueryWrappedKeysResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/WrappedKeys");

/// The module's parameters.
pub const PARAMS: QueryMethod<QueryParamsRequest, QueryParamsResponse> =
    QueryMethod::new("/aura.xs3.v1.Query/Params");

const fn error(code: u32, description: &'static str) -> RegisteredError {
    RegisteredError {
        codespace: CODESPACE,
        code,
        description,
    }
}

/// The errors of the module, as `xs3/v1/errors.go` registers them.
pub const BUCKET_NOT_FOUND: RegisteredError = error(2, "bucket not found");
pub const BUCKET_NAME_TAKEN: RegisteredError = error(3, "bucket name taken");
pub const INVALID_BUCKET: RegisteredError = error(4, "invalid bucket");
pub const ADDRESS_TOO_LONG: RegisteredError = error(5, "address too long");
pub const BUCKET_DESTROYED: RegisteredError = error(6, "bucket destroyed");
pub const REPLICA_NOT_FOUND: RegisteredError = error(7, "replica not found");
pub const REPLICA_STATE: RegisteredError = error(8, "replica in wrong state");
pub const LEASE_TAKEN: RegisteredError = error(9, "lease taken");
pub const PROVIDER_HAS_REPLICA: RegisteredError = error(10, "provider has replica");
pub const NOT_REPLICA_DEPLOYMENT: RegisteredError = error(11, "not a replica deployment");
pub const RECLAMATION_TOO_SHORT: RegisteredError = error(12, "reclamation window too short");
pub const LEASE_CLOSED: RegisteredError = error(13, "lease closed");
pub const INVALID_CERTIFICATE: RegisteredError = error(14, "invalid certificate");
pub const NO_LEADING_REPLICA: RegisteredError = error(15, "no leading replica would remain");
pub const EPOCH_MISMATCH: RegisteredError = error(16, "epoch mismatch");
pub const TOO_MANY_REPLICAS: RegisteredError = error(17, "too many replicas");
pub const NOT_ALLOWED: RegisteredError = error(18, "not allowed");
pub const LEASE_RECLAIMING: RegisteredError = error(19, "lease reclaiming");
pub const INVALID_OWNER_KEY: RegisteredError = error(20, "invalid owner key");
pub const TOO_MANY_RECIPIENTS: RegisteredError = error(21, "too many recipients");
pub const CUSTODY_MISMATCH: RegisteredError = error(22, "custody mismatch");
pub const BUCKET_STALE: RegisteredError = error(23, "bucket stale");
pub const BUCKET_DELETED: RegisteredError = error(24, "bucket deleted");
pub const BUCKET_REF_TAKEN: RegisteredError = error(25, "bucket ref taken");
pub const BLOCKED_ADDRESS: RegisteredError = error(26, "blocked address");
pub const REPLICA_MODE: RegisteredError = error(27, "replica mode does not allow the message");
pub const INVALID_PARAMS: RegisteredError = error(28, "invalid params");
pub const EPOCH_KEY_NOT_FOUND: RegisteredError = error(29, "epoch key not found");
pub const RESTORE_REFUSED: RegisteredError = error(30, "restore refused");

/// The one table of the errors the XS3 module refuses with, in the order of their codes. A
/// refusal is mapped through it ([`ChainRefusal::registered_in`](super::ChainRefusal::registered_in)).
pub const ERRORS: &[RegisteredError] = &[
    BUCKET_NOT_FOUND,
    BUCKET_NAME_TAKEN,
    INVALID_BUCKET,
    ADDRESS_TOO_LONG,
    BUCKET_DESTROYED,
    REPLICA_NOT_FOUND,
    REPLICA_STATE,
    LEASE_TAKEN,
    PROVIDER_HAS_REPLICA,
    NOT_REPLICA_DEPLOYMENT,
    RECLAMATION_TOO_SHORT,
    LEASE_CLOSED,
    INVALID_CERTIFICATE,
    NO_LEADING_REPLICA,
    EPOCH_MISMATCH,
    TOO_MANY_REPLICAS,
    NOT_ALLOWED,
    LEASE_RECLAIMING,
    INVALID_OWNER_KEY,
    TOO_MANY_RECIPIENTS,
    CUSTODY_MISMATCH,
    BUCKET_STALE,
    BUCKET_DELETED,
    BUCKET_REF_TAKEN,
    BLOCKED_ADDRESS,
    REPLICA_MODE,
    INVALID_PARAMS,
    EPOCH_KEY_NOT_FOUND,
    RESTORE_REFUSED,
];

/// A bucket and whether it is stale: it belongs to the seller of its organization after a
/// takeover in the `IDENTITY` mode (XS-57).
#[derive(Debug, Clone, PartialEq)]
pub struct BucketRecord {
    pub bucket: Bucket,
    pub stale: bool,
}

impl BucketRecord {
    fn of(method: &str, bucket: Option<Bucket>, stale: bool) -> Result<Self, ChainError> {
        bucket
            .map(|bucket| Self { bucket, stale })
            .ok_or_else(|| unreadable(format!("the answer to {method} holds no bucket")))
    }

    fn of_entry(method: &str, entry: BucketEntry) -> Result<Self, ChainError> {
        Self::of(method, entry.bucket, entry.stale)
    }
}

fn unreadable(message: String) -> ChainError {
    ChainError::Failed(NODE_ANSWER_UNREADABLE.failure(message))
}

/// The answer to `request`, or `None` when the chain refuses with one of `absent`, the module's
/// errors that say the object asked for is not there. A refusal is first found in the whole of
/// [`ERRORS`], so a log that holds one of `absent` and a later error of the module is that later
/// error, a refusal.
async fn read_one<Request, Response>(
    chain: &ChainRead,
    method: QueryMethod<Request, Response>,
    request: &Request,
    absent: &[RegisteredError],
) -> Result<Option<Response>, ChainError>
where
    Request: Message,
    Response: Message + Default,
{
    match chain.query(method, request).await {
        Ok(response) => Ok(Some(response)),
        Err(ChainError::Refused(refusal)) => match refusal.registered_in(ERRORS) {
            Some(error) if absent.contains(error) => Ok(None),
            _ => Err(ChainError::Refused(refusal)),
        },
        Err(error) => Err(error),
    }
}

/// The bucket of an identifier, a tombstone included.
pub async fn bucket(chain: &ChainRead, bucket_id: u64) -> Result<Option<BucketRecord>, ChainError> {
    let request = QueryBucketRequest { bucket_id };

    read_one(chain, BUCKET, &request, &[BUCKET_NOT_FOUND])
        .await?
        .map(|answer| BucketRecord::of(BUCKET.path(), answer.bucket, answer.stale))
        .transpose()
}

/// The bucket that carries the name of `address` now; `None` also when the organization does not
/// exist (XS-5).
pub async fn bucket_by_address(
    chain: &ChainRead,
    address: &str,
) -> Result<Option<BucketRecord>, ChainError> {
    let request = QueryBucketByAddressRequest {
        address: address.to_owned(),
    };

    read_one(chain, BUCKET_BY_ADDRESS, &request, &[BUCKET_NOT_FOUND])
        .await?
        .map(|answer| BucketRecord::of(BUCKET_BY_ADDRESS.path(), answer.bucket, answer.stale))
        .transpose()
}

/// The bucket of a ref, a tombstone included.
pub async fn bucket_by_ref(
    chain: &ChainRead,
    reference: &str,
) -> Result<Option<BucketRecord>, ChainError> {
    let request = QueryBucketByRefRequest {
        r#ref: reference.to_owned(),
    };

    read_one(chain, BUCKET_BY_REF, &request, &[BUCKET_NOT_FOUND])
        .await?
        .map(|answer| BucketRecord::of(BUCKET_BY_REF.path(), answer.bucket, answer.stale))
        .transpose()
}

/// The bucket of the replica of `lease`. A lease without a replica is [`REPLICA_NOT_FOUND`] in
/// the chain (`BucketByLease` has no bucket to miss), and here `None`.
pub async fn bucket_by_lease(
    chain: &ChainRead,
    lease: LeaseId,
) -> Result<Option<BucketRecord>, ChainError> {
    let request = QueryBucketByLeaseRequest { lease: Some(lease) };

    read_one(chain, BUCKET_BY_LEASE, &request, &[REPLICA_NOT_FOUND])
        .await?
        .map(|answer| BucketRecord::of(BUCKET_BY_LEASE.path(), answer.bucket, answer.stale))
        .transpose()
}

/// The bucket of a ref for a read that cannot go on without it, as the check of an envelope in a
/// deployment plan reads it (X-67): `bucket_not_found` when the chain has none, any other
/// refusal as `chain_refused`.
pub async fn bucket_of_ref(chain: &ChainRead, reference: &str) -> Result<BucketRecord, Failure> {
    bucket_by_ref(chain, reference)
        .await
        .map_err(Failure::from)?
        .ok_or_else(|| {
            BUCKET_MISSING.failure(format!("the chain has no bucket of the ref {reference}"))
        })
}

fn records(method: &str, entries: Vec<BucketEntry>) -> Result<Vec<BucketRecord>, ChainError> {
    entries
        .into_iter()
        .map(|entry| BucketRecord::of_entry(method, entry))
        .collect()
}

/// Every bucket, tombstones included.
pub async fn buckets(chain: &ChainRead) -> Result<Vec<BucketRecord>, ChainError> {
    let entries = chain
        .query_every_page(
            BUCKETS,
            |pagination| QueryBucketsRequest {
                pagination: Some(pagination),
            },
            |response| (response.entries, response.pagination),
        )
        .await?;

    records(BUCKETS.path(), entries)
}

/// The buckets of an identity, tombstones included.
pub async fn buckets_by_identity(
    chain: &ChainRead,
    identity_id: u64,
) -> Result<Vec<BucketRecord>, ChainError> {
    let entries = chain
        .query_every_page(
            BUCKETS_BY_IDENTITY,
            |pagination| QueryBucketsByIdentityRequest {
                identity_id,
                pagination: Some(pagination),
            },
            |response| (response.entries, response.pagination),
        )
        .await?;

    records(BUCKETS_BY_IDENTITY.path(), entries)
}

/// The buckets of an organization that are no tombstones.
pub async fn buckets_by_organization(
    chain: &ChainRead,
    organization_id: u64,
) -> Result<Vec<BucketRecord>, ChainError> {
    let entries = chain
        .query_every_page(
            BUCKETS_BY_ORGANIZATION,
            |pagination| QueryBucketsByOrganizationRequest {
                organization_id,
                pagination: Some(pagination),
            },
            |response| (response.entries, response.pagination),
        )
        .await?;

    records(BUCKETS_BY_ORGANIZATION.path(), entries)
}

/// The sum of the deposits and reserves of an organization under its current `control_epoch`.
pub async fn organization_funds(
    chain: &ChainRead,
    organization_id: u64,
) -> Result<BucketFunds, ChainError> {
    let request = QueryOrganizationFundsRequest { organization_id };

    chain
        .query(ORGANIZATION_FUNDS, &request)
        .await?
        .funds
        .ok_or_else(|| {
            unreadable(format!(
                "the answer to {} holds no funds",
                ORGANIZATION_FUNDS.path()
            ))
        })
}

/// The replicas of a bucket.
pub async fn replicas(chain: &ChainRead, bucket_id: u64) -> Result<Vec<Replica>, ChainError> {
    let request = QueryReplicasRequest { bucket_id };

    Ok(chain.query(REPLICAS, &request).await?.replicas)
}

/// The replicas of a provider, given by its address.
pub async fn replicas_by_provider(
    chain: &ChainRead,
    provider: &Address,
) -> Result<Vec<Replica>, ChainError> {
    chain
        .query_every_page(
            REPLICAS_BY_PROVIDER,
            |pagination| QueryReplicasByProviderRequest {
                provider: provider.to_string(),
                pagination: Some(pagination),
            },
            |response| (response.replicas, response.pagination),
        )
        .await
}

/// The record of an epoch; `None` for an epoch without a record ([`EPOCH_KEY_NOT_FOUND`]). A
/// bucket that is none or has custody `platform` is the chain's refusal.
pub async fn epoch_key(
    chain: &ChainRead,
    bucket_id: u64,
    epoch: u64,
) -> Result<Option<EpochKey>, ChainError> {
    let request = QueryEpochKeyRequest { bucket_id, epoch };

    read_one(chain, EPOCH_KEY, &request, &[EPOCH_KEY_NOT_FOUND])
        .await?
        .map(|answer| {
            answer.epoch_key.ok_or_else(|| {
                unreadable(format!(
                    "the answer to {} holds no epoch key",
                    EPOCH_KEY.path()
                ))
            })
        })
        .transpose()
}

/// The records of every epoch of a bucket, in the order of the epochs.
pub async fn epoch_keys(chain: &ChainRead, bucket_id: u64) -> Result<Vec<EpochKey>, ChainError> {
    chain
        .query_every_page(
            EPOCH_KEYS,
            |pagination| QueryEpochKeysRequest {
                bucket_id,
                pagination: Some(pagination),
            },
            |response| (response.epoch_keys, response.pagination),
        )
        .await
}

/// The wrapped keys of the current epoch: epoch 0 and no keys before the bucket's first key (the
/// chain always answers a value, empty before it).
pub async fn wrapped_keys(chain: &ChainRead, bucket_id: u64) -> Result<WrappedKeys, ChainError> {
    let request = QueryWrappedKeysRequest { bucket_id };

    Ok(chain
        .query(WRAPPED_KEYS, &request)
        .await?
        .wrapped_keys
        .unwrap_or_default())
}

/// The module's parameters.
pub async fn params(chain: &ChainRead) -> Result<Params, ChainError> {
    chain
        .query(PARAMS, &QueryParamsRequest {})
        .await?
        .params
        .ok_or_else(|| unreadable(format!("the answer to {} holds no params", PARAMS.path())))
}

impl ChainRead {
    /// The replicas of the bucket `bucket_id`, looked at after the host's poll interval until
    /// every replica of `leases` is `VOTING` or the host's vote wait has passed on the call's
    /// clock; what was seen last is given either way. A lease the bucket has no replica of is not
    /// voting. The chain gives a provider's server no time to learn the bucket and confirm, so
    /// the host gives it this one.
    pub async fn wait_for_votes(
        &self,
        bucket_id: u64,
        leases: &[LeaseId],
    ) -> Result<Vec<Replica>, Failure> {
        let context = self.context();
        let started = self.clock.monotonic();

        loop {
            let seen = replicas(self, bucket_id).await.map_err(Failure::from)?;
            let voting = |lease: &LeaseId| {
                seen.iter().any(|replica| {
                    replica.lease.as_ref() == Some(lease)
                        && replica.state == ReplicaState::Voting as i32
                })
            };
            if leases.iter().all(voting)
                || self.clock.monotonic().saturating_sub(started) >= self.limits.vote_wait
            {
                return Ok(seen);
            }

            context
                .until_cancelled(async {
                    self.network.pause(self.limits.poll_interval).await;
                    Ok(())
                })
                .await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use prost::Name;

    use super::*;
    use crate::chain::ChainRefusal;

    fn refusal(codespace: &str, code: u32, log: &str) -> ChainRefusal {
        ChainRefusal {
            codespace: codespace.to_owned(),
            code,
            log: log.to_owned(),
        }
    }

    /// One test per error of `xs3/v1/errors.go` (SDK 93434f43), written out here from that file,
    /// not taken from the table under test: its codespace, code and description, and that the
    /// chain's two ways of giving it, in a block and wrapped in a query, both find it.
    macro_rules! registered_errors {
        ($($test:ident = $constant:ident, $code:expr, $description:expr;)*) => {
            $(
                #[test]
                fn $test() {
                    let expected = RegisteredError {
                        codespace: "xs3",
                        code: $code,
                        description: $description,
                    };
                    assert_eq!($constant, expected);
                    assert_eq!(ERRORS[($code - 2) as usize], expected);

                    let in_the_block = refusal(
                        "xs3",
                        $code,
                        &format!("failed to execute message; message index: 0: {}", $description),
                    );
                    let in_a_query = refusal(
                        "sdk",
                        18,
                        &format!("ref \"bxx\": {}: invalid request", $description),
                    );
                    assert_eq!(in_the_block.registered_in(ERRORS), Some(&expected));
                    assert_eq!(in_a_query.registered_in(ERRORS), Some(&expected));
                }
            )*
        };
    }

    registered_errors! {
        bucket_not_found = BUCKET_NOT_FOUND, 2, "bucket not found";
        bucket_name_taken = BUCKET_NAME_TAKEN, 3, "bucket name taken";
        invalid_bucket = INVALID_BUCKET, 4, "invalid bucket";
        address_too_long = ADDRESS_TOO_LONG, 5, "address too long";
        bucket_destroyed = BUCKET_DESTROYED, 6, "bucket destroyed";
        replica_not_found = REPLICA_NOT_FOUND, 7, "replica not found";
        replica_state = REPLICA_STATE, 8, "replica in wrong state";
        lease_taken = LEASE_TAKEN, 9, "lease taken";
        provider_has_replica = PROVIDER_HAS_REPLICA, 10, "provider has replica";
        not_replica_deployment = NOT_REPLICA_DEPLOYMENT, 11, "not a replica deployment";
        reclamation_too_short = RECLAMATION_TOO_SHORT, 12, "reclamation window too short";
        lease_closed = LEASE_CLOSED, 13, "lease closed";
        invalid_certificate = INVALID_CERTIFICATE, 14, "invalid certificate";
        no_leading_replica = NO_LEADING_REPLICA, 15, "no leading replica would remain";
        epoch_mismatch = EPOCH_MISMATCH, 16, "epoch mismatch";
        too_many_replicas = TOO_MANY_REPLICAS, 17, "too many replicas";
        not_allowed = NOT_ALLOWED, 18, "not allowed";
        lease_reclaiming = LEASE_RECLAIMING, 19, "lease reclaiming";
        invalid_owner_key = INVALID_OWNER_KEY, 20, "invalid owner key";
        too_many_recipients = TOO_MANY_RECIPIENTS, 21, "too many recipients";
        custody_mismatch = CUSTODY_MISMATCH, 22, "custody mismatch";
        bucket_stale = BUCKET_STALE, 23, "bucket stale";
        bucket_deleted = BUCKET_DELETED, 24, "bucket deleted";
        bucket_ref_taken = BUCKET_REF_TAKEN, 25, "bucket ref taken";
        blocked_address = BLOCKED_ADDRESS, 26, "blocked address";
        replica_mode = REPLICA_MODE, 27, "replica mode does not allow the message";
        invalid_params = INVALID_PARAMS, 28, "invalid params";
        epoch_key_not_found = EPOCH_KEY_NOT_FOUND, 29, "epoch key not found";
        restore_refused = RESTORE_REFUSED, 30, "restore refused";
    }

    #[test]
    fn the_table_lists_codes_2_to_30_once_each() {
        let codes: Vec<u32> = ERRORS.iter().map(|error| error.code).collect();
        assert_eq!(codes, (2..=30).collect::<Vec<u32>>());

        let descriptions: BTreeSet<&str> = ERRORS.iter().map(|error| error.description).collect();
        assert_eq!(descriptions.len(), ERRORS.len());
        assert!(ERRORS.iter().all(|error| error.codespace == CODESPACE));
    }

    fn method_is<Request: Name, Response: Name>(
        method: QueryMethod<Request, Response>,
        name: &str,
    ) {
        assert_eq!(method.path(), format!("/aura.xs3.v1.Query/{name}"));
        assert_eq!(
            Request::type_url(),
            format!("/aura.xs3.v1.Query{name}Request")
        );
        assert_eq!(
            Response::type_url(),
            format!("/aura.xs3.v1.Query{name}Response")
        );
    }

    #[test]
    fn every_method_has_the_path_and_the_types_of_its_name() {
        method_is(BUCKET, "Bucket");
        method_is(BUCKET_BY_ADDRESS, "BucketByAddress");
        method_is(BUCKET_BY_REF, "BucketByRef");
        method_is(BUCKET_BY_LEASE, "BucketByLease");
        method_is(BUCKETS, "Buckets");
        method_is(BUCKETS_BY_IDENTITY, "BucketsByIdentity");
        method_is(BUCKETS_BY_ORGANIZATION, "BucketsByOrganization");
        method_is(ORGANIZATION_FUNDS, "OrganizationFunds");
        method_is(REPLICAS, "Replicas");
        method_is(REPLICAS_BY_PROVIDER, "ReplicasByProvider");
        method_is(EPOCH_KEY, "EpochKey");
        method_is(EPOCH_KEYS, "EpochKeys");
        method_is(WRAPPED_KEYS, "WrappedKeys");
        method_is(PARAMS, "Params");
    }

    /// The paths of the SDK's generated gRPC client are the paths of this module's methods, and
    /// no query of the SDK is left out.
    #[test]
    fn the_methods_are_the_queries_of_the_sdk() {
        let client = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../mirrorboards-aura/aura-chain-sdk/rs/src/generated/aura.xs3.v1.tonic.rs"
        ));
        let in_the_sdk: BTreeSet<&str> = client
            .split("from_static(\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .filter(|path| path.starts_with("/aura.xs3.v1.Query/"))
            .collect();
        let here: BTreeSet<&str> = [
            BUCKET.path(),
            BUCKET_BY_ADDRESS.path(),
            BUCKET_BY_REF.path(),
            BUCKET_BY_LEASE.path(),
            BUCKETS.path(),
            BUCKETS_BY_IDENTITY.path(),
            BUCKETS_BY_ORGANIZATION.path(),
            ORGANIZATION_FUNDS.path(),
            REPLICAS.path(),
            REPLICAS_BY_PROVIDER.path(),
            EPOCH_KEY.path(),
            EPOCH_KEYS.path(),
            WRAPPED_KEYS.path(),
            PARAMS.path(),
        ]
        .into();

        assert_eq!(here, in_the_sdk);
    }

    #[test]
    fn the_codespace_is_the_module_s_name() {
        assert_eq!(CODESPACE, "xs3");
        assert_eq!(
            aura_chain_sdk::aura::xs3::v1::Bucket::PACKAGE,
            "aura.xs3.v1"
        );
    }
}
