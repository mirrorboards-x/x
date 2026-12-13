//! The test server's control, for a network port whose test cannot hold the server in its own
//! process: a browser's. The server ([`crate::test_server`], the program `x-ports-test-server`)
//! answers three control paths beside its endpoints, and [`TestServerControl`] asks them through
//! a reading network port, so it runs on every target.
//!
//! | Call | Answer |
//! |------|--------|
//! | `POST /control/endpoints` with a [`TestEndpoint`] as JSON | the new endpoint's address, as text |
//! | `GET /control/received/<endpoint path>` | the [`ReceivedCall`]s of the endpoint, as JSON |
//! | `GET /control/unreachable` | an address nothing listens on, as text |

use std::rc::Rc;

use x_ports::network::{HttpMethod, HttpRead, NetworkRead};

use crate::network::{ReceivedCall, TestEndpoint};

/// The path of a new endpoint.
pub const ENDPOINTS_PATH: &str = "/control/endpoints";

/// The path the calls of an endpoint are read under, its own path after it.
pub const RECEIVED_PATH: &str = "/control/received";

/// The path of an address nothing listens on.
pub const UNREACHABLE_PATH: &str = "/control/unreachable";

/// The control of a test server at `address`, through `network`.
pub struct TestServerControl {
    address: String,
    network: Rc<dyn NetworkRead>,
}

impl TestServerControl {
    /// The control of the server at `address`, e.g. `http://127.0.0.1:50123`.
    pub fn new(address: impl Into<String>, network: Rc<dyn NetworkRead>) -> Self {
        Self {
            address: address.into(),
            network,
        }
    }

    /// The address of a new endpoint that behaves as `endpoint`.
    pub async fn endpoint(&self, endpoint: &TestEndpoint) -> String {
        let body = serde_json::to_vec(endpoint).expect("an endpoint is JSON");

        self.text_of(HttpMethod::Post, ENDPOINTS_PATH, body).await
    }

    /// The calls the endpoint at `address` received.
    pub async fn received(&self, address: &str) -> Vec<ReceivedCall> {
        let path = address.strip_prefix(&self.address).unwrap_or(address);
        let answer = self
            .text_of(
                HttpMethod::Get,
                &format!("{RECEIVED_PATH}{path}"),
                Vec::new(),
            )
            .await;

        serde_json::from_str(&answer).expect("the test server lists the calls as JSON")
    }

    /// An address nothing listens on.
    pub async fn unreachable_address(&self) -> String {
        self.text_of(HttpMethod::Get, UNREACHABLE_PATH, Vec::new())
            .await
    }

    async fn text_of(&self, method: HttpMethod, path: &str, body: Vec<u8>) -> String {
        let request = HttpRead {
            method,
            address: format!("{}{path}", self.address),
            content_type: "application/json".to_owned(),
            headers: Vec::new(),
            body,
            tls_roots: None,
        };

        let answer =
            self.network.read(request).await.unwrap_or_else(|failure| {
                panic!("the test server's control is reachable: {failure}")
            });
        assert_eq!(
            answer.status, 200,
            "the test server's control answered {path} with {}",
            answer.status
        );

        String::from_utf8(answer.body).expect("the test server answers its control in UTF-8")
    }
}
