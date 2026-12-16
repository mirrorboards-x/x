//! The terminal host as a library on the substitute ports of the world of the examples, with
//! buffers for its outputs and a scripted person. Each test file uses part of it.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::rc::Rc;

use futures::executor::block_on;
use x_core::Cancellation;
use x_host_terminal::program::{Configuration, ConfigurationError, TerminalHost, run_program};
use x_host_terminal::show::ExitStatus;
use x_host_terminal::terminal::{Answer, Person, Terminal};
use x_host_terminal::with_the_terminals_routers;
use x_ports_substitute::ExampleWorld;

/// What one run printed and how it ended.
#[derive(Debug)]
pub struct Run {
    pub status: ExitStatus,
    pub standard_output: String,
    pub standard_error: String,
}

/// A person who answers from a script and keeps the questions.
pub struct ScriptedPerson {
    answers: RefCell<VecDeque<String>>,
    pub questions: RefCell<Vec<String>>,
}

impl ScriptedPerson {
    pub fn answering(answers: &[&str]) -> Rc<Self> {
        Rc::new(Self {
            answers: RefCell::new(answers.iter().map(|answer| (*answer).to_owned()).collect()),
            questions: RefCell::new(Vec::new()),
        })
    }
}

impl Person for ScriptedPerson {
    fn ask(&self, question: &str) -> Answer {
        self.questions.borrow_mut().push(question.to_owned());

        Box::pin(std::future::ready(self.answers.borrow_mut().pop_front()))
    }
}

/// A person who presses Ctrl-C at the first question: the question is kept, the call's
/// cancellation comes at once, as the terminal's own thread sets it, and no answer ever does.
pub struct CancellingPerson {
    pub questions: RefCell<Vec<String>>,
    cancellation: Cancellation,
}

impl CancellingPerson {
    /// The person and the cancellation they press; give the same cancellation to the run.
    pub fn new() -> (Rc<Self>, Cancellation) {
        let cancellation = Cancellation::new();
        let person = Rc::new(Self {
            questions: RefCell::new(Vec::new()),
            cancellation: cancellation.clone(),
        });

        (person, cancellation)
    }
}

impl Person for CancellingPerson {
    fn ask(&self, question: &str) -> Answer {
        self.questions.borrow_mut().push(question.to_owned());
        self.cancellation.cancel();

        Box::pin(std::future::pending())
    }
}

/// The host of the program, with every router, on `world`.
pub fn host_on(world: &ExampleWorld) -> TerminalHost {
    let ports = world.simple_ports();
    let signer = ports.signer.clone();
    let networks = world.networks();

    host_configured_by(
        world,
        Box::new(move || {
            Ok(Configuration {
                networks: networks.clone(),
                signer: signer.clone(),
            })
        }),
    )
}

/// The host on `world` whose configuration `configure` reads, e.g. a broken one.
pub fn host_configured_by(
    world: &ExampleWorld,
    configure: Box<dyn Fn() -> Result<Configuration, ConfigurationError>>,
) -> TerminalHost {
    let ports = world.simple_ports();

    TerminalHost {
        network: ports.network,
        clock: ports.clock,
        files: ports.files,
        connection: ports.connection,
        randomness: ports.randomness,
        routers: with_the_terminals_routers,
        configure,
    }
}

/// The routers of the test router of the streams mounted beside the terminal's.
pub fn with_the_test_router(flow: x_flow::CallFlow) -> x_flow::CallFlow {
    with_the_terminals_routers(flow).mount::<x_fixture_router::XFixtureRouter>()
}

/// The host on `world` with the test router of the streams mounted beside the terminal's routers.
pub fn host_with_streams(world: &ExampleWorld) -> TerminalHost {
    TerminalHost {
        routers: with_the_test_router,
        ..host_on(world)
    }
}

/// `x <arguments>` on `world`, with `person` at the terminal or nobody.
pub fn run_on(world: &ExampleWorld, arguments: &[&str], person: Option<Rc<dyn Person>>) -> Run {
    run_host(&host_on(world), arguments, person, Cancellation::new())
}

/// `x <arguments>` on `host`, with `person` at the terminal or nobody, cancelled by
/// `cancellation`.
pub fn run_host(
    host: &TerminalHost,
    arguments: &[&str],
    person: Option<Rc<dyn Person>>,
    cancellation: Cancellation,
) -> Run {
    let standard_output = Rc::new(RefCell::new(Vec::<u8>::new()));
    let standard_error = Rc::new(RefCell::new(Vec::<u8>::new()));
    let terminal = Terminal {
        standard_output: standard_output.clone(),
        standard_error: standard_error.clone(),
        person,
    };

    let arguments: Vec<OsString> = std::iter::once("x")
        .chain(arguments.iter().copied())
        .map(OsString::from)
        .collect();
    let status = block_on(run_program(host, arguments, &terminal, cancellation));

    Run {
        status,
        standard_output: String::from_utf8(standard_output.borrow().clone()).unwrap(),
        standard_error: String::from_utf8(standard_error.borrow().clone()).unwrap(),
    }
}

/// `x <arguments>` on a fresh world, with nobody at the terminal.
pub fn run(arguments: &[&str]) -> Run {
    run_on(&ExampleWorld::new(), arguments, None)
}

/// Standard output that presses Ctrl-C when the given number of lines was written: the
/// cancellation comes as the terminal's own thread sets it, in the middle of a stream.
struct CancelsAfterLines {
    written: Rc<RefCell<Vec<u8>>>,
    lines: usize,
    cancellation: Cancellation,
}

impl std::io::Write for CancelsAfterLines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.written.borrow_mut().extend_from_slice(bytes);
        let seen = self
            .written
            .borrow()
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        if seen >= self.lines {
            self.cancellation.cancel();
        }

        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `x <arguments>` on `host` with nobody at the terminal, cancelled when `lines` lines were
/// written to standard output; how it ended and everything it wrote.
pub fn run_cancelled_after_lines(
    host: &TerminalHost,
    arguments: &[&str],
    lines: usize,
) -> (ExitStatus, String) {
    let written = Rc::new(RefCell::new(Vec::new()));
    let cancellation = Cancellation::new();
    let terminal = Terminal {
        standard_output: Rc::new(RefCell::new(CancelsAfterLines {
            written: written.clone(),
            lines,
            cancellation: cancellation.clone(),
        })),
        standard_error: Rc::new(RefCell::new(Vec::<u8>::new())),
        person: None,
    };
    let arguments: Vec<OsString> = std::iter::once("x")
        .chain(arguments.iter().copied())
        .map(OsString::from)
        .collect();

    let status = block_on(run_program(host, arguments, &terminal, cancellation));
    let written = String::from_utf8(written.borrow().clone()).unwrap();

    (status, written)
}
