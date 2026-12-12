use korea_core::neutral::{ItemStream, OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::CallContext;

use crate::ports::FixturePortsRead;

/// The most numbers one stream counts.
pub const LONGEST: u32 = 1000;

/// `fixture stream count <TO>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = FixtureCountRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The number to count to, from 1.
    #[word]
    pub to: u32,
    /// The number at which the stream fails instead of giving it.
    pub fail_at: Option<u32>,
}

/// One number.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureCountItem)]
pub struct Item {
    /// The number, from 1.
    pub number: u32,
}

/// What the stream answers when it counted to the end.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureCountResponse)]
pub struct Response {
    /// How many numbers the stream gave.
    pub count: u32,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The stream is asked to count further than it does.
    #[refusal(
        bad_request,
        code = "count_too_long",
        message = "the stream counts to {longest} at most, and {to} was asked"
    )]
    CountTooLong { to: u32, longest: u32 },

    /// The stream failed at the number it was told to fail at.
    #[refusal(
        conflict,
        code = "count_stopped",
        message = "the count stopped at {number}"
    )]
    CountStopped { number: u32 },
}

/// Gives the numbers from 1 to `to`, one item each, and answers with how many it gave. It
/// waits for nothing, so a cancel never ends it: it ends with its answer, or with its error.
#[operation(summary = "Count to a number", identity = "none", network = "none")]
pub async fn handler<'a>(
    _context: &'a CallContext,
    _ports: &'a FixturePortsRead,
    request: Request,
) -> Result<ItemStream<'a, Item, Response, Error>, Refused<Error>> {
    if request.to > LONGEST {
        return Err(Error::CountTooLong {
            to: request.to,
            longest: LONGEST,
        }
        .into());
    }

    Ok(ItemStream::produce(move |mut sink| async move {
        for number in 1..=request.to {
            if request.fail_at == Some(number) {
                return Err(Error::CountStopped { number }.into());
            }

            sink.item(Item { number }).await;
        }

        Ok(Response { count: request.to })
    }))
}
