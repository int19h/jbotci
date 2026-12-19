//! Offered forms carry policy and source provenance, not recognition evidence.

use super::*;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RafsiOrigin {
    Offered,
    Pinned,
    Kept,
}

/// Why a form cannot become a candidate.
#[invariant(::RoleNotPermitted { text, roles, .. } => !text.is_empty() && !roles.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RafsiProposalError {
    EmptyText,
    NoRoles,
    /// The form cannot take one of the roles. The error keeps the owned
    /// form and roles, so that the caller can name them.
    RoleNotPermitted {
        text: String,
        roles: Vec<RafsiFormKind>,
        origin: RafsiOrigin,
    },
}

/// `S` belongs to the source layer, which knows the dictionary and its entries.
#[invariant(!text.is_empty() && !permitted_roles.is_empty())]
#[expensive_invariant(permits_candidate_roles(text, permitted_roles, *origin))]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RafsiCandidate<S> {
    text: String,
    permitted_roles: Vec<RafsiFormKind>,
    source: S,
    origin: RafsiOrigin,
    constraint: NameHyphenConstraint,
}

impl<S> RafsiCandidate<S> {
    /// A generated short rafsi stays ordinary. A kept CV'V can carry its parsed B role.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|candidate| !candidate.text.is_empty() && !candidate.permitted_roles.is_empty()))]
    pub fn propose(
        text: String,
        permitted_roles: Vec<RafsiFormKind>,
        source: S,
        origin: RafsiOrigin,
        constraint: NameHyphenConstraint,
    ) -> Option<Self> {
        Self::try_propose(text, permitted_roles, source, origin, constraint).ok()
    }

    /// Like [`Self::propose`], but a refusal says why.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|candidate| !candidate.text.is_empty() && !candidate.permitted_roles.is_empty()) || ret.is_err())]
    pub fn try_propose(
        text: String,
        permitted_roles: Vec<RafsiFormKind>,
        source: S,
        origin: RafsiOrigin,
        constraint: NameHyphenConstraint,
    ) -> Result<Self, RafsiProposalError> {
        if text.is_empty() {
            return Err(new!(RafsiProposalError::EmptyText));
        }
        if permitted_roles.is_empty() {
            return Err(new!(RafsiProposalError::NoRoles));
        }
        if !permits_candidate_roles(&text, &permitted_roles, origin) {
            return Err(new!(RafsiProposalError::RoleNotPermitted {
                text,
                roles: permitted_roles,
                origin,
            }));
        }
        Ok(new!(RafsiCandidate {
            text,
            permitted_roles,
            source,
            origin,
            constraint
        }))
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_text(&self) -> &str {
        &self.text
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn permitted_roles(&self) -> &[RafsiFormKind] {
        &self.permitted_roles
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn source(&self) -> &S {
        &self.source
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn origin(&self) -> RafsiOrigin {
        self.origin
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn constraint(&self) -> NameHyphenConstraint {
        self.constraint
    }

    #[requires(true)]
    #[bityzba::expensive_requires(permits_candidate_roles(&self.text, &self.permitted_roles, origin))]
    #[ensures(ret.origin == origin)]
    pub fn with_provenance(self, source: S, origin: RafsiOrigin) -> Self {
        self.with_data(data! { source: source, origin: origin })
    }

    #[requires(true)]
    #[ensures(ret.constraint == constraint)]
    pub fn with_hyphen_constraint(self, constraint: NameHyphenConstraint) -> Self {
        self.with_data(data! { constraint: constraint })
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn permits_candidate_roles(
    text: &str,
    roles: &[RafsiFormKind],
    origin: RafsiOrigin,
) -> bool {
    match ordinary_rafsi_form(text) {
        Some(RafsiFormKind::ApostropheCvv) if origin == RafsiOrigin::Kept => {
            matches!(
                roles,
                [RafsiFormKind::ApostropheCvv]
                    | [RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::BrivlaHead
                    }]
            )
        }
        Some(
            kind @ (RafsiFormKind::Cvc
            | RafsiFormKind::Ccv
            | RafsiFormKind::DiphthongCvv
            | RafsiFormKind::ApostropheCvv),
        ) => roles.iter().all(|role| *role == kind),
        Some(RafsiFormKind::FinalGismu) => {
            origin == RafsiOrigin::Kept
                || roles.iter().all(|role| *role == RafsiFormKind::FinalGismu)
        }
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn offered_roles_preserve_short_rafsi_and_kept_gismu_policy() {
        for (text, kind) in [
            ("sel", RafsiFormKind::Cvc),
            ("cla", RafsiFormKind::Ccv),
            ("bau", RafsiFormKind::DiphthongCvv),
            ("co'a", RafsiFormKind::ApostropheCvv),
        ] {
            for origin in [RafsiOrigin::Offered, RafsiOrigin::Pinned, RafsiOrigin::Kept] {
                assert!(
                    RafsiCandidate::propose(
                        text.to_owned(),
                        vec![kind],
                        (),
                        origin,
                        NameHyphenConstraint::Generated
                    )
                    .is_some()
                );
                assert_eq!(
                    RafsiCandidate::propose(
                        text.to_owned(),
                        vec![RafsiFormKind::Extended {
                            kind: ExtendedRafsiKind::BrivlaHead
                        }],
                        (),
                        origin,
                        NameHyphenConstraint::Generated
                    )
                    .is_some(),
                    kind == RafsiFormKind::ApostropheCvv && origin == RafsiOrigin::Kept
                );
            }
        }
        for origin in [RafsiOrigin::Offered, RafsiOrigin::Pinned, RafsiOrigin::Kept] {
            assert_eq!(
                RafsiCandidate::propose(
                    "klama".to_owned(),
                    vec![RafsiFormKind::Extended {
                        kind: ExtendedRafsiKind::BrivlaHead
                    }],
                    (),
                    origin,
                    NameHyphenConstraint::Generated
                )
                .is_some(),
                origin == RafsiOrigin::Kept
            );
        }
    }
}
