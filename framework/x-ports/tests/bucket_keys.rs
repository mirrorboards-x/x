//! The opening of an owner bucket's epoch keys (x-spec decision X-12, xvault-spec XV-54), on the
//! substitute signer, whose answers the test scripts: x gives out no key it did not check. The
//! opening must check, the chain of the key that opened must be the bucket's, the answer must be
//! of the bucket, begin at the current epoch and go down through epochs of the records, and each
//! key must be the one its record's `key_check` confirms. A signer answers raw ([`OpenedAnswer`]);
//! the one function [`open_bucket_keys`] checks the opening, calls the signer and checks the
//! answer. Natively and as WASM: `bin/test-scenarios.sh framework/x-ports bucket_keys`.

use x_ports::data_keys::{BucketId, DataKey, Epoch};
use x_ports::signer::bucket_keys::{
    AnsweredKey, EpochRecord, MAX_WRAPPED_KEYS, OpenedAnswer, PREVIOUS_LENGTH, WrappedKey,
};
use x_ports::signer::failures::{ALL, OPEN_BUCKET_KEYS};
use x_ports::signer::{BucketOpening, NoSigner, OpenedKeys, open_bucket_keys};
use x_ports_substitute::SubstituteSigner;
use x_ports_substitute::signer::{ScriptedOpening, StubKeyCheck};
use x_scenario::scenario;

const CHAIN: &str = "aura-local-1";
const BUCKET: u64 = 42;

/// A record of `epoch` whose `key_check` the stub confirms for `key` on [`CHAIN`], linked to the
/// epoch below it.
fn record(epoch: u64, key: [u8; 32]) -> EpochRecord {
    linked(epoch, epoch - 1, key)
}

/// A record of `epoch` whose link names `previous_epoch`.
fn linked(epoch: u64, previous_epoch: u64, key: [u8; 32]) -> EpochRecord {
    let id = x_ports::data_keys::DataKeyId::new(BucketId::new(BUCKET), Epoch::new(epoch).unwrap());

    EpochRecord {
        epoch,
        key_check: StubKeyCheck::of(CHAIN, id, &key).expect("a valid chain id"),
        previous_epoch,
        previous: if previous_epoch == 0 {
            Vec::new()
        } else {
            vec![9; PREVIOUS_LENGTH]
        },
    }
}

/// An opening of three epochs, 1, 2 and 3, with keys of 0x01, 0x02 and 0x03 bytes.
fn opening() -> BucketOpening {
    BucketOpening {
        chain_id: CHAIN.to_owned(),
        bucket: BucketId::new(BUCKET),
        records: vec![record(1, [1; 32]), record(2, [2; 32]), record(3, [3; 32])],
        wrapped_keys: vec![WrappedKey {
            enc: [3; 32],
            ciphertext: [4; 48],
            tag: [5; 16],
        }],
    }
}

fn script(chain_id: &str, keys: &[(u64, u8)]) -> ScriptedOpening {
    ScriptedOpening {
        chain_id: chain_id.to_owned(),
        keys: keys
            .iter()
            .map(|(epoch, byte)| (*epoch, [*byte; 32]))
            .collect(),
    }
}

fn signer(script: ScriptedOpening) -> SubstituteSigner {
    SubstituteSigner::with_keys(&["alice"]).opening(BucketId::new(BUCKET), script)
}

fn given(opened: &OpenedKeys) -> Vec<(u64, u8)> {
    opened
        .keys()
        .iter()
        .map(|key| (key.epoch.get(), key.key.as_bytes()[0]))
        .collect()
}

/// The answer of `keys`, `(epoch, byte)`, of the bucket `bucket` and the chain `chain_id`.
fn answer(chain_id: &str, bucket: u64, keys: &[(u64, u8)]) -> OpenedAnswer {
    OpenedAnswer {
        chain_id: chain_id.to_owned(),
        bucket: BucketId::new(bucket),
        keys: keys
            .iter()
            .map(|(epoch, byte)| AnsweredKey {
                epoch: *epoch,
                key: DataKey::from_bytes([*byte; 32]),
            })
            .collect(),
    }
}

#[scenario]
async fn the_keys_of_every_epoch_the_links_reach_come_back_from_the_current_down() {
    let signer = signer(script(CHAIN, &[(3, 3), (2, 2), (1, 1)]));

    let opened = open_bucket_keys(&signer, &opening(), &StubKeyCheck)
        .await
        .unwrap();

    assert_eq!(opened.chain_id(), CHAIN);
    assert_eq!(opened.bucket(), BucketId::new(BUCKET));
    assert_eq!(given(&opened), [(3, 3), (2, 2), (1, 1)]);
}

/// The links decide which epochs are answered (XV-54): with records 3, 2 and 1 where 3 links to 1,
/// the answer is exactly epochs 3 and 1. Epoch 2, which no link reaches, is not given, and an
/// answer that leaves out 1 is no answer either.
#[scenario]
async fn the_answer_holds_exactly_the_epochs_the_links_reach() {
    let mut skipping = opening();
    skipping.records[2] = linked(3, 1, [3; 32]);

    let accepted = open_bucket_keys(
        &signer(script(CHAIN, &[(3, 3), (1, 1)])),
        &skipping,
        &StubKeyCheck,
    )
    .await
    .unwrap();
    assert_eq!(given(&accepted), [(3, 3), (1, 1)]);

    for (case, keys) in [
        ("an epoch no link reaches", vec![(3, 3), (2, 2), (1, 1)]),
        ("the end of the links left out", vec![(3, 3)]),
        ("the middle of the links left out", vec![(3, 3), (2, 2)]),
    ] {
        let refused = open_bucket_keys(&signer(script(CHAIN, &keys)), &skipping, &StubKeyCheck)
            .await
            .unwrap_err();

        assert_eq!(refused.code, "answer_unreadable", "{case}");
    }

    // And a chain of links through every epoch is exactly those, none left out.
    let refused = open_bucket_keys(
        &signer(script(CHAIN, &[(3, 3), (1, 1)])),
        &opening(),
        &StubKeyCheck,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "answer_unreadable");
}

/// The signer checks the key of the current epoch against its record before it answers, as the
/// vault does (`approval_invalid`); a key of an earlier epoch the caller's check does not confirm
/// is the answer's fault (`answer_unreadable`).
#[scenario]
async fn a_key_its_key_check_does_not_confirm_is_refused_with_the_code_of_who_found_it() {
    for (given, code) in [
        ([(3, 4), (2, 2), (1, 1)], "approval_invalid"),
        ([(3, 3), (2, 4), (1, 1)], "answer_unreadable"),
        ([(3, 3), (2, 2), (1, 4)], "answer_unreadable"),
    ] {
        let signer = signer(script(CHAIN, &given));

        let refused = open_bucket_keys(&signer, &opening(), &StubKeyCheck)
            .await
            .unwrap_err();

        assert_eq!(refused.code, code, "{given:?}");
        assert!(refused.message.contains("key check"), "{}", refused.message);
    }
}

/// Whatever the signer is, the caller's key check decides after the answer: a check that
/// confirms nothing refuses keys the signer itself found right, `answer_unreadable`.
#[scenario]
async fn keys_the_caller_s_key_check_does_not_confirm_after_an_answer_are_answer_unreadable() {
    struct Nothing;
    impl x_ports::signer::KeyCheck for Nothing {
        fn confirms(
            &self,
            _: &str,
            _: x_ports::data_keys::DataKeyId,
            _: &DataKey,
            _: &[u8; 32],
        ) -> bool {
            false
        }
    }
    let signer = signer(script(CHAIN, &[(3, 3), (2, 2), (1, 1)]));

    let refused = open_bucket_keys(&signer, &opening(), &Nothing)
        .await
        .unwrap_err();

    assert_eq!(refused.code, "answer_unreadable");
}

/// A key is confirmed for its own place only: the records of epochs 2 and 3 with their key checks
/// swapped confirm no key the signer holds, and the signer says so for the current epoch.
#[scenario]
async fn a_key_is_confirmed_for_its_own_chain_bucket_and_epoch_only() {
    let mut swapped = opening();
    let (first, second) = (swapped.records[1].key_check, swapped.records[2].key_check);
    swapped.records[1].key_check = second;
    swapped.records[2].key_check = first;

    let refused = open_bucket_keys(
        &signer(script(CHAIN, &[(3, 3), (2, 2), (1, 1)])),
        &swapped,
        &StubKeyCheck,
    )
    .await
    .unwrap_err();

    assert_eq!(refused.code, "approval_invalid");
}

/// The chain of the key that opened is the bucket's, or the answer is `key_for_another_chain`,
/// before any key is looked at.
#[scenario]
async fn the_chain_of_the_opening_key_must_be_the_chain_of_the_bucket() {
    // The key that opens is of `aura-local-1`, and the bucket of `aura-other-1`.
    let signer = signer(script(CHAIN, &[(3, 3), (2, 2), (1, 1)]));
    let mut elsewhere = opening();
    elsewhere.chain_id = "aura-other-1".to_owned();

    let refused = open_bucket_keys(&signer, &elsewhere, &StubKeyCheck)
        .await
        .unwrap_err();

    assert_eq!(refused.code, "key_for_another_chain");
    assert!(
        refused.message.contains("aura-other-1"),
        "{}",
        refused.message
    );
}

/// An answer that is no opening's of this bucket is `answer_unreadable`: of another bucket, not
/// from the current epoch, going up, an epoch twice, or an epoch no record has. The bucket and
/// the chain of the keys are the opening's, not the answer's.
#[scenario]
async fn an_answer_that_is_no_opening_of_the_bucket_is_answer_unreadable() {
    let asked = opening();
    let check = StubKeyCheck;

    for (case, answered) in [
        (
            "another bucket",
            answer(CHAIN, 43, &[(3, 3), (2, 2), (1, 1)]),
        ),
        ("no key", answer(CHAIN, BUCKET, &[])),
        (
            "not from the current epoch",
            answer(CHAIN, BUCKET, &[(2, 2), (1, 1)]),
        ),
        ("going up", answer(CHAIN, BUCKET, &[(3, 3), (1, 1), (2, 2)])),
        (
            "an epoch twice",
            answer(CHAIN, BUCKET, &[(3, 3), (2, 2), (2, 2)]),
        ),
        (
            "an epoch without a record",
            answer(CHAIN, BUCKET, &[(3, 3), (2, 2), (1, 1), (0, 0)]),
        ),
    ] {
        let refused = OpenedKeys::checked(&asked, &check, answered).unwrap_err();

        assert_eq!(refused.code, "answer_unreadable", "{case}");
    }

    let opened = OpenedKeys::checked(
        &asked,
        &check,
        answer(CHAIN, BUCKET, &[(3, 3), (2, 2), (1, 1)]),
    )
    .unwrap();
    assert_eq!(opened.bucket(), asked.bucket);
    assert_eq!(opened.chain_id(), asked.chain_id);
}

/// `OpenedKeys::checked` is the one check of an answer: through the function or straight, an
/// answer of another chain is `key_for_another_chain`.
#[scenario]
async fn checked_refuses_an_answer_of_another_chain() {
    let refused = OpenedKeys::checked(
        &opening(),
        &StubKeyCheck,
        answer("aura-other-1", BUCKET, &[(3, 3), (2, 2), (1, 1)]),
    )
    .unwrap_err();

    assert_eq!(refused.code, "key_for_another_chain");
}

/// `checked` checks the opening too, so a record that links to itself is `approval_invalid` even
/// when it is called straight, with an answer that would otherwise pass.
#[scenario]
async fn checked_refuses_an_opening_with_a_self_linked_record() {
    let mut asked = opening();
    asked.records[2] = linked(3, 3, [3; 32]);

    let refused = OpenedKeys::checked(
        &asked,
        &StubKeyCheck,
        answer(CHAIN, BUCKET, &[(3, 3), (2, 2), (1, 1)]),
    )
    .unwrap_err();

    assert_eq!(refused.code, "approval_invalid");
}

#[scenario]
async fn an_unscripted_bucket_has_no_key_that_opens() {
    let signer = SubstituteSigner::with_keys(&["alice"]);

    let refused = open_bucket_keys(&signer, &opening(), &StubKeyCheck)
        .await
        .unwrap_err();

    assert_eq!(refused.code, "key_not_found");
}

/// An opening that does not check is refused by the function before any signer is asked, also
/// one that holds no key and opens nothing: `approval_invalid`, and more than
/// [`MAX_WRAPPED_KEYS`] wrapped keys is one too.
#[scenario]
async fn an_opening_that_does_not_check_is_refused_before_any_signer_is_asked() {
    let mut empty = opening();
    empty.records.clear();
    let mut short = opening();
    short.records[1].previous.truncate(PREVIOUS_LENGTH - 1);
    let mut many = opening();
    many.wrapped_keys = vec![many.wrapped_keys[0]; MAX_WRAPPED_KEYS + 1];
    let mut enough = opening();
    enough.wrapped_keys = vec![enough.wrapped_keys[0]; MAX_WRAPPED_KEYS];
    enough.check().unwrap();

    for broken in [empty, short, many] {
        let refused_by_the_substitute = open_bucket_keys(
            &SubstituteSigner::with_keys(&["alice"]),
            &broken,
            &StubKeyCheck,
        )
        .await
        .unwrap_err();
        let refused_by_no_signer = open_bucket_keys(&NoSigner, &broken, &StubKeyCheck)
            .await
            .unwrap_err();

        assert_eq!(refused_by_the_substitute.code, "approval_invalid");
        assert_eq!(refused_by_no_signer.code, "approval_invalid");
    }
}

#[scenario]
async fn a_signer_that_holds_no_key_opens_nothing() {
    let refused = open_bucket_keys(&NoSigner, &opening(), &StubKeyCheck)
        .await
        .unwrap_err();

    assert_eq!(refused.code, "key_not_found");
    assert!(refused.message.contains("bucket 42"), "{}", refused.message);
}

/// The list of an opening's codes is part of the signer's list, with no code twice.
#[scenario]
async fn the_codes_of_an_opening_are_a_list_of_the_signer_s_codes_without_repeats() {
    for listed in OPEN_BUCKET_KEYS {
        assert!(
            ALL.iter().any(|code| code.code == listed.code),
            "{} is no code of the signer",
            listed.code
        );
    }
    let mut codes: Vec<&str> = OPEN_BUCKET_KEYS.iter().map(|listed| listed.code).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), OPEN_BUCKET_KEYS.len());
    // A transaction's refusals and a hardware key's are no opening's.
    for outside in [
        "approval_out_of_scope",
        "grant_too_long",
        "message_not_shown",
        "secret_wrong",
    ] {
        assert!(!codes.contains(&outside), "{outside}");
    }
}
