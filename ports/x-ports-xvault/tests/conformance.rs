//! The vault's signer passes the conformance suite of the signer port on the test vault
//! (decisions X-18 and X-26, xvault-spec XV-26), and keeps the vault's refusals: a refusal in
//! the window is `window_refused`, a dropped approval cancels the vault's call and closes its
//! window, a locked vault is `vault_locked`, and no daemon is `daemon_not_running`. The vault's
//! protocol approves one key per call, so a list of two of its keys is `approval_invalid`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use x_core::{KeyLabel, PublicKey};
use x_ports::signer::{Signer, SignerRead as _};
use x_ports_conformance::signer::{SignerUnderTest, approval, check_signer};
use x_ports_xvault::XvaultSigner;
use xvault_client::Client;
use xvault_host_test::{Answer, TestVault};

use common::{ANOTHER_CHAIN, run, vault_key, verifies};

struct XvaultSignerUnderTest {
    vault: TestVault,
}

#[async_trait(?Send)]
impl SignerUnderTest for XvaultSignerUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(XvaultSigner::new(self.vault.client()))
    }

    /// The active key, which signs after the window's consent.
    fn label(&self) -> KeyLabel {
        KeyLabel::parse(&self.vault.active_key().label).unwrap()
    }

    /// None: the vault approves one key per transaction.
    fn second_label(&self) -> Option<KeyLabel> {
        None
    }

    fn chain_id(&self) -> String {
        self.vault.chain_id().to_owned()
    }

    /// A chain the vault's keys were not made for.
    fn another_chain_id(&self) -> String {
        ANOTHER_CHAIN.to_owned()
    }

    fn local_chain_ids(&self) -> Vec<String> {
        vec![self.vault.chain_id().to_owned()]
    }
}

#[test]
fn the_vault_s_signer_conforms() {
    let vault = TestVault::start().unwrap();

    run(check_signer(&mut XvaultSignerUnderTest { vault })).unwrap();
}

/// The control key signs too, after the content and a fresh proof (XV-14): the test vault's
/// hardware key in software, whose PIN its window types.
#[test]
fn the_control_key_signs_after_its_fresh_proof() {
    let vault = TestVault::start().unwrap();
    let signer = XvaultSigner::new(vault.client());
    let control = vault_key(vault.control_key());

    let approved = run(signer.approve(approval(&[control], vault.chain_id()))).unwrap();

    assert!(verifies(
        &control,
        vault.chain_id(),
        &approved.signatures[0].signature
    ));
}

#[test]
fn a_refusal_in_the_window_is_window_refused() {
    let vault = TestVault::start().unwrap();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    vault.window().answer(Answer::Refuse);

    let refused = run(signer.approve(approval(&[active], vault.chain_id()))).unwrap_err();

    assert_eq!(refused.code, "window_refused");
}

/// Dropping the approval's future cancels the vault's call: its window closes without a
/// consent, the vault's receipt says `cancelled`, and the window's turn is free for the next
/// approval.
#[test]
fn a_dropped_approval_cancels_the_vault_s_call_and_closes_its_window() {
    let vault = TestVault::start().unwrap();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    let asked = || approval(&[active], vault.chain_id());
    vault.window().answer(Answer::Wait);

    let waited = run(async {
        tokio::time::timeout(Duration::from_millis(300), signer.approve(asked())).await
    });
    assert!(waited.is_err(), "the window waits for a person");

    let cancelled = common::eventually(|| {
        vault.harness().receipts().into_iter().find(|line| {
            line.contains("\"what\":\"approve\"") && line.contains("\"code\":\"cancelled\"")
        })
    });
    assert!(cancelled.is_some(), "{:?}", vault.harness().receipts());

    vault.window().answer(Answer::Approve);
    let approved = run(signer.approve(asked())).unwrap();
    assert!(verifies(
        &active,
        vault.chain_id(),
        &approved.signatures[0].signature
    ));
}

#[test]
fn a_locked_vault_is_vault_locked() {
    let vault = TestVault::start().unwrap();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    run(vault.client().lock()).unwrap();

    let listed = run(signer.keys()).unwrap_err();
    let label = KeyLabel::parse(&vault.active_key().label).unwrap();
    let found = run(signer.key(&label)).unwrap_err();
    let approved = run(signer.approve(approval(&[active], vault.chain_id()))).unwrap_err();

    assert_eq!(listed.code, "vault_locked");
    assert_eq!(found.code, "vault_locked");
    assert_eq!(approved.code, "vault_locked");
    assert!(
        listed.message.contains("xvault unlock"),
        "{}",
        listed.message
    );
}

#[test]
fn no_daemon_on_the_socket_is_daemon_not_running() {
    let directory = tempfile::tempdir().unwrap();
    let signer = XvaultSigner::new(Client::new(directory.path().join("xvault.sock")));
    let nobody = PublicKey::parse_hex(common::NOBODYS_KEY).unwrap();

    let listed = run(signer.keys()).unwrap_err();
    let approved = run(signer.approve(approval(&[nobody], "aura-local-1"))).unwrap_err();

    assert_eq!(listed.code, "daemon_not_running");
    assert_eq!(approved.code, "daemon_not_running");
}

/// A list of the vault's two keys, which the vault's protocol cannot carry in one call, is
/// `approval_invalid` before the vault is asked: no window opens.
#[test]
fn a_list_of_two_vault_keys_is_approval_invalid() {
    let vault = TestVault::start().unwrap();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    let control = vault_key(vault.control_key());
    vault.window().take_shown();

    let refused = run(signer.approve(approval(&[active, control], vault.chain_id()))).unwrap_err();

    assert_eq!(refused.code, "approval_invalid");
    assert!(
        refused.message.contains("one key per transaction"),
        "{}",
        refused.message
    );
    assert!(vault.window().take_shown().is_empty());
}
