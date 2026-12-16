//! The delegated key of the vault by its label (decision X-41): the signer the terminal takes
//! when `X_DELEGATED_KEY_LABEL` names one. It lists that one key with its scope, asks the vault
//! to approve only a transaction of that key, which the vault signs without a window when it has
//! the one shape of XV-61, and refuses every label that is no delegated key of the vault with
//! `key_not_found` on every call of the port. Both sources of a delegated key, the file and the
//! label, are no case of the port: the host refuses them before the flow runs (tests/process.rs
//! of x-host-terminal).

mod common;

use std::rc::Rc;

use async_trait::async_trait;
use x_core::{KeyLabel, PublicKey};
use x_ports::signer::{Signer, SignerRead as _};
use x_ports_conformance::signer::{SignerUnderTest, SuiteTransaction, approval_of, check_signer};
use x_ports_xvault::{DelegatedLabelSigner, XvaultSigner};
use xvault_host_test::TestVault;

use common::{
    ANOTHER_CHAIN, DELEGATED, create_service, exec, run, transaction, vault_key, vault_opening,
    vault_with_a_delegated_key, verifies_over,
};

/// The signer of the label `label` over the vault `vault`.
fn by_label(vault: &TestVault, label: &str) -> DelegatedLabelSigner {
    DelegatedLabelSigner::new(XvaultSigner::new(vault.client()), label.to_owned())
}

/// The transaction of the one shape the vault signs without a window, of the delegated key
/// `delegated` for the active key `active`.
fn of_the_one_shape(delegated: &PublicKey, active: &PublicKey) -> SuiteTransaction {
    transaction(
        vec![exec(delegated, vec![create_service(active)])],
        Some(active),
    )
}

/// The list of keys is the label's delegated key alone, with its chain and its scope, though the
/// vault holds an active key and a control key beside it.
#[test]
fn a_label_lists_its_delegated_key_alone_with_its_scope() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let all = run(XvaultSigner::new(vault.client()).keys()).unwrap();
    assert!(all.len() > 1, "{all:?}");
    let signer = by_label(&vault, DELEGATED);

    let keys = run(signer.keys()).unwrap();
    let key = run(signer.key(&KeyLabel::parse(DELEGATED).unwrap())).unwrap();

    let through_the_vault = all
        .into_iter()
        .find(|listed| listed.public_key == delegated)
        .unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0], through_the_vault);
    assert_eq!(key, through_the_vault);
    assert!(key.delegation.is_some(), "{key:?}");
}

/// The key signs its `MsgExec` through the vault without a window: the vault's signature is of
/// the key's own `SignDoc`, and nothing was shown.
#[test]
fn a_label_signs_its_delegated_key_s_msg_exec_without_a_window() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let active = vault_key(vault.active_key());
    let asked = approval_of(
        &of_the_one_shape(&delegated, &active),
        &[delegated],
        vault.chain_id(),
    );
    let x_ports::signer::Approval::Transaction { signers } = &asked;
    let sign_doc = prost::Message::encode_to_vec(&signers[0].sign_doc);
    let signer = by_label(&vault, DELEGATED);

    let approved = run(signer.approve(asked.clone())).unwrap();

    assert_eq!(approved.signatures.len(), 1);
    assert_eq!(approved.signatures[0].public_key, delegated);
    assert!(verifies_over(
        &delegated,
        &sign_doc,
        &approved.signatures[0].signature
    ));
    let shown = vault.window().take_shown();
    assert!(shown.is_empty(), "{shown:?}");
}

/// A label that is no delegated key of the vault ends every call of the port with
/// `key_not_found`: a label no key has, the label of the active key and of the control key, which
/// are keys of the vault but no delegated keys, a label of the wrong shape and the empty label.
/// Nothing is shown.
#[test]
fn a_label_that_is_no_delegated_key_is_key_not_found_on_every_call() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let active = vault_key(vault.active_key());
    let opening = vault_opening(&vault).opening;
    vault.window().take_shown();
    let labels = [
        ("a label no key has", "nobody".to_owned()),
        ("the active key", vault.active_key().label.clone()),
        ("the control key", vault.control_key().label.clone()),
        ("a label of the wrong shape", "Not A Label!".to_owned()),
        ("the empty label", String::new()),
    ];

    for (case, label) in labels {
        let signer = by_label(&vault, &label);
        let asked = approval_of(
            &of_the_one_shape(&delegated, &active),
            &[delegated],
            vault.chain_id(),
        );
        let listed = run(signer.keys()).unwrap_err();
        let found = run(signer.key(&KeyLabel::parse(DELEGATED).unwrap())).unwrap_err();
        let approved = run(signer.approve(asked)).unwrap_err();
        let opened = run(signer.open_bucket_keys(&opening)).unwrap_err();

        for (call, failure) in [
            ("keys", listed),
            ("key", found),
            ("approve", approved),
            ("open_bucket_keys", opened),
        ] {
            assert_eq!(failure.code, "key_not_found", "{case}, {call}");
        }
        let shown = vault.window().take_shown();
        assert!(shown.is_empty(), "{case}: {shown:?}");
    }
}

/// The vault holds a second delegated key, which the label does not name: the list shows the
/// label's key alone, and an approval of the second key is `key_not_found` without a window.
#[test]
fn a_second_delegated_key_of_the_vault_is_no_key_of_the_label_s_signer() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let active = vault_key(vault.active_key());
    let added = run(vault.client().add_key(
        xvault_host_test::TEST_IDENTITY,
        &xvault_client::NewKey::Delegated {
            label: "ci-other".to_owned(),
            messages: vec![common::in_scope()],
            hosting_exec_messages: Vec::new(),
            mesh: None,
        },
        None,
    ))
    .unwrap();
    let other = common::public_key_of(&added);
    vault.window().take_shown();
    let signer = by_label(&vault, DELEGATED);

    let keys = run(signer.keys()).unwrap();
    let found = run(signer.key(&KeyLabel::parse("ci-other").unwrap())).unwrap_err();
    let approved = run(signer.approve(approval_of(
        &of_the_one_shape(&other, &active),
        &[other],
        vault.chain_id(),
    )))
    .unwrap_err();

    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].public_key, delegated);
    assert_eq!(found.code, "key_not_found");
    assert_eq!(approved.code, "key_not_found");
    let shown = vault.window().take_shown();
    assert!(shown.is_empty(), "{shown:?}");
}

/// Under the right label the signer still opens no key of a bucket: that opening is the vault's
/// through its own keys, so a real opening is `key_not_found` and nothing is shown.
#[test]
fn under_its_own_label_the_signer_opens_no_key_of_a_bucket() {
    let (vault, _delegated) = vault_with_a_delegated_key();
    let opening = vault_opening(&vault).opening;
    vault.window().take_shown();
    let signer = by_label(&vault, DELEGATED);

    let opened = run(signer.open_bucket_keys(&opening)).unwrap_err();

    assert_eq!(opened.code, "key_not_found");
    let shown = vault.window().take_shown();
    assert!(shown.is_empty(), "{shown:?}");
}

/// With a label the vault's other keys sign nothing: the active key is no key of the list, and
/// an approval that names it, alone or beside the delegated key, is `key_not_found` before the
/// vault is asked, so no window opens.
#[test]
fn with_a_label_no_other_key_of_the_vault_signs() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let active = vault_key(vault.active_key());
    let signer = by_label(&vault, DELEGATED);

    let found = run(signer.key(&KeyLabel::parse(&vault.active_key().label).unwrap()));
    let alone = run(signer.approve(approval_of(
        &SuiteTransaction::sending_from(&[active]),
        &[active],
        vault.chain_id(),
    )));
    let beside = run(signer.approve(approval_of(
        &of_the_one_shape(&delegated, &active),
        &[delegated, active],
        vault.chain_id(),
    )));

    for (case, result) in [
        ("the active key's label", found.map(|_| ())),
        ("the active key alone", alone.map(|_| ())),
        (
            "the active key beside the delegated key",
            beside.map(|_| ()),
        ),
    ] {
        assert_eq!(result.unwrap_err().code, "key_not_found", "{case}");
    }
    let shown = vault.window().take_shown();
    assert!(shown.is_empty(), "{shown:?}");
}

/// A transaction of the key off the one shape is the vault's `approval_out_of_scope`, as for the
/// signer of the whole vault: the label narrows the keys, not the vault's rules.
#[test]
fn a_transaction_off_the_one_shape_is_the_vault_s_approval_out_of_scope() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let active = vault_key(vault.active_key());
    let bare = transaction(vec![create_service(&active)], Some(&active));
    let signer = by_label(&vault, DELEGATED);

    let refused = run(signer.approve(approval_of(&bare, &[delegated], vault.chain_id())));

    assert_eq!(refused.unwrap_err().code, "approval_out_of_scope");
    let shown = vault.window().take_shown();
    assert!(shown.is_empty(), "{shown:?}");
}

struct LabelUnderTest {
    vault: TestVault,
    active: PublicKey,
}

#[async_trait(?Send)]
impl SignerUnderTest for LabelUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(by_label(&self.vault, DELEGATED))
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse(DELEGATED).unwrap()
    }

    /// A signer of one key has no second.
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

    /// The one shape of a delegated key's transaction, the only one the vault signs for it.
    fn transaction(&self, signers: &[PublicKey]) -> SuiteTransaction {
        of_the_one_shape(&signers[0], &self.active)
    }
}

/// The signer of a label passes the conformance suite of the signer port as the signer of one
/// key that approves only some transactions (X-18, X-41).
#[test]
fn the_signer_of_a_label_conforms() {
    let (vault, _delegated) = vault_with_a_delegated_key();
    let active = vault_key(vault.active_key());

    run(check_signer(&mut LabelUnderTest { vault, active })).unwrap();
}
