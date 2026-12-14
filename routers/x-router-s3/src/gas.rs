//! The gas `mb` assumes for each transaction it signs, and the one bound the command checks a
//! simulation against: a function of the step, the path the transaction takes, the number of
//! replicas and the market's `OrderMaxBids`. The plan's transaction list, its fee check, its
//! block-gas check and the command's simulation bound all call [`Step::expected_gas`]; nothing
//! else holds a number of gas.

use serde::Serialize;
use utoipa::ToSchema;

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

/// The bounds of the steps of `rb` and `bucket update`, from the limits the chain measured:
/// aura-node 3f49b06f (`teardownGasLimits` in `app/xs3_bucket_teardown_gas_test.go`), each row on
/// the heaviest state the command can meet (the bucket with 32 replica records, the largest
/// settings and a primary, the escrows topped up, a delegated key's first transaction). The chain's
/// limit of a row is 1.5 times the heaviest gas measured in it, so each constant below is at least
/// that limit in every row of its step and path (`(direct, through MsgExec)`, as above).
///
/// | Step | n | direct | through `MsgExec` |
/// |---|---|---|---|
/// | `MsgUpdateBucket`, largest settings, `min_copies` 1 to 2 | 1 / 2 / 8 | 3 370 000 / 3 370 000 / 3 360 000 | 3 410 000 at each |
/// | `MsgDeleteBucket`, VOTING replicas, a leader | 1 / 2 / 8 | 2 660 000 / 2 700 000 / 2 940 000 | 2 710 000 / 2 750 000 / 2 990 000 |
/// | `MsgDeleteBucket`, LEARNING replicas, term 0 | 1 / 2 / 8 | 2 640 000 / 2 690 000 / 2 950 000 | 2 690 000 / 2 730 000 / 3 000 000 |
/// | `MsgCloseDeployment` of n deployments | 1 / 2 / 8 / 16 | 750 000 / 1 410 000 / 5 360 000 / 10 630 000 | 820 000 / 1 510 000 / 5 610 000 / 11 090 000 |
///
/// The close is measured with 31 to 24 RETAINED replicas beside the active ones, and 16 closes
/// (8 active, 8 RETAINED) are the most one `MsgHostingExec` carries (`MaxHostingMsgs`). Its gas
/// follows the number of closes by about 660 000 each directly and 690 000 through `MsgExec`.
mod measured_teardown {
    pub const UPDATE_SETTINGS: (u64, u64) = (3_370_000, 3_410_000);
    pub const DELETE_BASE: (u64, u64) = (2_620_000, 2_670_000);
    pub const PER_REPLICA_LEAVING: (u64, u64) = (45_000, 45_000);
    pub const CLOSE_DEPLOYMENTS_BASE: (u64, u64) = (90_000, 130_000);
    pub const PER_DEPLOYMENT_CLOSED: (u64, u64) = (660_000, 690_000);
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
    /// One `MsgDeleteBucket` of `rb`: every active replica leaves (XS-7), and a bucket with no
    /// replica of data is destroyed at once. Its gas follows the number of replicas.
    DeleteBucket,
    /// One `MsgHostingExec` of `rb` that closes the deployments of a batch of at most
    /// [`MAX_HOSTING_MESSAGES`]: each closes its lease and bid, returns its escrow and, through
    /// the hook of the lease, moves its replica out of the bucket. Its gas follows the number of
    /// deployments in the batch.
    CloseDeployments,
}

impl ManagerStep {
    /// What the step does, for a message.
    pub fn text(self) -> &'static str {
        match self {
            Self::UpdateSettings => "updating the settings of the bucket",
            Self::DeleteBucket => "deleting the bucket",
            Self::CloseDeployments => "closing the deployments of the replicas",
        }
    }

    /// The gas the plan assumes for the step by `path`: for `count` replicas in the bucket for
    /// the deletion, and for `count` deployments in the batch for the close. An update's gas does
    /// not grow with the replicas by more than the chain's limit already allows.
    pub fn expected_gas(self, path: Path, count: u64) -> u64 {
        use measured_teardown::*;

        let (base, each) = match self {
            Self::UpdateSettings => (UPDATE_SETTINGS, (0, 0)),
            Self::DeleteBucket => (DELETE_BASE, PER_REPLICA_LEAVING),
            Self::CloseDeployments => (CLOSE_DEPLOYMENTS_BASE, PER_DEPLOYMENT_CLOSED),
        };
        let pick = |(direct, exec): (u64, u64)| match path {
            Path::Direct => direct,
            Path::Exec => exec,
        };

        pick(base) + pick(each) * count
    }
}

impl Step {
    /// What the step does, for a message.
    pub fn text(self) -> &'static str {
        match self {
            Self::CreateBucket => "creating the bucket",
            Self::CreateDeployments => "creating the deployments",
            Self::CreateLease => "creating a lease",
            Self::CloseDeployment => "closing the deployment of a replica without a bid",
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
            Self::CloseDeployment => (CLOSE_BASE, PER_OPEN_BID, order_max_bids),
            Self::DeclareReplicas => (DECLARE_BASE, PER_DECLARATION, replicas),
            Self::UpdateBucket => (PRIMARY_BASE, PER_REPLICA_IN_PRIMARY, replicas),
        };

        pick(base) + pick(each) * count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Every row of `teardownGasLimits` (aura-node 3f49b06f): `(step, path, count, limit)`. The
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
        (ManagerStep::CloseDeployments, Path::Direct, 8, 5_360_000),
        (ManagerStep::CloseDeployments, Path::Direct, 16, 10_630_000),
        (ManagerStep::CloseDeployments, Path::Exec, 1, 820_000),
        (ManagerStep::CloseDeployments, Path::Exec, 2, 1_510_000),
        (ManagerStep::CloseDeployments, Path::Exec, 8, 5_610_000),
        (ManagerStep::CloseDeployments, Path::Exec, 16, 11_090_000),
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

    #[test]
    fn the_most_one_hosting_exec_carries_is_the_most_the_close_was_measured_with() {
        assert_eq!(MAX_HOSTING_MESSAGES, 16);
    }
}
