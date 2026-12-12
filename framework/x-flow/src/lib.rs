//! The call flow of `x`: the one way an operation is called, the same on every host (decision
//! X-14). A host never calls an operation itself.
//!
//! A host builds the flow once, from the simple ports it implements, the networks it knows and
//! the routers it mounts, one line per router:
//!
//! ```ignore
//! let flow = CallFlow::new(simple_ports, networks).mount::<XIdentityRouter>();
//! ```
//!
//! It asks what is mounted ([`CallFlow::operations`], [`CallFlow::contracts`]) to build its
//! command line, checks that the routers hold together ([`CallFlow::with_checked_mounts`]), and
//! calls with [`CallFlow::call`], or [`CallFlow::call_stream`] for a stream: the response, or
//! Korea's [`CallError`](korea_core::neutral::CallError) with the effects that already happened.
//!
//! | Step | What the flow does |
//! |------|--------------------|
//! | 1. Operation | finds it among the mounted routers and checks the request, its fields that name keys first (`key_label_invalid`) |
//! | 2. Network | `network_required` without one, `network_unknown` for a name the host does not know, `network_not_taken` when the operation reaches none |
//! | 3. Keys | `key_required` without one, `key_not_taken` when the operation takes none; the signer resolves the acting key and every key a field of the request of the type `KeyLabel` names (`key_not_found`), and a key whose listing excludes the network's chain is `key_for_another_chain` |
//! | 4. Context and ports | builds the [`CallContext`](x_core::CallContext) with the keys, the cancellation and the sink of effects, derives the ports of the call from the host's, bound to its network and to that context ([`CallPorts`](x_ports::port_set::CallPorts)), holds the call's life until the call returns, and shows who acts |
//! | 5. Plan | for a command or a stream that changes, whose plan needs consent: the plan, then the person, or `consent_required` |
//! | 6. Call | the operation through Korea's registry, a query or a stream that reads on the call's reading ports, a command or a stream that changes on its full ones; a stream is read to its end |
//! | 7. Result | the response, or the error with the effects the ports reported; the call ends, and its ports refuse every operation from then on (`call_ended`) |
//!
//! Operation futures are not `Send`: an operation runs on one thread on every host.

#![forbid(unsafe_code)]

mod examples;
pub mod failures;
mod flow;
mod mounted;
mod person;
mod who_acts;

pub use examples::{
    ExampleCall, ExampleEnd, ExampleMismatch, ExampleRun, ExampleRunEnd, example_calls, run_example,
};
pub use flow::{CallFlow, CallOptions};
pub use mounted::{ChangePlan, MountedOperation, RouterContract};
pub use person::{
    AskConsent, Consent, ConsentAnswer, ConsentFuture, ConsentQuestion, PersonAtHost,
};
pub use who_acts::{ShowWhoActs, WhoActs};
