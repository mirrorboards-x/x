//! The examples of the mounted routers as calls (decisions X-19 and X-33): every example runs as
//! a scenario through the flow and, in the terminal, as a command, and gives its response, or,
//! for a stream, its items and then its end.
//!
//! An example is a request and what it gives. What the example does not say, a host's call
//! gives: the network of an operation that reaches one and the key of one that takes a key.
//! A command's example, and an example of a stream that changes, runs with consent given in
//! advance.
//!
//! One definition of what an example gives and one comparison of it: [`ExampleCall`] says it,
//! [`run_example`] runs it through the flow and the hosts that talk through a wire (the engines,
//! the terminal) run it their way, collect the items and the end they saw as an
//! [`ExampleRun`] and let [`ExampleCall::check`] compare it.

use std::fmt;

use korea_core::neutral::{CallError, Identity, NetworkNeed, Value};
use korea_core::routing::Transport;
use x_core::{Cancellation, KeyLabel};

use crate::flow::{CallFlow, CallOptions};
use crate::mounted::MountedOperation;
use crate::person::{Consent, PersonAtHost};

/// What an example says about the end of the call.
#[derive(Debug, Clone, PartialEq)]
pub enum ExampleEnd {
    /// The response of the operation, or the response that ends a stream.
    Response(Value),
    /// The error that ends a stream, in its four fields (`error_type`, `code`, `message`,
    /// `effects`).
    Error(Value),
    /// A stream without an end: it goes on after the items the example lists. A run takes the
    /// listed items, cancels, and the stream ends with `cancelled`.
    Continues,
}

/// One example of one operation, ready to be called.
#[derive(Debug, Clone, PartialEq)]
pub struct ExampleCall {
    /// The operation's id in the contract, e.g. `identity.query.show`.
    pub operation_id: String,
    /// The example's name, its file name without `.json`.
    pub name: String,
    pub request: Value,
    pub reaches_a_network: bool,
    pub takes_a_key: bool,
    pub kind: Transport,
    /// The items of a stream in order; empty for a query and a command.
    pub items: Vec<Value>,
    pub end: ExampleEnd,
}

/// How a run of an example ended.
#[derive(Debug, Clone, PartialEq)]
pub enum ExampleRunEnd {
    Response(Value),
    /// The error in its four fields, as Korea's `CallError` serializes.
    Error(Value),
}

/// What a run of an example gave: the items in order, and the end.
#[derive(Debug, Clone, PartialEq)]
pub struct ExampleRun {
    pub items: Vec<Value>,
    pub end: ExampleRunEnd,
}

impl ExampleRun {
    /// The run that ended with `result`: the response, or the error.
    pub fn new(items: Vec<Value>, result: Result<Value, CallError>) -> Self {
        let end = match result {
            Ok(response) => ExampleRunEnd::Response(response),
            Err(error) => ExampleRunEnd::Error(
                serde_json::to_value(error).expect("an error of a call is JSON"),
            ),
        };

        Self { items, end }
    }
}

/// How a run differs from its example: what was expected, and what came.
pub struct ExampleMismatch(String);

impl fmt::Display for ExampleMismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Shown as it reads, so that `unwrap()` in a test prints the difference.
impl fmt::Debug for ExampleMismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ExampleMismatch {}

impl ExampleCall {
    /// The call's options on the network `network` with the key `key` where the operation
    /// takes them; consent given in advance.
    pub fn options(&self, network: &str, key: &str) -> CallOptions {
        CallOptions {
            operation_id: self.operation_id.clone(),
            request: self.request.clone(),
            network: self.reaches_a_network.then(|| network.to_owned()),
            key: self
                .takes_a_key
                .then(|| KeyLabel::parse(key).expect("the key of the examples has a valid label")),
            cancellation: Cancellation::new(),
            person: PersonAtHost {
                show_who_acts: None,
                consent: Consent::GivenInAdvance,
            },
        }
    }

    /// For a stream without an end: after how many items a run cancels, the items the example
    /// lists; `None` for every other example.
    pub fn cancels_after(&self) -> Option<usize> {
        (self.end == ExampleEnd::Continues).then_some(self.items.len())
    }

    /// Compares what a run gave with what the example says: the items equal in order, and the
    /// end, a response equal, an error equal in `error_type`, `code` and `message` without its
    /// `effects` (the flow adds the effects of the call, which an example does not know), a
    /// stream without an end cancelled. An example of a stream without an end is finite: the
    /// listed items must come first, and a host whose cancel travels between threads may have
    /// had more before it arrived, which the example does not check.
    pub fn check(&self, run: &ExampleRun) -> Result<(), ExampleMismatch> {
        let name = format!("{} {}", self.operation_id, self.name);
        let differ = |what: &str, expected: &dyn fmt::Debug, given: &dyn fmt::Debug| {
            ExampleMismatch(format!(
                "{name}: {what} differ: the example says {expected:?}, the run gave {given:?}"
            ))
        };

        let items_hold = match self.end {
            ExampleEnd::Continues => run.items.starts_with(&self.items),
            _ => run.items == self.items,
        };
        if !items_hold {
            return Err(differ("the items", &self.items, &run.items));
        }

        match (&self.end, &run.end) {
            (ExampleEnd::Response(expected), ExampleRunEnd::Response(given))
                if expected == given =>
            {
                Ok(())
            }
            (ExampleEnd::Error(expected), ExampleRunEnd::Error(given))
                if without_effects(expected) == without_effects(given) =>
            {
                Ok(())
            }
            (ExampleEnd::Continues, ExampleRunEnd::Error(given))
                if given["code"] == "cancelled" =>
            {
                Ok(())
            }
            (expected, given) => Err(differ("the ends", expected, given)),
        }
    }
}

/// An error without its `effects`: what an example can say of it.
fn without_effects(error: &Value) -> Value {
    let mut error = error.clone();
    if let Some(fields) = error.as_object_mut() {
        fields.remove("effects");
    }

    error
}

/// Runs `example` through `flow` on the network `network` with the key `key` where the operation
/// takes them, and compares it ([`ExampleCall::check`]): a query and a command by `call`, a
/// stream by `call_stream`, which for a stream without an end cancels after the listed items.
pub async fn run_example(
    flow: &CallFlow,
    example: &ExampleCall,
    network: &str,
    key: &str,
) -> Result<(), ExampleMismatch> {
    let options = example.options(network, key);
    let mut items = Vec::new();

    let result = if example.kind == Transport::Stream {
        let cancellation = options.cancellation.clone();
        let cancels_after = example.cancels_after();

        flow.call_stream(options, &mut |item| {
            items.push(item);
            if Some(items.len()) == cancels_after {
                cancellation.cancel();
            }
        })
        .await
    } else {
        flow.call(options).await
    };

    example.check(&ExampleRun::new(items, result))
}

/// Every example of `operations`, in their order.
pub fn example_calls(operations: &[MountedOperation]) -> Vec<ExampleCall> {
    operations
        .iter()
        .flat_map(|operation| {
            operation.examples.iter().map(move |example| {
                let data = example.data();
                let end = match (&data.response, &data.error) {
                    _ if data.continues() => ExampleEnd::Continues,
                    (_, Some(error)) => ExampleEnd::Error(error.clone()),
                    (Some(response), None) => ExampleEnd::Response(response.clone()),
                    (None, None) => panic!(
                        "the example `{}` of {} says no response, no error and no end",
                        example.name, operation.operation_id
                    ),
                };

                ExampleCall {
                    operation_id: operation.operation_id.clone(),
                    name: example.name.to_owned(),
                    request: data.request.clone(),
                    reaches_a_network: operation.description.network == NetworkNeed::Required,
                    takes_a_key: operation.description.identity != Identity::None,
                    kind: operation.kind,
                    items: data.items.clone().unwrap_or_default(),
                    end,
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn example(items: &[u32], end: ExampleEnd) -> ExampleCall {
        ExampleCall {
            operation_id: "fixture.stream.count".to_owned(),
            name: "to_three".to_owned(),
            request: json!({}),
            reaches_a_network: false,
            takes_a_key: false,
            kind: Transport::Stream,
            items: items
                .iter()
                .map(|number| json!({"number": number}))
                .collect(),
            end,
        }
    }

    fn error(code: &str, effects: Value) -> Value {
        json!({"error_type": "conflict", "code": code, "message": "stopped", "effects": effects})
    }

    fn run(items: &[u32], end: ExampleRunEnd) -> ExampleRun {
        ExampleRun {
            items: items
                .iter()
                .map(|number| json!({"number": number}))
                .collect(),
            end,
        }
    }

    fn response() -> ExampleEnd {
        ExampleEnd::Response(json!({"count": 3}))
    }

    fn answered() -> ExampleRunEnd {
        ExampleRunEnd::Response(json!({"count": 3}))
    }

    #[test]
    fn a_run_that_gave_the_items_and_the_response_passes() {
        let checked = example(&[1, 2, 3], response()).check(&run(&[1, 2, 3], answered()));

        assert!(checked.is_ok());
    }

    #[test]
    fn missing_extra_and_reordered_items_differ() {
        let wanted = example(&[1, 2, 3], response());

        for items in [&[1, 2][..], &[1, 2, 3, 4], &[1, 3, 2], &[]] {
            let mismatch = wanted.check(&run(items, answered())).unwrap_err();

            assert!(
                mismatch.to_string().contains("the items differ"),
                "{mismatch}"
            );
        }
    }

    #[test]
    fn a_response_that_differs_or_is_an_error_differs() {
        let wanted = example(&[1], response());

        let other = wanted.check(&run(&[1], ExampleRunEnd::Response(json!({"count": 4}))));
        let failed = wanted.check(&run(
            &[1],
            ExampleRunEnd::Error(error("stopped", json!([]))),
        ));

        assert!(other.unwrap_err().to_string().contains("the ends differ"));
        assert!(failed.unwrap_err().to_string().contains("the ends differ"));
    }

    #[test]
    fn an_error_that_differs_only_in_its_effects_passes_and_in_anything_else_differs() {
        let wanted = example(&[1], ExampleEnd::Error(error("stopped", json!([]))));
        let effect = json!([{"kind": "file_written", "path": "a", "bytes": 1}]);

        let with_effects = wanted.check(&run(&[1], ExampleRunEnd::Error(error("stopped", effect))));
        let other_code = wanted.check(&run(&[1], ExampleRunEnd::Error(error("other", json!([])))));
        let answered = wanted.check(&run(&[1], answered()));

        assert!(with_effects.is_ok());
        assert!(other_code.is_err());
        assert!(answered.is_err());
    }

    #[test]
    fn an_error_that_differs_in_its_message_or_kind_differs() {
        let wanted = example(&[], ExampleEnd::Error(error("stopped", json!([]))));
        let mut message = error("stopped", json!([]));
        message["message"] = json!("another");
        let mut kind = error("stopped", json!([]));
        kind["error_type"] = json!("internal");

        assert!(
            wanted
                .check(&run(&[], ExampleRunEnd::Error(message)))
                .is_err()
        );
        assert!(wanted.check(&run(&[], ExampleRunEnd::Error(kind))).is_err());
    }

    #[test]
    fn a_stream_without_an_end_must_give_its_items_and_end_cancelled() {
        let wanted = example(&[1, 2], ExampleEnd::Continues);
        let cancelled = || ExampleRunEnd::Error(error("cancelled", json!([])));

        assert!(wanted.check(&run(&[1, 2], cancelled())).is_ok());
        // A cancel that crossed threads may have let more items by.
        assert!(wanted.check(&run(&[1, 2, 3, 4], cancelled())).is_ok());
        // Too few, the wrong ones, or an end that is no cancel: a stream that did not continue.
        assert!(wanted.check(&run(&[1], cancelled())).is_err());
        assert!(wanted.check(&run(&[2, 1], cancelled())).is_err());
        assert!(wanted.check(&run(&[1, 2], answered())).is_err());
        let failed = ExampleRunEnd::Error(error("stopped", json!([])));
        assert!(wanted.check(&run(&[1, 2], failed)).is_err());
    }

    #[test]
    fn a_stream_without_an_end_cancels_after_its_last_listed_item_and_others_never() {
        assert_eq!(
            example(&[1, 2], ExampleEnd::Continues).cancels_after(),
            Some(2)
        );
        assert_eq!(example(&[1, 2], response()).cancels_after(), None);
    }
}
