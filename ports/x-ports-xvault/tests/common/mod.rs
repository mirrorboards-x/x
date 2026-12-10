//! What the tests of the vault's signer share: a runtime of one thread, as the terminal's, and
//! the check of a signature as the chain checks it.

#![allow(dead_code)]

use std::future::Future;
use std::time::Duration;

use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use prost::Message as _;
use x_core::PublicKey;
use x_ports::signer::Signature;
use x_ports_conformance::signer::sign_doc;
use xvault_host_test::TestKey;

/// A chain the test vault's keys were not made for.
pub const ANOTHER_CHAIN: &str = "aura-1";

/// A public key no signer of a test holds: the secp256k1 generator point.
pub const NOBODYS_KEY: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";

/// Runs `future` on a runtime of one thread, as the terminal runs a call.
pub fn run<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime of one thread")
        .block_on(future)
}

/// The public key of a key of the test vault.
pub fn vault_key(key: &TestKey) -> PublicKey {
    PublicKey::from_bytes(&key.public_key).expect("the test vault's key is a public key")
}

/// Whether `signature` verifies with `public_key` over the SHA-256 of the suite's `SignDoc` of
/// `public_key` on `chain_id`.
pub fn verifies(public_key: &PublicKey, chain_id: &str, signature: &Signature) -> bool {
    verifies_over(
        public_key,
        &sign_doc(public_key, chain_id).encode_to_vec(),
        signature,
    )
}

/// Whether `signature` verifies with `public_key` over the SHA-256 of `bytes`, a `SignDoc`'s.
pub fn verifies_over(public_key: &PublicKey, bytes: &[u8], signature: &Signature) -> bool {
    let verifying = VerifyingKey::from_sec1_bytes(public_key.as_bytes()).expect("a key");
    let Ok(signature) = EcdsaSignature::from_slice(&signature.0) else {
        return false;
    };

    verifying.verify(bytes, &signature).is_ok()
}

/// What `look` finds within five seconds, looking every 20 ms: the vault's daemon writes a
/// receipt on its own thread.
pub fn eventually<T>(look: impl Fn() -> Option<T>) -> Option<T> {
    for _ in 0..250 {
        if let Some(found) = look() {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}
