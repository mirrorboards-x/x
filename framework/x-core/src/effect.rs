//! Effects: what a changing port call has already done or may have done (decision X-16).
//!
//! A port that changes something reports the effect to the call context. When a call fails,
//! its error carries the effects that already happened, so an agent knows that repeating the
//! call is not safe without a look. An effect is a kind from its port's closed list with the few
//! facts that say what changed, written as one flat object:
//!
//! ```json
//! {"kind": "tx_broadcast", "network": "localnet", "hash": "9F3C…"}
//! ```

use serde::Serialize;
use serde_json::{Map, Value};

/// The closed list of ports (decision X-6), and the call flow for codes no port owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortName {
    Network,
    Clock,
    Files,
    Connection,
    Randomness,
    Signer,
    Chain,
    CallFlow,
}

/// One kind of effect from a port's closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectKind {
    pub port: PortName,
    /// A stable code in `snake_case`, e.g. `tx_broadcast`.
    pub kind: &'static str,
    /// One English sentence: what has changed when a port reports this effect.
    pub description: &'static str,
}

impl EffectKind {
    /// The effect of this kind with its facts, a struct of named fields, so the facts of one
    /// kind always have one shape.
    pub fn effect<Facts: Serialize>(&self, facts: &Facts) -> Effect {
        let facts = serde_json::to_value(facts).expect("the facts of an effect serialize to JSON");
        let Value::Object(facts) = facts else {
            panic!(
                "the facts of the effect `{}` are a struct of named fields",
                self.kind
            );
        };
        assert!(
            !facts.contains_key("kind"),
            "the facts of the effect `{}` have no field `kind`",
            self.kind
        );

        Effect {
            kind: self.kind,
            facts,
        }
    }
}

/// One thing a port call changed, or may have changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Effect {
    pub kind: &'static str,
    pub facts: Map<String, Value>,
}

impl Effect {
    /// The effect as the error's JSON writes it: `kind` first, then the facts.
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("kind".to_owned(), Value::String(self.kind.to_owned()));
        object.extend(self.facts.clone());

        Value::Object(object)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const BROADCAST: EffectKind = EffectKind {
        port: PortName::Chain,
        kind: "tx_broadcast",
        description: "A transaction was broadcast.",
    };

    #[derive(Serialize)]
    struct Broadcast {
        network: &'static str,
        hash: &'static str,
    }

    #[test]
    fn an_effect_is_one_flat_object_with_its_kind() {
        let effect = BROADCAST.effect(&Broadcast {
            network: "localnet",
            hash: "9F3C",
        });

        assert_eq!(
            effect.to_json(),
            json!({"kind": "tx_broadcast", "network": "localnet", "hash": "9F3C"})
        );
    }
}
