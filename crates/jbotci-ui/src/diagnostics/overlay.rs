use std::{cell::Cell, num::NonZeroUsize, ops::Range};

use super::*;

/// Event lists at one scalar boundary. A missing head marks an empty list.
#[invariant(true)]
#[derive(Clone, Default)]
struct OverlayBucket {
    starts: Option<NonZeroUsize>,
    ends: Option<NonZeroUsize>,
    carets: Option<NonZeroUsize>,
}

/// Lists share an arena. An event refers to an earlier event, if one exists.
#[invariant(true)]
struct OverlayEvent<T> {
    value: T,
    next: Option<NonZeroUsize>,
}

#[requires(true)]
#[ensures(head.is_some())]
fn prepend_event<T>(events: &mut Vec<OverlayEvent<T>>, head: &mut Option<NonZeroUsize>, value: T) {
    events.push(OverlayEvent { value, next: *head });
    *head = NonZeroUsize::new(events.len());
}

#[requires(head.is_none_or(|head| head.get() <= events.len()))]
#[ensures(true)]
fn bucket_events<T>(
    head: Option<NonZeroUsize>,
    events: &[OverlayEvent<T>],
) -> impl Iterator<Item = &T> {
    std::iter::successors(head, |index| events[index.get() - 1].next)
        .map(|index| &events[index.get() - 1].value)
}

/// Each level marks the nonempty words in the level below it.
#[invariant(*len == 0 || levels.last().is_some_and(|top| top.len() == 1))]
struct ActiveDiagnosticIds {
    len: usize,
    levels: Vec<Vec<Cell<usize>>>,
}

const WORD_BITS: usize = usize::BITS as usize;

impl ActiveDiagnosticIds {
    #[requires(true)]
    #[ensures(ret.len == len)]
    fn new(len: usize) -> Self {
        let mut levels = Vec::new();
        let mut bits = len;
        while bits > 0 {
            let words = bits.div_ceil(WORD_BITS);
            levels.push(vec![Cell::new(0); words]);
            if words == 1 {
                break;
            }
            bits = words;
        }
        new!(ActiveDiagnosticIds { len, levels })
    }

    #[requires(index < self.len)]
    #[ensures(true)]
    fn set(&self, mut index: usize, mut present: bool) {
        for words in &self.levels {
            let word_index = index / WORD_BITS;
            let word = &words[word_index];
            let bit = 1usize << (index % WORD_BITS);
            let old = word.get();
            let new = if present { old | bit } else { old & !bit };
            word.set(new);
            let was_nonempty = old != 0;
            present = new != 0;
            if present == was_nonempty {
                break;
            }
            index = word_index;
        }
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|index| index < self.len))]
    fn first(&self) -> Option<usize> {
        let mut levels = self.levels.iter().rev();
        let mut word = levels.next()?[0].get();
        if word == 0 {
            return None;
        }
        let mut index = word.trailing_zeros() as usize;
        for level in levels {
            word = level[index].get();
            index = index * WORD_BITS + word.trailing_zeros() as usize;
        }
        Some(index)
    }
}

/// The active primary and the optional context prefix of the selected label.
#[invariant(primary.start <= primary.end)]
#[invariant(context.as_ref().is_none_or(|context| context.start <= primary.start && context.end == primary.end))]
struct OverlaySelection {
    primary: Range<usize>,
    context: Option<Range<usize>>,
    mark: DiagnosticOverlayMark,
}

impl OverlaySelection {
    #[requires(true)]
    #[ensures(true)]
    fn new(
        diagnostics: &[Diagnostic],
        char_len: usize,
        target: Option<ActiveDiagnosticTarget>,
    ) -> Option<Self> {
        let (diagnostic_index, context_label, role) = match target? {
            ActiveDiagnosticTarget::Primary { diagnostic_index } => {
                (diagnostic_index, None, DiagnosticOverlayRole::ActivePrimary)
            }
            ActiveDiagnosticTarget::Context {
                diagnostic_index,
                label_index,
            } => (
                diagnostic_index,
                Some(label_index),
                DiagnosticOverlayRole::ActivePrimaryWithContext,
            ),
        };
        let diagnostic = diagnostics.get(diagnostic_index)?;
        let primary = label_span_char_range(diagnostic.primary_label(), char_len);
        let context = context_label
            .and_then(|index| diagnostic.labels.get(index))
            .filter(|label| !label.primary)
            .map(|label| label.span.char_start.min(primary.start)..primary.end);
        Some(new!(OverlaySelection {
            primary,
            context,
            mark: DiagnosticOverlayMark {
                diagnostic_index,
                role
            },
        }))
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|mark| mark.diagnostic_index == self.mark.diagnostic_index))]
    fn mark_at(&self, index: usize) -> Option<DiagnosticOverlayMark> {
        if self.primary.contains(&index) {
            Some(self.mark)
        } else if self
            .context
            .as_ref()
            .is_some_and(|range| range.contains(&index))
        {
            Some(DiagnosticOverlayMark {
                role: DiagnosticOverlayRole::ActiveContextPrefix,
                ..self.mark
            })
        } else {
            None
        }
    }
}

#[requires(true)]
#[ensures(ret.start <= ret.end && ret.end <= char_len)]
fn label_span_char_range(label: &DiagnosticLabel, char_len: usize) -> Range<usize> {
    let start = label.span.char_start.min(char_len);
    start..label.span.char_end.min(char_len).max(start)
}

#[requires(true)]
#[ensures(true)]
fn caret_mark(
    diagnostic_index: usize,
    label: &DiagnosticLabel,
    selection: Option<&OverlaySelection>,
) -> DiagnosticOverlayMark {
    let role = if label.primary {
        selection
            .filter(|selection| selection.mark.diagnostic_index == diagnostic_index)
            .map_or(DiagnosticOverlayRole::Primary, |selection| {
                selection.mark.role
            })
    } else {
        DiagnosticOverlayRole::ActiveContextPrefix
    };
    DiagnosticOverlayMark {
        diagnostic_index,
        role,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn diagnostic_overlay_fragments(
    source: &IndexedSource<'_>,
    diagnostics: &[Diagnostic],
    active_diagnostic: Option<ActiveDiagnosticTarget>,
) -> Vec<DiagnosticOverlayFragment> {
    if diagnostics.is_empty() {
        return Vec::new();
    }
    let char_len = source.scalar_count();
    // The source index already holds a larger table for these boundaries.
    // Check capacity here as well for the host's pointer width.
    let Some(bucket_count) = char_len.checked_add(1) else {
        return Vec::new();
    };
    let mut buckets = Vec::new();
    if buckets.try_reserve_exact(bucket_count).is_err() {
        return Vec::new();
    }
    buckets.resize(bucket_count, OverlayBucket::default());
    let mut coverage = Vec::new();
    let mut carets = Vec::new();
    let selection = OverlaySelection::new(diagnostics, char_len, active_diagnostic);
    // Prepending in reverse order keeps carets in diagnostic and label order.
    for (diagnostic_index, diagnostic) in diagnostics.iter().enumerate().rev() {
        let primary = label_span_char_range(diagnostic.primary_label(), char_len);
        if !primary.is_empty() {
            prepend_event(
                &mut coverage,
                &mut buckets[primary.start].starts,
                diagnostic_index,
            );
            prepend_event(
                &mut coverage,
                &mut buckets[primary.end].ends,
                diagnostic_index,
            );
        }
        for (label_index, label) in diagnostic.labels.iter().enumerate().rev() {
            if !diagnostic_label_is_visible_in_overlay(
                diagnostic_index,
                label_index,
                label,
                active_diagnostic,
            ) {
                continue;
            }
            let range = label_span_char_range(label, char_len);
            if range.is_empty() {
                prepend_event(
                    &mut carets,
                    &mut buckets[range.start].carets,
                    caret_mark(diagnostic_index, label, selection.as_ref()),
                );
            }
        }
    }

    let covered = ActiveDiagnosticIds::new(diagnostics.len());
    let errors = ActiveDiagnosticIds::new(diagnostics.len());
    let mut fragments = Vec::new();
    let mut run_start = 0;
    let mut run_mark = None;
    #[cfg(test)]
    let mut endpoint_visits = 0;
    for (index, bucket) in buckets.iter().enumerate() {
        for (head, present) in [(bucket.ends, false), (bucket.starts, true)] {
            for &id in bucket_events(head, &coverage) {
                #[cfg(test)]
                {
                    endpoint_visits += 1;
                }
                covered.set(id, present);
                if diagnostics[id].severity == DiagnosticSeverity::Error {
                    errors.set(id, present);
                }
            }
        }
        let mark = selection
            .as_ref()
            .and_then(|selection| selection.mark_at(index))
            .or_else(|| {
                errors
                    .first()
                    .or_else(|| covered.first())
                    .map(|diagnostic_index| DiagnosticOverlayMark {
                        diagnostic_index,
                        role: DiagnosticOverlayRole::Primary,
                    })
            });
        if index == char_len || mark != run_mark || bucket.carets.is_some() {
            if run_start < index {
                let start = source.clamp_scalar(ScalarOffset(run_start));
                let end = source.clamp_scalar(ScalarOffset(index));
                fragments.push(new!(DiagnosticOverlayFragment {
                    text: source.text()[start.byte.0..end.byte.0].to_owned(),
                    class_name: diagnostic_overlay_class(run_mark, diagnostics),
                    selection_start: u32::try_from(start.utf16.0).unwrap_or(u32::MAX),
                    diagnostic_index: run_mark.map(|mark| mark.diagnostic_index),
                }));
            }
            run_start = index;
            run_mark = mark;
        }
        if bucket.carets.is_some() {
            let offset = source.clamp_scalar(ScalarOffset(index));
            for mark in bucket_events(bucket.carets, &carets) {
                #[cfg(test)]
                {
                    endpoint_visits += 1;
                }
                fragments.push(new!(DiagnosticOverlayFragment {
                    text: String::new(),
                    class_name: diagnostic_overlay_caret_class(Some(*mark), diagnostics),
                    selection_start: u32::try_from(offset.utf16.0).unwrap_or(u32::MAX),
                    diagnostic_index: Some(mark.diagnostic_index),
                }));
            }
        }
    }
    #[cfg(test)]
    assert_eq!(endpoint_visits, coverage.len() + carets.len());
    mark_active_context_overlay_groups(&mut fragments);
    fragments
}
