//! The chain port: the composed port that talks to a node through CometBFT RPC on the network
//! port (decision X-9). It has one implementation, here, the same on every host; a host never
//! writes it. [`ChainRead`] reads: the node's status, typed queries, accounts and simulations.
//! [`Chain`] extends it with [`Chain::submit`], which signs through the signer port, broadcasts
//! and waits for the block.
//!
//! | Call | Way to the node |
//! |------|-----------------|
//! | [`ChainRead::status`] | `status` |
//! | [`ChainRead::query`] | `abci_query` with the gRPC path and the protobuf request |
//! | [`ChainRead::account`] | `abci_query` `/cosmos.auth.v1beta1.Query/Account` |
//! | [`ChainRead::estimate`] | `abci_query` `/cosmos.tx.v1beta1.Service/Simulate` |
//! | [`Chain::submit`] | `broadcast_tx_sync`, then `tx?hash=…` after short pauses |
//!
//! A refusal of the chain (a code other than 0 in `abci_query`, in `check_tx` or in the block)
//! is a [`ChainRefusal`] with the node's codespace, code and log; a router turns the refusals
//! of its own module into its own codes and lets the rest become `chain_refused`.

pub mod effects;
pub mod failures;
mod rpc;
mod transaction;

use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use aura_chain_sdk::cosmos::auth::v1beta1::{
    BaseAccount, QueryAccountRequest, QueryAccountResponse,
};
use aura_chain_sdk::cosmos::tx::v1beta1::{SimulateRequest, SimulateResponse};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pbjson_types::Any;
use prost::{Message, Name};
use serde_json::{Value, json};
use x_core::{Address, CallContext, Coin, DecimalString, Failure, SafeInteger, Transaction};

use self::effects::{TX_BROADCAST, TxBroadcast};
use self::failures::{
    ACCOUNT_NOT_FOUND, CHAIN_ID_MISMATCH, CHAIN_REFUSED, FEE_NOT_COMPUTABLE,
    NODE_ANSWER_UNREADABLE, TX_NOT_INCLUDED,
};
use self::rpc::{RpcAnswer, number_at, text_at};
pub use self::transaction::TxMessage;
use self::transaction::{UnsignedTx, hash_of};
use crate::clock::Clock;
use crate::network::{Network, NetworkRead};
use crate::signer::{Approval, Signer};

/// The codespace of the Cosmos SDK's own errors.
pub const SDK_CODESPACE: &str = "sdk";

/// The SDK's code for "key not found", which a query for a missing object answers with.
pub const SDK_KEY_NOT_FOUND: u32 = 22;

/// The SDK's code for "invalid request".
pub const SDK_INVALID_REQUEST: u32 = 18;

/// How long the chain port waits, set by the host in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainLimits {
    /// How long a sent transaction may wait for its block.
    pub block_wait: Duration,
    /// The pause between two looks for the transaction.
    pub poll_interval: Duration,
}

impl Default for ChainLimits {
    fn default() -> Self {
        Self {
            block_wait: Duration::from_secs(60),
            poll_interval: Duration::from_secs(1),
        }
    }
}

/// A query method of the chain, declared once with its request and response types.
///
/// ```ignore
/// pub const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
///     QueryMethod::new("/aura.identity.v1.Query/IdentityByName");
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

/// The account query of the auth module.
pub const ACCOUNT: QueryMethod<QueryAccountRequest, QueryAccountResponse> =
    QueryMethod::new("/cosmos.auth.v1beta1.Query/Account");

/// The simulation of the tx service.
pub const SIMULATE: QueryMethod<SimulateRequest, SimulateResponse> =
    QueryMethod::new("/cosmos.tx.v1beta1.Service/Simulate");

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
}

/// What a chain call ends with when it does not answer: the chain's refusal, which a router
/// may turn into its own code, or any other failure.
#[derive(Debug, Clone, PartialEq)]
pub enum ChainError {
    Refused(ChainRefusal),
    Failed(Failure),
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
            ChainError::Failed(failure) => failure,
            ChainError::Refused(refusal) => CHAIN_REFUSED.failure(format!(
                "the chain refused: codespace {}, code {}: {}",
                refusal.codespace, refusal.code, refusal.log
            )),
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

/// An account's number and sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub address: Address,
    pub account_number: u64,
    pub sequence: u64,
}

/// What a transaction of the acting key would use: gas and fee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    /// The gas a simulation used.
    pub gas_used: u64,
    /// The gas the transaction asks for: the gas used times the network's adjustment.
    pub gas_wanted: u64,
    /// The fee: the gas wanted times the network's gas price, rounded up.
    pub fee: Coin,
}

/// A transaction a block took.
#[derive(Debug, Clone, PartialEq)]
pub struct Submitted {
    pub hash: String,
    pub height: u64,
    pub gas_wanted: u64,
    pub gas_used: u64,
    pub fee: Coin,
    /// The responses of the messages, in their order (`TxMsgData.msg_responses`).
    pub msg_responses: Vec<Any>,
}

impl Submitted {
    /// The response of the message at `index`, of the type `M`.
    pub fn response<M: Message + Name + Default>(&self, index: usize) -> Result<M, Failure> {
        let unreadable = |problem: String| NODE_ANSWER_UNREADABLE.failure(problem);

        let any = self
            .msg_responses
            .get(index)
            .ok_or_else(|| unreadable(format!("the transaction has no response {index}")))?;
        if any.type_url != M::type_url() {
            return Err(unreadable(format!(
                "the response {index} is {}, not {}",
                any.type_url,
                M::type_url()
            )));
        }

        M::decode(any.value.as_ref())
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

/// The chain port, reading: built once by the framework on the network and the clock.
pub struct ChainRead {
    network: Rc<dyn NetworkRead>,
    clock: Arc<dyn Clock>,
    limits: ChainLimits,
}

impl ChainRead {
    pub fn new(network: Rc<dyn NetworkRead>, clock: Arc<dyn Clock>, limits: ChainLimits) -> Self {
        Self {
            network,
            clock,
            limits,
        }
    }

    /// The node's status: `chain_id`, height, block time and version.
    pub async fn status(&self, context: &CallContext) -> Result<NodeStatus, Failure> {
        let method = "status";
        let result = rpc::read(self.network.as_ref(), context, method, json!({}))
            .await?
            .into_result(method)?;

        Ok(NodeStatus {
            chain_id: text_at(&result, "/node_info/network", method)?.to_owned(),
            height: number_at(&result, "/sync_info/latest_block_height", method)?,
            block_time: text_at(&result, "/sync_info/latest_block_time", method)?.to_owned(),
            node_version: text_at(&result, "/node_info/version", method)?.to_owned(),
        })
    }

    /// The typed query `method` with `request`.
    pub async fn query<Request, Response>(
        &self,
        context: &CallContext,
        method: QueryMethod<Request, Response>,
        request: &Request,
    ) -> Result<Response, ChainError>
    where
        Request: Message,
        Response: Message + Default,
    {
        let bytes = self
            .query_bytes(context, method.path(), request.encode_to_vec())
            .await?;

        Response::decode(bytes.as_slice()).map_err(|error| {
            ChainError::Failed(NODE_ANSWER_UNREADABLE.failure(format!(
                "the answer to {} is no protobuf of its response: {error}",
                method.path()
            )))
        })
    }

    async fn query_bytes(
        &self,
        context: &CallContext,
        path: &str,
        data: Vec<u8>,
    ) -> Result<Vec<u8>, ChainError> {
        let method = "abci_query";
        let params =
            json!({"path": path, "data": hex::encode(data), "height": "0", "prove": false});
        let result = rpc::read(self.network.as_ref(), context, method, params)
            .await?
            .into_result(method)?;

        let response = result.get("response").cloned().unwrap_or(Value::Null);
        let code = number_at(&response, "/code", method).unwrap_or_default();

        if code != 0 {
            return Err(ChainError::Refused(refusal_in(&response, code)));
        }

        match response.get("value") {
            None | Some(Value::Null) => Ok(Vec::new()),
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

    /// The account of `address`, or `None` when the chain has none.
    pub async fn account(
        &self,
        context: &CallContext,
        address: &Address,
    ) -> Result<Option<Account>, Failure> {
        let request = QueryAccountRequest {
            address: address.as_str().to_owned(),
        };

        let answer = match self.query(context, ACCOUNT, &request).await {
            Ok(answer) => answer,
            Err(ChainError::Refused(refusal)) if refusal.is_not_found() => return Ok(None),
            Err(error) => return Err(error.into()),
        };

        let unreadable = |problem: &str| NODE_ANSWER_UNREADABLE.failure(problem.to_owned());
        let any = answer
            .account
            .ok_or_else(|| unreadable("the account query answered no account"))?;
        if any.type_url != BaseAccount::type_url() {
            return Err(unreadable(&format!(
                "the account of {address} is a {}, which x does not sign for",
                any.type_url
            )));
        }
        let account = BaseAccount::decode(any.value.as_ref())
            .map_err(|_| unreadable("the account is no BaseAccount"))?;

        Ok(Some(Account {
            address: address.clone(),
            account_number: account.account_number,
            sequence: account.sequence,
        }))
    }

    /// The account of the acting key; `account_not_found` without one.
    async fn acting_account(&self, context: &CallContext) -> Result<Account, Failure> {
        let address = context.required_actor()?.address();

        self.account(context, &address).await?.ok_or_else(|| {
            ACCOUNT_NOT_FOUND.failure(format!(
                "the chain has no account {address}: the key never received anything"
            ))
        })
    }

    /// What a transaction of `messages` signed by the acting key would use: it is simulated
    /// with an empty signature, and its gas and fee follow the network's adjustment and price.
    pub async fn estimate(
        &self,
        context: &CallContext,
        messages: &[TxMessage],
    ) -> Result<Estimate, ChainError> {
        let account = self.acting_account(context).await?;

        self.estimate_for(context, &account, messages).await
    }

    async fn estimate_for(
        &self,
        context: &CallContext,
        account: &Account,
        messages: &[TxMessage],
    ) -> Result<Estimate, ChainError> {
        let network = context.required_network()?;
        let actor = context.required_actor()?;

        let unsigned = UnsignedTx::new(messages, &actor.public_key, account.sequence, None);
        let request = SimulateRequest {
            tx_bytes: unsigned.with_empty_signature().into(),
            ..Default::default()
        };

        let simulated = self.query(context, SIMULATE, &request).await?;
        let gas_used = simulated
            .gas_info
            .map(|gas| gas.gas_used)
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the simulation answered no gas"))?;

        let not_computable = |problem: String| FEE_NOT_COMPUTABLE.failure(problem);
        let adjustment = network.gas_adjustment().map_err(not_computable)?;
        let price = network.gas_price().map_err(not_computable)?;
        let gas_wanted = adjustment
            .times_rounded_up(gas_used)
            .ok_or_else(|| not_computable("the gas wanted is too large".to_owned()))?;
        let fee_amount = price
            .times_rounded_up(gas_wanted)
            .ok_or_else(|| not_computable("the fee is too large".to_owned()))?;

        Ok(Estimate {
            gas_used,
            gas_wanted,
            fee: Coin {
                denom: network.fee_denom.clone(),
                amount: DecimalString::from(fee_amount),
            },
        })
    }

    /// Looks for the transaction `hash` after short pauses until a block took it or the
    /// host's limit passed.
    async fn wait_for_block(&self, context: &CallContext, hash: &str) -> Result<Value, Failure> {
        let method = "tx";
        let hash_bytes = hex::decode(hash).expect("the hash is the hex of a SHA-256");
        let started = self.clock.monotonic();

        loop {
            let waited = self.clock.monotonic().saturating_sub(started);
            if waited >= self.limits.block_wait {
                return Err(TX_NOT_INCLUDED.failure(format!(
                    "the transaction {hash} was sent but no block took it within {} s",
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
            match rpc::read(self.network.as_ref(), context, method, params).await? {
                RpcAnswer::Result(result) => return Ok(result),
                RpcAnswer::Error { data, .. } if data.contains("not found") => continue,
                error => return Err(error.into_result(method).unwrap_err()),
            }
        }
    }
}

/// The chain port, full: the reading port, the network's changing call and the signer.
pub struct Chain {
    read: Rc<ChainRead>,
    network: Rc<dyn Network>,
    signer: Rc<dyn Signer>,
}

impl Chain {
    pub fn new(read: Rc<ChainRead>, network: Rc<dyn Network>, signer: Rc<dyn Signer>) -> Self {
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

    /// Sends a transaction of `messages`, signed by the acting key, and waits for its block:
    ///
    /// 1. checks the node's `chain_id` against the network's, `chain_id_mismatch` before
    ///    anything is signed;
    /// 2. reads the acting key's account, `account_not_found` without one;
    /// 3. simulates the transaction for its gas and fee ([`ChainRead::estimate`]);
    /// 4. asks the signer to approve the `SignDoc` (decision X-12);
    /// 5. broadcasts the `TxRaw` with `broadcast_tx_sync` and reports `tx_broadcast`;
    /// 6. waits for the block and gives the hash, height, gas, fee and message responses.
    pub async fn submit(
        &self,
        context: &CallContext,
        messages: Vec<TxMessage>,
    ) -> Result<Submitted, ChainError> {
        let network = context.required_network()?.clone();
        let actor = context.required_actor()?.clone();

        let status = self.read.status(context).await?;
        if status.chain_id != network.chain_id {
            return Err(ChainError::Failed(CHAIN_ID_MISMATCH.failure(format!(
                "the node of {} serves the chain {}, and the network names {}; nothing was signed",
                network.name, status.chain_id, network.chain_id
            ))));
        }

        let account = self.read.acting_account(context).await?;
        let estimate = self.read.estimate_for(context, &account, &messages).await?;

        let unsigned = UnsignedTx::new(
            &messages,
            &actor.public_key,
            account.sequence,
            Some((&estimate.fee, estimate.gas_wanted)),
        );
        let sign_doc = unsigned.sign_doc(&network.chain_id, account.account_number);
        let approved = self
            .signer
            .approve(Approval::Transaction {
                public_key: actor.public_key,
                chain_id: network.chain_id.clone(),
                sign_doc,
            })
            .await?;
        let tx_bytes = unsigned.signed(&approved.signature);
        let hash = hash_of(&tx_bytes);

        let method = "broadcast_tx_sync";
        let params = json!({"tx": BASE64.encode(&tx_bytes)});
        let checked = rpc::command(self.network.as_ref(), context, method, params)
            .await?
            .into_result(method)?;

        let check_code = number_at(&checked, "/code", method)?;
        if check_code != 0 {
            return Err(ChainError::Refused(refusal_in(&checked, check_code)));
        }

        context.report_effect(TX_BROADCAST.effect(&TxBroadcast {
            network: &network.name,
            hash: &hash,
        }));

        let included = self.read.wait_for_block(context, &hash).await?;
        let method = "tx";
        let result = included.get("tx_result").cloned().unwrap_or(Value::Null);
        let block_code = number_at(&result, "/code", method).unwrap_or_default();
        if block_code != 0 {
            return Err(ChainError::Refused(refusal_in(&result, block_code)));
        }

        let data = match result.get("data").and_then(Value::as_str) {
            Some(data) => BASE64.decode(data).map_err(|error| {
                NODE_ANSWER_UNREADABLE
                    .failure(format!("the data of the transaction is no base64: {error}"))
            })?,
            None => Vec::new(),
        };
        let msg_data =
            aura_chain_sdk::cosmos::base::abci::v1beta1::TxMsgData::decode(data.as_slice())
                .map_err(|error| {
                    NODE_ANSWER_UNREADABLE.failure(format!(
                        "the data of the transaction is no TxMsgData: {error}"
                    ))
                })?;

        Ok(Submitted {
            hash,
            height: number_at(&included, "/height", method)?,
            gas_wanted: number_at(&result, "/gas_wanted", method)?,
            gas_used: number_at(&result, "/gas_used", method)?,
            fee: estimate.fee,
            msg_responses: msg_data.msg_responses,
        })
    }
}

/// The refusal in a node's `response` or `tx_result` with the code `code`.
fn refusal_in(answer: &Value, code: u64) -> ChainRefusal {
    let text = |key: &str| {
        answer
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };

    ChainRefusal {
        codespace: text("codespace"),
        code: u32::try_from(code).unwrap_or(u32::MAX),
        log: text("log"),
    }
}
