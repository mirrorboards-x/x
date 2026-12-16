//! The chain port: the composed port that talks to a node through CometBFT RPC on the network
//! port (decision X-9). It has one implementation, here, the same on every host; a host never
//! writes it. [`ChainRead`] reads: the node's status, typed queries, accounts and simulations.
//! [`Chain`] extends it with [`Chain::submit`], which signs through the signer port, broadcasts
//! and waits for the block.
//!
//! The port of a call is bound to the call's network and to the call's own context
//! ([`CallBinding`]), and the call flow builds it so for every call ([`PortSet::for_call`]). The
//! network's RPC, chain id, fee denomination, gas price and gas adjustment come from the binding
//! and from nowhere else. No call of the port takes a context: the cancellation it reacts to and
//! the effects it reports are the bound context's, the call's own. The keys that sign are an
//! argument of [`ChainRead::estimate`] and [`Chain::submit`]: the ordered list of the labels of
//! keys the call names, the acting key or a key a field of the request points at, e.g. the
//! active key that accepts its offer in `identity create` (decision X-28). Any other label is
//! `key_not_named` before anything is simulated or signed (decision X-11). Nothing reachable
//! from the port widens or rebinds the binding, so an operation signs only with keys its call
//! names and only for its call's chain. A delegated key's transaction carries the router's
//! messages in its `MsgExec`, and the key it acts for pays its fee through a fee grant
//! ([`delegation`], decision X-29).
//!
//! Every call of the port first asks whether its call still runs: once the call has ended, it is
//! `call_ended` before anything is read, simulated, signed or sent, so a port an operation kept
//! signs nothing in a later call.
//!
//! | Call | Way to the node |
//! |------|-----------------|
//! | [`ChainRead::status`] | `status` |
//! | [`ChainRead::query`] | `abci_query` with the gRPC path and the protobuf request |
//! | [`ChainRead::query_every_page`] | `abci_query`, once per page, until `next_key` is empty |
//! | [`ChainRead::account`] | `abci_query` `/cosmos.auth.v1beta1.Query/Account` |
//! | [`ChainRead::estimate`] | `abci_query` `/cosmos.tx.v1beta1.Service/Simulate` |
//! | [`Chain::submit`] | `broadcast_tx_sync`, then `tx?hash=…` after short pauses |
//!
//! Before its first call to a node of any kind, a read included, the port compares the node's
//! chain id with the bound network's, once per port set, and refuses a node of another chain with
//! `chain_id_mismatch`. It reads the node's answers strictly: a field it needs that is missing
//! or of another type is `node_answer_unreadable`, never a default.
//!
//! A refusal of the chain (a code other than 0 in `abci_query`, in `check_tx` or in the block)
//! is a [`ChainRefusal`] with the node's codespace, code and log. A router turns the refusals
//! of its own module into its own codes through the module's table of [`RegisteredError`]s
//! ([`ChainRefusal::registered_in`]) and lets the rest become `chain_refused`.

pub mod bank;
pub mod bme;
pub mod delegation;
pub mod deployment;
pub mod effects;
pub mod failures;
pub mod grants;
pub mod identity;
pub mod market;
pub mod oracle;
pub mod provider;
mod rpc;
pub mod service;
pub mod subject;
mod transaction;
pub mod xs3;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use aura_chain_sdk::cosmos::auth::v1beta1::{
    BaseAccount, ModuleAccount, QueryAccountRequest, QueryAccountResponse,
};
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExecResponse;
use aura_chain_sdk::cosmos::base::query::v1beta1::{PageRequest, PageResponse};
use aura_chain_sdk::cosmos::tx::v1beta1::{SimulateRequest, SimulateResponse};
use aura_chain_sdk::cosmos::vesting::v1beta1::{
    BaseVestingAccount, ContinuousVestingAccount, DelayedVestingAccount, PeriodicVestingAccount,
    PermanentLockedAccount,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pbjson_types::Any;
use prost::{Message, Name};
use serde_json::{Value, json};
use x_core::{
    Address, CallContext, Coin, DecimalString, Failure, KeyLabel, NamedKey, Network, PublicKey,
    SafeInteger, Transaction,
};

use self::delegation::{Carried, carried};
use self::effects::{TX_BROADCAST, TxBroadcast};
use self::failures::{
    ACCOUNT_CANNOT_SIGN, ACCOUNT_NOT_FOUND, CHAIN_ID_MISMATCH, CHAIN_REFUSED, FEE_NOT_COMPUTABLE,
    NODE_ANSWER_UNREADABLE, NODE_CALL_FAILED, SIGNATURES_MISMATCHED, SIGNERS_INVALID,
    TX_NOT_INCLUDED,
};
use self::rpc::{RpcAnswer, number_at, text_at};
pub use self::transaction::TxMessage;
use self::transaction::{TxSigner, UnsignedTx, hash_of};
use crate::clock::Clock;
use crate::network::effects::COMMAND_SENT;
use crate::network::failures::{CONNECTION_FAILED, REQUEST_FAILED, REQUEST_TIMED_OUT};
use crate::network::{Network as NetworkPort, NetworkRead};
use crate::port_set::BoundCall;
#[cfg(doc)]
use crate::port_set::{CallBinding, PortSet};
use crate::signer::{Approval, Approved, Signature, Signer};

/// The codespace of the Cosmos SDK's own errors.
pub const SDK_CODESPACE: &str = "sdk";

/// The SDK's code for "key not found", which a query for a missing object answers with.
pub const SDK_KEY_NOT_FOUND: u32 = 22;

/// The SDK's code for "invalid request".
pub const SDK_INVALID_REQUEST: u32 = 18;

/// The SDK's "insufficient funds", which the bank answers when an account cannot pay what a
/// message or the fee takes of it.
pub const SDK_INSUFFICIENT_FUNDS: RegisteredError = RegisteredError {
    codespace: SDK_CODESPACE,
    code: 5,
    description: "insufficient funds",
};

/// How long the chain port waits, set by the host in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainLimits {
    /// How long a sent transaction may wait for its block.
    pub block_wait: Duration,
    /// The pause between two looks for the transaction.
    pub poll_interval: Duration,
    /// How long a swap of the `bme` module that a block took may wait for its epoch block
    /// ([`ChainRead::wait_for_settlement`]).
    pub swap_wait: Duration,
    /// How long `mb` waits for the bids on all the orders of a bucket, in all: the chain gives a
    /// provider no time to bid, so the host gives it this one ([`ChainRead::wait_for_bids`]).
    pub bid_wait: Duration,
    /// How long `mb` waits for the votes of the replicas it declared, in all: a replica votes
    /// when its provider's server has learned the bucket and confirmed it, which the chain gives
    /// no time to ([`ChainRead::wait_for_votes`]).
    pub vote_wait: Duration,
}

impl Default for ChainLimits {
    fn default() -> Self {
        Self {
            block_wait: Duration::from_secs(60),
            poll_interval: Duration::from_secs(1),
            swap_wait: Duration::from_secs(10 * 60),
            bid_wait: Duration::from_secs(60),
            vote_wait: Duration::from_secs(120),
        }
    }
}

/// A query method of the chain, declared once with its request and response types.
///
/// ```ignore
/// pub const ALL_BALANCES: QueryMethod<QueryAllBalancesRequest, QueryAllBalancesResponse> =
///     QueryMethod::new("/cosmos.bank.v1beta1.Query/AllBalances");
/// ```
pub struct QueryMethod<Request, Response> {
    path: &'static str,
    types: PhantomData<fn(Request) -> Response>,
}

impl<Request, Response> QueryMethod<Request, Response> {
    pub const fn new(path: &'static str) -> Self {
        Self {
            path,
            types: PhantomData,
        }
    }

    pub fn path(&self) -> &'static str {
        self.path
    }
}

impl<Request, Response> Clone for QueryMethod<Request, Response> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Request, Response> Copy for QueryMethod<Request, Response> {}

/// The fee of a simulation, in the smallest unit of the network's fee denomination: not zero, so
/// the ante handler takes it and the simulation measures that gas too ([`ChainRead::estimate`]).
pub const SIMULATION_FEE: u64 = 1;

/// The account query of the auth module.
pub const ACCOUNT: QueryMethod<QueryAccountRequest, QueryAccountResponse> =
    QueryMethod::new("/cosmos.auth.v1beta1.Query/Account");

/// The simulation of the tx service.
pub const SIMULATE: QueryMethod<SimulateRequest, SimulateResponse> =
    QueryMethod::new("/cosmos.tx.v1beta1.Service/Simulate");

/// An error a module of the chain registered (`errorsmod.Register`): its codespace, its code and
/// its description, the text a refusal of it ends with. A router lists its module's errors in
/// one table of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegisteredError {
    pub codespace: &'static str,
    pub code: u32,
    pub description: &'static str,
}

/// A refusal of the chain: the node's codespace, code and log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainRefusal {
    pub codespace: String,
    pub code: u32,
    pub log: String,
}

impl ChainRefusal {
    pub fn is(&self, codespace: &str, code: u32) -> bool {
        self.codespace == codespace && self.code == code
    }

    /// The SDK's "key not found", which a query for a missing object answers with.
    pub fn is_not_found(&self) -> bool {
        self.is(SDK_CODESPACE, SDK_KEY_NOT_FOUND)
    }

    /// The SDK's "insufficient funds", also wrapped in a simulation's refusal.
    pub fn is_insufficient_funds(&self) -> bool {
        self.registered_in(&[SDK_INSUFFICIENT_FUNDS]).is_some()
    }

    /// The error of `table` this refusal is. The chain gives a module's error in two ways:
    ///
    /// - with the module's codespace and code, in `check_tx` and in the block; then the
    ///   codespace and the code decide;
    /// - wrapped in an error of the SDK, in a query (`sdk` 22 or 18) and in a simulation
    ///   (`sdk` 6); then the log decides: it holds the module's description, after `: ` or at
    ///   its start and before `:`, ` [` or its end. The last description of the table the log
    ///   holds is the module's error, since a wrapper writes its own text before the error it
    ///   wraps and the SDK's own description after it.
    pub fn registered_in<'a>(&self, table: &'a [RegisteredError]) -> Option<&'a RegisteredError> {
        if self.codespace != SDK_CODESPACE {
            return table
                .iter()
                .find(|error| self.is(error.codespace, error.code));
        }

        table
            .iter()
            .filter_map(|error| {
                last_bounded(&self.log, error.description).map(|position| (position, error))
            })
            .max_by_key(|(position, _)| *position)
            .map(|(_, error)| error)
    }
}

/// Where the last occurrence of `description` in `log` ends, counting only one that stands as
/// an error's text: after `: ` or at the start, and before `:`, ` [` or the end.
fn last_bounded(log: &str, description: &str) -> Option<usize> {
    log.match_indices(description)
        .filter(|(start, _)| *start == 0 || log[..*start].ends_with(": "))
        .map(|(start, _)| start + description.len())
        .filter(|end| {
            let after = &log[*end..];
            after.is_empty() || after.starts_with(':') || after.starts_with(" [")
        })
        .last()
}

/// What a chain call ends with when it does not answer, and what is known of a transaction:
///
/// - [`ChainError::Refused`]: the chain refused in a query, a simulation or `check_tx`; a
///   transaction it refused there reached no block and changed nothing;
/// - [`ChainError::RefusedInBlock`]: a block took the transaction and refused it: its messages
///   changed nothing. Whether its signer paid its fee says `fee_taken`: the SDK's ante handler
///   writes the fee and the sequence only when it passed (`baseapp.runTx`), so a refusal of the
///   messages, e.g. `out of gas` while they ran, keeps the fee, and a refusal of the ante
///   handler itself writes nothing at all;
/// - [`ChainError::Failed`]: any other failure before a transaction was broadcast, so nothing
///   of it reached the chain, `cancelled` included;
/// - [`ChainError::OutcomeUnknown`]: a failure after a transaction was broadcast, a refusal in
///   the block aside, e.g. `tx_not_included` or `cancelled`: the transaction may be in a block.
///   When `included` is set, a block took it with code 0, so its messages ran, and only what the
///   node answered for it (its data, height or gas) could not be read.
///
/// A router may turn a refusal of either kind into its own code; it keeps the code of the
/// other two.
#[derive(Debug, Clone, PartialEq)]
pub enum ChainError {
    Refused(ChainRefusal),
    RefusedInBlock {
        /// The hash of the transaction, as its `tx_broadcast` effect names it.
        hash: String,
        refusal: ChainRefusal,
        /// Whether the block took the transaction's fee and moved its signer's sequence on: the
        /// ante handler passed and the messages were refused. `false` when the ante handler
        /// itself refused in the block, which writes nothing.
        fee_taken: bool,
    },
    Failed(Failure),
    OutcomeUnknown {
        /// The hash of the transaction broadcast, as its `tx_broadcast` effect names it.
        hash: String,
        failure: Failure,
        /// Whether a block took the transaction with code 0, so that it is on the chain and its
        /// messages ran; what the node answered for it could not be read. `false` when nothing
        /// proves the transaction is in a block.
        included: bool,
    },
}

impl ChainError {
    /// The chain's refusal, in a query, a simulation, `check_tx` or the block; `None` for a
    /// failure that is no refusal.
    pub fn refusal(&self) -> Option<&ChainRefusal> {
        match self {
            Self::Refused(refusal) | Self::RefusedInBlock { refusal, .. } => Some(refusal),
            Self::Failed(_) | Self::OutcomeUnknown { .. } => None,
        }
    }
}

impl From<Failure> for ChainError {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

/// A refusal no router turned into its own code is `chain_refused`, with the node's codespace,
/// code and log in its message.
impl From<ChainError> for Failure {
    fn from(error: ChainError) -> Self {
        match error {
            ChainError::Failed(failure) | ChainError::OutcomeUnknown { failure, .. } => failure,
            ChainError::Refused(refusal) => CHAIN_REFUSED.failure(format!(
                "the chain refused: codespace {}, code {}: {}",
                refusal.codespace, refusal.code, refusal.log
            )),
            ChainError::RefusedInBlock {
                hash,
                refusal,
                fee_taken,
            } => {
                let paid = if fee_taken {
                    "which changed nothing but paid its fee"
                } else {
                    "whose ante handler refused it, so it changed nothing and paid no fee"
                };

                CHAIN_REFUSED.failure(format!(
                    "the block refused the transaction {hash}, {paid}: codespace {}, code {}: {}",
                    refusal.codespace, refusal.code, refusal.log
                ))
            }
        }
    }
}

/// The node's status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeStatus {
    pub chain_id: String,
    pub height: u64,
    /// The time of the latest block, RFC 3339 as the node writes it.
    pub block_time: String,
    /// The version of the node's CometBFT.
    pub node_version: String,
}

/// The type of an account, as the auth module stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountType {
    /// `BaseAccount`: the account of a key.
    Base,
    /// `ModuleAccount`: the account of a module, which no key signs for.
    Module,
    /// `ContinuousVestingAccount`: a key's account whose coins vest over time.
    ContinuousVesting,
    /// `DelayedVestingAccount`: a key's account whose coins vest at once at its end.
    DelayedVesting,
    /// `PeriodicVestingAccount`: a key's account whose coins vest period by period.
    PeriodicVesting,
    /// `PermanentLockedAccount`: a key's account whose coins never vest.
    PermanentLocked,
}

impl AccountType {
    /// The name a contract shows, e.g. `continuous_vesting`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Module => "module",
            Self::ContinuousVesting => "continuous_vesting",
            Self::DelayedVesting => "delayed_vesting",
            Self::PeriodicVesting => "periodic_vesting",
            Self::PermanentLocked => "permanent_locked",
        }
    }
}

/// An account: its type, number and sequence, read from the `BaseAccount` every type holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub address: Address,
    pub account_type: AccountType,
    pub account_number: u64,
    pub sequence: u64,
}

impl Account {
    /// The account in the auth module's `any` of `address`.
    fn of_any(address: &Address, any: &Any) -> Result<Self, Failure> {
        let unreadable = |problem: String| {
            NODE_ANSWER_UNREADABLE.failure(format!("the account of {address} {problem}"))
        };
        let decode_error =
            |name: &str, error: prost::DecodeError| unreadable(format!("is no {name}: {error}"));
        let of_vesting = |vesting: Option<BaseVestingAccount>| {
            vesting
                .and_then(|vesting| vesting.base_account)
                .ok_or_else(|| {
                    unreadable("has no BaseAccount in its BaseVestingAccount".to_owned())
                })
        };
        let value = any.value.as_ref();

        let (account_type, base) = match any.type_url.as_str() {
            url if url == BaseAccount::type_url() => (
                AccountType::Base,
                BaseAccount::decode(value)
                    .map_err(|error| decode_error(BaseAccount::NAME, error))?,
            ),
            url if url == ModuleAccount::type_url() => {
                let module = ModuleAccount::decode(value)
                    .map_err(|error| decode_error(ModuleAccount::NAME, error))?;
                let base = module.base_account.ok_or_else(|| {
                    unreadable("has no BaseAccount in its ModuleAccount".to_owned())
                })?;

                (AccountType::Module, base)
            }
            url if url == ContinuousVestingAccount::type_url() => {
                let vesting = ContinuousVestingAccount::decode(value)
                    .map_err(|error| decode_error(ContinuousVestingAccount::NAME, error))?;

                (
                    AccountType::ContinuousVesting,
                    of_vesting(vesting.base_vesting_account)?,
                )
            }
            url if url == DelayedVestingAccount::type_url() => {
                let vesting = DelayedVestingAccount::decode(value)
                    .map_err(|error| decode_error(DelayedVestingAccount::NAME, error))?;

                (
                    AccountType::DelayedVesting,
                    of_vesting(vesting.base_vesting_account)?,
                )
            }
            url if url == PeriodicVestingAccount::type_url() => {
                let vesting = PeriodicVestingAccount::decode(value)
                    .map_err(|error| decode_error(PeriodicVestingAccount::NAME, error))?;

                (
                    AccountType::PeriodicVesting,
                    of_vesting(vesting.base_vesting_account)?,
                )
            }
            url if url == PermanentLockedAccount::type_url() => {
                let vesting = PermanentLockedAccount::decode(value)
                    .map_err(|error| decode_error(PermanentLockedAccount::NAME, error))?;

                (
                    AccountType::PermanentLocked,
                    of_vesting(vesting.base_vesting_account)?,
                )
            }
            other => return Err(unreadable(format!("is a {other}, a type x does not know"))),
        };

        Ok(Self {
            address: address.clone(),
            account_type,
            account_number: base.account_number,
            sequence: base.sequence,
        })
    }
}

/// What a transaction uses and asks for: gas and fee. The plan of a command shows it, and
/// [`Chain::submit`] signs the same. Only the chain port of a call makes one, from the gas a
/// simulation used ([`ChainRead::estimate`]) or a plan assumes
/// ([`ChainRead::estimate_of_gas`]), with the bound network's fee denomination, gas price and
/// gas adjustment, so the fee a command signs follows the network it signs for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    gas_used: u64,
    gas_wanted: u64,
    fee: Coin,
}

impl Estimate {
    /// The gas a simulation used, or the gas a plan assumes for a transaction it cannot simulate
    /// yet.
    pub fn gas_used(&self) -> u64 {
        self.gas_used
    }

    /// The gas the transaction asks for: the gas used times the network's adjustment, rounded
    /// up.
    pub fn gas_wanted(&self) -> u64 {
        self.gas_wanted
    }

    /// The fee: the gas wanted times the network's gas price, rounded up.
    pub fn fee(&self) -> &Coin {
        &self.fee
    }

    /// The estimate of a transaction that uses `gas_used`: the gas wanted is that times the
    /// network's adjustment and the fee the gas wanted times its price, each rounded up. The one
    /// way every transaction turns its gas into gas wanted and fee. `fee_not_computable` when
    /// the network's numbers do not give one.
    fn of_gas_used(network: &Network, gas_used: u64) -> Result<Self, Failure> {
        let not_computable = |problem: String| FEE_NOT_COMPUTABLE.failure(problem);
        let adjustment = network.gas_adjustment().map_err(not_computable)?;
        let gas_wanted = adjustment
            .times_rounded_up(gas_used)
            .ok_or_else(|| not_computable("the gas wanted is too large".to_owned()))?;

        Self::of_gas_wanted(network, gas_used, gas_wanted)
    }

    /// The estimate of a transaction that asks for `gas_wanted` as it is, with no adjustment: the
    /// fee is that gas times the network's price, rounded up. `gas_used` is what the transaction
    /// is known to use, which is never above `gas_wanted`.
    fn of_gas_wanted(network: &Network, gas_used: u64, gas_wanted: u64) -> Result<Self, Failure> {
        let not_computable = |problem: String| FEE_NOT_COMPUTABLE.failure(problem);
        let price = network.gas_price().map_err(not_computable)?;
        let fee_amount = price
            .times_rounded_up(gas_wanted)
            .ok_or_else(|| not_computable("the fee is too large".to_owned()))?;

        Ok(Self {
            gas_used,
            gas_wanted,
            fee: Coin {
                denom: network.fee_denom.clone(),
                amount: DecimalString::from(fee_amount),
            },
        })
    }
}

/// A transaction a block took.
#[derive(Debug, Clone, PartialEq)]
pub struct Submitted {
    pub hash: String,
    pub height: u64,
    pub gas_wanted: u64,
    pub gas_used: u64,
    pub fee: Coin,
    /// The responses of the messages the router gave, in their order.
    responses: Vec<MessageResponse>,
}

/// The response of one message a router gave.
#[derive(Debug, Clone, PartialEq)]
enum MessageResponse {
    /// A message of the transaction's body: its response with its type
    /// (`TxMsgData.msg_responses`).
    Typed(Any),
    /// A message a delegated key's `MsgExec` carried: the protobuf of its response, which
    /// `MsgExecResponse.results` holds without its type.
    Untyped(Vec<u8>),
}

impl Submitted {
    /// The response of the message at `index`, of the type `M`. A response with its type must
    /// be of `M`; one a delegated key's `MsgExec` gave carries no type, and is read as `M`.
    pub fn response<M: Message + Name + Default>(&self, index: usize) -> Result<M, Failure> {
        let unreadable = |problem: String| NODE_ANSWER_UNREADABLE.failure(problem);

        let response = self
            .responses
            .get(index)
            .ok_or_else(|| unreadable(format!("the transaction has no response {index}")))?;
        let bytes = match response {
            MessageResponse::Typed(any) if any.type_url != M::type_url() => {
                return Err(unreadable(format!(
                    "the response {index} is {}, not {}",
                    any.type_url,
                    M::type_url()
                )));
            }
            MessageResponse::Typed(any) => any.value.as_ref(),
            MessageResponse::Untyped(bytes) => bytes.as_slice(),
        };

        M::decode(bytes)
            .map_err(|error| unreadable(format!("the response {index} is no {}: {error}", M::NAME)))
    }

    /// The transaction as a contract shows it.
    pub fn transaction(&self) -> Result<Transaction, Failure> {
        let safe = |number: u64| {
            SafeInteger::try_from(number)
                .map_err(|failure| NODE_ANSWER_UNREADABLE.failure(failure.message))
        };

        Ok(Transaction {
            hash: self.hash.clone(),
            height: safe(self.height)?,
            gas_wanted: safe(self.gas_wanted)?,
            gas_used: safe(self.gas_used)?,
            fee: self.fee.clone(),
        })
    }
}

/// The chain port of a call, reading: built by the port set for the call, bound to its network
/// and its context ([`CallBinding`]).
pub struct ChainRead {
    network: Rc<dyn NetworkRead>,
    clock: Arc<dyn Clock>,
    limits: ChainLimits,
    /// The chain id each node answered with, by the node's RPC address: read once per port set.
    node_chain_ids: Rc<RefCell<BTreeMap<String, String>>>,
    call: Rc<BoundCall>,
}

impl ChainRead {
    /// The port of the call `call`; only the port set builds one ([`PortSet::for_call`]).
    pub(crate) fn bound(
        network: Rc<dyn NetworkRead>,
        clock: Arc<dyn Clock>,
        limits: ChainLimits,
        node_chain_ids: Rc<RefCell<BTreeMap<String, String>>>,
        call: Rc<BoundCall>,
    ) -> Self {
        Self {
            network,
            clock,
            limits,
            node_chain_ids,
            call,
        }
    }

    /// The call's own context: its cancellation and the sink of its effects.
    fn context(&self) -> &CallContext {
        self.call.context()
    }

    /// The network the port is bound to: `call_ended` once the call ended, `network_required`
    /// for the port of a call that reaches none.
    pub fn network(&self) -> Result<&Network, Failure> {
        self.call.refuse_an_ended_call()?;

        self.call.network()
    }

    /// The node's status: `chain_id`, height, block time and version. A node of another chain
    /// than the network names is `chain_id_mismatch`.
    pub async fn status(&self) -> Result<NodeStatus, Failure> {
        let network = self.network()?;
        let status = self.node_status(self.context(), network).await?;
        self.node_chain_ids
            .borrow_mut()
            .insert(network.rpc.clone(), status.chain_id.clone());
        refuse_another_chain(network, &status.chain_id)?;

        Ok(status)
    }

    /// The chain's waits as the host set them, in one place: an operation reads them, as the
    /// plan shows the wait, and gives none of its own.
    pub fn limits(&self) -> ChainLimits {
        self.limits
    }

    /// Waits the host's poll interval on the call's clock, before a read is tried again; the
    /// wait ends with `cancelled` when the caller cancels (X-40).
    async fn pause_before_reading_again(&self) -> Result<(), Failure> {
        self.context()
            .until_cancelled(async {
                self.network.pause(self.limits.poll_interval).await;
                Ok(())
            })
            .await
    }

    /// Waits, on the call's clock and after the host's poll interval each time, until the node's
    /// latest height is above `height`, and gives the latest height it saw; at the host's block
    /// wait it gives what it saw last, which may be `height` still. The wait ends with
    /// `cancelled` when the caller cancels (X-40).
    pub async fn wait_for_height_above(&self, height: u64) -> Result<u64, Failure> {
        let started = self.clock.monotonic();
        loop {
            self.pause_before_reading_again().await?;
            let latest = self.status().await?.height;
            if latest > height
                || self.clock.monotonic().saturating_sub(started) >= self.limits.block_wait
            {
                return Ok(latest);
            }
        }
    }

    /// The block's gas limit of the consensus params (`block.max_gas`, CometBFT's
    /// `/consensus_params`): `None` when the chain sets none (-1), which no transaction exceeds.
    pub async fn block_max_gas(&self) -> Result<Option<u64>, Failure> {
        let network = self.network()?;
        let method = "consensus_params";
        let result = rpc::read(
            self.network.as_ref(),
            network,
            self.context(),
            method,
            json!({}),
        )
        .await?
        .into_result(method)?;
        let text = text_at(&result, "/consensus_params/block/max_gas", method)?;
        let max_gas: i64 = text.parse().map_err(|_| {
            NODE_ANSWER_UNREADABLE.failure(format!("the block's max_gas {text:?} is no number"))
        })?;

        Ok(u64::try_from(max_gas).ok())
    }

    async fn node_status(
        &self,
        context: &CallContext,
        network: &Network,
    ) -> Result<NodeStatus, Failure> {
        let method = "status";
        let result = rpc::read(self.network.as_ref(), network, context, method, json!({}))
            .await?
            .into_result(method)?;

        Ok(NodeStatus {
            chain_id: text_at(&result, "/node_info/network", method)?.to_owned(),
            height: number_at(&result, "/sync_info/latest_block_height", method)?,
            block_time: text_at(&result, "/sync_info/latest_block_time", method)?.to_owned(),
            node_version: text_at(&result, "/node_info/version", method)?.to_owned(),
        })
    }

    /// Refuses a node of another chain than the bound network names, with `chain_id_mismatch`;
    /// asks the node its chain id once per port set and remembers it.
    async fn check_chain_id(&self) -> Result<(), Failure> {
        let network = self.network()?;
        let context = self.context();
        let remembered = self.node_chain_ids.borrow().get(&network.rpc).cloned();

        let node_chain_id = match remembered {
            Some(chain_id) => chain_id,
            None => {
                let chain_id = self.node_status(context, network).await?.chain_id;
                self.node_chain_ids
                    .borrow_mut()
                    .insert(network.rpc.clone(), chain_id.clone());

                chain_id
            }
        };

        refuse_another_chain(network, &node_chain_id)
    }

    /// The typed query `method` with `request`.
    pub async fn query<Request, Response>(
        &self,
        method: QueryMethod<Request, Response>,
        request: &Request,
    ) -> Result<Response, ChainError>
    where
        Request: Message,
        Response: Message + Default,
    {
        self.call.refuse_an_ended_call()?;
        let bytes = self
            .query_bytes(method.path(), request.encode_to_vec())
            .await?;

        Response::decode(bytes.as_slice()).map_err(|error| {
            ChainError::Failed(NODE_ANSWER_UNREADABLE.failure(format!(
                "the answer to {} is no protobuf of its response: {error}",
                method.path()
            )))
        })
    }

    /// The paginated query `method`, every page: `request_of` makes the request of a page,
    /// `page_of` takes a response apart into its items and its page. The pages follow
    /// `next_key` until it is empty; a node that gives one key twice is
    /// `node_answer_unreadable`.
    pub async fn query_every_page<Request, Response, Item>(
        &self,
        method: QueryMethod<Request, Response>,
        request_of: impl Fn(PageRequest) -> Request,
        page_of: impl Fn(Response) -> (Vec<Item>, Option<PageResponse>),
    ) -> Result<Vec<Item>, ChainError>
    where
        Request: Message,
        Response: Message + Default,
    {
        let mut items = Vec::new();
        let mut key = Vec::new();

        loop {
            let request = request_of(PageRequest {
                key: key.clone().into(),
                ..Default::default()
            });
            let (page_items, page) = page_of(self.query(method, &request).await?);
            items.extend(page_items);

            let next_key = page.map(|page| page.next_key.to_vec()).unwrap_or_default();
            if next_key.is_empty() {
                return Ok(items);
            }
            if next_key == key {
                return Err(ChainError::Failed(NODE_ANSWER_UNREADABLE.failure(format!(
                    "the node answered {} with the same page key twice",
                    method.path()
                ))));
            }
            key = next_key;
        }
    }

    async fn query_bytes(&self, path: &str, data: Vec<u8>) -> Result<Vec<u8>, ChainError> {
        self.check_chain_id().await?;

        let method = "abci_query";
        let params =
            json!({"path": path, "data": hex::encode(data), "height": "0", "prove": false});
        let result = rpc::read(
            self.network.as_ref(),
            self.network()?,
            self.context(),
            method,
            params,
        )
        .await?
        .into_result(method)?;

        let response = result.get("response").ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure(format!("the answer to {path} has no response"))
        })?;
        let code = number_at(response, "/code", method)?;
        if code != 0 {
            return Err(ChainError::Refused(refusal_in(response, code, method)?));
        }

        match response.get("value") {
            None => Err(ChainError::Failed(
                NODE_ANSWER_UNREADABLE.failure(format!("the answer to {path} has no value")),
            )),
            // CometBFT writes empty bytes, the protobuf of a response whose every field is at
            // its default, as null.
            Some(Value::Null) => Ok(Vec::new()),
            Some(Value::String(value)) => BASE64.decode(value).map_err(|error| {
                ChainError::Failed(NODE_ANSWER_UNREADABLE.failure(format!(
                    "the value of the answer to {path} is no base64: {error}"
                )))
            }),
            Some(other) => Err(ChainError::Failed(NODE_ANSWER_UNREADABLE.failure(format!(
                "the value of the answer to {path} is {other}, not base64"
            )))),
        }
    }

    /// The account of `address`, of any type the auth module stores, or `None` when the chain
    /// has none.
    pub async fn account(&self, address: &Address) -> Result<Option<Account>, Failure> {
        self.call.refuse_an_ended_call()?;
        let request = QueryAccountRequest {
            address: address.as_str().to_owned(),
        };

        let answer = match self.query(ACCOUNT, &request).await {
            Ok(answer) => answer,
            Err(ChainError::Refused(refusal)) if refusal.is_not_found() => return Ok(None),
            Err(error) => return Err(error.into()),
        };

        let any = answer.account.ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the account query answered no account")
        })?;

        Account::of_any(address, &any).map(Some)
    }

    /// The account of the key that signs: `account_not_found` without one,
    /// `account_cannot_sign` for a module's account.
    async fn signing_account(&self, signing_key: &PublicKey) -> Result<Account, Failure> {
        let address = signing_key.address();

        let account = self.account(&address).await?.ok_or_else(|| {
            ACCOUNT_NOT_FOUND.failure(format!(
                "the chain has no account {address}: the key never received anything"
            ))
        })?;
        if account.account_type == AccountType::Module {
            return Err(ACCOUNT_CANNOT_SIGN.failure(format!(
                "{address} is the account of a module, which no key signs for"
            )));
        }

        Ok(account)
    }

    /// The keys of `labels`, in their order, among the keys the call names: `signers_invalid`
    /// for no label or one public key twice, under one label or two, `key_not_named` for a label
    /// the call does not name.
    fn signing_keys(&self, labels: &[KeyLabel]) -> Result<Vec<&NamedKey>, Failure> {
        if labels.is_empty() {
            return Err(SIGNERS_INVALID.failure("the transaction names no signer"));
        }
        let mut keys: Vec<&NamedKey> = Vec::new();
        for label in labels {
            let key = self.call.key(label)?;
            if let Some(named) = keys.iter().find(|named| named.public_key == key.public_key) {
                return Err(SIGNERS_INVALID.failure(format!(
                    "the transaction names the key {} twice, as `{}` and as `{label}`",
                    key.public_key, named.label
                )));
            }
            keys.push(key);
        }

        Ok(keys)
    }

    /// The transaction `labels` sign with `messages`: the signers among the keys the call names,
    /// what the transaction carries, checked against a delegated key's scope before anything
    /// reaches the node and, once the node's chain id is checked, against its grants on the
    /// chain at the host's time, and each signer's account.
    async fn prepared(
        &self,
        labels: &[KeyLabel],
        messages: &[TxMessage],
    ) -> Result<Prepared, ChainError> {
        let keys = self.signing_keys(labels)?;
        let carried = carried(&keys, messages)?;
        self.check_chain_id().await?;
        if let Some(delegated) = &carried.delegated {
            self.refuse_what_the_grants_do_not_allow(delegated, self.clock.now())
                .await?;
        }

        let mut signers = Vec::new();
        for key in keys {
            let account = self.signing_account(&key.public_key).await?;
            signers.push(TxSigner {
                public_key: key.public_key,
                account_number: account.account_number,
                sequence: account.sequence,
            });
        }

        Ok(Prepared { signers, carried })
    }

    /// What a transaction of `messages` signed by the keys `signers` names, in their order,
    /// uses: it is simulated with an empty signature of each and a fee of one unit of the
    /// network's fee denomination, paid by the first signer or, for a delegated key, by the fee
    /// grant of the key it acts for, and its gas and fee follow the bound network's adjustment
    /// and price. A command's plan shows it, and the command signs it ([`Chain::submit`]).
    /// `signers_invalid` for no signer or one twice, `key_not_named` for a key the call does not
    /// name, `approval_out_of_scope` for what a delegated key may not sign (decision X-29), and
    /// `account_not_found` for a signer without an account.
    ///
    /// The fee is there because the SDK's ante handler takes a fee only when it is not zero
    /// (`x/auth/ante/fee.go`): a simulation without one leaves out the gas of taking it, which
    /// every block uses, and a transaction that asks for its simulated gas runs out of it.
    pub async fn estimate(
        &self,
        signers: &[KeyLabel],
        messages: &[TxMessage],
    ) -> Result<Estimate, ChainError> {
        let network = self.network()?;
        let prepared = self.prepared(signers, messages).await?;

        let fee = Coin {
            denom: network.fee_denom.clone(),
            amount: DecimalString::from(SIMULATION_FEE),
        };
        let unsigned = prepared.unsigned(&fee, 0);
        let request = SimulateRequest {
            tx_bytes: unsigned.with_empty_signatures().into(),
            ..Default::default()
        };

        let simulated = self.query(SIMULATE, &request).await?;
        let gas_used = simulated
            .gas_info
            .map(|gas| gas.gas_used)
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the simulation answered no gas"))?;

        Estimate::of_gas_used(network, gas_used).map_err(ChainError::from)
    }

    /// The estimate of a transaction a plan cannot simulate before an earlier one is in a block,
    /// from the gas the plan assumes it uses, with the bound network's adjustment and price.
    pub fn estimate_of_gas(&self, gas_used: u64) -> Result<Estimate, Failure> {
        Estimate::of_gas_used(self.network()?, gas_used)
    }

    /// The estimate of a transaction that asks for exactly `gas_wanted`, with no adjustment: the
    /// most a step may ask (its bound), and the fee of that gas at the bound network's price.
    pub fn estimate_of_gas_wanted(&self, gas_wanted: u64) -> Result<Estimate, Failure> {
        Estimate::of_gas_wanted(self.network()?, gas_wanted, gas_wanted)
    }

    /// `estimate` with its gas wanted cut to `limit` if it is above it, and the fee of the cut
    /// gas: the gas a simulation asks for with the network's adjustment, but not more than a
    /// bound.
    pub fn estimate_at_most(&self, estimate: Estimate, limit: u64) -> Result<Estimate, Failure> {
        self.call.refuse_an_ended_call()?;
        if estimate.gas_wanted() <= limit {
            return Ok(estimate);
        }

        Estimate::of_gas_wanted(self.network()?, estimate.gas_used(), limit)
    }

    /// Looks for the transaction `hash` after short pauses until a block took it or the
    /// host's limit passed. A look that failed on the way (no connection, no answer in time, a
    /// broken answer) is tried again at the next pause; at the limit the wait ends with
    /// `tx_not_included`.
    async fn wait_for_block(&self, hash: &str) -> Result<Value, Failure> {
        let context = self.context();
        let method = "tx";
        let hash_bytes = hex::decode(hash).expect("the hash is the hex of a SHA-256");
        let started = self.clock.monotonic();
        let mut last_look = "no block took it yet".to_owned();

        loop {
            let waited = self.clock.monotonic().saturating_sub(started);
            if waited >= self.limits.block_wait {
                return Err(TX_NOT_INCLUDED.failure(format!(
                    "the transaction {hash} was sent but no block took it within {} s; the last \
                     look: {last_look}",
                    self.limits.block_wait.as_secs()
                )));
            }

            context
                .until_cancelled(async {
                    self.network.pause(self.limits.poll_interval).await;
                    Ok(())
                })
                .await?;

            let params = json!({"hash": BASE64.encode(&hash_bytes), "prove": false});
            match rpc::read(
                self.network.as_ref(),
                self.network()?,
                context,
                method,
                params,
            )
            .await
            {
                Ok(RpcAnswer::Result(result)) => return Ok(result),
                Ok(RpcAnswer::Error { data, .. }) if data.contains("not found") => {
                    "no block took it yet".clone_into(&mut last_look);
                }
                Ok(error) => return Err(error.into_result(method).unwrap_err()),
                Err(failure) if is_transient(&failure) => last_look = failure.message,
                Err(failure) => return Err(failure),
            }
        }
    }
}

/// A transaction's signers, in their order, with their accounts' numbers and sequences, and what
/// it carries.
struct Prepared {
    signers: Vec<TxSigner>,
    carried: Carried,
}

impl Prepared {
    /// The transaction with `fee` and the gas limit `gas_limit`.
    fn unsigned(&self, fee: &Coin, gas_limit: u64) -> UnsignedTx {
        UnsignedTx::new(
            &self.carried.messages,
            &self.signers,
            fee,
            self.carried.fee_granter(),
            gas_limit,
        )
    }

    /// The signatures of `approved` in the order of the signers: `signatures_mismatched` unless
    /// it holds one signature of each signer's key, in their order.
    fn signatures_of(&self, approved: Approved) -> Result<Vec<Signature>, Failure> {
        let asked: Vec<PublicKey> = self
            .signers
            .iter()
            .map(|signer| signer.public_key)
            .collect();
        let given: Vec<PublicKey> = approved
            .signatures
            .iter()
            .map(|signed| signed.public_key)
            .collect();
        if given != asked {
            let keys = |keys: &[PublicKey]| {
                keys.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            };

            return Err(SIGNATURES_MISMATCHED.failure(format!(
                "the signer answered signatures of [{}] for the signers [{}]; nothing was \
                 broadcast",
                keys(&given),
                keys(&asked)
            )));
        }

        Ok(approved
            .signatures
            .into_iter()
            .map(|signed| signed.signature)
            .collect())
    }
}

/// A failure of a look for a transaction after which it is tried again at the next pause (x-spec,
/// 05-lancuch: the wait rides out the time limit, a broken connection and a bad answer): the
/// network failed (a connection, a time limit, a connection broken before the answer), or the
/// answer is no JSON-RPC (`node_call_failed`), or it is JSON-RPC with a result but a status other
/// than 200, or with neither a result nor an error (`node_answer_unreadable`). A JSON-RPC error
/// is no failure here: it comes as an answer, and only "not found" is waited out. Any other
/// failure, such as a redirect, ends the wait at once.
fn is_transient(failure: &Failure) -> bool {
    [
        CONNECTION_FAILED,
        REQUEST_TIMED_OUT,
        REQUEST_FAILED,
        NODE_CALL_FAILED,
        NODE_ANSWER_UNREADABLE,
    ]
    .iter()
    .any(|code| code.code == failure.code)
}

/// `chain_id_mismatch` when the node of `network` serves `node_chain_id`, another chain.
fn refuse_another_chain(network: &Network, node_chain_id: &str) -> Result<(), Failure> {
    if node_chain_id == network.chain_id {
        return Ok(());
    }

    Err(CHAIN_ID_MISMATCH.failure(format!(
        "the node of {} at {} serves the chain {node_chain_id}, and the network names {}; x \
         neither reads from it nor signs for it",
        network.name, network.rpc, network.chain_id
    )))
}

/// The chain port of a call, full: the bound reading port, the network's changing call and the
/// signer, which approves through this port only, with a bound key, for the bound chain.
pub struct Chain {
    read: Rc<ChainRead>,
    network: Rc<dyn NetworkPort>,
    signer: Rc<dyn Signer>,
}

impl Chain {
    /// The port on the bound reading port `read`; only the port set builds one
    /// ([`PortSet::for_call`]).
    pub(crate) fn bound(
        read: Rc<ChainRead>,
        network: Rc<dyn NetworkPort>,
        signer: Rc<dyn Signer>,
    ) -> Self {
        Self {
            read,
            network,
            signer,
        }
    }

    /// The reading port this one is built on; both share what lives between calls.
    pub fn reading(&self) -> Rc<ChainRead> {
        self.read.clone()
    }

    /// Sends a transaction of `messages`, signed by the keys `signers` names, in their order
    /// (decision X-28), with the gas and fee of `estimate`, the one its plan showed, and waits
    /// for its block. It never simulates again, so the fee signed is the fee shown:
    ///
    /// 1. refuses an ended call, `call_ended`, no signer or one twice, `signers_invalid`, finds
    ///    each key among the keys the call names, `key_not_named` for any other (the acting key
    ///    or a key a field of the request points at, decision X-11), and refuses what a delegated
    ///    key may not sign, `approval_out_of_scope` (decision X-29), before anything reaches the
    ///    node;
    /// 2. checks the node's `chain_id` against the bound network's, `chain_id_mismatch`, and
    ///    reads each signing key's account, `account_not_found` without one and
    ///    `account_cannot_sign` for a module's;
    /// 3. asks the signer to approve the `SignDoc` of every signer at once (decision X-12) until
    ///    the call is cancelled: a call cancelled before the approval or while the signer is
    ///    asked ends here with `cancelled` at once, the signer's question is dropped (the vault
    ///    closes its window), and nothing is broadcast; an answer without one signature of each
    ///    key, in their order, is `signatures_mismatched`;
    /// 4. broadcasts the `TxRaw` with `broadcast_tx_sync`, through the network port, which
    ///    checks the cancellation right before the request leaves; every outcome but a readable
    ///    refusal of `check_tx` and a request that never left reports `tx_broadcast` with the
    ///    transaction's hash, once the network reported that the call may have reached the node;
    /// 5. waits for the block and gives the hash, height, gas, fee and the responses of the
    ///    messages the router gave; a refusal in the block is [`ChainError::RefusedInBlock`].
    ///
    /// A failure after the broadcast, but a refusal in the block, is
    /// [`ChainError::OutcomeUnknown`]. With `included: false` nothing proves a block took the
    /// transaction: it may still be in one, cancelled or not. With `included: true` a block took
    /// it with code 0, so it is on the chain and its messages ran, and what the node answered for
    /// it (its data, height or gas) could not be read.
    pub async fn submit(
        &self,
        signers: &[KeyLabel],
        messages: Vec<TxMessage>,
        estimate: &Estimate,
    ) -> Result<Submitted, ChainError> {
        let network = self.read.network()?.clone();
        let prepared = self.read.prepared(signers, &messages).await?;
        let context = self.read.context();

        let unsigned = prepared.unsigned(&estimate.fee, estimate.gas_wanted);
        let approval = Approval::Transaction {
            signers: unsigned.sign_docs(&network.chain_id, &prepared.signers),
        };
        // Ctrl-C before or while the signer is asked ends the question at once: its future is
        // dropped, so the signer gives no signature, and nothing is broadcast.
        let approved = context
            .until_cancelled(self.signer.approve(approval))
            .await?;
        let tx_bytes = unsigned.signed(&prepared.signatures_of(approved)?);
        let hash = hash_of(&tx_bytes);

        self.broadcast(context, &network, &tx_bytes, &hash).await?;

        self.included(&hash, estimate, prepared.carried.delegated.is_some())
            .await
            .map_err(|error| match error {
                ChainError::Failed(failure) => ChainError::OutcomeUnknown {
                    hash: hash.clone(),
                    failure,
                    included: false,
                },
                known => known,
            })
    }

    /// The broadcast transaction `hash` once a block took it: its refusal in the block, or
    /// what it gave, the responses of the messages a delegated key's `MsgExec` carried when it
    /// is `executed`. Every failure here comes after the broadcast. A failure of the wait or of
    /// the look for the block is returned as it is, for the caller to make it
    /// [`ChainError::OutcomeUnknown`] with `included: false`; a failure to read what a block took
    /// with code 0 is already `OutcomeUnknown` with `included: true`.
    async fn included(
        &self,
        hash: &str,
        estimate: &Estimate,
        executed: bool,
    ) -> Result<Submitted, ChainError> {
        let included = self.read.wait_for_block(hash).await?;
        let method = "tx";
        let result = included.get("tx_result").ok_or_else(|| {
            NODE_ANSWER_UNREADABLE
                .failure(format!("the node's answer to `{method}` has no tx_result"))
        })?;
        let block_code = number_at(result, "/code", method)?;
        if block_code != 0 {
            return Err(ChainError::RefusedInBlock {
                hash: hash.to_owned(),
                refusal: refusal_in(result, block_code, method)?,
                fee_taken: ante_handler_passed(result, method)?,
            });
        }

        // A block took it with code 0: what cannot be read from here on is no doubt about whether
        // the transaction is on the chain.
        Self::read_included(&included, result, hash, estimate, executed).map_err(|failure| {
            ChainError::OutcomeUnknown {
                hash: hash.to_owned(),
                failure,
                included: true,
            }
        })
    }

    /// What the node answered for a transaction a block took with code 0: its hash, height, gas
    /// and the responses of its messages.
    fn read_included(
        included: &Value,
        result: &Value,
        hash: &str,
        estimate: &Estimate,
        executed: bool,
    ) -> Result<Submitted, Failure> {
        let method = "tx";
        let data = text_at(result, "/data", method)?;
        let data = BASE64.decode(data).map_err(|error| {
            NODE_ANSWER_UNREADABLE
                .failure(format!("the data of the transaction is no base64: {error}"))
        })?;
        let msg_data =
            aura_chain_sdk::cosmos::base::abci::v1beta1::TxMsgData::decode(data.as_slice())
                .map_err(|error| {
                    NODE_ANSWER_UNREADABLE.failure(format!(
                        "the data of the transaction is no TxMsgData: {error}"
                    ))
                })?;

        let responses = if executed {
            results_of_exec(&msg_data.msg_responses)?
        } else {
            msg_data
                .msg_responses
                .into_iter()
                .map(MessageResponse::Typed)
                .collect()
        };

        Ok(Submitted {
            hash: hash.to_owned(),
            height: number_at(included, "/height", method)?,
            gas_wanted: number_at(result, "/gas_wanted", method)?,
            gas_used: number_at(result, "/gas_used", method)?,
            fee: estimate.fee.clone(),
            responses,
        })
    }

    /// Sends `tx_bytes` with `broadcast_tx_sync`. Every outcome after which the transaction may
    /// be in the node's mempool reports `tx_broadcast` with `hash` and, when it is a failure,
    /// ends with [`ChainError::OutcomeUnknown`]: a JSON-RPC error (e.g. "tx already exists in
    /// cache"), an answer that cannot be read, and a failure of the network once it reported
    /// that the call may have reached the node (e.g. a timeout). Only a readable refusal of
    /// `check_tx` reports none: the node took nothing.
    async fn broadcast(
        &self,
        context: &CallContext,
        network: &Network,
        tx_bytes: &[u8],
        hash: &str,
    ) -> Result<(), ChainError> {
        let method = "broadcast_tx_sync";
        let params = json!({"tx": BASE64.encode(tx_bytes)});
        let effects_before = context.effects().len();
        let report = || {
            context.report_effect(TX_BROADCAST.effect(&TxBroadcast {
                network: &network.name,
                hash,
            }));
        };
        let unknown = |failure: Failure| ChainError::OutcomeUnknown {
            hash: hash.to_owned(),
            failure,
            included: false,
        };

        let checked =
            match rpc::command(self.network.as_ref(), network, context, method, params).await {
                Ok(RpcAnswer::Result(checked)) => checked,
                Ok(error) => {
                    report();
                    return Err(unknown(error.into_result(method).unwrap_err()));
                }
                Err(failure) => {
                    let may_have_arrived = context.effects()[effects_before..]
                        .iter()
                        .any(|effect| effect.kind == COMMAND_SENT.kind);
                    if may_have_arrived {
                        report();
                        return Err(unknown(failure));
                    }
                    return Err(failure.into());
                }
            };

        let refusal = number_at(&checked, "/code", method).and_then(|code| match code {
            0 => Ok(None),
            code => refusal_in(&checked, code, method).map(Some),
        });
        match refusal {
            Ok(None) => {
                report();
                Ok(())
            }
            Ok(Some(refusal)) => Err(ChainError::Refused(refusal)),
            Err(unreadable) => {
                report();
                Err(unknown(unreadable))
            }
        }
    }
}

/// The responses of the messages a delegated key's one `MsgExec` carried: the results of its
/// response, `node_answer_unreadable` for any other answer.
fn results_of_exec(msg_responses: &[Any]) -> Result<Vec<MessageResponse>, Failure> {
    let unreadable = |problem: String| NODE_ANSWER_UNREADABLE.failure(problem);
    let [response] = msg_responses else {
        return Err(unreadable(format!(
            "the delegated key's transaction has {} responses, not the one of its MsgExec",
            msg_responses.len()
        )));
    };
    if response.type_url != MsgExecResponse::type_url() {
        return Err(unreadable(format!(
            "the response of the delegated key's MsgExec is {}",
            response.type_url
        )));
    }
    let exec = MsgExecResponse::decode(response.value.as_ref())
        .map_err(|error| unreadable(format!("the response is no MsgExecResponse: {error}")))?;

    Ok(exec
        .results
        .into_iter()
        .map(|result| MessageResponse::Untyped(result.to_vec()))
        .collect())
}

/// Whether the ante handler passed in the block whose `tx_result` is `result`: the SDK keeps the
/// ante handler's events only when it passed (`baseapp.runTx`), and its fee decorator always
/// emits a `tx` event with `fee` and `fee_payer` (`x/auth/ante/fee.go`). A refusal in the block
/// with that event took the fee and moved the sequence on; one without it wrote nothing.
/// `node_answer_unreadable` when `events` is no list of events with their attributes.
fn ante_handler_passed(result: &Value, method: &str) -> Result<bool, Failure> {
    let unreadable = || {
        NODE_ANSWER_UNREADABLE.failure(format!(
            "the node's answer to `{method}` has no list of events with their attributes in its \
             tx_result"
        ))
    };
    let events = result
        .get("events")
        .and_then(Value::as_array)
        .ok_or_else(unreadable)?;

    let mut passed = false;
    for event in events {
        let kind = event.get("type").and_then(Value::as_str);
        let attributes = event
            .get("attributes")
            .and_then(Value::as_array)
            .ok_or_else(unreadable)?;
        let names_the_fee_payer = attributes
            .iter()
            .any(|attribute| attribute.get("key").and_then(Value::as_str) == Some("fee_payer"));
        passed |= kind == Some("tx") && names_the_fee_payer;
    }

    Ok(passed)
}

/// The refusal in a node's `response`, `check_tx` answer or `tx_result` with the code `code`:
/// its codespace and log, both texts.
fn refusal_in(answer: &Value, code: u64, method: &str) -> Result<ChainRefusal, Failure> {
    let code = u32::try_from(code).map_err(|_| {
        NODE_ANSWER_UNREADABLE.failure(format!(
            "the node's answer to `{method}` has the code {code}, past the codes of the chain"
        ))
    })?;

    Ok(ChainRefusal {
        codespace: text_at(answer, "/codespace", method)?.to_owned(),
        code,
        log: text_at(answer, "/log", method)?.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: &[RegisteredError] = &[
        identity::IDENTITY_NOT_FOUND,
        RegisteredError {
            codespace: "identity",
            code: 3,
            description: "invalid name",
        },
        RegisteredError {
            codespace: "identity",
            code: 4,
            description: "name taken",
        },
    ];

    fn refusal(codespace: &str, code: u32, log: &str) -> ChainRefusal {
        ChainRefusal {
            codespace: codespace.to_owned(),
            code,
            log: log.to_owned(),
        }
    }

    fn code_of(refusal: &ChainRefusal) -> Option<u32> {
        refusal.registered_in(IDENTITY).map(|error| error.code)
    }

    /// The logs as the localnet wrote them (aura-local-1, read-only queries and simulations).
    #[test]
    fn a_module_error_is_found_as_the_chain_gives_it() {
        let missing = refusal(
            "sdk",
            22,
            "name \"zz-no-such-name\": identity not found: key not found",
        );
        let invalid = refusal(
            "sdk",
            18,
            "\"BAD NAME\" is not a top-level name: invalid name: invalid request",
        );
        let simulated = refusal(
            "sdk",
            6,
            "rpc error: code = Unknown desc = failed to execute message; message index: 0: \
             \"c-5fb121\": name taken [mirrorboards-aura/aura-node-modules@v0.0.0-20261208124415-\
             9004968fee21/identity/keeper/msg_server.go:610] with gas used: '31884': unknown \
             request",
        );
        let in_the_block = refusal(
            "identity",
            4,
            "failed to execute message; message index: 0: \"c-5fb121\": name taken",
        );

        assert_eq!(code_of(&missing), Some(2));
        assert_eq!(code_of(&invalid), Some(3));
        assert_eq!(code_of(&simulated), Some(4));
        assert_eq!(code_of(&in_the_block), Some(4));
    }

    #[test]
    fn a_description_counts_only_as_an_error_s_text() {
        let another_module = refusal("service", 4, "\"public\": service name taken");
        let inside_a_word = refusal("sdk", 6, "x: service name taken: unknown request");
        let not_at_an_end = refusal("sdk", 6, "x: name taken twice: unknown request");
        let only_the_sdk = refusal("sdk", 22, "account aura1x not found: key not found");

        assert_eq!(code_of(&another_module), None);
        assert_eq!(code_of(&inside_a_word), None);
        assert_eq!(code_of(&not_at_an_end), None);
        assert_eq!(code_of(&only_the_sdk), None);
    }
}
