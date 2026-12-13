//! The browser host of `x` (x-spec, "Silnik przeglądarki i Fluttera", decision X-23): the
//! engine of [`x_engine`] on the browser's ports, as a WASM module a page or Node loads.
//!
//! ```js
//! const engine = new Engine(JSON.stringify(networks));
//! const reply = JSON.parse(await engine.call(JSON.stringify({call: {id: 1, …}})));
//! engine.cancel(JSON.stringify({cancel: {id: 1}}));
//! // A call of a stream: the function gets the text of each `item` message as it comes, and the
//! // promise still resolves with the reply's text, `result` or `error`, once the stream ends.
//! const ended = await engine.call(JSON.stringify({call: {id: 2, …}}), (item) => show(item));
//! ```
//!
//! [`BrowserEngine`] (`Engine` in JavaScript) builds the browser's network, clock and
//! randomness, the refusal `port_unavailable` in the place of the files port until a page gives
//! it file handles (decisions X-34 and O-9), the signer that holds no key (the vault comes later)
//! and the networks the page gives, mounts the routers of [`with_the_browsers_routers`] and hands
//! every message to the engine as it is. It runs on the event loop of the window or worker that
//! loaded it; nothing in it blocks.

#![forbid(unsafe_code)]

use std::rc::Rc;
use std::sync::Arc;

use wasm_bindgen::prelude::*;
use x_core::{Failure, Network};
use x_engine::{Engine, networks_of_json};
use x_flow::CallFlow;
use x_ports::connection::unavailable_connection::UnavailableConnection;
use x_ports::files::unavailable_files::UnavailableFiles;
use x_ports::network::failures::TLS_ROOTS_UNSUPPORTED;
use x_ports::port_set::SimplePorts;
use x_ports::signer::NoSigner;
use x_ports_browser::{BrowserClock, BrowserNetwork, BrowserNetworkOptions, BrowserRandomness};
use x_router_account::XAccountRouter;
use x_router_chain::XChainRouter;
use x_router_grant::XGrantRouter;
use x_router_identity::XIdentityRouter;
use x_router_key::XKeyRouter;
use x_router_s3::XS3Router;
use x_router_s3::key_check::S3KeyCheck;
use x_router_service::XServiceRouter;

/// The networks of `text`, a JSON array of network descriptions, as the browser takes them:
/// checked whole like the engine's, and without `tls_roots`, because the browser owns TLS and
/// adds no roots (decision X-10); a network with them is `tls_roots_unsupported`.
pub fn browsers_networks(text: &str) -> Result<Vec<Network>, Failure> {
    let networks = networks_of_json(text)?;

    if let Some(rooted) = networks.iter().find(|network| network.tls_roots.is_some()) {
        return Err(TLS_ROOTS_UNSUPPORTED.failure(format!(
            "the network `{}` has `tls_roots`, and the browser owns TLS",
            rooted.name
        )));
    }

    Ok(networks)
}

/// `flow` with the routers of the browser, one line each: the terminal's. None of them needs a
/// signer to be mounted; a command that acts with a key ends with `key_not_found` until the
/// browser has a vault.
pub fn with_the_browsers_routers(flow: CallFlow) -> CallFlow {
    flow.with_key_check(Rc::new(S3KeyCheck))
        .mount::<XChainRouter>()
        .mount::<XKeyRouter>()
        .mount::<XAccountRouter>()
        .mount::<XIdentityRouter>()
        .mount::<XServiceRouter>()
        .mount::<XGrantRouter>()
        .mount::<XS3Router>()
}

/// The engine of a page: `Engine` in JavaScript.
#[wasm_bindgen(js_name = Engine)]
pub struct BrowserEngine {
    engine: Engine,
}

impl BrowserEngine {
    /// The engine of the browser's routers on `simple` ports and `networks`: what the page's
    /// constructor builds on the browser's ports, and a test on substitute ones.
    pub fn on_ports(simple: SimplePorts, networks: Vec<Network>) -> Self {
        Self::on_flow(with_the_browsers_routers(CallFlow::new(simple, networks)))
    }

    /// The engine of the call flow `flow`, which holds the routers: what a test mounts more
    /// routers with, e.g. the test router of the streams; the page's constructor builds on
    /// [`BrowserEngine::on_ports`].
    pub fn on_flow(flow: CallFlow) -> Self {
        Self {
            engine: Engine::new(flow),
        }
    }

    /// The engine itself, for a test that awaits a reply without a promise.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }
}

#[wasm_bindgen(js_class = Engine)]
impl BrowserEngine {
    /// The engine on the browser's ports and the networks of `networks`, a JSON array of network
    /// descriptions (`new Engine(networks)`); throws when one is wrong.
    #[wasm_bindgen(constructor)]
    pub fn new(networks: &str) -> Result<BrowserEngine, JsError> {
        let networks =
            browsers_networks(networks).map_err(|failure| JsError::new(&failure.to_string()))?;
        let simple = SimplePorts {
            network: Rc::new(BrowserNetwork::new(BrowserNetworkOptions::default())),
            clock: Arc::new(BrowserClock::new()),
            files: Rc::new(UnavailableFiles::new("browser")),
            connection: Rc::new(UnavailableConnection::new("browser")),
            randomness: Arc::new(BrowserRandomness::new()),
            signer: Rc::new(NoSigner),
        };

        Ok(Self::on_ports(simple, networks))
    }

    /// Runs the `call` message `message`; the promise resolves with the reply's text when the
    /// call ends, and never rejects. The call is running once this returns, so a `cancel` right
    /// after it reaches it.
    ///
    /// `on_item` is a function or `undefined`. A call of a stream calls the function with the
    /// text of each `item` message, in order, before the promise resolves; without a function
    /// the items are dropped. What a function that throws does to the call is its own: the
    /// exception is not the call's, and the call goes on.
    pub fn call(&self, message: &str, on_item: Option<js_sys::Function>) -> js_sys::Promise {
        let reply = self.engine.call(message, move |item: String| {
            if let Some(on_item) = &on_item {
                // A function of the page that throws is the page's problem, not the stream's.
                let _ = on_item.call1(&JsValue::NULL, &JsValue::from_str(&item));
            }
        });

        wasm_bindgen_futures::future_to_promise(async move { Ok(JsValue::from_str(&reply.await)) })
    }

    /// Cancels the call the `cancel` message `message` names; returns a reply only for a message
    /// the engine cannot read.
    pub fn cancel(&self, message: &str) -> Option<String> {
        self.engine.cancel(message)
    }
}
