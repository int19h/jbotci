use std::collections::BTreeSet;

use bityzba::{data, new, requires};
use jbotci_diagnostics::{TraceEntryPoint, TraceEventKind, TraceFilterRegistration};

use super::generated::generated_model::{SYNTAX_GRAMMAR_RULES, SyntaxGrammarRecoveryExpr};
use super::tokens::{
    TanruUnitRelationWordCategoriesData, cmavo_trace_label, selmaho_trace_label,
    tanru_unit_relation_word_categories,
};

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn trace_filter_registry() -> Vec<TraceFilterRegistration> {
    let mut names = [
        TraceEventKind::Token,
        TraceEventKind::Save,
        TraceEventKind::Rewind,
    ]
    .into_iter()
    .map(TraceEventKind::name)
    .collect::<BTreeSet<_>>();
    for rule in SYNTAX_GRAMMAR_RULES {
        if let Some(context) = rule.context {
            names.insert(context);
        }
        for field in rule.fields {
            collect_terminal_labels(&field.recovery, &mut names);
        }
    }
    names
        .into_iter()
        .map(|name| {
            new!(TraceFilterRegistration {
                name,
                entry_points: &[TraceEntryPoint::Syntax],
            })
        })
        .collect()
}

// Recovery metadata retains typed terminal arguments through parser wrappers.
// Rule references need no recursion: the outer loop visits every rule once.
#[requires(true)]
#[ensures(true)]
fn collect_terminal_labels(expr: &SyntaxGrammarRecoveryExpr, names: &mut BTreeSet<&'static str>) {
    use SyntaxGrammarRecoveryExpr::*;
    match expr {
        Cmavo(word) => {
            names.insert(cmavo_trace_label(*word));
        }
        Selmaho(class) => {
            names.insert(selmaho_trace_label(*class));
        }
        WordCategory(category) => {
            names.insert(category.trace_label());
        }
        RelationWord => {
            // No `..` here: a new category field must be a compile error
            // until this registry inserts its label.
            let data!(TanruUnitRelationWordCategories {
                selbri_word,
                cmevla,
            }) = tanru_unit_relation_word_categories().into_data();
            names.insert(selbri_word.trace_label());
            names.insert(cmevla.trace_label());
        }
        Opt(inner)
        | Many(inner)
        | Many1(inner)
        | Boxed(inner)
        | Arc(inner)
        | Ignored(inner)
        | Lookahead(inner)
        | Not(inner)
        | WithFreeModifiers { inner, .. } => collect_terminal_labels(inner, names),
        Choice(parts) | Sequence(parts) => {
            for part in *parts {
                collect_terminal_labels(part, names);
            }
        }
        NotNextSelmaho(_) | Rule(_) | Opaque(_) => {}
    }
}
