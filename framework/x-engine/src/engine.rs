//! The engine: the call flow behind the protocol's messages, and the calls running now by their
//! ids, so a `cancel` reaches one. One engine lives on one thread; its calls run concurrently on
//! that thread, each a future of its own.

use std::cell::RefCell;
use std::collections::BTreeMap;

use korea_core::neutral::CallError;
use x_core::{Cancellation, KeyLabel, SafeInteger};
use x_flow::{CallFlow, CallOptions, Consent, PersonAtHost};

use crate::failures::{CALL_ID_IN_USE, MESSAGE_INVALID};
use crate::protocol::{Call, CallMessage, CancelMessage, ConsentInCall, Outcome, Reply};

/// The engine of a browser or a Flutter app.
pub struct Engine {
    flow: CallFlow,
    running: RefCell<BTreeMap<SafeInteger, Cancellation>>,
}

impl Engine {
    /// The engine on `flow`: the host's ports, the networks of its page or app and its routers.
    pub fn new(flow: CallFlow) -> Self {
        Self {
            flow,
            running: RefCell::new(BTreeMap::new()),
        }
    }

    /// The flow the engine calls through, for what it mounts and the networks it knows.
    pub fn flow(&self) -> &CallFlow {
        &self.flow
    }

    /// Runs the `call` message `message` and gives its reply once the call ends.
    pub async fn call(&self, message: &str) -> String {
        let reply = match CallMessage::read(message) {
            Ok(call) => self.run(call).await,
            Err(refusal) => refusal,
        };

        reply.to_json()
    }

    /// Cancels the call the `cancel` message `message` names. A call that already ended, or
    /// never ran, is no error. Gives a reply only for a message it cannot read.
    pub fn cancel(&self, message: &str) -> Option<String> {
        let cancel = match CancelMessage::read(message) {
            Ok(cancel) => cancel,
            Err(refusal) => return Some(refusal.to_json()),
        };

        if let Some(cancellation) = self.running.borrow().get(&cancel.id) {
            cancellation.cancel();
        }

        None
    }

    async fn run(&self, call: Call) -> Reply {
        let id = call.id;
        let outcome = match self.start(id) {
            Ok(running) => {
                let outcome = self.call_flow(call, running.cancellation.clone()).await;
                drop(running);
                outcome
            }
            Err(refusal) => Err(refusal),
        };

        Reply {
            id: Some(id),
            outcome: match outcome {
                Ok(response) => Outcome::Result(response),
                Err(error) => Outcome::Error(error),
            },
        }
    }

    /// Registers the call `id` as running until the returned guard is dropped.
    fn start(&self, id: SafeInteger) -> Result<RunningCall<'_>, CallError> {
        let mut running = self.running.borrow_mut();
        if running.contains_key(&id) {
            return Err(CALL_ID_IN_USE
                .failure(format!(
                    "the call {id} is running; give this call another id"
                ))
                .into());
        }

        let cancellation = Cancellation::new();
        running.insert(id, cancellation.clone());

        Ok(RunningCall {
            engine: self,
            id,
            cancellation,
        })
    }

    async fn call_flow(
        &self,
        call: Call,
        cancellation: Cancellation,
    ) -> Result<serde_json::Value, CallError> {
        let key = call
            .key
            .as_deref()
            .map(KeyLabel::parse)
            .transpose()
            .map_err(|problem| MESSAGE_INVALID.failure(format!("the call's key: {problem}")))?;
        let consent = match call.consent {
            ConsentInCall::Given => Consent::GivenInAdvance,
            ConsentInCall::None => Consent::NobodyToAsk,
        };

        let options = CallOptions {
            operation_id: call.operation,
            request: call.request,
            network: call.network,
            key,
            cancellation,
            person: PersonAtHost {
                show_who_acts: None,
                consent,
            },
        };

        self.flow.call(options).await
    }
}

/// A call in the engine's list of running calls, taken off the list when it ends or is dropped.
struct RunningCall<'a> {
    engine: &'a Engine,
    id: SafeInteger,
    cancellation: Cancellation,
}

impl Drop for RunningCall<'_> {
    fn drop(&mut self) {
        self.engine.running.borrow_mut().remove(&self.id);
    }
}
