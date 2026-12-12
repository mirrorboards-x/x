//! The ports of one host and the ports of one call: what a host implements, and what the call
//! flow derives from it for each call, here and nowhere else (decisions X-6 and X-11).
//!
//! A host builds [`PortSet`] once from the simple ports it implements, [`SimplePorts`]. The set
//! holds the signer and gives it out only to read, through [`PortSet::signer`]: no value outside
//! this crate can approve with it. The call flow derives the ports of each call from the set,
//! [`PortSet::for_call`], bound to the call's network and to its own context ([`CallBinding`]):
//! the keys the call names, its cancellation and the sink of its effects. Their chain port signs
//! only with a key the context names, for the bound network's chain, through the bound network's
//! node; their network port sends through the host's with the call's context. No port of a call
//! takes a context from the operation, so the cancellation it reacts to and the effects it
//! reports are always the call's, and nothing reachable from the ports widens or rebinds the
//! binding.
//!
//! A call ends: [`PortSet::for_call`] gives the call's life ([`CallLife`]) beside its ports, and
//! when the flow drops it, the call has ended. From then on every operation of the call's chain
//! and network ports is `call_ended` ([`failures::CALL_ENDED`]) before anything is read,
//! simulated, signed or sent, so ports an operation kept are worth nothing in a later call.
//!
//! [`CallPorts`] holds the full versions, and [`CallPorts::read`] gives [`CallPortsRead`], the
//! same ports in their reading versions only (decision X-7). The signer is in both only to read:
//! listing keys signs nothing. A router states the ports it needs as two types of its own:
//! `<Scope>PortsRead`, filled from [`CallPortsRead`] ([`FromCallPortsRead`]), and
//! `<Scope>Ports`, filled from [`CallPorts`] ([`FromCallPorts`]). A router without commands has
//! none, and Korea's `NoCommandPorts` stands in for it.
//!
//! The files port is a simple port of the host, held and bound like the network port: a call
//! reaches it only through its own [`CallFiles`] or [`CallFilesRead`], with the call's
//! cancellation and effects, and `call_ended` once the call ended.
//!
//! The key service port ([`KeyService`], decision X-39) is composed like the chain port, from
//! the network port of the call: bound to the network's table `keys`, it checks every signed
//! answer of the service and stores no key.
//!
//! The connection port is held and bound likewise ([`CallConnection`], [`CallConnectionRead`]):
//! the connection a call opens ends with the call, with `cancelled` and then with `call_ended`.
//!
//! The set also owns the data keys of XS3, in memory (decision X-6; module [`crate::data_keys`]),
//! which are not a port. A call reaches them through [`CallDataKeys`], the same in
//! [`CallPortsRead`] and in [`CallPorts`], and a router can only read and open: only the framework
//! puts a key. [`CallDataKeys`] also holds the set's full signer, to open a bucket's keys
//! ([`CallDataKeys::open_bucket_keys`], a read according to XV-54), and signs nothing with it. The call's ports hold the store weakly, so dropping the set wipes the keys, and their
//! reads are `call_ended` as the chain and network ports' are once the call ended.

pub mod failures;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use korea_core::neutral::NoCommandPorts;
use x_core::failures::{KEY_NOT_NAMED, NETWORK_REQUIRED};
use x_core::{CallContext, Failure, KeyLabel, NamedKey, Network as NetworkDescription};

use self::failures::CALL_ENDED;
use crate::chain::{Chain, ChainLimits, ChainRead};
use crate::clock::Clock;
use crate::connection::{
    CallConnection, CallConnectionRead, Connection, ConnectionRead, OpeningAnswer,
    ending_with_the_call,
};
use crate::data_keys::{CallDataKeys, DataKeys, Opener};
use crate::files::{CallFiles, CallFilesRead, Files, FilesRead};
use crate::key_service::{KeyService, KeyServiceRead};
use crate::network::{CallNetwork, CallNetworkRead, Network, NetworkRead};
use crate::randomness::Randomness;
use crate::signer::{KeyCheck, Signer, SignerRead};

/// What a host implements, in the full versions; the reading ones are the same values.
pub struct SimplePorts {
    pub network: Rc<dyn Network>,
    pub clock: Arc<dyn Clock>,
    pub files: Rc<dyn Files>,
    pub connection: Rc<dyn Connection>,
    pub randomness: Arc<dyn Randomness>,
    pub signer: Rc<dyn Signer>,
}

/// The ports of one host. The call flow derives the ports of each call from it; the signer it
/// holds approves only through the chain port of a call.
pub struct PortSet {
    network: Rc<dyn Network>,
    clock: Arc<dyn Clock>,
    files: Rc<dyn Files>,
    connection: Rc<dyn Connection>,
    randomness: Arc<dyn Randomness>,
    signer: Rc<dyn Signer>,
    /// The key check of the format of XS3 the host installed, which opens a bucket's keys need
    /// (decision X-5: the s3 router's type, which only the host puts here).
    key_check: Option<Rc<dyn KeyCheck>>,
    /// The data keys of XS3, in memory, apart from the signer: held for the host's life, gone
    /// with the set (decision X-6).
    data_keys: Rc<DataKeys>,
    limits: ChainLimits,
    /// The chain id each node answered with, by the node's RPC address: read once per port set,
    /// shared by the chain ports of every call.
    node_chain_ids: Rc<RefCell<BTreeMap<String, String>>>,
}

/// What the ports of one call are bound to: the network the call talks to, `None` for a call
/// that reaches none, and the call's own context, which the operation gets too. The context
/// names every key the call names, the acting key and each key a field of its request points at
/// (decision X-11), and carries the call's cancellation and the sink of its effects.
pub struct CallBinding {
    pub network: Option<NetworkDescription>,
    pub context: Rc<CallContext>,
}

/// The life of one call: the call runs while this value lives, and has ended once it is
/// dropped. The call flow holds it for the whole call and drops it when the call returns, also
/// on an early return and on a panic. Only [`PortSet::for_call`] makes one, and no port of the
/// call holds it.
#[must_use = "the call ends, and its ports refuse every operation, once its life is dropped"]
pub struct CallLife {
    call: Rc<BoundCall>,
}

impl Drop for CallLife {
    fn drop(&mut self) {
        self.call.live.set(false);
    }
}

/// One call as its ports see it: the binding and whether the call still runs. The chain and
/// network ports of the call share it.
pub(crate) struct BoundCall {
    network: Option<NetworkDescription>,
    context: Rc<CallContext>,
    live: Cell<bool>,
}

impl BoundCall {
    /// `call_ended` once the call ended: every operation of a port of the call asks first.
    pub(crate) fn refuse_an_ended_call(&self) -> Result<(), Failure> {
        if self.live.get() {
            return Ok(());
        }

        Err(CALL_ENDED.failure(
            "the operation used a port of a call that has ended; nothing was read, simulated, \
             signed or sent",
        ))
    }

    /// The call's own context: its cancellation, and the sink of the effects its ports report.
    pub(crate) fn context(&self) -> &CallContext {
        &self.context
    }

    /// The connection `open` of this call, ending with the call: `cancelled` as soon as the call
    /// is, and `call_ended` from the operation after the call ended.
    pub(crate) fn bind_answer(self: &Rc<Self>, answer: OpeningAnswer) -> OpeningAnswer {
        let call = self.clone();

        match answer {
            OpeningAnswer::Opened(open) => OpeningAnswer::Opened(ending_with_the_call(
                open,
                self.context.cancellation().clone(),
                move || call.refuse_an_ended_call(),
            )),
            refused @ OpeningAnswer::Refused(_) => refused,
        }
    }

    /// The bound network: `network_required` for a call that reaches none.
    pub(crate) fn network(&self) -> Result<&NetworkDescription, Failure> {
        self.network.as_ref().ok_or_else(|| {
            NETWORK_REQUIRED.failure("this call reaches a network, and none was named")
        })
    }

    /// The key of `label` the call names: `key_not_named` for any other label.
    pub(crate) fn key(&self, label: &KeyLabel) -> Result<&NamedKey, Failure> {
        let context = &self.context;

        context
            .acting_key()
            .into_iter()
            .chain(context.named_keys())
            .find(|key| key.label == *label)
            .ok_or_else(|| {
                KEY_NOT_NAMED.failure(format!(
                    "the call names no key `{label}`: neither --key nor a field of its request \
                     points at it, so nothing is signed with it"
                ))
            })
    }
}

/// The ports of one call in the full versions: the ports of commands. A clone shares them.
#[derive(Clone)]
pub struct CallPorts {
    pub network: Rc<CallNetwork>,
    pub clock: Arc<dyn Clock>,
    pub files: Rc<CallFiles>,
    pub connection: Rc<CallConnection>,
    pub randomness: Arc<dyn Randomness>,
    pub signer: Rc<dyn SignerRead>,
    pub chain: Rc<Chain>,
    pub key_service: Rc<KeyService>,
    pub data_keys: Rc<CallDataKeys>,
}

/// The ports of one call in the reading versions: the ports of queries. Nothing here changes
/// anything but the opening of a bucket's keys ([`CallDataKeys::open_bucket_keys`]), which
/// xvault-spec XV-54 counts as a read, since it signs nothing and only puts keys in memory.
#[derive(Clone)]
pub struct CallPortsRead {
    pub network: Rc<CallNetworkRead>,
    pub clock: Arc<dyn Clock>,
    pub files: Rc<CallFilesRead>,
    pub connection: Rc<CallConnectionRead>,
    pub randomness: Arc<dyn Randomness>,
    pub signer: Rc<dyn SignerRead>,
    pub chain: Rc<ChainRead>,
    pub key_service: Rc<KeyServiceRead>,
    pub data_keys: Rc<CallDataKeys>,
}

impl PortSet {
    /// The ports of a host, with the default limits of the chain's waits.
    pub fn new(simple: SimplePorts) -> Self {
        Self::with_chain_limits(simple, ChainLimits::default())
    }

    /// The ports with the chain's waits limited by `limits`, which the host sets in one place.
    pub fn with_chain_limits(simple: SimplePorts, limits: ChainLimits) -> Self {
        Self {
            data_keys: Rc::new(DataKeys::new(simple.clock.clone())),
            network: simple.network,
            clock: simple.clock,
            files: simple.files,
            connection: simple.connection,
            randomness: simple.randomness,
            signer: simple.signer,
            key_check: None,
            limits,
            node_chain_ids: Rc::new(RefCell::new(BTreeMap::new())),
        }
    }

    /// The same set with the key check of the format of XS3 `key_check`, which every opening of a
    /// bucket's keys uses to confirm each key against its record (decision X-6, X-12). The host
    /// takes the s3 router's type, since only the s3 router depends on `xs3-format` (X-5); a set
    /// without one refuses every opening with `port_unavailable`.
    pub fn with_key_check(mut self, key_check: Rc<dyn KeyCheck>) -> Self {
        self.key_check = Some(key_check);

        self
    }

    /// The signer, to read: the call flow resolves the keys a call names through it.
    pub fn signer(&self) -> Rc<dyn SignerRead> {
        self.signer.clone()
    }

    /// Removes the data keys that expired and wipes them. The set does it at every
    /// [`PortSet::for_call`]; a host that serves for long should call it on a timer too (through
    /// `CallFlow::sweep_data_keys` of `x-flow`), so a key nobody touches does not stay in memory
    /// beyond 24 hours and the timer's interval. Those timers are future work (module
    /// [`crate::data_keys`]).
    pub fn sweep_data_keys(&self) {
        self.data_keys.sweep();
    }

    /// The ports of one call, bound to `binding`, and the call's life: once it is dropped, the
    /// call has ended and its ports refuse every operation with `call_ended`. The chain port,
    /// built here and nowhere else, signs only with a key the binding's context names, for the
    /// chain of `binding.network`.
    pub fn for_call(&self, binding: CallBinding) -> (CallPorts, CallLife) {
        let call = Rc::new(BoundCall {
            network: binding.network,
            context: binding.context,
            live: Cell::new(true),
        });

        let network_read: Rc<dyn NetworkRead> = self.network.clone();
        let chain_read: Rc<ChainRead> = Rc::new(ChainRead::bound(
            network_read.clone(),
            self.clock.clone(),
            self.limits,
            self.node_chain_ids.clone(),
            call.clone(),
        ));
        let chain = Chain::bound(
            chain_read.clone(),
            self.network.clone(),
            self.signer.clone(),
        );
        let network = Rc::new(CallNetwork::bound(
            Rc::new(CallNetworkRead::bound(network_read, call.clone())),
            self.network.clone(),
        ));
        let key_service = KeyService::bound(
            Rc::new(KeyServiceRead::bound(network.reading(), call.clone())),
            network.clone(),
        );

        let files_read: Rc<dyn FilesRead> = self.files.clone();
        let files = CallFiles::bound(
            Rc::new(CallFilesRead::bound(files_read, call.clone())),
            self.files.clone(),
        );

        let connection_read: Rc<dyn ConnectionRead> = self.connection.clone();
        let connection = CallConnection::bound(
            Rc::new(CallConnectionRead::bound(connection_read, call.clone())),
            self.connection.clone(),
        );

        // Expired keys go at every call, though a host that lives long also sweeps on a timer.
        self.data_keys.sweep();
        let data_keys = CallDataKeys::bound(
            Rc::downgrade(&self.data_keys),
            call.clone(),
            Opener {
                chain: chain_read,
                signer: self.signer.clone(),
                key_check: self.key_check.clone(),
            },
        );

        let ports = CallPorts {
            network,
            clock: self.clock.clone(),
            files: Rc::new(files),
            connection: Rc::new(connection),
            randomness: self.randomness.clone(),
            signer: self.signer(),
            chain: Rc::new(chain),
            key_service: Rc::new(key_service),
            data_keys: Rc::new(data_keys),
        };

        (ports, CallLife { call })
    }
}

impl CallPorts {
    /// The same ports in their reading versions.
    pub fn read(&self) -> CallPortsRead {
        CallPortsRead {
            network: self.network.reading(),
            clock: self.clock.clone(),
            files: self.files.reading(),
            connection: self.connection.reading(),
            randomness: self.randomness.clone(),
            signer: self.signer.clone(),
            chain: self.chain.reading(),
            key_service: self.key_service.reading(),
            data_keys: self.data_keys.clone(),
        }
    }
}

/// The ports of a router's queries, `<Scope>PortsRead`: only what they need, taken from the
/// reading ports of the call.
pub trait FromCallPortsRead {
    fn from_call_ports_read(ports: &CallPortsRead) -> Self;
}

/// The ports of a router's commands, `<Scope>Ports`: only what they need, taken from the full
/// ports of the call.
pub trait FromCallPorts {
    fn from_call_ports(ports: &CallPorts) -> Self;
}

/// The command ports of a router without commands take nothing.
impl FromCallPorts for NoCommandPorts {
    fn from_call_ports(_ports: &CallPorts) -> Self {
        NoCommandPorts
    }
}
