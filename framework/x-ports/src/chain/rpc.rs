//! CometBFT's JSON-RPC over the network port: one POST to the node's address per call, the
//! reading calls through [`NetworkRead::read`] and `broadcast_tx_sync` through
//! [`NetworkPort::command`] (decision X-9).

use serde_json::{Value, json};
use x_core::{CallContext, Failure, Network};

use super::failures::{NODE_ANSWER_UNREADABLE, NODE_CALL_FAILED};
use crate::network::{HttpCommand, HttpMethod, HttpRead, Network as NetworkPort, NetworkRead};

/// The answer of one JSON-RPC call: its `result`, or the node's JSON-RPC error.
pub(crate) enum RpcAnswer {
    Result(Value),
    Error {
        code: i64,
        message: String,
        data: String,
    },
}

impl RpcAnswer {
    /// The result, or `node_call_failed` with the node's error.
    pub(crate) fn into_result(self, method: &str) -> Result<Value, Failure> {
        match self {
            Self::Result(result) => Ok(result),
            Self::Error {
                code,
                message,
                data,
            } => Err(NODE_CALL_FAILED.failure(format!(
                "the node refused the call `{method}`: {message} ({code}): {data}"
            ))),
        }
    }
}

fn body_of(method: &str, params: Value) -> Vec<u8> {
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});

    serde_json::to_vec(&call).expect("a JSON-RPC call serializes")
}

/// Calls the reading `method` with `params` at the node of `network` through `port`.
pub(crate) async fn read(
    port: &dyn NetworkRead,
    network: &Network,
    context: &CallContext,
    method: &str,
    params: Value,
) -> Result<RpcAnswer, Failure> {
    let address = network.rpc.clone();
    let request = HttpRead {
        method: HttpMethod::Post,
        address,
        content_type: "application/json".to_owned(),
        headers: Vec::new(),
        body: body_of(method, params),
        tls_roots: network.tls_roots.clone(),
    };

    let answer = context.until_cancelled(port.read(request)).await?;

    answer_of(method, answer.status, &answer.body)
}

/// Calls the changing `method` with `params` at the node of `network` through `port`, once.
pub(crate) async fn command(
    port: &dyn NetworkPort,
    network: &Network,
    context: &CallContext,
    method: &str,
    params: Value,
) -> Result<RpcAnswer, Failure> {
    let address = network.rpc.clone();
    let request = HttpCommand {
        address,
        content_type: "application/json".to_owned(),
        headers: Vec::new(),
        body: body_of(method, params),
        tls_roots: network.tls_roots.clone(),
    };

    // The network port checks the call's cancellation right before the request leaves; once it
    // left, the change is awaited to its end, so its effect is known.
    let answer = port.command(context, request).await?;

    answer_of(method, answer.status, &answer.body)
}

fn answer_of(method: &str, status: u16, body: &[u8]) -> Result<RpcAnswer, Failure> {
    let parsed: Result<Value, _> = serde_json::from_slice(body);

    let Ok(parsed) = parsed else {
        return Err(NODE_CALL_FAILED.failure(format!(
            "the node answered `{method}` with the status {status} and no JSON-RPC"
        )));
    };

    if let Some(error) = parsed.get("error") {
        let text_of = |key: &str| match error.get(key) {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
            None => String::new(),
        };

        return Ok(RpcAnswer::Error {
            code: error
                .get("code")
                .and_then(Value::as_i64)
                .unwrap_or_default(),
            message: text_of("message"),
            data: text_of("data"),
        });
    }

    match parsed.get("result") {
        Some(result) if status == 200 => Ok(RpcAnswer::Result(result.clone())),
        _ => Err(NODE_ANSWER_UNREADABLE.failure(format!(
            "the node answered `{method}` with the status {status} and neither a result nor an error"
        ))),
    }
}

/// The text at `pointer` in a node's result.
pub(crate) fn text_at<'a>(
    result: &'a Value,
    pointer: &str,
    method: &str,
) -> Result<&'a str, Failure> {
    result
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the node's answer to `{method}` has no text at {pointer}"
            ))
        })
}

/// The whole number at `pointer`, which CometBFT writes as text, or as a number in a few places.
pub(crate) fn number_at(result: &Value, pointer: &str, method: &str) -> Result<u64, Failure> {
    let value = result.pointer(pointer);
    let number = match value {
        Some(Value::String(text)) => text.parse().ok(),
        Some(Value::Number(number)) => number.as_u64(),
        _ => None,
    };

    number.ok_or_else(|| {
        NODE_ANSWER_UNREADABLE.failure(format!(
            "the node's answer to `{method}` has no whole number at {pointer}"
        ))
    })
}
