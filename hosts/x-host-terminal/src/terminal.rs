//! The terminal a run of `x` talks to: standard output for the one result, standard error for
//! everything else, and the person, who is there only when standard input is a terminal.
//!
//! A question waits for its answer without blocking the run: the line is read on a thread of
//! its own, so Ctrl-C ends the wait like any other (the call ends with `cancelled`) and the run
//! ends with its error. Ctrl-C is caught from the start of the run ([`cancel_on_interrupt`]):
//! `x` never dies of the signal.

use std::cell::RefCell;
use std::future::Future;
use std::io::{BufRead as _, IsTerminal as _, Write};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use tokio::sync::oneshot;
use x_core::Cancellation;

/// The answer of the person, when it comes: the line typed, without its end; `None` at the end
/// of input.
pub type Answer = Pin<Box<dyn Future<Output = Option<String>>>>;

/// The person at the terminal.
pub trait Person {
    /// Asks `question` on standard error; the answer comes when the person ends the line.
    fn ask(&self, question: &str) -> Answer;
}

/// Standard output, standard error and the person of one run; clones share them.
#[derive(Clone)]
pub struct Terminal {
    pub standard_output: Rc<RefCell<dyn Write>>,
    pub standard_error: Rc<RefCell<dyn Write>>,
    /// `None` without a terminal on standard input: then nothing is asked (decision X-15).
    pub person: Option<Rc<dyn Person>>,
}

impl Terminal {
    /// The terminal of this process.
    pub fn of_this_process() -> Self {
        let has_a_person = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
        let person: Option<Rc<dyn Person>> = if has_a_person {
            Some(Rc::new(PersonAtStandardInput))
        } else {
            None
        };

        Self {
            standard_output: Rc::new(RefCell::new(std::io::stdout())),
            standard_error: Rc::new(RefCell::new(std::io::stderr())),
            person,
        }
    }

    /// Writes `text` on standard error; a failure to write it changes nothing.
    pub fn tell(&self, text: &str) {
        let mut standard_error = self.standard_error.borrow_mut();
        let _ = standard_error.write_all(text.as_bytes());
        let _ = standard_error.flush();
    }
}

/// Cancels `cancellation` at Ctrl-C (SIGINT; Ctrl-C on Windows). The handler is installed now,
/// before this returns, so the signal never ends the process; the runtime's task that turns it
/// into the cancellation runs whenever the run waits.
pub fn cancel_on_interrupt(
    runtime: &tokio::runtime::Runtime,
    cancellation: Cancellation,
) -> std::io::Result<()> {
    let _inside = runtime.enter();

    #[cfg(unix)]
    let mut interrupts = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    #[cfg(windows)]
    let mut interrupts = tokio::signal::windows::ctrl_c()?;

    runtime.spawn(async move {
        if interrupts.recv().await.is_some() {
            cancellation.cancel();
        }
    });

    Ok(())
}

/// The person who types on this process's standard input.
struct PersonAtStandardInput;

impl Person for PersonAtStandardInput {
    fn ask(&self, question: &str) -> Answer {
        let mut standard_error = std::io::stderr();
        let _ = standard_error.write_all(question.as_bytes());
        let _ = standard_error.flush();

        // The line is read on a thread of its own, which blocks; the run only waits for its
        // answer. A run that ends first leaves the thread to end with the process.
        let (answered, answer) = oneshot::channel();
        let reading = std::thread::Builder::new()
            .name("x-question".to_owned())
            .spawn(move || {
                let _ = answered.send(line_of_standard_input());
            });
        if reading.is_err() {
            return Box::pin(std::future::ready(None));
        }

        Box::pin(AnswerAtStandardInput {
            answer,
            answered: false,
        })
    }
}

/// One line of standard input, without its end; `None` at its end or when it cannot be read.
fn line_of_standard_input() -> Option<String> {
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line).ok()?;
    if read == 0 {
        return None;
    }

    Some(line.trim_end_matches(['\n', '\r']).to_owned())
}

/// The answer of [`PersonAtStandardInput`]. Given up before it came (Ctrl-C), it ends the line
/// of the question on standard error, so what follows starts on a line of its own.
struct AnswerAtStandardInput {
    answer: oneshot::Receiver<Option<String>>,
    answered: bool,
}

impl Future for AnswerAtStandardInput {
    type Output = Option<String>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let polled = Pin::new(&mut self.answer).poll(context);

        polled.map(|answer| {
            self.answered = true;
            answer.ok().flatten()
        })
    }
}

impl Drop for AnswerAtStandardInput {
    fn drop(&mut self) {
        if !self.answered {
            let mut standard_error = std::io::stderr();
            let _ = standard_error.write_all(b"\n");
            let _ = standard_error.flush();
        }
    }
}
