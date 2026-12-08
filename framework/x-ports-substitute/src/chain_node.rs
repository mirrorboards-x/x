//! A substitute CometBFT node on the substitute network (x-spec, "Porty zastępcze"): `status`,
//! `abci_query` by path, `broadcast_tx_sync` and `tx` over JSON-RPC, with state the test sets.
//!
//! The node answers as the chain does where it matters to `x`, refusals included:
//!
//! | Where | What runs | A refusal |
//! |-------|-----------|-----------|
//! | a query (`abci_query`) | the query's handler | `sdk` 22, 18, 4 or 6 by the error's gRPC code, the log `<message>: <description>: <sdk description>` |
//! | `Simulate` | the checks of `check_tx` but the signature, then the fee and every message's handler in order, on a copy of the state it drops | `sdk` 6, the log `rpc error: code = Unknown desc = <error> [<place>] with gas used: '<gas>': unknown request` |
//! | `check_tx` | the decoding, each message's `ValidateBasic`, the sequence, the signature and the fee payer's balance for the fee | the error's own codespace and code, the log `<message>: <description>` |
//! | the block | the sequence and the fee as the ante handler takes them, then every message's handler in order | the error's own codespace and code, the log `failed to execute message; message index: <i>: <message>: <description>` |
//!
//! A transaction is atomic, as on the chain: a refusal of one message puts back the state of
//! every message before it, the node's accounts and every module's state
//! ([`SubstituteNode::keep_module_state`]); only the sequence and the fee, which the ante
//! handler took before the messages, stay. The fee payer is the signer.
//!
//! The auth module's `Account`, the bank's `AllBalances` and `MsgSend` and the tx service's
//! `Simulate` are built in; a test answers any other query and message with typed handlers
//! ([`SubstituteNode::answer_query`], [`SubstituteNode::answer_message`]) that refuse with a
//! [`NodeRefusal`], a registered error wrapped with a message as `errorsmod.Wrapf` makes it. A
//! message's handler takes what the message costs from an account through the node's [`Bank`].
//! A list answers [`PAGE_LIMIT`] items a page, as the SDK does, and names the next page in
//! `next_key`.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use aura_chain_sdk::cosmos::auth::v1beta1::{
    BaseAccount, ModuleAccount, QueryAccountRequest, QueryAccountResponse,
};
use aura_chain_sdk::cosmos::bank::v1beta1::{
    MsgSend, MsgSendResponse, QueryAllBalancesRequest, QueryAllBalancesResponse,
};
use aura_chain_sdk::cosmos::base::abci::v1beta1::{GasInfo, TxMsgData};
use aura_chain_sdk::cosmos::base::query::v1beta1::{PageRequest, PageResponse};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::v1beta1::{
    AuthInfo, Fee, SignDoc, SimulateRequest, SimulateResponse, TxBody, TxRaw,
};
use aura_chain_sdk::cosmos::vesting::v1beta1::{
    BaseVestingAccount, ContinuousVestingAccount, DelayedVestingAccount, PeriodicVestingAccount,
    PermanentLockedAccount,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use pbjson_types::Any;
use prost::{Message, Name};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use x_core::{Address, PublicKey};
use x_ports::chain::{
    ACCOUNT, AccountType, ChainRefusal, QueryMethod, RegisteredError, SDK_CODESPACE, SIMULATE,
};
use x_ports::network::HttpAnswer;

use crate::network::{ReceivedCall, ServerAnswer, SubstituteServer};

/// The gas a simulation of a transaction uses: a base and a part per message.
pub const SIMULATED_GAS_BASE: u64 = 60_000;
pub const SIMULATED_GAS_PER_MESSAGE: u64 = 40_000;

/// The items of one page of a list when the request names no limit, as in the SDK.
pub const PAGE_LIMIT: usize = 100;

/// Where a refusal of a simulation says it was made; the chain names a Go file and line there.
const PLACE: &str = "x-ports-substitute/src/chain_node.rs";

/// The gRPC code an error was registered with (`errorsmod.RegisterWithGRPCCode`), which
/// decides the SDK's error a query answers it with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrpcCode {
    NotFound,
    InvalidArgument,
    AlreadyExists,
    PermissionDenied,
    FailedPrecondition,
    Unauthenticated,
    Unknown,
}

/// An error of the chain the node refuses with: as registered, and its gRPC code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeError {
    pub registered: RegisteredError,
    pub grpc: GrpcCode,
}

impl NodeError {
    /// An error of the codespace `sdk`.
    pub const fn sdk(code: u32, description: &'static str, grpc: GrpcCode) -> Self {
        Self {
            registered: RegisteredError {
                codespace: SDK_CODESPACE,
                code,
                description,
            },
            grpc,
        }
    }

    /// The error wrapped with `message`, as `errorsmod.Wrapf(error, message)`.
    pub fn wrap(self, message: impl Into<String>) -> NodeRefusal {
        NodeRefusal {
            error: self,
            message: message.into(),
        }
    }
}

/// The errors of the SDK the node meets.
pub const SDK_TX_DECODE: NodeError = NodeError::sdk(2, "tx parse error", GrpcCode::Unknown);
pub const SDK_UNAUTHORIZED: NodeError =
    NodeError::sdk(4, "unauthorized", GrpcCode::Unauthenticated);
pub const SDK_INSUFFICIENT_FUNDS: NodeError =
    NodeError::sdk(5, "insufficient funds", GrpcCode::Unknown);
pub const SDK_UNKNOWN_REQUEST: NodeError = NodeError::sdk(6, "unknown request", GrpcCode::Unknown);
pub const SDK_INVALID_ADDRESS: NodeError =
    NodeError::sdk(7, "invalid address", GrpcCode::InvalidArgument);
pub const SDK_UNKNOWN_ADDRESS: NodeError = NodeError::sdk(9, "unknown address", GrpcCode::Unknown);
pub const SDK_INVALID_REQUEST: NodeError =
    NodeError::sdk(18, "invalid request", GrpcCode::InvalidArgument);
pub const SDK_INVALID_COINS: NodeError =
    NodeError::sdk(10, "invalid coins", GrpcCode::InvalidArgument);
pub const SDK_KEY_NOT_FOUND: NodeError = NodeError::sdk(22, "key not found", GrpcCode::NotFound);
pub const SDK_WRONG_SEQUENCE: NodeError =
    NodeError::sdk(32, "incorrect account sequence", GrpcCode::Unknown);

/// A refusal on the node: an error wrapped with a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRefusal {
    pub error: NodeError,
    pub message: String,
}

impl NodeRefusal {
    /// The refusal's text, as Go's `err.Error()` writes it: `<message>: <description>`.
    pub fn text(&self) -> String {
        match self.message.as_str() {
            "" => self.error.registered.description.to_owned(),
            message => format!("{message}: {}", self.error.registered.description),
        }
    }

    /// The refusal as a query answers it: the SDK's error of its gRPC code, wrapping its text.
    fn of_query(&self) -> ChainRefusal {
        let sdk = match self.error.grpc {
            GrpcCode::NotFound => SDK_KEY_NOT_FOUND,
            GrpcCode::InvalidArgument | GrpcCode::FailedPrecondition => SDK_INVALID_REQUEST,
            GrpcCode::Unauthenticated => SDK_UNAUTHORIZED,
            GrpcCode::AlreadyExists | GrpcCode::PermissionDenied | GrpcCode::Unknown => {
                SDK_UNKNOWN_REQUEST
            }
        };

        ChainRefusal {
            codespace: sdk.registered.codespace.to_owned(),
            code: sdk.registered.code,
            log: format!("{}: {}", self.text(), sdk.registered.description),
        }
    }
}

/// How a transaction failed, before or in its messages.
#[derive(Debug, Clone)]
struct TxFailure {
    error: NodeError,
    /// The text of the error, with the index of its message when a message failed.
    text: String,
}

impl TxFailure {
    fn of(refusal: &NodeRefusal) -> Self {
        Self {
            error: refusal.error,
            text: refusal.text(),
        }
    }

    fn of_message(index: usize, refusal: &NodeRefusal) -> Self {
        Self {
            error: refusal.error,
            text: format!(
                "failed to execute message; message index: {index}: {}",
                refusal.text()
            ),
        }
    }

    /// The failure as `check_tx` and the block answer it: the error's own codespace and code.
    fn of_transaction(&self) -> ChainRefusal {
        ChainRefusal {
            codespace: self.error.registered.codespace.to_owned(),
            code: self.error.registered.code,
            log: self.text.clone(),
        }
    }

    /// The failure as `Simulate` answers it: the tx service's gRPC error `Unknown`, which the
    /// query turns into the SDK's `unknown request`.
    fn of_simulation(&self, gas_used: u64) -> ChainRefusal {
        let unknown = SDK_UNKNOWN_REQUEST.registered;

        ChainRefusal {
            codespace: unknown.codespace.to_owned(),
            code: unknown.code,
            log: format!(
                "rpc error: code = Unknown desc = {} [{PLACE}] with gas used: '{gas_used}': {}",
                self.text, unknown.description
            ),
        }
    }
}

/// Where a transaction is checked: in a simulation, which checks no signature, or before a
/// block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Execution {
    Simulation,
    Block,
}

/// An account of the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAccount {
    pub account_type: AccountType,
    pub account_number: u64,
    pub sequence: u64,
    pub balances: Vec<(String, u128)>,
}

impl NodeAccount {
    /// The account of a key, a `BaseAccount`.
    pub fn base(account_number: u64, sequence: u64, balances: Vec<(String, u128)>) -> Self {
        Self {
            account_type: AccountType::Base,
            account_number,
            sequence,
            balances,
        }
    }
}

type QueryHandler = Rc<dyn Fn(&[u8]) -> Result<Vec<u8>, NodeRefusal>>;
type ValidateBasic = Rc<dyn Fn(&Any) -> Result<(), NodeRefusal>>;
type Deliver = Rc<dyn Fn(&Address, &Bank<'_>, &Any) -> Result<Any, NodeRefusal>>;
/// Puts back what a module kept when its state was saved.
pub type RestoreState = Box<dyn FnOnce()>;
type SaveState = Rc<dyn Fn() -> RestoreState>;

/// A message type's `ValidateBasic` and its handler.
#[derive(Clone)]
struct MessageHandlers {
    validate: ValidateBasic,
    deliver: Deliver,
}

/// A transaction the node took into a block.
#[derive(Debug, Clone)]
struct IncludedTx {
    height: u64,
    result: Value,
    tx: Vec<u8>,
    /// How many more looks for it see nothing yet.
    hidden_for: u32,
}

struct NodeState {
    chain_id: String,
    height: u64,
    block_time: String,
    version: String,
    accounts: BTreeMap<String, NodeAccount>,
    queries: BTreeMap<String, QueryHandler>,
    messages: BTreeMap<String, MessageHandlers>,
    txs: BTreeMap<String, IncludedTx>,
    looks_before_inclusion: u32,
    /// The gas the next simulations use, in order, before the gas of their messages.
    scripted_gas: VecDeque<u64>,
    /// The fee of every transaction a block took, in order.
    delivered_fees: Vec<Fee>,
    /// How each module mounted on the node saves its state.
    module_states: Vec<SaveState>,
}

/// The bank as a message's handler sees it: what the message costs leaves an account here.
pub struct Bank<'node> {
    state: &'node RefCell<NodeState>,
}

impl Bank<'_> {
    /// Takes `amount` of `denom` from the account `address`, as the module's
    /// `SendCoinsFromAccountToModule` does: the SDK's `insufficient funds` when its balance is
    /// smaller. Nothing is taken for 0.
    pub fn take(&self, address: &Address, denom: &str, amount: u128) -> Result<(), NodeRefusal> {
        take_from(
            &mut self.state.borrow_mut().accounts,
            address.as_str(),
            denom,
            amount,
        )
    }
}

/// What a transaction's messages may change, saved before them.
struct SavedState {
    accounts: BTreeMap<String, NodeAccount>,
    modules: Vec<RestoreState>,
}

/// The substitute node; place it on a [`crate::SubstituteNetwork`] at the network's RPC address.
pub struct SubstituteNode {
    state: RefCell<NodeState>,
}

/// The page of `items` a request's `page` asks for, and the page's answer: at most the page's
/// limit, or [`PAGE_LIMIT`], from the item its key names; `next_key` names the item after it,
/// or is empty after the last.
pub fn page_of<T: Clone>(
    items: &[T],
    page: Option<&PageRequest>,
) -> Result<(Vec<T>, PageResponse), NodeRefusal> {
    let key = page.map(|page| page.key.as_ref()).unwrap_or_default();
    let start = match key {
        [] => 0,
        key => {
            let bytes: [u8; 8] = key.try_into().map_err(|_| {
                SDK_INVALID_REQUEST.wrap(format!(
                    "the page key {} is no key of this list",
                    hex::encode(key)
                ))
            })?;
            usize::try_from(u64::from_be_bytes(bytes)).unwrap_or(usize::MAX)
        }
    };
    let limit = page
        .map(|page| page.limit)
        .filter(|limit| *limit > 0)
        .map_or(PAGE_LIMIT, |limit| {
            usize::try_from(limit).unwrap_or(usize::MAX)
        });

    let end = start.saturating_add(limit).min(items.len());
    let taken = items.get(start..end).unwrap_or_default().to_vec();
    let next_key = if end < items.len() {
        (end as u64).to_be_bytes().to_vec()
    } else {
        Vec::new()
    };

    Ok((
        taken,
        PageResponse {
            next_key: next_key.into(),
            total: 0,
        },
    ))
}

impl SubstituteNode {
    /// A node of the chain `chain_id` at `height`, with no account.
    pub fn new(chain_id: &str, height: u64) -> Self {
        Self {
            state: RefCell::new(NodeState {
                chain_id: chain_id.to_owned(),
                height,
                block_time: "2026-12-08T12:00:00.000000000Z".to_owned(),
                version: "0.38.26".to_owned(),
                accounts: BTreeMap::new(),
                queries: BTreeMap::new(),
                messages: BTreeMap::new(),
                txs: BTreeMap::new(),
                looks_before_inclusion: 0,
                scripted_gas: VecDeque::new(),
                delivered_fees: Vec::new(),
                module_states: Vec::new(),
            }),
        }
    }

    pub fn height(&self) -> u64 {
        self.state.borrow().height
    }

    /// Sets the chain the node serves, e.g. to see `chain_id_mismatch`.
    pub fn set_chain_id(&self, chain_id: &str) {
        self.state.borrow_mut().chain_id = chain_id.to_owned();
    }

    /// Sets the account of `address`.
    pub fn set_account(&self, address: &Address, account: NodeAccount) {
        self.state
            .borrow_mut()
            .accounts
            .insert(address.as_str().to_owned(), account);
    }

    pub fn account(&self, address: &Address) -> Option<NodeAccount> {
        self.state.borrow().accounts.get(address.as_str()).cloned()
    }

    /// How many looks for a new transaction see nothing before it is in a block; `u32::MAX`
    /// for a node whose blocks never take it.
    pub fn set_looks_before_inclusion(&self, looks: u32) {
        self.state.borrow_mut().looks_before_inclusion = looks;
    }

    /// The gas the next simulations use, one number each, in order; after them a simulation
    /// uses the gas of its messages again. A node whose answer to `Simulate` changes between
    /// a plan and its command, as a chain's may.
    pub fn script_simulated_gas(&self, gas: Vec<u64>) {
        self.state.borrow_mut().scripted_gas = gas.into();
    }

    /// The fee of every transaction a block took, in order, as its auth info names it.
    pub fn delivered_fees(&self) -> Vec<Fee> {
        self.state.borrow().delivered_fees.clone()
    }

    /// Answers the query `method` with `handler`.
    pub fn answer_query<Request, Response>(
        &self,
        method: QueryMethod<Request, Response>,
        handler: impl Fn(Request) -> Result<Response, NodeRefusal> + 'static,
    ) where
        Request: Message + Default + 'static,
        Response: Message + 'static,
    {
        let path = method.path().to_owned();
        let untyped: QueryHandler = Rc::new(move |bytes: &[u8]| {
            let request = Request::decode(bytes).map_err(|error| {
                SDK_INVALID_REQUEST.wrap(format!("the request is no protobuf of its type: {error}"))
            })?;

            handler(request).map(|response| response.encode_to_vec())
        });

        self.state.borrow_mut().queries.insert(path, untyped);
    }

    /// Keeps the state of a module that lives outside the node: `save` saves it and gives back
    /// what puts it back. The node saves it before a transaction's messages and puts it back
    /// after a simulation and after a refusal of any message, so a module's handler changes
    /// its state as in a block, always.
    pub fn keep_module_state(&self, save: impl Fn() -> RestoreState + 'static) {
        self.state.borrow_mut().module_states.push(Rc::new(save));
    }

    /// Takes the messages of the type `M`: `validate` is their `ValidateBasic`, which
    /// `check_tx` and a simulation run; `deliver` is their handler, which gets the signer's
    /// address and the bank, and runs in a simulation and in a block alike: the node puts the
    /// state back after a simulation and after a refusal.
    pub fn answer_message<M, R>(
        &self,
        validate: impl Fn(&M) -> Result<(), NodeRefusal> + 'static,
        deliver: impl Fn(&Address, &Bank<'_>, M) -> Result<R, NodeRefusal> + 'static,
    ) where
        M: Message + Name + Default + 'static,
        R: Message + Name + 'static,
    {
        let decode = |any: &Any| {
            M::decode(any.value.as_ref()).map_err(|error| {
                SDK_TX_DECODE.wrap(format!("the message is no {}: {error}", M::NAME))
            })
        };
        let handlers = MessageHandlers {
            validate: Rc::new(move |any: &Any| validate(&decode(any)?)),
            deliver: Rc::new(move |signer: &Address, bank: &Bank<'_>, any: &Any| {
                let response = deliver(signer, bank, decode(any)?)?;

                Ok(Any {
                    type_url: R::type_url(),
                    value: response.encode_to_vec().into(),
                })
            }),
        };

        self.state
            .borrow_mut()
            .messages
            .insert(M::type_url(), handlers);
    }

    fn status(&self) -> Value {
        let state = self.state.borrow();

        json!({
            "node_info": {"network": state.chain_id, "version": state.version},
            "sync_info": {
                "latest_block_height": state.height.to_string(),
                "latest_block_time": state.block_time,
            },
        })
    }

    fn abci_query(&self, params: &Value) -> Value {
        let path = params["path"].as_str().unwrap_or_default();
        let data = hex::decode(params["data"].as_str().unwrap_or_default()).unwrap_or_default();

        let outcome = match path {
            path if path == ACCOUNT.path() => self.query_account(&data),
            path if path == SIMULATE.path() => self.simulate(&data),
            "/cosmos.bank.v1beta1.Query/AllBalances" => self
                .query_balances(&data)
                .map_err(|refusal| refusal.of_query()),
            _ => {
                let handler = self.state.borrow().queries.get(path).cloned();

                match handler {
                    Some(handler) => handler(&data).map_err(|refusal| refusal.of_query()),
                    None => Err(SDK_UNKNOWN_REQUEST
                        .wrap("unknown query path")
                        .of_query_as_is()),
                }
            }
        };

        let height = self.state.borrow().height.to_string();
        let response = match outcome {
            Ok(value) => json!({
                "code": 0, "log": "", "info": "", "index": "0", "key": null,
                "value": BASE64.encode(value), "proofOps": null, "height": height, "codespace": "",
            }),
            Err(refusal) => json!({
                "code": refusal.code, "log": refusal.log, "info": "", "index": "0", "key": null,
                "value": null, "proofOps": null, "height": height, "codespace": refusal.codespace,
            }),
        };

        json!({"response": response})
    }

    fn query_account(&self, data: &[u8]) -> Result<Vec<u8>, ChainRefusal> {
        let request = QueryAccountRequest::decode(data).unwrap_or_default();
        let state = self.state.borrow();

        // The auth module answers a missing account with a gRPC status of its own, which the
        // query wraps in the SDK's `key not found`.
        let account = state.accounts.get(&request.address).ok_or_else(|| {
            SDK_KEY_NOT_FOUND
                .wrap(format!(
                    "rpc error: code = NotFound desc = account {} not found",
                    request.address
                ))
                .of_query_as_is()
        })?;

        Ok(QueryAccountResponse {
            account: Some(any_of_account(&request.address, account)),
        }
        .encode_to_vec())
    }

    fn query_balances(&self, data: &[u8]) -> Result<Vec<u8>, NodeRefusal> {
        let request = QueryAllBalancesRequest::decode(data).unwrap_or_default();
        let state = self.state.borrow();

        let balances: Vec<ChainCoin> = state
            .accounts
            .get(&request.address)
            .map(|account| {
                account
                    .balances
                    .iter()
                    .map(|(denom, amount)| ChainCoin {
                        denom: denom.clone(),
                        amount: amount.to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let (balances, page) = page_of(&balances, request.pagination.as_ref())?;

        Ok(QueryAllBalancesResponse {
            balances,
            pagination: Some(page),
        }
        .encode_to_vec())
    }

    fn simulate(&self, data: &[u8]) -> Result<Vec<u8>, ChainRefusal> {
        let request = SimulateRequest::decode(data)
            .map_err(|error| SDK_INVALID_REQUEST.wrap(error.to_string()).of_query())?;

        let checked = self
            .check(&request.tx_bytes, Execution::Simulation)
            .map_err(|failure| failure.of_simulation(SIMULATED_GAS_BASE))?;
        let scripted = self.state.borrow_mut().scripted_gas.pop_front();
        let gas_used = scripted.unwrap_or_else(|| gas_of(&checked));
        let saved = self.save_state();
        self.take_fee(&checked);
        let ran = self.run_messages(&checked);
        self.restore_state(saved);
        ran.map_err(|failure| failure.of_simulation(gas_used))?;

        Ok(SimulateResponse {
            gas_info: Some(GasInfo {
                gas_wanted: 0,
                gas_used,
            }),
            result: None,
        }
        .encode_to_vec())
    }

    /// Checks a transaction as `check_tx` does: its decoding, each message's `ValidateBasic`,
    /// the account and its sequence, but in a simulation its signature, and the fee payer's
    /// balance for the fee, as the ante handler's `DeductFees` refuses it.
    fn check(&self, tx_bytes: &[u8], execution: Execution) -> Result<CheckedTx, TxFailure> {
        let refuse = |error: NodeError, message: String| TxFailure::of(&error.wrap(message));

        let raw =
            TxRaw::decode(tx_bytes).map_err(|error| refuse(SDK_TX_DECODE, error.to_string()))?;
        let body = TxBody::decode(raw.body_bytes.as_ref())
            .map_err(|error| refuse(SDK_TX_DECODE, error.to_string()))?;
        let auth_info = AuthInfo::decode(raw.auth_info_bytes.as_ref())
            .map_err(|error| refuse(SDK_TX_DECODE, error.to_string()))?;

        for message in &body.messages {
            if message.type_url == MsgSend::type_url() {
                validate_send(&decode_send(message).map_err(|refusal| TxFailure::of(&refusal))?)
                    .map_err(|refusal| TxFailure::of(&refusal))?;
                continue;
            }

            let handlers = self.state.borrow().messages.get(&message.type_url).cloned();
            let handlers = handlers.ok_or_else(|| {
                refuse(
                    SDK_UNKNOWN_REQUEST,
                    format!("no message handler found for {}", message.type_url),
                )
            })?;
            (handlers.validate)(message).map_err(|refusal| TxFailure::of(&refusal))?;
        }

        let signer_info = auth_info
            .signer_infos
            .first()
            .ok_or_else(|| refuse(SDK_UNAUTHORIZED, "no signer".to_owned()))?;
        let key = signer_info
            .public_key
            .as_ref()
            .and_then(|key| PubKey::decode(key.value.as_ref()).ok())
            .and_then(|key| PublicKey::from_bytes(&key.key).ok())
            .ok_or_else(|| {
                refuse(
                    SDK_UNAUTHORIZED,
                    "the public key is no secp256k1 key".to_owned(),
                )
            })?;
        let signer = key.address();

        let state = self.state.borrow();
        let account = state.accounts.get(signer.as_str()).ok_or_else(|| {
            refuse(
                SDK_UNKNOWN_ADDRESS,
                format!("account {signer} does not exist"),
            )
        })?;

        if signer_info.sequence != account.sequence {
            return Err(refuse(
                SDK_WRONG_SEQUENCE,
                format!(
                    "account sequence mismatch, expected {}, got {}",
                    account.sequence, signer_info.sequence
                ),
            ));
        }

        if execution == Execution::Block {
            let sign_doc = SignDoc {
                body_bytes: raw.body_bytes.clone(),
                auth_info_bytes: raw.auth_info_bytes.clone(),
                chain_id: state.chain_id.clone(),
                account_number: account.account_number,
            };
            let verified = raw
                .signatures
                .first()
                .and_then(|signature| EcdsaSignature::from_slice(signature).ok())
                .zip(VerifyingKey::from_sec1_bytes(key.as_bytes()).ok())
                .is_some_and(|(signature, verifying)| {
                    signature.normalize_s() == signature
                        && verifying
                            .verify(&sign_doc.encode_to_vec(), &signature)
                            .is_ok()
                });

            if !verified {
                return Err(refuse(
                    SDK_UNAUTHORIZED,
                    format!(
                        "signature verification failed; please verify account number ({}) and \
                         chain-id ({})",
                        account.account_number, state.chain_id
                    ),
                ));
            }
        }

        let fee = auth_info.fee.unwrap_or_default();
        let mut balances = state.accounts.clone();
        for coin in &fee.amount {
            let amount = coin.amount.parse::<u128>().map_err(|_| {
                refuse(
                    SDK_INVALID_COINS,
                    format!("the fee {:?} is no amount", coin.amount),
                )
            })?;
            take_from(&mut balances, signer.as_str(), &coin.denom, amount)
                .map_err(|refusal| refuse(SDK_INSUFFICIENT_FUNDS, refusal.text()))?;
        }

        Ok(CheckedTx {
            signer,
            messages: body.messages,
            fee,
        })
    }

    /// Takes the fee from its payer, the signer, as the ante handler does before the messages;
    /// the check found it in the balance.
    fn take_fee(&self, checked: &CheckedTx) {
        let mut state = self.state.borrow_mut();
        for coin in &checked.fee.amount {
            take_from(
                &mut state.accounts,
                checked.signer.as_str(),
                &coin.denom,
                amount_of(coin),
            )
            .expect("the check found the fee in the payer's balance");
        }
    }

    /// The node's accounts and every module's state, before a transaction's messages.
    fn save_state(&self) -> SavedState {
        let state = self.state.borrow();

        SavedState {
            accounts: state.accounts.clone(),
            modules: state.module_states.iter().map(|save| save()).collect(),
        }
    }

    /// Puts back what [`SubstituteNode::save_state`] saved.
    fn restore_state(&self, saved: SavedState) {
        self.state.borrow_mut().accounts = saved.accounts;
        for restore in saved.modules {
            restore();
        }
    }

    /// Runs the messages in order; the first refusal is the transaction's. The caller saved
    /// the state before and puts it back after a refusal.
    fn run_messages(&self, checked: &CheckedTx) -> Result<Vec<Any>, TxFailure> {
        let bank = Bank { state: &self.state };
        let mut responses = Vec::new();

        for (index, message) in checked.messages.iter().enumerate() {
            let response = if message.type_url == MsgSend::type_url() {
                decode_send(message).and_then(|send| self.send(&checked.signer, &send))
            } else {
                let handlers = self.state.borrow().messages.get(&message.type_url).cloned();
                let handlers = handlers.expect("the check found a handler of every message");

                (handlers.deliver)(&checked.signer, &bank, message)
            };
            responses.push(response.map_err(|refusal| TxFailure::of_message(index, &refusal))?);
        }

        Ok(responses)
    }

    /// The bank's `MsgSend` by `signer`: its coins move from the sender to the recipient, whose
    /// account the transfer creates when it has none, with the next account number.
    fn send(&self, signer: &Address, send: &MsgSend) -> Result<Any, NodeRefusal> {
        if send.from_address != signer.as_str() {
            return Err(
                SDK_UNAUTHORIZED.wrap(format!("{} is not the signer {signer}", send.from_address))
            );
        }

        let mut state = self.state.borrow_mut();
        for coin in &send.amount {
            take_from(
                &mut state.accounts,
                &send.from_address,
                &coin.denom,
                amount_of(coin),
            )?;
        }

        let next_number = state
            .accounts
            .values()
            .map(|account| account.account_number)
            .max()
            .map_or(0, |number| number + 1);
        let recipient = state
            .accounts
            .entry(send.to_address.clone())
            .or_insert_with(|| NodeAccount::base(next_number, 0, Vec::new()));
        for coin in &send.amount {
            match recipient
                .balances
                .iter_mut()
                .find(|(denom, _)| *denom == coin.denom)
            {
                Some((_, balance)) => *balance += amount_of(coin),
                None => recipient
                    .balances
                    .push((coin.denom.clone(), amount_of(coin))),
            }
        }

        Ok(Any {
            type_url: MsgSendResponse::type_url(),
            value: MsgSendResponse {}.encode_to_vec().into(),
        })
    }

    fn broadcast_tx_sync(&self, params: &Value) -> Value {
        let tx = BASE64
            .decode(params["tx"].as_str().unwrap_or_default())
            .unwrap_or_default();
        let hash = hex::encode_upper(Sha256::digest(&tx));

        let checked = match self.check(&tx, Execution::Block) {
            Ok(checked) => checked,
            Err(failure) => {
                let refusal = failure.of_transaction();

                return json!({
                    "code": refusal.code, "data": "", "log": refusal.log,
                    "codespace": refusal.codespace, "hash": hash,
                });
            }
        };

        self.deliver(hash.clone(), tx, checked);

        json!({"code": 0, "data": "", "log": "", "codespace": "", "hash": hash})
    }

    /// Puts the transaction into the next block: its sequence moves on and its fee is taken, as
    /// the ante handler does, then its messages run in order. The first refusal is the
    /// transaction's and puts back what its messages changed; the sequence and the fee stay.
    fn deliver(&self, hash: String, tx: Vec<u8>, checked: CheckedTx) {
        let (height, looks) = {
            let mut state = self.state.borrow_mut();
            state.height += 1;
            if let Some(account) = state.accounts.get_mut(checked.signer.as_str()) {
                account.sequence += 1;
            }
            state.delivered_fees.push(checked.fee.clone());

            (state.height, state.looks_before_inclusion)
        };
        self.take_fee(&checked);

        let gas_used = gas_of(&checked);
        let saved = self.save_state();
        let ran = self.run_messages(&checked);
        if ran.is_err() {
            self.restore_state(saved);
        }
        let result = match ran {
            Ok(responses) => json!({
                "code": 0,
                "data": BASE64.encode(TxMsgData { msg_responses: responses, ..Default::default() }.encode_to_vec()),
                "log": "", "info": "", "codespace": "",
                "gas_wanted": checked.fee.gas_limit.to_string(), "gas_used": gas_used.to_string(),
            }),
            Err(failure) => {
                let refusal = failure.of_transaction();

                json!({
                    "code": refusal.code, "data": null, "log": refusal.log, "info": "",
                    "codespace": refusal.codespace,
                    "gas_wanted": checked.fee.gas_limit.to_string(),
                    "gas_used": gas_used.to_string(),
                })
            }
        };

        self.state.borrow_mut().txs.insert(
            hash,
            IncludedTx {
                height,
                result,
                tx,
                hidden_for: looks,
            },
        );
    }

    fn tx(&self, params: &Value) -> Result<Value, Value> {
        let hash_bytes = BASE64
            .decode(params["hash"].as_str().unwrap_or_default())
            .unwrap_or_default();
        let hash = hex::encode_upper(&hash_bytes);

        let mut state = self.state.borrow_mut();
        let not_found = || json!({"code": -32603, "message": "Internal error", "data": format!("tx ({hash}) not found")});

        let included = state.txs.get_mut(&hash).ok_or_else(not_found)?;
        if included.hidden_for > 0 {
            included.hidden_for -= 1;

            return Err(not_found());
        }

        Ok(json!({
            "hash": hash,
            "height": included.height.to_string(),
            "index": 0,
            "tx_result": included.result,
            "tx": BASE64.encode(&included.tx),
        }))
    }
}

impl NodeRefusal {
    /// The refusal of an error of the SDK itself as a query answers it: its own codespace and
    /// code, the log its text.
    fn of_query_as_is(&self) -> ChainRefusal {
        ChainRefusal {
            codespace: self.error.registered.codespace.to_owned(),
            code: self.error.registered.code,
            log: self.text(),
        }
    }
}

/// The bank's `MsgSend` in `any`.
fn decode_send(any: &Any) -> Result<MsgSend, NodeRefusal> {
    MsgSend::decode(any.value.as_ref())
        .map_err(|error| SDK_TX_DECODE.wrap(format!("the message is no MsgSend: {error}")))
}

/// `ValidateBasic` of the bank's `MsgSend`: two addresses and positive whole amounts.
fn validate_send(send: &MsgSend) -> Result<(), NodeRefusal> {
    for address in [&send.from_address, &send.to_address] {
        Address::parse(address).map_err(|reason| SDK_INVALID_ADDRESS.wrap(reason))?;
    }
    let is_positive = |coin: &ChainCoin| coin.amount.parse::<u128>().is_ok_and(|amount| amount > 0);
    if send.amount.is_empty() || !send.amount.iter().all(is_positive) {
        return Err(SDK_INVALID_COINS.wrap(format!("{:?}", send.amount)));
    }

    Ok(())
}

/// Takes `amount` of `denom` from the account `address` in `accounts`: the SDK's `insufficient
/// funds` when its balance is smaller, with the bank's text. Nothing is taken for 0.
fn take_from(
    accounts: &mut BTreeMap<String, NodeAccount>,
    address: &str,
    denom: &str,
    amount: u128,
) -> Result<(), NodeRefusal> {
    if amount == 0 {
        return Ok(());
    }

    let balance = accounts
        .get_mut(address)
        .and_then(|account| account.balances.iter_mut().find(|(held, _)| held == denom));
    match balance {
        Some((_, balance)) if *balance >= amount => {
            *balance -= amount;
            Ok(())
        }
        balance => Err(SDK_INSUFFICIENT_FUNDS.wrap(format!(
            "spendable balance {}{denom} is smaller than {amount}{denom}",
            balance.map_or(0, |(_, balance)| *balance)
        ))),
    }
}

/// The amount of a coin `validate_send` or the check of the fee read.
fn amount_of(coin: &ChainCoin) -> u128 {
    coin.amount
        .parse()
        .expect("the check took only whole amounts")
}

/// The gas a transaction uses.
fn gas_of(checked: &CheckedTx) -> u64 {
    SIMULATED_GAS_BASE + SIMULATED_GAS_PER_MESSAGE * checked.messages.len() as u64
}

/// The auth module's `Any` of an account of the node, of its type.
fn any_of_account(address: &str, account: &NodeAccount) -> Any {
    let base = BaseAccount {
        address: address.to_owned(),
        pub_key: None,
        account_number: account.account_number,
        sequence: account.sequence,
    };
    let vesting = || {
        Some(BaseVestingAccount {
            base_account: Some(base.clone()),
            ..Default::default()
        })
    };
    let any = |type_url: String, value: Vec<u8>| Any {
        type_url,
        value: value.into(),
    };

    match account.account_type {
        AccountType::Base => any(BaseAccount::type_url(), base.encode_to_vec()),
        AccountType::Module => any(
            ModuleAccount::type_url(),
            ModuleAccount {
                base_account: Some(base.clone()),
                name: "fee_collector".to_owned(),
                permissions: Vec::new(),
            }
            .encode_to_vec(),
        ),
        AccountType::ContinuousVesting => any(
            ContinuousVestingAccount::type_url(),
            ContinuousVestingAccount {
                base_vesting_account: vesting(),
                start_time: 0,
            }
            .encode_to_vec(),
        ),
        AccountType::DelayedVesting => any(
            DelayedVestingAccount::type_url(),
            DelayedVestingAccount {
                base_vesting_account: vesting(),
            }
            .encode_to_vec(),
        ),
        AccountType::PeriodicVesting => any(
            PeriodicVestingAccount::type_url(),
            PeriodicVestingAccount {
                base_vesting_account: vesting(),
                start_time: 0,
                vesting_periods: Vec::new(),
            }
            .encode_to_vec(),
        ),
        AccountType::PermanentLocked => any(
            PermanentLockedAccount::type_url(),
            PermanentLockedAccount {
                base_vesting_account: vesting(),
            }
            .encode_to_vec(),
        ),
    }
}

/// A transaction that passed the check.
struct CheckedTx {
    signer: Address,
    messages: Vec<Any>,
    fee: Fee,
}

impl SubstituteServer for SubstituteNode {
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        let method = parsed["method"].as_str().unwrap_or_default();
        let params = &parsed["params"];
        let id = parsed["id"].clone();

        let outcome = match method {
            "status" => Ok(self.status()),
            "abci_query" => Ok(self.abci_query(params)),
            "broadcast_tx_sync" if call.changing => Ok(self.broadcast_tx_sync(params)),
            "tx" => self.tx(params),
            _ => Err(json!({"code": -32601, "message": "Method not found", "data": method})),
        };

        let body = match outcome {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
        };

        ServerAnswer::Answer(HttpAnswer {
            status: 200,
            body: serde_json::to_vec(&body).expect("a JSON-RPC answer serializes"),
        })
    }
}
