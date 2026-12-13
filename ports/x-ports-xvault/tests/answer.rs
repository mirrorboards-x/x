//! The vault's answer to an approval through the port (decision X-26), from a daemon of the
//! test's own on the client's socket: an answer that is not one signature of each key asked for,
//! in the list's order, is the client's `answer_unreadable`; a signature with a high `s`, out of
//! range or that does not verify over its key's `SignDoc` is `vault_signature_invalid`; an answer
//! that checks gives the signatures in the list's order. None of them gives a signature.

mod common;

use std::path::Path;

use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use k256::elliptic_curve::ops::Neg as _;
use prost::Message as _;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::UnixListener;
use x_core::{Failure, PublicKey};
use x_ports::data_keys::{BucketId, DataKey, DataKeyId};
use x_ports::signer::bucket_keys::{EpochRecord, WrappedKey};
use x_ports::signer::{Approval, Approved, BucketOpening, KeyCheck, Signer as _, open_bucket_keys};
use x_ports_conformance::signer::approval;
use x_ports_xvault::XvaultSigner;
use xvault_client::Client;

use common::run;

const CHAIN_ID: &str = "aura-local-1";

fn key(seed: u8) -> (SigningKey, PublicKey) {
    let signing = SigningKey::from_slice(&[seed; 32]).unwrap();
    let point = signing.verifying_key().to_sec1_point(true);

    (signing, PublicKey::from_bytes(point.as_bytes()).unwrap())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The signature of `signing` over `bytes`, as the vault writes it, with a low `s`.
fn signed(signing: &SigningKey, bytes: &[u8]) -> [u8; 64] {
    let signature: EcdsaSignature = signing.sign(bytes);

    signature.normalize_s().to_bytes().into()
}

/// The wire's signature of `public_key`: `signature` in hex.
fn wire(public_key: &PublicKey, signature: &[u8]) -> Value {
    json!({"public_key": hex(public_key.as_bytes()), "signature": hex(signature)})
}

/// What the port gives for `asked` when the daemon on its socket answers every call with the
/// signatures `answer`.
fn approved_with(asked: Approval, answer: Vec<Value>) -> Result<Approved, Failure> {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("xvault.sock");

    run(async move {
        let daemon = answering(&socket, json!({"signatures": answer}));
        let signer = XvaultSigner::new(Client::socket(socket.clone()));
        let (approved, ()) = tokio::join!(signer.approve(asked), daemon);

        approved
    })
}

/// A daemon that answers one call on `socket` with `result`.
fn answering(socket: &Path, result: Value) -> impl Future<Output = ()> + use<> {
    let listener = UnixListener::bind(socket).unwrap();

    async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        let call: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(call["call"]["operation"], "vault.approvals.command.approve");
        let reply = json!({"id": call["call"]["id"], "result": result});
        write
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
    }
}

/// The `SignDoc` bytes of each signer of `asked`, in its order.
fn sign_docs(asked: &Approval) -> Vec<Vec<u8>> {
    let Approval::Transaction { signers } = asked;

    signers
        .iter()
        .map(|signer| signer.sign_doc.encode_to_vec())
        .collect()
}

#[test]
fn an_answer_that_checks_gives_the_signatures_in_the_list_s_order() {
    let (first_signing, first) = key(7);
    let (second_signing, second) = key(8);
    let asked = approval(&[first, second], CHAIN_ID);
    let docs = sign_docs(&asked);
    let signatures = [
        signed(&first_signing, &docs[0]),
        signed(&second_signing, &docs[1]),
    ];

    let approved = approved_with(
        asked,
        vec![wire(&first, &signatures[0]), wire(&second, &signatures[1])],
    )
    .unwrap();

    let given: Vec<(PublicKey, [u8; 64])> = approved
        .signatures
        .iter()
        .map(|signed| (signed.public_key, signed.signature.0))
        .collect();
    assert_eq!(given, [(first, signatures[0]), (second, signatures[1])]);
}

/// The client reads the answer's shape: a signature too few, the keys swapped, another key, or
/// a signature of other than 64 bytes is `answer_unreadable`.
#[test]
fn an_answer_not_of_each_key_in_the_list_s_order_is_the_client_s_answer_unreadable() {
    let (first_signing, first) = key(7);
    let (second_signing, second) = key(8);
    let (_, other) = key(9);
    let asked = approval(&[first, second], CHAIN_ID);
    let docs = sign_docs(&asked);
    let of_the_first = wire(&first, &signed(&first_signing, &docs[0]));
    let of_the_second = wire(&second, &signed(&second_signing, &docs[1]));

    let cases = [
        ("a signature too few", vec![of_the_first.clone()]),
        (
            "the keys swapped",
            vec![of_the_second.clone(), of_the_first.clone()],
        ),
        (
            "another key",
            vec![
                of_the_first.clone(),
                wire(&other, &signed(&second_signing, &docs[1])),
            ],
        ),
        (
            "a signature of 63 bytes",
            vec![
                of_the_first,
                wire(&second, &signed(&second_signing, &docs[1])[..63]),
            ],
        ),
    ];

    for (case, answer) in cases {
        let refused = approved_with(asked.clone(), answer).unwrap_err();

        assert_eq!(
            refused.code, "answer_unreadable",
            "{case}: {}",
            refused.message
        );
    }
}

/// x verifies each signature as the chain will: a high `s`, `r` and `s` out of range, and a
/// signature over another key's `SignDoc` are `vault_signature_invalid`.
#[test]
fn a_signature_that_does_not_check_is_vault_signature_invalid() {
    let (first_signing, first) = key(7);
    let (second_signing, second) = key(8);
    let asked = approval(&[first, second], CHAIN_ID);
    let docs = sign_docs(&asked);
    let of_the_first = wire(&first, &signed(&first_signing, &docs[0]));
    let low = EcdsaSignature::from_slice(&signed(&second_signing, &docs[1])).unwrap();
    let (r, s) = low.split_scalars();
    let high: [u8; 64] = EcdsaSignature::from_scalars(r, s.as_ref().neg())
        .unwrap()
        .to_bytes()
        .into();

    let cases = [
        ("a high s", wire(&second, &high)),
        ("r and s out of range", wire(&second, &[0; 64])),
        (
            "a signature over the first key's SignDoc",
            wire(&second, &signed(&second_signing, &docs[0])),
        ),
    ];

    for (case, second_answer) in cases {
        let refused =
            approved_with(asked.clone(), vec![of_the_first.clone(), second_answer]).unwrap_err();

        assert_eq!(
            refused.code, "vault_signature_invalid",
            "{case}: {}",
            refused.message
        );
    }
}

/// A daemon that answers the one call on `socket`, which must be of `operation`, with the error
/// `code` of the kind `error_type`.
fn refusing(
    socket: &Path,
    operation: &'static str,
    error_type: &'static str,
    code: &'static str,
) -> impl Future<Output = ()> + use<> {
    let listener = UnixListener::bind(socket).unwrap();

    async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        let call: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(call["call"]["operation"], operation);
        let reply = json!({"id": call["call"]["id"], "error": {
            "error_type": error_type, "code": code, "message": "a refusal", "effects": [],
        }});
        write
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
    }
}

struct ConfirmsAll;

impl KeyCheck for ConfirmsAll {
    fn confirms(&self, _: &str, _: DataKeyId, _: &DataKey, _: &[u8; 32]) -> bool {
        true
    }
}

/// What the port gives for an opening of one epoch when the daemon on its socket refuses it with
/// `code`.
fn opened_refused_with(code: &'static str) -> Failure {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("xvault.sock");
    let opening = BucketOpening {
        chain_id: CHAIN_ID.to_owned(),
        bucket: BucketId::new(42),
        records: vec![EpochRecord {
            epoch: 1,
            key_check: [1; 32],
            previous_epoch: 0,
            previous: Vec::new(),
        }],
        wrapped_keys: vec![WrappedKey {
            enc: [3; 32],
            ciphertext: [4; 48],
            tag: [5; 16],
        }],
    };

    run(async move {
        let daemon = refusing(&socket, "vault.buckets.command.open", "forbidden", code);
        let signer = XvaultSigner::new(Client::socket(socket.clone()));
        let (opened, ()) = tokio::join!(open_bucket_keys(&signer, &opening, &ConfirmsAll), daemon);

        opened.unwrap_err()
    })
}

/// A refusal of the vault that an opening never ends with, e.g. the fresh proof of a control key,
/// is `answer_unreadable`; one of its own list keeps its code.
#[test]
fn an_opening_the_daemon_refuses_with_a_code_off_its_list_is_answer_unreadable() {
    let refused = opened_refused_with("secret_wrong");

    assert_eq!(refused.code, "answer_unreadable", "{}", refused.message);
    assert!(
        refused.message.contains("secret_wrong"),
        "{}",
        refused.message
    );
    assert_eq!(opened_refused_with("window_refused").code, "window_refused");
}
