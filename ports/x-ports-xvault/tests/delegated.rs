//! A delegated key of the vault through its signer (decision X-29, xvault-spec XV-58, XV-61 and
//! XV-63): its listing carries its scope, its transaction of the one shape the vault signs
//! without asking (one `MsgExec` of which it is the grantee, carrying messages of its scope from
//! the address of an active key of its identity the vault holds, whose address is the fee's
//! granter) is signed without a window, and every other transaction it is asked to sign is
//! `approval_out_of_scope`, also without a window.

mod common;

use aura_chain_sdk::aura::service::v1::{MsgCreateService, MsgDeleteService};
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use aura_chain_sdk::cosmos::tx::v1beta1::{Fee, TxBody};
use pbjson_types::Any;
use prost::{Message, Name};
use x_core::{Delegation, KeyLabel, PublicKey};
use x_ports::signer::{Approval, Signer as _, SignerRead as _};
use x_ports_conformance::signer::{SuiteTransaction, approval_of};
use x_ports_xvault::XvaultSigner;
use xvault_client::NewKey;
use xvault_host_test::{TEST_IDENTITY, TestVault};

use common::{run, vault_key, verifies_over};

/// The label of the test's delegated key.
const DELEGATED: &str = "ci-demo";

/// The type its scope holds.
fn in_scope() -> String {
    MsgCreateService::type_url()
}

/// The test vault with the delegated key [`DELEGATED`] of its identity, whose scope is
/// [`in_scope`], made after the window types the guardian's secret (XV-58); its public key.
fn vault_with_a_delegated_key() -> (TestVault, PublicKey) {
    let vault = TestVault::start().unwrap();
    let added = run(vault.client().add_key(
        TEST_IDENTITY,
        &NewKey::Delegated {
            label: DELEGATED.to_owned(),
            messages: vec![in_scope()],
        },
        None,
    ))
    .unwrap();
    let delegated = PublicKey::parse_hex(&added.key.public_key).unwrap();
    vault.window().take_shown();

    (vault, delegated)
}

fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

fn create_service(signer: &PublicKey) -> Any {
    any_of(&MsgCreateService {
        signer: signer.address().to_string(),
        name: "billing".to_owned(),
        kind: "xmcp".to_owned(),
        capabilities_hash: vec![0xcd; 32].into(),
        sealed: false,
    })
}

fn delete_service(signer: &PublicKey) -> Any {
    any_of(&MsgDeleteService {
        signer: signer.address().to_string(),
        service_id: 1,
    })
}

fn exec(grantee: &PublicKey, messages: Vec<Any>) -> Any {
    any_of(&MsgExec {
        grantee: grantee.address().to_string(),
        msgs: messages,
    })
}

/// The transaction of `messages` whose fee `granter`'s allowance pays, when there is one.
fn transaction(messages: Vec<Any>, granter: Option<&PublicKey>) -> SuiteTransaction {
    SuiteTransaction {
        body: TxBody {
            messages,
            ..Default::default()
        },
        fee: Fee {
            amount: vec![Coin {
                denom: "uakt".to_owned(),
                amount: "3750".to_owned(),
            }],
            gas_limit: 150_000,
            granter: granter.map_or_else(String::new, |key| key.address().to_string()),
            ..Default::default()
        },
    }
}

/// The vault's listing of a delegated key carries its identity and the types of its scope; every
/// other key of the vault has none.
#[test]
fn the_vault_lists_a_delegated_key_with_its_scope() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let signer = XvaultSigner::new(vault.client());

    let key = run(signer.key(&KeyLabel::parse(DELEGATED).unwrap())).unwrap();
    let keys = run(signer.keys()).unwrap();

    assert_eq!(key.public_key, delegated);
    assert_eq!(
        key.delegation,
        Some(Delegation {
            identity: TEST_IDENTITY.to_owned(),
            messages: vec![in_scope()],
        })
    );
    for other in keys.iter().filter(|listed| listed.public_key != delegated) {
        assert_eq!(other.delegation, None, "{}", other.label);
    }
}

/// The transaction x's chain port builds for a delegated key (X-29), signed by the key alone, is
/// signed without a window.
#[test]
fn a_delegated_key_signs_its_msg_exec_without_a_window() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    let asked = approval_of(
        &transaction(
            vec![exec(&delegated, vec![create_service(&active)])],
            Some(&active),
        ),
        &[delegated],
        vault.chain_id(),
    );
    let Approval::Transaction { signers } = &asked;
    let sign_doc = signers[0].sign_doc.encode_to_vec();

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

/// A delegated key's transaction off the one shape is `approval_out_of_scope`, without a window:
/// a type outside its scope inside `MsgExec`, its message bare, a fee no allowance pays, and the
/// key beside another signer.
#[test]
fn a_delegated_key_s_transaction_outside_its_scope_is_approval_out_of_scope() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    let chain_id = vault.chain_id();
    let alone = |messages: Vec<Any>, granter: Option<&PublicKey>| {
        approval_of(&transaction(messages, granter), &[delegated], chain_id)
    };

    let cases = [
        (
            "a type outside its scope",
            alone(
                vec![exec(&delegated, vec![delete_service(&active)])],
                Some(&active),
            ),
        ),
        (
            "its message without MsgExec",
            alone(vec![create_service(&active)], Some(&active)),
        ),
        (
            "a fee without the active key as its granter",
            alone(vec![exec(&delegated, vec![create_service(&active)])], None),
        ),
        (
            "the key beside the active key",
            approval_of(
                &transaction(
                    vec![
                        exec(&delegated, vec![create_service(&active)]),
                        create_service(&active),
                    ],
                    Some(&active),
                ),
                &[delegated, active],
                chain_id,
            ),
        ),
    ];

    for (case, asked) in cases {
        let refused = run(signer.approve(asked)).unwrap_err();

        assert_eq!(
            refused.code, "approval_out_of_scope",
            "{case}: {}",
            refused.message
        );
        let shown = vault.window().take_shown();
        assert!(shown.is_empty(), "{case}: {shown:?}");
    }
}
