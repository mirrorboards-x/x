//! The messages of the engine's protocol (x-spec, "Silnik przeglądarki i Fluttera"): a `call`
//! and a `cancel` in, a reply out. Every field is required, `null` included, and no other field
//! is taken, so a page and an app write the one shape.
//!
//! An id is checked here, a whole number within ±(2^53 − 1), before it becomes Korea's
//! [`SafeInteger`]: a message from a page or an app is the engine's to refuse, and no number in
//! it reaches Korea unchecked.

use korea_core::neutral::CallError;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use x_core::{Failure, SafeInteger};
use x_flow::ExampleCall;

use crate::failures::MESSAGE_INVALID;

/// `{"call": {…}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallMessage {
    pub call: Call,
}

/// One call of an operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    /// The caller's number of the call; its reply and its cancel carry it.
    #[serde(deserialize_with = "message_id")]
    pub id: SafeInteger,
    /// The operation's id in the contract, e.g. `identity.query.show`.
    pub operation: String,
    /// The network's name; `null` for an operation that reaches none (decision X-10).
    #[serde(deserialize_with = "required")]
    pub network: Option<String>,
    /// The acting key's label; `null` for an operation that acts with none (decision X-11).
    #[serde(deserialize_with = "required")]
    pub key: Option<String>,
    pub consent: ConsentInCall,
    /// The request as JSON.
    pub request: Value,
}

/// The consent a call brings: the engine never asks a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentInCall {
    /// Consent given in advance: a command runs without asking.
    Given,
    /// Nobody to ask: a command whose plan needs consent ends with `consent_required`.
    None,
}

/// `{"cancel": {…}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelMessage {
    pub cancel: Cancel,
}

/// The cancel of a running call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cancel {
    #[serde(deserialize_with = "message_id")]
    pub id: SafeInteger,
}

/// The reply to one call: `{"id": 7, "result": {…}}` or `{"id": 7, "error": {…}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    /// The call's id; `null` only for a message whose id cannot be read.
    #[serde(deserialize_with = "optional_message_id")]
    pub id: Option<SafeInteger>,
    #[serde(flatten)]
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The operation's response.
    Result(Value),
    /// Korea's error with the effects that happened (decision X-16).
    Error(CallError),
}

impl Reply {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a reply is JSON")
    }
}

impl Call {
    /// The call of `example` with the id `id`, on the network `network` and with the key `key`
    /// where the operation takes them, consent given (decision X-19): how a host's tests run
    /// every example through the engine.
    pub fn of_example(example: &ExampleCall, id: SafeInteger, network: &str, key: &str) -> Self {
        Self {
            id,
            operation: example.operation_id.clone(),
            network: example.reaches_a_network.then(|| network.to_owned()),
            key: example.takes_a_key.then(|| key.to_owned()),
            consent: ConsentInCall::Given,
            request: example.request.clone(),
        }
    }
}

impl CallMessage {
    /// The call of `text`, or the reply that refuses it: with the call's id when that much can
    /// be read.
    pub fn read(text: &str) -> Result<Call, Reply> {
        read_message(text, "call", |message: Self| message.call)
    }

    /// The reply that refuses the call of `text` with `failure` without running it, e.g. when
    /// a host's engine stopped: with the call's id when that much can be read.
    pub fn refuse(text: &str, failure: Failure) -> Reply {
        refusal(text, "call", failure)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a call is JSON")
    }
}

impl CancelMessage {
    /// The cancel of `text`, or the reply that refuses it.
    pub fn read(text: &str) -> Result<Cancel, Reply> {
        read_message(text, "cancel", |message: Self| message.cancel)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a cancel is JSON")
    }
}

fn read_message<M, T>(text: &str, kind: &str, inner: impl FnOnce(M) -> T) -> Result<T, Reply>
where
    M: for<'de> Deserialize<'de>,
{
    serde_json::from_str::<M>(text).map(inner).map_err(|error| {
        let failure = MESSAGE_INVALID.failure(format!("the message is no {kind}: {error}"));

        refusal(text, kind, failure)
    })
}

/// The reply of `failure` to the message `text` of the kind `kind`, with its id if it has one.
fn refusal(text: &str, kind: &str, failure: Failure) -> Reply {
    let id = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|message| message[kind]["id"].as_i64())
        .and_then(|id| id_of(id).ok());

    Reply {
        id,
        outcome: Outcome::Error(CallError::from(failure)),
    }
}

/// The largest id, and the smallest negated: 2^53 − 1, which every host reads exactly.
const LARGEST_ID: i64 = (1 << 53) - 1;

/// The id `value`, or why it is none: one beyond ±(2^53 − 1) never reaches Korea.
fn id_of(value: i64) -> Result<SafeInteger, String> {
    if !(-LARGEST_ID..=LARGEST_ID).contains(&value) {
        return Err(format!("the id {value} is beyond ±(2^53 − 1)"));
    }

    SafeInteger::new(value).map_err(|failure| failure.message)
}

/// An id of a message: a whole number within ±(2^53 − 1).
fn message_id<'de, D>(deserializer: D) -> Result<SafeInteger, D::Error>
where
    D: Deserializer<'de>,
{
    let value = i64::deserialize(deserializer)?;

    id_of(value).map_err(D::Error::custom)
}

/// The id of a reply: an id of a message, or `null`, which must be written.
fn optional_message_id<'de, D>(deserializer: D) -> Result<Option<SafeInteger>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<i64>::deserialize(deserializer)?
        .map(|value| id_of(value).map_err(D::Error::custom))
        .transpose()
}

/// A field that must be written, `null` or not: an `Option` that serde would let be left out.
fn required<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}
