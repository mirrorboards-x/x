//! The vault's refusals as the signer port's failures (decision X-26), one to one: a code of
//! [`VAULT`] keeps its code, kind and the vault's message; `key_not_found`, `approval_invalid`
//! and `key_for_another_chain` are the port's own codes of the same meaning, and `cancelled` and
//! `internal` Korea's. `rejoin_required` adds to the vault's message the commands that rejoin,
//! which the vault's protocol does not name. Every other code of the vault's closed list is one
//! a client that speaks the protocol never gets from `keys` or `approve` (a malformed message,
//! an unknown operation, a second call on a connection, the envelope store, which neither
//! reaches), so it is `answer_unreadable`.

use x_core::{ErrorCode, ErrorKind, Failure};
use x_ports::signer::failures::{
    ANSWER_UNREADABLE, APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND, REJOIN_REQUIRED,
    VAULT,
};
use xvault_client::ClientError;

/// The port's own codes the vault answers with, in their meaning in x.
const SHARED: &[ErrorCode] = &[KEY_NOT_FOUND, APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN];

/// Korea's code of a call that was cancelled.
const CANCELLED: &str = "cancelled";

/// Korea's code of a failure of the vault's own making.
const INTERNAL: &str = "internal";

/// The code of the signer port the vault's `code` is, if it is one.
pub fn signer_code(code: &str) -> Option<&'static ErrorCode> {
    VAULT
        .iter()
        .chain(SHARED)
        .find(|listed| listed.code == code)
}

/// The failure of the vault's refusal `error`.
pub fn failure_of(error: ClientError) -> Failure {
    let code = error.code.as_str();
    let message = format!("the vault: {}", error.message);

    if code == REJOIN_REQUIRED.code {
        return REJOIN_REQUIRED.failure(format!(
            "{message}; rejoin with `xvault recover --with hardware-key` or `xvault recover \
             --with recovery-code`, then run the command again"
        ));
    }
    if let Some(listed) = signer_code(code) {
        return listed.failure(message);
    }
    match code {
        CANCELLED => Failure::new(ErrorKind::Cancelled, CANCELLED, message),
        INTERNAL => Failure::new(ErrorKind::Internal, INTERNAL, message),
        _ => ANSWER_UNREADABLE.failure(format!(
            "the vault answered `{code}`, which neither keys nor an approval ends with: {}",
            error.message
        )),
    }
}

#[cfg(test)]
mod tests {
    use xvault_client::Code;

    use super::*;

    fn refusal(code: Code) -> ClientError {
        ClientError {
            code,
            kind: None,
            message: "a refusal".to_owned(),
        }
    }

    /// The list is the vault's: each of its codes is on the closed list of xvault-client.
    #[test]
    fn every_vault_code_of_the_signer_is_on_the_clients_list() {
        for listed in VAULT.iter().chain(SHARED) {
            assert!(
                Code::parse(listed.code).is_some(),
                "`{}` is no code of the vault",
                listed.code
            );
        }
    }

    #[test]
    fn a_code_of_the_list_passes_through_one_to_one() {
        for listed in VAULT.iter().chain(SHARED) {
            let code = Code::parse(listed.code).unwrap();

            let failure = failure_of(refusal(code));

            assert_eq!(failure.code, listed.code);
            assert_eq!(failure.kind, listed.kind);
            assert!(failure.message.contains("a refusal"), "{}", failure.message);
        }
    }

    #[test]
    fn rejoin_required_names_the_commands_that_rejoin() {
        let failure = failure_of(refusal(Code::RejoinRequired));

        assert_eq!(
            (failure.code.as_str(), failure.kind),
            ("rejoin_required", ErrorKind::Conflict)
        );
        assert!(failure.message.contains("a refusal"), "{}", failure.message);
        assert!(
            failure
                .message
                .contains("`xvault recover --with hardware-key`")
                && failure
                    .message
                    .contains("`xvault recover --with recovery-code`"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn korea_s_cancelled_and_internal_stay_korea_s() {
        let cancelled = failure_of(refusal(Code::Cancelled));
        let internal = failure_of(refusal(Code::Internal));

        assert_eq!(
            (cancelled.code.as_str(), cancelled.kind),
            ("cancelled", ErrorKind::Cancelled)
        );
        assert_eq!(
            (internal.code.as_str(), internal.kind),
            ("internal", ErrorKind::Internal)
        );
    }

    #[test]
    fn a_code_keys_and_approve_never_end_with_is_answer_unreadable() {
        let unknown = [
            Code::InvalidRequest,
            Code::UnknownOperation,
            Code::WrongKind,
            Code::MessageInvalid,
            Code::CallIdInUse,
            Code::TooManyCalls,
            Code::IdentityExists,
            Code::VaultExists,
            Code::HardwareKeyFull,
            Code::HardwareKeyCredProtectUnsupported,
            Code::GuardiansChangedElsewhere,
            Code::StoreUnconfigured,
            Code::VaultNotInStore,
            Code::StoreUnavailable,
            Code::StoreFailed,
            Code::StoreRefused,
        ];

        for code in unknown {
            let failure = failure_of(refusal(code));

            assert_eq!(failure.code, "answer_unreadable", "{code}");
            assert!(
                failure.message.contains(code.as_str()),
                "{}",
                failure.message
            );
        }
    }
}
