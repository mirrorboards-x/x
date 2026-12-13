//! The engine of the browser on the substitute ports of the world of the examples, natively and
//! as WASM from this one source: `bin/test-scenarios.sh hosts/x-host-browser engine`.
//!
//! - every example of the browser's routers and of the test router of the streams gives its
//!   items and its end through the engine, the items as `item` messages before the reply;
//! - the browser's routers install the key check of the s3 router, so the opening of a bucket's
//!   keys is not `port_unavailable` on it, and a flow without them has none (decision X-6);
//! - a command without a key the browser holds ends with `key_not_found`, before signing;
//! - a running call ends with `cancelled` at its cancel, and its id is taken while it runs.

use std::cell::RefCell;
use std::rc::Rc;

use futures::future::join;
use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{Network, SafeInteger};
use x_engine::protocol::{Call, CallMessage, example_run_of};
use x_fixture_router::XFixtureRouter;
use x_flow::{CallFlow, example_calls};
use x_host_browser::{BrowserEngine, browsers_networks, with_the_browsers_routers};
use x_ports::port_set::SimplePorts;
use x_ports::signer::NoSigner;
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::network::ServerAnswer;
use x_scenario::scenario;

fn engine_on(world: &ExampleWorld) -> BrowserEngine {
    BrowserEngine::on_ports(world.simple_ports(), world.networks())
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

/// The browser's engine with the test router of the streams mounted beside its routers.
fn engine_with_streams(world: &ExampleWorld) -> Rc<BrowserEngine> {
    let flow = with_the_browsers_routers(CallFlow::new(world.simple_ports(), world.networks()))
        .mount::<XFixtureRouter>();

    Rc::new(BrowserEngine::on_flow(flow))
}

#[scenario]
async fn every_example_gives_its_items_and_its_end_through_the_engine() {
    let operations = engine_with_streams(&ExampleWorld::new())
        .engine()
        .flow()
        .operations();
    let examples = example_calls(&operations);
    assert!(examples.iter().any(|example| !example.items.is_empty()));

    for (number, example) in examples.iter().enumerate() {
        let world = ExampleWorld::new();
        let engine = engine_with_streams(&world);
        let id = SafeInteger::try_from(number as u64).unwrap();
        let call = Call::of_example(example, id, ExampleWorld::NETWORK, ExampleWorld::KEY);

        let items = Rc::new(RefCell::new(Vec::new()));
        let (collected, running) = (items.clone(), engine.clone());
        let cancels_after = example.cancels_after();
        let reply = engine
            .engine()
            .call(&CallMessage { call }.to_json(), move |item| {
                collected.borrow_mut().push(item);
                if Some(collected.borrow().len()) == cancels_after {
                    running
                        .engine()
                        .cancel(&json!({"cancel": {"id": number}}).to_string());
                }
            })
            .await;

        let items = items.borrow();
        for item in items.iter() {
            assert_eq!(json_of(item)["id"], json!(number), "{item}");
        }
        example_run_of(&items, &reply)
            .and_then(|run| example.check(&run).map_err(|mismatch| mismatch.to_string()))
            .unwrap();
    }
}

fn open_the_vault(id: u64) -> String {
    json!({"call": {
        "id": id,
        "operation": "fixture.query.open",
        "network": "localnet",
        "key": null,
        "consent": "none",
        "request": {"bucket": 2}
    }})
    .to_string()
}

#[scenario]
async fn the_browsers_routers_install_the_key_check_and_the_opening_works() {
    let engine = engine_with_streams(&ExampleWorld::new());

    let reply = json_of(&engine.engine().call(&open_the_vault(1), |_| {}).await);

    assert_eq!(reply["result"], json!({"epochs": [2, 1]}), "{reply}");
}

#[scenario]
async fn a_flow_without_the_browsers_routers_has_no_key_check_and_the_opening_is_port_unavailable()
{
    let world = ExampleWorld::new();
    let flow = CallFlow::new(world.simple_ports(), world.networks()).mount::<XFixtureRouter>();
    let engine = BrowserEngine::on_flow(flow);

    let reply = json_of(&engine.engine().call(&open_the_vault(1), |_| {}).await);

    assert_eq!(reply["error"]["code"], "port_unavailable", "{reply}");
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

    let reply = json_of(&engine.engine().call(&message.to_string(), |_| {}).await);

    assert_eq!(reply["error"]["code"], "key_not_found", "{reply}");
    assert_eq!(reply["error"]["effects"], json!([]));
    assert!(world.network.calls().is_empty(), "nothing reached the node");
}

/// The browser's engine on the world whose node never answers: a call waits until it is
/// cancelled.
fn engine_of_a_silent_node() -> BrowserEngine {
    let world = ExampleWorld::new();
    let rpc = &Network::built_in(ExampleWorld::NETWORK).unwrap().rpc;
    world.network.script(rpc, vec![ServerAnswer::NeverAnswers]);

    engine_on(&world)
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
    let engine = engine_of_a_silent_node();
    let engine = engine.engine();

    let (reply, cancel_reply) = join(engine.call(&status_call(3), |_| {}), async {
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
    let engine = engine_of_a_silent_node();
    let engine = engine.engine();

    let (first, second) = join(engine.call(&status_call(4), |_| {}), async {
        let second = engine.call(&status_call(4), |_| {}).await;
        engine.cancel("{\"cancel\": {\"id\": 4}}");
        second
    })
    .await;

    let (first, second) = (json_of(&first), json_of(&second));
    assert_eq!(second["id"], 4);
    assert_eq!(second["error"]["code"], "call_id_in_use", "{second}");
    assert_eq!(first["error"]["code"], "cancelled", "{first}");

    // Once the call ended, its id is free again.
    let (again, _) = join(engine.call(&status_call(4), |_| {}), async {
        engine.cancel("{\"cancel\": {\"id\": 4}}")
    })
    .await;
    assert_eq!(json_of(&again)["error"]["code"], "cancelled");
}

/// A CA's certificate, made once for the tests of `tls_roots`.
const CA_PEM: &str = "\
-----BEGIN CERTIFICATE-----\n\
MIIBbTCCARKgAwIBAgIUGq4wLAjAYoCZQleu6t4vu6O/eBYwCgYIKoZIzj0EAwIw\n\
FDESMBAGA1UEAwwJeCB0ZXN0IENBMB4XDTI2MTIxMzA0MjUyMloXDTM2MTIxMDA0\n\
MjUyMlowFDESMBAGA1UEAwwJeCB0ZXN0IENBMFkwEwYHKoZIzj0CAQYIKoZIzj0D\n\
AQcDQgAEb3dp929jTaVgENXpiGUtIzVIOsak9Jjc+w86sD+46ElXgBVSlM5+ob8W\n\
gVE2wJYT9ne76uiWbIv/JlYp4890xqNCMEAwHQYDVR0OBBYEFEmfiidTyurDLcQK\n\
fHMQ/DfFde1sMA8GA1UdEwEB/wQFMAMBAf8wDgYDVR0PAQH/BAQDAgEGMAoGCCqG\n\
SM49BAMCA0kAMEYCIQDjL/T1YUo1L/SKAuy0kLwgHVqiCOLmSRo29u/P5R8lXQIh\n\
AMY+V4J5H5/wh705U167X5DmYT29Q0Ag5euiplaDWRzE\n\
-----END CERTIFICATE-----\n";

/// The browser owns TLS, so it adds no roots: networks with `tls_roots` are refused at the
/// start with `tls_roots_unsupported`, and the same networks without them are taken (X-10).
#[scenario]
async fn a_network_with_tls_roots_is_refused_at_the_start() {
    let mut rooted = Network::built_in(LOCALNET).unwrap();
    rooted.tls_roots = Some(CA_PEM.to_owned());
    let plain = Network::built_in(LOCALNET).unwrap();
    let json_of_networks = |networks: &[&Network]| serde_json::to_string(networks).unwrap();

    let refused = browsers_networks(&json_of_networks(&[&rooted])).unwrap_err();
    // Every network is checked, not only the first.
    let mut second = plain.clone();
    second.name = "second".to_owned();
    let mut third = rooted.clone();
    third.name = "third".to_owned();
    for networks in [[&plain, &second, &third], [&third, &plain, &second]] {
        let refused = browsers_networks(&json_of_networks(&networks)).unwrap_err();
        assert_eq!(refused.code, "tls_roots_unsupported", "{refused}");
    }
    let taken = browsers_networks(&json_of_networks(&[&plain])).unwrap();

    assert_eq!(refused.code, "tls_roots_unsupported", "{refused}");
    assert!(refused.message.contains("localnet"), "{refused}");
    assert_eq!(taken, vec![plain]);
}
