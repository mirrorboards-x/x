use aura_chain_sdk::aura::service::v1::QueryServiceByAddressRequest;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::chain::ChainError;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::service::SERVICE_BY_ADDRESS;

use crate::ports::ServicePortsRead;
use crate::queries::is_not_found;
use crate::service::{Service, split_address};

/// `service show <ADDRESS>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = ServiceShowRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The service's address, `<identity>:<name>`, e.g. `acme:public`.
    #[word]
    pub address: String,
}

/// The service of the address.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ServiceShowResponse)]
pub struct Response {
    pub service: Service,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The address is not `<identity>:<name>`.
    #[refusal(bad_request, code = "service_address_invalid", message = "{reason}")]
    ServiceAddressInvalid { reason: String },

    /// No service has this address.
    #[refusal(
        not_found,
        code = "service_not_found",
        message = "no service has the address {address}"
    )]
    ServiceNotFound { address: String },
}

/// The service of an address, as the registry holds it.
#[operation(summary = "Show the service of an address", identity = "none")]
pub async fn handler(
    _context: &CallContext,
    ports: &ServicePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let (identity, _) = split_address(&request.address)
        .map_err(|reason| Error::ServiceAddressInvalid { reason })?;
    let query = QueryServiceByAddressRequest {
        address: request.address.clone(),
    };

    let found = match ports.chain.query(SERVICE_BY_ADDRESS, &query).await {
        Ok(found) => found,
        Err(ChainError::Refused(refusal)) if is_not_found(&refusal) => {
            return Err(Error::ServiceNotFound {
                address: request.address,
            }
            .into());
        }
        Err(error) => return Err(Failure::from(error).into()),
    };
    let service = found
        .service
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no service"))?;

    Ok(Response {
        service: Service::of_chain(identity, service)?,
    })
}
