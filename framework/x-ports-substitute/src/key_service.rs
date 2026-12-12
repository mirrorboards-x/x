//! A fake key service (decision X-39) on the substitute network: it answers the three routes of
//! the port as the real service does (`aura-kbs`, HS-76…HS-79), signed with a test key, so the
//! port runs on it as on a service. The test places it at the network's `keys.url`
//! ([`FakeKeyService::place_on`]) and puts the table [`FakeKeyService::keys_table`] in the
//! network.
//!
//! By default it signs with the key of the VK-8 vectors of `aura-kbs` ([`TEST_SIGNING_KEY`]), so
//! what it signs is what the vectors say, byte for byte: the suite
//! `x_ports_conformance::key_service` replays them. It answers each route as it should
//! ([`Behaviour::Honest`]); a test sets another behaviour per route
//! ([`FakeKeyService::behave`]): a refusal of the service, a signature that does not check, an
//! error of the HTTP entry. A test may also script the exact message of the next answer of a
//! route, which the fake then signs as the route's behaviour says.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use aura_chain_sdk::aura::keys::v1::epoch_key_request::Proof;
use aura_chain_sdk::aura::keys::v1::{
    EpochKeyResponse, SecretUpload, SecretUploadReceipt, ServiceKeysReceipt, ServiceKeysUpload,
    SignedEpochKeyRequest, SignedEpochKeyResponse, SignedSecretUploadReceipt,
    SignedServiceKeysReceipt,
};
use aura_chain_sdk::aura::secret::v1::MsgSetSecret;
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use aura_chain_sdk::cosmos::tx::v1beta1::{TxBody, TxRaw};
use aura_chain_sdk::signing::keys::{
    DOMAIN_EPOCH_KEY_RESPONSE, DOMAIN_SECRET_UPLOAD_RECEIPT, DOMAIN_SERVICE_KEYS_RECEIPT,
};
use aura_chain_sdk::signing::{SIGNATURE_LENGTH, digest};
use k256::NonZeroScalar;
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::ecdsa::{Signature, SigningKey};
use prost::{Message, Name};
use sha2::{Digest, Sha256};
use x_core::network::Keys;
use x_ports::network::HttpAnswer;

use crate::network::{ReceivedCall, ServerAnswer, SubstituteNetwork, SubstituteServer};

/// The `signing_private` of `testdata/keys/upload_vectors.json` of the SDK, the key of VK-8:
/// the fake's signing key unless a test gives another.
pub const TEST_SIGNING_KEY: [u8; 32] = [
    0xc9, 0xaf, 0xa9, 0xd8, 0x45, 0xba, 0x75, 0x16, 0x6b, 0x5c, 0x21, 0x57, 0x67, 0xb1, 0xd6, 0x93,
    0x4e, 0x50, 0xc3, 0xdb, 0x36, 0xe8, 0x9b, 0x12, 0x7b, 0x8a, 0x62, 0x2b, 0x12, 0x0f, 0x67, 0x21,
];

/// The X25519 key values are sealed to (`sealing_public` of the VK-8 vectors); the fake never
/// opens anything sealed to it.
pub const TEST_SEALING_PUBLIC_KEY: &str =
    "1c9fd88f45606d932a80c71824ae151d15d73e77de38e8e000852e614fae7019";

/// The `server_time` of the fake's epoch key responses, in seconds.
pub const TEST_SERVER_TIME: u64 = 1_700_000_000;

/// The service id the fake gives a service it accepts.
pub const TEST_SERVICE_ID: u64 = 42;

/// The three routes of the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Route {
    /// `POST /aura/keys/v1/uploads` (VK-1).
    ServiceKeys,
    /// `POST /aura/secret/v1/uploads` (SE-14).
    SecretUpload,
    /// `POST /aura/xs3/v1/epoch-keys` (XS-72).
    EpochKey,
}

impl Route {
    pub fn path(self) -> &'static str {
        match self {
            Self::ServiceKeys => "/aura/keys/v1/uploads",
            Self::SecretUpload => "/aura/secret/v1/uploads",
            Self::EpochKey => "/aura/xs3/v1/epoch-keys",
        }
    }

    fn of_path(path: &str) -> Option<Self> {
        [Self::ServiceKeys, Self::SecretUpload, Self::EpochKey]
            .into_iter()
            .find(|route| route.path() == path)
    }

    fn domain(self) -> &'static str {
        match self {
            Self::ServiceKeys => DOMAIN_SERVICE_KEYS_RECEIPT,
            Self::SecretUpload => DOMAIN_SECRET_UPLOAD_RECEIPT,
            Self::EpochKey => DOMAIN_EPOCH_KEY_RESPONSE,
        }
    }
}

/// How the fake answers on a route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Behaviour {
    /// Answers as the service does, accepting.
    Honest,
    /// A signed receipt of the upload with this result, the fields of the upload kept, except
    /// the service's id for `service_not_found` (HS-79). On the route of epoch keys it is
    /// [`Behaviour::Honest`].
    Refuse(String),
    /// A signed receipt with this result and every field empty but the chain's (SE-14: the
    /// fields the service did not recognise). On the route of epoch keys it is
    /// [`Behaviour::Honest`].
    RefuseEmpty(String),
    /// Signs in another domain than the route's.
    WrongDomain(String),
    /// Signs with another private key than the network's.
    AnotherKey([u8; 32]),
    /// Flips one bit of the signature.
    FlippedSignature,
    /// Signs, then negates `s`: a signature that verifies, with a high `s`.
    HighS,
    /// Leaves the signature empty.
    Unsigned,
    /// Answers with an error of the HTTP entry: `{"error":"<code>"}`, or, for an empty code, a
    /// body that is no JSON.
    HttpError { status: u16, code: String },
    /// Answers 200 with a body that is no protobuf.
    Garbage,
}

/// The fake service.
pub struct FakeKeyService {
    chain_id: String,
    signing_key: SigningKey,
    state: RefCell<State>,
}

#[derive(Default)]
struct State {
    /// The address the fake was placed at, to find the route of a call.
    url: Option<String>,
    behaviours: BTreeMap<Route, Behaviour>,
    receipt: Option<ServiceKeysReceipt>,
    secret: Option<SecretUploadReceipt>,
    epoch: Option<EpochKeyResponse>,
}

/// What the fake would answer, before it is signed.
enum Answered {
    ServiceKeys(ServiceKeysReceipt),
    Secret(SecretUploadReceipt),
    Epoch(EpochKeyResponse),
}

impl Answered {
    fn bytes(&self) -> Vec<u8> {
        match self {
            Self::ServiceKeys(message) => message.encode_to_vec(),
            Self::Secret(message) => message.encode_to_vec(),
            Self::Epoch(message) => message.encode_to_vec(),
        }
    }

    /// The signed answer's body: the message and its signature.
    fn signed(&self, signature: Vec<u8>) -> Vec<u8> {
        let signature = signature.into();

        match self {
            Self::ServiceKeys(message) => SignedServiceKeysReceipt {
                receipt: Some(message.clone()),
                signature,
            }
            .encode_to_vec(),
            Self::Secret(message) => SignedSecretUploadReceipt {
                receipt: Some(message.clone()),
                signature,
            }
            .encode_to_vec(),
            Self::Epoch(message) => SignedEpochKeyResponse {
                response: Some(message.clone()),
                signature,
            }
            .encode_to_vec(),
        }
    }
}

fn json_error(status: u16, code: &str) -> HttpAnswer {
    HttpAnswer {
        status,
        body: format!(r#"{{"error":"{code}"}}"#).into_bytes(),
    }
}

impl FakeKeyService {
    /// A service of the chain `chain_id` that signs with [`TEST_SIGNING_KEY`].
    pub fn new(chain_id: &str) -> Rc<Self> {
        Self::with_signing_key(chain_id, TEST_SIGNING_KEY)
    }

    /// A service of the chain `chain_id` that signs with `signing_key`.
    pub fn with_signing_key(chain_id: &str, signing_key: [u8; 32]) -> Rc<Self> {
        Rc::new(Self {
            chain_id: chain_id.to_owned(),
            signing_key: SigningKey::from_slice(&signing_key)
                .expect("a test key is a secp256k1 private key"),
            state: RefCell::new(State::default()),
        })
    }

    /// The table `keys` of a network whose key service is this one, at `url`.
    pub fn keys_table(&self, url: &str) -> Keys {
        let public = self.signing_key.verifying_key().to_sec1_point(true);

        Keys::new(
            url.to_owned(),
            TEST_SEALING_PUBLIC_KEY.to_owned(),
            hex::encode(public.as_bytes()),
        )
    }

    /// Places the fake at `url` on `network`.
    pub fn place_on(self: &Rc<Self>, network: &SubstituteNetwork, url: &str) {
        self.state.borrow_mut().url = Some(url.to_owned());
        network.place(url, self.clone());
    }

    /// Sets how the fake answers on `route`.
    pub fn behave(&self, route: Route, behaviour: Behaviour) {
        self.state.borrow_mut().behaviours.insert(route, behaviour);
    }

    /// The next answer to the upload of a service's keys has exactly this receipt.
    pub fn script_service_keys_receipt(&self, receipt: ServiceKeysReceipt) {
        self.state.borrow_mut().receipt = Some(receipt);
    }

    /// The next answer to the upload of a secret has exactly this receipt.
    pub fn script_secret_upload_receipt(&self, receipt: SecretUploadReceipt) {
        self.state.borrow_mut().secret = Some(receipt);
    }

    /// The next answer to a request of an epoch key has exactly this response.
    pub fn script_epoch_key_response(&self, response: EpochKeyResponse) {
        self.state.borrow_mut().epoch = Some(response);
    }

    /// What the HTTP entry answers to a POST of `body` to `path`.
    pub fn post(&self, path: &str, body: &[u8]) -> HttpAnswer {
        let Some(route) = Route::of_path(path) else {
            return json_error(404, "not_found");
        };
        let behaviour = self
            .state
            .borrow()
            .behaviours
            .get(&route)
            .cloned()
            .unwrap_or(Behaviour::Honest);

        if let Behaviour::HttpError { status, code } = &behaviour {
            return if code.is_empty() {
                HttpAnswer {
                    status: *status,
                    body: b"bad gateway".to_vec(),
                }
            } else {
                json_error(*status, code)
            };
        }
        if behaviour == Behaviour::Garbage {
            return HttpAnswer {
                status: 200,
                body: vec![0xff; 16],
            };
        }

        let Some(message) = self.message(route, &behaviour, body) else {
            return json_error(400, "bad_request");
        };
        let signature = self.signature(route, &behaviour, &message);

        HttpAnswer {
            status: 200,
            body: message.signed(signature),
        }
    }

    /// The message of the answer: the scripted one, or the one the service would give; `None`
    /// for a body that does not decode.
    fn message(&self, route: Route, behaviour: &Behaviour, body: &[u8]) -> Option<Answered> {
        match route {
            Route::ServiceKeys => {
                let upload = ServiceKeysUpload::decode(body).ok()?;
                let scripted = self.state.borrow_mut().receipt.take();

                Some(Answered::ServiceKeys(scripted.unwrap_or_else(|| {
                    self.service_keys_receipt(&upload, behaviour)
                })))
            }
            Route::SecretUpload => {
                let upload = SecretUpload::decode(body).ok()?;
                let scripted = self.state.borrow_mut().secret.take();

                Some(Answered::Secret(match scripted {
                    Some(receipt) => receipt,
                    None => self.secret_receipt(&upload, behaviour),
                }))
            }
            Route::EpochKey => {
                let request = SignedEpochKeyRequest::decode(body).ok()?;
                let scripted = self.state.borrow_mut().epoch.take();

                Some(Answered::Epoch(
                    scripted.unwrap_or_else(|| epoch_key_response(&request)),
                ))
            }
        }
    }

    fn service_keys_receipt(
        &self,
        upload: &ServiceKeysUpload,
        behaviour: &Behaviour,
    ) -> ServiceKeysReceipt {
        let key = upload
            .delegation
            .as_ref()
            .and_then(|delegation| delegation.content.as_ref())
            .map(|content| content.key.to_vec())
            .unwrap_or_default();
        let mut receipt = ServiceKeysReceipt {
            chain_id: self.chain_id.clone(),
            service: upload.service.clone(),
            service_id: TEST_SERVICE_ID,
            service_key_sha256: Sha256::digest(key).to_vec().into(),
            result: "accepted".to_owned(),
        };

        match behaviour {
            Behaviour::Refuse(result) => {
                if result == "service_not_found" {
                    receipt.service_id = 0;
                }
                // The key is known once the keys open (HS-79): a refusal before that has none.
                if result == "unseal_failed" {
                    receipt.service_key_sha256 = Default::default();
                }
                receipt.result = result.clone();
            }
            Behaviour::RefuseEmpty(result) => {
                receipt = ServiceKeysReceipt {
                    chain_id: self.chain_id.clone(),
                    service: upload.service.clone(),
                    result: result.clone(),
                    ..ServiceKeysReceipt::default()
                };
            }
            _ => {}
        }

        receipt
    }

    /// The receipt of a secret's upload (SE-14). A transaction that holds no `MsgSetSecret`, also
    /// inside a `MsgExec`, is `upload_hash_mismatch` with every field but the chain's empty (the
    /// service does not know whose upload it is).
    fn secret_receipt(&self, upload: &SecretUpload, behaviour: &Behaviour) -> SecretUploadReceipt {
        let empty = |result: String| SecretUploadReceipt {
            chain_id: self.chain_id.clone(),
            result,
            ..SecretUploadReceipt::default()
        };
        let Some(message) = set_secret_of(&upload.tx) else {
            return empty(match behaviour {
                Behaviour::Refuse(result) | Behaviour::RefuseEmpty(result) => result.clone(),
                _ => "upload_hash_mismatch".to_owned(),
            });
        };
        let value_hash = upload
            .value
            .as_ref()
            .map(|value| Sha256::digest(value.encode_to_vec()).to_vec())
            .unwrap_or_default();
        let result = match behaviour {
            Behaviour::Refuse(result) | Behaviour::RefuseEmpty(result) => result.clone(),
            _ if message.content_hash.as_ref() != value_hash.as_slice() => {
                "upload_hash_mismatch".to_owned()
            }
            _ => "accepted".to_owned(),
        };

        match behaviour {
            Behaviour::RefuseEmpty(_) => empty(result),
            _ => SecretUploadReceipt {
                chain_id: self.chain_id.clone(),
                service_id: message.service_id,
                name: message.name,
                incarnation: message.incarnation,
                version: message.expected_version + 1,
                // As the service does (SE-14), the receipt takes the hash from the transaction.
                content_hash: message.content_hash,
                result,
            },
        }
    }

    /// The signature of the answer as the behaviour says, 64 bytes of `r || s` with a low `s`,
    /// or none.
    fn signature(&self, route: Route, behaviour: &Behaviour, message: &Answered) -> Vec<u8> {
        let domain = match behaviour {
            Behaviour::WrongDomain(domain) => domain.as_str(),
            _ => route.domain(),
        };
        let key = match behaviour {
            Behaviour::AnotherKey(secret) => {
                &SigningKey::from_slice(secret).expect("a test key is a private key")
            }
            _ => &self.signing_key,
        };
        let mut signing_input = domain.as_bytes().to_vec();
        signing_input.extend_from_slice(&message.bytes());
        let signature: Signature = key
            .sign_prehash(&digest(&signing_input))
            .expect("a prehash of 32 bytes signs");
        let signature = match behaviour {
            Behaviour::HighS => {
                let (r, s) = signature.normalize_s().split_scalars();
                let high = NonZeroScalar::new(-*s).expect("the negation of s is not 0");

                Signature::from_scalars(r, high).expect("r and the negated s are in range")
            }
            _ => signature.normalize_s(),
        };
        let mut bytes = signature.to_bytes().to_vec();
        debug_assert_eq!(bytes.len(), SIGNATURE_LENGTH);

        match behaviour {
            Behaviour::FlippedSignature => {
                bytes[0] ^= 1;

                bytes
            }
            Behaviour::Unsigned => Vec::new(),
            _ => bytes,
        }
    }
}

/// The response with an epoch key (XS-72) the fake gives without a script: the epoch asked for
/// and bytes in the places of the HPKE seal, the nonce of a device's request echoed.
fn epoch_key_response(request: &SignedEpochKeyRequest) -> EpochKeyResponse {
    let request = request.request.clone().unwrap_or_default();
    let nonce = match request.proof {
        Some(Proof::Device(device)) => device.nonce,
        _ => Default::default(),
    };

    EpochKeyResponse {
        epoch: request.epoch,
        enc: vec![0x11; 32].into(),
        ciphertext: vec![0x22; 48].into(),
        server_time: TEST_SERVER_TIME,
        request_nonce: nonce,
    }
}

/// The `MsgSetSecret` of a signed transaction: its first message of that type, also one inside
/// a `MsgExec` of authz (SE-14).
fn set_secret_of(tx: &[u8]) -> Option<MsgSetSecret> {
    let raw = TxRaw::decode(tx).ok()?;
    let body = TxBody::decode(raw.body_bytes.as_ref()).ok()?;

    body.messages.iter().find_map(|any| {
        if any.type_url == MsgSetSecret::type_url() {
            return MsgSetSecret::decode(any.value.as_ref()).ok();
        }
        if any.type_url != MsgExec::type_url() {
            return None;
        }

        MsgExec::decode(any.value.as_ref())
            .ok()?
            .msgs
            .iter()
            .filter(|inner| inner.type_url == MsgSetSecret::type_url())
            .find_map(|inner| MsgSetSecret::decode(inner.value.as_ref()).ok())
    })
}

impl SubstituteServer for FakeKeyService {
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let path = {
            let state = self.state.borrow();
            let url = state.url.as_deref().unwrap_or_default();

            call.address
                .strip_prefix(url)
                .unwrap_or(&call.address)
                .to_owned()
        };

        ServerAnswer::Answer(self.post(&path, &call.body))
    }
}
