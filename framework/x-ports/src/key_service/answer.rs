//! What the port believes of an answer of the key service: nothing before its signature checks.
//! The checks are plain functions of bytes, so a test calls them without a network.

use aura_chain_sdk::aura::keys::v1::{
    EpochKeyResponse, SecretUploadReceipt, ServiceKeysReceipt, SignedEpochKeyResponse,
    SignedSecretUploadReceipt, SignedServiceKeysReceipt,
};
use aura_chain_sdk::signing::digest;
use aura_chain_sdk::signing::keys::{
    epoch_key_response_signing_input, secret_upload_receipt_signing_input,
    service_keys_receipt_signing_input,
};
use k256::ecdsa::signature::hazmat::PrehashVerifier;
use k256::ecdsa::{Signature, VerifyingKey};
use prost::Message;
use x_core::{Failure, PublicKey};

use super::KeyServiceError;
use super::failures::{KEY_SERVICE_SIGNATURE_INVALID, KEY_SERVICE_UNAVAILABLE};
use crate::network::HttpAnswer;

/// The result of a receipt the service accepted.
pub const ACCEPTED: &str = "accepted";

fn invalid(reason: impl std::fmt::Display) -> Failure {
    KEY_SERVICE_SIGNATURE_INVALID.failure(format!("the key service's answer is refused: {reason}"))
}

/// The body of a 200 answer. Any other status is no signed receipt, so it proves nothing, even
/// with a body of the form `{"error":"<code>"}`: it is `key_service_unavailable`, with the status
/// and the unsigned code in the message only.
pub(super) fn body_of(answer: HttpAnswer) -> Result<Vec<u8>, KeyServiceError> {
    if answer.status == 200 {
        return Ok(answer.body);
    }

    let said = serde_json::from_slice::<serde_json::Value>(&answer.body)
        .ok()
        .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
        .map_or_else(
            || "no code".to_owned(),
            |code| format!("the unsigned code `{code}`"),
        );

    Err(KEY_SERVICE_UNAVAILABLE
        .failure(format!(
            "the key service answered with the status {} and {said}, which no signature backs, so \
             x takes it for no answer",
            answer.status
        ))
        .into())
}

/// Checks `signature` over `signing_input` with the network's key: 64 bytes of `r || s` in range
/// with a low `s`, secp256k1 over the SHA-256 of the input, which holds the message's domain.
fn check_signature(
    public_key: &PublicKey,
    signing_input: &[u8],
    signature: &[u8],
) -> Result<(), Failure> {
    let signature = Signature::from_slice(signature)
        .map_err(|_| invalid("its signature is missing or is no 64 bytes of r and s"))?;
    if signature.normalize_s() != signature {
        return Err(invalid("its signature has a high s"));
    }
    // A `PublicKey` is always a point of secp256k1 (CR-4), so this does not refuse in practice;
    // it stays a refusal rather than a panic.
    let key = VerifyingKey::from_sec1_bytes(public_key.as_bytes())
        .map_err(|_| invalid("the network's public key is no point of secp256k1"))?;

    key.verify_prehash(&digest(signing_input), &signature)
        .map_err(|_| invalid("its signature does not verify with the network's key in its domain"))
}

/// The signed receipt of an upload of a service's keys: whole, with a valid signature in the
/// domain `aura/keys/service-keys-receipt/v1`.
pub(super) fn service_keys_receipt(
    public_key: &PublicKey,
    body: &[u8],
) -> Result<(SignedServiceKeysReceipt, ServiceKeysReceipt), Failure> {
    let signed = SignedServiceKeysReceipt::decode(body)
        .map_err(|error| invalid(format!("it is no SignedServiceKeysReceipt: {error}")))?;
    let receipt = signed
        .receipt
        .clone()
        .ok_or_else(|| invalid("it holds no receipt"))?;
    check_signature(
        public_key,
        &service_keys_receipt_signing_input(&receipt),
        &signed.signature,
    )?;

    Ok((signed, receipt))
}

/// The signed receipt of an upload of a secret, in the domain `aura/secret/upload-receipt/v1`.
pub(super) fn secret_upload_receipt(
    public_key: &PublicKey,
    body: &[u8],
) -> Result<(SignedSecretUploadReceipt, SecretUploadReceipt), Failure> {
    let signed = SignedSecretUploadReceipt::decode(body)
        .map_err(|error| invalid(format!("it is no SignedSecretUploadReceipt: {error}")))?;
    let receipt = signed
        .receipt
        .clone()
        .ok_or_else(|| invalid("it holds no receipt"))?;
    check_signature(
        public_key,
        &secret_upload_receipt_signing_input(&receipt),
        &signed.signature,
    )?;

    Ok((signed, receipt))
}

/// The signed response of a request of an epoch key, in the domain
/// `aura/xs3/epoch-key-response/v1`.
pub(super) fn epoch_key_response(
    public_key: &PublicKey,
    body: &[u8],
) -> Result<EpochKeyResponse, Failure> {
    let signed = SignedEpochKeyResponse::decode(body)
        .map_err(|error| invalid(format!("it is no SignedEpochKeyResponse: {error}")))?;
    let response = signed
        .response
        .ok_or_else(|| invalid("it holds no response"))?;
    check_signature(
        public_key,
        &epoch_key_response_signing_input(&response),
        &signed.signature,
    )?;

    Ok(response)
}
