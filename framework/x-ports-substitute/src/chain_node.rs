//! A substitute CometBFT node on the substitute network (x-spec, "Porty zastępcze"): `status`,
//! `abci_query` by path, `broadcast_tx_sync` and `tx` over JSON-RPC, with state the test sets.
//!
//! The node checks a transaction as a chain would where it matters to `x`: the signature over
//! the `SignDoc` with the account's number and the chain's id, the sequence, and one message
//! handler per type. The auth module's `Account`, the bank's `AllBalances` and the tx
//! service's `Simulate` are built in; a test answers any other query and message with typed
//! handlers ([`SubstituteNode::answer_query`], [`SubstituteNode::answer_message`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use aura_chain_sdk::cosmos::auth::v1beta1::{
    BaseAccount, QueryAccountRequest, QueryAccountResponse,
};
use aura_chain_sdk::cosmos::bank::v1beta1::{QueryAllBalancesRequest, QueryAllBalancesResponse};
use aura_chain_sdk::cosmos::base::abci::v1beta1::{GasInfo, TxMsgData};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::v1beta1::{
    AuthInfo, SignDoc, SimulateRequest, SimulateResponse, TxBody, TxRaw,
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
    ACCOUNT, ChainRefusal, QueryMethod, SDK_CODESPACE, SDK_KEY_NOT_FOUND, SIMULATE,
};
use x_ports::network::HttpAnswer;

use crate::network::{ReceivedCall, ServerAnswer, SubstituteServer};

/// The gas a simulation of a transaction uses: a base and a part per message.
pub const SIMULATED_GAS_BASE: u64 = 60_000;
pub const SIMULATED_GAS_PER_MESSAGE: u64 = 40_000;

/// The SDK's code of a wrong signature.
pub const SDK_UNAUTHORIZED: u32 = 4;
/// The SDK's code of a wrong sequence.
pub const SDK_WRONG_SEQUENCE: u32 = 32;
/// The SDK's code of an unknown message.
pub const SDK_UNKNOWN_REQUEST: u32 = 6;

/// An account of the node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeAccount {
    pub account_number: u64,
    pub sequence: u64,
    pub balances: Vec<(String, u128)>,
}

type QueryHandler = Rc<dyn Fn(&[u8]) -> Result<Vec<u8>, ChainRefusal>>;
type MessageHandler = Rc<dyn Fn(&Address, &Any) -> Result<Any, ChainRefusal>>;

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
    messages: BTreeMap<String, MessageHandler>,
    txs: BTreeMap<String, IncludedTx>,
    looks_before_inclusion: u32,
}

/// The substitute node; place it on a [`crate::SubstituteNetwork`] at the network's RPC address.
pub struct SubstituteNode {
    state: RefCell<NodeState>,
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

    /// Answers the query `method` with `handler`.
    pub fn answer_query<Request, Response>(
        &self,
        method: QueryMethod<Request, Response>,
        handler: impl Fn(Request) -> Result<Response, ChainRefusal> + 'static,
    ) where
        Request: Message + Default + 'static,
        Response: Message + 'static,
    {
        let path = method.path().to_owned();
        let untyped: QueryHandler = Rc::new(move |bytes: &[u8]| {
            let request = Request::decode(bytes).map_err(|error| ChainRefusal {
                codespace: SDK_CODESPACE.to_owned(),
                code: 18,
                log: format!("the request is no protobuf of its type: {error}"),
            })?;

            handler(request).map(|response| response.encode_to_vec())
        });

        self.state.borrow_mut().queries.insert(path, untyped);
    }

    /// Delivers the messages of the type `M` with `handler`, which gets the signer's address
    /// and answers with the message's response.
    pub fn answer_message<M, R>(
        &self,
        handler: impl Fn(&Address, M) -> Result<R, ChainRefusal> + 'static,
    ) where
        M: Message + Name + Default + 'static,
        R: Message + Name + 'static,
    {
        let untyped: MessageHandler = Rc::new(move |signer: &Address, any: &Any| {
            let message = M::decode(any.value.as_ref()).map_err(|error| ChainRefusal {
                codespace: SDK_CODESPACE.to_owned(),
                code: 18,
                log: format!("the message is no {}: {error}", M::NAME),
            })?;

            let response = handler(signer, message)?;

            Ok(Any {
                type_url: R::type_url(),
                value: response.encode_to_vec().into(),
            })
        });

        self.state
            .borrow_mut()
            .messages
            .insert(M::type_url(), untyped);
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
            "/cosmos.bank.v1beta1.Query/AllBalances" => self.query_balances(&data),
            _ => {
                let handler = self.state.borrow().queries.get(path).cloned();

                match handler {
                    Some(handler) => handler(&data),
                    None => Err(ChainRefusal {
                        codespace: SDK_CODESPACE.to_owned(),
                        code: SDK_UNKNOWN_REQUEST,
                        log: format!("unknown query path {path}"),
                    }),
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

        let account = state
            .accounts
            .get(&request.address)
            .ok_or_else(|| ChainRefusal {
                codespace: SDK_CODESPACE.to_owned(),
                code: SDK_KEY_NOT_FOUND,
                log: format!("account {} not found: key not found", request.address),
            })?;
        let base = BaseAccount {
            address: request.address.clone(),
            pub_key: None,
            account_number: account.account_number,
            sequence: account.sequence,
        };

        Ok(QueryAccountResponse {
            account: Some(Any {
                type_url: BaseAccount::type_url(),
                value: base.encode_to_vec().into(),
            }),
        }
        .encode_to_vec())
    }

    fn query_balances(&self, data: &[u8]) -> Result<Vec<u8>, ChainRefusal> {
        let request = QueryAllBalancesRequest::decode(data).unwrap_or_default();
        let state = self.state.borrow();

        let balances = state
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

        Ok(QueryAllBalancesResponse {
            balances,
            pagination: None,
        }
        .encode_to_vec())
    }

    fn simulate(&self, data: &[u8]) -> Result<Vec<u8>, ChainRefusal> {
        let request = SimulateRequest::decode(data).unwrap_or_default();
        let checked = self.check(&request.tx_bytes, false)?;

        let gas_used =
            SIMULATED_GAS_BASE + SIMULATED_GAS_PER_MESSAGE * checked.messages.len() as u64;

        Ok(SimulateResponse {
            gas_info: Some(GasInfo {
                gas_wanted: 0,
                gas_used,
            }),
            result: None,
        }
        .encode_to_vec())
    }

    /// Checks a transaction as `check_tx` does; with `signed`, its signature too.
    fn check(&self, tx_bytes: &[u8], signed: bool) -> Result<CheckedTx, ChainRefusal> {
        let refuse = |code: u32, log: String| ChainRefusal {
            codespace: SDK_CODESPACE.to_owned(),
            code,
            log,
        };

        let raw = TxRaw::decode(tx_bytes)
            .map_err(|error| refuse(2, format!("tx parse error: {error}")))?;
        let body = TxBody::decode(raw.body_bytes.as_ref())
            .map_err(|error| refuse(2, format!("tx body parse error: {error}")))?;
        let auth_info = AuthInfo::decode(raw.auth_info_bytes.as_ref())
            .map_err(|error| refuse(2, format!("auth info parse error: {error}")))?;

        let signer_info = auth_info
            .signer_infos
            .first()
            .ok_or_else(|| refuse(SDK_UNAUTHORIZED, "no signer".to_owned()))?;
        let key_any = signer_info
            .public_key
            .as_ref()
            .ok_or_else(|| refuse(SDK_UNAUTHORIZED, "no public key".to_owned()))?;
        let key = PubKey::decode(key_any.value.as_ref())
            .ok()
            .and_then(|key| PublicKey::from_bytes(&key.key).ok())
            .ok_or_else(|| {
                refuse(
                    SDK_UNAUTHORIZED,
                    "the public key is no secp256k1 key".to_owned(),
                )
            })?;
        let signer = key.address();

        let state = self.state.borrow();
        let account = state
            .accounts
            .get(signer.as_str())
            .ok_or_else(|| refuse(SDK_KEY_NOT_FOUND, format!("account {signer} not found")))?;

        if signer_info.sequence != account.sequence {
            return Err(refuse(
                SDK_WRONG_SEQUENCE,
                format!(
                    "account sequence mismatch, expected {}, got {}: incorrect account sequence",
                    account.sequence, signer_info.sequence
                ),
            ));
        }

        if signed {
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
                    "signature verification failed; please verify account number and chain-id: unauthorized".to_owned(),
                ));
            }
        }

        let gas_limit = auth_info.fee.map(|fee| fee.gas_limit).unwrap_or_default();

        Ok(CheckedTx {
            signer,
            messages: body.messages,
            gas_limit,
        })
    }

    fn broadcast_tx_sync(&self, params: &Value) -> Value {
        let tx = BASE64
            .decode(params["tx"].as_str().unwrap_or_default())
            .unwrap_or_default();
        let hash = hex::encode_upper(Sha256::digest(&tx));

        let checked = match self.check(&tx, true) {
            Ok(checked) => checked,
            Err(refusal) => {
                return json!({
                    "code": refusal.code, "data": "", "log": refusal.log,
                    "codespace": refusal.codespace, "hash": hash,
                });
            }
        };

        self.deliver(hash.clone(), tx, checked);

        json!({"code": 0, "data": "", "log": "", "codespace": "", "hash": hash})
    }

    /// Puts the transaction into the next block: its sequence moves on and its messages run in
    /// order; the first refusal is the transaction's.
    fn deliver(&self, hash: String, tx: Vec<u8>, checked: CheckedTx) {
        let (height, looks) = {
            let mut state = self.state.borrow_mut();
            state.height += 1;
            if let Some(account) = state.accounts.get_mut(checked.signer.as_str()) {
                account.sequence += 1;
            }

            (state.height, state.looks_before_inclusion)
        };

        let gas_used =
            SIMULATED_GAS_BASE + SIMULATED_GAS_PER_MESSAGE * checked.messages.len() as u64;
        let mut responses = Vec::new();
        let mut refused = None;

        for message in &checked.messages {
            let handler = self.state.borrow().messages.get(&message.type_url).cloned();
            let outcome = match handler {
                Some(handler) => handler(&checked.signer, message),
                None => Err(ChainRefusal {
                    codespace: SDK_CODESPACE.to_owned(),
                    code: SDK_UNKNOWN_REQUEST,
                    log: format!("unrecognized message type {}", message.type_url),
                }),
            };

            match outcome {
                Ok(response) => responses.push(response),
                Err(refusal) => {
                    refused = Some(refusal);
                    break;
                }
            }
        }

        let result = match refused {
            None => json!({
                "code": 0,
                "data": BASE64.encode(TxMsgData { msg_responses: responses, ..Default::default() }.encode_to_vec()),
                "log": "", "codespace": "",
                "gas_wanted": checked.gas_limit.to_string(), "gas_used": gas_used.to_string(),
            }),
            Some(refusal) => json!({
                "code": refusal.code, "data": null, "log": refusal.log,
                "codespace": refusal.codespace,
                "gas_wanted": checked.gas_limit.to_string(), "gas_used": gas_used.to_string(),
            }),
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

/// A transaction that passed the check.
struct CheckedTx {
    signer: Address,
    messages: Vec<Any>,
    gas_limit: u64,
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
