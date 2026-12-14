//! The `deployment` module of Aura where `x s3 mb` reads it: the params that fix the least
//! deposit of a deployment (aura-node `x/deployment`, `Params.MinDepositFor`). The router `s3`
//! makes the deployment of each replica of a bucket (XS-12) and pays this deposit from the
//! hosting account.

use std::time::Duration;

use aura_chain_sdk::aura::deployment::v1::DeploymentReclamation;
use aura_chain_sdk::aura::deployment::v1beta4::{
    DeploymentFilters, QueryDeploymentResponse, QueryDeploymentsRequest, QueryDeploymentsResponse,
    QueryParamsRequest, QueryParamsResponse,
};
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use x_core::{Address, Failure};

use super::failures::NODE_ANSWER_UNREADABLE;
use super::{ChainError, ChainRead, QueryMethod, RegisteredError};

/// The module's parameters.
pub const PARAMS: QueryMethod<QueryParamsRequest, QueryParamsResponse> =
    QueryMethod::new("/aura.deployment.v1beta4.Query/Params");

/// The deployments, filtered and in pages (`Query/Deployments`).
pub const DEPLOYMENTS: QueryMethod<QueryDeploymentsRequest, QueryDeploymentsResponse> =
    QueryMethod::new("/aura.deployment.v1beta4.Query/Deployments");

/// `ErrDeploymentExists` of `x/deployment`: the owner has a deployment of that sequence already,
/// open or closed (`deployment/v1/errors.go`, code 3).
pub const DEPLOYMENT_EXISTS: RegisteredError = RegisteredError {
    codespace: "deployment",
    code: 3,
    description: "Deployment exists",
};

/// The least deposit of a deployment in `denom` (`MinDepositFor`): `node_answer_unreadable` when
/// the params have none in that denomination, since the chain refuses a deployment in it.
pub async fn min_deposit(chain: &ChainRead, denom: &str) -> Result<Coin, Failure> {
    let params = chain
        .query(PARAMS, &QueryParamsRequest {})
        .await
        .map_err(Failure::from)?
        .params
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no deployment params"))?;

    params
        .min_deposits
        .into_iter()
        .find(|coin| coin.denom == denom)
        .ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the deployment params have no minimum deposit in {denom}"
            ))
        })
}

/// The reclamation a deployment asks of its leases: a window of at least `window`
/// (`DeploymentReclamation`).
pub fn reclamation_of(window: Duration) -> DeploymentReclamation {
    DeploymentReclamation {
        min_window: Some(pbjson_types::Duration {
            seconds: i64::try_from(window.as_secs()).unwrap_or(i64::MAX),
            nanos: 0,
        }),
    }
}

/// The deployments of `owner` that are active, each with its groups: the chain filters by owner and
/// state only (`DeploymentFilters` has no hash), so a caller keeps the ones whose hash it wants.
/// A closed deployment is left out: it holds no order and no lease (aura-node `x/deployment`
/// `Querier.Deployments`, which without a state gives the active and the closed).
pub async fn active_deployments(
    chain: &ChainRead,
    owner: &Address,
) -> Result<Vec<QueryDeploymentResponse>, ChainError> {
    let filters = DeploymentFilters {
        owner: owner.to_string(),
        state: "active".to_owned(),
        ..Default::default()
    };

    chain
        .query_every_page(
            DEPLOYMENTS,
            |pagination| QueryDeploymentsRequest {
                filters: Some(filters.clone()),
                pagination: Some(pagination),
            },
            |response| (response.deployments, response.pagination),
        )
        .await
}

/// The deployment `dseq` of `owner` in any state, with its groups (`Query/Deployments` of the
/// owner and the sequence, without a state, which gives the active and the closed): empty when the
/// owner has none of that sequence.
pub async fn deployments_of(
    chain: &ChainRead,
    owner: &Address,
    dseq: u64,
) -> Result<Vec<QueryDeploymentResponse>, ChainError> {
    let filters = DeploymentFilters {
        owner: owner.to_string(),
        dseq,
        ..Default::default()
    };

    chain
        .query_every_page(
            DEPLOYMENTS,
            |pagination| QueryDeploymentsRequest {
                filters: Some(filters.clone()),
                pagination: Some(pagination),
            },
            |response| (response.deployments, response.pagination),
        )
        .await
}
