//! What the router reads of the escrow account of a replica's deployment (aura-node `x/escrow`):
//! how many entries it holds, which is what its gas follows.
//!
//! Every deposit into an escrow is an entry of its own, whoever makes it and however small, until
//! the lease's payments draw it empty, oldest first, or the close pays it back to the depositor
//! (`fetchDepositsToAccount`, `deductFromBalance`, `saveAccount`). Every deposit, settlement and
//! close reads and writes all of them, so the gas of a deposit and of a close grows with the
//! number of entries, which a stranger can raise at a cost of about 250 `uakt` an entry. The plan
//! therefore counts the entries of each escrow it touches, as the chain's state says, and the
//! digest may depend on that count: it is chain state, not a simulation (G2).
//!
//! Only an entry paid from a balance, in `uact` or in `uakt`, has a slope that bounds it. An entry
//! from a grant costs what the grant's size makes it, which its granter chooses, and an entry of
//! an unknown source or in any other denomination has no measured slope either: such an escrow is
//! refused by the plan (`escrow_entry_unbounded`) until the network's escrow cut removes those
//! entries.

use aura_chain_sdk::aura::base::deposit::v1::Source;
use aura_chain_sdk::aura::escrow::types::v1::{AccountState, Depositor};

use crate::swap::{ACT, AKT};

/// The entries an escrow holds, by what each costs (aura-node 4fd23651 measured the slope of
/// each kind, see [`crate::gas`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entries {
    /// Entries paid from a balance in `uact`.
    pub balance: u64,
    /// Entries paid from a balance in `uakt`: they cost the slope of the heavier case, an entry
    /// in another denomination (the chain measured the shared denomination at about the `uact`
    /// slope plus 1 640 once).
    pub denom: u64,
}

/// An entry no slope bounds: the escrow holding it is refused by the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unbounded {
    pub depositor: String,
    /// `grant`, `an unknown source` or `balance`.
    pub source: &'static str,
    pub denom: String,
}

impl Unbounded {
    /// The entry as the refusal names it.
    pub fn describe(&self) -> String {
        format!(
            "an entry of {} from {} in {}",
            self.depositor,
            self.source,
            if self.denom.is_empty() {
                "no denomination"
            } else {
                &self.denom
            }
        )
    }
}

impl Entries {
    /// The entries of the escrow `state`, one for each depositor it lists, or the first entry no
    /// slope bounds: one from a grant or of a source that is not a balance, or in a denomination
    /// other than `uact` and `uakt`. The amounts are never read.
    pub fn of(state: &AccountState) -> Result<Self, Unbounded> {
        let mut entries = Self::default();
        for depositor in &state.deposits {
            match Self::kind_of(depositor)? {
                Kind::Balance => entries.balance += 1,
                Kind::Shared => entries.denom += 1,
            }
        }

        Ok(entries)
    }

    fn kind_of(depositor: &Depositor) -> Result<Kind, Unbounded> {
        let denom = depositor
            .balance
            .as_ref()
            .map(|balance| balance.denom.clone())
            .unwrap_or_default();
        let unbounded = |source: &'static str| Unbounded {
            depositor: depositor.owner.clone(),
            source,
            denom: denom.clone(),
        };
        if depositor.source == Source::Grant as i32 {
            return Err(unbounded("a grant"));
        }
        if depositor.source != Source::Balance as i32 {
            return Err(unbounded("an unknown source"));
        }
        match denom.as_str() {
            ACT => Ok(Kind::Balance),
            AKT => Ok(Kind::Shared),
            _ => Err(unbounded("a balance")),
        }
    }

    /// `count` entries paid from a balance in `uact`.
    pub const fn plain(count: u64) -> Self {
        Self {
            balance: count,
            denom: 0,
        }
    }

    pub fn total(&self) -> u64 {
        self.balance.saturating_add(self.denom)
    }
}

enum Kind {
    Balance,
    Shared,
}

#[cfg(test)]
mod tests {
    use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;

    use super::*;

    fn depositor(source: Source, denom: &str) -> Depositor {
        Depositor {
            owner: "aura1depositor".to_owned(),
            height: 1,
            source: source as i32,
            balance: Some(DecCoin {
                denom: denom.to_owned(),
                amount: "not read".to_owned(),
            }),
        }
    }

    fn state(deposits: Vec<Depositor>) -> AccountState {
        AccountState {
            deposits,
            ..Default::default()
        }
    }

    #[test]
    fn a_balance_entry_in_uact_or_uakt_is_of_the_kind_its_denomination_makes_it() {
        let entries = Entries::of(&state(vec![
            depositor(Source::Balance, ACT),
            depositor(Source::Balance, AKT),
            depositor(Source::Balance, ACT),
        ]))
        .unwrap();

        assert_eq!(
            entries,
            Entries {
                balance: 2,
                denom: 1
            }
        );
        assert_eq!(entries.total(), 3);
        assert_eq!(
            Entries::of(&AccountState::default()),
            Ok(Entries::default())
        );
    }

    #[test]
    fn an_entry_from_a_grant_of_an_unknown_source_or_in_another_denomination_is_unbounded() {
        let refused = |deposit| Entries::of(&state(vec![depositor(Source::Balance, ACT), deposit]));

        for (deposit, source, denom) in [
            (depositor(Source::Grant, ACT), "a grant", ACT),
            (depositor(Source::Grant, AKT), "a grant", AKT),
            (depositor(Source::Grant, "ibc/AB"), "a grant", "ibc/AB"),
            (depositor(Source::Invalid, ACT), "an unknown source", ACT),
            (depositor(Source::Invalid, AKT), "an unknown source", AKT),
            (depositor(Source::Balance, "ibc/AB"), "a balance", "ibc/AB"),
            (
                Depositor {
                    balance: None,
                    ..depositor(Source::Balance, ACT)
                },
                "a balance",
                "",
            ),
        ] {
            assert_eq!(
                refused(deposit),
                Err(Unbounded {
                    depositor: "aura1depositor".to_owned(),
                    source,
                    denom: denom.to_owned(),
                }),
                "{source} in {denom:?}"
            );
        }
    }
}
