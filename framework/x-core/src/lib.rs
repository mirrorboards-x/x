//! The call context of an operation and the value types every layer of `x` shares (x-spec,
//! chapter "Operacja").
//!
//! An operation gets three things: its context, its ports and its request. The context
//! ([`CallContext`]) answers "who": the acting key ([`NamedKey`]) or none and every other key the
//! request names by a field of the type [`KeyLabel`], each with the scope of a delegated key
//! ([`Delegation`]); it also carries the cancellation signal
//! ([`Cancellation`]) and the list of effects the changing port calls reported ([`Effect`]). It
//! gives no access to the surroundings and no authority: the ports of a call are bound to the
//! call's network ([`Network`]) and to its context, and they are what reaches the surroundings.
//!
//! Every failure is Korea's neutral [`Failure`] with a kind from [`ErrorKind`] (decision X-16);
//! the framework's own codes are listed in [`failures`].
//!
//! This crate runs on every host, the browser included, so it touches no file, environment,
//! process, system clock, thread or global state (decision X-8).

#![forbid(unsafe_code)]

pub mod cancellation;
pub mod chain_types;
pub mod context;
pub mod decimal;
pub mod delegation;
pub mod effect;
pub mod failures;
pub mod key;
pub mod named_key;
pub mod network;
pub mod plan;
pub mod tls_roots;

pub use cancellation::Cancellation;
pub use chain_types::{BudgetSubject, Coin, GrantExpiration, Transaction};
pub use context::{CallContext, CallContextOptions};
pub use decimal::Decimal;
pub use delegation::{Delegated, Delegation};
pub use effect::{Effect, EffectKind, PortName};
pub use key::{ADDRESS_PREFIX, Address, KeyLabel, PublicKey};
/// The honest integers of a contract: a number checked to fit 2^53 − 1, and a decimal integer
/// written as text (x-spec, "Błąd").
pub use korea_core::neutral::{DecimalString, SafeInteger};
pub use korea_core::neutral::{ErrorCode, ErrorKind, Failure};
/// The plan of a command and its digest are Korea's neutral types.
pub use korea_core::neutral::{PlanDigest, PlanWithConsent, PlanWithoutConsent};
pub use named_key::NamedKey;
pub use network::{Network, NetworkKind};
