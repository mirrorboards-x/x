//! The `provider` module of Aura where `x s3 mb` reads it: the attributes a provider registered,
//! by which the market and `x` tell a provider of XS3 (`capabilities/aura/xs3=true` and a
//! persistent volume of class `xs3`, XS-13).

use std::collections::BTreeMap;

use aura_chain_sdk::aura::base::attributes::v1::Attribute;
use aura_chain_sdk::aura::provider::v1beta4::{QueryProviderRequest, QueryProviderResponse};
use x_core::{Address, Failure};

use super::{ChainError, ChainRead, QueryMethod};

/// A provider by its owner's address.
pub const PROVIDER: QueryMethod<QueryProviderRequest, QueryProviderResponse> =
    QueryMethod::new("/aura.provider.v1beta4.Query/Provider");

/// The attribute that makes a provider one of XS3 (XS-12, XS-13).
pub const XS3_CAPABILITY: (&str, &str) = ("capabilities/aura/xs3", "true");

/// The attributes `provider` registered; `None` for an address that is no provider.
pub async fn attributes(
    chain: &ChainRead,
    provider: &Address,
) -> Result<Option<Vec<Attribute>>, Failure> {
    let request = QueryProviderRequest {
        owner: provider.to_string(),
    };

    match chain.query(PROVIDER, &request).await {
        Ok(response) => Ok(response.provider.map(|found| found.attributes)),
        Err(ChainError::Refused(refusal)) if refusal.is_not_found() => Ok(None),
        Err(error) => Err(Failure::from(error)),
    }
}

/// The attributes of the volume a replica's group asks (`class`, `persistent`), which one
/// `capabilities/storage/<n>` group of a provider must hold (XS-12).
pub const XS3_VOLUME: [(&str, &str); 2] = [("class", "xs3"), ("persistent", "true")];

/// Whether `attributes` carry the attribute that the group of a replica requires.
pub fn has_capability(attributes: &[Attribute]) -> bool {
    attributes
        .iter()
        .any(|attribute| (attribute.key.as_str(), attribute.value.as_str()) == XS3_CAPABILITY)
}

/// Whether one storage group of `attributes` holds the attributes of the volume a replica's group
/// asks, as `MatchResourcesRequirements` of the SDK (`go/node/deployment/v1beta4/groupspec.go`)
/// reads them: `GetCapabilitiesGroup("storage")` collects the keys that start with
/// `capabilities/storage` and have the form `capabilities/<name>/<n>/<key>` into one group for
/// each `<n>` (any other shape is skipped), and the volume matches when its attributes are all in
/// one group.
pub fn has_volume(attributes: &[Attribute]) -> bool {
    let mut groups: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for attribute in attributes {
        if !attribute.key.starts_with("capabilities/storage") {
            continue;
        }
        let Some(rest) = attribute.key.strip_prefix("capabilities/") else {
            continue;
        };
        let parts: Vec<&str> = rest.split('/').collect();
        let [_, number, key] = parts[..] else {
            continue;
        };
        groups
            .entry(number)
            .or_default()
            .push((key, attribute.value.as_str()));
    }

    groups
        .values()
        .any(|group| XS3_VOLUME.iter().all(|wanted| group.contains(wanted)))
}

/// Whether `attributes` make a provider the market matches a group of XS3 to: the capability and
/// the volume (`MatchRequirements` and `MatchResourcesRequirements` of the group, which
/// `x/market`'s `CreateBid` checks for a provider's bid, aura-node `x/market/handler/server.go`).
/// No bid of a provider that is not one is ever taken.
pub fn is_xs3(attributes: &[Attribute]) -> bool {
    has_capability(attributes) && has_volume(attributes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(pairs: &[(&str, &str)]) -> Vec<Attribute> {
        pairs
            .iter()
            .map(|(key, value)| Attribute {
                key: (*key).to_owned(),
                value: (*value).to_owned(),
            })
            .collect()
    }

    const FLAG: (&str, &str) = ("capabilities/aura/xs3", "true");

    /// The market matches a group to a provider by `capabilities/aura/xs3=true` and by one
    /// `capabilities/storage/<n>` group that holds both `class=xs3` and `persistent=true`
    /// (`MatchRequirements` and `MatchResourcesRequirements`, aura-node `x/market`).
    #[test]
    fn a_provider_of_xs3_has_the_flag_and_one_storage_group_with_class_xs3_and_persistent() {
        let complete = held(&[
            FLAG,
            ("capabilities/storage/1/class", "xs3"),
            ("capabilities/storage/1/persistent", "true"),
        ]);
        assert!(is_xs3(&complete));
        // Another group first, extra attributes, and the group's number is any.
        assert!(is_xs3(&held(&[
            FLAG,
            ("capabilities/storage/1/class", "beta2"),
            ("capabilities/storage/1/persistent", "false"),
            ("capabilities/storage/7/size", "1"),
            ("capabilities/storage/7/class", "xs3"),
            ("capabilities/storage/7/persistent", "true"),
        ])));
    }

    #[test]
    fn a_provider_without_the_flag_or_without_the_volume_is_none_of_xs3() {
        let storage = [
            ("capabilities/storage/1/class", "xs3"),
            ("capabilities/storage/1/persistent", "true"),
        ];
        // The flag alone: the market matches no group of XS3 to it.
        assert!(!is_xs3(&held(&[FLAG])));
        // The volume alone.
        assert!(!is_xs3(&held(&storage)));
        // The flag with another value.
        assert!(!is_xs3(&held(&[
            ("capabilities/aura/xs3", "false"),
            storage[0],
            storage[1],
        ])));
        // The class and the persistence in two groups: no one group holds both.
        assert!(!is_xs3(&held(&[
            FLAG,
            ("capabilities/storage/1/class", "xs3"),
            ("capabilities/storage/1/persistent", "false"),
            ("capabilities/storage/2/class", "other"),
            ("capabilities/storage/2/persistent", "true"),
        ])));
        // The class and the persistence of the right values in no group of storage.
        assert!(!is_xs3(&held(&[
            FLAG,
            ("capabilities/gpu/1/class", "xs3"),
            ("capabilities/gpu/1/persistent", "true"),
        ])));
        // A key of a group that has a part more or fewer is malformed, and the market skips it.
        assert!(!is_xs3(&held(&[
            FLAG,
            ("capabilities/storage/class", "xs3"),
            ("capabilities/storage/1/class/x", "xs3"),
            ("capabilities/storage/1/persistent", "true"),
        ])));
    }
}
