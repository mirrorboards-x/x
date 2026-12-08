//! The types of the chain that more than one router's contract shows: a coin and a transaction
//! that a block took. A field of the same name has the same type in the whole contract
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
