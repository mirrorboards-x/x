use aura_chain_sdk::aura::identity::v1::{
    Identity as ChainIdentity, IdentityStatus, KeyRole, MsgAcceptKey, MsgOfferKey,
    QueryIdentityByActiveKeyRequest, QueryIdentityByNameRequest, TransferMode,
};
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{
    Address, BudgetSubject, CallContext, Coin, DecimalString, Failure, GrantExpiration, KeyLabel,
    NamedKey, SafeInteger,
};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::grants::{
    DelegatedKey, DelegationGrants, GrantOnChain, TRANCHE_PERIOD_SECONDS, budget_subject_contract,
    delegated_keys_of, expiration_of, limit_text, term_text, tranche_period_spend_limit,
};
use x_ports::chain::identity::{IDENTITY_BY_ACTIVE_KEY, IDENTITY_BY_NAME};
use x_ports::chain::subject::{SubjectError, organization_of};
use x_ports::chain::{ChainError, ChainRead, Estimate, TxMessage};
use x_ports::clock::UnixTime;
use x_ports::signer::SignerRead;

use crate::identity::Role;
use crate::ports::IdentityPortsRead;
use crate::queries::{IDENTITY, is_identity_not_found};
/// The plan shares the request and the errors of its command.
pub use crate::routes::key::_command::replace::{Error, Request};
use crate::routes::key::_command::replace::{MOVED_MESSAGE_GAS_EXPECTED, REPLACEMENT_GAS_EXPECTED};

/// What replacing the key does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityKeyReplacePlan)]
pub struct Response {
    /// Replacing a key changes who acts for the identity, so it asks the person first.
    pub plan: PlanWithConsent,
    pub name: String,
    pub role: Role,
    /// The identity's controller, the acting key, which offers the role and pays, `aura1…`.
    pub controller: String,
    /// The address of the key that holds the role now, `aura1…`; `null` when the identity has
    /// no active key.
    pub replaced_key_address: Option<String>,
    /// The address of the key that takes the role, `aura1…`.
    pub new_key_address: String,
    /// What the first transaction sends the new key, `--new-key-funds` in the network's fee
    /// denomination.
    pub sent_to_new_key: Coin,
    /// The gas the first transaction, the acting key's transfer, asks for.
    pub gas: SafeInteger,
    /// The fee of the first transaction.
    pub fee: Coin,
    /// The second transaction before it is signed, which offers and accepts the role and moves
    /// the grants.
    pub replacement_plan: Replacement,
    /// The grants of the delegated keys the new key gives again, with `--replaced-key` only: the
    /// `GenericAuthorization` grants of types of each key's scope, for each delegated key of the
    /// identity on the signer's list of keys, and a `HostingExecAuthorization` for
    /// `MsgHostingExec` with its inner types and its budget subject. The replaced key revokes them.
    pub moved_grants: Vec<MovedGrant>,
    /// The fee allowances of those keys the new key gives again, with what the plan read they
    /// may still pay and no term; a tranche-key's is built again as its periodic allowance
    /// (aura-spec MS-92); the replaced key revokes them.
    pub moved_allowances: Vec<MovedAllowance>,
}

/// The second transaction of a replacement, before it is signed.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityKeyReplacement)]
pub struct Replacement {
    /// The labels of its signers, in the order of its messages; the first pays.
    pub signers: Vec<String>,
    /// The gas it asks for: the gas the plan assumes it uses times the network's adjustment,
    /// since nothing can simulate it before the first transaction is in a block.
    pub gas: SafeInteger,
    pub fee: Coin,
}

/// An `authz` grant the new active key gives again.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityKeyMovedGrant)]
pub struct MovedGrant {
    pub grantee: String,
    /// The type of the authorization, `/cosmos.authz.v1beta1.GenericAuthorization` or, for
    /// `MsgHostingExec`, `/aura.identity.v1.HostingExecAuthorization`.
    pub authorization: String,
    /// The type of the messages, e.g. `/aura.service.v1.MsgCreateService`.
    pub message: String,
    /// The types of the messages a `HostingExecAuthorization` lets its `MsgHostingExec` execute,
    /// kept; empty for any other authorization.
    pub hosting_exec_messages: Vec<String>,
    /// The budget subject a `HostingExecAuthorization` charges, kept; `null` for the
    /// organization's root, and for any other authorization.
    pub budget_subject: Option<BudgetSubject>,
    /// The grant's expiration, kept.
    pub expiration: GrantExpiration,
}

/// A fee allowance the new active key gives again.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityKeyMovedAllowance)]
pub struct MovedAllowance {
    pub grantee: String,
    /// What it may still pay, as the chain writes coins, e.g. `4996250uakt`; `null` for no
    /// limit. Of a tranche-key's periodic allowance (aura-spec MS-92), built again for the new
    /// key, what it pays in one period.
    pub spend_limit: Option<String>,
}

/// The second transaction a command signs: its signers, messages, gas and fee, the gas the plan
/// assumes, and what the first transaction sends the new key.
pub(crate) struct PlannedReplacement {
    pub signers: Vec<KeyLabel>,
    pub messages: Vec<TxMessage>,
    pub estimate: Estimate,
    pub gas_expected: u64,
    pub sent: Coin,
}

/// The plan of a request and what its command signs: the first transaction, the transfer to the
/// new key, and the second.
pub(crate) struct Planned {
    pub plan: Response,
    pub funding_messages: Vec<TxMessage>,
    pub funding: Estimate,
    pub replacement: PlannedReplacement,
}

/// How much later than the chain's last block a grant must end to be moved: the time between the
/// plan and the second transaction's block, which holds the person's answers in the signer's
/// windows for both transactions and the first one's block. A grant that ends sooner could end
/// before that block, where `MsgGrant` refuses an expiration not after the block's time and the
/// whole replacement would fail after the funding; it is left to end with the replaced key.
pub const MOVED_GRANT_MARGIN_SECONDS: i64 = 600;

/// What the replaced key moves, `DelegationGrants` of the identity's delegated keys, its grants that
/// end too soon apart, and the rest of its grants and allowances, which stay.
struct Moved {
    delegations: DelegationGrants,
    ending_soon: Vec<GrantOnChain>,
    /// The delegations that stay with the replaced key, since a budget subject their
    /// `HostingExecAuthorization` keeps is gone or of another organization: the grantee and why.
    left: Vec<(Address, String)>,
    /// The names, `acme/ci` or `acme:api`, of the budget subjects the moved grants keep, by kind
    /// and identifier.
    subject_names: Vec<((i32, u64), String)>,
}

/// The plan of a request, the one function of the plan query and of its command. It reads from
/// the chain who holds each role now and checks before anything is signed: the identity exists,
/// the acting key is its controller (its control key, or for an identity of an owner's space the
/// owner's active key), the new key is no delegated key and the chain would take it in the role
/// and the grants moved to it, the funds are at least 1, `--replaced-key`, for the active role
/// only, is the current active key, and the controller can spend the funds and both fees.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    signer: &dyn SignerRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let network = chain.network()?;
    let acting = context.required_acting_key()?;
    let controller_address = acting.address();
    let new_key = context.named_key(&request.new_key)?;
    if let Some(delegated) = &new_key.delegated {
        return Err(Error::NewKeyDelegated {
            label: request.new_key.to_string(),
            identity: delegated.delegation.identity.clone(),
        }
        .into());
    }
    let new_address = new_key.address();
    let funds = funds_of(&request.new_key_funds)?;

    let identity = identity_named(chain, &request.name).await?;
    let controller = controller_of(chain, &identity).await?;
    if acting.delegated.is_some() || controller != controller_address.as_str() {
        return Err(Error::NotControlKey {
            reason: format!(
                "the acting key `{}` ({controller_address}) is not the controller of {}, which \
                 is {controller}: only the controller offers the identity's keys",
                acting.label, request.name
            ),
        }
        .into());
    }
    if new_address == controller_address {
        return Err(Error::NewKeyInUse {
            reason: format!(
                "`{}` is the acting key, the controller of {}: this command replaces a key with \
                 another key, which accepts its offer with its own signature",
                request.new_key, request.name
            ),
        }
        .into());
    }

    let current_active = Some(identity.active_key.clone()).filter(|key| !key.is_empty());
    // ID-68: an offer of a control key has a transfer mode, and a replacement of one's own control
    // key is ROTATE: only the control key changes. The offer of an active key has none.
    let (role, transfer_mode, replaced, revoking) = match request.role {
        Role::Control => {
            if identity.owner_id != 0 {
                return Err(Error::IdentityNotTopLevel {
                    name: request.name.clone(),
                }
                .into());
            }
            if request.replaced_key.is_some() {
                return Err(Error::ReplacedKeyInvalid {
                    reason: "--replaced-key is for the active role only: a control key's \
                             replacement moves no grant"
                        .to_owned(),
                }
                .into());
            }

            (
                KeyRole::Control,
                TransferMode::Rotate,
                Some(identity.control_key.clone()),
                None,
            )
        }
        Role::Active => {
            refuse_an_active_key_in_use(chain, &request.new_key, &new_address).await?;
            let revoking = match &request.replaced_key {
                Some(label) => Some(replaced_key(
                    context,
                    request,
                    label,
                    current_active.as_deref(),
                )?),
                None => None,
            };

            (
                KeyRole::Active,
                TransferMode::Unspecified,
                current_active.clone(),
                revoking,
            )
        }
    };
    let moved = match revoking {
        Some(key) => {
            let delegated = delegated_keys_of(signer, &request.name).await?;
            Some(moved_of(chain, &key.address(), &delegated, &request.name).await?)
        }
        None => None,
    };
    if let Some(moved) = &moved {
        refuse_what_the_new_key_holds(chain, request, &new_address, moved).await?;
    }

    let fee_denom = network.fee_denom.clone();
    let sent = Coin {
        denom: fee_denom.clone(),
        amount: DecimalString::from(funds),
    };
    let funding_messages = vec![TxMessage::of(&MsgSend {
        from_address: controller_address.to_string(),
        to_address: new_address.to_string(),
        amount: vec![ChainCoin {
            denom: fee_denom.clone(),
            amount: funds.to_string(),
        }],
    })];
    let funding = chain
        .estimate(std::slice::from_ref(&acting.label), &funding_messages)
        .await
        .map_err(Failure::from)?;

    let mut messages = vec![
        TxMessage::of(&MsgOfferKey {
            signer: controller_address.to_string(),
            identity_id: identity.id,
            role: role as i32,
            key: new_address.to_string(),
            transfer_mode: transfer_mode as i32,
            ..Default::default()
        }),
        TxMessage::of(&MsgAcceptKey {
            key: new_address.to_string(),
            name: request.name.clone(),
            role: role as i32,
            transfer_mode: transfer_mode as i32,
            ..Default::default()
        }),
    ];
    let mut moved_grants = Vec::new();
    let mut moved_allowances = Vec::new();
    let mut moving_steps = Vec::new();
    match (&moved, &replaced) {
        (Some(moved), Some(current)) => {
            if moved.delegations.pairs.is_empty() && moved.left.is_empty() {
                moving_steps.push(format!(
                    "move no grant: {current} gives no grant or fee allowance to a delegated key \
                     of `{}` on the signer's list of keys, so it signs nothing",
                    request.name
                ));
            }
            for pair in &moved.delegations.pairs {
                for grant in &pair.grants {
                    let revoked = grant.revoked().expect(
                        "a grant of a delegation names its messages' type: a GenericAuthorization \
                         or a HostingExecAuthorization",
                    );
                    let hosting_exec = grant.hosting_exec();
                    let kept = hosting_exec
                        .as_ref()
                        .and_then(|listed| listed.budget_subject)
                        .filter(|subject| subject.id != 0);
                    let kept_name = kept.as_ref().and_then(|subject| {
                        moved
                            .subject_names
                            .iter()
                            .find(|(key, _)| *key == (subject.kind, subject.id))
                            .map(|(_, name)| name.clone())
                    });
                    messages.push(TxMessage::of(
                        &grant.granted_by(&new_address, grant.expiration),
                    ));
                    messages.push(TxMessage::of(&revoked));
                    moved_grants.push(MovedGrant {
                        grantee: grant.grantee.to_string(),
                        authorization: grant.authorization.type_url.clone(),
                        message: grant.described(),
                        hosting_exec_messages: hosting_exec
                            .map(|listed| listed.msg_type_urls)
                            .unwrap_or_default(),
                        budget_subject: kept.as_ref().map(budget_subject_contract),
                        expiration: expiration_of(grant.expiration),
                    });
                    moving_steps.push(format!(
                        "let {} send {} as the new key, {}{}, and revoke the same grant of {}",
                        grant.grantee,
                        grant.described(),
                        kept_name.map_or_else(String::new, |name| format!(
                            "charging the budget of {name}, "
                        )),
                        term_text(grant.expiration),
                        grant.granter
                    ));
                }
                let Some(allowance) = &pair.allowance else {
                    continue;
                };
                messages.push(TxMessage::of(&pair.allowance_granted_by(
                    &new_address,
                    allowance.spend_limit.clone(),
                    allowance.expiration,
                )));
                messages.push(TxMessage::of(&allowance.revoked()));
                let left = if pair.tranche_key {
                    limit_text(&tranche_period_spend_limit())
                } else {
                    limit_text(&allowance.spend_limit)
                };
                if pair.tranche_key {
                    moving_steps.push(format!(
                        "pay the fees of {} from the new key as a tranche-key's allowance is \
                         paid (aura-spec MS-92): up to {} in each period of \
                         {TRANCHE_PERIOD_SECONDS} seconds, {}, built again, and \
                         revoke the fee allowance of {}",
                        allowance.grantee,
                        left.clone().unwrap_or_default(),
                        term_text(allowance.expiration),
                        allowance.granter
                    ));
                } else {
                    moving_steps.push(format!(
                        "pay the fees of {} from the new key up to what the chain shows is left \
                         now, {}, without a term, and revoke the fee allowance of {}",
                        allowance.grantee,
                        left.clone().unwrap_or_else(|| "without a limit".to_owned()),
                        allowance.granter
                    ));
                }
                moved_allowances.push(MovedAllowance {
                    grantee: allowance.grantee.to_string(),
                    spend_limit: left,
                });
            }
            for (grantee, reason) in &moved.left {
                moving_steps.push(format!(
                    "leave the delegation of {grantee} with the replaced key {current}: its \
                     HostingExecAuthorization keeps a budget subject that cannot be charged \
                     ({reason}); until `x grant create` from the new key grants it again with a \
                     subject that exists, the delegated key acts for the new key without \
                     grants"
                ));
            }
            for grant in &moved.ending_soon {
                moving_steps.push(format!(
                    "leave the grant of {} to {} with the replaced key: it ends at {}, within {} \
                     minutes of the chain's last block, before the replacement may reach a block",
                    grant.described(),
                    grant.grantee,
                    grant
                        .expiration
                        .map(|time| time.to_string())
                        .unwrap_or_default(),
                    MOVED_GRANT_MARGIN_SECONDS / 60
                ));
            }
            for grant in &moved.delegations.untouched_grants {
                moving_steps.push(format!(
                    "leave the grant of {} to {} with the replaced key: it is no grant of a type of the scope \
                     of a delegated key of the identity on the signer's list of keys",
                    grant.described(),
                    grant.grantee
                ));
            }
            for allowance in &moved.delegations.untouched_allowances {
                moving_steps.push(format!(
                    "leave the fee allowance of {} with the replaced key: it is no allowance of a delegated \
                     key of the identity on the signer's list of keys, or of a shape x does not read",
                    allowance.grantee
                ));
            }
        }
        (None, Some(current)) if request.role == Role::Active => moving_steps.push(format!(
            "move no grant: without --replaced-key every grant and fee allowance of {current} \
             stays with it, and the delegated keys of `{}` act for the new key only once it \
             grants them, e.g. `x grant create --key {} --grantee <ADDRESS> --spend-limit \
             <AMOUNT>`",
            request.name, request.new_key
        )),
        _ => {}
    }

    let mut signers = vec![acting.label.clone(), request.new_key.clone()];
    if let Some(revoking) = revoking
        && (!moved_grants.is_empty() || !moved_allowances.is_empty())
        && revoking.address() != controller_address
    {
        signers.push(revoking.label.clone());
    }
    let moved_messages = (messages.len() - 2) as u64;
    let gas_expected = REPLACEMENT_GAS_EXPECTED + MOVED_MESSAGE_GAS_EXPECTED * moved_messages;
    let estimate = chain.estimate_of_gas(gas_expected)?;
    refuse_what_the_controller_cannot_pay(chain, &controller_address, &sent, &funding, &estimate)
        .await?;

    let replaced_text = replaced
        .clone()
        .map_or_else(|| "no key".to_owned(), |key| key.clone());
    let mut steps = vec![format!(
        "send `{}` ({new_address}) {} {fee_denom}, which creates its account, and pay a fee of \
         {} {} for {} gas, signed by `{}`",
        request.new_key,
        sent.amount,
        funding.fee().amount,
        funding.fee().denom,
        funding.gas_wanted(),
        acting.label
    )];
    steps.push(format!(
        "then, in a second transaction, offer {new_address} (`{}`) the {} key of `{}`{} and \
         accept it with its signature, in place of {replaced_text}",
        request.new_key,
        request.role.name(),
        request.name,
        match transfer_mode {
            TransferMode::Unspecified => String::new(),
            mode => format!(
                " in the transfer mode {}",
                mode.as_str_name().trim_start_matches("TRANSFER_MODE_")
            ),
        }
    ));
    steps.extend(moving_steps);
    let named: Vec<String> = signers.iter().map(|label| format!("`{label}`")).collect();
    let signed_by = match named.as_slice() {
        [first, second] => format!("{first} and {second}"),
        [first, second, third] => format!("{first}, {second} and {third}"),
        _ => named.join(", "),
    };
    steps.push(format!(
        "pay a fee of {} {} for {} gas for the second transaction, which {signed_by} sign; \
         `{}`, the first, pays it",
        estimate.fee().amount,
        estimate.fee().denom,
        estimate.gas_wanted(),
        acting.label
    ));
    if !moved_grants.is_empty() {
        steps.push(format!(
            "from then on, the delegated keys whose grants moved act for `{}` through the new \
             key",
            request.name
        ));
    }

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        name: request.name.clone(),
        role: request.role,
        controller: controller_address.to_string(),
        replaced_key_address: replaced,
        new_key_address: new_address.to_string(),
        sent_to_new_key: sent.clone(),
        gas: SafeInteger::try_from(funding.gas_wanted())?,
        fee: funding.fee().clone(),
        replacement_plan: Replacement {
            signers: signers.iter().map(ToString::to_string).collect(),
            gas: SafeInteger::try_from(estimate.gas_wanted())?,
            fee: estimate.fee().clone(),
        },
        moved_grants,
        moved_allowances,
    };

    Ok(Planned {
        plan,
        funding_messages,
        funding,
        replacement: PlannedReplacement {
            signers,
            messages,
            estimate,
            gas_expected,
            sent,
        },
    })
}

/// The funds of a request: a whole amount of at least 1, since a transfer of nothing creates no
/// account; `new_key_funds_invalid` otherwise.
fn funds_of(funds: &DecimalString) -> Result<u128, Refused<Error>> {
    funds
        .as_str()
        .parse::<u128>()
        .ok()
        .filter(|funds| *funds > 0)
        .ok_or_else(|| {
            Error::NewKeyFundsInvalid {
                reason: format!(
                    "{funds} is no amount for the new key: a whole number of the fee \
                     denomination, at least 1, since the transfer creates its account"
                ),
            }
            .into()
        })
}

/// The live identity of `name`: `identity_not_found` without one and for a deleted one.
async fn identity_named(chain: &ChainRead, name: &str) -> Result<ChainIdentity, Refused<Error>> {
    let query = QueryIdentityByNameRequest {
        name: name.to_owned(),
    };
    let not_found = || Error::IdentityNotFound {
        name: name.to_owned(),
    };
    let identity = match chain.query(IDENTITY_BY_NAME, &query).await {
        Ok(found) => found
            .identity
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?,
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => {
            return Err(not_found().into());
        }
        Err(error) => return Err(Failure::from(error).into()),
    };
    if identity.status == IdentityStatus::Deleted as i32 {
        return Err(not_found().into());
    }

    Ok(identity)
}

/// The controller of `identity`, as the module's `isController` decides (ID-17, ID-43): the
/// control key of a top-level identity, the active key of the owner of an owned one.
async fn controller_of(chain: &ChainRead, identity: &ChainIdentity) -> Result<String, Failure> {
    if identity.owner_id == 0 {
        return Ok(identity.control_key.clone());
    }
    let query = aura_chain_sdk::aura::identity::v1::QueryIdentityRequest {
        identity_id: identity.owner_id,
    };
    let owner = chain
        .query(IDENTITY, &query)
        .await?
        .identity
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no owner"))?;

    Ok(owner.active_key)
}

/// `new_key_in_use` when `address`, the new active key, is the active key of an identity: the
/// chain refuses its offer (ID-31).
async fn refuse_an_active_key_in_use(
    chain: &ChainRead,
    label: &KeyLabel,
    address: &Address,
) -> Result<(), Refused<Error>> {
    let query = QueryIdentityByActiveKeyRequest {
        address: address.to_string(),
    };
    match chain.query(IDENTITY_BY_ACTIVE_KEY, &query).await {
        Ok(found) => {
            let name = found
                .identity
                .map(|identity| identity.name)
                .unwrap_or_default();

            Err(Error::NewKeyInUse {
                reason: format!(
                    "`{label}` ({address}) is the active key of the identity {name} already, and \
                     a key acts for one identity (ID-31)"
                ),
            }
            .into())
        }
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => Ok(()),
        Err(error) => Err(Failure::from(error).into()),
    }
}

/// The delegations of the replaced key `current` to `delegated`, the identity's delegated keys
/// on the signer's list of keys, without the grants that end within
/// [`MOVED_GRANT_MARGIN_SECONDS`] of the chain's last block.
async fn moved_of(
    chain: &ChainRead,
    current: &Address,
    delegated: &[DelegatedKey],
    identity: &str,
) -> Result<Moved, Failure> {
    let mut delegations = chain.delegation_grants_of(current, delegated).await?;
    let last_block = chain.last_block_time().await?;
    let latest = UnixTime {
        seconds: last_block.seconds + MOVED_GRANT_MARGIN_SECONDS,
        ..last_block
    };
    let mut ending_soon = Vec::new();
    for pair in &mut delegations.pairs {
        let (lasting, ending): (Vec<_>, Vec<_>) = pair
            .grants
            .drain(..)
            .partition(|grant| grant.expiration.is_none_or(|until| until > latest));
        pair.grants = lasting;
        ending_soon.extend(ending);
    }

    // A `HostingExecAuthorization` keeps its budget subject, which must still be one: it may be
    // a tombstone now, or of another organization. The whole delegation of that key then stays
    // with the replaced key, as a grant that ends too soon does, and the plan says why.
    let mut left = Vec::new();
    let mut subject_names: Vec<((i32, u64), String)> = Vec::new();
    let mut staying = Vec::new();
    for pair in std::mem::take(&mut delegations.pairs) {
        let mut names = Vec::new();
        let mut gone = None;
        for subject in pair
            .grants
            .iter()
            .filter_map(GrantOnChain::hosting_exec)
            .filter_map(|listed| listed.budget_subject)
            .filter(|subject| subject.id != 0)
        {
            match chain
                .budget_subject_name(&subject, organization_of(identity))
                .await
            {
                Ok(name) => names.push(((subject.kind, subject.id), name)),
                Err(
                    SubjectError::NotFound(reason)
                    | SubjectError::OutsideOrganization(reason)
                    | SubjectError::Invalid(reason),
                ) => {
                    gone = Some(reason);
                    break;
                }
                Err(SubjectError::Chain(error)) => return Err(error.into()),
            }
        }
        match gone {
            Some(reason) => {
                left.push((pair.grantee.clone(), reason));
                staying.push(pair);
            }
            None => {
                subject_names.extend(names);
                delegations.pairs.push(pair);
            }
        }
    }
    // What stays with its delegation is covered by the plan's `leave the delegation` step, so it
    // is no "untouched" grant or allowance of its own.
    drop(staying);

    Ok(Moved {
        delegations,
        ending_soon,
        left,
        subject_names,
    })
}

/// `new_key_in_use` when the chain would refuse an allowance moved to the new key after the
/// funding: the new key gives a moved delegated key a fee allowance already, and a pair holds one.
/// The new key is never itself a moved delegated key: a delegated key is no new key
/// (`new_key_delegated`).
async fn refuse_what_the_new_key_holds(
    chain: &ChainRead,
    request: &Request,
    new_key: &Address,
    moved: &Moved,
) -> Result<(), Refused<Error>> {
    let grantees: Vec<&Address> = moved
        .delegations
        .pairs
        .iter()
        .filter(|pair| pair.allowance.is_some())
        .map(|pair| &pair.grantee)
        .collect();
    let given = chain
        .allowances_of_granter(new_key)
        .await
        .map_err(Failure::from)?;
    if let Some(allowance) = given
        .iter()
        .find(|allowance| grantees.contains(&&allowance.grantee))
    {
        return Err(Error::NewKeyInUse {
            reason: format!(
                "`{}` ({new_key}) gives {} a fee allowance already, and the chain takes one \
                 allowance a pair: revoke it first, e.g. `x grant revoke --key {} --grantee {}`",
                request.new_key, allowance.grantee, request.new_key, allowance.grantee
            ),
        }
        .into());
    }

    Ok(())
}

/// `controller_funds_insufficient` when the controller cannot spend, in the fee denomination,
/// what both transactions take of it: the funds sent and both fees.
async fn refuse_what_the_controller_cannot_pay(
    chain: &ChainRead,
    controller: &Address,
    sent: &Coin,
    funding: &Estimate,
    replacement: &Estimate,
) -> Result<(), Refused<Error>> {
    let amount = |coin: &Coin| coin.amount.as_str().parse::<u128>().unwrap_or(u128::MAX);
    let needed = amount(sent)
        .saturating_add(amount(funding.fee()))
        .saturating_add(amount(replacement.fee()));
    let spendable = spendable_balance(chain, controller, &sent.denom).await?;
    if spendable < needed {
        return Err(Error::ControllerFundsInsufficient {
            controller: controller.to_string(),
            needed: format!("{needed} {}", sent.denom),
            spendable: format!("{spendable} {}", sent.denom),
        }
        .into());
    }

    Ok(())
}

/// The key `--replaced-key` names, which must be the identity's current active key `current`:
/// `replaced_key_invalid` for another key, a delegated one, and an identity without an active key.
fn replaced_key<'context>(
    context: &'context CallContext,
    request: &Request,
    label: &KeyLabel,
    current: Option<&str>,
) -> Result<&'context NamedKey, Refused<Error>> {
    let key = context.named_key(label)?;
    let Some(current) = current else {
        return Err(Error::ReplacedKeyInvalid {
            reason: format!(
                "{} has no active key, so `{label}` replaces nothing; leave --replaced-key out",
                request.name
            ),
        }
        .into());
    };
    if key.delegated.is_some() || key.address().as_str() != current {
        return Err(Error::ReplacedKeyInvalid {
            reason: format!(
                "`{label}` ({}) is not the current active key of {}, which is {current}",
                key.address(),
                request.name
            ),
        }
        .into());
    }

    Ok(key)
}

/// The plan of `identity key replace`: the transfer that creates the new key's account and its
/// fee, then the second transaction's signers, the offer and acceptance, the grants and fee
/// allowances it moves for the active role, and its fee at the gas the plan assumes; the command
/// signs both.
#[operation(
    summary = "Plan the replacement of the key of a role of an identity",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &*ports.signer, &request)
        .await?
        .plan)
}
