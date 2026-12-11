//! The keys a call names (decision X-11): the acting key, pointed at explicitly by its label in
//! every call that signs, and every other key a field of the request of the type
//! [`KeyLabel`](crate::KeyLabel) points at. There is no default key, profile or current context.

use crate::delegation::Delegated;
use crate::key::{Address, KeyLabel, PublicKey};

/// A key the call names: its label for people, its public key, which identifies it, and, for a
/// delegated key, its scope and the key it acts for (decision X-29). The call flow resolves it
/// through the signer port and, for a delegated key, the chain; an operation finds it in its
/// context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedKey {
    pub label: KeyLabel,
    pub public_key: PublicKey,
    /// A delegated key's scope and the key it acts for; `None` for any other key.
    pub delegated: Option<Delegated>,
}

impl NamedKey {
    /// The account address of the key, which signs.
    pub fn address(&self) -> Address {
        self.public_key.address()
    }

    /// The address the key acts for, from which a router builds its messages (decision X-29):
    /// for a delegated key the active key of its identity, whose messages the chain port wraps
    /// in the delegated key's `MsgExec`; the key's own address for any other key.
    pub fn acting_address(&self) -> Address {
        self.delegated
            .as_ref()
            .map_or_else(|| self.address(), |delegated| delegated.acts_for.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delegation::Delegation;

    #[test]
    fn a_delegated_key_acts_for_its_identity_s_active_key_and_any_other_key_for_itself() {
        let key = |hex: &str| NamedKey {
            label: KeyLabel::parse("deploy").unwrap(),
            public_key: PublicKey::parse_hex(hex).unwrap(),
            delegated: None,
        };
        let active = key("02c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5");
        let plain = key("0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798");
        let delegated = NamedKey {
            delegated: Some(Delegated {
                delegation: Delegation {
                    identity: "acme".to_owned(),
                    messages: Vec::new(),
                    hosting_exec_messages: Vec::new(),
                },
                acts_for: active.address(),
            }),
            ..plain.clone()
        };

        assert_eq!(delegated.acting_address(), active.address());
        assert_eq!(delegated.address(), plain.address());
        assert_eq!(plain.acting_address(), plain.address());
    }
}
