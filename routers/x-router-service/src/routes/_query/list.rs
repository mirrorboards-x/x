use aura_chain_sdk::aura::identity::v1::QueryIdentityByNameRequest;
use aura_chain_sdk::aura::service::v1::QueryServicesByIdentityRequest;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::chain::ChainError;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::IDENTITY_BY_NAME;

use crate::ports::ServicePortsRead;
use crate::queries::{SERVICES_BY_IDENTITY, is_not_found};
use crate::service::Service;

/// `service list <IDENTITY>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = ServiceListRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The identity whose services are listed, e.g. `acme`.
    #[word]
    pub identity: String,
}

/// The services of the identity.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ServiceListResponse)]
pub struct Response {
    pub services: Vec<Service>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// No identity has this name.
    #[refusal(
        not_found,
        code = "identity_not_found",
        message = "no identity is named {identity}"
    )]
    IdentityNotFound { identity: String },
}

/// The services of an identity, every page of them, in the order of the chain.
#[operation(
    summary = "List the services of an identity",
    identity = "none",
    presentation(list = "services", name = "address")
)]
pub async fn handler(
    _context: &CallContext,
    ports: &ServicePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let query = QueryIdentityByNameRequest {
        name: request.identity.clone(),
    };
    let found = match ports.chain.query(IDENTITY_BY_NAME, &query).await {
        Ok(found) => found,
        Err(ChainError::Refused(refusal)) if is_not_found(&refusal) => {
            return Err(Error::IdentityNotFound {
                identity: request.identity,
            }
            .into());
        }
        Err(error) => return Err(Failure::from(error).into()),
    };
    let identity_id = found
        .identity
        .map(|identity| identity.id)
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?;

    let services = ports
        .chain
        .query_every_page(
            SERVICES_BY_IDENTITY,
            |pagination| QueryServicesByIdentityRequest {
                identity_id,
                pagination: Some(pagination),
            },
            |response| (response.services, response.pagination),
        )
        .await
        .map_err(Failure::from)?
        .into_iter()
        .map(|service| Service::of_chain(&request.identity, service))
        .collect::<Result<Vec<_>, Failure>>()?;

    Ok(Response { services })
}
