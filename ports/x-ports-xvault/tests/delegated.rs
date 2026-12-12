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
use std::rc::Rc;
use std::sync::Arc;

use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Delegation, KeyLabel, NamedKey, Network,
    PublicKey,
};
use x_ports::chain::TxMessage;
use x_ports::port_set::{CallBinding, PortSet, SimplePorts};
use x_ports::signer::{Signer as _, SignerRead as _};
use x_ports_conformance::signer::{SuiteTransaction, approval_of};
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::{
    SeededRandomness, SteeredClock, SubstituteAura, SubstituteConnection, SubstituteFiles,
    SubstituteNetwork, SubstituteNode,
};
use x_ports_xvault::XvaultSigner;
use xvault_client::NewKey;
use xvault_host_test::{TEST_IDENTITY, TestVault};

use common::{run, vault_key};

/// The label of the test's delegated key.
const DELEGATED: &str = "ci-demo";

/// The type its scope holds.
fn in_scope() -> String {
    MsgCreateService::type_url()
}

/// The public key of the signing key `key add` answered: it answers a signing key or, for an
/// identity's encryption key, an `encryption_key` instead, which a delegated key never is.
fn public_key_of(added: &xvault_client::KeyAdded) -> PublicKey {
    match &added.key {
        Some(key) => PublicKey::parse_hex(&key.public_key).unwrap(),
        None => panic!("key add answered no signing key: {added:?}"),
    }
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
            hosting_exec_messages: Vec::new(),
            mesh: None,
        },
        None,
    ))
    .unwrap();
    let delegated = public_key_of(&added);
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
            hosting_exec_messages: Vec::new(),
        })
    );
    for other in keys.iter().filter(|listed| listed.public_key != delegated) {
        assert_eq!(other.delegation, None, "{}", other.label);
    }
}

/// A delegated key whose scope holds `MsgHostingExec` is listed with the types its
/// `MsgHostingExec` may execute, as the vault holds them, ascending (XV-58, X-29).
#[test]
fn the_vault_lists_the_inner_types_of_a_hosting_exec_scope() {
    let vault = TestVault::start().unwrap();
    let hosting_exec = "/aura.identity.v1.MsgHostingExec".to_owned();
    let create_deployment = "/aura.deployment.v1beta4.MsgCreateDeployment".to_owned();
    let create_lease = "/aura.market.v1beta5.MsgCreateLease".to_owned();
    run(vault.client().add_key(
        TEST_IDENTITY,
        &NewKey::Delegated {
            label: DELEGATED.to_owned(),
            messages: vec![hosting_exec.clone()],
            hosting_exec_messages: vec![create_lease.clone(), create_deployment.clone()],
            mesh: None,
        },
        None,
    ))
    .unwrap();
    let signer = XvaultSigner::new(vault.client());

    let key = run(signer.key(&KeyLabel::parse(DELEGATED).unwrap())).unwrap();

    assert_eq!(
        key.delegation,
        Some(Delegation {
            identity: TEST_IDENTITY.to_owned(),
            messages: vec![hosting_exec],
            hosting_exec_messages: vec![create_deployment, create_lease],
        })
    );
}

/// The transaction x's chain port builds for a delegated key (X-29), from x's own builder, is
/// signed by the key alone without a window: the delegated key acts for the vault's active key,
/// which the port reads from the substitute node, and its `MsgExec` creates a service there,
/// its fee paid by the active key's allowance.
#[test]
fn a_delegated_key_signs_its_msg_exec_without_a_window() {
    let (vault, delegated) = vault_with_a_delegated_key();
    let active = vault_key(vault.active_key());
    let control = vault_key(vault.control_key());
    let localnet = Network::built_in(LOCALNET).unwrap();
    assert_eq!(localnet.chain_id, vault.chain_id());
    let clock = SteeredClock::new();
    let node = Rc::new(SubstituteNode::new(&localnet.chain_id, 100));
    node.set_account(
        &active.address(),
        NodeAccount::base(1, 0, vec![("uakt".to_owned(), 100_000_000)]),
    );
    let aura = SubstituteAura::mount_on(&node);
    aura.add_identity(TEST_IDENTITY, &control.address(), &active.address());
    // The deposit of the service comes from the hosting account of the identity (SV-9).
    node.set_account(
        &x_ports::chain::identity::hosting_account(1),
        NodeAccount::base(2, 0, vec![("uakt".to_owned(), 10_000_000)]),
    );
    node.set_grant(&active.address(), &delegated.address(), &in_scope(), None);
    node.set_allowance(
        &active.address(),
        &delegated.address(),
        &[("uakt", 1_000_000)],
        None,
        &[MsgExec::type_url()],
    );
    let network = Rc::new(SubstituteNetwork::with_clock(clock.clone()));
    network.place(&localnet.rpc, node.clone());
    let port_set = PortSet::new(SimplePorts {
        network,
        clock: Arc::new(clock),
        files: Rc::new(SubstituteFiles::new()),
        connection: Rc::new(SubstituteConnection::new()),
        randomness: Arc::new(SeededRandomness::new(1)),
        signer: Rc::new(XvaultSigner::new(vault.client())),
    });
    let binding = |keys: Vec<NamedKey>| CallBinding {
        network: Some(localnet.clone()),
        context: Rc::new(CallContext::new(CallContextOptions {
            acting_key: None,
            named_keys: keys,
            cancellation: Cancellation::new(),
        })),
    };
    let label = KeyLabel::parse(DELEGATED).unwrap();

    let submitted = run(async {
        let (reading, _reading_life) = port_set.for_call(binding(Vec::new()));
        let acts_for = reading
            .chain
            .reading()
            .delegated(
                &label,
                Delegation {
                    identity: TEST_IDENTITY.to_owned(),
                    messages: vec![in_scope()],
                    hosting_exec_messages: Vec::new(),
                },
            )
            .await
            .unwrap();
        assert_eq!(acts_for.acts_for, active.address());
        let key = NamedKey {
            label: label.clone(),
            public_key: delegated,
            delegated: Some(acts_for),
        };
        let (ports, _life) = port_set.for_call(binding(vec![key]));
        let messages = vec![TxMessage::of(&MsgCreateService {
            signer: active.address().to_string(),
            name: "billing".to_owned(),
            kind: "xmcp".to_owned(),
            capabilities_hash: vec![0xcd; 32].into(),
            sealed: false,
        })];
        let labels = [label.clone()];
        let estimate = ports
            .chain
            .reading()
            .estimate(&labels, &messages)
            .await
            .unwrap();

        ports.chain.submit(&labels, messages, &estimate).await
    })
    .unwrap();

    assert!(submitted.transaction().is_ok());
    let fee = node.delivered_fees().pop().unwrap();
    assert_eq!(fee.granter, active.address().to_string());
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

/// A delegated key whose scope holds `MsgHostingExec` signs, without a window, a `MsgHostingExec`
/// of its inner types whose messages the hosting account signs, and the vault refuses an inner
/// type off its list with `approval_out_of_scope` (XV-61).
#[test]
fn a_hosting_exec_of_the_key_s_inner_types_is_signed_and_any_other_is_refused() {
    use aura_chain_sdk::aura::deployment::v1::DeploymentId;
    use aura_chain_sdk::aura::deployment::v1beta4::{MsgCloseDeployment, MsgStartGroup};
    use aura_chain_sdk::aura::identity::v1::MsgHostingExec;

    let vault = TestVault::start().unwrap();
    let close = MsgCloseDeployment::type_url();
    let added = run(vault.client().add_key(
        TEST_IDENTITY,
        &NewKey::Delegated {
            label: DELEGATED.to_owned(),
            messages: vec![MsgHostingExec::type_url()],
            hosting_exec_messages: vec![close],
            mesh: None,
        },
        None,
    ))
    .unwrap();
    let delegated = public_key_of(&added);
    vault.window().take_shown();
    let signer = XvaultSigner::new(vault.client());
    let active = vault_key(vault.active_key());
    let hosting_account = x_ports::chain::identity::hosting_account(1).to_string();
    let hosting = |inner: Any| {
        exec(
            &delegated,
            vec![any_of(&MsgHostingExec {
                signer: active.address().to_string(),
                identity_id: 1,
                msgs: vec![inner],
            })],
        )
    };
    let id = DeploymentId {
        owner: hosting_account,
        dseq: 1,
    };
    let asked = |inner: Any| {
        approval_of(
            &transaction(vec![hosting(inner)], Some(&active)),
            &[delegated],
            vault.chain_id(),
        )
    };

    let signed = run(signer.approve(asked(any_of(&MsgCloseDeployment {
        id: Some(id.clone()),
    }))));
    assert!(signed.is_ok(), "{signed:?}");
    let refused = run(signer.approve(asked(any_of(&MsgStartGroup::default())))).unwrap_err();
    assert_eq!(refused.code, "approval_out_of_scope", "{}", refused.message);
    let shown = vault.window().take_shown();
    assert!(shown.is_empty(), "{shown:?}");
}
