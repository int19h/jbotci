//! Projection of a gentufa syntax tree onto plain occurrences and formulas.
//!
//! One walker drives the whole projection. In plain mode it moves a cursor over
//! the occurrence list of the plain projection, one word at a time. At an entry
//! role of §1 it tries a formula: it switches to build mode and walks the same
//! subtree once, reducing every node onto a value stack. A successful candidate
//! records the half-open occurrence range that its words consumed. A failed
//! candidate rewinds the cursor, and the walk descends in plain mode, so clean
//! children can still become formulas. At the end the occurrences move into runs
//! without copies.
//!
//! Embedded prose (a MOhE sumti, or a NIhE or NAhU selbri) is walked in plain
//! mode inside a build, so its own numbers become nested formulas in the same
//! pass. A recovered tree uses the same reductions: a pre-pass marks the entry
//! roles without recovery items, and each largest such subtree converts to the
//! strict model once and runs through this walker.
//!
//! The work stays linear in the occurrences (the review of round 1, B2). Each
//! prose body is walked once: a failed candidate leaves the body's end and its
//! nested formulas for the plain descent, and a successful candidate with prose
//! rebuilds once with the bodies it already walked. A failed candidate records
//! the entry roles that contain its failure, and the plain descent does not try
//! them again. Range checks read prefix sums.

#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, invariant, new, requires, try_new,
};
use jbotci_morphology::{Cmavo, Selmaho, WordLikeData};
use jbotci_syntax::generated_model::{self as model, TreeWalkable as _, recovered};
use jbotci_syntax::{Token, WithIndicatorsData};

use super::letters::*;
use crate::budget::{ByteLimit, RequestOutput};
use crate::mekso::model::{MeksoExprData, MeksoRunData, StandardFunction};
use crate::mekso::{
    CalculusKind, ChainLink, FractionKind, GroupKind, HorizontalOperator, IndexKind,
    MeksoNumberSign, MeksoPrefix, NotationOrigin, WordSpan,
};
use crate::{BracketRenderOptions, BracketSourceFragmentRole, OutputError};

use super::model::literal_part_is_valid;
use super::{MeksoDocument, MeksoExpr, MeksoRun, PlainOccurrence};

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[expensive_ensures(ret.as_ref().is_err() || reconstructs(
    ret.as_ref().expect("checked"),
    &crate::brackets::generated_model_plain_occurrences(
        tree,
        options,
        &crate::budget::OutputBudget::unlimited(),
        &jbotci_interrupt::CancellationToken::never(),
    ).expect("an unlimited plain projection succeeds"),
), "the runs reconstruct plain exactly")]
pub fn project_mekso(
    tree: &model::TextSyntax,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError> {
    // The strict tree holds its own spans. The source is part of the shared
    // signature because the recovered projection needs it for its markers.
    let _ = source;
    let request = RequestOutput::for_text(limit);
    let occurrences = crate::brackets::generated_model_plain_occurrences(
        tree,
        options,
        &request.projection(),
        cancellation,
    )?;
    let formulas = {
        let mut projection = Projection::new(&occurrences, options, cancellation);
        tree.walk_with(&mut projection);
        projection.finish()?
    };
    Ok(assemble(occurrences, formulas))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
#[expensive_ensures(ret.as_ref().is_err() || reconstructs(
    ret.as_ref().expect("checked"),
    &crate::recovered::recovered_plain_occurrences(
        recovered.parse_tree.as_ref(),
        &recovered.errors,
        source,
        options,
        &crate::budget::OutputBudget::unlimited(),
        &jbotci_interrupt::CancellationToken::never(),
    ).expect("an unlimited plain projection succeeds"),
), "the runs reconstruct plain exactly")]
pub fn project_recovered_mekso(
    recovered: &jbotci_syntax::RecoveredSyntaxParse,
    source: &str,
    options: BracketRenderOptions,
    limit: ByteLimit,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<MeksoDocument, OutputError> {
    let request = RequestOutput::for_text(limit);
    let occurrences = crate::recovered::recovered_plain_occurrences(
        recovered.parse_tree.as_ref(),
        &recovered.errors,
        source,
        options,
        &request.projection(),
        cancellation,
    )?;
    let formulas = {
        let mut roles = RecoveredRoles::default();
        recovered::TreeWalkable::walk_with(recovered.parse_tree.as_ref(), &mut roles);
        let mut projection = RecoveredProjection {
            inner: Projection::new(&occurrences, options, cancellation),
            roles: roles.records,
            next_role: 0,
        };
        recovered::TreeWalkable::walk_with(recovered.parse_tree.as_ref(), &mut projection);
        projection.inner.finish()?
    };
    Ok(assemble(occurrences, formulas))
}

/// Whether the runs hold exactly the plain occurrences, in order. Both public
/// projections state this as their reconstruction postcondition.
#[requires(true)]
#[ensures(true)]
fn reconstructs(document: &MeksoDocument, plain: &[PlainOccurrence]) -> bool {
    document
        .runs
        .iter()
        .flat_map(|run| match run.as_data() {
            data!(MeksoRun::Plain { occurrences })
            | data!(MeksoRun::Formula {
                original: occurrences,
                ..
            }) => occurrences.iter(),
        })
        .eq(plain.iter())
}

/// Move the occurrences into runs: each planned formula takes its range, and
/// the words between formulas form one plain run.
#[requires(formulas.windows(2).all(|pair| pair[0].end <= pair[1].start))]
#[requires(formulas.last().is_none_or(|formula| formula.end <= occurrences.len()))]
#[ensures(ret.runs.iter().filter(|run| matches!(run.as_data(), data!(MeksoRun::Formula { .. }))).count() == old(formulas.len()))]
fn assemble(occurrences: Vec<PlainOccurrence>, formulas: Vec<PlannedFormula>) -> MeksoDocument {
    let mut runs = Vec::with_capacity(formulas.len() * 2 + 1);
    let mut occurrences = occurrences.into_iter().enumerate().peekable();
    let mut plain = Vec::new();
    for formula in formulas {
        let data!(PlannedFormula {
            start,
            end,
            expression,
        }) = formula.into_data();
        while let Some((_, occurrence)) = occurrences.next_if(|(index, _)| *index < start) {
            plain.push(occurrence);
        }
        if !plain.is_empty() {
            runs.push(new!(MeksoRun::Plain {
                occurrences: std::mem::take(&mut plain),
            }));
        }
        let original = occurrences
            .by_ref()
            .take(end - start)
            .map(|(_, occurrence)| occurrence)
            .collect();
        runs.push(new!(MeksoRun::Formula {
            original,
            expression,
        }));
    }
    plain.extend(occurrences.map(|(_, occurrence)| occurrence));
    if !plain.is_empty() {
        runs.push(new!(MeksoRun::Plain { occurrences: plain }));
    }
    new!(MeksoDocument { runs })
}

/// Whether compact notation can hold the occurrence: words of the source on
/// one line that a literal can show (§4). A supplied terminator, a recovery
/// marker or a hard break keeps the source order. TeX `\text{...}` and MathML
/// `mtext` cannot carry a backslash, a caret or a tilde. TeX text mode reads a
/// backtick as an opening quote mark, and a backtick would end GitHub's inline
/// math form early. Only a word that a formula keeps as a literal can hold
/// such text, so a check per occurrence equals a check per literal.
#[requires(true)]
#[ensures(ret -> occurrence.leaves.iter().all(|leaf| leaf.role == BracketSourceFragmentRole::Normal))]
fn notation_safe(occurrence: &PlainOccurrence) -> bool {
    occurrence.leaves.iter().all(|leaf| {
        leaf.role == BracketSourceFragmentRole::Normal
            && literal_part_is_valid(&leaf.text)
            && !leaf.text.contains(['\\', '^', '~', '`'])
    })
}

/// A supplied terminator: every leaf of the occurrence is elided.
#[requires(true)]
#[ensures(ret == occurrence.leaves.iter().all(|leaf| leaf.role == BracketSourceFragmentRole::Elided))]
fn is_supplied(occurrence: &PlainOccurrence) -> bool {
    occurrence
        .leaves
        .iter()
        .all(|leaf| leaf.role == BracketSourceFragmentRole::Elided)
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Plain words. Entry roles try a formula.
    Plain,
    /// A formula candidate. Every reduced node pushes exactly one value.
    Build,
}

/// A formula over the half-open occurrence range `start..end`.
#[invariant(start < end, "a formula holds at least one word")]
#[invariant(expression.words().is_some_and(|words| words.start == *start && words.end == *end),
    "the expression stands for exactly the words of the formula")]
#[derive(Debug)]
struct PlannedFormula {
    start: usize,
    end: usize,
    expression: MeksoExpr,
}

/// The kind of a reduced operator (§2.2).
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OperatorKind {
    Add,
    Subtract,
    Multiply,
    Divide,
    Ratio,
    /// `te'a`: a power.
    Power,
    /// `fe'a`: a root. Binary with an index, unary as a square root.
    Root,
    /// `ju'u`: a numeral base.
    RadixBase,
    /// `va'a`: a negation when it has one operand.
    Negate,
    Logarithm,
    Factorial,
    AbsoluteValue,
    Sum,
    Integral,
    Derivative,
    /// `ma'o` with a simple letter name, such as `ma'o fy`. It shows as a
    /// named group, except as the head of a bare call, where the letter names
    /// the function (§2.2).
    LetterFunction,
    /// Any other operator, shown by its words.
    Named,
}

impl OperatorKind {
    #[requires(true)]
    #[ensures(true)]
    fn of_token(token: &Token) -> Self {
        match token.cmavo() {
            Some(Cmavo::Suhi) => Self::Add,
            Some(Cmavo::Vuhu) => Self::Subtract,
            Some(Cmavo::Pihi) => Self::Multiply,
            Some(Cmavo::Fehi) => Self::Divide,
            Some(Cmavo::Pahi) => Self::Ratio,
            Some(Cmavo::Teha) => Self::Power,
            Some(Cmavo::Feha) => Self::Root,
            Some(Cmavo::Juhu) => Self::RadixBase,
            Some(Cmavo::Sihi) => Self::Sum,
            Some(Cmavo::Riho) => Self::Integral,
            Some(Cmavo::Saho) => Self::Derivative,
            Some(Cmavo::Vaha) => Self::Negate,
            Some(Cmavo::Deho) => Self::Logarithm,
            Some(Cmavo::Neho) => Self::Factorial,
            Some(Cmavo::Cuha) => Self::AbsoluteValue,
            _ => Self::Named,
        }
    }

    /// The symbol of an operator without its arguments in the same display
    /// node (§2.2).
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Add | Self::Subtract | Self::Multiply | Self::Divide | Self::Ratio))]
    fn standalone_symbol(self) -> Option<&'static str> {
        match self {
            Self::Add => Some("+"),
            Self::Subtract => Some("−"),
            Self::Multiply => Some("×"),
            Self::Divide => Some("÷"),
            Self::Ratio => Some("∶"),
            Self::Power
            | Self::Root
            | Self::RadixBase
            | Self::Sum
            | Self::Integral
            | Self::Derivative
            | Self::Negate
            | Self::Logarithm
            | Self::Factorial
            | Self::AbsoluteValue
            | Self::LetterFunction
            | Self::Named => None,
        }
    }
}

/// A reduced operator: its kind, and its words as plain shows them. A letter
/// function shows as the named group of its MAhO around the letter name.
#[invariant(word.words() == Some(*words))]
#[invariant(*kind != OperatorKind::LetterFunction || matches!(word.as_data(),
    data!(MeksoExpr::NamedGroup { body, .. }) if matches!(body.as_data(), data!(MeksoExpr::Identifier { .. }))),
    "a letter function holds its letter name")]
#[derive(Debug)]
struct SpannedOperator {
    kind: OperatorKind,
    word: MeksoExpr,
    words: WordSpan,
}

impl SpannedOperator {
    /// The notation for the operator on its own: its symbol, or its words.
    #[requires(true)]
    #[ensures(ret.words() == Some(old(self.words)))]
    fn into_display(self) -> MeksoExpr {
        let data!(SpannedOperator { kind, word, words }) = self.into_data();
        match kind.standalone_symbol() {
            Some(symbol) => operator_symbol(symbol, words),
            None => word,
        }
    }

    /// The head of a bare forethought call with `arity` arguments. Only
    /// `su'i`, `vu'u`, `pi'i` and `fe'i` with at least two arguments show a
    /// symbol, and only a MAhO letter function consumes its introducer: the
    /// letter names the function and stands for the whole MAhO interval.
    /// Every other head keeps its words (§2.2).
    #[requires(arity > 0)]
    #[ensures(ret.words() == Some(old(self.words)))]
    fn into_call_head(self, arity: usize) -> MeksoExpr {
        let data!(SpannedOperator { kind, word, words }) = self.into_data();
        match kind {
            OperatorKind::Add
            | OperatorKind::Subtract
            | OperatorKind::Multiply
            | OperatorKind::Divide
                if arity >= 2 =>
            {
                operator_symbol(
                    kind.standalone_symbol().expect("an arithmetic symbol"),
                    words,
                )
            }
            OperatorKind::LetterFunction
                if matches!(word.as_data(), data!(MeksoExpr::NamedGroup { body, .. })
                    if matches!(body.as_data(), data!(MeksoExpr::Identifier { name, .. })
                        if matches!(ReservedNotation::for_text(&name.text()), Some(ReservedNotation::Differential | ReservedNotation::Derivative)))) =>
            {
                let data!(MeksoExpr::NamedGroup {
                    introducer,
                    body,
                    words
                }) = word.into_data()
                else {
                    unreachable!()
                };
                let data!(MeksoExpr::Identifier {
                    name,
                    words: name_words,
                    ..
                }) = body.into_data()
                else {
                    unreachable!()
                };
                new!(MeksoExpr::NamedGroup {
                    introducer,
                    body: Box::new(new!(MeksoExpr::Literal {
                        parts: vec![name.spelling.join(" ")],
                        words: name_words
                    })),
                    words,
                })
            }
            OperatorKind::LetterFunction
                if matches!(word.as_data(), data!(MeksoExpr::NamedGroup { body, .. })
                    if matches!(body.as_data(), data!(MeksoExpr::Identifier { name, .. })
                        if matches!(ReservedNotation::for_text(&name.text()), Some(ReservedNotation::Logarithm | ReservedNotation::Differential | ReservedNotation::Derivative)))) =>
            {
                word
            }
            OperatorKind::LetterFunction => match word.into_data() {
                data!(MeksoExpr::NamedGroup { body, .. }) => body.with_words(words),
                _ => unreachable!("the invariant gives a named group"),
            },
            _ => word,
        }
    }
}

/// A reduced child on the build stack.
#[invariant(::Expr(_) => true, "any reduced formula")]
#[invariant(::Null(_) => true, "the display of a null argument")]
#[invariant(::Operator(_) => true, "any reduced operator")]
#[invariant(::Prose(_) => true, "any prose row")]
#[invariant(::Index(_) => true, "any reduced XI argument")]
#[derive(Debug)]
enum Value {
    Expr(MeksoExpr),
    /// Only a standalone tu'o, possibly enclosed by written groups.
    /// Applying an operator makes a new expression with its own value.
    Null(MeksoExpr),
    Operator(SpannedOperator),
    /// Embedded prose: words and nested formulas of a MOhE sumti or a NIhE or
    /// NAhU selbri.
    Prose(MeksoExpr),
    /// The argument of one XI that the grammar attaches to a number or letter
    /// base. Only the reduction of that base reads it (§2.1, §4).
    Index((MeksoExpr, usize)),
}

/// The values that the children of one node pushed, in source order.
#[invariant(true)]
struct Children {
    values: std::vec::IntoIter<Value>,
}

impl Children {
    #[requires(true)]
    #[ensures(ret -> !self.values.as_slice().is_empty())]
    fn starts_with_null(&self) -> bool {
        matches!(self.values.as_slice().first(), Some(Value::Null(_)))
    }

    #[requires(true)]
    #[ensures(true)]
    fn expr(&mut self) -> Option<MeksoExpr> {
        match self.values.next()? {
            Value::Expr(expression) | Value::Null(expression) => Some(expression),
            Value::Operator(_) | Value::Prose(_) | Value::Index(_) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn operator(&mut self) -> Option<SpannedOperator> {
        match self.values.next()? {
            Value::Operator(operator) => Some(operator),
            Value::Expr(_) | Value::Null(_) | Value::Prose(_) | Value::Index(_) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prose(&mut self) -> Option<MeksoExpr> {
        match self.values.next()? {
            Value::Prose(prose) => Some(prose),
            Value::Expr(_) | Value::Null(_) | Value::Operator(_) | Value::Index(_) => None,
        }
    }
}

/// Where a node starts: the values on the build stack and the cursor before
/// its walk.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct Frame {
    base: usize,
    start: usize,
}

/// An entry role of §1: a node kind at which the plain walk tries a formula.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryRole {
    Bridi,
    PlainBridi,
    Mekso,
    NumberWords,
    LetterString,
    NumberOrLetterWords,
    PaRunQuantifier,
    NumberMekso,
    LerfuStringMekso,
    LerfuStringSumti,
    MeksoQuantifier,
    ExpMeksoQuantifier,
    ParenthesizedMeksoOperand,
    AtomicMeksoOperator,
    ExpMex2,
}

/// One entry-role node, named by its role and its first word. Two nodes of
/// one role that start at the same word are nested, so the plain walk meets
/// them in a fixed order.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RoleVisit {
    role: EntryRole,
    first: Option<usize>,
}

/// The outcome of one formula attempt in plain mode.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attempt {
    /// The subtree became a formula, or the projection stopped.
    Done,
    /// The candidate failed at a construct without a reduction.
    Failed,
    /// The candidate failed by interleaving: compact notation would swallow
    /// or move a word that plain shows (§4).
    Interleaved,
}

impl Attempt {
    #[requires(true)]
    #[ensures(ret == if interleaved { Attempt::Interleaved } else { Attempt::Failed })]
    fn failed(interleaved: bool) -> Self {
        if interleaved {
            Self::Interleaved
        } else {
            Self::Failed
        }
    }
}

/// The walker state. Its fields change on every event, so its consistency is
/// stated on the methods that change it.
#[invariant(true)]
struct Projection<'o> {
    occurrences: &'o [PlainOccurrence],
    /// Token selected by the enclosing simple identity bridi.
    identity_token: Option<*const Token>,
    /// Whether the enclosing sentence or connection supplies places.
    shared_places: bool,
    /// `next_words[index]` is the first occurrence at or after `index` that
    /// is not a supplied terminator, or the occurrence count.
    next_words: Vec<usize>,
    /// `unsafe_before[index]` counts the occurrences before `index` that
    /// compact notation cannot hold (see `notation_safe`).
    unsafe_before: Vec<usize>,
    /// The next unconsumed occurrence.
    cursor: usize,
    /// Accepted formulas by start occurrence. Prose that a failed candidate
    /// walked keeps its nested formulas here for the plain descent. A
    /// successful candidate takes back the ones inside its prose.
    formulas: std::collections::BTreeMap<usize, PlannedFormula>,
    /// Prose bodies that a candidate walked and no later walk consumed yet:
    /// first word to end cursor.
    prose_frames: std::collections::BTreeMap<usize, usize>,
    options: BracketRenderOptions,
    cancellation: jbotci_interrupt::CancellationToken,
    error: Option<OutputError>,
    mode: Mode,
    values: Vec<Value>,
    inside_letters: bool,
    /// The current candidate cannot become one formula.
    failed: bool,
    /// The first failure of the current candidate was interleaving: compact
    /// notation would swallow or move a word that plain shows (§4).
    interleaved: bool,
    /// The build reads prose bodies from `prose_frames` instead of walking
    /// them: the second build of a successful candidate.
    reuse_prose: bool,
    /// Prose bodies that the current build stood in for without words.
    prose_placeholders: usize,
    /// Entry roles that the current build entered and did not leave yet.
    open: Vec<RoleVisit>,
    /// The first entry of `open` below the root of the current candidate.
    scope: usize,
    /// The open entry roles at the failure of the current candidate. Each one
    /// contains the failure, so its own candidate fails too.
    failed_chain: Vec<RoleVisit>,
    /// Entry roles that a failed candidate proved to fail, deepest first, so
    /// the next one in pre-order is last. The plain descent skips them.
    doomed: Vec<RoleVisit>,
    /// Plain-mode depth inside a mekso whose compact form failed. A letter
    /// string there is mathematical.
    math_depth: usize,
    /// Plain-mode depth inside a chain that keeps its operator words (§4).
    operator_words: usize,
    /// Plain-mode depth inside an expression that renders in source order:
    /// one whose compact form failed by interleaving (§4). Show elided puts
    /// every expression in source order. There only number and letter words
    /// and simple operator symbols become formulas, so every structural word
    /// and marker stays where plain shows it.
    source_order: usize,
    /// Plain-mode depth inside a subtree that an `InterleavingScan` found
    /// free of interleaving. A failed candidate inside it needs no scan of
    /// its own, so each word is scanned at most once.
    scanned: usize,
    /// The modifiers that the bases of the current build attach.
    attachments: Attachments,
    /// Visited tokens and leftover skip records, for the work tests.
    #[cfg(test)]
    work: Work,
}

/// What a projection did, for the tests that bound its cost.
#[cfg(test)]
#[invariant(true)]
#[derive(Debug, Default, Clone, Copy)]
struct Work {
    /// Token visits by every walk, the shape walks included.
    tokens: usize,
    /// Skip records that no plain walk consumed.
    stale_doomed: usize,
}

impl<'o> Projection<'o> {
    #[requires(true)]
    #[ensures(ret.cursor == 0 && ret.formulas.is_empty() && ret.mode == Mode::Plain && ret.values.is_empty())]
    #[ensures(ret.next_words.len() == occurrences.len() + 1 && ret.unsafe_before.len() == occurrences.len() + 1)]
    fn new(
        occurrences: &'o [PlainOccurrence],
        options: BracketRenderOptions,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Self {
        let mut next_words = vec![occurrences.len(); occurrences.len() + 1];
        for index in (0..occurrences.len()).rev() {
            next_words[index] = if is_supplied(&occurrences[index]) {
                next_words[index + 1]
            } else {
                index
            };
        }
        let mut unsafe_before = Vec::with_capacity(occurrences.len() + 1);
        unsafe_before.push(0);
        for occurrence in occurrences {
            let count = unsafe_before.last().copied().unwrap_or(0);
            unsafe_before.push(count + usize::from(!notation_safe(occurrence)));
        }
        Self {
            occurrences,
            identity_token: None,
            shared_places: false,
            next_words,
            unsafe_before,
            cursor: 0,
            formulas: std::collections::BTreeMap::new(),
            prose_frames: std::collections::BTreeMap::new(),
            options,
            cancellation: cancellation.clone(),
            error: None,
            mode: Mode::Plain,
            values: Vec::new(),
            inside_letters: false,
            failed: false,
            interleaved: false,
            reuse_prose: false,
            prose_placeholders: 0,
            open: Vec::new(),
            scope: 0,
            failed_chain: Vec::new(),
            doomed: Vec::new(),
            math_depth: 0,
            operator_words: 0,
            source_order: 0,
            scanned: 0,
            attachments: Attachments::default(),
            #[cfg(test)]
            work: Work::default(),
        }
    }

    /// The planned formulas, after the walk consumed every occurrence.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(ret.as_ref().is_ok_and(|formulas| formulas.windows(2).all(|pair| pair[0].end <= pair[1].start)) || ret.is_err())]
    fn finish(mut self) -> Result<Vec<PlannedFormula>, OutputError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        // A walk that the flag stopped planned only part of the text.
        if self.cancellation.is_cancelled_exit() {
            return Err(OutputError::Interrupted);
        }
        // Supplied terminators after the last word close the text.
        self.cursor = self.next_words[self.cursor];
        if self.cursor != self.occurrences.len() {
            return Err(OutputError::Render(
                "mekso projection did not consume every plain occurrence".to_owned(),
            ));
        }
        Ok(self.formulas.into_values().collect())
    }

    /// The next occurrence that is not a supplied terminator.
    #[requires(self.cursor <= self.occurrences.len())]
    #[ensures(ret.is_none_or(|index| index >= self.cursor && index < self.occurrences.len() && !is_supplied(&self.occurrences[index])))]
    fn next_word(&self) -> Option<usize> {
        let index = self.next_words[self.cursor];
        (index < self.occurrences.len()).then_some(index)
    }

    /// Whether supplied terminators wait before the next word.
    #[requires(self.cursor <= self.occurrences.len())]
    #[ensures(ret == self.occurrences.get(self.cursor).is_some_and(is_supplied))]
    fn has_pending_supplied(&self) -> bool {
        self.occurrences.get(self.cursor).is_some_and(is_supplied)
    }

    /// Whether compact notation can hold every occurrence of `start..end`.
    #[requires(start <= end && end <= self.occurrences.len())]
    #[ensures(ret == (self.unsafe_before[end] == self.unsafe_before[start]))]
    fn range_is_safe(&self, start: usize, end: usize) -> bool {
        self.unsafe_before[end] == self.unsafe_before[start]
    }

    /// Whether the current expression renders in source order (§4).
    #[requires(true)]
    #[ensures(ret == (self.options.show_elided || self.source_order > 0))]
    fn in_source_order(&self) -> bool {
        self.options.show_elided || self.source_order > 0
    }

    /// Consume one word, with the supplied terminators before it.
    #[requires(true)]
    #[ensures(self.error.is_some() || self.cursor > old(self.cursor))]
    fn advance(&mut self) {
        match self.next_word() {
            Some(index) => self.cursor = index + 1,
            None => {
                self.error = Some(OutputError::Render(
                    "mekso projection consumed too many plain occurrences".to_owned(),
                ));
            }
        }
    }

    /// Consume the occurrence of one token of a formula candidate.
    #[requires(self.mode == Mode::Build)]
    #[ensures(self.error.is_some() || self.cursor > old(self.cursor))]
    #[ensures(!self.failed -> self.cursor == old(self.cursor) + 1)]
    fn advance_token(&mut self, token: &Token) {
        // Compact notation cannot hold an attached indicator or emphasis, a
        // supplied terminator, or a word that it cannot write (§4). Failing
        // here instead of at the end of the candidate keeps tokens and
        // occurrences one to one while a candidate builds, so the occurrence
        // of a token is the cursor before it.
        let word = self.next_word();
        let writable = word.is_some_and(|index| self.range_is_safe(index, index + 1));
        if !writable
            || !matches!(
                token.as_indicators().as_data(),
                WithIndicatorsData::Plain(_)
            )
        {
            self.fail_interleaved(None);
        } else if self.has_pending_supplied() {
            // The supplied terminators lie before the token, so a node that
            // starts at the token does not hold them.
            self.fail_interleaved(word);
        }
        self.advance();
    }

    #[requires(true)]
    #[ensures(ret == (self.mode == Mode::Build && (self.failed || self.error.is_some())))]
    fn abandoned(&self) -> bool {
        self.mode == Mode::Build && (self.failed || self.error.is_some())
    }

    #[requires(true)]
    #[ensures(ret == (self.mode == Mode::Build && !self.failed && self.error.is_none()))]
    fn building(&self) -> bool {
        self.mode == Mode::Build && !self.failed && self.error.is_none()
    }

    /// Fail the current candidate: a construct without a reduction here.
    /// Every entry role that is open below its root contains the failure.
    #[requires(true)]
    #[ensures(self.failed)]
    fn fail(&mut self) {
        self.fail_with_gap(None, false);
    }

    /// Fail the current candidate by interleaving: a word that compact
    /// notation cannot hold, an indicator, a free modifier other than XI or
    /// a supplied marker. With `gap`, the failure is supplied terminators
    /// before that word.
    #[requires(true)]
    #[ensures(self.failed)]
    fn fail_interleaved(&mut self, gap: Option<usize>) {
        self.fail_with_gap(gap, true);
    }

    /// Fail the current candidate. With `gap`, the failure is supplied
    /// terminators before that word: an open entry role that starts at `gap`
    /// does not hold them, so its own candidate can still succeed. The first
    /// failure decides whether the candidate failed by interleaving.
    #[requires(true)]
    #[ensures(self.failed)]
    #[ensures(old(self.failed) -> self.failed_chain.len() == old(self.failed_chain.len()) && self.interleaved == old(self.interleaved))]
    fn fail_with_gap(&mut self, gap: Option<usize>, interleaved: bool) {
        if self.failed {
            return;
        }
        self.failed = true;
        self.interleaved = interleaved;
        if self.mode == Mode::Build {
            let open = self.open.get(self.scope..).unwrap_or_default();
            self.failed_chain.clear();
            self.failed_chain.extend(
                open.iter()
                    .filter(|visit| gap.is_none() || visit.first != gap)
                    .copied(),
            );
        }
    }

    /// The build stack and the cursor before a node.
    #[requires(true)]
    #[ensures(ret.base == self.values.len() && ret.start == self.cursor)]
    fn frame(&self) -> Frame {
        Frame {
            base: self.values.len(),
            start: self.cursor,
        }
    }

    /// The words that the node of `frame` consumed. A node without a word
    /// cannot become notation, so the candidate fails.
    #[requires(frame.start <= self.cursor)]
    #[ensures(ret.is_some_and(|words| words.start == frame.start && words.end == self.cursor) || self.failed)]
    fn frame_words(&mut self, frame: Frame) -> Option<WordSpan> {
        let words = try_new!(WordSpan {
            start: frame.start,
            end: self.cursor,
        })
        .ok();
        if words.is_none() {
            self.fail();
        }
        words
    }

    /// One literal that shows the words of `start..end` as plain shows them.
    /// A failed literal fails the candidate.
    #[requires(end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn literal(&mut self, start: usize, end: usize) -> Option<MeksoExpr> {
        let literal = occurrence_literal(self.occurrences, start, end);
        if literal.is_none() {
            self.fail();
        }
        literal
    }

    /// One literal per word of `start..end`, separated by spaces, as a row
    /// when there is more than one word.
    #[requires(end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn word_literals(&mut self, start: usize, end: usize) -> Option<MeksoExpr> {
        if start >= end {
            self.fail();
            return None;
        }
        let mut items = Vec::with_capacity(2 * (end - start) - 1);
        for index in start..end {
            if index > start {
                items.push(new!(MeksoExpr::Space));
            }
            items.push(self.literal(index, index + 1)?);
        }
        Some(row(items))
    }

    /// The words that a reduced child stands for. A child without words
    /// cannot take part in notation, so the candidate fails.
    #[requires(true)]
    #[ensures(ret.is_some() || self.failed)]
    fn words_of(&mut self, expression: &MeksoExpr) -> Option<WordSpan> {
        let words = expression.words();
        if words.is_none() {
            self.fail();
        }
        words
    }

    /// The words between two connected operands or operators: the connective
    /// with any tense, then `bo`, which stands right before the right child,
    /// because a candidate holds no free modifier.
    #[requires(left.end < right.start && right.end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn bound_connective(
        &mut self,
        left: WordSpan,
        right: WordSpan,
    ) -> Option<(MeksoExpr, MeksoExpr)> {
        let bo = right.start - 1;
        Some((self.literal(left.end, bo)?, self.literal(bo, right.start)?))
    }

    /// The words of a forethought connection of two children inside
    /// `words`: the first connective before the left child, and the `gi`
    /// words between the two.
    #[requires(words.contains(left) && words.contains(right) && left.end <= right.start && words.end <= self.cursor)]
    #[ensures(ret.is_some() || self.failed)]
    fn forethought_words(
        &mut self,
        words: WordSpan,
        left: WordSpan,
        right: WordSpan,
    ) -> Option<(MeksoExpr, MeksoExpr)> {
        Some((
            self.literal(words.start, left.start)?,
            self.literal(left.end, right.start)?,
        ))
    }

    /// Push the result of the node of `frame`, which stands for all the words
    /// that the node consumed, including delimiters that it absorbs.
    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_reduced(&mut self, words: WordSpan, expression: MeksoExpr) {
        self.push_expr(expression.with_words(words));
    }

    /// Push an operator whose notation the node of `frame` decided.
    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_named_operator(&mut self, words: WordSpan, display: MeksoExpr) {
        let display = display.with_words(words);
        self.push(Value::Operator(new!(SpannedOperator {
            kind: OperatorKind::Named,
            word: display,
            words,
        })));
    }

    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push(&mut self, value: Value) {
        self.values.push(value);
    }

    #[requires(self.building())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_expr(&mut self, expression: MeksoExpr) {
        self.push(Value::Expr(expression));
    }

    #[requires(self.building() && expression.words().is_some())]
    #[ensures(self.values.len() == old(self.values.len()) + 1)]
    fn push_operand(&mut self, expression: MeksoExpr, null_place: bool) {
        self.push(if null_place {
            Value::Null(expression)
        } else {
            Value::Expr(expression)
        });
    }

    /// Take the values that the children of a node pushed. Any other count
    /// means that the subtree holds a construct without a reduction here, for
    /// example a number inside a tense of a connective, so the candidate fails.
    #[requires(base <= self.values.len())]
    #[ensures(self.values.len() == base)]
    #[ensures(ret.is_some() == (old(self.values.len()) == base + count))]
    #[ensures(ret.is_none() -> self.failed)]
    fn children(&mut self, base: usize, count: usize) -> Option<Children> {
        if self.values.len() != base + count {
            self.values.truncate(base);
            self.fail();
            return None;
        }
        Some(Children {
            values: self.values.split_off(base).into_iter(),
        })
    }

    /// All the values that the children of a node pushed.
    #[requires(base <= self.values.len())]
    #[ensures(self.values.len() == base)]
    fn all_children(&mut self, base: usize) -> Children {
        Children {
            values: self.values.split_off(base).into_iter(),
        }
    }

    /// Plain-mode descent into a sumti or selbri. Prose inside a failed mekso,
    /// such as a MOhE sumti, starts outside every mekso again: its letters are
    /// words, and its chains do not inherit the outer operator words.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.math_depth == old(self.math_depth) && self.operator_words == old(self.operator_words) && self.source_order == old(self.source_order) && self.scanned == old(self.scanned))]
    fn outside_math(&mut self, descend: impl FnOnce(&mut Self)) {
        let saved = (
            self.math_depth,
            self.operator_words,
            self.source_order,
            self.scanned,
        );
        self.math_depth = 0;
        self.operator_words = 0;
        self.source_order = 0;
        self.scanned = 0;
        descend(self);
        (
            self.math_depth,
            self.operator_words,
            self.source_order,
            self.scanned,
        ) = saved;
    }

    /// Plain-mode descent below an entry role whose compact form failed.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.math_depth == old(self.math_depth) && self.operator_words == old(self.operator_words))]
    fn descend_math(&mut self, retain_operator_words: bool, descend: impl FnOnce(&mut Self)) {
        self.math_depth += 1;
        if retain_operator_words {
            self.operator_words += 1;
        }
        descend(self);
        if retain_operator_words {
            self.operator_words -= 1;
        }
        self.math_depth -= 1;
    }

    /// Plain-mode visit of an entry role. A skip record of a failed candidate
    /// for this node, or a context that does not allow a formula here, sends
    /// the walk straight to `descend`. Otherwise the node tries one formula,
    /// and `descend` runs when it fails.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.mode == Mode::Plain && self.values.len() == old(self.values.len()))]
    fn visit_role<T>(
        &mut self,
        role: EntryRole,
        allowed: bool,
        node: &T,
        descend: impl FnOnce(&mut Self),
    ) where
        T: for<'tree> model::TreeWalkable<'tree>,
    {
        let visit = RoleVisit {
            role,
            first: self.next_word(),
        };
        let doomed = self.doomed.last() == Some(&visit);
        if doomed {
            self.doomed.pop();
        }
        let mark = self.doomed.len();
        let attempt = if !doomed && allowed {
            self.try_formula(node)
        } else {
            Attempt::Failed
        };
        // A candidate that failed without interleaving stopped at its first
        // failure. Interleaving after that point still puts the expression in
        // source order (§4). One scan decides it for the whole subtree: the
        // descent of a clean subtree scans nothing again. Source order needs
        // no scan, and a doomed or disallowed node lies inside a decided
        // descent or holds no expression of its own.
        let scan = attempt == Attempt::Failed
            && !doomed
            && allowed
            && !self.in_source_order()
            && self.scanned == 0;
        let interleaved = match attempt {
            Attempt::Done => return,
            Attempt::Interleaved => true,
            Attempt::Failed if scan => {
                let found = InterleavingScan::of(node);
                #[cfg(test)]
                {
                    self.work.tokens += found.tokens;
                }
                found.found
            }
            Attempt::Failed => false,
        };
        // After interleaving, the expression renders in source order down to
        // its operands. A doomed node lies inside the descent of the failed
        // candidate that named it, which already decided this.
        if interleaved {
            self.source_order += 1;
            descend(self);
            self.source_order -= 1;
        } else if scan {
            self.scanned += 1;
            descend(self);
            self.scanned -= 1;
        } else {
            descend(self);
        }
        // The descent consumes every skip record of this node's failure, in
        // pre-order. A record left over names no later node, so it goes.
        if self.doomed.len() > mark {
            #[cfg(test)]
            {
                self.work.stale_doomed += self.doomed.len() - mark;
            }
            self.doomed.truncate(mark);
        }
    }

    /// Build-mode walk of an entry role: the role stays open while `build`
    /// walks and reduces the node.
    #[requires(self.mode == Mode::Build)]
    #[ensures(self.open.len() == old(self.open.len()))]
    fn in_role(&mut self, role: EntryRole, build: impl FnOnce(&mut Self)) {
        let first = self.next_word();
        self.open.push(RoleVisit { role, first });
        build(self);
        self.open.pop();
    }

    /// Try to replace the subtree at `node` with one formula. The subtree
    /// needs no further descent when it became a formula, or when the
    /// projection stopped with an error.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.mode == Mode::Plain && self.values.len() == old(self.values.len()))]
    #[ensures(self.failed_chain.is_empty())]
    #[ensures(ret != Attempt::Done -> self.cursor == old(self.cursor) || old(self.next_word()) == Some(self.cursor))]
    fn try_formula<T>(&mut self, node: &T) -> Attempt
    where
        T: for<'tree> model::TreeWalkable<'tree>,
    {
        if self.error.is_some() {
            return Attempt::Done;
        }
        if self.cancellation.is_cancelled() {
            self.error = Some(OutputError::Interrupted);
            return Attempt::Done;
        }
        let Some(start) = self.next_word() else {
            return Attempt::Failed;
        };
        let (built, placeholders, interleaved) = self.build_candidate(node, start, false);
        let chain = std::mem::take(&mut self.failed_chain);
        if self.error.is_some() {
            return Attempt::Done;
        }
        let end = self.cursor;
        // A range with a word that compact notation cannot hold, such as a
        // supplied marker or styled prose, fails by interleaving.
        let safe = self.range_is_safe(start, end);
        let Some(mut expression) = built.filter(|_| safe) else {
            self.cursor = start;
            // The plain descent meets the open roles in this order.
            self.doomed.extend(chain.into_iter().rev());
            return Attempt::failed(interleaved || !safe);
        };
        if placeholders > 0 {
            // The first build stood in for its prose bodies. The second one
            // reads them back with their nested formulas, so no body is walked
            // twice. The reductions do not read prose words, so it succeeds
            // exactly when the first one did.
            let (rebuilt, _, _) = self.build_candidate(node, start, true);
            self.failed_chain.clear();
            match rebuilt {
                Some(rebuilt) if self.cursor == end => expression = rebuilt,
                _ => {
                    self.error.get_or_insert_with(|| {
                        OutputError::Render(
                            "mekso projection could not rebuild a formula with prose".to_owned(),
                        )
                    });
                    return Attempt::Done;
                }
            }
        }
        let words = new!(WordSpan { start, end });
        // The formula stands for every word of its range, including the
        // delimiters of a node that passed its child through.
        self.formulas.insert(
            start,
            new!(PlannedFormula {
                start,
                end,
                expression: expression.with_words(words),
            }),
        );
        Attempt::Done
    }

    /// One build of the candidate at `node` from the word `start`: its
    /// expression when the subtree reduces to exactly one value, the number
    /// of prose bodies that the build stood in for, and whether it failed by
    /// interleaving.
    #[requires(self.mode == Mode::Plain)]
    #[requires(start < self.occurrences.len())]
    #[ensures(self.mode == Mode::Plain && self.values.len() == old(self.values.len()))]
    #[ensures(ret.0.as_ref().is_none_or(|expression| expression.words().is_some()))]
    #[ensures(ret.2 -> ret.0.is_none())]
    fn build_candidate<T>(
        &mut self,
        node: &T,
        start: usize,
        reuse: bool,
    ) -> (Option<MeksoExpr>, usize, bool)
    where
        T: for<'tree> model::TreeWalkable<'tree>,
    {
        let base = self.values.len();
        // The root of the candidate is not part of its own skip records:
        // the plain descent never visits it again.
        let saved = (
            std::mem::replace(&mut self.scope, self.open.len() + 1),
            std::mem::replace(&mut self.prose_placeholders, 0),
            std::mem::replace(&mut self.reuse_prose, reuse),
        );
        self.cursor = start;
        self.mode = Mode::Build;
        self.failed = false;
        self.interleaved = false;
        node.walk_with(self);
        let built = self.building() && self.values.len() == base + 1;
        let interleaved = self.failed && self.interleaved;
        self.mode = Mode::Plain;
        self.failed = false;
        self.interleaved = false;
        let value = if built { self.values.pop() } else { None };
        self.values.truncate(base);
        let placeholders = self.prose_placeholders;
        (self.scope, self.prose_placeholders, self.reuse_prose) = saved;
        let expression = match value {
            Some(Value::Expr(expression) | Value::Null(expression)) => Some(expression),
            Some(Value::Operator(operator)) => Some(operator.into_display()),
            Some(Value::Prose(_) | Value::Index(_)) | None => None,
        };
        (
            expression.filter(|expression| expression.words().is_some()),
            placeholders,
            interleaved,
        )
    }

    /// Plain-mode visit of a sumti or selbri. A body that a failed candidate
    /// already walked as prose keeps its words and formulas, so the walk only
    /// moves past it.
    #[requires(self.mode == Mode::Plain)]
    #[ensures(self.math_depth == old(self.math_depth) && self.operator_words == old(self.operator_words))]
    fn plain_body(&mut self, descend: impl FnOnce(&mut Self)) {
        if let Some(end) = self
            .next_word()
            .and_then(|first| self.prose_frames.remove(&first))
        {
            self.cursor = end;
            return;
        }
        self.outside_math(descend);
    }

    /// Walk embedded prose in plain mode inside a candidate, then push one
    /// prose value. The first build walks a body once and keeps its end; its
    /// nested formulas stay with the other formulas. The value then only
    /// stands for the words. The second build reads the body back and pushes
    /// its words and nested formulas as one row.
    #[requires(self.mode == Mode::Build)]
    #[ensures(self.mode == Mode::Build)]
    #[ensures(self.math_depth == old(self.math_depth) && self.operator_words == old(self.operator_words))]
    fn embedded_prose(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let start = self.cursor;
        let Some(first) = self.next_word() else {
            return self.fail();
        };
        if self.reuse_prose {
            let Some(end) = self.prose_frames.remove(&first) else {
                self.error = Some(OutputError::Render(
                    "mekso projection lost a prose body between two builds".to_owned(),
                ));
                return;
            };
            let nested = self.take_formulas(start, end);
            self.cursor = end;
            match prose_expression(self.occurrences, start, end, nested) {
                Some(prose) => self.push(Value::Prose(prose)),
                None => self.fail(),
            }
            return;
        }
        let end = match self.prose_frames.get(&first) {
            // A candidate around this one walked the body already.
            Some(&end) => end,
            None => {
                let saved = (
                    self.math_depth,
                    self.operator_words,
                    self.source_order,
                    self.scanned,
                );
                // The prose starts outside every mekso: its letters are words
                // again, and its own expressions decide their form afresh.
                self.mode = Mode::Plain;
                self.math_depth = 0;
                self.operator_words = 0;
                self.source_order = 0;
                self.scanned = 0;
                descend(self);
                self.mode = Mode::Build;
                (
                    self.math_depth,
                    self.operator_words,
                    self.source_order,
                    self.scanned,
                ) = saved;
                if self.error.is_some() {
                    return;
                }
                self.prose_frames.insert(first, self.cursor);
                self.cursor
            }
        };
        self.cursor = end;
        if !self.range_is_safe(start, end) {
            return self.fail_interleaved(None);
        }
        let Some(words) = try_new!(WordSpan { start, end }).ok() else {
            return self.fail();
        };
        self.prose_placeholders += 1;
        self.push(Value::Prose(prose_placeholder(words)));
    }

    /// Take the planned formulas that start inside `start..end`, in order.
    #[requires(start <= end)]
    #[ensures(ret.windows(2).all(|pair| pair[0].end <= pair[1].start))]
    #[ensures(ret.iter().all(|formula| start <= formula.start && formula.start < end))]
    fn take_formulas(&mut self, start: usize, end: usize) -> Vec<PlannedFormula> {
        let mut taken = Vec::new();
        while let Some(&key) = self.formulas.range(start..end).next().map(|(key, _)| key) {
            if let Some(formula) = self.formulas.remove(&key) {
                taken.push(formula);
            }
        }
        taken
    }
}

/// The stand-in for a prose body in the first build of a candidate. It
/// stands for the words of the body, which is all that the reductions read.
/// The first build never becomes a formula when it holds one: the second
/// build replaces it with the real row.
#[requires(true)]
#[ensures(ret.words() == Some(words))]
fn prose_placeholder(words: WordSpan) -> MeksoExpr {
    new!(MeksoExpr::Literal {
        parts: vec!["prose".to_owned()],
        words,
    })
}

/// Words and nested formulas of embedded prose as one row.
#[requires(start <= end && end <= occurrences.len())]
#[requires(formulas.iter().all(|formula| start <= formula.start && formula.end <= end))]
#[ensures(true)]
fn prose_expression(
    occurrences: &[PlainOccurrence],
    start: usize,
    end: usize,
    formulas: Vec<PlannedFormula>,
) -> Option<MeksoExpr> {
    let mut items = Vec::new();
    // The first word of the current stretch of words between formulas.
    let mut words_start = start;
    let mut formulas = formulas.into_iter().peekable();
    let mut index = start;
    while index < end {
        if let Some(formula) = formulas.next_if(|formula| formula.start == index) {
            let data!(PlannedFormula {
                end,
                expression,
                ..
            }) = formula.into_data();
            if words_start < index {
                items.push(occurrence_literal(occurrences, words_start, index)?);
                items.push(new!(MeksoExpr::Space));
            }
            items.push(expression);
            items.push(new!(MeksoExpr::Space));
            index = end;
            words_start = end;
            continue;
        }
        index += 1;
    }
    if words_start < end {
        items.push(occurrence_literal(occurrences, words_start, end)?);
    } else if matches!(
        items.last().map(MeksoExpr::as_data),
        Some(data!(MeksoExpr::Space))
    ) {
        items.pop();
    }
    (!items.is_empty()).then(|| row(items))
}

/// The plain shape of a mekso that decides whether a source-order rendering
/// keeps its operator words (§4). It counts the operations of this mekso's own
/// chain: a nested mekso and an embedded prose body hold chains of their own.
/// The walk stops at them, so each failed mekso walks only its own nodes.
#[invariant(true)]
#[derive(Default)]
struct MeksoShape {
    operations: usize,
    bihe: bool,
    #[cfg(test)]
    tokens: usize,
}

impl MeksoShape {
    #[requires(true)]
    #[ensures(true)]
    fn of(node: &model::MeksoSyntax) -> Self {
        let mut shape = Self::default();
        // The walk starts below `node`, because the walker stops at a mekso.
        model::walk::mekso(&mut shape, node);
        shape
    }

    #[requires(true)]
    #[ensures(ret == (self.operations > 1 || self.bihe))]
    fn retain_operator_words(&self) -> bool {
        self.operations > 1 || self.bihe
    }
}

impl<'tree> model::TreeWalker<'tree> for MeksoShape {
    #[requires(true)]
    #[ensures(self.operations == old(self.operations) && self.bihe == old(self.bihe))]
    fn walk_mekso(&mut self, _node: &'tree model::MeksoSyntax) {}

    #[requires(true)]
    #[ensures(self.operations == old(self.operations) && self.bihe == old(self.bihe))]
    fn walk_sumti(&mut self, _node: &'tree model::SumtiSyntax) {}

    #[requires(true)]
    #[ensures(self.operations == old(self.operations) && self.bihe == old(self.bihe))]
    fn walk_selbri(&mut self, _node: &'tree model::SelbriSyntax) {}

    #[requires(true)]
    #[ensures(self.operations >= old(self.operations) + node.continuations.len())]
    fn walk_infix_mekso(&mut self, node: &'tree model::InfixMeksoSyntax) {
        self.operations += node.continuations.len();
        model::walk::infix_mekso(self, node);
    }

    #[requires(true)]
    #[ensures(self.bihe)]
    fn walk_mekso_precedence_tail(&mut self, node: &'tree model::MeksoPrecedenceTailSyntax) {
        self.bihe = true;
        model::walk::mekso_precedence_tail(self, node);
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(self.tokens == old(self.tokens) + 1)]
    fn walk_atom(&mut self, _atom: model::AtomRef<'tree>) {
        self.tokens += 1;
    }
}

#[requires(true)]
#[ensures(ret -> matches!(modifier, model::FreeModifierSyntax::XiFreeModifier(_)))]
fn is_xi(modifier: &model::FreeModifierSyntax) -> bool {
    let model::FreeModifierSyntax::XiFreeModifier(xi) = modifier else {
        return false;
    };
    let token = match xi.as_ref() {
        model::XiFreeModifierSyntax::XiNumberFreeModifier(part) => &part.xi,
        model::XiFreeModifierSyntax::XiLerfuStringFreeModifier(part) => &part.xi,
        model::XiFreeModifierSyntax::XiParenthesizedFreeModifier(part) => &part.xi,
        model::XiFreeModifierSyntax::ExpMex2XiFreeModifier(part) => &part.xi,
    };
    token.cmavo() == Some(Cmavo::Xi)
}

/// The free modifiers that the grammar attaches to a number base, in source
/// order: those of the written BOI, then the quantifier's own list (§2.1).
/// Without a written BOI the grammar puts them all in the quantifier's list.
#[requires(true)]
#[ensures(true)]
fn number_base_modifiers(
    node: &model::PaRunQuantifierSyntax,
) -> impl Iterator<Item = &model::FreeModifierSyntax> {
    node.boi
        .iter()
        .flat_map(|boi| boi.free_modifiers.iter())
        .chain(node.free_modifiers.iter())
        .map(|modifier| modifier.as_ref())
}

/// The free modifiers that the grammar attaches to a letter base: the list
/// after its optional BOI, which has none of its own (§2.1).
#[requires(true)]
#[ensures(true)]
fn letter_base_modifiers(
    free_modifiers: &[std::sync::Arc<model::FreeModifierSyntax>],
) -> impl Iterator<Item = &model::FreeModifierSyntax> {
    free_modifiers.iter().map(|modifier| modifier.as_ref())
}

/// The free modifiers that the grammar attaches to each base that a walk is
/// inside, by node identity (§2.1). Only the innermost base owns a modifier:
/// an XI inside an index belongs to the base of that index. A modifier of
/// any other token, such as an operator or an XI itself, is owned by no base.
/// The keys are compared and never dereferenced. Their frames
/// change on every base, so the bounds are stated on the methods.
#[invariant(true)]
#[derive(Default)]
struct Attachments {
    keys: Vec<*const model::FreeModifierSyntax>,
    /// The first key of each base, innermost last.
    frames: Vec<usize>,
}

impl Attachments {
    #[requires(self.frames.last().is_none_or(|start| *start <= self.keys.len()))]
    #[ensures(self.frames.len() == old(self.frames.len()) + 1 && self.frames.last() == Some(&old(self.keys.len())))]
    fn enter<'a>(&mut self, modifiers: impl Iterator<Item = &'a model::FreeModifierSyntax>) {
        self.frames.push(self.keys.len());
        self.keys.extend(modifiers.map(std::ptr::from_ref));
    }

    #[requires(self.frames.last().is_some_and(|start| *start <= self.keys.len()))]
    #[ensures(self.frames.len() + 1 == old(self.frames.len()))]
    fn leave(&mut self) {
        if let Some(start) = self.frames.pop() {
            self.keys.truncate(start);
        }
    }

    /// Whether the innermost base attaches `modifier`.
    #[requires(self.frames.last().is_none_or(|start| *start <= self.keys.len()))]
    #[ensures(ret -> !self.frames.is_empty())]
    fn owns(&self, modifier: &model::FreeModifierSyntax) -> bool {
        self.frames.last().is_some_and(|start| {
            self.keys[*start..]
                .iter()
                .any(|key| std::ptr::eq(*key, modifier))
        })
    }
}

/// Whether a subtree whose candidate failed without interleaving still holds
/// interleaving after that failure (§4): an attached indicator or emphasis, a
/// free modifier other than an XI of its own base, or an XI anywhere else.
/// The build stops at its first failure and never sees such a word, so the
/// plain descent would leave the rest of the expression compact around it.
/// The scan does not enter embedded prose or the inside of a free modifier,
/// where the build reads no interleaving either. It visits each token of
/// the subtree once.
#[invariant(true)]
#[derive(Default)]
struct InterleavingScan {
    attachments: Attachments,
    found: bool,
    #[cfg(test)]
    tokens: usize,
}

impl InterleavingScan {
    #[requires(true)]
    #[ensures(true)]
    fn of<T>(node: &T) -> Self
    where
        T: for<'tree> model::TreeWalkable<'tree>,
    {
        let mut scan = Self::default();
        node.walk_with(&mut scan);
        scan
    }

    #[requires(true)]
    #[ensures(self.attachments.frames.len() == old(self.attachments.frames.len()))]
    fn within_base<'a>(
        &mut self,
        modifiers: impl Iterator<Item = &'a model::FreeModifierSyntax>,
        walk: impl FnOnce(&mut Self),
    ) {
        if self.found {
            return;
        }
        self.attachments.enter(modifiers);
        walk(self);
        self.attachments.leave();
    }
}

impl<'tree> model::TreeWalker<'tree> for InterleavingScan {
    #[requires(true)]
    #[ensures(old(self.found) -> self.found)]
    fn walk_atom(&mut self, atom: model::AtomRef<'tree>) {
        let model::AtomRef::Token(token) = atom;
        #[cfg(test)]
        {
            self.tokens += 1;
        }
        if !matches!(
            token.as_indicators().as_data(),
            WithIndicatorsData::Plain(_)
        ) {
            self.found = true;
        }
    }

    #[requires(true)]
    #[ensures(old(self.found) -> self.found)]
    fn walk_free_modifier(&mut self, node: &'tree model::FreeModifierSyntax) {
        if self.found {
            return;
        }
        if is_xi(node) && self.attachments.owns(node) {
            model::walk::free_modifier(self, node);
        } else {
            self.found = true;
        }
    }

    #[requires(true)]
    #[ensures(self.found == old(self.found))]
    fn walk_sumti(&mut self, _node: &'tree model::SumtiSyntax) {}

    #[requires(true)]
    #[ensures(self.found == old(self.found))]
    fn walk_selbri(&mut self, _node: &'tree model::SelbriSyntax) {}

    #[requires(true)]
    #[ensures(old(self.found) -> self.found)]
    fn walk_pa_run_quantifier(&mut self, node: &'tree model::PaRunQuantifierSyntax) {
        self.within_base(number_base_modifiers(node), |this| {
            model::walk::pa_run_quantifier(this, node)
        });
    }

    #[requires(true)]
    #[ensures(old(self.found) -> self.found)]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree model::LerfuStringMeksoSyntax) {
        self.within_base(letter_base_modifiers(&node.free_modifiers), |this| {
            model::walk::lerfu_string_mekso(this, node)
        });
    }

    #[requires(true)]
    #[ensures(old(self.found) -> self.found)]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree model::LerfuStringSumtiSyntax) {
        self.within_base(letter_base_modifiers(&node.free_modifiers), |this| {
            model::walk::lerfu_string_sumti(this, node)
        });
    }
}

/// Whether a letter string holds digits, which make it an identifier (§2.1).
#[requires(true)]
#[ensures(true)]
fn has_pa_continuation(node: &model::LetterStringSyntax) -> bool {
    node.continuations.iter().any(|continuation| {
        matches!(
            &**continuation,
            model::LetterStringContinuationSyntax::LetterStringPaContinuation(_)
        )
    })
}

/// Whether an atomic operator is one simple operator token with a standalone
/// symbol: the operators that a source-order rendering shows as symbols (§4).
#[requires(true)]
#[ensures(true)]
fn is_simple_symbol_operator(node: &model::AtomicMeksoOperatorSyntax) -> bool {
    matches!(node, model::AtomicMeksoOperatorSyntax::PrimitiveMeksoOperator(primitive)
        if OperatorKind::of_token(&primitive.0.value).standalone_symbol().is_some())
}

/// Whether the operand of a MAhO is a simple letter name: exactly one letter
/// string operand with no subscript, and nothing else (§2.2). The walk reads
/// the syntax and stops at the first construct that is not part of such a
/// name, so it costs no more than the name.
#[invariant(true)]
struct SimpleLetterName {
    letter_strings: usize,
    other: bool,
}

impl SimpleLetterName {
    #[requires(true)]
    #[ensures(true)]
    fn of(node: &model::MeksoSyntax) -> bool {
        let mut name = Self {
            letter_strings: 0,
            other: false,
        };
        // The walk starts below `node`, because the walker stops at a mekso.
        model::walk::mekso(&mut name, node);
        name.letter_strings == 1 && !name.other
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn other(&mut self) {
        self.other = true;
    }
}

impl<'tree> model::TreeWalker<'tree> for SimpleLetterName {
    #[requires(true)]
    #[ensures(self.letter_strings >= old(self.letter_strings))]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree model::LerfuStringMeksoSyntax) {
        if self.other || self.letter_strings > 0 || !node.free_modifiers.is_empty() {
            return self.other();
        }
        self.letter_strings += 1;
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_atom(&mut self, _atom: model::AtomRef<'tree>) {
        // Every word of the name lies inside its letter string, which is not
        // walked.
        self.other();
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_mekso(&mut self, _node: &'tree model::MeksoSyntax) {
        self.other();
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_mekso_operator(&mut self, _node: &'tree model::MeksoOperatorSyntax) {
        self.other();
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_number_words(&mut self, _node: &'tree model::NumberWordsSyntax) {
        self.other();
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        _node: &'tree model::ParenthesizedMeksoOperandSyntax,
    ) {
        self.other();
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_sumti(&mut self, _node: &'tree model::SumtiSyntax) {
        self.other();
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_selbri(&mut self, _node: &'tree model::SelbriSyntax) {
        self.other();
    }

    #[requires(true)]
    #[ensures(self.other)]
    fn walk_free_modifier(&mut self, _node: &'tree model::FreeModifierSyntax) {
        self.other();
    }
}

/// A boundary or predicate word with no indicators, emphasis or free modifiers.
#[requires(true)]
#[ensures(true)]
fn plain_token<F>(token: &jbotci_syntax::tree::WithFreeModifiers<Token, F>, word: Cmavo) -> bool {
    token.free_modifiers.is_empty()
        && matches!(
            token.value.as_indicators().as_data(),
            WithIndicatorsData::Plain(_)
        )
        && token.value.cmavo() == Some(word)
}

/// A term that is exactly one unmodified `li` phrase.
#[requires(true)]
#[ensures(true)]
fn plain_number_term(term: &model::TermSyntax) -> bool {
    let model::TermSyntax::SumtiTerm(term) = term else {
        return false;
    };
    let sumti = &term.0;
    let grouped = &sumti.base_sumti;
    let afterthought = &grouped.leading_sumti;
    let bound = &afterthought.leading_sumti;
    if sumti.vuho_attachment.is_some()
        || grouped.grouped_tail.is_some()
        || !afterthought.continuations.is_empty()
        || bound.bound_tail.is_some()
    {
        return false;
    }
    let model::SumtiForethoughtSyntax::SimpleSumti(simple) = &*bound.leading_sumti else {
        return false;
    };
    if simple.relative_clauses.is_some() {
        return false;
    }
    let model::SumtiAtomSyntax::SumtiBase(base) = &*simple.base_sumti else {
        return false;
    };
    let model::SumtiBaseSyntax::NumberSumti(number) = &**base else {
        return false;
    };
    plain_token(&number.li, Cmavo::Li)
        && number
            .loho
            .as_ref()
            .is_none_or(|loho| plain_token(loho, Cmavo::Loho))
}

/// The only selbri eligible for an identity sign: one unmodified `du`.
#[requires(true)]
#[ensures(ret.is_none_or(|token| token.cmavo() == Some(Cmavo::Du)))]
fn plain_identity_token(selbri: &model::SelbriSyntax) -> Option<&Token> {
    let model::SelbriSyntax::UntaggedSelbri(selbri) = selbri else {
        return None;
    };
    let model::UntaggedSelbriSyntax::CoSelbri(selbri) = &**selbri else {
        return None;
    };
    let model::CoSelbriSyntax {
        leading_selbri,
        co_tail,
    } = &**selbri;
    let model::TanruSelbriSyntax {
        first_selbri,
        additional_selbri,
    } = &**leading_selbri;
    if co_tail.is_some() || !additional_selbri.is_empty() {
        return None;
    }
    let model::ConnectedSelbriSyntax {
        leading_selbri,
        continuations,
    } = &**first_selbri;
    let model::BoundSelbriSyntax {
        leading_selbri,
        bo_tail,
    } = &**leading_selbri;
    if !continuations.is_empty() || bo_tail.is_some() {
        return None;
    }
    let model::PlainBoSelbriSyntax::PlainBoTanruUnit(unit) = &**leading_selbri else {
        return None;
    };
    let model::PlainBoTanruUnitSyntax {
        leading_unit,
        bo_tail,
    } = &**unit;
    if bo_tail.is_some() {
        return None;
    }
    let model::TanruUnitSyntax { base, assignments } = &**leading_unit;
    let model::LinkedTanruUnitSyntax { base, linkargs } = &**base;
    let model::TanruUnitAtomSyntax { conversions, base } = &**base;
    if !assignments.is_empty() || linkargs.is_some() || !conversions.is_empty() {
        return None;
    }
    let model::TanruUnitAtomBaseSyntax::GohaWordTanruUnit(word) = &**base else {
        return None;
    };
    plain_token(&word.0, Cmavo::Du).then_some(&word.0.value)
}

/// Match an ordinary bridi with one `li` term on each side.
#[requires(true)]
#[ensures(ret.is_none_or(|token| token.cmavo() == Some(Cmavo::Du)))]
fn identity_bridi(node: &model::BridiSyntax) -> Option<&Token> {
    let model::BridiSyntax::BridiWithLeadingTerms(bridi) = node else {
        return None;
    };
    identity_leading_bridi(bridi)
}

#[requires(true)]
#[ensures(ret.is_none_or(|token| token.cmavo() == Some(Cmavo::Du)))]
fn identity_leading_bridi(bridi: &model::BridiWithLeadingTermsSyntax) -> Option<&Token> {
    if bridi.leading_terms.len() != 1 || !plain_number_term(&bridi.leading_terms[0]) {
        return None;
    }
    let model::SentenceBridiTailSyntax::BridiTailWithPossibleTailTerms(tail) = &*bridi.bridi_tail
    else {
        return None;
    };
    if tail.ke_continuation.is_some() || !tail.first.0.links.is_empty() {
        return None;
    }
    let grouped = &tail.first.0.first;
    if grouped.bo_continuation.is_some() || grouped.cu.is_some() {
        return None;
    }
    let model::SimpleBridiTailSyntax::SelbriSimpleBridiTail(simple) = &*grouped.first else {
        return None;
    };
    if simple.terms.len() != 1 || !plain_number_term(&simple.terms[0]) {
        return None;
    }
    plain_identity_token(&simple.selbri)
}

impl<'tree> model::TreeWalker<'tree> for Projection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi(&mut self, node: &'tree model::BridiSyntax) {
        if self.mode != Mode::Plain {
            return model::walk::bridi(self, node);
        }
        let previous = self.identity_token;
        let inherited = std::mem::take(&mut self.shared_places);
        self.identity_token = (!inherited)
            .then(|| identity_bridi(node))
            .flatten()
            .map(std::ptr::from_ref);
        self.shared_places = inherited;
        model::walk::bridi(self, node);
        self.shared_places = false;
        self.identity_token = previous;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_plain_bridi(&mut self, node: &'tree model::PlainBridiSyntax) {
        let previous = self.identity_token;
        if self.mode == Mode::Plain {
            self.identity_token = match node {
                model::PlainBridiSyntax::BridiWithLeadingTerms(bridi) if !self.shared_places => {
                    identity_leading_bridi(bridi).map(std::ptr::from_ref)
                }
                _ => None,
            };
        }
        model::walk::plain_bridi(self, node);
        self.identity_token = previous;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_with_leading_terms(&mut self, node: &'tree model::BridiWithLeadingTermsSyntax) {
        let _ = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.leading_terms, self);
        model::TreeWalkable::walk_with(&node.cu, self);
        self.shared_places = true;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bare_cu_bridi(&mut self, node: &'tree model::BareCuBridiSyntax) {
        let inherited = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.cu, self);
        self.shared_places = inherited;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_trailed_bridi(&mut self, node: &'tree model::ExpTrailedBridiSyntax) {
        let inherited = std::mem::take(&mut self.shared_places);
        self.shared_places = inherited;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.trailers, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri_simple_bridi_tail(&mut self, node: &'tree model::SelbriSimpleBridiTailSyntax) {
        let _ = std::mem::take(&mut self.shared_places);
        model::walk::selbri_simple_bridi_tail(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri_simple_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree model::SelbriSimpleBridiTailWithoutTailTermsSyntax,
    ) {
        let _ = std::mem::take(&mut self.shared_places);
        model::walk::selbri_simple_bridi_tail_without_tail_terms(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_prefixed_simple_bridi_tail(
        &mut self,
        node: &'tree model::ExpPrefixedSimpleBridiTailSyntax,
    ) {
        let _ = std::mem::take(&mut self.shared_places);
        model::walk::exp_prefixed_simple_bridi_tail(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_prefixed_simple_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree model::ExpPrefixedSimpleBridiTailWithoutTailTermsSyntax,
    ) {
        let _ = std::mem::take(&mut self.shared_places);
        model::walk::exp_prefixed_simple_bridi_tail_without_tail_terms(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_forethought_bridi_connection(
        &mut self,
        node: &'tree model::ForethoughtBridiConnectionSyntax,
    ) {
        let inherited = std::mem::take(&mut self.shared_places);
        self.shared_places = inherited;
        model::walk::forethought_bridi_connection(self, node);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_direct_forethought_bridi_connection(
        &mut self,
        node: &'tree model::DirectForethoughtBridiConnectionSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places) || !node.tail_terms.is_empty();
        model::TreeWalkable::walk_with(&node.gek, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first_branch, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.tail_terms, self);
        model::TreeWalkable::walk_with(&node.vau, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_forethought_bridi_branch(&mut self, node: &'tree model::ForethoughtBridiBranchSyntax) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.gik, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.branch, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_prenex_subbridi(&mut self, node: &'tree model::PrenexSubbridiSyntax) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.prenex_terms, self);
        model::TreeWalkable::walk_with(&node.zohu, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.inner_subbridi, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_grouped_forethought_bridi_connection(
        &mut self,
        node: &'tree model::GroupedForethoughtBridiConnectionSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.tense_modals, self);
        model::TreeWalkable::walk_with(&node.ke, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.inner, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.kehe, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_negated_forethought_bridi_connection(
        &mut self,
        node: &'tree model::NegatedForethoughtBridiConnectionSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.na, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.inner, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_direct_forethought_bridi_connection_without_tail_terms(
        &mut self,
        node: &'tree model::DirectForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.gek, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first_branch, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.vau, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_grouped_forethought_bridi_connection_without_tail_terms(
        &mut self,
        node: &'tree model::GroupedForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.tense_modals, self);
        model::TreeWalkable::walk_with(&node.ke, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.inner, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.kehe, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_negated_forethought_bridi_connection_without_tail_terms(
        &mut self,
        node: &'tree model::NegatedForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.na, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.inner, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_connected_bridi_tail(
        &mut self,
        node: &'tree model::ExpIntervalConnectedBridiTailSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first_joint, self);
        self.shared_places = false;
        for joint in &node.further_joints {
            self.shared_places = shared;
            model::TreeWalkable::walk_with(joint, self);
        }
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_bo_bridi_tail_joint(
        &mut self,
        node: &'tree model::ExpIntervalBoBridiTailJointSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        model::TreeWalkable::walk_with(&node.tense_modal, self);
        model::TreeWalkable::walk_with(&node.bo, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_ke_bridi_tail_joint(
        &mut self,
        node: &'tree model::ExpIntervalKeBridiTailJointSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        model::TreeWalkable::walk_with(&node.tense_modal, self);
        model::TreeWalkable::walk_with(&node.ke, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.kehe, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_flat_bridi_tail_joint(
        &mut self,
        node: &'tree model::ExpIntervalFlatBridiTailJointSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_bo_led_bridi_tail_joints(
        &mut self,
        node: &'tree model::ExpIntervalBoLedBridiTailJointsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bo_joint, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.ke_joint, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_with_possible_tail_terms(
        &mut self,
        node: &'tree model::BridiTailWithPossibleTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places)
            || node
                .ke_continuation
                .as_ref()
                .is_some_and(|joint| !joint.tail_terms.is_empty());
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.ke_continuation, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree model::BridiTailWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places)
            || node
                .ke_continuation
                .as_ref()
                .is_some_and(|joint| !joint.tail_terms.is_empty());
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.ke_continuation, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_afterthought_bridi_tail(&mut self, node: &'tree model::AfterthoughtBridiTailSyntax) {
        let inherited = std::mem::take(&mut self.shared_places);
        let last_shared = node
            .0
            .links
            .iter()
            .rposition(|joint| !joint.tail_terms.is_empty());
        self.shared_places = inherited || last_shared.is_some();
        model::TreeWalkable::walk_with(&node.0.first, self);
        for (index, link) in node.0.links.iter().enumerate() {
            self.shared_places = inherited || last_shared.is_some_and(|last| index <= last);
            model::TreeWalkable::walk_with(link, self);
        }
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_continuation(&mut self, node: &'tree model::BridiTailContinuationSyntax) {
        let inherited = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        self.shared_places = inherited;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.tail_terms, self);
        model::TreeWalkable::walk_with(&node.vau, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_gihek_bridi_tail_ke_continuation(
        &mut self,
        node: &'tree model::GihekBridiTailKeContinuationSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        model::TreeWalkable::walk_with(&node.tense_modal, self);
        model::TreeWalkable::walk_with(&node.ke, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.kehe, self);
        model::TreeWalkable::walk_with(&node.tail_terms, self);
        model::TreeWalkable::walk_with(&node.vau, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_bo_joint(&mut self, node: &'tree model::BridiTailBoJointSyntax) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        model::TreeWalkable::walk_with(&node.tense_modal, self);
        model::TreeWalkable::walk_with(&node.bo, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
        model::TreeWalkable::walk_with(&node.tail_terms, self);
        model::TreeWalkable::walk_with(&node.vau, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bo_grouped_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree model::BoGroupedBridiTailWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.cu, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bo_continuation, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_bo_joint_without_tail_terms(
        &mut self,
        node: &'tree model::BridiTailBoJointWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        model::TreeWalkable::walk_with(&node.tense_modal, self);
        model::TreeWalkable::walk_with(&node.bo, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_continuation_without_tail_terms(
        &mut self,
        node: &'tree model::BridiTailContinuationWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        model::TreeWalkable::walk_with(&node.connective, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_afterthought_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree model::AfterthoughtBridiTailWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.shared_places);
        let chain = &node.0;
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&chain.first, self);
        for link in &chain.links {
            self.shared_places = shared;
            model::TreeWalkable::walk_with(link, self);
        }
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bo_grouped_bridi_tail(&mut self, node: &'tree model::BoGroupedBridiTailSyntax) {
        let shared = std::mem::take(&mut self.shared_places)
            || node
                .bo_continuation
                .as_ref()
                .is_some_and(|joint| !joint.tail_terms.is_empty());
        model::TreeWalkable::walk_with(&node.cu, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.first, self);
        self.shared_places = shared;
        model::TreeWalkable::walk_with(&node.bo_continuation, self);
        self.shared_places = false;
    }

    #[requires(true)]
    #[ensures(self.error.is_some() || self.abandoned() || self.cursor > old(self.cursor))]
    fn walk_atom(&mut self, atom: model::AtomRef<'tree>) {
        let model::AtomRef::Token(token) = atom;
        #[cfg(test)]
        {
            self.work.tokens += 1;
        }
        match self.mode {
            Mode::Plain => {
                if self.identity_token == Some(std::ptr::from_ref(token))
                    && !self.in_source_order()
                    && let Some(start) = self.next_word()
                    && self.range_is_safe(start, start + 1)
                {
                    let end = start + 1;
                    let words = new!(WordSpan { start, end });
                    self.formulas.insert(
                        start,
                        new!(PlannedFormula {
                            start,
                            end,
                            expression: operator_symbol("=", words),
                        }),
                    );
                }
                self.advance();
            }
            Mode::Build if self.abandoned() => {}
            Mode::Build => self.advance_token(token),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_free_modifier(&mut self, node: &'tree model::FreeModifierSyntax) {
        if self.abandoned() {
            return;
        }
        // A number or letter base, or a written group around a conventional
        // function, can own an XI. Other free modifiers and an XI on an
        // operator, connective or XI itself keep the source order (§2.1, §4).
        // In plain mode an XI keeps the math context,
        // and an expression inside any other modifier is independent math
        // with decisions of its own.
        match self.mode {
            Mode::Build if is_xi(node) && self.attachments.owns(node) => self.attached_index(node),
            Mode::Build => self.fail_interleaved(None),
            Mode::Plain if is_xi(node) => model::walk::free_modifier(self, node),
            Mode::Plain => self.outside_math(|this| model::walk::free_modifier(this, node)),
        }
    }

    #[requires(true)]
    #[ensures(self.math_depth == old(self.math_depth))]
    fn walk_sumti(&mut self, node: &'tree model::SumtiSyntax) {
        match self.mode {
            Mode::Plain => self.plain_body(|this| model::walk::sumti(this, node)),
            Mode::Build => self.embedded_prose(|this| model::walk::sumti(this, node)),
        }
    }

    #[requires(true)]
    #[ensures(self.math_depth == old(self.math_depth))]
    fn walk_selbri(&mut self, node: &'tree model::SelbriSyntax) {
        match self.mode {
            Mode::Plain => self.plain_body(|this| model::walk::selbri(this, node)),
            Mode::Build => self.embedded_prose(|this| model::walk::selbri(this, node)),
        }
    }

    // Entry roles (§1). In plain mode each tries a formula, then descends.
    // In build mode each stays open while it reduces, so a failure inside it
    // can name it for the plain descent.

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso(&mut self, node: &'tree model::MeksoSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Build {
            return self.in_role(EntryRole::Mekso, |this| model::walk::mekso(this, node));
        }
        let allowed = !self.in_source_order();
        self.visit_role(EntryRole::Mekso, allowed, node, |this| {
            let shape = MeksoShape::of(node);
            #[cfg(test)]
            {
                this.work.tokens += shape.tokens;
            }
            this.descend_math(shape.retain_operator_words(), |this| {
                model::walk::mekso(this, node)
            });
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_number_words(&mut self, node: &'tree model::NumberWordsSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            return self.visit_role(EntryRole::NumberWords, true, node, |this| {
                model::walk::number_words(this, node)
            });
        }
        self.in_role(EntryRole::NumberWords, |this| {
            // A number reads its tokens directly. Values inside a composite
            // letter word are not separate operands.
            let frame = this.frame();
            model::walk::number_words(this, node);
            if !this.building() {
                return;
            }
            this.values.truncate(frame.base);
            let Some(words) = this.frame_words(frame) else {
                return;
            };
            let parsed = number_tokens(node)
                .and_then(|tokens| number_expression(&tokens, words, this.occurrences));
            let Some(expression) = parsed.or_else(|| this.literal(words.start, words.end)) else {
                return;
            };
            let null_place =
                node.first_number.cmavo() == Some(Cmavo::Tuho) && node.continuations.is_empty();
            this.push_operand(expression.with_words(words), null_place);
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_letter_string(&mut self, node: &'tree model::LetterStringSyntax) {
        if self.abandoned() {
            return;
        }
        // A nested string supplies a compound, never a second formula.
        // Consume its tokens here. The letter walker resolves it once.
        if self.inside_letters {
            return model::walk::letter_string(self, node);
        }
        if self.mode == Mode::Plain {
            let allowed = self.math_depth > 0;
            return self.visit_role(EntryRole::LetterString, allowed, node, |this| {
                model::walk::letter_string(this, node)
            });
        }
        self.in_role(EntryRole::LetterString, |this| {
            let frame = this.frame();
            this.inside_letters = true;
            model::walk::letter_string(this, node);
            this.inside_letters = false;
            if !this.building() {
                return;
            }
            this.values.truncate(frame.base);
            let Some(words) = this.frame_words(frame) else {
                return;
            };
            let parsed = LetterSeries::read(node)
                .filter(|s| s.marks.is_empty())
                .map(|series| {
                    let spelling = this.occurrences[words.start..words.end]
                        .iter()
                        .flat_map(|o| &o.leaves)
                        .map(|leaf| leaf.text.clone())
                        .collect();
                    let name = new!(Name {
                        first: series.first.unwrap(),
                        rest: series.rest,
                        spelling,
                    });
                    if retained_number_word(&name, words, this.occurrences) {
                        new!(MeksoExpr::Literal {
                            parts: vec![name.spelling.join(" ")],
                            words
                        })
                    } else {
                        letter_name_expression(name, words)
                    }
                });
            let Some(expression) = parsed.or_else(|| this.literal(words.start, words.end)) else {
                return;
            };
            this.push_reduced(words, expression);
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_number_or_letter_words(&mut self, node: &'tree model::NumberOrLetterWordsSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            return self.visit_role(EntryRole::NumberOrLetterWords, true, node, |this| {
                model::walk::number_or_letter_words(this, node)
            });
        }
        self.in_role(EntryRole::NumberOrLetterWords, |this| {
            model::walk::number_or_letter_words(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_pa_run_quantifier(&mut self, node: &'tree model::PaRunQuantifierSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            // An independent quantifier keeps its BOI outside the formula:
            // the formula starts at the number words. Only an XI that the
            // grammar attaches to it, on the written BOI or after it, makes
            // the quantifier itself the candidate (§4). The build reads the
            // same modifiers.
            let allowed = !self.in_source_order() && number_base_modifiers(node).any(is_xi);
            return self.visit_role(EntryRole::PaRunQuantifier, allowed, node, |this| {
                model::walk::pa_run_quantifier(this, node)
            });
        }
        self.in_role(EntryRole::PaRunQuantifier, |this| {
            let frame = this.frame();
            this.within_base(number_base_modifiers(node), |this| {
                model::walk::pa_run_quantifier(this, node)
            });
            this.reduce_subscripted(frame);
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_number_mekso(&mut self, node: &'tree model::NumberMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            // An operand or an XI argument. The closing BOI of an XI argument
            // belongs to the index (§4).
            let allowed = !self.in_source_order();
            return self.visit_role(EntryRole::NumberMekso, allowed, node, |this| {
                model::walk::number_mekso(this, node)
            });
        }
        self.in_role(EntryRole::NumberMekso, |this| {
            model::walk::number_mekso(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree model::LerfuStringMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            // An operand or an XI argument, as for a number.
            let allowed = !self.in_source_order();
            return self.visit_role(EntryRole::LerfuStringMekso, allowed, node, |this| {
                this.descend_math(false, |this| model::walk::lerfu_string_mekso(this, node))
            });
        }
        self.in_role(EntryRole::LerfuStringMekso, |this| {
            let frame = this.frame();
            this.within_base(letter_base_modifiers(&node.free_modifiers), |this| {
                model::walk::lerfu_string_mekso(this, node)
            });
            this.reduce_subscripted(frame);
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree model::LerfuStringSumtiSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            // An independent sumti keeps its BOI outside the formula, so only
            // an attached XI makes the whole sumti the candidate (§4). Digits
            // or a subscript make the letters an identifier, even outside
            // LI. A pure letter anaphor such as `xy boi` stays words, also
            // with a free modifier other than XI after it.
            let indexed = letter_base_modifiers(&node.free_modifiers).any(is_xi);
            let allowed = !self.in_source_order() && indexed;
            let mathematical = indexed || has_pa_continuation(&node.words);
            return self.visit_role(EntryRole::LerfuStringSumti, allowed, node, |this| {
                if mathematical {
                    this.descend_math(false, |this| model::walk::lerfu_string_sumti(this, node));
                } else {
                    model::walk::lerfu_string_sumti(this, node);
                }
            });
        }
        self.in_role(EntryRole::LerfuStringSumti, |this| {
            let frame = this.frame();
            this.within_base(letter_base_modifiers(&node.free_modifiers), |this| {
                model::walk::lerfu_string_sumti(this, node)
            });
            this.reduce_subscripted(frame);
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_quantifier(&mut self, node: &'tree model::MeksoQuantifierSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            let allowed = !self.in_source_order();
            return self.visit_role(EntryRole::MeksoQuantifier, allowed, node, |this| {
                this.descend_math(false, |this| model::walk::mekso_quantifier(this, node))
            });
        }
        self.in_role(EntryRole::MeksoQuantifier, |this| {
            let frame = this.frame();
            model::walk::mekso_quantifier(this, node);
            this.reduce_written_group(frame);
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree model::ExpMeksoQuantifierSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            let allowed = !self.in_source_order();
            return self.visit_role(EntryRole::ExpMeksoQuantifier, allowed, node, |this| {
                this.descend_math(false, |this| model::walk::exp_mekso_quantifier(this, node))
            });
        }
        self.in_role(EntryRole::ExpMeksoQuantifier, |this| {
            model::walk::exp_mekso_quantifier(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        node: &'tree model::ParenthesizedMeksoOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            let allowed = !self.in_source_order();
            return self.visit_role(
                EntryRole::ParenthesizedMeksoOperand,
                allowed,
                node,
                |this| {
                    this.descend_math(false, |this| {
                        model::walk::parenthesized_mekso_operand(this, node)
                    })
                },
            );
        }
        self.in_role(EntryRole::ParenthesizedMeksoOperand, |this| {
            let frame = this.frame();
            let modifiers = || {
                node.veho
                    .iter()
                    .flat_map(|veho| veho.free_modifiers.iter())
                    .map(|modifier| modifier.as_ref())
            };
            let indexed = modifiers().any(is_xi);
            this.within_base(modifiers(), |this| {
                model::walk::parenthesized_mekso_operand(this, node)
            });
            if indexed {
                this.reduce_indexed_function_group(frame);
            } else {
                this.reduce_written_group(frame);
            }
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree model::AtomicMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            // The chain and BIhE safeguard keeps operator words (§4). In
            // source order only a simple operator token becomes a symbol:
            // every other operator keeps its words where plain shows them.
            let allowed = self.operator_words == 0
                && (!self.in_source_order() || is_simple_symbol_operator(node));
            return self.visit_role(EntryRole::AtomicMeksoOperator, allowed, node, |this| {
                model::walk::atomic_mekso_operator(this, node)
            });
        }
        self.in_role(EntryRole::AtomicMeksoOperator, |this| {
            model::walk::atomic_mekso_operator(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mex2(&mut self, node: &'tree model::ExpMex2Syntax) {
        if self.abandoned() {
            return;
        }
        if self.mode == Mode::Plain {
            let allowed = !self.in_source_order();
            return self.visit_role(EntryRole::ExpMex2, allowed, node, |this| {
                this.descend_math(false, |this| model::walk::exp_mex2(this, node))
            });
        }
        self.in_role(EntryRole::ExpMex2, |this| model::walk::exp_mex2(this, node));
    }

    // Reductions. In plain mode each only descends.

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_infix_mekso(&mut self, node: &'tree model::InfixMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::infix_mekso(self, node);
        if !self.building() {
            return;
        }
        let count = 1 + 2 * node.continuations.len();
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.reduce_infix(words, children);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_precedence(&mut self, node: &'tree model::MeksoPrecedenceSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::mekso_precedence(self, node);
        if !self.building() {
            return;
        }
        let count = if node.tail.is_some() { 3 } else { 1 };
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.reduce_infix(words, children);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mex(&mut self, node: &'tree model::ExpMexSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_mex(self, node);
        if !self.building() {
            return;
        }
        let count = 1 + 2 * node.continuations.len();
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.reduce_infix(words, children);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_mex1(&mut self, node: &'tree model::ExpMex1Syntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_mex1(self, node);
        if !self.building() {
            return;
        }
        let count = if node.tail.is_some() { 3 } else { 1 };
        let Some(children) = self.children(frame.base, count) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.reduce_infix(words, children);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_forethought_call_mekso(&mut self, node: &'tree model::ForethoughtCallMeksoSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::forethought_call_mekso(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + node.operands.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match reduce_call(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_peho_forethought_call_mekso(
        &mut self,
        node: &'tree model::ExpPehoForethoughtCallMeksoSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_peho_forethought_call_mekso(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + node.operands.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        match reduce_call(children) {
            Some(expression) => self.push_reduced(words, expression),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_operand(&mut self, node: &'tree model::MeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::mekso_operand(self, node);
        if !self.building() {
            return;
        }
        if node.grouped_continuation.is_none() {
            return;
        }
        // `a .e ke b ke'e`: the KE group becomes parentheses after the
        // connective words.
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(body)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(body_words)) = (self.words_of(&left), self.words_of(&body))
        else {
            return;
        };
        // `ke` stands right before the body, because a candidate holds no free
        // modifier. The pair ends with the continuation, after a written
        // `ke'e`.
        let ke = body_words.start - 1;
        let Some(connective) = self.literal(left_words.end, ke) else {
            return;
        };
        let group = new!(WordSpan {
            start: ke,
            end: words.end,
        });
        self.push_reduced(
            words,
            linked_row(
                Vec::new(),
                left,
                vec![(vec![connective], written_parentheses(group, body))],
            ),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_afterthought_mekso_operand(
        &mut self,
        node: &'tree model::AfterthoughtMeksoOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::afterthought_mekso_operand(self, node);
        if !self.building() || node.0.links.is_empty() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 1 + node.0.links.len()) else {
            return;
        };
        let first_is_null = children.starts_with_null();
        let Some(first) = children.expr() else {
            return self.fail();
        };
        let second_is_null = children.starts_with_null();
        let Some(mut previous) = self.words_of(&first) else {
            return;
        };
        // One plain afterthought interval or set link between operands.
        // BO, KE, forethought and compound links keep their grouping.
        if let [link] = node.0.links.as_slice()
            && (plain_interval_link(&link.operand_connective)
                || (!first_is_null
                    && !second_is_null
                    && plain_set_link(&link.operand_connective).is_some()))
            && matches!(
                &*node.0.first,
                model::BoundOrSimpleMeksoOperandSyntax::SimpleMeksoOperand(_)
            )
            && matches!(
                &*link.trailing_expression,
                model::BoundOrSimpleMeksoOperandSyntax::SimpleMeksoOperand(_)
            )
        {
            let Some(right) = children.expr() else {
                return self.fail();
            };
            let Some(right_words) = self.words_of(&right) else {
                return;
            };
            let operator = if let Some(symbol) = plain_set_link(&link.operand_connective) {
                operator_symbol(
                    symbol,
                    new!(WordSpan {
                        start: previous.end,
                        end: right_words.start
                    }),
                )
            } else {
                let Some(operator) = self.literal(previous.end, right_words.start) else {
                    return;
                };
                operator
            };
            let Some(words) = self.frame_words(frame) else {
                return;
            };
            self.push_expr(new!(MeksoExpr::Interval {
                left: Box::new(fence_compound(first)),
                operator: Box::new(operator),
                right: Box::new(fence_compound(right)),
                words,
            }));
            return;
        }
        let mut links = Vec::new();
        for _ in &node.0.links {
            // The connective words lie between two operands.
            let Some((operand, words)) = children
                .expr()
                .and_then(|operand| operand.words().map(|words| (operand, words)))
            else {
                return self.fail();
            };
            let Some(connective) = self.literal(previous.end, words.start) else {
                return;
            };
            links.push((vec![connective], operand));
            previous = words;
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_reduced(words, linked_row(Vec::new(), first, links));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_bound_mekso_operand(&mut self, node: &'tree model::BoundMeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::bound_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(right_words)) = (self.words_of(&left), self.words_of(&right))
        else {
            return;
        };
        let Some((connective, bo)) = self.bound_connective(left_words, right_words) else {
            return;
        };
        self.push_reduced(
            words,
            linked_row(Vec::new(), left, vec![(vec![connective, bo], right)]),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_forethought_mekso_operand(
        &mut self,
        node: &'tree model::ForethoughtMeksoOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::forethought_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(right_words)) = (self.words_of(&left), self.words_of(&right))
        else {
            return;
        };
        let Some((gek, gik)) = self.forethought_words(words, left_words, right_words) else {
            return;
        };
        self.push_reduced(words, forethought(gek, left, gik, right));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_forethought_mex_operand(
        &mut self,
        node: &'tree model::ExpForethoughtMexOperandSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_forethought_mex_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.expr(), children.expr()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let (Some(left_words), Some(right_words)) = (self.words_of(&left), self.words_of(&right))
        else {
            return;
        };
        let Some((gek, gik)) = self.forethought_words(words, left_words, right_words) else {
            return;
        };
        self.push_reduced(words, forethought(gek, left, gik, right));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_lahe_qualified_mekso_operand(
        &mut self,
        node: &'tree model::LaheQualifiedMeksoOperandSyntax,
    ) {
        self.reduce_named_group(|this| model::walk::lahe_qualified_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_qualified_mekso_operand(&mut self, node: &'tree model::QualifiedMeksoOperandSyntax) {
        self.reduce_named_group(|this| model::walk::qualified_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_scalar_negated_mekso_operand(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperandSyntax,
    ) {
        self.reduce_named_group(|this| model::walk::scalar_negated_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_nahe_bo_mex_operand(&mut self, node: &'tree model::ExpNaheBoMexOperandSyntax) {
        self.reduce_named_group(|this| model::walk::exp_nahe_bo_mex_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_nahe_mex_operand(&mut self, node: &'tree model::ExpNaheMexOperandSyntax) {
        self.reduce_named_group(|this| model::walk::exp_nahe_mex_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_lahe_mex_operand(&mut self, node: &'tree model::ExpLaheMexOperandSyntax) {
        self.reduce_named_group(|this| model::walk::exp_lahe_mex_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_sumti_mekso_operand(&mut self, node: &'tree model::SumtiMeksoOperandSyntax) {
        self.reduce_prose_group(|this| model::walk::sumti_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_selbri_mekso_operand(&mut self, node: &'tree model::SelbriMeksoOperandSyntax) {
        self.reduce_prose_group(|this| model::walk::selbri_mekso_operand(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_parenthesized_mex(&mut self, node: &'tree model::ExpParenthesizedMexSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_parenthesized_mex(self, node);
        self.reduce_written_group(frame);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_array_mekso_operand(&mut self, node: &'tree model::ArrayMeksoOperandSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::array_mekso_operand(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, node.expressions.len()) else {
            return;
        };
        let mut elements = Vec::with_capacity(node.expressions.len());
        for _ in 0..node.expressions.len() {
            let Some(element) = children.expr() else {
                return self.fail();
            };
            elements.push(element);
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_expr(new!(MeksoExpr::Vector { elements, words }));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_primitive_mekso_operator(&mut self, node: &'tree model::PrimitiveMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::primitive_mekso_operator(self, node);
        if !self.building() || self.children(frame.base, 0).is_none() {
            return;
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some(word) = self.literal(words.start, words.end) else {
            return;
        };
        let kind = OperatorKind::of_token(&node.0.value);
        self.push(Value::Operator(new!(SpannedOperator { kind, word, words })));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_experimental_connective_mekso_operator(
        &mut self,
        node: &'tree model::ExperimentalConnectiveMeksoOperatorSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::experimental_connective_mekso_operator(self, node);
        if !self.building() || self.children(frame.base, 0).is_none() {
            return;
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some(display) = self.literal(words.start, words.end) else {
            return;
        };
        self.push_named_operator(words, display);
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_converted_mekso_operator(&mut self, node: &'tree model::ConvertedMeksoOperatorSyntax) {
        self.reduce_prefixed_operator(|this| model::walk::converted_mekso_operator(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_scalar_negated_mekso_operator(
        &mut self,
        node: &'tree model::ScalarNegatedMeksoOperatorSyntax,
    ) {
        self.reduce_prefixed_operator(|this| {
            model::walk::scalar_negated_mekso_operator(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_grouped_mekso_operator(&mut self, node: &'tree model::GroupedMeksoOperatorSyntax) {
        self.reduce_prefixed_operator(|this| model::walk::grouped_mekso_operator(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_selbri_mekso_operator(&mut self, node: &'tree model::SelbriMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::selbri_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.prose())
        else {
            return self.fail();
        };
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        let Some(introducer) = self.word_literals(words.start, body_words.start) else {
            return;
        };
        self.push_named_operator(
            words,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
                words,
            }),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_operand_mekso_operator(&mut self, node: &'tree model::OperandMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::operand_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        // A MAhO operator shows as a named group around its operand (§2.2).
        // A simple letter name, by its syntax, may name the function of a
        // bare call: the call decides that when it takes its head.
        let letter_name = matches!(body.as_data(), data!(MeksoExpr::Identifier { .. }))
            && SimpleLetterName::of(&node.mekso);
        let Some(introducer) = self.word_literals(words.start, body_words.start) else {
            return;
        };
        let display = new!(MeksoExpr::NamedGroup {
            introducer: Box::new(introducer),
            body: Box::new(body),
            words,
        });
        let kind = if letter_name {
            OperatorKind::LetterFunction
        } else {
            OperatorKind::Named
        };
        self.push(Value::Operator(new!(SpannedOperator {
            kind,
            word: display,
            words,
        })));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_bound_mekso_operator(&mut self, node: &'tree model::BoundMeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::bound_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.operator(), children.operator()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some((connective, bo)) = self.bound_connective(left.words, right.words) else {
            return;
        };
        self.push_named_operator(
            words,
            parenthesized(row(vec![
                left.into_display(),
                new!(MeksoExpr::Space),
                connective,
                new!(MeksoExpr::Space),
                bo,
                new!(MeksoExpr::Space),
                right.into_display(),
            ])),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_forethought_mekso_operator(
        &mut self,
        node: &'tree model::ForethoughtMeksoOperatorSyntax,
    ) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::forethought_mekso_operator(self, node);
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 2) else {
            return;
        };
        let (Some(left), Some(right)) = (children.operator(), children.operator()) else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some((guhek, gik)) = self.forethought_words(words, left.words, right.words) else {
            return;
        };
        self.push_named_operator(
            words,
            forethought(guhek, left.into_display(), gik, right.into_display()),
        );
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_mekso_operator(&mut self, node: &'tree model::MeksoOperatorSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::mekso_operator(self, node);
        if !self.building() || node.continuations.is_empty() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 1 + node.continuations.len()) else {
            return;
        };
        let Some(leading) = children.operator() else {
            return self.fail();
        };
        let mut previous = leading.words;
        let mut items = vec![leading.into_display()];
        for continuation in &node.continuations {
            let Some(operator) = children.operator() else {
                return self.fail();
            };
            let operator_words = operator.words;
            items.push(new!(MeksoExpr::Space));
            match &**continuation {
                model::MeksoOperatorContinuationSyntax::AfterthoughtMeksoOperatorContinuation(
                    _,
                ) => {
                    let Some(connective) = self.literal(previous.end, operator_words.start) else {
                        return;
                    };
                    items.push(connective);
                    items.push(new!(MeksoExpr::Space));
                    items.push(operator.into_display());
                    previous = operator_words;
                }
                model::MeksoOperatorContinuationSyntax::GroupedMeksoOperatorContinuation(part) => {
                    // `ke` stands right before the operator, because a
                    // candidate holds no free modifier, and a written `ke'e`
                    // right after it. The pair replaces both.
                    let ke = operator_words.start - 1;
                    let Some(connective) = self.literal(previous.end, ke) else {
                        return;
                    };
                    let group = new!(WordSpan {
                        start: ke,
                        end: operator_words.end + usize::from(part.kehe.is_some()),
                    });
                    items.push(connective);
                    items.push(new!(MeksoExpr::Space));
                    items.push(written_parentheses(group, operator.into_display()));
                    previous = group;
                }
            }
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_named_operator(words, parenthesized(row(items)));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_rp_parts(&mut self, node: &'tree model::ExpRpPartsSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::exp_rp_parts(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + 2 * node.tails.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let null_place = children.values.len() == 1 && children.starts_with_null();
        match fold_postfix(children) {
            Some(expression) => self.push_operand(expression.with_words(words), null_place),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_reverse_polish_parts(&mut self, node: &'tree model::ReversePolishPartsSyntax) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        model::walk::reverse_polish_parts(self, node);
        if !self.building() {
            return;
        }
        let Some(children) = self.children(frame.base, 1 + 2 * node.tails.len()) else {
            return;
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let null_place = children.values.len() == 1 && children.starts_with_null();
        match fold_postfix(children) {
            Some(expression) => self.push_operand(expression.with_words(words), null_place),
            None => self.fail(),
        }
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_exp_reverse_polish_mex(&mut self, node: &'tree model::ExpReversePolishMexSyntax) {
        self.reduce_introduced(|this| model::walk::exp_reverse_polish_mex(this, node));
    }

    #[requires(true)]
    #[ensures(self.mode == old(self.mode))]
    #[ensures(old(self.mode) == Mode::Plain -> self.values.len() == old(self.values.len()))]
    fn walk_reverse_polish_mekso(&mut self, node: &'tree model::ReversePolishMeksoSyntax) {
        self.reduce_introduced(|this| model::walk::reverse_polish_mekso(this, node));
    }
}

impl Projection<'_> {
    /// An XI on a written group may index a conventional function result.
    #[requires(frame.base <= self.values.len() && frame.start <= self.cursor)]
    #[ensures(true)]
    fn reduce_indexed_function_group(&mut self, frame: Frame) {
        if !self.building() {
            return;
        }
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let mut children = self.all_children(frame.base);
        let Some(body) = children.expr() else {
            return self.fail();
        };
        let mut inner = &body;
        while let data!(MeksoExpr::Group { body, .. }) = inner.as_data() {
            inner = body;
        }
        if !matches!(inner.as_data(), data!(MeksoExpr::StandardFunction { .. })) {
            return self.fail_interleaved(None);
        }
        let Some(Value::Index((_, end))) = children.values.as_slice().first() else {
            return self.fail();
        };
        let end = *end;
        let Ok(group_words) = try_new!(WordSpan {
            start: words.start,
            end
        }) else {
            return self.fail();
        };
        let group = written_parentheses(group_words, body);
        self.finish_subscripted(frame, group, children, false);
    }

    #[requires(self.building())]
    #[ensures(self.failed || self.values.len() == old(self.values.len()) + 1)]
    fn reduce_infix(&mut self, words: WordSpan, children: Children) {
        let null_place = children.values.len() == 1 && children.starts_with_null();
        match fold_infix(children) {
            Some(expression) => self.push_operand(expression.with_words(words), null_place),
            None => self.fail(),
        }
    }

    /// `vei ... ve'o`: the pair of parentheses replaces `vei` and a written
    /// `ve'o`. It stays even when the body needs no grouping (§2).
    #[requires(true)]
    #[ensures(true)]
    fn reduce_written_group(&mut self, frame: Frame) {
        if !self.building() {
            return;
        }
        let Some(mut children) = self.children(frame.base, 1) else {
            return;
        };
        let null_place = children.starts_with_null();
        let Some(body) = children.expr() else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_operand(written_parentheses(words, body), null_place);
    }

    /// Build one XI that the innermost base attaches: its argument reduces
    /// to exactly one expression, which becomes one index value for that
    /// base alone. A modifier of the XI word itself is owned by no base, so it
    /// fails the build by interleaving.
    #[requires(self.mode == Mode::Build && is_xi(node))]
    #[ensures(self.failed || self.error.is_some() || self.values.len() == old(self.values.len()) + 1)]
    fn attached_index(&mut self, node: &model::FreeModifierSyntax) {
        let frame = self.frame();
        model::walk::free_modifier(self, node);
        if !self.building() {
            return;
        }
        let Some(index) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push(Value::Index((index, frame.start)));
    }

    /// Build-mode walk of a base: the modifiers that its own
    /// fields attach are the only ones that `walk` may read as indices.
    #[requires(self.mode == Mode::Build)]
    #[ensures(self.attachments.frames.len() == old(self.attachments.frames.len()))]
    fn within_base<'a>(
        &mut self,
        modifiers: impl Iterator<Item = &'a model::FreeModifierSyntax>,
        walk: impl FnOnce(&mut Self),
    ) {
        self.attachments.enter(modifiers);
        walk(self);
        self.attachments.leave();
    }

    /// Attach the XI subscripts of a number or letter base (§2.1). The base
    /// reads exactly the index values of the XI that its own fields attach,
    /// and consecutive indices nest to the right, so they fold from the
    /// right. Every attachment fences its base when the base needs it, and
    /// each argument stays as it was built: a cardinal, a radix numeral, a
    /// signed value or a group is never taken apart.
    #[requires(frame.base <= self.values.len() && frame.start <= self.cursor)]
    #[ensures(self.failed || self.error.is_some() || self.values.len() == frame.base + 1)]
    fn reduce_subscripted(&mut self, frame: Frame) {
        if !self.building() {
            return;
        }
        let mut children = self.all_children(frame.base);
        let null_place = children.starts_with_null();
        let Some(mut base) = children.expr() else {
            return self.fail();
        };
        if children.values.len() > 0
            && let data!(MeksoExpr::Identifier { name, words, .. }) = base.as_data()
            && matches!(
                ReservedNotation::for_text(&name.text()),
                Some(ReservedNotation::Differential | ReservedNotation::Derivative)
            )
        {
            base = new!(MeksoExpr::Literal {
                parts: vec![name.spelling.join(" ")],
                words: *words,
            });
        }
        self.finish_subscripted(frame, base, children, null_place);
    }

    /// Fold the indices already read by a base, keeping its null status.
    #[requires(frame.base <= self.values.len() && frame.start <= self.cursor && base.words().is_some())]
    #[ensures(true)]
    fn finish_subscripted(
        &mut self,
        frame: Frame,
        base: MeksoExpr,
        children: Children,
        null_place: bool,
    ) {
        // The base reads exactly the XI arguments that its own modifier
        // lists attach, each as one index value, in source order.
        let mut scripts = Vec::with_capacity(children.values.len() + 1);
        scripts.push(base);
        for value in children.values {
            let Value::Index((index, _)) = value else {
                return self.fail();
            };
            scripts.push(index);
        }
        let Some(mut expression) = scripts.pop() else {
            return self.fail();
        };
        while let Some(base) = scripts.pop() {
            let words = span(&base, &expression);
            expression = new!(MeksoExpr::Index {
                kind: IndexKind::Subscript,
                base: Box::new(script_base(base)),
                index: Box::new(expression),
                words,
            });
        }
        // The result also stands for a BOI after the base or the last index
        // (§4). A candidate rooted here has an index: without one, the plain
        // walk leaves the BOI outside the formula.
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        self.push_operand(expression.with_words(words), null_place);
    }

    /// A qualifier word before one operand: `la'e`, `na'e bo`, a scalar
    /// negator. Each qualifier word stays a separate literal.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_named_group(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        self.push_named_group(frame, body);
    }

    /// A MOhE sumti or a NIhE selbri as an operand.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_prose_group(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.prose())
        else {
            return self.fail();
        };
        self.push_named_group(frame, body);
    }

    /// The words before `body` introduce it, and a closer after it is
    /// absorbed.
    #[requires(self.building())]
    #[ensures(true)]
    fn push_named_group(&mut self, frame: Frame, body: MeksoExpr) {
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        let Some(introducer) = self.word_literals(words.start, body_words.start) else {
            return;
        };
        self.push_reduced(
            words,
            new!(MeksoExpr::NamedGroup {
                introducer: Box::new(introducer),
                body: Box::new(body),
                words,
            }),
        );
    }

    /// A word before one operator: `se`, a scalar negator, `ke`. A `ke'e`
    /// after the operator is absorbed.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_prefixed_operator(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(inner) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.operator())
        else {
            return self.fail();
        };
        let Some(words) = self.frame_words(frame) else {
            return;
        };
        let Some(word) = self.word_literals(words.start, inner.words.start) else {
            return;
        };
        self.push_named_operator(
            words,
            parenthesized(row(vec![
                word,
                new!(MeksoExpr::Space),
                inner.into_display(),
            ])),
        );
    }

    /// A reverse Polish expression after its `fu'a`.
    #[requires(true)]
    #[ensures(true)]
    fn reduce_introduced(&mut self, descend: impl FnOnce(&mut Self)) {
        if self.abandoned() {
            return;
        }
        let frame = self.frame();
        descend(self);
        if !self.building() {
            return;
        }
        let Some(body) = self
            .children(frame.base, 1)
            .and_then(|mut children| children.expr())
        else {
            return self.fail();
        };
        let (Some(words), Some(body_words)) = (self.frame_words(frame), self.words_of(&body))
        else {
            return;
        };
        let Some(introducer) = self.word_literals(words.start, body_words.start) else {
            return;
        };
        self.push_reduced(words, row(vec![introducer, new!(MeksoExpr::Space), body]));
    }
}

/// One entry-role node of a recovered tree, in pre-order: whether its subtree
/// holds no recovery item, and how many entry-role nodes lie inside it.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct RoleRecord {
    role: EntryRole,
    clean: bool,
    descendants: usize,
}

/// The pre-pass over a recovered tree. One walk records every entry role, so
/// the projection converts each largest clean subtree once instead of trying
/// a copy of every candidate.
#[invariant(true)]
#[derive(Default)]
struct RecoveredRoles {
    records: Vec<RoleRecord>,
    /// Recovery items seen so far.
    items: usize,
}

impl RecoveredRoles {
    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn record(&mut self, role: EntryRole, descend: impl FnOnce(&mut Self)) {
        let index = self.records.len();
        let items = self.items;
        self.records.push(RoleRecord {
            role,
            clean: true,
            descendants: 0,
        });
        descend(self);
        let descendants = self.records.len() - index - 1;
        self.records[index] = RoleRecord {
            role,
            clean: self.items == items,
            descendants,
        };
    }
}

impl<'tree> recovered::TreeWalker<'tree> for RecoveredRoles {
    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_bridi(&mut self, node: &'tree recovered::BridiSyntax) {
        self.record(EntryRole::Bridi, |this| recovered::walk::bridi(this, node));
    }

    #[requires(true)]
    #[ensures(self.items == old(self.items) + 1)]
    fn walk_recovered_error(&mut self, _item: &'tree jbotci_syntax::SyntaxRecoveryItem) {
        self.items += 1;
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_plain_bridi(&mut self, node: &'tree recovered::PlainBridiSyntax) {
        self.record(EntryRole::PlainBridi, |this| {
            recovered::walk::plain_bridi(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_mekso(&mut self, node: &'tree recovered::MeksoSyntax) {
        self.record(EntryRole::Mekso, |this| recovered::walk::mekso(this, node));
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_number_words(&mut self, node: &'tree recovered::NumberWordsSyntax) {
        self.record(EntryRole::NumberWords, |this| {
            recovered::walk::number_words(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_letter_string(&mut self, node: &'tree recovered::LetterStringSyntax) {
        self.record(EntryRole::LetterString, |this| {
            recovered::walk::letter_string(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_number_or_letter_words(&mut self, node: &'tree recovered::NumberOrLetterWordsSyntax) {
        self.record(EntryRole::NumberOrLetterWords, |this| {
            recovered::walk::number_or_letter_words(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_pa_run_quantifier(&mut self, node: &'tree recovered::PaRunQuantifierSyntax) {
        self.record(EntryRole::PaRunQuantifier, |this| {
            recovered::walk::pa_run_quantifier(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_number_mekso(&mut self, node: &'tree recovered::NumberMeksoSyntax) {
        self.record(EntryRole::NumberMekso, |this| {
            recovered::walk::number_mekso(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree recovered::LerfuStringMeksoSyntax) {
        self.record(EntryRole::LerfuStringMekso, |this| {
            recovered::walk::lerfu_string_mekso(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree recovered::LerfuStringSumtiSyntax) {
        self.record(EntryRole::LerfuStringSumti, |this| {
            recovered::walk::lerfu_string_sumti(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_mekso_quantifier(&mut self, node: &'tree recovered::MeksoQuantifierSyntax) {
        self.record(EntryRole::MeksoQuantifier, |this| {
            recovered::walk::mekso_quantifier(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree recovered::ExpMeksoQuantifierSyntax) {
        self.record(EntryRole::ExpMeksoQuantifier, |this| {
            recovered::walk::exp_mekso_quantifier(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        node: &'tree recovered::ParenthesizedMeksoOperandSyntax,
    ) {
        self.record(EntryRole::ParenthesizedMeksoOperand, |this| {
            recovered::walk::parenthesized_mekso_operand(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree recovered::AtomicMeksoOperatorSyntax) {
        self.record(EntryRole::AtomicMeksoOperator, |this| {
            recovered::walk::atomic_mekso_operator(this, node)
        });
    }

    #[requires(true)]
    #[ensures(self.records.len() > old(self.records.len()))]
    fn walk_exp_mex2(&mut self, node: &'tree recovered::ExpMex2Syntax) {
        self.record(EntryRole::ExpMex2, |this| {
            recovered::walk::exp_mex2(this, node)
        });
    }
}

/// The recovered walker. Outside a clean entry role it moves over the words
/// and recovery items in plain mode. At the first entry role without recovery
/// items it converts that subtree to the strict model once, and the strict
/// walker projects all of it. Its fields change on every event, so the bound
/// on `next_role` is stated on `visit`.
#[invariant(true)]
struct RecoveredProjection<'o> {
    inner: Projection<'o>,
    roles: Vec<RoleRecord>,
    /// The record of the next entry role in pre-order.
    next_role: usize,
}

impl RecoveredProjection<'_> {
    /// Visit one entry role. A clean subtree goes to the strict walker, which
    /// tries a formula and descends exactly as for a strict tree. Any other
    /// subtree runs `descend`.
    #[requires(self.inner.mode == Mode::Plain && self.next_role <= self.roles.len())]
    #[ensures(self.inner.mode == Mode::Plain && self.next_role <= self.roles.len())]
    fn visit<T: RecoveredMeksoNode>(
        &mut self,
        role: EntryRole,
        node: &T,
        descend: impl FnOnce(&mut Self),
    ) {
        let Some(record) = self
            .roles
            .get(self.next_role)
            .copied()
            .filter(|record| record.role == role)
        else {
            self.inner.error.get_or_insert_with(|| {
                OutputError::Render(
                    "mekso projection lost its place in the recovered tree".to_owned(),
                )
            });
            return;
        };
        if record.clean
            && let Ok(valid) = node.clone().into_valid()
        {
            self.next_role += 1 + record.descendants;
            model::TreeWalkable::walk_with(&valid, &mut self.inner);
            return;
        }
        self.next_role += 1;
        descend(self);
    }

    /// Descend into a mekso entry that holds recovery items. Its shape is
    /// unknown, so it renders in source order down to its operands, as after
    /// an interleaving failure (§4). Every written marker of the broken
    /// clause, such as a BOI, stays visible in normal view.
    #[requires(self.inner.mode == Mode::Plain)]
    #[ensures(self.inner.math_depth == old(self.inner.math_depth) && self.inner.source_order == old(self.inner.source_order))]
    fn descend_math(&mut self, descend: impl FnOnce(&mut Self)) {
        self.inner.math_depth += 1;
        self.inner.source_order += 1;
        descend(self);
        self.inner.source_order -= 1;
        self.inner.math_depth -= 1;
    }

    /// The recovered counterpart of `Projection::outside_math`: a sumti, a
    /// selbri or a free modifier other than XI starts outside every mekso.
    #[requires(self.inner.mode == Mode::Plain)]
    #[ensures(self.inner.math_depth == old(self.inner.math_depth) && self.inner.operator_words == old(self.inner.operator_words) && self.inner.source_order == old(self.inner.source_order))]
    fn outside_math(&mut self, descend: impl FnOnce(&mut Self)) {
        let saved = (
            self.inner.math_depth,
            self.inner.operator_words,
            self.inner.source_order,
        );
        self.inner.math_depth = 0;
        self.inner.operator_words = 0;
        self.inner.source_order = 0;
        descend(self);
        (
            self.inner.math_depth,
            self.inner.operator_words,
            self.inner.source_order,
        ) = saved;
    }
}

/// Whether a recovered letter sumti is mixed or indexed, as in the strict
/// walk: its letter words hold a digit, or its own modifier list holds an XI
/// (§2.1). Only the letter words are walked.
#[invariant(true)]
#[derive(Default)]
struct RecoveredLetterSumti {
    mathematical: bool,
}

impl RecoveredLetterSumti {
    #[requires(true)]
    #[ensures(true)]
    fn is_mathematical(node: &recovered::LerfuStringSumtiSyntax) -> bool {
        let indexed = node.free_modifiers.payload().iter().any(|modifier| {
            matches!(
                modifier.as_ref(),
                jbotci_tree::Recovered::Valid(modifier)
                    if matches!(**modifier, recovered::FreeModifierSyntax::XiFreeModifier(_))
            )
        });
        let mut shape = Self::default();
        recovered::TreeWalkable::walk_with(&node.words, &mut shape);
        indexed || shape.mathematical
    }
}

impl<'tree> recovered::TreeWalker<'tree> for RecoveredLetterSumti {
    #[requires(true)]
    #[ensures(self.mathematical)]
    fn walk_letter_string_pa_continuation(
        &mut self,
        _node: &'tree recovered::LetterStringPaContinuationSyntax,
    ) {
        self.mathematical = true;
    }
}

#[contract_trait]
trait RecoveredMeksoNode: Clone {
    type Valid: for<'tree> model::TreeWalkable<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn into_valid(self) -> Result<Self::Valid, recovered::RecoveryConversionError>;
}

macro_rules! recovered_mekso_node {
    ($name:ident) => {
        #[contract_trait]
        impl RecoveredMeksoNode for recovered::$name {
            type Valid = model::$name;

            #[requires(true)]
            #[ensures(true)]
            fn into_valid(self) -> Result<Self::Valid, recovered::RecoveryConversionError> {
                self.try_into_valid()
            }
        }
    };
}

recovered_mekso_node!(BridiSyntax);
recovered_mekso_node!(PlainBridiSyntax);
recovered_mekso_node!(MeksoSyntax);
recovered_mekso_node!(NumberWordsSyntax);
recovered_mekso_node!(LetterStringSyntax);
recovered_mekso_node!(NumberOrLetterWordsSyntax);
recovered_mekso_node!(PaRunQuantifierSyntax);
recovered_mekso_node!(NumberMeksoSyntax);
recovered_mekso_node!(LerfuStringMeksoSyntax);
recovered_mekso_node!(LerfuStringSumtiSyntax);
recovered_mekso_node!(MeksoQuantifierSyntax);
recovered_mekso_node!(ExpMeksoQuantifierSyntax);
recovered_mekso_node!(ParenthesizedMeksoOperandSyntax);
recovered_mekso_node!(AtomicMeksoOperatorSyntax);
recovered_mekso_node!(ExpMex2Syntax);

impl<'tree> recovered::TreeWalker<'tree> for RecoveredProjection<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi(&mut self, node: &'tree recovered::BridiSyntax) {
        let inherited = std::mem::take(&mut self.inner.shared_places);
        self.inner.shared_places = inherited;
        self.visit(EntryRole::Bridi, node, |this| {
            recovered::walk::bridi(this, node)
        });
        self.inner.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_plain_bridi(&mut self, node: &'tree recovered::PlainBridiSyntax) {
        self.visit(EntryRole::PlainBridi, node, |this| {
            recovered::walk::plain_bridi(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_with_leading_terms(
        &mut self,
        node: &'tree recovered::BridiWithLeadingTermsSyntax,
    ) {
        let _ = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.leading_terms, self);
        recovered::TreeWalkable::walk_with(&node.cu, self);
        self.inner.shared_places = true;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bare_cu_bridi(&mut self, node: &'tree recovered::BareCuBridiSyntax) {
        let inherited = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.cu, self);
        self.inner.shared_places = inherited;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_trailed_bridi(&mut self, node: &'tree recovered::ExpTrailedBridiSyntax) {
        let inherited = std::mem::take(&mut self.inner.shared_places);
        self.inner.shared_places = inherited;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailers, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri_simple_bridi_tail(
        &mut self,
        node: &'tree recovered::SelbriSimpleBridiTailSyntax,
    ) {
        let _ = std::mem::take(&mut self.inner.shared_places);
        recovered::walk::selbri_simple_bridi_tail(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri_simple_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree recovered::SelbriSimpleBridiTailWithoutTailTermsSyntax,
    ) {
        let _ = std::mem::take(&mut self.inner.shared_places);
        recovered::walk::selbri_simple_bridi_tail_without_tail_terms(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_prefixed_simple_bridi_tail(
        &mut self,
        node: &'tree recovered::ExpPrefixedSimpleBridiTailSyntax,
    ) {
        let _ = std::mem::take(&mut self.inner.shared_places);
        recovered::walk::exp_prefixed_simple_bridi_tail(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_prefixed_simple_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree recovered::ExpPrefixedSimpleBridiTailWithoutTailTermsSyntax,
    ) {
        let _ = std::mem::take(&mut self.inner.shared_places);
        recovered::walk::exp_prefixed_simple_bridi_tail_without_tail_terms(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_forethought_bridi_connection(
        &mut self,
        node: &'tree recovered::ForethoughtBridiConnectionSyntax,
    ) {
        let inherited = std::mem::take(&mut self.inner.shared_places);
        self.inner.shared_places = inherited;
        recovered::walk::forethought_bridi_connection(self, node);
        self.inner.shared_places = false;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_direct_forethought_bridi_connection(
        &mut self,
        node: &'tree recovered::DirectForethoughtBridiConnectionSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places)
            || !node.tail_terms.is_clean()
            || !node.tail_terms.payload().is_empty();
        recovered::TreeWalkable::walk_with(&node.gek, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first_branch, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.tail_terms, self);
        recovered::TreeWalkable::walk_with(&node.vau, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_forethought_bridi_branch(
        &mut self,
        node: &'tree recovered::ForethoughtBridiBranchSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.gik, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.branch, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_prenex_subbridi(&mut self, node: &'tree recovered::PrenexSubbridiSyntax) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.prenex_terms, self);
        recovered::TreeWalkable::walk_with(&node.zohu, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.inner_subbridi, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_grouped_forethought_bridi_connection(
        &mut self,
        node: &'tree recovered::GroupedForethoughtBridiConnectionSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.tense_modals, self);
        recovered::TreeWalkable::walk_with(&node.ke, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.inner, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.kehe, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_negated_forethought_bridi_connection(
        &mut self,
        node: &'tree recovered::NegatedForethoughtBridiConnectionSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.na, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.inner, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_direct_forethought_bridi_connection_without_tail_terms(
        &mut self,
        node: &'tree recovered::DirectForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.gek, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first_branch, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.vau, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_grouped_forethought_bridi_connection_without_tail_terms(
        &mut self,
        node: &'tree recovered::GroupedForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.tense_modals, self);
        recovered::TreeWalkable::walk_with(&node.ke, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.inner, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.kehe, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_negated_forethought_bridi_connection_without_tail_terms(
        &mut self,
        node: &'tree recovered::NegatedForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.na, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.inner, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_connected_bridi_tail(
        &mut self,
        node: &'tree recovered::ExpIntervalConnectedBridiTailSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first_joint, self);
        self.inner.shared_places = false;
        for error in node.further_joints.prefix() {
            recovered::TreeWalker::walk_recovered_error(self, error.item());
        }
        for joint in node.further_joints.payload() {
            self.inner.shared_places = shared;
            recovered::TreeWalkable::walk_with(joint, self);
        }
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_bo_bridi_tail_joint(
        &mut self,
        node: &'tree recovered::ExpIntervalBoBridiTailJointSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        recovered::TreeWalkable::walk_with(&node.tense_modal, self);
        recovered::TreeWalkable::walk_with(&node.bo, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_ke_bridi_tail_joint(
        &mut self,
        node: &'tree recovered::ExpIntervalKeBridiTailJointSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        recovered::TreeWalkable::walk_with(&node.tense_modal, self);
        recovered::TreeWalkable::walk_with(&node.ke, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.kehe, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_flat_bridi_tail_joint(
        &mut self,
        node: &'tree recovered::ExpIntervalFlatBridiTailJointSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_interval_bo_led_bridi_tail_joints(
        &mut self,
        node: &'tree recovered::ExpIntervalBoLedBridiTailJointsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bo_joint, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.ke_joint, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_with_possible_tail_terms(
        &mut self,
        node: &'tree recovered::BridiTailWithPossibleTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places)
            || node
                .ke_continuation
                .payload()
                .as_ref()
                .is_some_and(|joint| match joint.as_ref() {
                    jbotci_tree::Recovered::Valid(joint) => {
                        !joint.tail_terms.is_clean() || !joint.tail_terms.payload().is_empty()
                    }
                    jbotci_tree::Recovered::Error(_) => false,
                });
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.ke_continuation, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree recovered::BridiTailWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places)
            || node
                .ke_continuation
                .payload()
                .as_ref()
                .is_some_and(|joint| match joint.as_ref() {
                    jbotci_tree::Recovered::Valid(joint) => {
                        !joint.tail_terms.is_clean() || !joint.tail_terms.payload().is_empty()
                    }
                    jbotci_tree::Recovered::Error(_) => false,
                });
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.ke_continuation, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_afterthought_bridi_tail(
        &mut self,
        node: &'tree recovered::AfterthoughtBridiTailSyntax,
    ) {
        let inherited = std::mem::take(&mut self.inner.shared_places);
        let chain = &node.0;
        for error in chain.prefix() {
            recovered::TreeWalker::walk_recovered_error(self, error.item());
        }
        let chain = chain.payload();
        let last_shared = chain.links.iter().rposition(|joint| match joint.as_ref() {
            jbotci_tree::Recovered::Valid(joint) => {
                !joint.tail_terms.is_clean() || !joint.tail_terms.payload().is_empty()
            }
            jbotci_tree::Recovered::Error(_) => false,
        });
        self.inner.shared_places = inherited || last_shared.is_some();
        recovered::TreeWalkable::walk_with(&chain.first, self);
        for (index, link) in chain.links.iter().enumerate() {
            self.inner.shared_places = inherited || last_shared.is_some_and(|last| index <= last);
            recovered::TreeWalkable::walk_with(link, self);
        }
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.1, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_continuation(
        &mut self,
        node: &'tree recovered::BridiTailContinuationSyntax,
    ) {
        let inherited = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        self.inner.shared_places = inherited;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.tail_terms, self);
        recovered::TreeWalkable::walk_with(&node.vau, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_gihek_bridi_tail_ke_continuation(
        &mut self,
        node: &'tree recovered::GihekBridiTailKeContinuationSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        recovered::TreeWalkable::walk_with(&node.tense_modal, self);
        recovered::TreeWalkable::walk_with(&node.ke, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.kehe, self);
        recovered::TreeWalkable::walk_with(&node.tail_terms, self);
        recovered::TreeWalkable::walk_with(&node.vau, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_bo_joint(&mut self, node: &'tree recovered::BridiTailBoJointSyntax) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        recovered::TreeWalkable::walk_with(&node.tense_modal, self);
        recovered::TreeWalkable::walk_with(&node.bo, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.tail_terms, self);
        recovered::TreeWalkable::walk_with(&node.vau, self);
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bo_grouped_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree recovered::BoGroupedBridiTailWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.cu, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bo_continuation, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_bo_joint_without_tail_terms(
        &mut self,
        node: &'tree recovered::BridiTailBoJointWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        recovered::TreeWalkable::walk_with(&node.tense_modal, self);
        recovered::TreeWalkable::walk_with(&node.bo, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_tail_continuation_without_tail_terms(
        &mut self,
        node: &'tree recovered::BridiTailContinuationWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        recovered::TreeWalkable::walk_with(&node.connective, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bridi_tail, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_afterthought_bridi_tail_without_tail_terms(
        &mut self,
        node: &'tree recovered::AfterthoughtBridiTailWithoutTailTermsSyntax,
    ) {
        let shared = std::mem::take(&mut self.inner.shared_places);
        for error in node.0.prefix() {
            recovered::TreeWalker::walk_recovered_error(self, error.item());
        }
        let chain = node.0.payload();
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&chain.first, self);
        for link in &chain.links {
            self.inner.shared_places = shared;
            recovered::TreeWalkable::walk_with(link, self);
        }
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.1, self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bo_grouped_bridi_tail(&mut self, node: &'tree recovered::BoGroupedBridiTailSyntax) {
        let shared = std::mem::take(&mut self.inner.shared_places)
            || node
                .bo_continuation
                .payload()
                .as_ref()
                .is_some_and(|joint| match joint.as_ref() {
                    jbotci_tree::Recovered::Valid(joint) => {
                        !joint.tail_terms.is_clean() || !joint.tail_terms.payload().is_empty()
                    }
                    jbotci_tree::Recovered::Error(_) => false,
                });
        recovered::TreeWalkable::walk_with(&node.cu, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.first, self);
        self.inner.shared_places = shared;
        recovered::TreeWalkable::walk_with(&node.bo_continuation, self);
        self.inner.shared_places = false;
        recovered::TreeWalkable::walk_with(&node.trailing, self);
    }
    #[requires(true)]
    #[ensures(self.inner.math_depth == old(self.inner.math_depth))]
    fn walk_sumti(&mut self, node: &'tree recovered::SumtiSyntax) {
        self.outside_math(|this| recovered::walk::sumti(this, node));
    }

    #[requires(true)]
    #[ensures(self.inner.math_depth == old(self.inner.math_depth))]
    fn walk_selbri(&mut self, node: &'tree recovered::SelbriSyntax) {
        self.outside_math(|this| recovered::walk::selbri(this, node));
    }

    #[requires(true)]
    #[ensures(self.inner.error.is_some() || self.inner.cursor > old(self.inner.cursor))]
    fn walk_atom(&mut self, _atom: recovered::AtomRef<'tree>) {
        #[cfg(test)]
        {
            self.inner.work.tokens += 1;
        }
        self.inner.advance();
    }

    /// A recovery item takes the next occurrence when plain wrote it as a
    /// recovery occurrence. Plain keeps only one of several equal zero-width
    /// markers in a row, and nothing but supplied terminators lies between
    /// such markers, so reading plain's record keeps the two walks in step.
    #[requires(true)]
    #[ensures(self.inner.cursor >= old(self.inner.cursor))]
    fn walk_recovered_error(&mut self, _item: &'tree jbotci_syntax::SyntaxRecoveryItem) {
        if self
            .inner
            .next_word()
            .is_some_and(|index| self.inner.occurrences[index].is_recovery_item())
        {
            self.inner.advance();
        }
    }

    // A recovery item inside a mekso fails its compact form, so the walk
    // descends with a letter string counted as mathematical. Such a mekso
    // keeps no operator words (§4): the shape of a chain with recovery items
    // is unknown.
    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso(&mut self, node: &'tree recovered::MeksoSyntax) {
        self.visit(EntryRole::Mekso, node, |this| {
            this.descend_math(|this| recovered::walk::mekso(this, node))
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_words(&mut self, node: &'tree recovered::NumberWordsSyntax) {
        self.visit(EntryRole::NumberWords, node, |this| {
            recovered::walk::number_words(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_letter_string(&mut self, node: &'tree recovered::LetterStringSyntax) {
        self.visit(EntryRole::LetterString, node, |this| {
            recovered::walk::letter_string(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_or_letter_words(&mut self, node: &'tree recovered::NumberOrLetterWordsSyntax) {
        self.visit(EntryRole::NumberOrLetterWords, node, |this| {
            recovered::walk::number_or_letter_words(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_pa_run_quantifier(&mut self, node: &'tree recovered::PaRunQuantifierSyntax) {
        self.visit(EntryRole::PaRunQuantifier, node, |this| {
            recovered::walk::pa_run_quantifier(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_number_mekso(&mut self, node: &'tree recovered::NumberMeksoSyntax) {
        self.visit(EntryRole::NumberMekso, node, |this| {
            recovered::walk::number_mekso(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_mekso(&mut self, node: &'tree recovered::LerfuStringMeksoSyntax) {
        self.visit(EntryRole::LerfuStringMekso, node, |this| {
            this.descend_math(|this| recovered::walk::lerfu_string_mekso(this, node))
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_lerfu_string_sumti(&mut self, node: &'tree recovered::LerfuStringSumtiSyntax) {
        // As in the strict walk, digits or a subscript give the letters
        // mathematical context, and a pure letter anaphor stays words.
        self.visit(EntryRole::LerfuStringSumti, node, |this| {
            if RecoveredLetterSumti::is_mathematical(node) {
                this.descend_math(|this| recovered::walk::lerfu_string_sumti(this, node));
            } else {
                recovered::walk::lerfu_string_sumti(this, node);
            }
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_free_modifier(&mut self, node: &'tree recovered::FreeModifierSyntax) {
        // An XI subscript stays part of its expression. Any other free
        // modifier holds independent math (§4).
        if matches!(node, recovered::FreeModifierSyntax::XiFreeModifier(_)) {
            recovered::walk::free_modifier(self, node);
        } else {
            self.outside_math(|this| recovered::walk::free_modifier(this, node));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_quantifier(&mut self, node: &'tree recovered::MeksoQuantifierSyntax) {
        self.visit(EntryRole::MeksoQuantifier, node, |this| {
            this.descend_math(|this| recovered::walk::mekso_quantifier(this, node))
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mekso_quantifier(&mut self, node: &'tree recovered::ExpMeksoQuantifierSyntax) {
        self.visit(EntryRole::ExpMeksoQuantifier, node, |this| {
            this.descend_math(|this| recovered::walk::exp_mekso_quantifier(this, node))
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_parenthesized_mekso_operand(
        &mut self,
        node: &'tree recovered::ParenthesizedMeksoOperandSyntax,
    ) {
        self.visit(EntryRole::ParenthesizedMeksoOperand, node, |this| {
            this.descend_math(|this| recovered::walk::parenthesized_mekso_operand(this, node))
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree recovered::AtomicMeksoOperatorSyntax) {
        self.visit(EntryRole::AtomicMeksoOperator, node, |this| {
            recovered::walk::atomic_mekso_operator(this, node)
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_mex2(&mut self, node: &'tree recovered::ExpMex2Syntax) {
        self.visit(EntryRole::ExpMex2, node, |this| {
            this.descend_math(|this| recovered::walk::exp_mex2(this, node))
        });
    }
}

/// Fold `first (operator operand)*` to the left (§2): every continuation takes
/// the accumulated result as its left operand.
#[requires(true)]
#[ensures(true)]
fn fold_infix(mut children: Children) -> Option<MeksoExpr> {
    let mut left_is_null = children.starts_with_null();
    let mut expression = children.expr()?;
    while children.values.len() > 0 {
        let operator = children.operator()?;
        let right_is_null = children.starts_with_null();
        let right = children.expr()?;
        expression = if (left_is_null || right_is_null)
            && matches!(
                operator.kind,
                OperatorKind::Divide | OperatorKind::Logarithm | OperatorKind::Derivative
            ) {
            named_infix(expression, operator.into_data().word, right)
        } else {
            make_infix(expression, operator, right)
        };
        left_is_null = false;
    }
    Some(expression)
}

/// The two standard BIhI productions already enforce the pairing of
/// GAhO. Conversion and negation keep the full connective grouping.
#[requires(true)]
#[ensures(true)]
fn plain_interval_link(link: &model::OperandConnectiveSyntax) -> bool {
    let model::OperandConnectiveSyntax::JoikConnective(joik) = link else {
        return false;
    };
    match joik.as_ref() {
        model::JoikConnectiveSyntax::SimpleIntervalConnective(part) => {
            part.se.is_none() && part.nai.is_none()
        }
        model::JoikConnectiveSyntax::ClosedIntervalConnective(part) => {
            part.se.is_none() && part.nai.is_none()
        }
        _ => false,
    }
}

/// A single unconverted and unnegated set connective, recognized by token identity.
#[requires(true)]
#[ensures(true)]
fn plain_set_link(link: &model::OperandConnectiveSyntax) -> Option<&'static str> {
    let model::OperandConnectiveSyntax::JoikConnective(joik) = link else {
        return None;
    };
    let model::JoikConnectiveSyntax::JoiConnective(part) = joik.as_ref() else {
        return None;
    };
    if part.se.is_some() || part.nai.is_some() {
        return None;
    }
    match part.joi.cmavo() {
        Some(Cmavo::Johe) => Some("∪"),
        Some(Cmavo::Kuha) => Some("∩"),
        _ => None,
    }
}

/// Adjacent operands or a further connective do not delimit a range.
#[requires(true)]
#[ensures(ret.words() == old(expression.words()))]
fn fence_interval(expression: MeksoExpr) -> MeksoExpr {
    if matches!(expression.as_data(), data!(MeksoExpr::Interval { .. })) {
        parenthesized(expression)
    } else {
        expression
    }
}

/// Fold reverse Polish parts: each tail is a right operand and an operator.
#[requires(true)]
#[ensures(true)]
fn fold_postfix(mut children: Children) -> Option<MeksoExpr> {
    let mut left_is_null = children.starts_with_null();
    let mut expression = children.expr()?;
    while children.values.len() > 0 {
        let right_is_null = children.starts_with_null();
        let right = children.expr()?;
        let operator = children.operator()?;
        let operator = if (left_is_null || right_is_null) && operator.kind == OperatorKind::Divide {
            operator.into_data().word
        } else {
            operator.into_display()
        };
        left_is_null = false;
        let words = span(&expression, &operator);
        expression = new!(MeksoExpr::Postfix {
            left: Box::new(fence_interval(expression)),
            right: Box::new(fence_interval(right)),
            operator: Box::new(operator),
            words,
        });
    }
    Some(expression)
}

/// A written pair already bounds the body of a calculus operation.
#[requires(body.words().is_some())]
#[ensures(ret.words() == old(body.words()))]
fn calculus_body(body: MeksoExpr) -> MeksoExpr {
    if matches!(
        body.as_data(),
        data!(MeksoExpr::Group {
            kind: GroupKind::Parentheses,
            ..
        })
    ) {
        body
    } else if matches!(
        body.as_data(),
        data!(MeksoExpr::Group {
            kind: GroupKind::LinearParentheses,
            ..
        })
    ) {
        let data!(MeksoExpr::Group { origin, body, .. }) = body.into_data() else {
            unreachable!("the expression is a group")
        };
        new!(MeksoExpr::Group {
            kind: GroupKind::Parentheses,
            origin,
            body
        })
    } else {
        parenthesized(body)
    }
}

/// The shared variable and range requirements for a sum or integral.
#[requires(true)]
#[ensures(true)]
fn bounded_operator_arguments(arguments: &[MeksoExpr]) -> bool {
    matches!(arguments, [_, variable, range] if variable.is_sum_variable() && range.is_sum_range())
}

/// A derivative has a simple variable and, if written, a valid order.
#[requires(true)]
#[ensures(true)]
fn derivative_arguments(arguments: &[MeksoExpr]) -> bool {
    match arguments {
        [_, variable] => variable.is_sum_variable(),
        [_, variable, order] => variable.is_sum_variable() && order.is_derivative_order(),
        _ => false,
    }
}

/// Construct a calculus expression after the caller has selected its kind.
#[requires(body.words().is_some())]
#[ensures(true)]
fn calculus_expression(
    kind: CalculusKind,
    body: MeksoExpr,
    variable: MeksoExpr,
    parameter: Option<MeksoExpr>,
    words: WordSpan,
    operator_words: WordSpan,
) -> Option<MeksoExpr> {
    try_new!(MeksoExpr::Calculus {
        kind,
        operator_words,
        body: Box::new(calculus_body(body)),
        variable: Box::new(variable),
        parameter: parameter.map(Box::new),
        words,
    })
    .ok()
}

/// An operator applied to its operands in forethought.
#[requires(true)]
#[ensures(true)]
fn reduce_call(mut children: Children) -> Option<MeksoExpr> {
    let mut function = children.operator()?;
    let empty_body = children.starts_with_null();
    let mut has_null = false;
    let mut arguments = Vec::new();
    for value in children.values {
        let argument = match value {
            Value::Expr(argument) => argument,
            Value::Null(argument) => {
                has_null = true;
                argument
            }
            _ => return None,
        };
        arguments.push(argument);
    }
    if has_null
        && matches!(
            function.kind,
            OperatorKind::Divide
                | OperatorKind::Logarithm
                | OperatorKind::Factorial
                | OperatorKind::AbsoluteValue
                | OperatorKind::Integral
                | OperatorKind::Derivative
        )
    {
        function = function.with_data(data! { kind: OperatorKind::Named });
    }
    let calculus_kind = match function.kind {
        OperatorKind::Integral => Some(CalculusKind::Integral),
        OperatorKind::Derivative => Some(CalculusKind::Derivative),
        _ => None,
    };
    if !has_null
        && let Some(kind) = calculus_kind
        && match kind {
            CalculusKind::Integral => bounded_operator_arguments(&arguments),
            CalculusKind::Derivative => derivative_arguments(&arguments),
        }
    {
        let words = WordSpan::through(function.words, arguments.last()?.words()?);
        let mut operands = arguments.into_iter();
        let body = operands.next()?;
        let variable = operands.next()?;
        return calculus_expression(kind, body, variable, operands.next(), words, function.words);
    }
    if !empty_body && function.kind == OperatorKind::Sum && bounded_operator_arguments(&arguments) {
        let [body, variable, range]: [_; 3] = arguments.try_into().expect("three sum arguments");
        let words = WordSpan::through(function.words, range.words()?);
        let body = calculus_body(body);
        return Some(new!(MeksoExpr::Sum {
            body: Box::new(body),
            variable: Box::new(variable),
            range: Box::new(range),
            words,
        }));
    }
    (!arguments.is_empty()).then(|| make_call(function, arguments))
}

/// `ga a gi b` and similar forethought connections keep their words.
#[requires(first.words().is_some() && second.words().is_some())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Group { .. })))]
fn forethought(
    first_word: MeksoExpr,
    first: MeksoExpr,
    second_word: MeksoExpr,
    second: MeksoExpr,
) -> MeksoExpr {
    linked_row(vec![first_word], first, vec![(vec![second_word], second)])
}

/// Build a word-linked row while bounding every exposed operand.
#[requires(first.words().is_some() && !links.is_empty())]
#[ensures(ret.words().is_some())]
fn linked_row(
    prefix: Vec<MeksoExpr>,
    first: MeksoExpr,
    links: Vec<(Vec<MeksoExpr>, MeksoExpr)>,
) -> MeksoExpr {
    let mut items = Vec::new();
    for word in prefix {
        items.push(word);
        items.push(new!(MeksoExpr::Space));
    }
    items.push(fence_compound(first));
    for (words, operand) in links {
        for word in words {
            items.push(new!(MeksoExpr::Space));
            items.push(word);
        }
        items.push(new!(MeksoExpr::Space));
        items.push(fence_compound(operand));
    }
    parenthesized(row(items))
}

/// The items in order. A row stands for the words from its first item to its
/// last, and both stand for words.
#[requires(!items.is_empty())]
#[requires(items[0].words().is_some() && items[items.len() - 1].words().is_some())]
#[ensures(old(items.len()) == 1 || matches!(ret.as_data(), data!(MeksoExpr::Row { .. })))]
fn row(items: Vec<MeksoExpr>) -> MeksoExpr {
    if items.len() == 1 {
        return items.into_iter().next().expect("one row item");
    }
    let words = span(&items[0], &items[items.len() - 1]);
    new!(MeksoExpr::Row { items, words })
}

/// The words from the first word of `first` to the last word of `last`.
#[requires(first.words().is_some_and(|first| last.words().is_some_and(|last| first.start <= last.start && first.end <= last.end)))]
#[ensures(ret.start == first.words().expect("checked").start && ret.end == last.words().expect("checked").end)]
fn span(first: &MeksoExpr, last: &MeksoExpr) -> WordSpan {
    WordSpan::through(
        first.words().expect("the precondition gives words"),
        last.words().expect("the precondition gives words"),
    )
}

/// Parentheses that the notation supplies for reading (§2).
#[requires(body.words().is_some())]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Group { kind: GroupKind::Parentheses, origin: NotationOrigin::Supplied, .. })))]
fn parenthesized(body: MeksoExpr) -> MeksoExpr {
    new!(MeksoExpr::Group {
        kind: GroupKind::Parentheses,
        origin: NotationOrigin::Supplied,
        body: Box::new(body),
    })
}

/// Parentheses that replace the written delimiters of `words`, such as
/// `vei ... ve'o`.
#[requires(body.words().is_some_and(|inner| words.contains(inner)))]
#[ensures(ret.words() == Some(words))]
fn written_parentheses(words: WordSpan, body: MeksoExpr) -> MeksoExpr {
    new!(MeksoExpr::Group {
        kind: GroupKind::Parentheses,
        origin: NotationOrigin::Written { words },
        body: Box::new(body),
    })
}

/// One literal that shows the words of `start..end` as plain shows them, one
/// part per leaf. A leaf that a literal cannot hold gives none.
#[requires(end <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|literal| literal.words().is_some_and(|words| words.start == start && words.end == end)))]
fn occurrence_literal(
    occurrences: &[PlainOccurrence],
    start: usize,
    end: usize,
) -> Option<MeksoExpr> {
    let words = try_new!(WordSpan { start, end }).ok()?;
    let parts = occurrences[start..end]
        .iter()
        .flat_map(|occurrence| &occurrence.leaves)
        .map(|leaf| leaf.text.clone())
        .collect();
    try_new!(MeksoExpr::Literal { parts, words }).ok()
}

/// The words of tokens `range` of a token run that starts at occurrence
/// `first`. A candidate keeps tokens and occurrences one to one.
#[requires(range.start < range.end)]
#[ensures(ret.start == first + range.start && ret.end == first + range.end)]
fn token_words(first: usize, range: std::ops::Range<usize>) -> WordSpan {
    new!(WordSpan {
        start: first + range.start,
        end: first + range.end,
    })
}

#[requires(!text.is_empty())]
#[ensures(ret.words() == Some(words))]
fn numeral(text: String, words: WordSpan) -> MeksoExpr {
    new!(MeksoExpr::Numeral {
        text,
        origin: NotationOrigin::Written { words },
    })
}

/// A numeral that no word stands for, such as the 1 of `su'o` alone (§3.3).
#[requires(!text.is_empty())]
#[ensures(ret.words().is_none())]
fn supplied_numeral(text: String) -> MeksoExpr {
    new!(MeksoExpr::Numeral {
        text,
        origin: NotationOrigin::Supplied,
    })
}

/// A multi-letter name must not read as a retained PA word.
#[requires(words.end <= occurrences.len())]
#[ensures(true)]
fn retained_number_word(name: &Name, words: WordSpan, occurrences: &[PlainOccurrence]) -> bool {
    let text = name.text();
    !name.rest.is_empty()
        && Cmavo::from_text(&text).is_some_and(|word| {
            word.canonical_text() == text
                && word.is_selmaho(Selmaho::Pa)
                && parse_unsigned_pa(&[word], words.start, occurrences).is_none()
        })
}

/// Choose a complete name before any index is attached, preserving its
/// original words when the mathematical sign has another supported meaning.
#[requires(true)]
#[ensures(ret.words() == Some(words))]
fn letter_name_expression(name: Name, words: WordSpan) -> MeksoExpr {
    if name.needs_words() {
        new!(MeksoExpr::Literal {
            parts: vec![name.into_data().spelling.join(" ")],
            words
        })
    } else {
        new!(MeksoExpr::Identifier {
            name,
            upright: false,
            words
        })
    }
}

#[requires(true)]
#[ensures(ret.words()==Some(words))]
fn identifier(base: Base, upright: bool, words: WordSpan) -> MeksoExpr {
    let value = Cased::simple(base, false);
    new!(MeksoExpr::Identifier {
        name: new!(Name {
            first: new!(Letter::Single(value)),
            rest: Vec::new(),
            spelling: vec![value.glyph().to_string()]
        }),
        upright,
        words
    })
}

#[requires(!text.is_empty())]
#[ensures(ret.words() == Some(words))]
fn operator_symbol(text: &str, words: WordSpan) -> MeksoExpr {
    new!(MeksoExpr::Operator {
        text: text.to_owned(),
        words,
    })
}

/// One infix operation of the left fold (§2).
#[requires(left.words().is_some_and(|left| right.words().is_some_and(|right| left.end <= right.start)))]
#[ensures(ret.words().is_some_and(|words| Some(words.start) == old(left.words().map(|left| left.start))
    && Some(words.end) == old(right.words().map(|right| right.end))))]
fn make_infix(left: MeksoExpr, operator: SpannedOperator, right: MeksoExpr) -> MeksoExpr {
    // The operation stands for its operands and the operator word between
    // them.
    let words = span(&left, &right);
    let data!(SpannedOperator {
        kind,
        word,
        words: operator_words
    }) = operator.into_data();
    match kind {
        OperatorKind::Add => chain(left, HorizontalOperator::Add, right),
        OperatorKind::Subtract => chain(left, HorizontalOperator::Subtract, right),
        OperatorKind::Multiply => chain(left, HorizontalOperator::Multiply, right),
        OperatorKind::Ratio => chain(left, HorizontalOperator::Ratio, right),
        OperatorKind::Divide => new!(MeksoExpr::Fraction {
            kind: FractionKind::Division,
            numerator: Box::new(left),
            denominator: Box::new(right),
            words,
        }),
        OperatorKind::Power => new!(MeksoExpr::Power {
            base: Box::new(script_base(left)),
            exponent: Box::new(right),
            words,
        }),
        // `a fe'a b` is the b-th root of a.
        OperatorKind::Root => new!(MeksoExpr::Root {
            radicand: Box::new(left),
            index: Some(Box::new(right)),
            words,
        }),
        OperatorKind::Logarithm => {
            standard_function(StandardFunction::Logarithm, vec![left, right], words)
        }
        OperatorKind::Derivative if right.is_sum_variable() => calculus_expression(
            CalculusKind::Derivative,
            left,
            right,
            None,
            words,
            operator_words,
        )
        .expect("valid derivative operands"),
        OperatorKind::RadixBase => {
            if is_digit_numeral(&left) && is_unsigned_decimal(&right) {
                new!(MeksoExpr::Index {
                    kind: IndexKind::Base,
                    base: Box::new(script_base(left)),
                    index: Box::new(right),
                    words,
                })
            } else {
                named_infix(left, word, right)
            }
        }
        OperatorKind::Sum
        | OperatorKind::Integral
        | OperatorKind::Derivative
        | OperatorKind::Negate
        | OperatorKind::Factorial
        | OperatorKind::AbsoluteValue
        | OperatorKind::LetterFunction
        | OperatorKind::Named => named_infix(left, word, right),
    }
}

/// Extend a flat chain of the same level, or start a new one. The exact fold
/// stays in the model: a coalesced chain is a left fold, and every other child
/// keeps its parentheses.
#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::Chain { .. })))]
fn chain(left: MeksoExpr, operator: HorizontalOperator, right: MeksoExpr) -> MeksoExpr {
    let level = operator.level();
    let words = span(&left, &right);
    let left = if operator == HorizontalOperator::Ratio {
        fence_compound(left)
    } else {
        left
    };
    let right = if operator == HorizontalOperator::Ratio {
        fence_compound(right)
    } else {
        right
    };
    let right = fence_chain_operand(right, level, true);
    match left.into_data() {
        data!(MeksoExpr::Chain {
            first, mut links, ..
        }) if level != 0 && links[0].operator.level() == level => {
            links.push(ChainLink {
                operator,
                operand: right,
            });
            new!(MeksoExpr::Chain {
                first,
                links,
                words
            })
        }
        left => new!(MeksoExpr::Chain {
            first: Box::new(fence_chain_operand(
                MeksoExpr::from_data(left),
                level,
                false
            )),
            links: vec![ChainLink {
                operator,
                operand: right,
            }],
            words,
        }),
    }
}

/// Parentheses for an operand of a chain at `parent_level`. A ratio fences
/// every chain operand (§2: `(1+2) : 3`).
#[requires(parent_level <= 2)]
#[ensures(true)]
fn fence_chain_operand(expression: MeksoExpr, parent_level: u8, right: bool) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Fraction {
            kind: FractionKind::Literal,
            ..
        }) if parent_level != 1 => parenthesized(expression),
        data!(MeksoExpr::Chain { links, .. }) => {
            let child_level = links[0].operator.level();
            if parent_level == 0
                || child_level < parent_level
                || (right && child_level == parent_level)
            {
                parenthesized(expression)
            } else {
                expression
            }
        }
        data!(MeksoExpr::Signed { .. })
        | data!(MeksoExpr::Prefix { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Interval { .. })
        | data!(MeksoExpr::NamedInfix { .. })
        | data!(MeksoExpr::Postfix { .. }) => parenthesized(expression),
        data!(MeksoExpr::Literal { parts, .. }) if parts.len() > 1 => parenthesized(expression),
        _ => expression,
    }
}

/// An operator applied to its operands in forethought. The application
/// stands for the operator, its operands and the words between them.
#[requires(!arguments.is_empty())]
#[requires(arguments.iter().all(|argument| argument.words().is_some_and(|words| function.words.end <= words.start)))]
#[ensures(ret.words().is_some())]
fn make_call(function: SpannedOperator, arguments: Vec<MeksoExpr>) -> MeksoExpr {
    let last = arguments[arguments.len() - 1]
        .words()
        .expect("the precondition gives words");
    let words = WordSpan::through(function.words, last);
    let standard = match function.kind {
        OperatorKind::Logarithm => Some(StandardFunction::Logarithm),
        OperatorKind::Factorial => Some(StandardFunction::Factorial),
        OperatorKind::AbsoluteValue => Some(StandardFunction::AbsoluteValue),
        _ => None,
    };
    if let Some(kind) = standard
        && (arguments.len() == 1 || (kind == StandardFunction::Logarithm && arguments.len() == 2))
    {
        return standard_function(kind, arguments, words);
    }
    if arguments.len() == 1 {
        let argument = arguments.into_iter().next().expect("one argument");
        return if function.kind == OperatorKind::Root {
            new!(MeksoExpr::Root {
                radicand: Box::new(argument),
                index: None,
                words,
            })
        } else if function.kind == OperatorKind::Negate {
            new!(MeksoExpr::Signed {
                sign: MeksoNumberSign::Negative,
                body: Box::new(signed_body(argument)),
                words,
            })
        } else {
            new!(MeksoExpr::Call {
                function: Box::new(function.into_call_head(1)),
                arguments: vec![argument],
                words,
            })
        };
    }
    let arity = arguments.len();
    new!(MeksoExpr::Call {
        function: Box::new(function.into_call_head(arity)),
        arguments,
        words,
    })
}

/// Build conventional notation without losing the source spans of its operands.
#[requires(match kind {
    StandardFunction::Logarithm => (1..=2).contains(&arguments.len()),
    StandardFunction::Factorial | StandardFunction::AbsoluteValue => arguments.len() == 1,
})]
#[requires(arguments.iter().all(|argument| argument.words().is_some_and(|inner| words.contains(inner))))]
#[ensures(ret.words() == Some(words))]
fn standard_function(
    kind: StandardFunction,
    mut arguments: Vec<MeksoExpr>,
    words: WordSpan,
) -> MeksoExpr {
    if kind == StandardFunction::Factorial {
        let argument = arguments.remove(0);
        let argument = if matches!(
            argument.as_data(),
            data!(MeksoExpr::StandardFunction {
                kind: StandardFunction::Factorial,
                ..
            })
        ) {
            parenthesized(argument)
        } else {
            fence_compound(argument)
        };
        arguments.insert(0, argument);
    } else if kind == StandardFunction::AbsoluteValue
        && matches!(
            arguments[0].as_data(),
            data!(MeksoExpr::StandardFunction {
                kind: StandardFunction::AbsoluteValue,
                ..
            })
        )
    {
        let argument = arguments.remove(0);
        arguments.insert(0, parenthesized(argument));
    }
    new!(MeksoExpr::StandardFunction {
        kind,
        arguments,
        words
    })
}

/// A fraction, power or subscript stays bare after a sign.
#[requires(true)]
#[ensures(true)]
fn signed_body(expression: MeksoExpr) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::Row { items, .. })
            if matches!(items.as_slice(), [first, last]
                if matches!(first.as_data(), data!(MeksoExpr::Group { body, .. }) if matches!(body.as_data(), data!(MeksoExpr::Fraction { kind: FractionKind::Literal, .. })))
                    && matches!(last.as_data(), data!(MeksoExpr::Operator { text, .. }) if text == "%")) =>
        {
            expression
        }
        data!(MeksoExpr::Chain { .. })
        | data!(MeksoExpr::Signed { .. })
        | data!(MeksoExpr::Prefix { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Calculus { .. })
        | data!(MeksoExpr::Interval { .. })
        | data!(MeksoExpr::NamedInfix { .. })
        | data!(MeksoExpr::Postfix { .. }) => parenthesized(expression),
        data!(MeksoExpr::Literal { parts, .. }) if parts.len() > 1 => parenthesized(expression),
        _ => expression,
    }
}

#[requires(left.words().is_some_and(|left| operator.words().is_some_and(|operator| left.end <= operator.start))
    && operator.words().is_some_and(|operator| right.words().is_some_and(|right| operator.end <= right.start)))]
#[ensures(matches!(ret.as_data(), data!(MeksoExpr::NamedInfix { .. }))
    && ret.words().is_some_and(|words| Some(words.start) == old(left.words().map(|left| left.start))
        && Some(words.end) == old(right.words().map(|right| right.end))))]
fn named_infix(left: MeksoExpr, operator: MeksoExpr, right: MeksoExpr) -> MeksoExpr {
    let words = span(&left, &right);
    new!(MeksoExpr::NamedInfix {
        left: Box::new(fence_compound(left)),
        operator: Box::new(operator),
        right: Box::new(fence_compound(right)),
        words,
    })
}

#[requires(true)]
#[ensures(true)]
fn fence_compound(expression: MeksoExpr) -> MeksoExpr {
    if matches!(
        expression.as_data(),
        data!(MeksoExpr::Fraction {
            kind: FractionKind::Division,
            ..
        })
    ) {
        new!(MeksoExpr::Group {
            kind: GroupKind::LinearParentheses,
            origin: NotationOrigin::Supplied,
            body: Box::new(expression)
        })
    } else if super::model::infix_operand_needs_fence(&expression) {
        parenthesized(expression)
    } else {
        expression
    }
}

/// Parentheses for the base of a power or subscript.
#[requires(true)]
#[ensures(true)]
fn script_base(expression: MeksoExpr) -> MeksoExpr {
    match expression.as_data() {
        data!(MeksoExpr::StandardFunction {
            kind: StandardFunction::Factorial,
            ..
        }) => parenthesized(expression),
        data!(MeksoExpr::Root { index: Some(_), .. }) => parenthesized(expression),
        data!(MeksoExpr::Chain { .. })
        | data!(MeksoExpr::Signed { .. })
        | data!(MeksoExpr::Prefix { .. })
        | data!(MeksoExpr::Power { .. })
        | data!(MeksoExpr::Sum { .. })
        | data!(MeksoExpr::Calculus { .. })
        | data!(MeksoExpr::Index { .. })
        | data!(MeksoExpr::Row { .. })
        | data!(MeksoExpr::Interval { .. })
        | data!(MeksoExpr::NamedInfix { .. })
        | data!(MeksoExpr::Postfix { .. })
        | data!(MeksoExpr::Fraction { .. })
        | data!(MeksoExpr::Repeat { .. }) => parenthesized(expression),
        data!(MeksoExpr::Literal { parts, .. }) if parts.len() > 1 => parenthesized(expression),
        _ => expression,
    }
}

/// A numeral of digits, A to F included, with an optional radix point: the
/// left operand that `ju'u` writes as a subscripted base (§2.2).
#[requires(true)]
#[ensures(ret -> matches!(expression.as_data(), data!(MeksoExpr::Numeral { .. })))]
fn is_digit_numeral(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text, .. })
        if text.chars().all(|character| matches!(character, '0'..='9' | 'A'..='F' | '.')))
}

#[requires(true)]
#[ensures(ret -> matches!(expression.as_data(), data!(MeksoExpr::Numeral { .. })))]
fn is_unsigned_decimal(expression: &MeksoExpr) -> bool {
    matches!(expression.as_data(), data!(MeksoExpr::Numeral { text, .. }) if !text.is_empty() && text.chars().all(|character| character.is_ascii_digit()))
}

/// The tokens of a number run, or nothing when a letter word in it is not a
/// simple lerfu word.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|tokens| tokens.len() == 1 + node.continuations.len()))]
fn number_tokens(node: &model::NumberWordsSyntax) -> Option<Vec<&Token>> {
    let mut tokens = Vec::with_capacity(1 + node.continuations.len());
    tokens.push(&node.first_number);
    for continuation in &node.continuations {
        match &**continuation {
            model::NumberWordContinuationSyntax::NumberWordPaContinuation(part) => {
                tokens.push(&part.0);
            }
            model::NumberWordContinuationSyntax::NumberWordLerfuContinuation(part) => {
                let model::LetterTokensSyntax::SimpleLerfuWord(simple) = &*part.0 else {
                    return None;
                };
                tokens.push(&simple.0);
            }
        }
    }
    Some(tokens)
}

/// The exact notation of a number run, or nothing when the run has none.
/// Token `i` is occurrence `words.start + i`, because a candidate keeps tokens
/// and occurrences one to one.
#[requires(!tokens.is_empty() && tokens.len() == words.end - words.start && words.end <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|expression| expression.words() == Some(words)))]
fn number_expression(
    tokens: &[&Token],
    words: WordSpan,
    occurrences: &[PlainOccurrence],
) -> Option<MeksoExpr> {
    let items = tokens
        .iter()
        .map(|token| token.cmavo())
        .collect::<Option<Vec<_>>>()?;
    parse_pa_items(&items, words.start, occurrences)
}

/// A number with an optional sign before it and an optional `ce'i` after it.
/// Its first item is occurrence `first`.
#[requires(!items.is_empty() && first + items.len() <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|expression| expression.words() == Some(token_words(first, 0..items.len()))))]
fn parse_pa_items(
    items: &[Cmavo],
    first: usize,
    occurrences: &[PlainOccurrence],
) -> Option<MeksoExpr> {
    let all = token_words(first, 0..items.len());
    let (sign, body, body_first) = match items {
        [Cmavo::Mahu, rest @ ..] if !rest.is_empty() => {
            (Some(MeksoNumberSign::Positive), rest, first + 1)
        }
        [Cmavo::Nihu, rest @ ..] if !rest.is_empty() => {
            (Some(MeksoNumberSign::Negative), rest, first + 1)
        }
        _ => (None, items, first),
    };
    let (percent, body) = match body {
        [rest @ .., Cmavo::Cehi] if !rest.is_empty() => (true, rest),
        _ => (false, body),
    };
    let mut expression = parse_unsigned_pa(body, body_first, occurrences)?;
    if percent
        && matches!(
            expression.as_data(),
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                ..
            })
        )
    {
        expression = parenthesized(expression);
    }
    if percent {
        let cehi = token_words(body_first, body.len()..body.len() + 1);
        expression = row(vec![expression, operator_symbol("%", cehi)]);
    }
    if let Some(sign) = sign {
        expression = new!(MeksoExpr::Signed {
            sign,
            body: Box::new(expression),
            words: all,
        });
    }
    Some(expression)
}

/// A number without a sign or `ce'i`. Its first item is occurrence `first`.
#[requires(!items.is_empty() && first + items.len() <= occurrences.len())]
#[ensures(ret.as_ref().is_none_or(|expression| expression.words() == Some(token_words(first, 0..items.len()))))]
fn parse_unsigned_pa(
    items: &[Cmavo],
    first: usize,
    occurrences: &[PlainOccurrence],
) -> Option<MeksoExpr> {
    let all = token_words(first, 0..items.len());
    let part = |range: std::ops::Range<usize>| token_words(first, range);
    match items {
        [Cmavo::Pai] => return Some(identifier(Base::Greek(Greek::Pi), false, all)),
        [Cmavo::Teho] => return Some(identifier(Base::Latin(Latin::E), true, all)),
        [Cmavo::Kaho] => return Some(identifier(Base::Latin(Latin::I), true, all)),
        [Cmavo::Cihi] => return Some(operator_symbol("∞", all)),
        [Cmavo::Cihi, Cmavo::No] => {
            return Some(new!(MeksoExpr::Index {
                kind: IndexKind::Subscript,
                base: Box::new(identifier(Base::Aleph, false, part(0..1))),
                index: Box::new(numeral("0".to_owned(), part(1..2))),
                words: all,
            }));
        }
        [Cmavo::Fihu] => return Some(identifier(Base::Greek(Greek::Phi), false, all)),
        _ => {}
    }
    if let [
        prefix @ (Cmavo::Jihi | Cmavo::Suhe | Cmavo::Suho | Cmavo::Mehi | Cmavo::Zahu),
        rest @ ..,
    ] = items
    {
        // `ji'i` and the four inequality bounds take a decimal integer or a
        // decimal fraction with one point (§2.1). Only `su'o`, `su'e` and
        // `za'u` alone supply one; `ji'i` and `me'i` keep their words (§18.9).
        let body = if rest.is_empty() {
            if matches!(prefix, Cmavo::Jihi | Cmavo::Mehi) {
                return None;
            }
            Some(supplied_numeral("1".to_owned()))
        } else {
            decimal_with_point(rest).map(|text| numeral(text, part(1..items.len())))
        };
        let operator = match prefix {
            Cmavo::Jihi => MeksoPrefix::Approximate,
            Cmavo::Suhe => MeksoPrefix::AtMost,
            Cmavo::Suho => MeksoPrefix::AtLeast,
            Cmavo::Mehi => MeksoPrefix::LessThan,
            Cmavo::Zahu => MeksoPrefix::GreaterThan,
            _ => unreachable!("matched bound prefix"),
        };
        return body.map(|body| {
            new!(MeksoExpr::Prefix {
                operator,
                body: Box::new(body),
                words: all,
            })
        });
    }
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Fihu) {
        // Decimal integers separated by one `fi'u`. `fi'u re` is 1/2 with a
        // numerator that no word stands for.
        let (numerator, denominator) = items.split_at(position);
        let denominator = decimal_integer(&denominator[1..])?;
        let numerator = if numerator.is_empty() {
            supplied_numeral("1".to_owned())
        } else {
            numeral(decimal_integer(numerator)?, part(0..position))
        };
        return Some(new!(MeksoExpr::Fraction {
            kind: FractionKind::Literal,
            numerator: Box::new(numerator),
            denominator: Box::new(numeral(denominator, part(position + 1..items.len()))),
            words: all,
        }));
    }
    // A repeating decimal is decimal digits, one `pi`, decimal digits, `ra'e`
    // and at least one decimal digit (§2.1). Without `pi`, or with a digit
    // A to F, the run stays literal.
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Rahe) {
        let (prefix, period) = items.split_at(position);
        let period = decimal_integer(&period[1..])?;
        let point = prefix.iter().position(|item| *item == Cmavo::Pi)?;
        let mut prefix_text = decimal_run(&prefix[..point])?;
        prefix_text.push('.');
        prefix_text.push_str(&decimal_run(&prefix[point + 1..])?);
        return Some(new!(MeksoExpr::Repeat {
            prefix: Box::new(numeral(prefix_text, part(0..position))),
            period,
            words: all,
        }));
    }
    // Digits with one or more `xo` slots. A digit here is any digit word,
    // A to F included, as in an ordinary numeral.
    if items.contains(&Cmavo::Xo) {
        return items
            .iter()
            .map(|item| {
                if *item == Cmavo::Xo {
                    Some('?')
                } else {
                    Digit::of(item).map(Digit::character)
                }
            })
            .collect::<Option<String>>()
            .map(|text| numeral(text, all));
    }
    // A complex number `a ka'o b` keeps its word between two decimal integer
    // parts.
    if let Some(position) = items.iter().position(|item| *item == Cmavo::Kaho) {
        let real = decimal_integer(&items[..position])?;
        let imaginary = decimal_integer(&items[position + 1..])?;
        return Some(row(vec![
            numeral(real, part(0..position)),
            new!(MeksoExpr::Space),
            occurrence_literal(occurrences, first + position, first + position + 1)?,
            new!(MeksoExpr::Space),
            numeral(imaginary, part(position + 1..items.len())),
        ]));
    }
    ordinary_numeral(items).map(|text| numeral(text, all))
}

/// One digit word of §2.1: 0 to 9, or A to F. Every rule classifies a word
/// through this type, and a rule that takes decimal digits only reads
/// `decimal`.
#[invariant(character.is_ascii_digit() || ('A'..='F').contains(character))]
#[derive(Debug, Clone, Copy)]
struct Digit {
    character: char,
}

impl Digit {
    #[requires(true)]
    #[ensures(true)]
    fn of(item: &Cmavo) -> Option<Self> {
        let character = match item {
            Cmavo::No => '0',
            Cmavo::Pa => '1',
            Cmavo::Re => '2',
            Cmavo::Ci => '3',
            Cmavo::Vo => '4',
            Cmavo::Mu => '5',
            Cmavo::Xa => '6',
            Cmavo::Ze => '7',
            Cmavo::Bi => '8',
            Cmavo::So => '9',
            Cmavo::Dau => 'A',
            Cmavo::Fei => 'B',
            Cmavo::Gai => 'C',
            Cmavo::Jau => 'D',
            Cmavo::Rei => 'E',
            Cmavo::Vai => 'F',
            _ => return None,
        };
        Some(new!(Digit { character }))
    }

    #[requires(true)]
    #[ensures(ret == self.character)]
    fn character(self) -> char {
        self.character
    }

    /// The digit when it is decimal.
    #[requires(true)]
    #[ensures(ret.is_none_or(|digit| digit.is_ascii_digit()))]
    fn decimal(self) -> Option<char> {
        self.character.is_ascii_digit().then_some(self.character)
    }
}

/// Zero or more decimal digit words, and nothing else.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| text.len() == items.len() && text.chars().all(|digit| digit.is_ascii_digit())))]
fn decimal_run(items: &[Cmavo]) -> Option<String> {
    items
        .iter()
        .map(|item| Digit::of(item)?.decimal())
        .collect()
}

/// A decimal integer: one or more decimal digit words.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty() && text.chars().all(|digit| digit.is_ascii_digit())))]
fn decimal_integer(items: &[Cmavo]) -> Option<String> {
    decimal_run(items).filter(|text| !text.is_empty())
}

/// Decimal digits with at most one `pi` and at least one digit after it, or a
/// decimal integer: the body that `ji'i` and the four inequality bounds take
/// (§2.1).
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| text.chars().any(|digit| digit.is_ascii_digit()) && !text.ends_with('.')))]
fn decimal_with_point(items: &[Cmavo]) -> Option<String> {
    let Some(point) = items.iter().position(|item| *item == Cmavo::Pi) else {
        return decimal_integer(items);
    };
    let mut text = decimal_run(&items[..point])?;
    text.push('.');
    text.push_str(&decimal_integer(&items[point + 1..])?);
    Some(text)
}

/// An ordinary numeral of §2.1: digit words, A to F included, with at most
/// one `pi`. The point is validated once across the whole run, and each side
/// goes to a routine that cannot read a point. A side with `ki'o` follows the
/// thousands rule, the other side is a plain run of digits. The integer side
/// can be empty only before a point, and the fractional side needs a written
/// digit before any padding.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| text.chars().filter(|character| *character == '.').count() <= 1))]
fn ordinary_numeral(items: &[Cmavo]) -> Option<String> {
    let mut points = items
        .iter()
        .enumerate()
        .filter(|(_, item)| **item == Cmavo::Pi);
    let point = points.next().map(|(position, _)| position);
    if points.next().is_some() {
        return None;
    }
    let integer = &items[..point.unwrap_or(items.len())];
    let mut text = if integer.contains(&Cmavo::Kiho) {
        integer_groups(integer)?
    } else {
        digit_run(integer)?
    };
    let Some(point) = point else {
        return (!text.is_empty()).then_some(text);
    };
    let fraction = &items[point + 1..];
    if !fraction.iter().any(|item| Digit::of(item).is_some()) {
        return None;
    }
    text.push('.');
    if fraction.contains(&Cmavo::Kiho) {
        text.push_str(&fraction_groups(fraction)?);
    } else {
        text.push_str(&digit_run(fraction)?);
    }
    Some(text)
}

/// Zero or more digit words, A to F included, and nothing else.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| text.len() == items.len()))]
fn digit_run(items: &[Cmavo]) -> Option<String> {
    items
        .iter()
        .map(|item| Digit::of(item).map(Digit::character))
        .collect()
}

/// The integer side of a numeral with `ki'o`: one to three digits before the
/// first separator, then groups of zero to three digits, each left-padded to
/// three, with a narrow space at every boundary (§2.1).
#[requires(items.contains(&Cmavo::Kiho))]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
fn integer_groups(items: &[Cmavo]) -> Option<String> {
    let mut groups = items.split(|item| *item == Cmavo::Kiho);
    let first = digit_run(groups.next()?)?;
    if !(1..=3).contains(&first.len()) {
        return None;
    }
    let mut text = first;
    for group in groups {
        let group = digit_run(group).filter(|group| group.len() <= 3)?;
        text.push('\u{202f}');
        text.extend(std::iter::repeat_n('0', 3 - group.len()));
        text.push_str(&group);
    }
    Some(text)
}

/// The fractional side of a numeral with `ki'o`: groups of zero to three
/// digits, every one left-padded to three and joined without gaps, except an
/// empty first group before a leading separator, which is dropped (§2.1).
#[requires(items.contains(&Cmavo::Kiho))]
#[ensures(ret.as_ref().is_none_or(|text| text.len() % 3 == 0))]
fn fraction_groups(items: &[Cmavo]) -> Option<String> {
    let mut text = String::new();
    for (index, group) in items.split(|item| *item == Cmavo::Kiho).enumerate() {
        let group = digit_run(group).filter(|group| group.len() <= 3)?;
        if index == 0 && group.is_empty() {
            continue;
        }
        text.extend(std::iter::repeat_n('0', 3 - group.len()));
        text.push_str(&group);
    }
    Some(text)
}

/// A letter string as one identifier (§2.1, CLL §17.3). `ga'e` and `to'a`
/// shift the following letters of an uninterrupted series up or down. A
/// shift needs a letter target before a digit, a replacement in the same
/// category, or the end of the string. A case shift and an alphabet shift
/// can both target the same letter. A digit resets both categories.
/// Each TEI opens a fresh string. Its letters never consume a pending
/// shift in the parent. Only the result at FOI can do that.
#[invariant(true)]
#[derive(Default)]
struct LetterSeries {
    first: Option<Letter>,
    rest: Vec<Continuation>,
    marks: Vec<Mark>,
    alphabet: Option<Alphabet>,
    upper: Option<bool>,
    case_pending: bool,
    alphabet_pending: bool,
    implicit_latin: bool,
    explicit_case: bool,
    invalid: bool,
}

impl<'tree> model::TreeWalker<'tree> for LetterSeries {
    #[requires(true)]
    #[ensures(old(self.invalid) -> self.invalid)]
    fn walk_letter_tokens(&mut self, node: &'tree model::LetterTokensSyntax) {
        if !self.invalid && self.letter(node).is_none() {
            self.invalid = true;
        }
    }

    #[requires(true)]
    #[ensures(old(self.invalid) -> self.invalid)]
    fn walk_letter_string_pa_continuation(
        &mut self,
        node: &'tree model::LetterStringPaContinuationSyntax,
    ) {
        if !self.invalid && self.digit(&node.0).is_none() {
            self.invalid = true;
        }
    }
}

impl LetterSeries {
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|s|s.first.is_some() && !s.invalid && !s.case_pending && !s.alphabet_pending))]
    fn read(node: &model::LetterStringSyntax) -> Option<Self> {
        let mut series = Self::default();
        model::walk::letter_string(&mut series, node);
        (!series.invalid
            && series.first.is_some()
            && !series.case_pending
            && !series.alphabet_pending)
            .then_some(series)
    }

    #[requires(true)]
    #[ensures(ret.is_some() -> self.rest.len()>=old(self.rest.len()))]
    fn letter(&mut self, token: &model::LetterTokensSyntax) -> Option<()> {
        use model::LetterTokensSyntax::*;
        let (word, toggle) = match token {
            LauLerfuWord(part) if part.lau.cmavo() == Some(Cmavo::Tau) => (&*part.letter, true),
            _ => (token, false),
        };
        let upper = self.upper.unwrap_or(false) != toggle;
        let alphabet = self.alphabet.unwrap_or_default();
        let letter = match word {
            LauLerfuWord(_) => return None,
            TeiLerfuWord(part) => {
                let inner = Self::read(&part.letters)?;
                if alphabet != Alphabet::Latin && inner.implicit_latin {
                    return None;
                }
                self.implicit_latin |= self.alphabet.is_none() && inner.implicit_latin;
                self.explicit_case |= inner.explicit_case;
                inner.compound((toggle || self.upper.is_some()).then_some(upper))?
            }
            SimpleLerfuWord(simple) => {
                match simple.0.cmavo() {
                    Some(shift @ (Cmavo::Gahe | Cmavo::Toha)) => {
                        if toggle || self.case_pending {
                            return None;
                        }
                        self.upper = Some(shift == Cmavo::Gahe);
                        self.case_pending = true;
                        return Some(());
                    }
                    Some(shift @ (Cmavo::Geho | Cmavo::Loha | Cmavo::Ruho | Cmavo::Jeho)) => {
                        if toggle || self.alphabet_pending {
                            return None;
                        }
                        self.alphabet = Some(match shift {
                            Cmavo::Geho => Alphabet::Greek,
                            Cmavo::Ruho => Alphabet::Cyrillic,
                            Cmavo::Jeho => Alphabet::Hebrew,
                            _ => Alphabet::Latin,
                        });
                        self.alphabet_pending = true;
                        return Some(());
                    }
                    Some(Cmavo::Naha) => {
                        if toggle || self.case_pending || self.alphabet_pending {
                            return None;
                        }
                        self.upper = Some(false);
                        self.alphabet = Some(Alphabet::Latin);
                        self.case_pending = true;
                        self.alphabet_pending = true;
                        return Some(());
                    }
                    _ => {}
                }
                match assignment(&simple.0, alphabet)? {
                    Assignment::Mark(mark) => {
                        if toggle || self.case_pending || self.marks.len() == 3 {
                            return None;
                        }
                        self.alphabet_pending = false;
                        self.marks.push(mark);
                        return Some(());
                    }
                    Assignment::Letter(base) => {
                        self.implicit_latin |= self.alphabet.is_none()
                            && matches!(base, Base::Latin(_) | Base::Apostrophe);
                        new!(Letter::Single(Cased::simple(base, upper)))
                    }
                }
            }
        };
        self.explicit_case |= toggle || self.upper.is_some();
        self.case_pending = false;
        self.alphabet_pending = false;
        if self.first.is_none() {
            self.first = Some(letter);
        } else {
            self.rest.push(new!(Continuation::Letter(letter)));
        }
        Some(())
    }

    #[requires(true)]
    #[ensures(ret.is_some() -> self.upper.is_none() && self.alphabet.is_none())]
    fn digit(&mut self, token: &Token) -> Option<()> {
        if self.first.is_none() || self.case_pending || self.alphabet_pending {
            return None;
        }
        self.rest.push(new!(Continuation::Digit(
            Digit::of(&token.cmavo()?)?.decimal()?
        )));
        self.alphabet = None;
        self.upper = None;
        Some(())
    }

    #[requires(self.first.is_some())]
    #[ensures(true)]
    fn compound(mut self, outer: Option<bool>) -> Option<Letter> {
        let first = self.first.take()?.into_data();
        if self.rest.is_empty() {
            let base = match first {
                LetterData::Single(base) if !self.marks.is_empty() => base,
                LetterData::Marked { base, marks } if !self.marks.is_empty() => {
                    self.marks.extend(marks);
                    base
                }
                _ => return None,
            };
            self.marks.sort_unstable_by_key(|m| m.position());
            let base = apply_case(base, self.explicit_case, outer)?;
            return try_new!(Letter::Marked {
                base,
                marks: self.marks
            })
            .ok();
        }
        if !self.marks.is_empty() {
            return None;
        }
        let LetterData::Single(first) = first else {
            return None;
        };
        let mut group = vec![first];
        for part in self.rest {
            let ContinuationData::Letter(letter) = part.into_data() else {
                return None;
            };
            let LetterData::Single(base) = letter.into_data() else {
                return None;
            };
            group.push(base);
        }
        if let [a, b] = group.as_slice()
            && let (Stem::Simple(Base::Latin(left)), Stem::Simple(Base::Latin(right))) =
                (a.stem, b.stem)
        {
            let join = match (left, right) {
                (Latin::F, Latin::I) => Some(Join::Fi),
                (Latin::A, Latin::E) => Some(Join::Ae),
                (Latin::I, Latin::J) => Some(Join::Ij),
                (Latin::S, Latin::Z) => Some(Join::Eszett),
                _ => None,
            };
            if let Some(join) = join {
                if a.upper != b.upper {
                    return None;
                }
                let base = try_new!(Cased {
                    stem: Stem::Joined(join),
                    upper: a.upper
                })
                .ok()?;
                return Some(new!(Letter::Single(apply_case(
                    base,
                    self.explicit_case,
                    outer
                )?)));
            }
        }
        if outer == Some(true) {
            return None;
        }
        Some(new!(Letter::Group(group)))
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|x|x.stem==base.stem))]
fn apply_case(base: Cased, explicit: bool, outer: Option<bool>) -> Option<Cased> {
    let Some(upper) = outer else {
        return Some(base);
    };
    if matches!(base.stem, Stem::Simple(Base::Hebrew(_))) {
        return Some(base);
    }
    if explicit && base.upper != upper {
        return None;
    }
    try_new!(Cased {
        stem: base.stem,
        upper
    })
    .ok()
}

#[requires(true)]
#[ensures(true)]
fn assignment(token: &Token, alphabet: Alphabet) -> Option<Assignment> {
    use jbotci_morphology::WordKind;
    let data!(WordLike::LerfuWord { base, .. }) = token.core_word().as_data() else {
        let data!(WordLike::PlainWord(word)) = token.core_word().as_data() else {
            return None;
        };
        return lookup(alphabet, Key::By(word.cmavo()?));
    };
    let data!(WordLike::PlainWord(word)) = base.as_data() else {
        return None;
    };
    match word.kind() {
        WordKind::Cmavo => lookup(alphabet, Key::Bu(word.cmavo()?)),
        WordKind::Cmevla => {
            use jbotci_morphology::{GlideMark, PhonemeRenderOptions, StressMark, is_vowel};
            let phonemes = word.phonemes_ref()?;
            let text = phonemes.as_str();
            // Preserve required stress first (e.g. daGEC). Morphology already
            // marks glides, so neither glides nor y count toward CLL 3.9 stress.
            lookup(alphabet, Key::Name(text)).or_else(|| {
                let mut nuclei = text
                    .chars()
                    .rev()
                    .filter(|&c| is_vowel(c) || matches!(c, 'á' | 'é' | 'í' | 'ó' | 'ú'));
                let last = nuclei.next()?;
                let default = match nuclei.next() {
                    Some(penult) if is_vowel(last) => penult,
                    None => last,
                    _ => return None,
                };
                if is_vowel(default) || !nuclei.all(is_vowel) || text.contains('ý') {
                    return None;
                }
                let plain = phonemes.render(PhonemeRenderOptions {
                    mark_stress: StressMark::None,
                    mark_glides: GlideMark::Breve,
                });
                lookup(alphabet, Key::Name(&plain))
            })
        }
        WordKind::Gismu => lookup(alphabet, Key::Gismu(word.phonemes_ref()?.as_str())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_morphology::segment_words_with_modifiers;
    use jbotci_syntax::{ParseOptions, parse_syntax_tree_generated_model_with_source_and_options};

    use super::*;
    use crate::mekso::append_mekso_markdown;

    #[requires(true)]
    #[ensures(true)]
    fn assert_mathml(document: &MeksoDocument) {
        for run in &document.runs {
            if let data!(MeksoRun::Formula { expression, .. }) = run.as_data() {
                let mut actual = Vec::new();
                crate::mekso::write_inline_mathml(
                    expression,
                    crate::Indentation::compact(),
                    &mut actual,
                )
                .expect("MathML");
                let actual = String::from_utf8(actual).expect("MathML is UTF-8");
                let expected = expected_mathml(expression);
                roxmltree::Document::parse(&actual).expect("valid actual MathML");
                roxmltree::Document::parse(&expected).expect("valid expected MathML");
                assert_eq!(actual, expected);
                // The indented source of the popup is the same markup.
                crate::mekso::render::tests::assert_indented_mathml(expression);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml(expression: &MeksoExpr) -> String {
        let mut output =
            String::from("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">");
        expected_mathml_body(expression, &mut output);
        output.push_str("</math>");
        output
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_body(expression: &MeksoExpr, output: &mut String) {
        match expression.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => expected_text_element("mn", "", text, output),
            data!(MeksoExpr::Identifier { name, upright, .. }) => expected_text_element(
                "mi",
                if *upright {
                    " mathvariant=\"normal\""
                } else {
                    ""
                },
                &name.mathml_text(),
                output,
            ),
            data!(MeksoExpr::Literal { parts, .. }) => {
                expected_text_element("mtext", "", &parts.join(" "), output)
            }
            data!(MeksoExpr::Operator { text, .. }) => {
                expected_text_element("mo", "", text, output)
            }
            data!(MeksoExpr::Row { items, .. }) => {
                expected_mathml_row(&items.iter().collect::<Vec<_>>(), output)
            }
            data!(MeksoExpr::Space) => output.push_str("<mspace width=\"0.25em\"/>"),
            data!(MeksoExpr::Group { kind, body, .. }) => {
                let (open, close) = match kind {
                    GroupKind::Parentheses => ("(", ")"),
                    GroupKind::Brackets => ("[", "]"),
                    GroupKind::LinearParentheses => ("", ""),
                };
                output.push_str("<mrow>");
                if !open.is_empty() {
                    expected_text_element("mo", "", open, output);
                }
                expected_mathml_body(body, output);
                if !close.is_empty() {
                    expected_text_element("mo", "", close, output);
                }
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Signed { sign, body, .. }) => {
                output.push_str("<mrow>");
                expected_text_element(
                    "mo",
                    "",
                    match sign {
                        MeksoNumberSign::Positive => "+",
                        MeksoNumberSign::Negative => "−",
                    },
                    output,
                );
                expected_mathml_body(body, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Prefix { operator, body, .. }) => {
                output.push_str("<mrow>");
                expected_text_element(
                    "mo",
                    "",
                    match operator {
                        MeksoPrefix::Approximate => "≈",
                        MeksoPrefix::AtMost => "≤",
                        MeksoPrefix::AtLeast => "≥",
                        MeksoPrefix::LessThan => "<",
                        MeksoPrefix::GreaterThan => ">",
                    },
                    output,
                );
                expected_mathml_body(body, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Chain { first, links, .. }) => {
                output.push_str("<mrow>");
                expected_mathml_body(first, output);
                for link in links {
                    expected_text_element(
                        "mo",
                        "",
                        match link.operator {
                            HorizontalOperator::Add => "+",
                            HorizontalOperator::Subtract => "−",
                            HorizontalOperator::Multiply => "×",
                            HorizontalOperator::Ratio => "∶",
                        },
                        output,
                    );
                    expected_mathml_body(&link.operand, output);
                }
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Literal,
                numerator,
                denominator,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(numerator, output);
                output.push_str("<mo>/</mo>");
                expected_mathml_body(denominator, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                numerator,
                denominator,
                ..
            }) => expected_mathml_children("mfrac", "", &[numerator, denominator], output),
            data!(MeksoExpr::Power { base, exponent, .. }) => {
                expected_mathml_children("msup", "", &[base, exponent], output)
            }
            data!(MeksoExpr::Root {
                radicand,
                index,
                ..
            }) => {
                if let Some(index) = index {
                    expected_mathml_children("mroot", "", &[radicand, index], output);
                } else {
                    expected_mathml_children("msqrt", "", &[radicand], output);
                }
            }
            data!(MeksoExpr::Index { base, index, .. }) => {
                expected_mathml_children("msub", "", &[base, index], output)
            }
            data!(MeksoExpr::Repeat { prefix, period, .. }) => {
                output.push_str("<mrow>");
                expected_mathml_body(prefix, output);
                output.push_str("<mover accent=\"true\">");
                expected_text_element("mn", "", period, output);
                expected_text_element("mo", " stretchy=\"true\"", "¯", output);
                output.push_str("</mover></mrow>");
            }
            data!(MeksoExpr::Call {
                function,
                arguments,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(function, output);
                expected_mathml_list("(", ")", arguments, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::StandardFunction {
                kind,
                arguments,
                ..
            }) => {
                output.push_str("<mrow>");
                match kind {
                    StandardFunction::Logarithm => {
                        if arguments.len() == 2 {
                            output.push_str("<msub>");
                        }
                        expected_text_element("mi", " mathvariant=\"normal\"", "log", output);
                        if arguments.len() == 2 {
                            expected_mathml_body(&arguments[1], output);
                            output.push_str("</msub>");
                        }
                        expected_mathml_list("(", ")", &arguments[..1], output);
                    }
                    StandardFunction::Factorial => {
                        expected_mathml_body(&arguments[0], output);
                        expected_text_element("mo", "", "!", output);
                    }
                    StandardFunction::AbsoluteValue => {
                        expected_text_element("mo", "", "|", output);
                        expected_mathml_body(&arguments[0], output);
                        expected_text_element("mo", "", "|", output);
                    }
                }
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Vector { elements, .. }) => {
                expected_mathml_list("[", "]", elements, output);
            }
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(left, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(right, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(operator, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::NamedGroup {
                introducer,
                body,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(introducer, output);
                output.push_str("<mrow>");
                expected_text_element("mo", "", "(", output);
                expected_mathml_body(body, output);
                expected_text_element("mo", "", ")", output);
                output.push_str("</mrow></mrow>");
            }
            data!(MeksoExpr::Calculus {
                kind,
                body,
                variable,
                parameter,
                ..
            }) => {
                output.push_str("<mrow>");
                if *kind == CalculusKind::Derivative && parameter.is_some() {
                    output.push_str("<msup>");
                }
                output.push_str("<msub>");
                match kind {
                    CalculusKind::Integral => {
                        output.push_str("<mo>∫</mo>");
                        expected_mathml_body(
                            parameter
                                .as_deref()
                                .expect("integral range")
                                .inside_parentheses(),
                            output,
                        );
                        output.push_str("</msub>");
                        expected_mathml_body(body, output);
                        output.push_str("<mi mathvariant=\"normal\">d</mi>");
                        expected_mathml_body(variable, output);
                    }
                    CalculusKind::Derivative => {
                        output.push_str("<mi mathvariant=\"normal\">D</mi>");
                        expected_mathml_body(variable, output);
                        output.push_str("</msub>");
                        if let Some(order) = parameter {
                            expected_mathml_body(order, output);
                            output.push_str("</msup>");
                        }
                        expected_mathml_body(body, output);
                    }
                }
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Sum {
                body,
                variable,
                range,
                ..
            }) => {
                output.push_str(r#"<mrow><msub><mo movablelimits="true">∑</mo><mrow>"#);
                expected_mathml_body(variable, output);
                output.push_str("<mo>∈</mo>");
                expected_mathml_body(range.inside_parentheses(), output);
                output.push_str("</mrow></msub>");
                expected_mathml_body(body, output);
                output.push_str("</mrow>");
            }
            data!(MeksoExpr::Interval {
                left,
                operator,
                right,
                ..
            })
            | data!(MeksoExpr::NamedInfix {
                left,
                operator,
                right,
                ..
            }) => {
                output.push_str("<mrow>");
                expected_mathml_body(left, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(operator, output);
                output.push_str("<mspace width=\"0.25em\"/>");
                expected_mathml_body(right, output);
                output.push_str("</mrow>");
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_row(expressions: &[&MeksoExpr], output: &mut String) {
        expected_mathml_children("mrow", "", expressions, output);
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_children(
        name: &str,
        attributes: &str,
        expressions: &[&MeksoExpr],
        output: &mut String,
    ) {
        output.push_str("<");
        output.push_str(name);
        output.push_str(attributes);
        output.push('>');
        for expression in expressions {
            expected_mathml_body(expression, output);
        }
        output.push_str("</");
        output.push_str(name);
        output.push('>');
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_mathml_list(
        open: &str,
        close: &str,
        expressions: &[MeksoExpr],
        output: &mut String,
    ) {
        output.push_str("<mrow>");
        expected_text_element("mo", "", open, output);
        for (index, expression) in expressions.iter().enumerate() {
            if index > 0 {
                expected_text_element("mo", "", ",", output);
            }
            expected_mathml_body(expression, output);
        }
        expected_text_element("mo", "", close, output);
        output.push_str("</mrow>");
    }

    #[requires(true)]
    #[ensures(true)]
    fn expected_text_element(name: &str, attributes: &str, text: &str, output: &mut String) {
        output.push_str("<");
        output.push_str(name);
        output.push_str(attributes);
        output.push('>');
        for character in text.chars() {
            match character {
                '&' => output.push_str("&amp;"),
                '<' => output.push_str("&lt;"),
                '>' => output.push_str("&gt;"),
                _ => output.push(character),
            }
        }
        output.push_str("</");
        output.push_str(name);
        output.push('>');
    }

    #[requires(true)]
    #[ensures(true)]
    fn acceptance_options() -> BracketRenderOptions {
        BracketRenderOptions {
            phonemes: crate::PhonemeRenderOptions {
                mark_stress: crate::StressMark::None,
                mark_glides: crate::GlideMark::None,
            },
            ..BracketRenderOptions::default()
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render(source: &str) -> String {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .unwrap_or_else(|error| panic!("syntax for {source:?}: {error:?}"));
        let document = project_mekso(
            tree.as_ref(),
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection");
        assert_mathml(&document);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        String::from_utf8(output).expect("UTF-8")
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_with_limit(source: &str, limit: ByteLimit) -> Result<String, OutputError> {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("syntax");
        let document = project_mekso(
            tree.as_ref(),
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )?;
        let mut output = crate::budget::OutputBudget::new(limit).writer();
        append_mekso_markdown(&document, &mut output)
            .map_err(|error| OutputError::from_render_io(error, limit))?;
        Ok(output.into_string().expect("Markdown is UTF-8"))
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_with_elision(source: &str) -> String {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("syntax");
        let document = project_mekso(
            tree.as_ref(),
            source,
            BracketRenderOptions {
                show_elided: true,
                ..acceptance_options()
            },
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection");
        assert_mathml(&document);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        String::from_utf8(output).expect("UTF-8")
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_bare_mex(source: &str) -> String {
        let dialect = jbotci_dialect::parse_dialect_definition("(+mex-quantifier)")
            .expect("bare-mex dialect");
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default().with_dialect_definition(&dialect),
        )
        .expect("syntax");
        let document = project_mekso(
            tree.as_ref(),
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection");
        assert_mathml(&document);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        String::from_utf8(output).expect("UTF-8")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_acceptance_arithmetic() {
        assert_eq!(render_bare_mex("ci su'i re prenu"), "$`3+2`$ prenu");
        for (source, expected) in [
            ("re prenu cu klama", "$`2`$ prenu cu klama"),
            ("mi viska re lo ci prenu", "mi viska $`2`$ lo $`3`$ prenu"),
            (
                "li ci su'i vo pi'i mu du li cimu",
                "li $`(3+4) \\times 5`$ $`=`$ li $`35`$",
            ),
            (
                "li ci su'i vo bi'e pi'i mu du li reci",
                "li $`3+4 \\times 5`$ $`=`$ li $`23`$",
            ),
            (
                "li pa su'i re bi'e pi'i ci bi'e te'a vo",
                "li $`1+2 \\times 3^{4}`$",
            ),
            ("li pa vu'u re bi'e vu'u ci", "li $`1-(2-3)`$"),
            ("li vei pa su'i re ve'o pi'i ci", "li $`(1+2) \\times 3`$"),
            ("li ni'u re te'a ci", "li $`(-2)^{3}`$"),
            ("li fi'u ze su'i re fe'i mu", "li $`\\frac{1/7+2}{5}`$"),
            ("li so fe'a re", "li $`\\sqrt[2]{9}`$"),
            ("li zy du li ma'o fy boi xy", "li $`z`$ $`=`$ li $`f(x)`$"),
            ("li jo'i pa boi re te'u", "li $`[1,2]`$"),
            (
                "li fu'a reboi ci pi'i voboi mu pi'i su'i",
                "li $`\\text{fu'a}\\;2\\;3\\;\\times\\;4\\;5\\;\\times\\;+`$",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_numbers_letters_and_suffixes() {
        for (source, expected) in [
            ("pa mai mi re roi klama", "$`1`$ mai mi $`2`$ roi klama"),
            (
                "li xy boi xi ci du li xy boi xi pa su'i xy boi xi re",
                "li $`x_{3}`$ $`=`$ li $`x_{1}+x_{2}`$",
            ),
            ("pa ki'o re ci ki'o vo", "$`1\\,023\\,004`$"),
            (
                "pi ci mu ra'e pa vo re bi mu ze",
                "$`.35\\overline{142857}`$",
            ),
            ("re fi'u ze", "$`2/7`$"),
            ("ni'u pa", "$`-1`$"),
            ("ci mu ce'i", "$`35\\%`$"),
            ("ci ka'o re", "$`3\\;\\text{ka'o}\\;2`$"),
            ("ji'i vo no", "$`≈40`$"),
            ("ro re", "$`\\text{ro re}`$"),
            ("xy ci klama", "$`\\mathrm{x3}`$ klama"),
            ("mi nu'a su'i do", "mi nu'a $`+`$ do"),
            ("mi nu'a te'a do", "mi nu'a $`\\text{te'a}`$ do"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_remaining_exact_acceptance_cases() {
        for (source, expected) in [
            ("li vei pa su'i re", "li $`(1+2)`$"),
            ("li vei pa su'i re ve'o", "li $`(1+2)`$"),
            ("li fe'a so boi re ku'e", "li $`\\text{fe'a}(9,2)`$"),
            ("li xy boi xi vei ny su'i pa ve'o", "li $`x_{(n+1)}`$"),
            ("li la'e pa lu'u su'i ci", "li $`\\text{la'e}(1)+3`$"),
            (
                "li ni'e ni canlu kei te'u su'i pa",
                "li $`\\text{ni'e}(\\text{ni canlu kei})+1`$",
            ),
            (
                "li re na'u tanjo te'u ci",
                "li $`2\\;\\text{na'u}(\\text{tanjo})\\;3`$",
            ),
            (
                "li pa su'i mo'e re prenu te'u pi'i ci",
                "li $`(1+\\text{mo'e}(2\\;\\text{prenu})) \\times 3`$",
            ),
            ("li pa ni'u re su'i ci", "li $`(\\text{pa ni'u re})+3`$"),
            (
                "li fu'a pa boi re su'i ci boi vo vu'u pi'i mu fe'i",
                "li $`\\text{fu'a}\\;1\\;2\\;+\\;3\\;4\\;-\\;\\times\\;5\\;\\div`$",
            ),
            (
                "li pa su'i re pi'i ci vu'u vo fe'i mu su'i xa pi'i ze",
                "li $`\\left(\\frac{(1+2) \\times 3-4}{5}+6\\right) \\times 7`$",
            ),
            (
                "li pa bi'e su'i re bi'e su'i ci bi'e su'i vo bi'e su'i mu",
                "li $`1+(2+(3+(4+5)))`$",
            ),
            (
                "li re bi'e su'i ci bi'e pi'i vo bi'e su'i mu bi'e pi'i bi",
                "li $`2+3 \\times (4+5 \\times 8)`$",
            ),
            ("li re fe'i ci fe'i vo", "li $`\\frac{\\frac{2}{3}}{4}`$"),
            ("li re te'a ci bi'e te'a vo", "li $`2^{3^{4}}`$"),
            ("li re te'a ci te'a vo", "li $`(2^{3})^{4}`$"),
            ("me'o re su'i re du me'o vo", "me'o $`2+2`$ du me'o $`4`$"),
            ("li re su'i re du li vo", "li $`2+2`$ $`=`$ li $`4`$"),
            ("li re su'i pa lo'o", "li $`2+1`$ lo'o"),
            (
                "vei re su'i ci ve'o prenu cu klama",
                "$`(2+3)`$ prenu cu klama",
            ),
            ("mi pa moi", "mi $`1`$ moi"),
            ("ny moi", "$`n`$ moi"),
            ("re roi", "$`2`$ roi"),
            ("pa mai", "$`1`$ mai"),
            ("pa so mo'o", "$`19`$ mo'o"),
            ("ny mai", "$`n`$ mai"),
            ("ko'a xi re klama", "ko'a xi $`2`$ klama"),
            (
                "mi cusku lu li pa su'i re li'u",
                "mi cusku lu li $`1+2`$ li'u",
            ),
            ("pa re", "$`12`$"),
            ("pi mu", "$`.5`$"),
            ("dau fei gai", "$`\\mathrm{ABC}`$"),
            ("ci no no ki'o ki'o", "$`300\\,000\\,000`$"),
            ("pi ki'o re re", "$`.022`$"),
            ("pi pa ki'o pa re ki'o pa", "$`.001012001`$"),
            ("pi ra'e ci", "$`.\\overline{3}`$"),
            ("fi'u ze", "$`1/7`$"),
            ("fi'u", "$`φ`$"),
            ("ma'u ci'i", "$`+∞`$"),
            ("pai", "$`π`$"),
            ("te'o", "$`\\mathrm{e}`$"),
            ("ka'o", "$`\\mathrm{i}`$"),
            ("ci'i", "$`∞`$"),
            ("ci'i no", "$`ℵ_{0}`$"),
            ("pa xo no", "$`1?0`$"),
            ("xo", "$`?`$"),
            ("su'e re", "$`≤2`$"),
            ("su'o", "$`≥1`$"),
            ("me'i re", "$`<2`$"),
            ("za'u re", "$`>2`$"),
            ("ro", "$`\\text{ro}`$"),
            ("so'i", "$`\\text{so'i}`$"),
            ("rau", "$`\\text{rau}`$"),
            ("da'a", "$`\\text{da'a}`$"),
            ("pi ro", "$`\\text{pi ro}`$"),
            ("tu'o", "$`\\text{tu'o}`$"),
            (
                "ci pi'e re re pi'e vo no",
                "$`\\text{ci pi'e re re pi'e vo no}`$",
            ),
            ("pa xy", "$`\\text{pa xy}`$"),
            ("li .abu by cy", "li $`\\mathrm{abc}`$"),
            ("pa pi re pi ci", "$`\\text{pa pi re pi ci}`$"),
            ("pa ni'u re", "$`\\text{pa ni'u re}`$"),
            ("xy re", "$`\\mathrm{x2}`$"),
            ("xy boi xi by boi xi vo", "$`x_{b_{4}}`$"),
            ("xi vei by ce'o dy ve'o", "xi $`((b\\;\\text{ce'o}\\;d))`$"),
            ("li fe'a so", "li $`\\sqrt{9}`$"),
            ("li pa bi'e vu'u re bi'e vu'u ci", "li $`1-(2-3)`$"),
            ("li pa no pa no ju'u re", "li $`{1010}_{2}`$"),
            ("li pe'o su'i pa boi re boi ci boi ku'e", "li $`+(1,2,3)`$"),
            ("li bi gei ci", "li $`8\\;\\text{gei}\\;3`$"),
            ("li ma'o fy boi xy", "li $`f(x)`$"),
            (
                "mi nu'a na'u tanjo te'u",
                "mi nu'a $`\\text{na'u}(\\text{tanjo})`$",
            ),
            (
                "li mo'e vo danlu te'u su'i re",
                "li $`\\text{mo'e}(4\\;\\text{danlu})+2`$",
            ),
            (
                "li re su'i je pi'i re",
                "li $`2\\;(+\\;\\text{je}\\;\\times)\\;2`$",
            ),
            ("li ci se vu'u vo", "li $`3\\;(\\text{se}\\;-)\\;4`$"),
            ("li re pa'i ci", "li $`2 \\mathbin{:} 3`$"),
            ("li pa pi'i xy", "li $`1 \\times x`$"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn long_addition_chains_have_linear_output() {
        for count in [8usize, 64, 512] {
            let source = format!("li {}", vec!["pa"; count].join(" su'i "));
            let expected = format!("li $`{}`$", vec!["1"; count].join("+"));
            assert_eq!(render(&source), expected, "count={count}");
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn project(source: &str, options: BracketRenderOptions) -> MeksoDocument {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .unwrap_or_else(|error| panic!("syntax for {source:?}: {error:?}"));
        project_mekso(
            tree.as_ref(),
            source,
            options,
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_identity_between_number_phrases_is_a_formula() {
        assert_eq!(render_linear("li pa du li re"), "li 1 = li 2");
        assert_eq!(render("li pa du li re"), "li $`1`$ $`=`$ li $`2`$");
        assert_eq!(
            render_recovered("li pa du li re", false),
            render("li pa du li re")
        );
        assert!(
            formula_mathml("li pa du li re")
                .iter()
                .any(|formula| formula.contains("<mo>=</mo>"))
        );
        assert_eq!(render_linear("li pa lo'o du li re"), "li 1 lo'o = li 2");
        let source = "li pa du li re";
        let document = project(source, acceptance_options());
        let original = document.runs.iter().find_map(|run| match run.as_data() {
            data!(MeksoRun::Formula { original, expression })
                if matches!(expression.as_data(), data!(MeksoExpr::Operator { text, .. }) if text == "=") => Some(original),
            _ => None,
        }).expect("identity formula");
        assert_eq!(original.len(), 1);
        let leaf = &original[0].leaves[0];
        let range = leaf.range.as_ref().expect("source selection");
        assert_eq!(&source[range.byte_start..range.byte_end], "du");
        for source in [
            "li pa na du li re",
            "li pa du li re li ci",
            "li pa se du li re",
        ] {
            assert!(render_linear(source).contains("du"), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn identity_false_matches_keep_their_words() {
        for source in [
            "li pa na du li re",
            "li pa se du li re",
            "li pa pu du li re",
            "fa li pa du fe li re",
            "li pa du li re li ci",
            "li pa li re du",
            "me'o pa du li re",
            "lo pa broda du li re",
            "li pa poi broda ku'o du li re",
            "li pa du broda li re",
            "li pa du be li re bei li ci",
            "li pa du je broda li re",
            "li pa du li re gi'e broda",
            "li pa du sei broda se'u li re",
            "li pa du ui li re",
            "li pa dunli li re",
            "li pa mleca li re",
            "li pa zmadu li re",
            "li pa du'o li re",
        ] {
            assert!(!render_linear(source).contains('='), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn modified_identity_boundaries_and_bo_keep_words() {
        for source in [
            "li pa du bo dunli li re",
            "li pa du bo broda li re",
            "li pa du je bo broda li re",
            "li re su'i re lo'o .ui du li vo",
            "li pa du ba'e li re",
        ] {
            assert!(!render_linear(source).contains('='), "{source}");
            let broken = format!("mi klama ku ku .i {source}");
            assert!(
                !render_recovered(&broken, false).contains("$`=`$"),
                "{broken}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn identity_scope_does_not_leak_into_independent_sentences() {
        for (source, count) in [
            (
                "zmadu fa li xy gi'a mleca fa li xy vau li no gi'a ge li xy du li no gi li xy su'i pa du li pa",
                2,
            ),
            (
                "zmadu fa li xy gi'a mleca fa li xy vau li no gi'a ke ge li xy du li no gi li xy su'i pa du li pa ke'e",
                2,
            ),
            (
                "zmadu fa li xy gi'a mleca fa li xy vau li no gi'a ge li xy du li no gi li xy su'i pa du li pa vau vau gi'a zmadu vau li re",
                0,
            ),
            ("mi djuno xoi li xy su'i pa du li re", 1),
            ("djuno xoi li xy su'i pa du li re", 1),
            ("mi djuno fi'oi li xy su'i pa du li re fi'au", 1),
            ("ge mi djuno gi do djuno vau xoi li xy su'i pa du li re", 1),
            (
                "li xy ge li pa du li re gi li ci du li vo vau vau je .i li xy su'i pa du li re",
                1,
            ),
            (
                "ge li pa du li re gi li pa du li ci je .i li re du li re vau li vo",
                1,
            ),
        ] {
            assert_eq!(
                render_linear(source).matches('=').count(),
                count,
                "{source}"
            );
            let damaged = format!("mi klama ku ku .i {source}");
            assert_eq!(
                render_recovered(&damaged, false).matches("$`=`$").count(),
                count,
                "{damaged}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn identity_in_forethought_obeys_shared_places() {
        for (source, count) in [
            ("ganai li xy du li re gi li xy su'i re du li vo", 2),
            ("ge li pa du li re gi li pa du li ci vau li vo", 0),
            ("li vo ge li pa du li re gi li pa du li ci", 0),
            (
                "ge li pa du li re gi li pa du li ci gi'e broda vau li vo",
                1,
            ),
            (
                "ge li pa du li re gi'e broda vau li vo gi li pa du li ci",
                1,
            ),
            (
                "ge li pa du li re gi li pa du li ci gi'e bo broda vau li vo",
                1,
            ),
            (
                "ge li pa du li re gi li pa du li ci gi'e ke broda ke'e vau li vo",
                0,
            ),
            (
                "ge ge li pa du li re gi li pa du li ci gi li pa du li vo vau li mu",
                0,
            ),
            (
                "li vo ge ge li pa du li re gi li pa du li ci gi li pa du li vo",
                0,
            ),
            ("li xy ge du li re gi du li ci", 0),
            (
                "li vo ge li pa du li re gi li pa du li ci bi'i ge li pa du li re gi li pa du li ci",
                0,
            ),
            // The second `du` is part of an interval-joined tail, not a whole selbri.
            (
                "ge li pa du li re gi li pa du li ci bi'i ge li pa du li re gi li pa du li ci",
                1,
            ),
            (
                "li mu broda gi'e ge li pa du li re gi li pa du li ci vau li vo",
                0,
            ),
            (
                "ge mi djuno gi do djuno vau lo du'u li re su'i re du li vo kei",
                1,
            ),
            ("ge to li pa du li re toi mi klama gi do cadzu", 1),
            (
                "li vo ge to li pa du li re toi li pa du li re gi li pa du li ci",
                1,
            ),
            ("ge mi djuno gi do djuno vau lu li pa du li re li'u", 1),
            (
                "ge lo nu li pa du li re kei zo'u li pa du li re gi li pa du li ci vau li vo",
                1,
            ),
        ] {
            assert_eq!(
                render_linear(source).matches('=').count(),
                count,
                "{source}"
            );
            let broken = format!("mi klama ku ku .i {source}");
            assert_eq!(
                render_recovered(&broken, false).matches("$`=`$").count(),
                count,
                "{broken}"
            );
        }
        let damaged = "li vo ge li pa du li re gi li pa du li ci vau do'u";
        assert_eq!(
            render_recovered(damaged, false).matches("$`=`$").count(),
            0,
            "{damaged}"
        );
        for (damaged, expected) in [
            ("ge li pa du li re gi li pa du li ci do'u vau li vo", 0),
            ("ge li pa du li re gi li pa du li ci do'u", 1),
        ] {
            assert_eq!(
                render_recovered(damaged, false).matches("$`=`$").count(),
                expected,
                "{damaged}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn forethought_identity_readings_remain_distinct() {
        let mut seen = [
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
        ];
        for source in [
            "ge li pa du li re gi li pa du li ci",
            "ge li pa na du li re gi li pa du li ci",
            "ge li pa du li re gi li pa du li ci vau li vo",
        ] {
            let document = project(source, acceptance_options());
            let mut mathml = Vec::new();
            crate::mekso::append_mekso_mathml(
                &document,
                crate::Indentation::compact(),
                &mut mathml,
            )
            .unwrap();
            for (set, reading) in seen.iter_mut().zip([
                render(source),
                render_linear(source),
                String::from_utf8(mathml).unwrap(),
            ]) {
                assert!(set.insert(reading), "{source}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn identity_in_nested_sentences() {
        for source in [
            "lo nu li pa du li re kei cu broda",
            "lo poi li pa du li re ku'o broda cu klama",
            "lo broda poi li pa du li re ku'o cu klama",
            "lu li pa du li re li'u",
            "mi klama .i li pa du li re",
        ] {
            assert!(render_linear(source).contains(" = "), "{source}");
            assert_eq!(render_recovered(source, false), render(source), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_identity_survives_errors_outside_its_bridi() {
        for source in [
            "mi klama ku ku .i li pa du li re",
            "li pa du li re .i mi klama ku ku",
            "mi klama ku ku .i lo nu li pa du li re kei cu broda",
            "mi klama ku ku .i lu li pa du li re li'u",
            "lo nu li pa du li re kei cu broda do'u",
            "lu li pa du li re li'u do'u",
        ] {
            let output = render_recovered(source, false);
            assert!(output.contains("$`=`$"), "{source}: {output}");
        }
        // Recovery puts the unexpected word inside the right-hand number.
        assert!(render_recovered("li pa du li re do'u", false).contains("du"));
        assert!(render_recovered("li pa du li", false).contains("du"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn identity_sentence_readings_are_distinct_and_damage_keeps_words() {
        let mut seen = [
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
        ];
        for left in ["pa", "re"] {
            for right in ["ci", "vo"] {
                for predicate in ["du", "na du", "se du"] {
                    let source = format!("li {left} {predicate} li {right}");
                    let document = project(&source, acceptance_options());
                    let mut mathml = Vec::new();
                    crate::mekso::append_mekso_mathml(
                        &document,
                        crate::Indentation::compact(),
                        &mut mathml,
                    )
                    .unwrap();
                    for (set, reading) in seen.iter_mut().zip([
                        render(&source),
                        render_linear(&source),
                        String::from_utf8(mathml).unwrap(),
                    ]) {
                        assert!(set.insert(reading.clone()), "duplicate {source}: {reading}");
                    }
                }
            }
        }
        assert!(render_recovered("li pa du li", false).contains("du"));
    }

    /// The MathML output is one HTML fragment: the words are text with `&`,
    /// `<` and `>` escaped, and each formula is a `<math>` element. Its
    /// spaces are those of the Markdown output.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mathml_document_is_an_html_fragment_with_escaped_words() {
        let math = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">";
        let source = "zoi gy. a<b&c> .gy cu namcu li re";
        let document = project(source, acceptance_options());
        for (indent, expected) in [
            (
                crate::Indentation::compact(),
                format!("zoi gy a&lt;b&amp;c&gt; gy cu namcu li {math}<mn>2</mn></math>"),
            ),
            (
                crate::Indentation::default(),
                format!("zoi gy a&lt;b&amp;c&gt; gy cu namcu li {math}\n  <mn>2</mn>\n</math>"),
            ),
        ] {
            let mut output = Vec::new();
            crate::mekso::append_mekso_mathml(&document, indent, &mut output).expect("MathML");
            let output = String::from_utf8(output).expect("UTF-8");
            assert_eq!(output, expected);
            let fragment = format!("<div>{output}</div>");
            roxmltree::Document::parse(&fragment).expect("one well-formed fragment");
        }
        for source in [
            "li ci su'i vo pi'i mu du li cimu",
            "li pa fe'i re .i mi klama",
            "go li .abu bi'e pi'i vei xy. te'a re ve'o su'i by. bi'e pi'i xy. su'i cy. du li no gi li xy. du li vei va'a by. ku'e su'i ja vu'u fe'a vei by. bi'e te'a re vu'u vo bi'e pi'i .abu bi'e pi'i cy. ve'o ku'e ve'o fe'i re bi'e pi'i .abu",
        ] {
            let document = project(source, acceptance_options());
            let mut mathml = Vec::new();
            crate::mekso::append_mekso_mathml(
                &document,
                crate::Indentation::compact(),
                &mut mathml,
            )
            .expect("MathML");
            let mathml = String::from_utf8(mathml).expect("UTF-8");
            // Each formula takes the place of its Markdown math, with the
            // same words and spaces around it.
            let mut markdown = Vec::new();
            append_mekso_markdown(&document, &mut markdown).expect("Markdown");
            let markdown = String::from_utf8(markdown).expect("UTF-8");
            let mut formulas = 0;
            let mut markdown_words = markdown.clone();
            let mut mathml_words = mathml.clone();
            for run in &document.runs {
                if let data!(MeksoRun::Formula { expression, .. }) = run.as_data() {
                    let mut formula = Vec::new();
                    crate::mekso::write_markdown_math(
                        expression,
                        crate::mekso::MathPlacement::Inline,
                        &mut formula,
                    )
                    .expect("Markdown math");
                    markdown_words =
                        markdown_words.replacen(std::str::from_utf8(&formula).unwrap(), "\u{1}", 1);
                    let mut formula = Vec::new();
                    crate::mekso::write_inline_mathml(
                        expression,
                        crate::Indentation::compact(),
                        &mut formula,
                    )
                    .expect("MathML");
                    mathml_words =
                        mathml_words.replacen(std::str::from_utf8(&formula).unwrap(), "\u{1}", 1);
                    formulas += 1;
                }
            }
            assert!(formulas > 0, "{source}");
            assert_eq!(mathml_words, markdown_words, "{source}");
        }
    }

    /// A word is HTML text: a control character is written as `\u{…}` as in
    /// the other text outputs, then `&`, `<` and `>` are escaped.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mathml_words_escape_controls_and_markup() {
        let mut output = Vec::new();
        crate::mekso::append_mekso_html_prose("a\u{1}<b>&c\n\td", &mut output).expect("text");
        assert_eq!(output, b"a\\u{1}&lt;b&gt;&amp;c\n\td");
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_linear(source: &str) -> String {
        let mut output = Vec::new();
        crate::mekso::append_mekso_linear(&project(source, acceptance_options()), &mut output)
            .expect("linear");
        String::from_utf8(output).expect("UTF-8")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standard_functions_keep_source_and_worker_roundtrip() {
        for source in ["li bi de'o re", "li ne'o re", "li cu'a ni'u re"] {
            let document = project(source, acceptance_options());
            let encoded = serde_json::to_string(&document).unwrap();
            let restored: MeksoDocument = serde_json::from_str(&encoded).unwrap();
            assert_eq!(document, restored, "{source}");
            assert_eq!(render(source), render_recovered(source, false), "{source}");
            let word = if source.contains("de'o") {
                "de'o"
            } else if source.contains("ne'o") {
                "ne'o"
            } else {
                "cu'a"
            };
            assert!(encoded.contains(word), "{source}: {encoded}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standard_functions_show_their_notation() {
        for (source, linear, tex, mathml) in [
            ("li bi de'o re", "li log₂(8)", "log", "<msub>"),
            (
                "li ne'o vei pa su'i re ve'o",
                "li (1 + 2)!",
                "!",
                "<mo>!</mo>",
            ),
            ("li cu'a ni'u re", "li |−2|", "|", "<mo>|</mo>"),
        ] {
            assert_eq!(render_linear(source), linear, "{source}");
            assert!(render(source).contains(tex), "{source}");
            assert!(formula_mathml(source).join("").contains(mathml), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indexed_standard_functions_keep_their_notation() {
        for (word, sign) in [("de'o", "log"), ("ne'o", "!"), ("cu'a", "|")] {
            for source in [
                format!("li vei pe'o {word} vei re ve'o ku'e ve'o xi ci"),
                format!("li vei vei pe'o {word} vei re ve'o ku'e ve'o ve'o xi ci"),
            ] {
                assert!(render_linear(&source).contains(sign), "{source}");
                assert!(render(&source).contains(sign), "{source}");
                assert!(formula_mathml(&source).join("").contains(sign), "{source}");
            }
        }
    }

    /// Exercise the same operand family both inside and around each function.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standard_function_operand_matrix() {
        let operands = [
            "me'i re",
            "ni'u re",
            "ji'i re",
            "re fi'u ci",
            "re ce'i",
            "xy. boi xi re",
            "vei re te'a ci ve'o",
            "ma'o fy. te'u re",
            "jo'i re boi ci",
            "tu'o",
            "xo",
            "vei pa su'i re ve'o",
            "vei pa pi'i re ve'o",
            "xy. jo'e zy.",
            "ne'o re",
            "cu'a re",
        ];
        for operator in ["de'o", "ne'o", "cu'a"] {
            for operand in operands {
                let call = format!("pe'o {operator} {operand} ku'e");
                let bounded_call = format!("pe'o {operator} vei {operand} ve'o ku'e");
                for (position, source) in [
                    format!("li {call}"),
                    format!("li {bounded_call} te'a re"),
                    format!("li {bounded_call} pi'i ci"),
                    format!("li {bounded_call} fe'i ci"),
                    format!("li vei {bounded_call} ve'o xi ci"),
                    format!("li si'i vei {bounded_call} ve'o ky. boi ry."),
                ]
                .into_iter()
                .enumerate()
                {
                    let linear = render_linear(&source);
                    let tex = render(&source);
                    let mathml = formula_mathml(&source).join("");
                    if source == format!("li {call}") {
                        let expected = if operand == "tu'o" {
                            operator
                        } else {
                            match operator {
                                "de'o" => "log",
                                "ne'o" => "!",
                                "cu'a" => "|",
                                _ => unreachable!(),
                            }
                        };
                        assert!(linear.contains(expected), "{source}: {linear}");
                    }
                    assert_eq!(tex, render_recovered(&source, false), "{source}");
                    if position > 0 && !(position == 4 && operand == "tu'o") {
                        let (linear_marker, tex_marker, mathml_marker) = match position {
                            1 => ("²", "^{2}", "<msup>"),
                            2 => (" × 3", "\\times 3", "<mo>×</mo>"),
                            3 => (" ÷ 3", "\\frac{", "<mfrac>"),
                            4 => ("₃", "_{3}", "<msub>"),
                            5 => ("∑_", "\\sum_", "∑"),
                            _ => unreachable!(),
                        };
                        assert!(linear.contains(linear_marker), "{source}: {linear}");
                        assert!(tex.contains(tex_marker), "{source}: {tex}");
                        assert!(mathml.contains(mathml_marker), "{source}: {mathml}");
                        if operand != "tu'o" {
                            let sign = match operator {
                                "de'o" => "log",
                                "ne'o" => "!",
                                "cu'a" => "|",
                                _ => unreachable!(),
                            };
                            assert!(
                                linear.contains(sign)
                                    && tex.contains(sign)
                                    && mathml.contains(sign),
                                "{source}"
                            );
                            if position == 1 || position == 4 {
                                assert!(
                                    linear.rfind(sign) < linear.rfind(linear_marker),
                                    "{source}: {linear}"
                                );
                                assert!(tex.rfind(sign) < tex.rfind(tex_marker), "{source}: {tex}");
                                assert!(
                                    mathml.find(mathml_marker) < mathml.find(sign),
                                    "{source}: {mathml}"
                                );
                            } else if position == 2 {
                                assert!(
                                    linear.rfind(sign) < linear.rfind(linear_marker),
                                    "{source}: {linear}"
                                );
                                assert!(tex.rfind(sign) < tex.rfind(tex_marker), "{source}: {tex}");
                                assert!(
                                    mathml.rfind(sign) < mathml.rfind(mathml_marker),
                                    "{source}: {mathml}"
                                );
                            } else {
                                if position == 3 {
                                    assert!(
                                        linear.rfind(sign) < linear.rfind(linear_marker),
                                        "{source}: {linear}"
                                    );
                                } else {
                                    assert!(
                                        linear.find(linear_marker) < linear.find(sign),
                                        "{source}: {linear}"
                                    );
                                }
                                assert!(tex.find(tex_marker) < tex.find(sign), "{source}: {tex}");
                                assert!(
                                    mathml.find(mathml_marker) < mathml.find(sign),
                                    "{source}: {mathml}"
                                );
                            }
                        }
                    }
                    println!("{source}\t{linear}\t{tex}\t{mathml}");
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standard_functions_keep_words_with_elisions() {
        for (source, parts) in [
            ("li bi de'o re", &["8", "boi", "de'o", "2", "boi"][..]),
            ("li ne'o re", &["ne'o", "2", "boi"][..]),
            ("li cu'a re", &["cu'a", "2", "boi"][..]),
        ] {
            let rendered = render_with_elision(source);
            let mut rest = rendered.as_str();
            for part in parts {
                let Some((_, after)) = rest.split_once(*part) else {
                    panic!("{source}: {rendered}");
                };
                rest = after;
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn logarithm_keeps_one_written_base_group() {
        let source = "li re de'o vei ci su'i vo ve'o";
        assert_eq!(render_linear(source), "li log_(3 + 4)(2)");
        let math = formula_mathml(source).join("");
        assert_eq!(math.matches("<mo>(</mo>").count(), 2, "{math}");
        assert_eq!(math.matches("<mo>)</mo>").count(), 2, "{math}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_unary_functions_keep_their_boundaries() {
        for (source, expected) in [
            ("li ne'o ne'o re", "li (2!)!"),
            ("li cu'a cu'a re", "li |(|2|)|"),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
            assert_eq!(render(source), render_recovered(source, false), "{source}");
            let math = formula_mathml(source).join("");
            assert!(!math.is_empty(), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn factorial_is_bare_in_infix_slots_but_grouped_as_a_power_base() {
        let fact = standard_function(
            StandardFunction::Factorial,
            vec![numeral("2".to_owned(), new!(WordSpan { start: 1, end: 2 }))],
            new!(WordSpan { start: 0, end: 2 }),
        );
        assert!(matches!(
            fence_compound(fact.clone()).as_data(),
            data!(MeksoExpr::StandardFunction { .. })
        ));
        assert!(matches!(
            script_base(fact).as_data(),
            data!(MeksoExpr::Group { .. })
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn modified_standard_functions_keep_words() {
        for (source, word) in [
            ("li ne'o .ui re", "ne'o"),
            ("li cu'a .ui re", "cu'a"),
            ("li re de'o .ui ci", "de'o"),
        ] {
            assert!(render(source).contains(word), "{source}");
            assert!(render_linear(source).contains(word), "{source}");
            let mut html = Vec::new();
            crate::mekso::append_mekso_mathml(
                &project(source, acceptance_options()),
                crate::Indentation::compact(),
                &mut html,
            )
            .unwrap();
            assert!(String::from_utf8(html).unwrap().contains(word), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn incomplete_standard_functions_keep_their_words() {
        for (source, word) in [
            ("li ne'o tu'o", "ne'o"),
            ("li cu'a tu'o", "cu'a"),
            ("li tu'o de'o re", "de'o"),
            ("li re de'o tu'o", "de'o"),
            ("li ne'o tu'o boi xi pa", "ne'o"),
            ("li ne'o vei tu'o boi xi pa ve'o", "ne'o"),
            ("li cu'a tu'o xi pa", "cu'a"),
            ("li de'o tu'o boi xi pa", "de'o"),
            ("li re de'o tu'o boi xi pa", "de'o"),
            ("li pe'o de'o re boi tu'o boi xi pa ku'e", "de'o"),
            ("li ne'o re boi ci", "ne'o"),
            ("li cu'a re boi ci", "cu'a"),
            ("li se ne'o re", "se"),
            ("li na'e cu'a re", "na'e"),
        ] {
            assert!(render_linear(source).contains(word), "{source}");
            assert!(render(source).contains(word), "{source}");
            assert!(formula_mathml(source).join("").contains(word), "{source}");
        }
        let real_base = "li ne'o re boi xi tu'o";
        assert!(render_linear(real_base).contains('!'));
        assert!(render(real_base).contains('!'));
        assert!(formula_mathml(real_base).join("").contains("<mo>!</mo>"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linear_repeat_and_indexed_root_keep_their_notation() {
        assert_eq!(render_linear("li no pi ra'e ci"), "li 0.(3)");
        assert_eq!(render_linear("li re fe'a ci"), "li 2 fe'a 3");
        assert_eq!(render_linear("li re fe'a ci su'i vo"), "li (2 fe'a 3) + 4");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indexed_roots_bound_compound_operands() {
        for (source, expected) in [
            ("li ni'u pa fe'a re", "li (−1) fe'a 2"),
            ("li me'i re fe'a ci", "li (<2) fe'a 3"),
            (
                "li pa bi'i re fe'a ci bi'i vo",
                "li (1 bi'i 2) fe'a (3 bi'i 4)",
            ),
            ("li pa fe'a re ka'o ci", "li 1 fe'a (2 ka'o 3)"),
            ("li pa fe'a ni'u re", "li 1 fe'a (−2)"),
            ("li pa fe'a me'i re", "li 1 fe'a (<2)"),
            ("li vei ni'u pa ve'o fe'a re", "li (−1) fe'a 2"),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
        }
    }

    /// Exercise every unbounded expression shape on both sides of every link
    /// structure. A stacked division needs the pair in linear text only.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn structural_link_operand_matrix() {
        let word = |text: &str, at: usize| {
            new!(MeksoExpr::Literal {
                parts: vec![text.to_owned()],
                words: new!(WordSpan {
                    start: at,
                    end: at + 1
                }),
            })
        };
        let number = |at: usize| {
            numeral(
                "2".to_owned(),
                new!(WordSpan {
                    start: at,
                    end: at + 1
                }),
            )
        };
        let name = |at: usize| {
            identifier(
                Base::Latin(Latin::X),
                false,
                new!(WordSpan {
                    start: at,
                    end: at + 1
                }),
            )
        };
        let value = |kind: usize, at: usize| {
            let words = new!(WordSpan {
                start: at,
                end: at + 3
            });
            match kind {
                0 => new!(MeksoExpr::Prefix {
                    operator: MeksoPrefix::LessThan,
                    body: Box::new(number(at + 1)),
                    words
                }),
                1 => new!(MeksoExpr::Signed {
                    sign: MeksoNumberSign::Negative,
                    body: Box::new(number(at + 1)),
                    words
                }),
                2 => new!(MeksoExpr::Literal {
                    parts: vec!["re".to_owned(), "ka'o".to_owned(), "ci".to_owned()],
                    words
                }),
                3 => row(vec![
                    number(at),
                    new!(MeksoExpr::Space),
                    word("ka'o", at + 1),
                    new!(MeksoExpr::Space),
                    number(at + 2),
                ]),
                4 | 5 => new!(MeksoExpr::Fraction {
                    kind: if kind == 4 {
                        FractionKind::Literal
                    } else {
                        FractionKind::Division
                    },
                    numerator: Box::new(number(at)),
                    denominator: Box::new(number(at + 2)),
                    words
                }),
                6 => new!(MeksoExpr::Repeat {
                    prefix: Box::new(numeral(
                        "0.".to_owned(),
                        new!(WordSpan {
                            start: at,
                            end: at + 1
                        })
                    )),
                    period: "3".to_owned(),
                    words
                }),
                7 => chain(number(at), HorizontalOperator::Add, number(at + 2)),
                8 => new!(MeksoExpr::Interval {
                    left: Box::new(number(at)),
                    operator: Box::new(word("bi'i", at + 1)),
                    right: Box::new(number(at + 2)),
                    words
                }),
                9 => named_infix(number(at), word("gei", at + 1), number(at + 2)),
                10 => new!(MeksoExpr::Postfix {
                    left: Box::new(number(at)),
                    right: Box::new(number(at + 1)),
                    operator: Box::new(word("su'i", at + 2)),
                    words
                }),
                11 => new!(MeksoExpr::NamedGroup {
                    introducer: Box::new(word("na'u", at)),
                    body: Box::new(number(at + 1)),
                    words
                }),
                12 => new!(MeksoExpr::Root {
                    radicand: Box::new(number(at)),
                    index: Some(Box::new(number(at + 2))),
                    words
                }),
                13 | 14 => {
                    let base =
                        parenthesized(chain(number(at), HorizontalOperator::Add, number(at + 2)));
                    let script = Box::new(number(at + 4));
                    let words = new!(WordSpan {
                        start: at,
                        end: at + 5
                    });
                    if kind == 13 {
                        new!(MeksoExpr::Power {
                            base: Box::new(base),
                            exponent: script,
                            words
                        })
                    } else {
                        new!(MeksoExpr::Index {
                            kind: IndexKind::Subscript,
                            base: Box::new(base),
                            index: script,
                            words
                        })
                    }
                }
                15 => new!(MeksoExpr::Sum {
                    body: Box::new(parenthesized(number(at + 1))),
                    variable: Box::new(name(at + 2)),
                    range: Box::new(identifier(
                        Base::Latin(Latin::Y),
                        false,
                        new!(WordSpan {
                            start: at + 3,
                            end: at + 4
                        })
                    )),
                    words: new!(WordSpan {
                        start: at,
                        end: at + 4
                    })
                }),
                _ => unreachable!(),
            }
        };
        for kind in 0..16 {
            for link in 0..9 {
                for left in [true, false] {
                    let target = value(kind, if left { 10 } else { 40 });
                    let mut bare_linear = Vec::new();
                    crate::mekso::write_mekso_linear(&target, &mut bare_linear).unwrap();
                    let bare_linear = String::from_utf8(bare_linear).unwrap();
                    let mut bare_tex = Vec::new();
                    crate::mekso::write_tex_body(&target, &mut bare_tex).unwrap();
                    let bare_tex = String::from_utf8(bare_tex)
                        .unwrap()
                        .replace("\\left", "")
                        .replace("\\right", "");
                    let mut bare_math = Vec::new();
                    crate::mekso::write_inline_mathml(
                        &target,
                        crate::Indentation::compact(),
                        &mut bare_math,
                    )
                    .unwrap();
                    let bare_math = String::from_utf8(bare_math).unwrap();
                    let inner = bare_math.strip_prefix("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">").unwrap().strip_suffix("</math>").unwrap();
                    let first = if left { target.clone() } else { number(10) };
                    let last = if left { number(40) } else { target };
                    let make_group = |body: MeksoExpr| {
                        let span = body.words().unwrap();
                        written_parentheses(
                            new!(WordSpan {
                                start: span.start - 1,
                                end: span.end + 1
                            }),
                            body,
                        )
                    };
                    let written_target = link == 7 && !left;
                    let expr = match link {
                        0 | 1 => {
                            let operator = if link == 0 {
                                operator_symbol("∪", new!(WordSpan { start: 30, end: 31 }))
                            } else {
                                word("bi'i", 30)
                            };
                            let words = span(&first, &last);
                            new!(MeksoExpr::Interval {
                                left: Box::new(fence_compound(first)),
                                operator: Box::new(operator),
                                right: Box::new(fence_compound(last)),
                                words
                            })
                        }
                        2 => linked_row(
                            Vec::new(),
                            if left { first } else { word("tu'o", 10) },
                            vec![(
                                vec![word("jo'e", 30)],
                                if left { word("tu'o", 40) } else { last },
                            )],
                        ),
                        3 => linked_row(
                            Vec::new(),
                            first,
                            vec![
                                (vec![word("jo'e", 30)], last),
                                (vec![word("jo'e", 50)], number(60)),
                            ],
                        ),
                        4 => linked_row(
                            Vec::new(),
                            first,
                            vec![(vec![word("se", 29), word("jo'e", 30)], last)],
                        ),
                        5 => linked_row(
                            Vec::new(),
                            first,
                            vec![(vec![word("jo'e", 29), word("nai", 30)], last)],
                        ),
                        6 => linked_row(
                            Vec::new(),
                            first,
                            vec![(vec![word("jo'e", 29), word("bo", 30)], last)],
                        ),
                        7 => linked_row(
                            Vec::new(),
                            first,
                            vec![(vec![word("jo'e", 30)], make_group(last))],
                        ),
                        8 => linked_row(
                            vec![word("jo'e gi", 1)],
                            first,
                            vec![(vec![word("gi", 30)], last)],
                        ),
                        _ => unreachable!(),
                    };
                    let mut linear = Vec::new();
                    crate::mekso::write_mekso_linear(&expr, &mut linear).unwrap();
                    let linear = String::from_utf8(linear).unwrap();
                    assert!(
                        linear.contains(&format!("({bare_linear})")),
                        "{kind} {link} {left}: {linear}"
                    );
                    let mut tex = Vec::new();
                    crate::mekso::write_tex_body(&expr, &mut tex).unwrap();
                    let tex = String::from_utf8(tex)
                        .unwrap()
                        .replace("\\left", "")
                        .replace("\\right", "");
                    if kind == 5 && !written_target {
                        assert!(
                            tex.contains(&bare_tex) && !tex.contains(&format!("({bare_tex})")),
                            "{kind} {link} {left}: {tex}"
                        );
                    } else {
                        assert!(
                            tex.contains(&format!("({bare_tex})")),
                            "{kind} {link} {left}: {tex}"
                        );
                    }
                    let mut math = Vec::new();
                    crate::mekso::write_inline_mathml(
                        &expr,
                        crate::Indentation::compact(),
                        &mut math,
                    )
                    .unwrap();
                    let math = String::from_utf8(math).unwrap();
                    let enclosed = format!("<mrow><mo>(</mo>{inner}<mo>)</mo></mrow>");
                    if kind == 5 && !written_target {
                        assert!(
                            math.contains(inner) && !math.contains(&enclosed),
                            "{kind} {link} {left}: {math}"
                        );
                    } else {
                        assert!(math.contains(&enclosed), "{kind} {link} {left}: {math}");
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn link_operand_boundary_matrix() {
        let operands = [
            (
                "me'i re",
                "(<2)",
                "(<2)",
                "<mrow><mo>(</mo><mrow><mo>&lt;</mo><mn>2</mn></mrow><mo>)</mo></mrow>",
            ),
            (
                "ni'u re",
                "(−2)",
                "(-2)",
                "<mrow><mo>(</mo><mrow><mo>−</mo><mn>2</mn></mrow><mo>)</mo></mrow>",
            ),
            (
                "re ka'o ci",
                "(2 ka'o 3)",
                r"(2\;\text{ka'o}\;3)",
                "<mrow><mo>(</mo><mrow><mn>2</mn><mspace width=\"0.25em\"/><mtext>ka'o</mtext><mspace width=\"0.25em\"/><mn>3</mn></mrow><mo>)</mo></mrow>",
            ),
            (
                "pa fi'u re",
                "(1/2)",
                "(1/2)",
                "<mrow><mo>(</mo><mrow><mn>1</mn><mo>/</mo><mn>2</mn></mrow><mo>)</mo></mrow>",
            ),
            (
                "no pi ra'e ci",
                "(0.(3))",
                r"(0.\overline{3})",
                "<mrow><mo>(</mo><mrow><mn>0.</mn><mover accent=\"true\"><mn>3</mn><mo stretchy=\"true\">¯</mo></mover></mrow><mo>)</mo></mrow>",
            ),
            (
                "ci pi pi re",
                "(ci pi pi re)",
                r"(\text{ci pi pi re})",
                "<mrow><mo>(</mo><mtext>ci pi pi re</mtext><mo>)</mo></mrow>",
            ),
        ];
        let cases = [
            ("li {v} jo'e pa", "li {v} ∪ 1", 1),
            ("li pa jo'e {v}", "li 1 ∪ {v}", 1),
            ("li {v} bi'i pa", "li {v} bi'i 1", 1),
            ("li pa bi'i {v}", "li 1 bi'i {v}", 1),
            ("li {v} jo'e tu'o", "li ({v} jo'e tu'o)", 2),
            ("li tu'o jo'e {v}", "li (tu'o jo'e {v})", 2),
            ("li {v} jo'e pa jo'e ci", "li ({v} jo'e 1 jo'e 3)", 2),
            ("li pa jo'e ci jo'e {v}", "li (1 jo'e 3 jo'e {v})", 2),
            ("li {v} se jo'e pa", "li ({v} se jo'e 1)", 2),
            ("li pa se jo'e {v}", "li (1 se jo'e {v})", 2),
            ("li {v} jo'e nai pa", "li ({v} jo'e nai 1)", 2),
            ("li pa jo'e nai {v}", "li (1 jo'e nai {v})", 2),
            ("li {v} jo'e bo pa", "li ({v} jo'e bo 1)", 2),
            ("li pa jo'e bo {v}", "li (1 jo'e bo {v})", 2),
            ("li {v} jo'e ke pa ke'e", "li ({v} jo'e (1))", 3),
            ("li pa jo'e ke {v} ke'e", "li (1 jo'e {v})", 2),
            ("li jo'e gi {v} gi pa", "li (jo'e gi {v} gi 1)", 2),
            ("li jo'e gi pa gi {v}", "li (jo'e gi 1 gi {v})", 2),
        ];
        for (spoken, linear_operand, tex_operand, math_operand) in operands {
            for (input, expected, pairs) in cases {
                let source = input.replace("{v}", spoken);
                assert_eq!(
                    render_linear(&source),
                    expected.replace("{v}", linear_operand),
                    "{source}"
                );
                let tex = render(&source);
                assert!(tex.contains(tex_operand), "{source}: {tex}");
                assert_eq!(tex.matches('(').count(), pairs, "{source}: {tex}");
                let math = formula_mathml(&source).join("");
                assert!(math.contains(math_operand), "{source}: {math}");
                assert_eq!(
                    math.matches("<mo>(</mo>").count(),
                    pairs,
                    "{source}: {math}"
                );
                assert_eq!(
                    math.matches("<mo>)</mo>").count(),
                    pairs,
                    "{source}: {math}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_link_rows_keep_operand_scope() {
        for (source, expected) in [
            ("li me'i re jo'e tu'o", "li ((<2) jo'e tu'o)"),
            ("li tu'o jo'e re ka'o ci", "li (tu'o jo'e (2 ka'o 3))"),
            ("li me'i re jo'e re jo'e ci", "li ((<2) jo'e 2 jo'e 3)"),
            ("li me'i re se jo'e ci", "li ((<2) se jo'e 3)"),
            ("li me'i re jo'e nai ci", "li ((<2) jo'e nai 3)"),
            ("li me'i re jo'e bo ci", "li ((<2) jo'e bo 3)"),
            ("li me'i re jo'e ke ci ke'e", "li ((<2) jo'e (3))"),
            ("li jo'e gi me'i re gi ci", "li (jo'e gi (<2) gi 3)"),
            ("li pa jo'e nai me'i re", "li (1 jo'e nai (<2))"),
            ("li pa se jo'e me'i re", "li (1 se jo'e (<2))"),
            ("li pa jo'e bo me'i re", "li (1 jo'e bo (<2))"),
            ("li pa jo'e ke me'i re ke'e", "li (1 jo'e (<2))"),
            ("li jo'e gi pa gi me'i re", "li (jo'e gi 1 gi (<2))"),
            ("li pa jo'e re jo'e me'i ci", "li (1 jo'e 2 jo'e (<3))"),
            ("li tu'o jo'e me'i re", "li (tu'o jo'e (<2))"),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
            let tex = render(source);
            assert!(
                tex.contains("(<2)")
                    || tex.contains("(<3)")
                    || tex.contains(r"(2\;\text{ka'o}\;3)"),
                "{source}: {tex}"
            );
            let math = formula_mathml(source).join("");
            let pairs = if source == "li me'i re jo'e ke ci ke'e" {
                3
            } else {
                2
            };
            assert_eq!(
                math.matches("<mo>(</mo>").count(),
                pairs,
                "{source}: {math}"
            );
            assert_eq!(
                math.matches("<mo>)</mo>").count(),
                pairs,
                "{source}: {math}"
            );
            assert!(
                math.contains("<mo>(</mo><mrow><mo>&lt;</mo><mn>2</mn></mrow><mo>)</mo>")
                    || math.contains("<mo>(</mo><mrow><mo>&lt;</mo><mn>3</mn></mrow><mo>)</mo>")
                    || (math.contains("<mo>(</mo><mrow><mn>2</mn>")
                        && math.contains("<mtext>ka'o</mtext>")),
                "{source}: {math}"
            );
        }
        let source = "li re fe'i ci gei vo";
        assert_eq!(render_linear(source), "li (2 ÷ 3) gei 4");
        let tex = render(source);
        assert!(tex.contains(r"\frac{2}{3}\;\text{gei}"), "{tex}");
        assert!(!tex.contains(r"\left(\frac"), "{tex}");
        let math = formula_mathml(source).join("");
        assert!(math.contains("<mfrac>"), "{math}");
        assert!(!math.contains("<mo>(</mo>"), "{math}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn signed_sum_range_endpoints_remain_simple() {
        for source in [
            "li si'i xy. boi ky. vei ni'u pa bi'i ci ve'o",
            "li si'i xy. boi ky. vei pa bi'i ni'u ci ve'o",
        ] {
            assert!(render_linear(source).contains('∑'), "{source}");
            assert!(render(source).contains("\\sum"), "{source}");
            assert!(formula_mathml(source).join("").contains('∑'), "{source}");
        }
        for source in [
            "li si'i xy. boi ky. vei vei ni'u pa ve'o bi'i ci ve'o",
            "li si'i xy. boi ky. vei pa bi'i vei ni'u ci ve'o ve'o",
        ] {
            assert!(!render_linear(source).contains('∑'), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn links_bound_each_compound_operand_in_every_format() {
        for (source, expected, tex_fragment, left) in [
            ("li me'i re jo'e ci", "li (<2) ∪ 3", r"(<2)\;\cup\;3", true),
            ("li pa jo'e me'i re", "li 1 ∪ (<2)", r"1\;\cup\;(<2)", false),
            ("li me'i re ku'a ci", "li (<2) ∩ 3", r"(<2)\;\cap\;3", true),
            (
                "li pa ku'a re ka'o ci",
                "li 1 ∩ (2 ka'o 3)",
                r"1\;\cap\;(2\;\text{ka'o}\;3)",
                false,
            ),
            (
                "li pa ka'o re jo'e ci",
                "li (1 ka'o 2) ∪ 3",
                r"(1\;\text{ka'o}\;2)\;\cup\;3",
                true,
            ),
            (
                "li pa jo'e re ka'o ci",
                "li 1 ∪ (2 ka'o 3)",
                r"1\;\cup\;(2\;\text{ka'o}\;3)",
                false,
            ),
            ("li ni'u pa jo'e re", "li (−1) ∪ 2", r"(-1)\;\cup\;2", true),
            ("li pa jo'e ni'u re", "li 1 ∪ (−2)", r"1\;\cup\;(-2)", false),
            (
                "li pa fi'u re jo'e ci",
                "li (1/2) ∪ 3",
                r"(1/2)\;\cup\;3",
                true,
            ),
            (
                "li pa jo'e re fi'u ci",
                "li 1 ∪ (2/3)",
                r"1\;\cup\;(2/3)",
                false,
            ),
            (
                "li vei me'i re ve'o jo'e ci",
                "li (<2) ∪ 3",
                r"(<2)\;\cup\;3",
                true,
            ),
            (
                "li me'i re bi'i ci",
                "li (<2) bi'i 3",
                r"(<2)\;\text{bi'i}\;3",
                true,
            ),
            (
                "li pa bi'o ni'u re",
                "li 1 bi'o (−2)",
                r"1\;\text{bi'o}\;(-2)",
                false,
            ),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
            let tex = render(source);
            assert!(tex.contains(tex_fragment), "{source}: {tex}");
            let math = formula_mathml(source).join("");
            let document = roxmltree::Document::parse(&math).expect("MathML");
            let row = document
                .root_element()
                .first_element_child()
                .expect("link row");
            let mut children = row
                .children()
                .filter(|node| node.is_element() && node.tag_name().name() != "mspace");
            let operand = if left {
                children.next()
            } else {
                children.next_back()
            }
            .expect("operand");
            let mut ends = operand.children().filter(|node| node.is_element());
            assert_eq!(
                ends.next().and_then(|node| node.text()),
                Some("("),
                "{source}: {math}"
            );
            assert_eq!(
                ends.next_back().and_then(|node| node.text()),
                Some(")"),
                "{source}: {math}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_link_and_division_operands_keep_their_words() {
        for (source, word, symbol) in [
            ("li tu'o jo'e xy.", "jo'e", '∪'),
            ("li pa jo'e tu'o", "jo'e", '∪'),
            ("li vei tu'o ve'o ku'a pa", "ku'a", '∩'),
            ("li pa ku'a vei tu'o ve'o", "ku'a", '∩'),
            ("li tu'o fe'i pa", "fe'i", '÷'),
            ("li pa fe'i vei tu'o ve'o", "fe'i", '÷'),
            ("li pe'o fe'i tu'o boi pa ku'e", "fe'i", '÷'),
            ("li pe'o fe'i pa boi vei tu'o ve'o ku'e", "fe'i", '÷'),
            ("li fu'a tu'o boi pa fe'i", "fe'i", '÷'),
            ("li fu'a pa boi tu'o fe'i", "fe'i", '÷'),
        ] {
            let linear = render_linear(source);
            assert!(
                linear.contains(word) && !linear.contains(symbol),
                "{source}: {linear}"
            );
            let tex = render(source);
            assert!(tex.contains(word), "{source}: {tex}");
            let sign = match symbol {
                '∪' => "\\cup",
                '∩' => "\\cap",
                '÷' => "\\div",
                _ => unreachable!(),
            };
            assert!(!tex.contains(sign), "{source}: {tex}");
            let math = formula_mathml(source).join("");
            assert!(
                math.contains(word) && !math.contains(symbol),
                "{source}: {math}"
            );
            if word == "fe'i" {
                assert!(!math.contains("<mfrac>"), "{source}: {math}");
            }
        }
        for source in [
            "li si'i tu'o boi ky. vei pa bi'i re ve'o",
            "li si'i vei tu'o ve'o ky. vei pa bi'i re ve'o",
            "li si'i pa boi tu'o vei pa bi'i re ve'o",
            "li si'i pa boi ky. vei tu'o ve'o",
        ] {
            assert!(!render_linear(source).contains('∑'), "{source}");
            assert!(render(source).contains("si'i"), "{source}");
            assert!(formula_mathml(source).join("").contains("si'i"), "{source}");
        }
        let literal = render_linear("li tu'o fi'u re");
        assert!(literal.contains("tu'o") && literal.contains("fi'u") && !literal.contains('/'));
        assert!(render("li tu'o fi'u re").contains("fi'u"));
        assert!(formula_mathml("li tu'o fi'u re").join("").contains("fi'u"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn set_links_keep_grouping_in_surrounding_operations() {
        for (source, expected) in [
            ("li pa su'i re jo'e ci", "li 1 + (2 ∪ 3)"),
            ("li pa jo'e re pi'i ci", "li (1 ∪ 2) × 3"),
            ("li pa jo'e re te'a ci", "li (1 ∪ 2)³"),
            ("li xy. boi xi vei pa jo'e re ve'o", "li 𝑥_(1 ∪ 2)"),
            ("li pa jo'e re fe'a ci", "li (1 ∪ 2) fe'a 3"),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
            assert!(render(source).contains("\\cup"), "{source}");
            assert!(
                formula_mathml(source).join("").contains("<mo>∪</mo>"),
                "{source}"
            );
        }
        for source in [
            "li ma'o fy te'u vei pa jo'e re ve'o",
            "li vei pa jo'e re ve'o bi'i ci",
            "vei pa jo'e re ve'o prenu cu klama",
            "li si'i xy. boi ky. vei pa jo'e re ve'o",
            "li si'i vei pa jo'e re ve'o ky. vei pa bi'i ci ve'o",
        ] {
            let text = render_linear(source);
            assert!(text.contains('∪'), "{source}: {text}");
            assert!(render(source).contains("\\cup"), "{source}");
            assert!(
                formula_mathml(source).join("").contains("<mo>∪</mo>"),
                "{source}"
            );
        }
        assert!(render_linear("li si'i vei pa jo'e re ve'o ky. vei pa bi'i ci ve'o").contains('∑'));
        // A set is not a simple interval for the sum shortcut.
        assert!(!render_linear("li si'i xy. boi ky. vei pa jo'e re ve'o").contains('∑'));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn distinct_readings_differ_in_every_form() {
        for (left, right) in [
            ("li pai", "li ge'o py."),
            ("li fi'u", "li ge'o py. bu"),
            ("li dau", "li ga'e .abu"),
            ("li dau fei", "li ga'e .abu by."),
            ("li by cy", "li tei by cy foi"),
        ] {
            assert_ne!(
                render_linear(left),
                render_linear(right),
                "{left} / {right}"
            );
            assert_ne!(render(left), render(right), "{left} / {right}");
            assert_ne!(
                formula_mathml(left),
                formula_mathml(right),
                "{left} / {right}"
            );
        }
        let mut seen = [
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        ];
        for word in ["de'o", "ne'o", "cu'a"] {
            for operand in ["re", "ci", "me'i re", "ni'u re", "re fi'u ci", "xo", "xy."] {
                let source = format!("li pe'o {word} {operand} ku'e");
                let outputs = [
                    render(&source),
                    formula_mathml(&source).join(""),
                    render_linear(&source),
                ];
                for (seen, output) in seen.iter_mut().zip(outputs) {
                    assert!(
                        seen.insert(output.clone(), source.clone()).is_none(),
                        "{source}: {output}"
                    );
                }
            }
        }
        for source in [
            "li sa'o xy. boi ky.",
            "li sa'o xy. boi ky. boi re",
            "li ri'o xy. boi ky. vei no bi'o pa ve'o",
            "li dy. xi ky.",
            "li ga'e dy. xi ky.",
            "li ma'o dy. te'u xy.",
            "li ma'o ga'e dy. te'u xy.",
            "li dy. pi'i ky.",
            "li tei dy. ky. foi",
            "li jau xi ky.",
        ] {
            let outputs = [
                render(source),
                formula_mathml(source).join(""),
                render_linear(source),
            ];
            for (seen, output) in seen.iter_mut().zip(outputs) {
                assert!(
                    seen.insert(output.clone(), source.to_owned()).is_none(),
                    "{source}: {output}"
                );
            }
        }
    }

    /// Seed the generated comparisons with written digits and constants.
    #[requires(true)]
    #[ensures(true)]
    fn seed_fixed_notation(seen: &mut [std::collections::HashMap<Vec<u8>, String>; 3]) {
        let words = new!(WordSpan { start: 0, end: 1 });
        let mut items = Vec::new();
        for first in "0123456789ABCDEF".chars() {
            items.push((format!("digit {first}"), numeral(first.to_string(), words)));
            for second in "0123456789ABCDEF".chars() {
                let text = format!("{first}{second}");
                items.push((format!("digit {text}"), numeral(text, words)));
            }
        }
        for (label, base, upright) in [
            ("pi", Base::Greek(Greek::Pi), false),
            ("phi", Base::Greek(Greek::Phi), false),
            ("e constant", Base::Latin(Latin::E), true),
            ("i constant", Base::Latin(Latin::I), true),
            ("aleph", Base::Aleph, false),
        ] {
            items.push((label.to_owned(), identifier(base, upright, words)));
        }
        items.push(("infinity".to_owned(), operator_symbol("∞", words)));
        for (meaning, expr) in items {
            let mut output = [Vec::new(), Vec::new(), Vec::new()];
            crate::mekso::write_tex_body(&expr, &mut output[0]).unwrap();
            crate::mekso::write_inline_mathml(&expr, crate::Indentation::compact(), &mut output[1])
                .unwrap();
            crate::mekso::write_mekso_linear(&expr, &mut output[2]).unwrap();
            for (seen, written) in seen.iter_mut().zip(output) {
                if let Some(other) = seen.insert(written, meaning.clone()) {
                    assert_eq!(other, meaning);
                }
            }
        }
    }

    /// Check the complete table of individual alphabet letters in each writer.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn alphabet_signs_do_not_collide() {
        let bases = Latin::ALL
            .iter()
            .copied()
            .map(Base::Latin)
            .chain(Greek::ALL.iter().copied().map(Base::Greek))
            .chain(Cyrillic::ALL.iter().copied().map(Base::Cyrillic))
            .chain(Hebrew::ALL.iter().copied().map(Base::Hebrew))
            .chain([Base::Apostrophe, Base::Aleph]);
        let mut seen = [
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        ];
        seed_fixed_notation(&mut seen);
        for base in bases {
            for upper in [false, true] {
                let cased = Cased::simple(base, upper);
                if cased.upper != upper {
                    continue;
                }
                let marks: Vec<_> = Mark::ALL
                    .iter()
                    .copied()
                    .filter(|mark| mark.fits(cased.stem))
                    .collect();
                let mut letters = vec![new!(Letter::Single(cased))];
                for &first in &marks {
                    letters.push(new!(Letter::Marked {
                        base: cased,
                        marks: vec![first]
                    }));
                    for &second in &marks {
                        if first.position() >= second.position() {
                            continue;
                        }
                        letters.push(new!(Letter::Marked {
                            base: cased,
                            marks: vec![first, second]
                        }));
                        for &third in &marks {
                            if second.position() < third.position() {
                                letters.push(new!(Letter::Marked {
                                    base: cased,
                                    marks: vec![first, second, third]
                                }));
                            }
                        }
                    }
                }
                for letter in letters {
                    let spelling = format!("lerfu{letter:?}");
                    // Unicode normalization identifies one written letter in
                    // alternate spellings, such as Cyrillic i plus breve and й.
                    let mut meaning = String::new();
                    letter.append_to(&mut meaning);
                    let name = new!(Name {
                        first: letter,
                        rest: Vec::new(),
                        spelling: vec![spelling],
                    });
                    let expr = letter_name_expression(name, new!(WordSpan { start: 0, end: 1 }));
                    let mut outputs = [Vec::new(), Vec::new(), Vec::new()];
                    crate::mekso::write_tex_body(&expr, &mut outputs[0]).unwrap();
                    crate::mekso::write_inline_mathml(
                        &expr,
                        crate::Indentation::compact(),
                        &mut outputs[1],
                    )
                    .unwrap();
                    crate::mekso::write_mekso_linear(&expr, &mut outputs[2]).unwrap();
                    for (seen, output) in seen.iter_mut().zip(outputs) {
                        if let Some(previous) = seen.insert(output.clone(), meaning.clone()) {
                            assert_eq!(
                                previous,
                                meaning,
                                "collision: {previous} and {meaning}: {}",
                                String::from_utf8_lossy(&output)
                            );
                        }
                    }
                }
            }
        }
        for join in [Join::Fi, Join::Ae, Join::Ij, Join::Eszett] {
            for upper in [false, true] {
                if upper && join == Join::Fi {
                    continue;
                }
                let base = new!(Cased {
                    stem: Stem::Joined(join),
                    upper
                });
                let mut letters = vec![new!(Letter::Single(base))];
                for &mark in Mark::ALL {
                    if mark.fits(base.stem) {
                        letters.push(new!(Letter::Marked {
                            base,
                            marks: vec![mark]
                        }));
                    }
                }
                for letter in letters {
                    let spelling = format!("lerfu{letter:?}");
                    let mut meaning = String::new();
                    letter.append_to(&mut meaning);
                    let name = new!(Name {
                        first: letter,
                        rest: Vec::new(),
                        spelling: vec![spelling]
                    });
                    let expr = letter_name_expression(name, new!(WordSpan { start: 0, end: 1 }));
                    let mut output = [Vec::new(), Vec::new(), Vec::new()];
                    crate::mekso::write_tex_body(&expr, &mut output[0]).unwrap();
                    crate::mekso::write_inline_mathml(
                        &expr,
                        crate::Indentation::compact(),
                        &mut output[1],
                    )
                    .unwrap();
                    crate::mekso::write_mekso_linear(&expr, &mut output[2]).unwrap();
                    for (seen, written) in seen.iter_mut().zip(output) {
                        if let Some(other) = seen.insert(written.clone(), meaning.clone()) {
                            assert_eq!(
                                other,
                                meaning,
                                "collision: {other} and {meaning}: {}",
                                String::from_utf8_lossy(&written)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn all_two_part_letter_names_have_distinct_outputs() {
        let bases = Latin::ALL
            .iter()
            .copied()
            .map(Base::Latin)
            .chain(Greek::ALL.iter().copied().map(Base::Greek))
            .chain(Cyrillic::ALL.iter().copied().map(Base::Cyrillic))
            .chain(Hebrew::ALL.iter().copied().map(Base::Hebrew))
            .chain([Base::Apostrophe, Base::Aleph]);
        let mut letters = Vec::new();
        for base in bases {
            for upper in [false, true] {
                let letter = Cased::simple(base, upper);
                if letter.upper == upper {
                    letters.push(letter);
                }
            }
        }
        let mut seen = [
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        ];
        seed_fixed_notation(&mut seen);
        for &first in &letters {
            for digit in '0'..='9' {
                let meaning = format!("letter-digit {first:?} {digit}");
                let name = new!(Name {
                    first: new!(Letter::Single(first)),
                    rest: vec![new!(Continuation::Digit(digit))],
                    spelling: vec![format!("lerfu{meaning}")],
                });
                let expr = letter_name_expression(name, new!(WordSpan { start: 0, end: 1 }));
                let mut output = [Vec::new(), Vec::new(), Vec::new()];
                crate::mekso::write_tex_body(&expr, &mut output[0]).unwrap();
                crate::mekso::write_inline_mathml(
                    &expr,
                    crate::Indentation::compact(),
                    &mut output[1],
                )
                .unwrap();
                crate::mekso::write_mekso_linear(&expr, &mut output[2]).unwrap();
                for (seen, written) in seen.iter_mut().zip(output) {
                    if let Some(other) = seen.insert(written.clone(), meaning.clone()) {
                        assert_eq!(
                            other,
                            meaning,
                            "collision: {other} and {meaning}: {}",
                            String::from_utf8_lossy(&written)
                        );
                    }
                }
            }
        }
        for &first in &letters {
            for &second in &letters {
                for grouped in [false, true] {
                    let meaning = format!("{grouped:?} {first:?} {second:?}");
                    let (first, rest) = if grouped {
                        (new!(Letter::Group(vec![first, second])), Vec::new())
                    } else {
                        (
                            new!(Letter::Single(first)),
                            vec![new!(Continuation::Letter(new!(Letter::Single(second))))],
                        )
                    };
                    let name = new!(Name {
                        first,
                        rest,
                        spelling: vec![format!("lerfu{meaning}")]
                    });
                    let expr = letter_name_expression(name, new!(WordSpan { start: 0, end: 1 }));
                    let mut output = [Vec::new(), Vec::new(), Vec::new()];
                    crate::mekso::write_tex_body(&expr, &mut output[0]).unwrap();
                    crate::mekso::write_inline_mathml(
                        &expr,
                        crate::Indentation::compact(),
                        &mut output[1],
                    )
                    .unwrap();
                    crate::mekso::write_mekso_linear(&expr, &mut output[2]).unwrap();
                    for (seen, written) in seen.iter_mut().zip(output) {
                        if let Some(other) = seen.insert(written.clone(), meaning.clone()) {
                            assert_eq!(
                                other,
                                meaning,
                                "collision: {other} and {meaning}: {}",
                                String::from_utf8_lossy(&written)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn hexadecimal_digits_and_uppercase_letters_are_distinct() {
        let letters = [".abu", "by", "cy", "dy", ".ebu", "fy"];
        let digits = ["dau", "fei", "gai", "jau", "rei", "vai"];
        for first in 0..letters.len() {
            for second in 0..letters.len() {
                let word = format!("li ga'e {} {}", letters[first], letters[second]);
                let digit = format!("li {} {}", digits[first], digits[second]);
                assert_ne!(render(&word), render(&digit), "{word} / {digit}");
                assert_ne!(
                    formula_mathml(&word),
                    formula_mathml(&digit),
                    "{word} / {digit}"
                );
                assert_ne!(
                    render_linear(&word),
                    render_linear(&digit),
                    "{word} / {digit}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compound_and_letter_run_outputs_are_distinct() {
        let letters = [
            "by", "cy", "dy", "fy", "gy", "jy", "ky", "ly", "my", "ny", "py", "ry", "sy", "ty",
            "vy", "xy", "zy",
        ];
        let mut seen = [
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        ];
        for first in letters {
            for second in letters {
                for body in [
                    format!("{first} {second}"),
                    format!("tei {first} {second} foi"),
                ] {
                    for source in [format!("li {body}"), format!("li {body} du li pa")] {
                        let outputs = [
                            render(&source),
                            formula_mathml(&source).join(""),
                            render_linear(&source),
                        ];
                        for (seen, output) in seen.iter_mut().zip(outputs) {
                            if let Some(previous) = seen.insert(output.clone(), source.clone()) {
                                assert_eq!(
                                    previous, source,
                                    "collision: {previous} and {source}: {output}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parsed_number_words_and_names_stay_distinct() {
        let reserved_head = "li ma'o ly. .obu gy. te'u re";
        assert!(render_linear(reserved_head).contains("ma'o"));
        assert!(render(reserved_head).contains("ma'o"));
        assert!(formula_mathml(reserved_head).join("").contains("ma'o"));
        for (left, right) in [
            ("li ro", "li ry. .obu"),
            ("li xy. boi xi ro", "li xy. boi xi ry. .obu"),
            ("li xo", "li xy. .obu"),
            ("li xy. boi xi xo", "li xy. boi xi xy. .obu"),
            ("li de'o re", "li ma'o ly. .obu gy. te'u re"),
        ] {
            assert_ne!(
                render_linear(left),
                render_linear(right),
                "{left} / {right}"
            );
            assert_ne!(render(left), render(right), "{left} / {right}");
            assert_ne!(
                formula_mathml(left),
                formula_mathml(right),
                "{left} / {right}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standard_functions_keep_distinct_readings() {
        for (left, right) in [
            ("li de'o re", "li ma'o ly. .obu gy. te'u re"),
            ("li bi de'o re", "li re de'o bi"),
            ("li ne'o ne'o re", "li ne'o re"),
            ("li cu'a cu'a re", "li cu'a re"),
            ("li ne'o vei re su'i ci ve'o", "li ne'o re su'i ci"),
        ] {
            assert_ne!(
                render_linear(left),
                render_linear(right),
                "{left} / {right}"
            );
            assert_ne!(render(left), render(right), "{left} / {right}");
            assert_ne!(
                formula_mathml(left),
                formula_mathml(right),
                "{left} / {right}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn distinct_letter_meanings_keep_their_words() {
        for (source, expected) in [
            ("li pai su'i ge'o py.", "li π + ge'o py"),
            ("li ga'e .abu by.", "li ga'e .a bu by"),
            ("li tei by cy foi", "li tei by cy foi"),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_letters_and_normalized_marks_stay_glyphs() {
        assert_eq!(render("li .ebu te'a xy."), "li $`e^{x}`$");
        assert_eq!(render_linear("li .ebu te'a xy."), "li 𝑒^(𝑥)");
        assert_eq!(render("li .ibu"), "li $`i`$");
        assert_eq!(render("li ga'e .abu"), "li $`A`$");
        assert!(formula_mathml("li .ebu")[0].contains("<mi>e</mi>"));
        assert!(formula_mathml("li te'o")[0].contains("mathvariant=\"normal\""));
        for source in [
            "li tei .vav. bu .curuk. bu foi",
            "li tei .bet. bu .daGEC. bu foi",
            "li tei .bet. bu .daGEC. bu .xirik. bu foi",
        ] {
            assert!(formula_mathml(source)[0].contains("<mi>"), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn specified_words_remain_visible() {
        for (source, word) in [
            ("li tei by cy foi", "tei"),
            ("li ma'o pai te'u re", "ma'o"),
            ("li fa'i re", "fa'i"),
            ("li by boi fau'e re", "fau'e"),
            ("li by boi te'ai re", "te'ai"),
            ("li by boi xi'e re", "xi'e"),
            ("li by boi xi'i re", "xi'i"),
        ] {
            assert!(render(source).contains(word), "{source}");
            assert!(render_linear(source).contains(word), "{source}");
            let mut html = Vec::new();
            crate::mekso::append_mekso_mathml(
                &project(source, acceptance_options()),
                crate::Indentation::compact(),
                &mut html,
            )
            .unwrap();
            assert!(String::from_utf8(html).unwrap().contains(word), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_fallback_uses_selected_glide_spelling() {
        assert_eq!(
            linear_formula_with_breve("li tei by cy foi"),
            "teĭ by cy foĭ"
        );
    }

    /// Equal or nearly equal on purpose, decision open, #1595.
    const OPEN_DECISIONS: &[(&str, &str)] = &[
        ("li ni'u re", "li va'a re"),
        ("li pa xi re", "li pa ju'u re"),
        ("li te'o", "li .ebu"),
        ("li ka'o", "li .ibu"),
    ];

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deferred_notation_decisions_stay_on_the_list() {
        for (left, right) in OPEN_DECISIONS {
            assert!(!render(left).is_empty() && !render(right).is_empty());
        }
        assert_eq!(render("li ni'u re"), render("li va'a re"));
        assert!(render("li pa xi re").contains("_{2}"));
        assert!(render("li pa ju'u re").contains("_{2}"));
        assert_eq!(render("li .ebu"), "li $`e`$");
        assert_eq!(render("li .ibu"), "li $`i`$");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_set_links_use_mathematical_signs() {
        for (source, linear, tex, symbol) in [
            ("li xy. jo'e zy.", "li 𝑥 ∪ 𝑧", "\\cup", "∪"),
            ("li xy. ku'a zy.", "li 𝑥 ∩ 𝑧", "\\cap", "∩"),
        ] {
            assert_eq!(render_linear(source), linear);
            let document = project(source, acceptance_options());
            let original = document
                .runs
                .iter()
                .filter_map(|run| match run.as_data() {
                    data!(MeksoRun::Formula { original, .. }) => Some(original),
                    _ => None,
                })
                .flatten()
                .flat_map(|word| word.leaves.iter())
                .map(|leaf| leaf.text.as_str())
                .collect::<Vec<_>>();
            assert!(
                original
                    .iter()
                    .any(|word| *word == if symbol == "∪" { "jo'e" } else { "ku'a" }),
                "{source}: {original:?}"
            );
            assert!(render(source).contains(tex), "{source}");
            assert!(
                formula_mathml(source)
                    .join("")
                    .contains(&format!("<mo>{symbol}</mo>")),
                "{source}"
            );
        }
        for source in [
            "li pa jo'e re jo'e ci",
            "li pa se jo'e re",
            "li pa jo'e nai re",
            "li pa jo'e bo re",
            "li pa jo'e ke re ke'e",
            "li jo'e gi pa gi re",
            "li pa joi re",
        ] {
            let text = render_linear(source);
            assert!(!text.contains('∪'), "{source}: {text}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fraction_display_examples() {
        for source in [
            "li ni'u pa fi'u re",
            "li va'a pa fi'u re",
            "li ni'u pa fi'u re ce'i",
            "li va'a pa fi'u re ce'i",
            "li ni'u pa fi'u re pi'i ci",
            "li ni'u pa fi'u re te'a ci",
            "li pa fi'u re pi'i ci",
            "li ci pi'i pa fi'u re",
            "li pa fi'u re te'a ci",
            "li ci te'a pa fi'u re",
            "li pa fi'u re xi ci",
            "li pa fi'u re su'i ci",
            "li fi'u re",
            "re fi'u ci prenu cu klama",
            "li no pi ra'e ci",
            "li re fe'a ci",
            "li re fe'a ci su'i vo",
        ] {
            println!(
                "EXAMPLE\t{source}\t{:?}\t{:?}\t{:?}",
                render(source),
                render_linear(source),
                formula_mathml(source)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn literal_fraction_has_a_slash_in_each_form() {
        for (source, tex, linear) in [
            ("li pa fi'u re", "1/2", "1/2"),
            ("li fi'u re", "1/2", "1/2"),
            ("li pa fi'u re ce'i", "(1/2)\\%", "(1/2)%"),
            ("li ni'u pa fi'u re", "-1/2", "−1/2"),
            ("li va'a pa fi'u re", "-1/2", "−1/2"),
            ("li ni'u pa fi'u re ce'i", "-(1/2)\\%", "−(1/2)%"),
            ("li va'a pa fi'u re ce'i", "-(1/2)\\%", "−(1/2)%"),
        ] {
            assert!(render(source).contains(tex), "{source}");
            assert!(render_linear(source).contains(linear), "{source}");
            let math = formula_mathml(source).join("");
            assert!(math.contains("<mo>/</mo>"), "{source}");
            assert!(!math.contains("<mfrac>"), "{source}");
        }
        assert!(formula_mathml("li pa fe'i re").join("").contains("<mfrac>"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_approximation_and_less_than_keep_their_words() {
        for word in ["ji'i", "me'i"] {
            let bare = format!("li {word}");
            assert_eq!(render_linear(&bare), bare);
            assert_eq!(render(&bare), format!("li $`\\text{{{word}}}`$"));
            assert!(
                formula_mathml(&bare)
                    .iter()
                    .all(|math| !math.contains("<mn>1</mn>"))
            );
            for source in [
                format!("li {word}"),
                format!("li {word} ce'i"),
                format!("li pa {word}"),
            ] {
                assert!(render(&source).contains(word), "{source}");
                assert!(render_linear(&source).contains(word), "{source}");
                assert!(
                    formula_mathml(&source)
                        .iter()
                        .any(|math| math.contains(word)),
                    "{source}"
                );
            }
        }
        for (source, expected) in [
            ("li ji'i pa", "≈1"),
            ("li me'i pa", "<1"),
            ("li su'o", "≥1"),
            ("li su'e", "≤1"),
            ("li za'u", ">1"),
        ] {
            assert!(render_linear(source).contains(expected), "{source}");
        }
        for (source, expected) in [
            ("li ji'i pa re", "≈12"),
            ("li me'i pa re", "<12"),
            ("li ji'i pa ce'i", "≈1%"),
            ("li me'i pa ce'i", "<1%"),
        ] {
            assert!(render_linear(source).contains(expected), "{source}");
            let tex = render(source);
            assert!(
                tex.contains(if expected.starts_with('≈') {
                    "≈"
                } else {
                    "<"
                }),
                "{source}"
            );
            let number = if expected.contains("12") { "12" } else { "1" };
            assert!(tex.contains(number), "{source}");
            if expected.ends_with('%') {
                assert!(tex.contains('%'), "{source}");
            }
            let math = formula_mathml(source).join("");
            assert!(
                math.contains(if expected.starts_with('≈') {
                    "≈"
                } else {
                    "&lt;"
                }),
                "{source}"
            );
            assert!(math.contains(number), "{source}");
            if expected.ends_with('%') {
                assert!(math.contains('%'), "{source}");
            }
        }
        for word in ["ji'i", "me'i"] {
            let source = format!("{word} prenu cu klama");
            assert!(render(&source).contains(word), "{source}");
            assert!(render_linear(&source).contains(word), "{source}");
            let document = project(&source, acceptance_options());
            let mut mathml = Vec::new();
            crate::mekso::append_mekso_mathml(
                &document,
                crate::Indentation::compact(),
                &mut mathml,
            )
            .expect("MathML");
            assert!(
                String::from_utf8(mathml).unwrap().contains(word),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_advisor_defect_cases() {
        // C2: a ratio fences its chain operands.
        assert_eq!(
            render("li pa su'i re pa'i ci"),
            "li $`(1+2) \\mathbin{:} 3`$"
        );
        // C3: `ga'e` shifts every following letter, `tau` only the next one.
        // A name of several letters is upright (spec I rule).
        assert_eq!(render("li ga'e by cy"), "li $`\\text{ga'e by cy}`$");
        assert_eq!(render("li ga'e by tau cy"), "li $`\\mathrm{Bc}`$");
        assert_eq!(render("li by tau cy"), "li $`\\mathrm{bC}`$");
        // C4: a complex number with several digits on each side.
        assert_eq!(render("li ci no ka'o re"), "li $`30\\;\\text{ka'o}\\;2`$");
        // C7: prose inside a failed mekso is not mathematical.
        assert!(
            !render_with_elision("li mo'e by te'u su'i pa").contains("$`b`$"),
            "a MOhE body keeps its words"
        );
        // C8: a fraction after a multiplication keeps its grouping in linear text.
        assert_eq!(
            render_linear("li re pi'i ci bi'e fe'i vo"),
            "li 2 × (3 ÷ 4)"
        );
        // A product before `÷` already reads left to right.
        assert_eq!(render_linear("li re pi'i ci fe'i vo"), "li 2 × 3 ÷ 4");
        // C9: a negated fraction needs no parentheses.
        assert_eq!(render("li ni'u pa fi'u re"), "li $`-1/2`$");
        // Embedded prose keeps its own numbers as nested formulas.
        assert_eq!(
            render("li mo'e vo danlu te'u su'i re"),
            "li $`\\text{mo'e}(4\\;\\text{danlu})+2`$"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn kept_words_use_the_selected_orthography() {
        let options = BracketRenderOptions {
            orthography: jbotci_orthography::LojbanOrthography::Cyrillic,
            ..acceptance_options()
        };
        let document = project("li mo'e lo danlu te'u su'i re", options);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        let output = String::from_utf8(output).expect("UTF-8");
        assert!(output.contains('$'), "{output}");
        assert!(
            !output.contains("mo'e") && !output.contains("danlu"),
            "{output}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn long_chains_stay_flat_through_worker_json() {
        let source = format!("li {}", vec!["pa"; 512].join(" su'i "));
        let document = project(&source, acceptance_options());
        let json = serde_json::to_string(&document).expect("serialize");
        // The default recursion limit of 128 applies, as in the app.
        let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, document);
        let formula = document
            .runs
            .iter()
            .find_map(|run| match run.as_data() {
                data!(MeksoRun::Formula { expression, .. }) => Some(expression),
                data!(MeksoRun::Plain { .. }) => None,
            })
            .expect("one formula");
        let data!(MeksoExpr::Chain { links, .. }) = formula.as_data() else {
            panic!("a flat chain: {formula:?}");
        };
        assert_eq!(links.len(), 511);
    }

    /// Without BIhE every continuation takes the result so far as its left
    /// operand, so alternating sums and products nest one group per pair.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn alternating_chains_group_left_and_cross_worker_json() {
        assert_eq!(
            render("li pa su'i pa pi'i pa su'i pa"),
            "li $`(1+1) \\times 1+1`$"
        );
        for count in [8usize, 64, 512] {
            let operands = vec!["pa"; count + 1];
            let mut source = String::from("li pa");
            for (index, operand) in operands.iter().skip(1).enumerate() {
                source.push_str(if index % 2 == 0 { " su'i " } else { " pi'i " });
                source.push_str(operand);
            }
            let document = project(&source, acceptance_options());
            let json = serde_json::to_string(&document).expect("serialize");
            // The default recursion limit of 128 applies, as in the app.
            let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(decoded, document, "count={count}");
            let mut output = Vec::new();
            append_mekso_markdown(&document, &mut output).expect("Markdown");
            let output = String::from_utf8(output).expect("UTF-8");
            assert_eq!(
                output.matches('+').count(),
                count.div_ceil(2),
                "count={count}"
            );
            assert_eq!(
                output.matches("\\times").count(),
                count / 2,
                "count={count}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn leaves_nonmath_and_opaque_text_unchanged() {
        assert_eq!(
            render("mi viska zoi gy price $5 gy li re"),
            "mi viska zoi gy price \\$5 gy li $`2`$"
        );
        assert_eq!(
            render("mi viska zoi gy first\nsecond gy li re"),
            "mi viska zoi gy first\nsecond gy li $`2`$"
        );
        for source in [
            "by klama",
            "lo me do moi",
            "zo re",
            "lo'u li pa le'u",
            "zoi gy. li pa .gy.",
            "mi klama lo'ai broda sa'ai brode le'ai",
            "pa zei re",
        ] {
            let output = render(source);
            assert!(!output.contains('$'), "{source}: {output}");
        }
    }

    /// A word with a backtick, such as the text of a `zoi` quote, keeps the
    /// source order. GitHub's inline math form cannot hold a backtick, and
    /// TeX text mode reads one as an opening quote mark. In source order, a
    /// simple operator such as `su'i` still prints as its symbol, as in the
    /// recovery views.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_backtick_keeps_the_source_order() {
        assert_eq!(
            render("li pa su'i mo'e zoi gy ab gy"),
            "li $`1+\\text{mo'e}(\\text{zoi gy ab gy})`$"
        );
        assert_eq!(
            render("li pa su'i mo'e zoi gy a`b gy"),
            "li $`1`$ $`+`$ mo'e zoi gy a\\`b gy"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn honors_limits_and_cancellation() {
        let expected = render("li ci su'i vo pi'i mu du li cimu");
        assert_eq!(
            render_with_limit(
                "li ci su'i vo pi'i mu du li cimu",
                ByteLimit::new(expected.len()).unwrap(),
            )
            .expect("exact fit"),
            expected
        );
        assert!(matches!(
            render_with_limit(
                "li ci su'i vo pi'i mu du li cimu",
                ByteLimit::new(expected.len() - 1).unwrap(),
            ),
            Err(OutputError::Limit { .. })
        ));

        let source = "li pa su'i re";
        let cancellation = jbotci_interrupt::CancellationSource::new();
        cancellation.cancel();
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("syntax");
        assert!(matches!(
            project_mekso(
                tree.as_ref(),
                source,
                acceptance_options(),
                ByteLimit::new(usize::MAX).unwrap(),
                &cancellation.token(),
            ),
            Err(OutputError::Interrupted)
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_errors_stay_plain_barriers() {
        let source = "li re su'i";
        let words = segment_words_with_modifiers(source).expect("morphology");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("recovered syntax");
        let document = project_recovered_mekso(
            &recovered,
            source,
            acceptance_options(),
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("recovered projection");
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        let output = String::from_utf8(output).expect("UTF-8");
        assert!(output.contains("su'i"), "{output}");
        assert!(!output.contains("\\times"), "{output}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_elided_and_interleaved_source_order() {
        assert_eq!(
            render_with_elision("li re su'i pa lo'o"),
            // Plain shows the supplied sentence closer too (§3 Prose, §4).
            "li $`2`$ boi $`+`$ $`1`$ boi lo'o vau"
        );
        assert!(render_with_elision("mi viska re lo ci prenu").ends_with(" vau"));
        assert_eq!(
            render("li pa su'i re boi .ui pi'i ci"),
            "li $`1`$ su'i $`2`$ boi .ui pi'i $`3`$"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_the_quadratic_formula_acceptance_case() {
        let source = "go li .abu bi'e pi'i vei xy. te'a re ve'o su'i by. bi'e pi'i xy. su'i cy. du li no gi li xy. du li vei va'a by. ku'e su'i ja vu'u fe'a vei by. bi'e te'a re vu'u vo bi'e pi'i .abu bi'e pi'i cy. ve'o ku'e ve'o fe'i re bi'e pi'i .abu";
        let expected = "go li $`a \\times (x^{2})+b \\times x+c`$ $`=`$ li $`0`$ gi li $`x`$ $`=`$ li $`\\frac{\\left((-b)\\;(+\\;\\text{ja}\\;-)\\;\\sqrt{(b^{2}-4 \\times (a \\times c))}\\right)}{2 \\times a}`$";
        assert_eq!(render(source), expected);
    }

    /// The node kinds of a formula in pre-order, each with the words that it
    /// stands for, or `-` when the notation supplies it.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn outline(expression: &MeksoExpr) -> String {
        let mut output = String::new();
        outline_into(expression, &mut output);
        output
    }

    #[requires(true)]
    #[ensures(output.len() > old(output.len()))]
    fn outline_into(expression: &MeksoExpr, output: &mut String) {
        let (name, children): (String, Vec<&MeksoExpr>) = match expression.as_data() {
            data!(MeksoExpr::Numeral { text, .. }) => (format!("num {text}"), Vec::new()),
            data!(MeksoExpr::Identifier { name, .. }) => {
                (format!("id {}", name.text()), Vec::new())
            }
            data!(MeksoExpr::Literal { parts, .. }) => {
                (format!("text {}", parts.join("|")), Vec::new())
            }
            data!(MeksoExpr::Operator { text, .. }) => (format!("op {text}"), Vec::new()),
            data!(MeksoExpr::Space) => {
                output.push('_');
                return;
            }
            data!(MeksoExpr::Row { items, .. }) => ("row".to_owned(), items.iter().collect()),
            data!(MeksoExpr::Group { body, origin, .. }) => (
                match origin {
                    NotationOrigin::Written { .. } => "written-group".to_owned(),
                    NotationOrigin::Supplied => "group".to_owned(),
                },
                vec![&**body],
            ),
            data!(MeksoExpr::Signed { body, .. }) => ("signed".to_owned(), vec![&**body]),
            data!(MeksoExpr::Prefix { body, .. }) => ("prefix".to_owned(), vec![&**body]),
            data!(MeksoExpr::Chain { first, links, .. }) => (
                "chain".to_owned(),
                std::iter::once(&**first)
                    .chain(links.iter().map(|link| &link.operand))
                    .collect(),
            ),
            data!(MeksoExpr::Fraction {
                numerator,
                denominator,
                ..
            }) => ("fraction".to_owned(), vec![&**numerator, &**denominator]),
            data!(MeksoExpr::Power { base, exponent, .. }) => {
                ("power".to_owned(), vec![&**base, &**exponent])
            }
            data!(MeksoExpr::Root {
                radicand,
                index,
                ..
            }) => (
                "root".to_owned(),
                std::iter::once(&**radicand)
                    .chain(index.as_deref())
                    .collect(),
            ),
            data!(MeksoExpr::Index { base, index, .. }) => {
                ("index".to_owned(), vec![&**base, &**index])
            }
            data!(MeksoExpr::Repeat { prefix, .. }) => ("repeat".to_owned(), vec![&**prefix]),
            data!(MeksoExpr::Call {
                function,
                arguments,
                ..
            }) => (
                "call".to_owned(),
                std::iter::once(&**function).chain(arguments).collect(),
            ),
            data!(MeksoExpr::StandardFunction {
                kind,
                arguments,
                ..
            }) => (format!("function {kind:?}"), arguments.iter().collect()),
            data!(MeksoExpr::Vector { elements, .. }) => {
                ("vector".to_owned(), elements.iter().collect())
            }
            data!(MeksoExpr::Postfix {
                left,
                right,
                operator,
                ..
            }) => ("postfix".to_owned(), vec![&**left, &**right, &**operator]),
            data!(MeksoExpr::NamedGroup {
                introducer,
                body,
                ..
            }) => ("named".to_owned(), vec![&**introducer, &**body]),
            data!(MeksoExpr::Calculus {
                kind,
                body,
                variable,
                parameter,
                ..
            }) => (
                format!("calculus {kind:?}"),
                std::iter::once(&**body)
                    .chain(std::iter::once(&**variable))
                    .chain(parameter.as_deref())
                    .collect(),
            ),
            data!(MeksoExpr::Sum {
                body,
                variable,
                range,
                ..
            }) => ("sum".to_owned(), vec![&**body, &**variable, &**range]),
            data!(MeksoExpr::Interval {
                left,
                operator,
                right,
                ..
            }) => ("interval".to_owned(), vec![&**left, &**operator, &**right]),
            data!(MeksoExpr::NamedInfix {
                left,
                operator,
                right,
                ..
            }) => (
                "named-infix".to_owned(),
                vec![&**left, &**operator, &**right],
            ),
        };
        output.push_str(&name);
        match expression.words() {
            Some(words) => output.push_str(&format!(" {}..{}", words.start, words.end)),
            None => output.push_str(" -"),
        }
        if !children.is_empty() {
            output.push_str(" (");
            for (index, child) in children.into_iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                outline_into(child, output);
            }
            output.push(')');
        }
    }

    /// The outline of every formula of `source`, after a round trip through
    /// the worker JSON.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn formula_outlines(source: &str) -> Vec<String> {
        let document = project(source, acceptance_options());
        let json = serde_json::to_string(&document).expect("serialize");
        let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded, document, "{json}");
        document
            .runs
            .iter()
            .filter_map(|run| match run.as_data() {
                data!(MeksoRun::Formula { expression, .. }) => Some(outline(expression)),
                data!(MeksoRun::Plain { .. }) => None,
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bounded_operation_requires_a_variable_and_range() {
        let w = |start| {
            new!(WordSpan {
                start,
                end: start + 1
            })
        };
        let body = numeral("2".to_owned(), w(0));
        let variable = identifier(Base::Latin(Latin::X), false, w(1));
        let range = new!(MeksoExpr::Interval {
            left: Box::new(numeral("0".to_owned(), w(2))),
            operator: Box::new(new!(MeksoExpr::Literal {
                parts: vec!["bi'o".to_owned()],
                words: w(3)
            })),
            right: Box::new(numeral("1".to_owned(), w(4))),
            words: new!(WordSpan { start: 2, end: 5 }),
        });
        assert!(
            calculus_expression(
                CalculusKind::Integral,
                body.clone(),
                variable.clone(),
                Some(range.clone()),
                new!(WordSpan { start: 0, end: 5 }),
                w(0),
            )
            .is_some()
        );
        assert!(
            calculus_expression(
                CalculusKind::Integral,
                body.clone(),
                variable.clone(),
                None,
                new!(WordSpan { start: 0, end: 5 }),
                w(0),
            )
            .is_none()
        );
        assert!(bounded_operator_arguments(&[
            body.clone(),
            variable.clone(),
            range
        ]));
        assert!(!bounded_operator_arguments(&[
            body.clone(),
            variable.clone()
        ]));
        assert!(!bounded_operator_arguments(&[body.clone(), variable, body]));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn calculus_body_keeps_one_pair() {
        let words = new!(WordSpan { start: 0, end: 1 });
        let body = numeral("1".to_owned(), words);
        let grouped = parenthesized(body);
        assert_eq!(calculus_body(grouped.clone()), grouped);
        let fraction = new!(MeksoExpr::Fraction {
            kind: FractionKind::Division,
            numerator: Box::new(numeral("1".to_owned(), words)),
            denominator: Box::new(numeral("2".to_owned(), new!(WordSpan { start: 2, end: 3 }))),
            words: new!(WordSpan { start: 0, end: 3 }),
        });
        let linear_group = new!(MeksoExpr::Group {
            kind: GroupKind::LinearParentheses,
            origin: NotationOrigin::Supplied,
            body: Box::new(fraction.clone()),
        });
        assert_eq!(calculus_body(linear_group), parenthesized(fraction));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn derivative_order_accepts_only_positive_decimal_integers() {
        let words = new!(WordSpan { start: 0, end: 1 });
        for (text, accepted) in [
            ("1", true),
            ("002", true),
            ("1\u{202f}000", true),
            ("0\u{202f}000", false),
            ("0", false),
            ("00", false),
            ("1.5", false),
            ("A", false),
        ] {
            assert_eq!(
                numeral(text.to_owned(), words).is_derivative_order(),
                accepted,
                "{text}"
            );
        }
        assert!(identifier(Base::Latin(Latin::X), false, words).is_derivative_order());
        assert!(!identifier(Base::Latin(Latin::I), true, words).is_derivative_order());
        let negative = new!(MeksoExpr::Signed {
            sign: MeksoNumberSign::Negative,
            body: Box::new(numeral("1".to_owned(), words)),
            words,
        });
        assert!(!negative.is_derivative_order());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn derivative_arguments_require_variable_and_optional_order() {
        let words = new!(WordSpan { start: 0, end: 1 });
        let body = numeral("2".to_owned(), words);
        let variable = identifier(Base::Latin(Latin::X), false, words);
        let zero = numeral("0".to_owned(), words);
        let one = numeral("1".to_owned(), words);
        assert!(derivative_arguments(&[body.clone(), variable.clone()]));
        assert!(derivative_arguments(&[body.clone(), variable.clone(), one]));
        assert!(!derivative_arguments(&[
            body.clone(),
            variable.clone(),
            zero
        ]));
        assert!(!derivative_arguments(&[body.clone(), body.clone()]));
        assert!(!derivative_arguments(&[body]));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn calculus_expression_round_trips_operator_span() {
        let word = |start| {
            new!(WordSpan {
                start,
                end: start + 1
            })
        };
        let expression = calculus_expression(
            CalculusKind::Derivative,
            numeral("2".to_owned(), word(1)),
            identifier(Base::Latin(Latin::X), false, word(2)),
            None,
            new!(WordSpan { start: 0, end: 3 }),
            word(0),
        )
        .unwrap();
        let encoded = serde_json::to_string(&expression).unwrap();
        let decoded: MeksoExpr = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, expression);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn calculus_constructor_checks_derivative_order() {
        let word = |start| {
            new!(WordSpan {
                start,
                end: start + 1
            })
        };
        let body = numeral("2".to_owned(), word(0));
        let variable = identifier(Base::Latin(Latin::X), false, word(1));
        let words = new!(WordSpan { start: 0, end: 3 });
        assert!(
            calculus_expression(
                CalculusKind::Derivative,
                body.clone(),
                variable.clone(),
                Some(numeral("1".to_owned(), word(2))),
                words,
                word(0),
            )
            .is_some()
        );
        assert!(
            calculus_expression(
                CalculusKind::Derivative,
                body,
                variable,
                Some(numeral("0".to_owned(), word(2))),
                words,
                word(0),
            )
            .is_none()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indexed_calculus_letters_keep_their_words() {
        for source in ["li dy. xi ky.", "li ga'e dy. xi ky."] {
            assert!(render_linear(source).contains("dy"), "{source}");
        }
        assert!(!render_linear("li dy.").contains("dy"));
        for source in ["li ma'o dy. te'u re", "li ma'o ga'e dy. te'u re"] {
            assert!(render_linear(source).contains("dy"), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn calculus_uses_typed_integral_and_derivative_notation() {
        for (source, expected) in [
            (
                "li ri'o xy. boi ky. vei no bi'o pa ve'o",
                "li ∫_(0 bi'o 1)(𝑥) d𝑘",
            ),
            ("li sa'o xy. boi ky.", "li D_(𝑘)(𝑥)"),
            ("li pe'o sa'o xy. boi ky. ku'e", "li D_(𝑘)(𝑥)"),
            (
                "li pe'o ri'o xy. boi ky. vei no bi'o pa ve'o ku'e",
                "li ∫_(0 bi'o 1)(𝑥) d𝑘",
            ),
            ("li xy. sa'o ky.", "li D_(𝑘)(𝑥)"),
            ("li sa'o xy. boi ky. boi re", "li D_(𝑘)²(𝑥)"),
            ("li sa'o xy. boi ky. boi pa", "li D_(𝑘)¹(𝑥)"),
            ("li sa'o xy. boi ky. boi zy.", "li D_(𝑘)^(𝑧)(𝑥)"),
            ("li sa'o xy. boi ky. boi pa ki'o", "li D_(𝑘)^(1 000)(𝑥)"),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
            assert_eq!(render(source), render_recovered(source, false), "{source}");
        }
        for source in [
            "li ri'o xy. boi ky.",
            "li ri'o xy. boi ky. boi pa",
            "li ri'o xy. boi ky. boi tu'o",
            "li ri'o xy. boi ky. vei no bi'o pa ve'o re",
            "li se ri'o xy. boi ky. vei no bi'o pa ve'o",
            "li na'e ri'o xy. boi ky. vei no bi'o pa ve'o",
            "li sa'o xy. boi ky. boi no",
            "li sa'o xy. boi ky. boi pa fi'u re",
            "li sa'o xy. boi ky. boi ni'u pa",
            "li sa'o xy. boi ky. boi xo",
            "li sa'o xy. boi ky. boi by cy",
            "li sa'o xy. boi ky. boi re boi ci",
            "li se sa'o xy. boi ky.",
            "li na'e sa'o xy. boi ky.",
            "li ri'o tu'o boi ky. vei no bi'o pa ve'o",
            "li sa'o xy. boi tu'o",
            "li sa'o tu'o boi ky.",
            "li xy. sa'o tu'o",
            "li tu'o sa'o ky.",
            "li sa'o vei tu'o ve'o ky.",
            "li xy. sa'o vei tu'o ve'o",
            "li vei tu'o ve'o sa'o ky.",
            "li xy. sa'o re",
            "li xy. sa'o by cy",
        ] {
            assert!(
                render_linear(source).contains(if source.contains("ri'o") {
                    "ri'o"
                } else {
                    "sa'o"
                }),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn clean_calculus_survives_an_error_in_another_sentence() {
        let source =
            "mi klama ku ku .i li ri'o xy. boi ky. vei no bi'o pa ve'o .i li sa'o xy. boi ky.";
        let output = render_recovered(source, false);
        assert!(output.contains("\\int"), "{output}");
        assert!(output.contains("\\mathrm{D}"), "{output}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn damaged_calculus_keeps_the_operator_word() {
        for (source, word, sign) in [
            ("li sa'o xy. boi ky. do'u", "sa'o", "\\mathrm{D}"),
            ("li ri'o xy. boi ky. vei no bi'o do'u ve'o", "ri'o", "\\int"),
        ] {
            let output = render_recovered(source, false);
            assert!(output.contains(word), "{output}");
            assert!(!output.contains(sign), "{output}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn derivative_has_complete_mathml() {
        for source in ["li sa'o xy. boi ky.", "li xy. sa'o ky."] {
            assert_eq!(
                formula_mathml(source),
                [concat!(
                    r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">"#,
                    r#"<mrow><msub><mi mathvariant="normal">D</mi><mi>k</mi></msub>"#,
                    "<mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow></mrow></math>",
                )],
                "{source}"
            );
        }
        for (source, script) in [
            ("li sa'o xy. boi ky. boi pa", "<mn>1</mn>"),
            ("li sa'o xy. boi ky. boi zy.", "<mi>z</mi>"),
        ] {
            let expected = format!(
                concat!(
                    r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">"#,
                    r#"<mrow><msup><msub><mi mathvariant="normal">D</mi><mi>k</mi></msub>{}"#,
                    "</msup><mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow></mrow></math>",
                ),
                script
            );
            assert_eq!(formula_mathml(source), [expected], "{source}");
        }
        let source = "li sa'o xy. boi ky. boi re";
        assert_eq!(
            formula_mathml(source),
            [concat!(
                r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">"#,
                r#"<mrow><msup><msub><mi mathvariant="normal">D</mi><mi>k</mi></msub>"#,
                "<mn>2</mn></msup><mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow></mrow></math>",
            )]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn integral_has_complete_mathml() {
        let source = "li ri'o xy. boi ky. vei no bi'o pa ve'o";
        assert_eq!(
            formula_mathml(source),
            [concat!(
                r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">"#,
                "<mrow><msub><mo>∫</mo><mrow><mn>0</mn>",
                r#"<mspace width="0.25em"/><mtext>bi'o</mtext><mspace width="0.25em"/>"#,
                "<mn>1</mn></mrow></msub><mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow>",
                r#"<mi mathvariant="normal">d</mi><mi>k</mi></mrow></math>"#,
            )]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_calculus_keeps_operand_boundaries() {
        for (source, expected) in [
            (
                "li sa'o vei sa'o xy. boi ky. ve'o zy.",
                "li D_(𝑧)(D_(𝑘)(𝑥))",
            ),
            (
                "li ri'o vei ri'o xy. boi ky. vei no bi'o pa ve'o ve'o zy. vei no bi'o pa ve'o",
                "li ∫_(0 bi'o 1)(∫_(0 bi'o 1)(𝑥) d𝑘) d𝑧",
            ),
        ] {
            assert_eq!(render_linear(source), expected, "{source}");
            assert_eq!(render(source), render_recovered(source, false), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn calculus_keeps_required_outer_fences() {
        for source in [
            "li vei ri'o xy. boi ky. vei no bi'o pa ve'o ve'o te'a re",
            "li vei sa'o xy. boi ky. ve'o te'a re",
            "li ne'o vei sa'o xy. boi ky. ve'o",
            "li va'a vei ri'o xy. boi ky. vei no bi'o pa ve'o ve'o",
        ] {
            let text = render_linear(source);
            assert!(
                text.contains("(∫_") || text.contains("(D_("),
                "{source}: {text}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn calculus_preserves_source_and_show_elided_word_order() {
        for (source, word, elided) in [
            (
                "li ri'o xy. boi ky. vei no bi'o pa ve'o",
                "ri'o",
                "li ri'o $`x`$ boĭ $`k`$ boĭ veĭ $`0`$ boĭ bi'o $`1`$ boĭ ve'o ku'e lo'o vaŭ",
            ),
            (
                "li sa'o xy. boi ky. boi re",
                "sa'o",
                "li sa'o $`x`$ boĭ $`k`$ boĭ $`2`$ boĭ ku'e lo'o vaŭ",
            ),
            (
                "li xy. sa'o ky.",
                "sa'o",
                "li $`x`$ boĭ sa'o $`k`$ boĭ lo'o vaŭ",
            ),
        ] {
            let document = project(source, acceptance_options());
            let encoded = serde_json::to_string(&document).unwrap();
            let restored: MeksoDocument = serde_json::from_str(&encoded).unwrap();
            assert_eq!(document, restored, "{source}");
            assert!(encoded.contains(word), "{source}");
            assert_eq!(render_recovered(source, true), elided, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sums_keep_the_range_and_spoken_word_order() {
        for source in [
            "li si'i xy. boi ky. vei pa bi'i ci ve'o",
            "li pe'o si'i xy. boi ky. vei pa bi'i ci ve'o ku'e",
            "li si'i xy. boi ky. boi pa bi'i ci",
        ] {
            assert_eq!(render_linear(source), "li ∑_(𝑘 ∈ 1 bi'i 3)(𝑥)");
            assert_eq!(render(source), r"li $`\sum_{k\in 1\;\text{bi'i}\;3}(x)`$");
            assert!(formula_mathml(source)[0].contains(r#"<msub><mo movablelimits="true">∑</mo><mrow><mi>k</mi><mo>∈</mo><mrow><mn>1</mn><mspace width="0.25em"/><mtext>bi'i</mtext><mspace width="0.25em"/><mn>3</mn></mrow></mrow></msub><mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow>"#));
        }
        let source = "li pe'o si'i xy. boi ky. vei pa bi'i ci ve'o ku'e";
        assert_eq!(
            formula_outlines(source),
            [
                "sum 1..12 (group 3..5 (id x 3..5), id k 5..6, written-group 6..11 (interval 7..10 (num 1 7..8, text bi'i 8..9, num 3 9..10)))"
            ]
        );
        let document = project(source, acceptance_options());
        let data!(MeksoRun::Formula {
            original,
            expression
        }) = document.runs[1].as_data()
        else {
            panic!("sum")
        };
        let selected: Vec<_> = original
            .iter()
            .flat_map(|occurrence| &occurrence.leaves)
            .map(|leaf| {
                let range = leaf.range.as_ref().expect("each word has a selection");
                &source[range.byte_start..range.byte_end]
            })
            .collect();
        assert_eq!(
            selected,
            [
                "pe'o", "si'i", "xy", "boi", "ky", "vei", "pa", "bi'i", "ci", "ve'o", "ku'e"
            ]
        );
        let mut flat = serde_json::to_value(expression).unwrap();
        let nodes = flat.as_array_mut().unwrap();
        assert_eq!(nodes[0]["kind"], "sum");
        assert_eq!(nodes[3]["kind"], "identifier");
        // Reading order on the wire would overlap the earlier body.
        nodes[3]["words"] = serde_json::json!([3, 4]);
        assert!(serde_json::from_value::<MeksoExpr>(flat).is_err());
        let mut flat = serde_json::to_value(expression).unwrap();
        flat.as_array_mut().unwrap().pop();
        assert!(serde_json::from_value::<MeksoExpr>(flat).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tensor_contraction_keeps_each_index_and_the_identity() {
        let source = "li si'i vei ge'o .ebu boi xi vei .ibu jy. ky. ve'o pi'i ge'o .ebu boi xi vei ky. ly. my. ve'o ve'o ky. vei pa bi'i ci ve'o du li vei ge'o dy. boi xi vei .ibu ly. ve'o pi'i ge'o dy. boi xi vei jy. my. ve'o ve'o vu'u vei ge'o dy. boi xi vei .ibu my. ve'o pi'i ge'o dy. boi xi vei jy. ly. ve'o ve'o";
        assert_eq!(
            render_linear(source),
            "li ∑_(𝑘 ∈ 1 bi'i 3)(ε_(ijk) × ε_(klm)) = li (δ_(il) × δ_(jm)) − (δ_(im) × δ_(jl))"
        );
        assert_eq!(
            render(source),
            r"li $`\sum_{k\in 1\;\text{bi'i}\;3}(ε_{(\mathrm{ijk})} \times ε_{(\mathrm{klm})})`$ $`=`$ li $`(δ_{(\mathrm{il})} \times δ_{(\mathrm{jm})})-(δ_{(\mathrm{im})} \times δ_{(\mathrm{jl})})`$"
        );
        assert_eq!(formula_outlines(source).len(), 3);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_direct_complete_sums_bind_a_simple_name() {
        // The body is a complete expression even when it contains a null
        // operand or an ambiguous letter. Prose may reuse a saved formula.
        for (source, expected) in [
            (
                "li si'i vei ge'o .ebu boi xi .ibu ve'o .ibu vei pa bi'i ci ve'o",
                "∑_(𝑖 ∈ 1 bi'i 3)(ε_(𝑖))",
            ),
            ("li si'i .ibu boi ky. boi ry.", "∑_(𝑘 ∈ 𝑟)(𝑖)"),
            (
                "li si'i ga'e by cy boi ky. boi ry.",
                "∑_(𝑘 ∈ 𝑟)(ga'e by cy)",
            ),
            (
                "li si'i vei tu'o va'a ny. ve'o ky. boi ry.",
                "∑_(𝑘 ∈ 𝑟)(tu'o va'a 𝑛)",
            ),
            (
                "li si'i vei ge'o py. fe'i ky. ve'o ky. boi ci bi'o ny.",
                "∑_(𝑘 ∈ 3 bi'o 𝑛)(ge'o py ÷ 𝑘)",
            ),
            (
                "li si'i ni'e tanjo be li ge'o py. fe'i ky. te'u ky. boi ci bi'o ny.",
                "∑_(𝑘 ∈ 3 bi'o 𝑛)(ni'e(tánjo be li ge'o py ÷ 𝑘))",
            ),
            (
                "li si'i ni'e tanjo be li pai fe'i ky. te'u ky. boi ci bi'o ny.",
                "∑_(𝑘 ∈ 3 bi'o 𝑛)(ni'e(tánjo be li π ÷ 𝑘))",
            ),
        ] {
            assert_eq!(linear_formula_with_breve(source), expected, "{source}");
            assert!(render(source).contains(r"\sum_{"), "{source}");
            assert!(formula_mathml(source)[0].contains('∑'), "{source}");
            assert_eq!(formula_outlines(source).len(), 1);
        }
        for source in [
            "li si'i ky. ky. vei no bi'o ny. du li pimu pi'i ny. pi'i vei ny. su'i pa",
            "li se si'i ky. boi xy. boi ry.",
            "li fu'a xy. boi ky. si'i",
            "li si'i xy. boi ky. boi ci boi vo",
            "li si'i xy. boi ky. boi ci",
            "li si'i xy. boi ky. boi tu'o",
            "li si'i tu'o boi ky. boi ry.",
            "li si'i vei tu'o ve'o ky. boi ry.",
            "li si'i xy. boi ky. boi xi re boi ry.",
            "li si'i xy. boi ky. ly. boi ry.",
            "li si'i xy. boi ky. boi tei by cy foi",
            "li si'i xy. boi ge'o py. boi ry.",
            "li si'i xy. boi ky. boi ge'o py. bu",
            "li si'i xy. boi y'y boi ry.",
            "li si'i xy. boi ky. boi .ibu",
            "li si'i xy. boi ka'o boi ry.",
            "li si'i xy. boi ky. boi pai",
            "li si'i xy. boi ky. boi ry. boi xi re",
            "li si'i xy. boi ky. vei pa bi'i ge'o py. ve'o",
            "li si'i xy. boi ky. vei pa bi'i ci bi'o vo ve'o",
            "li si'i xy. boi ky. vei pa se bi'o ci ve'o",
            "li si'i xy. boi ky. vei pa bi'i nai ci ve'o",
            "li si'i xy. boi ky. vei pa bi'i bo ci ve'o",
            "li si'i xy. boi ky. vei pa joi ci ve'o",
        ] {
            assert!(render(source).contains("si'i"), "{source}");
            assert!(render_linear(source).contains("si'i"), "{source}");
            assert!(
                !formula_mathml(source).iter().any(|m| m.contains('∑')),
                "{source}"
            );
        }
        assert_eq!(
            linear_formula("li si'i xy. boi ky. boi tu'o"),
            "si'i(𝑥, 𝑘, tu'o)"
        );
        assert!(
            render_linear(
                "li si'i ky boi ky vei no bi'o ny du li pimu pi'i ny pi'i vei ny su'i pa"
            )
            .starts_with("li ∑_(𝑘 ∈ 0 bi'o 𝑛)(𝑘) = li ")
        );
        assert_eq!(
            linear_formula("li si'i xy. boi ky. boi ry. ku'e te'a re"),
            "(∑_(𝑘 ∈ 𝑟)(𝑥))²"
        );
        assert_eq!(
            linear_formula("li si'i xy. boi ge'o .ebu boi ry."),
            "∑_(ε ∈ 𝑟)(𝑥)"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn simple_ranges_keep_their_words_and_scope() {
        for (source, expected) in [
            ("li pa bi'i ci", "1 bi'i 3"),
            ("li pa mi'i re", "1 mi'i 2"),
            ("li pa ga'o bi'i ke'i ci", "1 ga'o bi'i ke'i 3"),
            ("li pa ga'o bi'o ke'i ci", "1 ga'o bi'o ke'i 3"),
            ("li ci ga'o se bi'o ke'i pa", "(3 ga'o se bi'o ke'i 1)"),
            ("li pa bi'i nai ci", "(1 bi'i nai 3)"),
            ("li pa su'i re bi'i ci", "1 + (2 bi'i 3)"),
            ("li pa bi'i ci su'i vo", "(1 bi'i 3) + 4"),
            ("li pa bi'i ci fe'i vo", "(1 bi'i 3) ÷ 4"),
            ("li pa de'o re bi'i ci", "log_(2 bi'i 3)(1)"),
            ("li vei pa bi'i ci ve'o", "(1 bi'i 3)"),
        ] {
            assert_eq!(linear_formula(source), expected, "{source}");
            assert!(!render(source).contains("(("));
            assert_eq!(formula_outlines(source).len(), 1);
        }
        assert_eq!(
            render("li pa ga'o bi'o ke'i ci"),
            r"li $`1\;\text{ga'o bi'o ke'i}\;3`$"
        );
        assert!(!formula_outlines("li pa su'i bi'i pi'i re")[0].contains("interval"));
        for (source, expected) in [
            ("li fu'a pa bi'i ci boi re su'i", "fu'a (1 bi'i 3) 2 +"),
            ("li pa bi'i ci bi'o ke vo ke'e", "((1 bi'i 3) bi'o (4))"),
            ("li ge pa bi'i ci gi vo", "(ge (1 bi'i 3) gi 4)"),
            (
                "li si'i xy. boi ky. vei pa ga'o mi'i ke'i ci ve'o",
                "∑_(𝑘 ∈ 1 ga'o mi'i ke'i 3)(𝑥)",
            ),
        ] {
            assert_eq!(linear_formula(source), expected, "{source}");
        }
    }

    /// Every notation node records the words that it stands for, including
    /// delimiters that it absorbs. Supplied numerals and supplied parentheses
    /// stand for no word of their own (spec §3.3).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn notation_records_its_words() {
        // `vei ... ve'o` becomes a written pair over both delimiters.
        // li0 vei1 ci2 su'i3 re4 ve'o5 pi'i6 vo7
        assert_eq!(
            formula_outlines("li vei ci su'i re ve'o pi'i vo"),
            ["chain 1..8 (written-group 1..6 (chain 2..5 (num 3 2..3, num 2 4..5)), num 4 7..8)"]
        );
        // The pair stays when its body needs no grouping.
        // li0 vei1 ci2 ve'o3 su'i4 re5
        assert_eq!(
            formula_outlines("li vei ci ve'o su'i re"),
            ["chain 1..6 (written-group 1..4 (num 3 2..3), num 2 5..6)"]
        );
        // `ji'i` alone stays as a word.
        // li0 ji'i1
        assert_eq!(formula_outlines("li ji'i"), ["text ji'i 1..2"]);
        // `fi'u re` supplies the numerator 1.
        // li0 fi'u1 re2
        assert_eq!(
            formula_outlines("li fi'u re"),
            ["fraction 1..3 (num 1 -, num 2 2..3)"]
        );
        // A KE group after a connective is a written pair from `ke` through
        // `ke'e`, inside the supplied pair of the connection.
        // li0 pa1 .e2 ke3 re4 ke'e5
        assert_eq!(
            formula_outlines("li pa .e ke re ke'e"),
            [
                "group 1..6 (row 1..6 (num 1 1..2, _, text .e 2..3, _, written-group 3..6 (num 2 4..5)))"
            ]
        );
        // A bound operand keeps the tense of its connective.
        // li0 pa1 .e2 ba3 bo4 re5
        assert_eq!(
            formula_outlines("li pa .e ba bo re"),
            [
                "group 1..6 (row 1..6 (num 1 1..2, _, text .e|ba 2..4, _, text bo 4..5, _, \
                 num 2 5..6))"
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worker_json_rejects_invalid_words() {
        for json in [
            r#"[{"kind":"numeral","text":"1","words":[3,2]}]"#,
            r#"[{"kind":"numeral","text":"1","words":[2,2]}]"#,
            r#"[{"kind":"identifier","text":"x","upright":false}]"#,
            r#"[{"kind":"literal","parts":[],"words":[0,1]}]"#,
            // Text that a writer would copy into TeX must stay in its set.
            r#"[{"kind":"numeral","text":"1}","words":[0,1]}]"#,
            r#"[{"kind":"identifier","text":"x}","upright":false,"words":[0,1]}]"#,
            // A power must lie inside its own words.
            r#"[{"kind":"power","words":[0,2]},{"kind":"numeral","text":"1","words":[0,1]},{"kind":"numeral","text":"2","words":[2,3]}]"#,
        ] {
            assert!(
                serde_json::from_str::<MeksoExpr>(json).is_err(),
                "{json} must not decode"
            );
        }
        let supplied = r#"[{"kind":"group","group-kind":"parentheses","words":null},{"kind":"numeral","text":"1","words":[0,1]}]"#;
        let decoded = serde_json::from_str::<MeksoExpr>(supplied).expect("a supplied pair decodes");
        assert_eq!(outline(&decoded), "group 0..1 (num 1 0..1)");
        let json = serde_json::to_string(&decoded).expect("serialize");
        assert!(json.contains(r#""words":null"#), "{json}");
        assert_eq!(
            serde_json::from_str::<MeksoExpr>(&json).expect("deserialize"),
            decoded
        );
    }

    /// The reading of a formula as an operator tree. Groups only show the
    /// reading, so they disappear. Any notation outside the matrix
    /// vocabulary fails the test.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn reading(expression: &MeksoExpr) -> String {
        match expression.as_data() {
            data!(MeksoExpr::Identifier { name, .. }) => name.text(),
            data!(MeksoExpr::Numeral { text, .. }) => text.clone(),
            data!(MeksoExpr::Group { body, .. }) => reading(body),
            data!(MeksoExpr::Chain { first, links, .. }) => {
                links.iter().fold(reading(first), |left, link| {
                    let operator = match link.operator {
                        HorizontalOperator::Add => "+",
                        HorizontalOperator::Subtract => "-",
                        HorizontalOperator::Multiply => "*",
                        HorizontalOperator::Ratio => ":",
                    };
                    format!("({operator} {left} {})", reading(&link.operand))
                })
            }
            data!(MeksoExpr::Fraction {
                kind: FractionKind::Division,
                numerator,
                denominator,
                ..
            }) => format!("(/ {} {})", reading(numerator), reading(denominator)),
            data!(MeksoExpr::Power { base, exponent, .. }) => {
                format!("(^ {} {})", reading(base), reading(exponent))
            }
            data!(MeksoExpr::Root {
                radicand,
                index: Some(index),
                ..
            }) => format!("(root {} {})", reading(radicand), reading(index)),
            _ => panic!("notation outside the operator matrix: {expression:?}"),
        }
    }

    /// The CLL reading of `operands[0] op operands[1] op ...` (§18.5): an
    /// operator with `bi'e` binds closer than one without, operators with
    /// `bi'e` group from the right, and the others from the left. This is
    /// the mex and mex-1 grammar written as a fold, independent of the
    /// projection.
    #[requires(operands.len() == operators.len() + 1)]
    #[ensures(!ret.is_empty())]
    fn independent_reading(operands: &[&str], operators: &[(&str, bool)]) -> String {
        // Each mex-1 is a right-grouped run of operands joined by `bi'e`
        // operators.
        let mut runs: Vec<(Vec<&str>, Vec<&str>)> = vec![(vec![operands[0]], Vec::new())];
        let mut joins = Vec::new();
        for (index, (operator, bihe)) in operators.iter().enumerate() {
            if *bihe {
                let run = runs.last_mut().expect("a run");
                run.0.push(operands[index + 1]);
                run.1.push(*operator);
            } else {
                joins.push(*operator);
                runs.push((vec![operands[index + 1]], Vec::new()));
            }
        }
        let run_reading = |(run_operands, run_operators): &(Vec<&str>, Vec<&str>)| {
            let mut reading = run_operands[run_operands.len() - 1].to_owned();
            for index in (0..run_operators.len()).rev() {
                reading = format!(
                    "({} {} {reading})",
                    run_operators[index], run_operands[index]
                );
            }
            reading
        };
        let mut reading = run_reading(&runs[0]);
        for (operator, run) in joins.iter().zip(&runs[1..]) {
            reading = format!("({operator} {reading} {})", run_reading(run));
        }
        reading
    }

    /// Every ordered pair of the six operators, joined by plain chaining and
    /// by `bi'e` on either or both, reads as the CLL fold says. Every writer
    /// accepts the formula.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn operator_pairs_read_as_the_independent_fold() {
        // (Lojban operator, reading name)
        let operators = [
            ("su'i", "+"),
            ("vu'u", "-"),
            ("pi'i", "*"),
            ("fe'i", "/"),
            ("te'a", "^"),
            ("fe'a", "root"),
        ];
        let mut cases = 0;
        for (first, first_name) in operators {
            for (second, second_name) in operators {
                for (first_bihe, second_bihe) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let bihe = |flag: bool| if flag { "bi'e " } else { "" };
                    let source = format!(
                        "li by {}{first} cy {}{second} dy",
                        bihe(first_bihe),
                        bihe(second_bihe)
                    );
                    let expected = independent_reading(
                        &["b", "c", "d"],
                        &[(first_name, first_bihe), (second_name, second_bihe)],
                    );
                    let document = project(&source, acceptance_options());
                    let formulas = document
                        .runs
                        .iter()
                        .filter_map(|run| match run.as_data() {
                            data!(MeksoRun::Formula { expression, .. }) => Some(expression),
                            data!(MeksoRun::Plain { .. }) => None,
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(formulas.len(), 1, "{source}: one formula");
                    assert_eq!(reading(formulas[0]), expected, "{source}");
                    // Every writer takes the formula. The Markdown test of
                    // render checks the shape of TeX, MathML parses as XML,
                    // and the linear text keeps the operands in order.
                    assert_mathml(&document);
                    let markdown = render(&source);
                    assert!(
                        markdown.starts_with("li $`") && markdown.ends_with("`$"),
                        "{markdown}"
                    );
                    let linear = render_linear(&source);
                    let order = ["𝑏", "𝑐", "𝑑"]
                        .map(|letter| linear.find(letter).unwrap_or_else(|| panic!("{linear}")));
                    assert!(order[0] < order[1] && order[1] < order[2], "{linear}");
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 144);
    }

    /// The linear formula of `source`, without the `li ` before it.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn linear_formula(source: &str) -> String {
        render_linear(source)
            .strip_prefix("li ")
            .expect("a formula follows li")
            .to_owned()
    }

    /// The linear formula of `source` in the default spelling, breve included.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn linear_formula_with_breve(source: &str) -> String {
        let mut output = Vec::new();
        crate::mekso::append_mekso_linear(
            &project(source, BracketRenderOptions::default()),
            &mut output,
        )
        .expect("linear");
        String::from_utf8(output)
            .expect("UTF-8")
            .strip_prefix("li ")
            .expect("a formula follows li")
            .to_owned()
    }

    /// The exact cases of #1515: a division and a named operation fence each
    /// other, and a division keeps a pair on either side of a ratio. The
    /// table uses the default spelling with breve; the marks-off helper of
    /// this module spells the operator `gei` instead.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linear_reading_keeps_named_and_ratio_grouping() {
        for (source, expected) in [
            ("li re fe'i ci gei vo", "(2 ÷ 3) geĭ 4"),
            ("li re fe'i ci bi'e gei vo", "2 ÷ (3 geĭ 4)"),
            ("li re gei ci fe'i vo", "(2 geĭ 3) ÷ 4"),
            ("li re gei ci bi'e fe'i vo", "2 geĭ (3 ÷ 4)"),
            ("li re fe'i ci pa'i vo", "(2 ÷ 3) ∶ 4"),
            ("li re pa'i ci bi'e fe'i vo", "2 ∶ (3 ÷ 4)"),
            (
                "li re fe'i ci bi'e gei vo bi'e fe'i mu",
                "2 ÷ (3 geĭ (4 ÷ 5))",
            ),
            ("li re fe'i ci gei vo fe'i mu", "((2 ÷ 3) geĭ 4) ÷ 5"),
            ("li re fe'i ci bi'e se vu'u vo", "2 ÷ (3 (se −) 4)"),
            ("li re fe'i ci bi'e ju'u xy", "2 ÷ (3 ju'u 𝑥)"),
            ("li vei re fe'i ci ve'o gei vo", "(2 ÷ 3) geĭ 4"),
            ("li re fe'i ci bi'e pa'i vo", "2 ÷ (3 ∶ 4)"),
            ("li re fi'u ci gei vo", "(2/3) geĭ 4"),
            ("li ni'u pa gei re", "(−1) geĭ 2"),
            ("li pa gei ni'u re", "1 geĭ (−2)"),
            ("li re ka'o ci fe'i vo", "2 ka'o 3 ÷ 4"),
            ("li pe'o gei re boi ci ku'e fe'i vo", "geĭ(2, 3) ÷ 4"),
            ("li fu'a re boi ci fe'i vo gei", "fu'a 2 3 ÷ 4 geĭ"),
            ("li re gei ci te'a vo", "(2 geĭ 3)⁴"),
        ] {
            assert_eq!(linear_formula_with_breve(source), expected, "{source}");
        }
        // The first pair through the marks-off helper, with `gei`.
        assert_eq!(linear_formula("li re fe'i ci gei vo"), "(2 ÷ 3) gei 4");
        assert_eq!(linear_formula("li re fe'i ci bi'e gei vo"), "2 ÷ (3 gei 4)");
    }

    /// Split a linear formula into tokens, as plain strings. `(`, `)`,
    /// `,` and the signs `+ - * / : ^ _` stand for themselves, an opening
    /// parenthesis that touches a name is the one token `(@`, a run of
    /// superscript digits is one `^` token with its digits (such as `^4`),
    /// a run of subscript digits is one `_` token with its digits, and
    /// every other run is an atom. A literal fraction such as `2/3` stays
    /// one atom.
    #[requires(true)]
    #[ensures(true)]
    fn linear_tokens(formula: &str) -> Vec<String> {
        let characters: Vec<char> = formula.chars().collect();
        let mut tokens: Vec<String> = Vec::new();
        let mut index = 0;
        while index < characters.len() {
            let character = characters[index];
            match character {
                ' ' => index += 1,
                '(' => {
                    // An opening parenthesis that touches the name before
                    // it opens a call or a name group, not a grouping pair.
                    if index > 0
                        && characters[index - 1] != ' '
                        && tokens.last().is_some_and(|token| {
                            !matches!(
                                token.as_str(),
                                "(" | "(@" | ")" | "," | "+" | "-" | "*" | "/" | ":" | "^" | "_"
                            ) && !token.starts_with(['^', '_'])
                        })
                    {
                        tokens.push("(@".to_owned());
                    } else {
                        tokens.push("(".to_owned());
                    }
                    index += 1;
                }
                ')' | ',' | '+' | '^' | '_' => {
                    tokens.push(character.to_string());
                    index += 1;
                }
                '−' => {
                    tokens.push("-".to_owned());
                    index += 1;
                }
                '×' => {
                    tokens.push("*".to_owned());
                    index += 1;
                }
                '÷' => {
                    tokens.push("/".to_owned());
                    index += 1;
                }
                '∶' => {
                    tokens.push(":".to_owned());
                    index += 1;
                }
                '√' => {
                    tokens.push("√".to_owned());
                    index += 1;
                }
                _ if "⁰¹²³⁴⁵⁶⁷⁸⁹".contains(character) || "₀₁₂₃₄₅₆₇₈₉".contains(character) =>
                {
                    let (superscript, digits_of) = if "⁰¹²³⁴⁵⁶⁷⁸⁹".contains(character)
                    {
                        ("^", "⁰¹²³⁴⁵⁶⁷⁸⁹")
                    } else {
                        ("_", "₀₁₂₃₄₅₆₇₈₉")
                    };
                    let mut token = superscript.to_owned();
                    while index < characters.len() && digits_of.contains(characters[index]) {
                        let digit = digits_of
                            .chars()
                            .position(|candidate| candidate == characters[index])
                            .expect("a script digit");
                        token.push(char::from_digit(digit as u32, 10).expect("a digit"));
                        index += 1;
                    }
                    tokens.push(token);
                }
                _ => {
                    let mut atom = String::new();
                    while index < characters.len() {
                        let next = characters[index];
                        if !(next.is_alphanumeric()
                            && !"⁰¹²³⁴⁵⁶⁷⁸⁹".contains(next)
                            && !"₀₁₂₃₄₅₆₇₈₉".contains(next))
                            && !matches!(next, '\'' | '.')
                        {
                            break;
                        }
                        atom.push(next);
                        index += 1;
                        // A literal fraction: digits, a slash, digits.
                        if next.is_ascii_digit()
                            && index + 1 < characters.len()
                            && characters[index] == '/'
                            && characters[index + 1].is_ascii_digit()
                        {
                            atom.push('/');
                            index += 1;
                        }
                    }
                    assert!(!atom.is_empty(), "a token in {formula:?}");
                    tokens.push(atom);
                }
            }
        }
        tokens
    }

    /// The token at `next`, or nothing past the end.
    #[requires(true)]
    #[ensures(true)]
    fn linear_peek<'a>(tokens: &'a [String], next: usize) -> Option<&'a str> {
        tokens.get(next).map(String::as_str)
    }

    /// Take the token `wanted` at `next`, when it stands there.
    #[requires(true)]
    #[ensures(true)]
    fn linear_take(tokens: &[String], next: &mut usize, wanted: &str) -> bool {
        if linear_peek(tokens, *next) == Some(wanted) {
            *next += 1;
            true
        } else {
            false
        }
    }

    /// A test-only parser for the linear reading (spec: Prove the
    /// grouping). It tests infix grouping only: a loose named or ratio
    /// operator takes one primary on each side, `+` and `-` fold left over
    /// products, `*` and `/` fold left over primaries, and a primary is an
    /// atom, a parenthesised expression, a root or a scripted form. A
    /// complete compound operator such as `(se -)` is one token in
    /// operator position. The whole string must be consumed, and an
    /// unknown token fails the parse.
    #[requires(true)]
    #[ensures(true)]
    fn parse_linear_expression(tokens: &[String], next: &mut usize) -> Option<String> {
        let first = parse_linear_primary(tokens, next)?;
        // One loose operator, with one primary on each side.
        if let Some(operator) = parse_linear_loose_operator(tokens, next) {
            let right = parse_linear_primary(tokens, next)?;
            return Some(format!(
                "({} {first} {right})",
                if operator == "fe'a" {
                    "root"
                } else {
                    &operator
                }
            ));
        }
        let mut left = parse_linear_product_rest(tokens, next, first)?;
        loop {
            let operator = if linear_take(tokens, next, "+") {
                "+"
            } else if linear_take(tokens, next, "-") {
                "-"
            } else {
                break;
            };
            let right = parse_linear_product(tokens, next)?;
            left = format!("({operator} {left} {right})");
        }
        Some(left)
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_linear_product(tokens: &[String], next: &mut usize) -> Option<String> {
        let first = parse_linear_primary(tokens, next)?;
        parse_linear_product_rest(tokens, next, first)
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_linear_product_rest(
        tokens: &[String],
        next: &mut usize,
        mut left: String,
    ) -> Option<String> {
        loop {
            let operator = if linear_take(tokens, next, "*") {
                "*"
            } else if linear_take(tokens, next, "/") {
                "/"
            } else {
                break;
            };
            let right = parse_linear_primary(tokens, next)?;
            left = format!("({operator} {left} {right})");
        }
        Some(left)
    }

    /// A loose operator where one stands: a ratio `:`, one spaced name
    /// such as `gei`, a name with its group such as `na'u(tanjo)`, or a
    /// complete parenthesised operator such as `(se -)`.
    #[requires(true)]
    #[ensures(true)]
    fn parse_linear_loose_operator(tokens: &[String], next: &mut usize) -> Option<String> {
        match linear_peek(tokens, *next)? {
            ":" => {
                *next += 1;
                Some(":".to_owned())
            }
            "(" => {
                *next += 1;
                let inner = take_linear_parenthesised_text(tokens, next)?;
                Some(format!("({inner})"))
            }
            name => {
                // An atom in operator position is a name. The signs and
                // the parentheses are not atoms.
                if matches!(name, "+" | "-" | "*" | "/" | "^" | "_" | ")" | ",")
                    || name.starts_with(['^', '_'])
                {
                    return None;
                }
                let name = name.to_owned();
                *next += 1;
                if linear_take(tokens, next, "(@") {
                    let inner = take_linear_parenthesised_text(tokens, next)?;
                    Some(format!("{name}({inner})"))
                } else {
                    Some(name)
                }
            }
        }
    }

    /// The text inside one pair of parentheses, as spaced tokens, with the
    /// signs in their linear spelling. This reads a compound operator in
    /// operator position; it is not an expression.
    #[requires(true)]
    #[ensures(true)]
    fn take_linear_parenthesised_text(tokens: &[String], next: &mut usize) -> Option<String> {
        let mut parts = Vec::new();
        let mut depth = 1_usize;
        while let Some(token) = tokens.get(*next).cloned() {
            *next += 1;
            match token.as_str() {
                "(" => {
                    depth += 1;
                    parts.push("(".to_owned());
                }
                ")" => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(parts.join(" "));
                    }
                    parts.push(")".to_owned());
                }
                "-" => parts.push("−".to_owned()),
                "*" => parts.push("×".to_owned()),
                "/" => parts.push("÷".to_owned()),
                other => parts.push(other.to_owned()),
            }
        }
        None
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_linear_primary(tokens: &[String], next: &mut usize) -> Option<String> {
        let mut base = match linear_peek(tokens, *next)?.to_owned() {
            token if token == "(" => {
                *next += 1;
                let inner = parse_linear_expression(tokens, next)?;
                if !linear_take(tokens, next, ")") {
                    return None;
                }
                inner
            }
            token if token == "root" => {
                *next += 1;
                if !linear_take(tokens, next, "(@") {
                    return None;
                }
                let radicand = parse_linear_expression(tokens, next)?;
                if !linear_take(tokens, next, ",") {
                    return None;
                }
                let index = parse_linear_expression(tokens, next)?;
                if !linear_take(tokens, next, ")") {
                    return None;
                }
                format!("(root {radicand} {index})")
            }
            token if token == "√" => {
                *next += 1;
                if !linear_take(tokens, next, "(@") {
                    return None;
                }
                let radicand = parse_linear_expression(tokens, next)?;
                if !linear_take(tokens, next, ")") {
                    return None;
                }
                format!("(√ {radicand})")
            }
            token
                if !matches!(token.as_str(), "+" | "-" | "*" | "/" | ":" | ")" | ",")
                    && !token.starts_with(['^', '_']) =>
            {
                *next += 1;
                if linear_take(tokens, next, "(@") {
                    // A call: a name and its arguments in parentheses.
                    let mut arguments = Vec::new();
                    loop {
                        arguments.push(parse_linear_expression(tokens, next)?);
                        if linear_take(tokens, next, ",") {
                            continue;
                        }
                        break;
                    }
                    if !linear_take(tokens, next, ")") {
                        return None;
                    }
                    format!("(call {token} {})", arguments.join(" "))
                } else {
                    token
                }
            }
            _ => return None,
        };
        // Scripts bind to the primary before them.
        loop {
            match linear_peek(tokens, *next) {
                Some(token) if token.len() > 1 && token.starts_with('^') => {
                    let digits = token[1..].to_owned();
                    *next += 1;
                    base = format!("(^ {base} {digits})");
                }
                Some(token) if token.len() > 1 && token.starts_with('_') => {
                    let digits = token[1..].to_owned();
                    *next += 1;
                    base = format!("(ju'u {base} {digits})");
                }
                Some("^") => {
                    *next += 1;
                    let exponent = parse_linear_primary(tokens, next)?;
                    base = format!("(^ {base} {exponent})");
                }
                Some("_") => {
                    *next += 1;
                    let index = parse_linear_primary(tokens, next)?;
                    base = format!("(ju'u {base} {index})");
                }
                _ => break,
            }
        }
        Some(base)
    }

    /// Parse a complete linear formula to its operator tree, or nothing
    /// when the string does not follow the test grammar.
    #[requires(true)]
    #[ensures(true)]
    fn parse_linear(formula: &str) -> Option<String> {
        let tokens = linear_tokens(formula);
        let mut next = 0;
        let reading = parse_linear_expression(&tokens, &mut next)?;
        (next == tokens.len()).then_some(reading)
    }

    /// Every ordered pair of the fifteen operators of the spec matrix, in
    /// all four `bi'e` patterns, writes a linear reading that the test
    /// parser reads back as the independent CLL fold. The bare readings
    /// that the old writer gave for the colliding rows do not parse.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linear_readings_parse_to_the_independent_fold() {
        // (Lojban operator, the name that its linear spelling parses to)
        let operators = [
            ("fe'i", "/"),
            ("gei", "gei"),
            ("pa'i", ":"),
            ("pi'i", "*"),
            ("su'i", "+"),
            ("vu'u", "-"),
            ("te'a", "^"),
            ("fe'a", "root"),
            ("ju'u", "ju'u"),
            ("va'a", "va'a"),
            ("ge'a", "ge'a"),
            ("se vu'u", "(se −)"),
            ("su'i je pi'i", "(+ je ×)"),
            ("na'u tanjo te'u", "na'u(tanjo)"),
            ("ma'o fy te'u", "ma'o(𝑓)"),
        ];
        let mut cases = 0;
        for (first, first_name) in operators {
            for (second, second_name) in operators {
                for (first_bihe, second_bihe) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let bihe = |flag: bool| if flag { "bi'e " } else { "" };
                    let source = format!(
                        "li re {}{first} ci {}{second} vo",
                        bihe(first_bihe),
                        bihe(second_bihe)
                    );
                    let expected = independent_reading(
                        &["2", "3", "4"],
                        &[(first_name, first_bihe), (second_name, second_bihe)],
                    );
                    let formula = linear_formula(&source);
                    assert_eq!(
                        parse_linear(&formula).as_deref(),
                        Some(expected.as_str()),
                        "{source} => {formula}"
                    );
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 900);
        // The bare readings of the old writer follow no grouping here.
        for bare in [
            "2 ÷ 3 gei 4",
            "2 gei 3 ÷ 4",
            "2 ÷ 3 ∶ 4",
            "2 ∶ 3 ÷ 4",
            "2 ÷ 3 gei 4 ÷ 5",
        ] {
            assert_eq!(parse_linear(bare), None, "{bare}");
        }
    }

    /// A named infix keeps its whole operator subtree and its words, and
    /// the worker JSON round trip keeps the tree.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn named_infix_keeps_its_operator_and_words() {
        // li0 re1 fe'i2 ci3 bi'e4 gei5 vo6
        assert_eq!(
            formula_outlines("li re fe'i ci bi'e gei vo"),
            [
                "fraction 1..7 (num 2 1..2, named-infix 3..7 (num 3 3..4, text gei 5..6, num 4 6..7))"
            ]
        );
        // li0 re1 fe'i2 ci3 gei4 vo5
        assert_eq!(
            formula_outlines("li re fe'i ci gei vo"),
            [
                "named-infix 1..6 (group 1..4 (fraction 1..4 (num 2 1..2, num 3 3..4)), text gei 4..5, num 4 5..6)"
            ]
        );
    }

    /// The worker JSON rejects a named infix with a missing child and one
    /// whose children stand out of source order.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worker_json_rejects_an_invalid_named_infix() {
        for json in [
            // Only the left child is present.
            r#"[{"kind":"named-infix","words":[0,3]},{"kind":"numeral","text":"2","words":[0,1]}]"#,
            // The operator and the left child have swapped spans.
            r#"[{"kind":"named-infix","words":[0,3]},{"kind":"numeral","text":"2","words":[1,2]},{"kind":"literal","parts":["gei"],"words":[0,1]},{"kind":"numeral","text":"4","words":[2,3]}]"#,
        ] {
            assert!(
                serde_json::from_str::<MeksoExpr>(json).is_err(),
                "{json} must not decode"
            );
        }
    }

    /// Each child of a named infix stands for words of its own: a spacer
    /// and a numeral that the notation supplies are rejected in each of
    /// the three positions. The valid record keeps the gap that `bi'e`
    /// leaves between its operands and round-trips.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn worker_json_rejects_a_named_infix_child_without_words() {
        let valid = [
            r#"{"kind":"numeral","text":"3","words":[3,4]}"#,
            r#"{"kind":"literal","parts":["gei"],"words":[5,6]}"#,
            r#"{"kind":"numeral","text":"4","words":[6,7]}"#,
        ];
        for (position, wordless) in [
            (0, r#"{"kind":"space"}"#),
            (0, r#"{"kind":"numeral","text":"1","words":null}"#),
            (1, r#"{"kind":"space"}"#),
            (1, r#"{"kind":"numeral","text":"1","words":null}"#),
            (2, r#"{"kind":"space"}"#),
            (2, r#"{"kind":"numeral","text":"1","words":null}"#),
        ] {
            let mut children = valid;
            children[position] = wordless;
            let json = format!(
                r#"[{{"kind":"named-infix","words":[3,7]}},{}]"#,
                children.join(",")
            );
            assert!(
                serde_json::from_str::<MeksoExpr>(&json).is_err(),
                "{json} must not decode"
            );
        }
        // `bi'e` stands at 4, between the left operand and the operator.
        let json = format!(
            r#"[{{"kind":"named-infix","words":[3,7]}},{}]"#,
            valid.join(",")
        );
        let decoded = serde_json::from_str::<MeksoExpr>(&json).expect("a valid record decodes");
        assert_eq!(
            outline(&decoded),
            "named-infix 3..7 (num 3 3..4, text gei 5..6, num 4 6..7)"
        );
        let encoded = serde_json::to_string(&decoded).expect("serialize");
        assert_eq!(encoded, json);
        assert_eq!(
            serde_json::from_str::<MeksoExpr>(&encoded).expect("deserialize"),
            decoded
        );
    }

    /// Redundant `vei` keeps a written pair and changes no reading.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn redundant_parentheses_keep_the_reading() {
        for (source, expected) in [
            ("li vei by su'i cy ve'o pi'i dy", "(* (+ b c) d)"),
            ("li by su'i vei cy pi'i dy ve'o", "(+ b (* c d))"),
            ("li vei vei by ve'o ve'o su'i cy", "(+ b c)"),
            ("li by vu'u vei cy vu'u dy", "(- b (- c d))"),
        ] {
            let document = project(source, acceptance_options());
            let expression = document
                .runs
                .iter()
                .find_map(|run| match run.as_data() {
                    data!(MeksoRun::Formula { expression, .. }) => Some(expression),
                    data!(MeksoRun::Plain { .. }) => None,
                })
                .unwrap_or_else(|| panic!("{source}: a formula"));
            assert_eq!(reading(expression), expected, "{source}");
            assert_mathml(&document);
        }
    }

    /// Whether the braces of a TeX body balance. An escaped brace is text.
    #[requires(true)]
    #[ensures(true)]
    fn tex_braces_balance(body: &str) -> bool {
        let mut depth = 0_usize;
        let mut characters = body.chars();
        while let Some(character) = characters.next() {
            match character {
                '\\' => {
                    characters.next();
                }
                '{' => depth += 1,
                '}' => match depth.checked_sub(1) {
                    Some(next) => depth = next,
                    None => return false,
                },
                _ => {}
            }
        }
        depth == 0
    }

    /// The case identifiers of the chapter 18 sweep that need the recovering
    /// parser. Each one is a bare mex that the book shows without `li`, so it
    /// is no complete text.
    const CLL_18_RECOVERED: &[&str] = &["18.77", "18.78", "18.105", "18.106", "18.108", "18.109"];

    /// The cases of the sweep without a formula. 18.39 names its variables
    /// with lerfu sumti, which stay words outside a mex (spec §1). 18.94 and
    /// 18.143 hold no math. The recovering parser marks all of 18.106, 18.108
    /// and 18.109 as one error, so no formula forms there.
    const CLL_18_WITHOUT_FORMULA: &[&str] =
        &["18.39", "18.94", "18.106", "18.108", "18.109", "18.143"];

    /// Every Lojban line of CLL chapter 18 projects, every formula matches the
    /// independent MathML oracle, crosses the worker JSON unchanged, and has a
    /// nonempty TeX body with balanced braces and a nonempty linear text.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cll_chapter_18_sweep() {
        let mut recovered = Vec::new();
        let mut without_formula = Vec::new();
        let mut cases = 0;
        let mut formulas = 0;
        for line in include_str!("testdata/cll-chapter-18.txt").lines() {
            if line.starts_with('#') {
                continue;
            }
            let (id, source) = line.split_once('\t').expect("an example id and a text");
            let words = segment_words_with_modifiers(source)
                .unwrap_or_else(|error| panic!("{id}: morphology: {error:?}"));
            let limit = ByteLimit::new(usize::MAX).unwrap();
            let never = jbotci_interrupt::CancellationToken::never();
            let document = match parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            ) {
                Ok(tree) => {
                    project_mekso(tree.as_ref(), source, acceptance_options(), limit, &never)
                }
                Err(_) => {
                    recovered.push(id);
                    let tree = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                        &words,
                        source,
                        &ParseOptions::default(),
                    )
                    .unwrap_or_else(|error| panic!("{id}: recovered syntax: {error:?}"));
                    project_recovered_mekso(&tree, source, acceptance_options(), limit, &never)
                }
            }
            .unwrap_or_else(|error| panic!("{id}: projection: {error}"));
            assert_mathml(&document);
            let json = serde_json::to_string(&document).expect("serialize");
            let decoded: MeksoDocument = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(decoded, document, "{id}");
            let mut markdown = Vec::new();
            append_mekso_markdown(&document, &mut markdown).expect("Markdown");
            String::from_utf8(markdown).expect("Markdown is UTF-8");
            let formulas_before = formulas;
            for run in &document.runs {
                let data!(MeksoRun::Formula { expression, .. }) = run.as_data() else {
                    continue;
                };
                formulas += 1;
                let mut tex = Vec::new();
                crate::mekso::write_tex_body(expression, &mut tex).expect("TeX");
                let tex = String::from_utf8(tex).expect("TeX is UTF-8");
                assert!(!tex.is_empty() && tex_braces_balance(&tex), "{id}: {tex}");
                let mut linear = Vec::new();
                crate::mekso::write_mekso_linear(expression, &mut linear).expect("linear");
                assert!(!linear.is_empty(), "{id}");
            }
            if formulas == formulas_before {
                without_formula.push(id);
            }
            cases += 1;
        }
        assert_eq!(cases, 151);
        assert_eq!(recovered, CLL_18_RECOVERED);
        assert_eq!(without_formula, CLL_18_WITHOUT_FORMULA);
        assert_eq!(formulas, 254);
    }

    /// One row per number, letter and call form that spec §2 names. Each
    /// expected text comes from the spec rules, not from the output.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_every_spec_section_2_form() {
        for (source, expected) in [
            // §2.1 Digits: digits before the point, a mixed A to F run, and a
            // single point that falls through to the literal rule.
            ("li pa pi mu", "li $`1.5`$"),
            ("li pa dau", "li $`1\\mathrm{A}`$"),
            ("li pi", "li $`\\text{pi}`$"),
            // §2.1 Repetition needs one `pi` (M3).
            ("li ci pi ra'e ci", "li $`3.\\overline{3}`$"),
            ("li pa ra'e ci", "li $`\\text{pa ra'e ci}`$"),
            ("li ra'e ci", "li $`\\text{ra'e ci}`$"),
            ("li pi ra'e dau", "li $`\\text{pi ra'e dau}`$"),
            // §2.1 Fractions: a numerator with no denominator stays literal.
            ("li re fi'u", "li $`\\text{re fi'u}`$"),
            // §2.1 Signs and percentages.
            ("li ni'u", "li $`\\text{ni'u}`$"),
            ("li ma'u pai", "li $`+π`$"),
            ("li ni'u ci ce'i", "li $`-3\\%`$"),
            // §2.1 Questions and bounds.
            ("li ji'i pi mu", "li $`≈.5`$"),
            ("li pa ji'i", "li $`\\text{pa ji'i}`$"),
            // §2.1 Letters: vowel + BU, `.ybu` and `.y'y.` (M1, M2).
            ("li .ebu", "li $`e`$"),
            ("li .ybu", "li $`y`$"),
            ("li y'y", "li $`\\text{'}`$"),
            // §2.2 `ju'u`: a digit numeral with A to F or a point gets a
            // subscript base (M4). Any other left side keeps the name.
            ("li dau fei gai ju'u pa xa", "li $`{\\mathrm{ABC}}_{16}`$"),
            ("li pa pi mu ju'u re", "li $`{1.5}_{2}`$"),
            ("li xy ju'u re", "li $`x\\;\\text{ju'u}\\;2`$"),
            // §2.2 Forethought: symbol heads only for su'i, vu'u, pi'i and
            // fe'i with at least two arguments (M5).
            ("li pe'o vu'u pa", "li $`\\text{vu'u}(1)`$"),
            ("li pe'o su'i pa", "li $`\\text{su'i}(1)`$"),
            ("li pe'o pa'i pa boi re", "li $`\\text{pa'i}(1,2)`$"),
            ("li pe'o pi'i re boi ci", "li $`\\times(2,3)`$"),
            ("li pe'o fe'i re boi ci", "li $`\\div(2,3)`$"),
            // §2.2 One-argument forethought.
            ("li va'a ny", "li $`-n`$"),
            ("li cu'a ny", "li $`|n|`$"),
            // §2.2 Standalone symbols.
            ("mi nu'a vu'u do", "mi nu'a $`-`$ do"),
            ("mi nu'a pi'i do", "mi nu'a $`\\times`$ do"),
            ("mi nu'a fe'i do", "mi nu'a $`\\div`$ do"),
            ("mi nu'a pa'i do", "mi nu'a $`\\mathbin{:}`$ do"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    /// A script that a pair of parentheses already delimits keeps one pair in
    /// linear text (M6). A digit script stays compact.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linear_scripts_count_a_vei_pair_as_delimiters() {
        assert_eq!(
            render_linear("li xy boi xi vei ny su'i pa ve'o"),
            "li 𝑥_(𝑛 + 1)"
        );
        assert_eq!(
            render_linear("li xy te'a vei ny su'i pa ve'o"),
            "li 𝑥^(𝑛 + 1)"
        );
        assert_eq!(render_linear("li xy te'a re"), "li 𝑥²");
        assert_eq!(render_linear("li xy te'a ny"), "li 𝑥^(𝑛)");
    }

    /// A tiny deterministic generator for the fuzz-style sets.
    #[invariant(true)]
    struct Lcg(u64);

    impl Lcg {
        #[requires(bound > 0)]
        #[ensures(ret < bound)]
        fn below(&mut self, bound: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % bound
        }
    }

    /// The words of the review's fuzz script.
    const FUZZ_WORDS: &str = "li li li me'o pa re ci no pi ki'o ra'e fi'u ni'u ma'u ce'i ka'o pai ci'i xo ji'i su'o su'i su'i vu'u pi'i pi'i fe'i te'a fe'a pa'i ju'u gei va'a ne'o bi'e bi'e vei vei ve'o ve'o pe'o ku'e fu'a boi boi xi xi by cy xy .abu ga'e tau ma'o te'u mo'e ni'e na'u jo'i la'e lu'u na'e bo se je .e gi ga gu'e ke ke'e nu'a lo'o du mi klama lo prenu cu moi roi mai .ui bu zei zo si lu li'u to toi sei se'u ba'e da ro so'i tu'o dau fei mei .i ni'o ko'a ce'o joi bi'i ku vau kei nu broda sa su lo'u le'u ba ca'o ny me me'u";

    /// Project `source` as the CLI does: the strict tree when it parses, else
    /// the recovered tree. The runs must reconstruct plain. The result is
    /// whether the recovered projection ran, or nothing when morphology
    /// rejects the text.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn project_like_the_cli(source: &str, show_elided: bool) -> Option<bool> {
        let words = segment_words_with_modifiers(source).ok()?;
        let options = BracketRenderOptions {
            show_elided,
            ..acceptance_options()
        };
        let unlimited = ByteLimit::new(usize::MAX).unwrap();
        let never = jbotci_interrupt::CancellationToken::never();
        if let Ok(tree) = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        ) {
            let document = project_mekso(tree.as_ref(), source, options, unlimited, &never)
                .unwrap_or_else(|error| panic!("{source:?} elided={show_elided}: {error}"));
            let plain = crate::brackets::generated_model_plain_occurrences(
                tree.as_ref(),
                options,
                &crate::budget::OutputBudget::unlimited(),
                &never,
            )
            .expect("plain");
            assert!(
                reconstructs(&document, &plain),
                "{source:?} elided={show_elided}"
            );
            return Some(false);
        }
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .ok()?;
        let document = project_recovered_mekso(&recovered, source, options, unlimited, &never)
            .unwrap_or_else(|error| panic!("{source:?} elided={show_elided}: {error}"));
        let plain = crate::recovered::recovered_plain_occurrences(
            recovered.parse_tree.as_ref(),
            &recovered.errors,
            source,
            options,
            &crate::budget::OutputBudget::unlimited(),
            &never,
        )
        .expect("plain");
        assert!(
            reconstructs(&document, &plain),
            "{source:?} elided={show_elided}"
        );
        Some(true)
    }

    /// B1: recovered text with supplied terminators renders, and its runs
    /// reconstruct plain. The recovered walker reads plain's record of which
    /// occurrences are recovery items.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_text_with_elided_terminators_renders() {
        for source in [
            "pa ku",
            "vu'u so'i",
            "ra'e la'e bu ku",
            "pa ku me'u si ki'o ra'e",
            "ni'o si ba ke'e ku me'u ro li'u fe'i su'i ve'o",
            "no ji'i pa'i kei moi boi mai ve'o ni'o to .ui ma'u vau pi'i",
        ] {
            for show_elided in [false, true] {
                assert_eq!(
                    project_like_the_cli(source, show_elided),
                    Some(true),
                    "{source}"
                );
            }
        }
        let words = FUZZ_WORDS.split(' ').collect::<Vec<_>>();
        let mut random = Lcg(1385);
        let (mut recovered, mut strict) = (0, 0);
        for _ in 0..400 {
            let count = 2 + random.below(13);
            let source = (0..count)
                .map(|_| words[random.below(words.len())])
                .collect::<Vec<_>>()
                .join(" ");
            for show_elided in [false, true] {
                match project_like_the_cli(&source, show_elided) {
                    Some(true) => recovered += 1,
                    Some(false) => strict += 1,
                    None => {}
                }
            }
        }
        // The set exercises both projections.
        assert!(
            recovered > 200 && strict > 20,
            "recovered={recovered} strict={strict}"
        );
    }

    /// The cost of one strict projection: token visits per occurrence, with
    /// the leftover state that a linear walk must not leave.
    #[requires(!source.is_empty())]
    #[ensures(ret.1 > 0)]
    fn projection_work(source: &str) -> (Work, usize) {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let tree = parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .unwrap_or_else(|error| panic!("syntax for {source:?}: {error:?}"));
        let never = jbotci_interrupt::CancellationToken::never();
        let occurrences = crate::brackets::generated_model_plain_occurrences(
            tree.as_ref(),
            acceptance_options(),
            &crate::budget::OutputBudget::unlimited(),
            &never,
        )
        .expect("plain");
        let mut projection = Projection::new(&occurrences, acceptance_options(), &never);
        tree.as_ref().walk_with(&mut projection);
        assert!(
            projection.prose_frames.is_empty(),
            "{source}: prose frames left"
        );
        assert!(projection.doomed.is_empty(), "{source}: skip records left");
        let work = projection.work;
        projection.finish().expect("projection");
        (work, occurrences.len())
    }

    /// B2: each generator nests `n` levels. The token visits per occurrence
    /// stay bounded as `n` grows, so the work is linear.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_bodies_cost_linear_work() {
        let generators: [(&str, fn(usize) -> String); 6] = [
            ("mo'e", |depth| {
                let mut body = "pa".to_owned();
                for _ in 0..depth {
                    body = format!("mo'e li {body} te'u su'i pa boi .ui");
                }
                format!("li {body}")
            }),
            ("ni'e", |depth| {
                let mut body = "pa".to_owned();
                for _ in 0..depth {
                    body = format!("ni'e ni li {body} du kei te'u su'i pa boi .ui");
                }
                format!("li {body}")
            }),
            ("na'u", |depth| {
                let mut body = "pa".to_owned();
                for _ in 0..depth {
                    body = format!("pa na'u ni li {body} du kei te'u pa boi .ui");
                }
                format!("li {body}")
            }),
            ("vei", |depth| {
                format!("li {}pa .ui{}", "vei ".repeat(depth), " ve'o".repeat(depth))
            }),
            // A number in the tense of a connective fails each build without
            // interleaving, so the interleaving scan decides each level.
            ("tense", |depth| {
                let mut body = "pa".to_owned();
                for _ in 0..depth {
                    body = format!("vei {body} su'i joi pa roi ke pi'i ke'e re boi ve'o");
                }
                format!("li {body} su'i ci boi .ui")
            }),
            ("tense mo'e", |depth| {
                let mut body = "pa".to_owned();
                for _ in 0..depth {
                    body = format!("mo'e li {body} su'i joi pa roi ke pi'i ke'e re boi lo'o te'u");
                }
                format!("li {body} su'i ci boi")
            }),
        ];
        for (name, generator) in generators {
            let ratios = [8usize, 16, 32].map(|depth| {
                let (work, occurrences) = projection_work(&generator(depth));
                assert_eq!(work.stale_doomed, 0, "{name} depth={depth}");
                work.tokens as f64 / occurrences as f64
            });
            println!("{name}: token visits per occurrence at depth 8, 16, 32: {ratios:?}");
            assert!(
                ratios.iter().all(|ratio| *ratio <= WORK_PER_OCCURRENCE),
                "{name}: {ratios:?}"
            );
            assert!(ratios[2] <= ratios[0] * 1.25, "{name}: {ratios:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_nested_bridi_cost_linear_work() {
        for damaged in [false, true] {
            for depth in [8usize, 16, 32] {
                let mut source = "li pa du li re".to_owned();
                for _ in 0..depth {
                    source = format!("lo nu {source} kei cu broda");
                }
                if damaged {
                    source.push_str(" do'u");
                }
                let words = segment_words_with_modifiers(&source).expect("morphology");
                let tree = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    &source,
                    &ParseOptions::default(),
                )
                .expect("recovered syntax");
                let never = jbotci_interrupt::CancellationToken::never();
                let request = RequestOutput::for_text(ByteLimit::new(usize::MAX).unwrap());
                let occurrences = crate::recovered::recovered_plain_occurrences(
                    tree.parse_tree.as_ref(),
                    &tree.errors,
                    &source,
                    acceptance_options(),
                    &request.projection(),
                    &never,
                )
                .expect("plain");
                let mut roles = RecoveredRoles::default();
                recovered::TreeWalkable::walk_with(tree.parse_tree.as_ref(), &mut roles);
                let mut projection = RecoveredProjection {
                    inner: Projection::new(&occurrences, acceptance_options(), &never),
                    roles: roles.records,
                    next_role: 0,
                };
                recovered::TreeWalkable::walk_with(tree.parse_tree.as_ref(), &mut projection);
                assert!(
                    projection.inner.work.tokens
                        <= occurrences.len() * WORK_PER_OCCURRENCE as usize,
                    "depth={depth} damaged={damaged}"
                );
                projection.inner.finish().expect("projection");
            }
        }
    }

    /// The bound on token visits per occurrence for the nesting tests. A
    /// linear walk visits each token a fixed number of times: the plain walk,
    /// one shape walk, one interleaving scan, and the two builds of one
    /// candidate. The generators measure between 2 and 3.4.
    const WORK_PER_OCCURRENCE: f64 = 4.0;

    /// The generators at depth 2 keep the output of round 1, apart from the
    /// outer chain, which now counts only its own operations (§4).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_bodies_keep_their_output() {
        for (source, expected) in [
            (
                "li mo'e li mo'e li pa te'u su'i pa boi .ui te'u su'i pa boi .ui",
                "li mo'e li mo'e li $`1`$ te'u $`+`$ $`1`$ boi .ui te'u $`+`$ $`1`$ boi .ui",
            ),
            (
                "li ni'e ni li ni'e ni li pa du kei te'u su'i pa boi .ui du kei te'u su'i pa boi .ui",
                "li ni'e ni li ni'e ni li $`1`$ du kei te'u $`+`$ $`1`$ boi .ui du kei te'u $`+`$ $`1`$ boi .ui",
            ),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    /// The formula runs of `source` in show elided, outlined with their words.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn elided_outlines(source: &str) -> Vec<String> {
        project(
            source,
            BracketRenderOptions {
                show_elided: true,
                ..acceptance_options()
            },
        )
        .runs
        .iter()
        .filter_map(|run| match run.as_data() {
            data!(MeksoRun::Formula { expression, .. }) => Some(outline(expression)),
            data!(MeksoRun::Plain { .. }) => None,
        })
        .collect()
    }

    /// Replace an interval only when the grammar and the active view license
    /// that exact replacement (§4). In normal view an independent sumti or
    /// quantifier keeps its BOI outside the formula, unless an XI attaches
    /// to it. Show elided and interleaving give a source-order rendering:
    /// number and letter runs and simple operator symbols become formulas,
    /// and every other word stays where plain shows it. A mixed or indexed
    /// letter string is an identifier even outside LI, and a pure letter
    /// anaphor stays words. The word ranges count from 0, and a supplied
    /// marker counts as a word in show elided.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn views_replace_only_licensed_intervals() {
        #[invariant(true)]
        struct ViewRow {
            source: &'static str,
            normal: &'static str,
            normal_outlines: &'static [&'static str],
            linear: &'static str,
            elided: &'static str,
            elided_outlines: &'static [&'static str],
        }
        for row in [
            // xy0 re1 boi2 klama3
            ViewRow {
                source: "xy re boi klama",
                normal: "$`\\mathrm{x2}`$ boi klama",
                normal_outlines: &["id x2 0..2"],
                linear: "x2 boi klama",
                elided: "$`\\mathrm{x2}`$ boi klama vau",
                elided_outlines: &["id x2 0..2"],
            },
            // xy0 boi1 xi2 re3 boi4 klama5
            ViewRow {
                source: "xy boi xi re boi klama",
                normal: "$`x_{2}`$ klama",
                normal_outlines: &["index 0..5 (id x 0..1, num 2 3..5)"],
                linear: "𝑥₂ klama",
                elided: "$`x`$ boi xi $`2`$ boi klama vau",
                elided_outlines: &["id x 0..1", "num 2 3..4"],
            },
            // xy0 re1 klama2. In show elided the supplied boi is word 2.
            ViewRow {
                source: "xy re klama",
                normal: "$`\\mathrm{x2}`$ klama",
                normal_outlines: &["id x2 0..2"],
                linear: "x2 klama",
                elided: "$`\\mathrm{x2}`$ boi klama vau",
                elided_outlines: &["id x2 0..2"],
            },
            ViewRow {
                source: "xy boi klama",
                normal: "xy boi klama",
                normal_outlines: &[],
                linear: "xy boi klama",
                elided: "xy boi klama vau",
                elided_outlines: &[],
            },
            // re0 boi1 prenu2
            ViewRow {
                source: "re boi prenu",
                normal: "$`2`$ boi prenu",
                normal_outlines: &["num 2 0..1"],
                linear: "2 boi prenu",
                elided: "$`2`$ boi prenu ku vau",
                elided_outlines: &["num 2 0..1"],
            },
            // li0 xy1 boi2 xi3 re4 boi5 lo'o6
            ViewRow {
                source: "li xy boi xi re boi lo'o",
                normal: "li $`x_{2}`$ lo'o",
                normal_outlines: &["index 1..6 (id x 1..2, num 2 4..6)"],
                linear: "li 𝑥₂ lo'o",
                elided: "li $`x`$ boi xi $`2`$ boi lo'o vau",
                elided_outlines: &["id x 1..2", "num 2 4..5"],
            },
            // li0 pa1 boi2 su'i3 re4 boi5 pi'i6 ci7 boi8: the indicator
            // belongs to the occurrence of its word. It forces source order,
            // and the chain of two operations keeps its operator words.
            ViewRow {
                source: "li pa boi su'i re boi .ui pi'i ci boi",
                normal: "li $`1`$ boi su'i $`2`$ boi .ui pi'i $`3`$ boi",
                normal_outlines: &["num 1 1..2", "num 2 4..5", "num 3 7..8"],
                linear: "li 1 boi su'i 2 boi .ui pi'i 3 boi",
                elided: "li $`1`$ boi su'i $`2`$ boi .ui pi'i $`3`$ boi lo'o vau",
                elided_outlines: &["num 1 1..2", "num 2 4..5", "num 3 7..8"],
            },
        ] {
            let source = row.source;
            assert_eq!(render(source), row.normal, "{source}");
            assert_eq!(formula_outlines(source), row.normal_outlines, "{source}");
            assert_eq!(render_linear(source), row.linear, "{source}");
            assert_eq!(render_with_elision(source), row.elided, "{source}");
            assert_eq!(elided_outlines(source), row.elided_outlines, "{source}");
            for show_elided in [false, true] {
                assert_eq!(
                    project_like_the_cli(source, show_elided),
                    Some(false),
                    "{source}"
                );
            }
        }
    }

    /// A free modifier other than XI does not index a letter sumti. A pure
    /// letter anaphor with SEI, a vocative or TO after it stays words in
    /// both views, strict and recovered.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn letter_anaphor_with_other_free_modifier_stays_words() {
        #[invariant(true)]
        struct AnaphorRow {
            source: &'static str,
            normal: &'static str,
            elided: &'static str,
        }
        for row in [
            AnaphorRow {
                source: "xy sei mi cusku se'u klama",
                normal: "xy sei mi cusku se'u klama",
                elided: "xy boi sei mi cusku se'u klama vau",
            },
            AnaphorRow {
                source: "ty pe'u ko klama",
                normal: "ty pe'u ko klama",
                elided: "ty boi pe'u ko do'u klama vau",
            },
            AnaphorRow {
                source: ".abu to mi klama toi cu klama",
                normal: ".a bu to mi klama toi cu klama",
                elided: ".a bu boi to mi klama vau toi cu klama vau",
            },
        ] {
            let source = row.source;
            assert_eq!(render(source), row.normal, "{source}");
            assert_eq!(formula_outlines(source), Vec::<String>::new(), "{source}");
            assert_eq!(render_with_elision(source), row.elided, "{source}");
            assert_eq!(elided_outlines(source), Vec::<String>::new(), "{source}");
            let broken = format!("{source} .i li re su'i");
            assert_eq!(project_like_the_cli(&broken, false), Some(true), "{broken}");
            assert_eq!(
                render_recovered(&broken, false),
                format!("{} .i li $`2`$ su'i \u{203c}\u{203c}", row.normal),
                "{broken}"
            );
            assert_eq!(
                render_recovered(&broken, true),
                format!(
                    "{} .i li $`2`$ boi lo'o su'i \u{203c}\u{203c} vau",
                    row.elided
                ),
                "{broken}"
            );
        }
    }

    /// A recovered mekso that holds a recovery item renders in source order,
    /// so its written markers stay visible in normal view. A clean LI that
    /// plain closes before the broken words, and a separate clean formula,
    /// keep compact notation.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_mekso_keeps_its_written_markers() {
        #[invariant(true)]
        struct BrokenRow {
            source: &'static str,
            normal: &'static str,
            elided: &'static str,
        }
        for row in [
            // The LI holds only `re boi`, and `su'i` connects sumti.
            BrokenRow {
                source: "li re boi su'i",
                normal: "li $`2`$ su'i \u{203c}\u{203c}",
                elided: "li $`2`$ boi lo'o su'i \u{203c}\u{203c} vau",
            },
            BrokenRow {
                source: "li re boi su'i ci boi pi'i",
                normal: "li $`2+3`$ pi'i \u{203c}\u{203c}",
                elided: "li $`2`$ boi $`+`$ $`3`$ boi lo'o pi'i \u{203c}\u{203c} vau",
            },
            // The missing operand of `vei` lies inside the mekso.
            BrokenRow {
                source: "li re boi su'i ci boi pi'i vei",
                normal: "li $`2`$ boi $`+`$ $`3`$ boi $`\\times`$ vei \u{203c}\u{203c}",
                elided: "li $`2`$ boi $`+`$ $`3`$ boi $`\\times`$ vei \u{203c}\u{203c} ve'o lo'o vau",
            },
            BrokenRow {
                source: "li re boi te'a su'i lo'o",
                normal: "li $`2`$ boi te'a $`+`$ \u{203c}lo'o\u{203c} \u{203c}\u{203c}",
                elided: "li $`2`$ boi te'a $`+`$ \u{203c}lo'o\u{203c} \u{203c}\u{203c} ku'e lo'o vau",
            },
            BrokenRow {
                source: "li ma'o re boi su'i",
                normal: "li ma'o $`2`$ boi $`+`$ \u{203c}\u{203c}",
                elided: "li ma'o $`2`$ boi te'u $`+`$ \u{203c}\u{203c} ku'e ku'e lo'o vau",
            },
            BrokenRow {
                source: "li vo boi su'i mu boi .i li re boi su'i ci boi pi'i vei",
                normal: "li $`4+5`$ .i li $`2`$ boi $`+`$ $`3`$ boi $`\\times`$ vei \u{203c}\u{203c}",
                elided: "li $`4`$ boi $`+`$ $`5`$ boi lo'o vau .i li $`2`$ boi $`+`$ $`3`$ boi $`\\times`$ vei \u{203c}\u{203c} ve'o lo'o vau",
            },
        ] {
            let source = row.source;
            assert_eq!(project_like_the_cli(source, false), Some(true), "{source}");
            assert_eq!(render_recovered(source, false), row.normal, "{source}");
            assert_eq!(render_recovered(source, true), row.elided, "{source}");
        }
    }

    /// The first two rows of `views_replace_only_licensed_intervals` with a
    /// broken clause after them take the recovered projection. The first
    /// clause renders exactly as in the strict tree, and the runs rebuild
    /// plain, with its supplied markers and its dangling operator.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_text_keeps_the_strict_decisions() {
        for (source, normal, elided) in [
            (
                "xy re boi klama .i li re su'i",
                "$`\\mathrm{x2}`$ boi klama .i ",
                "$`\\mathrm{x2}`$ boi klama vau .i ",
            ),
            (
                "xy boi xi re boi klama .i li re su'i",
                "$`x_{2}`$ klama .i ",
                "$`x`$ boi xi $`2`$ boi klama vau .i ",
            ),
        ] {
            for (show_elided, first_clause) in [(false, normal), (true, elided)] {
                assert_eq!(
                    project_like_the_cli(source, show_elided),
                    Some(true),
                    "{source}"
                );
                let markdown = render_recovered(source, show_elided);
                assert!(
                    markdown.starts_with(first_clause),
                    "{source} elided={show_elided}: {markdown}"
                );
            }
        }
    }

    /// The Markdown of the recovered projection of `source`.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn render_recovered(source: &str, show_elided: bool) -> String {
        let words = segment_words_with_modifiers(source).expect("morphology");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("recovered syntax");
        let document = project_recovered_mekso(
            &recovered,
            source,
            BracketRenderOptions {
                show_elided,
                ..acceptance_options()
            },
            ByteLimit::new(usize::MAX).unwrap(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("mekso projection");
        assert_mathml(&document);
        let mut output = Vec::new();
        append_mekso_markdown(&document, &mut output).expect("Markdown");
        String::from_utf8(output).expect("UTF-8")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn greek_letter_examples() {
        for (source, expected) in [
            ("li .alfas. bu su'i by.", "li $`α+b`$"),
            ("li ge'o .abu su'i by.", "li $`α+b`$"),
            ("li ge'o .abu su'i ge'o by.", "li $`α+β`$"),
            ("li ge'o ga'e gy.", "li $`Γ`$"),
            ("li ga'e ge'o gy.", "li $`Γ`$"),
            ("li ga'e .gamas. bu", "li $`Γ`$"),
            ("li ma'o ge'o ly. boi xy.", "li $`λ(x)`$"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn greek_table_full_and_short_forms() {
        for (name, short, lower, upper) in [
            ("alfas", ".abu", 'α', 'Α'),
            ("betas", "by", 'β', 'Β'),
            ("gamas", "gy", 'γ', 'Γ'),
            ("deltas", "dy", 'δ', 'Δ'),
            ("Epsilon", ".ebu", 'ε', 'Ε'),
            ("zetas", "zy", 'ζ', 'Ζ'),
            ("etas", ".e'ebu", 'η', 'Η'),
            ("tetas", "ty bu", 'θ', 'Θ'),
            ("iotas", ".ibu", 'ι', 'Ι'),
            ("kapas", "ky", 'κ', 'Κ'),
            ("lamdas", "ly", 'λ', 'Λ'),
            ("mus", "my", 'μ', 'Μ'),
            ("nus", "ny", 'ν', 'Ν'),
            ("ksis", ".ksis. bu", 'ξ', 'Ξ'),
            ("Omikron", ".obu", 'ο', 'Ο'),
            ("pis", "py", 'π', 'Π'),
            ("ros", "ry", 'ρ', 'Ρ'),
            ("sigmas", "sy", 'σ', 'Σ'),
            ("taus", "ty", 'τ', 'Τ'),
            ("Upsilon", ".ubu", 'υ', 'Υ'),
            ("fis", "py bu", 'φ', 'Φ'),
            ("xis", "ky bu", 'χ', 'Χ'),
            ("psis", ".psis. bu", 'ψ', 'Ψ'),
            ("omegas", ".o'obu", 'ω', 'Ω'),
        ] {
            for (prefix, body, expected) in [
                ("", format!(".{name}. bu"), lower),
                ("ga'e ", format!(".{name}. bu"), upper),
                ("ge'o ", short.to_owned(), lower),
                ("ge'o ga'e ", short.to_owned(), upper),
            ] {
                let source = format!("li {prefix}{body}");
                if "πφΑΒΕΖΗΙΚΜΝΟΡΤΧ".contains(expected) {
                    assert!(render(&source).contains("\\text{"), "{source}");
                } else {
                    assert_eq!(render(&source), format!("li $`{expected}`$"), "{source}");
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn greek_names_with_explicit_stress() {
        for (name, expected) in [
            ("ALfas", 'α'),
            ("BEtas", 'β'),
            ("GAMas", 'γ'),
            ("DELtas", 'δ'),
            ("Epsilon", 'ε'),
            ("ZEtas", 'ζ'),
            ("Etas", 'η'),
            ("TEtas", 'θ'),
            ("iOtas", 'ι'),
            ("KApas", 'κ'),
            ("LAMdas", 'λ'),
            ("MUs", 'μ'),
            ("NUs", 'ν'),
            ("KSIs", 'ξ'),
            ("Omikron", 'ο'),
            ("PIs", 'π'),
            ("ROs", 'ρ'),
            ("SIGmas", 'σ'),
            ("TAus", 'τ'),
            ("Upsilon", 'υ'),
            ("FIs", 'φ'),
            ("XIs", 'χ'),
            ("PSIs", 'ψ'),
            ("omEgas", 'ω'),
        ] {
            let source = format!("li .{name}. bu");
            if matches!(expected, 'π' | 'φ') {
                assert!(render(&source).contains("\\text{"), "{source}");
            } else {
                assert_eq!(render(&source), format!("li $`{expected}`$"), "{source}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn greek_shifts_and_unknown_letters() {
        assert!(!render("li .alFAS. bu").contains('α'));
        for (source, expected) in [
            ("li ge'o .abu lo'a by", "li $`\\mathrm{αb}`$"),
            ("li ge'o ga'e gy lo'a by", "li $`\\mathrm{ΓB}`$"),
            ("li ge'o ga'e gy na'a by", "li $`\\mathrm{Γb}`$"),
            ("li tau .alfas. bu", "li $`\\text{tau .alfas. bu}`$"),
            ("li ge'o tau gy", "li $`Γ`$"),
            ("li ga'e tau .gamas. bu", "li $`γ`$"),
            ("li .Épsilon. bu", "li $`ε`$"),
            ("li .ALfas. bu", "li $`α`$"),
            ("li .iOtas. bu", "li $`ι`$"),
            ("li .TAus. bu", "li $`τ`$"),
            ("li .omEgas. bu", "li $`ω`$"),
            ("li ge'o cy", "li $`\\text{ge'o cy}`$"),
            ("li ge'o .abu cy", "li $`\\text{ge'o .a bu cy}`$"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_letters_with_bu() {
        for source in ["li ge'o vy.bu", "li ge'o .y'y.bu"] {
            assert!(render(source).contains("\\text{"), "{source}");
        }
        for (source, expected) in [
            ("li ky.bu", "li $`q`$"),
            ("li vy.bu", "li $`w`$"),
            ("li .y'y.bu", "li $`h`$"),
            ("li ga'e ky.bu vy.bu .y'y.bu", "li $`\\mathrm{QWH}`$"),
            ("li tau ky.bu", "li $`Q`$"),
            ("li ga'e ky.bu to'a ky.bu", "li $`\\mathrm{Qq}`$"),
            ("li ky.bu .ubu .abu cy. ky.", "li $`\\mathrm{quack}`$"),
            ("li ge'o ky.bu", "li $`χ`$"),
            ("li ge'o ky.bu lo'a ky.bu", "li $`\\mathrm{χq}`$"),
            ("li ge'o ky.bu na'a vy.bu", "li $`\\mathrm{χw}`$"),
        ] {
            assert_eq!(render(source), expected, "{source}");
        }
    }

    /// Numbers and letters of §2.1. A digit is decimal or A to F, and each
    /// rule decides which it takes. An ordinary numeral has at most one
    /// point, and its fractional side needs a written digit. A letter shift
    /// needs a letter target, a digit resets the case, and `tau` changes one
    /// letter. Any failure keeps every word of the label.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn letter_scope_and_compounds() {
        assert!(formula_mathml("li tei xykycydy foi")[0].contains("<mtext>"));
        assert!(
            formula_mathml("li tei .bet. bu .daGEC. bu .xirik. bu foi")[0].contains("<mi>בִּ</mi>")
        );
        for (body, glyphs) in [
            ("ru'o jdari bu .iubu .ybu", "ъюы"),
            ("ga'e je'o by. lo'a by. na'a by.", "בBb"),
            ("tei je'o by. .ibu foi by.", "בִb"),
            ("tei tei .abu .ebu foi .akut. bu foi", "ǽ"),
            ("ru'o jy. re jy.", "ж2j"),
            ("ga'e je'o tau by. lo'a xy.", "בX"),
            ("ge'o tei lo'a .abu .ebu foi by.", "æβ"),
        ] {
            let source = format!("li {body}");
            assert!(
                formula_mathml(&source)[0].contains(&format!("<mi>{glyphs}</mi>")),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn numbers_and_letters_follow_section_2_1() {
        for (body, expected) in [
            ("pa ki'o re pi pa pi re", "\\text{pa ki'o re pi pa pi re}"),
            ("pi ki'o", "\\text{pi ki'o}"),
            ("pa ki'o re ci ki'o vo", "1\\,023\\,004"),
            ("pi ki'o re re", ".022"),
            ("ci pi ra'e ci", "3.\\overline{3}"),
            ("pa ra'e ci", "\\text{pa ra'e ci}"),
            ("su'o pi mu", "≥.5"),
            ("su'e pa pi re", "≤1.2"),
            ("me'i pi ze", "<.7"),
            ("za'u ci", ">3"),
            ("su'o fei", "\\text{su'o fei}"),
            ("su'e pa pi", "\\text{su'e pa pi}"),
            ("me'i pa pi re pi ci", "\\text{me'i pa pi re pi ci}"),
            ("ji'i pi mu", "≈.5"),
            ("ji'i dau", "\\text{ji'i dau}"),
            ("pa ka'o pi re", "\\text{pa ka'o pi re}"),
            ("dau fei gai ju'u pa xa", "{\\mathrm{ABC}}_{16}"),
            ("by dau", "\\text{by dau}"),
            ("ga'e by pa cy", "\\mathrm{B1c}"),
            ("ga'e by re tau cy", "\\text{ga'e by re tau cy}"),
            ("ga'e pa by", "\\text{ga'e pa by}"),
            ("by ga'e to'a cy", "\\text{by ga'e to'a cy}"),
            // The other decimal rules of the same class: a fraction, a
            // repeat, a complex part and an approximation with two points.
            ("dau fi'u re", "\\text{dau fi'u re}"),
            ("ci pi ra'e dau", "\\text{ci pi ra'e dau}"),
            ("dau ka'o re", "\\text{dau ka'o re}"),
            ("ji'i pa pi re pi ci", "\\text{ji'i pa pi re pi ci}"),
            // A shift at the end has no target, and `tau` never takes a
            // shift word.
            ("by ga'e", "\\text{by ga'e}"),
        ] {
            let source = format!("li {body}");
            assert_eq!(render(&source), format!("li $`{expected}`$"), "{source}");
        }
    }

    /// A MAhO with a simple letter name heads a bare call with that letter.
    /// Every other use keeps the named group, and the formula keeps every
    /// word of the source either way (§2.2).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn maho_letter_names_head_only_a_bare_call() {
        for (body, expected) in [
            ("ma'o fy te'u pa", "f(1)"),
            ("pa ma'o fy te'u re", "1\\;\\text{ma'o}(f)\\;2"),
            ("ma'o pai te'u re", "\\text{ma'o}(π)(2)"),
            ("ma'o vei fy ve'o te'u pa", "\\text{ma'o}((f))(1)"),
        ] {
            let source = format!("li {body}");
            assert_eq!(render(&source), format!("li $`{expected}`$"), "{source}");
        }
        // li0 ma'o1 fy2 te'u3 pa4: the letter stands for the whole MAhO.
        assert_eq!(
            formula_outlines("li ma'o fy te'u pa"),
            ["call 1..5 (id f 1..4, num 1 4..5)"]
        );
    }

    /// Consecutive indices nest to the right, and each attachment fences its
    /// own base. An index argument stays as it was built (§2.1).
    /// The inline MathML of every formula of `source` in normal view.
    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn formula_mathml(source: &str) -> Vec<String> {
        project(source, acceptance_options())
            .runs
            .iter()
            .filter_map(|run| match run.as_data() {
                data!(MeksoRun::Formula { expression, .. }) => {
                    let mut output = Vec::new();
                    crate::mekso::write_inline_mathml(
                        expression,
                        crate::Indentation::compact(),
                        &mut output,
                    )
                    .expect("MathML");
                    crate::mekso::render::tests::assert_indented_mathml(expression);
                    Some(String::from_utf8(output).expect("MathML is UTF-8"))
                }
                data!(MeksoRun::Plain { .. }) => None,
            })
            .collect()
    }

    /// A compact frame consumes exactly the XI that the grammar attaches to
    /// its own base: those on the written BOI, then those after it. A
    /// modifier of any other token, including an XI on an operator or on an
    /// XI word, forces source order and keeps every written word (§2.1, §4).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_index_belongs_only_to_the_base_that_the_grammar_attaches_it_to() {
        #[invariant(true)]
        struct AttachmentRow {
            source: &'static str,
            normal: &'static str,
            normal_outlines: &'static [&'static str],
            mathml: &'static [&'static str],
            linear: &'static str,
            /// The show-elided Markdown and outlines, where the table names
            /// them.
            elided: Option<(&'static str, &'static [&'static str])>,
        }
        const MATH: &str = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"inline\">";
        let math = |body: &str| format!("{MATH}{body}</math>");
        for row in [
            // re0 boi1 xi2 ci3 prenu4. In show elided the supplied boi after
            // ci is word 4.
            AttachmentRow {
                source: "re boi xi ci prenu",
                normal: "$`2_{3}`$ prenu",
                normal_outlines: &["index 0..4 (num 2 0..1, num 3 3..4)"],
                mathml: &["<msub><mn>2</mn><mn>3</mn></msub>"],
                linear: "2₃ prenu",
                elided: Some((
                    "$`2`$ boi xi $`3`$ boi prenu ku vau",
                    &["num 2 0..1", "num 3 3..4"],
                )),
            },
            // re0 xi1 ci2 prenu3. In show elided the supplied boi after re
            // is word 1.
            AttachmentRow {
                source: "re xi ci prenu",
                normal: "$`2_{3}`$ prenu",
                normal_outlines: &["index 0..3 (num 2 0..1, num 3 2..3)"],
                mathml: &["<msub><mn>2</mn><mn>3</mn></msub>"],
                linear: "2₃ prenu",
                elided: Some((
                    "$`2`$ boi xi $`3`$ boi prenu ku vau",
                    &["num 2 0..1", "num 3 3..4"],
                )),
            },
            // mi0 viska1 re2 boi3 xi4 ci5 lo6 prenu7
            AttachmentRow {
                source: "mi viska re boi xi ci lo prenu",
                normal: "mi viska $`2_{3}`$ lo prenu",
                normal_outlines: &["index 2..6 (num 2 2..3, num 3 5..6)"],
                mathml: &["<msub><mn>2</mn><mn>3</mn></msub>"],
                linear: "mi viska 2₃ lo prenu",
                elided: None,
            },
            // re0 boi1 xi2 by3 boi4 prenu5
            AttachmentRow {
                source: "re boi xi by boi prenu",
                normal: "$`2_{b}`$ prenu",
                normal_outlines: &["index 0..5 (num 2 0..1, id b 3..5)"],
                mathml: &["<msub><mn>2</mn><mi>b</mi></msub>"],
                linear: "2_(𝑏) prenu",
                elided: None,
            },
            // re0 boi1 xi2 vei3 ci4 su'i5 vo6 ve'o7 prenu8
            AttachmentRow {
                source: "re boi xi vei ci su'i vo ve'o prenu",
                normal: "$`2_{(3+4)}`$ prenu",
                normal_outlines: &[
                    "index 0..8 (num 2 0..1, written-group 3..8 (chain 4..7 (num 3 4..5, num 4 6..7)))",
                ],
                mathml: &[
                    "<msub><mn>2</mn><mrow><mo>(</mo><mrow><mn>3</mn><mo>+</mo><mn>4</mn></mrow><mo>)</mo></mrow></msub>",
                ],
                linear: "2_(3 + 4) prenu",
                elided: None,
            },
            // re0 boi1 xi2 ci3 boi4 xi5 vo6 prenu7: the second XI is on the
            // BOI of ci, so ci owns it.
            AttachmentRow {
                source: "re boi xi ci boi xi vo prenu",
                normal: "$`2_{3_{4}}`$ prenu",
                normal_outlines: &["index 0..7 (num 2 0..1, index 3..7 (num 3 3..4, num 4 6..7))"],
                mathml: &["<msub><mn>2</mn><msub><mn>3</mn><mn>4</mn></msub></msub>"],
                linear: "2_(3₄) prenu",
                elided: None,
            },
            // li0 re1 boi2 xi3 xi4 ci5 boi6 mu7: the inner XI is on the
            // outer XI word, which no base owns.
            AttachmentRow {
                source: "li re boi xi xi ci boi mu",
                normal: "li $`2`$ boi xi xi $`3`$ boi $`5`$",
                normal_outlines: &["num 2 1..2", "num 3 5..6", "num 5 7..8"],
                mathml: &["<mn>2</mn>", "<mn>3</mn>", "<mn>5</mn>"],
                linear: "li 2 boi xi xi 3 boi 5",
                elided: None,
            },
            AttachmentRow {
                source: "li by boi xi xi ci boi mu",
                normal: "li $`b`$ boi xi xi $`3`$ boi $`5`$",
                normal_outlines: &["id b 1..2", "num 3 5..6", "num 5 7..8"],
                mathml: &["<mi>b</mi>", "<mn>3</mn>", "<mn>5</mn>"],
                linear: "li 𝑏 boi xi xi 3 boi 5",
                elided: None,
            },
            // li0 re1 boi2 xi3 ci4 boi5 xi6 mu7
            AttachmentRow {
                source: "li re boi xi ci boi xi mu",
                normal: "li $`2_{3_{5}}`$",
                normal_outlines: &["index 1..8 (num 2 1..2, index 4..8 (num 3 4..5, num 5 7..8))"],
                mathml: &["<msub><mn>2</mn><msub><mn>3</mn><mn>5</mn></msub></msub>"],
                linear: "li 2_(3₅)",
                elided: None,
            },
            // li0 pa1 boi2 su'i3 xi4 ci5 re6 boi7 pi'i8 vo9 boi10 .ui: the XI
            // is on the operator, and the indicator follows the last BOI.
            // Normal view equals show elided without the supplied ku'e,
            // lo'o and vau. The interval of su'i holds its XI, so su'i stays
            // a word. The bare pi'i becomes a symbol, because the chain has
            // one infix operation.
            AttachmentRow {
                source: "li pa boi su'i xi ci re boi pi'i vo boi .ui",
                normal: "li $`1`$ boi su'i xi $`32`$ boi $`\\times`$ $`4`$ boi .ui",
                normal_outlines: &["num 1 1..2", "num 32 5..7", "op × 8..9", "num 4 9..10"],
                mathml: &["<mn>1</mn>", "<mn>32</mn>", "<mo>×</mo>", "<mn>4</mn>"],
                linear: "li 1 boi su'i xi 32 boi × 4 boi .ui",
                elided: Some((
                    "li $`1`$ boi su'i xi $`32`$ boi $`\\times`$ $`4`$ boi .ui ku'e lo'o vau",
                    &["num 1 1..2", "num 32 5..7", "op × 8..9", "num 4 9..10"],
                )),
            },
            // re0 boi1 xi2 ci3 boi4 .ui prenu5
            AttachmentRow {
                source: "re boi xi ci boi .ui prenu",
                normal: "$`2`$ boi xi $`3`$ boi .ui prenu",
                normal_outlines: &["num 2 0..1", "num 3 3..4"],
                mathml: &["<mn>2</mn>", "<mn>3</mn>"],
                linear: "2 boi xi 3 boi .ui prenu",
                elided: None,
            },
            // re0 boi1 sei2 mi3 cusku4 se'u5 xi6 ci7 prenu8: the XI is on
            // se'u inside the SEI, so it does not index 2.
            AttachmentRow {
                source: "re boi sei mi cusku se'u xi ci prenu",
                normal: "$`2`$ boi sei mi cusku se'u xi $`3`$ prenu",
                normal_outlines: &["num 2 0..1", "num 3 7..8"],
                mathml: &["<mn>2</mn>", "<mn>3</mn>"],
                linear: "2 boi sei mi cusku se'u xi 3 prenu",
                elided: None,
            },
        ] {
            let source = row.source;
            assert_eq!(render(source), row.normal, "{source}");
            assert_eq!(formula_outlines(source), row.normal_outlines, "{source}");
            let mathml: Vec<String> = row.mathml.iter().map(|body| math(body)).collect();
            assert_eq!(formula_mathml(source), mathml, "{source}");
            assert_eq!(render_linear(source), row.linear, "{source}");
            if let Some((elided, outlines)) = row.elided {
                assert_eq!(render_with_elision(source), elided, "{source}");
                assert_eq!(elided_outlines(source), outlines, "{source}");
            }
            for show_elided in [false, true] {
                assert_eq!(
                    project_like_the_cli(source, show_elided),
                    Some(false),
                    "{source}"
                );
            }
        }
    }

    /// A candidate that fails without interleaving stops at that failure,
    /// so a later indicator still puts the whole expression in source order,
    /// and every written BOI stays. Without the indicator the operands keep
    /// their compact form. An XI on a closing marker or on an XI word keeps
    /// source order in the same way (§4).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interleaving_after_an_unsupported_reduction_keeps_source_order() {
        for (source, normal, linear) in [
            // The number of `pa roi` has no reduction inside the tense, and
            // the chain has one infix operation, so its operators become
            // symbols.
            (
                "li ci boi su'i joi pa roi ke pi'i ke'e re boi .ui",
                "li $`3`$ boi $`+`$ joi $`1`$ roi ke $`\\times`$ ke'e $`2`$ boi .ui",
                "li 3 boi + joi 1 roi ke × ke'e 2 boi .ui",
            ),
            (
                "li ci boi su'i joi pa roi ke pi'i ke'e re boi",
                "li $`3`$ $`+`$ joi $`1`$ roi ke $`\\times`$ ke'e $`2`$",
                "li 3 + joi 1 roi ke × ke'e 2",
            ),
            // The XI is on ve'o, and the chain of two operations keeps its
            // operator words.
            (
                "li vei re ve'o xi pa su'i ci boi .ui pi'i vo boi",
                "li vei $`2`$ ve'o xi $`1`$ su'i $`3`$ boi .ui pi'i $`4`$ boi",
                "li vei 2 ve'o xi 1 su'i 3 boi .ui pi'i 4 boi",
            ),
            (
                "li pa boi su'i vei re ve'o xi pa pi'i ci boi .ui",
                "li $`1`$ boi su'i vei $`2`$ ve'o xi $`1`$ pi'i $`3`$ boi .ui",
                "li 1 boi su'i vei 2 ve'o xi 1 pi'i 3 boi .ui",
            ),
            // The second XI is on the XI word of the first.
            (
                "li re boi xi ci boi xi xi pa boi mu",
                "li $`2`$ boi xi $`3`$ boi xi xi $`1`$ boi $`5`$",
                "li 2 boi xi 3 boi xi xi 1 boi 5",
            ),
        ] {
            assert_eq!(render(source), normal, "{source}");
            assert_eq!(render_linear(source), linear, "{source}");
            assert_eq!(project_like_the_cli(source, false), Some(false), "{source}");
        }
    }

    /// A strict first clause keeps its attachment decision when a later
    /// clause needs recovery (§4).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_text_keeps_the_attachment_rule() {
        let source = "re boi xi ci boi xi vo prenu .i li re su'i";
        assert_eq!(
            render_recovered(source, false),
            "$`2_{3_{4}}`$ prenu .i li $`2`$ su'i ‼‼"
        );
        assert_eq!(
            render_recovered(source, true),
            "$`2`$ boi xi $`3`$ boi xi $`4`$ boi prenu ku vau .i li $`2`$ boi lo'o su'i ‼‼ vau"
        );
        assert_eq!(project_like_the_cli(source, false), Some(true));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn xi_indices_fold_from_the_right() {
        for (body, expected) in [
            ("ci'i no boi xi pa", "(ℵ_{0})_{1}"),
            ("xy boi xi ci'i no boi xi re", "x_{(ℵ_{0})_{2}}"),
            ("xy boi xi by boi xi vo", "x_{b_{4}}"),
        ] {
            let source = format!("li {body}");
            assert_eq!(render(&source), format!("li $`{expected}`$"), "{source}");
        }
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compound_writers() {
        for (body, mathml, linear) in [
            ("je'o by. re", "ב\u{200e}2", "\u{200e}ב\u{200e}2"),
            (
                "je'o by. re .alef. bu",
                "ב\u{200e}2א",
                "\u{200e}ב\u{200e}2\u{200e}א\u{200e}",
            ),
            (
                "je'o by. gy. re lo'a xy.",
                "בג\u{200e}2x",
                "\u{200e}בג\u{200e}2x",
            ),
            (
                "tei je'o by. .ibu foi re",
                "בִ\u{200e}2",
                "\u{200e}בִ\u{200e}2",
            ),
        ] {
            let source = format!("li {body}");
            assert!(
                formula_mathml(&source)[0].contains(&format!("<mi>{mathml}</mi>")),
                "{source}"
            );
            assert_eq!(linear_formula(&source), linear);
        }

        let source = "li tei je'o by. gy. foi re";
        assert!(formula_mathml(source)[0].contains("<mtext>"));
        assert_eq!(linear_formula(source), "tei je'o by gy foi re");

        for (body, tex) in [
            ("je'o by. re", r"\mathrm{\text{ב}2}"),
            ("je'o by. re .alef. bu", r"\mathrm{\text{ב}2\text{א}}"),
            ("je'o by. gy. re lo'a xy.", r"\mathrm{\text{בג}2x}"),
            ("tei cy. .sedilas. bu .akut. bu foi", r"\text{ḉ}"),
            ("tei .ebu .sedilas. bu .brevis. bu foi", r"\text{ḝ}"),
            (
                "xy. tei cy. .sedilas. bu .akut. bu foi",
                r"\mathrm{x\text{ḉ}}",
            ),
            (
                "xy. tei .abu .ogonek. bu .akut. bu foi",
                r"\text{xy tei .a bu .ogonek. bu .akut. bu foi}",
            ),
            ("ty.bu", r"\text{þ}"),
            ("dy.bu", r"\text{ð}"),
            ("ru'o jy.", r"\text{ж}"),
            (".jivet. bu", r"\text{ж}"),
            ("je'o by.", r"\text{ב}"),
            (".bet. bu", r"\text{ב}"),
            ("tei xy. .makron. bu foi", r"\bar{x}"),
            ("tei .akut. bu .ebu foi", r"\acute{e}"),
            ("tei .abu .ebu foi", r"\text{æ}"),
            ("ga'e tei .abu .ebu foi", r"\text{Æ}"),
            ("tei sy. zy. foi", r"\text{ß}"),
            ("tei .vav. bu .curuk. bu foi", r"\text{וּ}"),
            ("tei .bet. bu .daGEC. bu foi", r"\text{בּ}"),
            ("tei .daseias. bu .alfas. bu foi", r"\text{ἁ}"),
            ("ma'o tau tei .ebu .akut. bu foi boi xy.", r"\acute{E}(x)"),
            ("tei xy. .makron. bu foi xi re", r"{\bar{x}}_{2}"),
            (
                "tei .ebu .akut.bu foi ty. tei .akut.bu .ebu foi",
                r"\mathrm{\acute{e}t\acute{e}}",
            ),
            ("tei .ibu .akut. bu foi", r"\acute{\imath}"),
            ("tei jy. .akut. bu foi", r"\acute{\jmath}"),
            ("je'o cy. ly. vy. my.", r"\mathrm{\text{שלומ}}"),
            ("tei xykycydy foi", r"\text{tei xy ky cy dy foi}"),
        ] {
            let source = format!("li {body}");
            let expected = format!("li $`{tex}`$");
            assert_eq!(render(&source), expected, "{source}");
            assert_eq!(render_recovered(&source, false), expected, "{source}");
        }
        for (source, expected) in [
            (
                "li xy. tei cy. .sedilas. bu .akut. bu foi",
                r"\text{xy tei cy .sedilas. bu .akut. bu foi}",
            ),
            ("li ru'o jy.", r"\text{ru'o jy}"),
            ("li ma'o ru'o jy. boi xy.", r"\text{ru'o jy}(x)"),
            ("li tei xy. .makron. bu foi xi re", r"{\bar{x}}_{2}"),
            ("li tei .ibu .akut. bu foi", r"\acute{\imath}"),
            ("li tei jy. .akut. bu foi", r"\acute{\jmath}"),
        ] {
            let document = project(source, acceptance_options());
            let mut output = Vec::new();
            for run in &document.runs {
                if let data!(MeksoRun::Formula { expression, .. }) = run.as_data() {
                    crate::mekso::write_tex_body_with_ascii(expression, true, &mut output).unwrap();
                }
            }
            assert_eq!(String::from_utf8(output).unwrap(), expected, "{source}");
        }
        assert_eq!(
            linear_formula("li je'o cy. ly. vy. my."),
            "\u{200e}שלומ\u{200e}"
        );
        assert_eq!(linear_formula("li tei xy. .makron. bu foi"), "x\u{304}");
    }

    #[requires(!body.is_empty() && !expected.is_empty())]
    #[ensures(true)]
    fn assert_name(body: &str, expected: &str) {
        let source = format!("li {body}");
        let document = project(&source, acceptance_options());
        let mut formulas = document.runs.iter().filter_map(|r| match r.as_data() {
            data!(MeksoRun::Formula { expression, .. }) => Some(expression),
            _ => None,
        });
        let expr = formulas.next().expect("formula");
        assert!(formulas.next().is_none(), "{source}");
        match expr.as_data() {
            data!(MeksoExpr::Identifier { name, .. }) => {
                assert_eq!(name.text(), expected, "{source}")
            }
            data!(MeksoExpr::Literal { parts, .. }) => {
                assert_eq!(parts.len(), 1, "{source}");
                assert_eq!(
                    render(&source),
                    format!("li $`\\text{{{}}}`$", parts[0]),
                    "{source}"
                );
            }
            _ => panic!("{source}: {expr:?}"),
        }
        let json = serde_json::to_string(&document).unwrap();
        assert_eq!(
            document,
            serde_json::from_str::<MeksoDocument>(&json).unwrap(),
            "{source}"
        );
        assert_eq!(
            render(&source),
            render_recovered(&source, false),
            "{source}"
        );
        let math = formula_mathml(&source);
        match expr.as_data() {
            data!(MeksoExpr::Identifier { .. }) => assert!(
                math[0].contains(&format!("<mi>{expected}</mi>")),
                "{source}: {math:?}"
            ),
            data!(MeksoExpr::Literal { .. }) => {
                assert!(math[0].contains("<mtext>"), "{source}: {math:?}")
            }
            _ => unreachable!(),
        }
    }

    // The spellings and glyphs come from the rows of CLL 17.17 and 17.18.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cyrillic_and_hebrew_tables() {
        for (shift, full, short, lower, upper) in [
            ("ru'o", ".az. bu", ".abu", "а", "А"),
            ("ru'o", ".buk. bu", "by.", "б", "Б"),
            ("ru'o", ".ved. bu", "vy.", "в", "В"),
            ("ru'o", ".glagol. bu", "gy.", "г", "Г"),
            ("ru'o", ".dobr. bu", "dy.", "д", "Д"),
            ("ru'o", ".iest. bu", ".ebu", "е", "Е"),
            ("ru'o", ".jivet. bu", "jy.", "ж", "Ж"),
            ("ru'o", ".zemlis. bu", "zy.", "з", "З"),
            ("ru'o", ".ijes. bu", ".ibu", "и", "И"),
            ("ru'o", ".itord. bu", ".itord. bu", "й", "Й"),
            ("ru'o", ".kak. bu", "ky.", "к", "К"),
            ("ru'o", ".liiud. bu", "ly.", "л", "Л"),
            ("ru'o", ".myslit. bu", "my.", "м", "М"),
            ("ru'o", ".nac. bu", "ny.", "н", "Н"),
            ("ru'o", ".on. bu", ".obu", "о", "О"),
            ("ru'o", ".pokois. bu", "py.", "п", "П"),
            ("ru'o", ".rtsis. bu", "ry.", "р", "Р"),
            ("ru'o", ".slov. bu", "sy.", "с", "С"),
            ("ru'o", ".tyverd. bu", "ty.", "т", "Т"),
            ("ru'o", ".uk. bu", ".ubu", "у", "У"),
            ("ru'o", ".frt. bu", "fy.", "ф", "Ф"),
            ("ru'o", ".xer. bu", "xy.", "х", "Х"),
            ("ru'o", ".tsis. bu", ".tsys. bu", "ц", "Ц"),
            ("ru'o", ".tcrv. bu", ".tcys. bu", "ч", "Ч"),
            ("ru'o", ".cas. bu", "cy.", "ш", "Ш"),
            ("ru'o", ".ctas. bu", ".ctcys. bu", "щ", "Щ"),
            ("ru'o", ".ier. bu", "jdari bu", "ъ", "Ъ"),
            ("ru'o", ".ierys. bu", ".ybu", "ы", "Ы"),
            ("ru'o", ".ierik. bu", "ranti bu", "ь", "Ь"),
            ("ru'o", ".ecarn. bu", ".ecarn. bu", "э", "Э"),
            ("ru'o", ".ius. bu", ".iubu", "ю", "Ю"),
            ("ru'o", ".ias. bu", ".iabu", "я", "Я"),
            ("je'o", ".alef. bu", ".alef. bu", "א", "א"),
            ("je'o", ".bet. bu", "by.", "ב", "ב"),
            ("je'o", ".gimel. bu", "gy.", "ג", "ג"),
            ("je'o", ".daled. bu", "dy.", "ד", "ד"),
            ("je'o", ".xex. bu", ".y'y.", "ה", "ה"),
            ("je'o", ".vav. bu", "vy.", "ו", "ו"),
            ("je'o", ".zaiin. bu", "zy.", "ז", "ז"),
            ("je'o", ".xet. bu", "xy. bu", "ח", "ח"),
            ("je'o", ".tet. bu", "ty. bu", "ט", "ט"),
            ("je'o", ".iud. bu", ".iud. bu", "י", "י"),
            ("je'o", ".kaf. bu", "ky.", "כ", "כ"),
            ("je'o", ".lamed. bu", "ly.", "ל", "ל"),
            ("je'o", ".mem. bu", "my.", "מ", "מ"),
            ("je'o", ".nun. bu", "ny.", "נ", "נ"),
            ("je'o", ".samex. bu", ".samex. bu", "ס", "ס"),
            ("je'o", ".aiin. bu", ".aiin. bu", "ע", "ע"),
            ("je'o", ".pex. bu", "py.", "פ", "פ"),
            ("je'o", ".tsadik. bu", ".tsadik. bu", "צ", "צ"),
            ("je'o", ".kuf. bu", "ky. bu", "ק", "ק"),
            ("je'o", ".rec. bu", "ry.", "ר", "ר"),
            ("je'o", ".cin. bu", "cy.", "ש", "ש"),
            ("je'o", ".taf. bu", "ty.", "ת", "ת"),
        ] {
            for (prefix, expected) in [("", lower), ("ga'e ", upper), ("tau ", upper)] {
                assert_name(&format!("{prefix}{full}"), expected);
                assert_name(&format!("{shift} {prefix}{short}"), expected);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marks_and_joins() {
        for (body, lower, upper) in [
            ("tei .vav. bu .daGEC. bu foi", "וּ", "וּ"),
            ("tei je'o vy. .daGEC. bu foi", "וּ", "וּ"),
            ("tei .vav. bu .xirik. bu foi", "וִ", "וִ"),
            ("tei je'o vy. .ibu foi", "וִ", "וִ"),
            ("tei .vav. bu .tseirex. bu foi", "וֵ", "וֵ"),
            ("tei je'o vy. .eibu foi", "וֵ", "וֵ"),
            ("tei .vav. bu .seGOL. bu foi", "וֶ", "וֶ"),
            ("tei je'o vy. .ebu foi", "וֶ", "וֶ"),
            ("tei .vav. bu .kubuts. bu foi", "וֻ", "וֻ"),
            ("tei je'o vy. .ubu foi", "וֻ", "וֻ"),
            ("tei .vav. bu .kamats. bu foi", "וָ", "וָ"),
            ("tei je'o vy. .abu foi", "וָ", "וָ"),
            ("tei .vav. bu .patax. bu foi", "וַ", "וַ"),
            ("tei je'o vy. .a'abu foi", "וַ", "וַ"),
            ("tei .vav. bu .cyVAS. bu foi", "וְ", "וְ"),
            ("tei je'o vy. .ybu foi", "וְ", "וְ"),
            ("tei .vav. bu .xolem. bu foi", "וֹ", "וֹ"),
            ("tei je'o vy. .obu foi", "וֹ", "וֹ"),
            ("tei .vav. bu .curuk. bu foi", "וּ", "וּ"),
            ("tei je'o vy. .u'ubu foi", "וּ", "וּ"),
            ("tei .daseias. bu .alfas. bu foi", "ἁ", "Ἁ"),
            ("tei ge'o .abu .y'y. foi", "ἁ", "Ἁ"),
            ("tei .psiles. bu .alfas. bu foi", "ἀ", "Ἀ"),
            ("tei ge'o .abu xutla bu foi", "ἀ", "Ἀ"),
            ("tei .abu .akut. bu foi", "á", "Á"),
            ("tei .abu .pritygal. bu foi", "á", "Á"),
            ("tei .abu .grav. bu foi", "à", "À"),
            ("tei .abu .zulgal. bu foi", "à", "À"),
            ("tei .abu .cirkumfleks. bu foi", "â", "Â"),
            ("tei .abu .midgal. bu foi", "â", "Â"),
            ("tei .abu .tildes. bu foi", "ã", "Ã"),
            ("tei .abu .makron. bu foi", "ā", "Ā"),
            ("tei .abu .brevis. bu foi", "ă", "Ă"),
            ("tei .abu .gapmoc. bu foi", "ȧ", "Ȧ"),
            ("tei .abu .relmoc. bu foi", "ä", "Ä"),
            ("tei .abu .gapyjin. bu foi", "å", "Å"),
            ("tei .abu .sedilas. bu foi", "a̧", "A̧"),
            ("tei .abu .re'akut. bu foi", "a̋", "A̋"),
            ("tei .abu .ogonek. bu foi", "ą", "Ą"),
            ("tei .abu .xatcek. bu foi", "ǎ", "Ǎ"),
            ("tei .abu .ebu foi", "æ", "Æ"),
            ("tei .ibu jy. foi", "ĳ", "Ĳ"),
            ("tei sy. zy. foi", "ß", "ẞ"),
            ("ty.bu", "þ", "Þ"),
            ("dy.bu", "ð", "Ð"),
        ] {
            assert_name(body, lower);
            assert_name(&format!("ga'e {body}"), upper);
            assert_name(&format!("ga'e tau {body}"), lower);
        }
        assert_name("tei fy. ibu foi", "ﬁ");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn alphabet_collisions_and_undefined_compounds() {
        for (body, expected) in [
            (".JIvet. bu", "ж"),
            (".Alef. bu", "א"),
            ("tei .ebu .Akut. bu foi", "é"),
            ("tei .bet. bu .XIrik. bu foi", "בִ"),
            ("tei .daSEias. bu .alfas. bu foi", "ἁ"),
            ("tei .abu .PRItygal. bu foi", "á"),
            (".LIiud. bu", "л"),
            ("je'o ty.bu ky.bu .y'y.", "טקה"),
            ("ge'o ty.bu ky.bu", "θχ"),
            ("ru'o .tsys. bu .tcys. bu .ctcys. bu", "цчщ"),
            ("je'o .alfas. bu .deltas. bu .az. bu", "αδа"),
            ("tei ly. ly. foi", "ll"),
            ("tei cy. .y'y.bu foi", "ch"),
            ("tei .abu .ebu foi .ibu", "æi"),
            ("tei .abu .ebu .ibu foi", "aei"),
            ("tei .abu .akut. bu .ogonek. bu foi", "ą\u{301}"),
            ("tei .bet. bu .xirik. bu .daGEC. bu foi", "בִּ"),
            ("tei .alfas. bu .psiles. bu foi", "ἀ"),
        ] {
            assert_name(body, expected);
        }
        for body in [
            "by. .jivEt. bu",
            "tei .ebu .akUt. bu foi",
            ".alEf. bu",
            ".epsIlon. bu",
            "tei .bet. bu .DAgec. bu foi",
            "tei .bet. bu .SEgol. bu foi",
            "tei .bet. bu .cyvas. bu foi",
            "je'o tei by. .ibu foi",
            "by. .akut. bu",
            "tei .bet. bu .dagec. bu foi",
            "tei .abu .ebu .akut. bu foi",
            "tei xy. .akut. bu .makron. bu foi",
            "tei .bet. bu .curuk. bu foi",
            "tei .curuk. bu foi",
            "tei .abu .xirik. bu foi",
            "tei .abu .psiles. bu foi",
            "tei .abu re foi",
            "tei ga'e .abu to'a .ebu foi",
            "ga'e tei fy. .ibu foi",
            "ga'e tei ly. ly. foi",
            "ga'e tei to'a xy. .akut. bu foi",
            "ru'o ty.bu",
            "ru'o ky.bu",
            "ru'o .y'y.",
            "ge'o .ybu",
            "je'o .ybu",
            ".tsys. bu",
            "jo'o by.",
            "zai by. cy.",
            "ce'a by. cy.",
            "lau by.",
            "se'e pa",
            "tau tau by.",
            "tau ga'e by.",
            "ru'o re by.",
            "je'o by. ru'o",
            "by. .abubu",
        ] {
            let source = format!("li {body}");
            let doc = project(&source, acceptance_options());
            let mut formulas = doc.runs.iter().filter_map(|r| match r.as_data() {
                data!(MeksoRun::Formula { expression, .. }) => Some(expression),
                _ => None,
            });
            assert!(
                matches!(
                    formulas.next().map(MeksoExpr::as_data),
                    Some(data!(MeksoExpr::Literal { .. }))
                ),
                "{source}: {}",
                render(&source)
            );
            assert!(formulas.next().is_none(), "{source}");
            assert_eq!(
                render(&source),
                render_recovered(&source, false),
                "{source}"
            );
        }
    }
}
