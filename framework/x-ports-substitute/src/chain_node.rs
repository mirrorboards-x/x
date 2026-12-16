//! A substitute CometBFT node on the substitute network (x-spec, "Porty zastępcze"): `status`,
//! `abci_query` by path, `broadcast_tx_sync` and `tx` over JSON-RPC, with state the test sets.
//!
//! The node answers as the chain does where it matters to `x`, refusals included:
//!
//! | Where | What runs | A refusal |
//! |-------|-----------|-----------|
//! | a query (`abci_query`) | the query's handler | `sdk` 22, 18, 4 or 6 by the error's gRPC code, the log `<message>: <description>: <sdk description>` |
//! | a query with bad input (an address, a lease, a page with an offset and a key) | the query's handler | `sdk` 18, the log `rpc error: code = InvalidArgument desc = <message>: <description>: invalid request` |
//! | `Simulate` | the ante handler but its check of the signer's public key and of the signature, then every message's handler in order, on a copy of the state it drops | `sdk` 6, the log `rpc error: code = Unknown desc = <error> [<place>] with gas used: '<gas>': unknown request` |
//! | `check_tx` | the decoding, each message's `ValidateBasic` and the ante handler | the error's own codespace and code, the log `<message>: <description>` |
//! | the block | the ante handler again, then the gas limit, then every message's handler in order | the error's own codespace and code, the log `failed to execute message; message index: <i>: <message>: <description>`, or `out of gas in location: …` |
//! | a call a test armed a [`Fault`] for | the call as usual, state included | none: only what the node answers changes (see below) |
//!
//! The ante handler runs in the SDK's order (`x/auth/ante/ante.go`): one signature for each
//! signer of the messages, in their order, each once (`MsgSend`'s is its sender, a module
//! message's is what its handler names, `MsgExec`'s its grantee); the fee taken from the first signer, the fee
//! payer, unless it is zero, or with `fee.granter` from the granter, through the allowance it
//! gave the first signer (module `feegrant`); the signer infos, one per signer, and for every
//! signer first its public key and its account (`SetPubKeyDecorator`), then for every signer its
//! sequence and its signature (`SigVerificationDecorator`); its gas within the transaction's limit; then the
//! sequences move on; last, Aura's `MessageTreeDecorator` refuses a message of ID-67
//! ([`is_outside_authz`]) inside another message, in a `MsgExec` or a `MsgHostingExec` at any
//! depth, with the identity module's `ErrNotAllowed` (6). A failure of any step writes nothing. A transaction is atomic, as on the
//! chain: a refusal of one message puts back the state of every message before it, the node's
//! accounts and every module's state ([`SubstituteNode::keep_module_state`]); only what the ante
//! handler wrote, the sequence and the fee, stays.
//!
//! A transaction uses [`GAS_BASE`] and [`GAS_PER_MESSAGE`] for each message, a message a
//! `MsgExec` carries included, in a simulation and in its block, but a simulation without a fee
//! uses [`GAS_OF_THE_FEE_DEDUCTION`] less: the ante handler takes no zero fee. Of [`GAS_BASE`], the ante handler uses [`GAS_OF_THE_ANTE_HANDLER`].
//! A transaction whose limit the ante handler's gas passes is refused with the SDK's `out of gas`
//! by the ante handler, at `check_tx` as on the chain, and nothing is written. One whose limit
//! only its messages pass is refused in its block with `out of gas` after the ante handler: the
//! fee is kept, the messages change nothing.
//!
//! The `tx_result` of a transaction the ante handler took in the block carries the ante
//! handler's events as the SDK emits them, whether its messages were then refused or not: the
//! fee's transfer to the fee collector, `tx` with `fee` and `fee_payer`, and `tx` with each
//! signer's `acc_seq` and `signature`. A refusal of the ante handler itself in the block carries
//! none (`baseapp.runTx`). The messages emit no events of their own.
//!
//! The auth module's `Account`, the bank's `AllBalances`, `SpendableBalanceByDenom` and `MsgSend`, the tx service's
//! `Simulate`, and `x/authz` and `x/feegrant` with their messages and queries (modules `authz`
//! and `feegrant`) are built in. `MsgExec` runs its messages by their own signers, the granter,
//! through the same handlers as a transaction's messages, and its response holds the protobuf of
//! each of their responses.
//!
//! Time passes as on the chain. The node's time is its last block's, which `status` shows: a
//! simulation, a query and `check_tx` run at it, after that block's `x/authz` `BeginBlocker` and
//! `x/feegrant` `EndBlocker` dropped what expired before it, so they never see an expired grant
//! or allowance, only none (`authorization not found`, `fee-grant not found`). A transaction's
//! block comes [`BLOCK_INTERVAL_SECONDS`] later: its `BeginBlocker` drops the grants that expired
//! before its time, its transaction runs at it, where an allowance that expired between the two
//! blocks is `fee allowance expired`, and its `EndBlocker` drops such allowances. A test moves
//! the time with a block without transactions ([`SubstituteNode::commit_block_at`]).
//!
//! A test answers any other query and message with typed handlers
//! ([`SubstituteNode::answer_query`], [`SubstituteNode::answer_message`]) that refuse with a
//! [`NodeRefusal`], a registered error wrapped with a message as `errorsmod.Wrapf` makes it. A
//! message's handler takes what the message costs from an account through the node's [`Bank`].
//! A list answers [`PAGE_LIMIT`] items a page, as the SDK does, and names the next page in
//! `next_key`.
//!
//! A test makes the node misbehave at a chosen call with a [`Fault`]: [`SubstituteNode::arm_fault`]
//! names the JSON-RPC call ([`FaultCall`]: `broadcast_tx_sync`, or `tx` for the look at a
//! transaction), which of the matching calls from now it hits (1 is the next) and the fault. The
//! call runs as usual, so a transaction it carries is in its block and stays there; only the
//! answer differs ([`Fault::UnreadableAnswer`]: bytes that are no JSON-RPC,
//! [`Fault::CutAfterSending`]: the connection breaks before any answer,
//! [`Fault::HeightBeyondSafeInteger`]: the `height` of a transaction in a block is a number no
//! contract shows). A look at a transaction counts only when it finds it. A fault fires once and
//! is then gone; nothing fires unless a test armed it.

mod authz;
mod feegrant;

pub use self::authz::{
    AUTHZ_AUTHORIZATION_EXPIRED, AUTHZ_GRANTEE_IS_GRANTER, AUTHZ_INVALID_EXPIRATION_TIME,
    AUTHZ_NO_AUTHORIZATION_FOUND,
};
pub use self::feegrant::{
    FEEGRANT_FEE_LIMIT_EXCEEDED, FEEGRANT_FEE_LIMIT_EXPIRED, FEEGRANT_MESSAGE_NOT_ALLOWED,
    FEEGRANT_NO_ALLOWANCE, FEEGRANT_NO_MESSAGES,
};

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use aura_chain_sdk::cosmos::auth::v1beta1::{
    BaseAccount, ModuleAccount, QueryAccountRequest, QueryAccountResponse,
};
use aura_chain_sdk::cosmos::bank::v1beta1::{
    MsgSend, MsgSendResponse, QueryAllBalancesRequest, QueryAllBalancesResponse,
    QuerySpendableBalanceByDenomRequest, QuerySpendableBalanceByDenomResponse,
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
use bech32::Bech32;
use bech32::primitives::decode::CheckedHrpstring;
use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use pbjson_types::{Any, Timestamp};
use prost::{Message, Name};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use x_core::{Address, PublicKey};
use x_ports::chain::delegation::{carried_by, is_outside_authz};
use x_ports::chain::{
    ACCOUNT, AccountType, ChainRefusal, QueryMethod, RegisteredError, SDK_CODESPACE, SIMULATE,
};
use x_ports::clock::UnixTime;
use x_ports::network::HttpAnswer;

use self::authz::StoredGrant;
use self::feegrant::FeegrantStore;
use crate::aura::{IDENTITY_INVALID_HOSTING_MSG, IDENTITY_NOT_ALLOWED};
use crate::clock::START_SECONDS;
use crate::network::{ReceivedCall, ServerAnswer, SubstituteServer};
use aura_chain_sdk::aura::identity::v1::MsgHostingExec;

/// The gas a transaction uses, in a simulation and in its block: a base, which holds the gas of
/// taking its fee, and a part per message.
pub const GAS_BASE: u64 = 60_000;
pub const GAS_PER_MESSAGE: u64 = 40_000;

/// The part of [`GAS_BASE`] the ante handler uses to take a fee, which a transaction with a zero
/// fee does not use, as on the chain, where it is about 15000.
pub const GAS_OF_THE_FEE_DEDUCTION: u64 = 15_000;

/// The part of [`GAS_BASE`] the ante handler uses, [`GAS_OF_THE_FEE_DEDUCTION`] included. On
/// `aura-local-1` it stays below 55000 for a `MsgSend` (a limit of 55000 ran out of gas only in
/// the message, 2026-12-09).
pub const GAS_OF_THE_ANTE_HANDLER: u64 = 30_000;

/// How much later than the last block the block of a transaction comes, in seconds; the blocks
/// of `aura-local-1` are about one second apart (2026-12-10).
pub const BLOCK_INTERVAL_SECONDS: i64 = 1;

/// The fee collector's module account on every Aura chain, where the ante handler sends a fee.
pub const FEE_COLLECTOR: &str = "aura17xpfvakm2amg962yls6f84z3kell8c5lt05zfy";

/// Where an out-of-gas refusal says the gas ran out; the chain names a store's call there.
const OUT_OF_GAS_LOCATION: &str = "WriteFlat";

/// The items of one page of a list when the request names no limit, as in the SDK.
pub const PAGE_LIMIT: usize = 100;

/// Where a refusal of a simulation says it was made; the chain names a Go file and line there.
const PLACE: &str = "x-ports-substitute/src/chain_node.rs";

/// The JSON-RPC calls a [`Fault`] can be armed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultCall {
    /// `broadcast_tx_sync`: the transaction is checked and put into its block, and the answer is
    /// the fault's.
    BroadcastTxSync,
    /// `tx`: the look at a transaction. Only a look that finds the transaction counts; one that
    /// finds nothing (`tx (<hash>) not found`) does not.
    Tx,
}

impl FaultCall {
    /// The call a JSON-RPC `method` is, when a fault can be armed for it.
    fn of_method(method: &str) -> Option<Self> {
        match method {
            "broadcast_tx_sync" => Some(Self::BroadcastTxSync),
            "tx" => Some(Self::Tx),
            _ => None,
        }
    }
}

/// How the node misbehaves at a call a test armed it for ([`SubstituteNode::arm_fault`]). A fault
/// changes what the node answers, never what it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The node answers with bytes that are no JSON-RPC (status 200). A transaction the call
    /// carries is in its block as usual.
    UnreadableAnswer,
    /// The node takes the call, runs it, and the connection breaks before an answer comes. A
    /// transaction the call carries is in its block as usual.
    CutAfterSending,
    /// The node answers a look at a transaction a block took with a `height` of
    /// [`UNSHOWABLE_HEIGHT`], a number the answer of a command cannot show. A look that finds
    /// nothing is not counted and not changed, so the fault waits for the look that finds the
    /// transaction. Only for [`FaultCall::Tx`].
    HeightBeyondSafeInteger,
}

/// The bytes of [`Fault::UnreadableAnswer`].
pub const UNREADABLE_ANSWER: &[u8] = b"\xff\xfe<html>this is no JSON-RPC</html>";

/// The height of [`Fault::HeightBeyondSafeInteger`]: 2^53 + 1, the first whole number past the
/// ones a JSON number holds exactly.
pub const UNSHOWABLE_HEIGHT: u64 = (1 << 53) + 1;

/// A fault a test armed, counting down the matching calls.
struct ArmedFault {
    call: FaultCall,
    /// The matching calls left before the one that gets the fault: 0 is the next.
    skipping: u32,
    fault: Fault,
}

/// The gRPC code an error was registered with (`errorsmod.RegisterWithGRPCCode`, `Unknown` for
/// `errorsmod.Register`), or the code of a gRPC status a query's handler makes itself; it decides
/// the SDK's error a query answers it with (`baseapp.gRPCErrorToSDKError`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrpcCode {
    NotFound,
    InvalidArgument,
    AlreadyExists,
    PermissionDenied,
    FailedPrecondition,
    ResourceExhausted,
    Unauthenticated,
    Internal,
    Unknown,
}

impl GrpcCode {
    /// The code's name, as a gRPC status writes it.
    fn name(self) -> &'static str {
        match self {
            Self::NotFound => "NotFound",
            Self::InvalidArgument => "InvalidArgument",
            Self::AlreadyExists => "AlreadyExists",
            Self::PermissionDenied => "PermissionDenied",
            Self::FailedPrecondition => "FailedPrecondition",
            Self::ResourceExhausted => "ResourceExhausted",
            Self::Unauthenticated => "Unauthenticated",
            Self::Internal => "Internal",
            Self::Unknown => "Unknown",
        }
    }

    /// The SDK's error a query answers an error of this code with (`gRPCErrorToSDKError`).
    fn sdk_error(self) -> NodeError {
        match self {
            Self::NotFound => SDK_KEY_NOT_FOUND,
            Self::InvalidArgument | Self::FailedPrecondition => SDK_INVALID_REQUEST,
            Self::Unauthenticated => SDK_UNAUTHORIZED,
            Self::AlreadyExists
            | Self::PermissionDenied
            | Self::ResourceExhausted
            | Self::Internal
            | Self::Unknown => SDK_UNKNOWN_REQUEST,
        }
    }

    /// A gRPC status of this code with `message`, which a query's handler made itself
    /// (`status.Error`), as the query answers it: the SDK's error of the code, wrapping the
    /// status's text, `rpc error: code = <code> desc = <message>`.
    fn status_refusal(self, message: &str) -> ChainRefusal {
        let sdk = self.sdk_error().registered;

        ChainRefusal {
            codespace: sdk.codespace.to_owned(),
            code: sdk.code,
            log: format!(
                "rpc error: code = {} desc = {message}: {}",
                self.name(),
                sdk.description
            ),
        }
    }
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
            status: false,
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
pub const SDK_INVALID_ADDRESS: NodeError = NodeError::sdk(7, "invalid address", GrpcCode::Unknown);
pub const SDK_INVALID_PUBKEY: NodeError = NodeError::sdk(8, "invalid pubkey", GrpcCode::Unknown);
pub const SDK_UNKNOWN_ADDRESS: NodeError = NodeError::sdk(9, "unknown address", GrpcCode::Unknown);
pub const SDK_OUT_OF_GAS: NodeError = NodeError::sdk(11, "out of gas", GrpcCode::Unknown);
pub const SDK_INVALID_REQUEST: NodeError = NodeError::sdk(18, "invalid request", GrpcCode::Unknown);
/// A plain Go error a query fails with (a request that does not decode, a page key that is
/// none; an address that does not parse is [`sdk_address`], answered as `InvalidArgument`): its gRPC code is `InvalidArgument`, so the query answers
/// `invalid request` (`sdk` 18). The SDK's registered `ErrInvalidRequest` and `ErrInvalidAddress`
/// have the code `Unknown`, so a query that fails with them answers `unknown request` (`sdk` 6).
pub const PLAIN_ERROR: NodeError = NodeError::sdk(18, "invalid request", GrpcCode::InvalidArgument);
pub const SDK_INVALID_COINS: NodeError =
    NodeError::sdk(10, "invalid coins", GrpcCode::InvalidArgument);
pub const SDK_KEY_NOT_FOUND: NodeError = NodeError::sdk(22, "key not found", GrpcCode::NotFound);
pub const SDK_WRONG_SEQUENCE: NodeError =
    NodeError::sdk(32, "incorrect account sequence", GrpcCode::Unknown);
pub const SDK_INVALID_TYPE: NodeError = NodeError::sdk(29, "invalid type", GrpcCode::Unknown);
pub const SDK_NOT_FOUND: NodeError = NodeError::sdk(38, "not found", GrpcCode::Unknown);

/// A refusal on the node: an error wrapped with a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRefusal {
    pub error: NodeError,
    pub message: String,
    /// Whether the query's handler made the refusal itself as a gRPC status (`status.Error`),
    /// whose text is then the whole `message`, with no error's description after it.
    pub status: bool,
}

impl NodeRefusal {
    /// The gRPC status of `code` that a query's handler makes itself (`status.Error`) with
    /// `message`.
    pub fn status(code: GrpcCode, message: impl Into<String>) -> Self {
        Self {
            error: NodeError {
                registered: code.sdk_error().registered,
                grpc: code,
            },
            message: message.into(),
            status: true,
        }
    }

    /// The refusal of the input of a query as the keepers' `inputError` gives it: the gRPC
    /// status `InvalidArgument` with the refusal's text when it is `ErrInvalidAddress` or
    /// `ErrInvalidRequest` of the SDK, which carry no code, so a client would see them as
    /// `Unknown`. Any other refusal is as it was.
    pub fn input_error(self) -> Self {
        let registered = self.error.registered;

        if !self.status
            && (registered == SDK_INVALID_ADDRESS.registered
                || registered == SDK_INVALID_REQUEST.registered)
        {
            return Self::status(GrpcCode::InvalidArgument, self.text());
        }

        self
    }

    /// The refusal's text, as Go's `err.Error()` writes it: `<message>: <description>`, or the
    /// message alone of a gRPC status.
    pub fn text(&self) -> String {
        if self.status {
            return format!(
                "rpc error: code = {} desc = {}",
                self.error.grpc.name(),
                self.message
            );
        }

        match self.message.as_str() {
            "" => self.error.registered.description.to_owned(),
            message => format!("{message}: {}", self.error.registered.description),
        }
    }

    /// The refusal as a query answers it: the SDK's error of its gRPC code, wrapping its text.
    fn of_query(&self) -> ChainRefusal {
        if self.status {
            return self.error.grpc.status_refusal(&self.message);
        }

        let sdk = self.error.grpc.sdk_error();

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

/// Where the ante handler runs: in a simulation, which checks neither the signer's public key
/// nor the signature, or in `check_tx` and the block, which check both.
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
type SignerOf = Rc<dyn Fn(&Any) -> Result<String, NodeRefusal>>;
type ValidateBasic = Rc<dyn Fn(&Any) -> Result<(), NodeRefusal>>;
type Deliver = Rc<dyn Fn(&Address, &Bank<'_>, &Any) -> Result<Any, NodeRefusal>>;
/// Puts back what a module kept when its state was saved.
pub type RestoreState = Box<dyn FnOnce()>;
type SaveState = Rc<dyn Fn() -> RestoreState>;
/// A bank send restriction: the sender, the recipient and the denominations of the coins of one
/// send.
type SendRestriction = Rc<dyn Fn(&str, &str, &[&str]) -> Result<(), NodeRefusal>>;
/// What a module does at the end of a block: it gets the block's height and the bank.
type EndBlockHook = Rc<dyn Fn(u64, &Bank<'_>)>;

/// Whether a module has work that waits for a block after the one at the given height.
type WaitsForBlocks = Rc<dyn Fn(u64) -> bool>;

/// A message type's signer, its `ValidateBasic` and its handler.
#[derive(Clone)]
struct MessageHandlers {
    signer: SignerOf,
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
    /// The time of the last block.
    block_time: UnixTime,
    version: String,
    accounts: BTreeMap<String, NodeAccount>,
    /// The grants of `x/authz`.
    grants: Vec<StoredGrant>,
    /// The store of `x/feegrant`.
    feegrant: FeegrantStore,
    queries: BTreeMap<String, QueryHandler>,
    messages: BTreeMap<String, MessageHandlers>,
    txs: BTreeMap<String, IncludedTx>,
    looks_before_inclusion: u32,
    /// Whether the `data` of a transaction a block takes is bytes no `TxMsgData` decodes.
    garbles_inclusions: bool,
    /// Whether the node answers `status` with an error.
    status_failing: bool,
    /// The faults a test armed and none has fired yet.
    faults: Vec<ArmedFault>,
    /// Whether a message runs for a grantee of `x/authz`, not for its own signer.
    in_authz: bool,
    /// Whether a caller's pause commits the blocks of the seconds that went by.
    blocks_with_time: bool,
    /// The gas the next simulations use, in order, before the gas of their messages.
    scripted_gas: VecDeque<u64>,
    /// The fee of every transaction a block took and charged, in order, as its auth info names
    /// it.
    delivered_fees: Vec<Fee>,
    /// How each module mounted on the node saves its state.
    module_states: Vec<SaveState>,
    /// The send restriction of the application, if a module mounted one.
    send_restriction: Option<SendRestriction>,
    /// What the modules mounted on the node do at the end of every block, in the order they
    /// were mounted.
    end_block_hooks: Vec<EndBlockHook>,
    /// What the modules mounted on the node wait for: while one says it waits for a block, a
    /// caller's pause commits the blocks of the seconds that went by, as a chain's blocks come
    /// while a provider has yet to bid.
    waits_for_blocks: Vec<WaitsForBlocks>,
    /// The bytes of the transaction whose messages run now, which `ctx.TxBytes()` is.
    current_tx: Vec<u8>,
    /// The transactions every `Simulate` ran, in order.
    simulated_txs: Vec<Vec<u8>>,
    /// `block.max_gas` of the consensus params; -1 is no limit.
    block_max_gas: i64,
}

/// The bank as a message's handler sees it: what the message costs leaves an account here.
pub struct Bank<'node> {
    state: &'node RefCell<NodeState>,
}

impl Bank<'_> {
    /// Whether the message that runs was sent by a grantee of `x/authz` in a `MsgExec`, not by
    /// its own signer.
    pub fn inside_authz(&self) -> bool {
        self.state.borrow().in_authz
    }

    /// The id of the chain the node serves, as `ctx.ChainID()` is.
    pub fn chain_id(&self) -> String {
        self.state.borrow().chain_id.clone()
    }

    /// The height of the block that runs, as `ctx.BlockHeight()` is.
    pub fn height(&self) -> u64 {
        self.state.borrow().height
    }

    /// The time of the block that runs, as `ctx.BlockTime()` is.
    pub fn block_time(&self) -> UnixTime {
        self.state.borrow().block_time
    }

    /// The bytes of the transaction whose messages run, a `TxRaw`, as `ctx.TxBytes()` is: those
    /// of the block's transaction, and in a simulation those the request carried.
    pub fn tx_bytes(&self) -> Vec<u8> {
        self.state.borrow().current_tx.clone()
    }

    /// Takes `amount` of `denom` from the account `address`, as the module's
    /// `SendCoinsFromAccountToModule` does: the SDK's `insufficient funds` when its balance is
    /// smaller. Nothing is taken for 0. It runs no send restriction and credits no account: what
    /// it takes is a deposit in `uakt` (a bucket's, an identity's), or in `uact` a deployment's or
    /// a bid's, which go to escrow, a destination of bme's `act_dest`. A payment to a module
    /// account whose coins are to be seen, a replica's reserve, is [`Bank::send`].
    pub fn take(&self, address: &Address, denom: &str, amount: u128) -> Result<(), NodeRefusal> {
        take_from(
            &mut self.state.borrow_mut().accounts,
            address.as_str(),
            denom,
            amount,
        )
    }

    /// What the account `address` holds of `denom`, its spendable balance (the node models no
    /// locked coins).
    pub fn balance(&self, address: &Address, denom: &str) -> u128 {
        self.state
            .borrow()
            .accounts
            .get(address.as_str())
            .and_then(|account| {
                account
                    .balances
                    .iter()
                    .find(|(held, _)| held == denom)
                    .map(|(_, amount)| *amount)
            })
            .unwrap_or(0)
    }

    /// Whether the account `address` holds any coin of the `denoms`: the hosting account's
    /// balance that blocks the deletion and the takeover of its identity (ID-35, ID-71), which
    /// counts the two denominations of the account only (ID-73). The node models no
    /// `OriginalVesting`, so a vesting account counts its whole balance.
    pub fn holds_any_of(&self, address: &Address, denoms: &[&str]) -> bool {
        self.state
            .borrow()
            .accounts
            .get(address.as_str())
            .is_some_and(|account| {
                account
                    .balances
                    .iter()
                    .any(|(denom, amount)| *amount > 0 && denoms.contains(&denom.as_str()))
            })
    }

    /// Runs the send restriction a module mounted on the node (`SubstituteNode::restrict_sends`)
    /// on a send of coins of the `denoms` from `from` to `to`, as the bank's `SendCoins` does
    /// before it touches a balance. Nothing is refused when no module mounted one. A payout of
    /// [`Bank::pay`] never runs it: it stands for a module account as the sender (ID-73).
    pub fn check_send(&self, from: &str, to: &str, denoms: &[&str]) -> Result<(), NodeRefusal> {
        let restriction = self.state.borrow().send_restriction.clone();

        restriction.map_or(Ok(()), |restriction| restriction(from, to, denoms))
    }

    /// Pays `amount` of `denom` to the address `to` from a module's account, as a refund of a
    /// deposit does: the account of `to` is created when it has none. The module's own balance
    /// is not kept.
    pub fn pay(&self, to: &str, denom: &str, amount: u128) {
        credit(&mut self.state.borrow_mut().accounts, to, denom, amount);
    }

    /// Moves `amount` of `denom` from the account `from` to the address `to`, whose account the
    /// transfer creates when it has none, as the bank's `SendCoins` does after its send
    /// restriction: the caller runs [`Bank::check_send`] first, on all the coins of its send.
    pub fn send(
        &self,
        from: &Address,
        to: &str,
        denom: &str,
        amount: u128,
    ) -> Result<(), NodeRefusal> {
        let accounts = &mut self.state.borrow_mut().accounts;
        take_from(accounts, from.as_str(), denom, amount)?;
        credit(accounts, to, denom, amount);

        Ok(())
    }
}

/// What a transaction's messages may change, saved before them.
struct SavedState {
    accounts: BTreeMap<String, NodeAccount>,
    grants: Vec<StoredGrant>,
    feegrant: FeegrantStore,
    modules: Vec<RestoreState>,
}

/// The substitute node; place it on a [`crate::SubstituteNetwork`] at the network's RPC address.
pub struct SubstituteNode {
    state: RefCell<NodeState>,
}

/// The prefix of an address of Aura.
const ADDRESS_PREFIX: &str = "aura";

/// The address in `text` as the SDK parses it in a query (`sdk.AccAddressFromBech32`): bech32
/// with the prefix `aura`, all in lower case or all in upper case, of 1 to 255 bytes, whatever
/// the length of an account or a module account. Returns the address in lower case, the form the
/// stores key by, or the reason the SDK gives.
pub fn sdk_address(text: &str) -> Result<String, String> {
    if text.trim().is_empty() {
        return Err("empty address string is not allowed".to_owned());
    }
    let checked = CheckedHrpstring::new::<Bech32>(text)
        .map_err(|error| format!("decoding bech32 failed: {error}"))?;
    let prefix = checked.hrp().to_lowercase();
    if prefix != ADDRESS_PREFIX {
        return Err(format!(
            "invalid Bech32 prefix; expected {ADDRESS_PREFIX}, got {prefix}"
        ));
    }
    match checked.byte_iter().count() {
        0 => Err("empty address string is not allowed".to_owned()),
        1..=255 => Ok(text.to_ascii_lowercase()),
        _ => Err("address max length is 255".to_owned()),
    }
}

/// The refusal of a page that asks for an offset and a key at once, as the keepers' `checkPage`
/// gives it: the gRPC status `InvalidArgument`. The Cosmos SDK refuses it with a plain error that
/// carries no code; only the queries of the Aura modules check it first.
pub fn check_page(page: Option<&PageRequest>) -> Result<(), NodeRefusal> {
    match page {
        Some(page) if page.offset > 0 && !page.key.is_empty() => Err(NodeRefusal::status(
            GrpcCode::InvalidArgument,
            "invalid request, either offset or key is expected, got both",
        )),
        _ => Ok(()),
    }
}

/// [`page_of`] with the page checked by [`check_page`]: the page of a query of an Aura module
/// (the keepers' `paginate`).
pub fn paginate<T: Clone>(
    items: &[T],
    page: Option<&PageRequest>,
) -> Result<(Vec<T>, PageResponse), NodeRefusal> {
    check_page(page)?;

    page_of(items, page)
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
                PLAIN_ERROR.wrap(format!(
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
                block_time: UnixTime {
                    seconds: START_SECONDS,
                    nanoseconds: 0,
                },
                version: "0.38.26".to_owned(),
                accounts: BTreeMap::new(),
                grants: Vec::new(),
                feegrant: FeegrantStore::default(),
                queries: BTreeMap::new(),
                messages: BTreeMap::new(),
                txs: BTreeMap::new(),
                looks_before_inclusion: 0,
                garbles_inclusions: false,
                status_failing: false,
                faults: Vec::new(),
                in_authz: false,
                blocks_with_time: false,
                scripted_gas: VecDeque::new(),
                delivered_fees: Vec::new(),
                module_states: Vec::new(),
                send_restriction: None,
                end_block_hooks: Vec::new(),
                waits_for_blocks: Vec::new(),
                current_tx: Vec::new(),
                simulated_txs: Vec::new(),
                block_max_gas: -1,
            }),
        }
    }

    /// The bytes of the transaction the last simulation ran, which has no signature.
    pub fn last_simulated_tx_bytes(&self) -> Vec<u8> {
        self.state
            .borrow()
            .simulated_txs
            .last()
            .cloned()
            .unwrap_or_default()
    }

    /// The bytes of every transaction a simulation ran, in order: none has a signature.
    pub fn simulated_tx_bytes(&self) -> Vec<Vec<u8>> {
        self.state.borrow().simulated_txs.clone()
    }

    /// The bytes of the transaction a block at `height` took, the `TxRaw` as it came.
    ///
    /// # Panics
    ///
    /// When the node took none at that height.
    pub fn included_tx_bytes(&self, height: u64) -> Vec<u8> {
        self.state
            .borrow()
            .txs
            .values()
            .find(|included| included.height == height)
            .map(|included| included.tx.clone())
            .expect("a transaction was included at that height")
    }

    /// The hashes of the transactions the blocks took, upper-case hex as the node names them, in
    /// the order of their blocks.
    pub fn included_tx_hashes(&self) -> Vec<String> {
        let state = self.state.borrow();
        let mut included: Vec<(&u64, &String)> = state
            .txs
            .iter()
            .map(|(hash, included)| (&included.height, hash))
            .collect();
        included.sort();

        included.into_iter().map(|(_, hash)| hash.clone()).collect()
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

    /// The time of the last block, at which a simulation, a query and `check_tx` run; at first
    /// the steered clock's start, 2026-12-08T12:00:00Z. A transaction's block comes
    /// [`BLOCK_INTERVAL_SECONDS`] later.
    pub fn block_time(&self) -> UnixTime {
        self.state.borrow().block_time
    }

    /// Commits a block without transactions at `time`: `x/authz`'s `BeginBlocker` and
    /// `x/feegrant`'s `EndBlocker` drop what expired before it, and it becomes the node's time.
    ///
    /// # Panics
    ///
    /// When `time` is not after the last block's, as CometBFT never makes it.
    pub fn commit_block_at(&self, time: UnixTime) {
        assert!(
            time > self.block_time(),
            "a block comes after the last block"
        );
        self.begin_block(time);
        self.end_block();
    }

    /// The start of a block at `time`: its height and time, and `x/authz`'s `BeginBlocker`.
    fn begin_block(&self, time: UnixTime) -> u64 {
        let height = {
            let mut state = self.state.borrow_mut();
            state.height += 1;
            state.block_time = time;

            state.height
        };
        self.drop_expired_grants();

        height
    }

    /// The end of a block: `x/feegrant`'s `EndBlocker`, then the hooks of the modules mounted
    /// on the node ([`SubstituteNode::on_end_block`]).
    fn end_block(&self) {
        self.drop_expired_allowances();

        let hooks = self.state.borrow().end_block_hooks.clone();
        let height = self.state.borrow().height;
        for hook in hooks {
            hook(height, &Bank { state: &self.state });
        }
    }

    /// Creates the account of `address` with the next account number when it has none, as
    /// `NewAccountWithAddress` does for a grantee.
    fn create_account(&self, address: &Address) {
        let mut state = self.state.borrow_mut();
        let next_number = next_account_number(&state.accounts);

        state
            .accounts
            .entry(address.as_str().to_owned())
            .or_insert_with(|| NodeAccount::base(next_number, 0, Vec::new()));
    }

    /// Whether the node runs messages of the type `type_url`, as the message router knows it.
    fn handles(&self, type_url: &str) -> bool {
        let probe = Any {
            type_url: type_url.to_owned(),
            value: Default::default(),
        };

        type_url == MsgSend::type_url()
            || authz::signer_of(&probe).is_some()
            || feegrant::signer_of(&probe).is_some()
            || self.state.borrow().messages.contains_key(type_url)
    }

    /// Makes the node commit a block without transactions for each second a caller pauses
    /// ([`SubstituteServer::elapse`]), as a real chain does while a caller waits for an epoch
    /// block; off at first, so that a pause between two looks for a transaction moves nothing.
    pub fn set_blocks_with_time(&self, on: bool) {
        self.state.borrow_mut().blocks_with_time = on;
    }

    /// How many looks for a new transaction see nothing before it is in a block; `u32::MAX`
    /// for a node whose blocks never take it.
    pub fn set_looks_before_inclusion(&self, looks: u32) {
        self.state.borrow_mut().looks_before_inclusion = looks;
    }

    /// Makes the `data` of every transaction a block takes from now, while `on`, bytes that no
    /// `TxMsgData` decodes: the transaction is in a block with code 0, its messages have run,
    /// and the node's answer for it cannot be read.
    pub fn set_inclusions_garbled(&self, on: bool) {
        self.state.borrow_mut().garbles_inclusions = on;
    }

    /// Makes the node answer `status` with an error while `failing`, as a node does that is
    /// behind a load balancer that lost it; the other methods go on answering.
    pub fn set_status_failing(&self, failing: bool) {
        self.state.borrow_mut().status_failing = failing;
    }

    /// Arms `fault` for the `nth` call of the kind `call` from now (1 is the next one). The
    /// node runs that call as usual and answers as the fault says; then the fault is gone. A look
    /// at a transaction ([`FaultCall::Tx`]) that finds nothing does not count as a call.
    ///
    /// ```ignore
    /// // The second look at a transaction finds it, and its answer cannot be read.
    /// node.arm_fault(FaultCall::Tx, 2, Fault::UnreadableAnswer);
    /// ```
    ///
    /// # Panics
    ///
    /// For `nth` 0, for a fault already armed for the same call and `nth`, and for
    /// [`Fault::HeightBeyondSafeInteger`] at a call but [`FaultCall::Tx`]: a test that asks for
    /// them is wrong.
    pub fn arm_fault(&self, call: FaultCall, nth: u32, fault: Fault) {
        assert!(nth >= 1, "the nth call of a fault counts from 1");
        assert!(
            fault != Fault::HeightBeyondSafeInteger || call == FaultCall::Tx,
            "{fault:?} is a fault of the answer to `tx` only"
        );
        let mut state = self.state.borrow_mut();
        assert!(
            !state
                .faults
                .iter()
                .any(|armed| armed.call == call && armed.skipping == nth - 1),
            "a fault is armed for the call {nth} of {call:?} already"
        );
        state.faults.push(ArmedFault {
            call,
            skipping: nth - 1,
            fault,
        });
    }

    /// How many faults are armed and have not fired.
    pub fn faults_armed(&self) -> usize {
        self.state.borrow().faults.len()
    }

    /// Counts the call `call` against the armed faults of its kind, and takes the one that is due.
    fn take_fault(&self, call: FaultCall) -> Option<Fault> {
        let mut state = self.state.borrow_mut();
        let mut due = None;
        state.faults.retain_mut(|armed| {
            if armed.call != call {
                return true;
            }
            if armed.skipping > 0 {
                armed.skipping -= 1;
                return true;
            }
            due = Some(armed.fault);

            false
        });

        due
    }

    /// The gas the next simulations use, one number each, in order; after them a simulation
    /// uses the gas of its messages again. A node whose answer to `Simulate` changes between
    /// a plan and its command, as a chain's may.
    pub fn script_simulated_gas(&self, gas: Vec<u64>) {
        self.state.borrow_mut().scripted_gas = gas.into();
    }

    /// The fee of every transaction a block took and charged, in order, as its auth info names
    /// it.
    pub fn delivered_fees(&self) -> Vec<Fee> {
        self.state.borrow().delivered_fees.clone()
    }

    /// Sets `block.max_gas` of the consensus params the node answers; -1, the default, is no limit.
    pub fn set_block_max_gas(&self, max_gas: i64) {
        self.state.borrow_mut().block_max_gas = max_gas;
    }

    fn consensus_params(&self) -> Value {
        let state = self.state.borrow();

        json!({
            "block_height": state.height.to_string(),
            "consensus_params": {"block": {"max_bytes": "22020096", "max_gas": state.block_max_gas.to_string()}},
        })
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
                PLAIN_ERROR.wrap(format!("the request is no protobuf of its type: {error}"))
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

    /// Runs `hook` at the end of every block that follows, after the end of `x/feegrant`'s and
    /// of the hooks mounted before it: it gets the height of the block and the bank, and what it
    /// pays stays, as a module's `EndBlocker` writes its state. A simulation, which is no block,
    /// runs none.
    pub fn on_end_block(&self, hook: impl Fn(u64, &Bank<'_>) + 'static) {
        self.state.borrow_mut().end_block_hooks.push(Rc::new(hook));
    }

    /// Makes a caller's pause commit a block for each second that goes by while `waits` says, for
    /// the height of the last block, that a module's work waits for a block (a scripted provider
    /// that has yet to bid on an order, say); with none, a pause moves nothing unless
    /// [`SubstituteNode::set_blocks_with_time`] is on.
    pub fn commit_blocks_while(&self, waits: impl Fn(u64) -> bool + 'static) {
        self.state
            .borrow_mut()
            .waits_for_blocks
            .push(Rc::new(waits));
    }

    /// Mounts the send restriction of the application, which `x/bank` runs on every send of a
    /// user (a `MsgSend`, the one of a `MsgHostingExec`) before it touches a balance: `restrict`
    /// gets the sender, the recipient and the denominations of the coins, and its refusal is the
    /// send's. A second call replaces the first.
    pub fn restrict_sends(
        &self,
        restrict: impl Fn(&str, &str, &[&str]) -> Result<(), NodeRefusal> + 'static,
    ) {
        self.state.borrow_mut().send_restriction = Some(Rc::new(restrict));
    }

    /// Takes the messages of the type `M`: `signer` is the address that signs one, as its
    /// `cosmos.msg.v1.signer` field names it, which the ante handler checks; `validate` is their
    /// `ValidateBasic`, which `check_tx` and a simulation run; `deliver` is their handler, which
    /// gets the signer's address and the bank, and runs in a simulation and in a block alike:
    /// the node puts the state back after a simulation and after a refusal.
    pub fn answer_message<M, R>(
        &self,
        signer: impl Fn(&M) -> String + 'static,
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
            signer: Rc::new(move |any: &Any| Ok(signer(&decode(any)?))),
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
                "latest_block_time": state.block_time.to_string(),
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
            "/cosmos.bank.v1beta1.Query/SpendableBalanceByDenom" => {
                Ok(self.query_spendable_balance(&data))
            }
            path if let Some(answer) = self.query_authz(path, &data) => {
                answer.map_err(|refusal| refusal.of_query())
            }
            path if let Some(answer) = self.query_feegrant(path, &data) => answer,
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

        // The auth module answers a missing account with a gRPC status `NotFound` of its own.
        let account = state.accounts.get(&request.address).ok_or_else(|| {
            GrpcCode::NotFound.status_refusal(&format!("account {} not found", request.address))
        })?;

        Ok(QueryAccountResponse {
            account: Some(any_of_account(&request.address, account)),
        }
        .encode_to_vec())
    }

    /// `SpendableBalanceByDenom`: the node locks no coin, so what an account may spend is its
    /// balance; zero of a denomination it holds none of.
    fn query_spendable_balance(&self, data: &[u8]) -> Vec<u8> {
        let request = QuerySpendableBalanceByDenomRequest::decode(data).unwrap_or_default();
        let amount = self
            .state
            .borrow()
            .accounts
            .get(&request.address)
            .and_then(|account| {
                account
                    .balances
                    .iter()
                    .find(|(denom, _)| *denom == request.denom)
                    .map(|(_, amount)| *amount)
            })
            .unwrap_or(0);

        QuerySpendableBalanceByDenomResponse {
            balance: Some(ChainCoin {
                denom: request.denom,
                amount: amount.to_string(),
            }),
        }
        .encode_to_vec()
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
            .map_err(|error| PLAIN_ERROR.wrap(error.to_string()).of_query())?;

        self.state
            .borrow_mut()
            .simulated_txs
            .push(request.tx_bytes.to_vec());
        let checked = self
            .ante(&request.tx_bytes, Execution::Simulation)
            .map_err(|failure| failure.of_simulation(GAS_BASE))?;
        let scripted = self.state.borrow_mut().scripted_gas.pop_front();
        let gas_used = scripted.unwrap_or_else(|| gas_of(&checked));
        let saved = self.save_state();
        self.keep_what_the_ante_handler_wrote(&checked);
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

    /// Runs a transaction's checks as `check_tx` and the block do, the messages' `ValidateBasic`
    /// and then the ante handler in the SDK's order, on a copy of the accounts: the transaction
    /// and the accounts as the ante handler leaves them, the fee taken and the sequence moved
    /// on. The caller keeps the accounts or drops them; a failure writes nothing.
    fn ante(&self, tx_bytes: &[u8], execution: Execution) -> Result<CheckedTx, TxFailure> {
        let refuse = |error: NodeError, message: String| TxFailure::of(&error.wrap(message));

        let raw =
            TxRaw::decode(tx_bytes).map_err(|error| refuse(SDK_TX_DECODE, error.to_string()))?;
        let body = TxBody::decode(raw.body_bytes.as_ref())
            .map_err(|error| refuse(SDK_TX_DECODE, error.to_string()))?;
        let auth_info = AuthInfo::decode(raw.auth_info_bytes.as_ref())
            .map_err(|error| refuse(SDK_TX_DECODE, error.to_string()))?;
        if body.messages.is_empty() {
            return Err(refuse(
                SDK_INVALID_REQUEST,
                "must contain at least one message".to_owned(),
            ));
        }

        // Each message's `ValidateBasic` and signer; the signers in order, each once.
        let mut signers: Vec<String> = Vec::new();
        for message in &body.messages {
            let signer = self
                .validate_message(message)
                .map_err(|refusal| TxFailure::of(&refusal))?;
            if !signers.contains(&signer) {
                signers.push(signer);
            }
        }

        // ValidateBasicDecorator: one signature for each signer.
        if raw.signatures.len() != signers.len() {
            return Err(refuse(
                SDK_UNAUTHORIZED,
                format!(
                    "wrong number of signers; expected {}, got {}",
                    signers.len(),
                    raw.signatures.len()
                ),
            ));
        }

        // DeductFeeDecorator: the first signer pays the fee, unless it is zero, or the fee
        // granter does through the allowance it gave the first signer.
        let state = self.state.borrow();
        let mut accounts = state.accounts.clone();
        let mut feegrant = state.feegrant.clone();
        let fee = auth_info.fee.unwrap_or_default();
        let mut amounts = Vec::new();
        for coin in &fee.amount {
            let amount = coin.amount.parse::<u128>().map_err(|_| {
                refuse(
                    SDK_INVALID_COINS,
                    format!("the fee {:?} is no amount", coin.amount),
                )
            })?;
            amounts.push((coin.denom.clone(), amount));
        }
        let first_signer = &signers[0];
        let payer = match fee.granter.as_str() {
            "" => first_signer.clone(),
            granter if granter == first_signer => granter.to_owned(),
            granter => {
                let types: Vec<String> = body
                    .messages
                    .iter()
                    .map(|message| message.type_url.clone())
                    .collect();
                feegrant
                    .use_granted_fees(granter, first_signer, &amounts, &types, state.block_time)
                    .map_err(|refusal| {
                        TxFailure::of(&NodeRefusal {
                            message: format!(
                                "{granter} does not allow to pay fees for {first_signer}: {}",
                                refusal.message
                            ),
                            ..refusal
                        })
                    })?;

                granter.to_owned()
            }
        };
        if !accounts.contains_key(&payer) {
            return Err(refuse(
                SDK_UNKNOWN_ADDRESS,
                format!("fee payer address: {payer} does not exist"),
            ));
        }
        for (denom, amount) in &amounts {
            take_from(&mut accounts, &payer, denom, *amount)
                .map_err(|refusal| refuse(SDK_INSUFFICIENT_FUNDS, refusal.text()))?;
        }

        // SetPubKeyDecorator: one signer info for each signer, with the signer's public key
        // outside a simulation; then SigVerificationDecorator: the sequence, and the signature
        // outside a simulation.
        if auth_info.signer_infos.len() != signers.len() {
            return Err(refuse(
                SDK_TX_DECODE,
                format!(
                    "expected {} signer infos, got {}",
                    signers.len(),
                    auth_info.signer_infos.len()
                ),
            ));
        }
        // SetPubKeyDecorator: every signer's public key, and its account.
        let mut keys = Vec::new();
        for (index, (signer_info, signer)) in
            auth_info.signer_infos.iter().zip(&signers).enumerate()
        {
            let key = signer_info
                .public_key
                .as_ref()
                .and_then(|key| PubKey::decode(key.value.as_ref()).ok())
                .and_then(|key| PublicKey::from_bytes(&key.key).ok())
                .ok_or_else(|| {
                    refuse(
                        SDK_INVALID_PUBKEY,
                        "the public key is no secp256k1 key".to_owned(),
                    )
                })?;
            if execution == Execution::Block && key.address().as_str() != signer {
                return Err(refuse(
                    SDK_INVALID_PUBKEY,
                    format!(
                        "pubKey does not match signer address {signer} with signer index: {index}"
                    ),
                ));
            }
            if !accounts.contains_key(signer) {
                return Err(refuse(
                    SDK_UNKNOWN_ADDRESS,
                    format!("account {signer} does not exist"),
                ));
            }
            keys.push(key);
        }

        // SigVerificationDecorator: every signer's sequence, and its signature outside a
        // simulation.
        let mut events = fee_events(&payer, &fee);
        let signed = auth_info.signer_infos.iter().zip(&signers).zip(&keys);
        for (index, ((signer_info, signer), key)) in signed.enumerate() {
            let account = &accounts[signer];
            if signer_info.sequence != account.sequence {
                return Err(refuse(
                    SDK_WRONG_SEQUENCE,
                    format!(
                        "account sequence mismatch, expected {}, got {}",
                        account.sequence, signer_info.sequence
                    ),
                ));
            }
            let signature = raw.signatures.get(index).cloned().unwrap_or_default();
            if execution == Execution::Block {
                let sign_doc = SignDoc {
                    body_bytes: raw.body_bytes.clone(),
                    auth_info_bytes: raw.auth_info_bytes.clone(),
                    chain_id: state.chain_id.clone(),
                    account_number: account.account_number,
                };
                // `key` is a `PublicKey`, always a point of secp256k1 (CR-4): the key parses, and
                // only the signature can fail here.
                let verified = EcdsaSignature::from_slice(&signature)
                    .ok()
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
                            "signature verification failed; please verify account number ({}) \
                             and chain-id ({})",
                            account.account_number, state.chain_id
                        ),
                    ));
                }
            }
            events.push(tx_event(
                "acc_seq",
                &format!("{signer}/{}", account.sequence),
            ));
            events.push(tx_event("signature", &BASE64.encode(&signature)));
        }

        // The ante handler's gas within the transaction's limit; a simulation has none.
        let ante_gas = if pays_a_fee(&fee) {
            GAS_OF_THE_ANTE_HANDLER
        } else {
            GAS_OF_THE_ANTE_HANDLER - GAS_OF_THE_FEE_DEDUCTION
        };
        if execution == Execution::Block && ante_gas > fee.gas_limit {
            return Err(refuse(
                SDK_OUT_OF_GAS,
                format!(
                    "out of gas in location: {OUT_OF_GAS_LOCATION}; gasWanted: {}, gasUsed: \
                     {ante_gas}",
                    fee.gas_limit
                ),
            ));
        }

        // IncrementSequenceDecorator.
        for signer in &signers {
            if let Some(account) = accounts.get_mut(signer) {
                account.sequence += 1;
            }
        }

        // Aura's `MessageTreeDecorator` of ID-67, after the fee, the signatures and the sequence:
        // no message of the list inside another message, at any depth.
        refuse_what_must_be_signed_directly(&body.messages)
            .map_err(|refusal| TxFailure::of(&refusal))?;

        Ok(CheckedTx {
            tx_bytes: tx_bytes.to_vec(),
            messages: body.messages,
            fee,
            accounts,
            feegrant,
            events,
        })
    }

    /// A message's `ValidateBasic`, and its signer.
    fn validate_message(&self, message: &Any) -> Result<String, NodeRefusal> {
        if message.type_url == MsgSend::type_url() {
            let send = decode_send(message)?;
            validate_send(&send)?;

            return Ok(send.from_address);
        }

        if let Some(signer) = authz::signer_of(message).or_else(|| feegrant::signer_of(message)) {
            return signer;
        }

        let handlers = self.state.borrow().messages.get(&message.type_url).cloned();
        let handlers = handlers.ok_or_else(|| {
            SDK_UNKNOWN_REQUEST.wrap(format!("no message handler found for {}", message.type_url))
        })?;
        (handlers.validate)(message)?;

        (handlers.signer)(message)
    }

    /// Runs one message by its own signer: the bank's `MsgSend`, a message of `x/authz` or
    /// `x/feegrant`, or a module's message by its handler.
    fn deliver_message(&self, message: &Any) -> Result<Any, NodeRefusal> {
        if message.type_url == MsgSend::type_url() {
            return decode_send(message).and_then(|send| self.send(&send));
        }
        if let Some(delivered) = self
            .deliver_authz(message)
            .or_else(|| self.deliver_feegrant(message))
        {
            return delivered;
        }

        let handlers = self.state.borrow().messages.get(&message.type_url).cloned();
        let handlers = handlers.ok_or_else(|| {
            SDK_UNKNOWN_REQUEST.wrap(format!("unrecognized message route: {}", message.type_url))
        })?;
        let signer = (handlers.signer)(message).and_then(|signer| {
            Address::parse(&signer).map_err(|reason| SDK_INVALID_ADDRESS.wrap(reason))
        })?;
        let bank = Bank { state: &self.state };

        (handlers.deliver)(&signer, &bank, message)
    }

    /// Keeps what the ante handler of `checked` wrote: the accounts, with the fee taken and the
    /// sequences moved on, and the allowance that paid the fee.
    fn keep_what_the_ante_handler_wrote(&self, checked: &CheckedTx) {
        let mut state = self.state.borrow_mut();
        state.accounts = checked.accounts.clone();
        state.feegrant = checked.feegrant.clone();
    }

    /// The node's accounts and every module's state, before a transaction's messages.
    fn save_state(&self) -> SavedState {
        let state = self.state.borrow();

        SavedState {
            accounts: state.accounts.clone(),
            grants: state.grants.clone(),
            feegrant: state.feegrant.clone(),
            modules: state.module_states.iter().map(|save| save()).collect(),
        }
    }

    /// Puts back what [`SubstituteNode::save_state`] saved.
    fn restore_state(&self, saved: SavedState) {
        {
            let mut state = self.state.borrow_mut();
            state.accounts = saved.accounts;
            state.grants = saved.grants;
            state.feegrant = saved.feegrant;
        }
        for restore in saved.modules {
            restore();
        }
    }

    /// Runs the messages in order; the first refusal is the transaction's. The caller saved
    /// the state before and puts it back after a refusal.
    fn run_messages(&self, checked: &CheckedTx) -> Result<Vec<Any>, TxFailure> {
        let mut responses = Vec::new();
        self.state.borrow_mut().current_tx = checked.tx_bytes.clone();

        for (index, message) in checked.messages.iter().enumerate() {
            let response = self
                .deliver_message(message)
                .map_err(|refusal| TxFailure::of_message(index, &refusal))?;
            responses.push(response);
        }

        Ok(responses)
    }

    /// The bank's `MsgSend`, which the ante handler checked its sender signed: its coins move
    /// from the sender to the recipient, whose account the transfer creates when it has none,
    /// with the next account number.
    fn send(&self, send: &MsgSend) -> Result<Any, NodeRefusal> {
        Bank { state: &self.state }.check_send(
            &send.from_address,
            &send.to_address,
            &send
                .amount
                .iter()
                .map(|coin| coin.denom.as_str())
                .collect::<Vec<_>>(),
        )?;
        let mut state = self.state.borrow_mut();
        for coin in &send.amount {
            take_from(
                &mut state.accounts,
                &send.from_address,
                &coin.denom,
                amount_of(coin),
            )?;
        }

        for coin in &send.amount {
            credit(
                &mut state.accounts,
                &send.to_address,
                &coin.denom,
                amount_of(coin),
            );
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

        // `check_tx` runs the ante handler on a copy it drops.
        if let Err(failure) = self.ante(&tx, Execution::Block) {
            let refusal = failure.of_transaction();

            return json!({
                "code": refusal.code, "data": "", "log": refusal.log,
                "codespace": refusal.codespace, "hash": hash,
            });
        }

        self.deliver(hash.clone(), tx);

        json!({"code": 0, "data": "", "log": "", "codespace": "", "hash": hash})
    }

    /// Puts the transaction into the next block, [`BLOCK_INTERVAL_SECONDS`] after the last:
    /// the ante handler runs again at the block's time, and what it wrote, the fee taken and the
    /// sequence moved on, stays; a failure of it writes nothing and keeps none of its events. A
    /// transaction that uses more gas than its limit is refused with `out of gas`, and otherwise
    /// its messages run in order. The first refusal is the transaction's and puts back what its
    /// messages changed.
    fn deliver(&self, hash: String, tx: Vec<u8>) {
        let last = self.block_time();
        let height = self.begin_block(UnixTime {
            seconds: last.seconds + BLOCK_INTERVAL_SECONDS,
            nanoseconds: last.nanoseconds,
        });
        let looks = self.state.borrow().looks_before_inclusion;

        let result = match self.ante(&tx, Execution::Block) {
            Err(failure) => refused_in_block(&failure, 0, 0, &[]),
            Ok(checked) => {
                self.keep_what_the_ante_handler_wrote(&checked);
                self.state
                    .borrow_mut()
                    .delivered_fees
                    .push(checked.fee.clone());
                self.run_in_block(&checked)
            }
        };
        self.end_block();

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

    /// The messages of a transaction the ante handler took, in the block: `out of gas` past its
    /// limit, otherwise every message in order, all or none.
    fn run_in_block(&self, checked: &CheckedTx) -> Value {
        let gas_used = gas_of(checked);
        let gas_wanted = checked.fee.gas_limit;
        if gas_used > gas_wanted {
            let failure = TxFailure::of(&SDK_OUT_OF_GAS.wrap(format!(
                "out of gas in location: {OUT_OF_GAS_LOCATION}; gasWanted: {gas_wanted}, \
                 gasUsed: {gas_used}"
            )));

            return refused_in_block(&failure, gas_wanted, gas_used, &checked.events);
        }

        let saved = self.save_state();
        match self.run_messages(checked) {
            Ok(responses) => json!({
                "code": 0,
                "data": BASE64.encode(self.data_of(responses)),
                "log": "", "info": "", "codespace": "",
                "gas_wanted": gas_wanted.to_string(), "gas_used": gas_used.to_string(),
                "events": checked.events,
            }),
            Err(failure) => {
                self.restore_state(saved);

                refused_in_block(&failure, gas_wanted, gas_used, &checked.events)
            }
        }
    }

    /// The `data` of a transaction the block took: its `TxMsgData`, or, while the node garbles
    /// them, a wire type no message has.
    fn data_of(&self, responses: Vec<Any>) -> Vec<u8> {
        if self.state.borrow().garbles_inclusions {
            return vec![0x07];
        }

        TxMsgData {
            msg_responses: responses,
            ..Default::default()
        }
        .encode_to_vec()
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

/// Adds `amount` of `denom` to the account `address`, which it creates with the next account
/// number when it has none.
fn credit(accounts: &mut BTreeMap<String, NodeAccount>, address: &str, denom: &str, amount: u128) {
    let next_number = next_account_number(accounts);
    let recipient = accounts
        .entry(address.to_owned())
        .or_insert_with(|| NodeAccount::base(next_number, 0, Vec::new()));
    match recipient
        .balances
        .iter_mut()
        .find(|(held, _)| held == denom)
    {
        Some((_, balance)) => *balance += amount,
        None => recipient.balances.push((denom.to_owned(), amount)),
    }
}

/// The amount of a coin `validate_send` or the check of the fee read.
fn amount_of(coin: &ChainCoin) -> u128 {
    coin.amount
        .parse()
        .expect("the check took only whole amounts")
}

/// The `tx_result` of a transaction the block refused with `failure`, with the ante handler's
/// `events` when it passed, none when it refused.
fn refused_in_block(
    failure: &TxFailure,
    gas_wanted: u64,
    gas_used: u64,
    events: &[Value],
) -> Value {
    let refusal = failure.of_transaction();

    json!({
        "code": refusal.code, "data": null, "log": refusal.log, "info": "",
        "codespace": refusal.codespace,
        "gas_wanted": gas_wanted.to_string(), "gas_used": gas_used.to_string(),
        "events": events,
    })
}

/// Whether `fee` is more than nothing.
fn pays_a_fee(fee: &Fee) -> bool {
    fee.amount
        .iter()
        .any(|coin| coin.amount.parse::<u128>().is_ok_and(|amount| amount > 0))
}

/// An event as CometBFT writes it: its type and its attributes, each indexed.
fn event(kind: &str, attributes: &[(&str, &str)]) -> Value {
    let attributes: Vec<Value> = attributes
        .iter()
        .map(|(key, value)| json!({"key": key, "value": value, "index": true}))
        .collect();

    json!({"type": kind, "attributes": attributes})
}

/// The ante handler's `tx` event of one attribute.
fn tx_event(key: &str, value: &str) -> Value {
    event("tx", &[(key, value)])
}

/// The events of the fee decorator (`x/auth/ante/fee.go`): the fee's transfer from `payer` to
/// the fee collector when it is not zero, then always `tx` with `fee` and `fee_payer`.
fn fee_events(payer: &str, fee: &Fee) -> Vec<Value> {
    let amount = fee
        .amount
        .iter()
        .filter(|coin| coin.amount.parse::<u128>().is_ok_and(|amount| amount > 0))
        .map(|coin| format!("{}{}", coin.amount, coin.denom))
        .collect::<Vec<_>>()
        .join(",");
    let mut events = Vec::new();

    if pays_a_fee(fee) {
        events.push(event(
            "coin_spent",
            &[("spender", payer), ("amount", &amount)],
        ));
        events.push(event(
            "coin_received",
            &[("receiver", FEE_COLLECTOR), ("amount", &amount)],
        ));
        events.push(event(
            "transfer",
            &[
                ("recipient", FEE_COLLECTOR),
                ("sender", payer),
                ("amount", &amount),
            ],
        ));
        events.push(event("message", &[("sender", payer)]));
    }
    events.push(event("tx", &[("fee", &amount), ("fee_payer", payer)]));

    events
}

/// The gas a transaction uses: [`GAS_BASE`] and [`GAS_PER_MESSAGE`] for each message, a message
/// a `MsgExec` carries too, less [`GAS_OF_THE_FEE_DEDUCTION`] when its fee is zero.
fn gas_of(checked: &CheckedTx) -> u64 {
    let fee_deduction = if pays_a_fee(&checked.fee) {
        0
    } else {
        GAS_OF_THE_FEE_DEDUCTION
    };

    GAS_BASE + GAS_PER_MESSAGE * messages_in(&checked.messages) - fee_deduction
}

/// How many messages `messages` are, with those each `MsgExec` carries, at any depth.
fn messages_in(messages: &[Any]) -> u64 {
    messages
        .iter()
        .map(|message| 1 + messages_in(&authz::inner_messages(message)))
        .sum()
}

/// Aura's `MessageTreeDecorator` of ID-67 (`aura-node/app/budget_charge.go`, the walk of
/// `util/msgwalk`): a message of the list ([`is_outside_authz`]) at a depth above 0 is refused
/// with the identity module's `ErrNotAllowed`, "<type> must be signed by its key, not sent inside
/// another message (ID-67)". The walk goes depth first into a `MsgExec` and a `MsgHostingExec`
/// at any depth; a carrier it cannot read is a transaction that does not decode, the SDK's
/// `tx parse error`. The messages of a `MsgExec` inside a `MsgHostingExec` are never unpacked,
/// and a container is not on the closed list of the hosting account: `ErrInvalidHostingMsg`.
fn refuse_what_must_be_signed_directly(messages: &[Any]) -> Result<(), NodeRefusal> {
    fn walk(messages: &[Any], depth: usize, in_hosting: bool) -> Result<(), NodeRefusal> {
        for message in messages {
            if depth > 0 && is_outside_authz(message) {
                return Err(IDENTITY_NOT_ALLOWED.wrap(format!(
                    "{} must be signed by its key, not sent inside another message (ID-67)",
                    message.type_url
                )));
            }
            if in_hosting && message.type_url == x_ports::chain::grants::exec_type_url() {
                return Err(IDENTITY_INVALID_HOSTING_MSG.wrap(format!(
                    "{} is not on the list of the hosting account",
                    message.type_url
                )));
            }
            let carried = carried_by(message).map_err(|_| {
                SDK_TX_DECODE.wrap(format!(
                    "the messages {} carries cannot be read",
                    message.type_url
                ))
            })?;
            let hosting = message.type_url == MsgHostingExec::type_url();
            walk(&carried, depth + 1, hosting)?;
        }

        Ok(())
    }

    walk(messages, 0, false)
}

/// The number the next new account gets.
fn next_account_number(accounts: &BTreeMap<String, NodeAccount>) -> u64 {
    accounts
        .values()
        .map(|account| account.account_number)
        .max()
        .map_or(0, |number| number + 1)
}

/// A message as an `Any` of its type.
fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

/// The message of the type `M` in `any`: the SDK's `tx parse error` when it is none.
fn decode_any<M: Message + Name + Default>(any: &Any) -> Result<M, NodeRefusal> {
    M::decode(any.value.as_ref())
        .map_err(|error| SDK_TX_DECODE.wrap(format!("the message is no {}: {error}", M::NAME)))
}

/// The request of a query: the SDK's `invalid request` when it is no protobuf of its type.
fn decode_request<M: Message + Default>(data: &[u8]) -> Result<M, NodeRefusal> {
    M::decode(data).map_err(|error| {
        PLAIN_ERROR.wrap(format!("the request is no protobuf of its type: {error}"))
    })
}

/// A protobuf timestamp as a moment.
fn time_of(timestamp: &Timestamp) -> UnixTime {
    UnixTime {
        seconds: timestamp.seconds,
        nanoseconds: u32::try_from(timestamp.nanos).unwrap_or(0),
    }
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

/// A transaction the ante handler took, the accounts and the store of `x/feegrant` as it leaves
/// them and its events.
struct CheckedTx {
    /// The transaction as it came, a `TxRaw`.
    tx_bytes: Vec<u8>,
    messages: Vec<Any>,
    fee: Fee,
    accounts: BTreeMap<String, NodeAccount>,
    feegrant: FeegrantStore,
    events: Vec<Value>,
}

impl SubstituteServer for SubstituteNode {
    /// Commits a block without transactions for each whole second that went by, one second
    /// apart ([`BLOCK_INTERVAL_SECONDS`]): the blocks a waiting caller sees come.
    fn elapse(&self, duration: Duration) {
        for _ in 0..duration.as_secs() / BLOCK_INTERVAL_SECONDS.unsigned_abs() {
            let (always, waits, height) = {
                let state = self.state.borrow();

                (
                    state.blocks_with_time,
                    state.waits_for_blocks.clone(),
                    state.height,
                )
            };
            if !always && !waits.iter().any(|waits| waits(height)) {
                return;
            }
            let last = self.block_time();
            self.commit_block_at(UnixTime {
                seconds: last.seconds + BLOCK_INTERVAL_SECONDS,
                nanoseconds: last.nanoseconds,
            });
        }
    }

    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        let method = parsed["method"].as_str().unwrap_or_default();
        let params = &parsed["params"];
        let id = parsed["id"].clone();
        let changing = call.changing;

        let outcome = match method {
            "status" if self.state.borrow().status_failing => Err(
                json!({"code": -32603, "message": "Internal error", "data": "the node cannot tell its status"}),
            ),
            "status" => Ok(self.status()),
            "abci_query" => Ok(self.abci_query(params)),
            "broadcast_tx_sync" if call.changing => Ok(self.broadcast_tx_sync(params)),
            "tx" => self.tx(params),
            "consensus_params" => Ok(self.consensus_params()),
            _ => Err(json!({"code": -32601, "message": "Method not found", "data": method})),
        };

        // The call has run; a fault changes only what is answered for it. A look at a
        // transaction counts for a fault only when it finds the transaction.
        let fault = FaultCall::of_method(method)
            .filter(|call| match call {
                FaultCall::BroadcastTxSync => changing,
                FaultCall::Tx => outcome.is_ok(),
            })
            .and_then(|call| self.take_fault(call));
        let outcome = match (fault, outcome) {
            (Some(Fault::HeightBeyondSafeInteger), Ok(mut result)) => {
                if result.get("height").is_some() {
                    result["height"] = json!(UNSHOWABLE_HEIGHT.to_string());
                }
                Ok(result)
            }
            (_, outcome) => outcome,
        };
        match fault {
            Some(Fault::CutAfterSending) => return ServerAnswer::ClosesWithoutAnswer,
            Some(Fault::UnreadableAnswer) => {
                return ServerAnswer::Answer(HttpAnswer {
                    status: 200,
                    body: UNREADABLE_ANSWER.to_vec(),
                });
            }
            Some(Fault::HeightBeyondSafeInteger) | None => {}
        }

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
