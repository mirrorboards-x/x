use futures::stream;
use korea_core::neutral::{
    ItemStream, OperationError, OperationRequest, PlanDigest, Refused, operation,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::CallContext;
use x_ports::files::FileChunks;

use crate::ports::FixturePorts;

/// The request of the stream and of its plan, `_query/record.rs`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = FixtureRecordRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The file to write.
    #[word]
    pub path: String,
    /// How many times to write it, once for each number from 1.
    pub count: u32,
    /// The number at which the stream fails instead of writing.
    pub fail_at: Option<u32>,
    /// The digest of the plan the person consented to; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// A number whose write is done.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureRecordItem)]
pub struct Item {
    /// The number, from 1; the file now holds it.
    pub number: u32,
}

/// What the stream answers when it wrote to the end.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureRecordResponse)]
pub struct Response {
    /// How many writes are done.
    pub written: u32,
}

/// The errors of the stream and of its plan.
#[derive(Debug, OperationError)]
pub enum Error {
    /// The stream failed at the number it was told to fail at; the writes before it stay.
    #[refusal(
        conflict,
        code = "record_stopped",
        message = "the recording stopped at {number}"
    )]
    RecordStopped { number: u32 },
}

/// Writes the file once for each number and gives an item after each write. It changes nothing
/// before it opens: every write is inside the stream, after the digest of the plan was checked.
/// Its plan is the query of the same name.
#[operation(
    summary = "Write a file number by number",
    identity = "none",
    network = "none"
)]
pub async fn handler<'a>(
    _context: &'a CallContext,
    ports: &'a FixturePorts,
    request: Request,
) -> Result<ItemStream<'a, Item, Response, Error>, Refused<Error>> {
    Ok(ItemStream::produce(move |mut sink| async move {
        for number in 1..=request.count {
            if request.fail_at == Some(number) {
                return Err(Error::RecordStopped { number }.into());
            }

            let chunks: FileChunks = Box::pin(stream::once(async move {
                Ok(format!("{number}\n").into_bytes())
            }));
            ports.files.write(&request.path, chunks).await?;

            sink.item(Item { number }).await;
        }

        Ok(Response {
            written: request.count,
        })
    }))
}
