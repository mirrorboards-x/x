//! The opening of an owner bucket's epoch keys (decision X-12, xvault-spec XV-54, xs3-spec XS-54):
//! the signer's second call, [`Signer::open_bucket_keys`](super::Signer::open_bucket_keys), which
//! gives data keys and no signature, so it is no [`Approval`](super::Approval) and has a closed
//! list of codes of its own ([`failures::OPEN_BUCKET_KEYS`](super::failures::OPEN_BUCKET_KEYS)).
//!
//! x gives a [`BucketOpening`]: the chain of the call's network, the bucket, the records of its
//! epochs as the chain keeps them, and the wrapped keys of the current epoch, the highest. The
//! signer opens one wrapped key with a key of its own, follows `previous` down the records and
//! answers, raw, with an [`OpenedAnswer`]: the chain of the key that opened, which is its own to
//! name, and the key of every epoch the links reach, from the current down.
//!
//! x believes no answer, and no signer can skip the check: [`Signer::open_bucket_keys`] has no
//! [`KeyCheck`], and the one function [`open_bucket_keys`] does everything else. It checks the
//! opening ([`BucketOpening::check`], `approval_invalid`, before any signer is asked); calls the
//! signer; and passes the answer through [`OpenedKeys::checked`], the only way to an
//! [`OpenedKeys`]: the chain of the key that opened must be the bucket's
//! (`key_for_another_chain`); the answer must be of the bucket asked, and its epochs exactly those
//! the links reach from the current epoch, no more and no fewer (`answer_unreadable`, XV-54); and
//! each key must be the one its record's `key_check` confirms, as the caller's [`KeyCheck`] says
//! (`answer_unreadable` too: the signer should have found it). A signer refuses a key of the
//! current epoch that its record does not confirm itself, `approval_invalid`, as the vault does.
//! The keys stay in memory (decision X-6): this function puts none, and
//! [`CallDataKeys::open_bucket_keys`](crate::data_keys::CallDataKeys::open_bucket_keys), which
//! calls it with the port set's signer and key check, puts the keys it gives.
//!
//! `key_check` is computed by the format of XS3 (`xs3-format`), which only the s3 router may
//! depend on (X-5). So [`KeyCheck`] is a trait of this crate, the caller supplies it, and the
//! router implements it with the format; no signer and no part of `x-ports` needs the format.
//!
//! [`EpochRecord`] is the record of an epoch as the signer reads it. The vault's client takes the
//! format's own record, which it re-exports as `xvault_client::EpochRecord`; `x-ports-xvault`
//! converts between the two in its module `bucket_keys`, the one place that knows the vault's
//! type, so a change of it touches that module only.

use std::collections::BTreeSet;

use x_core::Failure;

use super::Signer;
use super::failures::{ANSWER_UNREADABLE, APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN};
use crate::data_keys::{BucketId, DataKey, DataKeyId, Epoch};

/// The most wrapped keys an opening holds: a bucket has far fewer recipients, and the vault
/// refuses a message past its limit.
pub const MAX_WRAPPED_KEYS: usize = 1024;

/// The length of `previous`, the link of an epoch to the one before it, in bytes (XS-54).
pub const PREVIOUS_LENGTH: usize = 72;

/// The record of an epoch of a bucket on the chain: its key check, and the epoch its link names.
/// Epoch 1 has `previous_epoch` 0 and no `previous`; every other epoch has both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochRecord {
    pub epoch: u64,
    pub key_check: [u8; 32],
    pub previous_epoch: u64,
    /// [`PREVIOUS_LENGTH`] bytes; empty in epoch 1.
    pub previous: Vec<u8>,
}

/// A wrapped key as the chain keeps it (XS-28): the encapsulated key, the ciphertext and the tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrappedKey {
    pub enc: [u8; 32],
    pub ciphertext: [u8; 48],
    pub tag: [u8; 16],
}

/// What x asks a signer to open: the keys of the epochs of the bucket `bucket` of the chain
/// `chain_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketOpening {
    /// The chain of the call's network, the bucket's.
    pub chain_id: String,
    pub bucket: BucketId,
    /// The records of the bucket's epochs, the current one among them.
    pub records: Vec<EpochRecord>,
    /// The wrapped keys of the current epoch.
    pub wrapped_keys: Vec<WrappedKey>,
}

impl BucketOpening {
    /// The current epoch, the highest of the records, once the opening checks: `approval_invalid`
    /// for no chain, no record, no wrapped key, an epoch 0, two records of one epoch, a record of
    /// epoch 1 with a link, and a record of another epoch without one that is [`PREVIOUS_LENGTH`]
    /// bytes long and names a lower epoch the records hold. [`open_bucket_keys`] checks it before
    /// any signer is asked.
    pub fn check(&self) -> Result<Epoch, Failure> {
        let invalid = |problem: String| {
            APPROVAL_INVALID.failure(format!("the opening is not one to give: {problem}"))
        };

        if self.chain_id.is_empty() {
            return Err(invalid("it names no chain".to_owned()));
        }
        if self.wrapped_keys.is_empty() {
            return Err(invalid("it holds no wrapped key".to_owned()));
        }
        if self.wrapped_keys.len() > MAX_WRAPPED_KEYS {
            return Err(invalid(format!(
                "it holds {} wrapped keys, more than {MAX_WRAPPED_KEYS}",
                self.wrapped_keys.len()
            )));
        }
        let mut epochs = BTreeSet::new();
        for record in &self.records {
            if record.epoch == 0 {
                return Err(invalid("epoch 0 has no record".to_owned()));
            }
            if !epochs.insert(record.epoch) {
                return Err(invalid(format!(
                    "it holds two records of epoch {}",
                    record.epoch
                )));
            }
        }
        let Some(current) = epochs.last().copied() else {
            return Err(invalid("it holds no record".to_owned()));
        };

        for record in &self.records {
            let epoch = record.epoch;
            if epoch == 1 {
                if record.previous_epoch != 0 || !record.previous.is_empty() {
                    return Err(invalid("the record of epoch 1 has a link".to_owned()));
                }
                continue;
            }
            if record.previous.len() != PREVIOUS_LENGTH {
                return Err(invalid(format!(
                    "the link of epoch {epoch} is {} bytes, not {PREVIOUS_LENGTH}",
                    record.previous.len()
                )));
            }
            if record.previous_epoch >= epoch || !epochs.contains(&record.previous_epoch) {
                return Err(invalid(format!(
                    "the link of epoch {epoch} names epoch {}, which is no lower epoch of the \
                     records",
                    record.previous_epoch
                )));
            }
        }

        Epoch::new(current)
    }

    /// The epochs the links reach from the current epoch, from the current down: the epoch of
    /// the highest record, the epoch its link names, and so on to a record without one. An
    /// opening that [`BucketOpening::check`] passed has links that go down through its records.
    fn linked_epochs(&self) -> Vec<u64> {
        let mut epochs = Vec::new();
        let mut next = self.records.iter().map(|record| record.epoch).max();
        while let Some(epoch) = next {
            epochs.push(epoch);
            // The walk goes only down, so it ends even on a record that links to itself or up.
            next = self
                .records
                .iter()
                .find(|record| record.epoch == epoch)
                .map(|record| record.previous_epoch)
                .filter(|previous| *previous != 0 && *previous < epoch);
        }

        epochs
    }
}

/// Whether a key is the one a record's `key_check` confirms. The format of XS3 computes it
/// (XS-54); the caller of the opening supplies it.
pub trait KeyCheck {
    /// Whether `key` is the key of epoch `id.epoch` of bucket `id.bucket` on the chain
    /// `chain_id` whose `key_check` is `key_check`.
    fn confirms(&self, chain_id: &str, id: DataKeyId, key: &DataKey, key_check: &[u8; 32]) -> bool;
}

/// The key of an epoch as a signer answers: the epoch, which x checks.
#[derive(Debug)]
pub struct AnsweredKey {
    pub epoch: u64,
    pub key: DataKey,
}

/// What a signer answers to an opening, before x checked it: [`OpenedKeys::checked`].
#[derive(Debug)]
pub struct OpenedAnswer {
    /// The chain of the key that opened the wrapped key.
    pub chain_id: String,
    pub bucket: BucketId,
    /// The key of every epoch the links reach, from the current down.
    pub keys: Vec<AnsweredKey>,
}

/// The key of an epoch whose `key_check` x confirmed.
#[derive(Debug)]
pub struct OpenedKey {
    pub epoch: Epoch,
    pub key: DataKey,
}

/// The keys of an opening that x checked, from the current epoch down; only
/// [`OpenedKeys::checked`] makes them.
#[derive(Debug)]
pub struct OpenedKeys {
    chain_id: String,
    bucket: BucketId,
    keys: Vec<OpenedKey>,
}

/// Opens the keys of `opening` with `signer`, and gives only keys x checked: the opening checks
/// ([`BucketOpening::check`]), the signer answers, and [`OpenedKeys::checked`] checks the answer
/// against `check`. The one way to opened keys, so no signer's answer skips a check.
pub async fn open_bucket_keys(
    signer: &dyn Signer,
    opening: &BucketOpening,
    check: &dyn KeyCheck,
) -> Result<OpenedKeys, Failure> {
    opening.check()?;
    let answer = signer.open_bucket_keys(opening).await?;

    OpenedKeys::checked(opening, check, answer)
}

impl OpenedKeys {
    /// The keys of `answer` to `opening`, once x checked them against `check`; see the module
    /// for what is checked and the code of each refusal. The chain and the bucket of the keys
    /// are the opening's.
    pub fn checked(
        opening: &BucketOpening,
        check: &dyn KeyCheck,
        answer: OpenedAnswer,
    ) -> Result<Self, Failure> {
        opening.check()?;
        let unreadable = |problem: String| {
            ANSWER_UNREADABLE.failure(format!("the signer's answer to an opening: {problem}"))
        };

        if answer.chain_id != opening.chain_id {
            return Err(KEY_FOR_ANOTHER_CHAIN.failure(format!(
                "the key that opened the bucket {} signs for the chain {}, and the bucket is of \
                 the chain {}",
                opening.bucket, answer.chain_id, opening.chain_id
            )));
        }
        if answer.bucket != opening.bucket {
            return Err(unreadable(format!(
                "it is of the bucket {}, and x asked for {}",
                answer.bucket, opening.bucket
            )));
        }
        let linked = opening.linked_epochs();
        let answered: Vec<u64> = answer.keys.iter().map(|key| key.epoch).collect();
        if answered != linked {
            return Err(unreadable(format!(
                "its keys are of the epochs {answered:?}, and the links of the records reach \
                 {linked:?}"
            )));
        }

        let mut keys = Vec::with_capacity(answer.keys.len());
        for answered in answer.keys {
            let record = opening
                .records
                .iter()
                .find(|record| record.epoch == answered.epoch)
                .ok_or_else(|| unreadable(format!("epoch {} is no record's", answered.epoch)))?;
            let epoch = Epoch::new(answered.epoch)?;
            let id = DataKeyId::new(opening.bucket, epoch);
            if !check.confirms(&opening.chain_id, id, &answered.key, &record.key_check) {
                return Err(unreadable(format!(
                    "the key of epoch {epoch} of the bucket {} is not the one its key check \
                     confirms",
                    opening.bucket
                )));
            }
            keys.push(OpenedKey {
                epoch,
                key: answered.key,
            });
        }

        Ok(Self {
            chain_id: opening.chain_id.clone(),
            bucket: opening.bucket,
            keys,
        })
    }

    /// The chain of the key that opened, which is the bucket's.
    pub fn chain_id(&self) -> &str {
        &self.chain_id
    }

    pub fn bucket(&self) -> BucketId {
        self.bucket
    }

    /// The keys, from the current epoch down.
    pub fn keys(&self) -> &[OpenedKey] {
        &self.keys
    }

    /// The keys, to move into the store of data keys.
    pub fn into_keys(self) -> Vec<OpenedKey> {
        self.keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(epoch: u64, previous_epoch: u64) -> EpochRecord {
        EpochRecord {
            epoch,
            key_check: [0; 32],
            previous_epoch,
            previous: if previous_epoch == 0 {
                Vec::new()
            } else {
                vec![0; PREVIOUS_LENGTH]
            },
        }
    }

    fn opening(records: Vec<EpochRecord>) -> BucketOpening {
        BucketOpening {
            chain_id: "aura-local-1".to_owned(),
            bucket: BucketId::new(42),
            records,
            wrapped_keys: vec![WrappedKey {
                enc: [0; 32],
                ciphertext: [0; 48],
                tag: [0; 16],
            }],
        }
    }

    /// The walk goes only down, so a record that links to itself or upward ends it instead of
    /// looping, whatever the opening's check says.
    #[test]
    fn the_walk_of_the_links_ends_on_a_record_that_links_to_itself_or_up() {
        let self_linked = opening(vec![record(1, 0), record(2, 2)]);
        let upward = opening(vec![record(1, 2), record(2, 1)]);

        assert_eq!(self_linked.linked_epochs(), [2]);
        assert_eq!(upward.linked_epochs(), [2, 1]);
        assert_eq!(
            opening(vec![record(1, 0), record(3, 1)]).linked_epochs(),
            [3, 1]
        );
    }

    /// The opening's check refuses the self-linked record before any walk.
    #[test]
    fn a_self_linked_record_does_not_check() {
        let self_linked = opening(vec![record(1, 0), record(2, 2)]);

        assert_eq!(self_linked.check().unwrap_err().code, "approval_invalid");
    }
}
