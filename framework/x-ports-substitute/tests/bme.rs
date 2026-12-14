//! The swap of `bme` on the substitute node (aura-spec ID-71 and the `bme` module of
//! `aura-node`, x-spec "Porty zastępcze"): the hosting account swaps `uakt` for `uact` through
//! `MsgHostingExec`, which `x s3 mb` does before the reserve of a replica. A request takes the
//! coins at once; the swap settles at the end of an epoch block (every `min_epoch_blocks`, 10),
//! which may be the block of the request itself; a mint below `min_mint` (10 ACT) is cancelled
//! and refunded; the mint spread (25 bps) and the settle spread (0) are two, computed on the
//! exact amount. Natively and as WASM: `bin/test-scenarios.sh framework/x-ports-substitute bme`.

mod common;

use aura_chain_sdk::aura::bme::v1::{LedgerRecordFilters, QueryLedgerRecordsRequest};
use aura_chain_sdk::aura::bme::v1::{
    MsgBurnAct, MsgBurnActResponse, MsgBurnMint, MsgMintAct, MsgMintActResponse,
};
use aura_chain_sdk::aura::identity::v1::{MsgHostingExec, MsgHostingExecResponse};
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use prost::Message;
use x_ports::chain::TxMessage;
use x_ports::chain::identity::hosting_account;
use x_ports::clock::UnixTime;
use x_ports_substitute::chain_node::{BLOCK_INTERVAL_SECONDS, NodeAccount};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteSigner};
use x_scenario::scenario;

use common::{address, any_of, ask, balance_of, coin, fund_hosting, hosted, refusal, send, world};
use std::rc::Rc;

fn mint_act(account: &x_core::Address, amount: u128) -> MsgMintAct {
    MsgMintAct {
        owner: account.to_string(),
        to: account.to_string(),
        coins_to_burn: Some(coin("uakt", amount)),
    }
}

fn burn_act(account: &x_core::Address, amount: u128) -> MsgBurnAct {
    MsgBurnAct {
        owner: account.to_string(),
        to: account.to_string(),
        coins_to_burn: Some(coin("uact", amount)),
    }
}

fn next_block(world: &ExampleWorld) {
    let at = world.node.block_time();
    world.node.commit_block_at(UnixTime {
        seconds: at.seconds + BLOCK_INTERVAL_SECONDS,
        nanoseconds: at.nanoseconds,
    });
}

/// Commits blocks until the next block is the epoch block.
fn until_the_next_block_is_an_epoch(world: &ExampleWorld) {
    while world.node.height() + 1 < world.bme.next_epoch() {
        next_block(world);
    }
}

/// The hosting account of `acme` holds `uakt` and `uact` and nothing else.
fn hold(world: &ExampleWorld, uakt: u128, uact: u128) {
    fund_hosting(world, 1, "uakt", uakt);
    let account = hosting_account(1);
    let mut held = world.node.account(&account).unwrap();
    held.balances.push(("uact".to_owned(), uact));
    world.node.set_account(
        &account,
        NodeAccount::base(held.account_number, 0, held.balances),
    );
}

async fn swap(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    _unused: Vec<()>,
    messages: Vec<pbjson_types::Any>,
) -> x_ports::chain::Submitted {
    hosted(world, signer, "alice", 1, messages).await.unwrap()
}

/// The first epoch is 10 blocks after the genesis height. A request in an epoch block settles in
/// its own block, as the `EndBlocker` runs after the transactions, and the next epoch is 10
/// blocks after it; the next request waits for it and is paid then. The
/// request takes the coins at once and answers the record it queued. The mint spread is taken
/// from what is minted.
#[scenario]
async fn a_swap_settles_at_the_end_of_an_epoch_block() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 0);
    assert_eq!(world.bme.next_epoch(), world.node.height() + 10);
    until_the_next_block_is_an_epoch(&world);

    let submitted = swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 20_000_000))],
    )
    .await;
    let executed: MsgHostingExecResponse = submitted.response(0).unwrap();
    let id = MsgMintActResponse::decode(executed.results[0].value.as_ref())
        .unwrap()
        .id
        .unwrap();
    assert_eq!(
        (id.denom.as_str(), id.to_denom.as_str(), id.source.as_str()),
        ("uakt", "uact", account.as_str())
    );
    assert_eq!(id.height, submitted.height as i64);
    // The swap is settled in its own block, at $1.00 less 25 bps.
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(world.bme.next_epoch(), submitted.height + 10);
    assert_eq!(balance_of(&world, &account, "uakt"), 80_000_000);
    assert_eq!(balance_of(&world, &account, "uact"), 19_950_000);

    // The next request is in no epoch block: it waits, with the coins taken.
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 12_000_000))],
    )
    .await;
    assert_eq!(world.bme.pending(), 1);
    assert_eq!(balance_of(&world, &account, "uakt"), 68_000_000);
    let epoch = world.bme.next_epoch();
    while world.node.height() + 1 < epoch {
        assert_eq!(world.bme.pending(), 1, "height {}", world.node.height());
        next_block(&world);
    }
    next_block(&world);
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(
        world.bme.next_epoch(),
        epoch + 10,
        "10 blocks after its settlement"
    );
    assert_eq!(
        balance_of(&world, &account, "uact"),
        19_950_000 + 11_970_000
    );
}

/// Below `min_mint` (10 ACT of the genesis) a mint is cancelled when it settles and the `uakt`
/// goes back: 4 ACT are cancelled, 10 are not.
#[scenario]
async fn a_mint_below_the_minimum_is_cancelled_and_refunded() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 50_000_000, 0);

    until_the_next_block_is_an_epoch(&world);
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 4_000_000))],
    )
    .await;
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(balance_of(&world, &account, "uakt"), 50_000_000, "refunded");
    assert_eq!(balance_of(&world, &account, "uact"), 0);

    until_the_next_block_is_an_epoch(&world);
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 10_000_000))],
    )
    .await;
    assert_eq!(balance_of(&world, &account, "uakt"), 40_000_000);
    assert_eq!(balance_of(&world, &account, "uact"), 9_975_000);
}

/// The two spreads are apart and are taken from the exact result before it is rounded: 15000007
/// `uakt` at $1.333333 mint 20000004 (the exact result is 20000004.333331) and 25 bps of it are
/// 50000; ACT back to AKT is charged the settle spread, of its own parameter.
#[scenario]
async fn the_mint_and_the_settle_spread_are_two_and_exact() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 40_000_000);
    world.bme.set_akt_price(1_333_333);

    until_the_next_block_is_an_epoch(&world);
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 15_000_007))],
    )
    .await;
    assert_eq!(
        balance_of(&world, &account, "uact"),
        40_000_000 + 19_950_004
    );

    // The settle spread is 0 by default, and the mint's does not apply to a burn of ACT.
    world.bme.set_akt_price(2_000_000);
    until_the_next_block_is_an_epoch(&world);
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&burn_act(&account, 20_000_000))],
    )
    .await;
    assert_eq!(
        balance_of(&world, &account, "uakt"),
        100_000_000 - 15_000_007 + 10_000_000
    );

    world.bme.set_settle_spread(100);
    until_the_next_block_is_an_epoch(&world);
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&burn_act(&account, 20_000_000))],
    )
    .await;
    assert_eq!(
        balance_of(&world, &account, "uakt"),
        100_000_000 - 15_000_007 + 10_000_000 + 9_900_000
    );
}

/// X6: the number of a request counts from 1 in each block, and the response of the message
/// names it.
#[scenario]
async fn the_number_of_a_request_counts_from_1_in_each_block() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 0);

    let sequences = |submitted: &x_ports::chain::Submitted| -> Vec<i64> {
        let executed: MsgHostingExecResponse = submitted.response(0).unwrap();

        executed
            .results
            .iter()
            .map(|result| {
                MsgMintActResponse::decode(result.value.as_ref())
                    .unwrap()
                    .id
                    .unwrap()
                    .sequence
            })
            .collect()
    };
    let two = vec![
        any_of(&mint_act(&account, 11_000_000)),
        any_of(&mint_act(&account, 12_000_000)),
    ];
    let first = swap(&world, &signer, vec![], two.clone()).await;
    let second = swap(&world, &signer, vec![], two).await;

    assert_eq!(sequences(&first), [1, 2]);
    assert_eq!(sequences(&second), [1, 2]);
    let _ = MsgBurnActResponse::default();
}

/// The checks of the module's handler: the owner and `to` are one account (`unauthorized`, `bme`
/// 3), the coin is not zero (`invalid amount`, 8), the route is `uakt` to `uact` or back (`invalid
/// denomination`, 9), and the account must hold the coins (`insufficient funds`). A swap whose
/// result truncates to nothing is cancelled when it settles and the coins go back.
#[scenario]
async fn a_swap_is_checked_as_the_module_checks_it() {
    let (world, signer) = world();
    let account = hosting_account(1);
    fund_hosting(&world, 1, "uakt", 1_000);

    let other = MsgMintAct {
        to: common::address("bob"),
        ..mint_act(&account, 10)
    };
    let zero = mint_act(&account, 0);
    let burn_akt = MsgBurnMint {
        owner: account.to_string(),
        to: account.to_string(),
        coins_to_burn: Some(coin("uakt", 10)),
        denom_to_mint: "uakt".to_owned(),
    };
    for (case, message, codespace, code) in [
        // The application's check of the list comes first: a swap to another is not hosted.
        ("to another account", any_of(&other), "identity", 26),
        ("a zero coin", any_of(&zero), "bme", 8),
        ("the route uakt to uakt", any_of(&burn_akt), "bme", 9),
        (
            "more than it holds",
            any_of(&mint_act(&account, 1_001)),
            "sdk",
            5,
        ),
    ] {
        let (got_space, got, log) =
            refusal(hosted(&world, &signer, "alice", 1, vec![message]).await);
        assert_eq!(
            (got_space.as_str(), got),
            (codespace, code),
            "{case}: {log}"
        );
    }
    assert_eq!(balance_of(&world, &account, "uakt"), 1_000);
    assert_eq!(world.bme.pending(), 0);

    // `uact` back to `uakt` with no `uact` held is the bank's `insufficient funds` too.
    let (codespace, code, _) = refusal(
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&burn_act(&account, 5))],
        )
        .await,
    );
    assert_eq!((codespace.as_str(), code), ("sdk", 5));

    // A price that makes 10 uakt less than one uact cancels the swap at its settlement, before
    // the minimum is asked.
    world.bme.set_akt_price(1);
    until_the_next_block_is_an_epoch(&world);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&mint_act(&account, 10))],
    )
    .await
    .unwrap();
    assert_eq!(balance_of(&world, &account, "uakt"), 1_000, "refunded");
    assert_eq!(balance_of(&world, &account, "uact"), 0);
    let _ = send;
    let _ = TxMessage::of(&zero);
}

/// A swap in progress holds the identity of the hosting account that asked for it (ID-35): the
/// identity is not deleted, though the account holds nothing, until the swap settles.
#[scenario]
async fn a_swap_in_progress_holds_the_identity_of_its_account() {
    let (world, signer) = world();
    let bob = x_ports_substitute::signer::substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    let account = hosting_account(delta);
    // The first block is an epoch; this request is not in one.
    next_block(&world);
    fund_hosting(&world, delta, "uakt", 20_000_000);
    hosted(
        &world,
        &signer,
        "bob",
        delta,
        vec![any_of(&mint_act(&account, 20_000_000))],
    )
    .await
    .unwrap();
    assert_eq!(balance_of(&world, &account, "uakt"), 0);
    assert_eq!(world.bme.pending(), 1);
    let delete = || {
        TxMessage::of(&aura_chain_sdk::aura::identity::v1::MsgDeleteIdentity {
            signer: common::address("bob"),
            identity_id: delta,
        })
    };

    let (codespace, code, _) = refusal(send(&world, &signer, "bob", vec![delete()]).await);

    assert_eq!((codespace.as_str(), code), ("identity", 12));
    // Once it settles, the ACT it paid holds the account.
    until_the_next_block_is_an_epoch(&world);
    next_block(&world);
    assert_eq!(world.bme.pending(), 0);
    let (codespace, code, _) = refusal(send(&world, &signer, "bob", vec![delete()]).await);
    assert_eq!((codespace.as_str(), code), ("identity", 12));
    assert_eq!(balance_of(&world, &account, "uact"), 19_950_000);
}

/// E3: the spread is taken from the exact result, not from the rounded one: 6666889 `uakt` at
/// $1.50 are exactly 10000333.5 `uact`, 30 bps of which are 30001.0005, so the account gets
/// 10000333 - 30001 = 9970332; a spread of the rounded 10000333 would be 30000.999, 30000, and
/// the account would get 9970333.
#[scenario]
async fn the_spread_is_taken_before_the_result_is_rounded() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 10_000_000, 0);
    world.bme.set_akt_price(1_500_000);
    world.bme.set_mint_spread(30);
    until_the_next_block_is_an_epoch(&world);

    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 6_666_889))],
    )
    .await;

    assert_eq!(balance_of(&world, &account, "uact"), 9_970_332);
}

/// The ledger keeps every request: pending until its epoch block, then executed, or cancelled with
/// its reason and the coins back; `settlement_of` reads it by the identifier the swap gave, and a
/// request the ledger does not have is `None`.
#[scenario]
async fn the_ledger_says_whether_a_swap_is_pending_executed_or_cancelled() {
    use x_ports::chain::bme::{CancelReason, Settlement};

    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 0);
    let (ports, _life) = common::ports_naming(&world, &signer, "alice");
    let chain = ports.chain.reading();
    let id_of = |submitted: &x_ports::chain::Submitted| {
        let executed: MsgHostingExecResponse = submitted.response(0).unwrap();

        MsgMintActResponse::decode(executed.results[0].value.as_ref())
            .unwrap()
            .id
            .unwrap()
    };

    until_the_next_block_is_an_epoch(&world);
    let executed = id_of(
        &swap(
            &world,
            &signer,
            vec![],
            vec![any_of(&mint_act(&account, 20_000_000))],
        )
        .await,
    );
    // The next request is not in an epoch block: it waits.
    let pending = id_of(
        &swap(
            &world,
            &signer,
            vec![],
            vec![any_of(&mint_act(&account, 4_000_000))],
        )
        .await,
    );

    assert_eq!(
        chain.settlement_of(&executed).await.unwrap(),
        Some(Settlement::Executed)
    );
    assert_eq!(
        chain.settlement_of(&pending).await.unwrap(),
        Some(Settlement::Pending)
    );
    until_the_next_block_is_an_epoch(&world);
    next_block(&world);
    assert_eq!(
        chain.settlement_of(&pending).await.unwrap(),
        Some(Settlement::Canceled(CancelReason::MinimumMint)),
        "4 ACT is below the minimum of 10"
    );
    let unknown = aura_chain_sdk::aura::bme::v1::LedgerRecordId {
        height: 1,
        ..executed.clone()
    };
    assert_eq!(chain.settlement_of(&unknown).await.unwrap(), None);
}

/// A pause moves the node's blocks only when the node is told to: otherwise two looks for a
/// transaction would change the height the next transaction gets. Told to, a node commits one
/// block for each whole second a caller pauses, as a chain does while a caller waits.
#[scenario]
async fn a_pause_commits_a_block_for_each_second_only_when_the_node_commits_with_time() {
    use std::time::Duration;
    use x_ports::network::NetworkRead;

    let (world, _signer) = world();
    let height = world.node.height();

    world.network.pause(Duration::from_secs(3)).await;
    assert_eq!(world.node.height(), height, "off at first");

    world.node.set_blocks_with_time(true);
    world.network.pause(Duration::from_millis(2_500)).await;
    assert_eq!(world.node.height(), height + 2, "two whole seconds");
}

/// BU-30: a swap spends AKT, a coin no budget governs, so the chain reverts a `MsgHostingExec`
/// that burns it (`MsgMintACT`; not `MsgBurnACT`, which burns ACT) when it runs inside a `MsgExec`, of a grant of the organization's active key.
/// The active key itself swaps, directly, as before; `x s3 mb` sends it no other way.
#[scenario]
async fn a_swap_inside_a_grantees_exec_is_reverted_and_the_active_keys_own_is_not() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 5_000_000);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &substitute_public_key("bob").address(),
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    let exec = |inner: Vec<pbjson_types::Any>| {
        TxMessage::of(&MsgExec {
            grantee: address("bob"),
            msgs: vec![any_of(&MsgHostingExec {
                signer: address("alice"),
                identity_id: 1,
                msgs: inner,
            })],
        })
    };

    let (codespace, code, log) = refusal(
        send(
            &world,
            &signer,
            "bob",
            vec![exec(vec![any_of(&mint_act(&account, 20_000_000))])],
        )
        .await,
    );
    assert_eq!((codespace.as_str(), code), ("budget", 19), "{log}");
    assert!(log.contains("BU-30"), "{log}");
    // A swap that burns ACT burns a coin the budget charges: the chain does not revert it.
    send(
        &world,
        &signer,
        "bob",
        vec![exec(vec![any_of(&burn_act(&account, 1_000_000))])],
    )
    .await
    .unwrap();
    assert_eq!(balance_of(&world, &account, "uact"), 4_000_000);
    assert_eq!(balance_of(&world, &account, "uakt"), 100_000_000);
    assert_eq!(
        world.bme.pending(),
        1,
        "the burn of ACT waits for its epoch"
    );

    // The same message, directly by the active key, is a swap.
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 20_000_000))],
    )
    .await;
    assert_eq!(balance_of(&world, &account, "uakt"), 80_000_000);
}

/// The oracle's price of AKT must be healthy for a swap: `GetAggregatedPrice` answers
/// `ErrPriceStalled` otherwise, and the request takes no coins.
#[scenario]
async fn a_swap_at_a_price_the_oracle_does_not_stand_behind_is_refused() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 0);
    world.bme.set_price_healthy(false);

    let (codespace, code, _) = refusal(
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&mint_act(&account, 20_000_000))],
        )
        .await,
    );

    assert_eq!((codespace.as_str(), code), ("oracle", 4));
    assert_eq!(balance_of(&world, &account, "uakt"), 100_000_000);
    assert_eq!(world.bme.pending(), 0);
}

/// The ledger's status filter names one status, as the enum's name or its last word, and never a
/// part of one.
#[scenario]
async fn the_ledgers_status_filter_names_one_status_exactly() {
    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 0);
    until_the_next_block_is_an_epoch(&world);
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 20_000_000))],
    )
    .await;
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 12_000_000))],
    )
    .await;
    let records = |status: &'static str| {
        let world = &world;
        let signer = &signer;
        async move {
            ask(
                world,
                signer,
                x_ports::chain::bme::LEDGER_RECORDS,
                QueryLedgerRecordsRequest {
                    filters: Some(LedgerRecordFilters {
                        status: status.to_owned(),
                        ..Default::default()
                    }),
                    pagination: None,
                },
            )
            .await
            .unwrap()
            .records
            .len()
        }
    };

    assert_eq!(records("").await, 2);
    assert_eq!(records("pending").await, 1);
    assert_eq!(records("ledger_record_status_pending").await, 1);
    assert_eq!(records("executed").await, 1);
    assert_eq!(records("PENDING").await, 1);
    assert_eq!(records("pend").await, 0, "a part of a status");
    assert_eq!(records("ending").await, 0, "the end of a status");
    assert_eq!(records("canceled").await, 0);
}

/// A request refused in its block, though its simulation passed, because another transaction of
/// the block took the coins first: the block takes the transaction and its fee, and the swap is
/// not queued (`RefusedInBlock` with the ante handler passed).
#[scenario]
async fn a_swap_whose_coins_another_transaction_took_first_is_refused_in_its_block_with_the_fee_paid()
 {
    use x_ports::chain::ChainError;

    let (world, signer) = world();
    let account = hosting_account(1);
    hold(&world, 100_000_000, 0);
    world
        .bme
        .spend_before_blocks_above(Some(world.node.height()));

    let refused = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&mint_act(&account, 20_000_000))],
    )
    .await
    .unwrap_err();

    let ChainError::RefusedInBlock {
        refusal, fee_taken, ..
    } = &refused
    else {
        panic!("refused in the block, not before it: {refused:?}");
    };
    assert!(fee_taken, "the ante handler passed");
    assert_eq!(refusal.codespace, "sdk");
    assert!(refusal.log.contains("insufficient funds"), "{refusal:?}");
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(balance_of(&world, &account, "uakt"), 100_000_000);

    // It ends when the test says so.
    world.bme.spend_before_blocks_above(None);
    swap(
        &world,
        &signer,
        vec![],
        vec![any_of(&mint_act(&account, 20_000_000))],
    )
    .await;
    assert_eq!(balance_of(&world, &account, "uakt"), 80_000_000);
}
