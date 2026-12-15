//! The lines the Dart package replays (decisions X-23 and X-63): the engine's own bytes for a few
//! contract examples, in `dart/test/fixtures/engine_lines.json`. The Dart tests answer from these
//! lines instead of wrappers a fake wrote, so the package reads what the engine writes. The test
//! runs each example through the app's engine and compares the lines with the file, so the file
//! cannot drift from the engine; `X_WRITE_WIRE_LINES=1 cargo test -p x-host-flutter --test
//! wire_lines` writes it again after a change of the protocol; only the value `1` writes.

mod common;

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use x_core::SafeInteger;
use x_engine::protocol::{Call, CallMessage};
use x_fixture_router::XFixtureRouter;
use x_flow::{CallFlow, example_calls};
use x_host_flutter::{FlutterEngine, with_the_apps_routers};
use x_ports_substitute::ExampleWorld;

/// The file, from the crate's directory.
const FIXTURE: &str = "dart/test/fixtures/engine_lines.json";

/// The call of each example the file holds, as (operation, example name): the name the file gives
/// it is the example's name.
const EXAMPLES: &[(&str, &str)] = &[
    ("identity.query.show", "the_identity_acme"),
    ("fixture.stream.count", "to_three"),
    ("fixture.stream.count", "stops_at_three"),
    ("fixture.stream.labels", "to_two"),
];

/// The id of every call: each runs on an engine of its own, as the first call of it.
const ID: u64 = 1;

fn engine() -> FlutterEngine {
    FlutterEngine::start_on_flow(Box::new(|| {
        let world = ExampleWorld::new();
        let flow = with_the_apps_routers(CallFlow::new(world.simple_ports(), world.networks()));

        Ok(flow.mount::<XFixtureRouter>())
    }))
    .unwrap()
}

/// The engine's lines for each of [`EXAMPLES`], by example name: the operation, the `call` line
/// sent, then the `item` lines and the one `result` or `error` line the engine answered with.
fn lines_of_the_engine() -> Value {
    let world = ExampleWorld::new();
    let flow = with_the_apps_routers(CallFlow::new(world.simple_ports(), world.networks()))
        .mount::<XFixtureRouter>();
    let calls = example_calls(&flow.operations());

    let mut wires = serde_json::Map::new();
    for (operation, name) in EXAMPLES {
        let example = calls
            .iter()
            .find(|example| example.operation_id == *operation && example.name == *name)
            .unwrap_or_else(|| panic!("there is no example `{name}` of {operation}"));
        let id = SafeInteger::try_from(ID).unwrap();
        let call = Call::of_example(example, id, ExampleWorld::NETWORK, ExampleWorld::KEY);
        let message = CallMessage { call }.to_json();

        let running = engine();
        let (mut lines, reply) = common::through(&running, &message, ID as i64, None);
        running.stop();
        lines.push(reply);

        wires.insert(
            (*name).to_owned(),
            json!({"operation": operation, "call": message, "lines": lines}),
        );
    }

    Value::Object(wires)
}

fn text_of(wires: &Value) -> String {
    let mut text = serde_json::to_string_pretty(wires).unwrap();
    text.push('\n');

    text
}

#[test]
fn the_dart_fixture_holds_the_lines_the_engine_writes() {
    let wires = lines_of_the_engine();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);

    if std::env::var("X_WRITE_WIRE_LINES").as_deref() == Ok("1") {
        fs::write(&path, text_of(&wires)).unwrap();
        return;
    }

    let held = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{FIXTURE} is unreadable ({error}): write it again"));
    let held: Value = serde_json::from_str(&held).unwrap();

    assert_eq!(
        held, wires,
        "{FIXTURE} differs from the engine's lines: X_WRITE_WIRE_LINES=1 cargo test -p \
         x-host-flutter --test wire_lines writes it again"
    );
}
