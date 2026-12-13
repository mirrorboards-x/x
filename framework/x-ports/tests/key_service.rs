//! The key service port of a call on the substitute simple ports and the fake key service
//! (decision X-39, test T-29): the three calls, each answer checked against the network's key
//! and its domain before anything else of it is read, the refusal of the service with its code,
//! the receipt that names another upload, a network without `keys`, and the effects of the
//! changing calls. Natively and as WASM: `bin/test-scenarios.sh framework/x-ports key_service`.

use std::rc::Rc;

use aura_chain_sdk::aura::keys::v1::{
    EpochKeyRequest, EpochKeyResponse, SealedValue, SecretUpload, SecretUploadReceipt,
    ServiceKeysReceipt, ServiceKeysUpload, SignedEpochKeyRequest, SignedServiceKeysReceipt,
};
use aura_chain_sdk::aura::secret::v1::MsgSetSecret;
use aura_chain_sdk::cosmos::tx::v1beta1::{TxBody, TxRaw};
use aura_chain_sdk::signing::keys::{
    DOMAIN_EPOCH_KEY_RESPONSE, DOMAIN_SECRET_UPLOAD_RECEIPT, DOMAIN_SERVICE_KEYS_RECEIPT, DOMAINS,
};
use pbjson_types::Any;
use prost::{Message, Name};
use sha2::{Digest, Sha256};
use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, Network};
use x_ports::key_service::failures::{
    KEY_SERVICE_RECEIPT_MISMATCH, KEY_SERVICE_REFUSED, KEY_SERVICE_SIGNATURE_INVALID,
    KEY_SERVICE_UNAVAILABLE, KEY_SERVICE_UNKNOWN,
};
use x_ports::key_service::{KeyServiceError, SecretUploadRequest};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet};
use x_ports_conformance::key_service::{
    EPOCH_KEY_PATH, SECRET_UPLOAD_PATH, SERVICE_KEYS_PATH, sdk_vector, unhex, upload_vectors,
    vector_upload,
};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::key_service::{Behaviour, FakeKeyService, Route, TEST_SERVICE_ID};
use x_scenario::scenario;

const URL: &str = "http://localhost:8443";

/// Every route of the service.
const ROUTES: [Route; 3] = [Route::ServiceKeys, Route::SecretUpload, Route::EpochKey];

/// The domain a route's answer is signed in.
fn domain_of(route: Route) -> &'static str {
    match route {
        Route::ServiceKeys => DOMAIN_SERVICE_KEYS_RECEIPT,
        Route::SecretUpload => DOMAIN_SECRET_UPLOAD_RECEIPT,
        Route::EpochKey => DOMAIN_EPOCH_KEY_RESPONSE,
    }
}

/// The localnet with the chain `chain_id` and the keys of `service` at [`URL`].
fn network_of(service: &FakeKeyService, chain_id: &str) -> Network {
    let mut network = Network::built_in(LOCALNET).unwrap();
    network.chain_id = chain_id.to_owned();
    network.keys = Some(service.keys_table(URL));

    network
}

struct Call {
    ports: CallPorts,
    context: Rc<CallContext>,
    life: Option<CallLife>,
}

impl Call {
    /// Ends the call, as the flow does when it returns, and keeps its ports.
    fn end(&mut self) {
        self.life = None;
    }
}

/// A call to `network` on the world's substitute ports, carrying `cancellation`.
fn call_on(world: &ExampleWorld, network: Option<Network>, cancellation: Cancellation) -> Call {
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation,
    }));
    let (ports, life) = PortSet::new(world.simple_ports()).for_call(CallBinding {
        network,
        context: context.clone(),
    });

    Call {
        ports,
        context,
        life: Some(life),
    }
}

/// A world with a fake service of the chain `chain_id`, and a call to the network that has it.
fn world_with_service(chain_id: &str) -> (ExampleWorld, Rc<FakeKeyService>, Call) {
    let world = ExampleWorld::new();
    let service = FakeKeyService::new(chain_id);
    service.place_on(&world.network, URL);
    let call = call_on(
        &world,
        Some(network_of(&service, chain_id)),
        Cancellation::new(),
    );

    (world, service, call)
}

const CHAIN_ID: &str = "aura-localnet-1";

/// The upload of keys of VK-8's `all_fields` case.
fn service_keys_upload() -> ServiceKeysUpload {
    vector_upload("all_fields")
}

/// The public key the upload's delegation delegates.
fn delegated_key(upload: &ServiceKeysUpload) -> Vec<u8> {
    upload
        .delegation
        .as_ref()
        .unwrap()
        .content
        .as_ref()
        .unwrap()
        .key
        .to_vec()
}

fn sealed_value() -> SealedValue {
    SealedValue {
        format: 1,
        enc: vec![7; 32].into(),
        ciphertext: vec![9; 40].into(),
    }
}

/// The upload of a secret: a transaction of one `MsgSetSecret` of the fields below, and the
/// sealed value its `content_hash` is the SHA-256 of.
fn secret_upload() -> SecretUploadRequest {
    let value = sealed_value();
    let message = MsgSetSecret {
        signer: "aura1signer".to_owned(),
        service_id: 5,
        name: "token".to_owned(),
        incarnation: vec![3; 16].into(),
        expected_version: 2,
        content_hash: Sha256::digest(value.encode_to_vec()).to_vec().into(),
        ..MsgSetSecret::default()
    };
    let body = TxBody {
        messages: vec![Any {
            type_url: MsgSetSecret::type_url(),
            value: message.encode_to_vec().into(),
        }],
        ..TxBody::default()
    };
    let tx = TxRaw {
        body_bytes: body.encode_to_vec().into(),
        ..TxRaw::default()
    };

    SecretUploadRequest {
        tx: tx.encode_to_vec(),
        value,
        service_id: 5,
        name: "token".to_owned(),
        incarnation: vec![3; 16],
        version: 3,
    }
}

/// The SDK's signed epoch key request: a request with a body, unlike the default one, which
/// encodes to no bytes.
fn epoch_request() -> SignedEpochKeyRequest {
    let vector = sdk_vector("keys_epoch_key_request");

    SignedEpochKeyRequest {
        request: Some(EpochKeyRequest::decode(unhex(&vector.message).as_slice()).unwrap()),
        signature: unhex(&vector.signature).into(),
    }
}

/// What each call ends with under `route`: the code of its failure, or `None` for a call that
/// worked.
async fn code_of_call(call: &Call, route: Route) -> Option<String> {
    let error = match route {
        Route::ServiceKeys => call
            .ports
            .key_service
            .upload_service_keys(&service_keys_upload(), None)
            .await
            .err(),
        Route::SecretUpload => call
            .ports
            .key_service
            .upload_secret(&secret_upload())
            .await
            .err(),
        Route::EpochKey => call
            .ports
            .key_service
            .reading()
            .epoch_key(&epoch_request())
            .await
            .err(),
    };

    error.map(|error| match error {
        KeyServiceError::Refused(refusal) => format!("refused:{}", refusal.code),
        KeyServiceError::Failed(failure) => failure.code,
    })
}

/// A field of a receipt, and how a test changes it.
type Alteration<Receipt> = (&'static str, Box<dyn Fn(&mut Receipt)>);

fn effect_kinds(call: &Call) -> Vec<&'static str> {
    call.context
        .effects()
        .iter()
        .map(|effect| effect.kind)
        .collect()
}

/// The extra TLS roots of the call's network go with every call to its key service, whichever
/// route, and a network without them sends none (decision X-10).
#[scenario]
async fn the_tls_roots_of_the_network_go_with_every_call_to_its_key_service() {
    let roots = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    for expected in [Some(roots), None] {
        let world = ExampleWorld::new();
        let service = FakeKeyService::new(CHAIN_ID);
        service.place_on(&world.network, URL);
        let mut network = network_of(&service, CHAIN_ID);
        network.tls_roots = expected.map(str::to_owned);
        let call = call_on(&world, Some(network), Cancellation::new());

        for route in ROUTES {
            code_of_call(&call, route).await;
        }

        let received = world.network.calls();
        assert!(received.len() >= ROUTES.len(), "{received:?}");
        for sent in &received {
            assert_eq!(sent.tls_roots.as_deref(), expected, "{sent:?}");
        }
    }
}

#[scenario]
async fn a_vk8_vector_replay_gives_the_vector_s_bytes() {
    let vectors = upload_vectors();
    let signing_key: [u8; 32] = unhex(&vectors.signing_private).try_into().unwrap();
    assert!(!vectors.receipts.is_empty());

    for case in &vectors.receipts {
        let world = ExampleWorld::new();
        let service = FakeKeyService::with_signing_key(&case.chain_id, signing_key);
        service.place_on(&world.network, URL);
        service.script_service_keys_receipt(
            ServiceKeysReceipt::decode(unhex(&case.receipt_bytes).as_slice()).unwrap(),
        );
        let call = call_on(
            &world,
            Some(network_of(&service, &case.chain_id)),
            Cancellation::new(),
        );

        let upload = service_keys_upload();
        let outcome = call
            .ports
            .key_service
            .upload_service_keys(&upload, None)
            .await;

        if case.result == "accepted" {
            let signed = outcome.unwrap();
            assert_eq!(
                hex::encode(signed.encode_to_vec()),
                case.signed_receipt_bytes,
                "{}",
                case.name
            );
        } else {
            let KeyServiceError::Refused(refusal) = outcome.unwrap_err() else {
                panic!("{}: a signed refusal of the upload is a refusal", case.name);
            };
            assert_eq!(refusal.code, case.result, "{}", case.name);
        }
    }
}

#[scenario]
async fn an_epoch_response_of_the_sdk_vector_is_taken_with_its_signature_checked() {
    let vector = sdk_vector("keys_epoch_key_response");
    let response = EpochKeyResponse::decode(unhex(&vector.message).as_slice()).unwrap();
    let world = ExampleWorld::new();
    let service = FakeKeyService::with_signing_key(
        CHAIN_ID,
        unhex(&vector.test_private_key).try_into().unwrap(),
    );
    service.place_on(&world.network, URL);
    service.script_epoch_key_response(response.clone());
    let call = call_on(
        &world,
        Some(network_of(&service, CHAIN_ID)),
        Cancellation::new(),
    );

    let taken = call
        .ports
        .key_service
        .reading()
        .epoch_key(&epoch_request())
        .await
        .unwrap();

    assert_eq!(taken, response);
    assert_eq!(
        network_of(&service, CHAIN_ID).keys.unwrap().public_key,
        vector.test_public_key,
        "the network names the vector's key"
    );
    assert!(
        effect_kinds(&call).is_empty(),
        "a reading call changes nothing"
    );
}

#[scenario]
async fn a_response_with_a_wrong_domain_or_signature_is_key_service_signature_invalid() {
    for route in ROUTES {
        let wrong_domains = DOMAINS
            .iter()
            .copied()
            .filter(|domain| *domain != domain_of(route));
        let behaviours = wrong_domains
            .map(|domain| Behaviour::WrongDomain(domain.to_owned()))
            .chain([
                Behaviour::AnotherKey([7; 32]),
                Behaviour::FlippedSignature,
                Behaviour::HighS,
                Behaviour::Unsigned,
                Behaviour::Garbage,
            ]);

        for behaviour in behaviours {
            let (_world, service, call) = world_with_service(CHAIN_ID);
            service.behave(route, behaviour.clone());

            let code = code_of_call(&call, route).await;

            assert_eq!(
                code.as_deref(),
                Some(KEY_SERVICE_SIGNATURE_INVALID.code),
                "{route:?} {behaviour:?}"
            );
        }
    }
}

#[scenario]
async fn a_refusal_with_empty_fields_is_accepted_only_after_the_signature_check() {
    for route in [Route::ServiceKeys, Route::SecretUpload] {
        let (_world, service, call) = world_with_service(CHAIN_ID);
        service.behave(route, Behaviour::RefuseEmpty("unseal_failed".to_owned()));

        let signed = code_of_call(&call, route).await;

        // A refusal of an upload of keys may leave its fields empty but the chain and the
        // service; a secret's names all six fields, so an empty one answers no secret upload.
        let expected = match route {
            Route::SecretUpload => KEY_SERVICE_RECEIPT_MISMATCH.code,
            _ => "refused:unseal_failed",
        };
        assert_eq!(signed.as_deref(), Some(expected), "{route:?}");

        for behaviour in [
            Behaviour::AnotherKey([7; 32]),
            Behaviour::FlippedSignature,
            Behaviour::HighS,
            Behaviour::Unsigned,
        ] {
            let (_world, service, call) = world_with_service(CHAIN_ID);
            match route {
                Route::ServiceKeys => service.script_service_keys_receipt(ServiceKeysReceipt {
                    result: "unseal_failed".to_owned(),
                    ..ServiceKeysReceipt::default()
                }),
                _ => service.script_secret_upload_receipt(SecretUploadReceipt {
                    result: "upload_timeout".to_owned(),
                    ..SecretUploadReceipt::default()
                }),
            }
            service.behave(route, behaviour.clone());

            let unsigned = code_of_call(&call, route).await;

            assert_eq!(
                unsigned.as_deref(),
                Some(KEY_SERVICE_SIGNATURE_INVALID.code),
                "{route:?} {behaviour:?}: an empty refusal that does not verify is no refusal"
            );
        }
    }
}

#[scenario]
async fn a_refusal_with_the_fields_of_the_upload_names_the_service_s_code() {
    let (_world, service, call) = world_with_service(CHAIN_ID);
    service.behave(
        Route::ServiceKeys,
        Behaviour::Refuse("service_not_found".to_owned()),
    );
    service.behave(
        Route::SecretUpload,
        Behaviour::Refuse("upload_not_allowed".to_owned()),
    );

    assert_eq!(
        code_of_call(&call, Route::ServiceKeys).await.as_deref(),
        Some("refused:service_not_found")
    );
    assert_eq!(
        code_of_call(&call, Route::SecretUpload).await.as_deref(),
        Some("refused:upload_not_allowed")
    );

    let failure: x_core::Failure = call
        .ports
        .key_service
        .upload_secret(&secret_upload())
        .await
        .unwrap_err()
        .into();
    assert_eq!(failure.code, KEY_SERVICE_REFUSED.code);
    assert!(failure.message.contains("upload_not_allowed"), "{failure}");
}

#[scenario]
async fn a_receipt_with_another_content_hash_is_key_service_receipt_mismatch() {
    let (_world, service, call) = world_with_service(CHAIN_ID);
    let honest = call
        .ports
        .key_service
        .upload_secret(&secret_upload())
        .await
        .unwrap()
        .receipt
        .unwrap();
    assert_eq!(
        honest.content_hash,
        Sha256::digest(sealed_value().encode_to_vec()).to_vec()
    );
    assert_eq!(honest.version, 3);

    let altered: Vec<Alteration<SecretUploadReceipt>> = vec![
        (
            "content_hash",
            Box::new(|r| r.content_hash = vec![0; 32].into()),
        ),
        (
            "chain_id",
            Box::new(|r| r.chain_id = "aura-other-1".to_owned()),
        ),
        ("service_id", Box::new(|r| r.service_id += 1)),
        ("name", Box::new(|r| r.name = "other".to_owned())),
        (
            "incarnation",
            Box::new(|r| r.incarnation = vec![4; 16].into()),
        ),
        ("version", Box::new(|r| r.version += 1)),
    ];
    for (field, alter) in altered {
        let mut receipt = honest.clone();
        alter(&mut receipt);
        service.script_secret_upload_receipt(receipt);

        let code = code_of_call(&call, Route::SecretUpload).await;

        assert_eq!(
            code.as_deref(),
            Some(KEY_SERVICE_RECEIPT_MISMATCH.code),
            "{field}"
        );
    }
}

#[scenario]
async fn a_service_keys_receipt_that_names_another_upload_is_key_service_receipt_mismatch() {
    let (_world, service, call) = world_with_service(CHAIN_ID);
    let SignedServiceKeysReceipt { receipt, .. } = call
        .ports
        .key_service
        .upload_service_keys(&service_keys_upload(), None)
        .await
        .unwrap();
    let honest = receipt.unwrap();
    assert_eq!(honest.result, "accepted");

    let altered: Vec<Alteration<ServiceKeysReceipt>> = vec![
        (
            "chain_id",
            Box::new(|r| r.chain_id = "aura-other-1".to_owned()),
        ),
        (
            "service",
            Box::new(|r| r.service = "acme/xyz:other".to_owned()),
        ),
        (
            "service_key_sha256",
            Box::new(|r| r.service_key_sha256 = vec![1; 32].into()),
        ),
    ];
    for (field, alter) in altered {
        let mut receipt = honest.clone();
        alter(&mut receipt);
        service.script_service_keys_receipt(receipt);

        let code = code_of_call(&call, Route::ServiceKeys).await;

        assert_eq!(
            code.as_deref(),
            Some(KEY_SERVICE_RECEIPT_MISMATCH.code),
            "{field}"
        );
    }
}

#[scenario]
async fn a_network_without_keys_is_key_service_unknown_and_nothing_is_sent() {
    let world = ExampleWorld::new();
    let service = FakeKeyService::new(CHAIN_ID);
    service.place_on(&world.network, URL);
    let mut network = network_of(&service, CHAIN_ID);
    network.keys = None;
    let call = call_on(&world, Some(network), Cancellation::new());

    for route in ROUTES {
        assert_eq!(
            code_of_call(&call, route).await.as_deref(),
            Some(KEY_SERVICE_UNKNOWN.code),
            "{route:?}"
        );
    }

    assert!(world.network.calls().is_empty());
    assert!(effect_kinds(&call).is_empty());
}

#[scenario]
async fn a_call_without_a_network_and_an_ended_call_are_refused_before_anything_is_sent() {
    let world = ExampleWorld::new();
    let service = FakeKeyService::new(CHAIN_ID);
    service.place_on(&world.network, URL);

    let without_network = call_on(&world, None, Cancellation::new());
    for route in ROUTES {
        assert_eq!(
            code_of_call(&without_network, route).await.as_deref(),
            Some("network_required"),
            "{route:?}"
        );
    }

    let mut ended = call_on(
        &world,
        Some(network_of(&service, CHAIN_ID)),
        Cancellation::new(),
    );
    ended.end();
    for route in ROUTES {
        assert_eq!(
            code_of_call(&ended, route).await.as_deref(),
            Some("call_ended"),
            "{route:?}"
        );
    }

    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn an_upload_is_a_changing_call_that_reports_its_effect_and_the_epoch_request_reads() {
    let (world, _service, call) = world_with_service(CHAIN_ID);

    call.ports
        .key_service
        .upload_service_keys(&service_keys_upload(), None)
        .await
        .unwrap();
    call.ports
        .key_service
        .upload_secret(&secret_upload())
        .await
        .unwrap();
    call.ports
        .key_service
        .reading()
        .epoch_key(&epoch_request())
        .await
        .unwrap();

    let calls = world.network.calls_to(URL);
    let seen: Vec<(&str, bool, &str)> = calls
        .iter()
        .map(|call| {
            (
                call.address.as_str(),
                call.changing,
                call.content_type.as_str(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                "http://localhost:8443/aura/keys/v1/uploads",
                true,
                "application/x-protobuf"
            ),
            (
                "http://localhost:8443/aura/secret/v1/uploads",
                true,
                "application/x-protobuf"
            ),
            (
                "http://localhost:8443/aura/xs3/v1/epoch-keys",
                false,
                "application/x-protobuf"
            ),
        ]
    );
    assert!(calls.iter().all(|call| call.method == "POST"), "{calls:?}");
    let secret = secret_upload();
    assert_eq!(calls[0].body, service_keys_upload().encode_to_vec());
    assert_eq!(
        calls[1].body,
        SecretUpload {
            tx: secret.tx.clone().into(),
            value: Some(secret.value.clone()),
        }
        .encode_to_vec()
    );
    assert_eq!(calls[2].body, epoch_request().encode_to_vec());
    assert!(!calls[2].body.is_empty(), "the request has a body");
    assert_eq!(effect_kinds(&call), vec!["command_sent", "command_sent"]);
    assert!(SERVICE_KEYS_PATH.ends_with("uploads") && SECRET_UPLOAD_PATH.ends_with("uploads"));
    assert!(EPOCH_KEY_PATH.ends_with("epoch-keys"));
}

/// Any status but 200 is no signed answer: it is `key_service_unavailable` whatever code the
/// body names, never a refusal, and the code goes into the message only.
#[scenario]
async fn an_answer_that_is_not_200_is_key_service_unavailable_and_never_a_refusal() {
    for route in ROUTES {
        for (status, code) in [
            (400, "service_not_found"),
            (503, "chain_unavailable"),
            (429, "too_many_requests"),
            (502, ""),
        ] {
            let (_world, service, call) = world_with_service(CHAIN_ID);
            service.behave(
                route,
                Behaviour::HttpError {
                    status,
                    code: code.to_owned(),
                },
            );

            let outcome = match route {
                Route::ServiceKeys => call
                    .ports
                    .key_service
                    .upload_service_keys(&service_keys_upload(), None)
                    .await
                    .err(),
                Route::SecretUpload => call
                    .ports
                    .key_service
                    .upload_secret(&secret_upload())
                    .await
                    .err(),
                Route::EpochKey => call
                    .ports
                    .key_service
                    .reading()
                    .epoch_key(&epoch_request())
                    .await
                    .err(),
            };

            let Some(KeyServiceError::Failed(failure)) = outcome else {
                panic!("{route:?} {status} {code}: {outcome:?}");
            };
            assert_eq!(
                failure.code, KEY_SERVICE_UNAVAILABLE.code,
                "{route:?} {status}"
            );
            assert!(failure.message.contains(&status.to_string()), "{failure}");
            if !code.is_empty() {
                assert!(failure.message.contains(code), "{failure}");
            }
        }
    }
}

/// A signed refusal is a refusal of the upload it answers: one of another chain or another
/// service, replayed, is `key_service_receipt_mismatch`, as is a signed `accepted` one.
#[scenario]
async fn a_replayed_signed_refusal_of_another_chain_or_service_is_a_mismatch() {
    for result in ["service_not_found", "accepted"] {
        for (field, alter) in [
            (
                "chain_id",
                Box::new(|r: &mut ServiceKeysReceipt| r.chain_id = "aura-other-1".to_owned())
                    as Box<dyn Fn(&mut ServiceKeysReceipt)>,
            ),
            (
                "service",
                Box::new(|r| r.service = "acme/xyz:other".to_owned()),
            ),
        ] {
            let (_world, service, call) = world_with_service(CHAIN_ID);
            let mut receipt = ServiceKeysReceipt {
                chain_id: CHAIN_ID.to_owned(),
                service: service_keys_upload().service,
                result: result.to_owned(),
                ..ServiceKeysReceipt::default()
            };
            alter(&mut receipt);
            service.script_service_keys_receipt(receipt);

            assert_eq!(
                code_of_call(&call, Route::ServiceKeys).await.as_deref(),
                Some(KEY_SERVICE_RECEIPT_MISMATCH.code),
                "{result} {field}"
            );
        }
    }

    // A secret's receipt names all six fields of the upload, a refusal too: a signed refusal of
    // another chain, service or secret, or of an earlier upload of the same secret (another
    // content hash), replayed, answers nothing here.
    let upload = secret_upload();
    let own = |result: &str| SecretUploadReceipt {
        chain_id: CHAIN_ID.to_owned(),
        service_id: upload.service_id,
        name: upload.name.clone(),
        incarnation: upload.incarnation.clone().into(),
        version: upload.version,
        content_hash: Sha256::digest(upload.value.encode_to_vec()).to_vec().into(),
        result: result.to_owned(),
    };
    for result in ["upload_not_allowed", "accepted"] {
        let alterations: Vec<Alteration<SecretUploadReceipt>> = vec![
            (
                "chain_id",
                Box::new(|r| r.chain_id = "aura-other-1".to_owned()),
            ),
            ("service_id", Box::new(|r| r.service_id += 1)),
            ("name", Box::new(|r| r.name = "other".to_owned())),
            (
                "incarnation",
                Box::new(|r| r.incarnation = vec![4; 16].into()),
            ),
            ("version", Box::new(|r| r.version += 1)),
            (
                "content_hash",
                Box::new(|r| r.content_hash = vec![1; 32].into()),
            ),
        ];
        for (field, alter) in alterations {
            let (_world, service, call) = world_with_service(CHAIN_ID);
            let mut receipt = own(result);
            alter(&mut receipt);
            service.script_secret_upload_receipt(receipt);

            assert_eq!(
                code_of_call(&call, Route::SecretUpload).await.as_deref(),
                Some(KEY_SERVICE_RECEIPT_MISMATCH.code),
                "{result} {field}"
            );
        }
    }

    let (_world, service, call) = world_with_service(CHAIN_ID);
    service.script_secret_upload_receipt(own("upload_not_allowed"));
    assert_eq!(
        code_of_call(&call, Route::SecretUpload).await.as_deref(),
        Some("refused:upload_not_allowed"),
        "a refusal that names the whole upload is a refusal"
    );
}

/// With the service's id known, an `accepted` receipt must name it.
#[scenario]
async fn an_accepted_receipt_names_the_service_id_the_caller_expects() {
    let (_world, service, call) = world_with_service(CHAIN_ID);
    let upload = service_keys_upload();

    call.ports
        .key_service
        .upload_service_keys(&upload, Some(TEST_SERVICE_ID))
        .await
        .unwrap();
    call.ports
        .key_service
        .upload_service_keys(&upload, None)
        .await
        .unwrap();
    let wrong = call
        .ports
        .key_service
        .upload_service_keys(&upload, Some(TEST_SERVICE_ID + 1))
        .await
        .unwrap_err();

    let KeyServiceError::Failed(failure) = wrong else {
        panic!("{wrong:?}");
    };
    assert_eq!(failure.code, KEY_SERVICE_RECEIPT_MISMATCH.code);

    // A refusal says nothing of the service's id: it is not compared.
    service.behave(
        Route::ServiceKeys,
        Behaviour::Refuse("service_not_found".to_owned()),
    );
    let refused = call
        .ports
        .key_service
        .upload_service_keys(&upload, Some(TEST_SERVICE_ID))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, KeyServiceError::Refused(_)),
        "{refused:?}"
    );
}

/// A signed receipt with an empty `result` and the upload's fields is no acceptance.
#[scenario]
async fn a_signed_receipt_with_an_empty_result_is_a_refusal_and_never_an_acceptance() {
    let (_world, service, call) = world_with_service(CHAIN_ID);
    let upload = service_keys_upload();
    service.script_service_keys_receipt(ServiceKeysReceipt {
        chain_id: CHAIN_ID.to_owned(),
        service: upload.service.clone(),
        service_key_sha256: Sha256::digest(delegated_key(&upload)).to_vec().into(),
        ..ServiceKeysReceipt::default()
    });
    assert_eq!(
        code_of_call(&call, Route::ServiceKeys).await.as_deref(),
        Some("refused:")
    );

    let upload = secret_upload();
    service.script_secret_upload_receipt(SecretUploadReceipt {
        chain_id: CHAIN_ID.to_owned(),
        service_id: upload.service_id,
        name: upload.name.clone(),
        incarnation: upload.incarnation.clone().into(),
        version: upload.version,
        content_hash: Sha256::digest(upload.value.encode_to_vec()).to_vec().into(),
        result: String::new(),
    });
    assert_eq!(
        code_of_call(&call, Route::SecretUpload).await.as_deref(),
        Some("refused:")
    );
}

#[scenario]
async fn a_cancelled_upload_sends_nothing_and_reports_nothing() {
    let world = ExampleWorld::new();
    let service = FakeKeyService::new(CHAIN_ID);
    service.place_on(&world.network, URL);
    let cancellation = Cancellation::new();
    let call = call_on(
        &world,
        Some(network_of(&service, CHAIN_ID)),
        cancellation.clone(),
    );
    cancellation.cancel();

    for route in [Route::ServiceKeys, Route::SecretUpload] {
        assert_eq!(
            code_of_call(&call, route).await.as_deref(),
            Some("cancelled"),
            "{route:?}"
        );
    }

    assert!(world.network.calls().is_empty());
    assert!(effect_kinds(&call).is_empty());
}
