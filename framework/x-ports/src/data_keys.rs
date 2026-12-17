//! The data keys of XS3 (bucket epoch keys), held in memory only (decision X-6). They are not a
//! port: no host implements them, no router writes them, and they lie in no durable store,
//! neither on a disk nor in OPFS nor in an application directory. The core of `x` holds them
//! here, apart from the signer port, for at most [`DATA_KEY_LIFETIME`]. That the local store does
//! not accept them is a rule of decision X-37, not something these types enforce.
//!
//! # Who puts, who reads
//!
//! The host's [`PortSet`](crate::port_set::PortSet) owns the store, so it lives as long as the
//! host and its keys are wiped when the port set is dropped, also while a port of a call still
//! exists. A call reaches the store through [`CallDataKeys`] in its ports, in a query's and in a
//! command's alike, and a router can only read: [`CallDataKeys::with_key`]. Only the framework
//! puts a key, and by one path today: the opening of an owner bucket's keys,
//! [`CallDataKeys::open_bucket_keys`], which takes nothing but the bucket (XV-54). The framework
//! reads the bucket's records and wrapped keys from the chain of the call's network, asks the
//! port set's signer, and puts every key only after the host's key check confirmed the whole
//! answer against the records' `key_check`s (module `opening`). The signer and the key check are
//! the port set's, not the call's: a router's ports have the signer to read only, and the key
//! check is installed once by the host ([`PortSet::with_key_check`](crate::port_set::PortSet)),
//! with the s3 router's type, since `key_check` is computed by `xs3-format`, which only the s3
//! router may depend on (X-5). An opening is a read, so queries open too. The second path, in step
//! 20, is the key-service port (X-39): the epoch key of a `custody: platform` bucket, which has
//! no `key_check`, put after the signature of the service's answer, bound to the request's chain,
//! bucket and epoch. There is no third path: the vault walks the links of `previous` and answers
//! every epoch (XV-54), and x confirms each key. A router that tries to put does not compile (the
//! error is E0624, a private method), and one that opens can name no signer and no check (E0061):
//!
//! ```compile_fail,E0624
//! use x_ports::data_keys::{DataKey, DataKeyId, KEY_LENGTH};
//! use x_ports::port_set::CallPorts;
//!
//! fn router_puts(ports: &CallPorts, id: DataKeyId) {
//!     let _ = ports.data_keys.put(id, DataKey::from_bytes([0; KEY_LENGTH]));
//! }
//! ```
//!
//! The same router reads, which compiles; this example keeps the names of the one above honest,
//! since stable rustdoc does not check the error code of a `compile_fail` example:
//!
//! ```
//! use x_ports::data_keys::{DataKey, DataKeyId, KEY_LENGTH};
//! use x_ports::port_set::CallPorts;
//!
//! fn router_reads(ports: &CallPorts, id: DataKeyId) {
//!     let _ = ports.data_keys.with_key(id, |key| key.as_bytes().len());
//!     let _ = DataKey::from_bytes([0; KEY_LENGTH]);
//! }
//! ```
//!
//! A router opens with the bucket alone; its own signer or key check is no argument:
//!
//! ```compile_fail,E0061
//! use x_ports::data_keys::BucketId;
//! use x_ports::port_set::CallPorts;
//! use x_ports::signer::{KeyCheck, Signer};
//!
//! async fn router_opens_with_its_own(
//!     ports: &CallPorts,
//!     signer: &dyn Signer,
//!     check: &dyn KeyCheck,
//!     bucket: BucketId,
//! ) {
//!     let _ = ports.data_keys.open_bucket_keys(signer, check, bucket).await;
//! }
//! ```
//!
//! Nor can it reach what opens, the signer or the key check, from the call's data keys:
//!
//! ```compile_fail,E0616
//! use x_ports::port_set::CallPorts;
//!
//! fn router_takes_the_signer(ports: &CallPorts) {
//!     let _ = &ports.data_keys.opener;
//! }
//! ```
//!
//! ```
//! use x_ports::data_keys::BucketId;
//! use x_ports::port_set::CallPorts;
//!
//! async fn router_opens(ports: &CallPorts, bucket: BucketId) {
//!     let _ = ports.data_keys.open_bucket_keys(bucket).await;
//! }
//! ```
//!
//! # What a key is
//!
//! A key is named by the chain of the call's network, the bucket and the epoch, as a key of XS3
//! is (XS-27, XS-28, XS-72). The call's ports take the chain from the call's bound network, and
//! a router passes only a [`DataKeyId`], so a router can never read a key of another network:
//! the same bucket and epoch on two chains are two keys. A call that reaches no network
//! (`network = "none"`) neither puts nor reads: `network_required`.
//!
//! # How long, and how the bound is kept
//!
//! A key is held for 24 hours, measured twice: by the clock port's wall time and by its
//! monotonic time, and it is gone when either age reaches 24 hours. A monotonic clock may stand
//! still while a device sleeps, and the wall clock may be set back or forward; a key does not
//! outlive the first of them. Every read answers `None` for an expired key, and every put, every
//! read and [`PortSet::for_call`](crate::port_set::PortSet::for_call) removes the expired keys
//! and wipes them. What no access removes is a key that nobody touches: it is unreachable but
//! stays in memory, unwiped, until the next of those. A host that lives long should sweep on a
//! timer, and the bound of a key in memory is then 24 hours plus the timer's interval, apart
//! from the time a device spends asleep, which the wall time counts. What exists today is the
//! method [`PortSet::sweep_data_keys`](crate::port_set::PortSet::sweep_data_keys) and its
//! passthrough `CallFlow::sweep_data_keys` of `x-flow`, which a host can call; the timers of the
//! Flutter and browser engines (X-23) and of the S3 host (X-42), and the key-service port that
//! will put a key (X-39), are future work. The terminal's process lives for one call and
//! exits.
//!
//! # What keeps a key from leaking, and what does not
//!
//! [`DataKey`] has no `Clone`, `Copy`, `Serialize` or `Deserialize`, its `Debug` shows no bytes,
//! it is a box so a move copies a pointer, and it is wiped when it is dropped. The store gives
//! nothing out but a borrow that lasts for one closure, to encrypt or decrypt with. The borrow
//! cannot leave the closure:
//!
//! ```compile_fail
//! use x_ports::data_keys::DataKeyId;
//! use x_ports::port_set::CallPorts;
//!
//! fn the_borrow_escapes(ports: &CallPorts, id: DataKeyId) {
//!     let _ = ports.data_keys.with_key(id, |key| key);
//! }
//! ```
//!
//! ```
//! use x_ports::data_keys::DataKeyId;
//! use x_ports::port_set::CallPorts;
//!
//! fn the_borrow_stays(ports: &CallPorts, id: DataKeyId) {
//!     let _ = ports.data_keys.with_key(id, |key| key.as_bytes().len());
//! }
//! ```
//!
//! A key is not cloned, and not serialized or read from a serialization:
//!
//! ```compile_fail,E0599
//! use x_ports::data_keys::DataKey;
//!
//! fn copy_of(key: DataKey) -> DataKey {
//!     key.clone()
//! }
//! ```
//!
//! ```compile_fail,E0277
//! use x_ports::data_keys::DataKey;
//!
//! fn written(key: &DataKey) -> Result<String, serde_json::Error> {
//!     serde_json::to_string(key)
//! }
//! ```
//!
//! ```compile_fail,E0277
//! use x_ports::data_keys::DataKey;
//!
//! fn read_back(json: &str) -> Result<DataKey, serde_json::Error> {
//!     serde_json::from_str(json)
//! }
//! ```
//!
//! The same calls on what may be serialized compile:
//!
//! ```
//! use x_ports::data_keys::DataKey;
//!
//! fn written(key: &DataKey) -> Result<String, serde_json::Error> {
//!     serde_json::to_string(&key.as_bytes().len())
//! }
//!
//! fn read_back(json: &str) -> Result<usize, serde_json::Error> {
//!     serde_json::from_str(json)
//! }
//! ```
//!
//! This shape discourages a leak and does not forbid it: a closure that is lent the bytes can
//! copy them, as any code that holds a secret can, and so can a debugger or a dump of the
//! process's memory. The keys lie nowhere else, and that is all the shape promises. A key moved
//! by value is a pointer. [`DataKey::from_bytes`] takes its array by value, so the copy made to
//! pass it lies in the caller's frame, out of the reach of this crate and not wiped by it.

pub mod failures;
mod opening;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use x_core::Failure;
use zeroize::Zeroize;

use self::failures::DATA_KEY_EPOCH_INVALID;
pub(crate) use self::opening::Opener;
use crate::clock::{Clock, UnixTime};
use crate::port_set::BoundCall;
use crate::port_set::failures::CALL_ENDED;

/// How long a data key is held: at most 24 hours from the moment it was put (XS-31), by the wall
/// time and by the monotonic time alike. At exactly this age the key is gone.
pub const DATA_KEY_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);

/// The length of a data key, in bytes.
pub const KEY_LENGTH: usize = 32;

/// The number of a bucket, `bucket_id` of the chain: a `uint64` (XS-27).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BucketId(u64);

impl BucketId {
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for BucketId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// The number of a bucket's key, its `epoch`, which grows at every rotation: a `uint64` that
/// starts at 1, since epoch 0 has no key (XS-56).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Epoch(u64);

impl Epoch {
    /// The epoch `number`; `data_key_epoch_invalid` for 0.
    pub fn new(number: u64) -> Result<Self, Failure> {
        if number == 0 {
            return Err(DATA_KEY_EPOCH_INVALID.failure(
                "epoch 0 has no key: the epochs of a bucket start at 1, and a request for the \
                 key of epoch 0 is not asked of the store",
            ));
        }

        Ok(Self(number))
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Epoch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// What names a data key to a router: the bucket and the epoch of its key. The chain is the
/// call's network's, never the router's to choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DataKeyId {
    pub bucket: BucketId,
    pub epoch: Epoch,
}

impl DataKeyId {
    pub fn new(bucket: BucketId, epoch: Epoch) -> Self {
        Self { bucket, epoch }
    }
}

impl fmt::Display for DataKeyId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "bucket {} epoch {}", self.bucket, self.epoch)
    }
}

/// A data key: [`KEY_LENGTH`] bytes in a box, wiped when it is dropped. It has no `Clone`,
/// `Copy` or serde, and its `Debug` shows nothing; the bytes are reachable only by borrowing the
/// key.
pub struct DataKey {
    bytes: Box<[u8; KEY_LENGTH]>,
}

impl DataKey {
    /// The key of `bytes`, copied into the key's own box. The array is taken by value, so the copy
    /// made for the call is out of this crate's reach and is not wiped by it.
    pub fn from_bytes(bytes: [u8; KEY_LENGTH]) -> Self {
        let mut boxed = Box::new([0; KEY_LENGTH]);
        boxed.copy_from_slice(&bytes);

        Self { bytes: boxed }
    }

    /// The key of `bytes`, copied from a borrow into the key's own box, so no copy of it lies
    /// anywhere this crate does not wipe: for a caller that holds the bytes in memory it wipes.
    pub fn copy_of(bytes: &[u8; KEY_LENGTH]) -> Self {
        let mut boxed = Box::new([0; KEY_LENGTH]);
        boxed.copy_from_slice(bytes);

        Self { bytes: boxed }
    }

    /// The bytes, borrowed: to encrypt or decrypt with, and to nothing else.
    pub fn as_bytes(&self) -> &[u8; KEY_LENGTH] {
        &self.bytes
    }
}

impl fmt::Debug for DataKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DataKey(..)")
    }
}

impl Drop for DataKey {
    fn drop(&mut self) {
        #[cfg(test)]
        let first = self.bytes[0];

        self.bytes.zeroize();

        #[cfg(test)]
        wipes::record(first, self.bytes.iter().all(|byte| *byte == 0));
    }
}

/// A test's view of the wipes: the first byte each wiped key had, and whether it was all zeros
/// afterwards. It exists in the tests of this crate only, so no build gives the bytes out.
#[cfg(test)]
pub(crate) mod wipes {
    use std::cell::RefCell;

    thread_local! {
        static WIPED: RefCell<Vec<(u8, bool)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(first: u8, zeroed: bool) {
        WIPED.with_borrow_mut(|wiped| wiped.push((first, zeroed)));
    }

    /// The wipes since the last call, in order.
    pub(crate) fn take() -> Vec<(u8, bool)> {
        WIPED.with_borrow_mut(std::mem::take)
    }
}

/// What names a key in the store: the chain of the call's network, and the key's id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct StoredId {
    chain_id: String,
    id: DataKeyId,
}

/// A key and the two moments it was put at. The key is shared only with the closure that
/// borrows it, so a key removed while a closure still uses it is wiped as the closure ends.
struct Held {
    key: Rc<DataKey>,
    put_at_wall: UnixTime,
    put_at_monotonic: Duration,
}

impl Held {
    /// Whether the key is [`DATA_KEY_LIFETIME`] old at `wall` or at `monotonic`: the first of
    /// the two clocks to reach it decides. A wall time set back makes a negative age, which
    /// shortens nothing and lengthens nothing: the monotonic age still bounds the key.
    fn is_expired(&self, wall: UnixTime, monotonic: Duration) -> bool {
        let wall_age = nanoseconds(wall) - nanoseconds(self.put_at_wall);
        let wall_limit = i128::try_from(DATA_KEY_LIFETIME.as_nanos()).unwrap_or(i128::MAX);

        monotonic.saturating_sub(self.put_at_monotonic) >= DATA_KEY_LIFETIME
            || wall_age >= wall_limit
    }
}

fn nanoseconds(time: UnixTime) -> i128 {
    i128::from(time.seconds) * 1_000_000_000 + i128::from(time.nanoseconds)
}

/// The data keys of one host, in memory, by chain, bucket and epoch. The host's port set owns
/// the only one; the ports of a call hold it weakly. Dropping it wipes every key.
///
/// The store is not `Send`: an operation runs on one thread (decision X-8).
pub(crate) struct DataKeys {
    clock: Arc<dyn Clock>,
    held: RefCell<BTreeMap<StoredId, Held>>,
}

impl DataKeys {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            held: RefCell::new(BTreeMap::new()),
        }
    }

    /// Holds `key` under `id` on the chain `chain_id` from now on. A key held under them is
    /// replaced and wiped, and the new one starts its 24 hours.
    pub(crate) fn put(&self, chain_id: &str, id: DataKeyId, key: DataKey) {
        let (wall, monotonic) = (self.clock.now(), self.clock.monotonic());
        let mut held = self.held.borrow_mut();
        Self::remove_expired(&mut held, wall, monotonic);
        held.insert(
            StoredId {
                chain_id: chain_id.to_owned(),
                id,
            },
            Held {
                key: Rc::new(key),
                put_at_wall: wall,
                put_at_monotonic: monotonic,
            },
        );
    }

    /// Lends the key `id` of the chain `chain_id` to `use_key` and returns what it returns:
    /// `None` when none is held, or when it is 24 hours old. The borrow ends with the closure,
    /// and nothing borrowed from the key can be returned from it.
    pub(crate) fn with_key<R>(
        &self,
        chain_id: &str,
        id: DataKeyId,
        use_key: impl FnOnce(&DataKey) -> R,
    ) -> Option<R> {
        let (wall, monotonic) = (self.clock.now(), self.clock.monotonic());
        // The borrow of the map ends before the closure runs, so the closure may use the store.
        let key = {
            let mut held = self.held.borrow_mut();
            Self::remove_expired(&mut held, wall, monotonic);
            held.get(&StoredId {
                chain_id: chain_id.to_owned(),
                id,
            })
            .map(|held| held.key.clone())
        }?;

        Some(use_key(&key))
    }

    /// Removes the keys that expired and wipes them.
    pub(crate) fn sweep(&self) {
        let (wall, monotonic) = (self.clock.now(), self.clock.monotonic());
        Self::remove_expired(&mut self.held.borrow_mut(), wall, monotonic);
    }

    fn remove_expired(held: &mut BTreeMap<StoredId, Held>, wall: UnixTime, monotonic: Duration) {
        held.retain(|_, entry| !entry.is_expired(wall, monotonic));
    }
}

/// The data keys as the ports of a call have them, in a query's and in a command's alike: what a
/// router reads, and what only the framework puts. It holds the store weakly: only the port set
/// owns it, so the keys are gone with the port set, and a port a router kept reads nothing.
/// Only the port set builds one.
pub struct CallDataKeys {
    keys: Weak<DataKeys>,
    call: Rc<BoundCall>,
    /// What opens a bucket's keys: the call's chain reads, the port set's signer and the key
    /// check of the host. No router has any of them, and none is an argument of an opening.
    opener: Opener,
}

impl CallDataKeys {
    pub(crate) fn bound(keys: Weak<DataKeys>, call: Rc<BoundCall>, opener: Opener) -> Self {
        Self { keys, call, opener }
    }

    /// The store and the chain of the call's network, or why the call has none: `call_ended`
    /// once the call or the port set ended, `network_required` for a call that reaches no
    /// network.
    fn store_and_chain(&self) -> Result<(Rc<DataKeys>, String), Failure> {
        self.call.refuse_an_ended_call()?;
        let keys = self.keys.upgrade().ok_or_else(|| {
            CALL_ENDED.failure(
                "the port set the call's ports came from was dropped, and its data keys were \
                 wiped with it; nothing was read",
            )
        })?;
        let chain_id = self.call.network()?.chain_id.clone();

        Ok((keys, chain_id))
    }

    /// Lends the data key `id` of the chain of the call's network to `use_key`: `None` when none
    /// is held or it is 24 hours old. The borrow ends with the closure.
    pub fn with_key<R>(
        &self,
        id: DataKeyId,
        use_key: impl FnOnce(&DataKey) -> R,
    ) -> Result<Option<R>, Failure> {
        let (keys, chain_id) = self.store_and_chain()?;

        Ok(keys.with_key(&chain_id, id, use_key))
    }

    /// Puts `key` under `id` on the chain of the call's network. Only the framework calls it:
    /// [`CallDataKeys::open_bucket_keys`], after the key check confirmed the key.
    pub(crate) fn put(&self, id: DataKeyId, key: DataKey) -> Result<(), Failure> {
        let (keys, chain_id) = self.store_and_chain()?;
        keys.put(&chain_id, id, key);

        Ok(())
    }
}

/// What the unit tests of this module share (the substitute ports cannot be used here, since
/// `x-ports-substitute` depends on this crate). It lies inline, because R-13 reads the files of
/// `src/` for implementations of ports, and skips what is `#[cfg(test)]` in them.
#[cfg(test)]
mod test_support {
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Duration;

    use async_trait::async_trait;
    use x_core::network::LOCALNET;
    use x_core::{CallContext, CallContextOptions, Cancellation, Failure, KeyLabel, Network};

    use crate::clock::{Clock, UnixTime};
    use crate::network::{HttpAnswer, HttpCommand, HttpRead, NetworkRead};
    use crate::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
    use crate::randomness::Randomness;
    use crate::signer::{Approval, Approved, KeyInfo, Signer, SignerRead};

    /// Ports the tests never call: a set only holds them.
    pub(super) struct Unused;

    impl Randomness for Unused {
        fn bytes(&self, _length: usize) -> Result<Vec<u8>, Failure> {
            unreachable!("no test of this crate draws bytes")
        }
    }

    #[async_trait(?Send)]
    impl crate::files::FilesRead for Unused {
        async fn read(&self, _path: &str) -> Result<crate::files::FileChunks, Failure> {
            unreachable!("no test of this crate reads a file")
        }

        async fn read_from(
            &self,
            _path: &str,
            _offset: u64,
        ) -> Result<crate::files::FileChunks, Failure> {
            unreachable!("no test of this crate reads a file")
        }

        async fn stat(&self, _path: &str) -> Result<crate::files::FileStat, Failure> {
            unreachable!("no test of this crate looks at a file")
        }

        async fn list(&self, _directory: &str) -> Result<Vec<crate::files::FileEntry>, Failure> {
            unreachable!("no test of this crate lists a directory")
        }
    }

    #[async_trait(?Send)]
    impl crate::files::Files for Unused {
        async fn write(
            &self,
            _context: &CallContext,
            _path: &str,
            _chunks: crate::files::FileChunks,
        ) -> Result<crate::files::FileWritten, Failure> {
            unreachable!("no test of this crate writes a file")
        }

        async fn write_from(
            &self,
            _context: &CallContext,
            _part: &str,
            _offset: u64,
            _chunks: crate::files::FileChunks,
        ) -> Result<crate::files::FileWritten, Failure> {
            unreachable!("no test of this crate writes a file")
        }

        async fn promote(
            &self,
            _context: &CallContext,
            _part: &str,
            _target: &str,
        ) -> Result<crate::files::FileWritten, Failure> {
            unreachable!("no test of this crate writes a file")
        }

        async fn remove(&self, _context: &CallContext, _path: &str) -> Result<(), Failure> {
            unreachable!("no test of this crate removes a file")
        }
    }

    #[async_trait(?Send)]
    impl crate::connection::ConnectionRead for Unused {
        async fn open_reading(
            &self,
            _cancellation: &Cancellation,
            _request: crate::connection::ConnectionRequest,
        ) -> Result<crate::connection::OpeningAnswer, Failure> {
            unreachable!("no test of this crate opens a connection")
        }
    }

    #[async_trait(?Send)]
    impl crate::connection::Connection for Unused {
        async fn open_changing(
            &self,
            _context: &CallContext,
            _request: crate::connection::ConnectionRequest,
        ) -> Result<crate::connection::OpeningAnswer, Failure> {
            unreachable!("no test of this crate opens a connection")
        }
    }

    #[async_trait(?Send)]
    impl NetworkRead for Unused {
        async fn read(&self, _request: HttpRead) -> Result<HttpAnswer, Failure> {
            unreachable!("no test of this crate reads")
        }

        async fn pause(&self, _duration: Duration) {
            unreachable!("no test of this crate pauses")
        }
    }

    #[async_trait(?Send)]
    impl crate::network::Network for Unused {
        async fn command(
            &self,
            _context: &CallContext,
            _request: HttpCommand,
        ) -> Result<HttpAnswer, Failure> {
            unreachable!("no test of this crate sends")
        }
    }

    #[async_trait(?Send)]
    impl SignerRead for Unused {
        async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
            unreachable!("no test of this crate lists keys")
        }

        async fn key(&self, _label: &KeyLabel) -> Result<KeyInfo, Failure> {
            unreachable!("no test of this crate reads a key")
        }
    }

    #[async_trait(?Send)]
    impl Signer for Unused {
        async fn approve(&self, _approval: Approval) -> Result<Approved, Failure> {
            unreachable!("no test of this crate signs")
        }

        async fn open_bucket_keys(
            &self,
            opening: &crate::signer::BucketOpening,
        ) -> Result<crate::signer::OpenedAnswer, Failure> {
            let _ = opening;
            unreachable!("no test of this crate opens a bucket's keys")
        }
    }

    /// A clock whose wall time and monotonic time move apart, as on a device that sleeps (the
    /// monotonic time stops) and as when someone sets the wall time (it jumps either way).
    pub(super) struct Hand {
        wall_seconds: Mutex<i64>,
        monotonic: Mutex<Duration>,
    }

    impl Hand {
        pub(super) fn new() -> Arc<Self> {
            Arc::new(Self {
                wall_seconds: Mutex::new(1_796_731_200),
                monotonic: Mutex::new(Duration::ZERO),
            })
        }

        /// Both times move by `by`: time passes.
        pub(super) fn advance(&self, by: Duration) {
            self.advance_wall(by);
            self.advance_monotonic(by);
        }

        pub(super) fn advance_wall(&self, by: Duration) {
            *self
                .wall_seconds
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += i64::try_from(by.as_secs()).unwrap();
        }

        pub(super) fn set_wall_back(&self, by: Duration) {
            *self
                .wall_seconds
                .lock()
                .unwrap_or_else(PoisonError::into_inner) -= i64::try_from(by.as_secs()).unwrap();
        }

        pub(super) fn advance_monotonic(&self, by: Duration) {
            *self
                .monotonic
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += by;
        }
    }

    impl Clock for Hand {
        fn now(&self) -> UnixTime {
            UnixTime {
                seconds: *self
                    .wall_seconds
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
                nanoseconds: 0,
            }
        }

        fn monotonic(&self) -> Duration {
            *self
                .monotonic
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        }
    }

    /// A port set on `clock` and ports that are never called.
    pub(super) fn port_set_on(clock: &Arc<Hand>) -> PortSet {
        let unused = Rc::new(Unused);

        PortSet::new(SimplePorts {
            network: unused.clone(),
            clock: clock.clone(),
            files: unused.clone(),
            connection: unused.clone(),
            randomness: Arc::new(Unused),
            signer: unused,
        })
    }

    /// The localnet, and a network of another chain.
    pub(super) fn localnet() -> Network {
        Network::built_in(LOCALNET).expect("the localnet is built in")
    }

    /// The localnet's chain under another network's name.
    pub(super) fn same_chain_by_another_name() -> Network {
        Network {
            name: "alias".to_owned(),
            ..localnet()
        }
    }

    pub(super) fn another_chain() -> Network {
        Network {
            name: "other".to_owned(),
            chain_id: "other-1".to_owned(),
            ..localnet()
        }
    }

    /// One call of `port_set` on `network`.
    pub(super) fn call_on(port_set: &PortSet, network: Option<Network>) -> (CallPorts, CallLife) {
        port_set.for_call(CallBinding {
            network,
            context: Rc::new(CallContext::new(CallContextOptions {
                acting_key: None,
                named_keys: Vec::new(),
                cancellation: Cancellation::new(),
            })),
        })
    }
}

// The tests of the data keys' memory (decision X-6) on a clock whose wall time and monotonic
// time move apart. They lie here because only the framework puts a key: no value a router gets
// can do it, so no test outside this crate can either. The wipes are seen through the test-only
// hook of `wipes`; the router-side tests, which touch only what a router can, are in
// `tests/data_keys.rs`.
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::test_support::{
        Hand, another_chain, call_on, localnet, port_set_on, same_chain_by_another_name,
    };
    use super::*;
    use crate::port_set::CallPorts;

    fn id(bucket: u64, epoch: u64) -> DataKeyId {
        DataKeyId::new(BucketId::new(bucket), Epoch::new(epoch).unwrap())
    }

    fn key(fill: u8) -> DataKey {
        DataKey::from_bytes([fill; KEY_LENGTH])
    }

    /// The first byte of the key `id` as `ports` read it, `None` when none is held.
    fn first_byte(ports: &CallPorts, id: DataKeyId) -> Option<u8> {
        ports
            .data_keys
            .with_key(id, |key| key.as_bytes()[0])
            .unwrap()
    }

    const DAY: Duration = DATA_KEY_LIFETIME;
    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn the_lifetime_is_24_hours() {
        assert_eq!(DATA_KEY_LIFETIME, Duration::from_secs(24 * 60 * 60));
    }

    #[test]
    fn a_key_put_is_returned_within_24_hours_and_not_after() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));

        ports.data_keys.put(id(7, 1), key(0xA1)).unwrap();

        assert_eq!(first_byte(&ports, id(7, 1)), Some(0xA1));
        hand.advance(DAY - SECOND);
        assert_eq!(first_byte(&ports, id(7, 1)), Some(0xA1));
        hand.advance(SECOND);
        assert_eq!(first_byte(&ports, id(7, 1)), None);
        hand.advance(SECOND);
        assert_eq!(first_byte(&ports, id(7, 1)), None);
    }

    #[test]
    fn a_key_expires_when_the_wall_time_moves_24_hours_and_the_monotonic_time_stands_still() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(7, 1), key(0xA1)).unwrap();

        hand.advance_wall(DAY - SECOND);
        assert_eq!(first_byte(&ports, id(7, 1)), Some(0xA1));
        hand.advance_wall(SECOND);

        assert_eq!(first_byte(&ports, id(7, 1)), None);
        assert_eq!(wipes::take(), [(0xA1, true)]);
    }

    #[test]
    fn a_key_expires_when_the_monotonic_time_moves_24_hours_and_the_wall_time_stands_still() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(7, 1), key(0xA1)).unwrap();

        hand.advance_monotonic(DAY - SECOND);
        assert_eq!(first_byte(&ports, id(7, 1)), Some(0xA1));
        hand.advance_monotonic(SECOND);

        assert_eq!(first_byte(&ports, id(7, 1)), None);
        assert_eq!(wipes::take(), [(0xA1, true)]);
    }

    #[test]
    fn setting_the_wall_time_back_does_not_lengthen_a_key_s_life() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(7, 1), key(0xA1)).unwrap();

        hand.set_wall_back(DAY);
        hand.advance_monotonic(DAY - SECOND);
        assert_eq!(first_byte(&ports, id(7, 1)), Some(0xA1));
        hand.advance_monotonic(SECOND);

        assert_eq!(first_byte(&ports, id(7, 1)), None);
    }

    #[test]
    fn an_expired_key_is_removed_and_wiped_on_access() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(1, 1), key(0xE1)).unwrap();
        ports.data_keys.put(id(1, 2), key(0xE2)).unwrap();
        hand.advance(DAY - SECOND);
        ports.data_keys.put(id(1, 3), key(0xE3)).unwrap();
        assert_eq!(wipes::take(), []);

        hand.advance(SECOND);
        // The access names a third key, and still removes the two that expired.
        assert_eq!(first_byte(&ports, id(1, 3)), Some(0xE3));

        assert_eq!(wipes::take(), [(0xE1, true), (0xE2, true)]);
    }

    #[test]
    fn a_put_removes_the_keys_that_expired() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(1, 1), key(0xA1)).unwrap();
        hand.advance(DAY);

        ports.data_keys.put(id(1, 2), key(0xA2)).unwrap();

        assert_eq!(wipes::take(), [(0xA1, true)]);
    }

    #[test]
    fn a_sweep_wipes_the_keys_that_expired_without_any_access() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(1, 1), key(0xB1)).unwrap();
        hand.advance(DAY - SECOND);
        port_set.sweep_data_keys();
        assert_eq!(wipes::take(), []);

        hand.advance(SECOND);
        port_set.sweep_data_keys();

        assert_eq!(wipes::take(), [(0xB1, true)]);
    }

    #[test]
    fn a_new_call_sweeps_the_keys_that_expired() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(1, 1), key(0xC1)).unwrap();
        drop(life);
        hand.advance(DAY);
        assert_eq!(wipes::take(), []);

        let (_next, _next_life) = call_on(&port_set, Some(localnet()));

        assert_eq!(wipes::take(), [(0xC1, true)]);
    }

    #[test]
    fn keys_of_two_buckets_or_epochs_do_not_mix() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));

        ports.data_keys.put(id(1, 1), key(0x11)).unwrap();
        ports.data_keys.put(id(1, 2), key(0x12)).unwrap();
        ports.data_keys.put(id(2, 1), key(0x21)).unwrap();

        assert_eq!(first_byte(&ports, id(1, 1)), Some(0x11));
        assert_eq!(first_byte(&ports, id(1, 2)), Some(0x12));
        assert_eq!(first_byte(&ports, id(2, 1)), Some(0x21));
        assert_eq!(first_byte(&ports, id(2, 2)), None);
    }

    #[test]
    fn a_key_put_on_one_network_is_not_read_on_another() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (on_a, _life_a) = call_on(&port_set, Some(localnet()));
        let (on_b, _life_b) = call_on(&port_set, Some(another_chain()));

        on_a.data_keys.put(id(7, 1), key(0xAA)).unwrap();

        assert_eq!(first_byte(&on_a, id(7, 1)), Some(0xAA));
        assert_eq!(first_byte(&on_b, id(7, 1)), None);
        on_b.data_keys.put(id(7, 1), key(0xBB)).unwrap();
        assert_eq!(first_byte(&on_a, id(7, 1)), Some(0xAA));
        assert_eq!(first_byte(&on_b, id(7, 1)), Some(0xBB));
    }

    #[test]
    fn a_network_of_another_name_on_the_same_chain_shares_the_key() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (on_local, _life) = call_on(&port_set, Some(localnet()));
        let (on_alias, _alias_life) = call_on(&port_set, Some(same_chain_by_another_name()));

        on_local.data_keys.put(id(7, 1), key(0xAA)).unwrap();

        // The key is named by the chain's id, not by the network's name.
        assert_eq!(first_byte(&on_alias, id(7, 1)), Some(0xAA));
    }

    #[test]
    fn a_call_without_a_network_puts_and_reads_no_key() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, None);

        let put = ports.data_keys.put(id(7, 1), key(0xAA)).unwrap_err();
        let read = ports.data_keys.with_key(id(7, 1), |_| ()).unwrap_err();

        assert_eq!(put.code, "network_required");
        assert_eq!(read.code, "network_required");
    }

    #[test]
    fn a_key_put_again_wipes_the_old_one_and_starts_its_time_anew() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(1, 1), key(0xB1)).unwrap();
        hand.advance(DAY - SECOND);

        ports.data_keys.put(id(1, 1), key(0xB2)).unwrap();

        assert_eq!(wipes::take(), [(0xB1, true)]);
        hand.advance(Duration::from_secs(60));
        assert_eq!(first_byte(&ports, id(1, 1)), Some(0xB2));
    }

    #[test]
    fn the_keys_outlive_the_calls_of_one_port_set() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(3, 9), key(0x39)).unwrap();
        drop(life);
        drop(ports);

        let (next, _next_life) = call_on(&port_set, Some(localnet()));

        assert_eq!(first_byte(&next, id(3, 9)), Some(0x39));
    }

    #[test]
    fn another_port_set_does_not_see_the_keys() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let other = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        let (other_ports, _other_life) = call_on(&other, Some(localnet()));

        ports.data_keys.put(id(3, 9), key(0x39)).unwrap();

        assert_eq!(first_byte(&other_ports, id(3, 9)), None);
    }

    #[test]
    fn a_query_reads_the_keys_a_command_put() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, _life) = call_on(&port_set, Some(localnet()));
        let query = ports.read();

        ports.data_keys.put(id(5, 5), key(0x55)).unwrap();

        let first = query
            .data_keys
            .with_key(id(5, 5), |key| key.as_bytes()[0])
            .unwrap();
        assert_eq!(first, Some(0x55));
    }

    #[test]
    fn the_ports_of_an_ended_call_refuse_the_keys_and_the_set_keeps_them() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(5, 5), key(0x55)).unwrap();

        drop(life);

        assert_eq!(
            ports.data_keys.put(id(5, 6), key(0x56)).unwrap_err().code,
            "call_ended"
        );
        assert_eq!(
            ports.data_keys.with_key(id(5, 5), |_| ()).unwrap_err().code,
            "call_ended"
        );
        let (next, _next_life) = call_on(&port_set, Some(localnet()));
        assert_eq!(first_byte(&next, id(5, 5)), Some(0x55));
        assert_eq!(first_byte(&next, id(5, 6)), None);
    }

    #[test]
    fn dropping_the_port_set_wipes_the_keys_even_while_a_call_port_survives() {
        let hand = Hand::new();
        let port_set = port_set_on(&hand);
        let (ports, life) = call_on(&port_set, Some(localnet()));
        ports.data_keys.put(id(4, 2), key(0x4F)).unwrap();
        drop(life);
        assert_eq!(wipes::take(), []);

        drop(port_set);

        assert_eq!(wipes::take(), [(0x4F, true)]);
        assert_eq!(
            ports.data_keys.with_key(id(4, 2), |_| ()).unwrap_err().code,
            "call_ended"
        );
    }

    #[test]
    fn dropping_the_store_wipes_every_key() {
        let hand = Hand::new();
        let keys = DataKeys::new(hand);
        keys.put("chain-1", id(1, 1), key(0xC1));
        keys.put("chain-1", id(2, 1), key(0xC2));

        drop(keys);

        assert_eq!(wipes::take(), [(0xC1, true), (0xC2, true)]);
    }

    #[test]
    fn the_closure_of_a_key_that_expires_meanwhile_still_holds_it_and_the_wipe_follows() {
        let hand = Hand::new();
        let keys = DataKeys::new(hand.clone());
        keys.put("chain-1", id(1, 1), key(0xD1));

        let seen = keys.with_key("chain-1", id(1, 1), |borrowed| {
            hand.advance(DAY);
            // A nested access removes the key from the store, but not under the borrower.
            assert_eq!(keys.with_key("chain-1", id(1, 1), |_| ()), None);
            assert_eq!(wipes::take(), []);

            borrowed.as_bytes()[0]
        });

        assert_eq!(seen, Some(0xD1));
        assert_eq!(wipes::take(), [(0xD1, true)]);
    }

    #[test]
    fn a_key_shows_no_bytes_in_debug() {
        assert_eq!(format!("{:?}", key(0x5A)), "DataKey(..)");
    }

    #[test]
    fn a_key_is_a_box_so_a_move_copies_a_pointer_and_not_the_bytes() {
        assert_eq!(size_of::<DataKey>(), size_of::<usize>());
    }

    #[test]
    fn epoch_0_has_no_key() {
        let refused = Epoch::new(0).unwrap_err();

        assert_eq!(refused.code, "data_key_epoch_invalid");
        assert!(refused.message.contains("epoch 0"), "{}", refused.message);
        assert_eq!(Epoch::new(1).unwrap().get(), 1);
    }
}
