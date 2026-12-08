//! The engine's protocol on substitute ports, with no router mounted, natively and as WASM:
//! `bin/test-scenarios.sh framework/x-engine protocol`. Calls of the routers through the engine
//! are tested by the hosts, which mount them.

use serde_json::{Value, json};
use x_engine::Engine;
use x_flow::CallFlow;
use x_ports_substitute::ExampleWorld;
use x_scenario::scenario;

fn engine() -> Engine {
    let world = ExampleWorld::new();

    Engine::new(CallFlow::new(world.simple_ports(), world.networks()))
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[scenario]
async fn an_operation_no_router_has_is_refused_with_the_calls_id() {
    let message = json!({"call": {
        "id": 7,
        "operation": "chain.query.status",
        "network": "localnet",
        "key": null,
        "consent": "none",
        "request": {}
    }});

    let reply = json_of(&engine().call(&message.to_string()).await);

    assert_eq!(reply["id"], 7);
    assert_eq!(reply["error"]["code"], "unknown_operation");
    assert_eq!(reply["error"]["error_type"], "not_found");
    assert_eq!(reply["error"]["effects"], json!([]));
    assert_eq!(reply.as_object().unwrap().len(), 2, "{reply}");
}

#[scenario]
async fn a_message_that_is_no_call_is_refused_without_an_id() {
    let reply = json_of(&engine().call("{\"cancel\": {\"id\": 7}}").await);

    assert_eq!(reply["id"], Value::Null);
    assert_eq!(reply["error"]["code"], "message_invalid");
}

#[scenario]
async fn a_call_without_a_field_is_refused_with_its_id() {
    let message = json!({"call": {
        "id": 8,
        "operation": "chain.query.status",
        "network": "localnet",
        "consent": "none",
        "request": {}
    }});

    let reply = json_of(&engine().call(&message.to_string()).await);

    assert_eq!(reply["id"], 8);
    assert_eq!(reply["error"]["code"], "message_invalid");
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(message.contains("key"), "{message}");
}

/// A key that is no key label is `key_label_invalid`, the code of a wrong label wherever it is
/// given, with the call's id.
#[scenario]
async fn a_key_that_is_no_label_is_key_label_invalid() {
    let message = json!({"call": {
        "id": 10,
        "operation": "chain.query.status",
        "network": "localnet",
        "key": "Not A Label",
        "consent": "none",
        "request": {}
    }});

    let reply = json_of(&engine().call(&message.to_string()).await);

    assert_eq!(reply["id"], 10);
    assert_eq!(reply["error"]["code"], "key_label_invalid");
}

#[scenario]
async fn a_consent_other_than_given_or_none_is_refused() {
    let message = json!({"call": {
        "id": 9,
        "operation": "chain.query.status",
        "network": "localnet",
        "key": null,
        "consent": "ask",
        "request": {}
    }});

    let reply = json_of(&engine().call(&message.to_string()).await);

    assert_eq!(reply["id"], 9);
    assert_eq!(reply["error"]["code"], "message_invalid");
}

#[scenario]
async fn an_id_beyond_the_safe_integers_is_refused_without_an_id() {
    let message = "{\"call\": {\"id\": 9007199254740992, \"operation\": \"chain.query.status\", \
                   \"network\": null, \"key\": null, \"consent\": \"none\", \"request\": {}}}";

    let reply = json_of(&engine().call(message).await);

    assert_eq!(reply["id"], Value::Null);
    assert_eq!(reply["error"]["code"], "message_invalid");
}

#[scenario]
async fn an_id_of_the_smallest_i64_is_refused_without_an_id() {
    for id in [
        "-9223372036854775808",
        "-9007199254740992",
        "9223372036854775807",
    ] {
        let message = format!(
            "{{\"call\": {{\"id\": {id}, \"operation\": \"chain.query.status\", \
             \"network\": null, \"key\": null, \"consent\": \"none\", \"request\": {{}}}}}}"
        );

        let reply = json_of(&engine().call(&message).await);

        assert_eq!(reply["id"], Value::Null, "{id}");
        assert_eq!(reply["error"]["code"], "message_invalid", "{id}");
        let message = reply["error"]["message"].as_str().unwrap();
        assert!(message.contains("2^53"), "{id}: {message}");
    }
}

#[scenario]
async fn the_smallest_safe_id_is_taken() {
    let message = json!({"call": {
        "id": -9_007_199_254_740_991_i64,
        "operation": "chain.query.status",
        "network": "localnet",
        "key": null,
        "consent": "none",
        "request": {}
    }});

    let reply = json_of(&engine().call(&message.to_string()).await);

    assert_eq!(reply["id"], -9_007_199_254_740_991_i64);
    assert_eq!(reply["error"]["code"], "unknown_operation");
}

#[scenario]
fn a_cancel_of_the_smallest_i64_is_refused_without_an_id() {
    let refused = engine().cancel("{\"cancel\": {\"id\": -9223372036854775808}}");

    let reply = json_of(&refused.unwrap());
    assert_eq!(reply["id"], Value::Null);
    assert_eq!(reply["error"]["code"], "message_invalid");
}

#[scenario]
fn a_cancel_of_no_running_call_gets_no_reply() {
    assert_eq!(engine().cancel("{\"cancel\": {\"id\": 7}}"), None);
}

#[scenario]
fn a_cancel_that_cannot_be_read_gets_a_reply_without_an_id() {
    let reply = json_of(&engine().cancel("{\"cancel\": {}}").unwrap());

    assert_eq!(reply["id"], Value::Null);
    assert_eq!(reply["error"]["code"], "message_invalid");
}
