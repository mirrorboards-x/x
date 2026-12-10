//! The signer of one delegated key from the file the vault exports (decision X-32, xvault-spec
//! XV-62), for CI without the vault's daemon. The terminal takes it when the environment names
//! the file in `X_DELEGATED_KEY_FILE`, and then signs with that key alone.
//!
//! The file is the JSON `xvault key export` writes with the permissions `0600`:
//! `{"format": "xvault/delegated-key/v1", "chain_id", "label", "address", "identity", "messages",
//! "private_key"}`, its type the vault client's own [`DelegatedKeyFile`]. The signer reads it
//! at every call of the port and wipes its bytes and its key once used. A file it cannot take
//! (no file, open to others, another format, a label that is no key label, a private key that
//! is no 32 bytes of lower-case hex of a secp256k1 key, an address that is not that key's) ends
//! every call with `delegated_key_file_invalid`.
//!
//! The key's listing is its label, its key, the file's chain (`signs_for` `chain`) and its scope
//! (`delegation`: the identity and the types of messages). It approves only what the vault signs
//! without asking (XV-61), checked in this order: the approval checks
//! ([`Approval::bytes_to_sign`], `approval_invalid`); each key of it is the file's key
//! (`key_not_found`); its chain is the file's (`key_for_another_chain`); and the transaction has
//! the one shape of a delegated key ([`check_delegated`], `approval_out_of_scope`).

#![forbid(unsafe_code)]

mod delegated;

pub use delegated::check_delegated;

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use x_core::{Address, Delegation, Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::{DELEGATED_KEY_FILE_INVALID, KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND};
use x_ports::signer::{
    Approval, Approved, KeyInfo, Signature, Signed, Signer, SignerRead, SignsFor,
};
use xvault_client::{DELEGATED_KEY_FORMAT, DelegatedKeyFile};
use zeroize::Zeroizing;

/// The signer of the delegated key in one file.
pub struct DelegatedKeyFileSigner {
    path: PathBuf,
}

impl DelegatedKeyFileSigner {
    /// The signer of the file at `path`, read at every call.
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn read(&self) -> Result<FileKey, Failure> {
        read_key(&self.path)
    }
}

/// The bytes of the regular file at `path`, which no other user may read or write: the path is
/// no symbolic link, and the file opened is the one looked at, its mode read from the handle.
/// The buffer holds the whole file from the start, so no copy of the key is left behind when it
/// grows.
fn read_owned(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let looked = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if looked.file_type().is_symlink() {
        return Err("it is a symbolic link; name the file itself".to_owned());
    }
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let opened = file.metadata().map_err(|error| error.to_string())?;
    if (opened.dev(), opened.ino()) != (looked.dev(), looked.ino()) || !opened.is_file() {
        return Err("it changed while x opened it, or is no regular file".to_owned());
    }
    let mode = opened.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "it is open to other users than its owner ({:o}); chmod 600 it",
            mode & 0o777
        ));
    }
    let size = usize::try_from(opened.len()).map_err(|_| "it is too large".to_owned())?;
    let mut bytes = Vec::with_capacity(size + 1);
    file.read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;

    Ok(bytes)
}

/// The key a file holds, checked.
struct FileKey {
    label: KeyLabel,
    chain_id: String,
    address: Address,
    delegation: Delegation,
    signing: SigningKey,
}

impl FileKey {
    fn public_key(&self) -> PublicKey {
        let point = self.signing.verifying_key().to_sec1_point(true);

        PublicKey::from_bytes(point.as_bytes()).expect("a compressed point is a public key")
    }

    fn info(&self) -> KeyInfo {
        KeyInfo {
            label: self.label.clone(),
            public_key: self.public_key(),
            signs_for: SignsFor::Chain(self.chain_id.clone()),
            delegation: Some(self.delegation.clone()),
        }
    }
}

/// The key in the file at `path`: a regular file, never a symbolic link, readable by its owner
/// only, of the vault's format, with a private key of its address. The file is opened once, and
/// its permissions are read on the open handle, the file that is read.
fn read_key(path: &Path) -> Result<FileKey, Failure> {
    let invalid = |problem: String| {
        DELEGATED_KEY_FILE_INVALID.failure(format!(
            "the delegated key's file {}: {problem}; nothing was signed",
            path.display()
        ))
    };
    if path.as_os_str().is_empty() {
        return Err(DELEGATED_KEY_FILE_INVALID.failure(
            "X_DELEGATED_KEY_FILE is set and empty: name the file of the delegated key, or unset \
             it to sign with the vault; nothing was signed",
        ));
    }

    let bytes = Zeroizing::new(read_owned(path).map_err(invalid)?);
    let file: DelegatedKeyFile = serde_json::from_slice(&bytes)
        .map_err(|error| invalid(format!("it is no file of a delegated key: {error}")))?;
    if file.format != DELEGATED_KEY_FORMAT {
        return Err(invalid(format!(
            "its format is {:?}, not {DELEGATED_KEY_FORMAT}",
            file.format
        )));
    }
    let label = KeyLabel::parse(&file.label).map_err(invalid)?;
    if file.chain_id.is_empty() || file.identity.is_empty() {
        return Err(invalid("it names no chain or no identity".to_owned()));
    }
    let is_lower_hex = file.private_key.len() == 64
        && file
            .private_key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !is_lower_hex {
        return Err(invalid(
            "its private key is not 64 characters of lower-case hex".to_owned(),
        ));
    }
    let secret = Zeroizing::new(
        hex::decode(file.private_key.as_str())
            .map_err(|_| invalid("its private key is no hex".to_owned()))?,
    );
    let signing = SigningKey::from_slice(&secret)
        .map_err(|_| invalid("its private key is no secp256k1 private key".to_owned()))?;
    let key = FileKey {
        label,
        chain_id: file.chain_id.clone(),
        address: Address::parse(&file.address)
            .map_err(|problem| invalid(format!("its address: {problem}")))?,
        delegation: Delegation {
            identity: file.identity.clone(),
            messages: file.messages.clone(),
        },
        signing,
    };
    if key.public_key().address().as_str() != file.address {
        return Err(invalid(format!(
            "its address {} is not its private key's, {}",
            file.address,
            key.public_key().address()
        )));
    }

    Ok(key)
}

#[async_trait(?Send)]
impl SignerRead for DelegatedKeyFileSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        Ok(vec![self.read()?.info()])
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        let key = self.read()?;
        if key.label != *label {
            return Err(KEY_NOT_FOUND.failure(format!(
                "this x signs with the delegated key `{}` of X_DELEGATED_KEY_FILE alone, and no \
                 key is `{label}`",
                key.label
            )));
        }

        Ok(key.info())
    }
}

#[async_trait(?Send)]
impl Signer for DelegatedKeyFileSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let key = self.read()?;
        let public_key = key.public_key();
        let to_sign = approval.bytes_to_sign()?;

        if let Some(other) = to_sign
            .iter()
            .find(|to_sign| to_sign.public_key != public_key)
        {
            return Err(KEY_NOT_FOUND.failure(format!(
                "this x signs with the delegated key `{}` alone, and the approval names the key {}",
                key.label, other.public_key
            )));
        }
        if let Some(other) = to_sign
            .iter()
            .find(|to_sign| to_sign.chain_id != key.chain_id)
        {
            return Err(KEY_FOR_ANOTHER_CHAIN.failure(format!(
                "the delegated key `{}` signs for the chain {} only, and the SignDoc names {}",
                key.label, key.chain_id, other.chain_id
            )));
        }
        check_delegated(&to_sign, &key.address, &key.delegation)?;

        let signatures = to_sign
            .into_iter()
            .map(|to_sign| {
                let signature: EcdsaSignature = key.signing.sign(&to_sign.bytes);

                Signed {
                    public_key: to_sign.public_key,
                    signature: Signature(signature.normalize_s().to_bytes().into()),
                }
            })
            .collect();

        Ok(Approved { signatures })
    }
}
