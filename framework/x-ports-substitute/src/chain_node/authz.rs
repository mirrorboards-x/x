//! The SDK's `x/authz` on the substitute node (Cosmos SDK v0.53, `x/authz/keeper`): `MsgGrant`
//! of a `GenericAuthorization`, with an optional expiration, which overwrites a grant of the same
//! granter, grantee and type; `MsgRevoke`; `MsgExec`, which runs its messages with each message's
//! own signer, the granter, after it found a grant of its type from that granter to the grantee
//! that has not expired by the block's time; and the queries `Grants`, `GranterGrants` and
//! `GranteeGrants`. A block first drops the grants whose expiration is before its time, as the
//! module's `BeginBlocker` does (`DequeueAndDeleteExpiredGrants`, whose queue ends at the block's
//! time with that time excluded), so a grant `MsgExec` finds has never expired by the block's
//! time, and `authorization expired` stays the SDK's check that nothing reaches.
//!
//! `HostingExecAuthorization` (aura-spec ID-80) narrows a grant on `MsgHostingExec` to a list of
//! inner message types: `MsgGrant` takes one of its shape only (1 to 32 types, each starting with
//! `/`, none twice, a budget subject that is absent or of a known kind with an identifier above
//! 0; `ErrInvalidHostingMsg`), and records it as given, the list and the budget subject
//! included, for the queries to show; `MsgExec` lets a `MsgHostingExec` through only when every
//! inner message has a type of the list, and refuses any other with the identity module's
//! `ErrNotAllowed`, the grant staying. The substitute does not charge the budget subject: it has
//! no budget module.
//!
//! The substitute takes no other authorization than `GenericAuthorization` and
//! `HostingExecAuthorization`, and refuses one with the SDK's `invalid type`.

use aura_chain_sdk::aura::budget::v1::{Subject, SubjectKind};
use aura_chain_sdk::aura::identity::v1::{HostingExecAuthorization, MsgHostingExec};
use aura_chain_sdk::cosmos::authz::v1beta1::{
    GenericAuthorization, Grant, GrantAuthorization, MsgExec, MsgExecResponse, MsgGrant,
    MsgGrantResponse, MsgRevoke, MsgRevokeResponse, QueryGranteeGrantsRequest,
    QueryGranteeGrantsResponse, QueryGranterGrantsRequest, QueryGranterGrantsResponse,
    QueryGrantsRequest, QueryGrantsResponse,
};
use pbjson_types::{Any, Timestamp};
use prost::{Message, Name};
use x_core::Address;
use x_ports::chain::RegisteredError;
use x_ports::chain::grants::{GRANTEE_GRANTS, GRANTER_GRANTS, GRANTS};
use x_ports::clock::UnixTime;

use crate::aura::{IDENTITY_INVALID_HOSTING_MSG, IDENTITY_NOT_ALLOWED};

use super::{
    GrpcCode, NodeError, NodeRefusal, SDK_INVALID_ADDRESS, SDK_INVALID_REQUEST, SDK_INVALID_TYPE,
    SubstituteNode, any_of, decode_any, decode_request, page_of, time_of,
};

/// The errors of `x/authz` (`x/authz/errors.go`); registered without a gRPC code, so a query
/// answers them with the SDK's `unknown request`.
const fn authz_error(code: u32, description: &'static str) -> NodeError {
    NodeError {
        registered: RegisteredError {
            codespace: "authz",
            code,
            description,
        },
        grpc: GrpcCode::Unknown,
    }
}

pub const AUTHZ_NO_AUTHORIZATION_FOUND: NodeError = authz_error(2, "authorization not found");
pub const AUTHZ_INVALID_EXPIRATION_TIME: NodeError = authz_error(
    3,
    "expiration time of authorization should be more than current time",
);
pub const AUTHZ_AUTHORIZATION_EXPIRED: NodeError = authz_error(6, "authorization expired");
pub const AUTHZ_GRANTEE_IS_GRANTER: NodeError =
    authz_error(7, "grantee and granter should be different");

/// One grant of the module's store.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct StoredGrant {
    pub(super) granter: String,
    pub(super) grantee: String,
    pub(super) msg_type_url: String,
    /// The authorization of a grant a test set of another kind than `GenericAuthorization`,
    /// whose messages are of `msg_type_url`; `None` for a `GenericAuthorization`.
    pub(super) authorization: Option<Any>,
    pub(super) expiration: Option<Timestamp>,
}

impl StoredGrant {
    /// The grant as a query shows it.
    fn grant(&self) -> Grant {
        Grant {
            authorization: Some(self.authorization.clone().unwrap_or_else(|| {
                any_of(&GenericAuthorization {
                    msg: self.msg_type_url.clone(),
                })
            })),
            expiration: self.expiration,
        }
    }

    fn grant_authorization(&self) -> GrantAuthorization {
        let grant = self.grant();

        GrantAuthorization {
            granter: self.granter.clone(),
            grantee: self.grantee.clone(),
            authorization: grant.authorization,
            expiration: grant.expiration,
        }
    }

    /// Whether the grant expired at `now`: its expiration is before it.
    fn expired_at(&self, now: UnixTime) -> bool {
        self.expiration
            .is_some_and(|expiration| time_of(&expiration) < now)
    }
}

/// The signer of an `x/authz` message: the granter of `MsgGrant` and `MsgRevoke`, the grantee of
/// `MsgExec`; `None` for a message of another module.
pub(super) fn signer_of(message: &Any) -> Option<Result<String, NodeRefusal>> {
    let url = message.type_url.as_str();
    if url == MsgGrant::type_url() {
        return Some(decode_any::<MsgGrant>(message).map(|grant| grant.granter));
    }
    if url == MsgRevoke::type_url() {
        return Some(decode_any::<MsgRevoke>(message).map(|revoke| revoke.granter));
    }
    if url == MsgExec::type_url() {
        return Some(decode_any::<MsgExec>(message).map(|exec| exec.grantee));
    }

    None
}

/// The messages a `MsgExec` carries; none for any other message.
pub(super) fn inner_messages(message: &Any) -> Vec<Any> {
    if message.type_url != MsgExec::type_url() {
        return Vec::new();
    }

    MsgExec::decode(message.value.as_ref())
        .map(|exec| exec.msgs)
        .unwrap_or_default()
}

impl SubstituteNode {
    /// Sets a grant of `msg_type_url` from `granter` to `grantee` until `expiration`, or until
    /// revoked, as if `MsgGrant` of a `GenericAuthorization` had made it in the last block: it
    /// overwrites a grant of the same key, and the grantee's account is created when it has none.
    ///
    /// # Panics
    ///
    /// When `expiration` is not after the last block's time, which `MsgGrant` refuses.
    pub fn set_grant(
        &self,
        granter: &Address,
        grantee: &Address,
        msg_type_url: &str,
        expiration: Option<UnixTime>,
    ) {
        assert!(
            expiration.is_none_or(|until| until > self.block_time()),
            "a grant's expiration is after the last block's time"
        );
        self.create_account(grantee);
        let stored = StoredGrant {
            granter: granter.to_string(),
            grantee: grantee.to_string(),
            msg_type_url: msg_type_url.to_owned(),
            authorization: None,
            expiration: expiration.map(|until| Timestamp {
                seconds: until.seconds,
                nanos: i32::try_from(until.nanoseconds).unwrap_or(0),
            }),
        };
        let mut state = self.state.borrow_mut();
        state.grants.retain(|kept| !same_key(kept, &stored));
        state.grants.push(stored);
    }

    /// Sets a grant of `authorization`, an authorization of another kind than
    /// `GenericAuthorization` and `HostingExecAuthorization`, whose messages are of
    /// `msg_type_url` (its `MsgTypeURL`), from `granter` to `grantee` until revoked, as if the
    /// SDK's `MsgGrant` had made it: the node's own `MsgGrant` takes `GenericAuthorization` and
    /// `HostingExecAuthorization` only. `MsgRevoke` of `msg_type_url` revokes it.
    pub fn set_authorization(
        &self,
        granter: &Address,
        grantee: &Address,
        msg_type_url: &str,
        authorization: Any,
    ) {
        self.create_account(grantee);
        let stored = StoredGrant {
            granter: granter.to_string(),
            grantee: grantee.to_string(),
            msg_type_url: msg_type_url.to_owned(),
            authorization: Some(authorization),
            expiration: None,
        };
        let mut state = self.state.borrow_mut();
        state.grants.retain(|kept| !same_key(kept, &stored));
        state.grants.push(stored);
    }

    /// Sets a grant of `MsgHostingExec` from `granter` to `grantee` as one `HostingExecAuthorization`
    /// (ID-80) that lists `inner_types`, as `MsgGrant` with it would, until `expiration`.
    ///
    /// # Panics
    ///
    /// When `expiration` is not after the last block's time.
    pub fn set_hosting_exec_grant(
        &self,
        granter: &Address,
        grantee: &Address,
        inner_types: &[String],
        expiration: Option<UnixTime>,
    ) {
        self.set_grant(granter, grantee, &MsgHostingExec::type_url(), expiration);
        self.set_stored_authorization(
            granter,
            grantee,
            any_of(&HostingExecAuthorization {
                msg_type_urls: inner_types.to_vec(),
                ..Default::default()
            }),
        );
    }

    /// Sets a grant of `MsgHostingExec` whose authorization is of the type
    /// `HostingExecAuthorization` and whose bytes `bytes` are none of it, as a chain that gave a
    /// shape x cannot decode would answer.
    pub fn set_unreadable_hosting_exec_grant(
        &self,
        granter: &Address,
        grantee: &Address,
        bytes: &[u8],
    ) {
        self.set_grant(granter, grantee, &MsgHostingExec::type_url(), None);
        self.set_stored_authorization(
            granter,
            grantee,
            Any {
                type_url: HostingExecAuthorization::type_url(),
                value: bytes.to_vec().into(),
            },
        );
    }

    fn set_stored_authorization(&self, granter: &Address, grantee: &Address, authorization: Any) {
        let mut state = self.state.borrow_mut();
        if let Some(stored) = state.grants.iter_mut().find(|kept| {
            kept.granter == granter.as_str()
                && kept.grantee == grantee.as_str()
                && kept.msg_type_url == MsgHostingExec::type_url()
        }) {
            stored.authorization = Some(authorization);
        }
    }

    /// Runs an `x/authz` message; `None` for a message of another module.
    pub(super) fn deliver_authz(&self, message: &Any) -> Option<Result<Any, NodeRefusal>> {
        let url = message.type_url.as_str();
        if url == MsgGrant::type_url() {
            return Some(decode_any(message).and_then(|grant| self.grant(grant)));
        }
        if url == MsgRevoke::type_url() {
            return Some(decode_any(message).and_then(|revoke| self.revoke(revoke)));
        }
        if url == MsgExec::type_url() {
            return Some(decode_any(message).and_then(|exec| self.exec(exec)));
        }

        None
    }

    /// `Keeper.Grant`: the grantee's account is created when it has none.
    fn grant(&self, message: MsgGrant) -> Result<Any, NodeRefusal> {
        if message.grantee.eq_ignore_ascii_case(&message.granter) {
            return Err(AUTHZ_GRANTEE_IS_GRANTER.wrap(""));
        }
        let grantee = Address::parse(&message.grantee).map_err(|problem| {
            SDK_INVALID_ADDRESS.wrap(format!("invalid grantee address: {problem}"))
        })?;
        Address::parse(&message.granter).map_err(|problem| {
            SDK_INVALID_ADDRESS.wrap(format!("invalid granter address: {problem}"))
        })?;
        let grant = message.grant.unwrap_or_default();
        let authorization = grant
            .authorization
            .ok_or_else(|| SDK_INVALID_TYPE.wrap("authorization is nil"))?;
        let (msg_type_url, recorded) =
            if authorization.type_url == HostingExecAuthorization::type_url() {
                validate_hosting_exec(&decode_any::<HostingExecAuthorization>(&authorization)?)?;

                (MsgHostingExec::type_url(), Some(authorization))
            } else if authorization.type_url == GenericAuthorization::type_url() {
                (
                    decode_any::<GenericAuthorization>(&authorization)?.msg,
                    None,
                )
            } else {
                return Err(SDK_INVALID_TYPE.wrap(format!(
                    "the substitute node takes GenericAuthorization and HostingExecAuthorization \
                 only, not {}",
                    authorization.type_url
                )));
            };
        if msg_type_url.is_empty() {
            return Err(SDK_INVALID_TYPE.wrap("msg type cannot be empty"));
        }

        self.create_account(&grantee);
        if !self.handles(&msg_type_url) {
            return Err(SDK_INVALID_TYPE.wrap(format!("{msg_type_url} doesn't exist.")));
        }
        let now = self.block_time();
        if let Some(expiration) = &grant.expiration
            && time_of(expiration) <= now
        {
            return Err(AUTHZ_INVALID_EXPIRATION_TIME.wrap(format!(
                "expiration must be after the current block time ({now}), got {}",
                time_of(expiration)
            )));
        }

        let stored = StoredGrant {
            granter: message.granter,
            grantee: message.grantee,
            msg_type_url,
            authorization: recorded,
            expiration: grant.expiration,
        };
        let mut state = self.state.borrow_mut();
        state.grants.retain(|kept| !same_key(kept, &stored));
        state.grants.push(stored);

        Ok(any_of(&MsgGrantResponse {}))
    }

    /// `Keeper.Revoke`.
    fn revoke(&self, message: MsgRevoke) -> Result<Any, NodeRefusal> {
        if message.grantee.eq_ignore_ascii_case(&message.granter) {
            return Err(AUTHZ_GRANTEE_IS_GRANTER.wrap(""));
        }
        if message.msg_type_url.is_empty() {
            return Err(SDK_INVALID_REQUEST.wrap("missing msg method name"));
        }

        let wanted = StoredGrant {
            granter: message.granter,
            grantee: message.grantee,
            msg_type_url: message.msg_type_url,
            authorization: None,
            expiration: None,
        };
        let mut state = self.state.borrow_mut();
        let before = state.grants.len();
        state.grants.retain(|kept| !same_key(kept, &wanted));
        if state.grants.len() == before {
            return Err(AUTHZ_NO_AUTHORIZATION_FOUND.wrap(format!(
                "failed to delete grant with key {}|{}|{}",
                wanted.granter, wanted.grantee, wanted.msg_type_url
            )));
        }

        Ok(any_of(&MsgRevokeResponse {}))
    }

    /// `Keeper.Exec` and `DispatchActions`: each message's `ValidateBasic`, then each message by
    /// its own signer, the granter, under a grant of its type to the grantee that has not expired
    /// by the block's time; the results are the protobuf of each response.
    fn exec(&self, message: MsgExec) -> Result<Any, NodeRefusal> {
        let grantee = Address::parse(&message.grantee).map_err(|problem| {
            SDK_INVALID_ADDRESS.wrap(format!("invalid grantee address: {problem}"))
        })?;
        if message.msgs.is_empty() {
            return Err(SDK_INVALID_REQUEST.wrap("messages cannot be empty"));
        }
        for (index, inner) in message.msgs.iter().enumerate() {
            self.validate_message(inner)
                .map_err(|refusal| NodeRefusal {
                    message: format!("msg {index}: {}", refusal.message),
                    ..refusal
                })?;
        }

        let now = self.block_time();
        let mut results = Vec::new();
        for inner in &message.msgs {
            let granter = self.validate_message(inner)?;
            if granter != grantee.as_str() {
                let found = self
                    .state
                    .borrow()
                    .grants
                    .iter()
                    .find(|grant| {
                        grant.granter == granter
                            && grant.grantee == grantee.as_str()
                            && grant.msg_type_url == inner.type_url
                    })
                    .cloned();
                let grant = found.ok_or_else(|| {
                    AUTHZ_NO_AUTHORIZATION_FOUND.wrap(format!(
                        "failed to get grant with given granter: {granter}, grantee: {grantee} & \
                         msgType: {} ",
                        inner.type_url
                    ))
                })?;
                if grant.expired_at(now) {
                    return Err(AUTHZ_AUTHORIZATION_EXPIRED.wrap(""));
                }
                accept_hosting_exec(&grant, inner)?;
            }

            self.state.borrow_mut().in_authz = granter != grantee.as_str();
            let delivered = self.deliver_message(inner);
            self.state.borrow_mut().in_authz = false;
            let response = delivered.map_err(|refusal| NodeRefusal {
                message: format!(
                    "failed to execute message; message {}: {}",
                    inner.type_url, refusal.message
                ),
                ..refusal
            })?;
            results.push(response.value);
        }

        Ok(any_of(&MsgExecResponse { results }))
    }

    /// `BeginBlocker`: drops every grant whose expiration is before the block's time.
    pub(super) fn drop_expired_grants(&self) {
        let now = self.block_time();

        self.state
            .borrow_mut()
            .grants
            .retain(|grant| !grant.expired_at(now));
    }

    /// Answers a query of the module; `None` for a query of another module.
    pub(super) fn query_authz(
        &self,
        path: &str,
        data: &[u8],
    ) -> Option<Result<Vec<u8>, NodeRefusal>> {
        let grants = self.state.borrow().grants.clone();

        if path == GRANTS.path() {
            return Some(
                decode_request(data).and_then(|request: QueryGrantsRequest| {
                    let of_the_pair: Vec<&StoredGrant> = grants
                        .iter()
                        .filter(|grant| {
                            grant.granter == request.granter && grant.grantee == request.grantee
                        })
                        .collect();
                    if !request.msg_type_url.is_empty() {
                        let found = of_the_pair
                            .iter()
                            .find(|grant| grant.msg_type_url == request.msg_type_url)
                            .ok_or_else(|| {
                                AUTHZ_NO_AUTHORIZATION_FOUND.wrap(format!(
                                    "authorization not found for {} type",
                                    request.msg_type_url
                                ))
                            })?;

                        return Ok(QueryGrantsResponse {
                            grants: vec![found.grant()],
                            pagination: None,
                        }
                        .encode_to_vec());
                    }
                    let listed: Vec<Grant> =
                        of_the_pair.iter().map(|grant| grant.grant()).collect();
                    let (grants, page) = page_of(&listed, request.pagination.as_ref())?;

                    Ok(QueryGrantsResponse {
                        grants,
                        pagination: Some(page),
                    }
                    .encode_to_vec())
                }),
            );
        }
        if path == GRANTER_GRANTS.path() {
            return Some(
                decode_request(data).and_then(|request: QueryGranterGrantsRequest| {
                    let listed: Vec<GrantAuthorization> = grants
                        .iter()
                        .filter(|grant| grant.granter == request.granter)
                        .map(StoredGrant::grant_authorization)
                        .collect();
                    let (grants, page) = page_of(&listed, request.pagination.as_ref())?;

                    Ok(QueryGranterGrantsResponse {
                        grants,
                        pagination: Some(page),
                    }
                    .encode_to_vec())
                }),
            );
        }
        if path == GRANTEE_GRANTS.path() {
            return Some(
                decode_request(data).and_then(|request: QueryGranteeGrantsRequest| {
                    let listed: Vec<GrantAuthorization> = grants
                        .iter()
                        .filter(|grant| grant.grantee == request.grantee)
                        .map(StoredGrant::grant_authorization)
                        .collect();
                    let (grants, page) = page_of(&listed, request.pagination.as_ref())?;

                    Ok(QueryGranteeGrantsResponse {
                        grants,
                        pagination: Some(page),
                    }
                    .encode_to_vec())
                }),
            );
        }

        None
    }
}

/// `ValidateBasic` of a `HostingExecAuthorization` (ID-80).
fn validate_hosting_exec(authorization: &HostingExecAuthorization) -> Result<(), NodeRefusal> {
    let types = &authorization.msg_type_urls;
    let invalid = |problem: String| IDENTITY_INVALID_HOSTING_MSG.wrap(problem);

    if !(1..=32).contains(&types.len()) {
        return Err(invalid(format!(
            "{} inner types, and a HostingExecAuthorization lists 1 to 32",
            types.len()
        )));
    }
    if let Some(wrong) = types.iter().find(|type_url| !type_url.starts_with('/')) {
        return Err(invalid(format!(
            "the inner type {wrong:?} does not start with /"
        )));
    }
    let mut once = std::collections::BTreeSet::new();
    if let Some(twice) = types
        .iter()
        .find(|type_url| !once.insert(type_url.as_str()))
    {
        return Err(invalid(format!("the inner type {twice} is listed twice")));
    }
    if let Some(Subject { kind, id }) = authorization.budget_subject {
        // `validateBudgetSubject` (aura-chain-sdk, `go/node/identity/v1/authz.go`): a subject that
        // is present is of a known kind and has an identifier above 0; no subject is a nil one.
        let known = [SubjectKind::Service as i32, SubjectKind::Identity as i32].contains(&kind);
        if !known {
            return Err(invalid(format!(
                "the budget subject kind {kind} is unknown"
            )));
        }
        if id == 0 {
            return Err(invalid("the budget subject id is 0".to_owned()));
        }
    }

    Ok(())
}

/// `HostingExecAuthorization.Accept` (ID-80): a `MsgHostingExec` goes through only when every
/// inner message has a type of the grant's list; another is the identity module's `ErrNotAllowed`.
/// Any other message or grant passes.
fn accept_hosting_exec(grant: &StoredGrant, message: &Any) -> Result<(), NodeRefusal> {
    let Some(authorization) = grant
        .authorization
        .as_ref()
        .filter(|authorization| authorization.type_url == HostingExecAuthorization::type_url())
    else {
        return Ok(());
    };
    if message.type_url != MsgHostingExec::type_url() {
        return Ok(());
    }
    let listed = decode_any::<HostingExecAuthorization>(authorization)?.msg_type_urls;
    let hosting = decode_any::<MsgHostingExec>(message)?;
    match hosting
        .msgs
        .iter()
        .find(|inner| !listed.contains(&inner.type_url))
    {
        Some(refused) => Err(IDENTITY_NOT_ALLOWED.wrap(format!(
            "the HostingExecAuthorization does not list {}",
            refused.type_url
        ))),
        None => Ok(()),
    }
}

/// Whether two grants are of one granter, grantee and type, the module's key.
fn same_key(left: &StoredGrant, right: &StoredGrant) -> bool {
    left.granter == right.granter
        && left.grantee == right.grantee
        && left.msg_type_url == right.msg_type_url
}
