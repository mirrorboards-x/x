//! The terminal a run of `x` talks to: standard output for the one result, standard error for
//! everything else, and the person, who is there only when standard input is a terminal.

use std::cell::RefCell;
use std::io::{BufRead as _, IsTerminal as _, Write};
use std::rc::Rc;

/// The person at the terminal.
pub trait Person {
    /// Asks `question` on standard error and gives the line typed, without its end; `None`
    /// at the end of input.
    fn ask(&self, question: &str) -> Option<String>;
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

/// The person who types on this process's standard input.
struct PersonAtStandardInput;

impl Person for PersonAtStandardInput {
    fn ask(&self, question: &str) -> Option<String> {
        let mut standard_error = std::io::stderr();
        let _ = standard_error.write_all(question.as_bytes());
        let _ = standard_error.flush();

        let mut line = String::new();
        let read = std::io::stdin().lock().read_line(&mut line).ok()?;
        if read == 0 {
            return None;
        }

        Some(line.trim_end_matches(['\n', '\r']).to_owned())
    }
}
