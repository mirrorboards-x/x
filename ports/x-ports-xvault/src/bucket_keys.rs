//! x's opening of a bucket's keys ([`x_ports::signer::BucketOpening`]) in the words of the vault's
//! client, and the client's answer in x's: the one place where the vault's names for the records
//! of an epoch (`EpochRecord`, `BucketWrappedKey`, `BucketKeys`) appear. The record is the client's
//! re-export of `xs3_format::EpochRecord`, so x takes the record's shape from the client alone and
//! never depends on `xs3-format` itself (X-5, R-3).

use x_ports::data_keys::{BucketId, DataKey};
use x_ports::signer::BucketOpening;
use x_ports::signer::bucket_keys::{AnsweredKey, OpenedAnswer};
use xvault_client::{BucketKeys, BucketWrappedKey, EpochRecord};

/// The records of `opening` as the vault's client takes them.
pub fn records_of(opening: &BucketOpening) -> Vec<EpochRecord> {
    opening
        .records
        .iter()
        .map(|record| EpochRecord {
            epoch: record.epoch,
            key_check: record.key_check,
            previous_epoch: record.previous_epoch,
            previous: record.previous.clone(),
        })
        .collect()
}

/// The wrapped keys of `opening` as the vault's client takes them.
pub fn wrapped_keys_of(opening: &BucketOpening) -> Vec<BucketWrappedKey> {
    opening
        .wrapped_keys
        .iter()
        .map(|wrapped| BucketWrappedKey {
            enc: wrapped.enc,
            ciphertext: wrapped.ciphertext,
            tag: wrapped.tag,
        })
        .collect()
}

/// What the vault's client gave, as the answer x checks. The client's keys lie in wiped memory;
/// each is copied by borrow into a data key, which wipes itself, so no copy lies on the stack, and
/// the client's copy is wiped as the answer is dropped.
pub fn answer_of(keys: BucketKeys) -> OpenedAnswer {
    OpenedAnswer {
        chain_id: keys.chain_id.clone(),
        bucket: BucketId::new(keys.bucket_id),
        keys: keys
            .keys
            .iter()
            .map(|key| AnsweredKey {
                epoch: key.epoch,
                key: DataKey::copy_of(&key.key),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use x_ports::signer::bucket_keys::{EpochRecord as OpeningRecord, PREVIOUS_LENGTH, WrappedKey};
    use xvault_client::BucketEpochKey;
    use zeroize::Zeroizing;

    use super::*;

    fn opening() -> BucketOpening {
        BucketOpening {
            chain_id: "aura-local-1".to_owned(),
            bucket: BucketId::new(42),
            records: vec![
                OpeningRecord {
                    epoch: 1,
                    key_check: [1; 32],
                    previous_epoch: 0,
                    previous: Vec::new(),
                },
                OpeningRecord {
                    epoch: 2,
                    key_check: [2; 32],
                    previous_epoch: 1,
                    previous: vec![9; PREVIOUS_LENGTH],
                },
            ],
            wrapped_keys: vec![WrappedKey {
                enc: [3; 32],
                ciphertext: [4; 48],
                tag: [5; 16],
            }],
        }
    }

    /// Every field of a record and of a wrapped key passes to the client as it is.
    #[test]
    fn the_records_and_wrapped_keys_pass_to_the_client_field_for_field() {
        let opening = opening();

        let records = records_of(&opening);
        let wrapped = wrapped_keys_of(&opening);

        assert_eq!(
            records,
            [
                EpochRecord {
                    epoch: 1,
                    key_check: [1; 32],
                    previous_epoch: 0,
                    previous: Vec::new()
                },
                EpochRecord {
                    epoch: 2,
                    key_check: [2; 32],
                    previous_epoch: 1,
                    previous: vec![9; PREVIOUS_LENGTH]
                },
            ]
        );
        assert_eq!(
            wrapped,
            [BucketWrappedKey {
                enc: [3; 32],
                ciphertext: [4; 48],
                tag: [5; 16]
            }]
        );
    }

    #[test]
    fn the_client_s_keys_come_as_data_keys_in_their_order() {
        let keys = BucketKeys {
            chain_id: "aura-local-1".to_owned(),
            bucket_id: 42,
            keys: vec![
                BucketEpochKey {
                    epoch: 2,
                    key: Zeroizing::new([0x22; 32]),
                },
                BucketEpochKey {
                    epoch: 1,
                    key: Zeroizing::new([0x11; 32]),
                },
            ],
        };

        let answer = answer_of(keys);

        assert_eq!(answer.chain_id, "aura-local-1");
        assert_eq!(answer.bucket, BucketId::new(42));
        let given: Vec<(u64, [u8; 32])> = answer
            .keys
            .iter()
            .map(|key| (key.epoch, *key.key.as_bytes()))
            .collect();
        assert_eq!(given, [(2, [0x22; 32]), (1, [0x11; 32])]);
    }
}
