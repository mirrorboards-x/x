use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Failure, Transaction};

use crate::ports::GrantPorts;
use crate::routes::_query::create::planned;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = GrantCreateRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The address of the delegated key that gets the grants, `aura1…`: a key of the signer's
    /// list whose scope names the identity of the acting key, its current active key, and gives
    /// the types of messages.
    pub grantee: String,
    /// What the acting key pays at most of the delegated key's fees: a positive amount of the
    /// network's fee denomination, e.g. `5000000uakt`. Required, except for a tranche-key, a
    /// delegated key whose types are exactly `MsgDrawBudget` and `MsgSettleTranche`: its
    /// allowance is periodic with the limit of a period that aura-spec MS-92 gives, so a limit
    /// given for it is `spend_limit_not_for_tranche_key`.
    pub spend_limit: Option<String>,
    /// When the grants end, RFC 3339 in UTC, e.g. `2027-01-10T00:00:00Z`; later than now.
    /// Without it they hold until they are revoked.
    pub expires: Option<String>,
    /// The budget subject the grant of `MsgHostingExec` charges (aura-spec ID-80, BU-30): an
    /// identity name, e.g. `acme/ci`, or a service address `<identity>:<name>`, e.g.
    /// `acme:public`, of the acting identity's organization. Without it the grant charges the
    /// organization's root budget. For a delegated key whose scope holds `MsgHostingExec` only.
    pub budget_subject: Option<String>,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The grants made.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantCreateResponse)]
pub struct Response {
    /// The acting key, which granted, `aura1…`.
    pub granter: String,
    /// The delegated key, `aura1…`.
    pub grantee: String,
    /// The types of messages granted.
    pub messages: Vec<String>,
    /// The transaction that granted them, signed by the acting key.
    pub transaction: Transaction,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The grantee is no account address of Aura.
    #[refusal(bad_request, code = "address_invalid", message = "{reason}")]
    AddressInvalid { reason: String },

    /// `--budget-subject` is given for a delegated key whose scope holds no `MsgHostingExec`:
    /// only a `HostingExecAuthorization` has a budget subject (ID-80).
    #[refusal(
        bad_request,
        code = "budget_subject_without_hosting_exec",
        message = "{reason}"
    )]
    BudgetSubjectWithoutHostingExec { reason: String },

    /// `--budget-subject` is neither an identity name nor a service address `<identity>:<name>`.
    #[refusal(bad_request, code = "budget_subject_invalid", message = "{reason}")]
    BudgetSubjectInvalid { reason: String },

    /// The chain has no identity or service of the budget subject.
    #[refusal(not_found, code = "budget_subject_not_found", message = "{reason}")]
    BudgetSubjectNotFound { reason: String },

    /// The budget subject belongs to another organization than the acting key's identity: the
    /// chain reverts every spend under it (BU-30).
    #[refusal(
        bad_request,
        code = "budget_subject_outside_organization",
        message = "{reason}"
    )]
    BudgetSubjectOutsideOrganization { reason: String },

    /// No key of the signer's list at the grantee's address is a delegated key of the acting
    /// key's identity, or its scope holds no type of message to grant, or holds `MsgHostingExec`
    /// and no type of message it may execute.
    #[refusal(bad_request, code = "grantee_not_delegated", message = "{reason}")]
    GranteeNotDelegated { reason: String },

    /// The acting key is not the current active key of an identity, which alone grants for its
    /// delegated keys.
    #[refusal(forbidden, code = "not_active_key", message = "{reason}")]
    NotActiveKey { reason: String },

    /// The delegated key is no tranche-key and no `--spend-limit` is given: its allowance has a
    /// total limit.
    #[refusal(bad_request, code = "spend_limit_required", message = "{reason}")]
    SpendLimitRequired { reason: String },

    /// `--spend-limit` is given for a tranche-key, whose periodic allowance has no total limit.
    #[refusal(
        bad_request,
        code = "spend_limit_not_for_tranche_key",
        message = "{reason}"
    )]
    SpendLimitNotForTrancheKey { reason: String },

    /// The spend limit is no positive amount of the network's fee denomination.
    #[refusal(bad_request, code = "spend_limit_invalid", message = "{reason}")]
    SpendLimitInvalid { reason: String },

    /// The term is no time in RFC 3339, or it has passed.
    #[refusal(bad_request, code = "expires_invalid", message = "{reason}")]
    ExpiresInvalid { reason: String },

    /// The pair holds an allowance with an expiration, past or ahead: `x/feegrant` v0.2.0 keeps
    /// it queued after a revocation until an end-of-block cleanup takes it and then deletes the
    /// allowance granted now.
    #[refusal(
        conflict,
        code = "allowance_expiry_pending",
        message = "{granter} gives {grantee} a fee allowance with the expiration {expiration}; the chain's feegrant module (v0.2.0) keeps an expiration queued, also after the allowance is revoked and after the time has passed, until an end-of-block cleanup takes it, at most 200 a block, and then deletes the allowance the pair holds, one granted now too. Nothing was signed: grant once the chain no longer shows that allowance"
    )]
    AllowanceExpiryPending {
        granter: String,
        grantee: String,
        expiration: String,
    },

    /// The acting key is a delegated key, which grants and revokes nothing: an identity's key
    /// acts here.
    #[refusal(
        forbidden,
        code = "acting_key_delegated",
        message = "`{label}` is a delegated key, which grants and revokes nothing; act with a key of an identity, its active key"
    )]
    ActingKeyDelegated { label: String },

    /// The pair holds a fee allowance of a shape x does not read, so x knows neither its limit
    /// nor whether its expiration is queued.
    #[refusal(
        conflict,
        code = "allowance_unreadable",
        message = "{granter} gives {grantee} a fee allowance of the type {allowance}, whose shape x does not read, so it cannot tell whether the chain would delete an allowance granted again; nothing was signed: revoke it with `x grant revoke`, then grant once the chain no longer shows it"
    )]
    AllowanceUnreadable {
        granter: String,
        grantee: String,
        allowance: String,
    },
}

/// Grants a delegated key of the signer each type of its scope, a `GenericAuthorization`, but
/// `MsgHostingExec`, which gets one `HostingExecAuthorization` of exactly the inner types of its
/// scope with the budget subject `--budget-subject`, and an allowance for its
/// `MsgExec` (the periodic one of aura-spec MS-92 for a tranche-key), in one transaction of the acting key, the current active key of the delegated
/// key's identity; an allowance the pair holds already is revoked first. The command computes
/// its plan as the plan query does and signs the fee that plan shows; with the digest of the
/// plan the person saw, a plan that changed since is `plan_changed` and nothing is signed.
#[operation(
    summary = "Grant a delegated key its scope and an allowance",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &GrantPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(
        context,
        &ports.chain.reading(),
        &*ports.clock,
        &*ports.signer,
        &request,
    )
    .await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;

    let submitted = ports
        .chain
        .submit(
            std::slice::from_ref(&context.required_acting_key()?.label),
            planned.messages,
            &planned.estimate,
        )
        .await
        .map_err(Failure::from)?;

    Ok(Response {
        granter: planned.plan.granter,
        grantee: planned.plan.grantee,
        messages: planned.plan.messages,
        transaction: submitted.transaction()?,
    })
}
