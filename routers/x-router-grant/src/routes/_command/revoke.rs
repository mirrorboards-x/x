use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Failure, Transaction};

use crate::ports::GrantPorts;
use crate::routes::_query::revoke::planned;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = GrantRevokeRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The key whose grants from the acting key end, `aura1…`.
    pub grantee: String,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The grants revoked.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantRevokeResponse)]
pub struct Response {
    /// The acting key, which revoked, `aura1…`.
    pub granter: String,
    pub grantee: String,
    /// The types of messages no longer granted.
    pub messages: Vec<String>,
    /// Whether the fee allowance was revoked too.
    pub allowance_revoked: bool,
    /// The transaction that revoked them, signed by the acting key.
    pub transaction: Transaction,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The grantee is no account address of Aura.
    #[refusal(bad_request, code = "address_invalid", message = "{reason}")]
    AddressInvalid { reason: String },

    /// The acting key is a delegated key, which grants and revokes nothing: an identity's key
    /// acts here.
    #[refusal(
        forbidden,
        code = "acting_key_delegated",
        message = "`{label}` is a delegated key, which grants and revokes nothing; act with a key of an identity, its active key"
    )]
    ActingKeyDelegated { label: String },

    /// The chain shows no grant x revokes and no allowance of the pair.
    #[refusal(not_found, code = "grant_not_found", message = "{reason}")]
    GrantNotFound { reason: String },
}

/// Revokes every `authz` grant of the acting key to the grantee whose type of messages x derives
/// (a `GenericAuthorization`'s, a `SendAuthorization`'s `MsgSend`) and its fee allowance, in one
/// transaction of the acting key; a grant of another authorization stays. The command computes its plan as the plan query does and
/// signs the fee that plan shows; with the digest of the plan the person saw, a plan that
/// changed since is `plan_changed` and nothing is signed.
#[operation(
    summary = "Revoke the grants of the acting key to a grantee",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &GrantPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), &request).await?;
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
        messages: planned
            .plan
            .grants
            .into_iter()
            .filter_map(|grant| grant.message)
            .collect(),
        allowance_revoked: planned.plan.allowance.is_some(),
        transaction: submitted.transaction()?,
    })
}
