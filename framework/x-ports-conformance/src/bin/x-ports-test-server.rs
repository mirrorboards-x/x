//! The test server of the network's suite as a program of its own, for a browser's test, which
//! cannot start it in its process: it writes the server's address as the first line of standard
//! output and serves until it is stopped. `bin/test-browser-conformance.sh` starts and stops it.
//!
//! Like [`x_ports_conformance::test_server`], it touches the computer, natively only, so the
//! lists of decision X-8 are lifted here.
#![allow(clippy::disallowed_macros, clippy::disallowed_methods)]

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use std::io::Write as _;

    let server = x_ports_conformance::test_server::TestServer::start();

    let mut out = std::io::stdout();
    writeln!(out, "{}", server.address()).expect("the address is written");
    out.flush().expect("the address is written");

    loop {
        std::thread::park();
    }
}

/// The server listens on a socket, which a browser has not: in WASM this program does nothing.
#[cfg(target_arch = "wasm32")]
fn main() {}
