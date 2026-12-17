//! The objects of a bucket as `x s3 ls` shows them (X-48, XS-65): a [`Session`] of the client of
//! XS3 over the call's channel, and the listing it reads, page by page, as the client gives it.
//!
//! A session is one bucket of one chain: its `HttpApi` over [`CallTransport`], the limits of its
//! leader's status (`Limits::from_status`, read before anything else is, as xs3-spec 9aa2fbc asks of
//! a writer: a read does not need them, and a step that writes will) and the source of randomness
//! of the call (X-35). The names of the objects are plain text on the server (FORMAT.md §29.1), so
//! a listing needs no key of the bucket.

use std::collections::BTreeSet;
use std::sync::Arc;

use aura_chain_sdk::aura::xs3::v1::Bucket as ChainBucket;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{DecimalString, Failure};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::clock::UnixTime;
use x_ports::randomness::Randomness;
use xs3_client::http::{HttpApi, HttpConfig, Uri};
use xs3_client::{Client, Consistency, Limits, ListObjects, ListedObject};
use xs3_format::{
    BucketRef, ChainId, RECOVERED_PREFIX, RandomFailed, RandomSource, Recovered, key_within_bounds,
    parse_recovered_path,
};

use crate::failures::{
    LISTING_TOO_LONG, XS3_ANSWER_INVALID, XS3_CLIENT_REFUSED, failure_of_client,
};
use crate::ports::S3PortsRead;
use crate::transport::{Access, CallTransport};

/// The base of the config of the client: a scheme and an authority and nothing after them. The
/// channel does not read it (the front of a test drops it, the tunnel resolves the bucket itself,
/// XS-61), so the name says that it is no place on a network: `.invalid` is reserved for it.
pub const CHANNEL_BASE: &str = "http://xs3.invalid";

/// The most keys a page of a listing is asked for: what S3 gives.
pub const PAGE_KEYS: u32 = 1_000;

/// The most pages of a listing x reads in one call: 1000 pages of [`PAGE_KEYS`] keys, a million
/// keys. A server that keeps naming a new continuation token never ends a listing, so the call
/// needs a bound of its own: a listing is held whole in memory (in the browser's engine too) and a
/// person reads far fewer keys than this. The limits of XS3 argue for no other number: a page
/// holds 1000 keys at most (as in S3), and a bucket has no limit of keys but its quota. Past the
/// ceiling the call ends with `listing_too_long`, which asks for a longer prefix; it is no breach
/// of the contract by the server, so it is not `xs3_answer_invalid`.
pub const MAX_LISTING_PAGES: u32 = 1_000;

/// How an object is stored, which the sizes and the key tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3ObjectKind)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    /// A version of an object at the key a person chose.
    Version,
    /// The copy of a version that a leader took over kept, at `.xs3-recovered/<term>/objects/<key>`
    /// (XS-24, FORMAT.md §29.1).
    RecoveredObject,
    /// The entry of a stream that a leader took over kept, at
    /// `.xs3-recovered/<term>/streams/<name>/<number>`, with the bytes of the entry and no version
    /// of an object.
    RecoveredStreamEntry,
}

/// What a recovered path says (FORMAT.md §29.1), read by the format's own parser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3RecoveredPath)]
pub struct RecoveredPath {
    /// The term of the leader that recovered it.
    pub term: DecimalString,
    /// The key of the object the copy is of, or the name of the stream the entry is of.
    pub name: String,
    /// The number of the entry in its stream; `null` for the copy of an object.
    pub number: Option<DecimalString>,
}

/// One object of a listing, as the server lists it. The type is not called `Object`, which the
/// schema generator reads as a free-form object and leaves out of the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3Object)]
pub struct ObjectEntry {
    /// The key as the server lists it, a recovered path of at most 1089 bytes included.
    pub key: String,
    pub kind: ObjectKind,
    /// The number of the version.
    pub version: DecimalString,
    /// The bytes of the plaintext of a version, or the bytes of a recovered stream entry.
    pub size: DecimalString,
    /// The bytes the version takes stored (the segments with their headers and tags); `null` for a
    /// recovered stream entry.
    pub stored_size: Option<DecimalString>,
    /// The number of the author, the identity that wrote it.
    pub author: DecimalString,
    /// When the version was written, by the leader's clock.
    pub written: String,
    /// The ETag of the version with its quotes (XS-38).
    pub etag: String,
    /// What the key says when it is a recovered path; `null` for a key a person chose.
    pub recovered: Option<RecoveredPath>,
}

impl ObjectEntry {
    /// The object of a listed one. The key must be within the bounds of a key or of a recovered
    /// path ([`key_within_bounds`]), and its form must fit its kind: a version at the form of a
    /// recovered stream entry, or an entry anywhere else, is the server breaking the contract.
    pub fn of_listed(listed: ListedObject) -> Result<Self, Failure> {
        let invalid = |key: &str, why: &str| {
            XS3_ANSWER_INVALID.failure(format!("the server listed the key {key:?}: {why}"))
        };
        if !key_within_bounds(listed.key()) {
            return Err(invalid(
                listed.key(),
                "it is outside the bounds of a key (1 to 1024 bytes, a recovered path at most \
                 1089, no control character)",
            ));
        }

        match listed {
            ListedObject::Version {
                key,
                version,
                author,
                written_ms,
                etag,
                plaintext_length,
                ciphertext_length,
            } => {
                let (kind, recovered) = match parse_recovered_path(&key) {
                    None => (ObjectKind::Version, None),
                    Some(Recovered::Object { term, key: name }) => (
                        ObjectKind::RecoveredObject,
                        Some(RecoveredPath {
                            term: term.into(),
                            name: name.to_owned(),
                            number: None,
                        }),
                    ),
                    Some(Recovered::StreamEntry { .. }) => {
                        return Err(invalid(
                            &key,
                            "a version lies at the path of a stream entry",
                        ));
                    }
                };

                Ok(Self {
                    kind,
                    version: version.into(),
                    size: plaintext_length.into(),
                    stored_size: Some(ciphertext_length.into()),
                    author: author.into(),
                    written: written_at(written_ms),
                    etag: etag.as_str().to_owned(),
                    recovered,
                    key,
                })
            }
            ListedObject::RecoveredStreamEntry {
                key,
                version,
                author,
                written_ms,
                etag,
                size,
            } => match parse_recovered_path(&key) {
                Some(Recovered::StreamEntry { term, name, number }) => Ok(Self {
                    kind: ObjectKind::RecoveredStreamEntry,
                    version: version.into(),
                    size: size.into(),
                    stored_size: None,
                    author: author.into(),
                    written: written_at(written_ms),
                    etag: etag.as_str().to_owned(),
                    recovered: Some(RecoveredPath {
                        term: term.into(),
                        name: name.to_owned(),
                        number: Some(number.into()),
                    }),
                    key,
                }),
                Some(Recovered::Object { .. }) | None => Err(invalid(
                    &key,
                    &format!(
                        "a recovered stream entry lies under {RECOVERED_PREFIX}<term>/streams/"
                    ),
                )),
            },
        }
    }
}

/// A time of the server's clock in milliseconds, as the chain's times are shown.
fn written_at(milliseconds: u64) -> String {
    UnixTime {
        seconds: i64::try_from(milliseconds / 1_000).unwrap_or(i64::MAX),
        nanoseconds: u32::try_from(milliseconds % 1_000).unwrap_or(0) * 1_000_000,
    }
    .to_string()
}

/// The randomness of the call as the format asks for it (X-35); a listing draws none.
struct CallRandom(Arc<dyn Randomness>);

impl RandomSource for CallRandom {
    fn fill(&self, destination: &mut [u8]) -> Result<(), RandomFailed> {
        match self.0.bytes(destination.len()) {
            Ok(bytes) if bytes.len() == destination.len() => {
                destination.copy_from_slice(&bytes);
                Ok(())
            }
            Ok(_) | Err(_) => Err(RandomFailed),
        }
    }
}

/// One bucket of one chain, opened through the call's channel.
pub struct Session {
    api: HttpApi<CallTransport>,
    random: CallRandom,
    chain_id: ChainId,
    bucket_id: u64,
    limits: Limits,
}

impl Session {
    /// Opens the bucket `bucket` of the call's network: the adapter over the call's channel, and
    /// the leader's status, whose limits the client keeps (`Limits::from_status`). A status that
    /// cannot be read is the failure of the call, so a channel that is not there ends the call
    /// before any listing is asked.
    pub async fn open(
        ports: &S3PortsRead,
        access: Access,
        bucket: &ChainBucket,
    ) -> Result<Self, Failure> {
        let chain_id = ChainId::parse(&ports.chain.network()?.chain_id).map_err(|reason| {
            XS3_CLIENT_REFUSED.failure(format!(
                "the chain id of the network is no chain id of the format of XS3: {reason:?}"
            ))
        })?;
        let reference = BucketRef::parse(&bucket.r#ref).map_err(|reason| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain has the bucket {} with the ref {:?}: {reason}",
                bucket.id, bucket.r#ref
            ))
        })?;
        let base: Uri = CHANNEL_BASE.parse().map_err(|reason| {
            XS3_CLIENT_REFUSED.failure(format!("the base of the channel: {reason}"))
        })?;
        let config = HttpConfig::new(base, reference).map_err(|reason| {
            XS3_CLIENT_REFUSED.failure(format!("the config of the client: {reason}"))
        })?;

        let mut session = Self {
            api: HttpApi::new(config, CallTransport::new(ports.channel.clone(), access)),
            random: CallRandom(ports.randomness.clone()),
            chain_id,
            bucket_id: bucket.id,
            limits: Limits::FORMAT,
        };
        let status = session.client().status().await.map_err(failure_of_client)?;
        session.limits = Limits::from_status(&status);

        Ok(session)
    }

    /// The client of the bucket, with the limits of its leader.
    pub fn client(&self) -> Client<'_> {
        Client::new(
            &self.api,
            &self.random,
            self.chain_id.clone(),
            self.bucket_id,
        )
        .with_limits(self.limits)
    }

    /// The limits of the bucket's leader, which a write plans within.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Every object under `prefix` (all of them for an empty one), a page of at most `page_keys`
    /// keys at a time, as the client gives the pages: each page's continuation token goes into the
    /// next request, with no delimiter, so the keys are the flat list in the order of the server.
    /// A token the server gave before would never end, and is the server breaking the contract; a
    /// listing of more than [`MAX_LISTING_PAGES`] pages is `listing_too_long`.
    pub async fn list(&self, prefix: &str, page_keys: u32) -> Result<Vec<ObjectEntry>, Failure> {
        let client = self.client();
        let mut objects = Vec::new();
        let mut continuation: Option<String> = None;
        // Every token the server gave: a cycle of any length would never end.
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut pages = 0;
        loop {
            let page = client
                .list(ListObjects {
                    prefix: prefix.to_owned(),
                    delimiter: None,
                    continuation: continuation.clone(),
                    max_keys: Some(page_keys),
                    consistency: Consistency::AnyReplica,
                })
                .await
                .map_err(failure_of_client)?;
            pages += 1;
            for listed in page.objects {
                objects.push(ObjectEntry::of_listed(listed)?);
            }
            match page.next_continuation {
                None => return Ok(objects),
                Some(token) if !seen.insert(token.clone()) => {
                    return Err(XS3_ANSWER_INVALID.failure(format!(
                        "the server gave the continuation token {token:?} twice, so the listing \
                         would never end"
                    )));
                }
                Some(_) if pages == MAX_LISTING_PAGES => {
                    return Err(LISTING_TOO_LONG.failure(format!(
                        "the listing under {prefix:?} has more than {MAX_LISTING_PAGES} pages of \
                         {page_keys} keys, the most x reads in one call: narrow it with a longer \
                         prefix, `xs3://<bucket>/<prefix>`"
                    )));
                }
                Some(token) => continuation = Some(token),
            }
        }
    }
}
