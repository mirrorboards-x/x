//! The engine of the app, natively: on the substitute ports of the world of the examples, and
//! on the system's ports where a call reaches no network.

use futures::executor::block_on;
use futures::future::join;
use serde_json::{Value, json};
use x_core::{Network, SafeInteger};
use x_engine::protocol::{Call, CallMessage};
use x_flow::example_calls;
use x_host_flutter::{EnginePorts, FlutterEngine};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::network::ServerAnswer;

/// The app's engine on the world of the examples; `node_answers` false: its node never answers.
fn engine_on_the_world(node_answers: bool) -> FlutterEngine {
    FlutterEngine::start_on(Box::new(move || {
        let world = ExampleWorld::new();
        if !node_answers {
            let rpc = Network::built_in(ExampleWorld::NETWORK).unwrap().rpc;
            world.network.script(&rpc, vec![ServerAnswer::NeverAnswers]);
        }

        Ok(EnginePorts {
            simple: world.simple_ports(),
            networks: world.networks(),
        })
    }))
    .unwrap()
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn localnet_json() -> String {
    serde_json::to_string(&Network::built_in_networks()).unwrap()
}

#[test]
fn the_engines_futures_go_to_any_thread() {
    fn is_send<T: Send>(_: &T) {}
    let engine = engine_on_the_world(true);

    is_send(&engine.call(String::new()));
    is_send(&engine.cancel(String::new()));
    engine.stop();
}

#[test]
fn every_example_gives_its_response_through_the_engine() {
    let operations = {
        let world = ExampleWorld::new();
        x_host_flutter::with_the_apps_routers(x_flow::CallFlow::new(
            world.simple_ports(),
            world.networks(),
        ))
        .operations()
    };

    for (number, example) in example_calls(&operations).iter().enumerate() {
        let engine = engine_on_the_world(true);
        let id = SafeInteger::try_from(number as u64).unwrap();
        let call = Call::of_example(example, id, ExampleWorld::NETWORK, ExampleWorld::KEY);

        let reply = json_of(&block_on(engine.call(CallMessage { call }.to_json())));
        engine.stop();

        let name = format!("{} {}", example.operation_id, example.name);
        assert_eq!(reply["id"], json!(number), "{name}");
        assert_eq!(reply["result"], example.response, "{name}: {reply}");
    }
}

#[test]
fn a_running_call_ends_with_cancelled_at_its_cancel() {
    let engine = engine_on_the_world(false);
    let call = json!({"call": {
        "id": 5,
        "operation": "chain.query.status",
        "network": "localnet",
        "key": null,
        "consent": "none",
        "request": {}
    }});

    let (reply, cancel_reply) = block_on(join(engine.call(call.to_string()), async {
        // The call reaches the engine's thread first: the channel keeps the order.
        engine.cancel("{\"cancel\": {\"id\": 5}}".to_owned()).await
    }));
    engine.stop();

    let reply = json_of(&reply);
    assert_eq!(cancel_reply, None);
    assert_eq!(reply["id"], 5);
    assert_eq!(reply["error"]["code"], "cancelled", "{reply}");
}

#[test]
fn the_engine_on_the_systems_ports_answers_what_reaches_no_network() {
    let engine = FlutterEngine::start(&localnet_json()).unwrap();
    let keys = json!({"call": {
        "id": 1,
        "operation": "key.query.list",
        "network": null,
        "key": null,
        "consent": "none",
        "request": {}
    }});
    let elsewhere = json!({"call": {
        "id": 2,
        "operation": "chain.query.status",
        "network": "mainnet",
        "key": null,
        "consent": "none",
        "request": {}
    }});

    let keys = json_of(&block_on(engine.call(keys.to_string())));
    let elsewhere = json_of(&block_on(engine.call(elsewhere.to_string())));
    engine.stop();

    assert_eq!(keys, json!({"id": 1, "result": {"keys": []}}));
    assert_eq!(elsewhere["error"]["code"], "network_unknown", "{elsewhere}");
}

#[test]
fn wrong_networks_are_refused_at_the_start() {
    let refused = FlutterEngine::start("[{\"name\": \"localnet\"}]")
        .err()
        .expect("the engine does not start");

    assert!(refused.contains("networks_invalid"), "{refused}");
}
