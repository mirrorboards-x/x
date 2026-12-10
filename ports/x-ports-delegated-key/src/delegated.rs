//! The one transaction a delegated key signs, as the vault signs it without asking (xvault-spec
//! XV-61) and the chain port builds it (decision X-29): one signer, the key itself; exactly one
//! `MsgExec` whose grantee is the key; in it at least one message, each of a type of the key's
//! scope that the signer reads, none of the list ID-67 and none that carries others, all with one
//! signer; the fee paid through that signer's fee grant (`fee.granter` its address, `fee.payer`
//! empty); every address canonical lower-case bech32 of Aura. A memo of printable ASCII and a
//! `timeout_height` pass; a tip, an extension option, `unordered`, a `timeout_timestamp` and bytes
//! that are not their canonical protobuf (the `SignDoc`, its body and auth info, the `MsgExec`
//! and each message in it, which the vault reads the same way) do not. Anything else is `approval_out_of_scope`.

use aura_chain_sdk::aura::service::v1 as service;
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, SignDoc, TxBody};
use prost::{Message, Name};
use x_core::{Address, Delegation, Failure};
use x_ports::chain::delegation::OUTSIDE_AUTHZ;
use x_ports::signer::BytesToSign;
use x_ports::signer::failures::APPROVAL_OUT_OF_SCOPE;

/// The signer of a message of a type a delegated key may carry, read from its protobuf, which
/// must be canonical, as the vault reads it: the messages of `aura.service.v1` an identity's
/// active key signs (xvault-spec XV-59). A type the signer does not read is outside every scope
/// it approves: `None`.
fn signer_of(type_url: &str, value: &[u8]) -> Option<Result<String, Failure>> {
    fn signer<M: Message + Name + Default>(
        value: &[u8],
        of: fn(M) -> String,
    ) -> Result<String, Failure> {
        canonical_message::<M>(value, M::NAME).map(of)
    }

    let read = match type_url {
        url if url == service::MsgCreateService::type_url() => {
            signer(value, |message: service::MsgCreateService| message.signer)
        }
        url if url == service::MsgRenameService::type_url() => {
            signer(value, |message: service::MsgRenameService| message.signer)
        }
        url if url == service::MsgSetServiceCapabilities::type_url() => {
            signer(value, |message: service::MsgSetServiceCapabilities| {
                message.signer
            })
        }
        url if url == service::MsgDeleteService::type_url() => {
            signer(value, |message: service::MsgDeleteService| message.signer)
        }
        url if url == service::MsgDeclareBinding::type_url() => {
            signer(value, |message: service::MsgDeclareBinding| message.signer)
        }
        url if url == service::MsgConfirmBinding::type_url() => {
            signer(value, |message: service::MsgConfirmBinding| message.signer)
        }
        url if url == service::MsgRemoveBinding::type_url() => {
            signer(value, |message: service::MsgRemoveBinding| message.signer)
        }
        url if url == service::MsgSetSealedContent::type_url() => {
            signer(value, |message: service::MsgSetSealedContent| {
                message.signer
            })
        }
        _ => return None,
    };

    Some(read)
}

/// `approval_out_of_scope` for `problem`.
fn out_of_scope(problem: &str) -> Failure {
    APPROVAL_OUT_OF_SCOPE.failure(format!(
        "a delegated key signs only its one MsgExec, paid by the fee grant of the key it acts \
         for, and this transaction {problem}; nothing was signed"
    ))
}

/// `text`, an address of the transaction, when it is canonical: lower-case bech32 of Aura.
fn canonical(text: &str, what: &str) -> Result<Address, Failure> {
    let address = Address::parse(text)
        .map_err(|problem| out_of_scope(&format!("has no address as {what}: {problem}")))?;
    if address.as_str() != text {
        return Err(out_of_scope(&format!(
            "writes {what} {text} in upper case, not as the chain writes it"
        )));
    }

    Ok(address)
}

/// The message `M` of `bytes`, which must be its canonical protobuf.
fn canonical_message<M: Message + Default>(bytes: &[u8], what: &str) -> Result<M, Failure> {
    let message =
        M::decode(bytes).map_err(|error| out_of_scope(&format!("has no {what}: {error}")))?;
    if message.encode_to_vec() != bytes {
        return Err(out_of_scope(&format!(
            "has a {what} that is not its canonical protobuf"
        )));
    }

    Ok(message)
}

/// Refuses with `approval_out_of_scope` every transaction of `to_sign` but the one a delegated
/// key signs: the key of the address `grantee`, of the scope `delegation`. The caller checked the
/// approval ([`x_ports::signer::Approval::bytes_to_sign`]), its key and its chain.
pub fn check_delegated(
    to_sign: &[BytesToSign],
    grantee: &Address,
    delegation: &Delegation,
) -> Result<(), Failure> {
    let [only] = to_sign else {
        return Err(out_of_scope(&format!(
            "names {} signers, and a delegated key signs only alone",
            to_sign.len()
        )));
    };
    let sign_doc: SignDoc = canonical_message(&only.bytes, "SignDoc")?;
    let body: TxBody = canonical_message(&sign_doc.body_bytes, "body")?;
    let auth_info: AuthInfo = canonical_message(&sign_doc.auth_info_bytes, "auth info")?;

    if auth_info.signer_infos.len() != 1 {
        return Err(out_of_scope(&format!(
            "names {} signers in its auth info",
            auth_info.signer_infos.len()
        )));
    }
    // A tip is deprecated in the Cosmos SDK, and the vault refuses one (XV-61).
    #[allow(deprecated)]
    let has_a_tip = auth_info.tip.is_some();
    if has_a_tip {
        return Err(out_of_scope("has a tip"));
    }
    if !body.extension_options.is_empty() || !body.non_critical_extension_options.is_empty() {
        return Err(out_of_scope("has extension options"));
    }
    if body.unordered {
        return Err(out_of_scope("is unordered"));
    }
    if body.timeout_timestamp.is_some() {
        return Err(out_of_scope("has a timeout timestamp"));
    }
    if !body
        .memo
        .bytes()
        .all(|byte| byte.is_ascii_graphic() || byte == b' ')
    {
        return Err(out_of_scope(
            "has a memo of other characters than printable ASCII",
        ));
    }

    let [message] = body.messages.as_slice() else {
        return Err(out_of_scope(&format!(
            "carries {} messages, not one MsgExec",
            body.messages.len()
        )));
    };
    if message.type_url != MsgExec::type_url() {
        return Err(out_of_scope(&format!(
            "carries {}, not a MsgExec",
            message.type_url
        )));
    }
    let exec: MsgExec = canonical_message(message.value.as_ref(), "MsgExec")?;
    if canonical(&exec.grantee, "the MsgExec's grantee")? != *grantee {
        return Err(out_of_scope(&format!(
            "has a MsgExec of the grantee {}, not of the delegated key {grantee}",
            exec.grantee
        )));
    }
    if exec.msgs.is_empty() {
        return Err(out_of_scope("has a MsgExec that carries no message"));
    }

    let mut acting_for: Option<Address> = None;
    for inner in &exec.msgs {
        let type_url = inner.type_url.as_str();
        if OUTSIDE_AUTHZ.contains(&type_url) {
            return Err(out_of_scope(&format!(
                "carries {type_url}, which authz never executes (ID-67)"
            )));
        }
        if type_url == MsgExec::type_url() {
            return Err(out_of_scope("carries a MsgExec inside its MsgExec"));
        }
        if !delegation.messages.iter().any(|scoped| scoped == type_url) {
            return Err(out_of_scope(&format!(
                "carries {type_url}, outside the key's scope, which holds {}",
                delegation.messages.join(", ")
            )));
        }
        let signer = signer_of(type_url, inner.value.as_ref()).ok_or_else(|| {
            out_of_scope(&format!("carries {type_url}, whose signer x does not read"))
        })??;
        let signer = canonical(&signer, &format!("the signer of {type_url}"))?;
        match &acting_for {
            Some(first) if *first != signer => {
                return Err(out_of_scope(&format!(
                    "carries messages of two signers, {first} and {signer}"
                )));
            }
            Some(_) => {}
            None => acting_for = Some(signer),
        }
    }
    let acting_for = acting_for.expect("the MsgExec carries a message");

    let fee = auth_info.fee.unwrap_or_default();
    if !fee.payer.is_empty() {
        return Err(out_of_scope(&format!(
            "names the fee's payer {}",
            fee.payer
        )));
    }
    if fee.granter.is_empty() {
        return Err(out_of_scope(
            "names no fee granter, and the key it acts for pays through its fee grant",
        ));
    }
    if canonical(&fee.granter, "the fee's granter")? != acting_for {
        return Err(out_of_scope(&format!(
            "names the fee granter {}, not {acting_for}, the key its messages act for",
            fee.granter
        )));
    }

    Ok(())
}
