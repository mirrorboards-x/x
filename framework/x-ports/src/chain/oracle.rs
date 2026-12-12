//! The oracle module of Aura where more than one layer reads it: the price the `bme` module swaps
//! at. `bme`'s `GetAggregatedPrice` takes the TWAP of the asset, `akt` for `uakt`, and refuses a
//! feed that is not healthy; the substitute node answers the same query.

use aura_chain_sdk::aura::oracle::v1::{QueryAggregatedPriceRequest, QueryAggregatedPriceResponse};

use super::failures::NODE_ANSWER_UNREADABLE;
use super::{ChainError, ChainRead, QueryMethod};

/// The aggregated price of an asset in dollars, with the health of its feed.
pub const AGGREGATED_PRICE: QueryMethod<QueryAggregatedPriceRequest, QueryAggregatedPriceResponse> =
    QueryMethod::new("/aura.oracle.v1.Query/AggregatedPrice");

/// The oracle's name of AKT: the base denomination, not `uakt` (oracle `GetAggregatedPrice`
/// normalizes it).
pub const AKT: &str = "akt";

/// The TWAP of AKT in dollars as the chain writes it, a decimal of at most 18 digits after the
/// point, and whether its feed is healthy.
pub async fn akt_twap(chain: &ChainRead) -> Result<(String, bool), ChainError> {
    let answer = chain
        .query(
            AGGREGATED_PRICE,
            &QueryAggregatedPriceRequest {
                denom: AKT.to_owned(),
            },
        )
        .await?;
    let unreadable = |problem: &str| ChainError::from(NODE_ANSWER_UNREADABLE.failure(problem));
    let price = answer
        .aggregated_price
        .ok_or_else(|| unreadable("the oracle answered no aggregated price"))?;
    let health = answer
        .price_health
        .ok_or_else(|| unreadable("the oracle answered no health of the price"))?;

    Ok((price.twap, health.is_healthy))
}
