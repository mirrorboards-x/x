use korea_core::neutral::{
    ItemStream, OperationError, OperationRequest, PlanDigest, Refused, operation,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, DecimalString};

use crate::download::{resolve, run};
use crate::ports::S3Ports;

/// The request of the stream and of its plan, `_query/cp.rs`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3CpRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// What to copy: an object as `xs3://<target>/<key>[?v=<n>]`, `<target>` being the bucket's
    /// address `<name>.<organization>` (XS-5) or its ref (XS-68), the key written as FORMAT.md
    /// §29.1 writes it, and `?v=<n>` a version from 1. Exactly one of the source and the target is
    /// an `xs3://` URI. The source is the object: a download.
    #[word]
    pub source: String,
    /// Where to put it: the path of a file. A target that exists is replaced, and keeps its mode;
    /// a directory is refused.
    #[word]
    pub target: String,
    /// Refuses a target that exists, before anything is read.
    #[serde(default)]
    pub no_overwrite: bool,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The bytes written so far.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3CpItem)]
pub struct Item {
    /// The bytes of the file the part holds now, those of an earlier try included; at most one
    /// item for each MiB, and one at the end.
    pub bytes_done: DecimalString,
    /// The plaintext bytes of the version, which the head of the version tells.
    pub bytes_total: DecimalString,
}

/// What the stream answers when the file is in place.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3CpResponse)]
pub struct Response {
    /// The address `<name>.<organization>` of the bucket.
    pub bucket: String,
    /// The key of the object as the URI names it.
    pub key: String,
    /// The number of the version that was downloaded.
    pub version: DecimalString,
    /// The bytes of the file.
    pub bytes: DecimalString,
    /// The path of the file, as given.
    pub target: String,
    /// Whether the download went on from a part an earlier try left; such a file is read again
    /// whole and checked before it is put in place (X-34).
    pub resumed: bool,
    /// The organization of the identity the bucket belongs to, e.g. `acme`.
    pub organization: String,
}

/// The errors of the stream and of its plan.
#[derive(Debug, OperationError)]
pub enum Error {
    /// The acting key is the active key of no identity.
    #[refusal(
        not_found,
        code = "key_without_identity",
        message = "the acting key {key} is the active key of no identity: act with --key as the active key of one"
    )]
    KeyWithoutIdentity { key: String },

    /// The bucket is of custody `platform`, whose key comes from the key service.
    #[refusal(
        conflict,
        code = "bucket_custody_platform",
        message = "the bucket {bucket} is of custody platform: its key comes from the key service, which a later step brings, so only an object of a bucket of custody owner is downloaded"
    )]
    BucketCustodyPlatform { bucket: String },

    /// Both sides are local paths, or both are `xs3://` URIs.
    #[refusal(bad_request, code = "cp_sides_invalid", message = "{reason}")]
    SidesInvalid { reason: String },

    /// One side is `-`, standard input or output.
    #[refusal(
        bad_request,
        code = "cp_stdio_not_available",
        message = "`-`, standard input or output, is a later step of `cp`: name a file; nothing was read or written"
    )]
    StdioNotAvailable,

    /// The source is a local path and the target an `xs3://` URI.
    #[refusal(
        bad_request,
        code = "cp_upload_not_available",
        message = "an upload to xs3:// is a later step of `cp`: this one downloads, from xs3:// to a file; nothing was read or written"
    )]
    UploadNotAvailable,

    /// `--no-overwrite` and the target exists.
    #[refusal(
        conflict,
        code = "target_exists",
        message = "the target {target} exists and --no-overwrite is given: name another file, or drop the flag to replace it; nothing was read or written"
    )]
    TargetExists { target: String },

    /// The source is the entry of a stream a leader took over kept, which is no object.
    #[refusal(
        bad_request,
        code = "recovered_stream_entry",
        message = "{key} is the entry of a stream that a leader took over kept, which is no object and opens with the seal of an entry, not the format of an object: only a recovered copy of an object, `.xs3-recovered/<term>/objects/<key>`, is downloaded"
    )]
    RecoveredStreamEntry { key: String },
}

/// Downloads an object, or one version of it, of a bucket of custody `owner` to a file. It
/// changes nothing before its stream is open and the digest of its plan, if the host gave one, was
/// checked; every read of the chain and every key comes before the channel is asked for a byte,
/// and the part file and its state are written only through the files port. Its plan is the query
/// of the same name.
#[operation(
    summary = "Download an object of a bucket to a file",
    identity = "required"
)]
pub async fn handler<'a>(
    context: &'a CallContext,
    ports: &'a S3Ports,
    request: Request,
) -> Result<ItemStream<'a, Item, Response, Error>, Refused<Error>> {
    // What the plan shows is what the stream does: the same resolution of the two sides, the
    // target, the part and its state.
    let resolved = resolve(
        &ports.files.reading(),
        &request.source,
        &request.target,
        request.no_overwrite,
    )
    .await?;

    Ok(ItemStream::produce(move |mut sink| async move {
        run(context, ports, resolved, &mut sink).await
    }))
}
