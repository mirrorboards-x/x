//! The terminal's two sources of keys (decision X-27) pass the conformance suite of the signer
//! port with a key of either source (decision X-18), and keep their rules: a label both hold is
//! `key_label_ambiguous`, a vault that is absent or has no daemon gives no keys, a locked vault
//! ends the call, and an approval goes to the source that holds its keys: a list with keys of
//! both sources is two approvals of the one transaction, the vault's first, with the signatures
//! in the list's order, or no signature when either source refuses. The other source here is the
//! substitute signer, as the localnet keys stand beside the vault in the terminal.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use async_trait::async_trait;
use prost::Message as _;
use x_core::{Failure, KeyLabel, PublicKey};
use x_ports::data_keys::BucketId;
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead, open_bucket_keys};
use x_ports_conformance::signer::{OpeningCase, SignerUnderTest, approval, check_signer};
use x_ports_substitute::signer::{
    ScriptedOpening, StubKeyCheck, SubstituteSigner, substitute_public_key,
};
use x_ports_xvault::{TwoSources, XvaultSigner};
use xvault_client::Client;
use xvault_host_test::{
    Answer, Harness, Seen, Setup, TEST_PASSWORD, TEST_PIN, TestVault, TestWindow,
};

use common::{ANOTHER_CHAIN, BUCKET, run, vault_key, vault_opening, verifies, verifies_over};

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
    /// The label of the second key of a list: a key of the other source than `label`'s.
    second_label: String,
    /// The opening the vault made before the suite runs, which opens through the vault alone.
    case: Option<OpeningCase>,
}

#[async_trait(?Send)]
impl SignerUnderTest for TwoSourcesUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(two_sources(self.vault.client(), &[LOCALNET_LABEL]))
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse(&self.label).unwrap()
    }

    /// A key of the other source, so a list of two keys has a key of each source.
    fn second_label(&self) -> Option<KeyLabel> {
        Some(KeyLabel::parse(&self.second_label).unwrap())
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

    fn opening(&mut self) -> Option<OpeningCase> {
        self.case.clone()
    }
}

#[test]
fn the_two_sources_conform_with_a_key_of_the_vault() {
    let vault = TestVault::start().unwrap();
    let label = vault.active_key().label.clone();
    let second_label = LOCALNET_LABEL.to_owned();

    let case = Some(vault_opening(&vault));

    run(check_signer(&mut TwoSourcesUnderTest {
        vault,
        label,
        second_label,
        case,
    }))
    .unwrap();
}

#[test]
fn the_two_sources_conform_with_a_key_of_the_other_source() {
    let vault = TestVault::start().unwrap();
    let label = LOCALNET_LABEL.to_owned();
    let second_label = vault.active_key().label.clone();

    let case = Some(vault_opening(&vault));

    run(check_signer(&mut TwoSourcesUnderTest {
        vault,
        label,
        second_label,
        case,
    }))
    .unwrap();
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
    let no_daemon = Client::socket(directory.path().join("xvault.sock"));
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

/// The other source, which counts the approvals it is asked for and keeps what the vault's
/// window had shown when it was asked.
struct CountingSource {
    signer: SubstituteSigner,
    approvals: Cell<usize>,
    vault_window: TestWindow,
    shown_before: RefCell<Vec<Seen>>,
}

impl CountingSource {
    fn new(vault: &TestVault) -> Self {
        Self {
            signer: SubstituteSigner::with_keys(&[LOCALNET_LABEL]),
            approvals: Cell::new(0),
            vault_window: vault.window().clone(),
            shown_before: RefCell::new(Vec::new()),
        }
    }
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
        self.shown_before
            .borrow_mut()
            .extend(self.vault_window.take_shown());

        self.signer.approve(approval).await
    }

    async fn open_bucket_keys(
        &self,
        opening: &x_ports::signer::BucketOpening,
    ) -> Result<x_ports::signer::OpenedAnswer, x_core::Failure> {
        self.signer.open_bucket_keys(opening).await
    }
}

/// A list with a key of each source is one transaction approved twice: the vault first, which
/// shows the other source's key as another signer by its address, then the other source; the
/// signatures come back in the list's order, each over its own `SignDoc`. A refusal in the vault's
/// window ends the approval before the other source is asked, and a key neither source holds ends
/// it before either is asked: no window opens, and no signature comes back.
#[test]
fn a_list_with_keys_of_both_sources_is_signed_by_the_vault_then_the_other_in_its_order() {
    let vault = TestVault::start().unwrap();
    let other = Rc::new(CountingSource::new(&vault));
    let signer = TwoSources::new(XvaultSigner::new(vault.client()), other.clone(), OTHER);
    let active = vault_key(vault.active_key());
    let tenant = substitute_public_key(LOCALNET_LABEL);
    let nobody = PublicKey::parse_hex(common::NOBODYS_KEY).unwrap();
    vault.window().take_shown();

    let asked = approval(&[tenant, active], vault.chain_id());
    let Approval::Transaction { signers } = &asked;
    let sign_docs: Vec<Vec<u8>> = signers
        .iter()
        .map(|signer| signer.sign_doc.encode_to_vec())
        .collect();
    let approved = run(signer.approve(asked.clone())).unwrap();

    let keys: Vec<PublicKey> = approved
        .signatures
        .iter()
        .map(|signed| signed.public_key)
        .collect();
    assert_eq!(keys, [tenant, active]);
    for (signed, sign_doc) in approved.signatures.iter().zip(&sign_docs) {
        assert!(verifies_over(
            &signed.public_key,
            sign_doc,
            &signed.signature
        ));
    }
    assert_eq!(other.approvals.get(), 1);
    let shown_before: String = other
        .shown_before
        .take()
        .iter()
        .map(|seen| seen.description.clone())
        .collect();
    assert!(
        shown_before.contains(&format!("Other signer: {}", tenant.address())),
        "the vault was asked first and showed the other source's key: {shown_before}"
    );
    assert!(vault.window().take_shown().is_empty());

    vault.window().answer(Answer::Refuse);
    let refused = run(signer.approve(approval(&[tenant, active], vault.chain_id()))).unwrap_err();
    vault.window().answer(Answer::Approve);
    vault.window().take_shown();
    let unknown = run(signer.approve(approval(&[active, nobody], vault.chain_id()))).unwrap_err();
    let shown_for_the_unknown = vault.window().take_shown();

    assert_eq!(refused.code, "window_refused");
    assert_eq!(other.approvals.get(), 1, "the other source was asked");
    assert_eq!(unknown.code, "key_not_found");
    assert!(
        shown_for_the_unknown.is_empty(),
        "{shown_for_the_unknown:?}"
    );
}

/// An opening of a bucket's keys goes to the vault alone (XV-54): the other source, which here is
/// scripted to answer the same bucket with keys no record confirms, is never asked, and a vault
/// without a daemon is the answer, not the other source's `key_not_found`.
#[test]
fn an_opening_of_a_bucket_s_keys_goes_to_the_vault_alone() {
    let vault = TestVault::start().unwrap();
    let case = vault_opening(&vault);
    let other = SubstituteSigner::with_keys(&[LOCALNET_LABEL]).opening(
        BucketId::new(BUCKET),
        ScriptedOpening {
            chain_id: vault.chain_id().to_owned(),
            keys: vec![(2, [0x22; 32]), (1, [0x11; 32])],
        },
    );
    let signer = TwoSources::new(XvaultSigner::new(vault.client()), Rc::new(other), OTHER);

    let opened = run(open_bucket_keys(&signer, &case.opening, &StubKeyCheck)).unwrap();

    let epochs: Vec<u64> = opened.keys().iter().map(|key| key.epoch.get()).collect();
    assert_eq!(epochs, [2, 1]);

    let directory = tempfile::tempdir().unwrap();
    let without_daemon = two_sources(Client::socket(directory.path().join("xvault.sock")), &[]);
    let refused = run(open_bucket_keys(
        &without_daemon,
        &case.opening,
        &StubKeyCheck,
    ))
    .unwrap_err();
    assert_eq!(refused.code, "daemon_not_running");
}
