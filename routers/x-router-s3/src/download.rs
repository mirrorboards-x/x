//! The download of `x s3 cp xs3://<bucket>/<key>[?v=<n>] <path>` (X-34, XS-39, XS-44): one object,
//! or one version of it, of a bucket of custody `owner`, to a file, through the files port.
//!
//! [`resolve`] reads what the call needs from its own two arguments and from the files, and
//! nothing else: which side is the object, the key and the version it names, whether the target
//! exists and may be replaced, and whether a part file and a state are there to go on from. The
//! plan shows it and the stream acts on it, so they cannot differ. [`run`] is the stream.
//!
//! # The order of reads
//!
//! The acting identity, the bucket (`bucket_named`), its custody (`owner`, else
//! `bucket_custody_platform`), the identity the bucket belongs to, the bucket's keys
//! (`open_bucket_keys`), the session on the channel (the leader's status), and then the GET.
//! Nothing touches the channel before the reads of the chain and the keys, so the shipped binary,
//! whose one channel is `tunnel_not_available`, ends the call there with nothing written.
//!
//! # The part and its state
//!
//! The body goes to `<target>.x-part` through `write_from`, in batches of at least
//! [`PROGRESS_BYTES`], and the state to `<target>.x-part.json` through `write`, before the first
//! byte of the body. The port gives both files the mode 0600 while they are not whole (OB-3a); the
//! router reaches them through no other call. At the end the part is promoted to the target and the
//! state removed. A cancelled or failed call leaves both, so the next one goes on.
//!
//! The state is a small fixed JSON object, [`State`]. It is never trusted: one that does not read,
//! has a field more or less, or names another bucket, key or `?v=` is no state, and the part beside
//! it is cut. The version and the fingerprint are the ones of the version whose bytes the part
//! holds, so the next GET names them (`ResumeCheck`) and the client compares them before the first
//! byte: another version or fingerprint is `VersionChanged`, and the download starts over from
//! zero with a new state. A download that went on from a part is read again whole with
//! `Client::verify` before it is promoted (X-34); a mismatch cuts the part to zero.

use std::cell::RefCell;

use async_trait::async_trait;
use futures::StreamExt as _;
use futures::stream;
use korea_core::neutral::{ItemSink, PlanWithoutConsent, Refused};
use serde::{Deserialize, Serialize};
use x_core::{CallContext, Failure};
use x_ports::chain::identity::identity_acting_as;
use x_ports::data_keys::{BucketId, DataKeyId, Epoch};
use x_ports::files::failures::{FILE_NOT_FOUND, FILE_NOT_REGULAR};
use x_ports::files::{CallFiles, CallFilesRead, FileChunks, FileKind, checked_promotion, part_of};
use xs3_client::{
    ClientError, Consistency, GetOutcome, GetRequest, PlaintextChunks, PlaintextSource,
    ResumeCheck, SourceFailure,
};
use xs3_format::{
    EpochKey, FormatError, PlainRange, Recovered, URI_SCHEME, VersionFingerprint,
    parse_recovered_path,
};

use crate::bucket::{Bucket, Custody, bucket_named, identity_of};
use crate::failures::{
    XS3_ANSWER_INVALID, XS3_CLIENT_REFUSED, XS3_DOWNLOAD_MISMATCH, failure_of_client,
};
use crate::objects::Session;
use crate::ports::{S3Ports, S3PortsRead};
use crate::reference::parse_object_uri;
use crate::routes::_stream::cp::{Error, Item, Response};
use crate::transport::Access;
use x_ports::chain::subject::organization_of;

/// What the state file is: the name of its format, which a state of another is refused for.
pub const STATE_FORMAT: &str = "x/s3-download/v1";

/// The end of the name of the state file, after the part's: `<target>.x-part.json`.
pub const STATE_SUFFIX: &str = ".json";

/// The most bytes a state file may have and still be read: the state is a few hundred bytes, so a
/// longer file is none.
const STATE_BYTES_MAX: usize = 4096;

/// How many bytes go into the part file in one call of `write_from`, and between two items of
/// progress: 1 MiB. The port makes each call durable at its end, so the call is the unit of what a
/// resume keeps.
pub const PROGRESS_BYTES: u64 = 1 << 20;

/// The path of the state file of `target`.
pub fn state_of(target: &str) -> String {
    format!("{}{STATE_SUFFIX}", part_of(target))
}

/// What `<target>.x-part.json` holds: which version of which object the bytes of the part are, so
/// a later call may go on from them. Five fields and no other:
///
/// - `format`: [`STATE_FORMAT`];
/// - `bucket`: the target of the bucket's URI as the person typed it, an address or a ref. The
///   call resumes only when it is written the same way; another spelling starts over, which is
///   safe and needs no read of the chain, so a plan can say what a call will do;
/// - `key`: the key of the object as the URI names it;
/// - `version`: the number of the version whose bytes the part holds, in decimal, as the head
///   named it, even when the URI named none;
/// - `fingerprint`: the `VersionFingerprint` of that version, the commitment and the MAC of the
///   version as 128 hex characters; the client compares it before the first byte of a resumed
///   body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub format: String,
    pub bucket: String,
    pub key: String,
    pub version: String,
    pub fingerprint: String,
}

impl State {
    fn of(resolved: &Resolved, version: u64, fingerprint: &VersionFingerprint) -> Self {
        Self {
            format: STATE_FORMAT.to_owned(),
            bucket: resolved.bucket.clone(),
            key: resolved.key.clone(),
            version: version.to_string(),
            fingerprint: format!(
                "{}{}",
                hex::encode(fingerprint.commit),
                hex::encode(fingerprint.mac)
            ),
        }
    }

    /// What the state lets the next GET check, when it is a state of this download: of the same
    /// format, bucket and key, of the version `?v=` names if it names one, and with a version and
    /// a fingerprint written as this file writes them.
    fn resume_of(&self, bucket: &str, key: &str, asked: Option<u64>) -> Option<ResumeCheck> {
        if self.format != STATE_FORMAT || self.bucket != bucket || self.key != key {
            return None;
        }
        let version: u64 = self.version.parse().ok().filter(|version| *version >= 1)?;
        if self.version != version.to_string() || asked.is_some_and(|asked| asked != version) {
            return None;
        }
        let bytes = hex::decode(&self.fingerprint)
            .ok()
            .filter(|bytes| bytes.len() == 64)?;
        let commit = bytes[..32].try_into().ok()?;
        let mac = bytes[32..].try_into().ok()?;

        Some(ResumeCheck {
            version,
            fingerprint: VersionFingerprint { commit, mac },
        })
    }
}

/// What a call of `cp` resolved from its arguments and the files before it asks anything else.
#[derive(Debug)]
pub struct Resolved {
    /// The bucket as the URI names it, an address or a ref.
    pub bucket: String,
    pub key: String,
    /// The version `?v=` names.
    pub version: Option<u64>,
    pub target: String,
    /// `<target>.x-part`.
    pub part: String,
    /// `<target>.x-part.json`.
    pub state_path: String,
    /// Whether a file lies at the target now, which the download replaces.
    pub replaces: bool,
    /// The size of the part file, when there is one.
    pub part_bytes: Option<u64>,
    /// What the state beside a part of bytes lets the GET check: set only for a part that has
    /// bytes and a state of this download.
    pub resume: Option<ResumeCheck>,
}

impl Resolved {
    /// The bytes the download goes on from.
    pub fn resume_from(&self) -> Option<u64> {
        self.resume.and(self.part_bytes)
    }

    /// The bytes of a part that has no usable state, which the download cuts.
    pub fn cuts(&self) -> Option<u64> {
        match self.resume {
            Some(_) => None,
            None => self.part_bytes.filter(|bytes| *bytes > 0),
        }
    }

    /// The steps of the plan, in the order the stream takes them.
    pub fn plan(&self) -> PlanWithoutConsent {
        let version = match self.version {
            Some(version) => format!("version {version}"),
            None => "the current version".to_owned(),
        };
        let mut steps = vec![format!(
            "read {version} of `{}` from the bucket {}",
            self.key, self.bucket
        )];
        match (self.resume_from(), self.cuts()) {
            (Some(bytes), _) => steps.push(format!(
                "go on from the {bytes} bytes of `{}`, whose state `{}` names the same object, \
                 and read the whole file again before it is put in place",
                self.part, self.state_path
            )),
            (None, Some(bytes)) => steps.push(format!(
                "cut the {bytes} bytes of `{}`, which no state of this download goes with, and \
                 start from zero",
                self.part
            )),
            (None, None) => steps.push(format!(
                "write the bytes to `{}`, with the version and its fingerprint in `{}`",
                self.part, self.state_path
            )),
        }
        steps.push(match self.replaces {
            true => format!("replace `{}`, which keeps its mode", self.target),
            false => format!("make `{}`", self.target),
        });
        steps.push(format!("remove `{}`", self.state_path));

        PlanWithoutConsent::new(steps)
    }
}

/// Resolves the call. A refusal here comes before the chain or the channel is asked: the sides
/// (one is `xs3://`, the other a path), the text of the URI, a recovered stream entry, the target
/// (`--no-overwrite`, a directory) and what the files port says of the target.
pub async fn resolve(
    files: &CallFilesRead,
    source: &str,
    target: &str,
    no_overwrite: bool,
) -> Result<Resolved, Refused<Error>> {
    if source == "-" || target == "-" {
        return Err(Error::StdioNotAvailable.into());
    }
    let is_xs3 = |text: &str| text.starts_with(URI_SCHEME);
    match (is_xs3(source), is_xs3(target)) {
        (true, false) => {}
        (false, true) => return Err(Error::UploadNotAvailable.into()),
        (true, true) => {
            return Err(Error::SidesInvalid {
                reason: format!(
                    "both {source} and {target} are `{URI_SCHEME}` URIs: copying from an object \
                     to an object is `sync`'s, a later step; name a file as one side"
                ),
            }
            .into());
        }
        (false, false) => {
            return Err(Error::SidesInvalid {
                reason: format!(
                    "neither {source} nor {target} is a `{URI_SCHEME}` URI: exactly one side is \
                     one, `{URI_SCHEME}<bucket>/<key>`, and the other a file"
                ),
            }
            .into());
        }
    }

    let uri = parse_object_uri(source)?;
    if let Some(Recovered::StreamEntry { .. }) = parse_recovered_path(uri.key()) {
        return Err(Error::RecoveredStreamEntry {
            key: uri.key().to_owned(),
        }
        .into());
    }
    let part = part_of(target);
    checked_promotion(&part, target)?;

    let replaces = match files.stat(target).await {
        Ok(stat) if stat.kind == FileKind::Directory => {
            return Err(FILE_NOT_REGULAR
                .failure(format!(
                    "{target} is a directory, not a file of bytes: `cp` makes the file at the \
                     path it is given and does not copy into a directory"
                ))
                .into());
        }
        Ok(_) => true,
        Err(failure) if failure.code == FILE_NOT_FOUND.code => false,
        Err(failure) => return Err(failure.into()),
    };
    if replaces && no_overwrite {
        return Err(Error::TargetExists {
            target: target.to_owned(),
        }
        .into());
    }

    let part_bytes = match files.stat(&part).await {
        Ok(stat) if stat.kind == FileKind::File => Some(stat.size),
        Ok(_) => {
            return Err(FILE_NOT_REGULAR
                .failure(format!("{part} is no file of bytes"))
                .into());
        }
        Err(failure) if failure.code == FILE_NOT_FOUND.code => None,
        Err(failure) => return Err(failure.into()),
    };
    let state_path = state_of(target);
    let bucket = uri.bucket().to_string();
    let key = uri.key().to_owned();
    let version = uri.version();
    let resume = match part_bytes {
        Some(bytes) if bytes > 0 => saved_state(files, &state_path)
            .await?
            .and_then(|state| state.resume_of(&bucket, &key, version)),
        _ => None,
    };

    Ok(Resolved {
        bucket,
        key,
        version,
        target: target.to_owned(),
        part,
        state_path,
        replaces,
        part_bytes,
        resume,
    })
}

/// The state file, if there is one that reads: a missing file, one that is too long, one that is
/// no JSON of the state's five fields are no state.
async fn saved_state(files: &CallFilesRead, path: &str) -> Result<Option<State>, Failure> {
    let mut chunks = match files.read(path).await {
        Ok(chunks) => chunks,
        Err(failure) if failure.code == FILE_NOT_FOUND.code => return Ok(None),
        Err(failure) => return Err(failure),
    };
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.next().await {
        bytes.extend(chunk?);
        if bytes.len() > STATE_BYTES_MAX {
            return Ok(None);
        }
    }

    Ok(serde_json::from_slice(&bytes).ok())
}

/// The plaintext of the part file, for `Client::verify`. A failure of the files port is kept
/// whole: the client's `SourceFailure` carries only a message, and the call ends with the port's
/// own code.
struct PartSource<'p> {
    files: &'p CallFilesRead,
    part: &'p str,
    failed: RefCell<Option<Failure>>,
}

impl PartSource<'_> {
    fn keep(&self, failure: Failure) -> SourceFailure {
        let message = failure.message.clone();
        self.failed.borrow_mut().get_or_insert(failure);

        SourceFailure { message }
    }
}

#[async_trait(?Send)]
impl PlaintextSource for PartSource<'_> {
    async fn read_from(&self, offset: u64) -> Result<PlaintextChunks<'_>, SourceFailure> {
        let chunks = self
            .files
            .read_from(self.part, offset)
            .await
            .map_err(|failure| self.keep(failure))?;
        let kept = chunks.map(move |chunk| chunk.map_err(|failure| self.keep(failure)));

        Ok(Box::pin(kept))
    }
}

/// Why a GET did not open.
enum OpenError {
    /// The version is not the one the state names, or the part is no prefix of it: start over.
    Restart,
    Failed(Failure),
}

/// The keys of the call, as the client asks for them: by the number of an epoch.
fn key_of_epoch(ports: &S3PortsRead, bucket: BucketId) -> impl Fn(u64) -> Option<EpochKey> + '_ {
    move |epoch| {
        let id = DataKeyId::new(bucket, Epoch::new(epoch).ok()?);

        ports
            .data_keys
            .with_key(id, |key| EpochKey::copy_of(key.as_bytes()))
            .ok()
            .flatten()
    }
}

/// The GET of `range`, and the head of the version, checked as far as the client does before the
/// first byte. A key of an epoch the call does not hold (`KeyMissing`) opens the bucket's keys once
/// more and tries once more; after that it is `xs3_key_missing`. `NotLeader`, `ChainStale` and
/// `ReplicaNotServing` are named and not tried again (the client's `Server` errors); with a resume
/// check, another version or fingerprint, and a range past the end of the file, are a restart.
async fn open<'s>(
    session: &'s Session,
    ports: &S3PortsRead,
    bucket: BucketId,
    resolved: &Resolved,
    range: PlainRange,
    resume: Option<ResumeCheck>,
) -> Result<GetOutcome<'s>, OpenError> {
    let mut reopened = false;
    loop {
        let keys = key_of_epoch(ports, bucket);
        let attempt = session
            .client()
            .get(GetRequest {
                key: &resolved.key,
                version: resolved.version,
                range,
                keys: &keys,
                resume,
                consistency: Consistency::AnyReplica,
            })
            .await;
        match attempt {
            Ok(outcome) => return Ok(outcome),
            Err(ClientError::KeyMissing { .. }) if !reopened => {
                reopened = true;
                ports
                    .data_keys
                    .open_bucket_keys(bucket)
                    .await
                    .map_err(OpenError::Failed)?;
            }
            Err(
                ClientError::VersionChanged | ClientError::Format(FormatError::RangeUnsatisfiable),
            ) if resume.is_some() => {
                return Err(OpenError::Restart);
            }
            Err(error) => return Err(OpenError::Failed(failure_of_client(error))),
        }
    }
}

fn failed(error: OpenError) -> Failure {
    match error {
        OpenError::Failed(failure) => failure,
        OpenError::Restart => XS3_CLIENT_REFUSED
            .failure("a read with no resume check asked to start over, which it cannot"),
    }
}

fn chunks_of(buffer: Vec<Vec<u8>>) -> FileChunks {
    Box::pin(stream::iter(buffer.into_iter().map(Ok)))
}

/// Writes the buffered chunks into the part at `at` and moves `at` past them.
async fn flush(
    files: &CallFiles,
    part: &str,
    at: &mut u64,
    buffer: &mut Vec<Vec<u8>>,
) -> Result<(), Failure> {
    let chunks = std::mem::take(buffer);
    let written = files.write_from(part, *at, chunks_of(chunks)).await?;
    *at = written.bytes;

    Ok(())
}

/// The stream: the chain's reads, the keys, the session, the GET, the part and its state, the
/// progress, the check of a resumed file, the promotion and the removal of the state.
pub async fn run(
    context: &CallContext,
    ports: &S3Ports,
    resolved: Resolved,
    sink: &mut ItemSink<Item>,
) -> Result<Response, Refused<Error>> {
    let read = ports.reading();
    let acting = context.required_acting_key()?.acting_address();
    identity_acting_as(&read.chain, &acting)
        .await?
        .ok_or_else(|| Error::KeyWithoutIdentity {
            key: acting.to_string(),
        })?;
    let bucket_uri = format!("{URI_SCHEME}{}", resolved.bucket);
    let record = bucket_named(&read.chain, &bucket_uri).await?;
    if Custody::of_chain(record.bucket.custody)? != Custody::Owner {
        return Err(Error::BucketCustodyPlatform { bucket: bucket_uri }.into());
    }
    let owner = identity_of(&read.chain, record.bucket.identity_id).await?;
    let bucket = Bucket::of_chain(&record, &owner)?;
    let bucket_id = BucketId::new(record.bucket.id);
    read.data_keys.open_bucket_keys(bucket_id).await?;
    let session = Session::open(&read, Access::Read, &record.bucket).await?;
    let files = &ports.files;

    // The GET: from the part when a state of this download names it, else the whole.
    let part_size = resolved.part_bytes.unwrap_or(0);
    let mut resumed = None;
    if let Some(check) = resolved.resume {
        let range = PlainRange::From(part_size);
        match open(&session, &read, bucket_id, &resolved, range, Some(check)).await {
            Ok(outcome) => resumed = Some(outcome),
            Err(OpenError::Restart) => {}
            Err(error) => return Err(failed(error).into()),
        }
    }
    let (outcome, offset, mut touched) = match resumed {
        Some(outcome) => (outcome, part_size, true),
        None => {
            let whole = PlainRange::Whole;
            let outcome = open(&session, &read, bucket_id, &resolved, whole, None)
                .await
                .map_err(failed)?;
            // The part, if there is one, holds what no state of this version vouches for: cut
            // before the state of the version is written, so a state never goes with another
            // version's bytes.
            if part_size > 0 {
                files
                    .write_from(&resolved.part, 0, chunks_of(Vec::new()))
                    .await?;
            }
            let state = State::of(&resolved, outcome.head.version, &outcome.head.fingerprint);
            let text = serde_json::to_vec(&state).map_err(|error| {
                XS3_CLIENT_REFUSED.failure(format!("the state of the download: {error}"))
            })?;
            files
                .write(&resolved.state_path, chunks_of(vec![text]))
                .await?;

            (outcome, 0, part_size > 0)
        }
    };
    let resumed = offset > 0;

    // The body, a batch of a MiB at a time into the part, an item after each.
    let GetOutcome { head, mut body } = outcome;
    let total = head.plaintext_length;
    let item = |done: u64| Item {
        bytes_done: done.into(),
        bytes_total: total.into(),
    };
    let mut done = offset;
    let mut reported = None;
    let mut buffer: Vec<Vec<u8>> = Vec::new();
    let mut buffered = 0_u64;
    loop {
        let next = context
            .until_cancelled(async { Ok::<_, Failure>(body.next().await) })
            .await?;
        let Some(chunk) = next else {
            break;
        };
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => {
                // What came is kept, so the next try goes on from it.
                let _ = flush(files, &resolved.part, &mut done, &mut buffer).await;
                return Err(failure_of_client(error).into());
            }
        };
        if chunk.offset != done + buffered {
            return Err(XS3_ANSWER_INVALID
                .failure(format!(
                    "the plaintext came from the offset {} where {} was next",
                    chunk.offset,
                    done + buffered
                ))
                .into());
        }
        buffered += chunk.bytes.len() as u64;
        buffer.push(chunk.bytes);
        if buffered >= PROGRESS_BYTES {
            flush(files, &resolved.part, &mut done, &mut buffer).await?;
            touched = true;
            buffered = 0;
            reported = Some(done);
            sink.item(item(done)).await;
        }
    }
    // The part is there at the end even when the object has no byte.
    if !buffer.is_empty() || !touched {
        flush(files, &resolved.part, &mut done, &mut buffer).await?;
    }
    if done != total {
        return Err(XS3_ANSWER_INVALID
            .failure(format!(
                "the body of the version had {done} bytes of the {total} its head names"
            ))
            .into());
    }

    // A file that went on from a part is read again whole (X-34): the pieces of two tries are
    // checked as one.
    if resumed {
        let source = PartSource {
            files: &read.files,
            part: &resolved.part,
            failed: RefCell::new(None),
        };
        match session.client().verify(&head, &source).await {
            Ok(()) => {}
            Err(ClientError::Source(_)) => {
                return Err(source
                    .failed
                    .take()
                    .unwrap_or_else(|| {
                        XS3_CLIENT_REFUSED.failure("the part file could not be read again")
                    })
                    .into());
            }
            Err(error @ (ClientError::Format(_) | ClientError::SourceSize { .. })) => {
                files
                    .write_from(&resolved.part, 0, chunks_of(Vec::new()))
                    .await?;
                return Err(XS3_DOWNLOAD_MISMATCH
                    .failure(format!(
                        "the file made of the pieces of two tries is not the version {}: \
                         {error:?}; the part was cut to zero, and the next try starts over",
                        head.version
                    ))
                    .into());
            }
            Err(error) => return Err(failure_of_client(error).into()),
        }
    }

    files.promote(&resolved.part, &resolved.target).await?;
    match files.remove(&resolved.state_path).await {
        Ok(()) => {}
        Err(failure) if failure.code == FILE_NOT_FOUND.code => {}
        Err(failure) => return Err(failure.into()),
    }
    if reported != Some(done) {
        sink.item(item(done)).await;
    }

    Ok(Response {
        bucket: bucket.address,
        key: resolved.key,
        version: head.version.into(),
        bytes: done.into(),
        target: resolved.target,
        resumed,
        organization: organization_of(&owner.name).to_owned(),
    })
}
