//! The engine of the browser on the substitute ports of the world of the examples, natively and
//! as WASM from this one source: `bin/test-scenarios.sh hosts/x-host-browser engine`.
//!
//! - every example of the browser's routers gives its response through the engine;
//! - a command without a key the browser holds ends with `key_not_found`, before signing;
//! - a running call ends with `cancelled` at its cancel, and its id is taken while it runs.

use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use futures::future::{join, pending};
use serde_json::{Value, json};
use x_core::{CallContext, Failure, SafeInteger};
use x_engine::protocol::{Call, CallMessage};
use x_flow::example_calls;
use x_host_browser::BrowserEngine;
use x_ports::network::{HttpAnswer, HttpCommand, HttpRead, Network, NetworkRead};
use x_ports::port_set::SimplePorts;
use x_ports::signer::NoSigner;
use x_ports_substitute::ExampleWorld;
use x_scenario::scenario;

fn engine_on(world: &ExampleWorld) -> BrowserEngine {
    BrowserEngine::on_ports(world.simple_ports(), world.networks())
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[scenario]
async fn every_example_gives_its_response_through_the_engine() {
    let operations = engine_on(&ExampleWorld::new()).engine().flow().operations();

    for (number, example) in example_calls(&operations).iter().enumerate() {
        let world = ExampleWorld::new();
        let engine = engine_on(&world);
        let id = SafeInteger::try_from(number as u64).unwrap();
        let call = Call::of_example(example, id, ExampleWorld::NETWORK, ExampleWorld::KEY);

        let reply = json_of(&engine.engine().call(&CallMessage { call }.to_json()).await);

        let name = format!("{} {}", example.operation_id, example.name);
        assert_eq!(reply["id"], json!(number), "{name}");
        assert_eq!(reply["result"], example.response, "{name}: {reply}");
    }
}

#[scenario]
async fn a_command_with_a_key_the_browser_does_not_hold_ends_before_signing() {
    let world = ExampleWorld::new();
    let simple = SimplePorts {
        signer: Rc::new(NoSigner),
        ..world.simple_ports()
    };
    let engine = BrowserEngine::on_ports(simple, world.networks());
    let message = json!({"call": {
        "id": 1,
        "operation": "identity.command.create",
        "network": "localnet",
        "key": "alice",
        "consent": "given",
        "request": {"name": "team"}
    }});

    let reply = json_of(&engine.engine().call(&message.to_string()).await);

    assert_eq!(reply["error"]["code"], "key_not_found", "{reply}");
    assert_eq!(reply["error"]["effects"], json!([]));
    assert!(world.network.calls().is_empty(), "nothing reached the node");
}

/// A network that never answers: a call on it waits until it is cancelled.
struct SilentNetwork;

#[async_trait(?Send)]
impl NetworkRead for SilentNetwork {
    async fn read(&self, _request: HttpRead) -> Result<HttpAnswer, Failure> {
        pending().await
    }

    async fn pause(&self, _duration: Duration) {
        pending().await
    }
}

#[async_trait(?Send)]
impl Network for SilentNetwork {
    async fn command(
        &self,
        _context: &CallContext,
        _request: HttpCommand,
    ) -> Result<HttpAnswer, Failure> {
        pending().await
    }
}

fn silent_engine() -> BrowserEngine {
    let world = ExampleWorld::new();
    let simple = SimplePorts {
        network: Rc::new(SilentNetwork),
        ..world.simple_ports()
    };

    BrowserEngine::on_ports(simple, world.networks())
}

fn status_call(id: u64) -> String {
    json!({"call": {
        "id": id,
        "operation": "chain.query.status",
        "network": "localnet",
        "key": null,
        "consent": "none",
        "request": {}
    }})
    .to_string()
}

#[scenario]
async fn a_running_call_ends_with_cancelled_at_its_cancel() {
    let engine = silent_engine();
    let engine = engine.engine();

    let (reply, cancel_reply) = join(engine.call(&status_call(3)), async {
        engine.cancel("{\"cancel\": {\"id\": 3}}")
    })
    .await;

    let reply = json_of(&reply);
    assert_eq!(cancel_reply, None);
    assert_eq!(reply["id"], 3);
    assert_eq!(reply["error"]["code"], "cancelled", "{reply}");
    assert_eq!(reply["error"]["error_type"], "cancelled");
}

#[scenario]
async fn the_id_of_a_running_call_is_taken() {
    let engine = silent_engine();
    let engine = engine.engine();

    let (first, second) = join(engine.call(&status_call(4)), async {
        let second = engine.call(&status_call(4)).await;
        engine.cancel("{\"cancel\": {\"id\": 4}}");
        second
    })
    .await;

    let (first, second) = (json_of(&first), json_of(&second));
    assert_eq!(second["id"], 4);
    assert_eq!(second["error"]["code"], "call_id_in_use", "{second}");
    assert_eq!(first["error"]["code"], "cancelled", "{first}");

    // Once the call ended, its id is free again.
    let (again, _) = join(engine.call(&status_call(4)), async {
        engine.cancel("{\"cancel\": {\"id\": 4}}")
    })
    .await;
    assert_eq!(json_of(&again)["error"]["code"], "cancelled");
}
