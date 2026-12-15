//! The engine of the app, natively: on the substitute ports of the world of the examples, and
//! on the system's ports where a call reaches no network; a cancel right after its call, and a
//! stop while other threads await their calls.

mod common;

use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::executor::block_on;
use futures::future::join;
use serde_json::{Value, json};
use x_core::{Failure, KeyLabel, Network, SafeInteger};
use x_engine::protocol::{Call, CallMessage, example_run_of};
use x_fixture_router::XFixtureRouter;
use x_flow::{CallFlow, example_calls};
use x_host_flutter::{EnginePorts, FlutterEngine};
use x_ports::port_set::SimplePorts;
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::network::ServerAnswer;
use xvault_host_test::TestVault;

/// The time a stopping engine gives its calls, as `x-host-flutter` sets it.
const CLOSING_TIME: Duration = Duration::from_secs(5);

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

/// `chain.query.status` on the localnet with the id `id`.
fn status_call(id: i64) -> String {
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

/// A signer that says when it is asked for its keys, never gives them and ignores the cancel: a
/// port that keeps its call running past a stop.
struct SignerThatNeverAnswers {
    asked: mpsc::Sender<()>,
}

#[async_trait(?Send)]
impl SignerRead for SignerThatNeverAnswers {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        let _ = self.asked.send(());
        std::future::pending().await
    }

    async fn key(&self, _label: &KeyLabel) -> Result<KeyInfo, Failure> {
        std::future::pending().await
    }
}

#[async_trait(?Send)]
impl Signer for SignerThatNeverAnswers {
    async fn approve(&self, _approval: Approval) -> Result<Approved, Failure> {
        std::future::pending().await
    }

    async fn open_bucket_keys(
        &self,
        opening: &x_ports::signer::BucketOpening,
    ) -> Result<x_ports::signer::OpenedAnswer, x_core::Failure> {
        let _ = opening;
        std::future::pending().await
    }
}

fn localnet_json() -> String {
    serde_json::to_string(&Network::built_in_networks()).unwrap()
}

#[test]
fn the_engines_futures_go_to_any_thread() {
    fn is_send<T: Send>(_: &T) {}
    let engine = engine_on_the_world(true);

    is_send(&engine.call(String::new(), nobody()));
    is_send(&engine.cancel(String::new()));
    engine.stop();
}

/// A channel nobody reads: a call of anything but a stream sends nothing on it.
fn nobody() -> UnboundedSender<String> {
    unbounded().0
}

/// The app's engine with the test router of the streams mounted beside its routers.
fn engine_with_streams() -> FlutterEngine {
    FlutterEngine::start_on_flow(Box::new(|| {
        let world = ExampleWorld::new();
        let flow = x_host_flutter::with_the_apps_routers(CallFlow::new(
            world.simple_ports(),
            world.networks(),
        ));

        Ok(flow.mount::<XFixtureRouter>())
    }))
    .unwrap()
}

fn open_the_vault(id: i64) -> String {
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

/// The app's routers install the key check of the s3 router (decision X-6): the opening of a
/// bucket's keys is not `port_unavailable` on the app, and a flow without them has none.
#[test]
fn the_apps_routers_install_the_key_check_and_the_opening_works() {
    let engine = engine_with_streams();
    let without = FlutterEngine::start_on_flow(Box::new(|| {
        let world = ExampleWorld::new();

        Ok(CallFlow::new(world.simple_ports(), world.networks()).mount::<XFixtureRouter>())
    }))
    .unwrap();

    let opened = json_of(&block_on(engine.call(open_the_vault(1), nobody())));
    let refused = json_of(&block_on(without.call(open_the_vault(2), nobody())));
    engine.stop();
    without.stop();

    assert_eq!(opened["result"], json!({"epochs": [2, 1]}), "{opened}");
    assert_eq!(refused["error"]["code"], "port_unavailable", "{refused}");
}

#[test]
fn every_example_gives_its_items_and_its_end_through_the_engine() {
    let operations = {
        let world = ExampleWorld::new();
        x_host_flutter::with_the_apps_routers(CallFlow::new(world.simple_ports(), world.networks()))
            .mount::<XFixtureRouter>()
            .operations()
    };
    let examples = example_calls(&operations);
    assert!(examples.iter().any(|example| !example.items.is_empty()));

    for (number, example) in examples.iter().enumerate() {
        let engine = engine_with_streams();
        let id = SafeInteger::try_from(number as u64).unwrap();
        let call = Call::of_example(example, id, ExampleWorld::NETWORK, ExampleWorld::KEY);
        // For a stream without an end the example's last item is the moment to cancel.
        let (items, reply) = common::through(
            &engine,
            &CallMessage { call }.to_json(),
            number as i64,
            example.cancels_after(),
        );
        engine.stop();

        for item in &items {
            assert_eq!(json_of(item)["id"], json!(number), "{item}");
        }
        example_run_of(&items, &reply)
            .and_then(|run| example.check(&run).map_err(|mismatch| mismatch.to_string()))
            .unwrap();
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

    let (reply, cancel_reply) = block_on(join(
        engine.call(call.to_string(), nobody()),
        engine.cancel("{\"cancel\": {\"id\": 5}}".to_owned()),
    ));
    engine.stop();

    let reply = json_of(&reply);
    assert_eq!(cancel_reply, None);
    assert_eq!(reply["id"], 5);
    assert_eq!(reply["error"]["code"], "cancelled", "{reply}");
}

#[test]
fn a_cancel_right_after_a_call_reaches_it_before_the_call_is_awaited() {
    let engine = engine_on_the_world(false);

    // The call is made first and not polled; the cancel is sent and answered after it.
    let call = engine.call(status_call(1), nobody());
    let cancel_reply = block_on(engine.cancel("{\"cancel\": {\"id\": 1}}".to_owned()));
    let (replied, reply) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = replied.send(block_on(call));
    });

    let reply = json_of(
        &reply
            .recv_timeout(Duration::from_secs(3))
            .expect("the call ended"),
    );
    engine.stop();
    assert_eq!(cancel_reply, None);
    assert_eq!(reply["id"], 1);
    assert_eq!(reply["error"]["code"], "cancelled", "{reply}");
}

#[test]
fn a_stop_while_other_threads_await_their_calls_ends_them_with_cancelled() {
    let engine = engine_on_the_world(false);
    let calls = [
        engine.call(status_call(1), nobody()),
        engine.call(status_call(2), nobody()),
    ];

    let started = Instant::now();
    let replies = std::thread::scope(|scope| {
        let awaited: Vec<_> = calls
            .into_iter()
            .map(|call| scope.spawn(move || block_on(call)))
            .collect();
        engine.stop();

        awaited
            .into_iter()
            .map(|thread| json_of(&thread.join().unwrap()))
            .collect::<Vec<_>>()
    });

    assert!(started.elapsed() < CLOSING_TIME, "{:?}", started.elapsed());
    for (reply, id) in replies.iter().zip([1, 2]) {
        assert_eq!(reply["id"], id);
        assert_eq!(reply["error"]["code"], "cancelled", "{reply}");
    }
}

#[test]
fn a_call_that_outlives_the_closing_time_ends_with_engine_stopped() {
    let (asked, is_asked) = mpsc::channel();
    let engine = FlutterEngine::start_on(Box::new(move || {
        let world = ExampleWorld::new();
        let ports = world.simple_ports();

        Ok(EnginePorts {
            simple: SimplePorts {
                network: ports.network,
                clock: ports.clock,
                files: ports.files,
                connection: ports.connection,
                randomness: ports.randomness,
                signer: Rc::new(SignerThatNeverAnswers { asked }),
            },
            networks: world.networks(),
        })
    }))
    .unwrap();
    let call = json!({"call": {
        "id": 3,
        "operation": "key.query.list",
        "network": null,
        "key": null,
        "consent": "none",
        "request": {}
    }});
    let waits = engine.call(call.to_string(), nobody());

    let started = Instant::now();
    let (reply, ()) = std::thread::scope(|scope| {
        let awaited = scope.spawn(|| block_on(waits));
        // The call waits for the signer before the engine stops.
        is_asked
            .recv_timeout(Duration::from_secs(5))
            .expect("the call asks the signer");
        engine.stop();

        (awaited.join().unwrap(), ())
    });

    assert!(
        started.elapsed() >= CLOSING_TIME,
        "{:?}: {reply}",
        started.elapsed()
    );
    let reply = json_of(&reply);
    assert_eq!(reply["id"], 3);
    assert_eq!(reply["error"]["code"], "engine_stopped", "{reply}");
}

#[test]
fn a_call_after_a_stop_is_engine_stopped_and_a_second_stop_returns() {
    let engine = engine_on_the_world(true);
    engine.stop();

    let reply = json_of(&block_on(engine.call(status_call(4), nobody())));
    engine.stop();

    assert_eq!(reply["id"], 4);
    assert_eq!(reply["error"]["code"], "engine_stopped", "{reply}");
    assert_eq!(
        block_on(engine.cancel("{\"cancel\": {\"id\": 4}}".to_owned())),
        None
    );
}

#[test]
fn the_engine_on_the_systems_ports_answers_what_reaches_no_network() {
    let vault = TestVault::start().unwrap();
    let engine = FlutterEngine::start(&localnet_json(), vault.harness().memory()).unwrap();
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

    let keys = json_of(&block_on(engine.call(keys.to_string(), nobody())));
    let elsewhere = json_of(&block_on(engine.call(elsewhere.to_string(), nobody())));
    engine.stop();

    assert_eq!(keys["id"], 1);
    assert_eq!(
        keys["result"]["keys"].as_array().map(Vec::len),
        Some(2),
        "{keys}"
    );
    assert_eq!(elsewhere["error"]["code"], "network_unknown", "{elsewhere}");
}

#[test]
fn wrong_networks_are_refused_at_the_start() {
    let vault = TestVault::start().unwrap();
    let refused = FlutterEngine::start("[{\"name\": \"localnet\"}]", vault.harness().memory())
        .err()
        .expect("the engine does not start");

    assert!(refused.contains("networks_invalid"), "{refused}");
}
