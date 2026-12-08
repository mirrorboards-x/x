//! The person at a host, as the flow talks to them: who acts is shown once, and a command whose
//! plan needs consent asks for it. An operation never sees the person.

use std::future::Future;
use std::pin::Pin;

use korea_core::neutral::Value;
use serde::{Deserialize, Serialize};

use crate::who_acts::ShowWhoActs;

/// How the flow reaches the person at the host.
pub struct PersonAtHost {
    /// Shows who acts; `None` for a host that shows nothing of it.
    pub show_who_acts: Option<ShowWhoActs>,
    pub consent: Consent,
}

impl PersonAtHost {
    /// A host without a person: it shows nothing and has nobody to ask.
    pub fn nobody() -> Self {
        Self {
            show_who_acts: None,
            consent: Consent::NobodyToAsk,
        }
    }
}

/// The three forms of consent (x-spec, "Jeden przebieg wywołania"). A command whose plan needs
/// none runs at once whatever this says.
pub enum Consent {
    /// The flow calls the plan, hands it to the host and waits for the person's answer.
    Ask(AskConsent),
    /// Consent given in advance (`--yes` in the terminal): the command runs without its plan.
    GivenInAdvance,
    /// Nobody to ask: the command ends with `consent_required` and changes nothing.
    NobodyToAsk,
}

/// What a host does with the plan: shows it and answers with the person's decision.
pub type AskConsent = Box<dyn FnOnce(ConsentQuestion) -> ConsentFuture>;

/// The answer of the person, when it comes; the caller's cancellation ends the wait.
pub type ConsentFuture = Pin<Box<dyn Future<Output = ConsentAnswer>>>;

/// The plan a person is asked to consent to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsentQuestion {
    /// The command that runs after a yes, e.g. `identity.command.create`.
    pub command_id: String,
    /// The query that answered with the plan, e.g. `identity.query.create`.
    pub plan_id: String,
    /// The plan as the plan query answered it.
    pub plan: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentAnswer {
    Given,
    Refused,
    NobodyToAsk,
}
