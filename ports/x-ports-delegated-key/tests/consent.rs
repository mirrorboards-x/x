//! The vault's own check of the consent x builds for a delegated key (xvault-spec XV-60, aura-spec
//! MS-92): the messages `grant create` and `grant renew` give the active key to sign, each of the
//! two shapes of a delegation. x builds them with the functions of the chain port the routers
//! use, and `xvault_aura::approval::Approval::check` of the active key judges them: one source of
//! the rules.
//!
//! - a delegated key of any other types keeps today's basic allowance, which the vault takes;
//! - a tranche-key, whose types are exactly `MsgDrawBudget` and `MsgSettleTranche`, gets the two
//!   grants, which the vault takes, and the periodic allowance of MS-92.
//!
//! The vault of this checkout does not know the periodic shape yet: xvault's check of the
//! tranche-key's allowance is in review. Until it lands, the last test says what the vault answers
//! to x's allowance now, the shape of XV-60 it knows. When it lands, that test asserts the vault
//! takes it, and the rest of the file stays as it is.

use aura_chain_sdk::cosmos::authz::v1beta1::GenericAuthorization;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::signing::v1beta1::SignMode;
use aura_chain_sdk::cosmos::tx::v1beta1::mode_info::{Single, Sum};
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, Fee, ModeInfo, SignDoc, SignerInfo, TxBody};
use pbjson_types::Any;
use prost::{Message, Name};
use x_core::{Address, PublicKey};
use x_ports::chain::grants::{
    AllowanceOnChain, DelegatedKey, DelegationGrants, GrantOnChain, allowance_for_exec,
    generic_grant, tranche_key_revocation,
};
use x_ports::clock::UnixTime;
use xvault_aura::approval::{Approval, Given, Signer, VaultKey};
use xvault_aura::chain::ChainId;
use xvault_aura::label::{DelegatedLabel, Generation};
use xvault_aura::name::IdentityName;
use xvault_aura::profile::{Profile, Scope};
use xvault_aura::refusal::Refusal;
use xvault_aura::role::Role;

const CHAIN_ID: &str = "aura-local-1";

/// 2026-12-08T00:00:00Z, the time the vault checks the term at.
const NOW: i64 = 1_796_688_000;

/// 2027-01-10T00:00:00Z, the term of the grants.
const TERM: UnixTime = UnixTime {
    seconds: 1_799_539_200,
    nanoseconds: 0,
};

const DRAW_BUDGET: &str = "/aura.budget.v1.MsgDrawBudget";
const SETTLE_TRANCHE: &str = "/aura.budget.v1.MsgSettleTranche";
const CREATE_SERVICE: &str = "/aura.service.v1.MsgCreateService";

/// The generator point of secp256k1, 2G and 3G: three public keys of the vault's scenarios.
const ACTIVE: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
const TRANCHE: &str = "02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5";
const SERVICE: &str = "02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9";

fn public_key(hex: &str) -> PublicKey {
    PublicKey::parse_hex(hex).unwrap()
}

fn vault_public_key(hex: &str) -> xvault_aura::key::PublicKey {
    xvault_aura::key::PublicKey::from_bytes(public_key(hex).as_bytes()).unwrap()
}

fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

/// The vault's keys: the active key of `demo-7` and two delegated keys of it, the tranche-key
/// `gateway` and `ci`.
fn vault_keys() -> Vec<VaultKey> {
    let identity = || IdentityName::parse("demo-7").unwrap();
    let chain = || ChainId::parse(CHAIN_ID).unwrap();
    let delegated = |label: &str, hex: &str, messages: &[&str]| VaultKey {
        public_key: vault_public_key(hex),
        profile: Profile::delegated(
            identity(),
            DelegatedLabel::parse(label).unwrap(),
            Scope::new(
                &messages
                    .iter()
                    .map(|message| (*message).to_owned())
                    .collect::<Vec<_>>(),
                &[],
            )
            .unwrap(),
            chain(),
        ),
    };

    vec![
        VaultKey {
            public_key: vault_public_key(ACTIVE),
            profile: Profile::of_generation(
                identity(),
                Role::Active,
                Generation::new(1).unwrap(),
                chain(),
            )
            .unwrap(),
        },
        delegated("gateway", TRANCHE, &[DRAW_BUDGET, SETTLE_TRANCHE]),
        delegated("ci", SERVICE, &[CREATE_SERVICE]),
    ]
}

/// What the vault says to the transaction of the active key that carries `messages`.
fn vault_says(messages: Vec<Any>) -> Result<(), Refusal> {
    let active = vault_public_key(ACTIVE);
    let body = TxBody {
        messages,
        ..Default::default()
    };
    let auth_info = AuthInfo {
        signer_infos: vec![SignerInfo {
            public_key: Some(any_of(&PubKey {
                key: active.as_bytes().to_vec().into(),
            })),
            mode_info: Some(ModeInfo {
                sum: Some(Sum::Single(Single {
                    mode: SignMode::Direct as i32,
                })),
            }),
            sequence: 3,
        }],
        fee: Some(Fee {
            amount: vec![aura_chain_sdk::cosmos::base::v1beta1::Coin {
                denom: "uakt".to_owned(),
                amount: "3750".to_owned(),
            }],
            gas_limit: 150_000,
            ..Default::default()
        }),
        ..Default::default()
    };
    let sign_doc = SignDoc {
        body_bytes: body.encode_to_vec().into(),
        auth_info_bytes: auth_info.encode_to_vec().into(),
        chain_id: CHAIN_ID.to_owned(),
        account_number: 7,
    };

    Approval::Transaction {
        signers: vec![Signer {
            public_key: active,
            sign_doc: sign_doc.encode_to_vec(),
        }],
    }
    .check(&vault_keys(), &[], &[], &Given::at(NOW))
    .map(drop)
}

fn address_of(hex: &str) -> Address {
    public_key(hex).address()
}

/// The coins of a limit of `amount` uakt, as `--spend-limit` gives them.
fn limit(amount: &str) -> Vec<aura_chain_sdk::cosmos::base::v1beta1::Coin> {
    vec![aura_chain_sdk::cosmos::base::v1beta1::Coin {
        denom: "uakt".to_owned(),
        amount: amount.to_owned(),
    }]
}

/// What `grant create` signs for `grantee` of `scope`: a grant of each type, and the allowance.
fn create_messages(grantee: &Address, scope: &[&str], expiration: Option<UnixTime>) -> Vec<Any> {
    let granter = address_of(ACTIVE);
    let scope: Vec<String> = scope.iter().map(|message| (*message).to_owned()).collect();
    let mut messages: Vec<Any> = scope
        .iter()
        .map(|message| any_of(&generic_grant(&granter, grantee, message, expiration)))
        .collect();
    messages.push(any_of(&allowance_for_exec(
        &granter,
        grantee,
        &scope,
        limit("5000000"),
        expiration,
    )));

    messages
}

/// What `grant renew` signs for the delegation of `grantee`, which holds `held` of the chain's
/// allowance: each of its grants again, the revocation of its allowance and the allowance again,
/// with the new term and the new limit.
fn renew_messages(
    grantee: &Address,
    scope: &[&str],
    held: Any,
    expiration: Option<UnixTime>,
) -> Vec<Any> {
    let granter = address_of(ACTIVE);
    let owned: Vec<String> = scope.iter().map(|message| (*message).to_owned()).collect();
    let grants: Vec<GrantOnChain> = owned
        .iter()
        .map(|message| GrantOnChain {
            granter: granter.clone(),
            grantee: grantee.clone(),
            authorization: any_of(&GenericAuthorization {
                msg: message.clone(),
            }),
            message: Some(message.clone()),
            expiration: None,
        })
        .collect();
    let allowance = AllowanceOnChain {
        granter: granter.clone(),
        grantee: grantee.clone(),
        allowance: held,
        spend_limit: Vec::new(),
        expiration: None,
        allowed_messages: vec![x_ports::chain::grants::exec_type_url()],
        readable: true,
    };
    let delegated = [DelegatedKey {
        address: grantee.clone(),
        messages: owned,
        hosting_exec_messages: Vec::new(),
    }];
    let delegations = DelegationGrants::of(grants, vec![allowance], &delegated);
    let pair = &delegations.pairs[0];
    let mut messages: Vec<Any> = pair
        .grants
        .iter()
        .map(|grant| any_of(&grant.granted_by(&granter, expiration)))
        .collect();
    messages.push(any_of(
        &pair
            .allowance
            .as_ref()
            .expect("the pair holds its allowance")
            .revoked(),
    ));
    messages.push(any_of(&pair.allowance_granted_by(
        &granter,
        limit("5000000"),
        expiration,
    )));

    messages
}

/// The allowance a key of any types holds on the chain: `MsgExec` over a basic allowance.
fn basic_held(grantee: &Address) -> Any {
    let granter = address_of(ACTIVE);
    allowance_for_exec(
        &granter,
        grantee,
        &[CREATE_SERVICE.to_owned()],
        limit("1000"),
        None,
    )
    .allowance
    .expect("an allowance")
}

/// The allowance a tranche-key holds on the chain after it paid a fee: what the chain set in it.
fn tranche_held() -> Any {
    use aura_chain_sdk::cosmos::feegrant::v1beta1::{AllowedMsgAllowance, PeriodicAllowance};

    let periodic: PeriodicAllowance = serde_json::from_value(serde_json::json!({
        "basic": {"spendLimit": [{"denom": "uakt", "amount": "7000000"}]},
        "period": "86400s",
        "periodSpendLimit": [{"denom": "uakt", "amount": "32000000"}],
        "periodCanSpend": [{"denom": "uakt", "amount": "31000000"}],
        "periodReset": "2026-12-09T00:00:00Z",
    }))
    .unwrap();

    any_of(&AllowedMsgAllowance {
        allowance: Some(any_of(&periodic)),
        allowed_messages: vec![x_ports::chain::grants::exec_type_url()],
    })
}

/// A delegated key of other types gets the basic allowance, in `grant create` and `grant renew`,
/// with a term and without, and the vault takes each.
#[test]
fn what_x_signs_for_a_key_of_other_types_passes_the_vault_check() {
    let grantee = address_of(SERVICE);

    for expiration in [Some(TERM), None] {
        let created = create_messages(&grantee, &[CREATE_SERVICE], expiration);
        if let Err(refusal) = vault_says(created) {
            panic!("create, {expiration:?}: {}", refusal.detail);
        }
        let renewed = renew_messages(
            &grantee,
            &[CREATE_SERVICE],
            basic_held(&grantee),
            expiration,
        );
        if let Err(refusal) = vault_says(renewed) {
            panic!("renew, {expiration:?}: {}", refusal.detail);
        }
    }
}

/// The two grants of a tranche-key, in `grant create` and `grant renew`, with a term and without,
/// are what the vault takes for a delegated key of its scope.
#[test]
fn the_grants_x_signs_for_a_tranche_key_pass_the_vault_check() {
    let grantee = address_of(TRANCHE);

    for expiration in [Some(TERM), None] {
        let created = create_messages(&grantee, &[DRAW_BUDGET, SETTLE_TRANCHE], expiration);
        let grants: Vec<Any> = created.iter().take(2).cloned().collect();
        if let Err(refusal) = vault_says(grants) {
            panic!("create, {expiration:?}: {}", refusal.detail);
        }
        let renewed = renew_messages(
            &grantee,
            &[DRAW_BUDGET, SETTLE_TRANCHE],
            tranche_held(),
            expiration,
        );
        let grants: Vec<Any> = renewed.iter().take(2).cloned().collect();
        if let Err(refusal) = vault_says(grants) {
            panic!("renew, {expiration:?}: {}", refusal.detail);
        }
    }
}

/// The allowance of a tranche-key, in `grant create` and `grant renew`, is the periodic allowance
/// of MS-92 whatever the chain set in the one it replaces, and today's vault, which knows the
/// shape of XV-60 alone, refuses it saying so.
///
/// At the joint cut with xvault, when its check of the tranche-key's allowance lands, this
/// becomes: the vault takes the whole consent, `vault_says(created)` and `vault_says(renewed)`
/// are `Ok` for both terms, and the assertion of the refusal goes.
#[test]
fn what_x_signs_for_a_tranche_key_is_the_periodic_allowance_the_vault_of_this_checkout_does_not_know_yet()
 {
    let grantee = address_of(TRANCHE);

    for expiration in [Some(TERM), None] {
        let created = create_messages(&grantee, &[DRAW_BUDGET, SETTLE_TRANCHE], expiration);
        let renewed = renew_messages(
            &grantee,
            &[DRAW_BUDGET, SETTLE_TRANCHE],
            tranche_held(),
            expiration,
        );
        for (what, messages) in [("create", created), ("renew", renewed)] {
            let refusal = vault_says(messages).unwrap_err();
            assert!(
                refusal.detail.contains("BasicAllowance with a spend limit"),
                "{what}, {expiration:?}: {}",
                refusal.detail
            );
        }
    }
}

/// What `grant revoke` signs for a key of other types is the revocation of each grant and of the
/// allowance, and for a tranche-key the three messages of the vault's rule; the vault takes both.
#[test]
fn what_x_signs_to_revoke_a_delegated_key_passes_the_vault_check() {
    let granter = address_of(ACTIVE);
    let held = |grantee: &Address, message: &str| GrantOnChain {
        granter: granter.clone(),
        grantee: grantee.clone(),
        authorization: any_of(&GenericAuthorization {
            msg: message.to_owned(),
        }),
        message: Some(message.to_owned()),
        expiration: None,
    };

    let service = address_of(SERVICE);
    let allowance = AllowanceOnChain {
        granter: granter.clone(),
        grantee: service.clone(),
        allowance: basic_held(&service),
        spend_limit: limit("1000"),
        expiration: None,
        allowed_messages: vec![x_ports::chain::grants::exec_type_url()],
        readable: true,
    };
    let other = vec![
        any_of(&held(&service, CREATE_SERVICE).revoked().unwrap()),
        any_of(&allowance.revoked()),
    ];
    if let Err(refusal) = vault_says(other) {
        panic!("a key of other types: {}", refusal.detail);
    }

    let tranche = address_of(TRANCHE);
    if let Err(refusal) = vault_says(tranche_key_revocation(&granter, &tranche)) {
        panic!("a tranche-key: {}", refusal.detail);
    }
}
