//! The terminal's two sources of keys (decision X-27) pass the conformance suite of the signer
//! port with a key of either source (decision X-18), and keep their rules: a label both hold is
//! `key_label_ambiguous`, a vault that is absent or has no daemon gives no keys, a locked vault
//! ends the call, and an approval goes to the source that holds its keys: a list with keys of
//! both sources is two approvals, the vault's first, with the signatures in the list's order.
//! The other source here is the substitute signer, as the localnet keys stand beside the vault in
//! the terminal.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use async_trait::async_trait;
use x_core::{Failure, KeyLabel, PublicKey};
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead};
use x_ports_conformance::signer::{SignerUnderTest, approval, check_signer};
use x_ports_substitute::signer::{SubstituteSigner, substitute_public_key};
use x_ports_xvault::{TwoSources, XvaultSigner};
use xvault_client::Client;
use xvault_host_test::{Harness, Setup, TEST_PASSWORD, TEST_PIN, TestVault, TestWindow};

use common::{ANOTHER_CHAIN, run, vault_key, verifies};

/// The name of the other source in messages, as the terminal names the localnet keys.
const OTHER: &str = "the localnet keys";

/// The label of the other source's key.
const LOCALNET_LABEL: &str = "tenant";

fn two_sources(client: Client, other_labels: &[&str]) -> TwoSources {
    TwoSources::new(
        XvaultSigner::new(client),
        Rc::new(SubstituteSigner::with_keys(other_labels)),
        OTHER,
    )
}

struct TwoSourcesUnderTest {
    vault: TestVault,
    /// The label the suite signs with: the vault's or the other source's.
    label: String,
}

#[async_trait(?Send)]
impl SignerUnderTest for TwoSourcesUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(two_sources(self.vault.client(), &[LOCALNET_LABEL]))
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse(&self.label).unwrap()
    }

    /// None: the vault refuses a transaction of several signers until its protocol takes a
    /// list (xvault-spec XV-63), so a list with a key of each source gets no signature yet.
    fn second_label(&self) -> Option<KeyLabel> {
        None
    }

    fn chain_id(&self) -> String {
        self.vault.chain_id().to_owned()
    }

    fn another_chain_id(&self) -> String {
        ANOTHER_CHAIN.to_owned()
    }

    fn local_chain_ids(&self) -> Vec<String> {
        vec![self.vault.chain_id().to_owned()]
    }
}

#[test]
fn the_two_sources_conform_with_a_key_of_the_vault() {
    let vault = TestVault::start().unwrap();
    let label = vault.active_key().label.clone();

    run(check_signer(&mut TwoSourcesUnderTest { vault, label })).unwrap();
}

#[test]
fn the_two_sources_conform_with_a_key_of_the_other_source() {
    let vault = TestVault::start().unwrap();
    let label = LOCALNET_LABEL.to_owned();

    run(check_signer(&mut TwoSourcesUnderTest { vault, label })).unwrap();
}

#[test]
fn the_keys_are_the_union_of_both_sources() {
    let vault = TestVault::start().unwrap();
    let signer = two_sources(vault.client(), &[LOCALNET_LABEL]);

    let labels: Vec<String> = run(signer.keys())
        .unwrap()
        .into_iter()
        .map(|key| key.label.to_string())
        .collect();

    assert_eq!(
        labels,
        vec![
            vault.active_key().label.clone(),
            vault.control_key().label.clone(),
            LOCALNET_LABEL.to_owned(),
        ]
    );
}

/// A label both sources hold is refused, naming both; so is an approval of a public key both
/// hold. The listing shows both keys.
#[test]
fn a_label_both_sources_hold_is_key_label_ambiguous() {
    let vault = TestVault::start().unwrap();
    let label = vault.active_key().label.clone();
    let signer = two_sources(vault.client(), &[&label]);
    let other_key = substitute_public_key(&label);

    let refused = run(signer.key(&KeyLabel::parse(&label).unwrap())).unwrap_err();
    let listed = run(signer.keys()).unwrap();

    assert_eq!(refused.code, "key_label_ambiguous");
    assert!(
        refused.message.contains("the vault") && refused.message.contains(OTHER),
        "{}",
        refused.message
    );
    assert_eq!(
        listed
            .iter()
            .filter(|key| key.label.as_str() == label)
            .count(),
        2
    );
    assert!(listed.iter().any(|key| key.public_key == other_key));
}

/// A vault with no daemon, or no vault on the device, gives no keys: the other source works,
/// and a label neither holds is `key_not_found`, whose message says why the vault was not asked.
#[test]
fn an_absent_vault_or_no_daemon_gives_no_keys() {
    let directory = tempfile::tempdir().unwrap();
    let no_daemon = Client::new(directory.path().join("xvault.sock"));
    let no_vault = Harness::start(Setup::new(
        Arc::new(TestWindow::new(TEST_PASSWORD, TEST_PIN)),
        TEST_PIN,
    ))
    .unwrap();

    for (client, why) in [
        (no_daemon, "no vault daemon answers"),
        (no_vault.client(), "this device keeps none"),
    ] {
        let signer = two_sources(client, &[LOCALNET_LABEL]);
        let tenant = substitute_public_key(LOCALNET_LABEL);

        let listed = run(signer.keys()).unwrap();
        let found = run(signer.key(&KeyLabel::parse(LOCALNET_LABEL).unwrap())).unwrap();
        let unknown = run(signer.key(&KeyLabel::parse("demo-7_active").unwrap())).unwrap_err();
        let approved = run(signer.approve(approval(&[tenant], "aura-local-1"))).unwrap();

        assert_eq!(listed.len(), 1, "{why}");
        assert_eq!(found.public_key, tenant);
        assert_eq!(unknown.code, "key_not_found");
        assert!(unknown.message.contains(why), "{}", unknown.message);
        assert!(verifies(
            &tenant,
            "aura-local-1",
            &approved.signatures[0].signature
        ));
    }
}

/// A locked vault ends the call, also for a key of the other source, and says to run
/// `xvault unlock`.
#[test]
fn a_locked_vault_ends_the_call() {
    let vault = TestVault::start().unwrap();
    let signer = two_sources(vault.client(), &[LOCALNET_LABEL]);
    let tenant = substitute_public_key(LOCALNET_LABEL);
    run(vault.client().lock()).unwrap();

    let listed = run(signer.keys()).unwrap_err();
    let found = run(signer.key(&KeyLabel::parse(LOCALNET_LABEL).unwrap())).unwrap_err();
    let approved = run(signer.approve(approval(&[tenant], vault.chain_id()))).unwrap_err();

    for refused in [&listed, &found, &approved] {
        assert_eq!(refused.code, "vault_locked");
        assert!(
            refused.message.contains("run `xvault unlock`"),
            "{}",
            refused.message
        );
    }
}

/// An approval goes to the source that holds its public key: the vault's key shows the vault's
/// window, the other source's key does not reach the vault.
#[test]
fn an_approval_goes_to_the_source_that_holds_its_key() {
    let vault = TestVault::start().unwrap();
    let signer = two_sources(vault.client(), &[LOCALNET_LABEL]);
    let active = vault_key(vault.active_key());
    let tenant: PublicKey = substitute_public_key(LOCALNET_LABEL);
    vault.window().take_shown();

    let by_the_vault = run(signer.approve(approval(&[active], vault.chain_id()))).unwrap();
    let shown_for_the_vault = vault.window().take_shown();
    let by_the_other = run(signer.approve(approval(&[tenant], vault.chain_id()))).unwrap();
    let shown_for_the_other = vault.window().take_shown();

    assert!(verifies(
        &active,
        vault.chain_id(),
        &by_the_vault.signatures[0].signature
    ));
    assert!(!shown_for_the_vault.is_empty());
    assert!(verifies(
        &tenant,
        vault.chain_id(),
        &by_the_other.signatures[0].signature
    ));
    assert!(shown_for_the_other.is_empty(), "{shown_for_the_other:?}");
}

/// The other source, which counts the approvals it is asked for.
struct CountingSource {
    signer: SubstituteSigner,
    approvals: Cell<usize>,
}

#[async_trait(?Send)]
impl SignerRead for CountingSource {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        self.signer.keys().await
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        self.signer.key(label).await
    }
}

#[async_trait(?Send)]
impl Signer for CountingSource {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        self.approvals.set(self.approvals.get() + 1);

        self.signer.approve(approval).await
    }
}

/// A list with a key of each source is two approvals, the vault's first: the vault, which
/// signs no transaction of several signers yet (xvault-spec XV-63), refuses with
/// `approval_invalid`, so the other source, listed first, is never asked, and no signature comes
/// back. A key neither source holds ends the approval before either source is asked: no window
/// opens.
#[test]
fn a_list_with_keys_of_both_sources_asks_the_vault_first_and_gets_all_or_nothing() {
    let vault = TestVault::start().unwrap();
    let other = Rc::new(CountingSource {
        signer: SubstituteSigner::with_keys(&[LOCALNET_LABEL]),
        approvals: Cell::new(0),
    });
    let signer = TwoSources::new(XvaultSigner::new(vault.client()), other.clone(), OTHER);
    let active = vault_key(vault.active_key());
    let tenant = substitute_public_key(LOCALNET_LABEL);
    let nobody = PublicKey::parse_hex(common::NOBODYS_KEY).unwrap();
    vault.window().take_shown();

    let unknown = run(signer.approve(approval(&[active, nobody], vault.chain_id()))).unwrap_err();
    let shown_for_the_unknown = vault.window().take_shown();
    let refused = run(signer.approve(approval(&[tenant, active], vault.chain_id()))).unwrap_err();

    assert_eq!(unknown.code, "key_not_found");
    assert!(
        shown_for_the_unknown.is_empty(),
        "{shown_for_the_unknown:?}"
    );
    assert_eq!(refused.code, "approval_invalid");
    assert!(refused.message.contains("the vault"), "{}", refused.message);
    assert_eq!(other.approvals.get(), 0, "the other source was asked");
}
