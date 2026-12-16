//! The failures of the signer port, every implementation's.
//!
//! The vault's signer, `x-ports-xvault`, passes the vault's own codes through one to one: those
//! of [`VAULT`], with the vault's meaning (xvault-spec, decision XV-23). They are exactly the
//! codes the vault's `vault.keys.query.list` and `vault.approvals.command.approve` can end with
//! for a client that speaks its protocol. Where x has a code of the same meaning, the vault uses
//! x's: `key_not_found`, `approval_invalid` and `key_for_another_chain` here, and Korea's
//! `cancelled` and `internal`. Any other code of the vault is `answer_unreadable`.

use x_core::{ErrorCode, ErrorKind};

pub const KEY_NOT_FOUND: ErrorCode = ErrorCode {
    code: "key_not_found",
    kind: ErrorKind::NotFound,
    description: "The signer holds no key with this label or public key.",
};

pub const KEY_UNREADABLE: ErrorCode = ErrorCode {
    code: "key_unreadable",
    kind: ErrorKind::Internal,
    description: "The signer cannot read a key it holds.",
};

/// The approval does not check: x's own checks of its list of signers
/// ([`crate::signer::Approval::bytes_to_sign`]), and the vault's, which reads the transaction
/// before it shows it (xvault-spec XV-19, XV-63). The opening of a bucket's keys has the same
/// code for an opening that does not check ([`crate::signer::BucketOpening::check`]: no chain, no
/// record or wrapped key, a record or link off its shape) and for a key of the current epoch that
/// its record's `key_check` does not confirm, which the signer finds before it answers.
pub const APPROVAL_INVALID: ErrorCode = ErrorCode {
    code: "approval_invalid",
    kind: ErrorKind::BadRequest,
    description: "The approval does not check, and nothing was signed: it names no signer or one key twice, its SignDocs differ in anything but the account number, or a key is not one of the auth info's signers in SIGN_MODE_DIRECT; or, as the vault reads it, the bytes of a SignDoc, its body or its auth info are not their canonical protobuf, a signer info is no secp256k1 key in SIGN_MODE_DIRECT or names a key twice, the fee's amount or granter does not read, or an address is not canonical lower-case bech32 of Aura; or, in the opening of a bucket's keys, the opening has no chain, no record or no wrapped key, a record or a link off its shape, or the key of the current epoch is not the one its record's key check confirms.",
};

/// The key signs only for another chain than the approval's `SignDoc` names: a localnet key
/// for the chain of a network of the kind `local` (decision X-13), a vault's key for the chain
/// it was made for.
pub const KEY_FOR_ANOTHER_CHAIN: ErrorCode = ErrorCode {
    code: "key_for_another_chain",
    kind: ErrorKind::Forbidden,
    description: "The key signs only for another chain than the SignDoc names: a localnet key for a chain of a network of the kind `local`, a vault's key for the chain it was made for; nothing was signed.",
};

/// A signature of the vault's answer to an approval does not check (decision X-26): x gives out
/// no signature it did not verify. Its shape, one signature of each key asked for, in order,
/// the vault's client checks (`answer_unreadable`).
pub const VAULT_SIGNATURE_INVALID: ErrorCode = ErrorCode {
    code: "vault_signature_invalid",
    kind: ErrorKind::BadGateway,
    description: "A signature of the vault's answer to an approval has r or s out of range or a high s, or does not verify with its key over the SHA-256 of its SignDoc; x gives no signature.",
};

/// The file of a delegated key the terminal signs with (decision X-32) is not one to take: not
/// of the vault's export format, open to other users than its owner, or with an address that is
/// not its private key's.
pub const DELEGATED_KEY_FILE_INVALID: ErrorCode = ErrorCode {
    code: "delegated_key_file_invalid",
    kind: ErrorKind::BadRequest,
    description: "The file of the delegated key X_DELEGATED_KEY_FILE names does not read, is open to other users than its owner (chmod 600 it), is not of the format xvault/delegated-key/v3, or holds no secp256k1 private key of its address; x signs nothing with it.",
};

/// Both variables of a delegated key's source are set, `X_DELEGATED_KEY_FILE` (decision X-32) and
/// `X_DELEGATED_KEY_LABEL` (decision X-41): x takes neither and sends nothing.
pub const DELEGATED_KEY_SOURCE_AMBIGUOUS: ErrorCode = ErrorCode {
    code: "delegated_key_source_ambiguous",
    kind: ErrorKind::BadRequest,
    description: "X_DELEGATED_KEY_FILE and X_DELEGATED_KEY_LABEL are both set, and x picks neither: unset one of them; nothing was signed and nothing was sent.",
};

/// A label both of the terminal's sources of keys hold, the vault and the localnet keys, or a
/// public key both hold (decision X-27).
pub const KEY_LABEL_AMBIGUOUS: ErrorCode = ErrorCode {
    code: "key_label_ambiguous",
    kind: ErrorKind::Conflict,
    description: "Both sources of keys, the vault and the localnet keys, hold a key of this label, or this public key; x picks neither.",
};

// The vault's own refusals (xvault-spec, XV-23): of `vault.keys.query.list` and
// `vault.approvals.command.approve`, a control key's fresh proof included.

pub const VAULT_ABSENT: ErrorCode = ErrorCode {
    code: "vault_absent",
    kind: ErrorKind::NotFound,
    description: "This device keeps no vault: create one with `xvault create` or recover one with `xvault recover`.",
};

pub const VAULT_LOCKED: ErrorCode = ErrorCode {
    code: "vault_locked",
    kind: ErrorKind::Conflict,
    description: "The vault is locked: its keys lie in its sealed layer until `xvault unlock` opens a session.",
};

pub const VAULT_DAMAGED: ErrorCode = ErrorCode {
    code: "vault_damaged",
    kind: ErrorKind::Internal,
    description: "The vault's copy on this device does not read, or has no freshness mark.",
};

/// The vault's copy on this device was changed by another process while the person's session ran
/// or a ceremony held the turn: the vault ended the session and signed nothing. Asking again
/// opens a session on the copy as it is (xvault-spec XV-23).
pub const VAULT_CHANGED: ErrorCode = ErrorCode {
    code: "vault_changed",
    kind: ErrorKind::Conflict,
    description: "The vault's copy on this device was changed by another process; the vault ended the session and signed nothing: unlock it again and ask again.",
};

pub const WINDOW_REFUSED: ErrorCode = ErrorCode {
    code: "window_refused",
    kind: ErrorKind::Forbidden,
    description: "The person refused in the vault's window; nothing was signed.",
};

pub const SECRET_WRONG: ErrorCode = ErrorCode {
    code: "secret_wrong",
    kind: ErrorKind::Forbidden,
    description: "No guardian opened with the fresh proof given for a control key, after every try; nothing was signed.",
};

pub const GUARDIAN_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "guardian_unavailable",
    kind: ErrorKind::Conflict,
    description: "The fresh proof a control key asks for does not work on this device now: no hardware key plugged in, or none of the vault's guardians of that kind.",
};

pub const MESSAGE_NOT_SHOWN: ErrorCode = ErrorCode {
    code: "message_not_shown",
    kind: ErrorKind::BadRequest,
    description: "The transaction holds something the vault's window cannot show, so the vault does not sign it.",
};

/// What a delegated key may not sign, which x refuses before simulating (decision X-29), the
/// signer of a delegated key's file before signing (decision X-32) and the vault before signing
/// (xvault-spec XV-59 to XV-63), and a grant off the vault's rules of delegation, which the vault
/// refuses.
pub const APPROVAL_OUT_OF_SCOPE: ErrorCode = ErrorCode {
    code: "approval_out_of_scope",
    kind: ErrorKind::Forbidden,
    description: "The approval lies outside what may be delegated, and x or the vault refused it before anything was signed. A delegated key signs only alone, one MsgExec of which it is the grantee, carrying only types of its scope from the address of its identity's active key, which is the fee's granter and granted those types on the chain with grants that have not expired; no message of ID-67 at any depth and none that carries other messages; and only for an identity the chain has, with an active key. The vault grants only types it delegates, and grants its own delegated key only by its rules.",
};

/// A grant of the vault's keys to an address outside the vault's delegated keys without a term or
/// for longer than 30 days (xvault-spec XV-15).
pub const GRANT_TOO_LONG: ErrorCode = ErrorCode {
    code: "grant_too_long",
    kind: ErrorKind::Forbidden,
    description: "The transaction grants an address outside the vault's delegated keys a grant or an allowance without an expiration or for longer than 30 days, which the vault does not sign.",
};

pub const PLATFORM_WRAP_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "platform_wrap_unavailable",
    kind: ErrorKind::Unavailable,
    description: "The platform cannot unwrap the vault's copy on this device.",
};

// The vault's window, which shows a transaction and asks for consent (XV-24).

pub const WINDOW_UNAVAILABLE: ErrorCode = ErrorCode {
    code: "window_unavailable",
    kind: ErrorKind::Unavailable,
    description: "The vault can show no window: no pinentry program, or none that starts.",
};

pub const WINDOW_FAILED: ErrorCode = ErrorCode {
    code: "window_failed",
    kind: ErrorKind::Internal,
    description: "The vault's window failed while it was shown.",
};

pub const WINDOW_TEXT_TOO_LONG: ErrorCode = ErrorCode {
    code: "window_text_too_long",
    kind: ErrorKind::Internal,
    description: "A text was too long for the vault's window.",
};

pub const WINDOW_TEXT_NOT_SHOWABLE: ErrorCode = ErrorCode {
    code: "window_text_not_showable",
    kind: ErrorKind::Internal,
    description: "A text could not be shown in the vault's window.",
};

// The hardware key of a control key's fresh proof (XV-14); not those only a registration or a
// new PIN gives.

pub const HARDWARE_KEY_ABSENT: ErrorCode = ErrorCode {
    code: "hardware_key_absent",
    kind: ErrorKind::Unavailable,
    description: "The hardware key of a control key's fresh proof was unplugged during the proof.",
};

pub const HARDWARE_KEY_CANNOT_VERIFY: ErrorCode = ErrorCode {
    code: "hardware_key_cannot_verify",
    kind: ErrorKind::Forbidden,
    description: "The hardware key has no PIN and does not verify the person itself.",
};

pub const HARDWARE_KEY_PIN_REQUIRED: ErrorCode = ErrorCode {
    code: "hardware_key_pin_required",
    kind: ErrorKind::Forbidden,
    description: "The hardware key needs its PIN.",
};

pub const HARDWARE_KEY_PIN_WRONG: ErrorCode = ErrorCode {
    code: "hardware_key_pin_wrong",
    kind: ErrorKind::Forbidden,
    description: "A wrong PIN of the hardware key, with the last tries kept.",
};

pub const HARDWARE_KEY_PIN_BLOCKED: ErrorCode = ErrorCode {
    code: "hardware_key_pin_blocked",
    kind: ErrorKind::Forbidden,
    description: "The hardware key's PIN is blocked.",
};

pub const HARDWARE_KEY_PIN_AUTH_BLOCKED: ErrorCode = ErrorCode {
    code: "hardware_key_pin_auth_blocked",
    kind: ErrorKind::Forbidden,
    description: "Three wrong PINs since the hardware key was plugged in: unplug it and plug it in again.",
};

pub const HARDWARE_KEY_PIN_NOT_SET: ErrorCode = ErrorCode {
    code: "hardware_key_pin_not_set",
    kind: ErrorKind::Forbidden,
    description: "The hardware key has no PIN.",
};

pub const HARDWARE_KEY_PIN_POLICY: ErrorCode = ErrorCode {
    code: "hardware_key_pin_policy",
    kind: ErrorKind::BadRequest,
    description: "The PIN typed does not fit the hardware key's rules.",
};

pub const HARDWARE_KEY_VERIFICATION_BLOCKED: ErrorCode = ErrorCode {
    code: "hardware_key_verification_blocked",
    kind: ErrorKind::Forbidden,
    description: "The hardware key's own verification (a fingerprint) is blocked.",
};

pub const HARDWARE_KEY_NOT_TOUCHED: ErrorCode = ErrorCode {
    code: "hardware_key_not_touched",
    kind: ErrorKind::Forbidden,
    description: "The hardware key was not touched in time.",
};

pub const HARDWARE_KEY_DENIED: ErrorCode = ErrorCode {
    code: "hardware_key_denied",
    kind: ErrorKind::Forbidden,
    description: "The hardware key refused: most often the touch did not reach it.",
};

pub const HARDWARE_KEY_NO_SECRET: ErrorCode = ErrorCode {
    code: "hardware_key_no_secret",
    kind: ErrorKind::Internal,
    description: "The hardware key gave no secret.",
};

pub const HARDWARE_KEY_ONE_SECRET: ErrorCode = ErrorCode {
    code: "hardware_key_one_secret",
    kind: ErrorKind::Unavailable,
    description: "The hardware key gives one secret of the two the vault asks, so it gives no fresh proof.",
};

pub const HARDWARE_KEY_FAILED: ErrorCode = ErrorCode {
    code: "hardware_key_failed",
    kind: ErrorKind::Internal,
    description: "The hardware key or its library failed.",
};

// The vault's files and the platform's wrapping of its copy, which a locked vault reads.

pub const FILES_EXPOSED: ErrorCode = ErrorCode {
    code: "files_exposed",
    kind: ErrorKind::Forbidden,
    description: "The vault's files are not the user's alone.",
};

pub const FILES_MALFORMED: ErrorCode = ErrorCode {
    code: "files_malformed",
    kind: ErrorKind::Internal,
    description: "The vault's freshness mark is damaged.",
};

pub const FILES_FAILED: ErrorCode = ErrorCode {
    code: "files_failed",
    kind: ErrorKind::Internal,
    description: "The vault's files failed.",
};

pub const PLATFORM_WRAP_REFUSED: ErrorCode = ErrorCode {
    code: "platform_wrap_refused",
    kind: ErrorKind::Internal,
    description: "The vault's copy does not unwrap under this device's key.",
};

pub const PLATFORM_WRAP_FAILED: ErrorCode = ErrorCode {
    code: "platform_wrap_failed",
    kind: ErrorKind::Unavailable,
    description: "The platform's keychain failed.",
};

// The vault's daemon, for a client that opens one connection per call.

pub const MESSAGE_TOO_LONG: ErrorCode = ErrorCode {
    code: "message_too_long",
    kind: ErrorKind::PayloadTooLarge,
    description: "The approval's message to the vault is longer than 1 MiB.",
};

pub const TOO_MANY_CONNECTIONS: ErrorCode = ErrorCode {
    code: "too_many_connections",
    kind: ErrorKind::Unavailable,
    description: "The vault's daemon serves as many connections as it takes; try again.",
};

pub const PEER_REFUSED: ErrorCode = ErrorCode {
    code: "peer_refused",
    kind: ErrorKind::Forbidden,
    description: "The vault's daemon answers only processes of its own user.",
};

// The vault's client, xvault-client.

pub const DAEMON_NOT_RUNNING: ErrorCode = ErrorCode {
    code: "daemon_not_running",
    kind: ErrorKind::Unavailable,
    description: "No vault daemon answers on its socket: `xvault install` starts it as a service.",
};

pub const DAEMON_CONNECTION_FAILED: ErrorCode = ErrorCode {
    code: "daemon_connection_failed",
    kind: ErrorKind::Unavailable,
    description: "The connection to the vault's daemon failed.",
};

pub const ANSWER_UNREADABLE: ErrorCode = ErrorCode {
    code: "answer_unreadable",
    kind: ErrorKind::BadGateway,
    description: "The vault daemon's answer is not one of its protocol: e.g. an approval's answer without one signature of each key asked for, in their order, or a code outside the signer's list.",
};

/// The vault's own codes, which its signer passes through one to one (decision X-26).
pub const VAULT: &[ErrorCode] = &[
    VAULT_ABSENT,
    VAULT_LOCKED,
    VAULT_DAMAGED,
    VAULT_CHANGED,
    WINDOW_REFUSED,
    SECRET_WRONG,
    GUARDIAN_UNAVAILABLE,
    MESSAGE_NOT_SHOWN,
    APPROVAL_OUT_OF_SCOPE,
    GRANT_TOO_LONG,
    PLATFORM_WRAP_UNAVAILABLE,
    WINDOW_UNAVAILABLE,
    WINDOW_FAILED,
    WINDOW_TEXT_TOO_LONG,
    WINDOW_TEXT_NOT_SHOWABLE,
    HARDWARE_KEY_ABSENT,
    HARDWARE_KEY_CANNOT_VERIFY,
    HARDWARE_KEY_PIN_REQUIRED,
    HARDWARE_KEY_PIN_WRONG,
    HARDWARE_KEY_PIN_BLOCKED,
    HARDWARE_KEY_PIN_AUTH_BLOCKED,
    HARDWARE_KEY_PIN_NOT_SET,
    HARDWARE_KEY_PIN_POLICY,
    HARDWARE_KEY_VERIFICATION_BLOCKED,
    HARDWARE_KEY_NOT_TOUCHED,
    HARDWARE_KEY_DENIED,
    HARDWARE_KEY_NO_SECRET,
    HARDWARE_KEY_ONE_SECRET,
    HARDWARE_KEY_FAILED,
    FILES_EXPOSED,
    FILES_MALFORMED,
    FILES_FAILED,
    PLATFORM_WRAP_REFUSED,
    PLATFORM_WRAP_FAILED,
    MESSAGE_TOO_LONG,
    TOO_MANY_CONNECTIONS,
    PEER_REFUSED,
    DAEMON_NOT_RUNNING,
    DAEMON_CONNECTION_FAILED,
    ANSWER_UNREADABLE,
];

/// Every code the opening of an owner bucket's epoch keys can end with
/// ([`crate::signer::open_bucket_keys`], decision X-12, xvault-spec XV-54): its own closed
/// list, a part of [`ALL`]. `key_not_found`: the signer has no key that opens a wrapped key, or
/// holds no keys of buckets; `approval_invalid`: the opening does not check, or the signer found
/// the key of the current epoch not the one its record's `key_check` confirms;
/// `key_for_another_chain`: the key that opened is of another chain than the bucket's;
/// `answer_unreadable`: the signer's answer is not an opening's: of another bucket, of epochs
/// other than those the links reach, or with a key the caller's `key_check` does not confirm.
/// The rest are the vault's, of the call and its window: there is no fresh proof, so no hardware
/// key code, and no transaction, so none of a transaction's.
pub const OPEN_BUCKET_KEYS: &[ErrorCode] = &[
    KEY_NOT_FOUND,
    APPROVAL_INVALID,
    KEY_FOR_ANOTHER_CHAIN,
    ANSWER_UNREADABLE,
    VAULT_ABSENT,
    VAULT_LOCKED,
    VAULT_DAMAGED,
    VAULT_CHANGED,
    WINDOW_REFUSED,
    PLATFORM_WRAP_UNAVAILABLE,
    WINDOW_UNAVAILABLE,
    WINDOW_FAILED,
    WINDOW_TEXT_TOO_LONG,
    WINDOW_TEXT_NOT_SHOWABLE,
    FILES_EXPOSED,
    FILES_MALFORMED,
    FILES_FAILED,
    PLATFORM_WRAP_REFUSED,
    PLATFORM_WRAP_FAILED,
    MESSAGE_TOO_LONG,
    TOO_MANY_CONNECTIONS,
    PEER_REFUSED,
    DAEMON_NOT_RUNNING,
    DAEMON_CONNECTION_FAILED,
];

/// Every code of the signer port: x's own, then the vault's of [`VAULT`].
pub const ALL: &[ErrorCode] = &[
    KEY_NOT_FOUND,
    KEY_UNREADABLE,
    APPROVAL_INVALID,
    KEY_FOR_ANOTHER_CHAIN,
    VAULT_SIGNATURE_INVALID,
    DELEGATED_KEY_FILE_INVALID,
    DELEGATED_KEY_SOURCE_AMBIGUOUS,
    KEY_LABEL_AMBIGUOUS,
    VAULT_ABSENT,
    VAULT_LOCKED,
    VAULT_DAMAGED,
    VAULT_CHANGED,
    WINDOW_REFUSED,
    SECRET_WRONG,
    GUARDIAN_UNAVAILABLE,
    MESSAGE_NOT_SHOWN,
    APPROVAL_OUT_OF_SCOPE,
    GRANT_TOO_LONG,
    PLATFORM_WRAP_UNAVAILABLE,
    WINDOW_UNAVAILABLE,
    WINDOW_FAILED,
    WINDOW_TEXT_TOO_LONG,
    WINDOW_TEXT_NOT_SHOWABLE,
    HARDWARE_KEY_ABSENT,
    HARDWARE_KEY_CANNOT_VERIFY,
    HARDWARE_KEY_PIN_REQUIRED,
    HARDWARE_KEY_PIN_WRONG,
    HARDWARE_KEY_PIN_BLOCKED,
    HARDWARE_KEY_PIN_AUTH_BLOCKED,
    HARDWARE_KEY_PIN_NOT_SET,
    HARDWARE_KEY_PIN_POLICY,
    HARDWARE_KEY_VERIFICATION_BLOCKED,
    HARDWARE_KEY_NOT_TOUCHED,
    HARDWARE_KEY_DENIED,
    HARDWARE_KEY_NO_SECRET,
    HARDWARE_KEY_ONE_SECRET,
    HARDWARE_KEY_FAILED,
    FILES_EXPOSED,
    FILES_MALFORMED,
    FILES_FAILED,
    PLATFORM_WRAP_REFUSED,
    PLATFORM_WRAP_FAILED,
    MESSAGE_TOO_LONG,
    TOO_MANY_CONNECTIONS,
    PEER_REFUSED,
    DAEMON_NOT_RUNNING,
    DAEMON_CONNECTION_FAILED,
    ANSWER_UNREADABLE,
];
