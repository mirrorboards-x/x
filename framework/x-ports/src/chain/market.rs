//! The `market` module of Aura where `x s3 mb` reads it: the bids on the order of a replica's
//! deployment (aura-node `x/market`). A provider bids when it sees the order; the owner takes one
//! with `MsgCreateLease`, and the market closes the others. [`ChainRead::wait_for_bids`] looks at
//! the bids after short pauses, as [`ChainRead::wait_for_settlement`] looks at a swap.

use std::collections::BTreeMap;
use std::time::Duration;

use aura_chain_sdk::aura::market::v1::{Lease, LeaseFilters};
use aura_chain_sdk::aura::market::v1beta5::{
    Bid, BidFilters, QueryBidsRequest, QueryBidsResponse, QueryLeasesRequest, QueryLeasesResponse,
    QueryParamsRequest, QueryParamsResponse,
};
use x_core::{Address, Failure};

use super::failures::NODE_ANSWER_UNREADABLE;
use super::{ChainError, ChainRead, QueryMethod};

/// The bids, filtered and in pages.
pub const BIDS: QueryMethod<QueryBidsRequest, QueryBidsResponse> =
    QueryMethod::new("/aura.market.v1beta5.Query/Bids");

/// The leases, filtered and in pages.
pub const LEASES: QueryMethod<QueryLeasesRequest, QueryLeasesResponse> =
    QueryMethod::new("/aura.market.v1beta5.Query/Leases");

/// The module's parameters.
pub const PARAMS: QueryMethod<QueryParamsRequest, QueryParamsResponse> =
    QueryMethod::new("/aura.market.v1beta5.Query/Params");

/// The parameters of the market `x s3 mb` reads: governance sets them, so they are read, never
/// assumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketParams {
    /// `OrderMaxBids`: an order takes at most this many bids (`x/market`'s `CreateBid` refuses a
    /// bid when the order has that many already), and a lease or a close of the deployment closes
    /// every other open one, which is what its gas follows.
    pub order_max_bids: u64,
    /// The least window of reclamation a deployment may ask and a bid may offer.
    pub min_reclamation_window: Duration,
    /// The most.
    pub max_reclamation_window: Duration,
}

/// The market's params (`Query/Params`): `node_answer_unreadable` when the chain answers none, or
/// a bound of the reclamation window that is missing or negative.
pub async fn params(chain: &ChainRead) -> Result<MarketParams, Failure> {
    let params = chain
        .query(PARAMS, &QueryParamsRequest {})
        .await
        .map_err(Failure::from)?
        .params
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no market params"))?;
    let window = |window: Option<pbjson_types::Duration>, which: &str| {
        let window = window.ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure(format!("the market params have no {which} window"))
        })?;

        match (u64::try_from(window.seconds), u32::try_from(window.nanos)) {
            (Ok(seconds), Ok(nanos)) if nanos < 1_000_000_000 => Ok(Duration::new(seconds, nanos)),
            _ => Err(NODE_ANSWER_UNREADABLE.failure(format!(
                "the {which} reclamation window of the market params is negative"
            ))),
        }
    };

    Ok(MarketParams {
        order_max_bids: u64::from(params.order_max_bids),
        min_reclamation_window: window(params.min_reclamation_window, "minimum reclamation")?,
        max_reclamation_window: window(params.max_reclamation_window, "maximum reclamation")?,
    })
}

/// The open bids on the orders of the deployment `dseq` of `owner`.
pub async fn open_bids(
    chain: &ChainRead,
    owner: &Address,
    dseq: u64,
) -> Result<Vec<Bid>, ChainError> {
    let filters = BidFilters {
        owner: owner.to_string(),
        dseq,
        state: "open".to_owned(),
        ..Default::default()
    };
    let found = chain
        .query_every_page(
            BIDS,
            |pagination| QueryBidsRequest {
                filters: Some(filters.clone()),
                pagination: Some(pagination),
            },
            |response| (response.bids, response.pagination),
        )
        .await?;

    Ok(found.into_iter().filter_map(|entry| entry.bid).collect())
}

/// The leases of the deployment `dseq` of `owner` in every state (`Query/Leases` without a state
/// gives the active, the insufficient-funds, the closed and the reclaiming).
pub async fn leases_of(
    chain: &ChainRead,
    owner: &Address,
    dseq: u64,
) -> Result<Vec<Lease>, ChainError> {
    let filters = LeaseFilters {
        owner: owner.to_string(),
        dseq,
        ..Default::default()
    };
    let found = chain
        .query_every_page(
            LEASES,
            |pagination| QueryLeasesRequest {
                filters: Some(filters.clone()),
                pagination: Some(pagination),
            },
            |response| (response.leases, response.pagination),
        )
        .await?;

    Ok(found.into_iter().filter_map(|entry| entry.lease).collect())
}

/// The leases of `owner` in the state `state` (`active`, `insufficient_funds`, `closed` or
/// `reclaiming`), of every deployment (`Query/Leases` with a state, which the chain pages by its
/// index of that state).
pub async fn leases_in_state(
    chain: &ChainRead,
    owner: &Address,
    state: &str,
) -> Result<Vec<Lease>, ChainError> {
    let filters = LeaseFilters {
        owner: owner.to_string(),
        state: state.to_owned(),
        ..Default::default()
    };
    let found = chain
        .query_every_page(
            LEASES,
            |pagination| QueryLeasesRequest {
                filters: Some(filters.clone()),
                pagination: Some(pagination),
            },
            |response| (response.leases, response.pagination),
        )
        .await?;

    Ok(found.into_iter().filter_map(|entry| entry.lease).collect())
}

impl ChainRead {
    /// The open bids of each deployment in `dseqs` of `owner`, looked at after the host's poll
    /// interval until `enough` says they are or the host's bid wait has passed on the call's
    /// clock; what was seen last is given either way.
    pub async fn wait_for_bids(
        &self,
        owner: &Address,
        dseqs: &[u64],
        enough: impl Fn(&BTreeMap<u64, Vec<Bid>>) -> bool,
    ) -> Result<BTreeMap<u64, Vec<Bid>>, Failure> {
        let context = self.context();
        let started = self.clock.monotonic();

        loop {
            let mut seen = BTreeMap::new();
            for dseq in dseqs {
                seen.insert(
                    *dseq,
                    open_bids(self, owner, *dseq).await.map_err(Failure::from)?,
                );
            }
            if enough(&seen)
                || self.clock.monotonic().saturating_sub(started) >= self.limits.bid_wait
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

/// The reclamation window a bid offers: zero when it offers none.
pub fn bid_window(bid: &Bid) -> Duration {
    bid.reclamation_window
        .as_ref()
        .map_or(Duration::ZERO, |window| {
            Duration::new(
                u64::try_from(window.seconds).unwrap_or(0),
                u32::try_from(window.nanos).unwrap_or(0),
            )
        })
}
