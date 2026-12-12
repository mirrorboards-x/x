//! The one path that puts an owner bucket's keys (decision X-6, X-12, xvault-spec XV-54): the
//! opening, [`CallDataKeys::open_bucket_keys`]. A call gives nothing but the bucket; everything
//! that decides what is believed comes from the port set (decision X-6: only the framework
//! puts):
//!
//! - the records of the bucket's epochs and the wrapped keys of its current epoch, from the chain
//!   of the call's network, read through the call's own chain reads;
//! - the signer of the port set, which opens, and which no router has in its ports (a router's
//!   ports have the signer to read only);
//! - the key check the host installed ([`PortSet::with_key_check`](crate::port_set::PortSet)),
//!   which the s3 router's format supplies (X-5).
//!
//! [`open_bucket_keys`] opens and checks the whole answer, so no key is put before every key is
//! confirmed by its record's `key_check`, and a refusal leaves nothing stored. An opening is a
//! read (XV-54), so queries open too. The keys of a `custody: platform` bucket have no
//! `key_check`; the key service's path (X-39, step 20) puts them after the signature of its
//! answer, and there is no other path.

use std::rc::Rc;

use x_core::Failure;

use aura_chain_sdk::aura::identity::v1::Custody;
use aura_chain_sdk::aura::xs3::v1::{EpochKey, WrappedKeys};

use super::failures::{BUCKET_CUSTODY_NOT_OWNER, BUCKET_HAS_NO_KEY};
use super::{BucketId, CallDataKeys, DataKeyId, Epoch};
use crate::chain::ChainRead;
use crate::chain::failures::NODE_ANSWER_UNREADABLE;
use crate::chain::xs3::failures::BUCKET_MISSING;
use crate::chain::xs3::{bucket as bucket_record, epoch_keys, wrapped_keys};
use crate::port_set::failures::PORT_UNAVAILABLE;
use crate::signer::bucket_keys::{EpochRecord, WrappedKey};
use crate::signer::{BucketOpening, KeyCheck, Signer, open_bucket_keys};

/// What opens a bucket's keys, held by the ports of a call and by no router.
pub(crate) struct Opener {
    pub(crate) chain: Rc<ChainRead>,
    pub(crate) signer: Rc<dyn Signer>,
    pub(crate) key_check: Option<Rc<dyn KeyCheck>>,
}

impl CallDataKeys {
    /// Opens the keys of the bucket `bucket` of the chain of the call's network and puts every one,
    /// from the current epoch down, which it returns: the epochs the links of `previous` reach
    /// (XV-54). The bucket, its records and its wrapped keys come from the chain, the keys from
    /// the port set's signer, and each key is put only after the key check the host installed
    /// confirmed the whole answer, so a refusal stores nothing.
    ///
    /// The records and the wrapped keys are two reads, and a rotation can fall between them: the
    /// pair is read once more when their epochs differ, and a pair that still differs is
    /// `node_answer_unreadable`, as is any record off the shape of XS3.
    ///
    /// Before the signer is asked: `network_required` for a call without a network and
    /// `call_ended` after its end; `port_unavailable` when the host installed no key check;
    /// `bucket_not_found`; `bucket_custody_not_owner` for a platform bucket (its key comes from
    /// the key service); `bucket_has_no_key` for an owner bucket at epoch 0 (XS-56); the chain's
    /// own codes for a failed read, `chain_id_mismatch` among them. After: the codes of
    /// [`OPEN_BUCKET_KEYS`](crate::signer::failures::OPEN_BUCKET_KEYS).
    pub async fn open_bucket_keys(&self, bucket: BucketId) -> Result<Vec<Epoch>, Failure> {
        let (_, chain_id) = self.store_and_chain()?;
        let key_check = self.opener.key_check.as_ref().ok_or_else(|| {
            PORT_UNAVAILABLE.failure(
                "the host installed no key check (`PortSet::with_key_check`), which opening a \
                 bucket's keys needs; nothing was read, opened or stored",
            )
        })?;
        let chain = &self.opener.chain;
        let record = bucket_record(chain, bucket.get())
            .await?
            .ok_or_else(|| BUCKET_MISSING.failure(format!("the chain has no bucket {bucket}")))?;
        if record.bucket.custody != Custody::Owner as i32 {
            return Err(BUCKET_CUSTODY_NOT_OWNER
                .failure(format!("the bucket {bucket} is not of custody owner")));
        }
        if record.bucket.epoch == 0 {
            return Err(BUCKET_HAS_NO_KEY.failure(format!("the bucket {bucket} is at epoch 0")));
        }

        // A rotation between the two reads is a normal race: read the pair once more.
        let mut pair = read_pair(chain, bucket).await?;
        if !pair.agrees() {
            pair = read_pair(chain, bucket).await?;
        }
        let opening = pair.opening(chain_id, bucket)?;

        let opened =
            open_bucket_keys(self.opener.signer.as_ref(), &opening, key_check.as_ref()).await?;

        // `put` finds out if the call ended while the signer waited for its owner.
        let mut put = Vec::new();
        for opened in opened.into_keys() {
            self.put(DataKeyId::new(bucket, opened.epoch), opened.key)?;
            put.push(opened.epoch);
        }

        Ok(put)
    }
}

/// The records of a bucket's epochs and the wrapped keys of its current epoch, as two reads of
/// the chain gave them.
struct Pair {
    records: Vec<EpochKey>,
    wrapped: WrappedKeys,
}

async fn read_pair(chain: &ChainRead, bucket: BucketId) -> Result<Pair, Failure> {
    let records = epoch_keys(chain, bucket.get()).await?;
    let wrapped = wrapped_keys(chain, bucket.get()).await?;

    Ok(Pair { records, wrapped })
}

impl Pair {
    /// Whether the wrapped keys are of the epoch the records end at.
    fn agrees(&self) -> bool {
        self.records.iter().map(|record| record.epoch).max() == Some(self.wrapped.epoch)
    }

    /// The opening of `bucket` on `chain_id` the pair makes: `node_answer_unreadable` for a pair
    /// that disagrees, a key check or a wrapped key of the wrong size, or records the opening's own
    /// check refuses (they are the chain's, not the caller's).
    fn opening(self, chain_id: String, bucket: BucketId) -> Result<BucketOpening, Failure> {
        let unreadable = |problem: String| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the records of the keys of the bucket {bucket}: {problem}"
            ))
        };
        if !self.agrees() {
            return Err(unreadable(format!(
                "the wrapped keys are of epoch {}, and the records end at epoch {:?}, also at the \
                 second read: the bucket was rotated again",
                self.wrapped.epoch,
                self.records.iter().map(|record| record.epoch).max()
            )));
        }
        let records = self
            .records
            .into_iter()
            .map(|record| {
                Ok(EpochRecord {
                    epoch: record.epoch,
                    key_check: record.key_check.as_ref().try_into().map_err(|_| {
                        unreadable(format!(
                            "the key check of epoch {} is not 32 bytes",
                            record.epoch
                        ))
                    })?,
                    previous_epoch: record.previous_epoch,
                    previous: record.previous.to_vec(),
                })
            })
            .collect::<Result<_, Failure>>()?;
        let wrapped_keys = self
            .wrapped
            .wrapped_keys
            .into_iter()
            .map(|key| {
                let wrong = |what: &str| {
                    unreadable(format!("a wrapped key's {what} is not the size of XS-28"))
                };
                Ok(WrappedKey {
                    enc: key.enc.as_ref().try_into().map_err(|_| wrong("enc"))?,
                    ciphertext: key
                        .ciphertext
                        .as_ref()
                        .try_into()
                        .map_err(|_| wrong("ciphertext"))?,
                    tag: key.tag.as_ref().try_into().map_err(|_| wrong("tag"))?,
                })
            })
            .collect::<Result<_, Failure>>()?;
        let opening = BucketOpening {
            chain_id,
            bucket,
            records,
            wrapped_keys,
        };
        opening
            .check()
            .map_err(|refused| unreadable(refused.message))?;

        Ok(opening)
    }
}

#[cfg(test)]
mod tests {
    use aura_chain_sdk::aura::xs3::v1::WrappedKey as ChainWrappedKey;

    use super::*;

    fn record(epoch: u64, previous_epoch: u64) -> EpochKey {
        EpochKey {
            epoch,
            key_check: vec![0; 32].into(),
            previous: if previous_epoch == 0 {
                Vec::new().into()
            } else {
                vec![0; 72].into()
            },
            previous_epoch,
        }
    }

    fn pair(records: Vec<EpochKey>, epoch: u64) -> Pair {
        Pair {
            records,
            wrapped: WrappedKeys {
                epoch,
                wrapped_keys: vec![ChainWrappedKey {
                    enc: vec![0; 32].into(),
                    ciphertext: vec![0; 48].into(),
                    tag: vec![0; 16].into(),
                }],
            },
        }
    }

    /// Records the chain gave off the shape of XS3 are the node's fault, not the caller's:
    /// `node_answer_unreadable`, where the opening's own check says `approval_invalid`.
    #[test]
    fn records_off_their_shape_are_a_node_answer_unreadable() {
        let shaped =
            pair(vec![record(1, 0), record(2, 1)], 2).opening("a-1".to_owned(), BucketId::new(1));
        assert!(shaped.is_ok());

        for (case, records) in [
            (
                "a link to an epoch the records lack",
                vec![record(1, 0), record(2, 7)],
            ),
            (
                "a link to the epoch itself",
                vec![record(1, 0), record(2, 2)],
            ),
            ("epoch 1 with a link", vec![record(1, 1)]),
            ("two records of one epoch", vec![record(1, 0), record(1, 0)]),
        ] {
            let epoch = records.iter().map(|record| record.epoch).max().unwrap();
            let refused = pair(records, epoch)
                .opening("a-1".to_owned(), BucketId::new(1))
                .unwrap_err();

            assert_eq!(refused.code, "node_answer_unreadable", "{case}");
        }
    }
}
