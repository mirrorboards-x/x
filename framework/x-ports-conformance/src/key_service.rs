//! The conformance suite of the key service (decision X-39), which the fake key service of
//! `x-ports-substitute` passes, written once against what the port needs of a service: the
//! bytes of its answers. The service signs with a key the suite names, and what it signs it
//! signs as the vectors say: VK-8 (`testdata/keys/upload_vectors.json` of the SDK) for the
//! receipt of a service's keys, and the SDK's `testdata/keys/signing_vectors.json` for the
//! receipt of a secret and the response with an epoch key. The suite replays each vector
//! through the service and compares the bytes of its answer with the vector's, so the port's
//! checks and the real service read the same bytes.

use aura_chain_sdk::aura::keys::v1::{
    EpochKeyResponse, SealedValue, SecretUpload, SecretUploadReceipt, ServiceKeysReceipt,
    ServiceKeysUpload, SignedEpochKeyResponse, SignedSecretUploadReceipt, SignedServiceKeysReceipt,
};
use aura_chain_sdk::aura::secret::v1::MsgSetSecret;
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use aura_chain_sdk::cosmos::tx::v1beta1::{TxBody, TxRaw};
use aura_chain_sdk::signing::digest;
use k256::ecdsa::signature::hazmat::PrehashVerifier;
use k256::ecdsa::{Signature, VerifyingKey};
use pbjson_types::Any;
use prost::{Message, Name};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use x_ports::network::HttpAnswer;

use crate::promises::{Broken, PortNotConforming, Suite, expect, expect_equal};

/// The service's paths (VK-1, SE-14, XS-72).
pub const SERVICE_KEYS_PATH: &str = "/aura/keys/v1/uploads";
pub const SECRET_UPLOAD_PATH: &str = "/aura/secret/v1/uploads";
pub const EPOCH_KEY_PATH: &str = "/aura/xs3/v1/epoch-keys";

/// `testdata/keys/upload_vectors.json` of the SDK: VK-8, copied from `aura-kbs`.
pub const UPLOAD_VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-aura/aura-chain-sdk/testdata/keys/upload_vectors.json"
));

/// `testdata/keys/signing_vectors.json` of the SDK.
pub const SDK_KEYS_VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-aura/aura-chain-sdk/testdata/keys/signing_vectors.json"
));

/// What the suite needs of a key service.
pub trait KeyServiceUnderTest {
    /// A fresh service of the chain `chain_id`, signing with the private key `signing_key`.
    fn start(&mut self, chain_id: &str, signing_key: [u8; 32]);

    /// The service's next answer to the upload of a service's keys has exactly this receipt.
    fn script_service_keys_receipt(&mut self, receipt: ServiceKeysReceipt);

    /// The service's next answer to the upload of a secret has exactly this receipt.
    fn script_secret_upload_receipt(&mut self, receipt: SecretUploadReceipt);

    /// The service's next answer to a request of an epoch key has exactly this response.
    fn script_epoch_key_response(&mut self, response: EpochKeyResponse);

    /// The service's answers to the upload of a service's keys are, from now on, refusals with
    /// `result`: with the upload's fields as far as it knows them, or, with `empty_fields`, with
    /// only the chain and `service` set, as for an upload it could not read.
    fn refuse_service_keys(&mut self, result: &str, empty_fields: bool);

    /// What the service's HTTP entry answers to a POST of `body` to `path`.
    fn post(&mut self, path: &str, body: Vec<u8>) -> HttpAnswer;
}

/// The values of the upload vectors the suite replays.
#[derive(Debug, Deserialize)]
pub struct UploadVectors {
    pub signing_private: String,
    pub signing_public: String,
    pub sealing_public: String,
    pub receipts: Vec<UploadReceipt>,
    pub uploads: Vec<UploadCase>,
}

#[derive(Debug, Deserialize)]
pub struct UploadReceipt {
    pub name: String,
    pub chain_id: String,
    pub service: String,
    pub service_id: u64,
    pub service_key_sha256: String,
    pub result: String,
    pub receipt_bytes: String,
    pub signed_receipt_bytes: String,
}

#[derive(Debug, Deserialize)]
pub struct UploadCase {
    pub name: String,
    /// The `name` of the `service_keys` case whose sealed value the upload carries.
    pub service_keys: String,
    pub upload_bytes: String,
}

/// One vector of the SDK's `signing_vectors.json`.
#[derive(Debug, Deserialize)]
pub struct SdkVector {
    pub name: String,
    pub message: String,
    pub signature: String,
    pub test_private_key: String,
    pub test_public_key: String,
}

/// The upload vectors of VK-8.
pub fn upload_vectors() -> UploadVectors {
    serde_json::from_str(UPLOAD_VECTORS).expect("the upload vectors read")
}

/// The upload of VK-8's case `name`: as the vector says, with its signed delegation of kind
/// SERVICE.
pub fn vector_upload(name: &str) -> ServiceKeysUpload {
    let vectors = upload_vectors();
    let case = vectors
        .uploads
        .iter()
        .find(|case| case.name == name)
        .unwrap_or_else(|| panic!("VK-8 has no upload {name}"));

    ServiceKeysUpload::decode(unhex(&case.upload_bytes).as_slice())
        .expect("the vector's upload reads")
}

/// The vector `name` of the SDK's keys package.
pub fn sdk_vector(name: &str) -> SdkVector {
    let vectors: Vec<SdkVector> =
        serde_json::from_str(SDK_KEYS_VECTORS).expect("the SDK's key vectors read");

    vectors
        .into_iter()
        .find(|vector| vector.name == name)
        .unwrap_or_else(|| panic!("the SDK has no keys vector {name}"))
}

/// Hex of a vector, as bytes.
pub fn unhex(text: &str) -> Vec<u8> {
    hex::decode(text).expect("a vector's hex reads")
}

fn secret_of(text: &str) -> [u8; 32] {
    unhex(text)
        .try_into()
        .expect("a vector's private key has 32 bytes")
}

/// Checks every promise of a key service.
pub fn check_key_service(
    under_test: &mut dyn KeyServiceUnderTest,
) -> Result<(), PortNotConforming> {
    let mut suite = Suite::new("key service");

    suite.record(
        "the_receipts_of_vk8_come_out_as_the_vectors_bytes",
        the_receipts_of_vk8_come_out_as_the_vectors_bytes(under_test),
    );
    suite.record(
        "the_sdk_vectors_of_a_secret_and_an_epoch_key_come_out_as_their_bytes",
        the_sdk_vectors_of_a_secret_and_an_epoch_key_come_out_as_their_bytes(under_test),
    );
    suite.record(
        "an_unscripted_upload_is_accepted_in_a_receipt_that_names_it",
        an_unscripted_upload_is_accepted_in_a_receipt_that_names_it(under_test),
    );
    suite.record(
        "a_set_secret_in_an_exec_is_read_and_a_missing_one_gets_an_empty_receipt",
        a_set_secret_in_an_exec_is_read_and_a_missing_one_gets_an_empty_receipt(under_test),
    );
    suite.record(
        "a_refusal_before_the_keys_open_names_no_key_and_an_empty_one_keeps_the_service",
        a_refusal_before_the_keys_open_names_no_key_and_an_empty_one_keeps_the_service(under_test),
    );
    suite.record(
        "a_body_that_does_not_decode_is_a_400_with_a_code",
        a_body_that_does_not_decode_is_a_400_with_a_code(under_test),
    );
    suite.record(
        "an_unknown_path_is_a_404",
        an_unknown_path_is_a_404(under_test),
    );

    suite.end()
}

pub fn the_receipts_of_vk8_come_out_as_the_vectors_bytes(
    under_test: &mut dyn KeyServiceUnderTest,
) -> Result<(), Broken> {
    let vectors = upload_vectors();
    expect(!vectors.receipts.is_empty(), "VK-8 has receipts")?;
    let upload = unhex(&vectors.uploads[0].upload_bytes);

    for case in &vectors.receipts {
        under_test.start(&case.chain_id, secret_of(&vectors.signing_private));
        let receipt = ServiceKeysReceipt::decode(unhex(&case.receipt_bytes).as_slice())
            .map_err(|error| Broken::new(format!("{}: {error}", case.name)))?;
        expect_equal(
            &format!("{} reads as the vector's fields", case.name),
            (
                receipt.service.as_str(),
                receipt.service_id,
                receipt.result.as_str(),
            ),
            (case.service.as_str(), case.service_id, case.result.as_str()),
        )?;
        under_test.script_service_keys_receipt(receipt);

        let answer = under_test.post(SERVICE_KEYS_PATH, upload.clone());

        expect_equal(&format!("{} status", case.name), answer.status, 200)?;
        expect_equal(
            &format!("{} bytes", case.name),
            hex::encode(&answer.body),
            case.signed_receipt_bytes.clone(),
        )?;
    }

    Ok(())
}

pub fn the_sdk_vectors_of_a_secret_and_an_epoch_key_come_out_as_their_bytes(
    under_test: &mut dyn KeyServiceUnderTest,
) -> Result<(), Broken> {
    let secret = sdk_vector("keys_secret_upload_receipt");
    let receipt = SecretUploadReceipt::decode(unhex(&secret.message).as_slice())
        .map_err(|error| Broken::new(format!("the secret vector: {error}")))?;
    under_test.start(&receipt.chain_id, secret_of(&secret.test_private_key));
    under_test.script_secret_upload_receipt(receipt.clone());
    let answer = under_test.post(SECRET_UPLOAD_PATH, SecretUpload::default().encode_to_vec());
    let expected = SignedSecretUploadReceipt {
        receipt: Some(receipt),
        signature: unhex(&secret.signature).into(),
    };
    expect_equal("the secret receipt's status", answer.status, 200)?;
    expect_equal(
        "the secret receipt's bytes",
        hex::encode(&answer.body),
        hex::encode(expected.encode_to_vec()),
    )?;

    let epoch = sdk_vector("keys_epoch_key_response");
    let response = EpochKeyResponse::decode(unhex(&epoch.message).as_slice())
        .map_err(|error| Broken::new(format!("the epoch vector: {error}")))?;
    under_test.start("aura-1", secret_of(&epoch.test_private_key));
    under_test.script_epoch_key_response(response.clone());
    let answer = under_test.post(
        EPOCH_KEY_PATH,
        aura_chain_sdk::aura::keys::v1::SignedEpochKeyRequest::default().encode_to_vec(),
    );
    let expected = SignedEpochKeyResponse {
        response: Some(response),
        signature: unhex(&epoch.signature).into(),
    };
    expect_equal("the epoch response's status", answer.status, 200)?;
    expect_equal(
        "the epoch response's bytes",
        hex::encode(&answer.body),
        hex::encode(expected.encode_to_vec()),
    )
}

pub fn an_unscripted_upload_is_accepted_in_a_receipt_that_names_it(
    under_test: &mut dyn KeyServiceUnderTest,
) -> Result<(), Broken> {
    let vectors = upload_vectors();
    let case = &vectors.receipts[0];
    let upload = vector_upload("all_fields");
    under_test.start(&case.chain_id, secret_of(&vectors.signing_private));

    let answer = under_test.post(SERVICE_KEYS_PATH, upload.encode_to_vec());

    expect_equal("the status", answer.status, 200)?;
    let signed = SignedServiceKeysReceipt::decode(answer.body.as_slice())
        .map_err(|error| Broken::new(format!("the answer: {error}")))?;
    let receipt = signed
        .receipt
        .ok_or_else(|| Broken::new("the answer has no receipt"))?;
    expect_equal(
        "the receipt names the upload",
        (
            receipt.chain_id.as_str(),
            receipt.service.as_str(),
            receipt.result.as_str(),
        ),
        (case.chain_id.as_str(), upload.service.as_str(), "accepted"),
    )?;
    expect_equal(
        "the receipt names the key of the delegation",
        hex::encode(&receipt.service_key_sha256),
        case.service_key_sha256.clone(),
    )?;
    let public = VerifyingKey::from_sec1_bytes(&unhex(&vectors.signing_public))
        .map_err(|error| Broken::new(format!("the vectors' public key: {error}")))?;
    let signature = Signature::from_slice(&signed.signature)
        .map_err(|error| Broken::new(format!("the signature: {error}")))?;
    let input = aura_chain_sdk::signing::keys::service_keys_receipt_signing_input(&receipt);

    public
        .verify_prehash(&digest(&input), &signature)
        .map_err(|error| Broken::new(format!("the signature does not verify: {error}")))
}

pub fn a_body_that_does_not_decode_is_a_400_with_a_code(
    under_test: &mut dyn KeyServiceUnderTest,
) -> Result<(), Broken> {
    let vectors = upload_vectors();
    under_test.start("aura-localnet-1", secret_of(&vectors.signing_private));

    let answer = under_test.post(SERVICE_KEYS_PATH, vec![0xff; 8]);

    expect_equal("the status", answer.status, 400)?;
    expect_equal(
        "the body",
        String::from_utf8_lossy(&answer.body).into_owned(),
        r#"{"error":"bad_request"}"#.to_owned(),
    )
}

pub fn an_unknown_path_is_a_404(under_test: &mut dyn KeyServiceUnderTest) -> Result<(), Broken> {
    let vectors = upload_vectors();
    under_test.start("aura-localnet-1", secret_of(&vectors.signing_private));

    let answer = under_test.post("/aura/keys/v1/nothing", Vec::new());

    expect_equal("the status", answer.status, 404)?;
    expect_equal(
        "the body",
        String::from_utf8_lossy(&answer.body).into_owned(),
        r#"{"error":"not_found"}"#.to_owned(),
    )
}

/// A secret upload of one `MsgSetSecret` in `messages` of its transaction (SE-14).
fn secret_upload_of(messages: Vec<Any>, value: &SealedValue) -> Vec<u8> {
    let body = TxBody {
        messages,
        ..TxBody::default()
    };
    let tx = TxRaw {
        body_bytes: body.encode_to_vec().into(),
        ..TxRaw::default()
    };

    SecretUpload {
        tx: tx.encode_to_vec().into(),
        value: Some(value.clone()),
    }
    .encode_to_vec()
}

fn receipt_of_secret(answer: &HttpAnswer) -> Result<SecretUploadReceipt, Broken> {
    expect_equal("the status", answer.status, 200)?;

    SignedSecretUploadReceipt::decode(answer.body.as_slice())
        .map_err(|error| Broken::new(format!("the answer: {error}")))?
        .receipt
        .ok_or_else(|| Broken::new("the answer has no receipt"))
}

/// SE-14: the `MsgSetSecret` of an upload may be inside a `MsgExec`; a transaction without one
/// gets a signed receipt with every field but the chain's empty and `upload_hash_mismatch`, not
/// an error.
pub fn a_set_secret_in_an_exec_is_read_and_a_missing_one_gets_an_empty_receipt(
    under_test: &mut dyn KeyServiceUnderTest,
) -> Result<(), Broken> {
    let vector = sdk_vector("keys_secret_upload_receipt");
    let chain_id = SecretUploadReceipt::decode(unhex(&vector.message).as_slice())
        .map_err(|error| Broken::new(format!("the secret vector: {error}")))?
        .chain_id;
    under_test.start(&chain_id, secret_of(&vector.test_private_key));
    let value = SealedValue {
        format: 1,
        enc: vec![7; 32].into(),
        ciphertext: vec![9; 40].into(),
    };
    let set = MsgSetSecret {
        signer: "aura1signer".to_owned(),
        service_id: 5,
        name: "token".to_owned(),
        incarnation: vec![3; 16].into(),
        expected_version: 2,
        content_hash: Sha256::digest(value.encode_to_vec()).to_vec().into(),
        ..MsgSetSecret::default()
    };
    let set_any = Any {
        type_url: MsgSetSecret::type_url(),
        value: set.encode_to_vec().into(),
    };
    let exec = |msgs: Vec<Any>| Any {
        type_url: MsgExec::type_url(),
        value: MsgExec {
            grantee: "aura1grantee".to_owned(),
            msgs,
        }
        .encode_to_vec()
        .into(),
    };

    for (what, messages) in [
        ("plain", vec![set_any.clone()]),
        ("in an exec", vec![exec(vec![set_any.clone()])]),
    ] {
        let receipt = receipt_of_secret(
            &under_test.post(SECRET_UPLOAD_PATH, secret_upload_of(messages, &value)),
        )?;
        expect_equal(
            &format!("the receipt of a set secret {what}"),
            (
                receipt.result.as_str(),
                receipt.name.as_str(),
                receipt.version,
            ),
            ("accepted", "token", 3),
        )?;
    }

    for (what, messages) in [
        ("none", Vec::new()),
        ("an exec without one", vec![exec(Vec::new())]),
    ] {
        let receipt = receipt_of_secret(
            &under_test.post(SECRET_UPLOAD_PATH, secret_upload_of(messages, &value)),
        )?;
        expect_equal(
            &format!("the receipt of an upload with {what}"),
            receipt,
            SecretUploadReceipt {
                chain_id: chain_id.clone(),
                result: "upload_hash_mismatch".to_owned(),
                ..SecretUploadReceipt::default()
            },
        )?;
    }

    Ok(())
}

/// HS-79: a refusal before the keys open, `unseal_failed`, names no key; one of another reason
/// does; an empty refusal keeps the chain and the upload's `service`.
pub fn a_refusal_before_the_keys_open_names_no_key_and_an_empty_one_keeps_the_service(
    under_test: &mut dyn KeyServiceUnderTest,
) -> Result<(), Broken> {
    let vectors = upload_vectors();
    let upload = vector_upload("all_fields");
    let body = upload.encode_to_vec();
    under_test.start(
        &vectors.receipts[0].chain_id,
        secret_of(&vectors.signing_private),
    );
    let receipt_of =
        |under_test: &mut dyn KeyServiceUnderTest| -> Result<ServiceKeysReceipt, Broken> {
            let answer = under_test.post(SERVICE_KEYS_PATH, body.clone());
            expect_equal("the status", answer.status, 200)?;

            SignedServiceKeysReceipt::decode(answer.body.as_slice())
                .map_err(|error| Broken::new(format!("the answer: {error}")))?
                .receipt
                .ok_or_else(|| Broken::new("the answer has no receipt"))
        };

    under_test.refuse_service_keys("unseal_failed", false);
    let unsealed = receipt_of(under_test)?;
    expect(
        unsealed.service_key_sha256.is_empty(),
        "unseal_failed names no key",
    )?;
    under_test.refuse_service_keys("keys_mismatch", false);
    expect(
        !receipt_of(under_test)?.service_key_sha256.is_empty(),
        "keys_mismatch names the key",
    )?;
    under_test.refuse_service_keys("unseal_failed", true);
    let empty = receipt_of(under_test)?;
    expect_equal(
        "the service of an empty refusal",
        empty.service,
        upload.service,
    )?;
    expect(
        empty.service_key_sha256.is_empty() && empty.service_id == 0,
        "an empty refusal has no key and no service id",
    )
}
