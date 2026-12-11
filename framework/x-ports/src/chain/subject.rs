//! The budget subject of a grant (aura-spec ID-80, BU-3, BU-30) as a command line writes it: an
//! identity name, `acme` or `acme/ci`, or a service address `<identity>:<name>`, `acme:public`,
//! the form of `x budget` (x-spec X-44). The chain's `Subject` is its kind and the identifier of
//! the identity or the service, so the port reads that identifier from the chain, and names a
//! subject a grant keeps from its identifier. The organization a subject belongs to is read from
//! its name: the top-level identity, the part before the first `/` (BU-3). The chain does not
//! check the subject when a grant is made, only each spend under it (BU-30), so x checks before it
//! grants, and before it grants again, that the subject exists, is no tombstone (an identity
//! with the status `DELETED`; a deleted service is gone from the registry, SV-56) and belongs to
//! the granter's organization.
//!
//! The names follow ID-25 and SV-4: a label has 1 to 32 characters `a-z`, `0-9` and `-`, starts
//! with a letter, does not end with `-` and has no `--`; a top-level name is one label of 3 to 32
//! characters; a name in an owner's space is `<top-level name>/<label>`; a service address is
//! `<identity name>:<label>`.

use aura_chain_sdk::aura::budget::v1::{Subject, SubjectKind};
use aura_chain_sdk::aura::identity::v1::{
    Identity, IdentityStatus, QueryIdentityByNameRequest, QueryIdentityRequest,
};
use aura_chain_sdk::aura::service::v1::{QueryServiceByAddressRequest, QueryServiceRequest};

use super::identity::{IDENTITY_BY_ID, IDENTITY_BY_NAME, IDENTITY_NOT_FOUND};
use super::service::{INVALID_NAME, SERVICE_BY_ADDRESS, SERVICE_BY_ID, SERVICE_NOT_FOUND};
use super::{ChainError, ChainRead, ChainRefusal};

/// Why a subject is not one to put in a grant.
#[derive(Debug)]
pub enum SubjectError {
    /// The text is neither an identity name nor a service address; the reason.
    Invalid(String),
    /// The subject belongs to another organization than the granter's.
    OutsideOrganization(String),
    /// The chain has no such identity or service, or the identity is a tombstone.
    NotFound(String),
    /// The chain could not be asked.
    Chain(ChainError),
}

impl From<ChainError> for SubjectError {
    fn from(error: ChainError) -> Self {
        Self::Chain(error)
    }
}

/// The organization of an identity `name`: the part before the first `/`.
pub fn organization_of(name: &str) -> &str {
    name.split('/').next().unwrap_or(name)
}

/// Whether `text` is a label of ID-25.
fn is_label(text: &str) -> bool {
    let bytes = text.as_bytes();

    (1..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[bytes.len() - 1] != b'-'
        && !text.contains("--")
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// Whether `name` is an identity name of ID-25: a top-level name, or `<top-level name>/<label>`.
fn is_identity_name(name: &str) -> bool {
    let is_top_level = |text: &str| text.len() >= 3 && is_label(text);

    match name.split_once('/') {
        None => is_top_level(name),
        Some((owner, label)) => is_top_level(owner) && is_label(label),
    }
}

/// What `text` names, before the chain is asked: an identity name, or a service address split into
/// its identity and name.
#[derive(Debug, PartialEq, Eq)]
enum Named<'a> {
    Identity(&'a str),
    Service { identity: &'a str, name: &'a str },
}

fn named(text: &str) -> Result<Named<'_>, String> {
    let invalid = |problem: &str| {
        format!(
            "{text:?} is no budget subject: {problem}; write an identity name, e.g. `acme` or \
             `acme/ci`, or a service address `<identity>:<name>`, e.g. `acme:public`"
        )
    };
    match text.split_once(':') {
        None if is_identity_name(text) => Ok(Named::Identity(text)),
        None => Err(invalid("it is no identity name (ID-25)")),
        Some((identity, name)) if is_identity_name(identity) && is_label(name) => {
            Ok(Named::Service { identity, name })
        }
        Some(_) => Err(invalid("it is no service address (SV-4)")),
    }
}

/// Whether the chain's `refusal` says the object asked for is not there: the SDK's "key not
/// found", or one of the modules' own errors.
fn is_not_found(refusal: &ChainRefusal) -> bool {
    refusal.is_not_found()
        || refusal
            .registered_in(&[SERVICE_NOT_FOUND, IDENTITY_NOT_FOUND])
            .is_some()
}

/// The error of the chain's refusal of a query of a subject `what`: not found, an invalid name,
/// or the refusal as it is.
fn refused(error: ChainError, what: &str) -> SubjectError {
    match error {
        ChainError::Refused(refusal) if is_not_found(&refusal) => {
            SubjectError::NotFound(format!("the chain has no {what}"))
        }
        ChainError::Refused(refusal) if refusal.registered_in(&[INVALID_NAME]).is_some() => {
            SubjectError::Invalid(format!(
                "the chain refuses {what} as a name: {}",
                refusal.log
            ))
        }
        error => SubjectError::Chain(error),
    }
}

/// The identity if it is no tombstone; a deleted identity is as good as none (BU-3).
fn alive(identity: Option<Identity>, what: &str) -> Result<Identity, SubjectError> {
    identity
        .filter(|identity| identity.status != IdentityStatus::Deleted as i32)
        .ok_or_else(|| SubjectError::NotFound(format!("the chain has no {what}: it is deleted")))
}

/// `Err` unless the identity named `name` belongs to the organization `organization`.
fn in_organization(text: &str, name: &str, organization: &str) -> Result<(), SubjectError> {
    if organization_of(name) != organization {
        return Err(SubjectError::OutsideOrganization(format!(
            "{text} belongs to the organization {}, not to {organization}: the chain reverts \
             every spend under a subject of another organization (BU-30)",
            organization_of(name)
        )));
    }

    Ok(())
}

impl ChainRead {
    /// The identity of the identifier `id`, if the chain has it and it is no tombstone.
    async fn identity_alive(&self, id: u64) -> Result<Identity, SubjectError> {
        let found = self
            .query(IDENTITY_BY_ID, &QueryIdentityRequest { identity_id: id })
            .await
            .map_err(|error| refused(error, &format!("identity {id}")))?;

        alive(found.identity, &format!("identity {id}"))
    }

    /// The budget subject `text` names, read from the chain: the identity of that name, or the
    /// service of that address, of the organization `organization`, a top-level identity.
    /// [`SubjectError::Invalid`] when `text` is neither or the chain refuses it as a name,
    /// [`SubjectError::OutsideOrganization`] when its name is of another organization, asked of
    /// the chain no more, and [`SubjectError::NotFound`] when the chain has none or the identity
    /// is a tombstone.
    pub async fn budget_subject(
        &self,
        text: &str,
        organization: &str,
    ) -> Result<Subject, SubjectError> {
        let named = named(text).map_err(SubjectError::Invalid)?;
        let (Named::Identity(identity) | Named::Service { identity, .. }) = named;
        in_organization(text, identity, organization)?;

        match named {
            Named::Identity(name) => {
                let request = QueryIdentityByNameRequest {
                    name: name.to_owned(),
                };
                let found = self
                    .query(IDENTITY_BY_NAME, &request)
                    .await
                    .map_err(|error| refused(error, &format!("identity {name}")))?;
                let identity = alive(found.identity, &format!("identity {name}"))?;

                Ok(Subject {
                    kind: SubjectKind::Identity as i32,
                    id: identity.id,
                })
            }
            Named::Service { identity, name } => {
                let what = format!("service {identity}:{name}");
                let request = QueryServiceByAddressRequest {
                    address: format!("{identity}:{name}"),
                };
                let found = self
                    .query(SERVICE_BY_ADDRESS, &request)
                    .await
                    .map_err(|error| refused(error, &what))?;
                let service = found
                    .service
                    .ok_or_else(|| SubjectError::NotFound(format!("the chain has no {what}")))?;
                // The services of a deleted identity are no subject (BU-3): the identity is the
                // service's organization.
                self.identity_alive(service.identity_id).await?;

                Ok(Subject {
                    kind: SubjectKind::Service as i32,
                    id: service.id,
                })
            }
        }
    }

    /// The name of the subject `subject` a grant keeps, as `x budget` writes it: the name of the
    /// identity, or the address `<identity>:<name>` of the service, read from its identifier. The
    /// same refusals as [`ChainRead::budget_subject`]: the subject exists, is no tombstone and
    /// belongs to `organization`.
    pub async fn budget_subject_name(
        &self,
        subject: &Subject,
        organization: &str,
    ) -> Result<String, SubjectError> {
        let identity_of = |id: u64| self.identity_alive(id);

        let text = match SubjectKind::try_from(subject.kind) {
            Ok(SubjectKind::Identity) => identity_of(subject.id).await?.name,
            Ok(SubjectKind::Service) => {
                let found = self
                    .query(
                        SERVICE_BY_ID,
                        &QueryServiceRequest {
                            service_id: subject.id,
                        },
                    )
                    .await
                    .map_err(|error| refused(error, &format!("service {}", subject.id)))?;
                let service = found.service.ok_or_else(|| {
                    SubjectError::NotFound(format!("the chain has no service {}", subject.id))
                })?;
                let identity = identity_of(service.identity_id).await?;

                format!("{}:{}", identity.name, service.name)
            }
            _ => {
                return Err(SubjectError::Invalid(format!(
                    "the budget subject kind {} is unknown",
                    subject.kind
                )));
            }
        };
        let (Named::Identity(name) | Named::Service { identity: name, .. }) =
            named(&text).map_err(SubjectError::Invalid)?;
        in_organization(&text, name, organization)?;

        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subject_is_an_identity_name_or_a_service_address() {
        assert_eq!(named("acme"), Ok(Named::Identity("acme")));
        assert_eq!(named("acme/ci"), Ok(Named::Identity("acme/ci")));
        assert_eq!(named("acme/c"), Ok(Named::Identity("acme/c")));
        assert_eq!(
            named("acme:public"),
            Ok(Named::Service {
                identity: "acme",
                name: "public"
            })
        );
        assert_eq!(
            named("acme/xyz:public"),
            Ok(Named::Service {
                identity: "acme/xyz",
                name: "public"
            })
        );

        let long = "a".repeat(33);
        for wrong in [
            "",
            ":",
            "acme:",
            ":public",
            "acme:public:more",
            "acme:a/b",
            "Acme",
            "not a name",
            "acme//ci",
            "/acme",
            "acme/",
            "ac",
            "acme/ci/deep",
            "acme/a--b",
            "acme/-ci",
            "acme/ci-",
            "acme/9ci",
            "9acme",
            "acme-",
            "ac-me--x",
            "acme:Api",
            "acme:-api",
            "acme:api-",
            "acme:a--b",
            "ac:public",
            &long,
            &format!("acme:{long}"),
            &format!("acme/{long}"),
        ] {
            assert!(named(wrong).is_err(), "{wrong:?} was taken");
        }
    }

    #[test]
    fn the_organization_is_the_top_level_identity() {
        assert_eq!(organization_of("acme"), "acme");
        assert_eq!(organization_of("acme/ci"), "acme");
    }

    /// The chain's own refusal of an invalid service name or address is an invalid subject, not
    /// a failure of the chain, and a missing service is not found.
    #[test]
    fn the_chain_s_invalid_name_is_an_invalid_subject() {
        let refusal = |registered: super::super::RegisteredError| {
            ChainError::Refused(ChainRefusal {
                codespace: registered.codespace.to_owned(),
                code: registered.code,
                log: registered.description.to_owned(),
            })
        };

        assert!(matches!(
            refused(refusal(INVALID_NAME), "service acme:api"),
            SubjectError::Invalid(_)
        ));
        assert!(matches!(
            refused(refusal(SERVICE_NOT_FOUND), "service acme:api"),
            SubjectError::NotFound(_)
        ));
        assert!(matches!(
            refused(refusal(IDENTITY_NOT_FOUND), "identity acme"),
            SubjectError::NotFound(_)
        ));
    }

    #[test]
    fn a_deleted_identity_is_no_subject() {
        let tombstone = Identity {
            status: IdentityStatus::Deleted as i32,
            ..Default::default()
        };
        let live = Identity {
            status: IdentityStatus::Enabled as i32,
            ..Default::default()
        };

        assert!(matches!(
            alive(Some(tombstone), "identity acme"),
            Err(SubjectError::NotFound(_))
        ));
        assert!(matches!(
            alive(None, "identity acme"),
            Err(SubjectError::NotFound(_))
        ));
        assert!(alive(Some(live), "identity acme").is_ok());
    }
}
