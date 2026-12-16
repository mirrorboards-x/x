//! The text of a bucket and of an object as a person types it and the router reads it (x-spec
//! X-48, `xs3-spec` XS-39, FORMAT.md §29). One rule, the format's: every command that names a
//! bucket takes `xs3://<target>`, and `<target>` is an address `<name>.<organization>` (XS-5) or
//! a ref (XS-68). A bare `docs.acme` is refused with a hint that names the form. The router
//! parses nothing itself: [`BucketTarget::parse_uri`] and [`VersionUri`] of `xs3-format` read, and
//! this module gives each reason of [`AddressError`] its code, which prints what the person has to
//! change.
//!
//! A person's key is encoded before it is parsed (C36): [`object_uri`] takes the key as typed and
//! gives the canonical URI the format writes; [`parse_object_uri`] reads a canonical one and
//! refuses any other. A bucket URI has no key, so [`bucket_target`] has nothing to encode.

use x_core::{ErrorCode, ErrorKind, Failure};
use xs3_format::{
    ADDRESS_MAX_LENGTH, AddressError, BucketAddress, BucketTarget, URI_SCHEME, VersionUri,
};

/// The argument is no bucket URI: it is not `xs3://<target>` (`bad-scheme`), or it has a key
/// after the target (`bucket-uri-has-key`).
pub const BUCKET_URI_INVALID: ErrorCode = ErrorCode {
    code: "bucket_uri_invalid",
    kind: ErrorKind::BadRequest,
    description: "A bucket is named with `xs3://<name>.<organization>` or `xs3://<ref>` and nothing after the target (XS-39, FORMAT.md §29); a bare address or ref, or a URI with a key, is refused.",
};

/// The target is empty, or its name or its organization is no label of ID-25.
pub const BUCKET_ADDRESS_INVALID: ErrorCode = ErrorCode {
    code: "bucket_address_invalid",
    kind: ErrorKind::BadRequest,
    description: "The target is no bucket address `<name>.<organization>` (XS-5): it is empty, its name is no label, or its organization is no top-level name.",
};

/// The address has more than 63 characters.
pub const BUCKET_ADDRESS_TOO_LONG: ErrorCode = ErrorCode {
    code: "bucket_address_too_long",
    kind: ErrorKind::BadRequest,
    description: "The bucket address has more than 63 characters, which S3 does not allow (XS-5); nothing was sent to the chain.",
};

/// The target has no dot and is no ref.
pub const BUCKET_REF_INVALID: ErrorCode = ErrorCode {
    code: "bucket_ref_invalid",
    kind: ErrorKind::BadRequest,
    description: "The target is no bucket ref: the letter b and 24 characters a-z and 2-7 (XS-68).",
};

/// The URI of an object is no canonical one: its scheme, key, query or version is wrong.
pub const OBJECT_URI_INVALID: ErrorCode = ErrorCode {
    code: "object_uri_invalid",
    kind: ErrorKind::BadRequest,
    description: "The URI of an object is `xs3://<target>/<key>` with the key percent-encoded as FORMAT.md §29.1 writes it and an optional `?v=<n>` from 1 (XS-34, XS-68).",
};

/// The bucket an argument names: `xs3://` and a target. A text without the scheme gets the hint
/// that names the form, written with the text itself when it is a target.
pub fn bucket_target(argument: &str) -> Result<BucketTarget, Failure> {
    BucketTarget::parse_uri(argument).map_err(|reason| refusal(reason, argument, false))
}

/// The URI of the object `key` of `bucket`, with `version` when it names one. The key is the text
/// a person typed, or a file name: it is encoded here, as C36 asks, and its text printed by the
/// URI is the canonical one.
pub fn object_uri(
    bucket: BucketTarget,
    key: &str,
    version: Option<u64>,
) -> Result<VersionUri, Failure> {
    VersionUri::new(bucket, key, version).map_err(|reason| refusal(reason, key, true))
}

/// The URI of an object read from its canonical text: `xs3://<target>/<key>[?v=<n>]`. A target
/// that is wrong has the codes of a bucket, any other reason is `object_uri_invalid`.
pub fn parse_object_uri(text: &str) -> Result<VersionUri, Failure> {
    VersionUri::parse(text).map_err(|reason| refusal(reason, text, true))
}

/// What `x s3 ls xs3://<target>[/<prefix>]` names: a bucket and the prefix of the keys to list,
/// which is empty for the whole bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingUri {
    pub bucket: BucketTarget,
    pub prefix: String,
}

/// The bucket and the prefix of a listing's URI. A URI with nothing after the target, or only a
/// `/`, lists the whole bucket; one with a prefix reads it as the format reads a key (C36), so it
/// is written in the one canonical form and its target is judged as a bucket's is. A listing has no
/// version: `?v=` is `object_uri_invalid`.
pub fn listing_uri(text: &str) -> Result<ListingUri, Failure> {
    let whole_bucket = |bucket| ListingUri {
        bucket,
        prefix: String::new(),
    };
    // Without the scheme the text is refused as a bucket's is, with the hint that names the form.
    let Some(rest) = text.strip_prefix(URI_SCHEME) else {
        return bucket_target(text).map(whole_bucket);
    };

    match rest.split_once('/') {
        None => bucket_target(text).map(whole_bucket),
        Some((target, "")) => bucket_target(&format!("{URI_SCHEME}{target}")).map(whole_bucket),
        Some(_) => {
            let uri = parse_object_uri(text)?;
            if uri.version().is_some() {
                return Err(OBJECT_URI_INVALID.failure(format!(
                    "{text:?} names a version: a listing has none, write `{URI_SCHEME}<target>` \
                     or `{URI_SCHEME}<target>/<prefix>`"
                )));
            }

            Ok(ListingUri {
                bucket: uri.bucket().clone(),
                prefix: uri.key().to_owned(),
            })
        }
    }
}

/// The target of a URI text, up to the first `/`, without the scheme.
fn target_of(text: &str) -> &str {
    let rest = text.strip_prefix(URI_SCHEME).unwrap_or(text);

    rest.split_once('/').map_or(rest, |(target, _)| target)
}

/// The failure of a reason of the format for `text`, the argument or URI that had it: one match
/// over every reason, so a reason the format adds has no code until this function gives it one.
/// `object` tells a URI of an object from a bucket argument; it matters only for the scheme.
fn refusal(reason: AddressError, text: &str, object: bool) -> Failure {
    let name = reason.reason();
    let target = target_of(text);

    match reason {
        AddressError::BadScheme if object => object_failure(text, name),
        AddressError::BadScheme => BUCKET_URI_INVALID.failure(match BucketTarget::parse(text) {
            Ok(_) => format!(
                "{text:?} is no bucket URI ({name}): a bucket is written `{URI_SCHEME}<target>`, \
                 here `{URI_SCHEME}{text}`"
            ),
            Err(_) => format!(
                "{text:?} is no bucket URI ({name}): a bucket is written \
                 `{URI_SCHEME}<name>.<organization>`, e.g. `{URI_SCHEME}docs.acme`, or \
                 `{URI_SCHEME}<ref>`"
            ),
        }),
        AddressError::BucketUriHasKey => BUCKET_URI_INVALID.failure(format!(
            "{text:?} names an object, not a bucket ({name}): write `{URI_SCHEME}<target>` and \
             nothing after the target"
        )),
        AddressError::EmptyTarget => BUCKET_ADDRESS_INVALID.failure(format!(
            "{text:?} names no bucket ({name}): write an address \
             `{URI_SCHEME}<name>.<organization>`, e.g. `{URI_SCHEME}docs.acme`, or a ref \
             `{URI_SCHEME}<ref>`, the letter b and 24 characters a-z and 2-7"
        )),
        AddressError::BadRef => BUCKET_REF_INVALID.failure(format!(
            "{target:?} is neither a bucket address nor a ref ({name}): write an address \
             `<name>.<organization>`, e.g. `docs.acme`, or a ref, the letter b and 24 characters \
             a-z and 2-7"
        )),
        AddressError::BadName | AddressError::BadOrganization => {
            BUCKET_ADDRESS_INVALID.failure(format!(
                "{target:?} is no bucket address ({name}): write `<name>.<organization>`, e.g. \
                 `docs.acme`, with a name of 1 to 32 characters `a-z`, `0-9` and `-` that starts \
                 with a letter, and an organization of 3 to 32 such characters"
            ))
        }
        AddressError::TooLong { characters, room } => BUCKET_ADDRESS_TOO_LONG.failure(format!(
            "{target} has {characters} characters; S3 allows {ADDRESS_MAX_LENGTH}. This \
             organization leaves {room} characters for a bucket name. Use a shorter name."
        )),
        AddressError::NoKey
        | AddressError::BadKey
        | AddressError::BadQuery
        | AddressError::BadVersion => object_failure(text, name),
    }
}

/// The failure of an object URI that is wrong beyond its target.
fn object_failure(text: &str, name: &str) -> Failure {
    OBJECT_URI_INVALID.failure(format!(
        "{text:?} is no object URI ({name}): write `{URI_SCHEME}<target>/<key>` with the key \
         written as FORMAT.md §29.1 does, and `?v=<n>` from 1 for a version"
    ))
}

/// The address `<name>.<organization>` of a bucket the chain gave, which the chain keeps by the
/// rules of the format: an address it gives that is none is the chain's fault.
pub fn address_of_chain(name: &str, organization: &str) -> Result<BucketAddress, AddressError> {
    BucketAddress::parse(&format!("{name}.{organization}"))
}
