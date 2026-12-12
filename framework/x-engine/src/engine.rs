//! The engine: the call flow behind the protocol's messages, and the calls running now by their
//! ids, so a `cancel` reaches one. One engine lives on one thread; its calls run concurrently on
//! that thread, each a future of its own.
//!
//! A call counts as running from the moment it is handed to the engine, before its future is
//! first polled: a `cancel` sent right after a `call` always reaches it, whenever the host's
//! executor gets to the call.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::rc::Rc;

use korea_core::neutral::CallError;
use korea_core::routing::Transport;
use serde_json::Value;
use x_core::failures::KEY_LABEL_INVALID;
use x_core::{Cancellation, KeyLabel, SafeInteger};
use x_flow::{CallFlow, CallOptions, Consent, PersonAtHost};

use crate::failures::CALL_ID_IN_USE;
use crate::protocol::{Call, CallMessage, CancelMessage, ConsentInCall, ItemReply, Outcome, Reply};

/// The calls running now, by their ids.
type RunningCalls = Rc<RefCell<BTreeMap<SafeInteger, Cancellation>>>;

/// The engine of a browser or a Flutter app.
pub struct Engine {
    flow: Rc<CallFlow>,
    running: RunningCalls,
}

impl Engine {
    /// The engine on `flow`: the host's ports, the networks of its page or app and its routers.
    ///
    /// # Panics
    ///
    /// When the routers of the flow do not hold together ([`CallFlow::check_mounts`]).
    pub fn new(flow: CallFlow) -> Self {
        Self {
            flow: Rc::new(flow.with_checked_mounts()),
            running: Rc::default(),
        }
    }

    /// The flow the engine calls through, for what it mounts and the networks it knows.
    pub fn flow(&self) -> &CallFlow {
        &self.flow
    }

    /// Takes the `call` message `message` now and gives the future of its reply, which runs the
    /// call; the future owns what it needs, so a host may hand it to any task of the engine's
    /// thread.
    ///
    /// A call of a stream hands each item to `on_item` as the text of an
    /// [`ItemReply`] message, in the order the stream gives them and before the future gives its
    /// reply, `result` or `error`; a call of anything else never calls it. The host's mechanism
    /// of a stream is what `on_item` does: the browser calls a function of the page, Flutter
    /// sends on a channel.
    pub fn call(
        &self,
        message: &str,
        on_item: impl FnMut(String) + 'static,
    ) -> impl Future<Output = String> + 'static {
        let started = CallMessage::read(message).and_then(|call| {
            let running = self.start(call.id).map_err(|refusal| Reply {
                id: Some(call.id),
                outcome: Outcome::Error(refusal),
            })?;

            Ok((call, running))
        });
        let flow = self.flow.clone();

        async move {
            let reply = match started {
                Ok((call, running)) => {
                    let id = call.id;
                    let outcome =
                        call_flow(&flow, call, running.cancellation.clone(), on_item).await;
                    drop(running);

                    Reply {
                        id: Some(id),
                        outcome: match outcome {
                            Ok(response) => Outcome::Result(response),
                            Err(error) => Outcome::Error(error),
                        },
                    }
                }
                Err(refusal) => refusal,
            };

            reply.to_json()
        }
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

    /// Cancels every running call, for a host that stops its engine: each ends with
    /// `cancelled` at its next wait.
    pub fn cancel_all(&self) {
        for cancellation in self.running.borrow().values() {
            cancellation.cancel();
        }
    }

    /// Registers the call `id` as running until the returned guard is dropped.
    fn start(&self, id: SafeInteger) -> Result<RunningCall, CallError> {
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
            running: self.running.clone(),
            id,
            cancellation,
        })
    }
}

/// The call through the flow, with the consent it brings and nobody to show who acts: a stream
/// by `call_stream`, with each item as an [`ItemReply`] for `on_item`, any other operation by
/// `call`.
async fn call_flow(
    flow: &CallFlow,
    call: Call,
    cancellation: Cancellation,
    mut on_item: impl FnMut(String),
) -> Result<Value, CallError> {
    let key = call
        .key
        .as_deref()
        .map(KeyLabel::parse)
        .transpose()
        .map_err(|problem| KEY_LABEL_INVALID.failure(format!("the call's key: {problem}")))?;
    let consent = match call.consent {
        ConsentInCall::Given => Consent::GivenInAdvance,
        ConsentInCall::None => Consent::NobodyToAsk,
    };

    let id = call.id;
    let is_a_stream = flow
        .operation(&call.operation)
        .is_some_and(|operation| operation.kind == Transport::Stream);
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

    if is_a_stream {
        flow.call_stream(options, &mut |item| {
            on_item(ItemReply { id, item }.to_json());
        })
        .await
    } else {
        flow.call(options).await
    }
}

/// A call in the engine's list of running calls, taken off the list when it ends or its future
/// is dropped.
struct RunningCall {
    running: RunningCalls,
    id: SafeInteger,
    cancellation: Cancellation,
}

impl Drop for RunningCall {
    fn drop(&mut self) {
        self.running.borrow_mut().remove(&self.id);
    }
}
