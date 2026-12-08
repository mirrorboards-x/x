//! T-10 (decision X-23): the browser and Flutter hosts are thin wrappers of one engine, so the
//! same calls through both give the same replies, field by field. The browser's engine runs
//! here natively, through x-engine directly; the app's runs on its own thread. Each call gets
//! fresh engines on the world of the examples, so a command changes the same state on both.

use futures::executor::block_on;
use serde_json::{Value, json};
use x_core::SafeInteger;
use x_engine::protocol::{Call, CallMessage};
use x_flow::example_calls;
use x_host_browser::BrowserEngine;
use x_host_flutter::{EnginePorts, FlutterEngine};
use x_ports_substitute::ExampleWorld;

fn browser_engine() -> BrowserEngine {
    let world = ExampleWorld::new();

    BrowserEngine::on_ports(world.simple_ports(), world.networks())
}

fn flutter_engine() -> FlutterEngine {
    FlutterEngine::start_on(Box::new(|| {
        let world = ExampleWorld::new();

        Ok(EnginePorts {
            simple: world.simple_ports(),
            networks: world.networks(),
        })
    }))
    .unwrap()
}

/// Every call of the test: each example of the browser's routers, consent given, and the
/// refusals of the flow and of the engine.
fn calls() -> Vec<String> {
    let operations = browser_engine().engine().flow().operations();
    let mut calls: Vec<String> = example_calls(&operations)
        .iter()
        .enumerate()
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

#[test]
fn both_hosts_reply_to_the_same_calls_field_by_field() {
    let mut differing = Vec::new();

    for message in calls() {
        let browser = block_on(browser_engine().engine().call(&message));
        let flutter_engine = flutter_engine();
        let flutter = block_on(flutter_engine.call(message.clone()));
        flutter_engine.stop();

        let (browser, flutter): (Value, Value) = (
            serde_json::from_str(&browser).unwrap(),
            serde_json::from_str(&flutter).unwrap(),
        );
        assert!(
            browser.get("result").is_some() != browser.get("error").is_some(),
            "a reply has a result or an error: {browser}"
        );
        for difference in differences("reply", &browser, &flutter) {
            differing.push(format!("{message}\n  {difference}"));
        }
    }

    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

#[test]
fn both_hosts_reply_to_a_cancel_they_cannot_read_alike() {
    let flutter_engine = flutter_engine();

    let browser = browser_engine().cancel("{\"cancel\": {}}");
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
