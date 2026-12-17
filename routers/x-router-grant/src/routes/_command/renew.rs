use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Failure, Transaction};

use crate::grant::{Allowance, Grant};
use crate::ports::GrantPorts;
use crate::routes::_query::renew::planned;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = GrantRenewRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The new limit of each delegated key's fee allowance: a positive amount of the network's
    /// fee denomination, e.g. `5000000uakt`. Required when a delegation renewed is no
    /// tranche-key's, and applied to those. A tranche-key is a delegated key whose types are
    /// exactly `MsgDrawBudget` and `MsgSettleTranche`: its allowance is periodic and built again
    /// with the limit of a period that aura-spec MS-92 gives, so a limit given when every
    /// delegation renewed is a tranche-key's is `spend_limit_not_for_tranche_key`.
    pub spend_limit: Option<String>,
    /// When the renewed grants end, RFC 3339 in UTC, e.g. `2027-01-10T00:00:00Z`; later than
    /// now. Without it they hold until they are revoked.
    pub expires: Option<String>,
    /// Only the delegation of this key, `aura1…`; without it every delegation of the acting
    /// key the chain shows.
    pub grantee: Option<String>,
    /// The budget subject the renewed grants of `MsgHostingExec` charge (aura-spec ID-80, BU-30),
    /// an identity name or a service address `<identity>:<name>` of the acting identity's
    /// organization; without it each keeps the one the chain shows. Refused when no renewed
    /// delegation holds a `HostingExecAuthorization`.
    pub budget_subject: Option<String>,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The grants renewed.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantRenewResponse)]
pub struct Response {
    /// The acting key, which granted again, `aura1…`.
    pub granter: String,
    /// The grants as they are now.
    pub grants: Vec<Grant>,
    /// The allowances as they are now.
    pub allowances: Vec<Allowance>,
    /// The transaction that renewed them, signed by the acting key.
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

    /// The acting key is the active key of no identity.
    #[refusal(forbidden, code = "not_active_key", message = "{reason}")]
    NotActiveKey { reason: String },

    /// The chain shows no delegation of the acting key to renew.
    #[refusal(not_found, code = "grant_not_found", message = "{reason}")]
    GrantNotFound { reason: String },

    /// A delegation renewed is no tranche-key's and no `--spend-limit` is given: its allowance
    /// has a total limit.
    #[refusal(bad_request, code = "spend_limit_required", message = "{reason}")]
    SpendLimitRequired { reason: String },

    /// `--spend-limit` is given and every delegation renewed is a tranche-key's, whose periodic
    /// allowance has no total limit.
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

    /// A delegated key's allowance has an expiration, past or ahead: `x/feegrant` v0.2.0 keeps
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

/// Renews every delegation the acting key gives, or the one of a grantee: the
/// `GenericAuthorization` grants of each delegated key that holds from it a fee allowance for
/// `MsgExec` alone, with the new term, and that allowance with the new limit and no term, in
/// one transaction of the acting key; every other grant stays as it is. The command computes its plan as the plan query does and signs the fee that plan
/// shows; with the digest of the plan the person saw, a plan that changed since is
/// `plan_changed` and nothing is signed.
#[operation(summary = "Renew the grants of the acting key", identity = "required")]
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
        grants: planned.plan.grants,
        allowances: planned.plan.allowances,
        transaction: submitted.transaction()?,
    })
}
