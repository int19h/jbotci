//! Keep the closing words that a winning recovery skips (#931).
//!
//! Recovery takes the first repair that parses the whole text. Such a repair can skip a word that
//! still closes a construct from before the error, as the `ku` in `le nu ma ku`. This module looks
//! only at the winner. It moves the end of each skip back to the earliest closing word for which
//! all of these points hold:
//!
//! - A rule that started before the skip can read the word as its terminator, and a complete parse
//!   with the shorter skip puts the word there.
//! - The parse keeps each word that the winner kept, and it has the same errors at the same places.
//! - The word does not close a correct text inside the skip. In `le nu ma gi lo broda ku`, the `ku`
//!   belongs to `lo broda`, although the outer description can also read it.
//!
//! If no word passes, the winner stays as it is.

use std::collections::BTreeSet;

use jbotci_tree::{FieldRef, RecoveryItemState, TreeVisitor};

use super::*;
use crate::TraceOptions;
use generated::generated_model::{
    GeneratedRecoveryParseSession, TextPartRecognizer, recovered, syntax_grammar_closing_site,
};

/// Shorten the skips of `winner`, in the order of its errors. No result means that the parse must
/// stop.
#[requires(winner.directives.len() == committed.len() + 1 && current.error_index == committed.len())]
#[ensures(ret.as_ref().is_none_or(|ret| ret.effective_fail_token_indices == old(winner.effective_fail_token_indices.clone())))]
pub(super) fn keep_closing_words<'tokens>(
    run: &RecoveryRun<'_, 'tokens>,
    committed: &[CommittedRecoveryError],
    current: &RecoveryFailureSearch,
    winner: RecoverySuccessTrial,
    session: &mut GeneratedRecoveryParseSession<'tokens>,
) -> Option<RecoverySuccessTrial> {
    let mut search = ClosingWordSearch {
        run,
        committed,
        current,
        session,
        words: OnceCell::new(),
        recognizer: OnceCell::new(),
        plain_options: OnceCell::new(),
    };
    let mut best = winner;
    let mut best_words = None;
    for error_index in 0..best.directives.len() {
        if let Some((shorter, words)) = search.shorten(&best, &mut best_words, error_index).ok()? {
            best = shorter;
            best_words = Some(words);
        }
    }
    Some(best)
}

/// The parse reached its cancellation or its time limit.
#[invariant(true)]
struct Stopped;

#[invariant(true)]
struct ClosingWordSearch<'search, 'run, 'tokens> {
    run: &'search RecoveryRun<'run, 'tokens>,
    committed: &'search [CommittedRecoveryError],
    current: &'search RecoveryFailureSearch,
    session: &'search mut GeneratedRecoveryParseSession<'tokens>,
    /// The position of each prepared token in the text.
    words: OnceCell<FxHashMap<crate::tree::TokenIdentity, usize>>,
    /// The strict parser for parts of a skip, and its options, which have no syntax trace.
    recognizer: OnceCell<TextPartRecognizer<'tokens>>,
    plain_options: OnceCell<ParseOptions>,
}

impl<'tokens> ClosingWordSearch<'_, '_, 'tokens> {
    /// Find the earliest proven end for the skip of one error.
    #[requires(error_index < winner.directives.len())]
    #[ensures(true)]
    fn shorten(
        &mut self,
        winner: &RecoverySuccessTrial,
        winner_words: &mut Option<RecoveredWords>,
        error_index: usize,
    ) -> Result<Option<(RecoverySuccessTrial, RecoveredWords)>, Stopped> {
        let tokens = self.run.tokens;
        let env = generated_runtime::SyntaxGrammarEnv::from_options(self.run.options);
        let directive = &winner.directives[error_index];
        let skip_start = winner.effective_fail_token_indices[error_index];
        let frame_ranks = self
            .committed
            .get(error_index)
            .map_or(&self.current.failure.frame_ranks, |error| {
                &error.frame_ranks
            });
        'words: for word in skip_start.as_index()..directive.resume_token_index.as_index() {
            let word_location = TokenLocation::at_index(word, tokens.len());
            let owners = select_closing_directives(
                tokens,
                frame_ranks,
                env,
                skip_start,
                word_location,
                error_index,
                &directive.error,
            );
            if owners.is_empty() {
                continue;
            }
            for candidate in shorter_directives(directive, skip_start, word_location, owners) {
                self.check_stop()?;
                let mut directives = winner.directives.clone();
                directives[error_index] = candidate;
                let RecoveryTrialClassification::AcceptedSuccess { trial, .. } = self
                    .run
                    .run_success_trial(self.current, &directives, self.session)
                else {
                    continue;
                };
                self.check_stop()?;
                if trial.directives != directives
                    || trial.effective_fail_token_indices != winner.effective_fail_token_indices
                    || !self.statement_budget_allows(&trial)
                {
                    continue;
                }
                let words = self.recovered_words(&trial);
                let old_words = winner_words.get_or_insert_with(|| self.recovered_words(winner));
                if !words.keeps_closing_word(old_words, word, skip_start.as_index()) {
                    continue;
                }
                if self.closes_correct_text(skip_start.as_index(), word)? {
                    continue 'words;
                }
                return Ok(Some((trial, words)));
            }
        }
        Ok(None)
    }

    #[requires(true)]
    #[ensures(true)]
    fn check_stop(&self) -> Result<(), Stopped> {
        if self.run.stopped() {
            Err(Stopped)
        } else {
            Ok(())
        }
    }

    /// True when the search could have chosen these directives with the limit of errors for each
    /// statement. A shorter skip that replaces a boundary resync can join two statements, and then
    /// the errors of both count together.
    #[requires(trial.directives.len() == self.committed.len() + 1)]
    #[ensures(true)]
    fn statement_budget_allows(&self, trial: &RecoverySuccessTrial) -> bool {
        let limit = self.run.options.recovery_error_policy.per_statement().get();
        let mut errors_in_statement = 1usize;
        for (index, directive) in trial.directives.iter().enumerate() {
            let boundary = directive.kind == RecoveryDirectiveKind::BoundaryResync;
            if !boundary && errors_in_statement >= limit {
                return false;
            }
            let Some(error) = self.committed.get(index) else {
                break;
            };
            let next_location = self
                .committed
                .get(index + 1)
                .map_or(self.current.failure.reported_location, |next| {
                    next.reported_location
                });
            let crossed_boundary = trial
                .completed_recovery_boundaries
                .iter()
                .any(|item| item.start >= error.reported_location && item.end <= next_location);
            errors_in_statement = if boundary || crossed_boundary {
                1
            } else {
                errors_in_statement + 1
            };
        }
        true
    }

    /// True when a correct text that starts inside the skip ends with `word`.
    #[requires(skip_start <= word && word < self.run.tokens.len())]
    #[ensures(true)]
    fn closes_correct_text(&self, skip_start: usize, word: usize) -> Result<bool, Stopped> {
        let options = self.plain_options.get_or_init(|| {
            self.run
                .options
                .clone()
                .with_trace_options(TraceOptions::default())
        });
        let recognizer = self.recognizer.get_or_init(TextPartRecognizer::new);
        for start in skip_start..word {
            let part = start..=word;
            let accepted = recognizer.accepts(
                &self.run.tokens[part.clone()],
                &self.run.parser_tokens[part],
                options,
            );
            // A stop also ends the parse without a result, so look at the stop first.
            self.check_stop()?;
            if accepted {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[requires(true)]
    #[ensures(ret.errors.iter().all(|index| *index < trial.directives.len()))]
    fn recovered_words(&self, trial: &RecoverySuccessTrial) -> RecoveredWords {
        let positions = self.words.get_or_init(|| {
            self.run
                .tokens
                .iter()
                .enumerate()
                .map(|(index, token)| (token.identity(), index))
                .collect()
        });
        let mut visitor = RecoveredWordsVisitor {
            positions,
            open_nodes: Vec::new(),
            closing_field: None,
            read: Vec::new(),
            words: RecoveredWords::default(),
        };
        recovered::TreeNode::visit_in_order(
            trial.parsed.text.clone().into_shared().as_ref(),
            &mut visitor,
        );
        visitor.words
    }
}

/// The directives that end the skip of `directive` at `word`, in the order of their trials: first
/// the same repair with a shorter skip, then each rule that reads the word as its terminator, and
/// last the same rule with a return.
#[requires(skip_start <= word && word < directive.resume_token_index)]
#[ensures(ret.iter().all(|candidate| candidate.resume_token_index == word && candidate.error_index == directive.error_index))]
fn shorter_directives(
    directive: &RecoveryDirective,
    skip_start: TokenLocation,
    word: TokenLocation,
    owners: Vec<RecoveryDirective>,
) -> Vec<RecoveryDirective> {
    let local = directive.kind == RecoveryDirectiveKind::Local;
    let same = (local && directive.fail_token_index <= word).then(|| {
        directive
            .clone()
            .with_data(data! { resume_token_index: word })
    });
    let leave = (local && directive.instance.start < skip_start).then(|| {
        RecoveryDirective::new_shared(
            directive.instance,
            skip_start,
            word,
            ResumeTarget::Return,
            directive.error_index,
            Rc::clone(&directive.error),
        )
    });
    let mut candidates: Vec<RecoveryDirective> = Vec::new();
    for candidate in same.into_iter().chain(owners).chain(leave) {
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    candidates
}

/// A word that fills the closing field of a construct.
#[invariant(*construct_start < *word)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClosedConstruct {
    /// The first word that the construct keeps.
    construct_start: usize,
    word: usize,
}

/// How a recovered tree uses the words of the text.
#[invariant(true)]
#[derive(Debug, Default)]
struct RecoveredWords {
    closed: Vec<ClosedConstruct>,
    skipped: BTreeSet<usize>,
    errors: BTreeSet<usize>,
    /// All the words in the order of the tree, valid and skipped.
    order: Vec<usize>,
}

impl RecoveredWords {
    /// True when this tree is better than `old` because `word` closes a construct that starts
    /// before the skip, and the tree loses nothing for it.
    #[requires(skip_start <= word)]
    #[ensures(ret -> old.skipped.contains(&word) && self.skipped.len() < old.skipped.len())]
    #[expensive_ensures(ret -> self.order == old.order)]
    fn keeps_closing_word(&self, old: &Self, word: usize, skip_start: usize) -> bool {
        self.errors == old.errors
            && old.skipped.contains(&word)
            && !self.skipped.contains(&word)
            && self.skipped.is_subset(&old.skipped)
            && self
                .closed
                .iter()
                .any(|closed| closed.word == word && closed.construct_start < skip_start)
    }
}

#[invariant(true)]
struct RecoveredWordsVisitor<'search> {
    positions: &'search FxHashMap<crate::tree::TokenIdentity, usize>,
    /// For each open node, its constructor and the number of words that came before it. The name
    /// of an enum form is not a constructor with closing fields.
    open_nodes: Vec<(Option<&'static str>, usize)>,
    /// The closing field that the walk entered last, until its first word.
    closing_field: Option<(Cmavo, usize)>,
    /// The valid words so far. A part of a replacement phrase is not a prepared token, and it has
    /// no position.
    read: Vec<Option<usize>>,
    words: RecoveredWords,
}

impl<'tree> TreeVisitor<'tree> for RecoveredWordsVisitor<'_> {
    type Node = recovered::NodeRef<'tree>;
    type Atom = recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(self.open_nodes.len() == old(self.open_nodes.len()) + 1)]
    fn enter_node(&mut self, node: Self::Node) {
        let constructor = (!node.is_variant()).then(|| node.constructor_name());
        self.open_nodes.push((constructor, self.read.len()));
    }

    #[requires(!self.open_nodes.is_empty())]
    #[ensures(self.open_nodes.len() + 1 == old(self.open_nodes.len()))]
    fn exit_node(&mut self, _node: Self::Node) {
        self.open_nodes.pop();
    }

    #[requires(!self.open_nodes.is_empty())]
    #[ensures(true)]
    fn enter_field(&mut self, field: FieldRef) {
        let (constructor, words_before) = self.open_nodes[self.open_nodes.len() - 1];
        let site = constructor
            .zip(field.declared_name())
            .and_then(|(constructor, name)| syntax_grammar_closing_site(constructor, name));
        if let Some(site) = site {
            self.closing_field = Some((site.cmavo, words_before));
        }
    }

    #[requires(true)]
    #[ensures(self.closing_field.is_none())]
    fn exit_field(&mut self, _field: FieldRef) {
        self.closing_field = None;
    }

    #[requires(true)]
    #[ensures(self.closing_field.is_none())]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let recovered::AtomRef::Token(token) = atom;
        let word = self.positions.get(&token.identity()).copied();
        // The terminator comes first in its field, and its free modifiers follow it.
        if let Some((cmavo, words_before)) = self.closing_field.take()
            && token.is_cmavo(cmavo)
            && let Some(word) = word
            && let Some(Some(construct_start)) = self.read.get(words_before)
        {
            self.words.closed.push(new!(ClosedConstruct {
                construct_start: *construct_start,
                word,
            }));
        }
        self.read.push(word);
        self.words.order.extend(word);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(&mut self, item: &'tree crate::tree::SyntaxRecoveryItem) {
        self.words.errors.extend(item.recovery_error_index());
        for token in item.skipped_tokens().unwrap_or_default() {
            let word = self.positions.get(&token.identity()).copied();
            self.words.skipped.extend(word);
            self.words.order.extend(word);
        }
    }
}
