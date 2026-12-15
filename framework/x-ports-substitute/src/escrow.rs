//! The escrow account of a deployment on the substitute node, as aura-node's `x/escrow` keeps it
//! (`keeper.go`: `AccountCreate`, `AccountDeposit`, `fetchDepositsToAccount`, `accountSettle`,
//! `deductFromBalance`, `saveAccount`): a deposit is an entry of its depositor that stays until
//! the lease's payments draw it empty, oldest first, or the close pays what is left of it back to
//! that depositor. Since the escrow cut (aed68a15) a deposit merges into the entry of its
//! depositor, source and denomination, which keeps its place and height, and an account holds at
//! most [`MAX_DEPOSIT_ENTRIES`] entries beside the owner's own balance entries. The escrow has no
//! end blocker, so a lease draws only when something settles the account: a close, a withdraw or
//! the creation of a payment; a deposit into an open account merges into an entry or adds one and
//! settles nothing.
//!
//! Amounts are atoms of a `DecCoin` (18 places), as the chain keeps them. Only `uact` funds a
//! payment; an entry in another denomination is kept and refunded and pays nothing.
//!
//! A lease draws `TruncateDec(rate x blocks)`, whole `uact`, and `PaymentClose` (a provider's
//! `MsgCloseBid`) settles to its block, pays the provider and stops the draws.
//!
//! Drift from `aura-node` (each point checked in the keeper of aed68a15):
//! - one payment per account (a deployment has one lease), where the keeper keeps one for each
//!   lease of the account;
//! - the AKT fallback of an overdrawn settlement (`settleFromAktFallback`, which pays the provider
//!   from the account's `uakt` when the BME module is halted and the oracle has a price) is not
//!   modelled, so a halted module's settlement overdraws here where the chain settles;
//! - a grant entry is refunded to its granter and the grant's limit is not given back;
//! - the funds of the query count only the denominations the account took, and `transferred` is
//!   kept for `uact` only;
//! - an account the lease overdraws owes the rest as `debt` (the chain's negative `funds`), and
//!   the run-out hook, which no settlement drives, stands for the first settlement that finds the
//!   account short: the lease draws every block until the first whose draw is more than the
//!   account holds, and the debt is that draw less what the account held. The chain's debt is
//!   what the settlement that found it short drew, and grows with every block the settlement
//!   came late, which no hook knows;
//! - [`crate::market::SubstituteMarket::script_escrow_state`] stores a state (`overdrawn`,
//!   `closed`) that the chain's handlers leave only on a deployment they close, on an active
//!   one, for the guards that read it.
//!
//! Checked and not drift: `PaymentClose` refuses a payment that is closed (`ErrPaymentClosed`) and
//! settles one that is overdrawn, as [`EscrowAccount::close_payment`] does; the provider's close
//! of a lease that is not active is refused by the market before it reaches the escrow.

use aura_chain_sdk::aura::base::deposit::v1::Source;
use aura_chain_sdk::aura::escrow::types::v1::{AccountState, Balance, Depositor, State};
use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;

use crate::aura::SETTLEMENT_DENOM;
use crate::chain_node::Bank;

/// The atoms of a decimal: 18 places.
pub const ATOMS: u128 = 1_000_000_000_000_000_000;

/// `MaxDepositEntries` of the escrow keeper: the entries of an account that are not the owner's
/// deposits from its balance (a third party's, or from a grant).
pub const MAX_DEPOSIT_ENTRIES: usize = 16;

/// One deposit: who made it, where its coins came from, and what is left of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowEntry {
    pub owner: String,
    pub source: Source,
    pub denom: String,
    /// The height of the block that took it.
    pub height: u64,
    /// What is left of it, in atoms.
    pub atoms: u128,
}

impl EscrowEntry {
    /// A deposit of `amount` whole `uact` from the balance of `owner`.
    pub fn of_balance(owner: &str, amount: u128, height: u64) -> Self {
        Self::of(owner, Source::Balance, SETTLEMENT_DENOM, amount, height)
    }

    /// A deposit of `amount` whole units of `denom`, paid from `source`.
    pub fn of(owner: &str, source: Source, denom: &str, amount: u128, height: u64) -> Self {
        Self {
            owner: owner.to_owned(),
            source,
            denom: denom.to_owned(),
            height,
            atoms: amount * ATOMS,
        }
    }
}

/// What a lease draws: the provider it pays and the rate, atoms a block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Payment {
    provider: String,
    rate: u128,
    /// What the account has paid it so far and it has not withdrawn, in atoms.
    balance: u128,
}

/// `ErrPaymentClosed`: the payment of the account is not open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentClosed;

/// Why `PaymentCreate` refuses to start a lease on an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentRefused {
    /// `ErrAccountClosed`.
    AccountClosed,
    /// `ErrAccountOverdrawn`.
    AccountOverdrawn,
}

/// The state of an account as the chain's `etypes.State` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscrowState {
    Open,
    Closed,
    Overdrawn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrowAccount {
    pub owner: String,
    pub state: EscrowState,
    /// The height of the last settlement.
    pub settled_at: u64,
    pub entries: Vec<EscrowEntry>,
    /// The denominations the account has taken a deposit in, in the order it took them: the chain
    /// keeps a `funds` and a `transferred` for each, also when nothing is left in it.
    denoms: Vec<String>,
    /// What the payments have drawn, in atoms.
    pub transferred: u128,
    /// What an overdrawn settlement could not pay, in atoms.
    debt: u128,
    payment: Option<Payment>,
}

impl EscrowAccount {
    /// `AccountCreate` with the deposit of its owner.
    pub fn create(owner: &str, amount: u128, height: u64) -> Self {
        Self {
            owner: owner.to_owned(),
            state: EscrowState::Open,
            settled_at: height,
            entries: vec![EscrowEntry::of_balance(owner, amount, height)],
            denoms: vec![SETTLEMENT_DENOM.to_owned()],
            transferred: 0,
            debt: 0,
            payment: None,
        }
    }

    /// An account with no entry, as a test places a deployment with no escrow.
    pub fn empty(owner: &str, height: u64) -> Self {
        Self {
            entries: Vec::new(),
            denoms: Vec::new(),
            ..Self::create(owner, 0, height)
        }
    }

    /// What the entries in `uact` hold, in atoms (`funds` of the account).
    pub fn funds(&self) -> u128 {
        self.entries
            .iter()
            .filter(|entry| entry.denom == SETTLEMENT_DENOM)
            .map(|entry| entry.atoms)
            .sum()
    }

    /// What the entries in `uact` hold, in whole `uact`.
    pub fn whole(&self) -> u128 {
        self.funds() / ATOMS
    }

    /// Whether `entry` is one of the owner's deposits from its balance, outside the cap.
    fn is_owners_balance(&self, entry: &EscrowEntry) -> bool {
        entry.owner == self.owner && entry.source == Source::Balance
    }

    /// Whether the account has taken a deposit in `denom` (a `funds` of it exists).
    pub fn holds(&self, denom: &str) -> bool {
        self.denoms.iter().any(|held| held == denom)
    }

    /// `fetchDepositsToAccount`: the entry merges into the one of its depositor, source and
    /// denomination, or joins the others, last. A new entry that is not the owner's balance entry
    /// is refused, with the number of entries that count, when the account holds
    /// [`MAX_DEPOSIT_ENTRIES`] of them.
    pub fn deposit(&mut self, entry: EscrowEntry) -> Result<(), usize> {
        let same = self.entries.iter().position(|held| {
            held.owner == entry.owner && held.source == entry.source && held.denom == entry.denom
        });
        if same.is_none() && !self.is_owners_balance(&entry) {
            let capped = self
                .entries
                .iter()
                .filter(|held| !self.is_owners_balance(held))
                .count();
            if capped >= MAX_DEPOSIT_ENTRIES {
                return Err(capped);
            }
        }
        if !self.holds(&entry.denom) {
            self.denoms.push(entry.denom.clone());
        }
        match same {
            Some(index) => self.entries[index].atoms += entry.atoms,
            None => self.entries.push(entry),
        }

        Ok(())
    }

    /// `accountSettle`: the lease draws its rate for every block since the last settlement from
    /// the entries, oldest first. What they cannot pay makes the account overdrawn.
    pub fn settle(&mut self, height: u64) {
        if self.state != EscrowState::Open {
            return;
        }
        let delta = u128::from(height.saturating_sub(self.settled_at));
        self.settled_at = height;
        let Some(payment) = &mut self.payment else {
            return;
        };
        // `TruncateDec` of rate times blocks: the payment draws whole `uact`.
        let mut remaining = payment.rate * delta / ATOMS * ATOMS;
        for entry in self
            .entries
            .iter_mut()
            .filter(|entry| entry.denom == SETTLEMENT_DENOM)
        {
            let drawn = entry.atoms.min(remaining);
            entry.atoms -= drawn;
            remaining -= drawn;
            payment.balance += drawn;
            self.transferred += drawn;
        }
        self.entries.retain(|entry| entry.atoms > 0);
        if remaining > 0 {
            self.state = EscrowState::Overdrawn;
            self.debt = remaining;
        }
    }

    /// `PaymentCreate`: an account stored as closed is refused (`ErrAccountClosed`), then the
    /// account settles, and one the settlement overdraws, or that is stored as overdrawn already,
    /// is refused (`ErrAccountOverdrawn`) and keeps what it held; otherwise the lease draws `rate`
    /// atoms a block for `provider`.
    pub fn start_payment(
        &mut self,
        height: u64,
        provider: &str,
        rate: u128,
    ) -> Result<(), PaymentRefused> {
        if self.state == EscrowState::Closed {
            return Err(PaymentRefused::AccountClosed);
        }
        let mut settled = self.clone();
        settled.settle(height);
        if settled.state == EscrowState::Overdrawn {
            return Err(PaymentRefused::AccountOverdrawn);
        }
        settled.payment = Some(Payment {
            provider: provider.to_owned(),
            rate,
            balance: 0,
        });
        *self = settled;

        Ok(())
    }

    /// What the lease draws a block, in atoms; 0 without a lease.
    pub fn rate(&self) -> u128 {
        self.payment.as_ref().map_or(0, |payment| payment.rate)
    }

    /// `paymentWithdraw`: the provider gets what the payment holds, whole units.
    fn withdraw(&mut self, bank: &Bank<'_>) {
        if let Some(payment) = &mut self.payment {
            let whole = payment.balance / ATOMS;
            if whole > 0 {
                bank.pay(&payment.provider, SETTLEMENT_DENOM, whole);
                payment.balance -= whole * ATOMS;
            }
        }
    }

    /// `saveAccount` of a closed or overdrawn account: each entry that holds something goes back
    /// to its depositor, whole units, and the account holds no entry.
    fn refund(&mut self, bank: &Bank<'_>) {
        for entry in self.entries.drain(..) {
            let whole = entry.atoms / ATOMS;
            if whole > 0 {
                bank.pay(&entry.owner, &entry.denom, whole);
            }
        }
    }

    /// `PaymentClose`, which the provider's `MsgCloseBid` runs: the account settles to this block,
    /// the provider is paid and the payment is closed, so the lease draws nothing more. The
    /// account itself stays as it is, unless the settlement overdrew it: then its entries go back
    /// (`saveAccount` of an overdrawn account).
    pub fn close_payment(&mut self, height: u64, bank: &Bank<'_>) {
        self.settle(height);
        self.withdraw(bank);
        // A payment the settlement overdrew stays overdrawn (`PaymentClose` closes only an open
        // one), so that a later deposit into the account pays the provider what it is owed.
        if self.state == EscrowState::Overdrawn {
            self.refund(bank);
        } else {
            self.payment = None;
        }
    }

    /// `PaymentWithdraw` (a provider's `MsgWithdrawLease`): the account settles to this block and
    /// the provider is paid what the payment holds; a settlement that overdraws the account pays
    /// what it could and the entries go back (`saveAccount` of an overdrawn account). A payment
    /// that is not open, which an account stored as overdrawn or closed has, is
    /// [`PaymentClosed`] (`ErrPaymentClosed`).
    pub fn withdraw_payment(&mut self, height: u64, bank: &Bank<'_>) -> Result<(), PaymentClosed> {
        if self.state != EscrowState::Open || self.payment.is_none() {
            return Err(PaymentClosed);
        }
        self.settle(height);
        self.withdraw(bank);
        if self.state == EscrowState::Overdrawn {
            self.refund(bank);
        }

        Ok(())
    }

    /// `AccountClose`: settle, pay the provider, pay every entry back and close the account.
    pub fn close(&mut self, height: u64, bank: &Bank<'_>) {
        self.settle(height);
        self.withdraw(bank);
        self.refund(bank);
        if self.state == EscrowState::Open {
            self.state = EscrowState::Closed;
        }
    }

    /// `AccountDeposit` into an account that is overdrawn: the new entry pays the debt, the
    /// provider is paid, what is left goes back and the account closes when the debt is paid.
    pub fn settle_debt(&mut self, bank: &Bank<'_>) {
        let mut remaining = self.debt;
        for entry in self
            .entries
            .iter_mut()
            .filter(|entry| entry.denom == SETTLEMENT_DENOM)
        {
            let drawn = entry.atoms.min(remaining);
            entry.atoms -= drawn;
            remaining -= drawn;
            self.transferred += drawn;
            if let Some(payment) = &mut self.payment {
                payment.balance += drawn;
            }
        }
        self.debt = remaining;
        self.withdraw(bank);
        self.refund(bank);
        if remaining == 0 {
            self.state = EscrowState::Closed;
        }
    }

    /// The escrow ran out (a test's hook), as the first settlement that finds it short would
    /// leave it: the lease draws every block until the first whose draw, `TruncateDec` of the rate
    /// times the blocks (whole `uact`), is more than the account holds; the provider is paid all
    /// the `uact` the account held, the account is overdrawn and owes the rest of that draw
    /// (`debt`), and the entries in other denominations go back to their depositors
    /// (`saveAccount` of an overdrawn account).
    pub fn spend_all(&mut self, bank: &Bank<'_>) {
        let held = self.funds();
        self.entries.retain(|entry| entry.denom != SETTLEMENT_DENOM);
        self.debt = self.debt.max(self.least_debt(held));
        if let Some(payment) = &mut self.payment {
            payment.balance += held;
        }
        self.transferred += held;
        self.withdraw(bank);
        self.state = EscrowState::Overdrawn;
        self.refund(bank);
    }

    /// What the account owes when the lease draws every block until a draw is more than `held`
    /// atoms (a whole number of `uact`): that draw less `held`; 0 without a lease.
    fn least_debt(&self, held: u128) -> u128 {
        let rate = self.rate();
        if rate == 0 {
            return 0;
        }
        // The least number of blocks whose draw, `rate * blocks / ATOMS` whole units, is above the
        // units held.
        let over = (held / ATOMS + 1) * ATOMS;
        let blocks = over.div_ceil(rate);

        (rate * blocks / ATOMS * ATOMS).saturating_sub(held)
    }

    /// What the account holds in `denom`, in atoms, below zero by what an overdraft owes in
    /// `uact` (`deductFromBalance` subtracts the unpaid rest from `funds`).
    fn funds_of(&self, denom: &str) -> i128 {
        let held: u128 = self
            .entries
            .iter()
            .filter(|entry| entry.denom == denom)
            .map(|entry| entry.atoms)
            .sum();
        let owed = if denom == SETTLEMENT_DENOM {
            self.debt
        } else {
            0
        };

        i128::try_from(held).unwrap_or(i128::MAX) - i128::try_from(owed).unwrap_or(i128::MAX)
    }

    /// The account as `Query/Deployments` shows it.
    pub fn as_state(&self) -> AccountState {
        let decimal = |atoms: u128| atoms.to_string();

        AccountState {
            owner: self.owner.clone(),
            state: match self.state {
                EscrowState::Open => State::Open,
                EscrowState::Closed => State::Closed,
                EscrowState::Overdrawn => State::Overdrawn,
            } as i32,
            transferred: self
                .denoms
                .iter()
                .map(|denom| DecCoin {
                    denom: denom.clone(),
                    amount: if denom == SETTLEMENT_DENOM {
                        decimal(self.transferred)
                    } else {
                        "0".to_owned()
                    },
                })
                .collect(),
            settled_at: i64::try_from(self.settled_at).unwrap_or(i64::MAX),
            funds: self
                .denoms
                .iter()
                .map(|denom| Balance {
                    denom: denom.clone(),
                    amount: self.funds_of(denom).to_string(),
                })
                .collect(),
            deposits: self
                .entries
                .iter()
                .map(|entry| Depositor {
                    owner: entry.owner.clone(),
                    height: i64::try_from(entry.height).unwrap_or(i64::MAX),
                    source: entry.source as i32,
                    balance: Some(DecCoin {
                        denom: entry.denom.clone(),
                        amount: decimal(entry.atoms),
                    }),
                })
                .collect(),
        }
    }
}
