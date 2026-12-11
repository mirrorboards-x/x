//! The types of the chain that more than one router's contract shows: a coin, a transaction
//! that a block took and the end of a grant. A field of the same name has the same type in the whole contract
//! (x-spec, "Nazwy").

use korea_core::neutral::{DecimalString, SafeInteger};
use serde::Serialize;
use utoipa::ToSchema;

/// An amount of one denomination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = Coin)]
pub struct Coin {
    /// The denomination, e.g. `uakt`.
    pub denom: String,
    /// The amount in the smallest unit, a decimal integer as text, e.g. `5000000`.
    pub amount: DecimalString,
}

/// A transaction a block took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = Transaction)]
pub struct Transaction {
    /// The transaction's hash, upper-case hex, as the node names it.
    pub hash: String,
    /// The height of the block that took it.
    pub height: SafeInteger,
    /// The gas the transaction asked for.
    pub gas_wanted: SafeInteger,
    /// The gas it used.
    pub gas_used: SafeInteger,
    /// The fee it paid.
    pub fee: Coin,
}

/// The budget subject of a `HostingExecAuthorization` (aura-spec ID-80, BU-3): what spends, as the
/// chain names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = GrantBudgetSubject)]
pub struct BudgetSubject {
    /// `identity` or `service`.
    pub kind: String,
    /// The identifier of the identity or of the service, as the chain assigns it.
    pub id: DecimalString,
}

/// Until when a grant of `x/authz` or `x/feegrant` holds, one of two kinds: until it is
/// revoked, or until a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = GrantExpiration)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GrantExpiration {
    /// No term: the grant holds until it is revoked.
    UntilRevoked,
    /// The grant ends at `time`, RFC 3339 in UTC, e.g. `2027-01-10T00:00:00.000000000Z`.
    At { time: String },
    /// x does not read the shape of the grant, so it does not know whether or when it ends.
    Unknown,
}
