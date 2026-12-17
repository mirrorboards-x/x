//! The streams of x through the call flow (decision X-33, test T-26), on the test router
//! `x-fixture-router` and the substitute ports of the world of the examples. Every scenario runs
//! natively and as WASM from this one source: `bin/test-scenarios.sh framework/x-flow streams`.
//!
//! - a stream gives its items in order and then its answer, and an error after items keeps them;
//! - a cancel never drops the producer: the ports end it with `cancelled`, the effects they
//!   recorded stay, and the flow stops handing items over;
//! - a stream without an end ends by cancellation only;
//! - a stream that changes has a plan, consent and the digest of its plan; one that reads asks
//!   nobody;
//! - `call` on a stream and `call_stream` on anything else is `wrong_kind`;
//! - every example of the test router gives its items and its end.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::task::Poll;

use async_trait::async_trait;
use futures::StreamExt;
use futures::channel::oneshot;
use futures::future::join;
use korea_core::neutral::{CallError, Value};
use serde_json::json;
use x_core::{CallContext, Cancellation, Failure};
use x_fixture_router::XFixtureRouter;
use x_flow::{
    CallFlow, CallOptions, Consent, ConsentAnswer, PersonAtHost, example_calls, run_example,
};
use x_ports::files::effects::report_file_written;
use x_ports::files::{FileChunks, FileEntry, FileStat, FileWritten, Files, FilesRead};
use x_ports::port_set::SimplePorts;
use x_ports_substitute::signer::StubKeyCheck;
use x_ports_substitute::{ExampleWorld, SubstituteFiles};
use x_scenario::scenario;

/// The flow of the test router with the stand-in key check of the substitute, which a host would
/// replace with the s3 router's type: the example of `fixture open` opens the vault's keys.
fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(world.simple_ports(), world.networks())
        .with_key_check(Rc::new(StubKeyCheck))
        .mount::<XFixtureRouter>()
}

fn options(operation_id: &str, request: Value, person: PersonAtHost) -> CallOptions {
    CallOptions {
        operation_id: operation_id.to_owned(),
        request,
        network: None,
        key: None,
        cancellation: Cancellation::new(),
        person,
    }
}

/// What a stream gave: its items, and how it ended.
struct Given {
    items: Vec<Value>,
    end: Result<Value, CallError>,
}

/// The call of a stream, collecting its items; `cancel_at` cancels the call when that many items
/// were given.
async fn stream(flow: &CallFlow, mut options: CallOptions, cancel_at: Option<usize>) -> Given {
    let cancellation = Cancellation::new();
    options.cancellation = cancellation.clone();
    let mut items = Vec::new();

    let end = flow
        .call_stream(options, &mut |item| {
            items.push(item);
            if Some(items.len()) == cancel_at {
                cancellation.cancel();
            }
        })
        .await;

    Given { items, end }
}

fn consenting() -> PersonAtHost {
    PersonAtHost {
        show_who_acts: None,
        consent: Consent::GivenInAdvance,
    }
}

fn numbers(from: u32, to: u32) -> Vec<Value> {
    (from..=to)
        .map(|number| json!({"number": number}))
        .collect()
}

#[scenario]
async fn a_stream_gives_its_items_in_order_and_then_its_answer() {
    let flow = flow_on(&ExampleWorld::new());

    let given = stream(
        &flow,
        options(
            "fixture.stream.count",
            json!({"to": 4}),
            PersonAtHost::nobody(),
        ),
        None,
    )
    .await;

    assert_eq!(given.items, numbers(1, 4));
    assert_eq!(given.end.unwrap(), json!({"count": 4}));
}

#[scenario]
async fn a_stream_refused_before_its_first_item_gives_none() {
    let flow = flow_on(&ExampleWorld::new());

    let given = stream(
        &flow,
        options(
            "fixture.stream.count",
            json!({"to": 5000}),
            PersonAtHost::nobody(),
        ),
        None,
    )
    .await;

    assert!(given.items.is_empty());
    assert_eq!(given.end.unwrap_err().code, "count_too_long");
}

#[scenario]
async fn an_error_after_items_keeps_the_items() {
    let flow = flow_on(&ExampleWorld::new());

    let given = stream(
        &flow,
        options(
            "fixture.stream.count",
            json!({"to": 5, "fail_at": 3}),
            PersonAtHost::nobody(),
        ),
        None,
    )
    .await;

    let error = given.end.unwrap_err();
    assert_eq!(given.items, numbers(1, 2));
    assert_eq!(
        (error.code.as_str(), error.effects.len()),
        ("count_stopped", 0)
    );
}

#[scenario]
async fn the_error_that_ends_a_stream_carries_the_effects_so_far() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let given = stream(
        &flow,
        options(
            "fixture.stream.record",
            json!({"path": "notes.txt", "count": 4, "fail_at": 3}),
            consenting(),
        ),
        None,
    )
    .await;

    let error = given.end.unwrap_err();
    assert_eq!(given.items, numbers(1, 2));
    assert_eq!(error.code, "record_stopped");
    assert_eq!(
        error.effects,
        vec![
            json!({"kind": "file_written", "path": "notes.txt", "bytes": 2}),
            json!({"kind": "file_written", "path": "notes.txt", "bytes": 2}),
        ]
    );
    assert_eq!(world.files.get("notes.txt"), Some(b"2\n".to_vec()));
}

#[scenario]
async fn a_cancel_in_the_middle_ends_with_cancelled_and_keeps_the_items_and_the_effects() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let given = stream(
        &flow,
        options(
            "fixture.stream.record",
            json!({"path": "notes.txt", "count": 6}),
            consenting(),
        ),
        Some(2),
    )
    .await;

    // The producer was not dropped at its wait: the port that saw the cancel ended it with
    // `cancelled`, and the two writes that were done are in the error.
    let error = given.end.unwrap_err();
    assert_eq!(given.items, numbers(1, 2));
    assert_eq!(error.code, "cancelled");
    assert_eq!(error.effects.len(), 2, "{error:?}");
    assert_eq!(world.files.get("notes.txt"), Some(b"2\n".to_vec()));
}

#[scenario]
async fn after_a_cancel_the_flow_hands_over_no_more_items() {
    let flow = flow_on(&ExampleWorld::new());

    // `count` waits for nothing, so the cancel reaches no port: the stream runs to its answer,
    // and only the items after the cancel are not handed over.
    let given = stream(
        &flow,
        options(
            "fixture.stream.count",
            json!({"to": 6}),
            PersonAtHost::nobody(),
        ),
        Some(2),
    )
    .await;

    assert_eq!(given.items, numbers(1, 2));
    assert_eq!(given.end.unwrap(), json!({"count": 6}));
}

#[scenario]
async fn a_stream_without_an_end_ends_by_cancellation() {
    let flow = flow_on(&ExampleWorld::new());

    let given = stream(
        &flow,
        options(
            "fixture.stream.tail",
            json!({"from": 5}),
            PersonAtHost::nobody(),
        ),
        Some(3),
    )
    .await;

    assert_eq!(given.items, numbers(5, 7));
    assert_eq!(given.end.unwrap_err().code, "cancelled");
}

#[scenario]
async fn a_stream_cancelled_before_it_opens_gives_nothing() {
    let flow = flow_on(&ExampleWorld::new());
    let cancelled = options(
        "fixture.stream.tail",
        json!({"from": 1}),
        PersonAtHost::nobody(),
    );
    cancelled.cancellation.cancel();
    let mut items = Vec::new();

    let end = flow
        .call_stream(cancelled, &mut |item| items.push(item))
        .await;

    assert!(items.is_empty());
    assert_eq!(end.unwrap_err().code, "cancelled");
}

#[scenario]
async fn a_stream_that_changes_shows_its_plan_and_runs_once_the_person_consents() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let questions = Rc::new(RefCell::new(Vec::new()));
    let asked = questions.clone();
    let person = PersonAtHost {
        show_who_acts: None,
        consent: Consent::Ask(Box::new(move |question| {
            asked.borrow_mut().push(question);

            Box::pin(async { ConsentAnswer::Given })
        })),
    };

    let given = stream(
        &flow,
        options(
            "fixture.stream.record",
            json!({"path": "notes.txt", "count": 2}),
            person,
        ),
        None,
    )
    .await;

    assert_eq!(given.items, numbers(1, 2));
    assert_eq!(given.end.unwrap(), json!({"written": 2}));
    let questions = questions.borrow();
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].command_id, "fixture.stream.record");
    assert_eq!(questions[0].plan_id, "fixture.query.record");
    assert_eq!(
        questions[0].plan["plan"]["steps"],
        json!([
            "`notes.txt` does not exist yet",
            "write `notes.txt` with 1",
            "write `notes.txt` with 2"
        ])
    );
}

#[scenario]
async fn a_stream_that_changes_writes_nothing_without_consent() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let refusing = PersonAtHost {
        show_who_acts: None,
        consent: Consent::Ask(Box::new(|_| Box::pin(async { ConsentAnswer::Refused }))),
    };
    let request = json!({"path": "notes.txt", "count": 2});

    let refused = stream(
        &flow,
        options("fixture.stream.record", request.clone(), refusing),
        None,
    )
    .await;
    let nobody = stream(
        &flow,
        options("fixture.stream.record", request, PersonAtHost::nobody()),
        None,
    )
    .await;

    assert_eq!(refused.end.unwrap_err().code, "consent_refused");
    assert_eq!(nobody.end.unwrap_err().code, "consent_required");
    assert!(refused.items.is_empty() && nobody.items.is_empty());
    assert_eq!(world.files.get("notes.txt"), None);
}

#[scenario]
async fn a_stream_that_reads_asks_nobody() {
    let flow = flow_on(&ExampleWorld::new());
    let person = PersonAtHost {
        show_who_acts: None,
        consent: Consent::Ask(Box::new(|_| panic!("a stream that reads asks no consent"))),
    };

    let given = stream(
        &flow,
        options("fixture.stream.count", json!({"to": 2}), person),
        None,
    )
    .await;

    assert_eq!(given.end.unwrap(), json!({"count": 2}));
}

#[scenario]
async fn a_stream_is_not_a_query_or_a_command_and_the_reverse() {
    let flow = flow_on(&ExampleWorld::new());

    let called = flow
        .call(options(
            "fixture.stream.count",
            json!({"to": 1}),
            PersonAtHost::nobody(),
        ))
        .await;
    let changing = flow
        .call(options(
            "fixture.stream.record",
            json!({"path": "notes.txt", "count": 1}),
            consenting(),
        ))
        .await;
    let streamed = stream(
        &flow,
        options(
            "fixture.query.record",
            json!({"path": "notes.txt", "count": 1}),
            PersonAtHost::nobody(),
        ),
        None,
    )
    .await;

    assert_eq!(called.unwrap_err().code, "wrong_kind");
    assert_eq!(changing.unwrap_err().code, "wrong_kind");
    assert_eq!(streamed.end.unwrap_err().code, "wrong_kind");
    assert!(streamed.items.is_empty());
}

/// A files port whose first write waits at a gate once it started, and then finishes whatever
/// the call's cancellation says, as a port does whose call is already on its way: it writes,
/// reports its effect and returns. Every other write checks the cancellation first.
struct GatedFiles {
    store: SubstituteFiles,
    entered: Rc<Cell<bool>>,
    gate: RefCell<Option<oneshot::Receiver<()>>>,
}

#[async_trait(?Send)]
impl FilesRead for GatedFiles {
    async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
        self.store.read(path).await
    }

    async fn read_from(&self, path: &str, offset: u64) -> Result<FileChunks, Failure> {
        self.store.read_from(path, offset).await
    }

    async fn stat(&self, path: &str) -> Result<FileStat, Failure> {
        self.store.stat(path).await
    }

    async fn list(&self, directory: &str) -> Result<Vec<FileEntry>, Failure> {
        self.store.list(directory).await
    }
}

#[async_trait(?Send)]
impl Files for GatedFiles {
    async fn write(
        &self,
        context: &CallContext,
        path: &str,
        mut chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        let gate = self.gate.borrow_mut().take();
        if gate.is_none() && context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }
        if let Some(gate) = gate {
            self.entered.set(true);
            let _ = gate.await;
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = chunks.next().await {
            bytes.extend(chunk?);
        }
        self.store.put(path, bytes.clone());
        report_file_written(context, path, bytes.len() as u64);

        Ok(FileWritten {
            bytes: bytes.len() as u64,
        })
    }

    async fn write_from(
        &self,
        context: &CallContext,
        part: &str,
        offset: u64,
        chunks: FileChunks,
    ) -> Result<FileWritten, Failure> {
        self.store.write_from(context, part, offset, chunks).await
    }

    async fn promote(
        &self,
        context: &CallContext,
        part: &str,
        target: &str,
    ) -> Result<FileWritten, Failure> {
        self.store.promote(context, part, target).await
    }

    async fn remove(&self, context: &CallContext, path: &str) -> Result<(), Failure> {
        self.store.remove(context, path).await
    }
}

/// Gives the executor its turn once.
async fn turn() {
    let mut given = false;
    std::future::poll_fn(|task| {
        if given {
            return Poll::Ready(());
        }
        given = true;
        task.waker().wake_by_ref();

        Poll::Pending
    })
    .await;
}

#[scenario]
async fn a_cancel_while_the_producer_waits_in_a_port_does_not_drop_it() {
    let world = ExampleWorld::new();
    let (release, gate) = oneshot::channel();
    let entered = Rc::new(Cell::new(false));
    let files = GatedFiles {
        store: world.files.clone(),
        entered: entered.clone(),
        gate: RefCell::new(Some(gate)),
    };
    let simple = SimplePorts {
        files: Rc::new(files),
        ..world.simple_ports()
    };
    let flow = CallFlow::new(simple, world.networks()).mount::<XFixtureRouter>();
    let mut call = options(
        "fixture.stream.record",
        json!({"path": "notes.txt", "count": 3}),
        consenting(),
    );
    let cancellation = Cancellation::new();
    call.cancellation = cancellation.clone();
    let mut items = Vec::new();

    // The first write is in flight at the gate; the call is cancelled there, and only then does
    // the write finish. The producer must still be there to record it.
    let (end, ()) = join(
        flow.call_stream(call, &mut |item| items.push(item)),
        async {
            while !entered.get() {
                turn().await;
            }
            cancellation.cancel();
            turn().await;
            release.send(()).unwrap();
        },
    )
    .await;

    let error = end.unwrap_err();
    assert_eq!(error.code, "cancelled", "{error:?}");
    assert_eq!(
        error.effects,
        vec![json!({"kind": "file_written", "path": "notes.txt", "bytes": 2})],
        "the write that was in flight is recorded"
    );
    assert!(
        items.is_empty(),
        "no item is handed over after the cancel: {items:?}"
    );
    assert_eq!(world.files.get("notes.txt"), Some(b"1\n".to_vec()));
}

#[scenario]
async fn a_plan_that_changed_after_the_person_saw_it_opens_no_stream_and_writes_nothing() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let changing = world.files.clone();
    let person = PersonAtHost {
        show_who_acts: None,
        consent: Consent::Ask(Box::new(move |_question| {
            // The person looks at the plan, and the file it speaks of changes meanwhile.
            changing.put("notes.txt", b"somebody was here".to_vec());

            Box::pin(async { ConsentAnswer::Given })
        })),
    };

    let given = stream(
        &flow,
        options(
            "fixture.stream.record",
            json!({"path": "notes.txt", "count": 2}),
            person,
        ),
        None,
    )
    .await;

    assert_eq!(given.end.unwrap_err().code, "plan_changed");
    assert!(given.items.is_empty());
    assert_eq!(
        world.files.get("notes.txt"),
        Some(b"somebody was here".to_vec())
    );
}

#[scenario]
async fn a_command_is_no_stream() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let given = stream(
        &flow,
        options(
            "fixture.command.stamp",
            json!({"path": "notes.txt"}),
            consenting(),
        ),
        None,
    )
    .await;

    assert_eq!(given.end.unwrap_err().code, "wrong_kind");
    assert_eq!(world.files.get("notes.txt"), None, "nothing was written");
}

#[scenario]
async fn the_plan_of_a_stream_that_changes_is_mounted_with_it() {
    let flow = flow_on(&ExampleWorld::new());
    let operations = flow.operations();
    let find = |id: &str| {
        operations
            .iter()
            .find(|operation| operation.operation_id == id)
    };

    let record = find("fixture.stream.record").unwrap();
    let plan = record
        .plan
        .as_ref()
        .expect("the stream that changes has its plan");

    assert!(record.changes());
    assert_eq!(plan.operation_id, "fixture.query.record");
    assert!(!find("fixture.stream.count").unwrap().changes());
    assert!(find("fixture.stream.tail").unwrap().plan.is_none());
}

#[scenario]
async fn the_test_router_follows_no_stream_that_is_missing_or_changes() {
    let flow = flow_on(&ExampleWorld::new());

    assert_eq!(flow.check_mounts(), Ok(()));
}

#[scenario]
async fn every_example_of_the_test_router_gives_its_items_and_its_end() {
    let operations = flow_on(&ExampleWorld::new()).operations();
    let examples = example_calls(&operations);

    assert!(
        examples.len() >= 8,
        "the examples of every operation are run"
    );
    for example in examples {
        let world = ExampleWorld::new();
        let flow = flow_on(&world);

        run_example(&flow, &example, ExampleWorld::NETWORK, ExampleWorld::KEY)
            .await
            .unwrap();
    }
}
