//! The Flutter host of `x` (x-spec, "Silnik przeglądarki i Fluttera", decision X-23): the
//! engine of [`x_engine`] in the app's process, on the system's ports.
//!
//! ```ignore
//! let engine = FlutterEngine::start(&networks_json, vault_connector)?;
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
//! randomness and on the signer of the app's vault, which it reaches over the memory link of the
//! connector the app gives (decision X-63): [`vault_signer`] lists the vault's keys, asks it to
//! approve and opens an owner bucket's keys. The crate takes the vault's protocol client and no
//! other crate of the vault (R-24), and has no native library of its own: the app's one library
//! takes it by path. It adds nothing to a call.

#![forbid(unsafe_code)]

mod engine;
mod vault;

pub use engine::{BuildEngineFlow, BuildEnginePorts, EnginePorts, FlutterEngine};
pub use vault::vault_signer;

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
/// signer to be mounted; a command that acts with a key asks the signer of the flow's ports.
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
