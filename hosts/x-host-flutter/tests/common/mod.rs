//! What the app's engine tests share: a call through the engine that gives up instead of hanging,
//! so an engine whose thread is starved fails the test and does not stop CI.
#![allow(dead_code)]

pub mod vault;

use std::time::{Duration, Instant};

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use futures::executor::block_on;
use serde_json::json;
use x_host_flutter::FlutterEngine;

/// How long a call, a cancel or an item may take before the engine counts as starved.
const LIMIT: Duration = Duration::from_secs(30);

/// The result of `future`, run on a thread of its own, or a failure of the test when it does not
/// come in time. The thread of a starved call is left behind: the test ends by the failure.
pub fn bounded<T: Send + 'static>(
    what: &str,
    future: impl std::future::Future<Output = T> + Send + 'static,
) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(block_on(future));
    });

    receiver
        .recv_timeout(LIMIT)
        .unwrap_or_else(|_| panic!("{what} did not end in {LIMIT:?}: the engine is starved"))
}

/// The next item of `receiver`, or a failure of the test when none comes in time.
pub fn next_item(receiver: &mut UnboundedReceiver<String>) -> String {
    let deadline = Instant::now() + LIMIT;
    loop {
        match receiver.try_recv() {
            Ok(item) => return item,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            Err(_) => panic!("no item came in {LIMIT:?}: the engine is starved"),
        }
    }
}

/// The call `message` (id `id`) through `engine`: the `item` messages it sent and its reply. With
/// `cancel_at` the call is cancelled once that many items came.
pub fn through(
    engine: &FlutterEngine,
    message: &str,
    id: i64,
    cancel_at: Option<usize>,
) -> (Vec<String>, String) {
    let (sender, mut receiver) = unbounded();
    let replying = engine.call(message.to_owned(), sender);
    let (replied, reply) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = replied.send(block_on(replying));
    });

    let mut items = Vec::new();
    if let Some(cancel_at) = cancel_at {
        while items.len() < cancel_at {
            items.push(next_item(&mut receiver));
        }
        let cancel = json!({"cancel": {"id": id}}).to_string();
        assert_eq!(bounded("the cancel", engine.cancel(cancel)), None);
    }
    let reply = reply
        .recv_timeout(LIMIT)
        .unwrap_or_else(|_| panic!("the call did not end in {LIMIT:?}: the engine is starved"));
    while let Ok(item) = receiver.try_recv() {
        items.push(item);
    }

    (items, reply)
}
