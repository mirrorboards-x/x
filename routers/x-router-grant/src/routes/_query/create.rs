use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{BudgetSubject, CallContext, Coin, Failure, GrantExpiration, SafeInteger};
use x_ports::chain::grants::{
    TRANCHE_PERIOD_SECONDS, allowance_for_exec, budget_subject_contract, coins_text, expiration_of,
    generic_grant, hosting_exec_grant, hosting_exec_type_url, is_tranche_key, limit_text,
    term_text, tranche_period_spend_limit,
};
use x_ports::chain::identity::identity_acting_as;
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::clock::Clock;
use x_ports::signer::SignerRead;

use crate::grant::{
    Allowance, BudgetSubjectRefusal, address_of, budget_subject_of, expiration_from,
    queued_expiration, spend_limit_of, subject_text,
};
use crate::ports::GrantPortsRead;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::create::{Error, Request};

/// What granting does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantCreatePlan)]
pub struct Response {
    /// A grant lets another key act for the identity, so it asks the person first.
    pub plan: PlanWithConsent,
    /// The acting key, the identity's active key, which grants, `aura1…`.
    pub granter: String,
    /// The delegated key, `aura1…`.
    pub grantee: String,
    /// The identity whose active key grants, from the delegated key's scope.
    pub identity: String,
    /// The types of messages granted, from the delegated key's scope.
    pub messages: Vec<String>,
    /// The types of messages its `MsgHostingExec` may execute, from the delegated key's scope,
    /// the list of the one `HostingExecAuthorization` granted; empty without `MsgHostingExec`.
    pub hosting_exec_messages: Vec<String>,
    /// The budget subject that grant charges; `null` for the organization's root, and without
    /// `MsgHostingExec`.
    pub budget_subject: Option<BudgetSubject>,
    /// Until when the grants hold.
    pub expiration: GrantExpiration,
    /// What the allowance pays at most, as the chain writes coins; `null` for a tranche-key's
    /// periodic allowance, which has no total limit.
    pub spend_limit: Option<String>,
    /// The seconds of a period of a tranche-key's periodic allowance; `null` for any other.
    pub period_seconds: Option<SafeInteger>,
    /// What a tranche-key's allowance pays in one period, as the chain writes coins; `null` for
    /// any other allowance.
    pub period_spend_limit: Option<String>,
    /// The allowance the pair holds already, which the transaction revokes first; `null` when it
    /// holds none.
    pub revoked_allowance: Option<Allowance>,
    /// The gas the transaction asks for.
    pub gas: SafeInteger,
    pub fee: Coin,
}

/// The plan of a request and what its command signs: the messages and the gas and fee the plan
/// shows.
pub(crate) struct Planned {
    pub plan: Response,
    pub messages: Vec<TxMessage>,
    pub estimate: Estimate,
}

/// The plan of a request, the one function of the plan query and of its command: the acting key
/// is the current active key of an identity, the signer lists a delegated key of that identity
/// at the grantee's address, whose scope gives the types, the spend limit and the term check,
/// and an allowance of the pair whose expiration the chain still queues is refused.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    clock: &dyn Clock,
    signer: &dyn SignerRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let network = chain.network()?;
    let acting = context.required_acting_key()?;
    let granter = acting.address();
    let grantee = address_of(&request.grantee, "grantee")
        .map_err(|reason| Error::AddressInvalid { reason })?;
    let expiration = expiration_from(request.expires.as_deref(), clock.now())
        .map_err(|reason| Error::ExpiresInvalid { reason })?;

    if acting.delegated.is_some() {
        return Err(Error::ActingKeyDelegated {
            label: acting.label.to_string(),
        }
        .into());
    }
    let identity = match identity_acting_as(chain, &granter).await? {
        Some(identity) => identity.name,
        None => {
            return Err(Error::NotActiveKey {
                reason: format!(
                    "the acting key `{}` ({granter}) is the active key of no identity: only an \
                     identity's active key grants for its delegated keys",
                    acting.label
                ),
            }
            .into());
        }
    };
    let keys = signer.keys().await?;
    let delegated = keys.iter().find_map(|key| {
        key.delegation
            .as_ref()
            .filter(|delegation| {
                key.public_key.address() == grantee && delegation.identity == identity
            })
            .map(|delegation| (key, delegation))
    });
    let Some((grantee_key, delegation)) = delegated else {
        return Err(Error::GranteeNotDelegated {
            reason: format!(
                "the signer lists no delegated key of {identity} at {grantee}: only a delegated \
                 key's scope says what to grant it, and `x key list` lists the keys"
            ),
        }
        .into());
    };
    let messages_granted = delegation.messages.clone();
    if messages_granted.is_empty() {
        return Err(Error::GranteeNotDelegated {
            reason: format!(
                "the scope of the delegated key `{}` holds no type of message to grant",
                grantee_key.label
            ),
        }
        .into());
    }
    let tranche_key = is_tranche_key(&messages_granted);
    let spend_limit = match (tranche_key, request.spend_limit.as_deref()) {
        (true, Some(_)) => {
            return Err(Error::SpendLimitNotForTrancheKey {
                reason: format!(
                    "--spend-limit is the total limit of a basic allowance, and the delegated key \
                     `{}` is a tranche-key: its allowance is periodic (aura-spec MS-92) with the \
                     limit of a period of {}, and no total limit; give no --spend-limit",
                    grantee_key.label,
                    coins_text(&tranche_period_spend_limit())
                ),
            }
            .into());
        }
        (true, None) => None,
        (false, None) => {
            return Err(Error::SpendLimitRequired {
                reason: format!(
                    "the delegated key `{}` is no tranche-key, so its allowance has a total limit: \
                     give --spend-limit, a positive amount of {}, e.g. 5000000{}",
                    grantee_key.label, network.fee_denom, network.fee_denom
                ),
            }
            .into());
        }
        (false, Some(text)) => Some(
            spend_limit_of(text, &network.fee_denom)
                .map_err(|reason| Error::SpendLimitInvalid { reason })?,
        ),
    };
    let hosting_exec = messages_granted.contains(&hosting_exec_type_url());
    let hosting_exec_messages = delegation.hosting_exec_messages.clone();
    if hosting_exec && hosting_exec_messages.is_empty() {
        return Err(Error::GranteeNotDelegated {
            reason: format!(
                "the scope of the delegated key `{}` holds MsgHostingExec and no type of message \
                 it may execute: a HostingExecAuthorization lists at least one",
                grantee_key.label
            ),
        }
        .into());
    }
    let subject = match request.budget_subject.as_deref() {
        None => None,
        Some(_) if !hosting_exec => {
            return Err(Error::BudgetSubjectWithoutHostingExec {
                reason: format!(
                    "--budget-subject is the budget of a grant of MsgHostingExec, and the scope of \
                     the delegated key `{}` does not hold it",
                    grantee_key.label
                ),
            }
            .into());
        }
        Some(text) => Some(match budget_subject_of(chain, text, &identity).await {
            Ok(subject) => subject,
            Err(BudgetSubjectRefusal::Invalid(reason)) => {
                return Err(Error::BudgetSubjectInvalid { reason }.into());
            }
            Err(BudgetSubjectRefusal::NotFound(reason)) => {
                return Err(Error::BudgetSubjectNotFound { reason }.into());
            }
            Err(BudgetSubjectRefusal::OutsideOrganization(reason)) => {
                return Err(Error::BudgetSubjectOutsideOrganization { reason }.into());
            }
            Err(BudgetSubjectRefusal::Failure(failure)) => return Err(failure.into()),
        }),
    };

    let existing = chain
        .allowance_of_pair(&granter, &grantee)
        .await
        .map_err(Failure::from)?;
    if let Some(existing) = &existing {
        if !existing.readable {
            return Err(Error::AllowanceUnreadable {
                granter: granter.to_string(),
                grantee: grantee.to_string(),
                allowance: existing.allowance.type_url.clone(),
            }
            .into());
        }
        if let Some(queued) = queued_expiration(existing) {
            return Err(Error::AllowanceExpiryPending {
                granter: granter.to_string(),
                grantee: grantee.to_string(),
                expiration: queued.to_string(),
            }
            .into());
        }
    }

    let label = &grantee_key.label;
    let mut messages = Vec::new();
    let mut steps = Vec::new();
    if let Some(existing) = &existing {
        messages.push(TxMessage::of(&existing.revoked()));
        steps.push(format!(
            "revoke the fee allowance {granter} gives {grantee} now, which may still pay {}",
            limit_text(&existing.spend_limit).unwrap_or_else(|| "without a limit".to_owned())
        ));
    }
    for message in &messages_granted {
        if *message == hosting_exec_type_url() {
            messages.push(TxMessage::of(&hosting_exec_grant(
                &granter,
                &grantee,
                &hosting_exec_messages,
                subject,
                expiration,
            )));
            steps.push(format!(
                "let `{label}` ({grantee}) send {message} as {identity}'s active key {granter}, \
                 executing only {}, charging {}, {}",
                hosting_exec_messages.join(", "),
                subject_text(request.budget_subject.as_deref(), subject.as_ref()),
                term_text(expiration)
            ));
            continue;
        }
        messages.push(TxMessage::of(&generic_grant(
            &granter, &grantee, message, expiration,
        )));
        steps.push(format!(
            "let `{label}` ({grantee}) send {message} as {identity}'s active key {granter}, {}",
            term_text(expiration)
        ));
    }
    messages.push(TxMessage::of(&allowance_for_exec(
        &granter,
        &grantee,
        &messages_granted,
        spend_limit.clone().unwrap_or_default(),
        expiration,
    )));
    // A basic allowance has no term (decision X-30): the grants above carry the delegation's. A
    // tranche-key's periodic allowance has theirs, since the vault requires one end for it.
    let queue_note = "x cannot read the chain's queue of fee allowance expirations: if an \
                      allowance of this pair with an expiration was revoked before, the chain may \
                      still delete this allowance when an end-of-block cleanup takes that \
                      expiration";
    match &spend_limit {
        None => steps.push(format!(
            "pay up to {} of the fees of `{label}`'s MsgExec in each period of \
             {TRANCHE_PERIOD_SECONDS} seconds, {}, as the allowance of a tranche-key (aura-spec \
             MS-92) is: it ends with the grants above. {queue_note}",
            coins_text(&tranche_period_spend_limit()),
            term_text(expiration)
        )),
        Some(limit) => steps.push(format!(
            "pay up to {} of the fees of `{label}`'s MsgExec, without a term: the grants above \
             carry the delegation's. {queue_note}",
            coins_text(limit)
        )),
    }
    let estimate = chain
        .estimate(std::slice::from_ref(&acting.label), &messages)
        .await
        .map_err(Failure::from)?;
    steps.push(format!(
        "pay a fee of {} {} for {} gas, signed by `{}`",
        estimate.fee().amount,
        estimate.fee().denom,
        estimate.gas_wanted(),
        acting.label
    ));

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        granter: granter.to_string(),
        grantee: grantee.to_string(),
        identity,
        messages: messages_granted,
        hosting_exec_messages: if hosting_exec {
            hosting_exec_messages
        } else {
            Vec::new()
        },
        budget_subject: subject.as_ref().map(budget_subject_contract),
        expiration: expiration_of(expiration),
        spend_limit: spend_limit.as_deref().map(coins_text),
        period_seconds: tranche_key
            .then(|| SafeInteger::try_from(TRANCHE_PERIOD_SECONDS.unsigned_abs()))
            .transpose()?,
        period_spend_limit: tranche_key.then(|| coins_text(&tranche_period_spend_limit())),
        revoked_allowance: existing.as_ref().map(Allowance::of),
        gas: SafeInteger::try_from(estimate.gas_wanted())?,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        messages,
        estimate,
    })
}

/// The plan of `grant create`: the types of the delegated key's scope, until when, the
/// allowance's limit without a term, an existing allowance revoked first, and the fee of a
/// simulated transaction, which the command signs.
#[operation(summary = "Plan the grants of a delegated key", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &GrantPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(
        context,
        &ports.chain,
        &*ports.clock,
        &*ports.signer,
        &request,
    )
    .await?
    .plan)
}
