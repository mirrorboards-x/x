//! The signer of one delegated key from the file the vault exports (decision X-32, xvault-spec
//! XV-62), for CI without the vault's daemon. The terminal takes it when the environment names
//! the file in `X_DELEGATED_KEY_FILE`, and then signs with that key alone.
//!
//! The file is the JSON `xvault key export` writes with the permissions `0600`:
//! `{"format": "xvault/delegated-key/v3", "chain_id", "label", "address", "identity", "messages",
//! "hosting_exec_messages", "mesh", "delegation", "private_key"}`, its type the vault client's own
//! [`DelegatedKeyFile`]. x's cut carries out XV-X-13 as XV-62 requires: x reads v3 with `mesh`
//! and `delegation`. It checks the file as the rest of this paragraph says (the format, the
//! permissions, the XV-58 scope, `label`, `identity`, `chain_id`, `private_key` and `address`),
//! but not the content of `mesh` and `delegation` while it does not use them. Their use and
//! validation come with XS3 1a steps 19-21, after a decision, through a conversion
//! `xvault-client` will expose. The signer reads the file at every call of the port, opening it once without
//! following a symbolic link or waiting on a FIFO, and wipes its bytes and its key once used. A
//! file it cannot take ends every call with `delegated_key_file_invalid`: an empty name, no
//! file, a symbolic link, no regular file, permissions other than `0600`, another format (the
//! formats v1 and v2, which had no `mesh` and `delegation`, included: one cut, no reading of
//! them), a file without the key `mesh` or without the key `delegation` (null is allowed), a
//! label, identity, chain or scope the vault would not make a delegated key of (the
//! inner types of `MsgHostingExec` exactly when `messages` holds it, XV-58), `messages` or
//! `hosting_exec_messages` that are not strictly ascending, as xvault writes them, a private key
//! that is no 32 bytes of lower-case hex of a secp256k1 key, an address that is not that key's.
//!
//! The key's listing is its label, its key, the file's chain (`signs_for` `chain`) and its scope
//! (`delegation`: the identity, the types of messages and the inner types of `MsgHostingExec`).
//! It approves only what the vault signs without asking (XV-61), checked in this order: the
//! approval checks ([`Approval::bytes_to_sign`], `approval_invalid`); each key of it is the
//! file's key (`key_not_found`); its chain is the file's (`key_for_another_chain`); and the
//! vault's own check of a delegated key's transaction, `xvault_aura::approval::check_delegated`,
//! with the file's profile, refuses with the vault's code and message: one source of the rules.
//! The vault checks that the messages are signed by an active key of the identity it holds; the
//! file holds none, and x's chain port has already made the identity's current active key, read
//! from the chain, the messages' signer and the fee's granter, so the granter the transaction
//! names stands for it.
//!
//! The key opens no key of a bucket: that opening is the vault's, and the file's signer refuses
//! it with `key_not_found`.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, SignDoc};
use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use prost::Message as _;
use x_core::{Delegation, ErrorCode, Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::{
    APPROVAL_INVALID, APPROVAL_OUT_OF_SCOPE, DELEGATED_KEY_FILE_INVALID, GRANT_TOO_LONG,
    KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND, MESSAGE_NOT_SHOWN,
};
use x_ports::signer::{
    Approval, Approved, BucketOpening, BytesToSign, KeyInfo, OpenedAnswer, Signature, Signed,
    Signer, SignerRead, SignsFor,
};
use xvault_aura::approval::{Signer as VaultSigner, check_delegated};
use xvault_aura::chain::ChainId;
use xvault_aura::label::DelegatedLabel;
use xvault_aura::name::IdentityName;
use xvault_aura::profile::{Profile, Scope};
use xvault_aura::refusal::{Refusal, RefusalCode};
use xvault_client::{DELEGATED_KEY_FORMAT, DelegatedKeyFile};
use zeroize::Zeroizing;

/// The permissions of the file, exactly: its owner reads and writes it, nobody else (XV-62).
const FILE_MODE: u32 = 0o600;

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

/// The key a file holds, checked, with the vault's profile of it.
struct FileKey {
    label: KeyLabel,
    chain_id: String,
    delegation: Delegation,
    profile: Profile,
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

/// The bytes of the regular file at `path`, `0600`, which is no symbolic link: the path is
/// opened once, without following a link (`O_NOFOLLOW`) and without waiting for a writer of a
/// FIFO (`O_NONBLOCK`), and its type and mode are read from the open handle, the file that is
/// read. A link in the directories above the file is followed. Reading a regular file never
/// waits, so `O_NONBLOCK` stays set. The buffer holds the whole file from the start, so no copy
/// of the key is left behind when it grows.
fn read_owned(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ELOOP) => "it is a symbolic link; name the file itself".to_owned(),
            _ => error.to_string(),
        })?;
    let opened = file.metadata().map_err(|error| error.to_string())?;
    if !opened.is_file() {
        return Err("it is no regular file".to_owned());
    }
    let mode = opened.permissions().mode() & 0o7777;
    if mode != FILE_MODE {
        return Err(format!(
            "its permissions are {mode:o}, and the key's file is {FILE_MODE:o}: its owner's \
             alone; chmod 600 it"
        ));
    }
    let size = usize::try_from(opened.len()).map_err(|_| "it is too large".to_owned())?;
    let mut bytes = Vec::with_capacity(size + 1);
    file.read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;

    Ok(bytes)
}

/// The key in the file at `path`, of the vault's format, with a private key of its address and a
/// profile the vault would make of it.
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
    // xvault writes both lists in ascending order, each type once (XV-58); the vault's `Scope::new`
    // sorts what it is given, so a file whose lists are not so was not written by xvault.
    for (name, list) in [
        ("messages", &file.messages),
        ("hosting_exec_messages", &file.hosting_exec_messages),
    ] {
        if !list.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(invalid(format!(
                "its {name} are not in strictly ascending order, as xvault writes them"
            )));
        }
    }
    let label = KeyLabel::parse(&file.label).map_err(invalid)?;
    let profile = Profile::delegated(
        IdentityName::parse(&file.identity)
            .map_err(|problem| invalid(format!("its identity: {problem}")))?,
        DelegatedLabel::parse(&file.label)
            .map_err(|problem| invalid(format!("its label: {problem}")))?,
        Scope::new(&file.messages, &file.hosting_exec_messages)
            .map_err(|problem| invalid(format!("its scope: {problem}")))?,
        ChainId::parse(&file.chain_id)
            .map_err(|problem| invalid(format!("its chain: {problem}")))?,
    );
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
        delegation: Delegation {
            identity: file.identity.clone(),
            messages: file.messages.clone(),
            hosting_exec_messages: file.hosting_exec_messages.clone(),
        },
        profile,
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

/// The vault's refusal as the signer port's failure: its code, which the port's list has, and
/// its message.
fn failure_of(refusal: Refusal) -> Failure {
    let code: ErrorCode = match refusal.code {
        RefusalCode::ApprovalInvalid => APPROVAL_INVALID,
        RefusalCode::KeyForAnotherChain => KEY_FOR_ANOTHER_CHAIN,
        RefusalCode::MessageNotShown => MESSAGE_NOT_SHOWN,
        RefusalCode::GrantTooLong => GRANT_TOO_LONG,
        RefusalCode::ApprovalOutOfScope => APPROVAL_OUT_OF_SCOPE,
    };

    code.failure(format!("{}; nothing was signed", refusal.detail))
}

/// The key the transaction of `to_sign` names as its fee's granter, in lower case: what stands
/// for the active key the vault would hold. It is read in lower case so that the vault's check
/// itself judges how the transaction writes it, as the vault does with a key it holds; none when
/// the transaction names none that reads, which the vault's check then refuses.
fn fee_granter(to_sign: &BytesToSign) -> Vec<xvault_aura::key::Address> {
    SignDoc::decode(to_sign.bytes.as_slice())
        .ok()
        .and_then(|sign_doc| AuthInfo::decode(sign_doc.auth_info_bytes.as_ref()).ok())
        .and_then(|auth_info| auth_info.fee)
        .and_then(|fee| xvault_aura::key::Address::parse(&fee.granter.to_lowercase()).ok())
        .into_iter()
        .collect()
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
        for checked in &to_sign {
            let signer = VaultSigner {
                public_key: xvault_aura::key::PublicKey::from_bytes(checked.public_key.as_bytes())
                    .expect("a public key of x is a compressed secp256k1 key"),
                sign_doc: checked.bytes.clone(),
            };
            check_delegated(signer, &key.profile, &fee_granter(checked)).map_err(failure_of)?;
        }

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

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        Err(KEY_NOT_FOUND.failure(format!(
            "this x signs with the delegated key from its file alone, and that key opens no key \
             of the bucket {}",
            opening.bucket
        )))
    }
}
