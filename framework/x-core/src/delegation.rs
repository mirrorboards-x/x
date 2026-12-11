//! A delegated key (decision X-29): the scope its signer lists
//! (`x_ports::signer::KeyInfo::delegation`), and the key it acts for, which the call flow reads
//! from the chain when it binds a call ([`Delegated`]). A delegated key signs a `MsgExec` that
//! carries the messages of its identity's active key, of the types of its scope, under that key's
//! `authz` grants, and that key's fee grant pays its fee. Whether a grant exists and until when it
//! holds, the chain says, not the signer.

use crate::key::Address;

/// What a delegated key may carry inside `MsgExec`, as its signer lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delegation {
    /// The name of the identity whose active key it acts for, e.g. `acme`.
    pub identity: String,
    /// The types of messages, as type URLs, e.g. `/aura.service.v1.MsgCreateService`.
    pub messages: Vec<String>,
    /// The types of messages, as type URLs, its `MsgHostingExec` may execute with the hosting
    /// account (ID-74, xvault-spec XV-58), fixed when the key is made: ascending, and non-empty
    /// exactly when `messages` holds `MsgHostingExec`.
    pub hosting_exec_messages: Vec<String>,
}

/// A delegated key as a call names it: its scope and the key it acts for, the active key its
/// identity had on the call's network when the call flow bound the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delegated {
    pub delegation: Delegation,
    /// The address of the identity's active key.
    pub acts_for: Address,
}
