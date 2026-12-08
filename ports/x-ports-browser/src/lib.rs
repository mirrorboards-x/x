//! The simple ports of a browser (x-spec, chapter "Porty"): [`BrowserNetwork`], the network over
//! `fetch`, and [`BrowserClock`], the clock over `Date.now` and `performance.now`. Both pass the
//! conformance suites of their ports in headless Chrome (decision X-18).
//!
//! They reach the browser only through its global scope, never through `window`, so they run
//! in a page's window, in a worker and under Node. The browser has no signer yet: its host uses
//! [`NoSigner`](x_ports::signer::NoSigner) until the vault comes.

#![forbid(unsafe_code)]

mod clock;
mod network;

pub use clock::BrowserClock;
pub use network::{BrowserNetwork, BrowserNetworkOptions, READ_ATTEMPTS};
