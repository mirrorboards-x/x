//! The bucket a manager's command works on, read the same way by `rb` and `bucket update` (x-spec
//! X-48): the bucket of the argument, its identity, the organization of the acting key, and the
//! signer of the message the command sends as the bucket's manager ([`crate::manager`]). Every
//! refusal here comes before anything is signed.

use aura_chain_sdk::aura::identity::v1::{Identity, IdentityStatus};
use x_core::{CallContext, Failure};
use x_ports::chain::ChainRead;
use x_ports::chain::identity::identity_acting_as;
use x_ports::chain::subject::organization_of;
use x_ports::chain::xs3::BucketRecord;

use crate::bucket::{Bucket, bucket_named, identity_of};
use crate::manager::{Allowed, Manager};

/// Why the bucket cannot be worked on, in the words of the chain's own conditions.
#[derive(Debug)]
pub(crate) enum Reason {
    /// The acting key is the active key of no identity.
    KeyWithoutIdentity { key: String },
    /// The bucket is of another organization than the acting key's.
    OrganizationMismatch { reason: String },
    /// The bucket belongs to the seller of its organization after a takeover (`ErrBucketStale`,
    /// XS-57): no message acts on it.
    Stale { address: String },
    /// The identity of the bucket or the acting key's is disabled or a tombstone.
    IdentityDisabled { identity: String },
    /// The acting key may not send the message of the bucket's manager.
    NotAllowed {
        identity: String,
        manager: String,
        key: String,
        reason: String,
    },
    /// A read of the chain failed.
    Failed(Failure),
}

impl From<Failure> for Reason {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

/// Why [`read`] gives no bucket to send a message of the bucket's manager to: a refusal of
/// [`Reason`], or the bucket is a tombstone, which a command that sends the message refuses but
/// `rb`, which closes what is left open, does not.
#[derive(Debug)]
pub(crate) enum ReadReason {
    /// The bucket is a tombstone (`ErrBucketDestroyed`).
    Destroyed { address: String },
    /// Any other refusal.
    Refused(Reason),
}

impl<E: Into<Reason>> From<E> for ReadReason {
    fn from(reason: E) -> Self {
        Self::Refused(reason.into())
    }
}

/// The bucket and who acts, before anything is asked of the bucket's manager.
pub(crate) struct Identified {
    pub record: BucketRecord,
    /// `<name>.<organization>`.
    pub address: String,
    /// The identity of the bucket.
    pub identity: Identity,
    /// The identity whose active key is the acting key.
    pub acting: Identity,
}

/// The bucket and what the command needs to know of who acts.
pub(crate) struct Managed {
    pub identified: Identified,
    /// The signer of the message of the bucket's manager, and how it is sent.
    pub signer: Manager,
}

/// The bucket `argument` names, of the organization of the acting key and not stale: a tombstone
/// and a deleted bucket are read too.
pub(crate) async fn identify(
    context: &CallContext,
    chain: &ChainRead,
    argument: &str,
) -> Result<Identified, Reason> {
    let key = context.required_acting_key()?;
    let acting_address = key.acting_address();
    let acting = identity_acting_as(chain, &acting_address)
        .await?
        .ok_or_else(|| Reason::KeyWithoutIdentity {
            key: acting_address.to_string(),
        })?;
    let record = bucket_named(chain, argument).await?;
    let identity = identity_of(chain, record.bucket.identity_id).await?;
    let address = Bucket::of_chain(&record, &identity)?.address;

    let organization = organization_of(&identity.name);
    if organization_of(&acting.name) != organization {
        return Err(Reason::OrganizationMismatch {
            reason: format!(
                "the bucket {address} is of the organization {organization}, and the acting key \
                 is the active key of {}, of the organization {}: act with a key of {organization}",
                acting.name,
                organization_of(&acting.name)
            ),
        });
    }
    if record.stale {
        return Err(Reason::Stale { address });
    }

    Ok(Identified {
        record,
        address,
        identity,
        acting,
    })
}

/// The signer for the acting key to send the message of the type `url` as the manager of the
/// bucket: its identity and the acting key's are enabled, and the key may send it.
pub(crate) async fn signer_for(
    context: &CallContext,
    chain: &ChainRead,
    identified: &Identified,
    url: String,
) -> Result<Manager, Reason> {
    let key = context.required_acting_key()?;
    for checked in [&identified.identity, &identified.acting] {
        if checked.status == IdentityStatus::Disabled as i32
            || checked.status == IdentityStatus::Deleted as i32
        {
            return Err(Reason::IdentityDisabled {
                identity: checked.name.clone(),
            });
        }
    }

    match Manager::read(chain, &identified.identity, key, url).await? {
        Allowed::Yes(signer) => Ok(signer),
        Allowed::No { reason } => Err(Reason::NotAllowed {
            identity: identified.identity.name.clone(),
            manager: identified.identity.active_key.clone(),
            key: key.address().to_string(),
            reason,
        }),
    }
}

/// The bucket `argument` names, for the acting key to send the message of the type `url` as its
/// manager; a tombstone is refused.
pub(crate) async fn read(
    context: &CallContext,
    chain: &ChainRead,
    argument: &str,
    url: String,
) -> Result<Managed, ReadReason> {
    let identified = identify(context, chain, argument).await?;
    if identified.record.bucket.destroyed {
        return Err(ReadReason::Destroyed {
            address: identified.address,
        });
    }
    let signer = signer_for(context, chain, &identified, url).await?;

    Ok(Managed { identified, signer })
}
