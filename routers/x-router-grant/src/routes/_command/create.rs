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
    /// network's fee denomination, e.g. `5000000uakt`.
    pub spend_limit: String,
    /// When the grants end, RFC 3339 in UTC, e.g. `2027-01-10T00:00:00Z`; later than now.
    /// Without it they hold until they are revoked.
    pub expires: Option<String>,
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

    /// No key of the signer's list at the grantee's address is a delegated key of the acting
    /// key's identity, or its scope holds no type of message to grant.
    #[refusal(bad_request, code = "grantee_not_delegated", message = "{reason}")]
    GranteeNotDelegated { reason: String },

    /// The acting key is not the current active key of an identity, which alone grants for its
    /// delegated keys.
    #[refusal(forbidden, code = "not_active_key", message = "{reason}")]
    NotActiveKey { reason: String },

    /// The spend limit is no positive amount of the network's fee denomination.
    #[refusal(bad_request, code = "spend_limit_invalid", message = "{reason}")]
    SpendLimitInvalid { reason: String },

    /// The term is no time in RFC 3339, or it has passed.
    #[refusal(bad_request, code = "expires_invalid", message = "{reason}")]
    ExpiresInvalid { reason: String },

    /// The pair holds an allowance with an expiration the chain has not passed: `x/feegrant`
    /// v0.2.0 keeps that expiration queued after a revocation and deletes at that time the
    /// allowance granted now.
    #[refusal(
        conflict,
        code = "allowance_expiry_pending",
        message = "{granter} gives {grantee} a fee allowance that ends at {expiration}; the chain's feegrant module (v0.2.0) keeps that end queued when the allowance is revoked, and at {expiration} it would delete the allowance granted now. Nothing was signed: grant after {expiration}, when the chain has removed the old allowance"
    )]
    AllowanceExpiryPending {
        granter: String,
        grantee: String,
        expiration: String,
    },
}

/// Grants a delegated key of the signer each type of its scope and an allowance for its
/// `MsgExec`, in one transaction of the acting key, the current active key of the delegated
/// key's identity; an allowance the pair holds already is revoked first. The command computes
/// its plan as the plan query does and signs the fee that plan shows; with the digest of the
/// plan the person saw, a plan that changed since is `plan_changed` and nothing is signed.
#[operation(summary = "Grant a delegated key its scope and an allowance", identity = "required")]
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
