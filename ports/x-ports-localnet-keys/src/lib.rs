//! The localnet keys (decision X-13): a signer port whose keys are unencrypted secp256k1
//! private keys, written as hex in `<directory>/<label>.key` with the permissions `0600`. It
//! approves a transaction only for a chain of a network of the kind `local`, the chain the
//! `SignDoc` itself names, and refuses every other with `key_for_another_chain`. A transaction of
//! several of its keys gets a signature of each or none. No localnet key is delegated, and none
//! opens a bucket's keys: that opening is the vault's (`key_not_found`).
//!
//! A key file it cannot take (open to others, no hex, no secp256k1 key) makes that key alone
//! unusable: the list leaves it out and asking for its label is `key_unreadable`; the other
//! keys work. A key's text and bytes are wiped from memory once read. `bin/localnet-key.sh <label>` exports a key of the `ax`
//! validator's `test` keyring into such a file.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use x_core::{Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::{KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND, KEY_UNREADABLE};
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyInfo, OpenedAnswer, Signature, Signed, Signer,
    SignerRead, SignsFor,
};
use zeroize::Zeroizing;

/// The extension of a key's file.
pub const KEY_EXTENSION: &str = "key";

/// A key file's label and what reading it gave: the key, or why it cannot be taken.
type KeyFile = (KeyLabel, Result<SigningKey, Failure>);

/// The signer of the localnet keys in one directory.
pub struct LocalnetKeys {
    directory: PathBuf,
    local_chain_ids: Vec<String>,
}

impl LocalnetKeys {
    /// The keys in `directory`, approved only for the chains `local_chain_ids`: the chain ids
    /// of the host's networks of the kind `local`.
    pub fn new(directory: PathBuf, local_chain_ids: Vec<String>) -> Self {
        Self {
            directory,
            local_chain_ids,
        }
    }

    /// Every key file's label and what reading it gave, in the order of the labels. A
    /// directory that does not exist holds no key.
    fn read_keys(&self) -> Result<Vec<KeyFile>, Failure> {
        let entries = match std::fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(KEY_UNREADABLE.failure(format!(
                    "the directory {} cannot be read: {error}",
                    self.directory.display()
                )));
            }
        };

        let mut keys = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let is_a_key = path
                .extension()
                .is_some_and(|extension| extension == KEY_EXTENSION);
            let label = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| KeyLabel::parse(stem).ok());

            if let (true, Some(label)) = (is_a_key, label) {
                keys.push((label, read_key(&path)));
            }
        }
        keys.sort_by(|(left, _), (right, _)| left.cmp(right));

        Ok(keys)
    }
}

/// The private key in the file at `path`: 64 hex digits, readable by its owner only.
fn read_key(path: &Path) -> Result<SigningKey, Failure> {
    let unreadable =
        |problem: String| KEY_UNREADABLE.failure(format!("{}: {problem}", path.display()));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let mode = std::fs::metadata(path)
            .map_err(|error| unreadable(error.to_string()))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(unreadable(format!(
                "the key file is open to others ({:o}); chmod 600 it",
                mode & 0o777
            )));
        }
    }

    let text = Zeroizing::new(
        std::fs::read_to_string(path).map_err(|error| unreadable(error.to_string()))?,
    );
    let bytes = Zeroizing::new(
        hex::decode(text.trim()).map_err(|_| unreadable("the key is no hex".to_owned()))?,
    );

    SigningKey::from_slice(&bytes)
        .map_err(|_| unreadable("the key is no secp256k1 private key".to_owned()))
}

fn public_key_of(key: &SigningKey) -> PublicKey {
    let point = key.verifying_key().to_sec1_point(true);

    PublicKey::from_bytes(point.as_bytes()).expect("a compressed point is a public key")
}

#[async_trait(?Send)]
impl SignerRead for LocalnetKeys {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        Ok(self
            .read_keys()?
            .iter()
            .filter_map(|(label, key)| {
                key.as_ref().ok().map(|key| KeyInfo {
                    label: label.clone(),
                    public_key: public_key_of(key),
                    signs_for: SignsFor::LocalNetworks,
                    delegation: None,
                })
            })
            .collect())
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        let path = self.directory.join(format!("{label}.{KEY_EXTENSION}"));
        if !path.exists() {
            return Err(KEY_NOT_FOUND.failure(format!(
                "no localnet key is labelled `{label}`; export it with bin/localnet-key.sh {label}"
            )));
        }

        Ok(KeyInfo {
            label: label.clone(),
            public_key: public_key_of(&read_key(&path)?),
            signs_for: SignsFor::LocalNetworks,
            delegation: None,
        })
    }
}

#[async_trait(?Send)]
impl Signer for LocalnetKeys {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let to_sign = approval.bytes_to_sign()?;
        if let Some(other) = to_sign
            .iter()
            .find(|to_sign| !self.local_chain_ids.contains(&to_sign.chain_id))
        {
            return Err(KEY_FOR_ANOTHER_CHAIN.failure(format!(
                "a localnet key signs only for a local network, and {} is none",
                other.chain_id
            )));
        }

        let keys = self.read_keys()?;
        let mut checked = Vec::new();
        for to_sign in to_sign {
            let public_key = to_sign.public_key;
            let key = keys
                .iter()
                .filter_map(|(_, key)| key.as_ref().ok())
                .find(|key| public_key_of(key) == public_key)
                .ok_or_else(|| KEY_NOT_FOUND.failure(format!("no localnet key is {public_key}")))?;
            checked.push((key, to_sign));
        }

        let signatures = checked
            .into_iter()
            .map(|(key, to_sign)| {
                let signature: EcdsaSignature = key.sign(&to_sign.bytes);

                Signed {
                    public_key: to_sign.public_key,
                    signature: Signature(signature.normalize_s().to_bytes().into()),
                }
            })
            .collect();

        Ok(Approved { signatures })
    }

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        Err(KEY_NOT_FOUND.failure(format!(
            "a localnet key opens no key of a bucket, and the bucket {} is not opened by one",
            opening.bucket
        )))
    }
}
