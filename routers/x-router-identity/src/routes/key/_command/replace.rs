use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, DecimalString, ErrorKind, Failure, KeyLabel, Transaction};
use x_ports::chain::{Chain, ChainError};

use crate::ports::IdentityPorts;
use crate::queries::ERRORS;
use crate::routes::key::_query::replace::{PlannedReplacement, planned};

/// The gas the plan assumes the second transaction of a replacement uses in its simulation
/// without a moved grant: `MsgOfferKey` of the controller and `MsgAcceptKey` of the new key,
/// signed by both. Nothing can simulate it before the first transaction is in a block, since
/// the new key may have no account. The plan turns it into gas wanted and fee as any simulated
/// gas, times the network's adjustment (`ChainRead::estimate_of_gas`). After the first block the
/// command simulates the second and signs nothing when the simulation used more than the plan
/// assumed.
///
/// Measured on `aura-local-1` on 2026-12-10 (`hosts/x-host-terminal/tests/localnet.rs`): the
/// replacement of a control key, these two messages of two signers, used 106 687 gas in its
/// block. The assumption is about 1.4 times that, as [`ACCEPTANCE_GAS_EXPECTED`] is of an
/// acceptance; with the localnet's adjustment 1.5 such a replacement asks for 225 000 gas.
///
/// [`ACCEPTANCE_GAS_EXPECTED`]: crate::routes::_command::create::ACCEPTANCE_GAS_EXPECTED
pub const REPLACEMENT_GAS_EXPECTED: u64 = 150_000;

/// The gas the plan assumes each moved grant adds to the second transaction of an active key's
/// replacement, for each of its two messages: the grant from the new key and the revocation by
/// the current one, of an `authz` grant or of a fee allowance. The first moved message also
/// brings the current active key as the third signer.
///
/// Measured on `aura-local-1` on 2026-12-10 (`hosts/x-host-terminal/tests/localnet.rs`): the
/// replacement of an active key with one `authz` grant and one fee allowance moved, six messages
/// of three signers, used 181 009 gas in its block, 74 322 more than the two messages of a
/// control key's replacement, so about 18 600 for each moved message, the third signer included.
/// The assumption is about twice that, room for longer names and grants of other types, and
/// above the substitute node's 40 000 a message; with the localnet's adjustment 1.5 the
/// replacement of an active key with one grant and one allowance asks for 465 000 gas.
pub const MOVED_MESSAGE_GAS_EXPECTED: u64 = 40_000;

/// The role of a key of an identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[schema(as = IdentityKeyRole)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The key that acts for the identity and grants its delegated keys.
    Active,
    /// The key that replaces the identity's keys; a top-level identity's only.
    Control,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Control => "control",
        }
    }
}

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = IdentityKeyReplaceRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The name of the identity whose key is replaced, e.g. `acme`.
    #[word]
    pub name: String,
    /// The role replaced: `active` or `control`.
    pub role: Role,
    /// The label of the signer's key that takes the role, e.g. `acme_active-2`.
    pub new_key: KeyLabel,
    /// What the acting key sends the new key first, in the network's fee denomination, e.g.
    /// `1000000`; at least 1, since the transfer creates the new key's account, which the
    /// second transaction needs.
    pub new_key_funds: DecimalString,
    /// The label of the identity's current active key, for the active role only: the new key
    /// then gives again the delegations x gives (the grants of each delegated key that holds
    /// from it a fee allowance for `MsgExec` alone, and that allowance), and this key revokes
    /// them, signing the second transaction when it is not the acting key. Without it nothing
    /// moves: every grant stays with the replaced key, as when it is lost or compromised.
    pub replaced_key: Option<KeyLabel>,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The key replaced.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityKeyReplaceResponse)]
pub struct Response {
    pub name: String,
    pub role: Role,
    /// The address of the key that holds the role now, `aura1…`.
    pub new_key_address: String,
    /// The first transaction, which funded the new key, signed by the acting key.
    pub funding: Transaction,
    /// The second transaction, which offered and accepted the role and moved the grants.
    pub replacement: Transaction,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// No identity has this name.
    #[refusal(not_found, code = "identity_not_found", message = "no identity is named {name}")]
    IdentityNotFound { name: String },

    /// Only a top-level identity has a control key.
    #[refusal(
        bad_request,
        code = "identity_not_top_level",
        message = "{name} is an identity of its owner's space, which has no control key: its owner's active key controls it"
    )]
    IdentityNotTopLevel { name: String },

    /// The acting key is not the identity's controller, which alone offers its keys.
    #[refusal(forbidden, code = "not_control_key", message = "{reason}")]
    NotControlKey { reason: String },

    /// The new key is a delegated key, which is never the key of an identity.
    #[refusal(
        bad_request,
        code = "new_key_delegated",
        message = "`{label}` is a delegated key: it acts for the active key of the identity {identity} and is never the key of an identity itself"
    )]
    NewKeyDelegated { label: String, identity: String },

    /// The chain would not take the new key in the role: it holds the role, or another identity
    /// acts with it.
    #[refusal(conflict, code = "new_key_in_use", message = "{reason}")]
    NewKeyInUse { reason: String },

    /// The funds of the new key are no whole amount of at least 1.
    #[refusal(bad_request, code = "new_key_funds_invalid", message = "{reason}")]
    NewKeyFundsInvalid { reason: String },

    /// `--replaced-key` names another key than the chain's current active key, or is given for
    /// the control role.
    #[refusal(bad_request, code = "replaced_key_invalid", message = "{reason}")]
    ReplacedKeyInvalid { reason: String },

    /// The controller cannot spend, in the fee denomination, the funds of the new key and the
    /// fees of both transactions; nothing was sent.
    #[refusal(
        conflict,
        code = "controller_funds_insufficient",
        message = "the controller {controller} can spend {spendable}, and the replacement takes {needed}: the new key's funds and the fees of both transactions; nothing was sent"
    )]
    ControllerFundsInsufficient {
        controller: String,
        needed: String,
        spendable: String,
    },

    /// The new key holds its funds, and the simulation of the replacement used more gas than
    /// the plan assumed; nothing of the second transaction was signed.
    #[refusal(
        conflict,
        code = "replacement_gas_over_expected",
        message = "the new key `{label}` received {funding}, and nothing was replaced: the replacement's simulation used {gas} gas, more than the {expected} the plan assumed, so nobody signed it. `x identity show {name}` shows the identity; the command run again sends the funds again"
    )]
    ReplacementGasOverExpected {
        name: String,
        label: String,
        /// What the new key received and in which transaction.
        funding: String,
        gas: u64,
        expected: u64,
    },

    /// The new key holds its funds, and the replacement is known not to have happened: a signer,
    /// the simulation, `check_tx` or the block refused it.
    #[refusal(
        conflict,
        code = "key_not_replaced",
        message = "the new key `{label}` received {funding}, and the key of {name} was not replaced: {cause}; `x identity show {name}` shows the identity, and the command run again sends the funds again"
    )]
    KeyNotReplaced {
        name: String,
        label: String,
        /// What the new key received and in which transaction.
        funding: String,
        cause: String,
    },
}

/// Replaces the key of a role of an identity in two transactions. The first, of the acting key,
/// the identity's controller, sends the new key its funds, which create its account. The second,
/// once the first is in a block, is one transaction of several signers, the controller first,
/// which pays: `MsgOfferKey` of the controller and `MsgAcceptKey` of the new key, and for the
/// active role with `--replaced-key` the delegations x gives of the current active key given
/// again by the new key and revoked by the current one. The command computes its plan as the
/// plan query does and signs the fees that plan shows; with the digest of the plan the person
/// saw, a plan that changed since is `plan_changed` and nothing is signed.
#[operation(summary = "Replace the key of a role of an identity", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), &request).await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;
    let acting = context.required_acting_key()?;

    let funded = ports
        .chain
        .submit(
            std::slice::from_ref(&acting.label),
            planned.funding_messages,
            &planned.funding,
        )
        .await
        .map_err(Failure::from)?;
    let funding = funded.transaction()?;
    let replacement = replace(&ports.chain, &request, &planned.replacement, &funding).await?;

    Ok(Response {
        name: request.name,
        role: request.role,
        new_key_address: planned.plan.new_key_address,
        funding,
        replacement,
    })
}

/// The second transaction, with the gas and fee of the plan. It is simulated first, now that the
/// new key's account exists; when the simulation uses more gas than the plan assumed, nobody
/// signs it. Every failure says that the new key holds its funds and what is known of the
/// replacement: `key_not_replaced` when it is known not to have happened, `cancelled` for
/// Ctrl-C before its broadcast, and the failure's own code when it was broadcast and its block
/// is not known.
async fn replace(
    chain: &Chain,
    request: &Request,
    second: &PlannedReplacement,
    funding: &Transaction,
) -> Result<Transaction, Refused<Error>> {
    let name = &request.name;
    let sent = format!("{} {}", second.sent.amount, second.sent.denom);
    let funding_text = format!("{sent} in the transaction {}", funding.hash);
    let told = |failure: Failure, known: String| Failure {
        message: format!(
            "{}; the new key `{}` received {sent} in the transaction {}, and {known}: `x \
             identity show {name}` tells",
            failure.message, request.new_key, funding.hash
        ),
        ..failure
    };
    let not_replaced = |failure: Failure| -> Refused<Error> {
        if failure.kind == ErrorKind::Cancelled {
            return told(failure, "nothing was replaced".to_owned()).into();
        }
        let cause = match failure.code.as_str() {
            "chain_refused" => failure.message,
            code => format!("{code}: {}", failure.message),
        };

        Error::KeyNotReplaced {
            name: name.clone(),
            label: request.new_key.to_string(),
            funding: funding_text.clone(),
            cause,
        }
        .into()
    };
    let refusal_of = |error: ChainError| -> Failure {
        match error.refusal().and_then(|refusal| refusal.registered_in(ERRORS)) {
            Some(registered) => Failure {
                message: format!(
                    "the identity module refused: {}: {}",
                    registered.description,
                    error.refusal().map(|refusal| refusal.log.as_str()).unwrap_or_default()
                ),
                ..Failure::from(error)
            },
            None => Failure::from(error),
        }
    };

    let simulated = chain
        .reading()
        .estimate(&second.signers, &second.messages)
        .await
        .map_err(|error| not_replaced(refusal_of(error)))?;
    if simulated.gas_used() > second.gas_expected {
        return Err(Error::ReplacementGasOverExpected {
            name: name.clone(),
            label: request.new_key.to_string(),
            funding: funding_text,
            gas: simulated.gas_used(),
            expected: second.gas_expected,
        }
        .into());
    }

    let submitted = chain
        .submit(&second.signers, second.messages.clone(), &second.estimate)
        .await
        .map_err(|error| match error {
            ChainError::OutcomeUnknown { hash, failure } => told(
                failure,
                format!("the replacement {hash} may still be in a block"),
            )
            .into(),
            ChainError::RefusedInBlock { fee_taken, .. } => {
                let fee = second.estimate.fee();
                let paid = if fee_taken {
                    format!(
                        "the block took its fee, {} {}, from the acting key",
                        fee.amount, fee.denom
                    )
                } else {
                    "the chain's ante handler refused it, so it paid no fee".to_owned()
                };
                let failure = refusal_of(error);

                not_replaced(Failure {
                    message: format!("{}; {paid}", failure.message),
                    ..failure
                })
            }
            known => not_replaced(refusal_of(known)),
        })?;

    submitted.transaction().map_err(|failure| {
        told(
            failure,
            format!("the transaction {} replaced the key", submitted.hash),
        )
        .into()
    })
}
