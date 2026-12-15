//! How `rb` ends the lease of a replica: the one place that decides it (x-spec X-48, XS-39).
//!
//! `rb` closes the deployment of each replica with `MsgCloseDeployment` (decision of `lead`,
//! 2026-12-13), not the lease alone with `MsgCloseLease`. Both reach the replica through the
//! keeper's `OnLeaseClosed` and `leave()`, the same way a `MsgDeleteBucket` does, so the order
//! against the delete does not change which replica goes where or what is paid; it does change
//! `retained_until` of the replicas of a bucket with a leader: `leave()` sets it to the block of
//! whichever comes first, the delete or the close, plus the grace period, and the one that comes
//! second finds the replica RETAINED and leaves it alone. `rb` deletes first, so the end of the
//! grace is the delete's block plus the grace period, and a close in a later block moves it
//! not at all. `MsgCloseLease` leaves the group open, so the market
//! opens a new order that providers may bid on again (OSeq + 1) and the deployment's deposit
//! stays in escrow, while `MsgCloseDeployment` closes the groups and leases and returns what
//! the escrow holds to each of its depositors, the hosting account's own entries to the hosting
//! account. ID-74 lets `MsgHostingExec` carry the close of a deployment.
//! Changing the choice means changing this module and nothing else.

use aura_chain_sdk::aura::deployment::v1::DeploymentId;
use aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment;
use prost::Name;
use x_ports::chain::TxMessage;

/// The types of messages `rb` runs inside `MsgHostingExec` through a grant.
pub fn inner_types() -> Vec<String> {
    vec![MsgCloseDeployment::type_url()]
}

/// The message that ends the lease of the replica whose deployment is `dseq` of `owner`, the
/// hosting account.
pub fn message(owner: &str, dseq: u64) -> TxMessage {
    TxMessage::of(&MsgCloseDeployment {
        id: Some(DeploymentId {
            owner: owner.to_owned(),
            dseq,
        }),
    })
}

/// What the plan says closing the deployment of a replica does: the lease ends, and what the
/// escrow still holds goes back to each of its depositors, the hosting account's own entries to
/// the hosting account.
pub const WHAT_IT_DOES: &str = "MsgCloseDeployment, which ends the lease of the replica, closes \
the deployment's group and returns what its escrow still holds to its depositors, the hosting \
account's own entries to the hosting account";
