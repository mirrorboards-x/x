use aura_chain_sdk::aura::identity::v1::QueryIdentityByNameRequest;
use aura_chain_sdk::aura::service::v1::{
    MsgCreateService, MsgCreateServiceResponse, QueryServiceByAddressRequest,
};
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{Address, CallContext, DecimalString, Failure, Transaction};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::{
    IDENTITY_BY_NAME, IDENTITY_NOT_FOUND, organization_hosting_account,
};
use x_ports::chain::service::{INVALID_NAME, SERVICE_BY_ADDRESS};
use x_ports::chain::{ChainError, ChainRead, TxMessage};

use crate::ports::ServicePorts;
use crate::queries::{
    ERRORS, INVALID_CAPABILITIES_HASH, INVALID_SERVICE_KIND, SERVICE_NAME_TAKEN, is_not_found,
};
use crate::routes::_query::create::planned;
use crate::service::split_address;

/// The bytes of a capabilities hash: a SHA-256.
const CAPABILITIES_HASH_BYTES: usize = 32;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = ServiceCreateRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The new service's address, `<identity>:<name>`, e.g. `acme:public`.
    #[word]
    pub address: String,
    /// The kind of the public service: `xagent`, `xmcp`, `xserver` or `xautomation`; the chain
    /// decides which kinds are valid.
    pub kind: String,
    /// The SHA-256 of the service's off-chain description, 64 hex digits.
    pub capabilities_hash: String,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The service created.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ServiceCreateResponse)]
pub struct Response {
    /// The new service's number on the chain.
    pub id: DecimalString,
    pub address: String,
    /// The transaction that created it.
    pub transaction: Transaction,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The address is not `<identity>:<name>`.
    #[refusal(bad_request, code = "service_address_invalid", message = "{reason}")]
    ServiceAddressInvalid { reason: String },

    /// The capabilities hash is not 64 hex digits.
    #[refusal(bad_request, code = "capabilities_hash_invalid", message = "{reason}")]
    CapabilitiesHashInvalid { reason: String },

    /// The chain takes no public service of this kind.
    #[refusal(
        bad_request,
        code = "kind_invalid",
        message = "the chain takes no service of the kind {kind}: {log}"
    )]
    KindInvalid { kind: String, log: String },

    /// No identity has the name of the address.
    #[refusal(
        not_found,
        code = "identity_not_found",
        message = "no identity is named {identity}"
    )]
    IdentityNotFound { identity: String },

    /// The acting key is not the identity's active key, which signs for its services.
    #[refusal(
        forbidden,
        code = "not_active_key",
        message = "the acting key {key} is not the active key of {identity}, which signs for its services"
    )]
    NotActiveKey { identity: String, key: String },

    /// The simulation failed for lack of funds and the hosting account of the identity's
    /// organization, which the chain takes the deposit from (SV-9), spends less than the
    /// deposit; nothing was signed.
    #[refusal(
        conflict,
        code = "hosting_account_funds_insufficient",
        message = "the deposit of {deposit} comes from the hosting account {hosting_account} of the organization {organization}, which can spend {balance}: the account must be funded first, as the signer's own balance does not pay the deposit; nothing was signed"
    )]
    HostingAccountFundsInsufficient {
        organization: String,
        hosting_account: String,
        deposit: String,
        balance: String,
    },

    /// The identity has a service of this name.
    #[refusal(
        conflict,
        code = "service_name_taken",
        message = "a service has the address {address} already"
    )]
    ServiceNameTaken { address: String },
}

/// The message of a request and the hosting account of the identity's organization, which the
/// chain takes the deposit from (SV-9).
pub(crate) struct Checked {
    pub message: MsgCreateService,
    pub hosting_account: Address,
}

/// The message of a request, checked on the chain before anything is signed: the identity
/// exists, the acting key is its active key, and the address is free (X-11); and the hosting
/// account of its organization, which pays the deposit.
pub(crate) async fn checked_message(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Checked, Refused<Error>> {
    let (identity, name) = split_address(&request.address)
        .map_err(|reason| Error::ServiceAddressInvalid { reason })?;
    let capabilities_hash = hex::decode(&request.capabilities_hash)
        .ok()
        .filter(|hash| hash.len() == CAPABILITIES_HASH_BYTES)
        .ok_or_else(|| Error::CapabilitiesHashInvalid {
            reason: format!(
                "{:?} is no capabilities hash: 64 hex digits of a SHA-256",
                request.capabilities_hash
            ),
        })?;
    let acting = context.required_acting_key()?.acting_address();

    let query = QueryIdentityByNameRequest {
        name: identity.to_owned(),
    };
    let found = match chain.query(IDENTITY_BY_NAME, &query).await {
        Ok(found) => found,
        Err(ChainError::Refused(refusal)) if is_not_found(&refusal) => {
            return Err(Error::IdentityNotFound {
                identity: identity.to_owned(),
            }
            .into());
        }
        Err(error) => return Err(Failure::from(error).into()),
    };
    let found = found
        .identity
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?;
    let hosting_account = organization_hosting_account(&found);
    if found.active_key != acting.as_str() {
        return Err(Error::NotActiveKey {
            identity: identity.to_owned(),
            key: acting.to_string(),
        }
        .into());
    }

    let query = QueryServiceByAddressRequest {
        address: request.address.clone(),
    };
    match chain.query(SERVICE_BY_ADDRESS, &query).await {
        Ok(_) => {
            return Err(Error::ServiceNameTaken {
                address: request.address.clone(),
            }
            .into());
        }
        Err(ChainError::Refused(refusal)) if is_not_found(&refusal) => {}
        Err(error) => return Err(Failure::from(error).into()),
    }

    Ok(Checked {
        message: MsgCreateService {
            signer: acting.to_string(),
            name: name.to_owned(),
            kind: request.kind.clone(),
            capabilities_hash: capabilities_hash.into(),
            sealed: false,
        },
        hosting_account,
    })
}

/// The module's refusals of a creation as the router's own codes, through the table of the
/// errors the service module refuses with; any other stays `chain_refused`.
pub(crate) fn refusal_of(
    error: ChainError,
    request: &Request,
    message: &MsgCreateService,
) -> Refused<Error> {
    let Some(refusal) = error.refusal().cloned() else {
        return Failure::from(error).into();
    };
    let identity = || {
        split_address(&request.address)
            .map(|(identity, _)| identity.to_owned())
            .unwrap_or_else(|_| request.address.clone())
    };

    match refusal.registered_in(ERRORS) {
        Some(&SERVICE_NAME_TAKEN) => Error::ServiceNameTaken {
            address: request.address.clone(),
        }
        .into(),
        Some(&INVALID_SERVICE_KIND) => Error::KindInvalid {
            kind: request.kind.clone(),
            log: refusal.log,
        }
        .into(),
        Some(&INVALID_NAME) => Error::ServiceAddressInvalid {
            reason: refusal.log,
        }
        .into(),
        Some(&INVALID_CAPABILITIES_HASH) => Error::CapabilitiesHashInvalid {
            reason: refusal.log,
        }
        .into(),
        // The signer is the active key of no identity: the identity module's error.
        Some(&IDENTITY_NOT_FOUND) => Error::NotActiveKey {
            identity: identity(),
            key: message.signer.clone(),
        }
        .into(),
        _ => Failure::from(error).into(),
    }
}

/// Creates a public service of an identity: its active key, the acting key, signs
/// `MsgCreateService` and pays the fee; the chain takes the deposit from the hosting account of
/// the identity's organization (SV-9), which must have been funded. The command computes its plan
/// as the plan query does and signs the fee that plan shows; with the digest of the plan the
/// person saw, a plan that changed since is `plan_changed` and nothing is signed.
#[operation(
    summary = "Create a public service of an identity",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &ServicePorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), &request).await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;

    let submitted = ports
        .chain
        .submit(
            std::slice::from_ref(&context.required_acting_key()?.label),
            vec![TxMessage::of(&planned.message)],
            &planned.estimate,
        )
        .await
        .map_err(|error| refusal_of(error, &request, &planned.message))?;
    let created: MsgCreateServiceResponse = submitted.response(0)?;

    Ok(Response {
        id: DecimalString::from(created.service_id),
        address: request.address,
        transaction: submitted.transaction()?,
    })
}
