//! Lojban dialect formula model and parser.

use jbotci_process_table::ProcessTable;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use bityzba::{data, invariant, new, requires};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const DIALECT_SWAP_OPERATOR: &str = "\u{1f8d0}";

#[invariant(true)]
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[error("{message}")]
pub struct DialectError {
    message: String,
}

impl DialectError {
    #[requires(!message.is_empty(), "dialect errors must have a diagnostic message")]
    #[ensures(!ret.message.is_empty())]
    fn new(message: String) -> Self {
        Self { message }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn message(&self) -> &str {
        &self.message
    }
}

macro_rules! define_dialect_features {
    ($($variant:ident => $name:literal, $description:literal),+ $(,)?) => {
        #[invariant(true)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum DialectFeature {
            $(
                #[serde(rename = $name)]
                $variant,
            )+
        }

        impl DialectFeature {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            #[requires(true)]
            #[ensures(!ret.is_empty())]
            pub const fn all() -> &'static [Self] {
                Self::ALL
            }

            #[requires(true)]
            #[ensures(!ret.is_empty())]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }

            /// The CLI help paragraph for this feature.
            #[requires(true)]
            #[ensures(!ret.is_empty())]
            pub const fn description(self) -> &'static str {
                match self {
                    $(Self::$variant => $description),+
                }
            }

            #[requires(true)]
            #[ensures(!ret.is_empty())]
            pub fn atom_name(self) -> String {
                self.name().to_ascii_uppercase()
            }
        }
    };
}

define_dialect_features! {
    BeKeepsPlaceNumbers => "be-keeps-place-numbers",
        "Keep the place numbers after be or bei. In klama be ta be'o fe ti, fe gives a second destination. Without fe, ti skips the destination and gives the starting point.",
    Cbm => "cbm",
        "With cbm, a cmevla (name word) can serve as a relation word.",
    CaseInsensitive => "case-insensitive",
        "With case-insensitive, uppercase letters do not mark stress.",
    PermissiveLexer => "permissive-lexer",
        "With permissive-lexer, the lexer accepts non-Lojban words.",
    UnrestrictedFree => "unrestricted-free",
        "With unrestricted-free, free modifiers can follow more grammar constructs.",
    NaJoik => "na-joik",
        "With na-joik, NA before JOI forms one connective at every connective site, as in camxes-exp. For example, ko'a na joi ko'e broda joins ko'a and ko'e with na joi. Without it, that na is a separate NA term.",
    EkStatementConnective => "ek-statement-connective",
        "With ek-statement-connective, an A-family connector can join statements after I. For example, mi klama .i .e reads .e as a rightless statement connector. Without it, .i starts a paragraph item that contains an EK fragment.",
    MexQuantifier => "mex-quantifier",
        "With mex-quantifier, a mex without VEI can be a quantifier, as in camxes-exp. In ci su'i re prenu cu klama, ci su'i re is the quantifier. Without it, a quantifier is a number or a VEI mex. The feature also changes the reading of some texts that standard Lojban accepts.",
    LaheMex => "lahe-mex",
        "With lahe-mex, LAhE, NAhE BO and NAhE qualify a whole mex. For example, li lu'e pa su'i re lu'u lo'o puts pa su'i re inside lu'e. Without it, the qualifier takes one operand.",
    SplitNumberLerfu => "split-number-lerfu",
        "With split-number-lerfu, a number contains only PA words, and a lerfu string contains only lerfu words. For example, mi panzi be ny ci mei puts ny after BE and ci before MEI. Without it, ny ci is one mixed string.",
}

/// A copyable set with one slot for each declared feature.
/// Each boolean combination is valid. Enum variants select the slots.
#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DialectFeatureSet {
    enabled: [bool; DialectFeature::ALL.len()],
}

impl DialectFeatureSet {
    #[requires(true)]
    #[ensures(DialectFeature::all().iter().all(|feature| ret.contains(*feature) == features.contains(feature)))]
    pub fn from_features(features: &BTreeSet<DialectFeature>) -> Self {
        Self {
            enabled: std::array::from_fn(|index| features.contains(&DialectFeature::ALL[index])),
        }
    }

    #[requires(true)]
    #[ensures(ret == self.enabled[feature as usize])]
    pub fn contains(self, feature: DialectFeature) -> bool {
        self.enabled[feature as usize]
    }
}

/// A condition on one declared feature, with optional negation.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialectFeatureCondition {
    pub feature: DialectFeature,
    pub negated: bool,
}

impl DialectFeatureCondition {
    #[requires(true)]
    #[ensures(ret == (features.contains(self.feature) != self.negated))]
    pub fn enabled(self, features: DialectFeatureSet) -> bool {
        features.contains(self.feature) != self.negated
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn expected_name(self) -> String {
        let mut name = self.feature.atom_name();
        name.push_str(" feature");
        if self.negated {
            name.insert_str(0, "not ");
        }
        name
    }
}

impl fmt::Display for DialectFeature {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[invariant(::Swap => is_basic_dialect_word(left) && is_basic_dialect_word(right))]
#[invariant(::Expansion => is_basic_dialect_word(source) && !replacement.is_empty() && replacement.iter().all(|word| is_basic_dialect_word(word)))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum CmavoDialectEntry {
    Swap {
        left: String,
        right: String,
    },
    Expansion {
        source: String,
        replacement: Vec<String>,
    },
}

impl CmavoDialectEntry {
    #[requires(true)]
    #[ensures(ret.is_ok() == old(is_basic_dialect_word(&left) && is_basic_dialect_word(&right)))]
    #[expensive_ensures(ret.is_err() || ret.as_ref().ok().and_then(|entry| match entry.as_data() {
        data!(CmavoDialectEntry::Swap { left, right }) => Some((left.clone(), right.clone())),
        _ => None,
    }) == Some(old((left.clone(), right.clone()))))]
    pub fn swap(left: String, right: String) -> Result<Self, DialectError> {
        if !is_basic_dialect_word(&left) {
            return Err(DialectError::new(format!(
                "Invalid cmavo dialect word: {left}"
            )));
        }
        if !is_basic_dialect_word(&right) {
            return Err(DialectError::new(format!(
                "Invalid cmavo dialect word: {right}"
            )));
        }
        Ok(new!(CmavoDialectEntry::Swap { left, right }))
    }

    #[requires(true)]
    #[ensures(ret.is_ok() == old(is_basic_dialect_word(&source) && !replacement.is_empty() && replacement.iter().all(|word| is_basic_dialect_word(word))))]
    #[expensive_ensures(ret.is_err() || ret.as_ref().ok().and_then(|entry| match entry.as_data() {
        data!(CmavoDialectEntry::Expansion { source, replacement }) =>
            Some((source.clone(), replacement.clone())),
        _ => None,
    }) == Some(old((source.clone(), replacement.clone()))))]
    pub fn expansion(source: String, replacement: Vec<String>) -> Result<Self, DialectError> {
        if !is_basic_dialect_word(&source) {
            return Err(DialectError::new(format!(
                "Invalid cmavo dialect word: {source}"
            )));
        }
        if replacement.is_empty() {
            return Err(DialectError::new(
                "Cmavo dialect expansion replacement must not be empty.".to_owned(),
            ));
        }
        if let Some(word) = replacement.iter().find(|word| !is_basic_dialect_word(word)) {
            return Err(DialectError::new(format!(
                "Invalid cmavo dialect word: {word}"
            )));
        }
        Ok(new!(CmavoDialectEntry::Expansion {
            source,
            replacement,
        }))
    }
}

#[invariant(
    true,
    "entry validity is carried by CmavoDialectEntry, and every feature set is valid"
)]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct DialectDefinition {
    pub cmavo_entries: Vec<CmavoDialectEntry>,
    pub features: BTreeSet<DialectFeature>,
}

impl DialectDefinition {
    #[requires(true)]
    #[ensures(ret.cmavo_entries.len() == old(cmavo_entries.len()))]
    #[ensures(ret.features.len() == old(features.len()))]
    #[expensive_ensures(ret.cmavo_entries == old(cmavo_entries.clone()))]
    #[expensive_ensures(ret.features == old(features.clone()))]
    pub fn new(cmavo_entries: Vec<CmavoDialectEntry>, features: BTreeSet<DialectFeature>) -> Self {
        Self {
            cmavo_entries,
            features,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_baseline())]
    pub fn baseline() -> Self {
        Self::default()
    }

    #[requires(true)]
    #[ensures(ret == (self.cmavo_entries.is_empty() && self.features.is_empty()))]
    pub fn is_baseline(&self) -> bool {
        self.cmavo_entries.is_empty() && self.features.is_empty()
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinDialect {
    pub name: &'static str,
    pub definition: &'static str,
    pub dialect: DialectDefinition,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CustomDialect {
    pub name: String,
    pub definition: String,
    pub show_in_gentufa: bool,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct DialectSettings {
    pub custom_dialects: Vec<CustomDialect>,
    pub hidden_builtin_gentufa_dialects: BTreeSet<String>,
}

#[invariant(::Atom(_) => true)]
#[invariant(::Group(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum DialectFormulaComponent {
    Atom(String),
    Group(String),
}

#[invariant(::Cmavo(_) => true)]
#[invariant(::Feature(_, _) => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum DialectDefinitionEntry {
    Cmavo(CmavoDialectEntry),
    Feature(DialectFeatureToggle, DialectFeature),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialectFeatureToggle {
    Enable,
    Disable,
}

#[invariant(::Atom(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum DialectToken {
    OpenParen,
    CloseParen,
    Atom(String),
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialectTokenKind {
    OpenParen,
    CloseParen,
    Atom,
}

#[invariant(byte_start <= byte_end, "token byte range must be ordered")]
#[invariant(
    matches!(kind, DialectTokenKind::Atom) == !text.is_empty(),
    "only atom tokens carry text"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ScannedDialectToken {
    kind: DialectTokenKind,
    text: String,
    byte_start: usize,
    byte_end: usize,
}

#[requires(true)]
#[ensures(true)]
pub fn parse_dialect_definition(source: &str) -> Result<DialectDefinition, DialectError> {
    parse_dialect_definition_with_reference_resolver(source, &lookup_builtin_dialect_reference)
}

#[requires(true)]
#[ensures(true)]
pub fn builtin_dialects() -> &'static [BuiltinDialect] {
    &BUILTIN_DIALECTS
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn builtin_dialect_names() -> Vec<&'static str> {
    builtin_dialects()
        .iter()
        .map(|dialect| dialect.name)
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub fn find_builtin_dialect(requested_name: &str) -> Option<&'static BuiltinDialect> {
    BUILTIN_DIALECT_BY_NAME.get(requested_name).copied()
}

#[requires(true)]
#[ensures(true)]
pub fn parse_dialect_definition_with_custom_dialects(
    custom_dialects: &[CustomDialect],
    source: &str,
) -> Result<DialectDefinition, DialectError> {
    parse_dialect_definition_with_reference_resolver(source, &|reference| {
        lookup_custom_or_builtin_dialect_reference(custom_dialects, reference, &[])
    })
}

#[requires(true)]
#[ensures(true)]
pub fn parse_dialect_selection_formula(
    settings: &DialectSettings,
    source: &str,
) -> Result<DialectDefinition, DialectError> {
    let trimmed = source.trim();
    if trimmed.starts_with('(') {
        parse_dialect_definition_with_custom_dialects(&settings.custom_dialects, trimmed)
    } else {
        parse_dialect_definition_with_custom_dialects(
            &settings.custom_dialects,
            &format!("({trimmed})"),
        )
    }
}

#[requires(true)]
#[ensures(match &ret {
    Ok(name) => !name.is_empty() && *name == proposed.trim(),
    Err(error) => !error.message().is_empty(),
})]
#[expensive_ensures(match &ret {
    Ok(name) => {
        is_reference_atom(name)
            && !is_builtin_dialect_reference(name)
            && !existing.iter().enumerate().any(|(index, row)| {
                exclude_index != Some(index) && row.name.trim() == *name
            })
    }
    Err(_) => true,
})]
pub fn custom_dialect_name<'a>(
    existing: &[CustomDialect],
    exclude_index: Option<usize>,
    proposed: &'a str,
) -> Result<&'a str, DialectError> {
    let trimmed = proposed.trim();
    if trimmed.is_empty() {
        return Err(DialectError::new("Dialect name is required.".to_owned()));
    }
    // Shape is decided from the scanner, before a leading + or - can be read
    // as a feature toggle. Both failures share one message.
    if !is_reference_atom(trimmed) {
        return Err(DialectError::new(
            "Use one name without spaces or parentheses. Do not start with + or -.".to_owned(),
        ));
    }
    if is_builtin_dialect_reference(trimmed) {
        return Err(DialectError::new(
            "Builtin dialect names are read-only.".to_owned(),
        ));
    }
    if existing
        .iter()
        .enumerate()
        .any(|(index, row)| exclude_index != Some(index) && row.name.trim() == trimmed)
    {
        return Err(DialectError::new(
            "Dialect names must be unique.".to_owned(),
        ));
    }
    Ok(trimmed)
}

/// `index` is the stored row. The check uses that row, not a cloned copy.
#[requires(index < existing.len())]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.message().is_empty()))]
pub fn custom_dialect_is_valid(
    existing: &[CustomDialect],
    index: usize,
) -> Result<(), DialectError> {
    let row = &existing[index];
    custom_dialect_name(existing, Some(index), &row.name)?;
    parse_dialect_definition_with_custom_dialects(existing, &row.definition).map(|_| ())
}

#[requires(true)]
#[ensures(true)]
pub fn dialect_name_shows_in_gentufa_picker(dialect_name: &str) -> bool {
    !dialect_name.trim().contains('/')
}

#[requires(true)]
#[ensures(true)]
pub fn dialect_formula_top_level_references(formula_text: &str) -> Vec<String> {
    dialect_formula_components(formula_text)
        .into_iter()
        .filter_map(|component| match component {
            DialectFormulaComponent::Atom(atom)
                if !atom.is_empty() && !atom.starts_with('+') && !atom.starts_with('-') =>
            {
                Some(atom)
            }
            _ => None,
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub fn add_dialect_formula_reference(dialect_name: &str, formula_text: &str) -> String {
    let clean_name = dialect_name.trim();
    if clean_name.is_empty()
        || dialect_formula_top_level_references(formula_text)
            .iter()
            .any(|reference| reference == clean_name)
    {
        return normalize_formula_text(formula_text);
    }
    let mut components = dialect_formula_components(formula_text);
    components.push(DialectFormulaComponent::Atom(clean_name.to_owned()));
    render_dialect_formula_components(&components)
}

#[requires(true)]
#[ensures(true)]
pub fn remove_dialect_formula_reference(dialect_name: &str, formula_text: &str) -> String {
    let clean_name = dialect_name.trim();
    let components = dialect_formula_components(formula_text)
        .into_iter()
        .filter(|component| {
            !matches!(component, DialectFormulaComponent::Atom(atom) if atom == clean_name)
        })
        .collect::<Vec<_>>();
    render_dialect_formula_components(&components)
}

#[requires(true)]
#[ensures(true)]
pub fn replace_dialect_formula_reference(
    previous_name: &str,
    next_name: &str,
    formula_text: &str,
) -> String {
    let clean_previous = previous_name.trim();
    let clean_next = next_name.trim();
    if clean_previous.is_empty() {
        return normalize_formula_text(formula_text);
    }
    if clean_next.is_empty() {
        return remove_dialect_formula_reference(clean_previous, formula_text);
    }
    let components = dialect_formula_components(formula_text)
        .into_iter()
        .map(|component| match component {
            DialectFormulaComponent::Atom(atom) if atom == clean_previous => {
                DialectFormulaComponent::Atom(clean_next.to_owned())
            }
            other => other,
        })
        .collect::<Vec<_>>();
    render_dialect_formula_components(&components)
}

#[requires(index < rows.len())]
#[ensures(match &ret {
    Ok(true) => !rows[index].name.is_empty() && rows[index].name.trim() == rows[index].name,
    Ok(false) => rows[index].name == old(rows[index].name.clone()),
    Err(error) => !error.message().is_empty(),
})]
#[expensive_ensures({
    let before = old(rows.to_vec());
    match &ret {
        Err(_) | Ok(false) => rows == before.as_slice(),
        Ok(true) => {
            let old_name = before[index].name.trim();
            let new_name = rows[index].name.as_str();
            let rewrite = reference_atom_owns_row(&before, index);
            new_name != old_name
                && rows.len() == before.len()
                && rows
                    .iter()
                    .zip(before.iter())
                    .enumerate()
                    .all(|(row_index, (after, prior))| {
                        after.show_in_gentufa == prior.show_in_gentufa
                            && (row_index == index || after.name == prior.name)
                            && after.definition
                                == if rewrite {
                                    splice_depth_one_reference(&prior.definition, old_name, new_name)
                                } else {
                                    prior.definition.clone()
                                }
                    })
        }
    }
})]
pub fn rename_custom_dialect(
    rows: &mut [CustomDialect],
    index: usize,
    proposed: &str,
) -> Result<bool, DialectError> {
    let trimmed = custom_dialect_name(rows, Some(index), proposed)?;
    if rows[index].name.trim() == trimmed {
        return Ok(false);
    }
    let old_name = rows[index].name.trim().to_owned();
    let rewrite = reference_atom_owns_row(rows, index);
    let new_name = trimmed.to_owned();
    if rewrite {
        for row in rows.iter_mut() {
            row.definition = splice_depth_one_reference(&row.definition, &old_name, &new_name);
        }
    }
    rows[index].name = new_name;
    Ok(true)
}

#[requires(true)]
#[ensures(true)]
pub fn dialect_definition_to_text(definition: &DialectDefinition) -> String {
    render_dialect_definition_entries(&dialect_definition_entries(definition))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.message().is_empty()))]
fn lookup_custom_or_builtin_dialect_reference(
    custom_dialects: &[CustomDialect],
    reference_name: &str,
    stack: &[String],
) -> Result<DialectDefinition, DialectError> {
    if let Some(dialect) = find_builtin_dialect(reference_name) {
        return Ok(dialect.dialect.clone());
    }

    if stack.iter().any(|name| name == reference_name) {
        let mut cycle = stack.iter().rev().cloned().collect::<Vec<_>>();
        cycle.push(reference_name.to_owned());
        return Err(DialectError::new(format!(
            "Dialect reference cycle: {}",
            cycle.join(" -> ")
        )));
    }

    let Some(custom) = custom_dialects
        .iter()
        .find(|custom| custom.name.trim() == reference_name)
    else {
        return Err(DialectError::new(format!(
            "Unknown dialect reference: {reference_name}"
        )));
    };
    let mut next_stack = stack.to_vec();
    next_stack.push(reference_name.to_owned());
    parse_dialect_definition_with_reference_resolver(&custom.definition, &|reference| {
        lookup_custom_or_builtin_dialect_reference(custom_dialects, reference, &next_stack)
    })
}

#[requires(true)]
#[ensures(true)]
fn is_builtin_dialect_reference(reference_name: &str) -> bool {
    find_builtin_dialect(reference_name).is_some()
}

#[requires(true)]
#[ensures(true)]
fn normalize_formula_text(formula_text: &str) -> String {
    render_dialect_formula_components(&dialect_formula_components(formula_text))
}

#[requires(true)]
#[ensures(true)]
fn dialect_formula_components(formula_text: &str) -> Vec<DialectFormulaComponent> {
    parse_formula_components(strip_outer_dialect_formula_parens(formula_text.trim()))
}

#[requires(true)]
#[ensures(true)]
fn strip_outer_dialect_formula_parens(formula_text: &str) -> &str {
    formula_text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(formula_text)
}

#[requires(true)]
#[ensures(true)]
fn parse_formula_components(raw_text: &str) -> Vec<DialectFormulaComponent> {
    let tokens = scan_dialect_tokens(raw_text);
    let mut components = Vec::new();
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        match token.kind {
            DialectTokenKind::OpenParen => {
                let (group_text, after_group) =
                    collect_parenthesized_formula_group(raw_text, &tokens, index);
                components.push(DialectFormulaComponent::Group(group_text));
                index = after_group;
            }
            DialectTokenKind::CloseParen => {
                index += 1;
            }
            DialectTokenKind::Atom => {
                components.push(DialectFormulaComponent::Atom(token.text.trim().to_owned()));
                index += 1;
            }
        }
    }
    components
}

#[requires(start < tokens.len())]
#[requires(matches!(tokens[start].kind, DialectTokenKind::OpenParen))]
#[ensures(ret.1 > start)]
fn collect_parenthesized_formula_group(
    source: &str,
    tokens: &[ScannedDialectToken],
    start: usize,
) -> (String, usize) {
    let mut depth = 0usize;
    let mut index = start;
    while let Some(token) = tokens.get(index) {
        match token.kind {
            DialectTokenKind::OpenParen => {
                depth += 1;
            }
            DialectTokenKind::CloseParen => {
                depth = depth.saturating_sub(1);
                index += 1;
                if depth == 0 {
                    return (
                        source[start_byte(tokens, start)..token.byte_end].to_owned(),
                        index,
                    );
                }
                continue;
            }
            DialectTokenKind::Atom => {}
        }
        index += 1;
    }
    (
        source[start_byte(tokens, start)..end_byte(tokens, index)].to_owned(),
        index,
    )
}

#[requires(true)]
#[ensures(true)]
fn render_dialect_formula_components(components: &[DialectFormulaComponent]) -> String {
    let rendered = components
        .iter()
        .filter_map(|component| {
            let text = match component {
                DialectFormulaComponent::Atom(atom) | DialectFormulaComponent::Group(atom) => atom,
            };
            (!text.is_empty()).then(|| text.clone())
        })
        .collect::<Vec<_>>();
    if rendered.is_empty() {
        String::new()
    } else {
        format!("({})", rendered.join(" "))
    }
}

#[requires(true)]
#[ensures(true)]
fn render_dialect_definition_entries(entries: &[DialectDefinitionEntry]) -> String {
    let rendered = entries
        .iter()
        .map(render_dialect_definition_entry)
        .collect::<Vec<_>>();
    format!("({})", rendered.join(" "))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn render_dialect_definition_entry(entry: &DialectDefinitionEntry) -> String {
    match entry {
        DialectDefinitionEntry::Feature(DialectFeatureToggle::Enable, feature) => {
            format!("+{}", feature.atom_name())
        }
        DialectDefinitionEntry::Feature(DialectFeatureToggle::Disable, feature) => {
            format!("-{}", feature.atom_name())
        }
        DialectDefinitionEntry::Cmavo(cmavo_entry) => match cmavo_entry.as_data() {
            data!(CmavoDialectEntry::Swap { left, right }) => {
                format!(
                    "({} {DIALECT_SWAP_OPERATOR} {})",
                    definition_cmavo_word(left),
                    definition_cmavo_word(right)
                )
            }
            data!(CmavoDialectEntry::Expansion {
                source,
                replacement,
            }) => {
                format!(
                    "({} ↦ {})",
                    definition_cmavo_word(source),
                    replacement
                        .iter()
                        .map(|word| definition_cmavo_word(word))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            }
        },
    }
}

#[requires(true)]
#[ensures(true)]
fn definition_cmavo_word(word: &str) -> String {
    word.to_owned()
}

#[requires(!source.is_empty(), "builtin dialect definitions must not be empty")]
#[ensures(true)]
fn parse_builtin_dialect(name: &str, source: &str) -> DialectDefinition {
    parse_dialect_definition_with_reference_resolver(source, &|reference| {
        lookup_builtin_dialect_reference_in_stack(reference, &[name])
    })
    .unwrap_or_else(|error| {
        panic!(
            "invalid builtin dialect `{name}` definition `{source}`: {}",
            error.message()
        )
    })
}

#[requires(true)]
#[ensures(true)]
fn parse_dialect_definition_with_reference_resolver(
    source: &str,
    reference_resolver: &dyn Fn(&str) -> Result<DialectDefinition, DialectError>,
) -> Result<DialectDefinition, DialectError> {
    let tokens = tokenize(source);
    // An empty list, or a reference that expands to nothing, can leave later
    // tokens. The check below reports those tokens.
    let (entries, rest) = match tokens.first() {
        Some(DialectToken::OpenParen) => {
            parse_entries(reference_resolver, Vec::new(), &tokens[1..])?
        }
        None => return Err(DialectError::new("Expected a dialect list.".to_owned())),
        Some(token) => {
            return Err(DialectError::new(format!(
                "Expected `(` to start dialect definition, found: {}",
                token.text()
            )));
        }
    };
    if let Some(token) = rest.first() {
        return Err(DialectError::new(format!(
            "Unexpected token after dialect definition: {}",
            token.text()
        )));
    }
    Ok(definition_from_entries(entries))
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|(_, rest)| rest.len() <= tokens.len()))]
fn parse_entries<'a>(
    reference_resolver: &dyn Fn(&str) -> Result<DialectDefinition, DialectError>,
    mut acc: Vec<DialectDefinitionEntry>,
    mut tokens: &'a [DialectToken],
) -> Result<(Vec<DialectDefinitionEntry>, &'a [DialectToken]), DialectError> {
    loop {
        match tokens.first() {
            Some(DialectToken::CloseParen) => return Ok((acc, &tokens[1..])),
            None => return Err(DialectError::new("Unclosed dialect list.".to_owned())),
            Some(_) => {
                let (entry, rest) = parse_entry(reference_resolver, tokens)?;
                acc.extend(entry);
                tokens = rest;
            }
        }
    }
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|(_, rest)| rest.len() < tokens.len()))]
fn parse_entry<'a>(
    reference_resolver: &dyn Fn(&str) -> Result<DialectDefinition, DialectError>,
    tokens: &'a [DialectToken],
) -> Result<(Vec<DialectDefinitionEntry>, &'a [DialectToken]), DialectError> {
    match tokens {
        [DialectToken::Atom(atom_text), rest @ ..] => {
            if let Some((toggle, feature)) = parse_feature_toggle_atom(atom_text)? {
                return Ok((vec![DialectDefinitionEntry::Feature(toggle, feature)], rest));
            }
            if atom_text.is_empty() {
                return Err(DialectError::new(
                    "Dialect reference names cannot be empty.".to_owned(),
                ));
            }
            let referenced_definition = reference_resolver(atom_text)?;
            Ok((dialect_definition_entries(&referenced_definition), rest))
        }
        [
            DialectToken::OpenParen,
            DialectToken::Atom(lhs),
            DialectToken::Atom(op),
            rest @ ..,
        ] if is_swap_operator(op) => match rest {
            [
                DialectToken::Atom(rhs),
                DialectToken::CloseParen,
                after_entry @ ..,
            ] => Ok((
                vec![DialectDefinitionEntry::Cmavo(new!(
                    CmavoDialectEntry::Swap {
                        left: normalize_dialect_word(lhs)?,
                        right: normalize_dialect_word(rhs)?,
                    }
                ))],
                after_entry,
            )),
            _ => Err(DialectError::new(
                "Swap entries must have exactly one word on each side.".to_owned(),
            )),
        },
        [
            DialectToken::OpenParen,
            DialectToken::Atom(lhs),
            DialectToken::Atom(op),
            rest @ ..,
        ] if is_expansion_operator(op) => {
            let (rhs_words, after_words) = collect_entry_words(rest);
            match after_words {
                [DialectToken::CloseParen, after_entry @ ..] => {
                    if rhs_words.is_empty() {
                        return Err(DialectError::new(
                            "Expansion entries require at least one replacement word.".to_owned(),
                        ));
                    }
                    Ok((
                        vec![DialectDefinitionEntry::Cmavo(new!(
                            CmavoDialectEntry::Expansion {
                                source: normalize_dialect_word(lhs)?,
                                replacement: rhs_words
                                    .iter()
                                    .map(|word| normalize_dialect_word(word))
                                    .collect::<Result<_, _>>()?,
                            }
                        ))],
                        after_entry,
                    ))
                }
                [] => Err(DialectError::new("Unclosed expansion entry.".to_owned())),
                [token, ..] => Err(DialectError::new(format!(
                    "Unexpected token in expansion entry: {}",
                    token.text()
                ))),
            }
        }
        [
            DialectToken::OpenParen,
            DialectToken::Atom(_),
            DialectToken::Atom(op),
            ..,
        ] => Err(DialectError::new(format!("Unknown dialect operator: {op}"))),
        [
            DialectToken::OpenParen,
            DialectToken::Atom(lhs),
            DialectToken::CloseParen,
            ..,
        ] => Err(DialectError::new(format!(
            "Dialect entry for `{lhs}` is missing an operator."
        ))),
        [DialectToken::OpenParen, DialectToken::CloseParen, ..] => Err(DialectError::new(
            "Dialect entries cannot be empty.".to_owned(),
        )),
        [DialectToken::OpenParen] => Err(DialectError::new("Unclosed dialect entry.".to_owned())),
        [DialectToken::OpenParen, token, ..] => Err(DialectError::new(format!(
            "Dialect entry must start with a word, found: {}",
            token.text()
        ))),
        [token, ..] => Err(DialectError::new(format!(
            "Expected dialect entry, found: {}",
            token.text()
        ))),
        [] => Err(DialectError::new("Expected dialect entry.".to_owned())),
    }
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|value| value.is_none_or(|(_, feature)| DialectFeature::all().contains(&feature))))]
fn parse_feature_toggle_atom(
    atom_text: &str,
) -> Result<Option<(DialectFeatureToggle, DialectFeature)>, DialectError> {
    match atom_text.chars().next() {
        Some('+') => Ok(Some((
            DialectFeatureToggle::Enable,
            parse_dialect_feature(&atom_text[1..])?,
        ))),
        Some('-') => Ok(Some((
            DialectFeatureToggle::Disable,
            parse_dialect_feature(&atom_text[1..])?,
        ))),
        _ => Ok(None),
    }
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|feature| DialectFeature::all().contains(feature)))]
fn parse_dialect_feature(raw_feature: &str) -> Result<DialectFeature, DialectError> {
    if raw_feature.is_empty() {
        return Err(DialectError::new(
            "Expected a feature name after + or -.".to_owned(),
        ));
    }
    let requested_name = ascii_dialect_atom_key(raw_feature, "Dialect feature")?;
    DialectFeature::all()
        .iter()
        .copied()
        .find(|feature| feature.atom_name() == requested_name)
        .ok_or_else(|| DialectError::new(format!("Unknown dialect feature: {requested_name}")))
}

#[requires(true)]
#[ensures(ret.1.len() <= tokens.len())]
fn collect_entry_words(tokens: &[DialectToken]) -> (Vec<String>, &[DialectToken]) {
    let mut words = Vec::new();
    let mut index = 0;
    while let Some(DialectToken::Atom(word)) = tokens.get(index) {
        words.push(word.clone());
        index += 1;
    }
    (words, &tokens[index..])
}

#[requires(true)]
#[ensures(ret.len() == definition.features.len() + definition.cmavo_entries.len())]
fn dialect_definition_entries(definition: &DialectDefinition) -> Vec<DialectDefinitionEntry> {
    definition
        .features
        .iter()
        .copied()
        .map(|feature| DialectDefinitionEntry::Feature(DialectFeatureToggle::Enable, feature))
        .chain(
            definition
                .cmavo_entries
                .iter()
                .cloned()
                .map(DialectDefinitionEntry::Cmavo),
        )
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn definition_from_entries(entries: Vec<DialectDefinitionEntry>) -> DialectDefinition {
    let mut cmavo_entries = Vec::new();
    let mut features = BTreeSet::new();
    for entry in entries {
        match entry {
            DialectDefinitionEntry::Cmavo(cmavo_entry) => {
                cmavo_entries.push(cmavo_entry);
            }
            DialectDefinitionEntry::Feature(DialectFeatureToggle::Enable, feature) => {
                features.insert(feature);
            }
            DialectDefinitionEntry::Feature(DialectFeatureToggle::Disable, feature) => {
                features.remove(&feature);
            }
        }
    }
    DialectDefinition {
        cmavo_entries,
        features,
    }
}

#[requires(true)]
#[ensures(true)]
fn lookup_builtin_dialect_reference(
    reference_name: &str,
) -> Result<DialectDefinition, DialectError> {
    find_builtin_dialect(reference_name)
        .map(|builtin| builtin.dialect.clone())
        .ok_or_else(|| DialectError::new(format!("Unknown dialect reference: {reference_name}")))
}

#[requires(true)]
#[ensures(true)]
fn lookup_builtin_dialect_reference_in_stack(
    reference_name: &str,
    stack: &[&str],
) -> Result<DialectDefinition, DialectError> {
    if stack.contains(&reference_name) {
        let mut cycle: Vec<&str> = stack.iter().rev().copied().collect();
        cycle.push(reference_name);
        return Err(DialectError::new(format!(
            "Builtin dialect reference cycle: {}",
            cycle.join(" -> ")
        )));
    }
    let sources = builtin_dialect_source_map();
    let Some(source) = sources.get(reference_name) else {
        return Err(DialectError::new(format!(
            "Unknown dialect reference: {reference_name}"
        )));
    };
    let mut next_stack = stack.to_vec();
    next_stack.push(reference_name);
    parse_dialect_definition_with_reference_resolver(source, &|reference| {
        lookup_builtin_dialect_reference_in_stack(reference, &next_stack)
    })
}

static BUILTIN_DIALECTS: ProcessTable<Vec<BuiltinDialect>> = ProcessTable::new(|| {
    builtin_dialect_sources()
        .into_iter()
        .map(|(name, definition)| BuiltinDialect {
            name,
            definition,
            dialect: parse_builtin_dialect(name, definition),
        })
        .collect()
});

static BUILTIN_DIALECT_BY_NAME: ProcessTable<BTreeMap<&'static str, &'static BuiltinDialect>> =
    ProcessTable::new(|| {
        BUILTIN_DIALECTS
            .iter()
            .map(|dialect| (dialect.name, dialect))
            .collect()
    });

#[requires(true)]
#[ensures(!ret.is_empty())]
fn builtin_dialect_sources() -> Vec<(&'static str, &'static str)> {
    vec![
        ("cbm", "(+CBM)"),
        ("be-keeps-place-numbers", "(+BE-KEEPS-PLACE-NUMBERS)"),
        ("case-insensitive", "(+CASE-INSENSITIVE)"),
        ("jboponei", "((po ↦ lo su'u) (nei ↦ kei))"),
        (
            "ce-ki-tau",
            "((ce'u 🣐 ce) (ke'a 🣐 ki) (tu'a 🣐 tau) (su'o 🣐 su))",
        ),
        ("ce-ki-tau-jau", "(ce-ki-tau (jo'u 🣐 jau))"),
        ("ce-ki-tau-joi", "(ce-ki-tau (jo'u 🣐 joi))"),
        ("ce-ki-tau-jei", "(ce-ki-tau (jo'u 🣐 jei))"),
    ]
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn builtin_dialect_source_map() -> BTreeMap<&'static str, &'static str> {
    builtin_dialect_sources().into_iter().collect()
}

#[requires(true)]
#[ensures(!ret.is_empty() || source.trim().is_empty())]
fn tokenize(source: &str) -> Vec<DialectToken> {
    scan_dialect_tokens(source)
        .into_iter()
        .map(|token| {
            let data = token.into_data();
            match data.kind {
                DialectTokenKind::OpenParen => DialectToken::OpenParen,
                DialectTokenKind::CloseParen => DialectToken::CloseParen,
                DialectTokenKind::Atom => DialectToken::Atom(data.text),
            }
        })
        .collect()
}

#[requires(true)]
#[ensures(!ret.is_empty() || source.trim().is_empty())]
fn scan_dialect_tokens(source: &str) -> Vec<ScannedDialectToken> {
    let mut tokens = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((byte_start, value)) = chars.next() {
        if value.is_whitespace() {
            continue;
        }
        let byte_end = byte_start + value.len_utf8();
        match value {
            '(' => {
                tokens.push(new!(ScannedDialectToken {
                    kind: DialectTokenKind::OpenParen,
                    text: String::new(),
                    byte_start,
                    byte_end,
                }));
            }
            ')' => {
                tokens.push(new!(ScannedDialectToken {
                    kind: DialectTokenKind::CloseParen,
                    text: String::new(),
                    byte_start,
                    byte_end,
                }));
            }
            _ => {
                let mut atom_end = byte_end;
                while let Some((next_start, next_value)) = chars.peek().copied() {
                    if is_atom_boundary(next_value) {
                        break;
                    }
                    chars.next();
                    atom_end = next_start + next_value.len_utf8();
                }
                tokens.push(new!(ScannedDialectToken {
                    kind: DialectTokenKind::Atom,
                    text: source[byte_start..atom_end].to_owned(),
                    byte_start,
                    byte_end: atom_end,
                }));
            }
        }
    }
    tokens
}

#[requires(start < tokens.len())]
#[ensures(ret <= tokens[start].byte_end)]
fn start_byte(tokens: &[ScannedDialectToken], start: usize) -> usize {
    tokens[start].byte_start
}

#[requires(index <= tokens.len())]
#[ensures(ret <= tokens.last().map_or(0, |token| token.byte_end))]
fn end_byte(tokens: &[ScannedDialectToken], index: usize) -> usize {
    tokens.get(index).map_or_else(
        || tokens.last().map_or(0, |token| token.byte_end),
        |token| token.byte_start,
    )
}

#[requires(true)]
#[ensures(true)]
fn is_atom_boundary(value: char) -> bool {
    value.is_whitespace() || matches!(value, '(' | ')')
}

#[requires(true)]
#[ensures(ret -> !trimmed.is_empty())]
fn is_complete_scanner_atom(trimmed: &str) -> bool {
    let tokens = scan_dialect_tokens(trimmed);
    let [token] = tokens.as_slice() else {
        return false;
    };
    matches!(token.kind, DialectTokenKind::Atom)
        && token.byte_start == 0
        && token.byte_end == trimmed.len()
}

#[requires(true)]
#[ensures(ret -> !trimmed.is_empty() && !trimmed.starts_with('+') && !trimmed.starts_with('-'))]
#[expensive_ensures(ret -> is_complete_scanner_atom(trimmed))]
fn is_reference_atom(trimmed: &str) -> bool {
    is_complete_scanner_atom(trimmed) && !trimmed.starts_with('+') && !trimmed.starts_with('-')
}

#[requires(index < rows.len())]
#[ensures(ret -> {
    let name = rows[index].name.trim();
    !name.is_empty() && !name.starts_with('+') && !name.starts_with('-')
})]
#[expensive_ensures(ret -> {
    let name = rows[index].name.trim();
    is_reference_atom(name)
        && !is_builtin_dialect_reference(name)
        && rows.iter().position(|row| row.name.trim() == name) == Some(index)
})]
fn reference_atom_owns_row(rows: &[CustomDialect], index: usize) -> bool {
    let name = rows[index].name.trim();
    is_reference_atom(name)
        && !is_builtin_dialect_reference(name)
        && rows.iter().position(|row| row.name.trim() == name) == Some(index)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|spans| {
    spans.windows(2).all(|pair| pair[0].1 <= pair[1].0)
        && spans.iter().all(|(start, end)| *start <= *end && *end <= source.len())
}))]
fn depth_one_reference_spans(source: &str, old_name: &str) -> Option<Vec<(usize, usize)>> {
    let tokens = scan_dialect_tokens(source);
    if tokens.is_empty()
        || !matches!(tokens[0].kind, DialectTokenKind::OpenParen)
        || !matches!(tokens.last()?.kind, DialectTokenKind::CloseParen)
    {
        return None;
    }
    let mut depth = 0i32;
    let mut spans = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match token.kind {
            DialectTokenKind::OpenParen => {
                if depth == 0 && index != 0 {
                    return None;
                }
                depth += 1;
            }
            DialectTokenKind::CloseParen => {
                depth -= 1;
                if depth < 0 || (depth == 0 && index + 1 != tokens.len()) {
                    return None;
                }
            }
            DialectTokenKind::Atom => {
                if depth <= 0 {
                    return None;
                }
                if depth == 1 && token.text == old_name {
                    spans.push((token.byte_start, token.byte_end));
                }
            }
        }
    }
    (depth == 0).then_some(spans)
}

#[requires(!new_name.is_empty())]
#[ensures(ret == source || ret.contains(new_name))]
fn splice_depth_one_reference(source: &str, old_name: &str, new_name: &str) -> String {
    let Some(spans) = depth_one_reference_spans(source, old_name) else {
        return source.to_owned();
    };
    if spans.is_empty() {
        return source.to_owned();
    }
    let mut rewritten = String::with_capacity(source.len() + new_name.len());
    let mut cursor = 0;
    for (start, end) in spans {
        rewritten.push_str(&source[cursor..start]);
        rewritten.push_str(new_name);
        cursor = end;
    }
    rewritten.push_str(&source[cursor..]);
    rewritten
}

#[requires(true)]
#[ensures(true)]
fn is_swap_operator(op: &str) -> bool {
    matches!(op, "<->" | "↔") || op == DIALECT_SWAP_OPERATOR
}

#[requires(true)]
#[ensures(true)]
fn is_expansion_operator(op: &str) -> bool {
    matches!(op, "->" | "↦")
}

#[requires(!raw_word.is_empty(), "dialect words must not be empty")]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|word| is_basic_dialect_word(word)))]
fn normalize_dialect_word(raw_word: &str) -> Result<String, DialectError> {
    let mut normalized = String::new();
    for value in raw_word.chars() {
        let Some(normalized_char) = normalize_basic_dialect_word_char(value) else {
            return Err(DialectError::new(format!(
                "Dialect word contains unsupported character `{value}`: {raw_word}"
            )));
        };
        normalized.push(normalized_char);
    }
    if is_basic_dialect_word(&normalized) {
        Ok(normalized)
    } else {
        Err(DialectError::new(format!(
            "Dialect word must contain at least one ASCII Latin letter: {raw_word}"
        )))
    }
}

#[requires(true)]
#[ensures(true)]
fn normalize_basic_dialect_word_char(value: char) -> Option<char> {
    match value {
        '\'' | 'h' | 'H' => Some('\''),
        ',' => Some(','),
        'a'..='z' => Some(value),
        'A'..='Z' => Some(value.to_ascii_lowercase()),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret -> !word.is_empty())]
fn is_basic_dialect_word(word: &str) -> bool {
    word.chars()
        .all(|value| value.is_ascii_lowercase() || matches!(value, '\'' | ','))
        && word.chars().any(|value| value.is_ascii_lowercase())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|key| key.is_ascii()) || ret.is_err())]
fn ascii_dialect_atom_key(raw_atom: &str, label: &str) -> Result<String, DialectError> {
    if let Some(value) = raw_atom.chars().find(|value| !value.is_ascii()) {
        return Err(DialectError::new(format!(
            "{label} contains unsupported non-ASCII character `{value}`: {raw_atom}"
        )));
    }
    Ok(raw_atom.to_ascii_uppercase())
}

impl DialectToken {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn text(&self) -> String {
        match self {
            Self::OpenParen => "(".to_owned(),
            Self::CloseParen => ")".to_owned(),
            Self::Atom(value) => value.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bityzba::{contract_trait, invariant, requires};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compact_feature_sets_preserve_every_subset_and_condition() {
        let declared = DialectFeature::all();
        assert!(declared.len() < usize::BITS as usize);
        for mask in 0..(1usize << declared.len()) {
            let selected: BTreeSet<_> = declared
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(_, feature)| *feature)
                .collect();
            let compact = DialectFeatureSet::from_features(&selected);
            for feature in declared {
                assert_eq!(compact.contains(*feature), selected.contains(feature));
                for negated in [false, true] {
                    let condition = DialectFeatureCondition {
                        feature: *feature,
                        negated,
                    };
                    assert_eq!(
                        condition.enabled(compact),
                        selected.contains(feature) != negated
                    );
                    assert_eq!(
                        condition.expected_name(),
                        format!(
                            "{}{} feature",
                            if negated { "not " } else { "" },
                            feature.atom_name()
                        )
                    );
                }
            }
        }
        for feature in declared {
            assert!(!DialectFeatureSet::default().contains(*feature));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_feature_only_definitions() {
        assert_eq!(
            parse_dialect_definition("(cbm)").expect("dialect").features,
            BTreeSet::from([DialectFeature::Cbm])
        );
        assert_eq!(
            parse_dialect_definition("(+CBM +CASE-INSENSITIVE -CBM)")
                .expect("dialect")
                .features,
            BTreeSet::from([DialectFeature::CaseInsensitive])
        );
    }

    /// Issue #1468: `+` or `-` with no feature name is a dialect error.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unfinished_feature_toggles_name_the_missing_feature() {
        for source in ["(+", "(-", "(+)", "(-)"] {
            let error = parse_dialect_definition(source).expect_err(source);
            assert_eq!(
                error.message(),
                "Expected a feature name after + or -.",
                "{source}"
            );
        }
    }

    /// Issue #1468: an empty list can leave later tokens. The outer check
    /// reports them.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_dialect_lists_report_a_following_token() {
        let direct = parse_dialect_definition("() (cbm)").expect_err("direct");
        assert_eq!(
            direct.message(),
            "Unexpected token after dialect definition: ("
        );

        let empty = CustomDialect {
            name: "empty".to_owned(),
            definition: "()".to_owned(),
            show_in_gentufa: true,
        };
        let referenced = parse_dialect_definition_with_custom_dialects(
            std::slice::from_ref(&empty),
            "(empty) (cbm)",
        )
        .expect_err("custom empty");
        assert_eq!(
            referenced.message(),
            "Unexpected token after dialect definition: ("
        );
    }

    /// Issue #1468: known errors and the baseline stay put. A feature-only
    /// definition is not the baseline.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn feature_toggle_controls_keep_known_results() {
        assert_eq!(
            parse_dialect_definition("(+bad)")
                .expect_err("unknown feature")
                .message(),
            "Unknown dialect feature: BAD"
        );
        assert_eq!(
            parse_dialect_definition("(")
                .expect_err("unclosed")
                .message(),
            "Unclosed dialect list."
        );

        let baseline = parse_dialect_definition("()").expect("baseline");
        assert!(baseline.cmavo_entries.is_empty());
        assert!(baseline.features.is_empty());
        assert!(baseline.is_baseline());

        let cbm = parse_dialect_definition("(+cbm)").expect("cbm");
        assert!(cbm.cmavo_entries.is_empty());
        assert_eq!(cbm.features, BTreeSet::from([DialectFeature::Cbm]));
        assert!(!cbm.is_baseline());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_case_insensitive_builtin() {
        assert_eq!(
            parse_dialect_definition("(case-insensitive)")
                .expect("dialect")
                .features,
            BTreeSet::from([DialectFeature::CaseInsensitive])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_permissive_lexer_feature() {
        assert_eq!(
            parse_dialect_definition("(+PERMISSIVE-LEXER)")
                .expect("dialect")
                .features,
            BTreeSet::from([DialectFeature::PermissiveLexer])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_removed_cgv_aliases() {
        assert!(parse_dialect_definition("(no-cgv)").is_err());
        assert!(parse_dialect_definition("(allow-cgv)").is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_swaps_and_expansions() {
        let dialect =
            parse_dialect_definition("((ce'u <-> ce) (la'u -> la'e di'u))").expect("dialect");
        assert_eq!(
            dialect.cmavo_entries,
            vec![
                new!(CmavoDialectEntry::Swap {
                    left: "ce'u".into(),
                    right: "ce".into(),
                }),
                new!(CmavoDialectEntry::Expansion {
                    source: "la'u".into(),
                    replacement: vec!["la'e".into(), "di'u".into()],
                }),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_basic_orthography_word_entries_without_morphology_validation() {
        let dialect =
            parse_dialect_definition("((AAA <-> stillnoth) (lahu -> taU))").expect("dialect");
        assert_eq!(
            dialect.cmavo_entries,
            vec![
                new!(CmavoDialectEntry::Swap {
                    left: "aaa".into(),
                    right: "stillnot'".into(),
                }),
                new!(CmavoDialectEntry::Expansion {
                    source: "la'u".into(),
                    replacement: vec!["tau".into()],
                }),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_non_ascii_formula_words() {
        let error = parse_dialect_definition("((tau <-> taŭ))")
            .expect_err("dialect formulas use basic ASCII orthography");

        assert!(error.message().contains("unsupported character"), "{error}");
        assert!(error.message().contains("taŭ"), "{error}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_unmappable_dialect_word_characters() {
        let error = parse_dialect_definition("((c%3e <-> ce))")
            .expect_err("unsupported characters must not be dropped");

        assert!(error.message().contains("unsupported character"), "{error}");
        assert!(error.message().contains("c%3e"), "{error}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn expands_builtin_references_before_explicit_entries() {
        let dialect = parse_dialect_definition("(ce-ki-tau (jo'u ↔ jau))").expect("dialect");
        assert_eq!(
            dialect.cmavo_entries,
            vec![
                new!(CmavoDialectEntry::Swap {
                    left: "ce'u".into(),
                    right: "ce".into(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "ke'a".into(),
                    right: "ki".into(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "tu'a".into(),
                    right: "tau".into(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "su'o".into(),
                    right: "su".into(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "jo'u".into(),
                    right: "jau".into(),
                }),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn builtin_dialect_table_initializes_all_definitions() {
        let dialects = builtin_dialects();
        assert_eq!(dialects.len(), builtin_dialect_sources().len());
        assert_eq!(BUILTIN_DIALECT_BY_NAME.len(), dialects.len());
        for dialect in dialects {
            assert_eq!(
                find_builtin_dialect(dialect.name).map(|found| found.name),
                Some(dialect.name)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn edits_dialect_formula_references_without_touching_inline_entries() {
        let swap = format!("((ce'u {DIALECT_SWAP_OPERATOR} ce))");
        assert_eq!(add_dialect_formula_reference("cbm", ""), "(cbm)");
        assert_eq!(
            add_dialect_formula_reference("case-insensitive", &format!("(cbm {swap})")),
            format!("(cbm {swap} case-insensitive)")
        );
        assert_eq!(
            remove_dialect_formula_reference(
                "case-insensitive",
                &format!("(cbm {swap} case-insensitive)")
            ),
            format!("(cbm {swap})")
        );
        assert_eq!(
            replace_dialect_formula_reference("custom", "renamed", "(ce-ki-tau custom -CBM)"),
            "(ce-ki-tau renamed -CBM)"
        );
        assert_eq!(
            dialect_formula_top_level_references(&format!(
                "(cbm {swap} +CASE-INSENSITIVE renamed)"
            )),
            vec!["cbm".to_owned(), "renamed".to_owned()]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn formula_editing_preserves_legacy_stray_close_paren_behavior() {
        assert_eq!(normalize_formula_text("custom)"), "(custom)");
        assert!(parse_dialect_definition("(custom))").is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn validates_and_resolves_custom_dialect_settings() {
        let custom = CustomDialect {
            name: "custom-base".to_owned(),
            definition: format!("(cbm (ce'u {DIALECT_SWAP_OPERATOR} ce))"),
            show_in_gentufa: true,
        };
        let referencing = CustomDialect {
            name: "custom-derived".to_owned(),
            definition: "(custom-base case-insensitive)".to_owned(),
            show_in_gentufa: true,
        };
        let stored = [custom.clone(), referencing.clone()];
        assert!(custom_dialect_is_valid(&stored, 0).is_ok());
        let resolved = parse_dialect_definition_with_custom_dialects(
            &[custom.clone(), referencing.clone()],
            "(custom-derived)",
        )
        .expect("custom dialect");
        assert!(resolved.features.contains(&DialectFeature::Cbm));
        assert!(resolved.features.contains(&DialectFeature::CaseInsensitive));
        assert_eq!(resolved.cmavo_entries.len(), 1);

        let duplicate = CustomDialect {
            name: "custom-base".to_owned(),
            definition: "()".to_owned(),
            show_in_gentufa: true,
        };
        let duplicated = [custom.clone(), duplicate.clone()];
        assert!(custom_dialect_is_valid(&duplicated, 1).is_err());
        let builtin_alias = CustomDialect {
            name: "cbm".to_owned(),
            definition: "()".to_owned(),
            show_in_gentufa: true,
        };
        assert!(custom_dialect_is_valid(std::slice::from_ref(&builtin_alias), 0).is_err());

        let shape = "Use one name without spaces or parentheses. Do not start with + or -.";
        for name in ["my dialect", "a(b)", "+", "-x", "+CBM"] {
            let custom = CustomDialect {
                name: name.to_owned(),
                definition: "()".to_owned(),
                show_in_gentufa: true,
            };
            let error = custom_dialect_is_valid(std::slice::from_ref(&custom), 0).expect_err(name);
            assert_eq!(error.message(), shape, "{name}");
        }

        let first_cycle = CustomDialect {
            name: "first".to_owned(),
            definition: "(second)".to_owned(),
            show_in_gentufa: true,
        };
        let second_cycle = CustomDialect {
            name: "second".to_owned(),
            definition: "(first)".to_owned(),
            show_in_gentufa: true,
        };
        assert!(
            parse_dialect_definition_with_custom_dialects(&[first_cycle, second_cycle], "(first)")
                .is_err()
        );
    }

    #[requires(true)]
    #[ensures(ret.name == name && ret.definition == definition && ret.show_in_gentufa)]
    fn sample_dialect(name: &str, definition: &str) -> CustomDialect {
        CustomDialect {
            name: name.to_owned(),
            definition: definition.to_owned(),
            show_in_gentufa: true,
        }
    }

    /// Issue #1470: a rename splices one exact atom inside one balanced list
    /// and leaves every other byte alone. A shadowed row, an unusable old
    /// name, or a rejected new name does not rewrite definitions.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renames_one_custom_dialect_without_reprinting_formulas() {
        let peer = " (a  (a ↦ a)\n+CBM aa a) ";
        let mut rows = vec![sample_dialect("a", "(a)"), sample_dialect("peer", peer)];
        rows[1].show_in_gentufa = false;
        assert_eq!(rename_custom_dialect(&mut rows, 0, "bé"), Ok(true));
        assert_eq!(rows[0].name, "bé");
        assert_eq!(rows[0].definition, "(bé)");
        assert_eq!(rows[1].name, "peer");
        assert_eq!(rows[1].definition, " (bé  (a ↦ a)\n+CBM aa bé) ");
        assert!(rows[0].show_in_gentufa);
        assert!(!rows[1].show_in_gentufa);

        for definition in ["()", "(a", "a", "(a) (a)"] {
            let mut untouched = vec![
                sample_dialect("a", "(cbm)"),
                sample_dialect("peer", definition),
            ];
            assert_eq!(rename_custom_dialect(&mut untouched, 0, "bé"), Ok(true));
            assert_eq!(untouched[0].definition, "(cbm)");
            assert_eq!(untouched[1].definition, definition);
        }

        let mut padded = vec![sample_dialect(" a ", "(cbm)")];
        assert_eq!(rename_custom_dialect(&mut padded, 0, "a"), Ok(false));
        assert_eq!(padded[0].name, " a ");
        assert_eq!(rename_custom_dialect(&mut padded, 0, "  a"), Ok(false));
        assert_eq!(padded[0].name, " a ");

        let mut broken = vec![sample_dialect("a", "(")];
        assert_eq!(rename_custom_dialect(&mut broken, 0, "b"), Ok(true));
        assert_eq!(broken[0].name, "b");
        assert_eq!(broken[0].definition, "(");

        let mut unusable = vec![sample_dialect("+", "(+)"), sample_dialect("peer", "(+)")];
        assert_eq!(rename_custom_dialect(&mut unusable, 0, "ok"), Ok(true));
        assert_eq!(unusable[0].name, "ok");
        assert_eq!(unusable[0].definition, "(+)");
        assert_eq!(unusable[1].definition, "(+)");

        let mut slash = vec![
            sample_dialect("A/b", "(cbm)"),
            sample_dialect("peer", "(A/b)"),
        ];
        assert_eq!(rename_custom_dialect(&mut slash, 0, "zee"), Ok(true));
        assert_eq!(slash[1].definition, "(zee)");

        let mut duplicates = vec![
            sample_dialect("a", "(cbm)"),
            sample_dialect("a", "(case-insensitive)"),
            sample_dialect("b", "(a)"),
        ];
        assert_eq!(rename_custom_dialect(&mut duplicates, 0, "x"), Ok(true));
        assert_eq!(duplicates[0].name, "x");
        assert_eq!(duplicates[0].definition, "(cbm)");
        assert_eq!(duplicates[1].name, "a");
        assert_eq!(duplicates[1].definition, "(case-insensitive)");
        assert_eq!(duplicates[2].name, "b");
        assert_eq!(duplicates[2].definition, "(x)");

        let mut shadowed = vec![
            sample_dialect("a", "(cbm)"),
            sample_dialect("a", "(case-insensitive)"),
            sample_dialect("b", "(a)"),
        ];
        assert_eq!(rename_custom_dialect(&mut shadowed, 1, "x"), Ok(true));
        assert_eq!(shadowed[0].name, "a");
        assert_eq!(shadowed[0].definition, "(cbm)");
        assert_eq!(shadowed[1].name, "x");
        assert_eq!(shadowed[1].definition, "(case-insensitive)");
        assert_eq!(shadowed[2].definition, "(a)");

        for broken_name in ["", "cbm"] {
            let mut repair = vec![
                sample_dialect(broken_name, "(cbm)"),
                sample_dialect("a", "(case-insensitive)"),
                sample_dialect("b", "(cbm)"),
            ];
            assert_eq!(
                rename_custom_dialect(&mut repair, 0, "x"),
                Ok(true),
                "{broken_name}"
            );
            assert_eq!(repair[0].name, "x", "{broken_name}");
            assert_eq!(repair[0].definition, "(cbm)", "{broken_name}");
            assert_eq!(repair[1].name, "a", "{broken_name}");
            assert_eq!(repair[1].definition, "(case-insensitive)", "{broken_name}");
            assert_eq!(repair[2].name, "b", "{broken_name}");
            assert_eq!(repair[2].definition, "(cbm)", "{broken_name}");
        }

        let shape = "Use one name without spaces or parentheses. Do not start with + or -.";
        for name in ["my dialect", "a(b)", "+", "-x", "+CBM"] {
            let error = custom_dialect_name(&[], None, name).expect_err(name);
            assert_eq!(error.message(), shape, "{name}");
        }
        let unique = [sample_dialect("custom-2", "()")];
        let error = custom_dialect_name(&unique, None, " custom-2 ").expect_err("duplicate");
        assert_eq!(error.message(), "Dialect names must be unique.");
        assert_eq!(
            custom_dialect_name(&unique, Some(0), " custom-2 ").expect("same row"),
            "custom-2"
        );
        assert_eq!(custom_dialect_name(&[], None, "A/b").expect("slash"), "A/b");
    }

    /// Issues #965 and #968 deleted these names without aliases. A stored custom dialect that still uses
    /// one must fail validation with a message that names the unknown word, because the settings
    /// page shows this message to the user.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_deleted_dialect_names_as_unknown() {
        for (definition, message) in [
            ("(gadganzu)", "Unknown dialect reference: gadganzu"),
            (
                "(soi-adverbials)",
                "Unknown dialect reference: soi-adverbials",
            ),
            (
                "(term-hierarchy)",
                "Unknown dialect reference: term-hierarchy",
            ),
            ("(+GADGANZU)", "Unknown dialect feature: GADGANZU"),
            (
                "(+SOI-ADVERBIALS)",
                "Unknown dialect feature: SOI-ADVERBIALS",
            ),
            (
                "(+ZANTUFA-ADVERBIALS)",
                "Unknown dialect feature: ZANTUFA-ADVERBIALS",
            ),
            (
                "(-ZANTUFA-QUOTES)",
                "Unknown dialect feature: ZANTUFA-QUOTES",
            ),
            ("(zantufa)", "Unknown dialect reference: zantufa"),
            ("(+ZANTUFA-TERMS)", "Unknown dialect feature: ZANTUFA-TERMS"),
            (
                "(-ZANTUFA-MORPHOLOGY)",
                "Unknown dialect feature: ZANTUFA-MORPHOLOGY",
            ),
        ] {
            let custom = CustomDialect {
                name: "stored".to_owned(),
                definition: definition.to_owned(),
                show_in_gentufa: true,
            };
            let error = custom_dialect_is_valid(std::slice::from_ref(&custom), 0)
                .expect_err("a deleted dialect name must not resolve");
            assert_eq!(error.message(), message, "{definition}");
        }
    }

    #[test]
    #[should_panic(expected = "dialect errors must have a diagnostic message")]
    #[requires(true)]
    #[ensures(true)]
    fn direct_contract_violation_is_reported() {
        let _ = DialectError::new(String::new());
    }

    #[contract_trait]
    trait PositiveMapper {
        #[requires(value > 0, "trait precondition requires positive input")]
        #[ensures(ret > 0, "trait postcondition requires positive output")]
        fn map_positive(&self, value: i32) -> i32;
    }

    #[invariant(true)]
    struct BadMapper;

    #[contract_trait]
    impl PositiveMapper for BadMapper {
        #[requires(true)]
        #[ensures(true)]
        fn map_positive(&self, _value: i32) -> i32 {
            -1
        }
    }

    #[test]
    #[should_panic(expected = "trait precondition requires positive input")]
    #[requires(true)]
    #[ensures(true)]
    fn trait_contract_precondition_is_reported_on_concrete_call() {
        let mapper = BadMapper;
        let _ = mapper.map_positive(0);
    }

    #[test]
    #[should_panic(expected = "trait postcondition requires positive output")]
    #[requires(true)]
    #[ensures(true)]
    fn trait_contract_postcondition_is_reported_on_dyn_call() {
        let mapper: &dyn PositiveMapper = &BadMapper;
        let _ = mapper.map_positive(1);
    }
}
