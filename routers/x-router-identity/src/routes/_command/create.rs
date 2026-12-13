use aura_chain_sdk::aura::identity::v1::{
    KeyRole, MsgAcceptKey, MsgCreateIdentity, MsgCreateIdentityResponse,
    QueryIdentityByActiveKeyRequest, QueryIdentityByNameRequest,
};
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{
    CallContext, Coin, DecimalString, ErrorKind, Failure, KeyLabel, NamedKey, Transaction,
};
use x_ports::chain::identity::{IDENTITY_BY_ACTIVE_KEY, IDENTITY_BY_NAME};
use x_ports::chain::{Chain, ChainError, ChainRead, TxMessage};

use crate::ports::IdentityPorts;
use crate::queries::{ERRORS, INVALID_NAME, KEY_IN_USE, NAME_TAKEN, is_identity_not_found};
use crate::routes::_query::create::{PlannedAcceptance, planned};

/// The gas the plan assumes the second transaction, the active key's `MsgAcceptKey`, uses in
/// its simulation, since nothing can simulate that transaction before the first is in a block
/// (the identity does not exist yet, and the active key may have no account). The plan turns it
/// into gas wanted and fee as any simulated gas, times the network's adjustment
/// (`ChainRead::estimate_of_gas`), so the fee a plan shows is the fee signed. After the first
/// block the command simulates the acceptance and signs nothing when the simulation used more
/// than this; otherwise the transaction asks for at least the gas its simulation used.
///
/// Measured on `aura-local-1` on 2026-12-08 with the chain port's simulation, which pays a fee
/// as the block does, for the first transaction of a fresh account (its public key set, its
/// signature checked): for names of 12 and 32 characters the simulation used 73705 and 74625
/// gas, and the block 71980 and 72900, 1725 less each. The assumption is about 1.34 times the
/// larger simulation; with the localnet's adjustment 1.5 the acceptance asks for 150000 gas. It
/// is no bound the chain promises: an acceptance whose simulation uses more stops the command
/// with `acceptance_gas_over_expected` before the active key signs.
pub const ACCEPTANCE_GAS_EXPECTED: u64 = 100_000;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = IdentityCreateRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The new identity's name, e.g. `acme`; the chain decides which names are valid.
    #[word]
    pub name: String,
    /// The label of the signer's key that becomes the identity's active key, e.g.
    /// `acme_active`. Without it, or with a label of a key at the acting key's address, the
    /// active key is the acting key, accepted at once (ID-47); another key accepts its offer in
    /// a second transaction, signed by itself. A delegated key is never an identity's key.
    pub active_key: Option<KeyLabel>,
    /// What the control key sends another active key for its own later transactions, in the
    /// network's fee denomination, e.g. `1000000`; beyond the fee of its acceptance, which is
    /// always sent. Without it, nothing more.
    pub active_key_funds: Option<DecimalString>,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The identity created.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityCreateResponse)]
pub struct Response {
    /// The new identity's number on the chain.
    pub id: DecimalString,
    pub name: String,
    /// The transaction that created it, signed by the acting key.
    pub transaction: Transaction,
    /// What the first transaction sent another active key: the fee of its acceptance and the
    /// funds asked for; `null` when the acting key is the active key.
    pub sent_to_active_key: Option<Coin>,
    /// The transaction in which another active key accepted its offer, signed by itself;
    /// `null` when the acting key is the active key.
    pub acceptance: Option<Transaction>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The active key is a delegated key, which acts for the active key of its identity and is
    /// never the key of an identity itself (decision X-29).
    #[refusal(
        bad_request,
        code = "active_key_delegated",
        message = "`{label}` is a delegated key: it acts for the active key of the identity {identity} and is never the key of an identity itself, so name a key of your own as the active key"
    )]
    ActiveKeyDelegated { label: String, identity: String },

    /// The funds of the active key are no amount, or there is no other active key to send them.
    #[refusal(bad_request, code = "active_key_funds_invalid", message = "{reason}")]
    ActiveKeyFundsInvalid { reason: String },

    /// The chain takes no identity of this name.
    #[refusal(
        bad_request,
        code = "name_invalid",
        message = "the chain takes no identity named {name}: {log}"
    )]
    NameInvalid { name: String, log: String },

    /// Another identity has the name.
    #[refusal(
        conflict,
        code = "name_taken",
        message = "an identity is named {name} already"
    )]
    NameTaken { name: String },

    /// The active key is the active key of another identity; a key acts for one identity.
    #[refusal(
        conflict,
        code = "active_key_in_use",
        message = "{active_key} is the active key of another identity already, and a key acts for one identity"
    )]
    ActiveKeyInUse { active_key: String },

    /// The identity exists, and the simulation of the active key's acceptance used more gas than
    /// the plan assumed; the active key signed nothing.
    #[refusal(
        conflict,
        code = "acceptance_gas_over_expected",
        message = "the identity {name} exists, and its active key `{label}` did not accept it: the acceptance's simulation used {gas} gas, more than the {expected} the plan assumed, so the key signed nothing. The key received {sent} in the first transaction; `x identity show {name}` shows the identity, and `x identity key accept {name} --key {label}` simulates the acceptance again and pays a fee for the gas it uses, which the key must hold"
    )]
    AcceptanceGasOverExpected {
        name: String,
        label: String,
        gas: u64,
        expected: u64,
        sent: String,
    },

    /// The identity exists, and its active key did not accept its offer: the signer, the
    /// simulation, `check_tx` or the block refused the acceptance. A refusal in the block took
    /// the acceptance's fee from the key, and the cause says so.
    #[refusal(
        conflict,
        code = "active_key_not_accepted",
        message = "the identity {name} exists, and its active key `{label}` did not accept it: {cause}; `x identity show {name}` shows it, and `x identity key accept {name} --key {label}` finishes it"
    )]
    ActiveKeyNotAccepted {
        name: String,
        label: String,
        cause: String,
    },
}

/// The other key a request names as the active key, which the call flow resolved into the
/// context: `None` without one and for a key at the address the acting key acts for, the acting
/// key itself, another label of its public key or, for a delegated acting key, the key it acts
/// for; `active_key_delegated` for a delegated key, which is never an identity's key.
pub(crate) fn other_active_key<'context>(
    context: &'context CallContext,
    request: &Request,
) -> Result<Option<&'context NamedKey>, Refused<Error>> {
    let acting = context.required_acting_key()?;
    let Some(label) = &request.active_key else {
        return Ok(None);
    };
    let key = context.named_key(label)?;
    if let Some(delegated) = &key.delegated {
        return Err(Error::ActiveKeyDelegated {
            label: label.to_string(),
            identity: delegated.delegation.identity.clone(),
        }
        .into());
    }

    Ok(Some(key).filter(|key| key.address() != acting.acting_address()))
}

/// The funds a request sends another active key beyond the fee of its acceptance: 0 without
/// them; `active_key_funds_invalid` for a negative amount and for funds without another active
/// key.
pub(crate) fn active_key_funds_of(
    request: &Request,
    other_active_key: Option<&NamedKey>,
) -> Result<u128, Refused<Error>> {
    let Some(funds) = &request.active_key_funds else {
        return Ok(0);
    };
    if other_active_key.is_none() {
        return Err(Error::ActiveKeyFundsInvalid {
            reason: "funds go only to an active key other than the acting key, which accepts \
                     its offer in a second transaction"
                .to_owned(),
        }
        .into());
    }

    funds.as_str().parse::<u128>().map_err(|_| {
        Error::ActiveKeyFundsInvalid {
            reason: format!(
                "{funds} is no amount: a whole number of the fee denomination, at least 0"
            ),
        }
        .into()
    })
}

/// The creation's message: the acting key is the control key, and the active key the other key
/// or the same address.
pub(crate) fn message_of(
    context: &CallContext,
    request: &Request,
    other_active_key: Option<&NamedKey>,
) -> Result<MsgCreateIdentity, Refused<Error>> {
    let control_key = context.required_acting_key()?.acting_address();
    let active_key = match other_active_key {
        Some(key) => key.address(),
        None => control_key.clone(),
    };

    Ok(MsgCreateIdentity {
        control_key: control_key.to_string(),
        name: request.name.clone(),
        active_key: active_key.to_string(),
    })
}

/// The active key's acceptance of its offer, which it signs itself.
pub(crate) fn acceptance_of(message: &MsgCreateIdentity) -> MsgAcceptKey {
    MsgAcceptKey {
        key: message.active_key.clone(),
        name: message.name.clone(),
        role: KeyRole::Active as i32,
        ..Default::default()
    }
}

/// Refuses a name another identity has and an active key another identity acts with, before
/// anything is signed.
pub(crate) async fn refuse_what_is_taken(
    chain: &ChainRead,
    message: &MsgCreateIdentity,
) -> Result<(), Refused<Error>> {
    let query = QueryIdentityByNameRequest {
        name: message.name.clone(),
    };
    match chain.query(IDENTITY_BY_NAME, &query).await {
        Ok(_) => {
            return Err(Error::NameTaken {
                name: message.name.clone(),
            }
            .into());
        }
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => {}
        Err(error) => return Err(Failure::from(error).into()),
    }

    let query = QueryIdentityByActiveKeyRequest {
        address: message.active_key.clone(),
    };
    match chain.query(IDENTITY_BY_ACTIVE_KEY, &query).await {
        Ok(_) => Err(Error::ActiveKeyInUse {
            active_key: message.active_key.clone(),
        }
        .into()),
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => Ok(()),
        Err(error) => Err(Failure::from(error).into()),
    }
}

/// The module's refusals of a creation as the router's own codes, through the module's table of
/// errors; any other stays `chain_refused`.
pub(crate) fn refusal_of(error: ChainError, message: &MsgCreateIdentity) -> Refused<Error> {
    let Some(refusal) = error.refusal().cloned() else {
        return Failure::from(error).into();
    };

    match refusal.registered_in(ERRORS) {
        Some(&KEY_IN_USE) => Error::ActiveKeyInUse {
            active_key: message.active_key.clone(),
        }
        .into(),
        Some(&NAME_TAKEN) => Error::NameTaken {
            name: message.name.clone(),
        }
        .into(),
        Some(&INVALID_NAME) => Error::NameInvalid {
            name: message.name.clone(),
            log: refusal.log,
        }
        .into(),
        _ => Failure::from(error).into(),
    }
}

/// What a failure after the first transaction's broadcast says it knows: the identity exists, or
/// may exist once that transaction is in a block, how to see it, and how to finish it while it
/// still offers the active key to another key.
struct AfterCreation<'request> {
    name: &'request str,
    /// The other active key, which accepts its offer in the second transaction.
    active_key: Option<&'request KeyLabel>,
}

impl AfterCreation<'_> {
    /// `failure` with `known`, what is known of the identity, and how to see and finish it, in
    /// its message; its code stays.
    fn told(&self, failure: Failure, known: &str) -> Failure {
        let name = self.name;
        let finish = match self.active_key {
            Some(label) => format!(
                "; while it shows the offer of the active key to `{label}`, `x identity key \
                 accept {name} --key {label}` finishes it"
            ),
            None => String::new(),
        };

        Failure {
            message: format!(
                "{}; {known}: `x identity show {name}` tells{finish}",
                failure.message
            ),
            ..failure
        }
    }

    /// A failure once the first transaction is in a block.
    fn exists(&self, failure: Failure) -> Failure {
        self.told(failure, &format!("the identity {} exists", self.name))
    }

    /// The first transaction `hash` refused in its block: the identity does not exist, and the
    /// acting key paid the transaction's fee, `paid`, or, when the chain's ante handler refused
    /// it in the block, nothing. Nothing offers the active key anything.
    fn not_created(&self, failure: Failure, hash: &str, paid: Option<&Coin>) -> Failure {
        let name = self.name;
        let fee = match paid {
            Some(fee) => format!(
                "the acting key paid the fee of the refused transaction {hash}, {} {}",
                fee.amount, fee.denom
            ),
            None => format!(
                "the refused transaction {hash} paid no fee, since the chain's ante handler \
                 refused it"
            ),
        };

        Failure {
            message: format!(
                "{}; the identity {name} does not exist, and {fee}: `x identity show {name}` \
                 tells",
                failure.message
            ),
            ..failure
        }
    }

    /// A failure after the first transaction `hash` was broadcast and before x saw its block.
    fn may_exist(&self, failure: Failure, hash: &str) -> Failure {
        self.told(
            failure,
            &format!(
                "the identity {} may exist once the transaction {hash} is in a block",
                self.name
            ),
        )
    }

    /// A failure after the acceptance `hash` was broadcast and before x saw its block.
    fn may_be_accepted(&self, failure: Failure, hash: &str) -> Failure {
        self.told(
            failure,
            &format!(
                "the identity {} exists, and its active key's acceptance {hash} may still be in \
                 a block",
                self.name
            ),
        )
    }
}

/// A refusal as one failure: the router's own error with its code and message, or the failure
/// from outside, so a message can tell more of what is known.
fn failure_of(refused: Refused<Error>) -> Failure {
    match refused {
        Refused::Own(error) => {
            let code = error.error_code();

            Failure::new(code.kind, code.code, error.message())
        }
        Refused::Outside(failure) => failure,
    }
}

/// Whether the caller cancelled: Ctrl-C at any point of the command is `cancelled`.
fn is_cancelled(failure: &Failure) -> bool {
    failure.kind == ErrorKind::Cancelled
}

/// Creates a top-level identity: the acting key signs `MsgCreateIdentity` as its control key
/// and pays the name's price, the deposit and the fee. The command computes its plan as the
/// plan query does and signs the fees that plan shows; with the digest of the plan the person
/// saw, a plan that changed since is `plan_changed` and nothing is signed.
///
/// With the acting key as the active key the identity acts at once, in one transaction. Another
/// active key, a key of the signer named by its label, takes two: the first also sends it the
/// fee of its acceptance and the funds asked for, which create its account, and in the second,
/// once the first is in a block, it accepts its offer with its own signature. Ctrl-C at any
/// point is `cancelled`; every failure after the first transaction's broadcast says in its
/// message whether the identity exists or may exist, how to see it and how to finish it.
#[operation(
    summary = "Create an identity controlled by the acting key",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), &request).await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;
    let acting = context.required_acting_key()?;
    let after = AfterCreation {
        name: &request.name,
        active_key: planned.acceptance.as_ref().map(|second| &second.key.label),
    };

    let submitted = ports
        .chain
        .submit(
            std::slice::from_ref(&acting.label),
            planned.messages,
            &planned.estimate,
        )
        .await
        .map_err(|error| match error {
            ChainError::OutcomeUnknown { hash, failure, .. } => {
                after.may_exist(failure, &hash).into()
            }
            ChainError::RefusedInBlock {
                ref hash,
                fee_taken,
                ..
            } => {
                let hash = hash.clone();
                let failure = failure_of(refusal_of(error, &planned.message));
                let paid = fee_taken.then(|| planned.estimate.fee());

                after.not_created(failure, &hash, paid).into()
            }
            known => refusal_of(known, &planned.message),
        })?;
    // The first transaction is in a block, so the identity exists; its answer is read before
    // the second transaction, so no failure to read it comes after both.
    let created: MsgCreateIdentityResponse = submitted
        .response(0)
        .map_err(|failure| after.exists(failure))?;
    let transaction = submitted
        .transaction()
        .map_err(|failure| after.exists(failure))?;

    let acceptance = match &planned.acceptance {
        Some(second) => Some(accept(&ports.chain, &after, second).await?),
        None => None,
    };

    Ok(Response {
        id: DecimalString::from(created.identity_id),
        name: request.name,
        transaction,
        sent_to_active_key: planned.acceptance.map(|second| second.sent),
        acceptance,
    })
}

/// The second transaction: the active key accepts its offer with the gas and fee of the plan.
/// It is simulated first, now that the identity and the key's account exist; when the
/// simulation uses more gas than the plan assumed, the key signs nothing. The code of a failure
/// says what is known of the acceptance: `active_key_not_accepted` when it is known not to have
/// accepted, `cancelled` for Ctrl-C before its broadcast, and the failure's own code when it was
/// broadcast and its block is not known. A refusal of the messages in the block took the
/// acceptance's fee from the key, which may then hold too little for `x identity key accept`; a
/// refusal of the chain's ante handler took nothing; the message says which.
/// Every message says what is known of the identity and how to finish it.
async fn accept(
    chain: &Chain,
    after: &AfterCreation<'_>,
    second: &PlannedAcceptance,
) -> Result<Transaction, Refused<Error>> {
    let label = &second.key.label;
    let not_accepted = |failure: Failure| -> Refused<Error> {
        if is_cancelled(&failure) {
            return after.exists(failure).into();
        }

        Error::ActiveKeyNotAccepted {
            name: after.name.to_owned(),
            label: label.to_string(),
            cause: format!("{}: {}", failure.code, failure.message),
        }
        .into()
    };
    let messages = vec![TxMessage::of(&second.message)];

    let simulated = chain
        .reading()
        .estimate(std::slice::from_ref(label), &messages)
        .await
        .map_err(|error| not_accepted(error.into()))?;
    if simulated.gas_used() > ACCEPTANCE_GAS_EXPECTED {
        return Err(Error::AcceptanceGasOverExpected {
            name: after.name.to_owned(),
            label: label.to_string(),
            gas: simulated.gas_used(),
            expected: ACCEPTANCE_GAS_EXPECTED,
            sent: format!("{} {}", second.sent.amount, second.sent.denom),
        }
        .into());
    }

    let submitted = chain
        .submit(std::slice::from_ref(label), messages, &second.estimate)
        .await
        .map_err(|error| match error {
            ChainError::OutcomeUnknown { hash, failure, .. } => {
                after.may_be_accepted(failure, &hash).into()
            }
            ChainError::RefusedInBlock { fee_taken, .. } => {
                let fee = second.estimate.fee();
                let failure = Failure::from(error);
                let paid = if fee_taken {
                    format!(
                        "that fee, {} {}, came from `{label}`, so the key may hold too little now \
                         for `x identity key accept`, whose transaction pays its own fee",
                        fee.amount, fee.denom
                    )
                } else {
                    format!(
                        "`{label}` paid no fee, so it still holds what the first transaction sent \
                         it"
                    )
                };

                Error::ActiveKeyNotAccepted {
                    name: after.name.to_owned(),
                    label: label.to_string(),
                    cause: format!("{}: {}; {paid}", failure.code, failure.message),
                }
                .into()
            }
            known => not_accepted(known.into()),
        })?;

    submitted.transaction().map_err(|failure| {
        after
            .told(
                failure,
                &format!(
                    "the identity {} exists, and its active key accepted it in the transaction {}",
                    after.name, submitted.hash
                ),
            )
            .into()
    })
}
