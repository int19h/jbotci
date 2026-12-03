use crate::{StringEnumMetadata, WordKind};
use TraceEntryPoint::{DisplayMorphology, Morphology, RecoveredMorphology};
use bityzba::{invariant, new, requires};
use jbotci_diagnostics::{TraceEntryPoint, TraceFilterRegistration};

macro_rules! labels {
    ($($variant:ident => ($name:literal, $points:expr)),+ $(,)?) => {
        #[invariant(true)]
        #[invariant(::WordKind => true)]
        #[derive(Clone, Copy)]
        pub(crate) enum MorphologyTraceLabel {
            $($variant,)+
            WordKind { kind: WordKind },
        }
        impl MorphologyTraceLabel {
            const FIXED: &'static [Self] = &[$(Self::$variant,)+];
            #[requires(true)]
            #[ensures(!ret.is_empty())]
            pub(crate) fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                    Self::WordKind { kind } => match kind {
                        // Preserve the existing trace spelling, which differs
                        // from the enum's historical FUIVLA member name.
                        WordKind::Fuhivla => "FUHIVLA",
                        _ => kind.variant_name(),
                    },
                }
            }
            #[requires(true)]
            #[ensures(!ret.is_empty())]
            fn entry_points(self) -> &'static [TraceEntryPoint] {
                match self {
                    $(Self::$variant => $points,)+
                    Self::WordKind { .. } => &[Morphology, RecoveredMorphology, DisplayMorphology],
                }
            }
        }
    };
}

labels! {
    Strict => ("morphology", &[Morphology, RecoveredMorphology]),
    Recovered => ("morphology recovered", &[RecoveredMorphology]),
    Display => ("morphology display", &[DisplayMorphology]),
    Segment => ("segment", &[Morphology, RecoveredMorphology]),
    DisplaySegment => ("display segment", &[DisplayMorphology]),
    Digits => ("digit sequence", &[Morphology, RecoveredMorphology, DisplayMorphology]),
    Replacement => ("replacement quote", &[Morphology, RecoveredMorphology, DisplayMorphology]),
    Lohu => ("LOhU quote", &[Morphology, RecoveredMorphology, DisplayMorphology]),
    Zoi => ("ZOI quote", &[Morphology, RecoveredMorphology, DisplayMorphology]),
    SingleWord => ("single-word quote", &[Morphology, RecoveredMorphology, DisplayMorphology]),
    Zo => ("ZO quote", &[Morphology, RecoveredMorphology, DisplayMorphology]),
    Mahoi => ("MAhOI quote", &[Morphology, RecoveredMorphology, DisplayMorphology]),
    Faho => ("FAhO", &[Morphology, RecoveredMorphology]),
    Bu => ("BU attachment", &[Morphology, RecoveredMorphology]),
    Si => ("SI erasure", &[Morphology, RecoveredMorphology]),
    Sa => ("SA erasure", &[Morphology, RecoveredMorphology]),
    Su => ("SU erasure", &[Morphology, RecoveredMorphology]),
    Zei => ("ZEI lujvo", &[Morphology, RecoveredMorphology]),
    Failure => ("word", &[Morphology, RecoveredMorphology, DisplayMorphology]),
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn registry() -> Vec<TraceFilterRegistration> {
    MorphologyTraceLabel::FIXED
        .iter()
        .copied()
        .chain(
            WordKind::variants()
                .iter()
                .copied()
                .map(|kind| MorphologyTraceLabel::WordKind { kind }),
        )
        .map(|label| {
            new!(TraceFilterRegistration {
                name: label.name(),
                entry_points: label.entry_points(),
            })
        })
        .collect()
}
