//! The Flutter host of `x` (x-spec, "Silnik przeglądarki i Fluttera", decision X-23): the
//! engine of [`x_engine`] in the app's process, on the system's ports.
//!
//! ```ignore
//! let engine = FlutterEngine::start(&networks_json)?;
//! let reply = engine.call(call_message, items).await;
//! engine.cancel(cancel_message).await;
//! engine.stop();
//! ```
//!
//! `items` is the sending end of a channel (`futures::channel::mpsc::unbounded()`): a call of a
//! stream sends the text of each `item` message on it, in order, before its future gives the
//! reply.
//!
//! [`FlutterEngine`] runs the engine on a thread of its own with a current-thread runtime,
//! because an operation is not `Send`, and hands it each message over a channel; its futures
//! are `Send`, so a bridge of flutter_rust_bridge can await them on its own threads. The engine
//! mounts the routers of [`with_the_apps_routers`] on the system's network, clock, files and
//! randomness and the signer that holds no key (the vault comes later), and adds nothing to a call.

#![forbid(unsafe_code)]

mod engine;

pub use engine::{BuildEngineFlow, BuildEnginePorts, EnginePorts, FlutterEngine};

use std::rc::Rc;

use x_flow::CallFlow;
use x_router_account::XAccountRouter;
use x_router_chain::XChainRouter;
use x_router_grant::XGrantRouter;
use x_router_identity::XIdentityRouter;
use x_router_key::XKeyRouter;
use x_router_s3::XS3Router;
use x_router_s3::key_check::S3KeyCheck;
use x_router_service::XServiceRouter;

/// `flow` with the routers of the app, one line each: the terminal's. None of them needs a
/// signer to be mounted; a command that acts with a key ends with `key_not_found` until the app
/// has a vault.
pub fn with_the_apps_routers(flow: CallFlow) -> CallFlow {
    flow.with_key_check(Rc::new(S3KeyCheck))
        .mount::<XChainRouter>()
        .mount::<XKeyRouter>()
        .mount::<XAccountRouter>()
        .mount::<XIdentityRouter>()
        .mount::<XServiceRouter>()
        .mount::<XGrantRouter>()
        .mount::<XS3Router>()
}
