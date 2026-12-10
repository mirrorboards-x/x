use aura_chain_sdk::aura::identity::v1::QueryIdentityByNameRequest;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::chain::ChainError;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::IDENTITY_BY_NAME;

use crate::identity::Identity;
use crate::ports::IdentityPortsRead;
use crate::queries::is_identity_not_found;

/// `identity show <NAME>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = IdentityShowRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The identity's name, e.g. `acme` or `acme/agent`.
    #[word]
    pub name: String,
}

/// The identity of the name.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityShowResponse)]
pub struct Response {
    pub identity: Identity,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// No identity has this name.
    #[refusal(not_found, code = "identity_not_found", message = "no identity is named {name}")]
    IdentityNotFound { name: String },
}

/// The identity of a name, as the registry holds it.
#[operation(summary = "Show the identity of a name", identity = "none")]
pub async fn handler(
    _context: &CallContext,
    ports: &IdentityPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let query = QueryIdentityByNameRequest {
        name: request.name.clone(),
    };

    let found = match ports.chain.query(IDENTITY_BY_NAME, &query).await {
        Ok(found) => found,
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => {
            return Err(Error::IdentityNotFound { name: request.name }.into());
        }
        Err(error) => return Err(Failure::from(error).into()),
    };

    let identity = found
        .identity
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?;

    Ok(Response {
        identity: Identity::of_chain(identity)?,
    })
}
