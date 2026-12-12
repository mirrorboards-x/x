//! T-10 (decision X-23): the browser and Flutter hosts are thin wrappers of one engine, so the
//! same calls through both give the same replies, field by field, and the same `item` messages
//! of a stream's call before them (decision X-33, test T-26). The browser's engine runs here
//! natively, through x-engine directly; the app's runs on its own thread. Each call gets fresh
//! engines on the world of the examples, so a command changes the same state on both. The
//! streams are the test router's, mounted in both hosts.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use futures::executor::block_on;
use serde_json::{Value, json};
use x_core::SafeInteger;
use x_engine::protocol::{Call, CallMessage};
use x_fixture_router::XFixtureRouter;
use x_flow::{CallFlow, example_calls};
use x_host_browser::{BrowserEngine, with_the_browsers_routers};
use x_host_flutter::{FlutterEngine, with_the_apps_routers};
use x_ports_substitute::ExampleWorld;

/// The browser's engine, the test router of the streams mounted beside its routers.
fn browser_engine() -> Rc<BrowserEngine> {
    let world = ExampleWorld::new();
    let flow = with_the_browsers_routers(CallFlow::new(world.simple_ports(), world.networks()));

    Rc::new(BrowserEngine::on_flow(flow.mount::<XFixtureRouter>()))
}

/// The app's engine, the test router of the streams mounted beside its routers.
fn flutter_engine() -> FlutterEngine {
    FlutterEngine::start_on_flow(Box::new(|| {
        let world = ExampleWorld::new();
        let flow = with_the_apps_routers(CallFlow::new(world.simple_ports(), world.networks()));

        Ok(flow.mount::<XFixtureRouter>())
    }))
    .unwrap()
}

/// What a call gave: the `item` messages and the reply, as text.
type Replies = (Vec<String>, String);

/// The call `message` through the browser's engine; `cancel_at` cancels it (call `id`) when that
/// many items came.
fn through_the_browser(message: &str, id: u64, cancel_at: Option<usize>) -> Replies {
    let engine = browser_engine();
    let items = Rc::new(RefCell::new(Vec::new()));
    let (collected, running) = (items.clone(), engine.clone());

    let reply = block_on(engine.engine().call(message, move |item| {
        collected.borrow_mut().push(item);
        if Some(collected.borrow().len()) == cancel_at {
            running
                .engine()
                .cancel(&json!({"cancel": {"id": id}}).to_string());
        }
    }));
    let items = items.borrow().clone();

    (items, reply)
}

/// The same call through the app's engine, which runs on a thread of its own.
fn through_flutter(message: &str, id: u64, cancel_at: Option<usize>) -> Replies {
    let engine = flutter_engine();

    let (mut items, reply) = common::through(&engine, message, id as i64, cancel_at);
    engine.stop();
    // The cancel crossed to the engine's thread, which went on giving items until it came: the
    // items the call had when it cancelled are the ones to compare.
    if let Some(cancel_at) = cancel_at {
        items.truncate(cancel_at);
    }

    (items, reply)
}

/// Every call of the test: each example of the browser's routers, consent given, and the
/// refusals of the flow and of the engine.
fn calls() -> Vec<String> {
    let operations = browser_engine().engine().flow().operations();
    let mut calls: Vec<String> = example_calls(&operations)
        .iter()
        .enumerate()
        // A stream without an end never ends by itself: the test below cancels it.
        .filter(|(_, example)| example.cancels_after().is_none())
        .map(|(number, example)| {
            let id = SafeInteger::try_from(number as u64).unwrap();
            let call = Call::of_example(example, id, ExampleWorld::NETWORK, ExampleWorld::KEY);

            CallMessage { call }.to_json()
        })
        .collect();

    let call = |id: u64, operation: &str, network: Value, key: Value, consent: &str, request| {
        json!({"call": {
            "id": id,
            "operation": operation,
            "network": network,
            "key": key,
            "consent": consent,
            "request": request,
        }})
        .to_string()
    };
    calls.extend([
        call(
            100,
            "chain.query.status",
            Value::Null,
            Value::Null,
            "none",
            json!({}),
        ),
        call(
            101,
            "chain.query.status",
            json!("mainnet"),
            Value::Null,
            "none",
            json!({}),
        ),
        call(
            102,
            "chain.query.nothing",
            json!("localnet"),
            Value::Null,
            "none",
            json!({}),
        ),
        call(
            103,
            "key.query.list",
            Value::Null,
            json!("alice"),
            "none",
            json!({}),
        ),
        call(
            104,
            "identity.command.create",
            json!("localnet"),
            Value::Null,
            "given",
            json!({"name": "team"}),
        ),
        call(
            105,
            "identity.command.create",
            json!("localnet"),
            json!("alice"),
            "none",
            json!({"name": "team"}),
        ),
        call(
            106,
            "identity.query.show",
            json!("localnet"),
            Value::Null,
            "none",
            json!({"name": "nobody"}),
        ),
        call(
            107,
            "identity.query.show",
            json!("localnet"),
            Value::Null,
            "none",
            json!({"title": "acme"}),
        ),
        "{\"call\": {\"id\": 108}}".to_owned(),
        "not json".to_owned(),
    ]);

    calls
}

/// Where `browser` and `flutter` differ, by the path of the field.
fn differences(path: &str, browser: &Value, flutter: &Value) -> Vec<String> {
    match (browser, flutter) {
        (Value::Object(browser), Value::Object(flutter)) => {
            let mut found = Vec::new();
            for name in browser.keys().chain(flutter.keys()) {
                let field = format!("{path}.{name}");
                match (browser.get(name), flutter.get(name)) {
                    (Some(in_browser), Some(in_flutter)) => {
                        found.extend(differences(&field, in_browser, in_flutter));
                    }
                    (Some(_), None) => found.push(format!("{field}: only the browser has it")),
                    (None, Some(_)) => found.push(format!("{field}: only Flutter has it")),
                    (None, None) => {}
                }
            }
            found.dedup();
            found
        }
        (Value::Array(browser), Value::Array(flutter)) if browser.len() == flutter.len() => browser
            .iter()
            .zip(flutter)
            .enumerate()
            .flat_map(|(index, (browser, flutter))| {
                differences(&format!("{path}[{index}]"), browser, flutter)
            })
            .collect(),
        _ if browser == flutter => Vec::new(),
        _ => vec![format!("{path}: the browser {browser}, Flutter {flutter}")],
    }
}

/// What differs between the browser's and the app's messages of one call: its items one by one,
/// then its reply, each field by field.
fn differences_of_replies(message: &str, browser: &Replies, flutter: &Replies) -> Vec<String> {
    let json_of = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let mut found = Vec::new();

    if browser.0.len() != flutter.0.len() {
        found.push(format!(
            "{message}\n  the browser gave {} items, Flutter {}",
            browser.0.len(),
            flutter.0.len()
        ));
    }
    for (index, (in_browser, in_flutter)) in browser.0.iter().zip(&flutter.0).enumerate() {
        let (in_browser, in_flutter) = (json_of(in_browser), json_of(in_flutter));
        assert!(
            in_browser.get("item").is_some() && in_browser.get("id").is_some(),
            "an item message has an id and an item: {in_browser}"
        );
        for difference in differences(&format!("item[{index}]"), &in_browser, &in_flutter) {
            found.push(format!("{message}\n  {difference}"));
        }
    }
    let (in_browser, in_flutter) = (json_of(&browser.1), json_of(&flutter.1));
    assert!(
        in_browser.get("result").is_some() != in_browser.get("error").is_some(),
        "a reply has a result or an error: {in_browser}"
    );
    for difference in differences("reply", &in_browser, &in_flutter) {
        found.push(format!("{message}\n  {difference}"));
    }

    found
}

#[test]
fn both_hosts_reply_to_the_same_calls_field_by_field() {
    let mut differing = Vec::new();

    for message in calls() {
        let browser = through_the_browser(&message, 0, None);
        let flutter = through_flutter(&message, 0, None);

        differing.extend(differences_of_replies(&message, &browser, &flutter));
    }

    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

#[test]
fn both_hosts_give_the_same_item_messages_of_a_stream_before_its_reply() {
    let count = json!({"call": {
        "id": 7, "operation": "fixture.stream.count", "network": null, "key": null,
        "consent": "none", "request": {"to": 4, "fail_at": 4}
    }})
    .to_string();
    let tail = json!({"call": {
        "id": 8, "operation": "fixture.stream.tail", "network": null, "key": null,
        "consent": "none", "request": {"from": 3}
    }})
    .to_string();

    let counted = (
        through_the_browser(&count, 7, None),
        through_flutter(&count, 7, None),
    );
    let tailed = (
        through_the_browser(&tail, 8, Some(3)),
        through_flutter(&tail, 8, Some(3)),
    );

    for (message, (browser, flutter)) in [(&count, &counted), (&tail, &tailed)] {
        assert_eq!(
            differences_of_replies(message, browser, flutter),
            Vec::<String>::new()
        );
    }
    let (browser, _) = counted;
    assert_eq!(
        browser.0,
        [
            "{\"id\":7,\"item\":{\"number\":1}}",
            "{\"id\":7,\"item\":{\"number\":2}}",
            "{\"id\":7,\"item\":{\"number\":3}}"
        ]
    );
    assert!(browser.1.contains("count_stopped"), "{}", browser.1);
    let (browser, _) = tailed;
    assert_eq!(browser.0.len(), 3);
    assert!(browser.1.contains("\"cancelled\""), "{}", browser.1);
}

#[test]
fn both_hosts_reply_to_a_cancel_they_cannot_read_alike() {
    let flutter_engine = flutter_engine();

    let browser = browser_engine().engine().cancel("{\"cancel\": {}}");
    let flutter = block_on(flutter_engine.cancel("{\"cancel\": {}}".to_owned()));
    flutter_engine.stop();

    let (browser, flutter): (Value, Value) = (
        serde_json::from_str(&browser.unwrap()).unwrap(),
        serde_json::from_str(&flutter.unwrap()).unwrap(),
    );
    assert_eq!(
        differences("reply", &browser, &flutter),
        Vec::<String>::new()
    );
    assert_eq!(browser["error"]["code"], "message_invalid");
}
