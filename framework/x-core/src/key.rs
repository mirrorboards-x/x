//! Keys as the framework names them (decision X-11): a label for people, a secp256k1 public key
//! that identifies the key, and its address `aura1…`, which is a text of that key.

use std::fmt;

use bech32::{Bech32, Hrp};
use ripemd::Ripemd160;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

/// The prefix of every account address of Aura, one for all its networks (A-9).
pub const ADDRESS_PREFIX: &str = "aura";

/// The most characters of a key's label.
pub const LABEL_MOST_CHARACTERS: usize = 64;

/// The label of a key: what a person types after `--key`. Lower-case letters, digits, `-` and
/// `_`, starting with a letter, at most 64 characters, so it is also a file name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyLabel(String);

impl KeyLabel {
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

/// A compressed secp256k1 public key: 33 bytes, the first `02` or `03`. Written as 66
/// lower-case hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PublicKey([u8; 33]);

impl PublicKey {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let bytes: [u8; 33] = bytes.try_into().map_err(|_| {
            format!(
                "a public key has 33 bytes, compressed secp256k1; this one has {}",
                bytes.len()
            )
        })?;

        if bytes[0] != 0x02 && bytes[0] != 0x03 {
            return Err("a compressed secp256k1 public key starts with 02 or 03".to_owned());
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
    fn from_bytes(bytes: &[u8]) -> Self {
        let prefix =
            Hrp::parse(ADDRESS_PREFIX).expect("the address prefix is a valid bech32 prefix");
        let text = bech32::encode::<Bech32>(prefix, bytes)
            .expect("20 bytes always fit in a bech32 address");

        Self(text)
    }

    /// The address in `text`, checked: bech32 with the prefix `aura` and 20 or 32 bytes.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (prefix, bytes) =
            bech32::decode(text).map_err(|error| format!("{text:?} is no address: {error}"))?;

        if prefix.as_str() != ADDRESS_PREFIX {
            return Err(format!(
                "{text:?} is no address of Aura: its prefix is `{}`, not `{ADDRESS_PREFIX}`",
                prefix.as_str()
            ));
        }
        if bytes.len() != 20 && bytes.len() != 32 {
            return Err(format!(
                "{text:?} is no account address: it holds {} bytes, not 20 or 32",
                bytes.len()
            ));
        }

        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(Address::parse(address.as_str()).unwrap(), address);
    }

    #[test]
    fn an_address_of_another_chain_is_refused() {
        let refused = Address::parse("cosmos1qypqxpq9qcrsszg2pvxq6rs0zqg3yyc5lzv7xu").unwrap_err();

        assert!(refused.contains("prefix"), "{refused}");
    }
}
