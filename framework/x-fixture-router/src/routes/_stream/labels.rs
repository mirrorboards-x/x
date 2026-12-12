use korea_core::neutral::{ItemStream, OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::CallContext;

use crate::ports::FixturePortsRead;

/// `fixture stream labels <TO>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = FixtureLabelsRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The number to count to, from 1, at most 100.
    #[word]
    pub to: u32,
}

/// One number.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureLabelsItem)]
pub struct Item {
    /// The number, from 1.
    pub number: u32,
}

/// A number with its label.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureLabelsLabel)]
pub struct Label {
    /// The number, from 1.
    pub number: u32,
    /// The label of the number, `n` and the number.
    pub name: String,
}

/// What the stream answers: the labels of the numbers it gave, a main list for `-o name` and
/// `-o csv`.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureLabelsResponse)]
pub struct Response {
    pub labels: Vec<Label>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The stream is asked to count further than it does.
    #[refusal(
        bad_request,
        code = "labels_too_long",
        message = "the stream counts to 100 at most, and {to} was asked"
    )]
    TooLong { to: u32 },
}

/// Gives the numbers from 1 to `to`, one item each, and answers with their labels, a list the
/// terminal can show as names or as CSV.
#[operation(
    summary = "Count to a number and label it",
    identity = "none",
    network = "none",
    presentation(list = "labels", name = "name")
)]
pub async fn handler<'a>(
    _context: &'a CallContext,
    _ports: &'a FixturePortsRead,
    request: Request,
) -> Result<ItemStream<'a, Item, Response, Error>, Refused<Error>> {
    if request.to > 100 {
        return Err(Error::TooLong { to: request.to }.into());
    }

    Ok(ItemStream::produce(move |mut sink| async move {
        let mut labels = Vec::new();
        for number in 1..=request.to {
            sink.item(Item { number }).await;
            labels.push(Label {
                number,
                name: format!("n{number}"),
            });
        }

        Ok(Response { labels })
    }))
}
