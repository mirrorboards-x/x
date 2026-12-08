//! The call context an operation and the composed chain port receive (x-spec, "Kontekst
//! wywołania"). Only the call flow builds it (decision X-14).

use std::cell::RefCell;
use std::future::Future;

use korea_core::neutral::{CallAttachments, WithCallAttachments};
use serde_json::Value;

use crate::Failure;
use crate::actor::Actor;
use crate::cancellation::Cancellation;
use crate::effect::Effect;
use crate::failures::{KEY_REQUIRED, NETWORK_REQUIRED};
use crate::network::Network;

/// What the call flow gives a call.
pub struct CallContextOptions {
    /// The network the call talks to; `None` for an operation that never reaches one.
    pub network: Option<Network>,
    /// The acting key; `None` for an operation that acts with no key.
    pub actor: Option<Actor>,
    pub cancellation: Cancellation,
}

/// Where the call talks, who acts, the call's signal and the effects reported so far. One
/// context serves one call on one thread: an operation runs on one thread on every host.
pub struct CallContext {
    network: Option<Network>,
    actor: Option<Actor>,
    cancellation: Cancellation,
    effects: RefCell<Vec<Effect>>,
    /// Korea's registry decodes the request through it; `x` brings no files or secrets yet.
    attachments: CallAttachments,
}

impl CallContext {
    pub fn new(options: CallContextOptions) -> Self {
        Self {
            network: options.network,
            actor: options.actor,
            cancellation: options.cancellation,
            effects: RefCell::new(Vec::new()),
            attachments: CallAttachments::default(),
        }
    }

    pub fn network(&self) -> Option<&Network> {
        self.network.as_ref()
    }

    /// The network, for a port call that needs one. The flow refuses an operation that needs a
    /// network before calling it; this refusal guards a port called without one anyway.
    pub fn required_network(&self) -> Result<&Network, Failure> {
        self.network.as_ref().ok_or_else(|| {
            NETWORK_REQUIRED.failure("this call reaches a network, and none was named")
        })
    }

    pub fn actor(&self) -> Option<&Actor> {
        self.actor.as_ref()
    }

    /// The acting key, for a port call that signs. The flow refuses an operation that needs a
    /// key before calling it; this refusal guards a port called without one anyway.
    pub fn required_actor(&self) -> Result<&Actor, Failure> {
        self.actor
            .as_ref()
            .ok_or_else(|| KEY_REQUIRED.failure("this call acts with a key, and none was named"))
    }

    pub fn cancellation(&self) -> &Cancellation {
        &self.cancellation
    }

    /// Waits for `waiting` unless the caller cancels first; then ends with `cancelled`.
    pub async fn until_cancelled<T>(
        &self,
        waiting: impl Future<Output = Result<T, Failure>>,
    ) -> Result<T, Failure> {
        self.cancellation.until_cancelled(waiting).await
    }

    /// Called by a port right after a changing call that changed or may have changed something.
    pub fn report_effect(&self, effect: Effect) {
        self.effects.borrow_mut().push(effect);
    }

    /// The effects reported so far, in order.
    pub fn effects(&self) -> Vec<Effect> {
        self.effects.borrow().clone()
    }

    /// The effects as the error's `effects` writes them.
    pub fn effects_as_json(&self) -> Vec<Value> {
        self.effects.borrow().iter().map(Effect::to_json).collect()
    }
}

impl WithCallAttachments for CallContext {
    fn attachments(&self) -> &CallAttachments {
        &self.attachments
    }
}
