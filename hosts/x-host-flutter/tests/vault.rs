//! The app's engine signs through the vault in the app's process (decisions X-23 and X-63,
//! xvault-spec XV-73 and XV-86): contract examples sent over the memory channel to the test
//! vault in one Rust process, without Dart: the keys the vault lists, a call that signs in the
//! vault's window, and a call that ends with the vault's refusal.

mod common;

use futures::channel::mpsc::{UnboundedSender, unbounded};
use futures::executor::block_on;
use serde_json::{Value, json};
use x_core::Network;
use x_host_flutter::{EnginePorts, FlutterEngine, vault_signer};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::chain_node::NodeAccount;
use xvault_host_test::{Answer, TestVault};

use common::vault::vault_key;

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

/// A channel nobody reads: a call of anything but a stream sends nothing on it.
fn nobody() -> UnboundedSender<String> {
    unbounded().0
}

/// `key.query.list`, which reaches no network.
fn key_list_call(id: i64) -> String {
    json!({"call": {
        "id": id,
        "operation": "key.query.list",
        "network": null,
        "key": null,
        "consent": "none",
        "request": {}
    }})
    .to_string()
}

/// `identity.command.create` of the vault's own identity, acted by the vault's control key, the
/// vault's active key as the identity's active key: the vault signs what makes its own keys the
/// keys of an identity (XV-14), and nothing else. Consent given.
fn identity_create_call(id: i64, vault: &TestVault) -> String {
    json!({"call": {
        "id": id,
        "operation": "identity.command.create",
        "network": "localnet",
        "key": vault.control_key().label,
        "consent": "given",
        "request": {
            "name": xvault_host_test::TEST_IDENTITY,
            "active_key": vault.active_key().label,
            "active_key_funds": "1000000"
        }
    }})
    .to_string()
}

/// The app's engine on the world of the examples, whose chain knows the vault's control key as an
/// account with funds, and whose signer is the vault behind `vault`'s memory link.
fn engine_on_the_vault(vault: &TestVault) -> FlutterEngine {
    let connector = vault.harness().memory();
    let control = vault_key(vault.control_key()).address();

    FlutterEngine::start_on(Box::new(move || {
        let world = ExampleWorld::new();
        world.node.set_account(
            &control,
            NodeAccount::base(20, 0, vec![("uakt".to_owned(), 1_000_000_000)]),
        );
        let mut simple = world.simple_ports();
        simple.signer = std::rc::Rc::new(vault_signer(connector));

        Ok(EnginePorts {
            simple,
            networks: world.networks(),
        })
    }))
    .unwrap()
}

/// The engine the app starts, with the networks of the app and the connector of its vault: the
/// vault's keys are the engine's keys, and no key of the engine's own is left.
#[test]
fn the_engine_the_app_starts_lists_the_vault_s_keys_over_the_memory_link() {
    let vault = TestVault::start().unwrap();
    let networks = serde_json::to_string(&Network::built_in_networks()).unwrap();
    let engine = FlutterEngine::start(&networks, vault.harness().memory()).unwrap();

    let reply = json_of(&block_on(engine.call(key_list_call(1), nobody())));
    engine.stop();

    let labels: Vec<&str> = reply["result"]["keys"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"))
        .iter()
        .map(|key| key["label"].as_str().unwrap())
        .collect();
    let mut expected = [
        vault.active_key().label.as_str(),
        vault.control_key().label.as_str(),
    ];
    expected.sort_unstable();
    assert_eq!(reply["id"], 1);
    assert_eq!(labels, expected, "{reply}");
}

/// A call that signs: the vault's window shows the transaction and consents, the vault signs, x
/// verifies the signature and the node takes the transaction.
#[test]
fn a_command_is_signed_by_the_vault_over_the_memory_link() {
    let vault = TestVault::start().unwrap();
    let engine = engine_on_the_vault(&vault);
    vault.window().take_shown();

    let reply = json_of(&block_on(
        engine.call(identity_create_call(2, &vault), nobody()),
    ));
    engine.stop();

    assert_eq!(reply["id"], 2);
    assert_eq!(
        reply["result"]["name"],
        xvault_host_test::TEST_IDENTITY,
        "{reply}"
    );
    assert!(
        reply["result"]["transaction"]["hash"].is_string(),
        "{reply}"
    );
    let shown = vault.window().take_shown();
    assert!(
        !shown.is_empty(),
        "the vault's window showed the transaction"
    );
    let receipts = vault.harness().receipts();
    assert!(
        receipts
            .iter()
            .any(|line| line.contains("\"what\":\"approve\"")),
        "{receipts:?}"
    );
}

/// A call that ends with the vault's refusal: the person refuses in the window, and the call's
/// reply carries the vault's code, `window_refused`, and nothing reached the chain.
#[test]
fn a_refusal_in_the_vault_s_window_ends_the_call_with_the_vault_s_code() {
    let vault = TestVault::start().unwrap();
    let engine = engine_on_the_vault(&vault);
    vault.window().answer(Answer::Refuse);

    let reply = json_of(&block_on(
        engine.call(identity_create_call(3, &vault), nobody()),
    ));
    engine.stop();

    assert_eq!(reply["id"], 3);
    assert_eq!(reply["error"]["code"], "window_refused", "{reply}");
    assert!(reply.get("result").is_none(), "{reply}");
}

/// A vault that stopped is `daemon_not_running` in the reply of a call that needs it, and the
/// engine keeps answering.
#[test]
fn a_vault_that_stopped_is_daemon_not_running_in_the_reply() {
    let vault = TestVault::start().unwrap();
    let networks = serde_json::to_string(&Network::built_in_networks()).unwrap();
    let engine = FlutterEngine::start(&networks, vault.harness().memory()).unwrap();
    drop(vault);

    let reply = json_of(&block_on(engine.call(key_list_call(4), nobody())));
    engine.stop();

    assert_eq!(reply["id"], 4);
    assert_eq!(reply["error"]["code"], "daemon_not_running", "{reply}");
}

/// A call that waits for the vault when the vault stops ends in its reply, and does not hang: the
/// link closed without an answer, which is `answer_unreadable` (a call made after the vault
/// stopped is `daemon_not_running`, as the test above shows).
#[test]
fn a_call_waiting_for_the_vault_when_it_stops_ends_with_answer_unreadable() {
    let vault = TestVault::start().unwrap();
    let engine = engine_on_the_vault(&vault);
    vault.window().answer(Answer::Wait);
    vault.window().take_shown();

    let waiting = engine.call(identity_create_call(5, &vault), nobody());
    let (replied, reply) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = replied.send(block_on(waiting));
    });
    // The vault's window is asked: the call waits for the person.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while vault.window().take_shown().is_empty() {
        assert!(std::time::Instant::now() < deadline, "the window was asked");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    drop(vault);
    let reply = json_of(
        &reply
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the call ended when the vault stopped"),
    );
    engine.stop();

    assert_eq!(reply["id"], 5);
    assert_eq!(reply["error"]["code"], "answer_unreadable", "{reply}");
}
