//! The key service port (decision X-39): the composed port that talks to the key service of the
//! call's network over HTTP, on the network port. It has one implementation, here, the same on
//! every host; a host never writes it. [`KeyServiceRead`] reads: the request for an epoch key.
//! [`KeyService`] extends it with the two uploads, which change the service and report the network
//! port's `command_sent` (decision X-16).
//!
//! The port of a call is bound to the call's network and its table `keys` (decision X-10) and to
//! the call's own context, built by the port set for every call
//! ([`PortSet::for_call`](crate::port_set::PortSet::for_call)). A network without the table
//! makes every call `key_service_unknown`, before anything is sent. A call of an ended call is
//! `call_ended`.
//!
//! | Call | Way to the service | Network call |
//! |------|--------------------|--------------|
//! | [`KeyService::upload_service_keys`] | `POST /aura/keys/v1/uploads` (VK-1) | changing |
//! | [`KeyService::upload_secret`] | `POST /aura/secret/v1/uploads` (SE-14) | changing |
//! | [`KeyServiceRead::epoch_key`] | `POST /aura/xs3/v1/epoch-keys` (XS-72) | reading |
//!
//! Bodies are protobuf (`application/x-protobuf`) of `aura.keys.v1`. The port believes no
//! answer: every signed answer is checked with the network's `keys.public_key` (secp256k1,
//! 64 bytes `r || s`, low `s`, over the SHA-256 of the answer's domain and its canonical bytes,
//! [`aura_chain_sdk::signing::keys`]) before anything else of it is read, and a message of one
//! domain never passes for another's. Every receipt, a refusal too, must then name the network's
//! chain (and, for a service's keys, the upload's `service`), else `key_service_receipt_mismatch`:
//! a signed answer of another chain or upload, replayed, says nothing here. A receipt that is not
//! `accepted` is `key_service_refused` with the service's code, taken only once its signature
//! and names check; an `accepted` one must name the rest of the upload as well. An answer with
//! another status than 200 has no signature to check: it is `key_service_unavailable`, whatever
//! code its body names. The port stores no key, and nothing of an answer that fails a check
//! leaves it.
//!
//! The failures are in [`failures`]. Whether and when to send an upload again is the caller's:
//! the port sends each upload once.

pub mod failures;

mod answer;

use std::rc::Rc;

use aura_chain_sdk::aura::keys::v1::{
    EpochKeyResponse, SealedValue, SecretUpload, SecretUploadReceipt, ServiceKeysUpload,
    SignedEpochKeyRequest, SignedSecretUploadReceipt, SignedServiceKeysReceipt,
};
use prost::Message;
use sha2::{Digest, Sha256};
use x_core::{Failure, PublicKey};

use self::answer::ACCEPTED;
use self::failures::{KEY_SERVICE_RECEIPT_MISMATCH, KEY_SERVICE_REFUSED, KEY_SERVICE_UNKNOWN};
use crate::network::{CallNetwork, CallNetworkRead, HttpCommand, HttpMethod, HttpRead};
use crate::port_set::BoundCall;

/// The media type of every body of the key service.
const PROTOBUF: &str = "application/x-protobuf";

/// A refusal of the key service: its code, as the service says it (HS-79 for the upload of a
/// service's keys, SE-14 for a secret), taken from a receipt whose signature checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyServiceRefusal {
    pub code: String,
}

/// What a key service call ends with when it does not answer with an accepted receipt:
///
/// - [`KeyServiceError::Refused`]: the service refused, with a valid signature on its receipt
///   that names the upload sent; the caller may act on the code, e.g. send an upload
///   again after `service_not_found` (HS-79);
/// - [`KeyServiceError::Failed`]: anything else, with the code of its failure, e.g.
///   `key_service_unavailable` for an answer without a signature.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyServiceError {
    Refused(KeyServiceRefusal),
    Failed(Failure),
}

impl From<Failure> for KeyServiceError {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

/// A refusal no caller turned into its own code is `key_service_refused`, with the service's
/// code in its message.
impl From<KeyServiceError> for Failure {
    fn from(error: KeyServiceError) -> Self {
        match error {
            KeyServiceError::Failed(failure) => failure,
            KeyServiceError::Refused(refusal) => KEY_SERVICE_REFUSED.failure(format!(
                "the key service refused with `{}`; nothing was accepted",
                refusal.code
            )),
        }
    }
}

/// The upload of a secret (SE-14): the signed transaction with its `MsgSetSecret`, the sealed
/// value whose SHA-256 is the transaction's `content_hash`, and the fields the receipt must
/// name when the service accepts it. The receipt's `content_hash` must be the SHA-256 of the
/// protobuf of `value`, its `chain_id` the call's network's.
#[derive(Debug, Clone, PartialEq)]
pub struct SecretUploadRequest {
    pub tx: Vec<u8>,
    pub value: SealedValue,
    pub service_id: u64,
    pub name: String,
    pub incarnation: Vec<u8>,
    /// `expected_version + 1` of the `MsgSetSecret`.
    pub version: u64,
}

/// The key service of the call's network: where it is and the key that signs its answers.
struct Target {
    chain_id: String,
    url: String,
    public_key: PublicKey,
    /// The network's extra TLS roots, which the calls to its service trust.
    tls_roots: Option<String>,
}

impl Target {
    fn address(&self, path: &str) -> String {
        format!("{}{path}", self.url.trim_end_matches('/'))
    }
}

/// Refuses a receipt that names something other than what was sent.
fn same<T: PartialEq + std::fmt::Debug>(field: &str, receipt: T, sent: T) -> Result<(), Failure> {
    if receipt == sent {
        return Ok(());
    }

    Err(KEY_SERVICE_RECEIPT_MISMATCH.failure(format!(
        "the key service's signed receipt has the {field} {receipt:?}, and the upload has \
         {sent:?}; it is not the answer to this upload"
    )))
}

/// Whether a secret's receipt names the upload: its chain, `service_id`, `name`, `incarnation`,
/// `version` and `content_hash` (the SHA-256 of the sealed value, which names one seal), whatever
/// its result.
fn names_the_upload(
    receipt: &SecretUploadReceipt,
    target: &Target,
    upload: &SecretUploadRequest,
) -> Result<(), Failure> {
    same(
        "chain_id",
        receipt.chain_id.as_str(),
        target.chain_id.as_str(),
    )?;
    same("service_id", receipt.service_id, upload.service_id)?;
    same("name", receipt.name.as_str(), upload.name.as_str())?;
    same(
        "incarnation",
        receipt.incarnation.to_vec(),
        upload.incarnation.clone(),
    )?;
    same("version", receipt.version, upload.version)?;
    same(
        "content_hash",
        receipt.content_hash.to_vec(),
        Sha256::digest(upload.value.encode_to_vec()).to_vec(),
    )
}

/// The key service port of a call, reading.
pub struct KeyServiceRead {
    network: Rc<CallNetworkRead>,
    call: Rc<BoundCall>,
}

impl KeyServiceRead {
    /// The port of the call `call` on its reading network port; only the port set builds one.
    pub(crate) fn bound(network: Rc<CallNetworkRead>, call: Rc<BoundCall>) -> Self {
        Self { network, call }
    }

    /// Where the call's key service is: `call_ended` once the call ended, `network_required`
    /// for a call that reaches no network, `key_service_unknown` for a network without `keys`.
    fn target(&self) -> Result<Target, Failure> {
        self.call.refuse_an_ended_call()?;
        let network = self.call.network()?;
        let keys = network.keys.as_ref().ok_or_else(|| {
            KEY_SERVICE_UNKNOWN.failure(format!(
                "the network `{}` has no key service: its table `keys` is missing, so nothing \
                 was sent",
                network.name
            ))
        })?;
        let public_key = keys.public_key_bytes().map_err(|problem| {
            KEY_SERVICE_UNKNOWN.failure(format!(
                "the network `{}` has no usable key of its key service: its public_key {problem}",
                network.name
            ))
        })?;

        Ok(Target {
            chain_id: network.chain_id.clone(),
            url: keys.url.clone(),
            public_key,
            tls_roots: network.tls_roots.clone(),
        })
    }

    /// The key of one epoch, as the service answers (XS-72): `POST /aura/xs3/v1/epoch-keys` with
    /// the signed request, a reading call. Only the signature of the answer is checked here, in
    /// its domain, with the network's key: the epoch, the request's nonce and the opening of
    /// the key with the request's response key are the caller's. The port stores nothing.
    ///
    /// The nonce of a request is single-use at the service: a request sent again after a lost
    /// answer needs a fresh request, with a new nonce and a new signature, not the same bytes.
    /// The port's own retry of this reading call covers only a call whose answer never
    /// arrived; the caller who lost one builds a new request.
    pub async fn epoch_key(
        &self,
        request: &SignedEpochKeyRequest,
    ) -> Result<EpochKeyResponse, KeyServiceError> {
        let target = self.target()?;
        let answer = self
            .network
            .read(HttpRead {
                method: HttpMethod::Post,
                address: target.address("/aura/xs3/v1/epoch-keys"),
                content_type: PROTOBUF.to_owned(),
                headers: Vec::new(),
                body: request.encode_to_vec(),
                tls_roots: target.tls_roots.clone(),
            })
            .await?;
        let body = answer::body_of(answer)?;

        Ok(answer::epoch_key_response(&target.public_key, &body)?)
    }
}

/// The key service port of a call, full.
pub struct KeyService {
    read: Rc<KeyServiceRead>,
    network: Rc<CallNetwork>,
}

impl KeyService {
    /// The port on the reading port `read`; only the port set builds one.
    pub(crate) fn bound(read: Rc<KeyServiceRead>, network: Rc<CallNetwork>) -> Self {
        Self { read, network }
    }

    /// The reading port this one is built on.
    pub fn reading(&self) -> Rc<KeyServiceRead> {
        self.read.clone()
    }

    /// One upload: the changing call of the network port, which reports `command_sent`, sent
    /// once and never repeated by the port.
    async fn upload(
        &self,
        target: &Target,
        path: &str,
        body: Vec<u8>,
    ) -> Result<Vec<u8>, KeyServiceError> {
        let answer = self
            .network
            .command(HttpCommand {
                address: target.address(path),
                content_type: PROTOBUF.to_owned(),
                headers: Vec::new(),
                body,
                tls_roots: target.tls_roots.clone(),
            })
            .await?;

        answer::body_of(answer)
    }

    /// Uploads the keys of a service (`POST /aura/keys/v1/uploads`, VK-1, HS-77…HS-79). The
    /// answer is a `SignedServiceKeysReceipt`: its signature is checked first, in the domain
    /// `aura/keys/service-keys-receipt/v1`. Then every receipt, a refusal too, must name the
    /// network's chain and the upload's `service`, else `key_service_receipt_mismatch`: a signed
    /// refusal of another upload, replayed, refuses nothing here. A `result` other than
    /// `accepted` is then [`KeyServiceError::Refused`] with it; an `accepted` receipt must also
    /// name the SHA-256 of the key of the upload's delegation, and, when the caller knows the
    /// service's id on the chain (`expected_service_id`), that id.
    ///
    /// The port sends once. What to do after a refusal, e.g. send the upload again after
    /// `service_not_found` or, once, after `delegation_not_yet_valid` (HS-79), is the caller's.
    pub async fn upload_service_keys(
        &self,
        upload: &ServiceKeysUpload,
        expected_service_id: Option<u64>,
    ) -> Result<SignedServiceKeysReceipt, KeyServiceError> {
        let target = self.read.target()?;
        let body = self
            .upload(&target, "/aura/keys/v1/uploads", upload.encode_to_vec())
            .await?;
        let (signed, receipt) = answer::service_keys_receipt(&target.public_key, &body)?;

        same(
            "chain_id",
            receipt.chain_id.as_str(),
            target.chain_id.as_str(),
        )?;
        same("service", receipt.service.as_str(), upload.service.as_str())?;
        if receipt.result != ACCEPTED {
            return Err(KeyServiceError::Refused(KeyServiceRefusal {
                code: receipt.result,
            }));
        }
        let key = upload
            .delegation
            .as_ref()
            .and_then(|delegation| delegation.content.as_ref())
            .map(|content| content.key.to_vec())
            .unwrap_or_default();
        same(
            "service_key_sha256",
            receipt.service_key_sha256.to_vec(),
            Sha256::digest(key).to_vec(),
        )?;
        if let Some(expected) = expected_service_id {
            same("service_id", receipt.service_id, expected)?;
        }

        Ok(signed)
    }

    /// Uploads the sealed value of a secret (`POST /aura/secret/v1/uploads`, SE-14), with the
    /// checks of [`KeyService::upload_service_keys`] in the domain
    /// `aura/secret/upload-receipt/v1`; every receipt, a refusal too, must name the network's
    /// chain and the request's `service_id`, `name`, `incarnation`, `version` and the
    /// `content_hash` of its value, else `key_service_receipt_mismatch`: a signed refusal of
    /// another upload, even an earlier one of the same secret, replayed, answers nothing here,
    /// and neither does a receipt of a service that found no `MsgSetSecret`, which leaves them
    /// empty. The caller
    /// sends the transaction only after this call returns the signed `accepted` receipt.
    pub async fn upload_secret(
        &self,
        upload: &SecretUploadRequest,
    ) -> Result<SignedSecretUploadReceipt, KeyServiceError> {
        let target = self.read.target()?;
        let body = SecretUpload {
            tx: upload.tx.clone().into(),
            value: Some(upload.value.clone()),
        }
        .encode_to_vec();
        let body = self
            .upload(&target, "/aura/secret/v1/uploads", body)
            .await?;
        let (signed, receipt) = answer::secret_upload_receipt(&target.public_key, &body)?;

        // One rule for every result, a refusal too: the receipt names all six fields of the
        // upload (SE-14). A service that found no `MsgSetSecret` leaves them empty, which is no
        // answer to this upload.
        names_the_upload(&receipt, &target, upload)?;
        if receipt.result != ACCEPTED {
            return Err(KeyServiceError::Refused(KeyServiceRefusal {
                code: receipt.result,
            }));
        }

        Ok(signed)
    }
}
