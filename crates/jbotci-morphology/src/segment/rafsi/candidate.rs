//! Offered forms carry policy and source provenance, not recognition evidence.

use super::*;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RafsiOrigin {
    Offered,
    Pinned,
    Kept,
}

/// `S` belongs to the source layer, which knows the dictionary and its entries.
#[invariant(!text.is_empty() && !permitted_roles.is_empty())]
#[expensive_invariant(ordinary_rafsi_form(text).is_none_or(|kind| match kind {
    RafsiFormKind::Cvc | RafsiFormKind::Ccv | RafsiFormKind::DiphthongCvv | RafsiFormKind::ApostropheCvv => permitted_roles.iter().all(|role| *role == kind),
    RafsiFormKind::FinalGismu => *origin == RafsiOrigin::Kept || permitted_roles.iter().all(|role| *role == RafsiFormKind::FinalGismu),
    _ => true,
}))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RafsiCandidate<S> {
    text: String,
    permitted_roles: Vec<RafsiFormKind>,
    source: S,
    origin: RafsiOrigin,
    constraint: NameHyphenConstraint,
}

impl<S> RafsiCandidate<S> {
    /// A short rafsi keeps its ordinary role even when BPFK also recognizes B.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|candidate| !candidate.text.is_empty() && !candidate.permitted_roles.is_empty()))]
    pub fn propose(
        text: String,
        permitted_roles: Vec<RafsiFormKind>,
        source: S,
        origin: RafsiOrigin,
        constraint: NameHyphenConstraint,
    ) -> Option<Self> {
        if text.is_empty() || permitted_roles.is_empty() {
            return None;
        }
        match ordinary_rafsi_form(&text) {
            Some(
                kind @ (RafsiFormKind::Cvc
                | RafsiFormKind::Ccv
                | RafsiFormKind::DiphthongCvv
                | RafsiFormKind::ApostropheCvv),
            ) if permitted_roles.iter().any(|role| *role != kind) => return None,
            Some(RafsiFormKind::FinalGismu)
                if origin != RafsiOrigin::Kept
                    && permitted_roles
                        .iter()
                        .any(|role| *role != RafsiFormKind::FinalGismu) =>
            {
                return None;
            }
            _ => {}
        }
        Some(new!(RafsiCandidate {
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
    #[ensures(ret.constraint == constraint)]
    pub fn with_hyphen_constraint(self, constraint: NameHyphenConstraint) -> Self {
        self.with_data(data! { constraint: constraint })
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
                assert!(
                    RafsiCandidate::propose(
                        text.to_owned(),
                        vec![RafsiFormKind::Extended {
                            kind: ExtendedRafsiKind::BrivlaHead
                        }],
                        (),
                        origin,
                        NameHyphenConstraint::Generated
                    )
                    .is_none()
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
