//! The files port of a call (x-spec, decision X-34) on the substitute files, and the refusal in
//! the place of a files port that a host without one uses (decision X-6). Natively and as WASM:
//! `bin/test-scenarios.sh framework/x-ports files`.

use std::cell::Cell;
use std::rc::Rc;

use futures::StreamExt as _;
use futures::stream;
use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, Network};
use x_ports::files::unavailable_files::UnavailableFiles;
use x_ports::files::{CHUNK_BYTES, FileChunks, FileKind, Files, FilesRead};
use x_ports::port_set::{CallBinding, CallPorts, PortSet};
use x_ports_substitute::ExampleWorld;
use x_scenario::scenario;

/// The refusal is no files port to run the conformance suite on: every call of it ends with
/// `port_unavailable`, naming the port and the host, before a path is looked at, a chunk is asked
/// for or a byte is stored (decision X-6).
#[scenario]
async fn the_refusal_refuses_every_call_before_asking_for_anything() {
    let refusal = UnavailableFiles::new("browser");
    let (context, _) = context();
    let asked = Rc::new(Cell::new(0));
    let counting = asked.clone();
    let chunks: FileChunks = Box::pin(stream::poll_fn(move |_| {
        counting.set(counting.get() + 1);
        std::task::Poll::Ready(Some(Ok(vec![1, 2, 3])))
    }));

    let read = refusal.read("notes.txt").await.err().unwrap();
    let read_from = refusal.read_from("notes.txt", 0).await.err().unwrap();
    let stat = refusal.stat("notes.txt").await.unwrap_err();
    let list = refusal.list(".").await.unwrap_err();
    let write = refusal
        .write(&context, "notes.txt", chunks)
        .await
        .unwrap_err();
    let write_from = refusal
        .write_from(&context, "notes.txt.x-part", 0, Box::pin(stream::empty()))
        .await
        .unwrap_err();
    let promote = refusal
        .promote(&context, "notes.txt.x-part", "notes.txt")
        .await
        .unwrap_err();

    let remove = refusal.remove(&context, "notes.txt").await.unwrap_err();

    for failure in [
        read, read_from, stat, list, write, write_from, promote, remove,
    ] {
        assert_eq!(failure.code, "port_unavailable");
        assert_eq!(
            failure.message,
            "the files port is not available on the browser host; nothing was read, written or \
             sent"
        );
    }
    assert_eq!(asked.get(), 0, "no chunk was asked for");
    assert!(context.effects().is_empty());
}

fn context() -> (Rc<CallContext>, Cancellation) {
    let cancellation = Cancellation::new();
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: cancellation.clone(),
    }));

    (context, cancellation)
}

fn chunks_of(bytes: &[u8]) -> FileChunks {
    Box::pin(stream::iter(vec![Ok(bytes.to_vec())]))
}

/// The ports of one call on the world's files, its context and the world.
fn call_on(
    world: &ExampleWorld,
) -> (
    CallPorts,
    Rc<CallContext>,
    Cancellation,
    x_ports::port_set::CallLife,
) {
    let (context, cancellation) = context();
    let (ports, life) = PortSet::new(world.simple_ports()).for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: context.clone(),
    });

    (ports, context, cancellation, life)
}

#[scenario]
async fn a_call_writes_and_reads_a_file_and_reports_its_effect_to_the_call() {
    let world = ExampleWorld::new();
    let (ports, context, _cancellation, _life) = call_on(&world);

    let written = ports
        .files
        .write("report.txt", chunks_of(b"hello"))
        .await
        .unwrap();
    let mut chunks = ports.files.reading().read("report.txt").await.unwrap();

    assert_eq!(written.bytes, 5);
    assert_eq!(chunks.next().await.unwrap().unwrap(), b"hello");
    assert!(chunks.next().await.is_none());
    assert_eq!(
        context.effects_as_json(),
        vec![serde_json::json!({"kind": "file_written", "path": "report.txt", "bytes": 5})]
    );
}

/// A stream a router kept, and a call's ports, are worth nothing once the call ended.
#[scenario]
async fn a_stream_and_a_port_of_an_ended_call_are_call_ended() {
    let world = ExampleWorld::new();
    world.files.put("big.bin", vec![7; 3 * CHUNK_BYTES]);
    let (ports, context, _cancellation, life) = call_on(&world);
    let mut chunks = ports.files.reading().read("big.bin").await.unwrap();
    assert_eq!(chunks.next().await.unwrap().unwrap().len(), CHUNK_BYTES);

    drop(life);

    assert_eq!(chunks.next().await.unwrap().unwrap_err().code, "call_ended");
    assert!(chunks.next().await.is_none());
    assert_eq!(
        ports
            .files
            .reading()
            .read("big.bin")
            .await
            .err()
            .unwrap()
            .code,
        "call_ended"
    );
    let write = ports.files.write("late.bin", chunks_of(b"late")).await;
    assert_eq!(write.unwrap_err().code, "call_ended");
    assert_eq!(world.files.get("late.bin"), None);
    assert!(context.effects().is_empty());
}

/// A read ends with `cancelled` as soon as the call is cancelled, and gives no more bytes.
#[scenario]
async fn a_read_of_a_cancelled_call_ends_with_cancelled() {
    let world = ExampleWorld::new();
    world.files.put("big.bin", vec![7; 3 * CHUNK_BYTES]);
    let (ports, _context, cancellation, _life) = call_on(&world);
    let mut chunks = ports.files.reading().read("big.bin").await.unwrap();
    assert!(chunks.next().await.unwrap().is_ok());

    cancellation.cancel();

    assert_eq!(chunks.next().await.unwrap().unwrap_err().code, "cancelled");
    assert!(chunks.next().await.is_none());
}

/// A write of a cancelled call changes nothing.
#[scenario]
async fn a_write_of_a_cancelled_call_changes_nothing() {
    let world = ExampleWorld::new();
    world.files.put("kept.txt", b"kept".to_vec());
    let (ports, context, cancellation, _life) = call_on(&world);
    cancellation.cancel();

    let failure = ports
        .files
        .write("kept.txt", chunks_of(b"replaced"))
        .await
        .unwrap_err();

    assert_eq!(failure.code, "cancelled");
    assert_eq!(world.files.get("kept.txt"), Some(b"kept".to_vec()));
    assert_eq!(world.files.stored(), vec![("kept.txt".to_owned(), 4)]);
    assert!(context.effects().is_empty());
}

/// The call's port gives the ranges of a file, the list and the stat, and the part file's calls,
/// and reports their effects to the call: a write from an offset the part's size, a promotion
/// the target's.
#[scenario]
async fn a_call_reads_from_an_offset_stats_lists_and_resumes_a_part_file() {
    let world = ExampleWorld::new();
    world.files.put("data.bin", b"0123456789".to_vec());
    let (ports, context, _cancellation, _life) = call_on(&world);

    let mut chunks = ports
        .files
        .reading()
        .read_from("data.bin", 4)
        .await
        .unwrap();
    assert_eq!(chunks.next().await.unwrap().unwrap(), b"456789");
    assert!(chunks.next().await.is_none());
    let stat = ports.files.reading().stat("data.bin").await.unwrap();
    assert_eq!((stat.kind, stat.size), (FileKind::File, 10));
    let names: Vec<String> = ports
        .files
        .reading()
        .list(".")
        .await
        .unwrap()
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(names, ["data.bin"]);

    let written = ports
        .files
        .write_from("out.bin.x-part", 0, chunks_of(b"abcdef"))
        .await
        .unwrap();
    assert_eq!(written.bytes, 6);
    let written = ports
        .files
        .write_from("out.bin.x-part", 3, chunks_of(b"XYZ!"))
        .await
        .unwrap();
    assert_eq!(written.bytes, 7);
    let promoted = ports
        .files
        .promote("out.bin.x-part", "out.bin")
        .await
        .unwrap();

    assert_eq!(promoted.bytes, 7);
    assert_eq!(world.files.get("out.bin"), Some(b"abcXYZ!".to_vec()));
    assert_eq!(world.files.get("out.bin.x-part"), None);
    assert_eq!(
        context.effects_as_json(),
        vec![
            serde_json::json!({"kind": "file_written", "path": "out.bin.x-part", "bytes": 6}),
            serde_json::json!({"kind": "file_written", "path": "out.bin.x-part", "bytes": 7}),
            serde_json::json!({"kind": "file_written", "path": "out.bin", "bytes": 7}),
        ]
    );
}

/// The calls of an ended call are `call_ended`, and those of a cancelled one `cancelled`, before
/// anything is looked at, read or changed; a stream from an offset ends with its call too.
#[scenario]
async fn the_ranges_and_the_part_calls_of_an_ended_or_cancelled_call_change_nothing() {
    let world = ExampleWorld::new();
    world.files.put("big.bin", vec![7; 3 * CHUNK_BYTES]);
    world.files.put("kept.bin.x-part", b"kept".to_vec());
    let (ports, context, cancellation, life) = call_on(&world);
    let mut chunks = ports
        .files
        .reading()
        .read_from("big.bin", 10)
        .await
        .unwrap();
    assert_eq!(chunks.next().await.unwrap().unwrap().len(), CHUNK_BYTES);

    cancellation.cancel();
    assert_eq!(chunks.next().await.unwrap().unwrap_err().code, "cancelled");
    assert_eq!(
        ports
            .files
            .reading()
            .stat("big.bin")
            .await
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert_eq!(
        ports.files.reading().list(".").await.unwrap_err().code,
        "cancelled"
    );
    let write = ports
        .files
        .write_from("kept.bin.x-part", 0, chunks_of(b"replaced"))
        .await;
    assert_eq!(write.unwrap_err().code, "cancelled");
    let promote = ports.files.promote("kept.bin.x-part", "kept.bin").await;
    assert_eq!(promote.unwrap_err().code, "cancelled");
    assert_eq!(world.files.get("kept.bin.x-part"), Some(b"kept".to_vec()));
    assert_eq!(world.files.get("kept.bin"), None);
    assert!(context.effects().is_empty());

    drop(life);
    assert_eq!(
        ports
            .files
            .reading()
            .read_from("big.bin", 0)
            .await
            .err()
            .unwrap()
            .code,
        "call_ended"
    );
    assert_eq!(
        ports
            .files
            .reading()
            .stat("big.bin")
            .await
            .unwrap_err()
            .code,
        "call_ended"
    );
    assert_eq!(
        ports.files.reading().list(".").await.unwrap_err().code,
        "call_ended"
    );
    let write = ports
        .files
        .write_from("kept.bin.x-part", 0, chunks_of(b"late"))
        .await;
    assert_eq!(write.unwrap_err().code, "call_ended");
    let promote = ports.files.promote("kept.bin.x-part", "kept.bin").await;
    assert_eq!(promote.unwrap_err().code, "call_ended");
    assert_eq!(world.files.get("kept.bin"), None);
}

/// The call's port removes a file and reports its effect to the call; a removal of a cancelled
/// call and one of an ended call change nothing and report nothing.
#[scenario]
async fn a_call_removes_a_file_and_reports_its_effect_and_a_cancelled_or_ended_call_does_not() {
    let world = ExampleWorld::new();
    world.files.put("old.txt", b"old".to_vec());
    world.files.put("kept.txt", b"kept".to_vec());
    let (ports, context, cancellation, life) = call_on(&world);

    ports.files.remove("old.txt").await.unwrap();

    assert_eq!(world.files.get("old.txt"), None);
    assert_eq!(
        context.effects_as_json(),
        vec![serde_json::json!({"kind": "file_removed", "path": "old.txt"})]
    );

    cancellation.cancel();
    let cancelled = ports.files.remove("kept.txt").await;
    assert_eq!(cancelled.unwrap_err().code, "cancelled");
    drop(life);
    let ended = ports.files.remove("kept.txt").await;
    assert_eq!(ended.unwrap_err().code, "call_ended");
    assert_eq!(world.files.get("kept.txt"), Some(b"kept".to_vec()));
    assert_eq!(context.effects_as_json().len(), 1);
}
