//! The signer of a delegated key's file (decision X-32): a file it cannot take ends every call
//! with `delegated_key_file_invalid`; the listing carries the key's chain and scope; and of every
//! transaction only the one shape of a delegated key, as the vault signs it without asking
//! (xvault-spec XV-61), is signed: the vault's own check refuses each departure from it with the
//! vault's code, the same `SignDoc` bytes the vault refuses.

mod common;

use aura_chain_sdk::aura::service::v1::{
    LeaseId, MsgConfirmBinding, MsgCreateService, MsgSetServiceCapabilities,
};
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, Tip};
use pbjson_types::Timestamp;
use prost::{Message, Name};
use tempfile::TempDir;
use x_core::{Delegation, KeyLabel, PublicKey};
use x_ports::signer::{Approval, Signer, SignerRead, SignsFor};
use x_ports_conformance::signer::{SuiteTransaction, approval_of};
use x_ports_delegated_key::DelegatedKeyFileSigner;

use common::{
    ADDRESS, CHAIN_ID, CREATE_SERVICE, IDENTITY, LABEL, active_key, any_of, delegated_transaction,
    file_json, write_file,
};

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    futures::executor::block_on(future)
}

/// The signer of the file of `json` with the permissions `mode`, in `directory`.
fn signer_of(directory: &TempDir, json: &serde_json::Value, mode: u32) -> DelegatedKeyFileSigner {
    DelegatedKeyFileSigner::new(write_file(directory.path(), "key.json", json, mode))
}

fn the_key() -> PublicKey {
    let directory = TempDir::new().unwrap();
    let signer = signer_of(&directory, &file_json(), 0o600);

    block_on(signer.key(&KeyLabel::parse(LABEL).unwrap()))
        .unwrap()
        .public_key
}

/// The code the file's signer ends `approval` with, or `signed`.
fn outcome(approval: Approval) -> String {
    let directory = TempDir::new().unwrap();
    let signer = signer_of(&directory, &file_json(), 0o600);

    match block_on(signer.approve(approval)) {
        Ok(_) => "signed".to_owned(),
        Err(failure) => failure.code,
    }
}

/// The approval of `transaction` by the file's key alone, for its chain.
fn alone(transaction: &SuiteTransaction) -> Approval {
    approval_of(transaction, &[the_key()], CHAIN_ID)
}

/// The delegated transaction with its `MsgExec` carrying `messages` instead.
fn carrying(messages: Vec<pbjson_types::Any>) -> SuiteTransaction {
    let mut transaction = delegated_transaction(&the_key());
    transaction.body.messages = vec![any_of(&MsgExec {
        grantee: the_key().address().to_string(),
        msgs: messages,
    })];

    transaction
}

fn create_service(signer: &str) -> pbjson_types::Any {
    any_of(&MsgCreateService {
        signer: signer.to_owned(),
        name: "agent".to_owned(),
        kind: "xmcp".to_owned(),
        capabilities_hash: vec![7; 32].into(),
        sealed: false,
    })
}

#[test]
fn a_file_x_cannot_take_is_delegated_key_file_invalid_on_every_call() {
    let directory = TempDir::new().unwrap();
    let with = |field: &str, value: serde_json::Value| {
        let mut json = file_json();
        json[field] = value;
        json
    };
    let mut unknown_field = file_json();
    unknown_field["acts_for"] = serde_json::json!(ADDRESS);
    let cases = [
        ("open to others", file_json(), 0o644),
        (
            "of another format",
            with("format", "xvault/delegated-key/v2".into()),
            0o600,
        ),
        ("with a field the format has not", unknown_field, 0o600),
        ("with no key label", with("label", "Ci Demo".into()), 0o600),
        (
            "with upper-case hex",
            with("private_key", "6A".repeat(32).into()),
            0o600,
        ),
        (
            "with a short private key",
            with("private_key", "66".repeat(31).into()),
            0o600,
        ),
        (
            "with no secp256k1 key",
            with("private_key", "00".repeat(32).into()),
            0o600,
        ),
        (
            "with another key's address",
            with("address", active_key().to_string().into()),
            0o600,
        ),
        (
            "with an upper-case address",
            with("address", ADDRESS.to_uppercase().into()),
            0o600,
        ),
        ("with no chain", with("chain_id", "".into()), 0o600),
        ("with no identity", with("identity", "".into()), 0o600),
        (
            "with a scope the vault does not delegate",
            with(
                "messages",
                serde_json::json!(["/cosmos.bank.v1beta1.MsgSend"]),
            ),
            0o600,
        ),
        ("readable by its owner only, not 0600", file_json(), 0o400),
    ];

    for (case, json, mode) in cases {
        let signer = signer_of(&directory, &json, mode);
        let label = KeyLabel::parse(LABEL).unwrap();
        let codes = [
            block_on(signer.keys()).map(|_| ()).unwrap_err().code,
            block_on(signer.key(&label)).map(|_| ()).unwrap_err().code,
            block_on(signer.approve(alone(&delegated_transaction(&the_key()))))
                .map(|_| ())
                .unwrap_err()
                .code,
        ];

        assert_eq!(codes, ["delegated_key_file_invalid"; 3], "a file {case}");
    }

    let missing = DelegatedKeyFileSigner::new(directory.path().join("no-such-file.json"));
    assert_eq!(
        block_on(missing.keys()).unwrap_err().code,
        "delegated_key_file_invalid"
    );
}

#[test]
fn the_listing_is_the_file_s_key_its_chain_and_its_scope() {
    let directory = TempDir::new().unwrap();
    let signer = signer_of(&directory, &file_json(), 0o600);

    let keys = block_on(signer.keys()).unwrap();
    let [key] = keys.as_slice() else {
        panic!("one key: {keys:?}");
    };

    assert_eq!(key.label.as_str(), LABEL);
    assert_eq!(key.public_key.address().as_str(), ADDRESS);
    assert_eq!(key.signs_for, SignsFor::Chain(CHAIN_ID.to_owned()));
    assert_eq!(
        key.delegation,
        Some(Delegation {
            identity: IDENTITY.to_owned(),
            messages: vec![CREATE_SERVICE.to_owned()],
        })
    );
    let other = block_on(signer.key(&KeyLabel::parse("alice").unwrap())).unwrap_err();
    assert_eq!(other.code, "key_not_found");
}

#[test]
fn the_one_shape_of_a_delegated_key_s_transaction_is_signed_with_a_memo_and_a_timeout_height() {
    let mut transaction = delegated_transaction(&the_key());
    assert_eq!(outcome(alone(&transaction)), "signed");

    transaction.body.memo = "deploy 1.2.0 (main)".to_owned();
    transaction.body.timeout_height = 9_000;
    assert_eq!(outcome(alone(&transaction)), "signed");
}

#[test]
fn every_other_transaction_is_refused_with_the_vault_s_code() {
    let key = the_key();
    let active = active_key().to_string();
    let change = |change: &dyn Fn(&mut SuiteTransaction)| {
        let mut transaction = delegated_transaction(&key);
        change(&mut transaction);
        transaction
    };
    let out = "approval_out_of_scope";
    let not_shown = "message_not_shown";
    let invalid = "approval_invalid";
    let cases: Vec<(&str, SuiteTransaction, &str)> = vec![
        (
            "no MsgExec",
            change(&|tx| tx.body.messages = vec![create_service(&active)]),
            out,
        ),
        (
            "two MsgExec",
            change(&|tx| {
                tx.body.messages = [tx.body.messages.clone(), tx.body.messages.clone()].concat()
            }),
            out,
        ),
        (
            "a MsgExec of another grantee",
            change(&|tx| {
                tx.body.messages = vec![any_of(&MsgExec {
                    grantee: active.clone(),
                    msgs: vec![create_service(&active)],
                })];
            }),
            out,
        ),
        (
            "a grantee in upper case",
            change(&|tx| {
                tx.body.messages = vec![any_of(&MsgExec {
                    grantee: key.address().to_string().to_uppercase(),
                    msgs: vec![create_service(&active)],
                })];
            }),
            not_shown,
        ),
        ("an empty MsgExec", carrying(Vec::new()), out),
        (
            "a type outside the scope",
            carrying(vec![any_of(&MsgSetServiceCapabilities {
                signer: active.clone(),
                ..Default::default()
            })]),
            out,
        ),
        (
            "a message of ID-67",
            carrying(vec![pbjson_types::Any {
                type_url: x_ports::chain::delegation::OUTSIDE_AUTHZ[0].to_owned(),
                value: Vec::new().into(),
            }]),
            out,
        ),
        (
            "a MsgExec inside the MsgExec",
            carrying(vec![any_of(&MsgExec {
                grantee: key.address().to_string(),
                msgs: vec![create_service(&active)],
            })]),
            out,
        ),
        (
            "messages of two signers",
            carrying(vec![
                create_service(&active),
                create_service(&key.address().to_string()),
            ]),
            out,
        ),
        (
            "a signer in upper case",
            carrying(vec![create_service(&active.to_uppercase())]),
            not_shown,
        ),
        (
            "no fee granter",
            change(&|tx| tx.fee.granter = String::new()),
            out,
        ),
        (
            "another fee granter",
            change(&|tx| tx.fee.granter = key.address().to_string()),
            out,
        ),
        (
            "a fee payer",
            change(&|tx| tx.fee.payer = active.clone()),
            out,
        ),
        (
            "a fee amount with a leading zero",
            change(&|tx| tx.fee.amount[0].amount = "03750".to_owned()),
            invalid,
        ),
        (
            "a fee denomination the chain does not write",
            change(&|tx| tx.fee.amount[0].denom = "U".to_owned()),
            invalid,
        ),
        (
            "an extension option",
            change(&|tx| tx.body.extension_options = vec![create_service(&active)]),
            not_shown,
        ),
        (
            "a non-critical extension option",
            change(&|tx| tx.body.non_critical_extension_options = vec![create_service(&active)]),
            not_shown,
        ),
        ("unordered", change(&|tx| tx.body.unordered = true), out),
        (
            "a timeout timestamp",
            change(&|tx| tx.body.timeout_timestamp = Some(Timestamp::default())),
            out,
        ),
        (
            "a memo with a line break",
            change(&|tx| tx.body.memo = "a\nb".to_owned()),
            out,
        ),
    ];

    for (case, transaction, code) in cases {
        assert_eq!(outcome(alone(&transaction)), code, "{case}");
    }
}

#[test]
fn a_tip_or_another_signer_in_the_auth_info_is_refused_with_the_vault_s_code() {
    let key = the_key();
    let transaction = delegated_transaction(&key);
    let nobody = active_key();
    let nobodys_key =
        PublicKey::parse_hex("0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798")
            .unwrap();
    assert_eq!(nobodys_key.address(), nobody);

    let Approval::Transaction { mut signers } =
        approval_of(&transaction, &[key, nobodys_key], CHAIN_ID);
    signers.truncate(1);
    assert_eq!(
        outcome(Approval::Transaction { signers }),
        "approval_out_of_scope",
        "another signer in the auth info"
    );

    let Approval::Transaction { mut signers } = alone(&transaction);
    let mut auth_info = AuthInfo::decode(signers[0].sign_doc.auth_info_bytes.as_ref()).unwrap();
    #[allow(deprecated)]
    {
        auth_info.tip = Some(Tip::default());
    }
    signers[0].sign_doc.auth_info_bytes = auth_info.encode_to_vec().into();
    assert_eq!(
        outcome(Approval::Transaction { signers }),
        "message_not_shown",
        "a tip"
    );

    let Approval::Transaction { mut signers } = alone(&transaction);
    let mut auth_info = AuthInfo::decode(signers[0].sign_doc.auth_info_bytes.as_ref()).unwrap();
    let public_key = auth_info.signer_infos[0].public_key.as_mut().unwrap();
    public_key.value = non_canonical(&public_key.value).into();
    signers[0].sign_doc.auth_info_bytes = auth_info.encode_to_vec().into();
    assert_eq!(
        outcome(Approval::Transaction { signers }),
        "approval_out_of_scope",
        "a public key that is not its canonical protobuf"
    );
}

/// An address inside a message of the scope is read as the vault reads it: a lease's owner in
/// upper case in `MsgConfirmBinding` is `message_not_shown`, for a key whose scope holds it.
#[test]
fn an_address_inside_a_message_of_the_scope_is_canonical() {
    let directory = TempDir::new().unwrap();
    let mut json = file_json();
    json["messages"] = serde_json::json!([CREATE_SERVICE, MsgConfirmBinding::type_url()]);
    let signer = signer_of(&directory, &json, 0o600);
    let active = active_key().to_string();
    let confirm = |owner: &str| {
        carrying(vec![any_of(&MsgConfirmBinding {
            signer: active.clone(),
            service_id: 1,
            lease: Some(LeaseId {
                owner: owner.to_owned(),
                dseq: 1,
                gseq: 1,
                oseq: 1,
                provider: active.clone(),
                bseq: 1,
            }),
        })])
    };
    let code = |transaction: &SuiteTransaction| {
        block_on(signer.approve(alone(transaction)))
            .map_or_else(|failure| failure.code, |_| "signed".to_owned())
    };

    assert_eq!(code(&confirm(&active)), "signed");
    assert_eq!(code(&confirm(&active.to_uppercase())), "message_not_shown");
}

#[test]
fn another_chain_is_key_for_another_chain_and_another_key_key_not_found() {
    let transaction = delegated_transaction(&the_key());
    let nobodys_key =
        PublicKey::parse_hex("0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798")
            .unwrap();

    assert_eq!(
        outcome(approval_of(&transaction, &[the_key()], "aura-1")),
        "key_for_another_chain"
    );
    assert_eq!(
        outcome(approval_of(&transaction, &[nobodys_key], CHAIN_ID)),
        "key_not_found"
    );
}

/// `bytes` with a field the protobuf does not know appended (tag 15, varint 0): the same message
/// read, other bytes than its canonical protobuf.
fn non_canonical(bytes: &[u8]) -> Vec<u8> {
    [bytes, &[0x78, 0x00]].concat()
}

/// Bytes the vault would not read as they are, and an address in upper case, are
/// `approval_out_of_scope`: the body or the auth info that is not its canonical protobuf, the
/// `MsgExec` or a message in it that is not, and the fee's granter in upper case.
#[test]
fn non_canonical_bytes_and_an_upper_case_fee_granter_are_refused_with_the_vault_s_code() {
    let key = the_key();
    let transaction = delegated_transaction(&key);
    let changed = |change: &dyn Fn(&mut x_ports::signer::TransactionSigner)| {
        let Approval::Transaction { mut signers } = alone(&transaction);
        change(&mut signers[0]);
        Approval::Transaction { signers }
    };
    let exec_bytes = transaction.body.messages[0].value.to_vec();
    let exec = MsgExec::decode(exec_bytes.as_slice()).unwrap();
    let inner_changed = {
        let mut inner = exec.msgs[0].clone();
        inner.value = non_canonical(&inner.value).into();
        let mut body = transaction.body.clone();
        body.messages[0].value = MsgExec {
            msgs: vec![inner],
            ..exec.clone()
        }
        .encode_to_vec()
        .into();
        SuiteTransaction {
            body,
            fee: transaction.fee.clone(),
        }
    };
    let exec_changed = {
        let mut body = transaction.body.clone();
        body.messages[0].value = non_canonical(&exec_bytes).into();
        SuiteTransaction {
            body,
            fee: transaction.fee.clone(),
        }
    };
    let mut upper_case_granter = transaction.clone();
    upper_case_granter.fee.granter = active_key().to_string().to_uppercase();

    let cases = [
        (
            "a body that is not canonical",
            changed(&|signer| {
                signer.sign_doc.body_bytes = non_canonical(&signer.sign_doc.body_bytes).into();
            }),
            "approval_invalid",
        ),
        (
            "an auth info that is not canonical",
            changed(&|signer| {
                signer.sign_doc.auth_info_bytes =
                    non_canonical(&signer.sign_doc.auth_info_bytes).into();
            }),
            "approval_invalid",
        ),
        (
            "a MsgExec that is not canonical",
            alone(&exec_changed),
            "message_not_shown",
        ),
        (
            "a message in the MsgExec that is not canonical",
            alone(&inner_changed),
            "message_not_shown",
        ),
        (
            "an upper-case fee granter",
            alone(&upper_case_granter),
            "approval_invalid",
        ),
    ];

    for (case, approval, code) in cases {
        assert_eq!(outcome(approval), code, "{case}");
    }
}

/// The file is opened once, as itself: a symbolic link to a good file, a FIFO, whose open would
/// wait for a writer, and an empty name are `delegated_key_file_invalid`, at once and on every
/// call; a link in the directories above the file is followed.
#[test]
fn a_symbolic_link_a_fifo_or_an_empty_name_is_delegated_key_file_invalid() {
    let directory = TempDir::new().unwrap();
    let file = write_file(directory.path(), "key.json", &file_json(), 0o600);
    let link = directory.path().join("link.json");
    std::os::unix::fs::symlink(&file, &link).unwrap();

    let fifo = directory.path().join("fifo.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    std::fs::set_permissions(&fifo, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let started = std::time::Instant::now();

    for signer in [
        DelegatedKeyFileSigner::new(link),
        DelegatedKeyFileSigner::new(fifo),
        DelegatedKeyFileSigner::new(std::path::PathBuf::new()),
    ] {
        assert_eq!(
            block_on(signer.keys()).unwrap_err().code,
            "delegated_key_file_invalid"
        );
        let approved = block_on(signer.approve(alone(&delegated_transaction(&the_key()))));
        assert_eq!(approved.unwrap_err().code, "delegated_key_file_invalid");
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5));

    let linked_directory = directory.path().join("linked");
    std::os::unix::fs::symlink(directory.path(), &linked_directory).unwrap();
    let through_a_link = DelegatedKeyFileSigner::new(linked_directory.join("key.json"));
    assert_eq!(block_on(through_a_link.keys()).unwrap().len(), 1);
}
