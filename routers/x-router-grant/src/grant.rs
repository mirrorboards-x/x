//! The grants and allowances as the router's contract shows them, and what every command of the
//! router reads the same way: a spend limit in the network's fee denomination, a term, and the
//! last block's time, before which an allowance's expiration must lie for the pair to be granted
//! again.

use aura_chain_sdk::aura::budget::v1::Subject;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, BudgetSubject, Failure, GrantExpiration, SafeInteger};
use x_ports::chain::ChainRead;
use x_ports::chain::grants::{
    AllowanceOnChain, GrantOnChain, TRANCHE_PERIOD_SECONDS, budget_subject_contract, coins_text,
    exec_type_url, expiration_of, limit_text, subject_kind_text, tranche_key_allowance,
    tranche_period_spend_limit,
};
use x_ports::chain::subject::{SubjectError, organization_of};
use x_ports::clock::UnixTime;

/// An `authz` grant: one type of message a granter lets a grantee send in its name.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = Grant)]
pub struct Grant {
    /// The key that granted it, `aura1…`.
    pub granter: String,
    /// The key that may send the messages, `aura1…`.
    pub grantee: String,
    /// The type of the authorization, e.g. `/cosmos.authz.v1beta1.GenericAuthorization`, which x
    /// grants for every type but `MsgHostingExec`, and `/aura.identity.v1.HostingExecAuthorization`
    /// for `MsgHostingExec`.
    pub authorization: String,
    /// The type of the messages it allows, e.g. `/aura.service.v1.MsgCreateService`; `null` for
    /// an authorization whose type x cannot derive, which x neither revokes nor renews.
    pub message: Option<String>,
    /// The types of the messages a `HostingExecAuthorization` lets its `MsgHostingExec` execute
    /// (ID-80); empty for any other authorization.
    pub hosting_exec_messages: Vec<String>,
    /// The budget subject a `HostingExecAuthorization` charges; `null` for the organization's
    /// root, and for any other authorization.
    pub budget_subject: Option<BudgetSubject>,
    pub expiration: GrantExpiration,
}

impl Grant {
    /// The grant `grant` with the expiration `expiration`.
    pub fn of(grant: &GrantOnChain, expiration: Option<UnixTime>) -> Self {
        let hosting_exec = grant.hosting_exec();

        Self {
            granter: grant.granter.to_string(),
            grantee: grant.grantee.to_string(),
            authorization: grant.authorization.type_url.clone(),
            message: grant.message.clone(),
            hosting_exec_messages: hosting_exec
                .as_ref()
                .map(|listed| listed.msg_type_urls.clone())
                .unwrap_or_default(),
            budget_subject: hosting_exec
                .and_then(|listed| listed.budget_subject)
                .filter(|subject| subject.id != 0)
                .as_ref()
                .map(budget_subject_contract),
            expiration: expiration_of(expiration),
        }
    }

    /// The grant as the chain holds it.
    pub fn as_it_is(grant: &GrantOnChain) -> Self {
        Self::of(grant, grant.expiration)
    }
}

/// A fee allowance: what a granter pays of a grantee's fees.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = GrantAllowance)]
pub struct Allowance {
    /// The key that pays, `aura1…`.
    pub granter: String,
    /// The key whose fees it pays, `aura1…`.
    pub grantee: String,
    /// The type of the allowance, e.g. `/cosmos.feegrant.v1beta1.AllowedMsgAllowance`.
    pub allowance: String,
    /// What it may still pay, as the chain writes coins, e.g. `5000000uakt`; `null` for no
    /// limit, or for an allowance whose shape x does not read, whose expiration is then
    /// `{"kind": "unknown"}`.
    pub spend_limit: Option<String>,
    pub expiration: GrantExpiration,
    /// The types of messages it pays for; empty for every type, or for an allowance whose shape
    /// x does not read.
    pub allowed_messages: Vec<String>,
    /// The seconds of the period of a periodic allowance; `null` for a basic one.
    pub period_seconds: Option<SafeInteger>,
    /// What a periodic allowance pays in one period, as the chain writes coins; `null` for a
    /// basic one.
    pub period_spend_limit: Option<String>,
    /// What the period may still pay; `null` for a basic allowance, and for a periodic one until
    /// the first fee it pays, which sets it (`x/feegrant` v0.2.0).
    pub period_can_spend: Option<String>,
    /// When the period ends, RFC 3339 in UTC; `null` for a basic allowance, and for a periodic
    /// one until the first fee it pays.
    pub period_reset: Option<String>,
}

impl Allowance {
    /// A tranche-key's allowance as `x` grants it (aura-spec MS-92): periodic, with the limit of
    /// a period, no total limit, the term of its grants, and nothing set by a first fee yet.
    pub fn tranche_key(granter: &Address, grantee: &Address, expiration: Option<UnixTime>) -> Self {
        let granted = tranche_key_allowance(granter, grantee, expiration);

        Self {
            granter: granter.to_string(),
            grantee: grantee.to_string(),
            allowance: granted
                .allowance
                .map(|allowance| allowance.type_url)
                .unwrap_or_default(),
            spend_limit: None,
            expiration: expiration_of(expiration),
            allowed_messages: vec![exec_type_url()],
            period_seconds: SafeInteger::try_from(TRANCHE_PERIOD_SECONDS.unsigned_abs()).ok(),
            period_spend_limit: limit_text(&tranche_period_spend_limit()),
            period_can_spend: None,
            period_reset: None,
        }
    }

    /// The allowance `allowance` of the chain; of a shape x does not read, its pair and type.
    pub fn of(allowance: &AllowanceOnChain) -> Self {
        if !allowance.readable {
            return Self {
                granter: allowance.granter.to_string(),
                grantee: allowance.grantee.to_string(),
                allowance: allowance.allowance.type_url.clone(),
                spend_limit: None,
                expiration: GrantExpiration::Unknown,
                allowed_messages: Vec::new(),
                period_seconds: None,
                period_spend_limit: None,
                period_can_spend: None,
                period_reset: None,
            };
        }
        let periodic = allowance.periodic();
        let can_spend = periodic
            .as_ref()
            .and_then(|periodic| {
                periodic
                    .period_can_spend
                    .as_ref()
                    .map(|left| (periodic, left))
            })
            .map(|(periodic, left)| {
                // A period that spent all of it leaves no coin, which reads as zero of each.
                if left.is_empty() {
                    periodic
                        .period_spend_limit
                        .iter()
                        .map(|coin| format!("0{}", coin.denom))
                        .collect::<Vec<_>>()
                        .join(",")
                } else {
                    coins_text(left)
                }
            });

        Self {
            period_seconds: periodic.as_ref().and_then(|periodic| {
                SafeInteger::try_from(periodic.period_seconds.unsigned_abs()).ok()
            }),
            period_spend_limit: periodic
                .as_ref()
                .and_then(|periodic| limit_text(&periodic.period_spend_limit)),
            period_can_spend: can_spend,
            period_reset: periodic
                .and_then(|periodic| periodic.period_reset)
                .map(|time| time.to_string()),
            ..Self::with(allowance, &allowance.spend_limit, allowance.expiration)
        }
    }

    /// The allowance of `allowance`'s pair and types with `spend_limit` until `expiration`.
    pub fn with(
        allowance: &AllowanceOnChain,
        spend_limit: &[ChainCoin],
        expiration: Option<UnixTime>,
    ) -> Self {
        Self {
            granter: allowance.granter.to_string(),
            grantee: allowance.grantee.to_string(),
            allowance: allowance.allowance.type_url.clone(),
            spend_limit: limit_text(spend_limit),
            expiration: expiration_of(expiration),
            allowed_messages: allowance.allowed_messages.clone(),
            period_seconds: None,
            period_spend_limit: None,
            period_can_spend: None,
            period_reset: None,
        }
    }
}

/// The coins of `text`: one positive whole amount of the network's fee denomination `denom`, as
/// the chain writes it, e.g. `5000000uakt`. An allowance pays fees in that denomination only, so
/// a limit in any other would pay nothing. The reason otherwise.
pub fn spend_limit_of(text: &str, denom: &str) -> Result<Vec<ChainCoin>, String> {
    let refuse = |problem: String| {
        format!(
            "{text:?} is no spend limit: {problem}; write a positive amount of the network's fee \
             denomination, e.g. 5000000{denom}"
        )
    };

    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let (amount, written) = text.split_at(digits);
    let amount: u128 = amount
        .parse()
        .map_err(|_| refuse("it starts with no whole amount".to_owned()))?;
    if amount == 0 {
        return Err(refuse("its amount is not positive".to_owned()));
    }
    if written != denom {
        return Err(refuse(format!(
            "its denomination is {written:?}, and fees are paid in {denom} only"
        )));
    }

    Ok(vec![ChainCoin {
        denom: denom.to_owned(),
        amount: amount.to_string(),
    }])
}

/// The term of `expires`, which must lie after `now`, the host's time; no term without it. The
/// reason otherwise.
pub fn expiration_from(expires: Option<&str>, now: UnixTime) -> Result<Option<UnixTime>, String> {
    let Some(text) = expires else {
        return Ok(None);
    };
    let time = UnixTime::parse(text)?;
    if time <= now {
        return Err(format!(
            "{text} has passed: the host's clock says {now}, and a grant ends later than now"
        ));
    }

    Ok(Some(time))
}

/// Why `--budget-subject` is not one to grant with: the commands turn each into their own code.
#[derive(Debug)]
pub enum BudgetSubjectRefusal {
    /// The text is neither an identity name nor a service address.
    Invalid(String),
    /// The chain has no such identity or service.
    NotFound(String),
    /// The subject belongs to another organization than the granter's (BU-30).
    OutsideOrganization(String),
    /// The chain could not be asked.
    Failure(Failure),
}

/// The refusal of the budget subject the error `error` is, as a command says it.
fn refusal_of(error: SubjectError) -> BudgetSubjectRefusal {
    match error {
        SubjectError::Invalid(reason) => {
            BudgetSubjectRefusal::Invalid(format!("--budget-subject: {reason}"))
        }
        SubjectError::OutsideOrganization(reason) => {
            BudgetSubjectRefusal::OutsideOrganization(format!("the budget subject: {reason}"))
        }
        SubjectError::NotFound(reason) => {
            BudgetSubjectRefusal::NotFound(format!("the budget subject: {reason}"))
        }
        SubjectError::Chain(error) => BudgetSubjectRefusal::Failure(error.into()),
    }
}

/// The budget subject `text` of a grant of the identity `identity`'s active key, read from the
/// chain, which must exist, be no tombstone and belong to `identity`'s organization: the chain
/// does not check it when the grant is made, and reverts every spend under a subject of another
/// organization (BU-30).
pub async fn budget_subject_of(
    chain: &ChainRead,
    text: &str,
    identity: &str,
) -> Result<Subject, BudgetSubjectRefusal> {
    chain
        .budget_subject(text, organization_of(identity))
        .await
        .map_err(refusal_of)
}

/// The name of the budget subject `subject` a grant of `identity`'s active key keeps, as a plan
/// says it, `acme/ci` or `acme:api`, with the same refusals: a grant that is made again keeps a
/// subject that may have been deleted since.
pub async fn kept_budget_subject_name(
    chain: &ChainRead,
    subject: &Subject,
    identity: &str,
) -> Result<String, BudgetSubjectRefusal> {
    chain
        .budget_subject_name(subject, organization_of(identity))
        .await
        .map_err(refusal_of)
}

/// What a plan says of a budget subject: the text the person gave, if any, and what it is on the
/// chain, or the organization's root without one.
pub fn subject_text(text: Option<&str>, subject: Option<&Subject>) -> String {
    match (text, subject) {
        (Some(text), Some(subject)) => format!(
            "the budget of {text} ({} {})",
            subject_kind_text(subject),
            subject.id
        ),
        (None, Some(subject)) => {
            format!(
                "the budget of {} {}",
                subject_kind_text(subject),
                subject.id
            )
        }
        (_, None) => "the organization's root budget".to_owned(),
    }
}

/// The address of a request's field `field`, checked; the reason otherwise.
pub fn address_of(text: &str, field: &str) -> Result<Address, String> {
    Address::parse(text).map_err(|problem| format!("--{field}: {problem}"))
}

/// The expiration of `allowance` that `x/feegrant` v0.2.0 may still hold in its queue: any it
/// has. The queue keeps it after a revocation until an `EndBlocker` takes it, which takes at most
/// 200 a block and only those before the block's time, and then deletes the allowance the pair
/// holds, one granted again after the revocation too. An allowance whose expiration passed and
/// that the chain still shows has its entry in the queue yet.
pub fn queued_expiration(allowance: &AllowanceOnChain) -> Option<UnixTime> {
    allowance.expiration
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spend_limit_is_a_positive_amount_of_the_fee_denomination() {
        let coins = spend_limit_of("5000000uakt", "uakt").unwrap();
        assert_eq!(x_ports::chain::grants::coins_text(&coins), "5000000uakt");

        for wrong in [
            "",
            "uakt",
            "0uakt",
            "5",
            "5uatom",
            "5uakt,6uakt",
            "-5uakt",
            "5 uakt",
        ] {
            assert!(
                spend_limit_of(wrong, "uakt").is_err(),
                "{wrong:?} was taken"
            );
        }
    }

    #[test]
    fn a_term_lies_after_the_host_s_time() {
        let now = UnixTime::parse("2026-12-10T00:00:00Z").unwrap();

        assert_eq!(expiration_from(None, now), Ok(None));
        assert_eq!(
            expiration_from(Some("2027-01-10T00:00:00Z"), now),
            Ok(Some(UnixTime::parse("2027-01-10T00:00:00Z").unwrap()))
        );
        assert!(expiration_from(Some("2026-12-10T00:00:00Z"), now).is_err());
        assert!(expiration_from(Some("in a month"), now).is_err());
    }
}
