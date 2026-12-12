//! The text forms of a bucket in XS3: the address `<name>.<organization>` of XS-5 and the ref of
//! XS-68. The parsers live here, in `x-ports`, since only the router `s3` may depend on the
//! `xs3-format` crate (X-5) and the framework's reads of a bucket need both texts.
//!
//! An address is a label of ID-25, a dot and a top-level name, at most 63 characters, the length
//! of the name of an S3 bucket: `docs.acme`. It names the bucket that carries the name now,
//! whichever identity of the organization the bucket belongs to. A ref is the letter `b` and 24
//! characters of base32, `a-z` and `2-7`, and names a bucket for good. A ref has no dot and an
//! address has one, so a text is never both.

use std::fmt;

use x_core::Failure;

use super::failures::{BUCKET_ADDRESS_INVALID, BUCKET_ADDRESS_TOO_LONG, BUCKET_REF_INVALID};
use crate::chain::identity::{is_label, is_top_level_name};

/// The longest address of a bucket, as long as the name of an S3 bucket (XS-5).
pub const MAX_ADDRESS_LENGTH: usize = 63;

/// The length of a ref: the letter `b` and 24 characters (XS-68).
pub const REF_LENGTH: usize = 25;

/// A bucket's address, `<name>.<organization>`, as XS-5 and the chain's `SplitAddress` read it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BucketAddress {
    text: String,
    dot: usize,
}

impl BucketAddress {
    /// The address of the bucket `name` in the organization `organization`.
    pub fn new(name: &str, organization: &str) -> Result<Self, Failure> {
        let text = format!("{name}.{organization}");
        if !is_label(name) || !is_top_level_name(organization) {
            return Err(BUCKET_ADDRESS_INVALID.failure(format!(
                "{text:?} is no bucket address: write `<name>.<organization>`, e.g. `docs.acme`, \
                 with a name of 1 to 32 characters `a-z`, `0-9` and `-` that starts with a \
                 letter, and an organization of 3 to 32 such characters"
            )));
        }
        if text.len() > MAX_ADDRESS_LENGTH {
            return Err(BUCKET_ADDRESS_TOO_LONG.failure(format!(
                "{text} has {} characters; S3 allows {MAX_ADDRESS_LENGTH}. This organization \
                 leaves {} characters for a bucket name. Use a shorter name.",
                text.len(),
                MAX_ADDRESS_LENGTH - 1 - organization.len()
            )));
        }

        Ok(Self {
            dot: name.len(),
            text,
        })
    }

    /// The address in `text`: everything before the first dot is the name.
    pub fn parse(text: &str) -> Result<Self, Failure> {
        let (name, organization) = text.split_once('.').unwrap_or((text, ""));

        Self::new(name, organization)
    }

    pub fn name(&self) -> &str {
        &self.text[..self.dot]
    }

    pub fn organization(&self) -> &str {
        &self.text[self.dot + 1..]
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for BucketAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

/// A bucket's ref (XS-68).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BucketRef(String);

impl BucketRef {
    pub fn parse(text: &str) -> Result<Self, Failure> {
        let base32 = |byte: u8| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte);
        let bytes = text.as_bytes();

        if bytes.len() == REF_LENGTH && bytes[0] == b'b' && bytes[1..].iter().all(|b| base32(*b)) {
            return Ok(Self(text.to_owned()));
        }

        Err(BUCKET_REF_INVALID.failure(format!(
            "{text:?} is no bucket ref: write the letter b and 24 characters a-z and 2-7"
        )))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BucketRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use x_core::ErrorKind;

    use super::*;

    fn address(text: &str) -> BucketAddress {
        BucketAddress::parse(text).unwrap()
    }

    fn refused(text: &str) -> x_core::Failure {
        BucketAddress::parse(text).unwrap_err()
    }

    /// `docs.acme`, the spec's own example of XS-5.
    #[test]
    fn an_address_is_a_name_and_an_organization_joined_by_a_dot() {
        let parsed = address("docs.acme");

        assert_eq!(parsed.name(), "docs");
        assert_eq!(parsed.organization(), "acme");
        assert_eq!(parsed.as_str(), "docs.acme");
        assert_eq!(parsed.to_string(), "docs.acme");
        assert_eq!(BucketAddress::new("docs", "acme").unwrap(), parsed);
    }

    #[test]
    fn the_name_and_the_organization_are_labels_of_id_25() {
        for good in [
            "a.acme",
            "docs-2.acme",
            "agent-memory-01.international-holdings-of-eu",
            "a.abc",
        ] {
            address(good);
        }
        for bad in [
            "Docs.acme",
            "2docs.acme",
            "docs-.acme",
            "do--cs.acme",
            "do_cs.acme",
            "docs.Acme",
            "docs.ac",
            "docs.-acme",
            "docs.acme-",
            ".acme",
            "docs.",
            "docs",
            "",
            ".",
        ] {
            let failure = refused(bad);
            assert_eq!(failure.code, "bucket_address_invalid", "{bad:?}");
            assert_eq!(failure.kind, ErrorKind::BadRequest, "{bad:?}");
        }
    }

    /// The organization of a bucket is a top-level name: the identity `acme/xyz` has no
    /// address of its own, and a bucket of it is `<name>.acme` (XS-5).
    #[test]
    fn the_organization_has_no_slash_dot_or_colon_and_no_other_form_is_an_address() {
        for bad in [
            "docs.acme/xyz",
            "docs.acme.corp",
            "docs.acme:public",
            "docs@acme",
            "docs.acme ",
            " docs.acme",
            "xs3://docs.acme",
            "docs.acme/umowy/q4.pdf",
            "bq7f3kaq2m4xr2t5wcy3z7aho",
        ] {
            assert_eq!(refused(bad).code, "bucket_address_invalid", "{bad:?}");
        }
    }

    #[test]
    fn an_address_of_63_characters_is_one_and_of_64_is_too_long() {
        // The name takes 32, the dot 1, the organization 30.
        let name = "a".repeat(32);
        let organization = "o".repeat(30);
        let longest = format!("{name}.{organization}");
        assert_eq!(longest.len(), 63);
        assert_eq!(address(&longest).as_str(), longest);

        let too_long = format!("{name}.{}", "o".repeat(31));
        assert_eq!(too_long.len(), 64);
        let failure = refused(&too_long);
        assert_eq!(failure.code, "bucket_address_too_long");
        assert_eq!(failure.kind, ErrorKind::BadRequest);
        assert!(BucketAddress::new(&name, &"o".repeat(31)).is_err());
    }

    /// The text of XS-5: the address, how many characters it has, what S3 allows, and how many
    /// the organization leaves for a name.
    #[test]
    fn the_refusal_of_a_long_address_says_what_the_spec_shows() {
        let failure = refused("customer-support-agent-memory-01.international-holdings-of-europe");

        assert_eq!(failure.code, "bucket_address_too_long");
        assert_eq!(
            failure.message,
            "customer-support-agent-memory-01.international-holdings-of-europe has 65 \
             characters; S3 allows 63. This organization leaves 30 characters for a bucket \
             name. Use a shorter name."
        );
    }

    #[test]
    fn an_organization_of_32_characters_leaves_30_for_a_name_of_up_to_32() {
        let organization = "o".repeat(32);
        assert!(BucketAddress::new(&"n".repeat(30), &organization).is_ok());
        let failure = BucketAddress::new(&"n".repeat(31), &organization).unwrap_err();
        assert!(
            failure
                .message
                .contains("This organization leaves 30 characters"),
            "{}",
            failure.message
        );
    }

    /// An address that is invalid and too long at once is invalid: the shape is checked before
    /// the length, so the count of what an organization leaves is of a valid organization.
    #[test]
    fn a_text_invalid_and_too_long_at_once_is_invalid() {
        let name = "a".repeat(33);
        let organization = "o".repeat(32);
        let text = format!("{name}.{organization}");
        assert!(text.len() > MAX_ADDRESS_LENGTH);

        assert_eq!(refused(&text).code, "bucket_address_invalid");
        assert_eq!(
            BucketAddress::new(&name, &organization).unwrap_err().code,
            "bucket_address_invalid"
        );
        // An organization of any length that is no top-level name leaves nothing to count.
        let long_organization = "O".repeat(70);
        assert_eq!(
            BucketAddress::new("docs", &long_organization)
                .unwrap_err()
                .code,
            "bucket_address_invalid"
        );
        assert_eq!(
            BucketAddress::new(&"a".repeat(32), &"o".repeat(40))
                .unwrap_err()
                .code,
            "bucket_address_invalid"
        );
    }

    /// `bq7f3kaq2m4xr2t5wcy3z7aho`, the spec's own example of XS-68.
    #[test]
    fn a_ref_is_the_letter_b_and_24_characters_of_base32() {
        let parsed = BucketRef::parse("bq7f3kaq2m4xr2t5wcy3z7aho").unwrap();

        assert_eq!(parsed.as_str(), "bq7f3kaq2m4xr2t5wcy3z7aho");
        assert_eq!(parsed.to_string(), "bq7f3kaq2m4xr2t5wcy3z7aho");
        BucketRef::parse(&format!("b{}", "a".repeat(24))).unwrap();
        BucketRef::parse(&format!("b{}", "7".repeat(24))).unwrap();
    }

    #[test]
    fn a_ref_of_another_shape_is_refused() {
        for bad in [
            "",
            "b",
            "bq7f3kaq2m4xr2t5wcy3z7ah",
            "bq7f3kaq2m4xr2t5wcy3z7ahoo",
            "aq7f3kaq2m4xr2t5wcy3z7aho",
            "Bq7f3kaq2m4xr2t5wcy3z7aho",
            "bQ7f3kaq2m4xr2t5wcy3z7aho",
            "b01f3kaq2m4xr2t5wcy3z7aho",
            "b89f3kaq2m4xr2t5wcy3z7aho",
            "bq7f3kaq2m4xr2t5wcy3z7ah.",
            "docs.acme",
            "bq7f3kaq2m4xr2t5wcy3z7aho/",
        ] {
            let failure = BucketRef::parse(bad).unwrap_err();
            assert_eq!(failure.code, "bucket_ref_invalid", "{bad:?}");
            assert_eq!(failure.kind, ErrorKind::BadRequest, "{bad:?}");
        }
    }

    /// A ref has no dot and an address has one (XS-68), so one never passes for the other.
    #[test]
    fn a_ref_and_an_address_are_never_mistaken() {
        assert!(BucketAddress::parse("bq7f3kaq2m4xr2t5wcy3z7aho").is_err());
        assert!(BucketRef::parse("docs.acme").is_err());
    }
}
