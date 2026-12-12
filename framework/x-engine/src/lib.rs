//! The engine of `x` in a browser and in a Flutter app (x-spec, "Silnik przeglądarki i
//! Fluttera", decision X-23): the one call flow on the host's ports, on one thread, behind a
//! protocol of JSON messages. The browser host wraps it in wasm-bindgen, the Flutter host in an
//! async Rust function; neither adds anything to a call.
//!
//! A host builds the [`CallFlow`](x_flow::CallFlow) once, from its simple ports, the networks
//! its page or app gives at the start ([`networks_of_json`]) and the routers it mounts, and makes
//! an [`Engine`] of it. Then every message goes in as text and every reply comes out as text:
//!
//! ```json
//! → {"call": {"id": 7, "operation": "identity.query.show", "network": "localnet",
//!             "key": null, "consent": "given", "request": {"name": "acme"}}}
//! ← {"id": 7, "result": {…}}
//! ← {"id": 7, "error": {"error_type": "not_found", "code": "identity_not_found", …}}
//! → {"cancel": {"id": 7}}
//! ```
//!
//! A call of a stream (decision X-33) gets one more kind of message, before its one reply: an
//! item for each item the stream gives, in order.
//!
//! ```json
//! ← {"id": 7, "item": {…}}
//! ← {"id": 7, "item": {…}}
//! ← {"id": 7, "result": {…}}
//! ```
//!
//! | Message | Field | Meaning |
//! |---------|-------|---------|
//! | `call` | `id` | the caller's number of the call, within ±(2^53 − 1); one running call per id |
//! | | `operation` | the operation's id in the contract, e.g. `chain.query.status` |
//! | | `network` | the network's name, or `null` for an operation that reaches none |
//! | | `key` | the acting key's label, or `null` |
//! | | `consent` | `given` (consent in advance) or `none` (nobody to ask) |
//! | | `request` | the request as JSON |
//! | `cancel` | `id` | the running call to cancel; a call that already ended is no error |
//!
//! Every field is required; `null` is written, never left out. A `call` gets exactly one reply:
//! `result` with the response, or `error` with Korea's error and the effects that happened
//! ([`CallError`](korea_core::neutral::CallError), decision X-16); the response of a stream is
//! the answer that ends it, and its error ends it with the effects so far. The `item` messages
//! of a stream's call ([`protocol::ItemReply`]) are not replies: [`Engine::call`] hands each to
//! the function its host gives, and the future gives the one reply. A `cancel` gets none. A
//! message the engine cannot read gets an `error` reply with `message_invalid`, and with `id`
//! `null` when even the id cannot be read.
//!
//! The engine never asks a person: consent comes in the call, and a page or an app that shows a
//! plan calls the plan itself, as an ordinary query.

#![forbid(unsafe_code)]

mod engine;
pub mod failures;
mod networks;
pub mod protocol;

pub use engine::Engine;
pub use networks::networks_of_json;
