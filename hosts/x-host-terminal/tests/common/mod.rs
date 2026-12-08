//! The terminal host as a library on the substitute ports of the world of the examples, with
//! buffers for its outputs and a scripted person. Each test file uses part of it.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::rc::Rc;

use futures::executor::block_on;
use x_core::Cancellation;
use x_flow::CallFlow;
use x_host_terminal::program::{TerminalHost, run_program};
use x_host_terminal::show::ExitStatus;
use x_host_terminal::terminal::{Person, Terminal};
use x_ports_substitute::ExampleWorld;
use x_router_account::XAccountRouter;
use x_router_chain::XChainRouter;
use x_router_identity::XIdentityRouter;
use x_router_key::XKeyRouter;
use x_router_service::XServiceRouter;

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
    fn ask(&self, question: &str) -> Option<String> {
        self.questions.borrow_mut().push(question.to_owned());

        self.answers.borrow_mut().pop_front()
    }
}

/// The host of the program, with every router, on `world`.
pub fn host_on(world: &ExampleWorld) -> TerminalHost {
    let flow = CallFlow::new(world.simple_ports(), world.networks())
        .mount::<XChainRouter>()
        .mount::<XKeyRouter>()
        .mount::<XAccountRouter>()
        .mount::<XIdentityRouter>()
        .mount::<XServiceRouter>();

    TerminalHost { flow }
}

/// `x <arguments>` on `world`, with `person` at the terminal or nobody.
pub fn run_on(world: &ExampleWorld, arguments: &[&str], person: Option<Rc<dyn Person>>) -> Run {
    let host = host_on(world);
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
    let status = block_on(run_program(
        &host,
        arguments,
        &terminal,
        Cancellation::new(),
    ));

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
