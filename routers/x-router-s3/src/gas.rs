//! The gas `mb` assumes for each transaction it signs, and the one bound the command checks a
//! simulation against: a function of the step, the path the transaction takes, the number of
//! replicas and the market's `OrderMaxBids`. The plan's transaction list, its fee check, its
//! block-gas check and the command's simulation bound all call [`Step::expected_gas`]; nothing
//! else holds a number of gas.

use serde::Serialize;
use utoipa::ToSchema;

use crate::escrow::Entries;

/// What an entry of each kind adds to the gas of a step, on both paths.
#[derive(Debug, Clone, Copy)]
pub struct EntrySlopes {
    /// An entry paid from a balance in `uact`.
    pub balance: u64,
    /// An entry paid from a balance in `uakt`: the slope of another denomination, which bounds the
    /// shared denomination too.
    pub denom: u64,
}

impl EntrySlopes {
    /// The gas of `entries` beyond the first `measured` ones, which the step's base holds as
    /// entries from a balance: the sum of their slopes less that of `measured` balance entries.
    fn beyond(&self, entries: &Entries, measured: u64) -> u64 {
        let all = entries
            .balance
            .saturating_mul(self.balance)
            .saturating_add(entries.denom.saturating_mul(self.denom));

        all.saturating_sub(measured.min(entries.total()).saturating_mul(self.balance))
    }
}

/// How the transaction reaches the chain, which the chain measured apart: a message inside a
/// `MsgExec` costs more than the same message sent by the key that signs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// The acting key signs the message itself: the organization's active key for
    /// `MsgHostingExec`, the active key of the bucket's identity for `MsgUpdateBucket`.
    Direct,
    /// The message goes inside the `MsgExec` of the acting key: a grantee's, or the delegated
    /// key's, which the chain port wraps (decision X-29).
    Exec,
}

/// A transaction of `mb` whose gas the plan assumes, because it comes after the swap and the
/// create, and which the command simulates before it signs (`create_gas_over_expected`,
/// `replicas_gas_over_expected`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// One `MsgHostingExec` with the `MsgCreateBucket`, after a swap or a missing grant.
    CreateBucket,
    /// One `MsgHostingExec` for the deployments of all the replicas: its gas follows their
    /// number, not the bids.
    CreateDeployments,
    /// One `MsgHostingExec` for the lease of one replica: it closes every losing open bid of the
    /// order and refunds its deposit.
    CreateLease,
    /// One `MsgHostingExec` for the close of the deployment of one replica that got no bid: it
    /// closes every open bid of the order and refunds its deposit.
    CloseDeployment,
    /// One `MsgHostingExec` for the close of the paused deployment of a place, which the
    /// provider's close of its lease left: the gas of [`Self::CloseDeployment`].
    ClosePausedDeployment,
    /// One `MsgHostingExec` for the declaration of every replica that has a lease and no replica
    /// yet: its gas follows their number.
    DeclareReplicas,
    /// One `MsgUpdateBucket` with the primary, a plain transaction of the active key of the
    /// bucket's identity, sent by it or by a key it granted the message (XS-41): its gas follows
    /// the number of replicas by a little.
    UpdateBucket,
}

/// The gas the chain measured for the steps, on the heaviest state `mb` can meet, on the whole
/// application, and what `x` assumes: aura-node aa207169 (`replicaGasLimits` and
/// `bucketGasLimits` in `app/`). The state: the bucket's identity in the space with its own
/// active key, a label and a bucket name of 32 characters, an organization's name of 30, X25519
/// keys on both identities, `x`'s `dseq` rule, groups priced at `MOST_PER_BLOCK`, bids with
/// aura-provider's resources offer. Each constant is at least 1.5 times every measured point
/// (simulated gas; the gas a block delivers is 1 974 lower, 1 752 for the create through
/// `MsgExec`). `n` is the number of replicas, at most 8, and `k` is `OrderMaxBids`.
///
/// | Step | direct | through `MsgExec` |
/// |---|---|---|
/// | create | 112 244 | 164 411 |
/// | deployments, 32 TiB, n = 1 / 2 / 8 | 175 124 / 284 824 / 943 042 | 262 597 / 388 949 / 1 147 079 |
/// | lease, losing bids 0 / 1 / 19 | 219 993 / 296 711 / 1 666 115 | 1 704 984 at 19 |
/// | close, open bids 0 / 1 / 20 | 162 484 / 240 562 / 1 712 452 | 1 751 324 at 20 |
/// | declarations, n = 1 / 2 / 8 | 124 744 / 194 323 / 627 811 | 163 682 / 250 051 / 784 312 |
/// | primary, LEARNING, n = 1 / 2 / 8 | 78 059 / 78 803 / 83 267 | 94 664 / 95 408 / 99 872 |
/// | primary, VOTING, n = 1 / 2 / 8 | 82 130 / 82 880 / 87 380 | 98 735 / 99 485 / 103 985 |
///
/// For `MsgExec` the chain measured the create and steps 1 to 4 under a `HostingExecAuthorization`
/// with every type of ID-74, an expiring grant, a budget subject on the heaviest BU-47 path and
/// a fee allowance; the primary under a `GenericAuthorization` from the bucket identity's active
/// key and its allowance.
///
/// | Step | direct | through `MsgExec` |
/// |---|---|---|
/// | create | 170 000 | 247 000 |
/// | deployments | 100 000 + 165 000 n | 206 000 + 190 000 n |
/// | lease | 335 000 + 115 100 (k - 1) | 395 000 + 115 100 (k - 1) |
/// | close | 250 000 + 117 200 k | 310 000 + 117 200 k |
/// | declarations | 80 000 + 108 000 n | 115 000 + 133 000 n |
/// | primary | 123 000 + 1 125 n | 148 000 + 1 125 n |
mod measured {
    pub const CREATE: (u64, u64) = (170_000, 247_000);
    pub const DEPLOYMENTS_BASE: (u64, u64) = (100_000, 206_000);
    pub const PER_DEPLOYMENT: (u64, u64) = (165_000, 190_000);
    pub const LEASE_BASE: (u64, u64) = (335_000, 395_000);
    pub const PER_LOSING_BID: (u64, u64) = (115_100, 115_100);
    pub const CLOSE_BASE: (u64, u64) = (250_000, 310_000);
    pub const PER_OPEN_BID: (u64, u64) = (117_200, 117_200);
    pub const DECLARE_BASE: (u64, u64) = (80_000, 115_000);
    pub const PER_DECLARATION: (u64, u64) = (108_000, 133_000);
    pub const PRIMARY_BASE: (u64, u64) = (123_000, 148_000);
    pub const PER_REPLICA_IN_PRIMARY: (u64, u64) = (1_125, 1_125);
}

/// The bounds of the steps of `rb`, `bucket update` and `bucket suspend`, from the limits the chain
/// measured: aura-node aed68a15 (`teardownGasLimits` in `app/xs3_bucket_teardown_gas_test.go`) and,
/// for `MsgSuspendReplica`, aura-node 6e3025cc (`app/xs3_replica_steps_gas_test.go`, step 6), each
/// row on the heaviest state the command can meet (the bucket with 32 replica records, the largest
/// settings and a primary, the escrows topped up, a delegated key's first transaction). The chain's
/// limit of a row is 1.5 times the heaviest gas measured in it, so each constant below is at least
/// that limit in every row of its step and path (`(direct, through MsgExec)`, as above).
///
/// | Step | n | direct | through `MsgExec` |
/// |---|---|---|---|
/// | `MsgUpdateBucket`, largest settings, `min_copies` 1 to 2 | 1 / 2 / 8 | 3 370 000 / 3 370 000 / 3 360 000 | 3 410 000 at each |
/// | `MsgSuspendReplica`, the manager suspends the leader | 1 | 2 650 000 | 2 670 000 |
/// | `MsgDeleteBucket`, VOTING replicas, a leader | 1 / 2 / 8 | 2 660 000 / 2 700 000 / 2 940 000 | 2 710 000 / 2 750 000 / 2 990 000 |
/// | `MsgDeleteBucket`, LEARNING replicas, term 0 | 1 / 2 / 8 | 2 640 000 / 2 690 000 / 2 950 000 | 2 690 000 / 2 730 000 / 3 000 000 |
/// | `MsgCloseDeployment` of n deployments | 1 / 2 / 8 / 16 | 750 000 / 1 410 000 / 5 350 000 / 10 630 000 | 820 000 / 1 510 000 / 5 610 000 / 11 080 000 |
///
/// The row of `MsgSuspendReplica`, the manager suspending the leader, was measured with a leader,
/// the largest settings and 32 replicas loaded: 1 713 355 gas directly and 1 714 838 through
/// `MsgExec` (a `GenericAuthorization`), 1.76M and 1.78M simulated, and hardly dependent on the
/// number of replicas. The chain's limits of the row (`replicaGasLimits`, by `gasLimitOf`: 1.5
/// times the simulated gas, rounded up to 10 000) are 2 650 000 and 2 670 000, and so the bounds
/// of `x`. Only the manager signer was measured, the one signer `x` sends.
///
/// The close is measured with 31 to 24 RETAINED replicas beside the active ones, and 16 closes
/// (8 active, 8 RETAINED) are the most one `MsgHostingExec` carries (`MaxHostingMsgs`). Its gas
/// follows the number of closes by about 660 000 each directly and 690 000 through `MsgExec`.
///
/// The cut's two rows that close 16 deployments with full escrows (an owner entry in `uakt` and 16
/// grant entries in each) are not covered by the bound, on purpose: it is 17 634 000 directly and
/// 18 154 000 through `MsgExec` for them, under the chain's limits of those rows. The grant
/// entries of the owner's own grant deposits (K-59) come from a deposit with the source grant
/// that the owner chooses, and the simulation of every batch of closes, which `rb` runs before the
/// deletion, refuses the batch that goes over its bound before anything is signed. The rows of one
/// close with 7 or 16 grant entries, and the worst one, are covered (see the tests).
mod measured_teardown {
    use super::EntrySlopes;

    /// The entries each escrow held in the rows above: the deployment's own deposit, into which
    /// the payer's top-up merges since the escrow cut (aura-node aed68a15). A close of an escrow
    /// with fewer is no cheaper here, one with more costs [`PER_ENTRY_CLOSED`] each.
    pub const ENTRIES_MEASURED: u64 = 1;
    pub const UPDATE_SETTINGS: (u64, u64) = (3_370_000, 3_410_000);
    /// The chain's limit of the row of `MsgSuspendReplica` (`replicaGasLimits`: 1.5 times the
    /// simulated gas, rounded up to 10 000): the plan's bound is that limit.
    pub const SUSPEND_REPLICA: (u64, u64) = (2_650_000, 2_670_000);
    pub const DELETE_BASE: (u64, u64) = (2_620_000, 2_670_000);
    pub const PER_REPLICA_LEAVING: (u64, u64) = (45_000, 45_000);
    pub const CLOSE_DEPLOYMENTS_BASE: (u64, u64) = (90_000, 130_000);
    pub const PER_DEPLOYMENT_CLOSED: (u64, u64) = (660_000, 690_000);
    /// What each entry of an escrow adds to its close, by kind, as the chain measured it
    /// (aura-node 4fd23651, `fundGasLimits`, simulated gas per entry: 16 680 from a balance in
    /// `uact`, 22 180 in a denomination other than `uact`, the upper bound with a new denomination
    /// each, which bounds `uakt`) times the margin of 1.5, rounded up; aed68a15's probe rows hold:
    /// the close of one deployment is 450 000 with its own entry, 630 000 with 7 entries of third
    /// parties and 850 000 with 16. An escrow holds at most the owner's 2 entries and 16 others
    /// (the escrow cut), so the bound of a close is finite; an entry of the owner's own grant
    /// costs more than its slope (K-59), and the simulation of the close before the deletion
    /// refuses a close over its bound. The delegated path adds no slope. An entry beyond
    /// [`ENTRIES_MEASURED`] costs its kind's slope.
    pub const PER_ENTRY_CLOSED: EntrySlopes = EntrySlopes {
        balance: 25_200,
        denom: 33_300,
    };
}

/// The bounds of the deposits of `bucket fund` and of the top-ups of `mb`, from the limits the
/// chain measured: aura-node aed68a15 (`fundGasLimits` in `app/xs3_bucket_fund_gas_test.go`),
/// `MsgHostingExec` with `MsgAccountDeposit` into `n` escrows of replicas whose leases pay at the
/// maximum price, the first replica declared. The chain's limit is 1.5 times the heaviest gas
/// measured in the row. An escrow holds its own deposit, or beside it the entries of 16 third
/// parties from their balances (`MaxDepositEntries`, the most it takes); the limits grow by about
/// 4 900 an entry for each escrow.
///
/// | n | direct, 1 entry | direct, 17 | through `MsgExec`, 1 | through `MsgExec`, 17 |
/// |---|---|---|---|---|
/// | 1 | 150 000 | 220 000 | 300 000 | 370 000 |
/// | 2 | 210 000 | 360 000 | 390 000 | 540 000 |
/// | 8 | 590 000 | 1 210 000 | 920 000 | 1 540 000 |
/// | 16 | 1 090 000 | 2 340 000 | 1 620 000 | 2 870 000 |
///
/// One more row, n = 1 directly with 7 other entries: 180 000. The swap of AKT to ACT before them,
/// `MsgHostingExec{MsgMintACT}` of the active key (BU-30), has the limit 140 000 and no other
/// path.
mod measured_funding {
    use super::EntrySlopes;

    pub const DEPOSIT_BASE: (u64, u64) = (80_000, 210_000);
    pub const PER_ESCROW_DEPOSITED: (u64, u64) = (70_000, 90_000);
    /// What each entry of an escrow beyond the first adds to a deposit into it, by kind
    /// (aura-node 4fd23651, simulated gas per entry: 2 970 from a balance in `uact`, 10 990 in a
    /// denomination other than `uact`, the upper bound with a new denomination each, which bounds
    /// `uakt`) times the margin of 1.5; the `uact` slope is raised to 4 900 for aed68a15's rows
    /// through `MsgExec`, whose limits grow by up to 4 883 an entry in each escrow (n = 16, 16
    /// entries), so that every row of `fundGasLimits` with entries from a balance is under its
    /// bound on both paths.
    pub const PER_ENTRY_DEPOSITED: EntrySlopes = EntrySlopes {
        balance: 4_900,
        denom: 16_500,
    };
    pub const MINT_ACT: u64 = 140_000;
}

/// The most messages one `MsgHostingExec` carries (identity `MaxHostingMsgs`): `rb` closes the
/// deployments of a bucket in batches of at most this many.
pub const MAX_HOSTING_MESSAGES: usize = 16;

/// A transaction of `rb` or `bucket update` whose gas the plan assumes and the command checks by a
/// simulation before it signs, as for [`Step`]. The bounds are the chain's (see
/// [`measured_teardown`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3ManagerStep)]
#[serde(rename_all = "snake_case")]
pub enum ManagerStep {
    /// One `MsgUpdateBucket` of `bucket update`, which replaces the whole set of settings: its gas
    /// follows the bytes it stores, so the bound is the heaviest settings.
    UpdateSettings,
    /// One `MsgSuspendReplica` of `bucket suspend`, which sets a voting replica back to learning:
    /// its gas does not follow the number of replicas, so the bound is the measured heaviest.
    SuspendReplica,
    /// One `MsgDeleteBucket` of `rb`: every active replica leaves (XS-7), and a bucket with no
    /// replica of data is destroyed at once. Its gas follows the number of replicas.
    DeleteBucket,
    /// One `MsgHostingExec` of `rb` that closes the deployments of a batch of at most
    /// [`MAX_HOSTING_MESSAGES`]: each closes its lease and bid, returns its escrow and, through
    /// the hook of the lease, moves its replica out of the bucket. Its gas follows the number of
    /// deployments in the batch.
    CloseDeployments,
    /// One `MsgHostingExec` of `bucket fund` or `mb` with `MsgAccountDeposit` into the escrows of
    /// a batch of at most [`MAX_HOSTING_MESSAGES`] replicas' deployments. Its gas follows the
    /// number of escrows and the entries each holds.
    DepositEscrows,
    /// One `MsgHostingExec{MsgMintACT}` of the organization's active key, which swaps AKT for ACT
    /// before the deposits of `mb` and `bucket fund`: the bound is the chain's limit of that row
    /// ([`MINT_ACT_GAS`]), on the only path there is.
    MintAct,
}

/// The gas of the swap of AKT to ACT that `mb --prepay` and `bucket fund` send before their
/// deposits: `MsgHostingExec{MsgMintACT}` of the organization's active key, which is the only
/// path (BU-30). The chain's limit of the row, aura-node 28f7d023.
pub const MINT_ACT_GAS: u64 = measured_funding::MINT_ACT;

impl ManagerStep {
    /// What the step does, for a message.
    pub fn text(self) -> &'static str {
        match self {
            Self::UpdateSettings => "updating the settings of the bucket",
            Self::SuspendReplica => "suspending the replica",
            Self::DeleteBucket => "deleting the bucket",
            Self::CloseDeployments => "closing the deployments of the replicas",
            Self::DepositEscrows => "depositing into the escrows of the replicas",
            Self::MintAct => "swapping AKT for ACT",
        }
    }

    /// The gas the plan assumes for the step by `path`: for `count` replicas in the bucket for
    /// the deletion, and for `count` escrows in the batch for the close and the deposit, each
    /// holding the entries the chain measured. An update's gas does not grow with the replicas by
    /// more than the chain's limit already allows. A batch of escrows whose entries are known
    /// takes [`Self::expected_gas_over`] instead.
    pub fn expected_gas(self, path: Path, count: u64) -> u64 {
        use measured_funding::{DEPOSIT_BASE, PER_ESCROW_DEPOSITED};
        use measured_teardown::*;

        let (base, each) = match self {
            Self::UpdateSettings => (UPDATE_SETTINGS, (0, 0)),
            Self::SuspendReplica => (SUSPEND_REPLICA, (0, 0)),
            Self::DeleteBucket => (DELETE_BASE, PER_REPLICA_LEAVING),
            Self::CloseDeployments => (CLOSE_DEPLOYMENTS_BASE, PER_DEPLOYMENT_CLOSED),
            Self::DepositEscrows => (DEPOSIT_BASE, PER_ESCROW_DEPOSITED),
            Self::MintAct => ((MINT_ACT_GAS, MINT_ACT_GAS), (0, 0)),
        };
        let pick = |(direct, exec): (u64, u64)| match path {
            Path::Direct => direct,
            Path::Exec => exec,
        };

        pick(base) + pick(each) * count
    }

    /// The gas the plan assumes for a close or a deposit into `escrows`, each as many entries as
    /// it holds: [`Self::expected_gas`] for that many escrows as the chain measured them, and for
    /// each entry beyond what it measured the slope of the step (see [`measured_teardown`] and
    /// [`measured_funding`]). A step that does not touch escrows has the gas of
    /// [`Self::expected_gas`] for the number of them.
    pub fn expected_gas_over(self, path: Path, escrows: &[Entries]) -> u64 {
        use measured_funding::PER_ENTRY_DEPOSITED;
        use measured_teardown::{ENTRIES_MEASURED, PER_ENTRY_CLOSED};

        let count = u64::try_from(escrows.len()).unwrap_or(u64::MAX);
        let (measured, slope) = match self {
            Self::CloseDeployments => (ENTRIES_MEASURED, PER_ENTRY_CLOSED),
            Self::DepositEscrows => (1, PER_ENTRY_DEPOSITED),
            Self::UpdateSettings | Self::SuspendReplica | Self::DeleteBucket | Self::MintAct => {
                return self.expected_gas(path, count);
            }
        };
        let beyond: u64 = escrows
            .iter()
            .map(|entries| slope.beyond(entries, measured))
            .sum();
        self.expected_gas(path, count).saturating_add(beyond)
    }
}

/// Packs `items`, each with the entries of its escrow, into the batches of `MsgHostingExec` that
/// `step` (a close or a deposit) is sent in: at most [`MAX_HOSTING_MESSAGES`] each and, when the
/// block has a gas limit, no more than the bound of the entries of its escrows takes of it (an
/// escrow a stranger dusted may need a transaction of its own; a lone escrow over the limit stays
/// alone, and the check of the plan refuses it). Each batch comes with its bound.
pub fn batches<T>(
    step: ManagerStep,
    path: Path,
    items: Vec<(T, Entries)>,
    block_limit: Option<u64>,
) -> Vec<(u64, Vec<T>)> {
    let mut packed: Vec<(u64, Vec<T>)> = Vec::new();
    let mut batch: Vec<(T, Entries)> = Vec::new();
    let mut close = |batch: &mut Vec<(T, Entries)>| {
        let entries: Vec<Entries> = batch.iter().map(|(_, entries)| *entries).collect();
        let bound = step.expected_gas_over(path, &entries);
        packed.push((bound, batch.drain(..).map(|(item, _)| item).collect()));
    };
    for (item, entries) in items {
        let mut with: Vec<Entries> = batch.iter().map(|(_, entries)| *entries).collect();
        with.push(entries);
        let fits = batch.len() < MAX_HOSTING_MESSAGES
            && block_limit.is_none_or(|limit| step.expected_gas_over(path, &with) <= limit);
        if !fits && !batch.is_empty() {
            close(&mut batch);
        }
        batch.push((item, entries));
    }
    if !batch.is_empty() {
        close(&mut batch);
    }

    packed
}

impl Step {
    /// What the step does, for a message.
    pub fn text(self) -> &'static str {
        match self {
            Self::CreateBucket => "creating the bucket",
            Self::CreateDeployments => "creating the deployments",
            Self::CreateLease => "creating a lease",
            Self::CloseDeployment => "closing the deployment of a replica without a bid",
            Self::ClosePausedDeployment => "closing the paused deployment of a place",
            Self::DeclareReplicas => "declaring the replicas",
            Self::UpdateBucket => "setting the primary of the bucket",
        }
    }

    /// The gas the plan assumes for the step by `path`, for `replicas` replicas and the market's
    /// `OrderMaxBids`. An order takes at most `order_max_bids` bids (aura-node 78a30611 refuses a
    /// bid when the order has that many already): a lease has the winner and at most
    /// `order_max_bids - 1` losing bids to close, a close up to `order_max_bids` open ones.
    pub fn expected_gas(self, path: Path, replicas: u64, order_max_bids: u64) -> u64 {
        use measured::*;

        let pick = |(direct, exec): (u64, u64)| match path {
            Path::Direct => direct,
            Path::Exec => exec,
        };
        let (base, each, count) = match self {
            Self::CreateBucket => (CREATE, (0, 0), 0),
            Self::CreateDeployments => (DEPLOYMENTS_BASE, PER_DEPLOYMENT, replicas),
            Self::CreateLease => (LEASE_BASE, PER_LOSING_BID, order_max_bids.saturating_sub(1)),
            Self::CloseDeployment | Self::ClosePausedDeployment => {
                (CLOSE_BASE, PER_OPEN_BID, order_max_bids)
            }
            Self::DeclareReplicas => (DECLARE_BASE, PER_DECLARATION, replicas),
            Self::UpdateBucket => (PRIMARY_BASE, PER_REPLICA_IN_PRIMARY, replicas),
        };

        pick(base) + pick(each) * count
    }

    /// [`Self::expected_gas`] for the close of a deployment whose escrow holds `entries`: the
    /// measured close holds the owner's one entry, and each entry beyond it costs its slope. The
    /// other steps do not touch an escrow, and have the gas of [`Self::expected_gas`].
    pub fn expected_gas_over(
        self,
        path: Path,
        replicas: u64,
        order_max_bids: u64,
        entries: &Entries,
    ) -> u64 {
        use measured_teardown::{ENTRIES_MEASURED, PER_ENTRY_CLOSED};

        let beyond = match self {
            Self::CloseDeployment | Self::ClosePausedDeployment => {
                PER_ENTRY_CLOSED.beyond(entries, ENTRIES_MEASURED)
            }
            _ => 0,
        };

        self.expected_gas(path, replicas, order_max_bids)
            .saturating_add(beyond)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deposits_and_closes_are_packed_by_sixteen_and_by_the_gas_of_the_block() {
        let escrows = |count: usize| vec![(0_u8, Entries::plain(1)); count];
        let sizes = |packed: &[(u64, Vec<u8>)]| -> Vec<usize> {
            packed.iter().map(|(_, items)| items.len()).collect()
        };

        let whole = batches(ManagerStep::DepositEscrows, Path::Direct, escrows(40), None);
        assert_eq!(sizes(&whole), [16, 16, 8]);
        for (bound, items) in &whole {
            assert_eq!(
                *bound,
                ManagerStep::DepositEscrows.expected_gas(Path::Direct, items.len() as u64)
            );
        }
        // Exactly the bound of three escrows is a batch of three; one gas less is two and one.
        let three = ManagerStep::DepositEscrows.expected_gas(Path::Direct, 3);
        let at = batches(
            ManagerStep::DepositEscrows,
            Path::Direct,
            escrows(3),
            Some(three),
        );
        let under = batches(
            ManagerStep::DepositEscrows,
            Path::Direct,
            escrows(3),
            Some(three - 1),
        );
        assert_eq!((sizes(&at), sizes(&under)), (vec![3], vec![2, 1]));
        // An escrow over the block's limit alone stays alone.
        let alone = batches(
            ManagerStep::DepositEscrows,
            Path::Direct,
            escrows(2),
            Some(1),
        );
        assert_eq!(sizes(&alone), [1, 1]);
        assert!(batches(ManagerStep::DepositEscrows, Path::Direct, escrows(0), None).is_empty());
    }

    #[test]
    fn the_swap_is_bound_by_the_chains_limit_whatever_the_path() {
        for path in [Path::Direct, Path::Exec] {
            assert_eq!(ManagerStep::MintAct.expected_gas(path, 0), 140_000);
            assert_eq!(ManagerStep::MintAct.expected_gas_over(path, &[]), 140_000);
        }
    }

    /// Every row the chain measured (aura-node aa207169): `(step, path, replicas, order_max_bids,
    /// simulated gas)`. The leases and the closes were measured at `order_max_bids - 1` losing
    /// and `order_max_bids` open bids, so a row of 19 losing bids is `k = 20`.
    const ROWS: &[(Step, Path, u64, u64, u64)] = &[
        (Step::CreateBucket, Path::Direct, 2, 20, 112_244),
        (Step::CreateBucket, Path::Exec, 2, 20, 164_411),
        (Step::CreateDeployments, Path::Direct, 1, 20, 175_124),
        (Step::CreateDeployments, Path::Direct, 2, 20, 284_824),
        (Step::CreateDeployments, Path::Direct, 8, 20, 943_042),
        (Step::CreateDeployments, Path::Exec, 1, 20, 262_597),
        (Step::CreateDeployments, Path::Exec, 2, 20, 388_949),
        (Step::CreateDeployments, Path::Exec, 8, 20, 1_147_079),
        (Step::CreateLease, Path::Direct, 2, 1, 219_993),
        (Step::CreateLease, Path::Direct, 2, 2, 296_711),
        (Step::CreateLease, Path::Direct, 2, 20, 1_666_115),
        (Step::CreateLease, Path::Exec, 2, 20, 1_704_984),
        (Step::CloseDeployment, Path::Direct, 2, 0, 162_484),
        (Step::CloseDeployment, Path::Direct, 2, 1, 240_562),
        (Step::CloseDeployment, Path::Direct, 2, 20, 1_712_452),
        (Step::CloseDeployment, Path::Exec, 2, 20, 1_751_324),
        (Step::DeclareReplicas, Path::Direct, 1, 20, 124_744),
        (Step::DeclareReplicas, Path::Direct, 2, 20, 194_323),
        (Step::DeclareReplicas, Path::Direct, 8, 20, 627_811),
        (Step::DeclareReplicas, Path::Exec, 1, 20, 163_682),
        (Step::DeclareReplicas, Path::Exec, 2, 20, 250_051),
        (Step::DeclareReplicas, Path::Exec, 8, 20, 784_312),
        // The primary, replicas LEARNING.
        (Step::UpdateBucket, Path::Direct, 1, 20, 78_059),
        (Step::UpdateBucket, Path::Direct, 2, 20, 78_803),
        (Step::UpdateBucket, Path::Direct, 8, 20, 83_267),
        (Step::UpdateBucket, Path::Exec, 1, 20, 94_664),
        (Step::UpdateBucket, Path::Exec, 2, 20, 95_408),
        (Step::UpdateBucket, Path::Exec, 8, 20, 99_872),
        // The primary, replicas VOTING.
        (Step::UpdateBucket, Path::Direct, 1, 20, 82_130),
        (Step::UpdateBucket, Path::Direct, 2, 20, 82_880),
        (Step::UpdateBucket, Path::Direct, 8, 20, 87_380),
        (Step::UpdateBucket, Path::Exec, 1, 20, 98_735),
        (Step::UpdateBucket, Path::Exec, 2, 20, 99_485),
        (Step::UpdateBucket, Path::Exec, 8, 20, 103_985),
    ];

    #[test]
    fn every_bound_is_at_least_one_and_a_half_times_every_measured_row() {
        let under: Vec<String> = ROWS
            .iter()
            .filter_map(|&(step, path, replicas, order_max_bids, measured)| {
                let bound = step.expected_gas(path, replicas, order_max_bids);

                (bound * 2 < measured * 3).then(|| {
                    format!(
                        "{step:?} by {path:?}, n = {replicas}, k = {order_max_bids}: {bound} is \
                         under 1.5 times the measured {measured}"
                    )
                })
            })
            .collect();

        assert!(
            under.is_empty(),
            "{} rows:\n{}",
            under.len(),
            under.join("\n")
        );
    }

    /// Every row of `teardownGasLimits` (aura-node aed68a15): `(step, path, count, limit)`. The
    /// chain's limit is 1.5 times its heaviest measured gas, so a bound under it is under what
    /// the chain measured with its margin.
    const TEARDOWN_ROWS: &[(ManagerStep, Path, u64, u64)] = &[
        (ManagerStep::UpdateSettings, Path::Direct, 1, 3_370_000),
        (ManagerStep::UpdateSettings, Path::Direct, 2, 3_370_000),
        (ManagerStep::UpdateSettings, Path::Direct, 8, 3_360_000),
        (ManagerStep::UpdateSettings, Path::Exec, 1, 3_410_000),
        (ManagerStep::UpdateSettings, Path::Exec, 2, 3_410_000),
        (ManagerStep::UpdateSettings, Path::Exec, 8, 3_410_000),
        // The deletion of a bucket with a leader, VOTING replicas.
        (ManagerStep::DeleteBucket, Path::Direct, 1, 2_660_000),
        (ManagerStep::DeleteBucket, Path::Direct, 2, 2_700_000),
        (ManagerStep::DeleteBucket, Path::Direct, 8, 2_940_000),
        (ManagerStep::DeleteBucket, Path::Exec, 1, 2_710_000),
        (ManagerStep::DeleteBucket, Path::Exec, 2, 2_750_000),
        (ManagerStep::DeleteBucket, Path::Exec, 8, 2_990_000),
        // The deletion of a bucket without a leader, LEARNING replicas.
        (ManagerStep::DeleteBucket, Path::Direct, 1, 2_640_000),
        (ManagerStep::DeleteBucket, Path::Direct, 2, 2_690_000),
        (ManagerStep::DeleteBucket, Path::Direct, 8, 2_950_000),
        (ManagerStep::DeleteBucket, Path::Exec, 1, 2_690_000),
        (ManagerStep::DeleteBucket, Path::Exec, 2, 2_730_000),
        (ManagerStep::DeleteBucket, Path::Exec, 8, 3_000_000),
        // The close of the deployments after the deletion, 16 being 8 active and 8 RETAINED.
        (ManagerStep::CloseDeployments, Path::Direct, 1, 750_000),
        (ManagerStep::CloseDeployments, Path::Direct, 2, 1_410_000),
        (ManagerStep::CloseDeployments, Path::Direct, 8, 5_350_000),
        (ManagerStep::CloseDeployments, Path::Direct, 16, 10_630_000),
        (ManagerStep::CloseDeployments, Path::Exec, 1, 820_000),
        (ManagerStep::CloseDeployments, Path::Exec, 2, 1_510_000),
        (ManagerStep::CloseDeployments, Path::Exec, 8, 5_610_000),
        (ManagerStep::CloseDeployments, Path::Exec, 16, 11_080_000),
    ];

    #[test]
    fn every_bound_of_a_manager_step_is_at_least_the_chains_limit_of_every_row() {
        let under: Vec<String> = TEARDOWN_ROWS
            .iter()
            .filter_map(|&(step, path, count, limit)| {
                let bound = step.expected_gas(path, count);

                (bound < limit).then(|| {
                    format!(
                        "{step:?} by {path:?}, count {count}: {bound} is under the chain's \
                         limit {limit}"
                    )
                })
            })
            .collect();

        assert!(
            under.is_empty(),
            "{} rows:\n{}",
            under.len(),
            under.join("\n")
        );
    }

    /// Every row of `fundGasLimits` (aura-node aed68a15) but three: `(step, path, escrows,
    /// entries of each, limit)`. The escrow holds its own deposit and the others the row names; a
    /// close is the probe of one deployment. Left out are the swap's row, which is
    /// `MINT_ACT_GAS`, and the two deposits from grants (180 000 with 7 grant entries, 220 000
    /// with 16), whose entries the plan counts as balance entries, so that the balance rows of
    /// the same entries cover them. The other rows of entries from grants are here, counted as
    /// entries of their denomination: an entry of the owner's own grant has no slope of its own
    /// (K-59), and the simulation before the deletion refuses the close that goes over its
    /// bound.
    fn rows() -> Vec<(ManagerStep, Path, u64, Entries, u64)> {
        use ManagerStep::{CloseDeployments as Close, DepositEscrows as Deposit};
        let own = |others: Entries| Entries {
            balance: 1 + others.balance,
            ..others
        };
        let balance = |others| own(Entries::plain(others));
        let mut rows = Vec::new();
        for (path, limits) in [
            (
                Path::Direct,
                [
                    150_000, 210_000, 590_000, 1_090_000, 220_000, 360_000, 1_210_000, 2_340_000,
                ],
            ),
            (
                Path::Exec,
                [
                    300_000, 390_000, 920_000, 1_620_000, 370_000, 540_000, 1_540_000, 2_870_000,
                ],
            ),
        ] {
            for (index, limit) in limits.into_iter().enumerate() {
                let escrows = [1, 2, 8, 16][index % 4];
                let entries = if index < 4 { balance(0) } else { balance(16) };
                rows.push((Deposit, path, escrows, entries, limit));
            }
        }
        // The rows of entries from grants to the owner (the cut's `fundGasLimits`), which the plan
        // counts as entries of their denomination; the worst row is the owner's deposit, an owner
        // entry in `uakt` and 16 grant entries.
        let worst = Entries {
            balance: 17,
            denom: 1,
        };
        rows.extend([
            (Deposit, Path::Direct, 1, balance(7), 180_000),
            (Close, Path::Direct, 1, balance(0), 450_000),
            (Close, Path::Direct, 1, balance(7), 630_000),
            (Close, Path::Direct, 1, balance(16), 850_000),
            (Close, Path::Direct, 1, balance(7), 760_000),
            (Close, Path::Direct, 1, balance(16), 1_150_000),
            (Deposit, Path::Direct, 1, worst, 230_000),
            (Close, Path::Direct, 1, worst, 1_170_000),
        ]);

        rows
    }

    #[test]
    fn every_bound_over_escrows_is_at_least_the_chains_limit_of_every_row_with_its_entries() {
        let rows = rows();
        assert_eq!(
            rows.len(),
            24,
            "the 27 rows of `fundGasLimits`, less the swap's and the two deposits from grants \
             (180 000 with 7 grant entries, 220 000 with 16)"
        );
        let under: Vec<String> = rows
            .iter()
            .filter_map(|&(step, path, escrows, entries, limit)| {
                let held = vec![entries; usize::try_from(escrows).unwrap()];
                let bound = step.expected_gas_over(path, &held);

                (bound < limit).then(|| {
                    format!(
                        "{step:?} by {path:?}, {escrows} escrows of {entries:?}: {bound} is \
                         under the chain's limit {limit}"
                    )
                })
            })
            .collect();

        assert!(
            under.is_empty(),
            "{} rows:\n{}",
            under.len(),
            under.join("\n")
        );
    }

    #[test]
    fn an_escrow_with_the_entries_the_chain_measured_or_fewer_has_the_measured_bound() {
        // The close and the deposit were measured with 1 entry in each escrow.
        for (step, measured) in [
            (ManagerStep::CloseDeployments, 1),
            (ManagerStep::DepositEscrows, 1),
        ] {
            for entries in 0..=measured {
                assert_eq!(
                    step.expected_gas_over(Path::Exec, &[Entries::plain(entries); 3]),
                    step.expected_gas(Path::Exec, 3),
                    "{step:?} with {entries} entries"
                );
            }
        }
    }

    #[test]
    fn each_entry_beyond_the_measured_ones_adds_its_slope_to_its_own_escrow() {
        let close = |escrows: &[Entries]| {
            ManagerStep::CloseDeployments.expected_gas_over(Path::Direct, escrows)
        };
        let deposit = |escrows: &[Entries]| {
            ManagerStep::DepositEscrows.expected_gas_over(Path::Direct, escrows)
        };
        let two = [Entries::plain(2), Entries::plain(2)];
        let dusted = [Entries::plain(12), Entries::plain(2)];

        assert_eq!(close(&dusted) - close(&two), 10 * 25_200);
        assert_eq!(
            deposit(&[Entries::plain(11), Entries::plain(1)]) - deposit(&[Entries::plain(1); 2]),
            10 * 4_900
        );
        // Each kind has its own slope: an entry in `uakt` costs more than one in `uact`.
        let of = |entries| (close(&[entries]), deposit(&[entries]));
        let (c0, d0) = of(Entries::plain(5));
        let (cd, dd) = of(Entries {
            balance: 4,
            denom: 1,
        });
        assert_eq!((cd - c0, dd - d0), (33_300 - 25_200, 16_500 - 4_900));
        // An escrow with fewer entries than the chain measured is not cheaper, but one entry of
        // the dearer kind among them is charged its slope beyond the balance's.
        let one_akt = Entries {
            balance: 0,
            denom: 1,
        };
        assert_eq!(
            close(&[one_akt]) - close(&[Entries::plain(1)]),
            33_300 - 25_200
        );
        assert_eq!(
            deposit(&[one_akt]) - deposit(&[Entries::plain(1)]),
            16_500 - 4_900
        );
        // Only the escrows of a batch with entries pay for them.
        assert_eq!(
            ManagerStep::DeleteBucket.expected_gas_over(Path::Direct, &[Entries::plain(40)]),
            ManagerStep::DeleteBucket.expected_gas(Path::Direct, 1)
        );
    }

    #[test]
    fn a_close_of_an_escrow_with_two_entries_costs_one_slope_more_than_with_one() {
        // The close was measured with the entry of the owner's merged deposit alone, so the
        // second entry is the first one beyond it, and costs its slope.
        for path in [Path::Direct, Path::Exec] {
            let close = |entries| {
                ManagerStep::CloseDeployments.expected_gas_over(path, &[Entries::plain(entries)])
            };

            assert_eq!(close(2) - close(1), 25_200, "{path:?}");
            assert_eq!(
                close(1),
                ManagerStep::CloseDeployments.expected_gas(path, 1)
            );
        }
    }

    #[test]
    fn the_bounds_of_the_grant_rows_and_the_worst_rows_are_exact() {
        use ManagerStep::{CloseDeployments as Close, DepositEscrows as Deposit};
        let worst = Entries {
            balance: 17,
            denom: 1,
        };
        let bound = |step: ManagerStep, entries| step.expected_gas_over(Path::Direct, &[entries]);

        // The owner's own entry and 7 or 16 grant entries.
        assert_eq!(bound(Deposit, Entries::plain(8)), 184_300);
        assert_eq!(bound(Deposit, Entries::plain(17)), 228_400);
        assert_eq!(bound(Deposit, worst), 244_900);
        assert_eq!(bound(Close, Entries::plain(8)), 926_400);
        assert_eq!(bound(Close, Entries::plain(17)), 1_153_200);
        assert_eq!(bound(Close, worst), 1_186_500);
    }

    /// The two rows of the cut's `teardownGasLimits` that close 16 deployments with full escrows
    /// (an owner entry in `uakt` and 16 grant entries in each): the bound of 16 such closes is
    /// 17 634 000 directly and 18 154 000 through `MsgExec`, under the chain's limits of those
    /// rows, on purpose. The entries of the owner's own grants (K-59) come only from a deposit
    /// with the source grant, which the owner chooses and which the simulation of every batch
    /// of closes before the deletion refuses when it goes over its bound.
    #[test]
    fn the_two_rows_of_sixteen_closes_with_full_escrows_are_not_covered_by_the_bound() {
        let full = Entries {
            balance: 17,
            denom: 1,
        };
        // The chain's limits of the two rows (aed68a15, `teardownGasLimits`).
        for (path, bound, limit) in [
            (Path::Direct, 17_634_000, 22_180_000),
            (Path::Exec, 18_154_000, 22_640_000),
        ] {
            let held = ManagerStep::CloseDeployments.expected_gas_over(path, &[full; 16]);

            assert_eq!(held, bound, "{path:?}");
            assert!(held < limit, "{path:?}: {held} is under the limit {limit}");
        }
    }

    #[test]
    fn the_swap_of_the_funding_is_bounded_by_the_chains_limit_of_its_row() {
        assert_eq!(MINT_ACT_GAS, 140_000);
    }

    #[test]
    fn the_most_one_hosting_exec_carries_is_the_most_the_close_was_measured_with() {
        assert_eq!(MAX_HOSTING_MESSAGES, 16);
    }
}
