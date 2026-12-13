//! The vault's signer opens the wrapped keys of an owner bucket (decision X-12, xvault-spec XV-54)
//! through the client's `open_bucket_keys`, on the test vault: the vault opens with an encryption
//! key it holds, after the person consents in its window, and x gives out the keys it checked
//! against each record's `key_check`. The vault's refusals keep their codes, and the codes of a
//! signer's opening are its own list.

mod common;

use x_core::Failure;
use x_ports::signer::bucket_keys::OpenedKeys;
use x_ports::signer::{BucketOpening, open_bucket_keys};
use x_ports_substitute::signer::StubKeyCheck;
use x_ports_xvault::XvaultSigner;
use xvault_client::Client;
use xvault_host_test::{Answer, TestVault};

use common::{run, vault_opening};

fn opened(vault: &TestVault, opening: &BucketOpening) -> Result<OpenedKeys, Failure> {
    run(open_bucket_keys(
        &XvaultSigner::new(vault.client()),
        opening,
        &StubKeyCheck,
    ))
}

#[test]
fn the_vault_opens_every_epoch_its_links_reach_after_the_person_consents() {
    let vault = TestVault::start().unwrap();
    let case = vault_opening(&vault);
    vault.window().take_shown();

    let keys = opened(&vault, &case.opening).unwrap();

    assert_eq!(keys.chain_id(), vault.chain_id());
    let epochs: Vec<u64> = keys.keys().iter().map(|key| key.epoch.get()).collect();
    assert_eq!(epochs, [2, 1]);
    let shown: String = vault
        .window()
        .take_shown()
        .iter()
        .map(|seen| seen.description.clone())
        .collect();
    assert!(
        shown.contains("Give the keys of bucket #42"),
        "the window asks: {shown}"
    );
    assert!(shown.contains("epochs given: 2, 1"), "{shown}");
}

#[test]
fn a_refusal_in_the_window_gives_no_key_and_is_window_refused() {
    let vault = TestVault::start().unwrap();
    let case = vault_opening(&vault);
    vault.window().answer(Answer::Refuse);

    let refused = opened(&vault, &case.opening).unwrap_err();

    assert_eq!(refused.code, "window_refused");
}

/// The vault opens before its window, so a wrapped key none of its keys opens never asks: the
/// vault's `key_not_found`.
#[test]
fn a_wrapped_key_no_vault_key_opens_is_key_not_found() {
    let vault = TestVault::start().unwrap();
    let mut case = vault_opening(&vault);
    case.opening.wrapped_keys[0].ciphertext[0] ^= 1;
    vault.window().take_shown();

    let refused = opened(&vault, &case.opening).unwrap_err();

    assert_eq!(refused.code, "key_not_found");
    assert!(vault.window().take_shown().is_empty(), "no window asked");
}

#[test]
fn a_locked_vault_is_vault_locked() {
    let vault = TestVault::start().unwrap();
    let case = vault_opening(&vault);
    run(vault.client().lock()).unwrap();

    let refused = opened(&vault, &case.opening).unwrap_err();

    assert_eq!(refused.code, "vault_locked");
}

#[test]
fn no_daemon_on_the_socket_is_daemon_not_running() {
    let vault = TestVault::start().unwrap();
    let case = vault_opening(&vault);
    let directory = tempfile::tempdir().unwrap();
    let signer = XvaultSigner::new(Client::socket(directory.path().join("xvault.sock")));

    let refused = run(open_bucket_keys(&signer, &case.opening, &StubKeyCheck)).unwrap_err();

    assert_eq!(refused.code, "daemon_not_running");
}
