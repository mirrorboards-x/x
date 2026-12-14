//! What the router reads of the escrow account of a replica's deployment (aura-node `x/escrow`):
//! how many entries it holds, which is what its gas follows.
//!
//! Every deposit, settlement and close reads and writes all the entries of an account, so the gas
//! of a deposit and of a close grows with their number. Since the escrow cut (aura-node aed68a15)
//! the number is bounded: the owner's deposits from its balance merge into one entry for each
//! denomination (`uact` and `uakt`, the only ones it may deposit), and the other entries, a third
//! party's and a grant's, are at most 16 (`MaxDepositEntries`), one for each depositor, source and
//! denomination. The plan counts the entries of each escrow it touches, as the chain's state says,
//! and the digest may depend on that count: it is chain state, not a simulation (G2).
//!
//! The slopes of [`crate::gas`] are those of entries paid from a balance. An entry of the owner's
//! own grant (K-59: a deposit with the source grant walks every grant given to the owner) costs
//! more at its close than the slope says, and no bound covers it; it is counted as the balance
//! entry of its denomination, and the simulation of every batch of closes that `rb` runs before
//! the deletion refuses a close that goes over its bound.

use aura_chain_sdk::aura::escrow::types::v1::AccountState;

use crate::swap::ACT;

/// The entries an escrow holds, by what each costs (aura-node 4fd23651 measured the slope of
/// each kind, aed68a15 its rows, see [`crate::gas`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entries {
    /// Entries in `uact`.
    pub balance: u64,
    /// Entries in another denomination, `uakt` after the cut: they cost the slope of the heavier
    /// case, an entry in another denomination (the chain measured the shared denomination at about
    /// the `uact` slope plus 1 640 once).
    pub denom: u64,
}

impl Entries {
    /// The entries of the escrow `state`, one for each depositor it lists; the amounts are never
    /// read.
    pub fn of(state: &AccountState) -> Self {
        let mut entries = Self::default();
        for depositor in &state.deposits {
            match depositor
                .balance
                .as_ref()
                .map(|balance| balance.denom.as_str())
            {
                Some(ACT) => entries.balance += 1,
                _ => entries.denom += 1,
            }
        }

        entries
    }

    /// `count` entries in `uact`.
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

#[cfg(test)]
mod tests {
    use aura_chain_sdk::aura::base::deposit::v1::Source;
    use aura_chain_sdk::aura::escrow::types::v1::Depositor;
    use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;

    use super::*;
    use crate::swap::AKT;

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
    fn an_entry_in_uact_or_in_another_denomination_is_of_the_kind_its_denomination_makes_it() {
        let entries = Entries::of(&state(vec![
            depositor(Source::Balance, ACT),
            depositor(Source::Balance, AKT),
            depositor(Source::Grant, ACT),
        ]));

        assert_eq!(
            entries,
            Entries {
                balance: 2,
                denom: 1
            }
        );
        assert_eq!(entries.total(), 3);
        assert_eq!(Entries::of(&AccountState::default()), Entries::default());
    }
}
