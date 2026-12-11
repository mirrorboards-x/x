//! The vault's refusals as the signer port's failures (decision X-26), one to one: a code of
//! [`VAULT`] keeps its code, kind and the vault's message; `key_not_found`, `approval_invalid`
//! and `key_for_another_chain` are the port's own codes of the same meaning, and `cancelled` and
//! `internal` Korea's. `vault_changed` is of [`VAULT`]: the vault's copy on this device was
//! changed by another process, which `approve` ends with (the session ended, nothing signed).
//! Every other code of the vault's closed list is one a client that speaks the protocol never
//! gets from `keys` or `approve` (a malformed message, an unknown operation, a second call on a
//! connection, a ceremony that changes the vault, the adding or export of a key, the envelope
//! store, which neither reaches), so it is `answer_unreadable`.

use x_core::{ErrorCode, ErrorKind, Failure};
use x_ports::signer::failures::{
    ANSWER_UNREADABLE, APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND, VAULT,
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

    /// The vault's copy changed under a ceremony, which ended the session: the code of the
    /// vault, a conflict the person resolves by asking again.
    #[test]
    fn a_vault_changed_by_another_process_is_vault_changed_and_a_conflict() {
        let failure = failure_of(refusal(Code::VaultChanged));

        assert_eq!(
            (failure.code.as_str(), failure.kind),
            ("vault_changed", ErrorKind::Conflict)
        );
        assert!(failure.message.contains("a refusal"), "{}", failure.message);
    }

    /// Every code of the client's closed list outside the signer's: neither the vault's of
    /// [`VAULT`], nor the port's own of [`SHARED`], nor Korea's `cancelled` and `internal`.
    #[test]
    fn a_code_keys_and_approve_never_end_with_is_answer_unreadable() {
        let outside: Vec<Code> = Code::ALL
            .iter()
            .copied()
            .filter(|code| signer_code(code.as_str()).is_none())
            .filter(|code| ![CANCELLED, INTERNAL].contains(&code.as_str()))
            .collect();
        assert!(
            outside.contains(&Code::RejoinRequired) && outside.contains(&Code::StoreFailed),
            "{outside:?}"
        );

        for code in outside {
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
