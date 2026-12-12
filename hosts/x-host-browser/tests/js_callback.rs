//! The page's side of a stream (decision X-33, test T-26), as WASM only: `Engine.call(message,
//! onItem)` with a JavaScript function, which a native test cannot make. The function gets the
//! text of each `item` message, in order, before the promise resolves with the reply's text.
//! `wasm-pack test --node hosts/x-host-browser --test js_callback`, from `bin/check-all.sh`.
#![cfg(target_arch = "wasm32")]

use serde_json::{Value, json};
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;
use x_fixture_router::XFixtureRouter;
use x_flow::CallFlow;
use x_host_browser::{BrowserEngine, with_the_browsers_routers};
use x_ports_substitute::ExampleWorld;

fn engine() -> BrowserEngine {
    let world = ExampleWorld::new();
    let flow = with_the_browsers_routers(CallFlow::new(world.simple_ports(), world.networks()));

    BrowserEngine::on_flow(flow.mount::<XFixtureRouter>())
}

fn count(id: u64, request: Value) -> String {
    json!({"call": {
        "id": id, "operation": "fixture.stream.count", "network": null, "key": null,
        "consent": "none", "request": request
    }})
    .to_string()
}

/// A JavaScript function that pushes what it gets on the array it is bound to, and the array.
fn collector() -> (js_sys::Function, js_sys::Array) {
    let items = js_sys::Array::new();
    let function = js_sys::Function::new_with_args("items", "return (item) => items.push(item);");
    let push = function
        .call1(&JsValue::NULL, &items)
        .expect("the collector is made");

    (push.into(), items)
}

#[wasm_bindgen_test]
async fn the_function_gets_the_items_in_order_before_the_promise_resolves() {
    let (on_item, items) = collector();

    let reply = JsFuture::from(engine().call(&count(4, json!({"to": 3})), Some(on_item)))
        .await
        .expect("the promise never rejects");

    // The promise resolved with the reply, and by then the function had every item.
    let reply: Value = serde_json::from_str(&reply.as_string().unwrap()).unwrap();
    assert_eq!(reply, json!({"id": 4, "result": {"count": 3}}));
    let items: Vec<Value> = items
        .iter()
        .map(|item| serde_json::from_str(&item.as_string().unwrap()).unwrap())
        .collect();
    let expected: Vec<Value> = (1..=3)
        .map(|number| json!({"id": 4, "item": {"number": number}}))
        .collect();
    assert_eq!(items, expected);
}

#[wasm_bindgen_test]
async fn an_error_after_items_gives_the_items_and_then_the_error() {
    let (on_item, items) = collector();

    let reply =
        JsFuture::from(engine().call(&count(5, json!({"to": 5, "fail_at": 3})), Some(on_item)))
            .await
            .unwrap();

    let reply: Value = serde_json::from_str(&reply.as_string().unwrap()).unwrap();
    assert_eq!(items.length(), 2);
    assert_eq!(reply["error"]["code"], "count_stopped");
}

#[wasm_bindgen_test]
async fn without_a_function_the_items_are_dropped_and_the_call_still_ends() {
    let reply = JsFuture::from(engine().call(&count(6, json!({"to": 2})), None))
        .await
        .unwrap();

    let reply: Value = serde_json::from_str(&reply.as_string().unwrap()).unwrap();
    assert_eq!(reply, json!({"id": 6, "result": {"count": 2}}));
}
