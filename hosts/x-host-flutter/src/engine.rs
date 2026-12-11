//! The app's engine on a thread of its own. [`FlutterEngine`] is the way in: each message goes
//! over a channel to the engine's thread, which runs every call as a task of its own on its
//! current-thread runtime, so a `cancel` reaches a call that waits. The reply comes back over a
//! one-shot channel.
//!
//! A message is on its way the moment [`FlutterEngine::call`] or [`FlutterEngine::cancel`]
//! returns, before its future is first polled, and the channel keeps the order: a `cancel` made
//! right after a `call` always reaches the call. [`FlutterEngine::stop`] takes `&self`, so an app
//! stops the engine while other threads await their calls.

use std::future::Future;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::oneshot;
use tokio::sync::mpsc;
use x_core::Network;
use x_engine::failures::ENGINE_STOPPED;
use x_engine::protocol::CallMessage;
use x_engine::{Engine, networks_of_json};
use x_flow::CallFlow;
use x_ports::port_set::SimplePorts;
use x_ports::signer::NoSigner;
use x_ports_system::{
    SystemClock, SystemConnection, SystemConnectionOptions, SystemFiles, SystemNetwork,
    SystemNetworkOptions, SystemRandomness,
};

use crate::with_the_apps_routers;

/// What the engine runs on: the simple ports and the networks of the app.
pub struct EnginePorts {
    pub simple: SimplePorts,
    pub networks: Vec<Network>,
}

/// Builds the engine's ports on the engine's thread, where they live: they are not `Send`.
pub type BuildEnginePorts = Box<dyn FnOnce() -> Result<EnginePorts, String> + Send>;

/// How long a stopping engine gives its cancelled calls to end before it drops them.
const CLOSING_TIME: Duration = Duration::from_secs(5);

/// The app's engine, running on its own thread until [`FlutterEngine::stop`]. It is `Sync`:
/// any thread calls, cancels and stops it.
pub struct FlutterEngine {
    to_engine: mpsc::UnboundedSender<ToEngine>,
    /// The engine's thread, until a `stop` joins it.
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// A message on its way to the engine's thread, with the way back of its reply.
enum ToEngine {
    Call {
        message: String,
        reply: oneshot::Sender<String>,
    },
    Cancel {
        message: String,
        reply: oneshot::Sender<Option<String>>,
    },
    /// Stop: cancel every running call and end the thread.
    Stop,
}

impl FlutterEngine {
    /// The engine on the system's ports with the networks of `networks`, a JSON array of network
    /// descriptions the app gives; refused when one is wrong or the network port cannot start.
    pub fn start(networks: &str) -> Result<Self, String> {
        let networks = networks_of_json(networks).map_err(|failure| failure.to_string())?;

        Self::start_on(Box::new(move || {
            let network = SystemNetwork::new(SystemNetworkOptions::default())
                .map_err(|failure| format!("the network port did not start: {failure}"))?;

            let connection = SystemConnection::new(SystemConnectionOptions::default())
                .map_err(|failure| format!("the connection port did not start: {failure}"))?;

            Ok(EnginePorts {
                simple: SimplePorts {
                    network: Rc::new(network),
                    clock: Arc::new(SystemClock::new()),
                    files: Rc::new(SystemFiles::new()),
                    connection: Rc::new(connection),
                    randomness: Arc::new(SystemRandomness::new()),
                    signer: Rc::new(NoSigner),
                },
                networks,
            })
        }))
    }

    /// The engine of the app's routers on the ports `build_ports` makes on the engine's thread:
    /// what [`FlutterEngine::start`] does with the system's ports, and a test with substitute
    /// ones. Returns once the engine is ready.
    pub fn start_on(build_ports: BuildEnginePorts) -> Result<Self, String> {
        let (to_engine, inbox) = mpsc::unbounded_channel();
        let (ready, is_ready) = std::sync::mpsc::channel();

        let thread = std::thread::Builder::new()
            .name("x-engine".to_owned())
            .spawn(move || run_engine_thread(build_ports, inbox, ready))
            .map_err(|error| format!("the engine's thread did not start: {error}"))?;

        match is_ready.recv() {
            Ok(Ok(())) => Ok(Self {
                to_engine,
                thread: Mutex::new(Some(thread)),
            }),
            Ok(Err(refusal)) => {
                let _ = thread.join();
                Err(refusal)
            }
            Err(_) => {
                let _ = thread.join();
                Err("the engine's thread ended before it was ready".to_owned())
            }
        }
    }

    /// Sends the `call` message `message` to the engine now and gives the future of its reply,
    /// which comes once the call ends; a call the engine never ran is `engine_stopped`.
    pub fn call(&self, message: String) -> impl Future<Output = String> + Send + 'static {
        let (reply, replied) = oneshot::channel();
        let sent = self
            .to_engine
            .send(ToEngine::Call {
                message: message.clone(),
                reply,
            })
            .is_ok();

        async move {
            match replied.await {
                Ok(reply) if sent => reply,
                _ => CallMessage::refuse(
                    &message,
                    ENGINE_STOPPED.failure("the engine stopped before the call ended"),
                )
                .to_json(),
            }
        }
    }

    /// Sends the `cancel` message `message` to the engine now, behind every call sent before
    /// it; its future gives a reply only for a message the engine cannot read.
    pub fn cancel(&self, message: String) -> impl Future<Output = Option<String>> + Send + 'static {
        let (reply, replied) = oneshot::channel();
        let sent = self
            .to_engine
            .send(ToEngine::Cancel { message, reply })
            .is_ok();

        // An engine that stopped runs no call, so there is nothing left to cancel.
        async move {
            if !sent {
                return None;
            }

            replied.await.ok().flatten()
        }
    }

    /// Stops the engine and returns once its thread ended: every running call is cancelled
    /// and gets [`CLOSING_TIME`] to end with `cancelled`; one still running then ends with
    /// `engine_stopped`, and so does every call sent after this. Calls awaited on other threads
    /// get their replies; a second `stop` returns at once.
    pub fn stop(&self) {
        let _ = self.to_engine.send(ToEngine::Stop);

        let thread = match self.thread.lock() {
            Ok(mut thread) => thread.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

fn run_engine_thread(
    build_ports: BuildEnginePorts,
    mut inbox: mpsc::UnboundedReceiver<ToEngine>,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(format!("the engine's runtime did not start: {error}")));
            return;
        }
    };

    // The ports are built inside the runtime: the system's network needs it.
    let ports = runtime.block_on(async { build_ports() });
    let engine = match ports {
        Ok(EnginePorts { simple, networks }) => {
            Engine::new(with_the_apps_routers(CallFlow::new(simple, networks)))
        }
        Err(refusal) => {
            let _ = ready.send(Err(refusal));
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }

    let calls = tokio::task::LocalSet::new();
    calls.block_on(&runtime, async {
        // The loop ends at `stop`, or when the engine is dropped and no sender is left.
        while let Some(message) = inbox.recv().await {
            match message {
                ToEngine::Call { message, reply } => {
                    // The call is running from here on, before its task first runs, so the
                    // `cancel` of the next message reaches it.
                    let replying = engine.call(&message);
                    tokio::task::spawn_local(async move {
                        let _ = reply.send(replying.await);
                    });
                }
                ToEngine::Cancel { message, reply } => {
                    let _ = reply.send(engine.cancel(&message));
                }
                ToEngine::Stop => break,
            }
        }
    });

    // Stopping: no message is taken any more, so every message still on its way, and every one
    // sent from now on, gets `engine_stopped`. The running calls end with `cancelled`, or are
    // dropped after the closing time, which ends them with `engine_stopped` too.
    drop(inbox);
    engine.cancel_all();
    // The limit is made inside the runtime: its timer needs the runtime's clock.
    let _ = runtime.block_on(async { tokio::time::timeout(CLOSING_TIME, calls).await });
}
