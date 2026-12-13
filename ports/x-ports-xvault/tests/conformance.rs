//! The vault's signer passes the conformance suite of the signer port on the test vault
//! (decisions X-18 and X-26, xvault-spec XV-26), and keeps the vault's refusals: a refusal in
//! the window is `window_refused`, a dropped approval cancels the vault's call and closes its
//! window, a locked vault is `vault_locked`, and no daemon is `daemon_not_running`. A list of
//! several of its keys is one approval: one call, the transaction shown once, one question by the
//! stronger key, a signature of each key in the list's order (XV-63).

mod common;

use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use prost::Message as _;
use x_core::{KeyLabel, PublicKey};
use x_ports::signer::{Approval, Signer, SignerRead as _};
use x_ports_conformance::signer::{OpeningCase, SignerUnderTest, approval, check_signer};
use x_ports_xvault::XvaultSigner;
use xvault_client::Client;
use xvault_host_test::{Answer, TestVault};

use common::{ANOTHER_CHAIN, run, vault_key, vault_opening, verifies, verifies_over};

struct XvaultSignerUnderTest {
    vault: TestVault,
    /// The opening the vault made once, before the suite runs: the vault remembers the epochs it
    /// made, and the suite's runtime is no place to make them.
    case: Option<OpeningCase>,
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

    /// The control key, which signs after the content and a fresh proof.
    fn second_label(&self) -> Option<KeyLabel> {
        Some(KeyLabel::parse(&self.vault.control_key().label).unwrap())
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

    /// A bucket whose two epochs the vault made, wrapped for the vault's own encryption key.
    fn opening(&mut self) -> Option<OpeningCase> {
        self.case.clone()
    }
}

#[test]
fn the_vault_s_signer_conforms() {
    let vault = TestVault::start().unwrap();

    let case = Some(vault_opening(&vault));

    run(check_signer(&mut XvaultSignerUnderTest { vault, case })).unwrap();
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
    let signer = XvaultSigner::new(Client::socket(directory.path().join("xvault.sock")));
    let nobody = PublicKey::parse_hex(common::NOBODYS_KEY).unwrap();

    let listed = run(signer.keys()).unwrap_err();
    let approved = run(signer.approve(approval(&[nobody], "aura-local-1"))).unwrap_err();

    assert_eq!(listed.code, "daemon_not_running");
    assert_eq!(approved.code, "daemon_not_running");
}

/// A list of the vault's two keys is one approval (XV-63): one call of the vault, one window that
/// shows the transaction and names both keys in the list's order, and one question, by the
/// stronger key: the control key's fresh proof, a PIN of the hardware key, and no consent of the
/// active key of its own. A signature of each key comes back, in the list's order, each over its
/// own `SignDoc`.
#[test]
fn a_list_of_two_vault_keys_is_one_approval_shown_once_and_asked_once_by_the_stronger_key() {
    let vault = TestVault::start().unwrap();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    let control = vault_key(vault.control_key());
    let asked = approval(&[active, control], vault.chain_id());
    let Approval::Transaction { signers } = &asked;
    let sign_docs: Vec<Vec<u8>> = signers
        .iter()
        .map(|signer| signer.sign_doc.encode_to_vec())
        .collect();
    vault.window().take_shown();

    let approved = run(signer.approve(asked.clone())).unwrap();

    let keys: Vec<PublicKey> = approved
        .signatures
        .iter()
        .map(|signed| signed.public_key)
        .collect();
    assert_eq!(keys, [active, control]);
    for (signed, sign_doc) in approved.signatures.iter().zip(&sign_docs) {
        assert!(verifies_over(
            &signed.public_key,
            sign_doc,
            &signed.signature
        ));
    }
    let shown = vault.window().take_shown();
    let [transaction, question] = shown.as_slice() else {
        panic!("one window of the transaction and one question: {shown:?}");
    };
    for (place, key) in [(1, vault.active_key()), (2, vault.control_key())] {
        assert!(
            transaction
                .description
                .contains(&format!("Key {place} of 2: {}", key.label)),
            "{transaction:?}"
        );
    }
    assert!(
        question
            .description
            .contains(&format!("the control key {}", vault.control_key().label)),
        "{question:?}"
    );
    assert!(question.label.contains("PIN"), "{question:?}");
    let receipts = vault.harness().receipts();
    let approvals = receipts
        .iter()
        .filter(|line| line.contains("\"what\":\"approve\""))
        .count();
    assert_eq!(approvals, 1, "one approval of the vault: {receipts:?}");
}
