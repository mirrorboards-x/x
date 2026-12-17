use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Coin, Failure, GrantExpiration, SafeInteger};
use x_ports::chain::grants::{
    TRANCHE_PERIOD_SECONDS, coins_text, delegated_keys_of, exec_type_url, limit_text, term_text,
    tranche_period_spend_limit,
};
use x_ports::chain::identity::identity_acting_as;
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::clock::Clock;
use x_ports::signer::SignerRead;

use crate::grant::{
    Allowance, BudgetSubjectRefusal, Grant, address_of, budget_subject_of, expiration_from,
    kept_budget_subject_name, queued_expiration, spend_limit_of, subject_text,
};
use crate::ports::GrantPortsRead;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::renew::{Error, Request};

/// What the refusal of a budget subject a grant keeps says to do: renew that delegation alone with
/// a subject that exists.
fn way_out(grantee: &Address) -> String {
    format!(
        "; `x grant renew --grantee {grantee} --budget-subject <subject>` renews this delegation \
         with a subject that exists, and nothing was signed"
    )
}

/// What renewing does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantRenewPlan)]
pub struct Response {
    /// A grant lets another key act for the identity, so it asks the person first.
    pub plan: PlanWithConsent,
    /// The acting key, which grants again, `aura1…`.
    pub granter: String,
    /// The grants as they will be: the same types to the same delegated keys, with the new term.
    pub grants: Vec<Grant>,
    /// The allowances as they will be: each delegated key's, with the new limit and no term; a
    /// tranche-key's periodic allowance, with the limit of its period, no total limit and the new term.
    pub allowances: Vec<Allowance>,
    /// The acting key's other grants, which x does not give delegated keys and leaves as they
    /// are.
    pub untouched_grants: Vec<Grant>,
    /// The acting key's other allowances, left as they are.
    pub untouched_allowances: Vec<Allowance>,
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

/// The plan of a request, the one function of the plan query and of its command. It renews the
/// delegations of the acting key (`DelegationGrants`), the current active key of an identity: for
/// each delegated key of that identity on the signer's list of keys, every one or the one
/// `--grantee` names, the `GenericAuthorization` grants of types of its scope and its
/// `HostingExecAuthorization` of `MsgHostingExec` (ID-80) granted again with the new term, the
/// latter with its list and its budget subject as the chain holds them, or with the subject
/// `--budget-subject` names, and its fee allowance revoked and granted again with the new limit
/// and no term, or granted when it holds none; a tranche-key's (aura-spec MS-92) is the periodic
/// allowance built again with the new term, whatever shape and limit the chain holds. Every other
/// grant and allowance stays as it is, and the plan lists it. An allowance with an expiration, or
/// of a shape x does not read, is refused.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    clock: &dyn Clock,
    signer: &dyn SignerRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let network = chain.network()?;
    let acting = context.required_acting_key()?;
    if acting.delegated.is_some() {
        return Err(Error::ActingKeyDelegated {
            label: acting.label.to_string(),
        }
        .into());
    }
    let granter = acting.address();
    let only: Option<Address> = request
        .grantee
        .as_deref()
        .map(|text| address_of(text, "grantee"))
        .transpose()
        .map_err(|reason| Error::AddressInvalid { reason })?;
    let expiration = expiration_from(request.expires.as_deref(), clock.now())
        .map_err(|reason| Error::ExpiresInvalid { reason })?;
    let Some(identity) = identity_acting_as(chain, &granter)
        .await?
        .map(|identity| identity.name)
    else {
        return Err(Error::NotActiveKey {
            reason: format!(
                "the acting key `{}` ({granter}) is the active key of no identity: only an \
                 identity's active key renews the grants of its delegated keys",
                acting.label
            ),
        }
        .into());
    };
    let delegated = delegated_keys_of(signer, &identity).await?;

    let mut delegations = chain
        .delegation_grants_of(&granter, &delegated)
        .await
        .map_err(Failure::from)?;
    let (pairs, other_pairs): (Vec<_>, Vec<_>) = delegations
        .pairs
        .drain(..)
        .partition(|pair| only.as_ref().is_none_or(|only| pair.grantee == *only));
    for pair in other_pairs {
        delegations.untouched_grants.extend(pair.grants);
        delegations.untouched_allowances.extend(pair.allowance);
    }
    if pairs.is_empty() {
        let whom = only.map_or_else(String::new, |only| format!(" to {only}"));

        return Err(Error::GrantNotFound {
            reason: format!(
                "the chain shows no grant or fee allowance of {granter}{whom} to a delegated key \
                 of {identity} on the signer's list of keys; `x grant create` grants a \
                 delegated key anew"
            ),
        }
        .into());
    }

    let hosting = pairs
        .iter()
        .flat_map(|pair| &pair.grants)
        .any(|grant| grant.hosting_exec().is_some());
    let subject = match request.budget_subject.as_deref() {
        None => None,
        Some(_) if !hosting => {
            return Err(Error::BudgetSubjectWithoutHostingExec {
                reason: "--budget-subject is the budget of a grant of MsgHostingExec, and no \
                         delegation this renews holds a HostingExecAuthorization"
                    .to_owned(),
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

    let any_other_than_tranche_keys = pairs.iter().any(|pair| !pair.tranche_key);
    let spend_limit = match (any_other_than_tranche_keys, request.spend_limit.as_deref()) {
        (false, Some(_)) => {
            return Err(Error::SpendLimitNotForTrancheKey {
                reason: format!(
                    "--spend-limit is the total limit of a basic allowance, and every delegation \
                     this renews is a tranche-key's: its allowance is periodic (aura-spec MS-92) \
                     with the limit of a period of {}, and no total limit; give no --spend-limit",
                    coins_text(&tranche_period_spend_limit())
                ),
            }
            .into());
        }
        (true, None) => {
            return Err(Error::SpendLimitRequired {
                reason: format!(
                    "a delegation this renews is no tranche-key's, so its allowance has a total \
                     limit: give --spend-limit, a positive amount of {}, e.g. 5000000{}",
                    network.fee_denom, network.fee_denom
                ),
            }
            .into());
        }
        (true, Some(text)) => spend_limit_of(text, &network.fee_denom)
            .map_err(|reason| Error::SpendLimitInvalid { reason })?,
        (false, None) => Vec::new(),
    };
    let limit = coins_text(&spend_limit);
    let mut messages = Vec::new();
    let mut steps = Vec::new();
    let mut grants = Vec::new();
    let mut allowances = Vec::new();
    for pair in &pairs {
        let grantee = &pair.grantee;
        if let Some(unread) = delegations
            .untouched_allowances
            .iter()
            .find(|allowance| allowance.grantee == *grantee)
        {
            return Err(Error::AllowanceUnreadable {
                granter: granter.to_string(),
                grantee: grantee.to_string(),
                allowance: unread.allowance.type_url.clone(),
            }
            .into());
        }
        for grant in &pair.grants {
            let renewed = match &subject {
                Some(subject) => grant.with_budget_subject(Some(*subject)),
                None => grant.clone(),
            };
            // A subject the grant keeps must still be one: it may have been deleted since.
            let kept_name = match (
                &subject,
                renewed.hosting_exec().and_then(|g| g.budget_subject),
            ) {
                (None, Some(kept)) if kept.id != 0 => Some(
                    match kept_budget_subject_name(chain, &kept, &identity).await {
                        Ok(name) => name,
                        Err(BudgetSubjectRefusal::NotFound(reason)) => {
                            return Err(Error::BudgetSubjectNotFound {
                                reason: format!("{reason}{}", way_out(&grant.grantee)),
                            }
                            .into());
                        }
                        Err(BudgetSubjectRefusal::OutsideOrganization(reason)) => {
                            return Err(Error::BudgetSubjectOutsideOrganization {
                                reason: format!("{reason}{}", way_out(&grant.grantee)),
                            }
                            .into());
                        }
                        Err(BudgetSubjectRefusal::Invalid(reason)) => {
                            return Err(Error::BudgetSubjectInvalid {
                                reason: format!("{reason}{}", way_out(&grant.grantee)),
                            }
                            .into());
                        }
                        Err(BudgetSubjectRefusal::Failure(failure)) => return Err(failure.into()),
                    },
                ),
                _ => None,
            };
            messages.push(TxMessage::of(&renewed.granted_by(&granter, expiration)));
            grants.push(Grant::of(&renewed, expiration));
            match renewed.hosting_exec() {
                Some(listed) => steps.push(format!(
                    "let {grantee} send {} as {granter} again, executing only {}, charging {}, {}",
                    renewed.described(),
                    listed.msg_type_urls.join(", "),
                    subject_text(
                        request
                            .budget_subject
                            .as_deref()
                            .filter(|_| subject.is_some())
                            .or(kept_name.as_deref()),
                        listed.budget_subject.as_ref().filter(|kept| kept.id != 0)
                    ),
                    term_text(expiration)
                )),
                None => steps.push(format!(
                    "let {grantee} send {} as {granter} again, {}",
                    renewed.described(),
                    term_text(expiration)
                )),
            }
        }
        let granted = pair.allowance_granted_by(&granter, spend_limit.clone(), expiration);
        match &pair.allowance {
            Some(allowance) => {
                if let Some(queued) = queued_expiration(allowance) {
                    return Err(Error::AllowanceExpiryPending {
                        granter: granter.to_string(),
                        grantee: grantee.to_string(),
                        expiration: queued.to_string(),
                    }
                    .into());
                }
                messages.push(TxMessage::of(&allowance.revoked()));
                messages.push(TxMessage::of(&granted));
                if pair.tranche_key {
                    allowances.push(Allowance::tranche_key(&granter, grantee, expiration));
                    steps.push(format!(
                        "revoke the fee allowance of {grantee} and grant it again as a \
                         tranche-key's: up to {} in each period of {TRANCHE_PERIOD_SECONDS} \
                         seconds, {}, and with no total limit",
                        coins_text(&tranche_period_spend_limit()),
                        term_text(expiration)
                    ));
                } else {
                    allowances.push(Allowance::with(allowance, &spend_limit, None));
                    steps.push(format!(
                        "revoke the fee allowance of {grantee}, which may still pay {}, and grant \
                         it again to pay up to {limit}, without a term",
                        limit_text(&allowance.spend_limit)
                            .unwrap_or_else(|| "without a limit".to_owned())
                    ));
                }
            }
            None => {
                messages.push(TxMessage::of(&granted));
                if pair.tranche_key {
                    allowances.push(Allowance::tranche_key(&granter, grantee, expiration));
                    steps.push(format!(
                        "grant {grantee} a fee allowance for its MsgExec as a tranche-key's: up to \
                         {} in each period of {TRANCHE_PERIOD_SECONDS} seconds, {}, and with no \
                         total limit",
                        coins_text(&tranche_period_spend_limit()),
                        term_text(expiration)
                    ));
                } else {
                    allowances.push(Allowance {
                        granter: granter.to_string(),
                        grantee: grantee.to_string(),
                        allowance: granted
                            .allowance
                            .as_ref()
                            .map(|allowance| allowance.type_url.clone())
                            .unwrap_or_default(),
                        spend_limit: Some(limit.clone()),
                        expiration: GrantExpiration::UntilRevoked,
                        allowed_messages: vec![exec_type_url()],
                        period_seconds: None,
                        period_spend_limit: None,
                        period_can_spend: None,
                        period_reset: None,
                    });
                    steps.push(format!(
                        "grant {grantee} a fee allowance for its MsgExec of up to {limit}, \
                         without a term"
                    ));
                }
            }
        }
    }
    for grant in &delegations.untouched_grants {
        steps.push(format!(
            "leave untouched the grant of {} to {}, which is no delegation x renews",
            grant.described(),
            grant.grantee
        ));
    }
    for allowance in &delegations.untouched_allowances {
        steps.push(format!(
            "leave untouched the fee allowance of {}, which is no delegation x renews",
            allowance.grantee
        ));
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
        grants,
        allowances,
        untouched_grants: delegations
            .untouched_grants
            .iter()
            .map(Grant::as_it_is)
            .collect(),
        untouched_allowances: delegations
            .untouched_allowances
            .iter()
            .map(Allowance::of)
            .collect(),
        gas: SafeInteger::try_from(estimate.gas_wanted())?,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        messages,
        estimate,
    })
}

/// The plan of `grant renew`: the grants of the acting key the chain shows with their new term,
/// each grantee's allowance with its new limit and no term, and the fee of a simulated
/// transaction, which the command signs.
#[operation(
    summary = "Plan the renewal of the grants of the acting key",
    identity = "required"
)]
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
