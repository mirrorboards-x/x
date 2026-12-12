use std::future::{pending, ready};

use korea_core::neutral::{ItemStream, OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::CallContext;

use crate::ports::FixturePortsRead;

/// The largest number a tail starts from.
pub const LATEST_START: u32 = 1_000_000;

/// `fixture stream tail <FROM>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = FixtureTailRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The number to start from.
    #[word]
    pub from: u32,
}

/// One number.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureTailItem)]
pub struct Item {
    /// The number, from the request's `from`.
    pub number: u32,
}

/// Never sent: this stream ends by cancellation or by an error.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureTailResponse)]
pub struct Response {}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The tail is asked to start further than it does.
    #[refusal(
        bad_request,
        code = "tail_starts_too_late",
        message = "the stream starts from {latest} at most, and {from} was asked"
    )]
    StartsTooLate { from: u32, latest: u32 },
}

/// Gives the numbers from `from` on, without an end. Each wait is the call's own wait on its
/// cancellation, which every port of the call reacts to as well (decision X-14): a cancelled
/// call ends with `cancelled`.
#[operation(summary = "Count without an end", identity = "none", network = "none")]
pub async fn handler<'a>(
    context: &'a CallContext,
    _ports: &'a FixturePortsRead,
    request: Request,
) -> Result<ItemStream<'a, Item, Response, Error>, Refused<Error>> {
    if request.from > LATEST_START {
        return Err(Error::StartsTooLate {
            from: request.from,
            latest: LATEST_START,
        }
        .into());
    }

    Ok(ItemStream::produce(move |mut sink| async move {
        for number in request.from..=u32::MAX {
            sink.item(Item { number }).await;
            context.until_cancelled(ready(Ok(()))).await?;
        }

        pending().await
    }))
}
