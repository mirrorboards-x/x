//! What the steps of a replica leave in the answer of a command (XS-8, XS-12, XS-13): a replica's
//! deployment and the state `x` knows of it, the replica declared at its lease, a replica that got
//! no bid, a deposit into an escrow, and the failure that stops the steps after the bucket exists,
//! which is part of the answer and no error. `mb` answers with them, and so does every command that
//! makes a replica.

use korea_core::neutral::{CallError, OperationError, Refused};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Coin, DecimalString, Failure, Transaction};
use x_ports::chain::{ChainError, Submitted};

use crate::bucket::ReplicaState;

/// A replica that got no bid, and why: its deployment is closed and its deposit is back.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbMissingBid)]
pub struct MissingBid {
    /// The provider that was named and did not bid; `null` for the default backup.
    pub provider: Option<String>,
    pub reason: String,
}

/// What `x` knows of a replica's deployment on the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3MbDeploymentState)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentState {
    /// The deployment is open, with its deposit in escrow.
    Open,
    /// The deployment was closed and its deposit returned.
    Closed,
    /// The transaction that made or changed it ended with an outcome `x` does not know.
    Unknown,
}

/// What `x` knows of the replica declared at a lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3MbReplicaState)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredState {
    /// The chain holds the replica, learning the bucket.
    Learning,
    /// The chain holds the replica, and it votes.
    Voting,
    /// The chain holds the replica, and it left the bucket.
    Retained,
    /// The transaction that declared the replica, or the one that set the primary, ended with an
    /// outcome `x` does not know, so what the chain holds of the replica is not known: it may be
    /// declared, and its state is not read.
    Unknown,
}

impl From<ReplicaState> for DeclaredState {
    fn from(state: ReplicaState) -> Self {
        match state {
            ReplicaState::Learning => Self::Learning,
            ReplicaState::Voting => Self::Voting,
            ReplicaState::Retained => Self::Retained,
        }
    }
}

/// The deployment of a replica, and the lease that took a bid for it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbReplica)]
pub struct MadeReplica {
    /// The sequence of its deployment, owned by the hosting account.
    pub dseq: DecimalString,
    pub state: DeploymentState,
    /// The provider whose bid it leased; `null` when no lease was made.
    pub provider: Option<String>,
    /// What the chain holds of the replica declared at the lease: `learning` until the provider's
    /// server confirms it, then `voting`; `unknown` when the transaction that declared it, or the
    /// one that set the primary, has an outcome `x` does not know; `null` when it is not declared.
    pub replica_state: Option<DeclaredState>,
    /// Whether the bucket's primary is the lease of this replica: set right after the
    /// declarations, before the replicas vote.
    pub primary: bool,
}

/// Why the answer is not whole once the bucket exists.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbFailure)]
pub struct MadeFailure {
    /// The code of the error the failure would have been: `chain_refused`,
    /// `replicas_gas_over_expected`, `replica_block_missing`, `cancelled`, `node_answer_unreadable`, or the code of a failed
    /// read.
    pub code: String,
    /// What failed. For a transaction whose outcome is unknown it names the transaction's hash.
    pub message: String,
}

impl MadeFailure {
    pub(crate) fn of_failure(failure: Failure) -> Self {
        Self::of_call_error(CallError::from(failure))
    }

    /// The failure of a transaction a block took whose answer `x` cannot show (a number over
    /// 2^53): the message names the transaction, which is on the chain.
    pub(crate) fn of_landed_unreadable(what: &str, hash: &str, failure: Failure) -> Self {
        let found = Self::of_failure(failure);

        Self {
            message: format!(
                "{what} is on the chain in the transaction {hash}, and its answer cannot be \
                 shown: {}",
                found.message
            ),
            ..found
        }
    }

    /// This failure, which came first, and the `later` one that followed it: the code and the
    /// message of the later, and the message of this one after it, so that neither is lost.
    pub(crate) fn then(self, later: Self) -> Self {
        Self {
            message: format!("{}; earlier: {}", later.message, self.message),
            ..later
        }
    }

    pub(crate) fn of<E: OperationError>(refused: Refused<E>) -> Self {
        Self::of_call_error(refused.into_call_error())
    }

    fn of_call_error(error: CallError) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

/// The transaction a block took as an answer shows it. A number of its answer over 2^53 is no
/// failure of the step: the transaction is on the chain, so the failure names it as what `what`
/// did.
pub(crate) fn shown(submitted: &Submitted, what: &str) -> Result<Transaction, Failure> {
    submitted.transaction().map_err(|unreadable| Failure {
        message: MadeFailure::of_landed_unreadable(what, &submitted.hash, unreadable.clone())
            .message,
        ..unreadable
    })
}

/// What a deposit of a repeat put into the escrow of a replica.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = S3MbToppedUp)]
pub struct ToppedUp {
    pub place: String,
    pub dseq: DecimalString,
    pub amount: Coin,
}

/// The failure of a transaction, and for one whose outcome is unknown the hash of the transaction
/// that may be in a block, which a person needs to look it up: some failures carry it in their
/// message already.
pub(crate) fn unknown_with_its_hash(error: ChainError) -> Failure {
    match error {
        ChainError::OutcomeUnknown { hash, failure, .. } if !failure.message.contains(&hash) => {
            Failure {
                message: format!(
                    "{} (the transaction {hash} may be on the chain)",
                    failure.message
                ),
                ..failure
            }
        }
        error => Failure::from(error),
    }
}
