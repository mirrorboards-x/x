//! The engine's protocol on substitute ports, with no router mounted, natively and as WASM:
//! `bin/test-scenarios.sh framework/x-engine protocol`. Calls of the routers through the engine
//! are tested by the hosts, which mount them; the streams are tested here on the test router
//! `x-fixture-router`: the items come as `item` replies before the `result` or the `error`.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use x_engine::Engine;
use x_engine::protocol::ItemReply;
use x_fixture_router::XFixtureRouter;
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

    let reply = json_of(&engine().call(&message.to_string(), |_| {}).await);

    assert_eq!(reply["id"], 7);
    assert_eq!(reply["error"]["code"], "unknown_operation");
    assert_eq!(reply["error"]["error_type"], "not_found");
    assert_eq!(reply["error"]["effects"], json!([]));
    assert_eq!(reply.as_object().unwrap().len(), 2, "{reply}");
}

#[scenario]
async fn a_message_that_is_no_call_is_refused_without_an_id() {
    let reply = json_of(&engine().call("{\"cancel\": {\"id\": 7}}", |_| {}).await);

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

    let reply = json_of(&engine().call(&message.to_string(), |_| {}).await);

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

    let reply = json_of(&engine().call(&message.to_string(), |_| {}).await);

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

    let reply = json_of(&engine().call(&message.to_string(), |_| {}).await);

    assert_eq!(reply["id"], 9);
    assert_eq!(reply["error"]["code"], "message_invalid");
}

#[scenario]
async fn an_id_beyond_the_safe_integers_is_refused_without_an_id() {
    let message = "{\"call\": {\"id\": 9007199254740992, \"operation\": \"chain.query.status\", \
                   \"network\": null, \"key\": null, \"consent\": \"none\", \"request\": {}}}";

    let reply = json_of(&engine().call(message, |_| {}).await);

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

        let reply = json_of(&engine().call(&message, |_| {}).await);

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

    let reply = json_of(&engine().call(&message.to_string(), |_| {}).await);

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

/// The engine with the test router mounted, for the streams.
fn engine_with_streams() -> Engine {
    let world = ExampleWorld::new();

    Engine::new(CallFlow::new(world.simple_ports(), world.networks()).mount::<XFixtureRouter>())
}

fn stream_call(id: u64, operation: &str, request: Value) -> String {
    json!({"call": {
        "id": id,
        "operation": operation,
        "network": null,
        "key": null,
        "consent": "given",
        "request": request
    }})
    .to_string()
}

/// The `item` replies a call gave before its last reply, which the engine hands to `on_item`.
fn items_collected() -> (Rc<RefCell<Vec<String>>>, impl FnMut(String) + 'static) {
    let items = Rc::new(RefCell::new(Vec::new()));
    let collected = items.clone();

    (items, move |item| collected.borrow_mut().push(item))
}

#[scenario]
async fn the_items_of_a_stream_come_as_item_replies_before_its_result() {
    let engine = engine_with_streams();
    let (items, on_item) = items_collected();

    let reply = engine
        .call(
            &stream_call(3, "fixture.stream.count", json!({"to": 3})),
            on_item,
        )
        .await;

    let items: Vec<Value> = items.borrow().iter().map(|item| json_of(item)).collect();
    let expected: Vec<Value> = (1..=3)
        .map(|number| json!({"id": 3, "item": {"number": number}}))
        .collect();
    assert_eq!(items, expected);
    assert_eq!(json_of(&reply), json!({"id": 3, "result": {"count": 3}}));
}

#[scenario]
async fn an_error_after_items_keeps_the_items_the_engine_gave() {
    let engine = engine_with_streams();
    let (items, on_item) = items_collected();
    let call = stream_call(4, "fixture.stream.count", json!({"to": 5, "fail_at": 3}));

    let reply = json_of(&engine.call(&call, on_item).await);

    assert_eq!(items.borrow().len(), 2);
    assert_eq!(reply["id"], 4);
    assert_eq!(reply["error"]["code"], "count_stopped");
    assert_eq!(reply.as_object().unwrap().len(), 2, "{reply}");
}

#[scenario]
async fn a_cancel_in_the_middle_of_a_stream_ends_it_with_cancelled_and_keeps_its_items() {
    let engine = Rc::new(engine_with_streams());
    let items = Rc::new(RefCell::new(Vec::new()));
    let (collected, cancelling) = (items.clone(), engine.clone());
    let on_item = move |item: String| {
        collected.borrow_mut().push(item);
        if collected.borrow().len() == 3 {
            assert_eq!(cancelling.cancel("{\"cancel\": {\"id\": 5}}"), None);
        }
    };

    let reply = json_of(
        &engine
            .call(
                &stream_call(5, "fixture.stream.tail", json!({"from": 1})),
                on_item,
            )
            .await,
    );

    assert_eq!(items.borrow().len(), 3);
    assert_eq!(reply["id"], 5);
    assert_eq!(reply["error"]["code"], "cancelled", "{reply}");
}

#[scenario]
async fn a_cancel_inside_the_first_item_of_a_stream_that_waits_at_no_port_stops_the_items() {
    let engine = Rc::new(engine_with_streams());
    let items = Rc::new(RefCell::new(Vec::new()));
    let (collected, cancelling) = (items.clone(), engine.clone());
    let on_item = move |item: String| {
        collected.borrow_mut().push(item);
        cancelling.cancel("{\"cancel\": {\"id\": 9}}");
    };

    let reply = json_of(
        &engine
            .call(
                &stream_call(9, "fixture.stream.count", json!({"to": 5})),
                on_item,
            )
            .await,
    );

    // `count` waits at no port, so the cancel ends nothing: the stream runs to its answer, and
    // the engine hands over the one item that came before the cancel and no other.
    assert_eq!(items.borrow().len(), 1);
    assert_eq!(reply, json!({"id": 9, "result": {"count": 5}}));
}

#[scenario]
async fn a_query_gives_no_item_replies() {
    let engine = engine_with_streams();
    let (items, on_item) = items_collected();
    let call = stream_call(
        6,
        "fixture.query.record",
        json!({"path": "a.txt", "count": 1}),
    );

    let reply = json_of(&engine.call(&call, on_item).await);

    assert!(items.borrow().is_empty());
    assert!(reply["result"]["plan"].is_object(), "{reply}");
}

#[scenario]
async fn an_item_reply_is_strict_and_its_id_is_a_safe_integer() {
    let item: ItemReply = serde_json::from_str("{\"id\": 7, \"item\": {\"number\": 1}}").unwrap();
    assert_eq!(item.to_json(), "{\"id\":7,\"item\":{\"number\":1}}");

    for text in [
        "{\"id\": 7, \"item\": {}, \"extra\": 1}",
        "{\"id\": 7}",
        "{\"item\": {}}",
        "{\"id\": null, \"item\": {}}",
        "{\"id\": 9007199254740992, \"item\": {}}",
        "{\"id\": 1.5, \"item\": {}}",
    ] {
        assert!(serde_json::from_str::<ItemReply>(text).is_err(), "{text}");
    }
}
