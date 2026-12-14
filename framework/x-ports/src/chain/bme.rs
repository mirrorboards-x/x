//! The `bme` module of Aura where more than one layer reads it: the swap of `uakt` for `uact` that
//! pays a replica's reserve (aura-spec ID-71, `xs3-spec` XS-59). A swap is a request the chain
//! queues under the identifier of its [`LedgerRecordId`] and settles at the end of an epoch
//! block, possibly many blocks later: it is executed, or cancelled with the coins given back.
//! [`ChainRead::wait_for_settlement`] looks at the ledger after short pauses until the swap is
//! one or the other, and the substitute node answers the same query.

use aura_chain_sdk::aura::bme::v1::{
    LedgerPendingRecord, LedgerRecordFilters, LedgerRecordId, Params, QueryLedgerRecordsRequest,
    QueryLedgerRecordsResponse, QueryParamsRequest, QueryParamsResponse,
    ledger_canceled_record::BmCancelReason, query_ledger_record_entry::Record,
};
use x_core::{Address, Failure};

use super::failures::{NODE_ANSWER_UNREADABLE, SWAP_NOT_SETTLED};
use super::{ChainError, ChainRead, QueryMethod};

/// The ledger of the module: its requests, pending, executed and cancelled, in pages.
pub const LEDGER_RECORDS: QueryMethod<QueryLedgerRecordsRequest, QueryLedgerRecordsResponse> =
    QueryMethod::new("/aura.bme.v1.Query/LedgerRecords");

/// The module's parameters: the spread of a mint and the minimum of one (`min_mint`).
pub const PARAMS: QueryMethod<QueryParamsRequest, QueryParamsResponse> =
    QueryMethod::new("/aura.bme.v1.Query/Params");

/// The module's parameters, which decide what a mint gives (`prepareToBM` of the keeper).
pub async fn params(chain: &ChainRead) -> Result<Params, ChainError> {
    chain
        .query(PARAMS, &QueryParamsRequest {})
        .await?
        .params
        .ok_or_else(|| {
            ChainError::from(NODE_ANSWER_UNREADABLE.failure("the chain answered no bme parameters"))
        })
}

/// The name of a pending record's status in the ledger's filter (`LedgerRecordStatus`).
const PENDING_STATUS: &str = "ledger_record_status_pending";

/// A request of the module that waits for an epoch block: its identifier, which
/// [`ChainRead::wait_for_settlement`] takes, and what it burns and to whom it mints.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingSwap {
    pub id: LedgerRecordId,
    pub record: LedgerPendingRecord,
}

/// The requests of `source` that burn `denom` for `to_denom` and wait for their settlement, in
/// the ledger's order: the swaps a caller has sent and the module has not settled yet, whatever
/// call sent them.
pub async fn pending_swaps(
    chain: &ChainRead,
    source: &Address,
    denom: &str,
    to_denom: &str,
) -> Result<Vec<PendingSwap>, ChainError> {
    let request = QueryLedgerRecordsRequest {
        filters: Some(LedgerRecordFilters {
            source: source.to_string(),
            denom: denom.to_owned(),
            to_denom: to_denom.to_owned(),
            status: PENDING_STATUS.to_owned(),
        }),
        pagination: None,
    };
    let entries = chain
        .query_every_page(
            LEDGER_RECORDS,
            |pagination| QueryLedgerRecordsRequest {
                pagination: Some(pagination),
                ..request.clone()
            },
            |response| (response.records, response.pagination),
        )
        .await?;

    entries
        .into_iter()
        .map(|entry| match (entry.id, entry.record) {
            (Some(id), Some(Record::PendingRecord(record))) => Ok(PendingSwap { id, record }),
            (id, _) => Err(ChainError::from(NODE_ANSWER_UNREADABLE.failure(format!(
                "the ledger answered {id:?} as a pending record and it is none"
            )))),
        })
        .collect()
}

/// How a swap stands in the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settlement {
    /// The request waits for an epoch block.
    Pending,
    /// The coins were burned and the other minted to the account the request named.
    Executed,
    /// The chain gave the burned coins back to the owner, for this reason.
    Canceled(CancelReason),
}

/// Why the chain cancelled a swap (`BMCancelReason`), as the module names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    /// The result is below the smallest meaningful difference.
    Epsilon,
    /// The mint is below the module's minimum.
    MinimumMint,
    /// Any other reason of the module, by its number.
    Other(i32),
}

impl CancelReason {
    fn of_chain(reason: i32) -> Self {
        match BmCancelReason::try_from(reason) {
            Ok(BmCancelReason::Epsilon) => Self::Epsilon,
            Ok(BmCancelReason::MinimumMint) => Self::MinimumMint,
            _ => Self::Other(reason),
        }
    }

    /// The reason in a sentence of a refusal.
    pub fn describe(self) -> String {
        match self {
            Self::Epsilon => {
                "the result of the swap is below the smallest meaningful amount".to_owned()
            }
            Self::MinimumMint => "the mint is below the module's minimum".to_owned(),
            Self::Other(number) => format!("the module's reason {number}"),
        }
    }
}

impl ChainRead {
    /// How the swap `id` stands now: `None` when the ledger has no such request.
    pub async fn settlement_of(
        &self,
        id: &LedgerRecordId,
    ) -> Result<Option<Settlement>, ChainError> {
        let request = QueryLedgerRecordsRequest {
            filters: Some(LedgerRecordFilters {
                source: id.source.clone(),
                denom: id.denom.clone(),
                to_denom: id.to_denom.clone(),
                status: String::new(),
            }),
            pagination: None,
        };
        let entries = self
            .query_every_page(
                LEDGER_RECORDS,
                |pagination| QueryLedgerRecordsRequest {
                    pagination: Some(pagination),
                    ..request.clone()
                },
                |response| (response.records, response.pagination),
            )
            .await?;

        for entry in entries {
            if entry.id.as_ref() != Some(id) {
                continue;
            }

            return Ok(Some(match entry.record {
                Some(Record::PendingRecord(_)) => Settlement::Pending,
                Some(Record::ExecutedRecord(_)) => Settlement::Executed,
                Some(Record::CanceledRecord(canceled)) => {
                    Settlement::Canceled(CancelReason::of_chain(canceled.cancel_reason))
                }
                None => {
                    return Err(ChainError::from(
                        NODE_ANSWER_UNREADABLE
                            .failure(format!("the ledger record {id:?} has no record")),
                    ));
                }
            }));
        }

        Ok(None)
    }

    /// Looks at the ledger after short pauses until the swap `id` is executed or cancelled, and
    /// gives which; `swap_not_settled` when the host's limit passes first, or when the ledger
    /// does not have the request at all.
    pub async fn wait_for_settlement(&self, id: &LedgerRecordId) -> Result<Settlement, Failure> {
        let context = self.context();
        let started = self.clock.monotonic();

        loop {
            match self.settlement_of(id).await.map_err(Failure::from)? {
                Some(Settlement::Pending) => {}
                Some(settled) => return Ok(settled),
                None => {
                    return Err(SWAP_NOT_SETTLED.failure(format!(
                        "the ledger has no swap {id:?}, though a block took its transaction"
                    )));
                }
            }
            let waited = self.clock.monotonic().saturating_sub(started);
            if waited >= self.limits.swap_wait {
                return Err(SWAP_NOT_SETTLED.failure(format!(
                    "the swap {id:?} was taken by a block and did not settle within {} s; it \
                     settles at an epoch block of the module",
                    self.limits.swap_wait.as_secs()
                )));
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
