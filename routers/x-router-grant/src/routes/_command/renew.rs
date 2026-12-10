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
    /// fee denomination, e.g. `5000000uakt`.
    pub spend_limit: String,
    /// When the renewed grants end, RFC 3339 in UTC, e.g. `2027-01-10T00:00:00Z`; later than
    /// now. Without it they hold until they are revoked.
    pub expires: Option<String>,
    /// Only the delegation of this key, `aura1…`; without it every delegation of the acting
    /// key the chain shows.
    pub grantee: Option<String>,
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

    /// The acting key is a delegated key, which grants nothing.
    #[refusal(forbidden, code = "not_active_key", message = "{reason}")]
    NotActiveKey { reason: String },

    /// The chain shows no delegation of the acting key to renew.
    #[refusal(not_found, code = "grant_not_found", message = "{reason}")]
    GrantNotFound { reason: String },

    /// The spend limit is no positive amount of the network's fee denomination.
    #[refusal(bad_request, code = "spend_limit_invalid", message = "{reason}")]
    SpendLimitInvalid { reason: String },

    /// The term is no time in RFC 3339, or it has passed.
    #[refusal(bad_request, code = "expires_invalid", message = "{reason}")]
    ExpiresInvalid { reason: String },

    /// A grantee's allowance has an expiration the chain has not passed: `x/feegrant` v0.2.0
    /// keeps that expiration queued after a revocation and deletes at that time the allowance
    /// granted now.
    #[refusal(
        conflict,
        code = "allowance_expiry_pending",
        message = "{granter} gives {grantee} a fee allowance that ends at {expiration}; the chain's feegrant module (v0.2.0) keeps that end queued when the allowance is revoked, and at {expiration} it would delete the allowance granted now. Nothing was signed: renew after {expiration}, when the chain has removed the old allowance"
    )]
    AllowanceExpiryPending {
        granter: String,
        grantee: String,
        expiration: String,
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
    let planned = planned(context, &ports.chain.reading(), &*ports.clock, &request).await?;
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
