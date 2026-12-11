use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, SafeInteger};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

use crate::ports::ChainPortsRead;

/// `chain status` takes no field.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = ChainStatusRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {}

/// The node of the call's network.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ChainStatusResponse)]
pub struct Response {
    /// The chain the node serves, e.g. `aura-local-1`.
    pub chain_id: String,
    /// The height of the node's latest block.
    pub height: SafeInteger,
    /// The time of the latest block, RFC 3339 as the node writes it.
    pub block_time: String,
    /// The version of the node's CometBFT.
    pub node_version: String,
}

#[derive(Debug, OperationError)]
pub enum Error {}

/// The node's own status, read with CometBFT's `status`.
#[operation(
    summary = "Show the node of the network: chain, height and version",
    identity = "none"
)]
pub async fn handler(
    _context: &CallContext,
    ports: &ChainPortsRead,
    _request: Request,
) -> Result<Response, Refused<Error>> {
    let status = ports.chain.status().await?;
    let height = SafeInteger::try_from(status.height)
        .map_err(|failure| NODE_ANSWER_UNREADABLE.failure(failure.message))?;

    Ok(Response {
        chain_id: status.chain_id,
        height,
        block_time: status.block_time,
        node_version: status.node_version,
    })
}
