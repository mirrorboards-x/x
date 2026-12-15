//! Keys as the framework names them (decision X-11): a label for people, a secp256k1 public key
//! that identifies the key, and its address `aura1…`, which is a text of that key.

use std::borrow::Cow;
use std::fmt;

use bech32::primitives::decode::{
    CharError, CheckedHrpstring, CheckedHrpstringError, UncheckedHrpstringError,
};
use bech32::{Bech32, Bech32m, Hrp};
use ripemd::Ripemd160;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use utoipa::openapi::RefOr;
use utoipa::openapi::schema::{ObjectBuilder, Schema, SchemaFormat, Type};
use utoipa::{PartialSchema, ToSchema};

/// The prefix of every account address of Aura, one for all its networks (A-9).
pub const ADDRESS_PREFIX: &str = "aura";

/// The most characters of a key's label: room for a vault's label of an identity's key,
/// `<identity name with / replaced by _>_<role>` and, from the second key of a role on, its
/// generation, e.g. `acme_agent_active` and `acme_agent_active-2` (at most 76 characters), and
/// for the label of a delegated key a person picks (1 to 32 characters `[a-z0-9-]`).
pub const LABEL_MOST_CHARACTERS: usize = 80;

/// The label of a key: what a person types after `--key`. Lower-case letters, digits, `-` and
/// `_`, starting with a letter, at most [`LABEL_MOST_CHARACTERS`] characters, so it is also a
/// file name.
///
/// A field of a request of this type names a key of the signer: the call flow finds such a
/// field by the label's schema in the contract, a reference to [`KeyLabel::SCHEMA_NAME`] or,
/// where the schema is inlined, its format [`KeyLabel::SCHEMA_FORMAT`], and resolves its key
/// before the operation runs (decision X-11).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyLabel(String);

impl KeyLabel {
    /// The name of the label's schema in a contract.
    pub const SCHEMA_NAME: &'static str = "KeyLabel";

    /// The format of the label's schema: the mark that stays on every copy of it, so a schema
    /// inlined where a field is declared (a tuple, `#[schema(inline)]`) is still a key label.
    pub const SCHEMA_FORMAT: &'static str = "key-label";

    pub fn parse(text: &str) -> Result<Self, String> {
        let starts_with_a_letter = text
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_lowercase());
        let has_only_allowed = text.chars().all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '-'
                || character == '_'
        });

        if !starts_with_a_letter || !has_only_allowed || text.len() > LABEL_MOST_CHARACTERS {
            return Err(format!(
                "{text:?} is no key label: lower-case letters, digits, `-` and `_`, starting \
                 with a letter, at most {LABEL_MOST_CHARACTERS} characters"
            ));
        }

        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for KeyLabel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Serialize for KeyLabel {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for KeyLabel {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;

        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl PartialSchema for KeyLabel {
    fn schema() -> RefOr<Schema> {
        let schema = ObjectBuilder::new()
            .schema_type(Type::String)
            .format(Some(SchemaFormat::Custom(Self::SCHEMA_FORMAT.to_owned())))
            .pattern(Some(format!(
                "^[a-z][a-z0-9_-]{{0,{}}}$",
                LABEL_MOST_CHARACTERS - 1
            )))
            .description(Some(
                "The label of a key the signer holds: lower-case letters, digits, `-` and `_`, \
                 starting with a letter. The call names the key, so x resolves it before the \
                 operation runs.",
            ))
            .examples(["tenant"])
            .build();

        RefOr::T(Schema::Object(schema))
    }
}

impl ToSchema for KeyLabel {
    fn name() -> Cow<'static, str> {
        Cow::Borrowed(Self::SCHEMA_NAME)
    }
}

/// The prime `p = 2^256 - 2^32 - 977` of the field of secp256k1, big-endian.
const FIELD_PRIME: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xfc, 0x2f,
];

/// A compressed secp256k1 public key: 33 bytes, the first `02` or `03`, an x below the field prime
/// that is a point of the curve (CR-4). Written as 66 lower-case hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PublicKey([u8; 33]);

impl PublicKey {
    /// The key of `bytes`, or the first defect it has (CR-4): the length, the form (the first
    /// byte `02` or `03`), an x that is not below the field prime, an x that is no point of the
    /// curve. The length alone is not enough.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let bytes: [u8; 33] = bytes.try_into().map_err(|_| {
            format!(
                "a public key has the wrong length: 33 bytes, compressed secp256k1; this one has {}",
                bytes.len()
            )
        })?;

        if bytes[0] != 0x02 && bytes[0] != 0x03 {
            return Err(
                "a public key is not in the compressed form: it starts with 02 or 03".to_owned(),
            );
        }
        // Both are 32 bytes big-endian, so the byte order compares them as numbers.
        if bytes[1..] >= FIELD_PRIME[..] {
            return Err("a public key is no secp256k1 key: its x is not below p".to_owned());
        }
        if k256::PublicKey::from_sec1_bytes(&bytes).is_err() {
            return Err(
                "a public key is no secp256k1 key: its x is not on the curve, no point has it"
                    .to_owned(),
            );
        }

        Ok(Self(bytes))
    }

    pub fn parse_hex(text: &str) -> Result<Self, String> {
        let bytes = hex::decode(text).map_err(|error| format!("{text:?} is no hex: {error}"))?;

        Self::from_bytes(&bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 33] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// The account address of this key: RIPEMD-160 of SHA-256 of the key, in bech32 with the
    /// prefix [`ADDRESS_PREFIX`].
    pub fn address(&self) -> Address {
        let hashed = Ripemd160::digest(Sha256::digest(self.0));

        Address::from_bytes(&hashed)
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "PublicKey({})", self.to_hex())
    }
}

impl fmt::Display for PublicKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

impl Serialize for PublicKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;

        Self::parse_hex(&text).map_err(serde::de::Error::custom)
    }
}

/// An account address of Aura, `aura1…`: 20 bytes of an account's key, or 32 of a module's.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Address(String);

impl Address {
    /// The address of the 20 bytes of an account's key or the 32 of a module's account, in
    /// bech32 with the prefix `aura`: the addresses [`Address::parse`] takes. Any other length
    /// panics.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        assert!(
            matches!(bytes.len(), 20 | 32),
            "an address is of 20 or 32 bytes, not {}",
            bytes.len()
        );
        let prefix =
            Hrp::parse(ADDRESS_PREFIX).expect("the address prefix is a valid bech32 prefix");
        let text = bech32::encode::<Bech32>(prefix, bytes)
            .expect("20 or 32 bytes always fit in a bech32 address");

        Self(text)
    }

    /// The address in `text`, checked: bech32 (never bech32m) with the prefix `aura` and 20 or
    /// 32 bytes. An address in upper case is taken and kept in lower case, the case the chain
    /// writes; one that mixes the cases is refused.
    pub fn parse(text: &str) -> Result<Self, String> {
        let checked = CheckedHrpstring::new::<Bech32>(text).map_err(|error| {
            let problem = match error {
                CheckedHrpstringError::Parse(UncheckedHrpstringError::Char(
                    CharError::MixedCase,
                )) => "it mixes upper-case and lower-case letters".to_owned(),
                CheckedHrpstringError::Checksum(_)
                    if CheckedHrpstring::new::<Bech32m>(text).is_ok() =>
                {
                    "it is bech32m, and an address is bech32".to_owned()
                }
                CheckedHrpstringError::Checksum(_) => "its bech32 checksum is wrong".to_owned(),
                error => format!("it is no bech32 text: {error}"),
            };

            format!("{text:?} is no address: {problem}")
        })?;

        let prefix = checked.hrp();
        if prefix.to_lowercase() != ADDRESS_PREFIX {
            return Err(format!(
                "{text:?} is no address of Aura: its prefix is `{}`, not `{ADDRESS_PREFIX}`",
                prefix.to_lowercase()
            ));
        }
        let bytes = checked.byte_iter().count();
        if bytes != 20 && bytes != 32 {
            return Err(format!(
                "{text:?} is no account address: it holds {bytes} bytes, not 20 or 32"
            ));
        }

        Ok(Self(text.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The address's 20 or 32 bytes, as the chain's stores key it.
    pub fn to_bytes(&self) -> Vec<u8> {
        CheckedHrpstring::new::<Bech32>(&self.0)
            .expect("an address is checked bech32")
            .byte_iter()
            .collect()
    }
}

impl fmt::Display for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_address_of_20_or_32_bytes_is_one_parse_takes() {
        for length in [20, 32] {
            let address = Address::from_bytes(&vec![7; length]);

            assert_eq!(Address::parse(address.as_str()).unwrap(), address);
        }
    }

    #[test]
    #[should_panic(expected = "20 or 32 bytes")]
    fn bytes_that_make_no_address_panic() {
        let _ = Address::from_bytes(&[7; 21]);
    }

    use super::*;

    /// `testdata/secp256k1/key_vectors.json` of the SDK: the rule CR-4, each key with the first
    /// defect it has or `ok`.
    const KEY_VECTORS: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../mirrorboards-aura/aura-chain-sdk/testdata/secp256k1/key_vectors.json"
    ));

    /// What a refusal says for each defect of the vectors.
    fn refusal_of(defect: &str) -> &'static str {
        match defect {
            "length" => "wrong length",
            "form" => "not in the compressed form",
            "x_not_below_p" => "x is not below p",
            "not_on_curve" => "not on the curve",
            other => panic!("the vectors name a defect this test does not know: {other}"),
        }
    }

    #[test]
    fn a_public_key_is_a_point_of_the_curve_as_the_vectors_of_the_sdk_say() {
        let vectors: Vec<serde_json::Value> = serde_json::from_str(KEY_VECTORS).unwrap();

        assert!(vectors.len() >= 14, "the vectors are fewer than they were");
        for vector in &vectors {
            let name = vector["name"].as_str().unwrap();
            let text = vector["key"].as_str().unwrap();
            let expect = vector["expect"].as_str().unwrap();
            let bytes = hex::decode(text).unwrap();

            let from_bytes = PublicKey::from_bytes(&bytes);
            let from_hex = PublicKey::parse_hex(text);
            let from_json = serde_json::from_str::<PublicKey>(&format!("{text:?}"));
            if expect == "ok" {
                assert_eq!(from_bytes.unwrap().to_hex(), text, "{name}");
                assert!(from_hex.is_ok(), "{name}");
                assert!(from_json.is_ok(), "{name}");
                continue;
            }
            let phrase = refusal_of(expect);
            let refused = from_bytes.unwrap_err();
            assert!(refused.contains(phrase), "{name}: {refused}");
            let refused = from_hex.unwrap_err();
            assert!(refused.contains(phrase), "{name}: {refused}");
            let refused = from_json.unwrap_err().to_string();
            assert!(refused.contains(phrase), "{name}: {refused}");
        }
    }

    #[test]
    fn a_key_of_the_right_form_is_refused_when_x_gives_no_point() {
        // 5 is below p, and 5^3 + 7 = 132 is no square in the field.
        let mut key = [0_u8; 33];
        key[0] = 0x02;
        key[32] = 5;

        let refused = PublicKey::from_bytes(&key).unwrap_err();

        assert!(refused.contains("not on the curve"), "{refused}");
    }

    #[test]
    fn a_label_is_a_lower_case_word() {
        assert!(KeyLabel::parse("tenant").is_ok());
        assert!(KeyLabel::parse("key-2_b").is_ok());
        assert!(KeyLabel::parse("Tenant").is_err());
        assert!(KeyLabel::parse("2key").is_err());
        assert!(KeyLabel::parse("").is_err());
        assert!(KeyLabel::parse("../etc").is_err());
    }

    #[test]
    fn a_label_has_at_most_80_characters() {
        let longest = format!("a{}", "b".repeat(LABEL_MOST_CHARACTERS - 1));
        let too_long = format!("{longest}c");

        assert_eq!(LABEL_MOST_CHARACTERS, 80);
        assert!(KeyLabel::parse(&longest).is_ok());
        assert!(KeyLabel::parse("acme_agent_active").is_ok());
        assert!(KeyLabel::parse("acme_agent_active-2").is_ok());
        let refused = KeyLabel::parse(&too_long).unwrap_err();
        assert!(refused.contains("at most 80 characters"), "{refused}");
    }

    #[test]
    fn the_address_of_a_key_is_its_hash_in_bech32() {
        // The secp256k1 generator point, whose Cosmos address is known.
        let key = PublicKey::parse_hex(
            "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798",
        )
        .unwrap();

        let address = key.address();
        let (_, hashed) = bech32::decode(address.as_str()).unwrap();

        assert!(address.as_str().starts_with("aura1"));
        assert_eq!(
            hex::encode(hashed),
            "751e76e8199196d454941c45d1b3a323f1433bd6"
        );
        assert_eq!(
            hex::encode(address.to_bytes()),
            "751e76e8199196d454941c45d1b3a323f1433bd6"
        );
        assert_eq!(Address::parse(address.as_str()).unwrap(), address);
    }

    #[test]
    fn an_address_is_bech32_in_one_case() {
        let prefix = Hrp::parse(ADDRESS_PREFIX).unwrap();
        let lower = bech32::encode::<Bech32>(prefix, &[7; 20]).unwrap();
        let bech32m = bech32::encode::<Bech32m>(prefix, &[7; 20]).unwrap();
        let mixed = format!("{}{}", lower[..8].to_uppercase(), &lower[8..]);

        assert_eq!(
            Address::parse(&lower.to_uppercase()).unwrap().as_str(),
            lower
        );
        let refused = Address::parse(&bech32m).unwrap_err();
        assert!(refused.contains("bech32m"), "{refused}");
        let refused = Address::parse(&mixed).unwrap_err();
        assert!(refused.contains("mixes"), "{refused}");
        let mut broken = lower.clone();
        broken.pop();
        broken.push(if lower.ends_with('q') { 'p' } else { 'q' });
        let refused = Address::parse(&broken).unwrap_err();
        assert!(refused.contains("checksum is wrong"), "{refused}");
    }

    #[test]
    fn an_address_of_another_chain_is_refused() {
        let refused = Address::parse("cosmos1qypqxpq9qcrsszg2pvxq6rs0zqg3yyc5lzv7xu").unwrap_err();

        assert!(refused.contains("prefix"), "{refused}");
    }
}
