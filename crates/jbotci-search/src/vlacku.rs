use std::collections::HashSet;

use bityzba::{data, expensive_invariant, invariant, new, requires};
#[cfg(test)]
use jbotci_dictionary::normalize_lookup_pattern;
use jbotci_dictionary::{
    Dictionary, DictionaryEntry, DictionaryLujvoEntry, DictionarySoundEntry, EntryIndex, Keyword,
    LookupKey, LookupPatternError, LookupPatternPart, WordType,
    normalize_lookup_pattern_cancellable, normalize_lookup_query_cancellable,
};
use jbotci_interrupt::{CancellationToken, WorkCounter};
use jbotci_jvozba::{JvozbaError, LujvoDecomposition, decompose_lujvo_like, decompose_lujvo_word};
use jbotci_morphology::{
    LujvoPart, ModifierSegmentation, MorphologyOptions, MorphologyRecognitionCache, Selmaho, Word,
    WordKey, WordKind, WordLike, WordLikeData, canonicalize_text,
    is_faho_tail_orthography_character, is_headword_gap_orthography_character,
    lex_single_word_shape_with_cache, segment_words_with_modifiers_and_coverage_with_cache,
    segment_words_with_modifiers_with_options_and_source_id, warm_cache_for_span,
};
use jbotci_phonetic::{
    AlineSimilarityScratch, PreparedAlineQuery, compare_similarity_then_index, prepare_sound_query,
    sound_query_to_sequence,
};
use regex_automata::{
    nfa::thompson::{self, NFA as ThompsonNfa, State as ThompsonState, WhichCaptures},
    util::{
        look::LookMatcher,
        primitives::StateID,
        syntax::{self as regex_automata_syntax, Config as RegexSyntaxConfig},
    },
};
use regex_syntax::{
    hir::{self, Class as HirClass, Hir, HirKind},
    utf8::Utf8Sequences,
};

/// Compiled NFA memory cap matching `regex::Regex::new`'s 10 MiB default
/// (`regex` 1.13.2 `src/builders.rs:60-85`, `regex-automata` 0.4.19
/// `src/meta/regex.rs:3196`). Updating `regex` or `regex-automata` requires
/// re-verifying this limit and the per-entry step bound below.
const REGEX_COMPILE_SIZE_LIMIT: usize = 10 * (1 << 20);

/// Worst-case stock `regex::Regex::is_match` NFA state evaluations and
/// DFA/prefilter byte transitions per `(static/reverse NFA step-state, haystack
/// byte position)` across all strategies in `regex-automata` 0.4.19 (`Pre` <= 2,
/// `ReverseAnchored` <= 8, `Core` <= 9, `ReverseSuffix` <= 14,
/// `ReverseInner` <= 28; see `CompiledRegex::polled_nfa`). Used by the plain
/// ASCII syntax shortcut; `Hir`-analyzed patterns refine this using the exact
/// strategy rates below. Updating `regex` or `regex-automata` requires a new
/// read of upstream `meta/strategy.rs` to re-verify these constants.
const REGEX_STOCK_STEPS_PER_STATE_BYTE: usize = 28;
const REGEX_STOCK_CORE_FWD_RATE: usize = 9;
const REGEX_STOCK_REV_ANCHORED_REV_RATE: usize = 6;
// One initialization (4 * S_rev) and at most five visits per state
// at each of four reachable offsets in a fixed Unicode sequence.
const REGEX_STOCK_FIXED_REVERSE_RATE: usize = 24;
const REGEX_STOCK_REV_ANCHORED_FWD_RATE: usize = 2;
const REGEX_STOCK_REV_SUFFIX_REV_RATE: usize = 11;
const REGEX_STOCK_REV_SUFFIX_FWD_RATE: usize = 3;
const REGEX_STOCK_REV_INNER_REV_RATE: usize = 11;
const REGEX_STOCK_REV_INNER_FWD_RATE: usize = 17;

/// Maximum worst-case counted state-evaluation and byte-transition work units
/// allowed for a single unpolled `regex::Regex::is_match` call on one
/// dictionary entry (`2^23` = 8,388,608 evaluations).
///
/// The counted unit is NFA state evaluations (`PikeVM`, `BoundedBacktracker`,
/// and lazy-DFA `determinize` active/closure state visits) plus full-DFA,
/// `OnePass`, and prefilter byte transitions. Lazy-DFA cache maintenance
/// uses separate units. The 2 MiB cache capacity bounds the accounted data
/// for one clear, and the efficiency check charges later clears to bytes searched.
/// The budget gives a structural work cap, with no wall-clock guarantee.
/// See `CompiledRegex::polled_nfa` for the cache accounting. Choosing `2^23`
/// bounds per-entry unpolled state evaluations by a fixed constant independent of dictionary size while
/// keeping ordinary regexes (including `\w{n}`, `\p{L}{n}`, `[^x]{n}`, and
/// `/(?:a?){200}a{200}q/`) on the stock engine across dictionary headwords,
/// delegating larger products to the 256-step polled Thompson matcher.
const REGEX_STOCK_MATCH_STEP_BUDGET: usize = 1 << 23;

pub const DEFAULT_VLACKU_RESULT_COUNT: usize = 20;
pub const OFFICIAL_AUTHOR_USERNAME: &str = "officialdata";
pub const INVALID_LOJBAN_WORD_MESSAGE_PREFIX: &str = "Invalid Lojban word: ";
pub const INVALID_LOJBAN_WORD_CARD_MESSAGE: &str =
    "Not a valid Lojban word. Morphology analysis is unavailable.";

#[invariant(::Valsi(query) => !query.is_empty() && query.trim() == query)]
#[invariant(::Rafsi(query) => !query.is_empty() && query.trim() == query)]
#[invariant(::Lujvo(query) => !query.is_empty() && query.trim() == query)]
#[invariant(::Sound(query) => !query.is_empty() && query.trim() == query)]
#[invariant(::Meaning(query) => !query.is_empty() && query.trim() == query)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VlackuRequest {
    Valsi(String),
    Rafsi(String),
    Lujvo(String),
    Sound(String),
    Meaning(String),
}

impl VlackuRequest {
    #[requires(!query.trim().is_empty())]
    #[ensures(matches!(ret.as_data(), data!(VlackuRequest::Valsi(value)) if value == query.trim()))]
    pub fn valsi(query: &str) -> Self {
        new!(VlackuRequest::Valsi(query.trim().to_owned()))
    }

    #[requires(!query.trim().is_empty())]
    #[ensures(matches!(ret.as_data(), data!(VlackuRequest::Rafsi(value)) if value == query.trim()))]
    pub fn rafsi(query: &str) -> Self {
        new!(VlackuRequest::Rafsi(query.trim().to_owned()))
    }

    #[requires(!query.trim().is_empty())]
    #[ensures(matches!(ret.as_data(), data!(VlackuRequest::Lujvo(value)) if value == query.trim()))]
    pub fn lujvo(query: &str) -> Self {
        new!(VlackuRequest::Lujvo(query.trim().to_owned()))
    }

    #[requires(!query.trim().is_empty())]
    #[ensures(matches!(ret.as_data(), data!(VlackuRequest::Sound(value)) if value == query.trim()))]
    pub fn sound(query: &str) -> Self {
        new!(VlackuRequest::Sound(query.trim().to_owned()))
    }

    #[requires(!query.trim().is_empty())]
    #[ensures(matches!(ret.as_data(), data!(VlackuRequest::Meaning(value)) if value == query.trim()))]
    pub fn meaning(query: &str) -> Self {
        new!(VlackuRequest::Meaning(query.trim().to_owned()))
    }
}

#[invariant(*count > 0)]
#[invariant(min_similarity.as_ref().is_none_or(|value| value.is_finite()))]
#[derive(Debug, Clone, PartialEq)]
pub struct VlackuSearchOptions {
    /// Matches to skip before the ones that are wanted. With `count` this is
    /// a window into the result set: a caller showing a later page pays for
    /// its own page rather than for everything before it, because a card is
    /// built only for what the window holds.
    pub skip: usize,
    pub count: usize,
    pub word_types: Vec<WordTypeFilter>,
    pub min_votes: Option<i32>,
    pub min_similarity: Option<f32>,
    pub decompose_lujvo: bool,
    /// The entry card shows its dictionary decomposition.
    /// Source words stay out of the result list.
    /// `decompose_lujvo` shows that decomposition and adds the source words.
    pub show_entry_decomposition: bool,
    /// Cooperative cancellation flag polled across query normalization,
    /// morphology, pattern compilation and evaluation, dictionary and
    /// candidate walks, card construction, and output assembly. A caller with
    /// no deadline holds [`CancellationToken::never`].
    pub cancellation: CancellationToken,
}

impl Default for VlackuSearchOptions {
    #[requires(true)]
    #[ensures(ret.count == DEFAULT_VLACKU_RESULT_COUNT)]
    fn default() -> Self {
        new!(VlackuSearchOptions {
            skip: 0,
            count: DEFAULT_VLACKU_RESULT_COUNT,
            word_types: Vec::new(),
            min_votes: None,
            min_similarity: None,
            decompose_lujvo: false,
            show_entry_decomposition: false,
            cancellation: CancellationToken::never(),
        })
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WordTypeFilter {
    Cmavo,
    ExperimentalCmavo,
    ObsoleteCmavo,
    CmavoCompound,
    Letteral,
    BuLetteral,
    Cmevla,
    ObsoleteCmevla,
    Gismu,
    ExperimentalGismu,
    Fuivla,
    ObsoleteFuivla,
    Lujvo,
    ZeiLujvo,
    ObsoleteZeiLujvo,
    Brivla,
    Phrase,
    /// Lensisku's untyped catch-all; see [`WordType::Nalvla`].
    Nalvla,
}

impl WordTypeFilter {
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|filter| !filter.as_str().is_empty()))]
    pub fn parse(raw: &str) -> Option<Self> {
        match normalize_word_type_filter(raw).as_str() {
            "cmavo" => Some(Self::Cmavo),
            "experimental-cmavo" => Some(Self::ExperimentalCmavo),
            "obsolete-cmavo" => Some(Self::ObsoleteCmavo),
            "cmavo-compound" => Some(Self::CmavoCompound),
            "letteral" => Some(Self::Letteral),
            "bu-letteral" => Some(Self::BuLetteral),
            "cmevla" => Some(Self::Cmevla),
            "obsolete-cmevla" => Some(Self::ObsoleteCmevla),
            "gismu" => Some(Self::Gismu),
            "experimental-gismu" => Some(Self::ExperimentalGismu),
            "fu'ivla" => Some(Self::Fuivla),
            "obsolete-fu'ivla" => Some(Self::ObsoleteFuivla),
            "lujvo" => Some(Self::Lujvo),
            "zei-lujvo" => Some(Self::ZeiLujvo),
            "obsolete-zei-lujvo" => Some(Self::ObsoleteZeiLujvo),
            "brivla" => Some(Self::Brivla),
            "phrase" => Some(Self::Phrase),
            "nalvla" => Some(Self::Nalvla),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cmavo => "cmavo",
            Self::ExperimentalCmavo => "experimental-cmavo",
            Self::ObsoleteCmavo => "obsolete-cmavo",
            Self::CmavoCompound => "cmavo-compound",
            Self::Letteral => "letteral",
            Self::BuLetteral => "bu-letteral",
            Self::Cmevla => "cmevla",
            Self::ObsoleteCmevla => "obsolete-cmevla",
            Self::Gismu => "gismu",
            Self::ExperimentalGismu => "experimental-gismu",
            Self::Fuivla => "fu'ivla",
            Self::ObsoleteFuivla => "obsolete-fu'ivla",
            Self::Lujvo => "lujvo",
            Self::ZeiLujvo => "zei-lujvo",
            Self::ObsoleteZeiLujvo => "obsolete-zei-lujvo",
            Self::Brivla => "brivla",
            Self::Phrase => "phrase",
            Self::Nalvla => "nalvla",
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn from_word_type(word_type: WordType) -> Self {
        match word_type {
            WordType::Gismu => Self::Gismu,
            WordType::ExperimentalGismu => Self::ExperimentalGismu,
            WordType::Lujvo => Self::Lujvo,
            WordType::ZeiLujvo => Self::ZeiLujvo,
            WordType::ObsoleteZeiLujvo => Self::ObsoleteZeiLujvo,
            WordType::Cmavo => Self::Cmavo,
            WordType::ExperimentalCmavo => Self::ExperimentalCmavo,
            WordType::ObsoleteCmavo => Self::ObsoleteCmavo,
            WordType::CmavoCompound => Self::CmavoCompound,
            WordType::Fuivla => Self::Fuivla,
            WordType::ObsoleteFuivla => Self::ObsoleteFuivla,
            WordType::Cmevla => Self::Cmevla,
            WordType::ObsoleteCmevla => Self::ObsoleteCmevla,
            WordType::BuLetteral => Self::BuLetteral,
            WordType::Phrase => Self::Phrase,
            WordType::Nalvla => Self::Nalvla,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn group_for_word_type(word_type: WordType) -> Self {
        match word_type {
            WordType::Cmavo
            | WordType::ExperimentalCmavo
            | WordType::ObsoleteCmavo
            | WordType::CmavoCompound => Self::Cmavo,
            WordType::BuLetteral => Self::Letteral,
            WordType::Cmevla | WordType::ObsoleteCmevla => Self::Cmevla,
            WordType::Gismu | WordType::ExperimentalGismu => Self::Gismu,
            WordType::Fuivla | WordType::ObsoleteFuivla => Self::Fuivla,
            WordType::Lujvo | WordType::ZeiLujvo | WordType::ObsoleteZeiLujvo => Self::Lujvo,
            WordType::Phrase => Self::Phrase,
            WordType::Nalvla => Self::Nalvla,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn matches_word_type(self, word_type: WordType) -> bool {
        self.matches_filter(Self::from_word_type(word_type))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn matches_filter(self, actual: Self) -> bool {
        self == actual
            || match self {
                Self::Cmavo => actual.is_cmavo_like(),
                Self::Letteral => actual.is_letteral_like(),
                Self::Cmevla => actual.is_cmevla_like(),
                Self::Gismu => actual.is_gismu_like(),
                Self::Fuivla => actual.is_fuivla_like(),
                Self::Lujvo => actual.is_lujvo_like(),
                Self::Brivla => actual.is_brivla_like(),
                Self::ExperimentalCmavo
                | Self::ObsoleteCmavo
                | Self::CmavoCompound
                | Self::BuLetteral
                | Self::ObsoleteCmevla
                | Self::ExperimentalGismu
                | Self::ObsoleteFuivla
                | Self::ZeiLujvo
                | Self::ObsoleteZeiLujvo
                | Self::Phrase
                | Self::Nalvla => false,
            }
    }

    #[requires(true)]
    #[ensures(!ret.as_str().is_empty())]
    pub const fn group(self) -> Self {
        match self {
            Self::Cmavo | Self::ExperimentalCmavo | Self::ObsoleteCmavo | Self::CmavoCompound => {
                Self::Cmavo
            }
            Self::Letteral | Self::BuLetteral => Self::Letteral,
            Self::Cmevla | Self::ObsoleteCmevla => Self::Cmevla,
            Self::Gismu | Self::ExperimentalGismu => Self::Gismu,
            Self::Fuivla | Self::ObsoleteFuivla => Self::Fuivla,
            Self::Lujvo | Self::ZeiLujvo | Self::ObsoleteZeiLujvo => Self::Lujvo,
            Self::Brivla => Self::Brivla,
            Self::Phrase => Self::Phrase,
            // Untyped entries group under themselves: they belong to no
            // morphological family, which is exactly what the type records.
            Self::Nalvla => Self::Nalvla,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_lujvo_like(self) -> bool {
        matches!(self, Self::Lujvo | Self::ZeiLujvo | Self::ObsoleteZeiLujvo)
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_brivla_like(self) -> bool {
        self.is_gismu_like() || self.is_lujvo_like() || self.is_fuivla_like()
    }

    #[requires(true)]
    #[ensures(true)]
    const fn is_cmavo_like(self) -> bool {
        matches!(
            self,
            Self::Cmavo | Self::ExperimentalCmavo | Self::ObsoleteCmavo | Self::CmavoCompound
        )
    }

    #[requires(true)]
    #[ensures(true)]
    const fn is_letteral_like(self) -> bool {
        matches!(self, Self::Letteral | Self::BuLetteral)
    }

    #[requires(true)]
    #[ensures(true)]
    const fn is_cmevla_like(self) -> bool {
        matches!(self, Self::Cmevla | Self::ObsoleteCmevla)
    }

    #[requires(true)]
    #[ensures(true)]
    const fn is_gismu_like(self) -> bool {
        matches!(self, Self::Gismu | Self::ExperimentalGismu)
    }

    #[requires(true)]
    #[ensures(true)]
    const fn is_fuivla_like(self) -> bool {
        matches!(self, Self::Fuivla | Self::ObsoleteFuivla)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[invariant(true)]
pub enum VlackuOutcome {
    Found,
    ValidMissing,
    Invalid,
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
pub struct VlackuSearchOutput {
    pub cards: Vec<VlackuCard>,
    pub outcome: VlackuOutcome,
    pub diagnostics: Vec<String>,
    /// Whether the vote filter hid every result of this page: the cards are
    /// empty, `min_votes` is set, and the same page without `min_votes`
    /// would hold a card. A caller hiding behind `min_votes` uses this to
    /// tell an empty page from a filter that hid everything, without
    /// running the lookup again.
    pub vote_filter_hid_results: bool,
}

#[invariant(!word.is_empty())]
#[invariant(self.word_type.as_ref().is_none_or(|word_type| !word_type.trim().is_empty()))]
#[invariant(self.selmaho.is_none() || self.word_type.is_some())]
#[invariant(!self.known || self.word_type.is_some())]
#[invariant(*invalid_lojban_word -> *known)]
#[invariant(*invalid_lojban_word -> decomposition.is_empty())]
#[expensive_invariant(*known -> (*invalid_lojban_word == !vlacku_headword_has_morphology(word)))]
#[invariant(
    !known -> definition.is_empty(),
    "a dictionary-absent word has no dictionary entry carrying a definition"
)]
#[derive(Debug, Clone, PartialEq)]
pub struct VlackuCard {
    pub entry_index: Option<EntryIndex>,
    pub word: String,
    /// The word class of this card, when the card names one word and that
    /// word supplies the class. A missing-entry card whose word list a
    /// stream modifier changed has no class.
    pub word_type: Option<String>,
    /// False marks a synthesized card for a word with no dictionary entry
    /// carrying a definition; renderers must flag such cards explicitly so
    /// they do not read as definition-less known entries.
    pub known: bool,
    /// True when morphology rejects this card's headword. Renderers must
    /// explain the missing morphology.
    pub invalid_lojban_word: bool,
    pub selmaho: Option<String>,
    pub author: Option<VlackuAuthor>,
    pub is_official: bool,
    pub similarity: Option<f32>,
    pub votes: Option<i32>,
    pub rafsi: Vec<String>,
    pub glosses: Vec<String>,
    pub definition: String,
    pub notes: String,
    pub etymology: Option<String>,
    pub decomposition: Vec<VlackuCompositionPiece>,
}

#[invariant(!self.username.is_empty())]
#[invariant(self.realname.as_ref().is_none_or(|realname| !realname.trim().is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VlackuAuthor {
    pub username: String,
    pub realname: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct VlackuCompositionPiece {
    pub kind: VlackuCompositionKind,
    pub surface: String,
    pub sources: Vec<VlackuCompositionSource>,
}

#[invariant(!word.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VlackuCompositionSource {
    pub entry_index: EntryIndex,
    pub word: String,
}

#[invariant(!lookup_text.is_empty())]
#[invariant(byte_start <= byte_end)]
#[invariant(char_start <= char_end)]
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedWordDictionaryMatch {
    pub lookup_text: String,
    pub word_key: Option<WordKey>,
    pub byte_start: usize,
    pub byte_end: usize,
    pub char_start: usize,
    pub char_end: usize,
    pub cards: Vec<VlackuCard>,
}

#[invariant(!lookup_text.is_empty())]
#[invariant(byte_start <= byte_end)]
#[invariant(char_start <= char_end)]
#[expensive_invariant(word.as_ref().is_none_or(|word| Some(word.key()) == *word_key))]
#[invariant(word.as_ref().is_none_or(|word| (word.kind() == WordKind::Lujvo) == *is_lujvo))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedWordLookupTarget {
    lookup_text: String,
    word_key: Option<WordKey>,
    /// The parsed word the lookup text renders, when the target is one word.
    /// Lookups reuse this parse instead of reading the text again.
    word: Option<Word>,
    is_lujvo: bool,
    byte_start: usize,
    byte_end: usize,
    char_start: usize,
    char_end: usize,
}

pub use jbotci_dictionary::DictionaryLujvoSegmentKind as VlackuCompositionKind;

#[invariant(!word.is_empty())]
#[invariant(self.selmaho.is_none() || self.word_type == Some(WordKindTypeKey::Cmavo))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct WordClassification {
    word: String,
    /// The class of the one classified word, when the classified words are
    /// exactly the words of the query text. A stream modifier or hesitation
    /// that changed the word list leaves no class.
    word_type: Option<WordKindTypeKey>,
    selmaho: Option<Selmaho>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordKindTypeKey {
    Cmavo,
    Gismu,
    Lujvo,
    Fuivla,
    Cmevla,
}

impl WordKindTypeKey {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cmavo => "cmavo",
            Self::Gismu => "gismu",
            Self::Lujvo => "lujvo",
            Self::Fuivla => "fu'ivla",
            Self::Cmevla => "cmevla",
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn is_brivla(self) -> bool {
        matches!(self, Self::Gismu | Self::Lujvo | Self::Fuivla)
    }
}

#[requires(
    options.skip == 0 || requests.len() <= 1,
    "a window applies to each search on its own, so several of them at once would skip into whichever ran first"
)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
pub fn run_vlacku_requests(
    dictionary: &Dictionary<'_>,
    requests: &[VlackuRequest],
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    options.cancellation.check_entry()?;
    let mut results = Vec::with_capacity(requests.len());
    for request in requests {
        options.cancellation.check()?;
        results.push(run_single_request(dictionary, request, options)?);
    }
    let output = assemble_vlacku_output(results, &options.cancellation)?;
    options.cancellation.check_exit()?;
    Ok(output)
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn assemble_vlacku_output(
    results: Vec<VlackuSearchOutput>,
    cancellation: &CancellationToken,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    let mut cards = Vec::new();
    let mut diagnostics = Vec::new();
    let mut outcome = VlackuOutcome::Found;
    let mut hidden = false;
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "search.output",
        ));
        for result in results {
            outcome = outcome.max(result.outcome);
            hidden = hidden || result.vote_filter_hid_results;
            for diagnostic in result.diagnostics {
                cancellation.check()?;
                #[cfg(test)]
                record_output_item_converted();
                diagnostics.push(diagnostic);
            }
            for card in result.cards {
                cancellation.check()?;
                #[cfg(test)]
                record_output_item_converted();
                cards.push(card);
            }
        }
    }
    let empty = cards.is_empty();
    Ok(VlackuSearchOutput {
        cards,
        outcome,
        diagnostics,
        // One hidden request must not mark a combined page that another
        // request filled: the flag answers for the page the caller reads.
        vote_filter_hid_results: hidden && empty,
    })
}

#[requires(true)]
#[ensures(true)]
pub fn dictionary_cards_for_word_likes(
    dictionary: &Dictionary<'_>,
    words: &[WordLike],
) -> Vec<VlackuCard> {
    dictionary_cards_for_word_likes_with_limit(dictionary, words, std::num::NonZeroUsize::MAX)
        .expect("unrestricted dictionary lookup")
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictionaryCardLimitError {
    pub limit: std::num::NonZeroUsize,
}
impl std::fmt::Display for DictionaryCardLimitError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "The requested operation exceeds the {}-entry server limit.",
            self.limit
        )
    }
}
impl std::error::Error for DictionaryCardLimitError {}
/// Whether a parsed word takes the lujvo lookup path: it reads as a lujvo
/// and no stored definition answers it. The walk asks this once per
/// target; the paged windows reuse the answer instead of asking again.
#[requires(!target.lookup_text.is_empty())]
#[ensures(ret -> target.is_lujvo)]
fn lookup_target_takes_lujvo_path(
    dictionary: &Dictionary<'_>,
    target: &ParsedWordLookupTarget,
) -> bool {
    target.is_lujvo
        && !dictionary
            .lookup_words(&LookupKey::from_stored(&target.lookup_text))
            .any(|entry| !entry.definition.trim().is_empty())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|cards| cards.len() <= limit.get()) || ret.is_err())]
pub fn dictionary_cards_for_word_likes_with_limit(
    dictionary: &Dictionary<'_>,
    words: &[WordLike],
    limit: std::num::NonZeroUsize,
) -> Result<Vec<VlackuCard>, DictionaryCardLimitError> {
    let mut cards = Vec::new();
    let mut visited: Vec<ParsedWordLookupTarget> = Vec::new();
    for word in words {
        for target in dictionary_lookup_targets(word) {
            if visited.iter().any(|previous| {
                previous.lookup_text == target.lookup_text && previous.is_lujvo == target.is_lujvo
            }) {
                continue;
            }
            // One lujvo target shares one runtime decomposition across its
            // windows: the plan runs once per target instead of once per
            // returned card. Other paths read a runtime only under
            // `options.decompose_lujvo`, which this walk never sets, so
            // computing one for them would only add a plan nothing reads.
            let takes_lujvo_path = lookup_target_takes_lujvo_path(dictionary, &target);
            let runtime = if takes_lujvo_path {
                decompose_query(
                    dictionary,
                    &target.lookup_text,
                    Some(&target.lookup_text),
                    target.word.as_ref(),
                    None,
                    &jbotci_interrupt::CancellationToken::never(),
                )
                .expect("parsed-word lookup uses a token that stays clear")
            } else {
                None
            };
            let mut skip = 0usize;
            loop {
                // A single-card window avoids an oversized temporary result.
                // Repeated cards still advance the lookup before deduplication.
                let options =
                    parsed_word_vlacku_options().with_data(data! { skip: skip, count: 1 });
                let next = dictionary_cards_for_lookup_target_with_options(
                    dictionary,
                    &target,
                    takes_lujvo_path,
                    &options,
                    runtime.as_ref(),
                )
                .expect("parsed-word lookup uses a token that stays clear")
                .into_iter()
                .next();
                let Some(card) = next else { break };
                if !cards.iter().any(|existing| existing == &card) {
                    if cards.len() == limit.get() {
                        return Err(DictionaryCardLimitError { limit });
                    }
                    cards.push(card);
                }
                skip = skip
                    .checked_add(1)
                    .ok_or(DictionaryCardLimitError { limit })?;
            }
            visited.push(target);
        }
    }
    Ok(cards)
}

#[requires(true)]
#[ensures(true)]
pub fn dictionary_matches_for_word_likes(
    dictionary: &Dictionary<'_>,
    words: &[WordLike],
) -> Vec<ParsedWordDictionaryMatch> {
    let mut matches = Vec::new();
    for word_like in words {
        for target in dictionary_lookup_targets(word_like) {
            let cards = dictionary_cards_for_lookup_target(dictionary, &target)
                .expect("parsed-word lookup uses a token that stays clear");
            if cards.is_empty() {
                continue;
            }
            let target = target.into_data();
            matches.push(new!(ParsedWordDictionaryMatch {
                lookup_text: target.lookup_text,
                word_key: target.word_key,
                byte_start: target.byte_start,
                byte_end: target.byte_end,
                char_start: target.char_start,
                char_end: target.char_end,
                cards,
            }));
        }
    }
    matches
}

#[requires(true)]
#[ensures(true)]
pub fn normalize_word_type_filter(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace(' ', "-")
}

#[requires(true)]
#[ensures(true)]
pub fn parse_word_type_filter(raw: &str) -> Option<WordTypeFilter> {
    WordTypeFilter::parse(raw)
}

#[requires(true)]
#[ensures(true)]
pub fn matches_word_type_filter(wanted: WordTypeFilter, actual: WordTypeFilter) -> bool {
    wanted.matches_filter(actual)
}

#[requires(true)]
#[ensures(true)]
pub fn grouped_word_type_filter_key(normalized_type: &str) -> String {
    WordTypeFilter::parse(normalized_type)
        .map(|filter| filter.group().as_str().to_owned())
        .unwrap_or_else(|| normalized_type.to_owned())
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret == (query.trim().starts_with('/') || query.trim().chars().any(is_glob_wildcard)))]
pub fn vlacku_exact_query_is_pattern(query: &str) -> bool {
    vlacku_exact_query_is_pattern_cancellable(query, &CancellationToken::never())
        .expect("a never-cancelled token cannot interrupt pattern detection")
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|is_pattern| {
        *is_pattern == (query.trim().starts_with('/') || query.trim().chars().any(is_glob_wildcard))
    }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn vlacku_exact_query_is_pattern_cancellable(
    query: &str,
    cancellation: &CancellationToken,
) -> Result<bool, jbotci_interrupt::Interrupted> {
    let mut work = WorkCounter::new();
    let query = work.trim_str(query, cancellation)?;
    if query.starts_with('/') {
        return Ok(true);
    }
    for ch in query.chars() {
        let _ = work.poll(1, cancellation)?;
        if is_glob_wildcard(ch) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[requires(true)]
#[ensures(true)]
pub fn is_cmavo_like(normalized_type: &str) -> bool {
    WordTypeFilter::parse(normalized_type).is_some_and(WordTypeFilter::is_cmavo_like)
}

#[requires(true)]
#[ensures(true)]
pub fn is_letteral_like(normalized_type: &str) -> bool {
    WordTypeFilter::parse(normalized_type).is_some_and(WordTypeFilter::is_letteral_like)
}

#[requires(true)]
#[ensures(true)]
pub fn is_cmevla_like(normalized_type: &str) -> bool {
    WordTypeFilter::parse(normalized_type).is_some_and(WordTypeFilter::is_cmevla_like)
}

#[requires(true)]
#[ensures(true)]
pub fn is_gismu_like(normalized_type: &str) -> bool {
    WordTypeFilter::parse(normalized_type).is_some_and(WordTypeFilter::is_gismu_like)
}

#[requires(true)]
#[ensures(true)]
pub fn is_fuhivla_like(normalized_type: &str) -> bool {
    WordTypeFilter::parse(normalized_type).is_some_and(WordTypeFilter::is_fuivla_like)
}

#[requires(true)]
#[ensures(true)]
pub fn is_lujvo_like(normalized_type: &str) -> bool {
    WordTypeFilter::parse(normalized_type).is_some_and(WordTypeFilter::is_lujvo_like)
}

#[requires(true)]
#[ensures(true)]
pub fn is_brivla_like(normalized_type: &str) -> bool {
    WordTypeFilter::parse(normalized_type).is_some_and(WordTypeFilter::is_brivla_like)
}

#[requires(true)]
#[ensures(ret.starts_with('+') == (value > 0))]
pub fn format_votes(value: i32) -> String {
    if value > 0 {
        format!("+{value}")
    } else {
        value.to_string()
    }
}

#[requires(true)]
#[ensures(is_official -> ret == "∞")]
pub fn format_vote_display(value: i32, is_official: bool) -> String {
    if is_official {
        "∞".to_owned()
    } else {
        format_votes(value)
    }
}

#[requires(true)]
#[ensures(true)]
pub fn dictionary_entry_passes_vlacku_filters(
    entry: &DictionaryEntry<'_>,
    options: &VlackuSearchOptions,
    similarity: Option<f32>,
    similarity_mode: bool,
) -> bool {
    dictionary_entry_passes_vlacku_filters_with_min_votes(
        entry,
        options,
        similarity,
        similarity_mode,
        options.min_votes,
    )
}

#[requires(true)]
#[ensures(true)]
pub fn dictionary_entry_passes_vlacku_entry_filters(
    entry: &DictionaryEntry<'_>,
    options: &VlackuSearchOptions,
) -> bool {
    dictionary_entry_passes_vlacku_filters_with_min_votes(
        entry,
        options,
        None,
        false,
        options.min_votes,
    )
}

#[requires(true)]
#[ensures(true)]
fn dictionary_entry_passes_vlacku_filters_with_min_votes(
    entry: &DictionaryEntry<'_>,
    options: &VlackuSearchOptions,
    similarity: Option<f32>,
    similarity_mode: bool,
    min_votes: Option<i32>,
) -> bool {
    let entry_ok = vlacku_entry_eligible(
        Some(WordTypeFilter::from_word_type(entry.word_type)),
        Some(entry_vote_count(entry)),
        options,
        min_votes,
    );
    let similarity_ok = !similarity_mode
        || options
            .min_similarity
            .is_none_or(|minimum| similarity.unwrap_or(0.0) * 100.0 >= minimum);
    entry_ok && similarity_ok
}

/// Every host uses this predicate for entry eligibility before pagination.
/// An exact word candidate passes `None` as its vote threshold.
#[requires(true)]
#[ensures(options.word_types.is_empty() && votes.is_none() -> ret)]
fn vlacku_entry_eligible(
    word_type: Option<WordTypeFilter>,
    votes: Option<i32>,
    options: &VlackuSearchOptions,
    min_votes: Option<i32>,
) -> bool {
    let word_type_ok = options.word_types.is_empty()
        || word_type.is_some_and(|actual| {
            options
                .word_types
                .iter()
                .any(|wanted| wanted.matches_filter(actual))
        });
    let votes_ok = min_votes.is_none_or(|minimum| votes.is_none_or(|votes| votes >= minimum));
    word_type_ok && votes_ok
}

#[requires(true)]
#[ensures(true)]
fn entry_vote_count(entry: &DictionaryEntry<'_>) -> i32 {
    entry.score.get().round() as i32
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn run_single_request(
    dictionary: &Dictionary<'_>,
    request: &VlackuRequest,
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    options.cancellation.check_entry()?;
    match request.as_data() {
        data!(VlackuRequest::Valsi(query)) => {
            cards_for_valsi(dictionary, query, None, None, options)
        }
        data!(VlackuRequest::Rafsi(query)) => cards_for_rafsi(dictionary, query, options),
        data!(VlackuRequest::Lujvo(query)) => {
            cards_for_lujvo(dictionary, query, None, None, options)
        }
        data!(VlackuRequest::Sound(query)) => cards_for_sound(dictionary, query, options),
        data!(VlackuRequest::Meaning(_)) => Ok(invalid_output(
            "Semantic vlacku search requires an embedding backend.".to_owned(),
        )),
    }
}

#[requires(!target.lookup_text.is_empty())]
#[ensures(true)]
fn dictionary_cards_for_lookup_target(
    dictionary: &Dictionary<'_>,
    target: &ParsedWordLookupTarget,
) -> Result<Vec<VlackuCard>, jbotci_interrupt::Interrupted> {
    // The caller shows the word's own card. Decomposition stays on that card.
    let options = parsed_word_vlacku_options().with_data(data! {
        show_entry_decomposition: true,
    });
    dictionary_cards_for_lookup_target_with_options(
        dictionary,
        target,
        lookup_target_takes_lujvo_path(dictionary, target),
        &options,
        None,
    )
}
#[requires(!target.lookup_text.is_empty())]
#[expensive_requires(takes_lujvo_path == lookup_target_takes_lujvo_path(dictionary, target))]
#[ensures(ret.as_ref().is_ok_and(|cards| cards.len() <= options.count) || ret.is_err())]
fn dictionary_cards_for_lookup_target_with_options<'runtime>(
    dictionary: &Dictionary<'_>,
    target: &ParsedWordLookupTarget,
    takes_lujvo_path: bool,
    options: &VlackuSearchOptions,
    runtime: Option<&LujvoDecomposition<'runtime>>,
) -> Result<Vec<VlackuCard>, jbotci_interrupt::Interrupted> {
    // The target already holds the parsed word, so the lookup below reuses
    // that parse instead of reading the same text again. The memo shares one
    // runtime decomposition across the paged windows of a repeated lookup.
    let output = if takes_lujvo_path {
        cards_for_lujvo(
            dictionary,
            &target.lookup_text,
            target.word.as_ref(),
            runtime,
            options,
        )?
    } else {
        cards_for_valsi(
            dictionary,
            &target.lookup_text,
            target.word.as_ref(),
            runtime,
            options,
        )?
    };
    Ok(match output.outcome {
        VlackuOutcome::Invalid => Vec::new(),
        VlackuOutcome::Found | VlackuOutcome::ValidMissing => output.cards,
    })
}

#[requires(true)]
#[ensures(ret.count == usize::MAX)]
fn parsed_word_vlacku_options() -> VlackuSearchOptions {
    new!(VlackuSearchOptions {
        skip: 0,
        count: usize::MAX,
        word_types: Vec::new(),
        min_votes: None,
        min_similarity: None,
        decompose_lujvo: false,
        show_entry_decomposition: false,
        cancellation: CancellationToken::never(),
    })
}

#[requires(true)]
#[ensures(ret == (options.decompose_lujvo || options.show_entry_decomposition))]
fn shows_entry_decomposition(options: &VlackuSearchOptions) -> bool {
    options.decompose_lujvo || options.show_entry_decomposition
}

#[requires(true)]
#[ensures(true)]
fn dictionary_lookup_targets(word_like: &WordLike) -> Vec<ParsedWordLookupTarget> {
    let mut targets = Vec::new();
    push_dictionary_lookup_targets(word_like, &mut targets);
    targets
}

#[requires(true)]
#[ensures(true)]
fn push_dictionary_lookup_targets(word_like: &WordLike, targets: &mut Vec<ParsedWordLookupTarget>) {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => {
            push_word_lookup_target(word, targets);
        }
        data!(WordLike::QuotedWord { zo, word }) => {
            push_word_lookup_target(zo, targets);
            push_word_lookup_target(word, targets);
        }
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
            push_word_lookup_target(mahoi, targets);
            push_word_lookup_target(word, targets);
        }
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            closing_delimiter,
            ..
        }) => {
            push_word_lookup_target(zoi, targets);
            push_word_lookup_target(opening_delimiter, targets);
            push_word_lookup_target(closing_delimiter, targets);
        }
        data!(WordLike::QuotedWords {
            lohu,
            quoted_words,
            lehu,
        }) => {
            push_word_lookup_target(lohu, targets);
            for word in quoted_words {
                push_word_lookup_target(word, targets);
            }
            push_word_lookup_target(lehu, targets);
        }
        data!(WordLike::DelimitedWordQuote { marker, .. }) => {
            push_word_lookup_target(marker, targets);
        }
        data!(WordLike::ReplacementQuote { runs, lehai }) => {
            for run in runs {
                push_word_lookup_target(&run.marker, targets);
                for word in &run.words {
                    push_dictionary_lookup_targets(&word.word, targets);
                }
            }
            push_word_lookup_target(lehai, targets);
        }
        data!(WordLike::LerfuWord { .. }) | data!(WordLike::ZeiCompound { .. }) => {
            if let Some(target) = word_like_lookup_target(word_like) {
                targets.push(target);
            }
        }
    }
}

#[requires(true)]
#[ensures(targets.len() == old(targets.len()) + 1)]
fn push_word_lookup_target(word: &Word, targets: &mut Vec<ParsedWordLookupTarget>) {
    targets.push(new!(ParsedWordLookupTarget {
        lookup_text: word_lookup_text(word),
        word_key: Some(word.key()),
        word: Some(word.clone()),
        is_lujvo: word.kind() == WordKind::Lujvo,
        byte_start: word.span().byte_start,
        byte_end: word.span().byte_end,
        char_start: word.span().char_start,
        char_end: word.span().char_end,
    }));
}

#[requires(true)]
#[ensures(true)]
fn word_like_lookup_target(word_like: &WordLike) -> Option<ParsedWordLookupTarget> {
    let lookup_text = word_like_lookup_text(word_like)?;
    let spans = word_like.source_spans();
    let first = spans.first()?;
    let mut byte_start = first.byte_start;
    let mut byte_end = first.byte_end;
    let mut char_start = first.char_start;
    let mut char_end = first.char_end;
    for span in spans.iter().skip(1) {
        byte_start = byte_start.min(span.byte_start);
        byte_end = byte_end.max(span.byte_end);
        char_start = char_start.min(span.char_start);
        char_end = char_end.max(span.char_end);
    }
    Some(new!(ParsedWordLookupTarget {
        lookup_text,
        word_key: None,
        word: None,
        is_lujvo: matches!(word_like.as_data(), data!(WordLike::ZeiCompound { .. })),
        byte_start,
        byte_end,
        char_start,
        char_end,
    }))
}

/// Return the canonical dictionary lookup spelling for one morphology word.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
pub fn word_like_lookup_text(word_like: &WordLike) -> Option<String> {
    word_like_lookup_text_cancellable(word_like, &CancellationToken::never())
        .expect("a never-cancelled token cannot interrupt word lookup spelling")
}

#[requires(true)]
#[ensures(
    ret.as_ref()
        .is_ok_and(|value| value.as_ref().is_none_or(|text| !text.is_empty()))
        || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn word_like_lookup_text_cancellable(
    word_like: &WordLike,
    cancellation: &CancellationToken,
) -> Result<Option<String>, jbotci_interrupt::Interrupted> {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => Ok(Some(word_lookup_text(word))),
        data!(WordLike::LerfuWord { base, .. }) => {
            cancellation.check()?;
            letteral_lookup_text_cancellable(base, cancellation)
        }
        data!(WordLike::ZeiCompound { left, right, .. }) => {
            cancellation.check()?;
            let Some(left_text) = word_like_lookup_text_cancellable(left, cancellation)? else {
                return Ok(None);
            };
            Ok(Some(format!("{left_text} zei {}", word_lookup_text(right))))
        }
        data!(WordLike::QuotedWord { .. })
        | data!(WordLike::SelmahoQuotedWord { .. })
        | data!(WordLike::DelimitedNonLojbanQuote { .. })
        | data!(WordLike::ReplacementQuote { .. })
        | data!(WordLike::QuotedWords { .. })
        | data!(WordLike::DelimitedWordQuote { .. }) => Ok(None),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn word_lookup_text(word: &Word) -> String {
    canonicalize_text(word.phonemes().as_str())
}

#[requires(true)]
#[ensures(
    ret.as_ref()
        .is_ok_and(|value| value.as_ref().is_none_or(|text| !text.is_empty()))
        || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn letteral_lookup_text_cancellable(
    base: &WordLike,
    cancellation: &CancellationToken,
) -> Result<Option<String>, jbotci_interrupt::Interrupted> {
    let Some(base_text) = word_like_lookup_text_cancellable(base, cancellation)? else {
        return Ok(None);
    };
    let normalized = normalize_lookup_query_cancellable(&base_text, cancellation)?;
    let mut chars = normalized.chars();
    let Some(first) = chars.next() else {
        return Ok(None);
    };
    if chars.next().is_none() {
        if is_lojban_consonant(first) {
            return Ok(Some(format!("{first}y")));
        }
        if is_lojban_vowel(first) {
            return Ok(Some(format!("{first}bu")));
        }
    }
    Ok(Some(format!("{normalized} bu")))
}

/// Source expansion needs one plain word. Other morphology errors stay
/// "not one word", which is `Ok(None)` from `lex_single_word_shape`.
/// The word's own region cache travels with it so a later lujvo plan reuses
/// it instead of recognizing the key text again.
#[requires(true)]
#[ensures(true)]
fn lexical_word_for_source_expansion(
    query: &str,
    cancellation: &CancellationToken,
) -> Result<(Option<Word>, Option<MorphologyRecognitionCache>), jbotci_interrupt::Interrupted> {
    let options = MorphologyOptions::default().with_cancellation(cancellation);
    match lex_single_word_shape_with_cache(query, &options) {
        (Ok(Some(word)), regions) => {
            let span = word.span();
            let cache = warm_cache_for_span(&regions, span.byte_start, span.byte_end).cloned();
            Ok((Some(word), cache))
        }
        (Ok(None), _) => Ok((None, None)),
        (Err(error), _) if error.is_interrupted() => Err(jbotci_interrupt::Interrupted),
        (Err(_), _) => Ok((None, None)),
    }
}

/// One headword parse answering validity, key matching, and morphology.
///
/// A stored headword needs one parse, not two or three: `lex_single_word_shape`
/// decides the single-word case and full modifier-aware segmentation decides
/// the rest, and the source-gap check applies to whichever spans that parse
/// found. `ValidSingleWord` carries the word; `ValidMultiWord` carries
/// nothing further because the gap check already passed.
#[invariant(::ValidSingleWord { word } => word.span().byte_start <= word.span().byte_end)]
#[derive(Debug, Clone)]
enum HeadwordAnalysis {
    ValidSingleWord { word: Word },
    ValidMultiWord,
    Invalid,
}

impl HeadwordAnalysis {
    /// The headword when it is one valid word with clean source gaps.
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self.as_data(), data!(HeadwordAnalysis::ValidSingleWord { word: _ })))]
    fn single_word(&self) -> Option<&Word> {
        match self.as_data() {
            data!(HeadwordAnalysis::ValidSingleWord { word }) => Some(word),
            data!(HeadwordAnalysis::ValidMultiWord) | data!(HeadwordAnalysis::Invalid) => None,
        }
    }

    /// Whether the headword has usable morphology: one of the valid cases.
    #[requires(true)]
    #[ensures(ret == !matches!(self.as_data(), data!(HeadwordAnalysis::Invalid)))]
    fn has_morphology(&self) -> bool {
        !matches!(self.as_data(), data!(HeadwordAnalysis::Invalid))
    }
}

/// Reuse a query parse for an exact entry instead of analyzing the headword
/// again.
///
/// When the entry word is the same text this request already parsed into
/// `word`, that parse answers the headword analysis: one valid word with
/// clean gaps. The word must span the whole parsed text: a caller can hand a
/// word parsed from other text (a lookup target keeps its buffer span), and
/// only a span of the parsed text itself answers for it. The gap check runs
/// on the parsed span, so separator noise still fails the whole analysis.
/// Anything else falls back to analyzing the headword, which parses it once.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|analysis| match analysis.as_data() {
    data!(HeadwordAnalysis::ValidSingleWord { word }) => {
        word.span().byte_start == 0
            && word.span().byte_end == parsed_text.len()
            && entry_word.len() == parsed_text.len()
    }
    _ => false,
}))]
fn headword_for_parsed_text(
    entry_word: &str,
    word: &Word,
    parsed_text: &str,
) -> Option<HeadwordAnalysis> {
    if entry_word != parsed_text {
        return None;
    }
    let span = word.span();
    if span.byte_start != 0 || span.byte_end != parsed_text.len() {
        return None;
    }
    if headword_gaps_are_lojban_orthography(entry_word, std::slice::from_ref(span)) {
        Some(new!(HeadwordAnalysis::ValidSingleWord {
            word: word.clone()
        }))
    } else {
        None
    }
}

/// Analyze one stored headword once for validity, key matching, and
/// morphology. Gaps fail the whole analysis because every consumer treats
/// separator noise as invalid.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn analyze_headword_cancellable(
    headword: &str,
    cancellation: &CancellationToken,
) -> Result<HeadwordAnalysis, jbotci_interrupt::Interrupted> {
    let (analysis, _) = exact_query_analysis(headword, cancellation)?;
    match analysis.into_data() {
        data!(ExactQueryAnalysis::SingleWord { raw_word, .. }) => {
            if headword_gaps_are_lojban_orthography_cancellable(
                headword,
                std::slice::from_ref(raw_word.span()),
                cancellation,
            )? {
                Ok(new!(HeadwordAnalysis::ValidSingleWord { word: raw_word }))
            } else {
                Ok(new!(HeadwordAnalysis::Invalid))
            }
        }
        data!(ExactQueryAnalysis::Segmented(segmentation)) => {
            let segmentation = segmentation.into_data();
            if headword_gaps_are_lojban_orthography_cancellable(
                headword,
                &segmentation.source_spans,
                cancellation,
            )? {
                Ok(new!(HeadwordAnalysis::ValidMultiWord))
            } else {
                Ok(new!(HeadwordAnalysis::Invalid))
            }
        }
        data!(ExactQueryAnalysis::EmptyOrTerminated) | data!(ExactQueryAnalysis::Rejected) => {
            Ok(new!(HeadwordAnalysis::Invalid))
        }
    }
}

#[requires(true)]
#[ensures(ret.kind == word.kind())]
fn word_identity(word: &Word) -> WordKey {
    let phonemes = word
        .phonemes()
        .render(jbotci_morphology::PhonemeRenderOptions {
            mark_stress: jbotci_morphology::StressMark::None,
            ..Default::default()
        })
        .chars()
        .filter(|ch| *ch != ',')
        .collect();
    new!(WordKey {
        kind: word.kind(),
        phonemes: jbotci_morphology::Phonemes::from_canonical(phonemes)
            .expect("a valid word has non-empty canonical phonemes"),
    })
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn cards_for_valsi<'runtime>(
    dictionary: &Dictionary<'_>,
    query: &str,
    parsed_word: Option<&Word>,
    runtime: Option<&LujvoDecomposition<'runtime>>,
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    let raw_query = query;
    if vlacku_exact_query_is_pattern_cancellable(query, &options.cancellation)? {
        return cards_for_valsi_pattern(dictionary, query, options);
    }

    // Query validity comes only from the typed text. This scan precedes lookup
    // so the caller's cancellation flag can stop a long query. One request
    // parses the query once: a caller that already parsed the text hands the
    // word over, otherwise the analysis below is that parse. The cache travels
    // with the word so the lujvo plan reuses the warm tables instead of
    // parsing the text again.
    // A caller can hand a word parsed from other text (a lookup target keeps
    // its buffer span). Only a word this request parsed itself answers for
    // an exact entry's headword.
    let own_query_word = parsed_word.is_none();
    let (analysis, cache) = match parsed_word {
        Some(word) => (ExactQueryAnalysis::for_word(word), None),
        None => exact_query_analysis(raw_query, &options.cancellation)?,
    };
    let (raw_words, raw_exemption, rejected_query) = match analysis.as_data() {
        data!(ExactQueryAnalysis::SingleWord {
            segmentation,
            raw_word,
        }) => (
            Some(segmentation),
            Some(new!(ExactVoteExemption::RawWord(raw_word.clone()))),
            false,
        ),
        data!(ExactQueryAnalysis::Segmented(segmentation)) => (Some(segmentation), None, false),
        data!(ExactQueryAnalysis::EmptyOrTerminated) => (None, None, false),
        data!(ExactQueryAnalysis::Rejected) => (None, None, true),
    };
    let (key, rejection) = match LookupKey::from_typed_cancellable(query, &options.cancellation)? {
        Ok(key) => (key, None),
        Err(error) => {
            let Some(key) = stored_key_for_rejected_exact_query_cancellable(
                dictionary,
                raw_query,
                ExactStoredLookup::Headword,
                &options.cancellation,
            )?
            else {
                return Ok(rejected_lookup_output(query, &error));
            };
            (key, Some(error))
        }
    };
    let query = key.as_str();
    // Case B of the vote exemption reads the key with the morphology and
    // keeps the word it found, so the lujvo plan can reuse that parse
    // instead of reading the key again. A rejected query already failed
    // `lex_single_word_shape` on the raw text, so the exemption reads the
    // key only when it differs from the raw text.
    let (lexical_word, case_b_word, case_b_cache): (
        Option<ExactVoteExemption>,
        Option<Word>,
        Option<MorphologyRecognitionCache>,
    ) = match raw_exemption {
        Some(exemption) => (Some(exemption), None, None),
        None if rejected_query
            && options.min_votes.is_some()
            && rejection.is_none()
            && !query.contains(' ')
            && query != raw_query =>
        {
            match lexical_word_for_source_expansion(query, &options.cancellation)? {
                (Some(word), word_cache) => (
                    Some(new!(ExactVoteExemption::KeyWord(word_identity(&word)))),
                    Some(word),
                    word_cache,
                ),
                (None, _) => (None, None, None),
            }
        }
        None => (None, None, None),
    };
    // The analysis already segmented the raw text and found no words. A key
    // that normalizes to the same text would answer the same, so only a
    // different key text parses again. A tripped flag still parses, so the
    // interruption keeps propagating instead of turning into a result.
    let key_words = if raw_words.is_none()
        && query.contains(' ')
        && (query != raw_query || options.cancellation.is_cancelled_entry())
    {
        exact_query_words(query, &options.cancellation)?
    } else {
        None
    };
    let lookup_words = raw_words.or(key_words.as_ref());
    // The word and cache handed to the lujvo plan. The analysis already
    // attached the right cache to a single word: the lex cache, or the
    // region cache of a single word reduced from a longer text. The
    // vote-exempt key word arrives with its own parse below. Anything else
    // decomposes from text or not at all.
    let (parsed_word, parsed_cache): (Option<Word>, Option<MorphologyRecognitionCache>) =
        match parsed_word {
            Some(word) => (Some(word.clone()), None),
            None => match single_segmentation_word(lookup_words) {
                Some(word) => (Some(word.clone()), cache),
                None => (None, None),
            },
        };
    // The exact-entry headwords below borrow the key word, so the plan
    // takes a clone and the original stays in place.
    let parsed_word = parsed_word.or(case_b_word.clone());
    let parsed_cache = parsed_cache.or(case_b_cache);
    let diagnostic = exact_query_diagnostic(raw_query, rejection.as_ref(), raw_words.is_none());
    let classification = match raw_words.as_ref() {
        Some(words) => classify_exact_words_cancellable(
            &words.words,
            query,
            Some(words),
            &options.cancellation,
        )?,
        None => None,
    };
    let entries = if rejection.is_some() {
        dictionary
            .words_with_stored_spelling_cancellable(raw_query, &options.cancellation)?
            .collect::<Vec<_>>()
    } else {
        dictionary.lookup_words(&key).collect::<Vec<_>>()
    };
    if !entries.is_empty() {
        // Owner ruling for #1130 (2026-11-27): a query with a space shows the
        // exact phrase match first, then the result for each word on its own
        // (`ma u` shows the headword `ma;u`, then `ma` and `u`).
        let words = if query.contains(' ') {
            match lookup_words {
                Some(words) => {
                    resolve_segmented_lookup(dictionary, &words.words, &options.cancellation)?
                        .unwrap_or_default()
                }
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let mut seen = HashSet::with_capacity(entries.len() + words.len());
        let mut work = WorkCounter::new();
        // An exact entry whose word is text this request already parsed
        // reuses that parse for its headword instead of analyzing the
        // headword again. Anything else parses on first read, so entries
        // the page never shows cost no parse.
        let exact_headword = |entry_word: &str| -> Option<HeadwordAnalysis> {
            match lexical_word.as_ref() {
                Some(lexical) if own_query_word => match lexical.as_data() {
                    data!(ExactVoteExemption::RawWord(word)) => {
                        headword_for_parsed_text(entry_word, word, raw_query)
                    }
                    data!(ExactVoteExemption::KeyWord(_)) => None,
                },
                Some(_) | None => None,
            }
            .or_else(|| {
                case_b_word
                    .as_ref()
                    .and_then(|word| headword_for_parsed_text(entry_word, word, query))
            })
        };
        let mut candidates = Vec::with_capacity(entries.len() + words.len());
        for entry in entries {
            let _ = work.poll(1, &options.cancellation)?;
            seen.insert(std::ptr::from_ref(entry));
            candidates.push(match exact_headword(entry.word) {
                Some(headword) => VlackuCandidate::entry_with_headword(entry, headword),
                None => VlackuCandidate::entry(entry),
            });
        }
        for entry in words {
            let _ = work.poll(1, &options.cancellation)?;
            if seen.insert(std::ptr::from_ref(entry)) {
                candidates.push(match exact_headword(entry.word) {
                    Some(headword) => VlackuCandidate::entry_with_headword(entry, headword),
                    None => VlackuCandidate::entry(entry),
                });
            }
        }
        let (cards, vote_filter_hid_results) = cards_with_optional_lujvo_sources(
            dictionary,
            query,
            candidates,
            options,
            SourceAdmission::WhenShown,
            lexical_word.as_ref(),
            parsed_word.as_ref(),
            parsed_cache.as_ref(),
            Some(raw_query),
            runtime,
        )?;
        let mut output = found_or_missing(cards);
        output.vote_filter_hid_results = vote_filter_hid_results;
        return Ok(with_query_diagnostic(output, diagnostic));
    }

    if let Some(words) = lookup_words
        && let Some(entries) =
            resolve_segmented_lookup(dictionary, &words.words, &options.cancellation)?
    {
        let mut candidates = Vec::with_capacity(entries.len());
        let mut work = WorkCounter::new();
        for entry in entries {
            let _ = work.poll(1, &options.cancellation)?;
            candidates.push(VlackuCandidate::entry(entry));
        }
        let (cards, vote_filter_hid_results) =
            cards_for_candidates(dictionary, candidates, options, false)?;
        let mut output = found_or_missing(cards);
        output.vote_filter_hid_results = vote_filter_hid_results;
        return Ok(with_query_diagnostic(output, diagnostic));
    }
    if raw_words.is_some() {
        return Ok(with_query_diagnostic(
            missing_exact_output(
                dictionary,
                query,
                raw_query,
                options,
                classification,
                lexical_word.as_ref(),
                parsed_word.as_ref(),
                parsed_cache.as_ref(),
                runtime,
            )?,
            diagnostic,
        ));
    }

    Ok(invalid_output(
        diagnostic.expect("an invalid query has a diagnostic"),
    ))
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn cards_for_rafsi(
    dictionary: &Dictionary<'_>,
    query: &str,
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    if vlacku_exact_query_is_pattern_cancellable(query, &options.cancellation)? {
        return cards_for_rafsi_pattern(dictionary, query, options);
    }

    let raw_query = query;
    let (key, rejection) = match LookupKey::from_typed_cancellable(query, &options.cancellation)? {
        Ok(key) => (key, None),
        Err(error) => {
            let Some(key) = stored_key_for_rejected_exact_query_cancellable(
                dictionary,
                raw_query,
                ExactStoredLookup::Rafsi,
                &options.cancellation,
            )?
            else {
                return Ok(rejected_lookup_output(query, &error));
            };
            (key, Some(error))
        }
    };
    let matches = if rejection.is_some() {
        dictionary
            .rafsi_with_stored_spelling_cancellable(raw_query, &options.cancellation)?
            .collect::<Vec<_>>()
    } else {
        dictionary.lookup_rafsi(&key).collect::<Vec<_>>()
    };
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    let mut work = WorkCounter::new();
    for matched in matches {
        let _ = work.poll(1, &options.cancellation)?;
        if seen.insert(matched.entry_index) {
            candidates.push(VlackuCandidate::entry(matched.entry));
        }
    }
    if key.is_empty() && candidates.is_empty() {
        return Ok(invalid_output(format!(
            "{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{raw_query}"
        )));
    }
    let (cards, vote_filter_hid_results) =
        cards_for_candidates(dictionary, candidates, options, false)?;
    let mut output = found_or_missing(cards);
    output.vote_filter_hid_results = vote_filter_hid_results;
    if let Some(error) = rejection {
        output.diagnostics = vec![invalid_lojban_word_message(raw_query, Some(&error))];
    }
    Ok(output)
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn cards_for_lujvo<'runtime>(
    dictionary: &Dictionary<'_>,
    query: &str,
    parsed_word: Option<&Word>,
    runtime_decomposition: Option<&LujvoDecomposition<'runtime>>,
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    let raw_query = query;
    // One request parses the query once. A caller that already parsed the
    // text hands the word over; otherwise the analysis below is that parse.
    // The cache travels with the word so the lujvo plan reuses the warm
    // tables instead of parsing the text again.
    // A caller can hand a word parsed from other text. Only a word this
    // request parsed itself answers for an exact entry's headword.
    let own_query_word = parsed_word.is_none();
    let (analysis, cache) = match parsed_word {
        Some(word) => (ExactQueryAnalysis::for_word(word), None),
        None => exact_query_analysis(raw_query, &options.cancellation)?,
    };
    // The word and cache handed to the lujvo plan. The analysis already
    // attached the right cache to a single word: the lex cache, or the
    // region cache of a single word reduced from a longer text.
    let (plan_word, plan_cache): (Option<Word>, Option<MorphologyRecognitionCache>) =
        match parsed_word {
            Some(word) => (Some(word.clone()), None),
            None => match analysis.single_word() {
                Some(word) => (Some(word.clone()), cache),
                None => (None, None),
            },
        };
    let raw_words = analysis.words();
    let (key, rejection) = match LookupKey::from_typed_cancellable(query, &options.cancellation)? {
        Ok(key) => (key, None),
        Err(error) => {
            let Some(key) = stored_key_for_rejected_exact_query_cancellable(
                dictionary,
                raw_query,
                ExactStoredLookup::Headword,
                &options.cancellation,
            )?
            else {
                return Ok(rejected_lookup_output(query, &error));
            };
            (key, Some(error))
        }
    };
    let query = key.as_str();
    let diagnostic = exact_query_diagnostic(raw_query, rejection.as_ref(), raw_words.is_none());
    let classification = match raw_words.as_ref() {
        Some(words) => classify_exact_words_cancellable(
            &words.words,
            query,
            Some(words),
            &options.cancellation,
        )?,
        None => None,
    };
    let mut exact_entries = if rejection.is_some() {
        dictionary
            .words_with_stored_spelling_cancellable(raw_query, &options.cancellation)?
            .collect::<Vec<_>>()
    } else {
        dictionary.lookup_words(&key).collect::<Vec<_>>()
    };
    // A stream modifier can leave one dictionary word even when the
    // original query is not itself a stored spelling. Use the same
    // morphology-based lookup as Valsi, without changing multiword queries.
    if exact_entries.is_empty()
        && rejection.is_none()
        && let Some(words) = raw_words.as_ref().filter(|words| words.words.len() == 1)
        && let Some(entries) =
            resolve_segmented_lookup(dictionary, &words.words, &options.cancellation)?
    {
        exact_entries = entries;
    }
    let lujvo_options = options.clone().with_data(data! { decompose_lujvo: true });
    if !exact_entries.is_empty() {
        // A lujvo lookup is about the word's parts, so its own card shows them
        // whether or not source words were asked for.
        let mut candidates: Vec<VlackuCandidate<'_>> = Vec::with_capacity(exact_entries.len());
        let mut work = WorkCounter::new();
        for entry in exact_entries {
            let _ = work.poll(1, &options.cancellation)?;
            // An exact entry for the queried word reuses the query parse
            // for its headword instead of analyzing the headword again.
            // Anything else parses on first read, so entries the page
            // never shows cost no parse.
            let headword = if own_query_word {
                plan_word
                    .as_ref()
                    .and_then(|word| headword_for_parsed_text(entry.word, word, raw_query))
            } else {
                None
            };
            candidates.push(new!(VlackuCandidate::Entry {
                entry,
                similarity: Some(1.0),
                decomposition: EntryDecomposition::Always,
                ignore_votes: false,
                headword: match headword {
                    Some(analysis) => std::sync::OnceLock::from(analysis),
                    None => std::sync::OnceLock::new(),
                },
            }));
        }
        let (cards, vote_filter_hid_results) = cards_with_optional_lujvo_sources(
            dictionary,
            query,
            candidates,
            &lujvo_options,
            SourceAdmission::Always,
            None,
            plan_word.as_ref(),
            plan_cache.as_ref(),
            Some(raw_query),
            runtime_decomposition,
        )?;
        let mut output = found_or_missing(cards);
        output.vote_filter_hid_results = vote_filter_hid_results;
        return Ok(with_query_diagnostic(output, diagnostic));
    }
    if raw_words.is_none() {
        return Ok(invalid_output(
            diagnostic.expect("an invalid query has a diagnostic"),
        ));
    }

    let owned_decomposition;
    let decomposition = match runtime_decomposition {
        Some(decomposition) => Some(decomposition),
        None => {
            owned_decomposition = decompose_query(
                dictionary,
                query,
                Some(raw_query),
                plan_word.as_ref(),
                plan_cache.as_ref(),
                &options.cancellation,
            )?;
            owned_decomposition.as_ref()
        }
    };
    let Some(classification) = classification else {
        return Ok(with_query_diagnostic(
            found_or_missing(Vec::new()),
            diagnostic,
        ));
    };
    let missing_card =
        unknown_card_cancellable(classification, decomposition, &options.cancellation)?;
    let (cards, vote_filter_hid_results) = cards_with_optional_lujvo_sources(
        dictionary,
        query,
        vec![new!(VlackuCandidate::Missing { card: missing_card })],
        &lujvo_options,
        SourceAdmission::Always,
        None,
        plan_word.as_ref(),
        plan_cache.as_ref(),
        Some(raw_query),
        decomposition,
    )?;
    Ok(with_query_diagnostic(
        VlackuSearchOutput {
            cards,
            outcome: VlackuOutcome::ValidMissing,
            diagnostics: Vec::new(),
            vote_filter_hid_results,
        },
        diagnostic,
    ))
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn cards_for_valsi_pattern(
    dictionary: &Dictionary<'_>,
    pattern: &str,
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    let compiled = match compile_exact_pattern_cancellable(pattern, &options.cancellation)? {
        Ok(compiled) => compiled,
        Err(message) => return Ok(invalid_output(message)),
    };
    let mut scratch = PatternScratch::empty();
    let stage = jbotci_interrupt::CancellationStage::new("search.valsi-pattern");
    let (cards, vote_filter_hid_results) = match &compiled {
        ExactPattern::Glob(glob) => cards_for_matching_raw_entries(
            dictionary,
            dictionary.pattern_index().iter(),
            stage,
            options,
            |entry, cancellation| {
                #[cfg(test)]
                record_pattern_entry_tested();
                if glob.matches_cancellable(
                    entry.word_key.searchable_text(),
                    &mut scratch,
                    cancellation,
                )? {
                    Ok(dictionary.entry_for_index(entry.entry_index))
                } else {
                    Ok(None)
                }
            },
        )?,
        ExactPattern::Regex(regex) => cards_for_matching_raw_entries(
            dictionary,
            dictionary.pattern_index().iter(),
            stage,
            options,
            |entry, cancellation| {
                #[cfg(test)]
                record_pattern_entry_tested();
                if regex.is_match_cancellable(
                    entry.word_key.searchable_text(),
                    &mut scratch,
                    cancellation,
                )? {
                    Ok(dictionary.entry_for_index(entry.entry_index))
                } else {
                    Ok(None)
                }
            },
        )?,
    };
    let mut output = found_or_missing(cards);
    output.vote_filter_hid_results = vote_filter_hid_results;
    Ok(output)
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn cards_for_rafsi_pattern(
    dictionary: &Dictionary<'_>,
    pattern: &str,
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    let compiled = match compile_exact_pattern_cancellable(pattern, &options.cancellation)? {
        Ok(compiled) => compiled,
        Err(message) => return Ok(invalid_output(message)),
    };
    let mut scratch = PatternScratch::empty();
    let mut rafsi_work = 0usize;
    let stage = jbotci_interrupt::CancellationStage::new("search.rafsi-pattern");
    let (cards, vote_filter_hid_results) = match &compiled {
        ExactPattern::Glob(glob) => cards_for_matching_raw_entries(
            dictionary,
            dictionary.pattern_index().iter(),
            stage,
            options,
            |entry, cancellation| {
                #[cfg(test)]
                record_pattern_entry_tested();
                for rafsi_key in entry.rafsi_keys {
                    rafsi_work += 1;
                    if rafsi_work >= WorkCounter::CHUNK {
                        rafsi_work = 0;
                        cancellation.check()?;
                    }
                    if glob.matches_cancellable(
                        rafsi_key.searchable_text(),
                        &mut scratch,
                        cancellation,
                    )? {
                        return Ok(dictionary.entry_for_index(entry.entry_index));
                    }
                }
                Ok(None)
            },
        )?,
        ExactPattern::Regex(regex) => cards_for_matching_raw_entries(
            dictionary,
            dictionary.pattern_index().iter(),
            stage,
            options,
            |entry, cancellation| {
                #[cfg(test)]
                record_pattern_entry_tested();
                for rafsi_key in entry.rafsi_keys {
                    rafsi_work += 1;
                    if rafsi_work >= WorkCounter::CHUNK {
                        rafsi_work = 0;
                        cancellation.check()?;
                    }
                    if regex.is_match_cancellable(
                        rafsi_key.searchable_text(),
                        &mut scratch,
                        cancellation,
                    )? {
                        return Ok(dictionary.entry_for_index(entry.entry_index));
                    }
                }
                Ok(None)
            },
        )?,
    };
    let mut output = found_or_missing(cards);
    output.vote_filter_hid_results = vote_filter_hid_results;
    Ok(output)
}

/// What a card will be built from, before it is built. Deciding which
/// results a page holds — filtering them, dropping the ones a lookup reached
/// twice, and cutting out the window — costs a list of these; reading an
/// entry's definition, notes, rafsi and decomposition into a card is the
/// expensive half, and it is done for the results the page shows and no
/// others. A word that is not in the dictionary carries its card already:
/// nothing was read to say it is missing.
#[invariant(::Entry => similarity.is_none_or(|value| value.is_finite()))]
#[invariant(::Missing => true)]
#[derive(Debug, Clone)]
enum VlackuCandidate<'dictionary> {
    Entry {
        entry: &'dictionary DictionaryEntry<'dictionary>,
        similarity: Option<f32>,
        decomposition: EntryDecomposition,
        ignore_votes: bool,
        /// The headword analysis, parsed on first read. Candidates are
        /// built before filtering and deduplication, so parsing here
        /// keeps duplicates and filtered-away entries from costing a
        /// parse. Card building and source expansion read this instead of
        /// parsing the headword again.
        headword: std::sync::OnceLock<HeadwordAnalysis>,
    },
    Missing {
        card: VlackuCard,
    },
}

/// Whether an entry's card shows what the word is built from.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryDecomposition {
    /// Only where the reader asked for source words.
    AsRequested,
    /// Always: the lookup is about the word's parts, so its card shows them
    /// whether or not source words were asked for.
    Always,
}

impl<'dictionary> VlackuCandidate<'dictionary> {
    /// An entry as the lookup found it. The headword parses on first read,
    /// so building more candidates than the page shows costs no parses.
    #[requires(true)]
    #[ensures(match ret.as_data() {
        data!(VlackuCandidate::Entry { similarity, ignore_votes, .. }) => similarity.is_some() && !*ignore_votes,
        data!(VlackuCandidate::Missing { .. }) => false,
    })]
    fn entry(entry: &'dictionary DictionaryEntry<'dictionary>) -> Self {
        new!(VlackuCandidate::Entry {
            entry,
            similarity: Some(1.0),
            decomposition: EntryDecomposition::AsRequested,
            ignore_votes: false,
            headword: std::sync::OnceLock::new(),
        })
    }

    /// An entry candidate whose headword a lookup already analyzed, so the
    /// headword text parses once for the lookup and its card.
    #[requires(true)]
    #[ensures(match ret.as_data() {
        data!(VlackuCandidate::Entry { ignore_votes, headword, .. }) => !*ignore_votes && headword.get().is_some(),
        data!(VlackuCandidate::Missing { .. }) => false,
    })]
    fn entry_with_headword(
        entry: &'dictionary DictionaryEntry<'dictionary>,
        headword: HeadwordAnalysis,
    ) -> Self {
        new!(VlackuCandidate::Entry {
            entry,
            similarity: Some(1.0),
            decomposition: EntryDecomposition::AsRequested,
            ignore_votes: false,
            headword: std::sync::OnceLock::from(headword),
        })
    }

    /// The analyzed headword, parsed on first read with `cancellation`.
    /// Candidates are built before filtering and deduplication, so an entry
    /// the page never shows never parses its headword.
    #[requires(true)]
    #[ensures(
        ret.as_ref().is_ok_and(|value| {
            value.is_some() == matches!(self.as_data(), data!(VlackuCandidate::Entry { .. }))
        }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
    )]
    fn headword_cancellable(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Option<&HeadwordAnalysis>, jbotci_interrupt::Interrupted> {
        match self.as_data() {
            data!(VlackuCandidate::Entry {
                entry,
                headword,
                ..
            }) => Ok(Some(Self::analyzed_headword_cancellable(
                headword,
                entry.word,
                cancellation,
            )?)),
            data!(VlackuCandidate::Missing { .. }) => Ok(None),
        }
    }

    /// The headword analysis for a candidate's entry, parsed on first
    /// read. Cards and filter decisions share this one source instead
    /// of parsing the headword again each.
    #[requires(true)]
    #[ensures(
        ret.as_ref().is_ok_and(|value| {
            headword.get().is_some_and(|stored| std::ptr::eq(*value, stored))
        }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
    )]
    fn analyzed_headword_cancellable<'headword>(
        headword: &'headword std::sync::OnceLock<HeadwordAnalysis>,
        entry_word: &str,
        cancellation: &CancellationToken,
    ) -> Result<&'headword HeadwordAnalysis, jbotci_interrupt::Interrupted> {
        if let Some(stored) = headword.get() {
            return Ok(stored);
        }
        let analysis = analyze_headword_cancellable(entry_word, cancellation)?;
        let _ = headword.set(analysis);
        Ok(headword.get().expect("headword cell initialized"))
    }

    /// The same candidate with votes ignored. The owned form moves the
    /// headword cell instead of cloning it: a computed analysis keeps its
    /// single parse, and an empty cell stays empty.
    #[requires(true)]
    #[ensures(match ret.as_data() { data!(VlackuCandidate::Entry { ignore_votes, .. }) => *ignore_votes, data!(VlackuCandidate::Missing { .. }) => true })]
    fn exempted(self) -> Self {
        match self.into_data() {
            data!(VlackuCandidate::Entry {
                entry,
                similarity,
                decomposition,
                headword,
                ..
            }) => new!(VlackuCandidate::Entry {
                entry,
                similarity,
                decomposition,
                ignore_votes: true,
                headword,
            }),
            data!(VlackuCandidate::Missing { card }) => {
                new!(VlackuCandidate::Missing { card })
            }
        }
    }

    /// Whether the reader's filters keep this result. An entry is tested as
    /// itself; a missing word is tested through the card it carries, which is
    /// all there is of it.
    #[requires(true)]
    #[ensures(true)]
    fn passes(&self, options: &VlackuSearchOptions, similarity_mode: bool) -> bool {
        match self.as_data() {
            data!(VlackuCandidate::Entry {
                entry,
                similarity,
                ignore_votes,
                ..
            }) => dictionary_entry_passes_vlacku_filters_with_min_votes(
                entry,
                options,
                *similarity,
                similarity_mode,
                if *ignore_votes {
                    None
                } else {
                    options.min_votes
                },
            ),
            data!(VlackuCandidate::Missing { card }) => {
                passes_filters(card, options, similarity_mode)
            }
        }
    }

    /// The parts this result's card will show, which is what the reader's
    /// options and the lookup's own rule decide between them.
    #[requires(true)]
    #[ensures(true)]
    fn shown_decomposition(
        &self,
        dictionary: &'dictionary Dictionary<'dictionary>,
        options: &VlackuSearchOptions,
    ) -> Option<&'dictionary DictionaryLujvoEntry<'dictionary>> {
        match self.as_data() {
            data!(VlackuCandidate::Entry {
                entry,
                decomposition,
                ..
            }) => (*decomposition == EntryDecomposition::Always
                || shows_entry_decomposition(options))
            .then(|| dictionary_lujvo_decomposition_for_entry(dictionary, entry))
            .flatten(),
            data!(VlackuCandidate::Missing { .. }) => None,
        }
    }

    /// Whether these two would show the same result. A lookup reaches the
    /// same entry more than once — a source word repeated in a decomposition,
    /// a decomposition source that is also the exact match — and the same
    /// entry shown the same way is one result, not two. What "the same way"
    /// means is what the two cards would carry, not how each was reached: two
    /// candidates for one entry that differ only in a rule the reader's
    /// options make moot are one result.
    #[requires(true)]
    #[ensures(true)]
    fn is_same_result_as(
        &self,
        other: &Self,
        dictionary: &'dictionary Dictionary<'dictionary>,
        options: &VlackuSearchOptions,
    ) -> bool {
        match (self.as_data(), other.as_data()) {
            (
                data!(VlackuCandidate::Entry {
                    entry,
                    similarity,
                    ..
                }),
                data!(VlackuCandidate::Entry {
                    entry: other_entry,
                    similarity: other_similarity,
                    ..
                }),
            ) => {
                std::ptr::eq(*entry, *other_entry)
                    && similarity == other_similarity
                    && match (
                        self.shown_decomposition(dictionary, options),
                        other.shown_decomposition(dictionary, options),
                    ) {
                        (Some(shown), Some(other_shown)) => std::ptr::eq(shown, other_shown),
                        (None, None) => true,
                        _ => false,
                    }
            }
            (
                data!(VlackuCandidate::Missing { card }),
                data!(VlackuCandidate::Missing { card: other_card }),
            ) => card == other_card,
            _ => false,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    fn into_card_cancellable(
        self,
        dictionary: &Dictionary<'dictionary>,
        decompose_lujvo: bool,
        cancellation: &CancellationToken,
    ) -> Result<VlackuCard, jbotci_interrupt::Interrupted> {
        match self.into_data() {
            data!(VlackuCandidate::Entry {
                entry,
                similarity,
                decomposition: EntryDecomposition::AsRequested,
                headword,
                ..
            }) => {
                let analysis =
                    Self::analyzed_headword_cancellable(&headword, entry.word, cancellation)?;
                dictionary_entry_card_with_analysis_cancellable(
                    dictionary,
                    entry,
                    similarity,
                    decompose_lujvo,
                    analysis,
                    cancellation,
                )
            }
            data!(VlackuCandidate::Entry {
                entry,
                similarity,
                decomposition: EntryDecomposition::Always,
                headword,
                ..
            }) => {
                let analysis =
                    Self::analyzed_headword_cancellable(&headword, entry.word, cancellation)?;
                entry_card_with_dictionary_decomposition_cancellable(
                    dictionary,
                    entry,
                    similarity,
                    dictionary_lujvo_decomposition_for_entry(dictionary, entry),
                    analysis,
                    cancellation,
                )
            }
            data!(VlackuCandidate::Missing { card }) => {
                #[cfg(test)]
                record_card_finished();
                Ok(card)
            }
        }
    }
}

/// Add to `target` the results of `source` it does not already show. A
/// lookup that gathers a word's parts reaches the same entry more than once —
/// a source word repeated in a decomposition, a source that is also the exact
/// match — and offering it twice would be offering one result twice. Results
/// a lookup found in its own right are not compared this way: a word that
/// segments into the same word twice has two of them, and says so.
#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn extend_unique_candidates<'dictionary>(
    target: &mut Vec<VlackuCandidate<'dictionary>>,
    source: impl IntoIterator<Item = VlackuCandidate<'dictionary>>,
    dictionary: &'dictionary Dictionary<'dictionary>,
    options: &VlackuSearchOptions,
) -> Result<(), jbotci_interrupt::Interrupted> {
    let mut work = WorkCounter::new();
    for candidate in source {
        let _ = work.poll(1, &options.cancellation)?;
        let mut duplicate = false;
        for existing in target.iter() {
            let _ = work.poll(1, &options.cancellation)?;
            if existing.is_same_result_as(&candidate, dictionary, options) {
                duplicate = true;
                break;
            }
        }
        if !duplicate {
            target.push(candidate);
        }
    }
    Ok(())
}

/// The cards one page of a lookup's results holds: the reader's filters, then
/// the window, and only then the cards. The flag tells whether the vote
/// filter hid every result of this page: without `min_votes` the same
/// window would hold a card. An empty page evaluates every candidate, so
/// the flag is exact exactly when a caller would read it.
#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|(cards, _)| cards.len() <= options.count)
        || (ret.is_err() && options.cancellation.is_cancelled_uninstrumented())
)]
fn cards_for_candidates<'dictionary>(
    dictionary: &'dictionary Dictionary<'dictionary>,
    candidates: Vec<VlackuCandidate<'dictionary>>,
    options: &VlackuSearchOptions,
    similarity_mode: bool,
) -> Result<(Vec<VlackuCard>, bool), jbotci_interrupt::Interrupted> {
    let unfiltered = options.min_votes.is_some().then(|| {
        options.clone().with_data(data! {
            min_votes: None
        })
    });
    // Survivors of every filter but the vote filter, up to one past the
    // skipped prefix: that many proves the unfiltered window is non-empty.
    // Dropping the vote filter only admits more results, so a kept
    // candidate counts here too.
    let mut unfiltered_count = 0usize;
    let mut skipped = 0usize;
    let mut window = Vec::new();
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "search.candidates",
        ));
        for candidate in candidates {
            options.cancellation.check()?;
            #[cfg(test)]
            record_candidate_tested();
            let keep = candidate.passes(options, similarity_mode);
            if unfiltered
                .as_ref()
                .is_some_and(|unfiltered| candidate.passes(unfiltered, similarity_mode))
                && unfiltered_count <= options.skip
            {
                unfiltered_count += 1;
            }
            if !keep {
                continue;
            }
            if skipped < options.skip {
                skipped += 1;
                continue;
            }
            window.push(candidate);
            if window.len() == options.count {
                break;
            }
        }
    }
    for candidate in &window {
        options.cancellation.check()?;
        let _ = candidate.headword_cancellable(&options.cancellation)?;
    }
    let mut cards = Vec::with_capacity(window.len());
    {
        let _cards_stage =
            jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("search.cards"));
        let decompose = shows_entry_decomposition(options);
        for candidate in window {
            options.cancellation.check()?;
            #[cfg(test)]
            record_card_built();
            cards.push(candidate.into_card_cancellable(
                dictionary,
                decompose,
                &options.cancellation,
            )?);
        }
    }
    let empty = cards.is_empty();
    // A zero-size page holds nothing by request, not by vote.
    Ok((
        cards,
        empty && options.count >= 1 && unfiltered_count > options.skip,
    ))
}

#[inline]
#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|(cards, _)| cards.len() <= options.count)
        || (ret.is_err() && options.cancellation.is_cancelled_uninstrumented())
)]
fn cards_for_matching_raw_entries<'dictionary, Raw>(
    dictionary: &Dictionary<'dictionary>,
    raw_items: impl IntoIterator<Item = Raw>,
    stage: jbotci_interrupt::CancellationStage,
    options: &VlackuSearchOptions,
    match_raw: impl FnMut(
        Raw,
        &CancellationToken,
    ) -> Result<
        Option<&'dictionary DictionaryEntry<'dictionary>>,
        jbotci_interrupt::Interrupted,
    >,
) -> Result<(Vec<VlackuCard>, bool), jbotci_interrupt::Interrupted> {
    cards_for_matching_raw_entries_with_builder(
        raw_items,
        stage,
        options,
        match_raw,
        |entry, analysis, cancellation| {
            dictionary_entry_card_with_analysis_cancellable(
                dictionary,
                entry,
                Some(1.0),
                options.decompose_lujvo,
                analysis,
                cancellation,
            )
        },
    )
}

/// Whether an entry passes every filter but the vote filter.
#[requires(true)]
#[ensures(true)]
fn dictionary_entry_passes_without_votes(
    entry: &DictionaryEntry<'_>,
    options: &VlackuSearchOptions,
    similarity: Option<f32>,
    similarity_mode: bool,
) -> bool {
    dictionary_entry_passes_vlacku_filters_with_min_votes(
        entry,
        options,
        similarity,
        similarity_mode,
        None,
    )
}

#[inline]
#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|(cards, _)| cards.len() <= options.count)
        || (ret.is_err() && options.cancellation.is_cancelled_uninstrumented())
)]
fn cards_for_matching_raw_entries_with_builder<'dictionary, Raw>(
    raw_items: impl IntoIterator<Item = Raw>,
    stage: jbotci_interrupt::CancellationStage,
    options: &VlackuSearchOptions,
    mut match_raw: impl FnMut(
        Raw,
        &CancellationToken,
    ) -> Result<
        Option<&'dictionary DictionaryEntry<'dictionary>>,
        jbotci_interrupt::Interrupted,
    >,
    mut build_card: impl FnMut(
        &'dictionary DictionaryEntry<'dictionary>,
        &HeadwordAnalysis,
        &CancellationToken,
    ) -> Result<VlackuCard, jbotci_interrupt::Interrupted>,
) -> Result<(Vec<VlackuCard>, bool), jbotci_interrupt::Interrupted> {
    // Raw items poll before matching, filtering, and skipping, so zero-match
    // and deeply skipped or filtered pattern walks check the flag on every
    // dictionary entry. Filtering reads the entry in place; building a card is
    // the expensive half and runs only for the window.
    let unfiltered = options.min_votes.is_some();
    // Survivors of every filter but the vote filter, up to one past the
    // skipped prefix: that many proves the unfiltered window is non-empty.
    // Dropping the vote filter only admits more results, so a kept entry
    // counts here too.
    let mut unfiltered_count = 0usize;
    let mut skipped = 0usize;
    let mut window = Vec::new();
    {
        let _stage = jbotci_interrupt::enter_stage(stage);
        for raw in raw_items {
            options.cancellation.check()?;
            let Some(entry) = match_raw(raw, &options.cancellation)? else {
                continue;
            };
            let keep = dictionary_entry_passes_vlacku_filters(entry, options, Some(1.0), false);
            if unfiltered
                && dictionary_entry_passes_without_votes(entry, options, Some(1.0), false)
                && unfiltered_count <= options.skip
            {
                unfiltered_count += 1;
            }
            if !keep {
                continue;
            }
            if skipped < options.skip {
                skipped += 1;
                continue;
            }
            window.push(entry);
            if window.len() == options.count {
                break;
            }
        }
    }
    let mut analyzed_window = Vec::with_capacity(window.len());
    for entry in window {
        options.cancellation.check()?;
        let analysis = analyze_headword_cancellable(entry.word, &options.cancellation)?;
        analyzed_window.push((entry, analysis));
    }
    let mut cards = Vec::with_capacity(analyzed_window.len());
    {
        let _cards_stage =
            jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("search.cards"));
        for (entry, analysis) in &analyzed_window {
            options.cancellation.check()?;
            #[cfg(test)]
            record_card_built();
            cards.push(build_card(entry, analysis, &options.cancellation)?);
        }
    }
    let empty = cards.is_empty();
    // A zero-size page holds nothing by request, not by vote.
    Ok((
        cards,
        empty && options.count >= 1 && unfiltered_count > options.skip,
    ))
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn cards_for_sound(
    dictionary: &Dictionary<'_>,
    query: &str,
    options: &VlackuSearchOptions,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    // Query preparation segments an unbracketed Lojban query. That scan is
    // the whole query, so it uses the caller's flag and stops before ranking.
    let query_sound = match sound_query_to_sequence(query, &options.cancellation) {
        Ok(sequence) => sequence,
        Err(error) if error.is_interrupted() => return Err(jbotci_interrupt::Interrupted),
        Err(error) => return Ok(invalid_output(error.to_string())),
    };

    // Preparation builds tables sized by the query. It loads the caller's
    // flag while it does that and returns before any dictionary comparison.
    let prepared_query = prepare_sound_query(&query_sound, &options.cancellation)?;
    let (mut scored, unfiltered) = {
        let _stage =
            jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("search.rank"));
        rank_sound_entries(&prepared_query, dictionary, options)?
    };
    // Only the window becomes cards. Scored entries passed every filter, so
    // each one also survives without the vote filter; word-type survivors of
    // ranking join them below. The unfiltered window is non-empty exactly
    // when those survivors together reach past the skipped prefix.
    let full_scored_len = scored.len();
    retain_best_sound_scores(&mut scored, options.skip.saturating_add(options.count));

    let window_len = scored.len().saturating_sub(options.skip);
    let mut analyzed_window = Vec::with_capacity(window_len);
    for scored in scored.into_iter().skip(options.skip) {
        options.cancellation.check()?;
        let analysis = analyze_headword_cancellable(scored.entry.word, &options.cancellation)?;
        analyzed_window.push((scored, analysis));
    }
    let mut cards = Vec::with_capacity(analyzed_window.len());
    {
        let _cards_stage =
            jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("search.cards"));
        for (scored, analysis) in &analyzed_window {
            options.cancellation.check()?;
            #[cfg(test)]
            record_card_built();
            cards.push(dictionary_entry_card_with_analysis_cancellable(
                dictionary,
                scored.entry,
                Some(scored.similarity),
                options.decompose_lujvo,
                analysis,
                &options.cancellation,
            )?);
        }
    }
    // An empty page may still hide results behind the vote filter. Scored
    // entries already survived every filter; word-type survivors of ranking
    // get one similarity check each here, without re-ranking or rebuilding
    // any card. Counting stops one past the skipped prefix: that many proves
    // the same window without `min_votes` would hold a card. A zero-size
    // page holds nothing by request, not by vote.
    let vote_filter_hid_results = cards.is_empty() && options.count >= 1 && {
        let mut survivors = full_scored_len.min(options.skip.saturating_add(1));
        if survivors <= options.skip {
            let unfiltered_options = options.clone().with_data(data! {
                min_votes: None
            });
            let mut scratch = AlineSimilarityScratch::default();
            let _unfiltered_stage = jbotci_interrupt::enter_stage(
                jbotci_interrupt::CancellationStage::new("search.sound-unfiltered"),
            );
            for sound_entry in unfiltered {
                options.cancellation.check()?;
                #[cfg(test)]
                record_sound_unfiltered_scored();
                let similarity = prepared_query
                    .similarity_with_scratch(sound_entry.pronunciation_targets, &mut scratch)
                    as f32;
                let Some(entry) = dictionary.entries().get(sound_entry.entry_index.get()) else {
                    continue;
                };
                if dictionary_entry_passes_vlacku_filters(
                    entry,
                    &unfiltered_options,
                    Some(similarity),
                    true,
                ) {
                    survivors += 1;
                    if survivors > options.skip {
                        break;
                    }
                }
            }
        }
        survivors > options.skip
    };
    let mut output = found_or_missing(cards);
    output.vote_filter_hid_results = vote_filter_hid_results;
    Ok(output)
}

#[invariant(similarity.is_finite())]
#[derive(Debug, Clone, Copy)]
struct SoundScoreEntry<'dictionary> {
    entry_index: usize,
    similarity: f32,
    entry: &'dictionary DictionaryEntry<'dictionary>,
}

/// Score every sound-index entry against one prepared query.
///
/// Each comparison walks the whole query, so the cost grows with the query.
/// One load per entry stops before that comparison. A set flag drops every
/// score gathered so far.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|scored| scored.0.len() <= dictionary.sound_index().len()) || ret.is_err())]
fn rank_sound_entries<'dictionary>(
    prepared_query: &PreparedAlineQuery,
    dictionary: &'dictionary Dictionary<'dictionary>,
    options: &VlackuSearchOptions,
) -> Result<
    (
        Vec<SoundScoreEntry<'dictionary>>,
        Vec<&'dictionary DictionarySoundEntry<'dictionary>>,
    ),
    jbotci_interrupt::Interrupted,
> {
    let mut scratch = AlineSimilarityScratch::default();
    let entries = dictionary.entries();
    let sound_index = dictionary.sound_index();
    let mut scored = Vec::with_capacity(sound_index.len());
    // Entries that the word-type filter keeps but the vote filter drops.
    // Scoring them later decides the vote-filter flag without re-ranking.
    let mut unfiltered = Vec::new();
    let track_unfiltered = options.min_votes.is_some();
    for sound_entry in sound_index {
        if options.cancellation.is_cancelled() {
            return Err(jbotci_interrupt::Interrupted);
        }
        let Some(entry) = entries.get(sound_entry.entry_index.get()) else {
            continue;
        };
        if !dictionary_entry_passes_vlacku_entry_filters(entry, options) {
            if track_unfiltered
                && dictionary_entry_passes_without_votes(entry, options, None, false)
            {
                unfiltered.push(sound_entry);
            }
            continue;
        }
        // Count one table per entry that reaches scoring. The phonetic counter
        // records the cells written inside that table.
        #[cfg(test)]
        SOUND_RANK_TABLES.with(|tables| tables.set(tables.get().saturating_add(1)));
        let similarity = prepared_query
            .similarity_with_scratch(sound_entry.pronunciation_targets, &mut scratch)
            as f32;
        if dictionary_entry_passes_vlacku_filters(entry, options, Some(similarity), true) {
            scored.push(new!(SoundScoreEntry {
                entry_index: sound_entry.entry_index.get(),
                similarity,
                entry,
            }));
        }
    }
    Ok((scored, unfiltered))
}

#[cfg(test)]
thread_local! {
    static SOUND_RANK_TABLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PATTERN_ENTRIES_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static GLOB_NORMALIZE_CHUNKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static GLOB_ROW_CHUNKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static GLOB_DP_CHUNKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static REGEX_MATCH_CHUNKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SEGMENTED_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CANDIDATES_TESTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CARDS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CARDS_FINISHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SOUND_UNFILTERED_SCORED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OUTPUT_ITEMS_CONVERTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static HIR_STEP_STATE_BOUND_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static HIR_REV_STEP_STATE_BOUND_CALLS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    static HIR_FLATTEN_CONCAT_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Return similarity tables started since the last read, then reset to zero.
#[cfg(test)]
#[requires(true)]
#[ensures(ret == old(SOUND_RANK_TABLES.with(std::cell::Cell::get)))]
#[ensures(SOUND_RANK_TABLES.with(std::cell::Cell::get) == 0)]
fn take_sound_rank_tables() -> usize {
    SOUND_RANK_TABLES.with(|tables| tables.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_pattern_entry_tested() {
    PATTERN_ENTRIES_TESTED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(PATTERN_ENTRIES_TESTED.with(std::cell::Cell::get) == 0)]
fn take_pattern_entries_tested() -> usize {
    PATTERN_ENTRIES_TESTED.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_glob_normalize_chunk() {
    GLOB_NORMALIZE_CHUNKS.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(GLOB_NORMALIZE_CHUNKS.with(std::cell::Cell::get) == 0)]
fn take_glob_normalize_chunks() -> usize {
    GLOB_NORMALIZE_CHUNKS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_glob_row_chunk() {
    GLOB_ROW_CHUNKS.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(GLOB_ROW_CHUNKS.with(std::cell::Cell::get) == 0)]
fn take_glob_row_chunks() -> usize {
    GLOB_ROW_CHUNKS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_glob_dp_chunk() {
    GLOB_DP_CHUNKS.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(GLOB_DP_CHUNKS.with(std::cell::Cell::get) == 0)]
fn take_glob_dp_chunks() -> usize {
    GLOB_DP_CHUNKS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_regex_match_chunk() {
    REGEX_MATCH_CHUNKS.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(REGEX_MATCH_CHUNKS.with(std::cell::Cell::get) == 0)]
fn take_regex_match_chunks() -> usize {
    REGEX_MATCH_CHUNKS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_hir_step_state_bound_call(include_reverse_unicode_fanout: bool) {
    HIR_STEP_STATE_BOUND_CALLS.with(|count| count.set(count.get().saturating_add(1)));
    if include_reverse_unicode_fanout {
        HIR_REV_STEP_STATE_BOUND_CALLS.with(|count| count.set(count.get().saturating_add(1)));
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(HIR_STEP_STATE_BOUND_CALLS.with(std::cell::Cell::get) == 0)]
fn take_hir_step_state_bound_calls() -> usize {
    HIR_STEP_STATE_BOUND_CALLS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(HIR_REV_STEP_STATE_BOUND_CALLS.with(std::cell::Cell::get) == 0)]
fn take_hir_rev_step_state_bound_calls() -> usize {
    HIR_REV_STEP_STATE_BOUND_CALLS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_hir_flatten_concat_build() {
    HIR_FLATTEN_CONCAT_BUILDS.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(HIR_FLATTEN_CONCAT_BUILDS.with(std::cell::Cell::get) == 0)]
fn take_hir_flatten_concat_builds() -> usize {
    HIR_FLATTEN_CONCAT_BUILDS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_segmented_lookup() {
    SEGMENTED_LOOKUPS.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(SEGMENTED_LOOKUPS.with(std::cell::Cell::get) == 0)]
fn take_segmented_lookups() -> usize {
    SEGMENTED_LOOKUPS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_candidate_tested() {
    CANDIDATES_TESTED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(CANDIDATES_TESTED.with(std::cell::Cell::get) == 0)]
fn take_candidates_tested() -> usize {
    CANDIDATES_TESTED.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_card_built() {
    CARDS_BUILT.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(CARDS_BUILT.with(std::cell::Cell::get) == 0)]
fn take_cards_built() -> usize {
    CARDS_BUILT.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_card_finished() {
    CARDS_FINISHED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(CARDS_FINISHED.with(std::cell::Cell::get) == 0)]
fn take_cards_finished() -> usize {
    CARDS_FINISHED.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_sound_unfiltered_scored() {
    SOUND_UNFILTERED_SCORED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(SOUND_UNFILTERED_SCORED.with(std::cell::Cell::get) == 0)]
fn take_sound_unfiltered_scored() -> usize {
    SOUND_UNFILTERED_SCORED.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_output_item_converted() {
    OUTPUT_ITEMS_CONVERTED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(OUTPUT_ITEMS_CONVERTED.with(std::cell::Cell::get) == 0)]
fn take_output_items_converted() -> usize {
    OUTPUT_ITEMS_CONVERTED.with(|count| count.replace(0))
}

#[requires(true)]
#[ensures(scored.len() <= count)]
fn retain_best_sound_scores<'dictionary>(
    scored: &mut Vec<SoundScoreEntry<'dictionary>>,
    count: usize,
) {
    if scored.len() > count {
        scored.select_nth_unstable_by(count, compare_sound_score);
        scored.truncate(count);
    }
    scored.sort_by(compare_sound_score);
}

#[requires(true)]
#[ensures(matches!(ret, std::cmp::Ordering::Less | std::cmp::Ordering::Equal | std::cmp::Ordering::Greater))]
fn compare_sound_score(
    left: &SoundScoreEntry<'_>,
    right: &SoundScoreEntry<'_>,
) -> std::cmp::Ordering {
    compare_similarity_then_index(
        (left.entry_index, left.similarity.into()),
        (right.entry_index, right.similarity.into()),
    )
}

#[requires(true)]
#[ensures(true)]
fn found_or_missing(cards: Vec<VlackuCard>) -> VlackuSearchOutput {
    let outcome = if cards.is_empty() {
        VlackuOutcome::ValidMissing
    } else {
        VlackuOutcome::Found
    };
    VlackuSearchOutput {
        cards,
        outcome,
        diagnostics: Vec::new(),
        vote_filter_hid_results: false,
    }
}

#[requires(true)]
#[ensures(ret.outcome == VlackuOutcome::Invalid)]
fn invalid_output(message: String) -> VlackuSearchOutput {
    VlackuSearchOutput {
        cards: Vec::new(),
        outcome: VlackuOutcome::Invalid,
        diagnostics: vec![message],
        vote_filter_hid_results: false,
    }
}

/// The output for an exact query that the key rule rejects.
///
/// A rejected character is named. A query with no searchable character keeps
/// the plain message.
#[requires(true)]
#[ensures(ret.outcome == VlackuOutcome::Invalid)]
fn rejected_lookup_output(query: &str, error: &LookupPatternError) -> VlackuSearchOutput {
    invalid_output(invalid_lojban_word_message(query, Some(error)))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn invalid_lojban_word_message(query: &str, error: Option<&LookupPatternError>) -> String {
    match error.filter(|error| error.invalid_character().is_some()) {
        Some(error) => format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query} ({error})"),
        None => format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}"),
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExactStoredLookup {
    Headword,
    Rafsi,
}

/// Find the stored key for an exact raw spelling after the typed rule rejects it.
/// The caller must retain the typed error as a diagnostic. No other lookup kind
/// uses this fallback, and a normalized collision without the raw spelling misses.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|result| {
        result.as_ref().is_some_and(|key| {
            *key == LookupKey::from_stored(query)
                && match kind {
                    ExactStoredLookup::Headword => {
                        dictionary.words_with_stored_spelling(query).next().is_some()
                    }
                    ExactStoredLookup::Rafsi => {
                        dictionary.rafsi_with_stored_spelling(query).next().is_some()
                    }
                }
        }) || result.is_none()
    }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn stored_key_for_rejected_exact_query_cancellable(
    dictionary: &Dictionary<'_>,
    query: &str,
    kind: ExactStoredLookup,
    cancellation: &CancellationToken,
) -> Result<Option<LookupKey>, jbotci_interrupt::Interrupted> {
    let key = LookupKey::from_stored_cancellable(query, cancellation)?;
    let found = match kind {
        ExactStoredLookup::Headword => dictionary
            .words_with_stored_spelling_cancellable(query, cancellation)?
            .next()
            .is_some(),
        ExactStoredLookup::Rafsi => dictionary
            .rafsi_with_stored_spelling_cancellable(query, cancellation)?
            .next()
            .is_some(),
    };
    Ok(found.then_some(key))
}

#[requires(true)]
#[ensures(ret.is_some() == (rejection.is_some() || words_missing))]
fn exact_query_diagnostic(
    query: &str,
    rejection: Option<&LookupPatternError>,
    words_missing: bool,
) -> Option<String> {
    if rejection.is_some() || words_missing {
        Some(invalid_lojban_word_message(query, rejection))
    } else {
        None
    }
}

#[requires(true)]
#[ensures(ret.diagnostics.len() <= old(output.diagnostics.len()) + 1)]
fn with_query_diagnostic(
    mut output: VlackuSearchOutput,
    diagnostic: Option<String>,
) -> VlackuSearchOutput {
    output.diagnostics.extend(diagnostic);
    output
}

#[requires(true)]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|output| options.decompose_lujvo
        || output.cards.iter().all(|card| card.decomposition.is_empty()))
        || ret.is_err()
)]
fn missing_exact_output<'runtime>(
    dictionary: &Dictionary<'_>,
    query: &str,
    raw_query: &str,
    options: &VlackuSearchOptions,
    classification: Option<WordClassification>,
    lexical_word: Option<&ExactVoteExemption>,
    parsed_word: Option<&Word>,
    parsed_cache: Option<&MorphologyRecognitionCache>,
    runtime: Option<&LujvoDecomposition<'runtime>>,
) -> Result<VlackuSearchOutput, jbotci_interrupt::Interrupted> {
    // A runtime a caller computed for another path answers here only when
    // the reader asks for decompositions. A gentufa word list never asks,
    // so an unknown name keeps no composition there, as on main.
    let runtime = if options.decompose_lujvo {
        runtime
    } else {
        None
    };
    match classification {
        Some(classification) => {
            let owned_decomposition;
            let decomposition = match runtime {
                Some(decomposition) => Some(decomposition),
                None if options.decompose_lujvo => {
                    owned_decomposition = decompose_query(
                        dictionary,
                        query,
                        Some(raw_query),
                        parsed_word,
                        parsed_cache,
                        &options.cancellation,
                    )?;
                    owned_decomposition.as_ref()
                }
                None => None,
            };
            let missing_card =
                unknown_card_cancellable(classification, decomposition, &options.cancellation)?;
            let (cards, vote_filter_hid_results) = cards_with_optional_lujvo_sources(
                dictionary,
                query,
                vec![new!(VlackuCandidate::Missing { card: missing_card })],
                options,
                SourceAdmission::Always,
                lexical_word,
                parsed_word,
                parsed_cache,
                Some(raw_query),
                decomposition,
            )?;
            Ok(VlackuSearchOutput {
                cards,
                outcome: VlackuOutcome::ValidMissing,
                diagnostics: Vec::new(),
                vote_filter_hid_results,
            })
        }
        None => Ok(found_or_missing(Vec::new())),
    }
}

/// Whether a lookup's own result has to survive the reader's filters before
/// the words it is built from are looked up.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceAdmission {
    /// A word the dictionary holds: its source words follow the results the
    /// reader is actually shown, so filtering the word away takes its parts
    /// with it.
    WhenShown,
    /// A lookup about a word's parts always offers them. Each resulting card
    /// then applies the reader's filters on its own.
    Always,
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn cards_with_optional_lujvo_sources<'dictionary, 'runtime>(
    dictionary: &'dictionary Dictionary<'dictionary>,
    query: &str,
    mut candidates: Vec<VlackuCandidate<'dictionary>>,
    options: &VlackuSearchOptions,
    admission: SourceAdmission,
    lexical_word: Option<&ExactVoteExemption>,
    parsed_word: Option<&Word>,
    parsed_cache: Option<&MorphologyRecognitionCache>,
    raw_query: Option<&str>,
    runtime: Option<&LujvoDecomposition<'_>>,
) -> Result<(Vec<VlackuCard>, bool), jbotci_interrupt::Interrupted> {
    let exemption = options.min_votes.and(lexical_word);
    let case_b_word = exemption.and_then(ExactVoteExemption::key_word);
    let initial_len = candidates.len();
    let mut any_initial_exempt = false;
    let mut work = WorkCounter::new();
    if exemption.is_some() {
        let mut kept = Vec::with_capacity(candidates.len());
        for candidate in std::mem::take(&mut candidates) {
            let _ = work.poll(1, &options.cancellation)?;
            let exempt = if let Some(key_word) = case_b_word {
                candidate
                    .headword_cancellable(&options.cancellation)?
                    .is_some_and(|headword| {
                        headword
                            .single_word()
                            .is_some_and(|word| word_identity(word) == *key_word)
                    })
            } else {
                true
            };
            if exempt {
                any_initial_exempt = true;
            }
            kept.push(if exempt {
                candidate.exempted()
            } else {
                candidate
            });
        }
        candidates = kept;
    }
    // Whether the word has parts is the decomposition's answer to give. A
    // stored headword must also have morphology before its sources can expand.
    let mut should_decompose_sources = false;
    if options.decompose_lujvo {
        for candidate in &candidates {
            let _ = work.poll(1, &options.cancellation)?;
            let morphology_allows_sources =
                match candidate.headword_cancellable(&options.cancellation)? {
                    Some(headword) => headword.single_word().is_some(),
                    None => admission == SourceAdmission::Always,
                };
            if morphology_allows_sources
                && (admission == SourceAdmission::Always || candidate.passes(options, false))
            {
                should_decompose_sources = true;
                break;
            }
        }
    }
    if should_decompose_sources {
        if let Some(decomposition) =
            dictionary_lujvo_decomposition_for_query(dictionary, query, &options.cancellation)?
        {
            let source =
                candidates_for_dictionary_lujvo_decomposition(dictionary, decomposition, options)?;
            extend_unique_candidates(&mut candidates, source, dictionary, options)?;
        } else if let Some(decomposition) = runtime {
            let source = candidates_for_lujvo_decomposition(dictionary, decomposition, options)?;
            extend_unique_candidates(&mut candidates, source, dictionary, options)?;
        } else if let Some(decomposition) = decompose_query(
            dictionary,
            query,
            raw_query,
            parsed_word,
            parsed_cache,
            &options.cancellation,
        )? {
            let source = candidates_for_lujvo_decomposition(dictionary, &decomposition, options)?;
            extend_unique_candidates(&mut candidates, source, dictionary, options)?;
        }
    }
    if any_initial_exempt && exemption.is_some_and(|exemption| exemption.kind() == WordKind::Lujvo)
    {
        let tail = candidates.split_off(initial_len);
        for candidate in tail {
            let _ = work.poll(1, &options.cancellation)?;
            candidates.push(candidate.exempted());
        }
    }
    cards_for_candidates(dictionary, candidates, options, false)
}

#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|value| {
        value.is_none_or(|decomposition| !decomposition.segments.is_empty())
    }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn dictionary_lujvo_decomposition_for_query<'dictionary>(
    dictionary: &'dictionary Dictionary<'dictionary>,
    query: &str,
    cancellation: &CancellationToken,
) -> Result<Option<&'dictionary DictionaryLujvoEntry<'dictionary>>, jbotci_interrupt::Interrupted> {
    let key = LookupKey::from_stored_cancellable(query, cancellation)?;
    let mut work = WorkCounter::new();
    for entry in dictionary.lookup_words(&key) {
        let _ = work.poll(1, cancellation)?;
        if let Some(decomposition) = dictionary_lujvo_decomposition_for_entry(dictionary, entry) {
            return Ok(Some(decomposition));
        }
    }
    Ok(None)
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn candidates_for_lujvo_decomposition<'dictionary>(
    dictionary: &'dictionary Dictionary<'dictionary>,
    decomposition: &LujvoDecomposition<'_>,
    options: &VlackuSearchOptions,
) -> Result<Vec<VlackuCandidate<'dictionary>>, jbotci_interrupt::Interrupted> {
    let mut candidates = Vec::new();
    let mut work = WorkCounter::new();
    for source in decomposition
        .segments
        .iter()
        .flat_map(|segment| &segment.sources)
    {
        let _ = work.poll(1, &options.cancellation)?;
        if let Some(entry) = dictionary.entry_for_index(source.entry_index) {
            extend_unique_candidates(
                &mut candidates,
                std::iter::once(VlackuCandidate::entry(entry)),
                dictionary,
                options,
            )?;
        }
    }
    if let Some(surface) = final_rafsi_surface(decomposition) {
        let final_candidates =
            candidates_for_lujvo_final_segment(dictionary, surface, &options.cancellation)?;
        extend_unique_candidates(&mut candidates, final_candidates, dictionary, options)?;
    }
    Ok(candidates)
}

#[requires(true)]
#[ensures(ret.is_ok() || options.cancellation.is_cancelled_uninstrumented())]
fn candidates_for_dictionary_lujvo_decomposition<'dictionary>(
    dictionary: &'dictionary Dictionary<'dictionary>,
    decomposition: &DictionaryLujvoEntry<'_>,
    options: &VlackuSearchOptions,
) -> Result<Vec<VlackuCandidate<'dictionary>>, jbotci_interrupt::Interrupted> {
    let mut candidates = Vec::new();
    let mut work = WorkCounter::new();
    for source in decomposition
        .segments
        .iter()
        .flat_map(|segment| segment.sources)
    {
        let _ = work.poll(1, &options.cancellation)?;
        if let Some(entry) = dictionary.entry_for_index(source.entry_index) {
            extend_unique_candidates(
                &mut candidates,
                std::iter::once(VlackuCandidate::entry(entry)),
                dictionary,
                options,
            )?;
        }
    }
    if let Some(surface) = final_dictionary_rafsi_surface(decomposition) {
        let final_candidates =
            candidates_for_lujvo_final_segment(dictionary, surface, &options.cancellation)?;
        extend_unique_candidates(&mut candidates, final_candidates, dictionary, options)?;
    }
    Ok(candidates)
}

#[requires(true)]
#[ensures(ret.is_none_or(|surface| !surface.is_empty()))]
fn final_rafsi_surface<'a>(decomposition: &'a LujvoDecomposition<'_>) -> Option<&'a str> {
    decomposition
        .segments
        .iter()
        .rev()
        .find_map(|segment| match &segment.segment {
            LujvoPart::Rafsi(phonemes) => Some(phonemes.as_str()),
            LujvoPart::Hyphen(_) => None,
        })
}

#[requires(true)]
#[ensures(ret.is_none_or(|surface| !surface.is_empty()))]
fn final_dictionary_rafsi_surface<'a>(
    decomposition: &'a DictionaryLujvoEntry<'_>,
) -> Option<&'a str> {
    decomposition
        .segments
        .iter()
        .rev()
        .find(|segment| segment.kind.is_rafsi())
        .map(|segment| segment.surface)
}

#[requires(!surface.is_empty())]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn candidates_for_lujvo_final_segment<'dictionary>(
    dictionary: &'dictionary Dictionary<'dictionary>,
    surface: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<VlackuCandidate<'dictionary>>, jbotci_interrupt::Interrupted> {
    let key = LookupKey::from_stored_cancellable(surface, cancellation)?;
    let Some(classification) = classify_exact_word(surface, key.as_str(), cancellation)? else {
        return Ok(Vec::new());
    };
    if !classification
        .word_type
        .is_some_and(|word_type| word_type.is_brivla())
    {
        return Ok(Vec::new());
    }

    let entries = dictionary.lookup_words(&key).collect::<Vec<_>>();
    if entries.is_empty() {
        let card = unknown_card_cancellable(classification, None, cancellation)?;
        Ok(vec![new!(VlackuCandidate::Missing { card })])
    } else {
        let mut candidates = Vec::with_capacity(entries.len());
        let mut work = WorkCounter::new();
        for entry in entries {
            let _ = work.poll(1, cancellation)?;
            candidates.push(VlackuCandidate::entry(entry));
        }
        Ok(candidates)
    }
}

#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|value| {
        value.as_ref().is_none_or(|entries| entries.len() == words.len())
    }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn resolve_segmented_lookup<'lookup, 'a>(
    dictionary: &'lookup Dictionary<'a>,
    words: &[WordLike],
    cancellation: &CancellationToken,
) -> Result<Option<Vec<&'lookup DictionaryEntry<'a>>>, jbotci_interrupt::Interrupted> {
    if words.is_empty() {
        return Ok(None);
    }

    let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
        "search.segmented-lookup",
    ));
    let mut entries = Vec::with_capacity(words.len());
    for word in words {
        cancellation.check()?;
        #[cfg(test)]
        record_segmented_lookup();
        let Some(surface) = word_like_lookup_text_cancellable(word, cancellation)? else {
            return Ok(None);
        };
        let key = LookupKey::from_stored_cancellable(&surface, cancellation)?;
        let Some(entry) = dictionary.lookup_word(&key) else {
            return Ok(None);
        };
        entries.push(entry);
    }
    Ok(Some(entries))
}

// A raw word already carries the parser's validated morphology and span.
#[invariant(::RawWord(_) => true)]
#[expensive_invariant(::KeyWord(word) => !word.phonemes.as_str().chars().any(|ch| matches!(ch, 'á' | 'é' | 'í' | 'ó' | 'ú' | 'ý')))]
#[derive(Debug, Clone)]
enum ExactVoteExemption {
    RawWord(Word),
    KeyWord(WordKey),
}

impl ExactQueryAnalysis {
    /// The query words of one parse, without parsing again.
    #[requires(true)]
    #[ensures(
        ret.is_some()
            == matches!(
                self.as_data(),
                data!(ExactQueryAnalysis::SingleWord { .. })
                    | data!(ExactQueryAnalysis::Segmented(..))
            )
    )]
    fn words(&self) -> Option<&ModifierSegmentation> {
        match self.as_data() {
            data!(ExactQueryAnalysis::SingleWord { segmentation, .. })
            | data!(ExactQueryAnalysis::Segmented(segmentation)) => Some(segmentation),
            data!(ExactQueryAnalysis::EmptyOrTerminated) | data!(ExactQueryAnalysis::Rejected) => {
                None
            }
        }
    }

    /// The one bare word of one parse, when the query is one word.
    #[requires(true)]
    #[ensures(ret.is_some() -> self.words().is_some_and(|segmentation| segmentation.words.len() == 1))]
    fn single_word(&self) -> Option<&Word> {
        single_segmentation_word(self.words())
    }

    /// The analysis of a word a caller already parsed: one bare word with no
    /// terminator, as `lex_single_word_shape` would report it.
    #[requires(true)]
    #[ensures(matches!(ret.as_data(), data!(ExactQueryAnalysis::SingleWord { .. })))]
    fn for_word(word: &Word) -> Self {
        let raw_word = word.clone();
        new!(ExactQueryAnalysis::SingleWord {
            segmentation: new!(ModifierSegmentation {
                words: vec![WordLike::bare(raw_word.clone())],
                source_spans: vec![raw_word.span().clone()],
                faho_terminator: None,
            }),
            raw_word,
        })
    }
}

/// The one bare word of a segmentation, when it holds exactly one word.
#[requires(true)]
#[ensures((words.is_none() -> ret.is_none())
    && (ret.is_some() -> words.is_some_and(|segmentation| segmentation.words.len() == 1)))]
fn single_segmentation_word(words: Option<&ModifierSegmentation>) -> Option<&Word> {
    let words = words?;
    let [word_like] = words.words.as_slice() else {
        return None;
    };
    word_like.bare_word()
}

impl ExactVoteExemption {
    #[requires(true)]
    #[ensures(true)]
    fn kind(&self) -> WordKind {
        match self.as_data() {
            data!(ExactVoteExemption::RawWord(word)) => word.kind(),
            data!(ExactVoteExemption::KeyWord(word)) => word.kind,
        }
    }

    #[requires(true)]
    #[ensures(matches!(self.as_data(), data!(ExactVoteExemption::KeyWord(_))) == ret.is_some())]
    fn key_word(&self) -> Option<&WordKey> {
        match self.as_data() {
            data!(ExactVoteExemption::KeyWord(word)) => Some(word),
            data!(ExactVoteExemption::RawWord(_)) => None,
        }
    }
}

#[expensive_invariant(::SingleWord { segmentation, raw_word } => {
    segmentation.words.len() == 1
        && segmentation.words[0]
            .bare_word()
            .is_some_and(|plain| plain.key() == raw_word.key())
})]
#[invariant(::Segmented(segmentation) => !segmentation.words.is_empty())]
#[derive(Debug, Clone)]
enum ExactQueryAnalysis {
    SingleWord {
        segmentation: ModifierSegmentation,
        raw_word: Word,
    },
    Segmented(ModifierSegmentation),
    EmptyOrTerminated,
    Rejected,
}

/// Return modifier-applied words and source coverage when a query is valid Lojban text.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|words| words.as_ref().is_none_or(|words| !words.words.is_empty())) || ret.is_err())]
fn exact_query_words(
    raw_query: &str,
    cancellation: &CancellationToken,
) -> Result<Option<ModifierSegmentation>, jbotci_interrupt::Interrupted> {
    Ok(exact_query_analysis(raw_query, cancellation)?
        .0
        .words()
        .cloned())
}

/// Analyze the raw query once for validity and lookup words.
///
/// A single word is valid when lexical morphology accepts it. Longer text is
/// valid when full modifier-aware segmentation succeeds and returns at least
/// one word. A `fa'o` that morphology consumes as a compound operand is not an
/// end marker. After a real end marker, only separators and syllable commas may
/// remain. The returned words include every modifier operation. The returned
/// cache is the one the single-word read filled, when it kept one: handing it
/// to a later lujvo plan keeps one request to one parse of the query.
#[requires(true)]
#[ensures(true)]
fn exact_query_analysis(
    raw_query: &str,
    cancellation: &CancellationToken,
) -> Result<(ExactQueryAnalysis, Option<MorphologyRecognitionCache>), jbotci_interrupt::Interrupted>
{
    let morphology = MorphologyOptions::default().with_cancellation(cancellation);
    let (lexed, lex_regions) = lex_single_word_shape_with_cache(raw_query, &morphology);
    match lexed {
        Ok(Some(word)) => {
            let source_spans = vec![word.span().clone()];
            let span = word.span();
            // The word's own region holds its tables. A wider region holds
            // another span's tables and never serves the plan.
            let cache = warm_cache_for_span(&lex_regions, span.byte_start, span.byte_end).cloned();
            let raw_word = word.clone();
            return Ok((
                new!(ExactQueryAnalysis::SingleWord {
                    segmentation: new!(ModifierSegmentation {
                        words: vec![WordLike::bare(word)],
                        source_spans,
                        faho_terminator: None,
                    }),
                    raw_word,
                }),
                cache,
            ));
        }
        Ok(None) => {}
        Err(error) if error.is_interrupted() => return Err(jbotci_interrupt::Interrupted),
        Err(_) => {}
    }
    // The failed single-word read keeps every region it opened. The
    // segmentation below reuses each one instead of recognizing the same
    // text again, so invalid and multi-word queries also parse each text
    // once.
    match segment_words_with_modifiers_and_coverage_with_cache(
        raw_query,
        &morphology,
        None,
        &lex_regions,
    ) {
        Ok((segmentation, regions)) => {
            if !segmentation.words.is_empty()
                && faho_tail_is_orthography_cancellable(
                    raw_query,
                    segmentation.faho_terminator.as_ref(),
                    cancellation,
                )?
            {
                // Hand a single surviving word its own region's cache, so the
                // lujvo plan reuses the warm tables instead of re-segmenting the
                // whole query.
                let cache = single_segmentation_word(Some(&segmentation)).and_then(|word| {
                    let span = word.span();
                    warm_cache_for_span(&regions, span.byte_start, span.byte_end).cloned()
                });
                Ok((new!(ExactQueryAnalysis::Segmented(segmentation)), cache))
            } else {
                Ok((new!(ExactQueryAnalysis::EmptyOrTerminated), None))
            }
        }
        Err(error) if error.is_interrupted() => Err(jbotci_interrupt::Interrupted),
        Err(_) => Ok((new!(ExactQueryAnalysis::Rejected), None)),
    }
}

#[requires(terminator.as_ref().is_none_or(|span| {
    span.byte_end <= text.len() && text.is_char_boundary(span.byte_end)
}))]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn faho_tail_is_orthography_cancellable(
    text: &str,
    terminator: Option<&jbotci_source::SourceSpan>,
    cancellation: &CancellationToken,
) -> Result<bool, jbotci_interrupt::Interrupted> {
    let Some(terminator) = terminator else {
        return Ok(true);
    };
    let mut work = WorkCounter::new();
    for ch in text[terminator.byte_end..].chars() {
        let _ = work.poll(1, cancellation)?;
        if !is_faho_tail_orthography_character(ch) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Decide whether a dictionary headword has usable morphology.
///
/// Queries keep the round-5 rule and accept separator punctuation as user noise.
/// A stored headword also requires its source gaps to contain only Lojban
/// orthography. This keeps silent query punctuation out of dictionary analysis.
#[requires(true)]
#[ensures(true)]
pub fn vlacku_headword_has_morphology(text: &str) -> bool {
    let Ok(Some(segmentation)) =
        exact_query_words(text, &jbotci_interrupt::CancellationToken::never())
    else {
        return false;
    };
    headword_gaps_are_lojban_orthography(text, &segmentation.source_spans)
}

/// Check source gaps against every span recognized by the modifier pass.
/// Outside those spans, only whitespace, pause periods, and syllable commas are
/// valid orthography. Other silent separators make the headword invalid.
#[requires(true)]
#[expensive_requires(spans.windows(2).all(|pair| pair[0].byte_start < pair[1].byte_start))]
#[expensive_requires(spans.iter().all(|span| {
    span.byte_start <= span.byte_end
        && span.byte_end <= text.len()
        && text.is_char_boundary(span.byte_start)
        && text.is_char_boundary(span.byte_end)
}))]
#[ensures(true)]
fn headword_gaps_are_lojban_orthography(text: &str, spans: &[jbotci_source::SourceSpan]) -> bool {
    headword_gaps_are_lojban_orthography_cancellable(text, spans, &CancellationToken::never())
        .expect("a never-cancelled token cannot interrupt headword gap checks")
}

#[requires(true)]
#[expensive_requires(spans.windows(2).all(|pair| pair[0].byte_start < pair[1].byte_start))]
#[expensive_requires(spans.iter().all(|span| {
    span.byte_start <= span.byte_end
        && span.byte_end <= text.len()
        && text.is_char_boundary(span.byte_start)
        && text.is_char_boundary(span.byte_end)
}))]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn headword_gaps_are_lojban_orthography_cancellable(
    text: &str,
    spans: &[jbotci_source::SourceSpan],
    cancellation: &CancellationToken,
) -> Result<bool, jbotci_interrupt::Interrupted> {
    let mut byte_cursor = 0;
    let mut work = WorkCounter::new();
    for span in spans {
        let _ = work.poll(1, cancellation)?;
        if byte_cursor < span.byte_start
            && !headword_gap_is_orthography_cancellable(
                &text[byte_cursor..span.byte_start],
                &mut work,
                cancellation,
            )?
        {
            return Ok(false);
        }
        byte_cursor = byte_cursor.max(span.byte_end);
    }
    if byte_cursor == text.len() {
        Ok(true)
    } else {
        headword_gap_is_orthography_cancellable(&text[byte_cursor..], &mut work, cancellation)
    }
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn headword_gap_is_orthography_cancellable(
    gap: &str,
    work: &mut WorkCounter,
    cancellation: &CancellationToken,
) -> Result<bool, jbotci_interrupt::Interrupted> {
    for ch in gap.chars() {
        let _ = work.poll(1, cancellation)?;
        if !is_headword_gap_orthography_character(ch) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Segment the query with the caller's flag. A morphology error that is not
/// the flag is "this text is not words", which is the old `.ok()` answer.
/// The flag is not that answer.
#[requires(true)]
#[ensures(true)]
fn segment_query(
    raw_query: &str,
    cancellation: &CancellationToken,
) -> Result<Option<Vec<WordLike>>, jbotci_interrupt::Interrupted> {
    let morphology = MorphologyOptions::default().with_cancellation(cancellation);
    match segment_words_with_modifiers_with_options_and_source_id(raw_query, &morphology, None) {
        Ok(words) => Ok(Some(words)),
        Err(error) if error.is_interrupted() => Err(jbotci_interrupt::Interrupted),
        Err(_) => Ok(None),
    }
}

/// Parts of a query word. The caller hands over the word its one parse found,
/// so the same text is never parsed again. Without a parsed word the text
/// path reads the text here, which is then its only parse: callers pass the
/// raw query so the text path is skipped when it would only re-parse the
/// same string the analysis already rejected, emptied, or split.
/// `decompose_lujvo_like` already returns `Ok(None)` when the word has no
/// analysis. Its only error today is the flag. Another error is not "no
/// parts": that reading would change the cards a lookup shows.
#[requires(true)]
#[ensures(true)]
fn decompose_query<'borrow, 'dictionary>(
    dictionary: &'borrow Dictionary<'dictionary>,
    query: &str,
    raw_query: Option<&str>,
    parsed_word: Option<&Word>,
    parsed_cache: Option<&MorphologyRecognitionCache>,
    cancellation: &CancellationToken,
) -> Result<Option<LujvoDecomposition<'dictionary>>, jbotci_interrupt::Interrupted> {
    if parsed_word.is_none() && raw_query.is_some_and(|raw| raw == query) {
        // The analysis already segmented this same string and found no
        // single word; reading it again could only answer the same.
        return Ok(None);
    }
    let decomposition = match parsed_word {
        Some(word) => decompose_lujvo_word(dictionary, word, query, parsed_cache, cancellation),
        None => decompose_lujvo_like(dictionary, query, cancellation),
    };
    match decomposition {
        Ok(decomposition) => Ok(decomposition),
        Err(JvozbaError::Interrupted) => Err(jbotci_interrupt::Interrupted),
        // Named so a new `JvozbaError` variant fails here at compile time.
        // `decompose_lujvo_like` does not return these from a query word.
        Err(
            error @ (JvozbaError::RequiresAtLeastTwoInputs
            | JvozbaError::FixedRafsiEmpty
            | JvozbaError::FixedRafsiNotOneWord { .. }
            | JvozbaError::InvalidCharacter { .. }
            | JvozbaError::WordEmpty
            | JvozbaError::NonFinalUniversalLongRafsi { .. }
            | JvozbaError::NoFormForPosition { .. }
            | JvozbaError::NoLojbanReading { .. }
            | JvozbaError::MissingGismuStem { .. }
            | JvozbaError::NoDictionaryEntry { .. }
            | JvozbaError::AmbiguousFuivlaRafsi { .. }
            | JvozbaError::LujvoPartWithoutSource { .. }
            | JvozbaError::TooMuchWork { .. }
            | JvozbaError::Rejected { .. }
            | JvozbaError::NameStemAtLujvoEnd { .. }),
        ) => {
            unreachable!("vlacku lujvo decomposition failed without the cancellation flag: {error}")
        }
    }
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn classify_exact_word(
    raw_query: &str,
    normalized_query: &str,
    cancellation: &CancellationToken,
) -> Result<Option<WordClassification>, jbotci_interrupt::Interrupted> {
    if normalized_query.is_empty() {
        return Ok(None);
    }
    let Some(words) = segment_query(raw_query, cancellation)? else {
        return Ok(None);
    };
    classify_exact_words_cancellable(&words, normalized_query, None, cancellation)
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn classify_exact_words_cancellable(
    words: &[WordLike],
    normalized_query: &str,
    query_segmentation: Option<&ModifierSegmentation>,
    cancellation: &CancellationToken,
) -> Result<Option<WordClassification>, jbotci_interrupt::Interrupted> {
    if normalized_query.is_empty() {
        return Ok(None);
    }
    let [word_like] = words else {
        return Ok(None);
    };
    let Some(word) = word_like.bare_word() else {
        return Ok(None);
    };
    let mut work = WorkCounter::new();
    let word_text = match word_like_lookup_text_cancellable(word_like, cancellation)? {
        Some(text) => text,
        None => work.clone_str(normalized_query, cancellation)?,
    };
    // A class from modifier segmentation names the query only when the bare
    // word is the whole query. A stream modifier, hesitation, or `fa'o` leaves
    // the card with no class. A final-rafsi lookup has no modifier segmentation
    // to check: its own bare-word parse supplies the class.
    let words_are_query_words = query_segmentation.is_none_or(|segmentation| {
        segmentation.faho_terminator.is_none()
            && segmentation.source_spans.as_slice() == std::slice::from_ref(word.span())
    });
    let (word_type, selmaho) = if words_are_query_words {
        (Some(word_kind_type_key(word.kind())), word.selmaho_kind())
    } else {
        (None, None)
    };
    Ok(Some(new!(WordClassification {
        word: word_text,
        word_type,
        selmaho,
    })))
}

#[requires(true)]
#[ensures(!ret.as_str().is_empty())]
fn word_kind_type_key(kind: WordKind) -> WordKindTypeKey {
    match kind {
        WordKind::Cmavo => WordKindTypeKey::Cmavo,
        WordKind::Gismu => WordKindTypeKey::Gismu,
        WordKind::Lujvo => WordKindTypeKey::Lujvo,
        WordKind::Fuhivla => WordKindTypeKey::Fuivla,
        WordKind::Cmevla => WordKindTypeKey::Cmevla,
    }
}

#[requires(true)]
#[ensures(true)]
pub fn dictionary_entry_card(
    dictionary: &Dictionary<'_>,
    entry: &DictionaryEntry<'_>,
    similarity: Option<f32>,
    decompose_lujvo: bool,
) -> VlackuCard {
    dictionary_entry_card_cancellable(
        dictionary,
        entry,
        similarity,
        decompose_lujvo,
        &CancellationToken::never(),
    )
    .expect("a never-cancelled token cannot interrupt card construction")
}

/// Build a card for one dictionary entry while polling `cancellation` across
/// headword analysis and field conversion.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|card| card.word == entry.word)
        || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
pub fn dictionary_entry_card_cancellable(
    dictionary: &Dictionary<'_>,
    entry: &DictionaryEntry<'_>,
    similarity: Option<f32>,
    decompose_lujvo: bool,
    cancellation: &CancellationToken,
) -> Result<VlackuCard, jbotci_interrupt::Interrupted> {
    cancellation.check_entry()?;
    let headword = analyze_headword_cancellable(entry.word, cancellation)?;
    dictionary_entry_card_with_analysis_cancellable(
        dictionary,
        entry,
        similarity,
        decompose_lujvo,
        &headword,
        cancellation,
    )
}

/// A dictionary entry card that reuses the headword analysis its lookup
/// already computed instead of parsing the headword again.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|card| card.word == entry.word)
        || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn dictionary_entry_card_with_analysis_cancellable(
    dictionary: &Dictionary<'_>,
    entry: &DictionaryEntry<'_>,
    similarity: Option<f32>,
    decompose_lujvo: bool,
    headword: &HeadwordAnalysis,
    cancellation: &CancellationToken,
) -> Result<VlackuCard, jbotci_interrupt::Interrupted> {
    let decomposition = decompose_lujvo
        .then(|| dictionary_lujvo_decomposition_for_entry(dictionary, entry))
        .flatten();
    entry_card_with_dictionary_decomposition_cancellable(
        dictionary,
        entry,
        similarity,
        decomposition,
        headword,
        cancellation,
    )
}

/// The parts the dictionary already worked out for this entry, if it has
/// any. Membership in the precomputed index is the whole test: it holds
/// every entry whose word decomposes, so a cmevla built from rafsi shows its
/// parts on the same terms as a lujvo, and a word that does not decompose is
/// simply absent.
#[requires(true)]
#[ensures(ret.is_none_or(|decomposition| !decomposition.segments.is_empty()))]
fn dictionary_lujvo_decomposition_for_entry<'dictionary>(
    dictionary: &'dictionary Dictionary<'dictionary>,
    entry: &'dictionary DictionaryEntry<'dictionary>,
) -> Option<&'dictionary DictionaryLujvoEntry<'dictionary>> {
    let index = dictionary.entry_index_for_entry(entry)?;
    dictionary.lujvo_decomposition_for_entry_index(index)
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn entry_card_with_dictionary_decomposition_cancellable(
    dictionary: &Dictionary<'_>,
    entry: &DictionaryEntry<'_>,
    similarity: Option<f32>,
    decomposition: Option<&DictionaryLujvoEntry<'_>>,
    headword: &HeadwordAnalysis,
    cancellation: &CancellationToken,
) -> Result<VlackuCard, jbotci_interrupt::Interrupted> {
    let invalid_lojban_word = !headword.has_morphology();
    let decomposition = decomposition.filter(|_| !invalid_lojban_word);
    let mut work = WorkCounter::new();
    let word = work.clone_str(entry.word, cancellation)?;
    let word_type = Some(work.clone_str(entry.word_type.as_str(), cancellation)?);
    let selmaho = match entry.selmaho {
        Some(selmaho) => Some(work.clone_str(selmaho.0, cancellation)?),
        None => None,
    };
    let username = work.clone_str(entry.user.username, cancellation)?;
    let realname = match entry.user.realname.filter(|name| !name.trim().is_empty()) {
        Some(name) => Some(work.clone_str(name, cancellation)?),
        None => None,
    };
    let mut rafsi = Vec::with_capacity(entry.rafsi.len());
    for item in entry.rafsi {
        rafsi.push(work.clone_str(item.form, cancellation)?);
    }
    let mut glosses = Vec::with_capacity(entry.gloss_keywords.len());
    for keyword in entry.gloss_keywords {
        glosses.push(format_keyword_cancellable(
            keyword,
            &mut work,
            cancellation,
        )?);
    }
    let definition = work.clone_str(entry.definition, cancellation)?;
    let notes = work.clone_str(entry.notes, cancellation)?;
    let etymology = match entry
        .etymology
        .filter(|etymology| !etymology.trim().is_empty())
    {
        Some(text) => Some(work.clone_str(text, cancellation)?),
        None => None,
    };
    let decomposition = match decomposition {
        Some(item) => {
            composition_from_dictionary_decomposition_cancellable(item, &mut work, cancellation)?
        }
        None => Vec::new(),
    };
    #[cfg(test)]
    record_card_finished();
    Ok(new!(VlackuCard {
        entry_index: dictionary.entry_index_for_entry(entry),
        word,
        word_type,
        known: true,
        invalid_lojban_word,
        selmaho,
        author: Some(new!(VlackuAuthor { username, realname })),
        is_official: entry.user.username == OFFICIAL_AUTHOR_USERNAME,
        similarity,
        votes: Some(entry_vote_count(entry)),
        rafsi,
        glosses,
        definition,
        notes,
        etymology,
        decomposition,
    }))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn unknown_card(
    classification: WordClassification,
    decomposition: Option<&LujvoDecomposition<'_>>,
) -> VlackuCard {
    unknown_card_cancellable(classification, decomposition, &CancellationToken::never())
        .expect("a never-cancelled token cannot interrupt unknown card construction")
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn unknown_card_cancellable(
    classification: WordClassification,
    decomposition: Option<&LujvoDecomposition<'_>>,
    cancellation: &CancellationToken,
) -> Result<VlackuCard, jbotci_interrupt::Interrupted> {
    let classification = classification.into_data();
    let mut work = WorkCounter::new();
    let word_type = match classification.word_type {
        Some(word_type) => Some(work.clone_str(word_type.as_str(), cancellation)?),
        None => None,
    };
    let selmaho = match classification.selmaho {
        Some(selmaho) => Some(work.clone_str(selmaho.name(), cancellation)?),
        None => None,
    };
    let decomposition = match decomposition {
        Some(item) => composition_from_decomposition_cancellable(item, &mut work, cancellation)?,
        None => Vec::new(),
    };
    Ok(new!(VlackuCard {
        entry_index: None,
        word: classification.word,
        word_type,
        known: false,
        invalid_lojban_word: false,
        selmaho,
        author: None,
        is_official: false,
        similarity: None,
        votes: None,
        rafsi: Vec::new(),
        glosses: Vec::new(),
        definition: String::new(),
        notes: String::new(),
        etymology: None,
        decomposition,
    }))
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn composition_from_decomposition_cancellable(
    decomposition: &LujvoDecomposition<'_>,
    work: &mut WorkCounter,
    cancellation: &CancellationToken,
) -> Result<Vec<VlackuCompositionPiece>, jbotci_interrupt::Interrupted> {
    let mut pieces = Vec::with_capacity(decomposition.segments.len());
    for segment in &decomposition.segments {
        let _ = work.poll(1, cancellation)?;
        pieces.push(composition_piece_cancellable(
            segment.kind,
            segment.segment.phonemes().as_str(),
            &segment.sources,
            work,
            cancellation,
        )?);
    }
    Ok(pieces)
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn composition_from_dictionary_decomposition_cancellable(
    decomposition: &DictionaryLujvoEntry<'_>,
    work: &mut WorkCounter,
    cancellation: &CancellationToken,
) -> Result<Vec<VlackuCompositionPiece>, jbotci_interrupt::Interrupted> {
    let mut pieces = Vec::with_capacity(decomposition.segments.len());
    for segment in decomposition.segments {
        let _ = work.poll(1, cancellation)?;
        pieces.push(composition_piece_cancellable(
            segment.kind,
            segment.surface,
            segment.sources,
            work,
            cancellation,
        )?);
    }
    Ok(pieces)
}

#[requires(true)]
#[ensures(
    ret.as_ref()
        .is_ok_and(|piece| piece.kind == kind && piece.surface.len() == surface.len())
        || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
#[expensive_ensures(
    ret.as_ref()
        .is_ok_and(|piece| piece.kind == kind && piece.surface == surface)
        || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn composition_piece_cancellable(
    kind: VlackuCompositionKind,
    surface: &str,
    entries: &[jbotci_dictionary::DictionaryLujvoSource<'_>],
    work: &mut WorkCounter,
    cancellation: &CancellationToken,
) -> Result<VlackuCompositionPiece, jbotci_interrupt::Interrupted> {
    let surface = work.clone_str(surface, cancellation)?;
    let mut sources = Vec::with_capacity(entries.len());
    for source in entries {
        let word = work.clone_str(source.word, cancellation)?;
        sources.push(new!(VlackuCompositionSource {
            entry_index: source.entry_index,
            word,
        }));
    }
    Ok(VlackuCompositionPiece {
        kind,
        surface,
        sources,
    })
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn format_keyword_cancellable(
    keyword: &Keyword<'_>,
    work: &mut WorkCounter,
    cancellation: &CancellationToken,
) -> Result<String, jbotci_interrupt::Interrupted> {
    let word = work.clone_str(keyword.word, cancellation)?;
    match keyword.meaning {
        Some(meaning) => {
            let meaning = work.clone_str(meaning, cancellation)?;
            Ok(format!("{word} ({meaning})"))
        }
        None => Ok(word),
    }
}

#[requires(true)]
#[ensures(true)]
fn passes_filters(card: &VlackuCard, options: &VlackuSearchOptions, similarity_mode: bool) -> bool {
    let entry_ok = vlacku_entry_eligible(
        card.word_type.as_deref().and_then(WordTypeFilter::parse),
        card.votes,
        options,
        options.min_votes,
    );
    let similarity_ok = !similarity_mode
        || options
            .min_similarity
            .is_none_or(|min_similarity| card.similarity.unwrap_or(0.0) * 100.0 >= min_similarity);
    entry_ok && similarity_ok
}

#[derive(Debug, Clone)]
#[invariant(::Glob(_) => true)]
#[invariant(::Regex(_) => true)]
enum ExactPattern {
    Glob(GlobPattern),
    Regex(CompiledRegex),
}

impl ExactPattern {
    #[cfg(test)]
    #[inline]
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    fn matches_cancellable(
        &self,
        target: &str,
        scratch: &mut PatternScratch,
        cancellation: &CancellationToken,
    ) -> Result<bool, jbotci_interrupt::Interrupted> {
        match self {
            Self::Glob(pattern) => pattern.matches_cancellable(target, scratch, cancellation),
            Self::Regex(pattern) => pattern.is_match_cancellable(target, scratch, cancellation),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct GlobPattern {
    tokens: Vec<GlobToken>,
}

impl GlobPattern {
    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn matches(&self, target: &str) -> bool {
        let mut scratch = PatternScratch::empty();
        self.matches_cancellable(target, &mut scratch, &CancellationToken::never())
            .expect("a never-cancelled token cannot interrupt glob matching")
    }

    #[inline]
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    fn matches_cancellable(
        &self,
        target: &str,
        scratch: &mut PatternScratch,
        cancellation: &CancellationToken,
    ) -> Result<bool, jbotci_interrupt::Interrupted> {
        glob_matches_cancellable(&self.tokens, target, scratch, cancellation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(::Literal(_) => true)]
#[invariant(::Consonant => true)]
#[invariant(::Vowel => true)]
#[invariant(::AnyOne => true)]
#[invariant(::AnyMany => true)]
enum GlobToken {
    Literal(char),
    Consonant,
    Vowel,
    AnyOne,
    AnyMany,
}

#[invariant(
    glob_previous.len() == glob_current.len()
        && regex_curr.len() <= regex_visited_gen.len()
        && regex_next.len() <= regex_visited_gen.len()
)]
#[expensive_invariant(
    glob_previous.len() == glob_current.len()
        && regex_curr.len() <= regex_visited_gen.len()
        && regex_next.len() <= regex_visited_gen.len()
        && regex_curr.iter().all(|sid| sid.as_usize() < regex_visited_gen.len())
        && regex_next.iter().all(|sid| sid.as_usize() < regex_visited_gen.len())
)]
#[derive(Debug, Clone)]
struct PatternScratch {
    glob_chars: Vec<char>,
    glob_previous: Vec<bool>,
    glob_current: Vec<bool>,
    regex_curr: Vec<StateID>,
    regex_next: Vec<StateID>,
    regex_stack: Vec<StateID>,
    regex_visited_gen: Vec<u32>,
    regex_generation: u32,
    regex_work: usize,
}

impl PatternScratch {
    #[requires(true)]
    #[ensures(ret.glob_previous.is_empty() && ret.glob_current.is_empty())]
    fn empty() -> Self {
        new!(PatternScratch {
            glob_chars: Vec::new(),
            glob_previous: Vec::new(),
            glob_current: Vec::new(),
            regex_curr: Vec::new(),
            regex_next: Vec::new(),
            regex_stack: Vec::new(),
            regex_visited_gen: Vec::new(),
            regex_generation: 0,
            regex_work: 0,
        })
    }

    #[inline]
    #[requires(true)]
    #[ensures(true)]
    fn with_mut<R>(&mut self, mutate: impl FnOnce(&mut PatternScratchData) -> R) -> R {
        let mut data = std::mem::replace(self, Self::empty()).into_data();
        let result = mutate(&mut data);
        *self = Self::from_data(data);
        result
    }
}

#[requires(true)]
#[ensures(true)]
fn thompson_nfa_graph_is_well_formed(nfa: &ThompsonNfa) -> bool {
    let states = nfa.states();
    let len = states.len();
    if len == 0
        || nfa.start_anchored().as_usize() >= len
        || nfa.start_unanchored().as_usize() >= len
    {
        return false;
    }
    states.iter().all(|state| match *state {
        ThompsonState::ByteRange { ref trans } => {
            trans.start <= trans.end && trans.next.as_usize() < len
        }
        ThompsonState::Sparse(ref sparse) => {
            sparse
                .transitions
                .iter()
                .all(|trans| trans.start <= trans.end && trans.next.as_usize() < len)
                && sparse
                    .transitions
                    .windows(2)
                    .all(|pair| pair[0].end < pair[1].start)
        }
        ThompsonState::Dense(ref dense) => {
            dense.transitions.len() == 256
                && dense.transitions.iter().all(|next| next.as_usize() < len)
        }
        ThompsonState::Look { next, .. } | ThompsonState::Capture { next, .. } => {
            next.as_usize() < len
        }
        ThompsonState::Union { ref alternates } => {
            alternates.iter().all(|alt| alt.as_usize() < len)
        }
        ThompsonState::BinaryUnion { alt1, alt2 } => alt1.as_usize() < len && alt2.as_usize() < len,
        ThompsonState::Fail | ThompsonState::Match { .. } => true,
    })
}

#[requires(true)]
#[ensures(ret >= nfa.states().len())]
fn nfa_step_states(nfa: &ThompsonNfa) -> usize {
    let mut total = nfa.states().len();
    for state in nfa.states() {
        if let ThompsonState::Union { ref alternates } = *state {
            total = total.saturating_add(alternates.len().saturating_sub(2));
        }
    }
    total
}

/// Sound upper bound on active/closure NFA step-states evaluated per haystack
/// byte position in a forward `thompson::NFA` (`PikeVM`, `BoundedBacktracker`,
/// and lazy-DFA `determinize`), derived from `regex-automata` 0.4.19
/// `src/nfa/thompson/compiler.rs:980-1622, 1778-1894` and
/// `src/nfa/thompson/builder.rs:445-552`. Updating `regex-automata` or
/// `regex-syntax` requires re-verifying these rules.
#[requires(true)]
#[ensures(ret >= 5)]
fn hir_root_fwd_step_states_upper_bound(hir: &Hir) -> usize {
    // Root `Compiler::compile` (`regex-automata` 0.4.19
    // `src/nfa/thompson/compiler.rs:988-1007`) adds at most an unanchored
    // `(?s-u:.)*?` prefix (2 non-empty states), implicit group 0 (2 `Capture`
    // states), and 1 `Match` state = 5 states around `c(hir)`.
    5usize.saturating_add(hir_expr_step_states_upper_bound(
        hir,
        RegexStepStateBound::Forward,
    ))
}

/// Sound upper bound on `max(nfa_step_states(&nfa_fwd), nfa_step_states(&nfa_rev))`
/// derived directly from `regex-automata` 0.4.19 `src/nfa/thompson/compiler.rs:980-1622`
/// and `src/nfa/thompson/builder.rs:445-552` (`State::Empty` removal). Updating
/// `regex-automata` or `regex-syntax` requires re-verifying these rules.
#[requires(true)]
#[ensures(ret >= 5)]
fn hir_root_rev_step_states_upper_bound(hir: &Hir) -> usize {
    5usize.saturating_add(hir_expr_step_states_upper_bound(
        hir,
        RegexStepStateBound::Reverse,
    ))
}

#[invariant(true)]
#[derive(Clone, Copy)]
enum RegexStepStateBound {
    Forward,
    Reverse,
    SimplifiedReverse,
}

#[requires(true)]
#[ensures(true)]
fn hir_expr_step_states_upper_bound(hir: &Hir, bound: RegexStepStateBound) -> usize {
    #[cfg(test)]
    record_hir_step_state_bound_call(!matches!(bound, RegexStepStateBound::Forward));
    match *hir.kind() {
        HirKind::Empty => 0,
        HirKind::Look(_) => 1,
        HirKind::Literal(hir::Literal(ref bytes)) => match bound {
            RegexStepStateBound::SimplifiedReverse => bytes.len().saturating_mul(3),
            _ => bytes.len(),
        },
        HirKind::Class(HirClass::Bytes(ref cls)) => match bound {
            RegexStepStateBound::SimplifiedReverse => {
                1usize.saturating_add(cls.ranges().len().saturating_mul(2))
            }
            _ => 1,
        },
        HirKind::Class(HirClass::Unicode(ref cls)) => {
            if cls.is_ascii() && !matches!(bound, RegexStepStateBound::SimplifiedReverse) {
                1
            } else if matches!(bound, RegexStepStateBound::Forward) {
                // Forward `c_unicode_class` (`regex-automata` 0.4.19
                // `src/nfa/thompson/compiler.rs:1450-1464, 1778-1894`) always
                // streams sorted `Utf8Sequences` through `Utf8Compiler`,
                // emitting a deterministic depth-`<= 4` DAG of `Sparse` /
                // `ByteRange` states with pairwise-disjoint byte ranges and
                // zero internal epsilon states. At any haystack offset `at`,
                // `haystack[at - d .. at]` reaches at most one state at each
                // UTF-8 byte depth `d in 0..=3` (in fact at most two states
                // total, `start` at depth 0 plus at most one continuation state
                // at `d in 1..=3` because lead bytes `0xC2..=0xF4` and
                // continuation bytes `0x80..=0xBF` are disjoint), and at most
                // one outgoing transition fires on `haystack[at]`. Charging 4
                // active step-states bounds `BoundedBacktracker` (`<= 2`),
                // `PikeVM` (`<= 4 <= 2 * 4`), and uncached `Hybrid`
                // `determinize` (`<= 6 <= 4 * 4`).
                4
            } else {
                // Reverse `c_unicode_class_reverse_with_suffix`
                // (`compiler.rs:1526-1563`) emits 1 root `Union` state with one
                // alternate and at most `seq.len()` `ByteRange` states per
                // `Utf8Sequence` across `cls.iter()`; this also upper-bounds
                // static `nfa_step_states(&nfa_fwd)`.
                let mut units = 1usize;
                for rng in cls.iter() {
                    for seq in Utf8Sequences::new(rng.start(), rng.end()) {
                        units = units.saturating_add(seq.len().saturating_add(1));
                    }
                }
                units
            }
        }
        HirKind::Capture(ref cap) => {
            2usize.saturating_add(hir_expr_step_states_upper_bound(&cap.sub, bound))
        }
        HirKind::Concat(ref subs) => subs.iter().fold(0usize, |acc, sub| {
            acc.saturating_add(hir_expr_step_states_upper_bound(sub, bound))
        }),
        HirKind::Alternation(ref subs) => {
            let branches = subs.iter().fold(0usize, |acc, sub| {
                acc.saturating_add(hir_expr_step_states_upper_bound(sub, bound))
            });
            // Bounds both `c_alt_iter` (`1` `Union` + `max(0, len - 2)` extra
            // alternates + branches) and `LiteralTrie` (`<= sum(bytes.len())`).
            subs.len().saturating_sub(1).max(1).saturating_add(branches)
        }
        HirKind::Repetition(ref rep) => {
            let sub = hir_expr_step_states_upper_bound(&rep.sub, bound);
            match (rep.min, rep.max) {
                (0, Some(1)) => 1usize.saturating_add(sub),
                (min, None) => {
                    if min == 0 {
                        2usize.saturating_add(sub)
                    } else {
                        (min as usize).saturating_mul(sub).saturating_add(1)
                    }
                }
                (min, Some(max)) => {
                    if max == 0 {
                        0
                    } else if min == max {
                        (max as usize).saturating_mul(sub)
                    } else {
                        (max as usize)
                            .saturating_mul(sub)
                            .saturating_add((max - min) as usize)
                    }
                }
            }
        }
    }
}

/// Necessary condition for `ReverseSuffix::new` (`regex-automata` 0.4.19
/// `src/meta/strategy.rs:1190-1208`, `src/util/prefilter/mod.rs:693-726`) using
/// the identical `regex-syntax` 0.8.12 `Extractor` (`ExtractKind::Suffix`) and
/// `Seq::optimize_for_suffix_by_preference`. Updating `regex-automata` or
/// `regex-syntax` requires re-verifying this eligibility condition.
#[requires(true)]
#[ensures(true)]
fn hir_can_use_reverse_suffix(hir: &Hir) -> bool {
    let mut extractor = hir::literal::Extractor::new();
    extractor.kind(hir::literal::ExtractKind::Suffix);
    let mut suffixes = hir::literal::Seq::empty();
    suffixes.union(&mut extractor.extract(hir));
    suffixes.optimize_for_suffix_by_preference();
    suffixes
        .longest_common_suffix()
        .is_some_and(|lcs| !lcs.is_empty())
}

#[requires(true)]
#[ensures(true)]
fn collect_flattened_concat_for_reverse_inner(hir: &Hir, out: &mut Vec<Hir>) -> Option<()> {
    // Collect each maximal Capture/Concat chain once. Hir::concat drops empty
    // children and merges adjacent literals after the whole chain is collected.
    match *hir.kind() {
        HirKind::Capture(ref cap) => collect_flattened_concat_for_reverse_inner(&cap.sub, out)?,
        HirKind::Concat(ref subs) => {
            for sub in subs {
                collect_flattened_concat_for_reverse_inner(sub, out)?;
            }
        }
        _ => out.push(flatten_hir_captures_for_reverse_inner(hir)?),
    }
    Some(())
}

#[requires(true)]
#[ensures(true)]
fn flatten_hir_captures_for_reverse_inner(hir: &Hir) -> Option<Hir> {
    if hir.properties().explicit_captures_len() == 0 {
        return Some(hir.clone());
    }
    Some(match *hir.kind() {
        HirKind::Repetition(ref rep) => {
            Hir::repetition(rep.with(flatten_hir_captures_for_reverse_inner(&rep.sub)?))
        }
        HirKind::Capture(ref cap) => flatten_hir_captures_for_reverse_inner(&cap.sub)?,
        HirKind::Concat(ref subs) => {
            let mut flat_subs = Vec::with_capacity(subs.len());
            for sub in subs {
                collect_flattened_concat_for_reverse_inner(sub, &mut flat_subs)?;
            }
            #[cfg(test)]
            record_hir_flatten_concat_build();
            Hir::concat(flat_subs)
        }
        // A captured alternation can splice a growing branch list, union
        // growing character classes, or lift a shared prefix during rebuilding.
        // Price its enclosing expression without materializing those rewrites.
        HirKind::Alternation(_) => return None,
        _ => unreachable!("an HIR leaf cannot contain a capture"),
    })
}

#[requires(true)]
#[ensures(true)]
fn extract_inner_prefix_literals(hir: &Hir) -> Option<Vec<hir::literal::Literal>> {
    // Mirrors `reverse_inner::prefilter_with_literals` (`regex-automata` 0.4.19
    // `src/meta/reverse_inner.rs:210-237`) and `Prefilter::new`'s non-empty
    // needle check (`src/util/prefilter/mod.rs:590-600`), omitting
    // `pre.is_fast()` so eligibility remains a sound superset.
    let mut extractor = hir::literal::Extractor::new();
    extractor.kind(hir::literal::ExtractKind::Prefix);
    let mut prefixes = extractor.extract(hir);
    prefixes.make_inexact();
    prefixes.optimize_for_prefix_by_preference();
    let lits = prefixes.literals()?;
    if lits.is_empty() || lits.iter().any(|lit| lit.is_empty()) {
        return None;
    }
    Some(lits.to_vec())
}

#[requires(true)]
#[ensures(true)]
fn hir_byte_class_contains(cls: &hir::ClassBytes, byte: u8) -> bool {
    cls.ranges()
        .iter()
        .any(|range| range.start() <= byte && byte <= range.end())
}

#[requires(true)]
#[ensures(true)]
fn hir_unicode_class_contains(cls: &hir::ClassUnicode, ch: char) -> bool {
    cls.ranges()
        .iter()
        .any(|range| range.start() <= ch && ch <= range.end())
}

#[requires(true)]
#[ensures(true)]
fn hir_can_consume_byte_for_prefix(hir: &Hir, byte: u8) -> bool {
    // Mirrors `prefix::hir_can_consume_byte` (`regex-automata` 0.4.19
    // `src/meta/prefix.rs:200-223`).
    match *hir.kind() {
        HirKind::Empty | HirKind::Look(_) => false,
        HirKind::Literal(ref lit) => lit.0.contains(&byte),
        HirKind::Class(HirClass::Bytes(ref cls)) => hir_byte_class_contains(cls, byte),
        HirKind::Class(HirClass::Unicode(ref cls)) => {
            byte > 0x7F || hir_unicode_class_contains(cls, char::from(byte))
        }
        HirKind::Repetition(ref rep) => hir_can_consume_byte_for_prefix(&rep.sub, byte),
        HirKind::Capture(ref cap) => hir_can_consume_byte_for_prefix(&cap.sub, byte),
        HirKind::Concat(ref subs) | HirKind::Alternation(ref subs) => subs
            .iter()
            .any(|sub| hir_can_consume_byte_for_prefix(sub, byte)),
    }
}

#[requires(true)]
#[ensures(true)]
fn hir_class_is_disjoint_from_literal(cls: &HirClass, lit: &[u8]) -> bool {
    match *cls {
        HirClass::Bytes(ref bytes_cls) => lit
            .iter()
            .all(|&byte| !hir_byte_class_contains(bytes_cls, byte)),
        HirClass::Unicode(ref uni_cls) => std::str::from_utf8(lit).is_ok_and(|text| {
            text.chars()
                .all(|ch| !hir_unicode_class_contains(uni_cls, ch))
        }),
    }
}

#[requires(true)]
#[ensures(true)]
fn hir_classes_are_disjoint(left: &HirClass, right: &HirClass) -> bool {
    match (left, right) {
        (HirClass::Bytes(left), HirClass::Bytes(right)) => {
            let (mut intersection, other) = if left.ranges().len() <= right.ranges().len() {
                (left.clone(), right)
            } else {
                (right.clone(), left)
            };
            intersection.intersect(other);
            intersection.ranges().is_empty()
        }
        (HirClass::Unicode(left), HirClass::Unicode(right)) => {
            let (mut intersection, other) = if left.ranges().len() <= right.ranges().len() {
                (left.clone(), right)
            } else {
                (right.clone(), left)
            };
            intersection.intersect(other);
            intersection.ranges().is_empty()
        }
        _ => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn hir_is_disjoint_from_separator_class(hir: &Hir, separator: &HirClass) -> bool {
    match *hir.kind() {
        HirKind::Empty | HirKind::Look(_) => true,
        HirKind::Literal(ref lit) => hir_class_is_disjoint_from_literal(separator, &lit.0),
        HirKind::Class(ref cls) => hir_classes_are_disjoint(cls, separator),
        HirKind::Repetition(ref rep) => hir_is_disjoint_from_separator_class(&rep.sub, separator),
        HirKind::Capture(ref cap) => hir_is_disjoint_from_separator_class(&cap.sub, separator),
        HirKind::Concat(ref subs) | HirKind::Alternation(ref subs) => subs
            .iter()
            .all(|sub| hir_is_disjoint_from_separator_class(sub, separator)),
    }
}

#[requires(true)]
#[ensures(true)]
fn hir_required_separator_class(mut hir: &Hir) -> Option<&HirClass> {
    while let HirKind::Capture(ref cap) = *hir.kind() {
        hir = &cap.sub;
    }
    match *hir.kind() {
        HirKind::Class(ref cls) => Some(cls),
        HirKind::Repetition(ref rep) if rep.min > 0 => {
            let mut sub = &*rep.sub;
            while let HirKind::Capture(ref cap) = *sub.kind() {
                sub = &cap.sub;
            }
            match *sub.kind() {
                HirKind::Class(ref cls) => Some(cls),
                _ => None,
            }
        }
        _ => None,
    }
}

#[requires(separator < prefix_slice.len())]
#[ensures(true)]
fn slice_has_disjoint_class_separator_at(
    prefix_slice: &[Hir],
    separator: usize,
    literals: &[hir::literal::Literal],
) -> bool {
    let Some(separator_class) = hir_required_separator_class(&prefix_slice[separator]) else {
        return false;
    };
    literals
        .iter()
        .all(|lit| hir_class_is_disjoint_from_literal(separator_class, lit.as_bytes()))
        && prefix_slice.iter().enumerate().all(|(idx, item)| {
            idx == separator || hir_is_disjoint_from_separator_class(item, separator_class)
        })
}

#[requires(true)]
#[ensures(true)]
fn reverse_inner_slice_has_no_earlier_match(
    prefix_slice: &[Hir],
    literals: &[hir::literal::Literal],
) -> bool {
    // Mirrors `reverse_inner::has_no_earlier_match` (`regex-automata` 0.4.19
    // `src/meta/reverse_inner.rs:54-101`) and `src/meta/prefix.rs:21-198` on a
    // canonical flattened concatenation prefix slice.
    if literals.is_empty() || literals.iter().any(|lit| lit.is_empty()) {
        return false;
    }
    if literals.len() == 1 {
        let lit = literals[0].as_bytes();
        let may_contain = lit.is_empty()
            || lit.iter().all(|&byte| {
                prefix_slice
                    .iter()
                    .any(|item| hir_can_consume_byte_for_prefix(item, byte))
            });
        if !may_contain {
            return true;
        }
    }
    let fixed_length = prefix_slice.iter().all(|item| {
        let props = item.properties();
        props
            .minimum_len()
            .is_some_and(|min| props.maximum_len() == Some(min))
    });
    if fixed_length {
        return true;
    }
    if prefix_slice.len() < 2 {
        return false;
    }
    let Some(first) = prefix_slice
        .iter()
        .position(|item| item.properties().maximum_len() != Some(0))
    else {
        return false;
    };
    let Some(last) = prefix_slice
        .iter()
        .rposition(|item| item.properties().maximum_len() != Some(0))
    else {
        return false;
    };
    slice_has_disjoint_class_separator_at(prefix_slice, last, literals)
        || (first != last && slice_has_disjoint_class_separator_at(prefix_slice, first, literals))
}

/// Sound upper bound on `nfa_step_states(&ri.nfarev)` across every split that
/// `ReverseInner::new` (`regex-automata` 0.4.19
/// `src/meta/strategy.rs:1570-1655`, `src/meta/reverse_inner.rs:130-283`) can
/// choose, or `None` when `ReverseInner::new` is guaranteed to return `Err`.
/// Updating `regex-automata` or `regex-syntax` requires re-verifying these
/// conditions.
#[requires(true)]
#[ensures(ret.is_none_or(|states| states >= 5))]
fn hir_max_reverse_inner_step_states(hir: &Hir) -> Option<usize> {
    let mut cur = hir;
    while let HirKind::Capture(ref cap) = *cur.kind() {
        cur = &cap.sub;
    }
    let HirKind::Concat(ref raw_subs) = *cur.kind() else {
        return None;
    };
    let owned_concat;
    let concat: &[Hir] = if cur.properties().explicit_captures_len() == 0 {
        raw_subs.as_slice()
    } else {
        let Some(flattened) = flatten_hir_captures_for_reverse_inner(cur) else {
            // The stock engine may normalize captured branches into classes or
            // lift a prefix and expose a new split. Bound any reverse prefix by
            // pricing the whole expression before those edits. Assign each
            // class a root plus the cost of every UTF-8 sequence (even for
            // ASCII classes, which may merge into a Unicode class).
            // Utf8Sequences in regex-syntax 0.8.12 (src/utf8.rs:339-386)
            // partitions each encoding-width segment into aligned byte
            // ranges. Overlapping blocks of unequal depth are nested. Blocks
            // at the same depth and prefix coalesce. A range union therefore
            // cannot increase the combined sequence count at any width.
            // A literal costs three per byte to cover a sequence, one branch
            // edge and one class root if alternation turns it into a class.
            // Removing captures, lifting common prefixes and truncating the
            // concat can only lower the sum. Splicing nested alternations
            // preserves the total branch charge (each arity minus one).
            return Some(5usize.saturating_add(hir_expr_step_states_upper_bound(
                cur,
                RegexStepStateBound::SimplifiedReverse,
            )));
        };
        match flattened.into_kind() {
            HirKind::Concat(xs) => {
                owned_concat = xs;
                owned_concat.as_slice()
            }
            _ => return None,
        }
    };
    if concat.len() < 2 {
        return None;
    }
    // The cursor advances only at eligible splits. Each child contributes at
    // most once, and a pattern with no eligible split needs no reverse counts.
    let mut prefix_rev_sum = 0usize;
    let mut prefix_rev_cursor = 0usize;
    let mut max_prefix_states: Option<usize> = None;
    for i in 1..concat.len() {
        if let Some(lits) = extract_inner_prefix_literals(&concat[i]) {
            let can_pass = if concat.len() > 8 {
                true
            } else {
                reverse_inner_slice_has_no_earlier_match(&concat[..i], &lits)
                    || (i + 1 < concat.len()
                        && extract_inner_prefix_literals(&Hir::concat(concat[i..].to_vec()))
                            .is_some_and(|lits2| {
                                reverse_inner_slice_has_no_earlier_match(&concat[..i], &lits2)
                            }))
            };
            if can_pass {
                while prefix_rev_cursor < i {
                    prefix_rev_sum =
                        prefix_rev_sum.saturating_add(hir_expr_step_states_upper_bound(
                            &concat[prefix_rev_cursor],
                            RegexStepStateBound::Reverse,
                        ));
                    prefix_rev_cursor += 1;
                }
                let s_rev_prefix = 5usize.saturating_add(prefix_rev_sum);
                max_prefix_states =
                    Some(max_prefix_states.map_or(s_rev_prefix, |prev| prev.max(s_rev_prefix)));
            }
        }
    }
    max_prefix_states
}

/// Recognizes the HIR shape for the one-time charge on a reverse-anchored
/// scan. From the end of valid UTF-8, each class consumes exactly one scalar
/// and each literal consumes a fixed byte string aligned to scalar boundaries.
/// Each occurrence therefore starts at just one position, or never starts.
/// Concat and exact repetition visit each occurrence at most once.
#[requires(true)]
#[ensures(true)]
fn hir_is_fixed_unicode_sequence(hir: &Hir) -> bool {
    match hir.kind() {
        HirKind::Empty | HirKind::Look(hir::Look::End) | HirKind::Class(HirClass::Unicode(_)) => {
            true
        }
        HirKind::Class(HirClass::Bytes(class)) => class.is_ascii(),
        HirKind::Literal(hir::Literal(bytes)) => std::str::from_utf8(bytes).is_ok(),
        HirKind::Capture(capture) => hir_is_fixed_unicode_sequence(&capture.sub),
        HirKind::Concat(children) => children.iter().all(hir_is_fixed_unicode_sequence),
        HirKind::Repetition(rep) => {
            rep.max == Some(rep.min) && hir_is_fixed_unicode_sequence(&rep.sub)
        }
        HirKind::Alternation(_) | HirKind::Look(_) => false,
    }
}

/// Bounds the counted work of a stock search. The cost can include a
/// one-time reverse scan charge in addition to a rate per haystack position `P = target.len() + 1`
/// for `stock.is_match(target)` across every strategy that `strategy::new`
/// (`regex-automata` 0.4.19 `src/meta/strategy.rs:81-191`) can select for
/// `hir`. Updating `regex` or `regex-automata` requires re-verifying these
/// strategy selection conditions and per-strategy rates.
#[requires(true)]
#[ensures(ret.steps_per_position >= 5 * REGEX_STOCK_CORE_FWD_RATE)]
fn hir_stock_work(hir: &Hir) -> RegexStockWork {
    let s_fwd = hir_root_fwd_step_states_upper_bound(hir);
    let props = hir.properties();
    let anchored_start = props.look_set_prefix().contains(hir::Look::Start);
    let anchored_end = props.look_set_suffix().contains(hir::Look::End);

    let mut max_rate = s_fwd.saturating_mul(REGEX_STOCK_CORE_FWD_RATE);
    if !anchored_start {
        let mut s_rev_full_cache: Option<usize> = None;
        if anchored_end {
            let s_rev_full =
                *s_rev_full_cache.get_or_insert_with(|| hir_root_rev_step_states_upper_bound(hir));
            let rev_anchored_rate = s_rev_full
                .saturating_mul(REGEX_STOCK_REV_ANCHORED_REV_RATE)
                .saturating_add(s_fwd.saturating_mul(REGEX_STOCK_REV_ANCHORED_FWD_RATE));
            if hir_is_fixed_unicode_sequence(hir) {
                let per_position = RegexStockWork::per_position(max_rate.max(rev_anchored_rate));
                let per_search = new!(RegexStockWork {
                    steps_per_position: max_rate,
                    fixed_steps: s_rev_full.saturating_mul(REGEX_STOCK_FIXED_REVERSE_RATE),
                });
                // ReverseAnchored runs first. ReverseSuffix and ReverseInner
                // also require a forward DFA or hybrid, so if ReverseAnchored
                // cannot be built for this pattern, stock uses Core.
                return if per_search.max_positions() > per_position.max_positions() {
                    per_search
                } else {
                    per_position
                };
            }
            max_rate = max_rate.max(rev_anchored_rate);
        }
        if hir_can_use_reverse_suffix(hir) {
            let s_rev_full =
                *s_rev_full_cache.get_or_insert_with(|| hir_root_rev_step_states_upper_bound(hir));
            let rev_suffix_rate = s_rev_full
                .saturating_mul(REGEX_STOCK_REV_SUFFIX_REV_RATE)
                .saturating_add(s_fwd.saturating_mul(REGEX_STOCK_REV_SUFFIX_FWD_RATE));
            max_rate = max_rate.max(rev_suffix_rate);
        }
        if let Some(s_rev_inner) = hir_max_reverse_inner_step_states(hir) {
            let rev_inner_rate = s_rev_inner
                .saturating_mul(REGEX_STOCK_REV_INNER_REV_RATE)
                .saturating_add(s_fwd.saturating_mul(REGEX_STOCK_REV_INNER_FWD_RATE));
            max_rate = max_rate.max(rev_inner_rate);
        }
    }
    RegexStockWork::per_position(max_rate)
}

/// In UTF-8 mode with the default LF line terminator, these three ASCII
/// assertions can match between two non-ASCII bytes. At a scalar split,
/// neither side supplies the word byte or decoded scalar that the other
/// word assertions need. The anchors require a text or line boundary
/// (regex-automata 0.4.19, src/util/look.rs:907-1262).
#[requires(true)]
#[ensures(true)]
fn hir_can_split_utf8_empty(props: &hir::Properties) -> bool {
    let look_set = props.look_set();
    props.minimum_len().unwrap_or(0) == 0
        && (look_set.contains(hir::Look::WordAsciiNegate)
            || look_set.contains(hir::Look::WordStartHalfAscii)
            || look_set.contains(hir::Look::WordEndHalfAscii))
}

/// Syntax-level upper bound on `hir_root_rev_step_states_upper_bound` for
/// pure-ASCII `(?i){body}` patterns without backslash escapes, inline flag
/// directives, negated/POSIX/set-difference character classes, or overflowed
/// bounds (using a small local `Vec` stack only when `body` contains
/// parenthesized groups). Derived from `regex-syntax` 0.8.12
/// `src/unicode_tables/case_folding_simple.rs` (where `'K'`/`'k'` -> `U+212A`
/// and `'S'`/`'s'` -> `U+017F` are the only ASCII codepoints with non-ASCII
/// simple case folds) and `regex-automata` 0.4.19
/// `src/nfa/thompson/compiler.rs:980-1622`. Returns `None` whenever `body` uses
/// constructs requiring full `Hir` translation. Updating `regex-syntax` or
/// `regex-automata` requires re-verifying these weights.
#[requires(true)]
#[ensures(ret.is_none_or(|bound| bound >= 5))]
#[expensive_ensures(
    ret.is_none_or(|fast_bound| {
        let pattern_source = format!("(?i){body}");
        match regex_automata_syntax::parse_with(
            &pattern_source,
            &RegexSyntaxConfig::new().utf8(true),
        ) {
            Ok(hir) => {
                fast_bound >= hir_root_rev_step_states_upper_bound(&hir)
                    && (hir.properties().explicit_captures_len() != 0
                        || RegexStockWork::per_position(
                            fast_bound.saturating_mul(REGEX_STOCK_STEPS_PER_STATE_BYTE),
                        )
                        .max_positions()
                            <= hir_stock_work(&hir).max_positions())
                    && !hir_can_split_utf8_empty(hir.properties())
            }
            Err(_) => true,
        }
    })
)]
fn fast_ascii_step_states_upper_bound(body: &str) -> Option<usize> {
    if !body.is_ascii() || body.contains('\\') {
        return None;
    }
    let bytes = body.as_bytes();
    // When `body` contains `'k'`/`'K'`, `'s'`/`'S'`, `'.'`, or `'['`,
    // `Hir::alternation` (`regex-syntax` 0.8.12 `src/hir/mod.rs`) can merge an
    // ASCII branch into a non-ASCII `ClassUnicode`, where an ASCII letter `{C, c}`
    // contributes two 1-byte `Utf8Sequence`s (`2 + 2 = 4` units). When none of
    // those appear, every `Hir` node stays pure ASCII (`1` unit per byte).
    let plain_char_cost = if bytes
        .iter()
        .any(|b| matches!(*b, b'k' | b'K' | b's' | b'S' | b'.' | b'['))
    {
        4usize
    } else {
        1usize
    };
    let mut stack: Vec<(usize, usize, usize, usize, Option<usize>)> = Vec::new();
    let mut capture_cost = 0usize;
    let mut branch_sum = 0usize;
    let mut alt_count = 0usize;
    let mut group_sum = 0usize;
    let mut last_atom: Option<usize> = None;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => {
                let next_capture_cost = if bytes.get(index + 1) == Some(&b'?') {
                    if bytes.get(index + 2) == Some(&b':') {
                        index += 3;
                        0usize
                    } else {
                        return None;
                    }
                } else {
                    index += 1;
                    2usize
                };
                stack.push((capture_cost, branch_sum, alt_count, group_sum, last_atom));
                capture_cost = next_capture_cost;
                branch_sum = 0;
                alt_count = 0;
                group_sum = 0;
                last_atom = None;
            }
            b')' => {
                let (parent_capture, parent_branch, parent_alt, parent_group, parent_last) =
                    stack.pop()?;
                let last_branch = group_sum.checked_add(last_atom.unwrap_or(0))?;
                let branches = branch_sum.checked_add(last_branch)?;
                let body_cost = if alt_count > 0 {
                    branches.checked_add(alt_count)?
                } else {
                    branches
                };
                let child_total = capture_cost.checked_add(body_cost)?;
                capture_cost = parent_capture;
                branch_sum = parent_branch;
                alt_count = parent_alt;
                group_sum = parent_group.checked_add(parent_last.unwrap_or(0))?;
                last_atom = Some(child_total);
                index += 1;
            }
            b'|' => {
                let branch = group_sum.checked_add(last_atom.unwrap_or(0))?;
                branch_sum = branch_sum.checked_add(branch)?;
                alt_count = alt_count.checked_add(1)?;
                group_sum = 0;
                last_atom = None;
                index += 1;
            }
            b'?' | b'*' | b'+' => {
                let sub = last_atom?;
                let extra = if bytes[index] == b'*' { 2usize } else { 1usize };
                last_atom = Some(sub.checked_add(extra)?);
                index += 1;
                if bytes.get(index) == Some(&b'?') {
                    index += 1;
                }
            }
            b'{' => {
                let sub = last_atom?;
                index += 1;
                let min_start = index;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                if index == min_start {
                    return None;
                }
                let min: usize = body[min_start..index].parse().ok()?;
                let rep_cost = if bytes.get(index) == Some(&b'}') {
                    index += 1;
                    min.checked_mul(sub)?
                } else if bytes.get(index) == Some(&b',') {
                    index += 1;
                    if bytes.get(index) == Some(&b'}') {
                        index += 1;
                        if min == 0 {
                            sub.checked_add(2)?
                        } else {
                            min.checked_mul(sub)?.checked_add(1)?
                        }
                    } else {
                        let max_start = index;
                        while index < bytes.len() && bytes[index].is_ascii_digit() {
                            index += 1;
                        }
                        if index == max_start || bytes.get(index) != Some(&b'}') {
                            return None;
                        }
                        let max: usize = body[max_start..index].parse().ok()?;
                        if max < min {
                            return None;
                        }
                        index += 1;
                        if max == 0 {
                            0
                        } else if min == max {
                            max.checked_mul(sub)?
                        } else {
                            max.checked_mul(sub)?.checked_add(max - min)?
                        }
                    }
                } else {
                    return None;
                };
                last_atom = Some(rep_cost);
                if bytes.get(index) == Some(&b'?') {
                    index += 1;
                }
            }
            b'[' => {
                index += 1;
                if index >= bytes.len() || matches!(bytes[index], b']' | b'^') {
                    return None;
                }
                let class_start = index;
                while index < bytes.len() && bytes[index] != b']' {
                    if matches!(bytes[index], b'[' | b':' | b'\\' | b'&' | b'~')
                        || (bytes[index] == b'-' && bytes.get(index + 1) == Some(&b'-'))
                    {
                        return None;
                    }
                    index += 1;
                }
                if bytes.get(index) != Some(&b']') {
                    return None;
                }
                let class_len = index - class_start;
                let class_cost = 8usize.checked_add(class_len.checked_mul(4)?)?;
                group_sum = group_sum.checked_add(last_atom.unwrap_or(0))?;
                last_atom = Some(class_cost);
                index += 1;
            }
            b'}' | b']' => return None,
            byte => {
                let atom_cost = match byte {
                    b'^' | b'$' => 1,
                    b'.' => 42,
                    b'k' | b'K' => 9,
                    b's' | b'S' => 8,
                    _ => plain_char_cost,
                };
                group_sum = group_sum.checked_add(last_atom.unwrap_or(0))?;
                last_atom = Some(atom_cost);
                index += 1;
            }
        }
    }
    if !stack.is_empty() {
        return None;
    }
    let last_branch = group_sum.checked_add(last_atom.unwrap_or(0))?;
    let branches = branch_sum.checked_add(last_branch)?;
    let root_expr = if alt_count > 0 {
        branches.checked_add(alt_count)?
    } else {
        branches
    };
    5usize.checked_add(root_expr)
}

#[invariant(*steps_per_position > 0)]
#[derive(Debug, Clone)]
struct RegexStockWork {
    steps_per_position: usize,
    fixed_steps: usize,
}

impl RegexStockWork {
    #[requires(steps_per_position > 0)]
    #[ensures(ret.steps_per_position == steps_per_position && ret.fixed_steps == 0)]
    fn per_position(steps_per_position: usize) -> Self {
        new!(RegexStockWork {
            steps_per_position,
            fixed_steps: 0,
        })
    }

    #[requires(true)]
    #[ensures(ret <= REGEX_STOCK_MATCH_STEP_BUDGET)]
    fn max_positions(&self) -> usize {
        REGEX_STOCK_MATCH_STEP_BUDGET.saturating_sub(self.fixed_steps) / self.steps_per_position
    }
}

#[invariant(
    !nfa.states().is_empty()
        && nfa.start_anchored().as_usize() < nfa.states().len()
        && nfa.start_unanchored().as_usize() < nfa.states().len()
)]
#[expensive_invariant(
    !nfa.states().is_empty()
        && nfa.start_anchored().as_usize() < nfa.states().len()
        && nfa.start_unanchored().as_usize() < nfa.states().len()
        && thompson_nfa_graph_is_well_formed(nfa)
)]
#[derive(Debug, Clone)]
struct PolledThompsonRegex {
    nfa: ThompsonNfa,
    min_match_len: usize,
}

#[invariant(
    !stock.as_str().is_empty()
        && *max_stock_positions == stock_work.max_positions()
)]
#[derive(Debug, Clone)]
struct CompiledRegex {
    stock: regex::Regex,
    hir: Option<Hir>,
    stock_work: RegexStockWork,
    max_stock_positions: usize,
    min_match_len_bound: usize,
    max_anchored_len_bound: usize,
    can_split_utf8_empty: bool,
    polled: std::sync::OnceLock<Option<PolledThompsonRegex>>,
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.is_ok() || ret.as_ref().err().is_some_and(|message| !message.is_empty()))]
fn compile_exact_pattern(pattern: &str) -> Result<ExactPattern, String> {
    compile_exact_pattern_cancellable(pattern, &CancellationToken::never())
        .expect("a never-cancelled token cannot interrupt pattern compilation")
}

#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|inner| {
        inner.is_ok() || inner.as_ref().err().is_some_and(|message| !message.is_empty())
    }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn compile_exact_pattern_cancellable(
    pattern: &str,
    cancellation: &CancellationToken,
) -> Result<Result<ExactPattern, String>, jbotci_interrupt::Interrupted> {
    cancellation.check_entry()?;
    if pattern.starts_with('/') {
        Ok(compile_regex_pattern_cancellable(pattern, cancellation)?.map(ExactPattern::Regex))
    } else {
        Ok(compile_glob_pattern_cancellable(pattern, cancellation)?.map(ExactPattern::Glob))
    }
}

#[requires(pattern.starts_with('/'))]
#[ensures(
    ret.as_ref().is_ok_and(|inner| {
        inner.is_ok() || inner.as_ref().err().is_some_and(|message| !message.is_empty())
    }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn compile_regex_pattern_cancellable(
    pattern: &str,
    cancellation: &CancellationToken,
) -> Result<Result<CompiledRegex, String>, jbotci_interrupt::Interrupted> {
    cancellation.check_entry()?;
    let Some(body) = regex_pattern_body(pattern) else {
        return Ok(Err(format!(
            "Invalid regex pattern `{pattern}`: regex searches must be written as /.../."
        )));
    };
    if body.is_empty() {
        return Ok(Err(format!(
            "Invalid regex pattern `{pattern}`: regex body must not be empty."
        )));
    }

    // Regex is matched as an unanchored substring (like grep), so the caller's
    // own `^`/`$` anchors are meaningful: `/kla/` matches anywhere, `/^kla/`
    // anchors to the start, `/^kla$/` requires the whole word. (Glob patterns,
    // by contrast, always describe the whole word.) Case-insensitive by default;
    // the caller can override with an inline `(?-i)` flag.
    //
    // Longest unpolled call in `vlacku`: calling stock `regex::Regex::new` on
    // `(?i){body}` (`regex` 1.13.2 `src/builders.rs:50-85`, `regex-automata`
    // 0.4.19 `src/meta/strategy.rs:81-191`) as the authoritative admission
    // decision (preserving main's exact admission set and error text), plus
    // computing the structural NFA step-state and strategy-rate bound (via
    // `fast_ascii_step_states_upper_bound` on short plain ASCII patterns or
    // `Hir` parsing in `regex-automata` 0.4.19 `src/util/syntax.rs`, and, at
    // most once on demand if an entry is not rejected by
    // `is_impossible_for_target` and exceeds `REGEX_STOCK_MATCH_STEP_BUDGET`,
    // building the `Core::new` forward `thompson::NFA` under the 10 MiB
    // `nfa_size_limit`). Each unpolled compile step is linear in the
    // caller-supplied pattern plus the fixed engine size limits
    // (`nfa_size_limit` = 10 MiB, `onepass_size_limit` = 1 MiB,
    // `dfa_size_limit` = 40 KiB / `dfa_state_limit` = 30):
    // O(|pattern| + fixed_engine_size_limits). Updating `regex`,
    // `regex-automata`, or `regex-syntax` requires re-verifying these bounds.
    let pattern_source = format!("(?i){body}");
    let stock = match regex::Regex::new(&pattern_source) {
        Ok(stock) => stock,
        Err(error) => {
            return Ok(Err(format!("Invalid regex pattern `{pattern}`: {error}")));
        }
    };
    let (hir, stock_work, min_match_len_bound, max_anchored_len_bound, can_split_utf8_empty) =
        if let Some(fast_upper) =
            fast_ascii_step_states_upper_bound(body).filter(|&upper| upper <= 768)
        {
            (
                None,
                RegexStockWork::per_position(
                    fast_upper.saturating_mul(REGEX_STOCK_STEPS_PER_STATE_BYTE),
                ),
                0,
                usize::MAX,
                false,
            )
        } else {
            let parsed_hir = regex_automata_syntax::parse_with(
                &pattern_source,
                &RegexSyntaxConfig::new().utf8(true),
            )
            .expect("stock Regex::new accepted pattern_source under the identical syntax::Config");
            let stock_work = hir_stock_work(&parsed_hir);
            let props = parsed_hir.properties();
            // An absent minimum is inconclusive. In regex-syntax 0.8.12,
            // alternation and repetition can inherit it from an empty class
            // even when another branch or zero repetitions can match.
            let min_bound = props.minimum_len().unwrap_or(0);
            let max_bound = if props.look_set_prefix().contains(hir::Look::Start)
                && props.look_set_suffix().contains(hir::Look::End)
            {
                props.maximum_len().unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            let split_empty = hir_can_split_utf8_empty(props);
            (
                Some(parsed_hir),
                stock_work,
                min_bound,
                max_bound,
                split_empty,
            )
        };
    let max_stock_positions = stock_work.max_positions();
    let compiled = new!(CompiledRegex {
        stock,
        hir,
        stock_work,
        max_stock_positions,
        min_match_len_bound,
        max_anchored_len_bound,
        can_split_utf8_empty,
        polled: std::sync::OnceLock::new(),
    });
    cancellation.check_exit()?;
    Ok(Ok(compiled))
}

/// Builds the `Core::new` forward `thompson::NFA` on demand when a matchable
/// target exceeds `REGEX_STOCK_MATCH_STEP_BUDGET`. The `#[expensive_ensures]`
/// postcondition validates `hir_root_rev_step_states_upper_bound` against the
/// forward NFA built here (the reverse NFA is never built by `vlacku`).
#[requires(!pattern_source.is_empty())]
#[ensures(true)]
#[expensive_ensures(
    ret.as_ref().is_none_or(|polled| {
        let owned_hir;
        let check_hir = match cached_hir {
            Some(existing) => existing,
            None => {
                owned_hir = regex_automata_syntax::parse_with(
                    pattern_source,
                    &RegexSyntaxConfig::new().utf8(true),
                )
                .expect("stock Regex::new accepted pattern_source");
                &owned_hir
            }
        };
        nfa_step_states(&polled.nfa) <= hir_root_rev_step_states_upper_bound(check_hir)
    })
)]
fn build_polled_thompson_regex(
    pattern_source: &str,
    cached_hir: Option<&Hir>,
) -> Option<PolledThompsonRegex> {
    let owned_hir;
    let hir = match cached_hir {
        Some(existing) => existing,
        None => {
            owned_hir = regex_automata_syntax::parse_with(
                pattern_source,
                &RegexSyntaxConfig::new().utf8(true),
            )
            .expect("stock Regex::new accepted pattern_source under the identical syntax::Config");
            &owned_hir
        }
    };
    let min_match_len = hir.properties().minimum_len().unwrap_or(0);
    let mut lookm = LookMatcher::new();
    lookm.set_line_terminator(b'\n');
    let forward_config = thompson::Config::new()
        .utf8(true)
        .reverse(false)
        .nfa_size_limit(Some(REGEX_COMPILE_SIZE_LIMIT))
        .shrink(false)
        .which_captures(WhichCaptures::All)
        .look_matcher(lookm);
    match thompson::Compiler::new()
        .configure(forward_config)
        .build_many_from_hir(&[hir])
    {
        Ok(nfa_fwd) => Some(new!(PolledThompsonRegex {
            nfa: nfa_fwd,
            min_match_len,
        })),
        Err(_) => {
            // Upstream proof (`regex` 1.13.2 `src/builders.rs:50-85`,
            // `regex-automata` 0.4.19 `src/meta/strategy.rs:81-191, 465-550`):
            // `Regex::new` returns `Ok` only via a `Pre<P>` literal strategy
            // (`Pre::from_prefixes` at line 118 or
            // `Pre::from_alternation_literals` at line 138) or via `Core::new`
            // at line 158. `Core::new` runs this identical forward
            // `thompson::Compiler` build first (`strategy.rs:475-479`) under
            // the 10 MiB `nfa_size_limit`, and no post-NFA step in `Core::new`
            // or `strategy::new` can turn an NFA `BuildError` into `Ok`.
            // Therefore, when `Regex::new` accepts and the forward Thompson
            // build fails, `stock` necessarily selected a `Pre<P>` literal
            // strategy (and if `stock` selected `Pre<P>` while the forward NFA
            // still fits 10 MiB, `match_thompson_nfa_cancellable` evaluates
            // that equivalent forward NFA with 256-step polling).
            //
            // Per-entry search bound (`regex-automata` 0.4.19
            // `src/meta/strategy.rs:392-419`, `src/util/prefilter/*.rs`,
            // `aho-corasick` 1.1.5 `src/automaton.rs:1285-1360`,
            // `src/nfa/contiguous.rs:186-247, 479`, `src/dfa.rs:218-226`,
            // `src/packed/teddy/builder.rs:113`, `memchr` 2.8.3
            // `src/memmem/mod.rs:94-96`, `regex-syntax` 0.8.12
            // `src/hir/literal.rs:160-167, 620-626`): `Pre::from_prefixes` uses
            // `Memchr{,2,3}`, `Memmem`, `Teddy`, `ByteSet`, or `AhoCorasick`
            // `DFA`, and `Pre::from_alternation_literals` uses `AhoCorasick`
            // `ContiguousNFA` with `prefilter(false)` (at most `|target|`
            // failure links and `2 * |target|` state probes), so
            // `stock.is_match(target)` costs O(|target|) per entry. Updating
            // `regex`, `regex-automata`, `aho-corasick`, or `memchr` requires a
            // new read of this fallback cost bound.
            None
        }
    }
}

macro_rules! poll_local_regex_work {
    ($work:ident, $delta:expr, $cancellation:expr) => {{
        $work = $work.saturating_add($delta);
        if $work >= WorkCounter::CHUNK {
            $work %= WorkCounter::CHUNK;
            $cancellation.check()?;
            #[cfg(test)]
            record_regex_match_chunk();
        }
    }};
}

#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|value| *value != 0)
        || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn next_regex_generation(
    generation: &mut u32,
    visited_gen: &mut [u32],
    work: &mut usize,
    cancellation: &CancellationToken,
) -> Result<u32, jbotci_interrupt::Interrupted> {
    *generation = generation.wrapping_add(1);
    if *generation == 0 {
        for chunk in visited_gen.chunks_mut(WorkCounter::CHUNK) {
            let mut local_work = *work;
            let res: Result<(), jbotci_interrupt::Interrupted> = (|| {
                poll_local_regex_work!(local_work, chunk.len(), cancellation);
                Ok(())
            })();
            *work = local_work;
            res?;
            chunk.fill(0);
        }
        *generation = 1;
    }
    Ok(*generation)
}

impl CompiledRegex {
    /// Rejects targets outside the known HIR byte lengths before routing.
    /// An absent minimum gives no lower bound. A maximum applies only to
    /// patterns anchored at both ends (regex-automata 0.4.19,
    /// src/meta/regex.rs:2098-2137, regex-syntax 0.8.12,
    /// src/hir/mod.rs:2360-2378, 2503-2508, 2603-2609).
    #[inline]
    #[requires(true)]
    #[ensures(true)]
    fn is_impossible_for_target(&self, target: &str) -> bool {
        let len = target.len();
        len < self.min_match_len_bound || len > self.max_anchored_len_bound
    }

    #[inline]
    #[requires(true)]
    #[ensures(true)]
    fn fits_stock_budget_for_target(&self, target: &str) -> bool {
        // An empty match inside a scalar makes `empty::skip_splits` retry
        // from the next byte of the input range, potentially scanning the
        // same prefix again (regex-automata 0.4.19, src/util/empty.rs:243-263).
        // `hir_can_split_utf8_empty` identifies the assertions that can cause
        // this. An ASCII target has no interior scalar positions.
        //
        // The constructor subtracts any fixed work from B, then divides
        // the remaining budget by the per-position rate. Updating
        // `regex-automata` requires a new read of `empty::skip_splits` for this
        // bound.
        (!self.can_split_utf8_empty || target.is_ascii()) && target.len() < self.max_stock_positions
    }

    /// Upstream per-entry `stock.is_match(target)` state-evaluation and
    /// byte-transition bound (`regex` 1.13.2 `src/regex/string.rs:177`,
    /// `regex-automata` 0.4.19 `src/meta/regex.rs:531-541`,
    /// `src/meta/strategy.rs:81-191, 344, 641-662, 772-800, 916-978,
    /// 1064-1076, 1166-1321, 1449-1467, 1570-1775, 1854-1870`):
    /// - Counted unit: NFA state evaluations (`PikeVM`, `BoundedBacktracker`,
    ///   and lazy-DFA `determinize` active/closure state visits) plus full-DFA,
    ///   `OnePass`, and prefilter byte transitions. The state-evaluation budget
    ///   does not bound hashing, copying, or cache resets in those units.
    ///   In regex-automata 0.4.19, the 2 MiB `hybrid_cache_capacity` bounds
    ///   the accounted data per cache clear (`src/meta/regex.rs:3239`,
    ///   `src/hybrid/dfa.rs:2772-2810`). A cache can clear more than three
    ///   times. After the first three clears since a cache reset, each clear
    ///   needs at least 10 searched bytes per stored state, or the lazy DFA
    ///   gives up (`src/meta/wrappers.rs:589-590, 1113-1114`,
    ///   `src/hybrid/dfa.rs:2360-2427`). A clear consumes that progress
    ///   credit (`src/hybrid/dfa.rs:2457-2472`). Only the first clear per cache
    ///   in a call can use credit from earlier calls. The bounded probe bytes
    ///   in the current call pay for each later efficiency-checked clear.
    /// - Let `P = target.len() + 1` (`H = target.len()`), `S_fwd =
    ///   hir_root_fwd_step_states_upper_bound(hir)` (`>= 5`, charging 4 active
    ///   UTF-8 depth slots per non-ASCII `ClassUnicode` compiled by
    ///   `Utf8Compiler`), and `S_rev = hir_root_rev_step_states_upper_bound(hir)`
    ///   (counting extra `State::Union` alternates beyond 2 so partial epsilon
    ///   removal in `src/nfa/thompson/builder.rs:445-552` never hides fan-out).
    /// - A known positive minimum rules out empty matches. For a zero or
    ///   unknown minimum, `hir_can_split_utf8_empty` detects the ASCII word
    ///   assertions that can match inside a scalar. The stock route excludes
    ///   those patterns on non-ASCII targets, so `empty::skip_splits`
    ///   (src/util/empty.rs:243-263) does not retry.
    /// - Full DFA (`src/dfa/search.rs:45-194`), `OnePass`
    ///   (`src/dfa/onepass.rs:2114-2186`), and `Pre<P>` perform `<= 2 * P`
    ///   transitions.
    /// - `BoundedBacktracker` (`src/nfa/thompson/backtrack.rs:1470, 1841-1871`)
    ///   visits each reachable `(StateID, offset)` at most once (`<= S_fwd * P`).
    /// - `PikeVM` (`src/nfa/thompson/pikevm.rs:1276-1385, 1472-1754`) inserts
    ///   each active/closure state into `curr.set` and `next.set` at most once
    ///   per position (`<= 2 * S_fwd * P`).
    /// - Lazy `Hybrid` DFA (`src/hybrid/search.rs:50-295`,
    ///   `src/hybrid/dfa.rs:2119-2241`, `src/util/determinize/mod.rs:92-579`)
    ///   evaluates `<= 4 * S` states per uncached byte/EOI transition and
    ///   `<= 2 * S` per uncached start lookup:
    ///   - `Core::is_match`: forward DFA/Hybrid (`<= 6 * S_fwd * P`) + prefilter
    ///     (`<= 2 * P`) + fallback `is_match_nofail` (`<= 2 * S_fwd * P`) <=
    ///     `(8 * S_fwd + 2) * P <= 9 * S_fwd * P`.
    ///   - `ReverseAnchored::is_match` (only when `!anchored_start &&
    ///     anchored_end`): 1 anchored reverse scan (`<= 6 * S_rev * P`) +
    ///     fallback (`<= 2 * S_fwd * P`).
    ///     For an end-anchored fixed Unicode sequence, charge reverse work
    ///     once. The reverse scan seeds only the anchored start
    ///     (src/meta/strategy.rs:953-975, src/hybrid/search.rs:318-445).
    ///     Exact repetitions compile separate copies of their child
    ///     (src/nfa/thompson/compiler.rs:1344-1353). Valid UTF-8 gives each
    ///     copy of a class one start offset. Its byte states occupy at most
    ///     four consecutive offsets. The compiler patches the terminal
    ///     epsilon to the next fragment, and suffix sharing stays within
    ///     the class (compiler.rs:1526-1563). Literal bytes, assertions,
    ///     class union roots, and the match state each have one offset.
    ///     The reversed End assertion is Start, which the initial context
    ///     handles. It cannot trigger another closure in determinize::next
    ///     (src/util/determinize/mod.rs:92-351, 485-552).
    ///     Charge a consuming state at each offset for its entry in the new
    ///     state, insertion and evaluation in the current set, and two
    ///     visits for seeding its successor's closure. Charge each epsilon
    ///     edge followed in closure to its source, including duplicate
    ///     visits to a destination (determinize/mod.rs:369-477). The union
    ///     weight covers these edges: n edges cost at most twice the weight
    ///     1 + max(0, n - 2). Epsilon states have one offset.
    ///     The fixed charge is (4 + 4 * 5) * S_rev, with the first term for
    ///     the initial closure and start state (hybrid/dfa.rs:2210-2240).
    ///     The per-position Core rate also covers reverse byte transitions
    ///     and the forward no-fail fallback.
    ///   - `ReverseSuffix::is_match` (only when `!anchored_start` and suffix
    ///     extraction has non-empty `longest_common_suffix`): prefilter
    ///     (`<= 2 * P`) + `<= H` reverse starts (`<= 2 * S_rev * H`) and
    ///     `<= 2 * P + 1` reverse byte/EOI steps (`src/meta/limited.rs:137-169`,
    ///     `<= 11 * S_rev * P` total reverse) + fallback (`<= 2 * S_fwd * P`)
    ///     `<= (11 * S_rev + 3 * S_fwd) * P`.
    ///   - `ReverseInner::is_match` (only when `!anchored_start` and a flattened
    ///     top-level `Concat` split `i >= 1` passes `has_no_earlier_match`,
    ///     building `nfarev` on `concat[..i]` with `S_rev_inner` step-states):
    ///     prefilter (`<= 2 * P`) + `<= 11 * S_rev_inner * P` reverse +
    ///     forward probes (`src/meta/strategy.rs:1658-1718`: failed probe `r_j`
    ///     assigns `min_pre_start = stopat_j` at line 1701 and loop tail assigns
    ///     `min_match_start = litmatch.end` at line 1717; probe `r_{j+1}` passes
    ///     `litmatch.start >= min_pre_start` at line 1671 so
    ///     `litmatch_{r_{j+1}}.start >= stopat_j`, and since inner literals are
    ///     non-empty, at `r_{j+2}` `min_match_start >= litmatch_{r_{j+2}-1}.end
    ///     > stopat_j`; apart from at most one `litmatch.start == 1` probe at
    ///     `at_0 == 0` in `limited.rs:156`, `hm_start_{r_{j+2}} >=
    ///     min_match_start > stopat_j`, so odd probes, even probes, and the
    ///     at-most-one `at_0 == 0` probe sum to `sum(L_fwd + 1) <= 3 * P` plus
    ///     `<= H` starts = `<= 14 * S_fwd * P`) + fallback (`<= 2 * S_fwd * P`)
    ///     `<= (11 * S_rev_inner + 17 * S_fwd) * P`.
    /// - Updating `regex` or `regex-automata` requires a new read of these
    ///   upstream routines to re-verify these strategy bounds.
    #[requires(true)]
    #[ensures(true)]
    fn polled_nfa(&self) -> Option<&PolledThompsonRegex> {
        self.polled
            .get_or_init(|| build_polled_thompson_regex(self.stock.as_str(), self.hir.as_ref()))
            .as_ref()
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn uses_stock_for_target(&self, target: &str) -> bool {
        self.is_impossible_for_target(target)
            || self.fits_stock_budget_for_target(target)
            || self.polled_nfa().is_none()
    }

    #[inline]
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    fn is_match_cancellable(
        &self,
        target: &str,
        scratch: &mut PatternScratch,
        cancellation: &CancellationToken,
    ) -> Result<bool, jbotci_interrupt::Interrupted> {
        if self.is_impossible_for_target(target) {
            return Ok(false);
        }
        if self.fits_stock_budget_for_target(target) {
            return Ok(self.stock.is_match(target));
        }
        self.is_match_above_budget_cancellable(target, scratch, cancellation)
    }

    #[cold]
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    fn is_match_above_budget_cancellable(
        &self,
        target: &str,
        scratch: &mut PatternScratch,
        cancellation: &CancellationToken,
    ) -> Result<bool, jbotci_interrupt::Interrupted> {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "search.regex-match",
        ));
        let Some(polled) = self.polled_nfa() else {
            cancellation.check()?;
            #[cfg(test)]
            record_regex_match_chunk();
            return Ok(self.stock.is_match(target));
        };
        match_thompson_nfa_cancellable(
            &polled.nfa,
            polled.min_match_len,
            target,
            scratch,
            cancellation,
        )
    }
}

#[requires(
    !nfa.states().is_empty()
        && nfa.start_anchored().as_usize() < nfa.states().len()
        && nfa.start_unanchored().as_usize() < nfa.states().len()
)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn match_thompson_nfa_cancellable(
    nfa: &ThompsonNfa,
    min_match_len: usize,
    target: &str,
    scratch: &mut PatternScratch,
    cancellation: &CancellationToken,
) -> Result<bool, jbotci_interrupt::Interrupted> {
    let bytes = target.as_bytes();
    // The compiler maps an unknown minimum to zero, as permitted by
    // regex-automata 0.4.19, src/meta/regex.rs:2113-2119. Use that lower
    // bound to reject short targets and to stop seeding new start positions.
    if bytes.len() < min_match_len {
        cancellation.check()?;
        #[cfg(test)]
        record_regex_match_chunk();
        return Ok(false);
    }
    let state_count = nfa.states().len();
    let start_anchored = nfa.start_anchored();
    let always_start_anchored = nfa.is_always_start_anchored();
    let utf8_mode = nfa.is_utf8();
    scratch.with_mut(|data| {
        let mut work = data.regex_work;
        let outcome: Result<bool, jbotci_interrupt::Interrupted> = (|| {
            data.regex_curr.clear();
            data.regex_next.clear();
            data.regex_stack.clear();
            while data.regex_visited_gen.len() < state_count {
                let step = (state_count - data.regex_visited_gen.len()).min(WorkCounter::CHUNK);
                poll_local_regex_work!(work, step, cancellation);
                data.regex_visited_gen
                    .extend(std::iter::repeat_n(0u32, step));
            }

            let mut curr_gen: Option<u32> = None;
            for at in 0..=bytes.len() {
                poll_local_regex_work!(work, 1, cancellation);
                let boundary = target.is_char_boundary(at);
                let can_seed = boundary
                    && (at == 0 || !always_start_anchored)
                    && at.saturating_add(min_match_len) <= bytes.len();
                if can_seed {
                    let generation = match curr_gen {
                        Some(existing) => existing,
                        None => next_regex_generation(
                            &mut data.regex_generation,
                            &mut data.regex_visited_gen[..state_count],
                            &mut work,
                            cancellation,
                        )?,
                    };
                    epsilon_closure_cancellable(
                        nfa,
                        start_anchored,
                        bytes,
                        at,
                        generation,
                        &mut data.regex_visited_gen[..state_count],
                        &mut data.regex_stack,
                        &mut data.regex_curr,
                        &mut work,
                        cancellation,
                    )?;
                }
                if data.regex_curr.is_empty() {
                    curr_gen = None;
                    if (always_start_anchored && at > 0)
                        || at.saturating_add(min_match_len) > bytes.len()
                    {
                        break;
                    }
                    continue;
                }
                let next_gen = next_regex_generation(
                    &mut data.regex_generation,
                    &mut data.regex_visited_gen[..state_count],
                    &mut work,
                    cancellation,
                )?;
                for index in 0..data.regex_curr.len() {
                    poll_local_regex_work!(work, 1, cancellation);
                    let sid = data.regex_curr[index];
                    match *nfa.state(sid) {
                        ThompsonState::Match { .. } => {
                            if !utf8_mode || boundary {
                                return Ok(true);
                            }
                        }
                        ThompsonState::ByteRange { ref trans } => {
                            if at < bytes.len() && trans.matches_byte(bytes[at]) {
                                epsilon_closure_cancellable(
                                    nfa,
                                    trans.next,
                                    bytes,
                                    at + 1,
                                    next_gen,
                                    &mut data.regex_visited_gen[..state_count],
                                    &mut data.regex_stack,
                                    &mut data.regex_next,
                                    &mut work,
                                    cancellation,
                                )?;
                            }
                        }
                        ThompsonState::Sparse(ref sparse) => {
                            if at < bytes.len()
                                && let Some(next_sid) = sparse.matches_byte(bytes[at])
                            {
                                epsilon_closure_cancellable(
                                    nfa,
                                    next_sid,
                                    bytes,
                                    at + 1,
                                    next_gen,
                                    &mut data.regex_visited_gen[..state_count],
                                    &mut data.regex_stack,
                                    &mut data.regex_next,
                                    &mut work,
                                    cancellation,
                                )?;
                            }
                        }
                        ThompsonState::Dense(ref dense) => {
                            if at < bytes.len()
                                && let Some(next_sid) = dense.matches_byte(bytes[at])
                            {
                                epsilon_closure_cancellable(
                                    nfa,
                                    next_sid,
                                    bytes,
                                    at + 1,
                                    next_gen,
                                    &mut data.regex_visited_gen[..state_count],
                                    &mut data.regex_stack,
                                    &mut data.regex_next,
                                    &mut work,
                                    cancellation,
                                )?;
                            }
                        }
                        ThompsonState::Fail
                        | ThompsonState::Look { .. }
                        | ThompsonState::Union { .. }
                        | ThompsonState::BinaryUnion { .. }
                        | ThompsonState::Capture { .. } => {}
                    }
                }
                std::mem::swap(&mut data.regex_curr, &mut data.regex_next);
                data.regex_next.clear();
                curr_gen = (!data.regex_curr.is_empty()).then_some(next_gen);
            }
            Ok(false)
        })();
        data.regex_work = work;
        outcome
    })
}

#[allow(clippy::too_many_arguments)]
#[inline]
#[requires(
    seed.as_usize() < nfa.states().len()
        && at <= bytes.len()
        && visited_gen.len() == nfa.states().len()
)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn epsilon_closure_cancellable(
    nfa: &ThompsonNfa,
    seed: StateID,
    bytes: &[u8],
    at: usize,
    generation: u32,
    visited_gen: &mut [u32],
    stack: &mut Vec<StateID>,
    target_set: &mut Vec<StateID>,
    work: &mut usize,
    cancellation: &CancellationToken,
) -> Result<(), jbotci_interrupt::Interrupted> {
    let mut local_work = *work;
    stack.clear();
    stack.push(seed);
    while let Some(mut sid) = stack.pop() {
        loop {
            if local_work >= WorkCounter::CHUNK - 1 {
                local_work = 0;
                *work = 0;
                cancellation.check()?;
                #[cfg(test)]
                record_regex_match_chunk();
            } else {
                local_work += 1;
            }
            let index = sid.as_usize();
            if visited_gen[index] == generation {
                break;
            }
            visited_gen[index] = generation;
            match *nfa.state(sid) {
                ThompsonState::Fail => break,
                ThompsonState::Match { .. }
                | ThompsonState::ByteRange { .. }
                | ThompsonState::Sparse(_)
                | ThompsonState::Dense(_) => {
                    target_set.push(sid);
                    break;
                }
                ThompsonState::Look { look, next } => {
                    if nfa.look_matcher().matches(look, bytes, at) {
                        sid = next;
                    } else {
                        break;
                    }
                }
                ThompsonState::Capture { next, .. } => {
                    sid = next;
                }
                ThompsonState::BinaryUnion { alt1, alt2 } => {
                    stack.push(alt2);
                    sid = alt1;
                }
                ThompsonState::Union { ref alternates } => {
                    let Some((&first, rest)) = alternates.split_first() else {
                        break;
                    };
                    for chunk in rest.chunks(WorkCounter::CHUNK).rev() {
                        local_work = local_work.saturating_add(chunk.len());
                        if local_work >= WorkCounter::CHUNK {
                            local_work %= WorkCounter::CHUNK;
                            *work = local_work;
                            cancellation.check()?;
                            #[cfg(test)]
                            record_regex_match_chunk();
                        }
                        for &alt in chunk.iter().rev() {
                            stack.push(alt);
                        }
                    }
                    sid = first;
                }
            }
        }
    }
    *work = local_work;
    Ok(())
}

#[requires(pattern.starts_with('/'))]
#[ensures(ret.is_none() || pattern.ends_with('/'))]
fn regex_pattern_body(pattern: &str) -> Option<&str> {
    if pattern.len() < 2 || !pattern.ends_with('/') {
        return None;
    }
    Some(&pattern[1..pattern.len() - 1])
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|pattern| !pattern.tokens.is_empty()) || ret.is_err())]
fn compile_glob_pattern(pattern: &str) -> Result<GlobPattern, String> {
    compile_glob_pattern_cancellable(pattern, &CancellationToken::never())
        .expect("a never-cancelled token cannot interrupt glob compilation")
}

#[requires(true)]
#[ensures(
    ret.as_ref().is_ok_and(|inner| {
        inner.as_ref().is_ok_and(|compiled| !compiled.tokens.is_empty()) || inner.is_err()
    }) || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
)]
fn compile_glob_pattern_cancellable(
    pattern: &str,
    cancellation: &CancellationToken,
) -> Result<Result<GlobPattern, String>, jbotci_interrupt::Interrupted> {
    cancellation.check_entry()?;
    let compiled = {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "search.glob-normalize",
        ));
        // Tokenize the pattern, then key it as one sequence. The key function
        // decides which spaces stay and which letters a conversion keeps.
        let mut work = WorkCounter::new();
        let parts = glob_pattern_parts_cancellable(pattern, &mut work, cancellation)?;
        let keyed = match normalize_lookup_pattern_cancellable(&parts, cancellation)? {
            Ok(keyed) => keyed,
            Err(error) => {
                return Ok(Err(format!("Invalid glob pattern `{pattern}`: {error}.")));
            }
        };
        let mut tokens = Vec::new();
        for part in &keyed {
            if work.poll(1, cancellation)? {
                #[cfg(test)]
                record_glob_normalize_chunk();
            }
            if let Some(text) = part.text() {
                for value in text.chars() {
                    if work.poll(1, cancellation)? {
                        #[cfg(test)]
                        record_glob_normalize_chunk();
                    }
                    tokens.push(GlobToken::Literal(value));
                }
            } else if let Some(token) = part.wildcard() {
                tokens.push(*token);
            }
        }
        if tokens.is_empty() {
            Err("Glob pattern must contain at least one searchable character.".to_owned())
        } else {
            Ok(GlobPattern { tokens })
        }
    };
    cancellation.check_exit()?;
    Ok(compiled)
}

/// Split `pattern` into literal slices and wildcard tokens.
///
/// Consecutive `*` tokens become one `*` token. The slices borrow `pattern`.
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn glob_pattern_parts(pattern: &str) -> Vec<LookupPatternPart<'_, GlobToken>> {
    let mut work = WorkCounter::new();
    glob_pattern_parts_cancellable(pattern, &mut work, &CancellationToken::never())
        .expect("a never-cancelled token cannot interrupt glob tokenization")
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn glob_pattern_parts_cancellable<'pattern>(
    pattern: &'pattern str,
    work: &mut WorkCounter,
    cancellation: &CancellationToken,
) -> Result<Vec<LookupPatternPart<'pattern, GlobToken>>, jbotci_interrupt::Interrupted> {
    let mut parts = Vec::new();
    let mut literal_start = 0;
    let mut last_was_star = false;
    for (index, value) in pattern.char_indices() {
        if work.poll(1, cancellation)? {
            #[cfg(test)]
            record_glob_normalize_chunk();
        }
        let wildcard = match value {
            '$' => Some(GlobToken::Consonant),
            '@' => Some(GlobToken::Vowel),
            '?' => Some(GlobToken::AnyOne),
            '*' => Some(GlobToken::AnyMany),
            _ => None,
        };
        if let Some(token) = wildcard {
            if literal_start < index {
                parts.push(LookupPatternPart::Literal(&pattern[literal_start..index]));
            }
            if token != GlobToken::AnyMany || !last_was_star {
                parts.push(LookupPatternPart::Wildcard(token));
            }
            last_was_star = token == GlobToken::AnyMany;
            literal_start = index + value.len_utf8();
        } else {
            last_was_star = false;
        }
    }
    if literal_start < pattern.len() {
        parts.push(LookupPatternPart::Literal(&pattern[literal_start..]));
    }
    Ok(parts)
}

#[requires(true)]
#[ensures(true)]
fn is_glob_wildcard(value: char) -> bool {
    matches!(value, '@' | '$' | '?' | '*')
}

#[cold]
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn poll_glob_row_chunk(
    cancellation: &CancellationToken,
) -> Result<(), jbotci_interrupt::Interrupted> {
    let _row_stage =
        jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("search.glob-row"));
    cancellation.check()?;
    #[cfg(test)]
    record_glob_row_chunk();
    Ok(())
}

#[cold]
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn poll_glob_dp_chunk(
    cancellation: &CancellationToken,
) -> Result<(), jbotci_interrupt::Interrupted> {
    let _dp_stage =
        jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("search.glob-dp"));
    cancellation.check()?;
    #[cfg(test)]
    record_glob_dp_chunk();
    Ok(())
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn glob_matches_cancellable(
    tokens: &[GlobToken],
    target: &str,
    scratch: &mut PatternScratch,
    cancellation: &CancellationToken,
) -> Result<bool, jbotci_interrupt::Interrupted> {
    scratch.with_mut(|data| {
        {
            let mut row_work = 0usize;
            data.glob_chars.clear();
            for ch in target.chars() {
                row_work += 1;
                if row_work >= WorkCounter::CHUNK {
                    row_work = 0;
                    poll_glob_row_chunk(cancellation)?;
                }
                data.glob_chars.push(ch);
            }
            let row_len = data.glob_chars.len() + 1;
            data.glob_previous.clear();
            data.glob_current.clear();
            for index in 0..row_len {
                row_work += 2;
                if row_work >= WorkCounter::CHUNK {
                    row_work -= WorkCounter::CHUNK;
                    poll_glob_row_chunk(cancellation)?;
                }
                data.glob_previous.push(index == 0);
                data.glob_current.push(false);
            }
        }

        let target_len = data.glob_chars.len();
        {
            let mut dp_work = 0usize;
            for token in tokens {
                match token {
                    GlobToken::AnyMany => {
                        dp_work += 1;
                        if dp_work >= WorkCounter::CHUNK {
                            dp_work = 0;
                            poll_glob_dp_chunk(cancellation)?;
                        }
                        data.glob_current[0] = data.glob_previous[0];
                        for target_index in 1..=target_len {
                            dp_work += 1;
                            if dp_work >= WorkCounter::CHUNK {
                                dp_work = 0;
                                poll_glob_dp_chunk(cancellation)?;
                            }
                            data.glob_current[target_index] = data.glob_previous[target_index]
                                || data.glob_current[target_index - 1];
                        }
                    }
                    token => {
                        dp_work += 1;
                        if dp_work >= WorkCounter::CHUNK {
                            dp_work = 0;
                            poll_glob_dp_chunk(cancellation)?;
                        }
                        data.glob_current[0] = false;
                        for (target_index, &target_char) in data.glob_chars.iter().enumerate() {
                            dp_work += 1;
                            if dp_work >= WorkCounter::CHUNK {
                                dp_work = 0;
                                poll_glob_dp_chunk(cancellation)?;
                            }
                            data.glob_current[target_index + 1] = data.glob_previous[target_index]
                                && glob_token_matches(*token, target_char);
                        }
                    }
                }
                std::mem::swap(&mut data.glob_previous, &mut data.glob_current);
            }
        }
        Ok(data.glob_previous[target_len])
    })
}

#[requires(true)]
#[ensures(true)]
fn glob_token_matches(token: GlobToken, value: char) -> bool {
    match token {
        GlobToken::Literal(expected) => value == expected,
        GlobToken::Consonant => is_lojban_consonant(value),
        GlobToken::Vowel => is_lojban_vowel(value),
        GlobToken::AnyOne => true,
        GlobToken::AnyMany => true,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_lojban_consonant(value: char) -> bool {
    matches!(
        value,
        'b' | 'c'
            | 'd'
            | 'f'
            | 'g'
            | 'j'
            | 'k'
            | 'l'
            | 'm'
            | 'n'
            | 'p'
            | 'r'
            | 's'
            | 't'
            | 'v'
            | 'x'
            | 'z'
    )
}

#[requires(true)]
#[ensures(true)]
fn is_lojban_vowel(value: char) -> bool {
    matches!(value, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

#[cfg(test)]
mod tests {
    use super::*;
    use bityzba::requires;
    use jbotci_dictionary::{
        CmavoSequenceIndexEntry, DefinitionId, DictionaryPatternEntry, DictionaryUser, Rafsi,
        RafsiClaimKind, RafsiIndexEntry, Score, StoredKey, WordIndexEntry, build_owned_indexes,
    };
    use jbotci_interrupt::{CancellationSource, assert_exit_check};
    use jbotci_morphology::{
        is_period_character, is_separator_character, lex_single_word_shape,
        segment_words_with_modifiers, segment_words_with_modifiers_and_coverage_with_cache,
        trip_after_the_first_cmevla_boundary_visit, with_cmevla_boundary_budget,
    };

    #[requires(true)]
    #[ensures(true)]
    fn filter(value: &str) -> WordTypeFilter {
        WordTypeFilter::parse(value).expect("known word type filter")
    }

    /// The pattern, prefix and exact searches of a dictionary with literal
    /// entries of different scores, as one transcript: membership, order,
    /// every window of two, the outcome and the diagnostics.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn literal_entry_search_transcript() -> String {
        use std::fmt::Write as _;

        let scored = |word, word_type, score| DictionaryEntry {
            score: Score(score),
            ..synthetic_entry(word, word_type)
        };
        let dictionary = synthetic_dictionary(leak_slice(vec![
            scored("klama", jbotci_dictionary::WordType::Gismu, 4.0),
            scored("語", jbotci_dictionary::WordType::Fuivla, 1.0),
            scored("字", jbotci_dictionary::WordType::Fuivla, 3.0),
            scored("#", jbotci_dictionary::WordType::Fuivla, 2.0),
            scored("klaku", jbotci_dictionary::WordType::Gismu, 2.0),
            scored(",", jbotci_dictionary::WordType::Fuivla, 2.0),
            scored("bangu", jbotci_dictionary::WordType::Gismu, 5.0),
        ]));
        let mut transcript = String::new();
        for query in ["/^$/", "*", "kla*", "語", "書", "#"] {
            for (skip, count) in [(0, usize::MAX), (0, 2), (2, 2), (4, 2), (6, 2), (8, 2)] {
                let output = search(
                    dictionary,
                    &[VlackuRequest::valsi(query)],
                    &window(skip, count),
                );
                let cards = output
                    .cards
                    .iter()
                    .map(|card| {
                        format!(
                            "{} {} known={} invalid={}",
                            card.word,
                            card.word_type.as_deref().unwrap_or(""),
                            card.known,
                            card.invalid_lojban_word
                        )
                    })
                    .collect::<Vec<_>>();
                // The unlimited window prints a fixed label, so the
                // transcript does not depend on the pointer width.
                let count = if count == usize::MAX {
                    "all".to_owned()
                } else {
                    count.to_string()
                };
                writeln!(
                    transcript,
                    "valsi {query} skip={skip} count={count}: {cards:?} {:?} hidden={} {:?}",
                    output.outcome, output.vote_filter_hid_results, output.diagnostics
                )
                .unwrap();
            }
        }
        for prefix in ["", "kla", "x"] {
            let words = dictionary
                .entries_by_word_prefix(
                    &jbotci_dictionary::LookupPrefix::from_typed(prefix).expect("prefix"),
                )
                .map(|entry| entry.word)
                .collect::<Vec<_>>();
            writeln!(transcript, "prefix {prefix:?}: {words:?}").unwrap();
        }
        transcript
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn literal_entries_search_as_on_main() {
        let transcript = literal_entry_search_transcript();
        if std::env::var_os("JBOTCI_PRINT_LITERAL_TRANSCRIPT").is_some() {
            println!("BEGIN-TRANSCRIPT\n{transcript}END-TRANSCRIPT");
        }
        assert_eq!(transcript, LITERAL_ENTRY_SEARCH_ON_MAIN);
    }

    /// The transcript of [`literal_entry_search_transcript`] on main
    /// (7bedb21d55), where every spelling with no readable letter shared the
    /// empty key. Set `JBOTCI_PRINT_LITERAL_TRANSCRIPT` to print it again.
    /// Main printed the unlimited window as the decimal value of
    /// `usize::MAX`. Here it is `count=all`, the label that the transcript
    /// prints now, and every other byte is as main printed it.
    const LITERAL_ENTRY_SEARCH_ON_MAIN: &str = r##"valsi /^$/ skip=0 count=all: ["語 fu'ivla known=true invalid=true", "字 fu'ivla known=true invalid=true", "# fu'ivla known=true invalid=true", ", fu'ivla known=true invalid=true"] Found hidden=false []
valsi /^$/ skip=0 count=2: ["語 fu'ivla known=true invalid=true", "字 fu'ivla known=true invalid=true"] Found hidden=false []
valsi /^$/ skip=2 count=2: ["# fu'ivla known=true invalid=true", ", fu'ivla known=true invalid=true"] Found hidden=false []
valsi /^$/ skip=4 count=2: [] ValidMissing hidden=false []
valsi /^$/ skip=6 count=2: [] ValidMissing hidden=false []
valsi /^$/ skip=8 count=2: [] ValidMissing hidden=false []
valsi * skip=0 count=all: ["klama gismu known=true invalid=false", "語 fu'ivla known=true invalid=true", "字 fu'ivla known=true invalid=true", "# fu'ivla known=true invalid=true", "klaku gismu known=true invalid=false", ", fu'ivla known=true invalid=true", "bangu gismu known=true invalid=false"] Found hidden=false []
valsi * skip=0 count=2: ["klama gismu known=true invalid=false", "語 fu'ivla known=true invalid=true"] Found hidden=false []
valsi * skip=2 count=2: ["字 fu'ivla known=true invalid=true", "# fu'ivla known=true invalid=true"] Found hidden=false []
valsi * skip=4 count=2: ["klaku gismu known=true invalid=false", ", fu'ivla known=true invalid=true"] Found hidden=false []
valsi * skip=6 count=2: ["bangu gismu known=true invalid=false"] Found hidden=false []
valsi * skip=8 count=2: [] ValidMissing hidden=false []
valsi kla* skip=0 count=all: ["klama gismu known=true invalid=false", "klaku gismu known=true invalid=false"] Found hidden=false []
valsi kla* skip=0 count=2: ["klama gismu known=true invalid=false", "klaku gismu known=true invalid=false"] Found hidden=false []
valsi kla* skip=2 count=2: [] ValidMissing hidden=false []
valsi kla* skip=4 count=2: [] ValidMissing hidden=false []
valsi kla* skip=6 count=2: [] ValidMissing hidden=false []
valsi kla* skip=8 count=2: [] ValidMissing hidden=false []
valsi 語 skip=0 count=all: ["語 fu'ivla known=true invalid=true"] Found hidden=false ["Invalid Lojban word: 語 (unsupported character `語`)"]
valsi 語 skip=0 count=2: ["語 fu'ivla known=true invalid=true"] Found hidden=false ["Invalid Lojban word: 語 (unsupported character `語`)"]
valsi 語 skip=2 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: 語 (unsupported character `語`)"]
valsi 語 skip=4 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: 語 (unsupported character `語`)"]
valsi 語 skip=6 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: 語 (unsupported character `語`)"]
valsi 語 skip=8 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: 語 (unsupported character `語`)"]
valsi 書 skip=0 count=all: [] Invalid hidden=false ["Invalid Lojban word: 書 (unsupported character `書`)"]
valsi 書 skip=0 count=2: [] Invalid hidden=false ["Invalid Lojban word: 書 (unsupported character `書`)"]
valsi 書 skip=2 count=2: [] Invalid hidden=false ["Invalid Lojban word: 書 (unsupported character `書`)"]
valsi 書 skip=4 count=2: [] Invalid hidden=false ["Invalid Lojban word: 書 (unsupported character `書`)"]
valsi 書 skip=6 count=2: [] Invalid hidden=false ["Invalid Lojban word: 書 (unsupported character `書`)"]
valsi 書 skip=8 count=2: [] Invalid hidden=false ["Invalid Lojban word: 書 (unsupported character `書`)"]
valsi # skip=0 count=all: ["# fu'ivla known=true invalid=true"] Found hidden=false ["Invalid Lojban word: # (unsupported character `#`)"]
valsi # skip=0 count=2: ["# fu'ivla known=true invalid=true"] Found hidden=false ["Invalid Lojban word: # (unsupported character `#`)"]
valsi # skip=2 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: # (unsupported character `#`)"]
valsi # skip=4 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: # (unsupported character `#`)"]
valsi # skip=6 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: # (unsupported character `#`)"]
valsi # skip=8 count=2: [] ValidMissing hidden=false ["Invalid Lojban word: # (unsupported character `#`)"]
prefix "": ["字", "#", ",", "語", "bangu", "klaku", "klama"]
prefix "kla": ["klaku", "klama"]
prefix "x": []
"##;

    #[requires(count > 0)]
    #[ensures(ret.skip == skip && ret.count == count)]
    fn window(skip: usize, count: usize) -> VlackuSearchOptions {
        VlackuSearchOptions::default().with_data(data! {
            skip: skip,
            count: count,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rafsi_wildcards_do_not_match_derived_fuivla_stems() {
        // The expected lists are main's results. A derived fu'ivla stem is in
        // the exact rafsi index only, so it does not bury the listed and
        // universal forms in a wildcard search (#1136).
        let options = VlackuSearchOptions::default().with_data(data! {
            count: usize::MAX,
        });
        let dictionary = jbotci_dictionary_data::english();
        for (pattern, expected) in [
            (
                "ban*",
                &[
                    "bancu", "bandu", "banfi", "bangu", "banli", "banro", "banxa", "banzu",
                ][..],
            ),
            ("spa*", &["spaji", "spali", "spano", "spati"][..]),
        ] {
            let output =
                run_vlacku_requests(dictionary, &[VlackuRequest::rafsi(pattern)], &options)
                    .expect("rafsi pattern lookup");
            let words = output
                .cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>();
            assert_eq!(words, expected, "{pattern}");
        }
        // The exact rafsi lookup still finds the stem.
        let exact = run_vlacku_requests(dictionary, &[VlackuRequest::rafsi("ierx")], &options)
            .expect("exact rafsi lookup");
        assert!(exact.cards.iter().any(|card| card.word == "ierxi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_query_with_a_space_shows_the_phrase_then_each_word() {
        // Owner ruling for #1130 (2026-11-27): the exact phrase match comes
        // first, then the result for each word on its own. The CLI, MCP,
        // Discord and the web all run `run_vlacku_requests`.
        let options = VlackuSearchOptions::default().with_data(data! {
            count: usize::MAX,
        });
        let dictionary = jbotci_dictionary_data::english();
        let words = |query: &str| {
            run_vlacku_requests(dictionary, &[VlackuRequest::valsi(query)], &options)
                .expect("valsi lookup")
                .cards
                .iter()
                .map(|card| card.word.clone())
                .collect::<Vec<_>>()
        };
        for query in ["ma u", "ma;u", "  ma   u "] {
            assert_eq!(words(query), ["ma;u", "ma", "u"], "{query:?}");
        }
        // With no exact phrase match, the words alone show, as before.
        assert_eq!(words("mi klama"), ["mi", "klama"]);
        // A one-word query has no word results to add.
        assert_eq!(words("klama"), ["klama"]);
        // A glob matches whole keys, so a space in a pattern matches a space
        // in a headword key, and the pattern is not split into words.
        let globbed = words("ma u*");
        assert!(globbed.iter().any(|word| word == "ma;u"), "{globbed:?}");
        assert!(!globbed.iter().any(|word| word == "ma"), "{globbed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn apostrophe_spellings_rank_the_higher_scored_entry_first() {
        let options = VlackuSearchOptions::default().with_data(data! {
            count: usize::MAX,
        });
        let dictionary = jbotci_dictionary_data::english();
        let valsi = run_vlacku_requests(
            dictionary,
            &[VlackuRequest::valsi("gaurki\u{02bc}u")],
            &options,
        )
        .expect("valsi lookup");
        assert_eq!(
            valsi
                .cards
                .iter()
                .map(|card| (card.word.as_str(), card.votes))
                .collect::<Vec<_>>(),
            vec![("gaurki'u", Some(1)), ("gaurkihu", Some(-2))]
        );
        let lujvo = run_vlacku_requests(
            dictionary,
            &[VlackuRequest::lujvo("gaurki\u{02bc}u")],
            &options,
        )
        .expect("lujvo lookup");
        let words = lujvo
            .cards
            .iter()
            .map(|card| card.word.as_str())
            .collect::<Vec<_>>();
        assert_eq!(&words[..2], ["gaurki'u", "gaurkihu"]);
        assert!(words.iter().position(|word| *word == "gasnu").unwrap() > 1);
        assert!(words.iter().position(|word| *word == "krinu").unwrap() > 1);
    }

    #[requires(true)]
    #[ensures(true)]
    fn words(cards: &[VlackuCard]) -> Vec<&str> {
        cards.iter().map(|card| card.word.as_str()).collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn search(
        dictionary: &Dictionary<'_>,
        requests: &[VlackuRequest],
        options: &VlackuSearchOptions,
    ) -> VlackuSearchOutput {
        super::run_vlacku_requests(dictionary, requests, options)
            .expect("the test token stays clear")
    }

    #[requires(!value.is_empty())]
    #[ensures(!ret.is_empty())]
    fn leak_string(value: String) -> &'static str {
        Box::leak(value.into_boxed_str())
    }

    #[requires(true)]
    #[ensures(true)]
    fn leak_slice<T>(value: Vec<T>) -> &'static [T] {
        Box::leak(value.into_boxed_slice())
    }

    #[requires(true)]
    #[ensures(ret.word == word)]
    fn synthetic_entry(word: &'static str, word_type: WordType) -> DictionaryEntry<'static> {
        DictionaryEntry {
            word,
            word_type,
            definition: "synthetic definition",
            definition_id: DefinitionId(1),
            notes: "",
            score: Score(1.0),
            gloss_keywords: &[],
            place_keywords: &[],
            rafsi: &[],
            selmaho: None,
            etymology: None,
            jargon: None,
            user: DictionaryUser {
                username: "synthetic",
                realname: None,
            },
        }
    }

    #[requires(true)]
    #[ensures(ret.entries().len() == entries.len())]
    fn synthetic_dictionary(
        entries: &'static [DictionaryEntry<'static>],
    ) -> &'static Dictionary<'static> {
        let indexes = build_owned_indexes(entries).unwrap().into_data();
        let word_index = leak_slice(
            indexes
                .word_index
                .into_iter()
                .map(|entry| WordIndexEntry {
                    key: entry.key.into_leaked(),
                    targets: leak_slice(entry.targets),
                })
                .collect::<Vec<_>>(),
        );
        let rafsi_index = leak_slice(
            indexes
                .rafsi_index
                .into_iter()
                .map(|entry| RafsiIndexEntry {
                    key: entry.key.into_leaked(),
                    targets: leak_slice(entry.targets),
                })
                .collect::<Vec<_>>(),
        );
        let pattern_index = leak_slice(
            indexes
                .pattern_index
                .into_iter()
                .map(|entry| DictionaryPatternEntry {
                    entry_index: entry.entry_index,
                    word_key: entry.word_key.into_leaked(),
                    rafsi_keys: leak_slice(
                        entry
                            .rafsi_keys
                            .into_iter()
                            .map(StoredKey::into_leaked)
                            .collect::<Vec<_>>(),
                    ),
                })
                .collect::<Vec<_>>(),
        );
        let cmavo_sequence_index = leak_slice(
            indexes
                .cmavo_sequence_index
                .into_iter()
                .map(|entry| {
                    let entry = entry.into_data();
                    CmavoSequenceIndexEntry::from_static_parts(
                        leak_slice(
                            entry
                                .components
                                .into_iter()
                                .map(leak_string)
                                .collect::<Vec<_>>(),
                        ),
                        leak_slice(entry.targets),
                    )
                })
                .collect::<Vec<_>>(),
        );
        Box::leak(Box::new(Dictionary::from_static_slices(
            entries,
            word_index,
            rafsi_index,
            pattern_index,
            &[],
            &[],
            cmavo_sequence_index,
            indexes.max_cmavo_sequence_len,
        )))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_window_into_a_search_is_that_stretch_of_the_whole_result() {
        let dictionary = jbotci_dictionary_data::english();
        let whole = search(
            dictionary,
            &[VlackuRequest::valsi("kla*")],
            &window(0, usize::MAX),
        );
        assert!(
            whole.cards.len() > 16,
            "the fixture needs more than three pages: {}",
            whole.cards.len()
        );

        let third_page = search(dictionary, &[VlackuRequest::valsi("kla*")], &window(10, 6));
        assert_eq!(words(&third_page.cards), words(&whole.cards)[10..16]);

        // Sound search ranks before it windows, so the window has to be the
        // same stretch of the ranking rather than of the dictionary.
        let whole_sound = search(dictionary, &[VlackuRequest::sound("klama")], &window(0, 16));
        let later_sound = search(dictionary, &[VlackuRequest::sound("klama")], &window(10, 6));
        assert_eq!(words(&later_sound.cards), words(&whole_sound.cards)[10..16]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_window_into_a_literal_lookup_is_that_stretch_of_the_whole_result() {
        /// What a caller shows at once, and so the step this walks in.
        const PAGE: usize = 5;
        let dictionary = jbotci_dictionary_data::english();
        let sources = VlackuSearchOptions::default().with_data(data! {
            count: usize::MAX,
            decompose_lujvo: true,
        });
        // A word looked up as itself, a rafsi, and a lujvo whose source words
        // and final segment make a result list longer than one page.
        for request in [
            VlackuRequest::valsi("brivla"),
            VlackuRequest::rafsi("kla"),
            VlackuRequest::lujvo("backemselrerkru"),
        ] {
            let whole = search(dictionary, std::slice::from_ref(&request), &sources);
            assert!(
                !whole.cards.is_empty(),
                "{request:?} finds nothing to page through"
            );
            for start in (0..whole.cards.len()).step_by(PAGE) {
                let window = search(
                    dictionary,
                    std::slice::from_ref(&request),
                    &sources.clone().with_data(data! {
                        skip: start,
                        count: PAGE + 1,
                    }),
                );
                let end = (start + PAGE + 1).min(whole.cards.len());
                assert_eq!(
                    window.cards,
                    whole.cards[start..end],
                    "{request:?} from {start}"
                );
                assert_eq!(window.outcome, whole.outcome, "{request:?} from {start}");
            }
            // A window past the end holds nothing rather than the last page
            // over again.
            let past_the_end = search(
                dictionary,
                std::slice::from_ref(&request),
                &sources.clone().with_data(data! {
                    skip: whole.cards.len(),
                    count: PAGE + 1,
                }),
            );
            assert!(past_the_end.cards.is_empty(), "{request:?} past the end");
        }

        let long = search(
            dictionary,
            &[VlackuRequest::lujvo("backemselrerkru")],
            &sources,
        );
        assert!(
            long.cards.len() > PAGE,
            "the lujvo fixture must span more than one page: {}",
            long.cards.len()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn source_words_follow_the_word_that_led_to_them_only_when_it_is_shown() {
        let dictionary = jbotci_dictionary_data::english();
        let gismu_only = VlackuSearchOptions::default().with_data(data! {
            count: usize::MAX,
            decompose_lujvo: true,
            word_types: vec![WordTypeFilter::Gismu],
        });

        // A word the dictionary holds: filtering the lujvo away takes the
        // words it is built from with it, because they were offered as its
        // parts.
        let attested = search(
            dictionary,
            &[VlackuRequest::valsi("lojbangirzu")],
            &gismu_only,
        );
        assert!(words(&attested.cards).is_empty(), "{:?}", attested.cards);

        // A word it does not hold: the lookup itself is the reason its parts
        // are offered, and they are results in their own right, so a filter
        // that excludes the lujvo still shows them.
        let missing = search(dictionary, &[VlackuRequest::valsi("klabajra")], &gismu_only);
        assert_eq!(words(&missing.cards), vec!["klama", "bajra"]);
        assert_eq!(missing.outcome, VlackuOutcome::ValidMissing);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_invalid_stored_lujvo_does_not_expand_sources() {
        let dictionary = synthetic_dictionary(leak_slice(vec![
            synthetic_entry("klabajra!", WordType::Lujvo),
            synthetic_entry("klama", WordType::Gismu),
            synthetic_entry("bajra", WordType::Gismu),
        ]));
        let output = search(
            dictionary,
            &[VlackuRequest::valsi("klabajra!")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                decompose_lujvo: true,
            }),
        );
        assert_eq!(words(&output.cards), ["klabajra!"]);
        assert!(output.cards[0].invalid_lojban_word);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_built_from_rafsi_shows_the_words_it_is_built_from() {
        // `feklat` is `fek` + `lat`, written with nothing between them to
        // mark the seam; it is still a name built from two words and is
        // looked up as one (#914).
        let dictionary = jbotci_dictionary_data::english();
        let sources = VlackuSearchOptions::default().with_data(data! {
            count: usize::MAX,
            decompose_lujvo: true,
        });

        for request in [
            VlackuRequest::valsi("feklat"),
            VlackuRequest::lujvo("feklat"),
        ] {
            let found = search(dictionary, std::slice::from_ref(&request), &sources);
            assert_eq!(
                words(&found.cards),
                vec!["feklat", "fenki", "mlatu"],
                "{request:?}"
            );
            assert_eq!(found.outcome, VlackuOutcome::ValidMissing, "{request:?}");
            assert_eq!(
                found.cards[0]
                    .decomposition
                    .iter()
                    .map(|piece| (
                        piece.surface.as_str(),
                        piece.sources.first().map(|source| source.word.as_str())
                    ))
                    .collect::<Vec<_>>(),
                vec![("fek", Some("fenki")), ("lat", Some("mlatu"))],
                "{request:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_the_dictionary_holds_shows_its_parts_from_the_index() {
        // The precomputed decomposition is what a dictionary-backed card
        // shows, and it holds every entry that decomposes rather than only
        // the ones Lensisku typed as lujvo (#914).
        let dictionary = jbotci_dictionary_data::english();
        let entry = dictionary
            .lookup_word(&LookupKey::from_stored("mumymast"))
            .expect("entry for mumymast");
        assert!(WordTypeFilter::Cmevla.matches_word_type(entry.word_type));

        let card = dictionary_entry_card(dictionary, entry, Some(1.0), true);

        assert_eq!(
            card.decomposition
                .iter()
                .map(|piece| (
                    piece.kind,
                    piece.surface.as_str(),
                    piece.sources.first().map(|source| source.word.as_str())
                ))
                .collect::<Vec<_>>(),
            [
                (VlackuCompositionKind::Rafsi, "mum", Some("mu")),
                (VlackuCompositionKind::Hyphen, "y", None),
                (VlackuCompositionKind::Rafsi, "mast", Some("masti")),
            ]
        );

        // Asked not to show parts, the same card shows none.
        let plain = dictionary_entry_card(dictionary, entry, Some(1.0), false);
        assert!(plain.decomposition.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_word_that_repeats_a_word_shows_it_as_often_as_it_says_it() {
        let dictionary = jbotci_dictionary_data::english();
        let sources = VlackuSearchOptions::default().with_data(data! {
            count: usize::MAX,
            decompose_lujvo: true,
        });

        // Two words run together are two results, and three are three: each
        // occurrence is a word of the text that was looked up, not the same
        // result found twice.
        let twice = search(dictionary, &[VlackuRequest::valsi("mimi")], &sources);
        assert_eq!(words(&twice.cards), vec!["mi", "mi"]);
        let thrice = search(dictionary, &[VlackuRequest::valsi("mimimi")], &sources);
        assert_eq!(words(&thrice.cards), vec!["mi", "mi", "mi"]);
        let both = search(dictionary, &[VlackuRequest::valsi("doido")], &sources);
        assert_eq!(words(&both.cards), vec!["doi", "do"]);

        // A window over a repeated list takes them one at a time like any
        // other results.
        let second = search(
            dictionary,
            &[VlackuRequest::valsi("mimi")],
            &sources.clone().with_data(data! { skip: 1, count: 1 }),
        );
        assert_eq!(words(&second.cards), vec!["mi"]);

        // The words a compound is built from are a different thing: they are
        // offered once however often the compound names them.
        let compound = search(dictionary, &[VlackuRequest::lujvo("klaklama")], &sources);
        assert_eq!(words(&compound.cards), vec!["klaklama", "klama"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn no_two_entries_show_the_same_card() {
        // Results a lookup reached twice are dropped by comparing the entry
        // they name, which stands in for comparing the cards they would
        // build. That holds because no two entries of the dictionary build
        // the same card.
        let dictionary = jbotci_dictionary_data::english();
        let mut seen = std::collections::HashSet::new();
        for entry in dictionary.entries() {
            let card = dictionary_entry_card(dictionary, entry, Some(1.0), false);
            assert!(
                seen.insert(format!("{card:?}")),
                "two entries build the same card: {}",
                entry.word
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_word_type_reads_the_same_from_an_entry_as_from_its_card() {
        // Results are filtered before their cards are built, so the word type
        // an entry gives and the one its card gives have to be the same word
        // type for every entry the dictionary holds.
        let dictionary = jbotci_dictionary_data::english();
        for entry in dictionary.entries() {
            assert_eq!(
                WordTypeFilter::parse(entry.word_type.as_str()),
                Some(WordTypeFilter::from_word_type(entry.word_type)),
                "{}",
                entry.word
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_window_builds_a_window_of_cards_however_deep_it_is() {
        let dictionary = jbotci_dictionary_data::english();
        let mut built = 0;
        let (first, _) = cards_for_matching_raw_entries_with_builder(
            dictionary.entries().iter(),
            jbotci_interrupt::CancellationStage::new("search.valsi-pattern"),
            &window(0, 6),
            |entry, _| Ok(Some(entry)),
            |entry, analysis, cancellation| {
                built += 1;
                dictionary_entry_card_with_analysis_cancellable(
                    dictionary,
                    entry,
                    Some(1.0),
                    false,
                    analysis,
                    cancellation,
                )
            },
        )
        .expect("clear cancellation token");
        assert_eq!((first.len(), built), (6, 6));

        // The five-hundredth page of the same result set: the entries before
        // it are still walked, because that is what says which they are, but
        // no card is built for any of them.
        let mut built_deep = 0;
        let (deep, _) = cards_for_matching_raw_entries_with_builder(
            dictionary.entries().iter(),
            jbotci_interrupt::CancellationStage::new("search.valsi-pattern"),
            &window(2_500, 6),
            |entry, _| Ok(Some(entry)),
            |entry, analysis, cancellation| {
                built_deep += 1;
                dictionary_entry_card_with_analysis_cancellable(
                    dictionary,
                    entry,
                    Some(1.0),
                    false,
                    analysis,
                    cancellation,
                )
            },
        )
        .expect("clear cancellation token");
        assert_eq!((deep.len(), built_deep), (6, 6));
        assert_ne!(words(&deep), words(&first));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn grouped_word_type_filters_keep_letterals_and_phrases_out_of_brivla() {
        assert!(matches_word_type_filter(
            filter("letteral"),
            filter("bu-letteral")
        ));
        assert!(!matches_word_type_filter(
            filter("cmavo"),
            filter("bu-letteral")
        ));
        assert!(!matches_word_type_filter(
            filter("brivla"),
            filter("bu-letteral")
        ));
        assert!(!matches_word_type_filter(
            filter("brivla"),
            filter("phrase")
        ));
        assert!(matches_word_type_filter(filter("brivla"), filter("gismu")));
        assert!(matches_word_type_filter(filter("brivla"), filter("lujvo")));
        assert!(matches_word_type_filter(
            filter("brivla"),
            filter("fu'ivla")
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parsed_word_dictionary_cards_deduplicate_in_source_order() {
        let words = segment_words_with_modifiers("mi klama mi").expect("morphology");
        let cards = dictionary_cards_for_word_likes(jbotci_dictionary_data::english(), &words);
        assert_eq!(
            cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>(),
            vec!["mi", "klama"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_entry_cards_do_not_render_blank_selmaho() {
        let entry = jbotci_dictionary_data::english()
            .lookup_word(&LookupKey::from_stored("brode"))
            .expect("entry for brode");
        let card =
            dictionary_entry_card(jbotci_dictionary_data::english(), entry, Some(1.0), false);

        assert_eq!(card.word, "brode");
        assert_eq!(card.selmaho, None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_entry_cards_include_author_and_official_status() {
        let entry = jbotci_dictionary_data::english()
            .lookup_word(&LookupKey::from_stored("klama"))
            .expect("entry for klama");
        let card =
            dictionary_entry_card(jbotci_dictionary_data::english(), entry, Some(1.0), false);

        let author = card.author.as_ref().expect("author");
        assert_eq!(author.username, "officialdata");
        assert_eq!(author.realname.as_deref(), Some("Official Data"));
        assert!(card.is_official);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_entry_cards_include_etymology() {
        let entry = jbotci_dictionary_data::english()
            .lookup_word(&LookupKey::from_stored("abniena"))
            .expect("entry for abniena");
        let card =
            dictionary_entry_card(jbotci_dictionary_data::english(), entry, Some(1.0), false);

        let etymology = card.etymology.as_deref().expect("etymology");
        assert!(etymology.contains("ava, people"), "{etymology}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_entry_cards_do_not_decompose_non_lujvo_entries() {
        let dictionary = jbotci_dictionary_data::english();
        let entry = dictionary
            .entries()
            .iter()
            .find(|entry| entry.word.starts_with("cu'u'u'u"))
            .expect("long cmavo entry");
        assert!(is_cmavo_like(&normalize_word_type_filter(
            entry.word_type.as_str()
        )));

        let card = dictionary_entry_card(dictionary, entry, Some(1.0), true);

        assert!(card.decomposition.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn official_status_uses_author_not_vote_threshold() {
        let entry = jbotci_dictionary_data::english()
            .lookup_word(&LookupKey::from_stored("birka"))
            .expect("entry for birka");
        let card =
            dictionary_entry_card(jbotci_dictionary_data::english(), entry, Some(1.0), false);

        assert_eq!(card.votes, Some(10000));
        assert!(card.is_official);
        assert_eq!(
            format_vote_display(card.votes.unwrap(), card.is_official),
            "∞"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parsed_word_dictionary_cards_keep_exact_lujvo_atomic() {
        let words = segment_words_with_modifiers("jbobau").expect("morphology");
        let cards = dictionary_cards_for_word_likes(jbotci_dictionary_data::english(), &words);
        assert_eq!(
            cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>(),
            vec!["jbobau"]
        );
        assert!(!cards.iter().any(|card| card.word == "lojbo"));
        assert!(!cards.iter().any(|card| card.word == "bangu"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_search_normalizes_non_latin_glide_words() {
        for query in ["шой", "\u{ed86}\u{eda8}"] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default(),
            );

            assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query}");
            assert_eq!(
                result.cards.first().map(|card| card.word.as_str()),
                Some("coi"),
                "{query}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_accepts_latin_apostrophes() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        let ascii = search(dictionary, &[VlackuRequest::valsi("da'*")], &options);
        assert_eq!(ascii.outcome, VlackuOutcome::Found);
        assert!(!ascii.cards.is_empty(), "{:?}", ascii.diagnostics);
        for query in ["da\u{2019}*", "da\u{02bc}*", "dah*", "da\u{02d2}*"] {
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, ascii.outcome, "{query}");
            assert_eq!(result.cards, ascii.cards, "{query}");
        }
        // U+2018 is a word break. A lookup key reads it as a space, so the
        // glob does too.
        let word_break = search(dictionary, &[VlackuRequest::valsi("da\u{2018}*")], &options);
        let without_mark = search(dictionary, &[VlackuRequest::valsi("da *")], &options);
        assert_eq!(word_break.outcome, without_mark.outcome);
        assert_eq!(word_break.cards, without_mark.cards);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_indexed_dictionary_headword_is_findable_by_exact_search() {
        let options = VlackuSearchOptions::default().with_data(data! { count: usize::MAX });
        for dictionary in [jbotci_dictionary_data::english()] {
            let mut failures = Vec::new();
            for entry in dictionary.entries() {
                let result = search(dictionary, &[VlackuRequest::valsi(entry.word)], &options);
                if !result.cards.iter().any(|card| card.word == entry.word) {
                    failures.push(format!(
                        "{:?}: {:?}, returned {:?}, diagnostics {:?}",
                        entry.word,
                        result.outcome,
                        words(&result.cards),
                        result.diagnostics
                    ));
                }
            }
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_search_finds_synthetic_headwords_with_any_text_shape() {
        let entries = leak_slice(vec![
            synthetic_entry("fa'onai", WordType::Nalvla),
            synthetic_entry("mi klama", WordType::Phrase),
            synthetic_entry("mi not!word", WordType::Phrase),
            synthetic_entry("klama fa'o not!word", WordType::Phrase),
            synthetic_entry("klama fa'o fa'onai", WordType::Phrase),
            synthetic_entry("not!word", WordType::Nalvla),
        ]);
        let dictionary = synthetic_dictionary(entries);
        dictionary
            .validate()
            .expect("synthetic dictionary is valid");

        for (query, invalid_lojban_word) in [
            ("fa'onai", true),
            ("mi klama", false),
            ("mi not!word", true),
            ("klama fa'o not!word", true),
            ("klama fa'o fa'onai", true),
            ("not!word", true),
        ] {
            let result = search(
                dictionary,
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default().with_data(data! {
                    count: usize::MAX,
                    decompose_lujvo: true,
                }),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query}");
            let card = result
                .cards
                .iter()
                .find(|card| card.word == query)
                .unwrap_or_else(|| panic!("{query}: {:?}", result.cards));
            assert!(card.known, "{query}");
            assert_eq!(card.invalid_lojban_word, invalid_lojban_word, "{query}");
            assert!(card.decomposition.is_empty(), "{query}");
            if invalid_lojban_word {
                let diagnostic = if query.contains('w') {
                    format!(
                        "{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query} (unsupported character `w`)"
                    )
                } else {
                    format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")
                };
                assert_eq!(result.diagnostics, [diagnostic]);
            } else {
                assert!(result.diagnostics.is_empty(), "{query}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_cards_use_span_based_headword_gap_orthography() {
        let entries = leak_slice(vec![
            synthetic_entry("xa?", WordType::Nalvla),
            synthetic_entry("ma:u", WordType::Nalvla),
            synthetic_entry("klama-zarci", WordType::Phrase),
            synthetic_entry("(klama)", WordType::Nalvla),
            synthetic_entry("lo'u ma:u le'u", WordType::Phrase),
            synthetic_entry("zoi gy. hello!world .gy.", WordType::Phrase),
            synthetic_entry("la'o gy. a;b .gy.", WordType::Phrase),
        ]);
        let dictionary = synthetic_dictionary(entries);
        for (headword, invalid) in [
            ("xa?", true),
            ("ma:u", true),
            ("klama-zarci", true),
            ("(klama)", true),
            ("lo'u ma:u le'u", true),
            ("zoi gy. hello!world .gy.", false),
            ("la'o gy. a;b .gy.", false),
        ] {
            let entry = dictionary
                .entries()
                .iter()
                .find(|entry| entry.word == headword)
                .expect("synthetic entry");
            let card = dictionary_entry_card(dictionary, entry, Some(1.0), true);
            assert_eq!(card.invalid_lojban_word, invalid, "{headword:?}");
            assert!(card.decomposition.is_empty(), "{headword:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_exact_query_returns_dictionary_card_without_morphology_features() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("fa'onai")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                decompose_lujvo: true,
            }),
        );

        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert_eq!(
            result.diagnostics,
            [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}fa'onai")]
        );
        let card = result
            .cards
            .iter()
            .find(|card| card.word == "fa'onai")
            .expect("dictionary card for fa'onai");
        assert!(card.known);
        assert!(card.invalid_lojban_word);
        assert!(card.decomposition.is_empty());
        assert!(!card.definition.is_empty());
        assert!(!result.cards.iter().any(|card| card.word == "fa'o"));
        assert!(!result.cards.iter().any(|card| card.word == "nai"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_lookup_uses_the_word_left_by_stream_modifiers() {
        let dictionary = jbotci_dictionary_data::english();
        for (query, expected) in [
            ("klama si gliban", "gliban"),
            ("y gliban", "gliban"),
            ("gliban fa'o", "gliban"),
            ("mi klama si", "mi"),
            ("klama fa'o", "klama"),
            ("y klama", "klama"),
        ] {
            let result = search(
                dictionary,
                &[VlackuRequest::lujvo(query)],
                &VlackuSearchOptions::default(),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query}: {result:?}");
            assert!(
                result
                    .cards
                    .iter()
                    .any(|card| card.word == expected && card.known),
                "{query}: {:?}",
                result.cards
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_lujvo_query_uses_the_same_dictionary_fallback() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::lujvo("fa'onai")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                decompose_lujvo: true,
            }),
        );

        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert_eq!(
            result.diagnostics,
            [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}fa'onai")]
        );
        assert_eq!(words(&result.cards), ["fa'onai"]);
        assert!(result.cards[0].invalid_lojban_word);
        assert!(result.cards[0].decomposition.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_stress_keeps_entry_cards_and_warns() {
        for (query, word, decomposition) in [("klamÁ", "klama", false), ("кламÁ", "klama", false)]
        {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default().with_data(data! {
                    count: usize::MAX,
                    decompose_lujvo: true,
                }),
            );
            let card = result
                .cards
                .iter()
                .find(|card| card.word == word)
                .unwrap_or_else(|| panic!("{query}: {:?}", result.cards));
            assert!(!card.invalid_lojban_word, "{query}");
            assert_eq!(!card.decomposition.is_empty(), decomposition, "{query}");
            assert_eq!(
                result.diagnostics,
                [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")]
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_diphthong_query_is_valid_and_keeps_source_cards() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("prulÁmdei")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                decompose_lujvo: true,
            }),
        );
        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert!(result.diagnostics.is_empty());
        assert_eq!(
            words(&result.cards),
            ["prulamdei", "purci", "lamji", "djedi"]
        );
        assert!(result.cards.iter().all(|card| !card.invalid_lojban_word));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_penultimate_stress_has_no_diagnostic() {
        for query in ["baúrbro", "baÚrbro", "prulÁmdei", "mi klÁma"] {
            assert!(
                exact_query_words(query, &jbotci_interrupt::CancellationToken::never())
                    .expect("clear cancellation")
                    .is_some(),
                "{query}"
            );
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
            );
            assert!(result.diagnostics.is_empty(), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_headwords_get_their_own_morphology_flag() {
        for (query, valid_word, invalid_word) in [("xa", "xa", "xa!"), ("xa!", "xa", "xa!")] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
            );
            let valid = result
                .cards
                .iter()
                .find(|card| card.word == valid_word)
                .unwrap_or_else(|| panic!("{query}: {:?}", result.cards));
            let invalid = result
                .cards
                .iter()
                .find(|card| card.word == invalid_word)
                .unwrap_or_else(|| panic!("{query}: {:?}", result.cards));
            assert!(!valid.invalid_lojban_word, "{query}");
            assert!(invalid.invalid_lojban_word, "{query}");
            assert!(invalid.decomposition.is_empty(), "{query}");
            assert!(result.diagnostics.is_empty(), "{query}");
        }
        let separated = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("ma;u")],
            &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
        );
        assert!(words(&separated.cards).contains(&"ma;u"));
        assert!(!words(&separated.cards).contains(&"mau"));
        assert!(separated.diagnostics.is_empty());
        let invalid_text = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("zo si si zei fa'o")],
            &VlackuSearchOptions::default(),
        );
        assert!(invalid_text.cards[0].invalid_lojban_word);
        assert_eq!(
            invalid_text.diagnostics,
            ["Invalid Lojban word: zo si si zei fa'o"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn headword_gaps_reject_every_silent_separator_but_accept_quote_payloads() {
        for separator in (0..=0x10ffff).filter_map(char::from_u32).filter(|value| {
            is_separator_character(*value) && !value.is_whitespace() && !is_period_character(*value)
        }) {
            let query = format!("xa{separator}");
            assert!(!vlacku_headword_has_morphology(&query), "{query:?}");
        }
        for headword in [
            "xa?",
            "ma:u",
            "klama-zarci",
            "(klama)",
            "lo'u ma:u le'u",
            "zo'oi a?b",
            "me'oi a:b",
        ] {
            let words = exact_query_words(headword, &jbotci_interrupt::CancellationToken::never())
                .expect("clear cancellation")
                .unwrap_or_else(|| panic!("query rejected {headword:?}"));
            assert!(!words.words.is_empty(), "{headword:?}");
            assert!(!vlacku_headword_has_morphology(headword), "{headword:?}");
        }
        for headword in [
            "zoi gy. hello!world .gy.",
            "la'o gy. a;b .gy.",
            "mi . klama",
            "mi , klama",
            "mi .y. klama",
            ".y. klama",
            "klama .y.",
            "mi y klama",
            "mi si klama",
            "mi klama si",
            "mi sa klama",
            "mi su klama",
            "klama fa'o",
            "klama .y. zei zarci",
            "zo .y. klama",
            "ma'oi .y. klama",
            "lo'ai .y. klama le'ai",
        ] {
            let words = exact_query_words(headword, &jbotci_interrupt::CancellationToken::never())
                .expect("clear cancellation")
                .unwrap_or_else(|| panic!("query rejected {headword:?}"));
            assert!(!words.words.is_empty(), "{headword:?}");
            assert!(vlacku_headword_has_morphology(headword), "{headword:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lexical_stream_control_words_stay_on_the_parsed_path() {
        for query in [
            "me'oi", "ma'oi", "zo'oi", "lo'ai", "le'ai", "zo", "zoi", "lo'u", "la'o", "le'u", "si",
            "sa", "su", "zei", "bu", "fa'o", "y", ".y.",
        ] {
            for request in [VlackuRequest::valsi(query), VlackuRequest::lujvo(query)] {
                let result = search(
                    jbotci_dictionary_data::english(),
                    &[request],
                    &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
                );
                assert_ne!(result.outcome, VlackuOutcome::Invalid, "{query}");
                assert!(
                    result.diagnostics.is_empty(),
                    "{query}: {:?}",
                    result.diagnostics
                );
                assert!(
                    result.cards.iter().all(|card| !card.invalid_lojban_word),
                    "{query}: {:?}",
                    result.cards
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn query_validity_covers_stream_positions_modifiers_and_faho_boundaries() {
        for (query, valid) in [
            ("me'oi klama", true),
            ("klama me'oi", false),
            ("mi me'oi blable", true),
            ("klama fa'o me'oi", false),
            ("ma'oi klama", true),
            ("klama ma'oi", false),
            ("mi ma'oi blable", true),
            ("zo'oi klama", true),
            ("klama zo'oi", false),
            ("mi zo'oi blable", true),
            ("lo'ai klama", false),
            ("lo'ai klama le'ai", true),
            ("le'ai klama", true),
            ("klama le'ai", true),
            ("zo klama", true),
            ("klama zo", false),
            ("mi zo blable", true),
            ("zoi klama", false),
            ("zoi gy. hello   world .gy.", true),
            ("zoi gy. hello!world .gy.", true),
            ("zoi gy. hello;world .gy.", true),
            ("lo'u ma;u le'u", true),
            ("xa!", true),
            ("ma;u", true),
            ("lo'u klama", true),
            ("klama lo'u", true),
            ("lo'u klama le'u", true),
            ("la'o klama", false),
            ("la'o gy. hello .gy.", true),
            ("klama le'u", false),
            ("si klama", true),
            ("klama si", false),
            ("mi si blable", true),
            ("sa klama", true),
            ("klama sa", false),
            ("mi sa blable", true),
            ("su klama", true),
            ("klama su", false),
            ("mi su blable", true),
            ("zei klama", false),
            ("klama zei", false),
            ("mi zei blable", true),
            ("bu klama", false),
            ("klama bu", true),
            ("mi bu blable", true),
            ("fa'o klama", false),
            ("klama fa'o", true),
            ("mi fa'o blable", false),
            ("klama fa'o fa'o", false),
            ("y klama", true),
            ("klama y", true),
            ("mi y blable", true),
            (".y. klama", true),
            ("klama .y.", true),
            ("mi .y. blable", true),
            ("zo si si zei fa'o", false),
            ("klama fa'o not!word", false),
            ("klama fa'o fa'onai", false),
            ("blable .y.", true),
            (".y. blable", true),
        ] {
            let words = exact_query_words(query, &jbotci_interrupt::CancellationToken::never())
                .expect("clear cancellation");
            assert_eq!(words.is_some(), valid, "{query}");
            if valid && query == "mi si blable" {
                assert_eq!(
                    word_like_lookup_text(&words.expect("valid words").words[0]).as_deref(),
                    Some("blable")
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_modifier_queries_return_the_modified_words() {
        for (query, expected) in [
            ("mi klama si", "mi"),
            ("mi si blable", "blable"),
            ("blable .y.", "blable"),
            (".y. blable", "blable"),
        ] {
            let words = exact_query_words(query, &jbotci_interrupt::CancellationToken::never())
                .expect("clear cancellation")
                .expect("valid modifier query");
            assert_eq!(words.words.len(), 1, "{query}");
            assert_eq!(
                word_like_lookup_text(&words.words[0]).as_deref(),
                Some(expected),
                "{query}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn analysis_distinguishes_empty_input_from_rejected_input() {
        for query in [
            "bAxmasi",
            "artokArpusu",
            "klama si",
            "klama su",
            "klama fa'o mi",
        ] {
            assert!(matches!(
                exact_query_analysis(query, &jbotci_interrupt::CancellationToken::never())
                    .expect("clear cancellation")
                    .0
                    .into_data(),
                data!(ExactQueryAnalysis::EmptyOrTerminated)
            ));
        }
        for query in ["klamÁ", "prulamdeÍ"] {
            assert!(matches!(
                exact_query_analysis(query, &jbotci_interrupt::CancellationToken::never())
                    .expect("clear cancellation")
                    .0
                    .into_data(),
                data!(ExactQueryAnalysis::Rejected)
            ));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn one_remaining_modifier_word_finds_its_own_entry() {
        for query in ["klama .y.", "mi si klama"] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default(),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query}");
            assert_eq!(words(&result.cards), ["klama"], "{query}");
            assert!(result.cards[0].known, "{query}");
            assert!(result.diagnostics.is_empty(), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segmented_lookup_uses_letteral_dictionary_spellings() {
        for (query, expected) in [("a bu", "abu"), ("b bu", "by")] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default(),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query}");
            assert_eq!(words(&result.cards), [expected], "{query}");
            assert!(result.diagnostics.is_empty(), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multiword_stress_uses_the_words_of_the_lookup_key() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("mi klamÁ")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert_eq!(words(&result.cards), ["mi", "klama"]);
        assert_eq!(result.diagnostics, ["Invalid Lojban word: mi klamÁ"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn request_construction_trims_every_host_query_once() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi(" fa'onai ")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert_eq!(words(&result.cards), ["fa'onai"]);
        assert_eq!(result.diagnostics, ["Invalid Lojban word: fa'onai"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn request_invariants_reject_blank_and_untrimmed_data() {
        for query in ["", "   ", " klama"] {
            assert!(
                VlackuRequest::try_from_data(data!(VlackuRequest::Valsi(query.to_owned())))
                    .is_err()
            );
            assert!(
                VlackuRequest::try_from_data(data!(VlackuRequest::Rafsi(query.to_owned())))
                    .is_err()
            );
            assert!(
                VlackuRequest::try_from_data(data!(VlackuRequest::Lujvo(query.to_owned())))
                    .is_err()
            );
            assert!(
                VlackuRequest::try_from_data(data!(VlackuRequest::Sound(query.to_owned())))
                    .is_err()
            );
            assert!(
                VlackuRequest::try_from_data(data!(VlackuRequest::Meaning(query.to_owned())))
                    .is_err()
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segmented_lookup_uses_the_words_from_query_validity() {
        for (query, expected) in [
            ("klama;zarci", ["klama", "zarci"]),
            ("klama-zarci", ["klama", "zarci"]),
            ("mi;do", ["mi", "do"]),
        ] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query}");
            assert_eq!(words(&result.cards), expected, "{query}");
            assert!(result.diagnostics.is_empty(), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fallback_lookup_transliterates_cyrillic_and_zbalermorna_queries() {
        for query in [
            "фа'онай",
            "\u{ed83}\u{eda0}\u{ed8a}\u{eda3}\u{ed97}\u{eda0}\u{eda2}",
        ] {
            for request in [VlackuRequest::valsi(query), VlackuRequest::lujvo(query)] {
                let result = search(
                    jbotci_dictionary_data::english(),
                    &[request],
                    &VlackuSearchOptions::default(),
                );
                assert_eq!(result.outcome, VlackuOutcome::Found, "{query}");
                assert_eq!(words(&result.cards), ["fa'onai"], "{query}");
                assert!(result.cards[0].invalid_lojban_word, "{query}");
                assert_eq!(
                    result.diagnostics,
                    [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")]
                );
            }
        }
        let zo = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("зо")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(zo.outcome, VlackuOutcome::Found);
        assert!(zo.diagnostics.is_empty());
        assert!(zo.cards.iter().any(|card| card.word == "zo"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cyrillic_vowel_pairs_keep_their_implicit_apostrophe() {
        for query in ["шои"] {
            for request in [
                VlackuRequest::valsi(query),
                VlackuRequest::lujvo(query),
                VlackuRequest::rafsi(query),
            ] {
                let is_rafsi = matches!(request.as_data(), data!(VlackuRequest::Rafsi(_)));
                let result = search(
                    jbotci_dictionary_data::english(),
                    &[request],
                    &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
                );
                assert!(
                    !result.cards.iter().any(|card| card.word == "coi"),
                    "{query}"
                );
                if !is_rafsi {
                    assert_eq!(words(&result.cards), ["co'i"], "{query}");
                }
            }
        }
        let control = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("шой")],
            &VlackuSearchOptions::default(),
        );
        assert!(control.cards.iter().any(|card| card.word == "coi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookup_keys_preserve_unconverted_letters_and_pattern_matching() {
        for request in [VlackuRequest::valsi("Klama"), VlackuRequest::lujvo("Klama")] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[request],
                &VlackuSearchOptions::default(),
            );
            assert!(result.cards.iter().any(|card| card.word == "klama"));
        }
        let dotted = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("İ")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(dotted.outcome, VlackuOutcome::Invalid);
        assert!(dotted.cards.is_empty());
        assert_eq!(
            dotted.diagnostics,
            ["Invalid Lojban word: İ (unsupported character `İ`)"]
        );
        let rafsi = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::rafsi("Kla")],
            &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
        );
        assert!(rafsi.cards.iter().any(|card| card.word == "klama"));
        for query in ["klqama", "wklama"] {
            for request in [
                VlackuRequest::valsi(query),
                VlackuRequest::lujvo(query),
                VlackuRequest::rafsi(query),
            ] {
                let result = search(
                    jbotci_dictionary_data::english(),
                    &[request],
                    &VlackuSearchOptions::default(),
                );
                assert!(
                    !result.cards.iter().any(|card| card.word == "klama"),
                    "{query}"
                );
            }
        }
        let kelvin_pattern = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("Klam*")],
            &VlackuSearchOptions::default(),
        );
        assert!(kelvin_pattern.cards.iter().any(|card| card.word == "klama"));
        for pattern in ["klqam*", "wklam*"] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(pattern)],
                &VlackuSearchOptions::default(),
            );
            assert!(
                !result.cards.iter().any(|card| card.word == "klama"),
                "{pattern}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn comma_chunks_do_not_reach_empty_canonicalization() {
        for (query, expected) in [("fa'onai! ,", "fa'onai"), ("klama! ,", "klama")] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default(),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query}: {result:?}");
            assert_eq!(words(&result.cards), [expected], "{query}");
            if expected == "fa'onai" {
                assert_eq!(
                    result.diagnostics,
                    [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")]
                );
            } else {
                assert!(result.diagnostics.is_empty(), "{query}");
            }
        }
        for query in [",", "#"] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default(),
            );
            assert_eq!(result.outcome, VlackuOutcome::Invalid, "{query}");
            assert!(result.cards.is_empty(), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_and_mixed_script_keys_find_only_their_stored_spelling() {
        let mut comma = synthetic_entry(",", WordType::Gismu);
        comma.rafsi = leak_slice(vec![
            Rafsi {
                form: ",",
                standing: RafsiClaimKind::Experimental,
            },
            Rafsi {
                form: "#",
                standing: RafsiClaimKind::Official,
            },
        ]);
        let entries = leak_slice(vec![
            synthetic_entry("#", WordType::Nalvla),
            comma,
            synthetic_entry("aклама", WordType::Nalvla),
        ]);
        let dictionary = synthetic_dictionary(entries);
        dictionary
            .validate()
            .expect("synthetic dictionary is valid");
        for headword in ["#", ",", "aклама"] {
            let result = search(
                dictionary,
                &[VlackuRequest::valsi(headword)],
                &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{headword:?}");
            assert_eq!(words(&result.cards), [headword], "{headword:?}");
            let diagnostic = if headword == "#" {
                "Invalid Lojban word: # (unsupported character `#`)"
            } else {
                &format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{headword}")
            };
            if headword == "aклама" {
                assert!(result.diagnostics.is_empty());
            } else {
                assert_eq!(result.diagnostics, [diagnostic]);
            }
        }
        let definitions = dictionary.exact_definition_indices(&LookupKey::from_stored("#"));
        assert_eq!(definitions.len(), 1);
        assert_eq!(dictionary.entries()[definitions[0].0].word, "#");
        let comma = dictionary
            .lookup_rafsi(&LookupKey::from_stored(","))
            .collect::<Vec<_>>();
        assert_eq!(comma.len(), 1, "{comma:?}");
        assert_eq!(
            comma[0].source.listed_standing(),
            Some(RafsiClaimKind::Experimental)
        );
        let official = dictionary
            .lookup_rafsi(&LookupKey::from_stored("#"))
            .collect::<Vec<_>>();
        assert_eq!(official.len(), 1);
        assert_eq!(
            official[0].source.listed_standing(),
            Some(RafsiClaimKind::Official)
        );
        for query in [",", "#"] {
            let result = search(
                dictionary,
                &[VlackuRequest::rafsi(query)],
                &VlackuSearchOptions::default(),
            );
            assert_eq!(result.outcome, VlackuOutcome::Found, "{query:?}");
            assert_eq!(result.cards.len(), 1, "{query:?}");
            assert_eq!(result.cards[0].word, ",");
            let diagnostic = if query == "#" {
                "Invalid Lojban word: # (unsupported character `#`)"
            } else {
                &format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")
            };
            assert_eq!(result.diagnostics, [diagnostic]);
        }
        for query in ["!", ".", "\u{301}"] {
            assert_eq!(
                dictionary
                    .lookup_rafsi(&LookupKey::from_stored(query))
                    .count(),
                0,
                "{query:?}"
            );
            let result = search(
                dictionary,
                &[VlackuRequest::rafsi(query)],
                &VlackuSearchOptions::default(),
            );
            assert_eq!(result.outcome, VlackuOutcome::Invalid, "{query:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_text_matches_only_the_same_stored_headword() {
        let dictionary = synthetic_dictionary(leak_slice(vec![
            synthetic_entry("klama", WordType::Gismu),
            synthetic_entry("klâma", WordType::Nalvla),
        ]));
        let exact = search(
            dictionary,
            &[VlackuRequest::valsi("klâma")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(exact.outcome, VlackuOutcome::Found);
        assert_eq!(words(&exact.cards), ["klâma"]);
        assert!(exact.cards[0].invalid_lojban_word);
        assert_eq!(
            exact.diagnostics,
            ["Invalid Lojban word: klâma (unsupported character `â`)"]
        );

        let collision = search(
            dictionary,
            &[VlackuRequest::valsi("klâmá")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(collision.outcome, VlackuOutcome::Invalid);
        assert!(collision.cards.is_empty());
        assert_eq!(
            collision.diagnostics,
            ["Invalid Lojban word: klâmá (unsupported character `â`)"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_stress_is_normalized_only_for_lookup() {
        assert!(
            exact_query_words("klamÁ", &jbotci_interrupt::CancellationToken::never())
                .expect("clear cancellation")
                .is_none()
        );
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("klamÁ")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert_eq!(words(&result.cards), ["klama"]);
        assert!(!result.cards[0].invalid_lojban_word);
        assert_eq!(result.diagnostics, ["Invalid Lojban word: klamÁ"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_stress_never_classifies_a_stripped_missing_word() {
        for query in ["blablé", "blÁblÉ"] {
            for request in [VlackuRequest::valsi(query), VlackuRequest::lujvo(query)] {
                let result = search(
                    jbotci_dictionary_data::english(),
                    &[request],
                    &VlackuSearchOptions::default().with_data(data! { decompose_lujvo: true }),
                );
                assert_eq!(result.outcome, VlackuOutcome::Invalid, "{query}");
                assert!(result.cards.is_empty(), "{query}");
                assert_eq!(
                    result.diagnostics,
                    [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")]
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_queries_with_no_exact_entry_are_valid_missing() {
        for query in ["zo klama", "klama blable"] {
            for request in [VlackuRequest::valsi(query), VlackuRequest::lujvo(query)] {
                let result = search(
                    jbotci_dictionary_data::english(),
                    &[request],
                    &VlackuSearchOptions::default(),
                );
                assert_eq!(result.outcome, VlackuOutcome::ValidMissing, "{query}");
                assert!(result.cards.is_empty(), "{query}");
                assert!(result.diagnostics.is_empty(), "{query}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_never_segments_a_multiword_query() {
        for (query, outcome, diagnostic) in [
            ("mi klama", VlackuOutcome::ValidMissing, None),
            ("mi klÁma", VlackuOutcome::ValidMissing, None),
            (
                "mi klamÁ",
                VlackuOutcome::Invalid,
                Some("Invalid Lojban word: mi klamÁ"),
            ),
            ("KLAmalojbangirzu", VlackuOutcome::ValidMissing, None),
        ] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::lujvo(query)],
                &VlackuSearchOptions::default().with_data(data! {
                    min_votes: Some(20),
                    decompose_lujvo: true,
                }),
            );
            assert_eq!(result.outcome, outcome, "{query}");
            assert!(result.cards.is_empty(), "{query}: {:?}", result.cards);
            assert_eq!(
                result.diagnostics,
                diagnostic.into_iter().map(String::from).collect::<Vec<_>>(),
                "{query}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn faho_tail_rules_use_the_modifier_terminator() {
        let compound = exact_query_words(
            "klama zei fa'o si mi",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("clear cancellation")
        .expect("zei compound is not a terminator");
        assert!(compound.faho_terminator.is_none());
        assert_eq!(compound.words.len(), 1);
        assert_eq!(
            word_like_lookup_text(&compound.words[0]).as_deref(),
            Some("mi")
        );
        assert!(
            exact_query_words(
                "klama fa'o mi",
                &jbotci_interrupt::CancellationToken::never()
            )
            .expect("clear cancellation")
            .is_none()
        );
        let quoted = exact_query_words("zo fa'o", &jbotci_interrupt::CancellationToken::never())
            .expect("clear cancellation")
            .expect("quoted faho");
        assert!(quoted.faho_terminator.is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn long_skipped_hesitations_keep_their_source_spans() {
        for headword in [
            "zo .yyy. klama",
            "ma'oi .yyy. klama",
            "lo'ai .yyy. klama le'ai",
        ] {
            let segmentation =
                exact_query_words(headword, &jbotci_interrupt::CancellationToken::never())
                    .expect("clear cancellation")
                    .expect("long hesitation");
            assert!(
                segmentation
                    .source_spans
                    .iter()
                    .any(|span| { &headword[span.byte_start..span.byte_end] == "yyy" }),
                "{headword:?}"
            );
            assert!(vlacku_headword_has_morphology(headword), "{headword:?}");
        }
        assert!(!vlacku_headword_has_morphology("zo .yyy! klama"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn erasure_replacements_record_every_consumed_span() {
        for headword in ["klama sa sa mi", "klama sa sa 12", "klama sa sa zo klama"] {
            let segmentation =
                exact_query_words(headword, &jbotci_interrupt::CancellationToken::never())
                    .expect("clear cancellation")
                    .expect("erasure replacement");
            assert!(
                segmentation
                    .source_spans
                    .iter()
                    .any(|span| { &headword[span.byte_start..span.byte_end] == "sa" }),
                "{headword:?}"
            );
            assert!(vlacku_headword_has_morphology(headword), "{headword:?}");
        }
        let repeated = exact_query_words(
            "klama sa sa mi",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("clear cancellation")
        .expect("repeated sa");
        assert_eq!(
            repeated
                .source_spans
                .iter()
                .filter(|span| span.char_start == 6 || span.char_start == 9)
                .count(),
            2
        );
        assert!(!vlacku_headword_has_morphology("klama sa! mi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn abandoned_probes_restore_source_coverage() {
        let (segmentation, _) = segment_words_with_modifiers_and_coverage_with_cache(
            "mi lo'ai si fa'o .yyy.",
            &MorphologyOptions::default(),
            None,
            &[],
        )
        .expect("failed replacement is erased");
        assert!(segmentation.faho_terminator.is_some());
        assert!(
            segmentation
                .source_spans
                .iter()
                .all(|span| span.byte_end <= 16)
        );
        assert!(
            exact_query_words(
                "mi lo'ai si fa'o .yyy.",
                &jbotci_interrupt::CancellationToken::never()
            )
            .expect("clear cancellation")
            .is_none()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_fallback_keeps_indexed_decomposition_policy() {
        for decompose_lujvo in [false, true] {
            let valid = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::lujvo("prulamdeÍ")],
                &VlackuSearchOptions::default().with_data(data! {
                    decompose_lujvo: decompose_lujvo
                }),
            );
            let card = valid
                .cards
                .iter()
                .find(|card| card.word == "prulamdei")
                .expect("valid prulamdei card");
            assert!(!card.invalid_lojban_word);
            assert!(!card.decomposition.is_empty(), "{decompose_lujvo}");
            assert_eq!(valid.diagnostics, ["Invalid Lojban word: prulamdeÍ"]);
            assert_eq!(
                words(&valid.cards),
                ["prulamdei", "purci", "lamji", "djedi"]
            );
            let invalid = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::lujvo("fa'onaÍ")],
                &VlackuSearchOptions::default().with_data(data! {
                    decompose_lujvo: decompose_lujvo
                }),
            );
            let card = invalid
                .cards
                .iter()
                .find(|card| card.word == "fa'onai")
                .expect("invalid fa'onai card");
            assert!(card.invalid_lojban_word);
            assert!(card.decomposition.is_empty(), "{decompose_lujvo}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn noisy_tokens_still_transliterate_before_fallback_lookup() {
        for (query, word, invalid) in [
            ("кламÁ", "klama", false),
            ("фа'онаÍ", "fa'onai", true),
            (
                "\u{ed83}\u{eda0}\u{ed8a}\u{eda3}\u{ed97}\u{eda0}Í",
                "fa'onai",
                true,
            ),
        ] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default(),
            );
            let card = result
                .cards
                .iter()
                .find(|card| card.word == word)
                .unwrap_or_else(|| panic!("{query}: {:?}", result.cards));
            assert_eq!(card.invalid_lojban_word, invalid, "{query}");
            assert_eq!(
                result.diagnostics,
                [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")]
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_exact_query_without_a_matching_entry_reports_invalid() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("not a word")],
            &VlackuSearchOptions::default(),
        );

        assert_eq!(result.outcome, VlackuOutcome::Invalid);
        assert!(result.cards.is_empty());
        assert_eq!(
            result.diagnostics,
            ["Invalid Lojban word: not a word (unsupported character `w`)"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_matches_words() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("klam@")],
            &VlackuSearchOptions::default(),
        );

        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );

        let broad = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("$$@$@")],
            &VlackuSearchOptions::default().with_data(data! { count: usize::MAX }),
        );
        assert!(broad.cards.iter().any(|card| card.word == "klama"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_glob_collapses_repeated_stars_and_matches_with_dp() {
        let repeated_stars = "*".repeat(512);
        let pattern =
            compile_glob_pattern(&format!("{repeated_stars}x")).expect("valid glob pattern");

        assert_eq!(
            pattern.tokens,
            vec![GlobToken::AnyMany, GlobToken::Literal('x')]
        );
        assert!(pattern.matches(&format!("{}x", "a".repeat(512))));
        assert!(!pattern.matches(&"a".repeat(512)));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_follows_the_lookup_key_character_rules() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        let star = search(dictionary, &[VlackuRequest::valsi("da*")], &options);
        assert_eq!(star.outcome, VlackuOutcome::Found, "{:?}", star.diagnostics);
        for query in ["da,*", "d,a*", "da\u{0301}*", "da\u{00b7}*", "da\u{2027}*"] {
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, star.outcome, "{query}");
            assert_eq!(result.cards, star.cards, "{query}");
            assert_eq!(
                compile_glob_pattern(query)
                    .expect("pattern keeps a searchable character")
                    .tokens,
                compile_glob_pattern("da*").expect("da* compiles").tokens,
                "{query}"
            );
        }

        let with_bang = search(dictionary, &[VlackuRequest::valsi("kl!m*")], &options);
        // A word break is a space, so `kl!m*` means `kl m*`.
        let with_space = search(dictionary, &[VlackuRequest::valsi("kl m*")], &options);
        assert_eq!(with_bang.outcome, with_space.outcome);
        assert_eq!(with_bang.cards, with_space.cards);
        assert_eq!(
            compile_glob_pattern("da.*").map(|pattern| pattern.tokens),
            compile_glob_pattern("da *").map(|pattern| pattern.tokens)
        );

        // Gentufa rejects a dotted capital I, so a glob does too.
        let dotted_i = compile_glob_pattern("\u{0130}").expect_err("dotted capital i");
        assert!(dotted_i.contains("unsupported character"), "{dotted_i}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_rejects_a_pattern_with_no_lookup_character() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        // These strings have no wildcard, so vlacku reads them as exact words.
        // The glob compiler still rejects them when every character is absent
        // from a lookup key.
        for query in [",", ",,,", "\u{0301}", "\u{0300}", "\u{0306}", "!"] {
            let error = compile_glob_pattern(query).expect_err("exact lookup rejects the run");
            // A combining breve is rejected as a character. The other runs have
            // nothing a lookup can search for.
            let expected = if query == "\u{0306}" {
                "unsupported character"
            } else {
                "has no character that a lookup can search for"
            };
            assert!(error.contains(expected), "{query}: {error}");
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, VlackuOutcome::Invalid, "{query}");
            assert!(result.cards.is_empty(), "{query}");
            assert!(
                result
                    .diagnostics
                    .first()
                    .is_some_and(|message| message.contains("Invalid Lojban word")),
                "{query}: {:?}",
                result.diagnostics
            );
        }
        let blank = compile_glob_pattern(" ").expect_err("blank pattern has no token");
        assert!(
            blank.contains("at least one searchable character"),
            "{blank}"
        );
        // A run that the exact lookup rejects stays an error beside a wildcard.
        // Word search and rafsi search both use this compiler.
        let match_all = search(dictionary, &[VlackuRequest::valsi("*")], &options);
        assert_eq!(match_all.outcome, VlackuOutcome::Found);
        let match_all_rafsi = search(dictionary, &[VlackuRequest::rafsi("*")], &options);
        assert_eq!(match_all_rafsi.outcome, VlackuOutcome::Found);
        for query in [",*", "\u{0301}*", "!*", "🙂*"] {
            let error = compile_glob_pattern(query).expect_err("rejected literal run");
            let expected = if query == "🙂*" {
                "unsupported character"
            } else {
                "has no character that a lookup can search for"
            };
            assert!(error.contains(expected), "{query}: {error}");
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, VlackuOutcome::Invalid, "{query}");
            assert!(result.cards.is_empty(), "{query}");
            assert_ne!(result.cards, match_all.cards, "{query}");
            let rafsi = search(dictionary, &[VlackuRequest::rafsi(query)], &options);
            assert_eq!(rafsi.outcome, VlackuOutcome::Invalid, "rafsi {query}");
            assert!(rafsi.cards.is_empty(), "rafsi {query}");
            assert_ne!(rafsi.cards, match_all_rafsi.cards, "rafsi {query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_normalizes_literal_runs_like_an_exact_lookup() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        let phrase = search(dictionary, &[VlackuRequest::valsi("ca ma*")], &options);
        assert_eq!(
            phrase.outcome,
            VlackuOutcome::Found,
            "{:?}",
            phrase.diagnostics
        );
        assert!(
            phrase.cards.iter().any(|card| card.word == "ca ma"),
            "{:?}",
            phrase
                .cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>()
        );
        let phrase_tokens = compile_glob_pattern("ca ma*").expect("phrase glob").tokens;
        assert_eq!(
            phrase_tokens,
            vec![
                GlobToken::Literal('c'),
                GlobToken::Literal('a'),
                GlobToken::Literal(' '),
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
                GlobToken::AnyMany,
            ]
        );
        for query in ["ca  ma*", "ca\tma*", "ca ma,*", "ca ! ma*"] {
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, phrase.outcome, "{query}");
            assert_eq!(result.cards, phrase.cards, "{query}");
            assert_eq!(
                compile_glob_pattern(query).expect("phrase spelling").tokens,
                phrase_tokens,
                "{query}"
            );
        }

        let latin = search(dictionary, &[VlackuRequest::valsi("klama*")], &options);
        let cyrillic = search(dictionary, &[VlackuRequest::valsi("клама*")], &options);
        assert_eq!(cyrillic.outcome, latin.outcome);
        assert_eq!(cyrillic.cards, latin.cards);
        assert!(cyrillic.cards.iter().any(|card| card.word == "klama"));
        let match_all = search(dictionary, &[VlackuRequest::valsi("*")], &options);
        assert_ne!(cyrillic.cards, match_all.cards);

        let latin_short = search(dictionary, &[VlackuRequest::valsi("kla*")], &options);
        let cyrillic_short = search(dictionary, &[VlackuRequest::valsi("кла*")], &options);
        assert_eq!(cyrillic_short.cards, latin_short.cards);
        let latin_rafsi = search(dictionary, &[VlackuRequest::rafsi("kla*")], &options);
        let cyrillic_rafsi = search(dictionary, &[VlackuRequest::rafsi("кла*")], &options);
        assert_eq!(cyrillic_rafsi.outcome, latin_rafsi.outcome);
        assert_eq!(cyrillic_rafsi.cards, latin_rafsi.cards);
        assert!(cyrillic_rafsi.cards.iter().any(|card| card.word == "klama"));
        let match_all_rafsi = search(dictionary, &[VlackuRequest::rafsi("*")], &options);
        assert_ne!(cyrillic_rafsi.cards, match_all_rafsi.cards);
        let latin_rafsi_word = search(dictionary, &[VlackuRequest::rafsi("klama*")], &options);
        let cyrillic_rafsi_word = search(dictionary, &[VlackuRequest::rafsi("клама*")], &options);
        assert_eq!(cyrillic_rafsi_word.cards, latin_rafsi_word.cards);

        let zbalermorna = "\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}*";
        let zbalermorna_result = search(dictionary, &[VlackuRequest::valsi(zbalermorna)], &options);
        assert_eq!(zbalermorna_result.cards, latin.cards);

        assert_eq!(
            compile_glob_pattern("ca?ma").expect("question mark").tokens,
            vec![
                GlobToken::Literal('c'),
                GlobToken::Literal('a'),
                GlobToken::AnyOne,
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
            ]
        );
        assert_eq!(
            compile_glob_pattern("ca*ma").expect("star").tokens,
            vec![
                GlobToken::Literal('c'),
                GlobToken::Literal('a'),
                GlobToken::AnyMany,
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
            ]
        );
        assert_eq!(
            compile_glob_pattern("KLÁ*").expect("stress").tokens,
            compile_glob_pattern("kla*").expect("plain").tokens
        );
        assert_eq!(
            compile_glob_pattern("kla?").expect("one vowel").tokens,
            vec![
                GlobToken::Literal('k'),
                GlobToken::Literal('l'),
                GlobToken::Literal('a'),
                GlobToken::AnyOne,
            ]
        );
        assert_eq!(
            compile_glob_pattern("faHon*").expect("h apostrophe").tokens,
            compile_glob_pattern("fa'on*").expect("apostrophe").tokens
        );

        let anchored_phrase = search(dictionary, &[VlackuRequest::valsi("/^ca ma$/")], &options);
        assert_eq!(anchored_phrase.outcome, VlackuOutcome::Found);
        assert!(
            anchored_phrase
                .cards
                .iter()
                .any(|card| card.word == "ca ma")
        );
        let anchored_word = search(dictionary, &[VlackuRequest::valsi("/^klama$/")], &options);
        assert_eq!(anchored_word.outcome, VlackuOutcome::Found);
        assert!(anchored_word.cards.iter().any(|card| card.word == "klama"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_keeps_a_space_beside_a_wildcard() {
        let space_between_stars = compile_glob_pattern("* *").expect("space between stars");
        assert_eq!(
            space_between_stars.tokens,
            vec![
                GlobToken::AnyMany,
                GlobToken::Literal(' '),
                GlobToken::AnyMany,
            ]
        );
        assert!(space_between_stars.matches("ca ma"));
        assert!(!space_between_stars.matches("a"));
        assert!(!space_between_stars.matches("klama"));
        for query in ["*  *", "*\t*", "*\n*", "  *   *  "] {
            assert_eq!(
                compile_glob_pattern(query)
                    .expect("repeated space collapses")
                    .tokens,
                space_between_stars.tokens,
                "{query:?}"
            );
        }

        let before_question = compile_glob_pattern("ca ?ma").expect("space before ?");
        assert_eq!(
            before_question.tokens,
            vec![
                GlobToken::Literal('c'),
                GlobToken::Literal('a'),
                GlobToken::Literal(' '),
                GlobToken::AnyOne,
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
            ]
        );
        assert!(!before_question.matches("ca ma"));
        assert!(before_question.matches("ca xma"));
        assert_eq!(
            compile_glob_pattern("ca   ?ma")
                .expect("repeated space before ?")
                .tokens,
            before_question.tokens
        );
        assert_eq!(
            compile_glob_pattern("ca\t?ma")
                .expect("tab before ?")
                .tokens,
            before_question.tokens
        );

        let after_star = compile_glob_pattern("* ca ma").expect("space after *");
        assert_eq!(
            after_star.tokens,
            vec![
                GlobToken::AnyMany,
                GlobToken::Literal(' '),
                GlobToken::Literal('c'),
                GlobToken::Literal('a'),
                GlobToken::Literal(' '),
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
            ]
        );
        assert!(!after_star.matches("ca ma"));
        assert!(after_star.matches("x ca ma"));
        assert!(!after_star.matches("xca ma"));

        let after_consonant = compile_glob_pattern("ca$ ma").expect("space after $");
        assert_eq!(
            after_consonant.tokens,
            vec![
                GlobToken::Literal('c'),
                GlobToken::Literal('a'),
                GlobToken::Consonant,
                GlobToken::Literal(' '),
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
            ]
        );
        assert!(after_consonant.matches("cab ma"));
        assert!(!after_consonant.matches("cabma"));

        let before_vowel = compile_glob_pattern("ca @ma").expect("space before @");
        assert_eq!(
            before_vowel.tokens,
            vec![
                GlobToken::Literal('c'),
                GlobToken::Literal('a'),
                GlobToken::Literal(' '),
                GlobToken::Vowel,
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
            ]
        );
        assert!(before_vowel.matches("ca ama"));
        assert!(!before_vowel.matches("caama"));

        // A space at either end of the whole pattern is not part of a key.
        assert_eq!(
            compile_glob_pattern(" *ma").expect("leading space").tokens,
            compile_glob_pattern("*ma")
                .expect("no leading space")
                .tokens
        );
        assert_eq!(
            compile_glob_pattern("ma* ").expect("trailing space").tokens,
            compile_glob_pattern("ma*")
                .expect("no trailing space")
                .tokens
        );
        let space_before_final_star = compile_glob_pattern("ma *").expect("space before final *");
        assert_eq!(
            space_before_final_star.tokens,
            vec![
                GlobToken::Literal('m'),
                GlobToken::Literal('a'),
                GlobToken::Literal(' '),
                GlobToken::AnyMany,
            ]
        );
        assert!(space_before_final_star.matches("ma x"));
        assert!(!space_before_final_star.matches("max"));

        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        let match_all = search(dictionary, &[VlackuRequest::valsi("*")], &options);
        let spaced = search(dictionary, &[VlackuRequest::valsi("* *")], &options);
        assert_eq!(
            spaced.outcome,
            VlackuOutcome::Found,
            "{:?}",
            spaced.diagnostics
        );
        assert_ne!(spaced.cards, match_all.cards);
        assert!(spaced.cards.iter().all(|card| card.word.contains(' ')));
        let star_then_space = search(dictionary, &[VlackuRequest::valsi("* ca ma")], &options);
        assert!(
            star_then_space
                .cards
                .iter()
                .all(|card| card.word != "ca ma")
        );
        let star_without_that_space =
            search(dictionary, &[VlackuRequest::valsi("*ca ma")], &options);
        assert!(
            star_without_that_space
                .cards
                .iter()
                .any(|card| card.word == "ca ma")
        );

        let question_with_space = search(dictionary, &[VlackuRequest::valsi("ca ?ma")], &options);
        assert!(
            question_with_space
                .cards
                .iter()
                .all(|card| card.word != "ca ma"),
            "{:?}",
            question_with_space
                .cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>()
        );
        let question_without_space = search(dictionary, &[VlackuRequest::valsi("ca?ma")], &options);
        assert!(
            question_without_space
                .cards
                .iter()
                .any(|card| card.word == "ca ma")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_decomposed_cyrillic_glide_keys_like_the_composed_letter() {
        // `и` + U+0306 is `й`, and `у` + U+0306 is `ў` (issue #1130).
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { count: usize::MAX });
        for (composed, decomposed, key) in [
            ("шой", "шои\u{0306}", "coi"),
            ("ай", "аи\u{0306}", "ai"),
            ("аў", "ау\u{0306}", "au"),
        ] {
            assert_eq!(
                LookupKey::from_typed(decomposed)
                    .as_ref()
                    .map(LookupKey::as_str),
                Ok(key)
            );
            assert_eq!(
                LookupKey::from_typed(composed)
                    .as_ref()
                    .map(LookupKey::as_str),
                Ok(key)
            );
            for mode in [
                VlackuRequest::valsi,
                VlackuRequest::rafsi,
                VlackuRequest::lujvo,
            ] {
                let expected = search(dictionary, &[mode(composed)], &options);
                let actual = search(dictionary, &[mode(decomposed)], &options);
                assert_eq!(actual.outcome, expected.outcome, "{decomposed}");
                assert_eq!(actual.cards, expected.cards, "{decomposed}");
            }
            let glob = |text: &str| {
                search(
                    dictionary,
                    &[VlackuRequest::valsi(&format!("{text}*"))],
                    &options,
                )
            };
            assert_eq!(
                glob(decomposed).cards,
                glob(composed).cards,
                "{decomposed}*"
            );
        }
        // The breve can follow a wildcard-free split of the literal.
        assert_eq!(
            compile_glob_pattern("шои\u{0306}*").map(|pattern| pattern.tokens),
            compile_glob_pattern("шой*").map(|pattern| pattern.tokens)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_word_break_between_glob_wildcards_matches_a_space() {
        // `*!*` means `* *`, in valsi and in rafsi globs (issue #1130).
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { count: 50 });
        let space = compile_glob_pattern("* *").expect("* *").tokens;
        for pattern in [
            "*!*",
            "*-*",
            "*.*",
            "*\u{2018}*",
            "* , *",
            "*\u{00b7} *",
            "*\u{2027}-*",
        ] {
            assert_eq!(
                compile_glob_pattern(pattern).map(|pattern| pattern.tokens),
                Ok(space.clone()),
                "{pattern}"
            );
            for mode in [VlackuRequest::valsi, VlackuRequest::rafsi] {
                let expected = search(dictionary, &[mode("* *")], &options);
                let actual = search(dictionary, &[mode(pattern)], &options);
                assert_eq!(actual.outcome, expected.outcome, "{pattern}");
                assert_eq!(actual.cards, expected.cards, "{pattern}");
            }
        }
        assert_eq!(
            compile_glob_pattern("ca *!*").map(|pattern| pattern.tokens),
            compile_glob_pattern("ca * *").map(|pattern| pattern.tokens)
        );
        let comma = compile_glob_pattern("*,*").expect_err("a comma adds nothing");
        assert!(comma.contains("has no character"), "{comma}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookup_keys_follow_the_gentufa_character_rules() {
        // A word break is a space, in an exact lookup and in a glob.
        assert_eq!(
            LookupKey::from_typed("broda-zei-brode")
                .as_ref()
                .map(LookupKey::as_str),
            Ok("broda zei brode")
        );
        assert_eq!(
            compile_glob_pattern("kl!m*").map(|pattern| pattern.tokens),
            compile_glob_pattern("kl m*").map(|pattern| pattern.tokens)
        );
        // A comma and the two middle dots disappear. Other dots are rejected.
        for text in ["mi,do", "mi\u{00b7}do", "mi\u{2027}do"] {
            assert_eq!(
                LookupKey::from_typed(text).as_ref().map(LookupKey::as_str),
                Ok("mido"),
                "{text}"
            );
        }
        for (text, character) in [
            ("mi\u{2022}do", '\u{2022}'),
            ("mi\u{2219}do", '\u{2219}'),
            ("klâma", 'â'),
            ("kläm*", 'ä'),
            ("кля*", 'я'),
        ] {
            let error = normalize_lookup_pattern(&glob_pattern_parts(text))
                .expect_err("the character is rejected");
            assert_eq!(error.invalid_character(), Some(character), "{text}");
        }
        // The exact error names the character.
        let dictionary = jbotci_dictionary_data::english();
        let output = search(
            dictionary,
            &[VlackuRequest::valsi("klâma")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(output.outcome, VlackuOutcome::Invalid);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.contains("`â`")),
            "{:?}",
            output.diagnostics
        );
        // A run with no searchable character is named as such, not as an
        // unsupported comma.
        let message = compile_glob_pattern("*,*").expect_err("no searchable character");
        assert!(message.contains("`,` has no character"), "{message}");
        assert!(!message.contains("unsupported"), "{message}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_and_glob_keep_a_partial_script_conversion() {
        #[requires(true)]
        #[ensures(true)]
        fn exact_lookup_key_ok(text: &str) -> Option<String> {
            LookupKey::from_typed(text)
                .ok()
                .map(|key| key.as_str().to_owned())
        }

        assert_eq!(exact_lookup_key_ok("клама,da").as_deref(), Some("klamada"));
        assert_eq!(exact_lookup_key_ok("клама").as_deref(), Some("klama"));
        assert_eq!(exact_lookup_key_ok("coһi,").as_deref(), Some("co'i"));
        assert_eq!(exact_lookup_key_ok("co\u{ed8a}i,").as_deref(), Some("co'i"));
        // `q` and `w` are no Lojban letters, so no converter reads them, and a
        // typed lookup names them, as gentufa does.
        assert!(
            compile_glob_pattern("q*")
                .expect_err("q is no Lojban letter")
                .contains("unsupported character `q`")
        );
        for text in ["qá", "Áq", "klaqma", "W"] {
            assert_eq!(
                LookupKey::from_typed(text).map_err(|error| error.invalid_character()),
                Err(Some(if text.contains('q') { 'q' } else { 'W' })),
                "{text}"
            );
        }
        assert_eq!(
            exact_lookup_key_ok("\u{ed8b}\u{eda2}").as_deref(),
            Some("i'")
        );
        assert_eq!(
            exact_lookup_key_ok("\u{ed8b}\u{eda2},").as_deref(),
            Some("i'")
        );
        assert_eq!(exact_lookup_key_ok("\u{0306}"), None);
        assert_eq!(exact_lookup_key_ok(",\u{0306}"), None);
        // A character that gentufa rejects is an error that names it.
        assert_eq!(
            LookupKey::from_typed("клама#da")
                .map(|key| key.as_str().to_owned())
                .map_err(|error| error.invalid_character()),
            Err(Some('#'))
        );

        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        #[requires(true)]
        #[ensures(true)]
        fn same_cards(
            dictionary: &Dictionary<'_>,
            options: &VlackuSearchOptions,
            left: VlackuRequest,
            right: &str,
            mode: fn(&str) -> VlackuRequest,
        ) {
            let expected = search(dictionary, &[mode(right)], options);
            let actual = search(dictionary, &[left], options);
            assert_eq!(actual.outcome, expected.outcome, "{right}");
            assert_eq!(actual.cards, expected.cards, "{right}");
        }
        same_cards(
            dictionary,
            &options,
            VlackuRequest::valsi("клама,da"),
            "klamada",
            VlackuRequest::valsi,
        );
        same_cards(
            dictionary,
            &options,
            VlackuRequest::valsi("coһi,"),
            "co'i",
            VlackuRequest::valsi,
        );
        same_cards(
            dictionary,
            &options,
            VlackuRequest::valsi("\u{ed8b}\u{eda2}"),
            "i'",
            VlackuRequest::valsi,
        );
        same_cards(
            dictionary,
            &options,
            VlackuRequest::valsi("\u{ed8b}\u{eda2},"),
            "i'",
            VlackuRequest::valsi,
        );
        same_cards(
            dictionary,
            &options,
            VlackuRequest::rafsi("\u{ed8b}\u{eda2}"),
            "i'",
            VlackuRequest::rafsi,
        );
        same_cards(
            dictionary,
            &options,
            VlackuRequest::rafsi("\u{ed8b}\u{eda2},"),
            "i'",
            VlackuRequest::rafsi,
        );
        same_cards(
            dictionary,
            &options,
            VlackuRequest::lujvo("\u{ed8b}\u{eda2}"),
            "i'",
            VlackuRequest::lujvo,
        );
        same_cards(
            dictionary,
            &options,
            VlackuRequest::lujvo("\u{ed8b}\u{eda2},"),
            "i'",
            VlackuRequest::lujvo,
        );

        let pairs = [
            ("клама,da*", "klamada*"),
            ("*клама,da", "*klamada"),
            ("da,клама*", "daklama*"),
            ("coһi,*", "co'i*"),
            ("co\u{ed8a}i,*", "co'i*"),
            ("\u{ed8b}\u{eda2}*", "i'*"),
            ("\u{ed8b}\u{eda2},*", "i'*"),
        ];
        for (query, expected) in pairs {
            assert_eq!(
                compile_glob_pattern(query)
                    .expect("partial conversion")
                    .tokens,
                compile_glob_pattern(expected).expect("latin key").tokens,
                "{query}"
            );
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            let latin = search(dictionary, &[VlackuRequest::valsi(expected)], &options);
            assert_eq!(result.outcome, latin.outcome, "{query}");
            assert_eq!(result.cards, latin.cards, "{query}");
            assert_ne!(result.outcome, VlackuOutcome::Invalid, "{query}");
            let rafsi = search(dictionary, &[VlackuRequest::rafsi(query)], &options);
            let latin_rafsi = search(dictionary, &[VlackuRequest::rafsi(expected)], &options);
            assert_eq!(rafsi.cards, latin_rafsi.cards, "rafsi {query}");
            assert_ne!(rafsi.outcome, VlackuOutcome::Invalid, "rafsi {query}");
        }

        let coi_star = search(dictionary, &[VlackuRequest::valsi("coi*")], &options);
        let apostrophe_star = search(dictionary, &[VlackuRequest::valsi("coһi,*")], &options);
        assert_ne!(apostrophe_star.cards, coi_star.cards);

        for query in ["\u{0306}", ",\u{0306}", "\u{0306}*", ",\u{0306}*"] {
            if query.contains('*') {
                let error = compile_glob_pattern(query).expect_err("mark folds away");
                assert!(error.contains("unsupported character"), "{query}: {error}");
            }
            for request in [VlackuRequest::valsi(query), VlackuRequest::rafsi(query)] {
                let result = search(dictionary, &[request], &options);
                assert_eq!(result.outcome, VlackuOutcome::Invalid, "{query}");
                assert!(result.cards.is_empty(), "{query}");
            }
        }
        for query in ["\u{0306}", ",\u{0306}"] {
            let result = search(dictionary, &[VlackuRequest::lujvo(query)], &options);
            assert_eq!(result.outcome, VlackuOutcome::Invalid, "lujvo {query}");
            assert!(result.cards.is_empty(), "lujvo {query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_keeps_a_space_that_a_removed_character_does_not_hide() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        let phrase = search(dictionary, &[VlackuRequest::valsi("ca *")], &options);
        let word = search(dictionary, &[VlackuRequest::valsi("ca*")], &options);
        assert_ne!(phrase.cards, word.cards);
        for query in ["ca ,*", "ca !*"] {
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.cards, phrase.cards, "{query}");
            assert_ne!(result.cards, word.cards, "{query}");
            assert_eq!(
                compile_glob_pattern(query).expect("space stays").tokens,
                compile_glob_pattern("ca *").expect("phrase").tokens,
                "{query}"
            );
        }
        let after_star = search(dictionary, &[VlackuRequest::valsi("* ca")], &options);
        let leading_comma = search(dictionary, &[VlackuRequest::valsi("*, ca")], &options);
        assert_eq!(leading_comma.cards, after_star.cards);
        assert_eq!(
            compile_glob_pattern("*, ca").expect("leading comma").tokens,
            compile_glob_pattern("* ca")
                .expect("space after star")
                .tokens
        );
        let question = search(dictionary, &[VlackuRequest::valsi("ca ?ma")], &options);
        let question_comma = search(dictionary, &[VlackuRequest::valsi("ca ,?ma")], &options);
        assert_eq!(question_comma.cards, question.cards);
        assert_eq!(
            compile_glob_pattern("ca ,?ma")
                .expect("comma before question")
                .tokens,
            compile_glob_pattern("ca ?ma")
                .expect("space before question")
                .tokens
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_glob_rejects_a_long_pattern_without_a_rescan() {
        let mut pattern = "A".repeat(120_000);
        pattern.push_str("k*\u{1f642}");
        let error =
            compile_glob_pattern(&pattern).expect_err("the emoji is not a lookup character");
        assert!(
            error.contains("unsupported character `\u{1f642}`"),
            "long pattern rejected the emoji"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_pattern_cards_stop_after_requested_display_count() {
        let dictionary = jbotci_dictionary_data::english();
        let compiled = compile_exact_pattern("*").expect("match-all glob compiles");
        let mut scratch = PatternScratch::empty();
        let mut visited = 0;
        let (cards, _) = cards_for_matching_raw_entries(
            dictionary,
            dictionary.pattern_index().iter().inspect(|_| visited += 1),
            jbotci_interrupt::CancellationStage::new("search.valsi-pattern"),
            &VlackuSearchOptions::default().with_data(data! { count: 1 }),
            |entry, cancellation| {
                if compiled.matches_cancellable(
                    entry.word_key.searchable_text(),
                    &mut scratch,
                    cancellation,
                )? {
                    Ok(dictionary.entry_for_index(entry.entry_index))
                } else {
                    Ok(None)
                }
            },
        )
        .expect("clear cancellation token");

        assert_eq!(cards.len(), 1);
        assert_eq!(visited, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_pattern_filters_entries_before_building_cards() {
        let dictionary = jbotci_dictionary_data::english();
        let compiled = compile_exact_pattern("*").expect("match-all glob compiles");
        let options = VlackuSearchOptions::default().with_data(data! {
            count: 2,
            word_types: vec![WordTypeFilter::Cmavo],
            decompose_lujvo: true,
        });
        let mut scratch = PatternScratch::empty();
        let mut visited = 0;
        let mut built = 0;

        let (cards, _) = cards_for_matching_raw_entries_with_builder(
            dictionary.pattern_index().iter().inspect(|_| visited += 1),
            jbotci_interrupt::CancellationStage::new("search.valsi-pattern"),
            &options,
            |entry, cancellation| {
                if compiled.matches_cancellable(
                    entry.word_key.searchable_text(),
                    &mut scratch,
                    cancellation,
                )? {
                    Ok(dictionary.entry_for_index(entry.entry_index))
                } else {
                    Ok(None)
                }
            },
            |entry, analysis, cancellation| {
                built += 1;
                dictionary_entry_card_with_analysis_cancellable(
                    dictionary,
                    entry,
                    Some(1.0),
                    options.decompose_lujvo,
                    analysis,
                    cancellation,
                )
            },
        )
        .expect("clear cancellation token");

        assert_eq!(cards.len(), 2);
        assert_eq!(built, cards.len());
        assert!(visited < dictionary.entries().len());
        assert!(cards.iter().all(|card| {
            card.word_type
                .as_deref()
                .and_then(WordTypeFilter::parse)
                .is_some_and(|actual| WordTypeFilter::Cmavo.matches_filter(actual))
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decompose_lujvo_skips_non_lujvo_cards() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! {
            count: 4,
            word_types: vec![WordTypeFilter::Cmavo],
            decompose_lujvo: true,
        });
        let entries = dictionary
            .entries()
            .iter()
            .filter(|entry| WordTypeFilter::Cmavo.matches_word_type(entry.word_type))
            .take(options.count);
        let (cards, _) = cards_for_matching_raw_entries(
            dictionary,
            entries,
            jbotci_interrupt::CancellationStage::new("search.valsi-pattern"),
            &options,
            |entry, _| Ok(Some(entry)),
        )
        .expect("clear cancellation token");

        assert!(!cards.is_empty());
        assert!(cards.iter().all(|card| {
            card.word_type
                .as_deref()
                .and_then(WordTypeFilter::parse)
                .is_some_and(|actual| WordTypeFilter::Cmavo.matches_filter(actual))
        }));
        assert!(cards.iter().all(|card| card.decomposition.is_empty()));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn entry_filters_match_card_filters_for_dictionary_entries() {
        let dictionary = jbotci_dictionary_data::english();
        let entry = dictionary
            .lookup_word(&LookupKey::from_stored("klama"))
            .expect("entry for klama");
        let card = dictionary_entry_card(dictionary, entry, Some(0.42), false);

        for options in [
            VlackuSearchOptions::default().with_data(data! {
                word_types: vec![WordTypeFilter::Brivla],
            }),
            VlackuSearchOptions::default().with_data(data! {
                word_types: vec![WordTypeFilter::Cmavo],
            }),
            VlackuSearchOptions::default().with_data(data! {
                min_votes: Some(1),
            }),
            VlackuSearchOptions::default().with_data(data! {
                min_similarity: Some(50.0),
            }),
        ] {
            assert_eq!(
                dictionary_entry_passes_vlacku_filters(entry, &options, Some(0.42), true),
                passes_filters(&card, &options, true)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sound_search_uses_precomputed_dictionary_index() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::sound("klama")],
            &VlackuSearchOptions::default().with_data(data! { count: 1 }),
        );

        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(result.outcome, VlackuOutcome::Found);
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bracketed_rhotic_sound_query_matches_dictionary_target_r_at_identity() {
        for query in ["[pɾami]", "[pʁami]"] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[VlackuRequest::sound(query)],
                &VlackuSearchOptions::default().with_data(data! { count: 1 }),
            );

            assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
            let best = result.cards.first().expect("best sound match");
            assert_eq!(best.word, "prami", "{query}");
            assert_eq!(best.similarity, Some(1.0), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sound_search_agrees_with_the_written_pause_and_literal_ipa() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { count: 1 });
        let literal = sound_query_to_sequence("[bə zej ˈsan.ʃe]", &CancellationToken::never())
            .expect("literal IPA query");
        let data!(jbotci_phonetic::SoundQuerySequence::Concrete(literal)) = literal.as_data()
        else {
            panic!("bracketed IPA must supply concrete segments");
        };
        assert_eq!(literal.segment_count(), 10);
        for (query, expected) in [
            ("[pɾami]", "prami"),
            ("by zei sance", "by zei sance"),
            ("by. zei sance", "by zei sance"),
            ("[bə ʔzej ˈsan.ʃe]", "by zei sance"),
        ] {
            let result = search(dictionary, &[VlackuRequest::sound(query)], &options);
            assert!(
                result.diagnostics.is_empty(),
                "{query}: {:?}",
                result.diagnostics
            );
            let best = result.cards.first().expect("best sound match");
            assert_eq!(best.word, expected, "{query}");
            assert_eq!(best.similarity, Some(1.0), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sound_search_keeps_both_spellings_in_dictionary_order() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { count: 2 });
        for pair in [["kybu", "ky.bu"], ["vybu", "vy.bu"], ["xy bu", "xy.bu"]] {
            let mut expected = pair;
            expected.sort_by_key(|word| {
                dictionary
                    .entries()
                    .iter()
                    .position(|entry| entry.word == *word)
                    .unwrap_or_else(|| panic!("missing dictionary entry for {word}"))
            });
            for query in pair {
                let result = search(dictionary, &[VlackuRequest::sound(query)], &options);
                assert!(
                    result.diagnostics.is_empty(),
                    "{query}: {:?}",
                    result.diagnostics
                );
                let best = result
                    .cards
                    .iter()
                    .map(|card| (card.word.as_str(), card.similarity));
                assert_eq!(
                    best.collect::<Vec<_>>(),
                    expected.map(|word| (word, Some(1.0))),
                    "{query}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn affricate_sound_search_ranks_release_place_neighbors_correctly() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { count: 30 });

        let find_card = |result: &VlackuSearchOutput, word: &str| {
            result
                .cards
                .iter()
                .enumerate()
                .find(|(_, card)| card.word == word)
                .map(|(rank, card)| (rank, card.similarity.expect("sound similarity")))
                .unwrap_or_else(|| panic!("missing `{word}` in top 30 sound results"))
        };

        let tsha = search(dictionary, &[VlackuRequest::sound("[tʃa]")], &options);
        assert!(tsha.diagnostics.is_empty(), "{:?}", tsha.diagnostics);
        let (ca_rank, ca_sim) = find_card(&tsha, "ca");
        let (ka_rank, ka_sim) = find_card(&tsha, "ka");
        let (xa_rank, xa_sim) = find_card(&tsha, "xa");
        assert!(ca_rank < ka_rank && ca_rank < xa_rank);
        assert_eq!(ca_sim, (45.0_f64 / 50.0) as f32);
        assert_eq!(ka_sim, (39.0_f64 / 50.0) as f32);
        assert_eq!(xa_sim, (39.0_f64 / 50.0) as f32);

        let dzha = search(dictionary, &[VlackuRequest::sound("[dʒa]")], &options);
        assert!(dzha.diagnostics.is_empty(), "{:?}", dzha.diagnostics);
        let (ja_rank, ja_sim) = find_card(&dzha, "ja");
        let (ga_rank, ga_sim) = find_card(&dzha, "ga");
        assert!(ja_rank < ga_rank);
        assert_eq!(ja_sim, (45.0_f64 / 50.0) as f32);
        assert_eq!(ga_sim, (39.0_f64 / 50.0) as f32);

        let tsa = search(dictionary, &[VlackuRequest::sound("[tsa]")], &options);
        assert!(tsa.diagnostics.is_empty(), "{:?}", tsa.diagnostics);
        let (ta_rank, ta_sim) = find_card(&tsa, "ta");
        let (ca_rank, ca_sim) = find_card(&tsa, "ca");
        let (ka_rank, ka_sim) = find_card(&tsa, "ka");
        assert!(ta_rank < ca_rank && ca_rank < ka_rank);
        assert_eq!(ta_sim, (45.0_f64 / 50.0) as f32);
        assert_eq!(ca_sim, (41.0_f64 / 50.0) as f32);
        assert_eq!(ka_sim, (35.0_f64 / 50.0) as f32);

        let dza = search(dictionary, &[VlackuRequest::sound("[dza]")], &options);
        assert!(dza.diagnostics.is_empty(), "{:?}", dza.diagnostics);
        let (da_rank, da_sim) = find_card(&dza, "da");
        let (za_rank, za_sim) = find_card(&dza, "za");
        let (ja_rank, ja_sim) = find_card(&dza, "ja");
        let da_dict = dictionary
            .entries()
            .iter()
            .position(|entry| entry.word == "da")
            .expect("dictionary entry for da");
        let za_dict = dictionary
            .entries()
            .iter()
            .position(|entry| entry.word == "za")
            .expect("dictionary entry for za");
        assert_eq!(da_sim, (45.0_f64 / 50.0) as f32);
        assert_eq!(za_sim, (45.0_f64 / 50.0) as f32);
        assert_eq!(da_rank < za_rank, da_dict < za_dict);
        assert!(da_rank < ja_rank && za_rank < ja_rank);
        assert_eq!(ja_sim, (41.0_f64 / 50.0) as f32);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn affricate_sound_search_matches_across_tie_bars_and_aspiration() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { count: 30 });

        for equivalents in [
            ["[tʃa]", "[t\u{0361}ʃa]", "[t\u{035C}ʃa]"],
            ["[dʒa]", "[d\u{0361}ʒa]", "[d\u{035C}ʒa]"],
            ["[tsa]", "[t\u{0361}sa]", "[t\u{035C}sa]"],
            ["[dza]", "[d\u{0361}za]", "[d\u{035C}za]"],
            ["[tʃʰa]", "[t\u{0361}ʃʰa]", "[t\u{035C}ʃʰa]"],
            ["[dʒʰa]", "[d\u{0361}ʒʰa]", "[d\u{035C}ʒʰa]"],
            ["[tsʰa]", "[t\u{0361}sʰa]", "[t\u{035C}sʰa]"],
            ["[dzʰa]", "[d\u{0361}zʰa]", "[d\u{035C}zʰa]"],
        ] {
            let mut baseline = None;
            for query in equivalents {
                let result = search(dictionary, &[VlackuRequest::sound(query)], &options);
                assert!(
                    result.diagnostics.is_empty(),
                    "{query}: {:?}",
                    result.diagnostics
                );
                let ordered: Vec<_> = result
                    .cards
                    .iter()
                    .map(|card| (card.entry_index, card.word.as_str(), card.similarity))
                    .collect();
                assert_eq!(ordered.len(), 30, "{query}");
                match &baseline {
                    None => {
                        baseline = Some(
                            ordered
                                .iter()
                                .map(|(i, w, s)| (*i, (*w).to_owned(), *s))
                                .collect::<Vec<_>>(),
                        )
                    }
                    Some(expected) => {
                        let actual: Vec<_> = ordered
                            .iter()
                            .map(|(i, w, s)| (*i, (*w).to_owned(), *s))
                            .collect();
                        assert_eq!(&actual, expected, "{query}");
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sound_score_retention_keeps_best_scores_with_dictionary_order_ties() {
        let dictionary = jbotci_dictionary_data::english();
        let entry = dictionary
            .lookup_word(&LookupKey::from_stored("klama"))
            .expect("entry for klama");
        let mut scored = vec![
            new!(SoundScoreEntry {
                entry_index: 4,
                similarity: 0.60,
                entry,
            }),
            new!(SoundScoreEntry {
                entry_index: 2,
                similarity: 0.90,
                entry,
            }),
            new!(SoundScoreEntry {
                entry_index: 1,
                similarity: 0.90,
                entry,
            }),
            new!(SoundScoreEntry {
                entry_index: 3,
                similarity: 0.10,
                entry,
            }),
        ];

        retain_best_sound_scores(&mut scored, 2);

        let retained = scored
            .iter()
            .map(|scored| (scored.entry_index, scored.similarity))
            .collect::<Vec<_>>();
        assert_eq!(retained, vec![(1, 0.90), (2, 0.90)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_rafsi_glob_matches_listed_and_universal_rafsi() {
        let listed = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::rafsi("kl@")],
            &VlackuSearchOptions::default(),
        );

        assert!(listed.diagnostics.is_empty(), "{:?}", listed.diagnostics);
        assert_eq!(listed.outcome, VlackuOutcome::Found);
        assert!(listed.cards.iter().any(|card| card.word == "klama"));

        let universal = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::rafsi("klam@")],
            &VlackuSearchOptions::default(),
        );

        assert!(
            universal.diagnostics.is_empty(),
            "{:?}",
            universal.diagnostics
        );
        assert_eq!(universal.outcome, VlackuOutcome::Found);
        assert!(universal.cards.iter().any(|card| card.word == "klama"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_regex_is_substring_and_case_insensitive_by_default() {
        // Fully anchored and upper-case: still resolves to exactly "klama"
        // (anchors honored, case-insensitive by default).
        let exact = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("/^KLAMA$/")],
            &VlackuSearchOptions::default(),
        );
        assert!(exact.diagnostics.is_empty(), "{:?}", exact.diagnostics);
        assert_eq!(exact.outcome, VlackuOutcome::Found);
        assert_eq!(
            exact.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );

        // Unanchored substring: `/lam/` matches words that merely contain "lam"
        // (e.g. "klama"), which the old full-match behavior would have rejected.
        let substring = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("/lam/")],
            &VlackuSearchOptions::default(),
        );
        assert!(
            substring.diagnostics.is_empty(),
            "{:?}",
            substring.diagnostics
        );
        assert_eq!(substring.outcome, VlackuOutcome::Found);
        assert!(
            substring
                .cards
                .iter()
                .all(|card| card.word.to_lowercase().contains("lam")),
            "{:?}",
            substring.cards.iter().map(|c| &c.word).collect::<Vec<_>>()
        );

        // The caller's own anchors are honored: `/^kla/` restricts the match to
        // words that START with "kla".
        let prefix = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("/^kla/")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(prefix.outcome, VlackuOutcome::Found);
        assert!(
            prefix
                .cards
                .iter()
                .all(|card| card.word.to_lowercase().starts_with("kla")),
            "{:?}",
            prefix.cards.iter().map(|c| &c.word).collect::<Vec<_>>()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_regex_allows_user_to_disable_case_insensitive_mode() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("/(?-i)KLAMA/")],
            &VlackuSearchOptions::default(),
        );

        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(result.outcome, VlackuOutcome::ValidMissing);
        assert!(result.cards.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_valsi_regex_reports_invalid_patterns() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("/[/")],
            &VlackuSearchOptions::default(),
        );

        assert_eq!(result.outcome, VlackuOutcome::Invalid);
        assert!(result.cards.is_empty());
        assert!(
            result
                .diagnostics
                .first()
                .is_some_and(|message| message.contains("Invalid regex pattern"))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn punctuation_only_exact_queries_are_invalid() {
        for request in [VlackuRequest::valsi("!!!"), VlackuRequest::lujvo("!!!")] {
            let result = search(
                jbotci_dictionary_data::english(),
                &[request],
                &VlackuSearchOptions::default(),
            );

            assert_eq!(result.outcome, VlackuOutcome::Invalid);
            assert!(result.cards.is_empty(), "{:?}", result.cards);
            let expected = format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}!!!");
            assert_eq!(
                result.diagnostics.first().map(String::as_str),
                Some(expected.as_str())
            );
        }
        let rafsi = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::rafsi("!!!")],
            &VlackuSearchOptions::default(),
        );
        assert_eq!(rafsi.outcome, VlackuOutcome::Invalid);
        assert!(rafsi.cards.is_empty());
        assert_eq!(
            rafsi.diagnostics,
            [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}!!!")]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parsed_word_dictionary_cards_expand_missing_lujvo_like_lujvo_mode() {
        let words = segment_words_with_modifiers("brodau").expect("morphology");
        let cards = dictionary_cards_for_word_likes(jbotci_dictionary_data::english(), &words);
        assert_eq!(cards.first().map(|card| card.word.as_str()), Some("brodau"));
        assert!(
            cards
                .first()
                .is_some_and(|card| !card.decomposition.is_empty())
        );
        assert!(cards.iter().any(|card| card.word == "xebro"));
        assert!(cards.iter().any(|card| card.word == "darlu"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unknown_name_card_carries_no_decomposition_without_the_option() {
        // `gentufa --show-defs` lists dictionary cards for the words of the
        // text with no decomposition option. An unknown name must carry no
        // composition there: a runtime a lujvo path shares answers only
        // under `options.decompose_lujvo`.
        let words = segment_words_with_modifiers("la klabajr.").expect("morphology");
        let cards = dictionary_cards_for_word_likes(jbotci_dictionary_data::english(), &words);
        let unknown = cards
            .iter()
            .find(|card| card.word == "klabajr")
            .expect("unknown name card");
        assert!(!unknown.known, "klabajr is not a dictionary entry");
        assert!(
            unknown.decomposition.is_empty(),
            "no composition without the decomposition option"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn entry_derived_cards_are_marked_known() {
        let entry = jbotci_dictionary_data::english()
            .lookup_word(&LookupKey::from_stored("klama"))
            .expect("entry for klama");
        let card =
            dictionary_entry_card(jbotci_dictionary_data::english(), entry, Some(1.0), false);

        assert!(card.known);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_absent_cmavo_cards_use_the_morphology_selmaho() {
        let dictionary = synthetic_dictionary(&[]);
        let options = VlackuSearchOptions::default();
        for (query, expected) in [("coi", Some("COI")), (".o'a'i'oi", None)] {
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, VlackuOutcome::ValidMissing, "{query}");
            let [card] = result.cards.as_slice() else {
                panic!("expected one synthetic card for {query}");
            };
            assert!(!card.known, "{query}");
            assert_eq!(card.word_type.as_deref(), Some("cmavo"), "{query}");
            assert_eq!(card.selmaho.as_deref(), expected, "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn restored_cmavo_cards_use_the_new_class_when_the_card_is_missing() {
        let dictionary = synthetic_dictionary(&[]);
        let options = VlackuSearchOptions::default();
        for (query, expected) in [
            ("bi'e", "BIhE"),
            ("bo", "BO"),
            ("boi", "BOI"),
            ("cei", "CEI"),
            ("da'o", "DAhO"),
            ("doi", "DOI"),
            ("do'u", "DOhU"),
            ("fe'e", "FEhE"),
            ("fe'u", "FEhU"),
            ("fi'o", "FIhO"),
            ("foi", "FOI"),
            ("fu'e", "FUhE"),
            ("fu'o", "FUhO"),
            ("ge'u", "GEhU"),
            ("jai", "JAI"),
            ("ke", "KE"),
            ("ke'e", "KEhE"),
            ("kei", "KEI"),
            ("ki", "KI"),
            ("ku'e", "KUhE"),
            ("ku'o", "KUhO"),
            ("lu'u", "LUhU"),
            ("ma'o", "MAhO"),
            ("me", "ME"),
            ("me'u", "MEhU"),
            ("mo'e", "MOhE"),
            ("na'u", "NAhU"),
            ("ni'e", "NIhE"),
            ("nu'a", "NUhA"),
            ("nu'i", "NUhI"),
            ("nu'u", "NUhU"),
            ("pe'o", "PEhO"),
            ("ra'o", "RAhO"),
            ("se'u", "SEhU"),
            ("tei", "TEI"),
            ("te'u", "TEhU"),
            ("tu'u", "TUhU"),
            ("vu'o", "VUhO"),
            ("zi'e", "ZIhE"),
        ] {
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, VlackuOutcome::ValidMissing, "{query}");
            let [card] = result.cards.as_slice() else {
                panic!("expected one synthetic card for {query}");
            };
            assert!(!card.known, "{query}");
            assert_eq!(card.word_type.as_deref(), Some("cmavo"), "{query}");
            assert_eq!(card.selmaho.as_deref(), Some(expected), "{query}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_absent_card_after_a_stream_modifier_has_no_word_class() {
        let dictionary = synthetic_dictionary(&[]);
        let options = VlackuSearchOptions::default();
        for query in ["blable fa'o", "y blable", "blable klama si", "mi klama si"] {
            let result = search(dictionary, &[VlackuRequest::valsi(query)], &options);
            assert_eq!(result.outcome, VlackuOutcome::ValidMissing, "{query}");
            let [card] = result.cards.as_slice() else {
                panic!("expected one synthetic card for {query}");
            };
            assert!(!card.known, "{query}");
            assert_eq!(card.word_type, None, "{query}");
            assert_eq!(card.selmaho, None, "{query}");
        }
        // The control: one word with no modifier keeps its class.
        let result = search(dictionary, &[VlackuRequest::valsi("blable")], &options);
        let [card] = result.cards.as_slice() else {
            panic!("expected one synthetic card for blable");
        };
        assert_eq!(card.word_type.as_deref(), Some("lujvo"));
        // The control: an ordinary phrase that no modifier changed keeps
        // the current result, which is no missing-entry card at all.
        let result = search(dictionary, &[VlackuRequest::valsi("mi blable")], &options);
        assert!(result.cards.is_empty(), "{result:?}");
    }

    /// A query that the morphology reduces to one name (a hesitation `y`,
    /// an erasure with `si` or `su`, or a final `fa'o`) decomposes that
    /// name exactly as the bare query does, in Lujvo mode and in Valsi mode
    /// with lujvo decomposition. The name search reads the canonical
    /// phonemes of the recognized word, never the query text with its
    /// spaces. Before this fix these queries panicked in the name search.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_query_reduced_to_one_name_decomposes_like_the_bare_name() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { decompose_lujvo: true });
        let summary = |result: &VlackuSearchOutput| {
            result
                .cards
                .iter()
                .map(|card| (card.word.clone(), card.known, card.decomposition.clone()))
                .collect::<Vec<_>>()
        };
        let bare = search(dictionary, &[VlackuRequest::lujvo("ku'arkyklam")], &options);
        assert_eq!(bare.outcome, VlackuOutcome::ValidMissing);
        let expected = summary(&bare);
        assert_eq!(expected[0].0, "ku'arkyklam");
        assert!(!expected[0].2.is_empty(), "{bare:?}");
        for query in [
            "y ku'arkyklam",
            "y k\u{fa}'arkykl\u{e1}m",
            "klama si ku'arkyklam",
            "broda su ku'arkyklam",
            "ku'arkyklam fa'o",
        ] {
            for request in [VlackuRequest::lujvo(query), VlackuRequest::valsi(query)] {
                let result = search(dictionary, &[request], &options);
                assert_eq!(result.outcome, VlackuOutcome::ValidMissing, "{query}");
                assert_eq!(summary(&result), expected, "{query}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_absent_card_after_a_stream_modifier_has_no_word_class_in_lujvo_mode() {
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default();
        for query in ["klama mi sa blable", "mi klama su blable"] {
            let result = search(dictionary, &[VlackuRequest::lujvo(query)], &options);
            assert_eq!(result.outcome, VlackuOutcome::ValidMissing, "{query}");
            let card = result
                .cards
                .first()
                .unwrap_or_else(|| panic!("expected a synthetic card for {query}"));
            assert!(!card.known, "{query}");
            assert_eq!(card.word_type, None, "{query}");
            assert_eq!(card.selmaho, None, "{query}");
        }
        // The control: one word with no modifier keeps its class in Lujvo
        // mode as well.
        let result = search(dictionary, &[VlackuRequest::lujvo("blable")], &options);
        let card = result
            .cards
            .first()
            .expect("expected a synthetic card for blable");
        assert_eq!(card.word_type.as_deref(), Some("lujvo"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_card_cannot_hold_a_classless_coupled_state() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("blable")],
            &VlackuSearchOptions::default(),
        );
        let card = result
            .cards
            .first()
            .expect("synthetic card for blable")
            .clone();
        let data = card.into_data();
        // A selma'o with no word class.
        assert!(
            VlackuCard::try_from_data(data!(VlackuCard {
                word_type: None,
                selmaho: Some("KOhA".to_owned()),
                ..data.clone()
            }))
            .is_err()
        );
        // A known card with no word class.
        assert!(
            VlackuCard::try_from_data(data!(VlackuCard {
                word_type: None,
                known: true,
                ..data.clone()
            }))
            .is_err()
        );
        // A blank word class.
        assert!(
            VlackuCard::try_from_data(data!(VlackuCard {
                word_type: Some("  ".to_owned()),
                ..data
            }))
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_absent_gismu_shaped_word_card_is_marked_unknown() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("blable")],
            &VlackuSearchOptions::default(),
        );

        assert_eq!(result.outcome, VlackuOutcome::ValidMissing);
        let card = result.cards.first().expect("synthetic card for blable");
        assert_eq!(card.word, "blable");
        assert!(!card.known);
        assert!(card.definition.is_empty());
        assert!(card.decomposition.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_absent_lujvo_card_is_marked_unknown_with_decomposition() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("brodau")],
            &VlackuSearchOptions::default().with_data(data! {
                decompose_lujvo: true,
            }),
        );

        assert_eq!(result.outcome, VlackuOutcome::ValidMissing);
        let card = result.cards.first().expect("synthetic card for brodau");
        assert_eq!(card.word, "brodau");
        assert!(!card.known);
        assert!(card.definition.is_empty());
        assert!(!card.decomposition.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_search_shows_fuivla_stem_source_cards() {
        let dictionary = jbotci_dictionary_data::english();
        for (lujvo, stem, word) in [
            ("ierxydatsi'o", "ierx", "ierxi"),
            ("tci'ilykemcantutra", "tci'il", "tci'ile"),
        ] {
            let options = VlackuSearchOptions::default().with_data(data! {
                decompose_lujvo: true,
            });
            for request in [VlackuRequest::valsi(lujvo), VlackuRequest::lujvo(lujvo)] {
                let result = search(dictionary, &[request], &options);
                let first_part = &result.cards[0].decomposition[0];
                assert_eq!(canonicalize_text(&first_part.surface), stem, "{lujvo}");
                assert_eq!(
                    first_part.kind,
                    VlackuCompositionKind::FuivlaRafsi,
                    "{lujvo}"
                );
                assert_eq!(
                    first_part
                        .sources
                        .iter()
                        .map(|source| source.word.as_str())
                        .collect::<Vec<_>>(),
                    [word],
                    "{lujvo}"
                );
                assert_eq!(
                    dictionary
                        .entry_for_index(first_part.sources[0].entry_index)
                        .unwrap()
                        .word,
                    word
                );
                assert!(
                    result
                        .cards
                        .iter()
                        .any(|card| card.word == word && card.known),
                    "{lujvo}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn name_search_retains_the_pinned_final_borrowing_source() {
        use jbotci_jvozba::{JvozbaInput, JvozbaMode, build_best_jvozba_detailed};
        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! { decompose_lujvo: true });
        for left in ["sel", "spageti"] {
            let built = build_best_jvozba_detailed(
                JvozbaMode::Cmevla,
                dictionary,
                &[
                    JvozbaInput::FixedRafsi(left.to_owned()),
                    JvozbaInput::FixedRafsi("enr".to_owned()),
                ],
                &CancellationToken::never(),
            )
            .unwrap();
            let result = search(dictionary, &[VlackuRequest::lujvo(&built.word)], &options);
            let card = result
                .cards
                .iter()
                .find(|card| card.word == built.word)
                .unwrap();
            let final_part = card.decomposition.last().unwrap();
            assert_eq!(canonicalize_text(&final_part.surface), "enr");
            assert_eq!(final_part.kind, VlackuCompositionKind::FuivlaRafsi);
            assert_eq!(
                final_part
                    .sources
                    .iter()
                    .map(|source| source.word.as_str())
                    .collect::<Vec<_>>(),
                ["enri"]
            );
            assert!(
                result
                    .cards
                    .iter()
                    .any(|card| card.word == "enri" && card.known)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_fuivla_stem_lists_both_entries_and_keeps_jvozba_unambiguous() {
        use jbotci_dictionary::{
            Rafsi, RafsiClaimKind, RafsiIndexEntry, Score, WordIndexEntry, WordType,
            build_owned_indexes,
        };
        use jbotci_jvozba::{JvozbaInput, JvozbaMode, build_best_jvozba_detailed};

        let english = jbotci_dictionary_data::english();
        let listed = [Rafsi {
            form: "ierx",
            standing: RafsiClaimKind::Experimental,
        }];
        let ierxi = DictionaryEntry {
            rafsi: &listed,
            ..*english
                .lookup_word(&LookupKey::from_stored("ierxi"))
                .expect("ierxi entry")
        };
        let ierxa = DictionaryEntry {
            word: "ierxa",
            word_type: WordType::Fuivla,
            definition: "synthetic fu'ivla",
            rafsi: &[],
            score: Score(ierxi.score.get() + 1.0),
            ..ierxi
        };
        let entries = [
            ierxi,
            ierxa,
            *english
                .lookup_word(&LookupKey::from_stored("klama"))
                .expect("klama entry"),
        ];
        let indexes = build_owned_indexes(&entries).unwrap();
        let word_index = indexes
            .word_index
            .iter()
            .map(|entry| WordIndexEntry {
                key: entry.key.as_key_ref(),
                targets: &entry.targets,
            })
            .collect::<Vec<_>>();
        let rafsi = indexes
            .rafsi_index
            .iter()
            .map(|entry| RafsiIndexEntry {
                key: entry.key.as_key_ref(),
                targets: &entry.targets,
            })
            .collect::<Vec<_>>();
        let dictionary =
            Dictionary::from_static_slices(&entries, &word_index, &rafsi, &[], &[], &[], &[], 0);
        let options = VlackuSearchOptions::default().with_data(data! {
            decompose_lujvo: true,
        });
        assert_eq!(
            dictionary
                .lookup_rafsi(&LookupKey::from_stored("ierx"))
                .count(),
            3
        );
        let exact_rafsi = search(&dictionary, &[VlackuRequest::rafsi("ierx")], &options);
        assert_eq!(words(&exact_rafsi.cards), ["ierxa", "ierxi"]);
        let lujvo = "ierxyklama";
        let result = search(&dictionary, &[VlackuRequest::lujvo(lujvo)], &options);
        assert_eq!(
            result.cards[0].decomposition[0]
                .sources
                .iter()
                .map(|source| source.word.as_str())
                .collect::<Vec<_>>(),
            ["ierxa", "ierxi"],
        );
        assert_eq!(&words(&result.cards)[..3], [lujvo, "ierxa", "ierxi"]);

        let error = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            &dictionary,
            &[JvozbaInput::Word(lujvo.to_owned())],
            &options.cancellation,
        )
        .expect_err("a lujvo input cannot pick a source for a shared stem");
        assert_eq!(
            error,
            JvozbaError::AmbiguousFuivlaRafsi {
                stem: "ierx".to_owned()
            }
        );

        let source_inputs = [
            JvozbaInput::Word("ierxi".to_owned()),
            JvozbaInput::FixedRafsi("klama".to_owned()),
        ];
        let built = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            &dictionary,
            &source_inputs,
            &options.cancellation,
        )
        .expect("the full source word can still be used");
        assert_eq!(built.word, "ierxi'yklama");

        let built = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            english,
            &source_inputs,
            &options.cancellation,
        )
        .expect("English has one source entry for the stem");
        assert_eq!(built.word, lujvo);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_decomposition_agrees_with_jvozba_on_a_self_sourced_final_part() {
        // #1161: the final part of a lujvo-form input is its own source.
        // The decomposition view offers that part as a word in its own
        // right (a missing card when the dictionary has no entry), and
        // jvozba builds with it, so the two agree.
        use jbotci_jvozba::{JvozbaInput, JvozbaMode, build_best_jvozba_detailed};

        let dictionary = jbotci_dictionary_data::english();
        let options = VlackuSearchOptions::default().with_data(data! {
            decompose_lujvo: true,
        });
        for (lujvo, source_word, final_part, built) in [
            ("aktyiismu", "akti", "iismu", "bajy'aktyiismu"),
            ("klalefmo", "klama", "lefmo", "bajyklalefmo"),
        ] {
            let result = search(dictionary, &[VlackuRequest::valsi(lujvo)], &options);
            let card_words = words(&result.cards);
            assert!(card_words.contains(&source_word), "{lujvo}: {card_words:?}");
            let final_card = result
                .cards
                .iter()
                .find(|card| card.word == final_part)
                .unwrap_or_else(|| panic!("{lujvo}: no card for {final_part}: {card_words:?}"));
            assert!(!final_card.known, "{lujvo}: {final_part} is unlisted");
            let built_word = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::Word("bajra".to_owned()),
                    JvozbaInput::Word(lujvo.to_owned()),
                ],
                &options.cancellation,
            )
            .expect("jvozba builds with the self-sourced final part");
            assert_eq!(built_word.word, built, "{lujvo}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_lujvo_search_includes_dictionary_backed_fuhivla_component_card() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("jenjigu'ydi'e")],
            &VlackuSearchOptions::default().with_data(data! {
                decompose_lujvo: true,
            }),
        );

        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("jenjigu'ydi'e")
        );
        assert!(result.cards.iter().any(|card| card.word == "jenjigu"));
        assert!(result.cards.iter().any(|card| card.word == "dirce"));
        let headword = result.cards.first().expect("headword card");
        assert!(headword.decomposition.iter().any(|piece| {
            piece.surface == "jenjigu"
                && piece.sources.first().map(|source| source.word.as_str()) == Some("jenjigu")
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_lujvo_search_uses_dictionary_backed_r_hyphen_decomposition() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("ci'artai")],
            &VlackuSearchOptions::default().with_data(data! {
                decompose_lujvo: true,
            }),
        );

        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("ci'artai")
        );
        assert!(result.cards.iter().any(|card| card.word == "ciska"));
        assert!(result.cards.iter().any(|card| card.word == "tarmi"));
        let headword = result.cards.first().expect("headword card");
        let decomposition = headword
            .decomposition
            .iter()
            .map(|piece| {
                (
                    piece.kind,
                    piece.surface.as_str(),
                    piece.sources.first().map(|source| source.word.as_str()),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            decomposition,
            [
                (VlackuCompositionKind::Rafsi, "ci'á", Some("ciska")),
                (VlackuCompositionKind::Hyphen, "r", None),
                (VlackuCompositionKind::Rafsi, "taĭ", Some("tarmi")),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_garden_path_fuhivla_search_does_not_add_lujvo_source_cards() {
        let result = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("pudlu'avalsi'ipo'ato")],
            &VlackuSearchOptions::default().with_data(data! {
                decompose_lujvo: true,
            }),
        );

        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("pudlu'avalsi'ipo'ato")
        );
        assert!(
            result
                .cards
                .first()
                .is_some_and(|card| card.decomposition.is_empty())
        );
        assert!(!result.cards.iter().any(|card| card.word == "purdi"));
        assert!(!result.cards.iter().any(|card| card.word == "valsi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parsed_word_dictionary_cards_lookup_letterals() {
        let words = segment_words_with_modifiers("a bu c bu").expect("morphology");
        let matches = dictionary_matches_for_word_likes(jbotci_dictionary_data::english(), &words);
        assert_eq!(
            matches
                .iter()
                .map(|parsed_match| parsed_match.lookup_text.as_str())
                .collect::<Vec<_>>(),
            vec!["abu", "cy"]
        );
        assert_eq!(
            matches
                .iter()
                .flat_map(|parsed_match| parsed_match.cards.iter())
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>(),
            vec!["abu", "cy"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parsed_word_dictionary_cards_lookup_zei_lujvo() {
        let words = segment_words_with_modifiers("a bu zei sance").expect("morphology");
        let matches = dictionary_matches_for_word_likes(jbotci_dictionary_data::english(), &words);
        assert_eq!(
            matches
                .iter()
                .map(|parsed_match| parsed_match.lookup_text.as_str())
                .collect::<Vec<_>>(),
            vec!["abu zei sance"]
        );
        assert_eq!(
            matches
                .first()
                .and_then(|parsed_match| parsed_match.cards.first())
                .map(|card| card.word.as_str()),
            Some("abu zei sance")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parsed_word_matches_show_known_lujvo_parts_without_source_cards() {
        let words = segment_words_with_modifiers("mi itku'ilybau").expect("morphology");
        let dictionary = jbotci_dictionary_data::english();
        let matches = dictionary_matches_for_word_likes(dictionary, &words);
        let lujvo = matches
            .iter()
            .find(|parsed_match| parsed_match.lookup_text == "itku'ilybau")
            .expect("known lujvo match");
        assert!(lujvo.cards.iter().all(|card| card.word == "itku'ilybau"));
        assert!(
            lujvo.cards[0]
                .decomposition
                .iter()
                .any(|piece| piece.kind == VlackuCompositionKind::FuivlaRafsi)
        );
        let limited = dictionary_cards_for_word_likes_with_limit(
            dictionary,
            &words,
            std::num::NonZeroUsize::MAX,
        )
        .expect("definition cards");
        assert!(limited.iter().any(|card| card.word == "itku'ilybau"));
        assert!(
            limited
                .iter()
                .all(|card| card.word == "mi" || card.word == "itku'ilybau")
        );
        assert!(
            limited
                .iter()
                .filter(|card| card.word == "itku'ilybau")
                .all(|card| card.decomposition.is_empty())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exact_vote_exemption_uses_raw_query_and_word_mode() {
        let dictionary = jbotci_dictionary_data::english();
        for query in [
            "Abgida",
            "Abjadu",
            "Abniena",
            "Abniiena",
            "Abniienybau",
            "Abniienygu'e",
        ] {
            let result = search(
                dictionary,
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default().with_data(data! {
                    min_votes: Some(20),
                    decompose_lujvo: true,
                }),
            );
            assert!(result.cards.is_empty(), "{query}: {:?}", result.cards);
        }
        let components = search(
            dictionary,
            &[VlackuRequest::valsi("lengua'ykla")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: Some(1),
                decompose_lujvo: true,
            }),
        );
        assert_eq!(words(&components.cards), ["lengua'ykla", "lengua", "klama"]);

        let invalid_stress = search(
            dictionary,
            &[VlackuRequest::valsi("prulamdeÍ")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: Some(20),
                decompose_lujvo: true,
            }),
        );
        assert_eq!(
            words(&invalid_stress.cards),
            ["prulamdei", "purci", "lamji", "djedi"]
        );
        assert_eq!(
            invalid_stress.diagnostics,
            ["Invalid Lojban word: prulamdeÍ"]
        );
        let filtered_lujvo = search(
            dictionary,
            &[VlackuRequest::lujvo("prulamdeÍ")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: Some(20),
                decompose_lujvo: true,
            }),
        );
        assert_eq!(words(&filtered_lujvo.cards), ["purci", "lamji", "djedi"]);
        assert_eq!(
            filtered_lujvo.diagnostics,
            ["Invalid Lojban word: prulamdeÍ"]
        );
        let invalid_spelling = search(
            dictionary,
            &[VlackuRequest::valsi("ambigu'Í")],
            &VlackuSearchOptions::default().with_data(data! { min_votes: Some(20) }),
        );
        assert_eq!(words(&invalid_spelling.cards), ["ambigu'i"]);
        assert_eq!(
            invalid_spelling.diagnostics,
            ["Invalid Lojban word: ambigu'Í"]
        );
        let rejected_lujvo = search(
            dictionary,
            &[VlackuRequest::valsi("LOjbangirzu")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: Some(20),
                decompose_lujvo: true,
            }),
        );
        assert_eq!(
            words(&rejected_lujvo.cards),
            ["lojbangirzu", "logji", "bangu", "girzu"]
        );
        assert_eq!(
            rejected_lujvo.diagnostics,
            ["Invalid Lojban word: LOjbangirzu"]
        );
        let punctuation = search(
            dictionary,
            &[VlackuRequest::valsi("x·a")],
            &VlackuSearchOptions::default().with_data(data! { min_votes: Some(1) }),
        );
        assert!(punctuation.cards.iter().any(|card| card.word == "xa"));
        assert!(!punctuation.cards.iter().any(|card| card.word == "xa!"));
        assert_eq!(punctuation.diagnostics, ["Invalid Lojban word: x·a"]);
        let rejected_character = synthetic_dictionary(leak_slice(vec![
            synthetic_entry("klama", WordType::Gismu),
            DictionaryEntry {
                score: Score(0.0),
                ..synthetic_entry("klama!", WordType::Nalvla)
            },
        ]));
        let rejected = search(
            rejected_character,
            &[VlackuRequest::valsi("klamÁ")],
            &VlackuSearchOptions::default().with_data(data! { min_votes: Some(1) }),
        );
        assert_eq!(words(&rejected.cards), ["klama"]);
        assert_eq!(rejected.diagnostics, ["Invalid Lojban word: klamÁ"]);

        let paused_headword = search(
            dictionary,
            &[VlackuRequest::valsi("eiksyselrirnÍ")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: Some(20),
                decompose_lujvo: true,
            }),
        );
        assert_eq!(
            words(&paused_headword.cards),
            [".eiksyselrirni", "eikse", "se", "rirni"]
        );
        assert_eq!(
            paused_headword.diagnostics,
            ["Invalid Lojban word: eiksyselrirnÍ"]
        );
        let apostrophe_identity = search(
            dictionary,
            &[VlackuRequest::valsi("gaurki'Ú")],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: Some(20),
                decompose_lujvo: true,
            }),
        );
        assert_eq!(
            words(&apostrophe_identity.cards),
            ["gaurki'u", "gaurkihu", "gasnu", "krinu"]
        );
        assert_eq!(
            apostrophe_identity.diagnostics,
            ["Invalid Lojban word: gaurki'Ú"]
        );
        let glide_word = lex_single_word_shape("gaurkihu", &MorphologyOptions::default())
            .expect("glide word morphology")
            .expect("one word");
        let glide_identity = word_identity(&glide_word);
        assert!(glide_identity.phonemes.as_str().contains('ŭ'));
        assert!(!glide_identity.phonemes.as_str().contains('ú'));
        let query_word = lex_single_word_shape("lengua'ykla", &MorphologyOptions::default())
            .expect("lujvo morphology")
            .expect("one word");
        let decomposition = decompose_query(
            dictionary,
            "lengua'ykla",
            Some("lengua'ykla"),
            Some(&query_word),
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("clear cancellation")
        .expect("lujvo decomposition");
        let classification = classify_exact_word(
            "lengua'ykla",
            "lengua'ykla",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("clear cancellation")
        .expect("lujvo classification");
        let exemption = new!(ExactVoteExemption::KeyWord(word_identity(&query_word)));
        let (cards, _) = cards_with_optional_lujvo_sources(
            dictionary,
            "lengua'ykla",
            vec![new!(VlackuCandidate::Missing {
                card: unknown_card(classification, Some(&decomposition)),
            })],
            &VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: Some(20),
                decompose_lujvo: true,
            }),
            SourceAdmission::Always,
            Some(&exemption),
            None,
            None,
            Some("lengua'ykla"),
            Some(&decomposition),
        )
        .expect("clear cancellation");
        assert_eq!(words(&cards), ["lengua'ykla", "klama"]);

        for query in ["bAxmasi", "artokArpusu"] {
            let result = search(
                dictionary,
                &[VlackuRequest::valsi(query)],
                &VlackuSearchOptions::default().with_data(data! { min_votes: Some(20) }),
            );
            assert!(result.cards.is_empty(), "{query}: {:?}", result.cards);
        }
        let terminator = search(
            dictionary,
            &[VlackuRequest::valsi("fa'o")],
            &VlackuSearchOptions::default().with_data(data! { min_votes: Some(20) }),
        );
        assert_eq!(words(&terminator.cards), ["fa'o"]);
        assert!(terminator.diagnostics.is_empty());
        let terminator_tail = search(
            dictionary,
            &[VlackuRequest::valsi("klama fa'o mi")],
            &VlackuSearchOptions::default().with_data(data! { min_votes: Some(20) }),
        );
        assert_eq!(terminator_tail.outcome, VlackuOutcome::Invalid);
        assert!(terminator_tail.cards.is_empty());
        assert_eq!(
            terminator_tail.diagnostics,
            ["Invalid Lojban word: klama fa'o mi"]
        );

        for query in ["lojbangirzu", "mumymast", "bangrportuGAL", "me'oi"] {
            let result = search(
                dictionary,
                &[VlackuRequest::lujvo(query)],
                &VlackuSearchOptions::default().with_data(data! {
                    min_votes: Some(20),
                    decompose_lujvo: true,
                }),
            );
            assert!(
                result.cards.iter().all(|card| card.word != query),
                "{query}: {:?}",
                result.cards
            );
        }
        let lujvo_components = search(
            dictionary,
            &[VlackuRequest::lujvo("lojbangirzu")],
            &VlackuSearchOptions::default().with_data(data! {
                min_votes: Some(20),
                decompose_lujvo: true,
            }),
        );
        assert_eq!(words(&lujvo_components.cards), ["logji", "bangu", "girzu"]);
        let non_morphological = search(
            dictionary,
            &[VlackuRequest::valsi("fa'onai")],
            &VlackuSearchOptions::default().with_data(data! { min_votes: Some(i32::MAX) }),
        );
        assert!(non_morphological.cards.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_lookup_builds_one_recognition_cache_for_the_query() {
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}klama", "ku'arky".repeat(570));
        let spelling = query.chars().collect::<Vec<_>>();
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(
                dictionary,
                &[VlackuRequest::lujvo(&query)],
                &VlackuSearchOptions::default(),
            )
        });
        assert_eq!(output.outcome, VlackuOutcome::ValidMissing);
        assert!(
            !output.cards.is_empty(),
            "the long lujvo decomposes into source cards"
        );
        assert_eq!(
            owners.iter().filter(|owner| *owner == &spelling).count(),
            1,
            "one request parses the query once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_decompose_builds_one_recognition_cache_for_the_query() {
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}klama", "ku'arky".repeat(570));
        let spelling = query.chars().collect::<Vec<_>>();
        let options = VlackuSearchOptions::default().with_data(data! {
            min_votes: None,
            decompose_lujvo: true,
        });
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(dictionary, &[VlackuRequest::valsi(&query)], &options)
        });
        assert_eq!(output.outcome, VlackuOutcome::ValidMissing);
        assert!(
            !output.cards.is_empty(),
            "the long lujvo decomposes into source cards"
        );
        assert_eq!(
            owners.iter().filter(|owner| *owner == &spelling).count(),
            1,
            "one request parses the query once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn case_b_exemption_builds_one_recognition_cache_for_the_key() {
        let dictionary = jbotci_dictionary_data::english();
        let query = "klÁmÁ";
        let normalized = "klama".chars().collect::<Vec<_>>();
        let options = VlackuSearchOptions::default().with_data(data! {
            min_votes: Some(10),
            decompose_lujvo: true,
        });
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(dictionary, &[VlackuRequest::valsi(query)], &options)
        });
        assert!(
            !output.cards.is_empty(),
            "the stressed query finds its key word"
        );
        // Under expensive contracts the card invariant re-parses every known
        // headword once as its cross-check, so the key text builds one more
        // cache there than in a plain build. A real second production parse
        // would show a third owner instead.
        let expected = if cfg!(feature = "expensive_contracts") {
            2
        } else {
            1
        };
        assert_eq!(
            owners.iter().filter(|owner| *owner == &normalized).count(),
            expected,
            "one request parses the key once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_known_lookup_builds_one_recognition_cache_for_the_key() {
        // A stressed known word misses the warm cache: the plan cannot read
        // stressed tables for the unstressed key. The atomic word still needs
        // no second pass of its own, so only the key text and the headword
        // build a cache each.
        let dictionary = jbotci_dictionary_data::english();
        let normalized = "klama".chars().collect::<Vec<_>>();
        let options = VlackuSearchOptions::default().with_data(data! {
            min_votes: None,
            decompose_lujvo: true,
        });
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(dictionary, &[VlackuRequest::valsi("kláma")], &options)
        });
        assert!(
            !output.cards.is_empty(),
            "the stressed query finds its key word"
        );
        // Under expensive contracts the card invariant re-parses every known
        // headword once as its cross-check, so the key text builds one more
        // cache there than in a plain build. A real second production parse
        // would show a third owner instead.
        let expected = if cfg!(feature = "expensive_contracts") {
            2
        } else {
            1
        };
        assert_eq!(
            owners.iter().filter(|owner| *owner == &normalized).count(),
            expected,
            "the key text parses once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn multiword_lookup_builds_one_recognition_cache_per_region() {
        // No single cache ever covers a multi-word query: each word reads
        // through its own region. The lex pass hands every region over, so
        // the coverage pass reuses each one instead of recognizing any word
        // twice.
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}klama bajra", "ku'arky".repeat(200));
        let first = format!("{}klama", "ku'arky".repeat(200))
            .chars()
            .collect::<Vec<_>>();
        let second = "bajra".chars().collect::<Vec<_>>();
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(
                dictionary,
                &[VlackuRequest::lujvo(&query)],
                &VlackuSearchOptions::default(),
            )
        });
        assert_eq!(output.outcome, VlackuOutcome::ValidMissing);
        assert!(output.cards.is_empty());
        assert_eq!(owners.len(), 2, "each word region parses once");
        assert_eq!(
            owners.iter().filter(|owner| *owner == &first).count(),
            1,
            "the first word parses once"
        );
        assert_eq!(
            owners.iter().filter(|owner| *owner == &second).count(),
            1,
            "the second word parses once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn modifier_reduced_lookup_builds_one_recognition_cache_for_the_part() {
        let dictionary = jbotci_dictionary_data::english();
        let query = "klabajra fa'o";
        let part = "klabajra".chars().collect::<Vec<_>>();
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(
                dictionary,
                &[VlackuRequest::lujvo(query)],
                &VlackuSearchOptions::default(),
            )
        });
        assert_eq!(output.outcome, VlackuOutcome::ValidMissing);
        assert_eq!(
            owners.iter().filter(|owner| *owner == &part).count(),
            1,
            "one request parses the surviving word once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_matches_unfiltered_lookup() {
        // The web UI replaced its second unfiltered lookup with this flag,
        // so the flag must answer what that lookup answered.
        let dictionary = jbotci_dictionary_data::english();
        let queries = [
            VlackuRequest::valsi("klama"),
            VlackuRequest::valsi("lojban"),
            VlackuRequest::valsi("kla*"),
            VlackuRequest::rafsi("kla"),
            VlackuRequest::sound("klama"),
            VlackuRequest::lujvo("lojbangirzu"),
            VlackuRequest::valsi("xyzzy"),
        ];
        for min_votes in [None, Some(1), Some(20), Some(i32::MAX)] {
            let filtered_options = VlackuSearchOptions::default().with_data(data! {
                count: usize::MAX,
                min_votes: min_votes,
            });
            let unfiltered_options = VlackuSearchOptions::default().with_data(data! {
                count: 1,
            });
            for request in &queries {
                let filtered = search(dictionary, std::slice::from_ref(request), &filtered_options);
                let unfiltered = search(
                    dictionary,
                    std::slice::from_ref(request),
                    &unfiltered_options,
                );
                let expected = filtered.cards.is_empty()
                    && filtered.outcome != VlackuOutcome::Invalid
                    && min_votes.is_some()
                    && !unfiltered.cards.is_empty();
                assert_eq!(
                    filtered.vote_filter_hid_results, expected,
                    "{request:?} with min_votes {min_votes:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_lookup_builds_one_recognition_cache_for_the_query() {
        let dictionary = jbotci_dictionary_data::english();
        let query = "xyzzy";
        let spelling = query.chars().collect::<Vec<_>>();
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(
                dictionary,
                &[VlackuRequest::lujvo(query)],
                &VlackuSearchOptions::default(),
            )
        });
        assert_eq!(output.outcome, VlackuOutcome::Invalid);
        assert_eq!(
            owners.iter().filter(|owner| *owner == &spelling).count(),
            1,
            "one request parses the query once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn curly_apostrophe_lujvo_lookup_builds_one_recognition_cache_for_the_query() {
        // A curly apostrophe is a multi-byte character, so the word region
        // spans fewer characters than bytes. The handoff keys regions by
        // byte span; character indices would miss the cache and parse the
        // query again. Normalization maps the curly apostrophe to ASCII
        // `'`, so both passes own the same normalized spelling.
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}klama", "ku\u{2019}arky".repeat(570));
        let spelling = query.replace('\u{2019}', "'").chars().collect::<Vec<_>>();
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(
                dictionary,
                &[VlackuRequest::lujvo(&query)],
                &VlackuSearchOptions::default(),
            )
        });
        assert_eq!(output.outcome, VlackuOutcome::ValidMissing);
        assert!(
            !output.cards.is_empty(),
            "the long lujvo decomposes into source cards"
        );
        assert_eq!(
            owners.iter().filter(|owner| *owner == &spelling).count(),
            1,
            "one request parses the query once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn non_ascii_prefix_lookup_builds_one_recognition_cache_for_the_part() {
        // The `mí` prefix is multi-byte, so the surviving word starts at a
        // byte offset past its character index. The handoff keys regions by
        // byte span; character indices would miss the cache and parse the
        // surviving word again.
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("m\u{00ed} si {}klama", "ku'arky".repeat(570));
        let part = format!("{}klama", "ku'arky".repeat(570))
            .chars()
            .collect::<Vec<_>>();
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(
                dictionary,
                &[VlackuRequest::lujvo(&query)],
                &VlackuSearchOptions::default(),
            )
        });
        assert_eq!(output.outcome, VlackuOutcome::ValidMissing);
        assert_eq!(
            owners.iter().filter(|owner| *owner == &part).count(),
            1,
            "one request parses the surviving word once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_lookup_parses_each_headword_once() {
        // The issue's request builds one candidate per segment occurrence,
        // but deduplication runs before any read, so the shared headword
        // parses once instead of once per occurrence.
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}klama", "ku'arky".repeat(570));
        let spelling = "ku'arka".chars().collect::<Vec<_>>();
        let (output, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
            search(
                dictionary,
                &[VlackuRequest::lujvo(&query)],
                &VlackuSearchOptions::default(),
            )
        });
        assert_eq!(output.outcome, VlackuOutcome::ValidMissing);
        // Under expensive contracts the card invariant re-parses every known
        // headword once as its cross-check, so the headword builds one more
        // cache there than in a plain build. A real second production parse
        // would show a third owner instead.
        let expected = if cfg!(feature = "expensive_contracts") {
            2
        } else {
            1
        };
        assert_eq!(
            owners.iter().filter(|owner| *owner == &spelling).count(),
            expected,
            "one request parses each headword once"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_ignores_a_hidden_request_when_another_request_fills_the_page() {
        // One hidden request must not mark a combined page that another
        // request filled: the flag answers for the page the caller reads.
        let dictionary = jbotci_dictionary_data::english();
        let high = VlackuSearchOptions::default()
            .with_data(data! { min_votes: Some(i32::MAX), decompose_lujvo: true });
        let hidden = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::valsi("lojban*")),
            &high,
        );
        assert!(hidden.cards.is_empty(), "votes hide every match");
        assert!(
            hidden.vote_filter_hid_results,
            "the single hidden request reports the filter"
        );
        let filled = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::valsi("lojbangirzu")),
            &high,
        );
        assert!(
            !filled.cards.is_empty(),
            "the exemption keeps the exact word"
        );
        let mixed = search(
            dictionary,
            &[
                VlackuRequest::valsi("lojban*"),
                VlackuRequest::valsi("lojbangirzu"),
            ],
            &high,
        );
        assert!(
            !mixed.cards.is_empty(),
            "the second request fills the combined page"
        );
        assert!(
            !mixed.vote_filter_hid_results,
            "a filled page reports no hidden results"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_sound_request_in_batch_reports_the_combined_page() {
        // Sound requests ride the same batch combiner: one hidden sound
        // request must not mark a combined page that another request
        // filled.
        let dictionary = jbotci_dictionary_data::english();
        let high = VlackuSearchOptions::default()
            .with_data(data! { min_votes: Some(i32::MAX), decompose_lujvo: true });
        let hidden_sound = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::sound("klama")),
            &high,
        );
        assert!(hidden_sound.cards.is_empty(), "votes hide every match");
        assert!(
            hidden_sound.vote_filter_hid_results,
            "the single hidden sound request reports the filter"
        );
        let filled = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::valsi("lojbangirzu")),
            &high,
        );
        assert!(
            !filled.cards.is_empty(),
            "the exemption keeps the exact word"
        );
        let mixed = search(
            dictionary,
            &[
                VlackuRequest::sound("klama"),
                VlackuRequest::valsi("lojban*"),
                VlackuRequest::valsi("lojbangirzu"),
            ],
            &high,
        );
        assert!(
            !mixed.cards.is_empty(),
            "the last request fills the combined page"
        );
        assert!(
            !mixed.vote_filter_hid_results,
            "a filled page reports no hidden results"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_counts_the_window_not_any_match() {
        // The flag answers whether the same window without `min_votes`
        // would hold a card. The oracle is a real second lookup with the
        // filter off, the same check the web UI used to run. The pattern
        // query reaches `cards_for_matching_entries_with_builder`; the
        // plain rafsi query reaches `cards_for_candidates`.
        let dictionary = jbotci_dictionary_data::english();
        let requests = [VlackuRequest::valsi("lojban*"), VlackuRequest::rafsi("kla")];
        // Collect every disagreement so one run pins both builders.
        let mut mismatches: Vec<(String, Vec<usize>)> = Vec::new();
        for request in &requests {
            let plain_unfiltered = search(
                dictionary,
                std::slice::from_ref(request),
                &VlackuSearchOptions::default().with_data(data! {
                    decompose_lujvo: true,
                }),
            );
            assert!(
                !plain_unfiltered.cards.is_empty(),
                "{request:?}: the unfiltered first page is non-empty"
            );
            // Collect every disagreement so one run pins both builders:
            // the loop must not stop at the first failing skip.
            let mut bad_skips = Vec::new();
            for skip in [0, 1, 4, 5, 100] {
                let filtered = search(
                    dictionary,
                    std::slice::from_ref(request),
                    &VlackuSearchOptions::default().with_data(data! {
                        min_votes: Some(i32::MAX),
                        decompose_lujvo: true,
                        skip: skip,
                    }),
                );
                let unfiltered = search(
                    dictionary,
                    std::slice::from_ref(request),
                    &VlackuSearchOptions::default().with_data(data! {
                        decompose_lujvo: true,
                        skip: skip,
                    }),
                );
                assert!(
                    filtered.cards.is_empty(),
                    "{request:?} skip {skip}: votes hide every match"
                );
                if filtered.vote_filter_hid_results != !unfiltered.cards.is_empty() {
                    bad_skips.push(skip);
                }
            }
            if !bad_skips.is_empty() {
                mismatches.push((format!("{request:?}"), bad_skips));
            }
        }
        assert!(
            mismatches.is_empty(),
            "the flag disagrees with the oracle at {mismatches:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_finds_candidates_behind_a_skip() {
        let dictionary = jbotci_dictionary_data::english();
        // `lojbangirzu` is a stored lujvo with three stored sources, so the
        // candidates are four known cards and no vote-exempt missing card:
        // every one of them hides under `i32::MAX`. A missing lujvo cannot
        // serve here because its missing card carries no votes and the vote
        // filter keeps voteless cards by design.
        let mut true_skips = Vec::new();
        for skip in [0, 1, 2, 3, 4] {
            let filtered = search(
                dictionary,
                std::slice::from_ref(&VlackuRequest::lujvo("lojbangirzu")),
                &VlackuSearchOptions::default().with_data(data! {
                    min_votes: Some(i32::MAX),
                    decompose_lujvo: true,
                    skip: skip,
                }),
            );
            let unfiltered = search(
                dictionary,
                std::slice::from_ref(&VlackuRequest::lujvo("lojbangirzu")),
                &VlackuSearchOptions::default().with_data(data! {
                    decompose_lujvo: true,
                    skip: skip,
                }),
            );
            assert!(
                filtered.cards.is_empty(),
                "skip {skip}: votes hide every match"
            );
            if filtered.vote_filter_hid_results {
                true_skips.push(skip);
            }
            assert_eq!(
                filtered.vote_filter_hid_results,
                !unfiltered.cards.is_empty(),
                "skip {skip}: the flag answers for the unfiltered window"
            );
        }
        assert_eq!(
            true_skips,
            [0, 1, 2, 3],
            "the flag stays true behind every skip with hidden candidates"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_ignores_a_hidden_request_when_the_page_is_not_full() {
        // A batch whose combined page holds cards but fewer than `count`
        // still reports no hidden results: the flag answers for the combined
        // page the caller reads, and that page is not empty.
        let dictionary = jbotci_dictionary_data::english();
        let high = VlackuSearchOptions::default()
            .with_data(data! { min_votes: Some(i32::MAX), decompose_lujvo: true });
        let hidden = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::sound("klama")),
            &high,
        );
        assert!(hidden.cards.is_empty(), "votes hide every match");
        assert!(
            hidden.vote_filter_hid_results,
            "the single hidden request reports the filter"
        );
        let partial = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::valsi("klama")),
            &high,
        );
        assert_eq!(
            partial.cards.len(),
            1,
            "the exact word is vote-exempt and fills one slot"
        );
        let mixed = search(
            dictionary,
            &[VlackuRequest::sound("klama"), VlackuRequest::valsi("klama")],
            &high,
        );
        assert_eq!(
            mixed.cards.len(),
            1,
            "the combined page holds one card, fewer than `count`"
        );
        assert!(
            !mixed.vote_filter_hid_results,
            "a non-empty page reports no hidden results"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_stays_true_when_every_request_hides() {
        // A batch that ends with an empty page keeps the flag when every
        // request hid its matches behind the vote filter.
        let dictionary = jbotci_dictionary_data::english();
        let high = VlackuSearchOptions::default()
            .with_data(data! { min_votes: Some(i32::MAX), decompose_lujvo: true });
        for request in [
            VlackuRequest::valsi("lojban*"),
            VlackuRequest::valsi("/^bajra$/"),
        ] {
            let single = search(dictionary, std::slice::from_ref(&request), &high);
            assert!(
                single.cards.is_empty(),
                "{request:?}: votes hide every match"
            );
            assert!(
                single.vote_filter_hid_results,
                "{request:?}: the single hidden request reports the filter"
            );
        }
        let batch = search(
            dictionary,
            &[
                VlackuRequest::valsi("lojban*"),
                VlackuRequest::valsi("/^bajra$/"),
            ],
            &high,
        );
        assert!(batch.cards.is_empty(), "both requests hid every match");
        assert!(
            batch.vote_filter_hid_results,
            "an empty combined page reports the filter"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_batch_with_invalid_request_reports_the_filter() {
        // `xyzzy` is not a word, so its request is invalid and holds no
        // cards. Next to a hidden `lojban*` request the combined page is
        // empty either way, and the vote filter hid the other request's
        // matches. Request order must not matter.
        let dictionary = jbotci_dictionary_data::english();
        let high = VlackuSearchOptions::default()
            .with_data(data! { min_votes: Some(i32::MAX), decompose_lujvo: true });
        let invalid = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::valsi("xyzzy")),
            &high,
        );
        assert_eq!(
            invalid.outcome,
            VlackuOutcome::Invalid,
            "xyzzy is not a word"
        );
        assert!(
            invalid.cards.is_empty(),
            "the invalid request holds no cards"
        );
        let hidden = search(
            dictionary,
            std::slice::from_ref(&VlackuRequest::valsi("lojban*")),
            &high,
        );
        assert!(hidden.cards.is_empty(), "votes hide every match");
        assert!(
            hidden.vote_filter_hid_results,
            "the single hidden request reports the filter"
        );
        for requests in [
            [
                VlackuRequest::valsi("lojban*"),
                VlackuRequest::valsi("xyzzy"),
            ],
            [
                VlackuRequest::valsi("xyzzy"),
                VlackuRequest::valsi("lojban*"),
            ],
        ] {
            let batch = search(dictionary, &requests, &high);
            assert!(
                batch.cards.is_empty(),
                "{requests:?}: the combined page is empty"
            );
            assert!(
                batch.vote_filter_hid_results,
                "{requests:?}: an empty combined page reports the filter"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vote_filter_flag_counts_the_sound_window_not_any_match() {
        // The sound ranking counts survivors the same way. The oracle is a
        // real second lookup with the filter off, the same check the web UI
        // used to run.
        let dictionary = jbotci_dictionary_data::english();
        for skip in [0, 1, 100, 100_000] {
            let filtered = search(
                dictionary,
                std::slice::from_ref(&VlackuRequest::sound("klama")),
                &VlackuSearchOptions::default().with_data(data! {
                    min_votes: Some(i32::MAX),
                    skip: skip,
                }),
            );
            let unfiltered = search(
                dictionary,
                std::slice::from_ref(&VlackuRequest::sound("klama")),
                &VlackuSearchOptions::default().with_data(data! { skip: skip }),
            );
            assert_eq!(
                filtered.vote_filter_hid_results,
                filtered.cards.is_empty() && !unfiltered.cards.is_empty(),
                "skip {skip}: the flag answers for the unfiltered window"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_exact_word_vote_exemption_is_scoped_to_the_word_and_lujvo_sources() {
        let dictionary = jbotci_dictionary_data::english();
        let high = VlackuSearchOptions::default()
            .with_data(data! { min_votes: Some(i32::MAX), decompose_lujvo: true });
        for word in ["lojbangirzu", "ci'artai", "jenjigu'ydi'e"] {
            let request = VlackuRequest::valsi(word);
            let expected = search(
                dictionary,
                std::slice::from_ref(&request),
                &VlackuSearchOptions::default().with_data(data! { decompose_lujvo: true }),
            );
            let actual = search(dictionary, &[request], &high);
            assert_eq!(actual.cards, expected.cards, "{word}");
        }
        for query in ["/^lojbangirzu$/", "lojban*", "klama bajra"] {
            assert!(
                search(dictionary, &[VlackuRequest::valsi(query)], &high)
                    .cards
                    .is_empty(),
                "{query}"
            );
        }
        let name = search(dictionary, &[VlackuRequest::valsi("mumymast")], &high);
        assert_eq!(words(&name.cards), vec!["mumymast"]);
        let mixed = search(
            dictionary,
            &[
                VlackuRequest::valsi("klama"),
                VlackuRequest::rafsi("kla"),
                VlackuRequest::valsi("/^bajra$/"),
            ],
            &high,
        );
        assert_eq!(words(&mixed.cards), vec!["klama"]);
        let gismu_only = high.with_data(data! { word_types: vec![WordTypeFilter::Gismu] });
        assert!(
            search(
                dictionary,
                &[VlackuRequest::valsi("lojbangirzu")],
                &gismu_only
            )
            .cards
            .is_empty()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_vote_filter_keeps_cards_without_votes() {
        let classification = classify_exact_word(
            "brodax",
            "brodax",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the test token stays clear")
        .expect("valid missing word");
        let card = unknown_card(classification, None);
        let options = VlackuSearchOptions::default().with_data(data! { min_votes: Some(i32::MAX) });
        assert!(card.votes.is_none());
        assert!(passes_filters(&card, &options, false));
        let output = search(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::lujvo("klabajra")],
            &options,
        );
        assert!(
            output
                .cards
                .iter()
                .any(|card| !card.known && card.votes.is_none())
        );
    }

    /// Copies of `zbasu` before the closing `y` in the lujvo test.
    ///
    /// 400 copies plus `y` are 2,001 letters. Each letter is one word end.
    /// The cmevla scan visits only the end of the run (claims A0 and A1 of
    /// #1253), so the query visits few boundaries.
    const SLOW_ZBASU_COPIES: usize = 400;
    /// Copies of `zbasu` before the closing `y` in the sound-mode test.
    ///
    /// 700 copies plus `y` are 3,501 letters, as in the lujvo test.
    const SLOW_SOUND_ZBASU_COPIES: usize = 700;
    /// Copies of `a` inside brackets in the bracketed sound test.
    ///
    /// One `a` is one IPA phone. The English sound index has 31,384 entries.
    /// The loop polls once per entry and counts a table when the entry is
    /// scored. The entry filter does not read the query length, so one `a`
    /// scores the same entries as a long query. A missing poll scores more
    /// entries than the stage test expects. One phone still writes cells,
    /// so the cell count stays above zero.
    const SLOW_BRACKETED_A_COPIES: usize = 1;
    /// Copies of `zbasu` before the closing `y` in the vote-filter test.
    ///
    /// 900 copies plus `y` are 4,501 letters, as in the lujvo test.
    const SLOW_VALSI_ZBASU_COPIES: usize = 900;

    #[requires(true)]
    #[ensures(ret.cancellation == *token)]
    fn options_with(token: &CancellationToken) -> VlackuSearchOptions {
        VlackuSearchOptions::default().with_data(data! {
            cancellation: token.clone(),
            decompose_lujvo: true,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_late_trip_stops_morphology_of_a_missing_lujvo() {
        let dictionary = jbotci_dictionary_data::english();
        assert_exit_check(
            |token| {
                super::run_vlacku_requests(
                    dictionary,
                    &[VlackuRequest::lujvo("brodax")],
                    &options_with(token),
                )
            },
            |error| matches!(error, jbotci_interrupt::Interrupted),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_mid_loop_trip_stops_a_long_lujvo_query() {
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}y", "zbasu".repeat(SLOW_ZBASU_COPIES));
        let run = |token: &CancellationToken| {
            super::run_vlacku_requests(
                dictionary,
                &[VlackuRequest::lujvo(query.as_str())],
                &options_with(token),
            )
        };
        let token = trip_after_the_first_cmevla_boundary_visit(|token| {
            let _ = run(token);
        });
        // A lost token lets the query finish, so the result is not an
        // interrupt. A query that visits a second boundary panics first.
        let (result, visits) = with_cmevla_boundary_budget(1, || run(&token));
        assert_eq!(
            visits, 1,
            "the trip must land after the first boundary visit"
        );
        assert!(
            matches!(result, Err(jbotci_interrupt::Interrupted)),
            "the early trip must be an interrupt, not a missing-word card"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_mid_loop_trip_stops_a_long_valsi_vote_filter() {
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}y", "zbasu".repeat(SLOW_VALSI_ZBASU_COPIES));
        let run = |token: &CancellationToken| {
            let options = VlackuSearchOptions::default().with_data(data! {
                cancellation: token.clone(),
                min_votes: Some(1),
            });
            super::run_vlacku_requests(
                dictionary,
                &[VlackuRequest::valsi(query.as_str())],
                &options,
            )
        };
        let token = trip_after_the_first_cmevla_boundary_visit(|token| {
            let _ = run(token);
        });
        // A lost token lets the query finish, so the result is not an
        // interrupt. A query that visits a second boundary panics first.
        let (result, visits) = with_cmevla_boundary_budget(1, || run(&token));
        assert_eq!(
            visits, 1,
            "the trip must land after the first boundary visit"
        );
        assert!(
            matches!(result, Err(jbotci_interrupt::Interrupted)),
            "the early trip must be an interrupt, not a missing-word card"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_mid_loop_trip_stops_a_long_sound_query() {
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("{}y", "zbasu".repeat(SLOW_SOUND_ZBASU_COPIES));
        let run = |token: &CancellationToken| {
            let options = VlackuSearchOptions::default().with_data(data! {
                cancellation: token.clone(),
            });
            super::run_vlacku_requests(
                dictionary,
                &[VlackuRequest::sound(query.as_str())],
                &options,
            )
        };
        let token = trip_after_the_first_cmevla_boundary_visit(|token| {
            let _ = run(token);
        });
        // A lost token lets the query finish, so the result is not an
        // interrupt. A query that visits a second boundary panics first.
        let (result, visits) = with_cmevla_boundary_budget(1, || run(&token));
        assert_eq!(
            visits, 1,
            "the trip must land after the first boundary visit"
        );
        assert!(
            matches!(result, Err(jbotci_interrupt::Interrupted)),
            "the early trip must be an interrupt, not an invalid-query card"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_late_trip_stops_sound_query_preparation() {
        let dictionary = jbotci_dictionary_data::english();
        assert_exit_check(
            |token| {
                super::run_vlacku_requests(
                    dictionary,
                    &[VlackuRequest::sound("klama")],
                    &options_with(token),
                )
            },
            |error| matches!(error, jbotci_interrupt::Interrupted),
        );
    }

    /// Cancellation inside sound query preparation, through the search entry.
    ///
    /// A bracketed query skips the Lojban scan, so the first long loop is
    /// preparation: one flag load per phone row. The stage observer cancels
    /// the real source inside `phonetic.prepare` (at row 0's poll and after
    /// row 0's clear poll). If the search layer passed a fresh flag to
    /// preparation, preparation would finish and ranking would start a
    /// similarity table. No table starts here, so the stop is in
    /// preparation, not in ranking.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_sound_query_preparation() {
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("[{}]", "a".repeat(200));
        // Preparation's productive stage is phonetic preparation,
        // reached through the search root.
        let stage = jbotci_interrupt::CancellationStage::new("phonetic.prepare");
        for after_first_clear in [false, true] {
            let _ = super::take_sound_rank_tables();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result = super::run_vlacku_requests(
                dictionary,
                &[VlackuRequest::sound(query.as_str())],
                &options_with(&token),
            );
            let tables = super::take_sound_rank_tables();
            assert!(observer.trigger_fired(), "the prepare trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "prepare work must see the root flag"
            );
            assert_eq!(tables, 0, "ranking must not start before preparation stops");
            assert!(
                matches!(result, Err(jbotci_interrupt::Interrupted)),
                "the stage trip must be an interrupt, not a finished search"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_a_bracketed_sound_query() {
        let dictionary = jbotci_dictionary_data::english();
        let query = format!("[{}]", "a".repeat(SLOW_BRACKETED_A_COPIES));
        let stage = jbotci_interrupt::CancellationStage::new("search.rank");
        for after_first_clear in [false, true] {
            let _ = super::take_sound_rank_tables();
            let _ = jbotci_phonetic::take_aline_work();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            // Through the public entry point, so the `cards_for_sound` handoff
            // to ranking is the one under test, not only ranking itself.
            let result = super::run_vlacku_requests(
                dictionary,
                &[VlackuRequest::sound(query.as_str())],
                &options_with(&token),
            );
            let tables = super::take_sound_rank_tables();
            let (cells, expected_cells, calls) = jbotci_phonetic::take_aline_work();
            assert!(observer.trigger_fired(), "the rank trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "rank work must see the root flag"
            );
            if after_first_clear {
                assert_eq!(
                    tables, 1,
                    "after-first-clear scores the first entry and stops at the second"
                );
                assert!(cells > 0, "the first entry must write its similarity table");
            } else {
                assert_eq!(
                    tables, 0,
                    "at-first-work stops before the first entry is scored"
                );
            }
            assert_eq!(
                calls, tables as u64,
                "each scored entry fills one similarity table"
            );
            assert_eq!(
                cells, expected_cells,
                "the tables wrote {cells} cells; the shape predicts {expected_cells}"
            );
            assert!(
                matches!(result, Err(jbotci_interrupt::Interrupted)),
                "the stage trip must be an interrupt, not an invalid-query card"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn reset_vlacku_stage_counters() {
        let _ = super::take_sound_rank_tables();
        let _ = super::take_pattern_entries_tested();
        let _ = super::take_glob_normalize_chunks();
        let _ = super::take_glob_row_chunks();
        let _ = super::take_glob_dp_chunks();
        let _ = super::take_regex_match_chunks();
        let _ = super::take_segmented_lookups();
        let _ = super::take_candidates_tested();
        let _ = super::take_cards_built();
        let _ = super::take_cards_finished();
        let _ = super::take_sound_unfiltered_scored();
        let _ = super::take_output_items_converted();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_glob_normalization() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.glob-normalize");
        // Sub-operation 1 (`glob_pattern_parts_cancellable`): > 512 raw input
        // characters so both trigger modes trip inside wildcard/literal
        // tokenization before `normalize_lookup_pattern_cancellable` starts.
        let tokenization_queries = [
            ("repeated words", format!("{}*", "klama ".repeat(150))),
            (
                "ignored zbalermorna suffix",
                format!("a{}*", "\u{ed8c}".repeat(1024)),
            ),
        ];

        for (label, query) in &tokenization_queries {
            let request = [VlackuRequest::valsi(query.as_str())];
            reset_vlacku_stage_counters();
            let clear =
                super::run_vlacku_requests(dictionary, &request, &VlackuSearchOptions::default())
                    .expect("clear glob normalization completes");
            assert!(
                matches!(
                    clear.outcome,
                    VlackuOutcome::Found | VlackuOutcome::ValidMissing
                ),
                "{label}"
            );
            assert!(super::take_glob_normalize_chunks() >= 3, "{label}");

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let result =
                    super::run_vlacku_requests(dictionary, &request, &options_with(&token));
                let chunks = super::take_glob_normalize_chunks();
                let entries = super::take_pattern_entries_tested();
                assert!(
                    observer.trigger_fired(),
                    "{label}: glob-normalize trigger must fire"
                );
                assert!(
                    observer.work_saw(stage, &token),
                    "{label}: glob-normalize work must see the root flag"
                );
                assert_eq!(
                    entries, 0,
                    "{label}: dictionary scan must not start before glob normalization finishes"
                );
                if after_first_clear {
                    assert_eq!(
                        chunks, 1,
                        "{label}: after-first-clear completes one chunk and stops"
                    );
                } else {
                    assert_eq!(
                        chunks, 0,
                        "{label}: at-first-work stops before completing the first chunk"
                    );
                }
                assert!(
                    matches!(result, Err(jbotci_interrupt::Interrupted)),
                    "{label}"
                );
            }
        }

        // Sub-operation 2 (`normalize_lookup_pattern_cancellable`): 202 < 256
        // raw characters finish `glob_pattern_parts_cancellable` with zero
        // polls, then trip inside canonical lookup normalization before token
        // emission or dictionary scanning starts.
        {
            let mark_query = format!("a{}*", "\u{0301}".repeat(200));
            let request = [VlackuRequest::valsi(mark_query.as_str())];
            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let result =
                    super::run_vlacku_requests(dictionary, &request, &options_with(&token));
                assert!(
                    observer.trigger_fired(),
                    "lookup-normalization sub-op trigger must fire"
                );
                assert!(
                    observer.work_saw(stage, &token),
                    "lookup-normalization sub-op work must see the root flag"
                );
                assert_eq!(
                    super::take_glob_normalize_chunks(),
                    0,
                    "must finish tokenization (< 256 chars) and stop inside normalize_lookup_pattern_cancellable before token emission"
                );
                assert_eq!(super::take_pattern_entries_tested(), 0);
                assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
            }
        }

        // Sub-operation 3 (`tokens` emission loop): 241 < 256 raw characters
        // (`a` + 120 `?*` pairs) finish both `glob_pattern_parts_cancellable`
        // (`work = 241`) and `normalize_lookup_pattern_cancellable` (241 parts,
        // 1 literal char) with zero polls, then trip on the first poll inside
        // the `for part in &keyed` token-conversion loop.
        {
            let emit_query = format!("a{}", "?*".repeat(120));
            let request = [VlackuRequest::valsi(emit_query.as_str())];
            reset_vlacku_stage_counters();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            observer.arm_at_first_work(&source, stage);
            let result = super::run_vlacku_requests(dictionary, &request, &options_with(&token));
            assert!(
                observer.trigger_fired(),
                "token-emission sub-op trigger must fire"
            );
            assert!(
                observer.work_saw(stage, &token),
                "token-emission sub-op work must see the root flag"
            );
            assert_eq!(super::take_glob_normalize_chunks(), 0);
            assert_eq!(super::take_pattern_entries_tested(), 0);
            assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_valsi_pattern_zero_match_filter_skip_and_regex() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.valsi-pattern");
        let cases = [
            (
                "zero-match glob",
                VlackuRequest::valsi("zzzzzzzz*"),
                VlackuSearchOptions::default(),
                0usize,
            ),
            (
                "broad * with skip and filters",
                VlackuRequest::valsi("*"),
                VlackuSearchOptions::default().with_data(data! {
                    skip: 250,
                    count: 5,
                    word_types: vec![WordTypeFilter::Lujvo],
                    min_votes: Some(2),
                    decompose_lujvo: true,
                }),
                5usize,
            ),
            (
                "zero-match slash regex",
                VlackuRequest::valsi("/^zzzzzzzz/"),
                VlackuSearchOptions::default(),
                0usize,
            ),
            (
                "filtered skipped slash regex",
                VlackuRequest::valsi("/^kl/"),
                VlackuSearchOptions::default().with_data(data! {
                    skip: 25,
                    count: 5,
                    word_types: vec![WordTypeFilter::Brivla],
                    min_votes: Some(1),
                }),
                5usize,
            ),
        ];

        for (label, request, base_options, expected_cards) in &cases {
            reset_vlacku_stage_counters();
            let clear =
                super::run_vlacku_requests(dictionary, std::slice::from_ref(request), base_options)
                    .expect("clear valsi pattern search completes");
            assert_eq!(clear.cards.len(), *expected_cards, "{label}");
            assert!(super::take_pattern_entries_tested() > 25, "{label}");

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let options = base_options.clone().with_data(data! {
                    cancellation: token.clone(),
                });
                let result =
                    super::run_vlacku_requests(dictionary, std::slice::from_ref(request), &options);
                let entries = super::take_pattern_entries_tested();
                let cards = super::take_cards_built();
                assert!(observer.trigger_fired(), "{label}: trigger must fire");
                assert!(
                    observer.work_saw(stage, &token),
                    "{label}: valsi-pattern work must see the root flag"
                );
                assert_eq!(cards, 0, "{label}: card building must not start");
                if after_first_clear {
                    assert_eq!(
                        entries, 1,
                        "{label}: after-first-clear tests entry 0 and stops at entry 1"
                    );
                } else {
                    assert_eq!(
                        entries, 0,
                        "{label}: at-first-work stops before entry 0 is matched"
                    );
                }
                assert!(
                    matches!(result, Err(jbotci_interrupt::Interrupted)),
                    "{label}"
                );
            }
        }

        for query in ["zzzzzzzz*", "/^zzzzzzzz/"] {
            assert_exit_check(
                |token| {
                    super::run_vlacku_requests(
                        dictionary,
                        &[VlackuRequest::valsi(query)],
                        &options_with(token),
                    )
                },
                |error| matches!(error, jbotci_interrupt::Interrupted),
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_rafsi_pattern_zero_match_filter_skip_and_regex() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.rafsi-pattern");
        let cases = [
            (
                "zero-match rafsi glob",
                VlackuRequest::rafsi("zzzzzzzz*"),
                VlackuSearchOptions::default(),
                0usize,
            ),
            (
                "broad rafsi * with skip and filters",
                VlackuRequest::rafsi("*"),
                VlackuSearchOptions::default().with_data(data! {
                    skip: 150,
                    count: 5,
                    word_types: vec![WordTypeFilter::Gismu],
                    min_votes: Some(1),
                }),
                5usize,
            ),
            (
                "zero-match rafsi slash regex",
                VlackuRequest::rafsi("/^zzzzzzzz/"),
                VlackuSearchOptions::default(),
                0usize,
            ),
            (
                "filtered skipped rafsi slash regex",
                VlackuRequest::rafsi("/^[kl]/"),
                VlackuSearchOptions::default().with_data(data! {
                    skip: 20,
                    count: 5,
                    word_types: vec![WordTypeFilter::Brivla],
                    min_votes: Some(1),
                }),
                5usize,
            ),
        ];

        for (label, request, base_options, expected_cards) in &cases {
            reset_vlacku_stage_counters();
            let clear =
                super::run_vlacku_requests(dictionary, std::slice::from_ref(request), base_options)
                    .expect("clear rafsi pattern search completes");
            assert_eq!(clear.cards.len(), *expected_cards, "{label}");
            assert!(super::take_pattern_entries_tested() > 20, "{label}");

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let options = base_options.clone().with_data(data! {
                    cancellation: token.clone(),
                });
                let result =
                    super::run_vlacku_requests(dictionary, std::slice::from_ref(request), &options);
                let entries = super::take_pattern_entries_tested();
                let cards = super::take_cards_built();
                assert!(observer.trigger_fired(), "{label}: trigger must fire");
                assert!(
                    observer.work_saw(stage, &token),
                    "{label}: rafsi-pattern work must see the root flag"
                );
                assert_eq!(cards, 0, "{label}: card building must not start");
                if after_first_clear {
                    assert_eq!(
                        entries, 1,
                        "{label}: after-first-clear tests entry 0 and stops at entry 1"
                    );
                } else {
                    assert_eq!(
                        entries, 0,
                        "{label}: at-first-work stops before entry 0 is matched"
                    );
                }
                assert!(
                    matches!(result, Err(jbotci_interrupt::Interrupted)),
                    "{label}"
                );
            }
        }

        for query in ["zzzzzzzz*", "/^zzzzzzzz/"] {
            assert_exit_check(
                |token| {
                    super::run_vlacku_requests(
                        dictionary,
                        &[VlackuRequest::rafsi(query)],
                        &options_with(token),
                    )
                },
                |error| matches!(error, jbotci_interrupt::Interrupted),
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_glob_row_setup() {
        let dictionary = jbotci_dictionary_data::english();
        // Real dictionary entries #2968 (369 chars) and #20229 (361 chars) each
        // span four 256-unit row-setup chunks inside `search.glob-row`.
        let request = [VlackuRequest::valsi("zzzzzzzz*")];
        let stage = jbotci_interrupt::CancellationStage::new("search.glob-row");

        reset_vlacku_stage_counters();
        let clear =
            super::run_vlacku_requests(dictionary, &request, &VlackuSearchOptions::default())
                .expect("clear zero-match glob completes");
        assert!(clear.cards.is_empty());
        let total_entries = super::take_pattern_entries_tested();
        assert_eq!(total_entries, dictionary.pattern_index().len());
        assert!(super::take_glob_row_chunks() >= 4);

        for after_first_clear in [false, true] {
            reset_vlacku_stage_counters();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result = super::run_vlacku_requests(dictionary, &request, &options_with(&token));
            let row_chunks = super::take_glob_row_chunks();
            let entries = super::take_pattern_entries_tested();
            assert!(observer.trigger_fired(), "glob-row trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "glob-row work must see the root flag"
            );
            assert!(
                entries < total_entries,
                "must stop at the first long real dictionary entry"
            );
            if after_first_clear {
                assert_eq!(
                    row_chunks, 1,
                    "after-first-clear completes one row chunk and stops"
                );
            } else {
                assert_eq!(
                    row_chunks, 0,
                    "at-first-work stops before completing the first row chunk"
                );
            }
            assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_glob_dp() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.glob-dp");
        let dp_queries = [
            (
                "single-char wildcard DP rows",
                format!("{}*", "?".repeat(300)),
            ),
            ("alternating ? and * AnyMany DP rows", "?*".repeat(150)),
        ];

        for (label, query) in &dp_queries {
            let request = [VlackuRequest::valsi(query.as_str())];
            reset_vlacku_stage_counters();
            let clear =
                super::run_vlacku_requests(dictionary, &request, &VlackuSearchOptions::default())
                    .expect("clear glob DP completes");
            assert!(!clear.cards.is_empty(), "{label}");
            assert!(super::take_glob_dp_chunks() >= 2, "{label}");

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let result =
                    super::run_vlacku_requests(dictionary, &request, &options_with(&token));
                let dp_chunks = super::take_glob_dp_chunks();
                let entries = super::take_pattern_entries_tested();
                assert!(
                    observer.trigger_fired(),
                    "{label}: glob-dp trigger must fire"
                );
                assert!(
                    observer.work_saw(stage, &token),
                    "{label}: glob-dp work must see the root flag"
                );
                assert_eq!(
                    entries, 1,
                    "{label}: must stop inside the first entry's DP table"
                );
                if after_first_clear {
                    assert_eq!(
                        dp_chunks, 1,
                        "{label}: after-first-clear completes one DP chunk and stops"
                    );
                } else {
                    assert_eq!(
                        dp_chunks, 0,
                        "{label}: at-first-work stops before completing the first DP chunk"
                    );
                }
                assert!(
                    matches!(result, Err(jbotci_interrupt::Interrupted)),
                    "{label}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_regex_matching() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.regex-match");
        // Test both chunked visited-set initialization (> 512 NFA states, above
        // `REGEX_STOCK_MATCH_STEP_BUDGET` on entry 0) and chunked NFA
        // transition/closure evaluation (< 256 NFA states, above budget via
        // empty-branch `Union` fan-out on entry 0) through the public root.
        let visited_setup_pattern = "/(?:(?-i:b){180000}|)'b?/".to_owned();
        let closure_eval_pattern = format!(
            "/(?:{})'(?-u:(?:[\\x00-\\x7f]?){{80}})/",
            "|".repeat(160_000)
        );
        let cases = [
            ("chunked visited-set setup", visited_setup_pattern.as_str()),
            (
                "chunked NFA state evaluation",
                closure_eval_pattern.as_str(),
            ),
        ];

        for (label, raw_pattern) in cases {
            let request = [VlackuRequest::valsi(raw_pattern)];
            reset_vlacku_stage_counters();
            let clear =
                super::run_vlacku_requests(dictionary, &request, &VlackuSearchOptions::default())
                    .expect("clear regex evaluation completes");
            assert_eq!(clear.outcome, VlackuOutcome::Found, "{label}");
            assert!(!clear.cards.is_empty(), "{label}");
            assert!(super::take_regex_match_chunks() >= 2, "{label}");

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let result =
                    super::run_vlacku_requests(dictionary, &request, &options_with(&token));
                let match_chunks = super::take_regex_match_chunks();
                let entries = super::take_pattern_entries_tested();
                assert!(
                    observer.trigger_fired(),
                    "{label}: regex-match trigger must fire"
                );
                assert!(
                    observer.work_saw(stage, &token),
                    "{label}: regex-match work must see the root flag"
                );
                assert_eq!(
                    entries, 1,
                    "{label}: must stop inside the first entry's NFA match"
                );
                if after_first_clear {
                    assert_eq!(
                        match_chunks, 1,
                        "{label}: after-first-clear completes one match chunk and stops"
                    );
                } else {
                    assert_eq!(
                        match_chunks, 0,
                        "{label}: at-first-work stops before completing the first match chunk"
                    );
                }
                assert!(
                    matches!(result, Err(jbotci_interrupt::Interrupted)),
                    "{label}"
                );
            }
        }

        // Also test the `Pre<P>` literal fallback (1 short branch + 3,200 plain
        // 160-byte literals exceeding the 10 MiB NFA limit, with `min_match_len
        // == 1` so entry 0 enters `search.regex-match`).
        let large_literal_pattern = format!(
            "/(?-i:z|{})/",
            (0..3_200)
                .map(|idx| {
                    let mut state = (idx as u64)
                        .wrapping_add(1)
                        .wrapping_mul(0x9e37_79b9_7f4a_7c15);
                    let mut out = String::with_capacity(160);
                    for _ in 0..10 {
                        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                        let mut z = state;
                        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                        z ^= z >> 31;
                        use std::fmt::Write as _;
                        let _ = write!(&mut out, "{z:016x}");
                    }
                    out
                })
                .collect::<Vec<_>>()
                .join("|")
        );
        let literal_request = [VlackuRequest::valsi(large_literal_pattern.as_str())];
        let valsi_stage = jbotci_interrupt::CancellationStage::new("search.valsi-pattern");
        for after_first_clear in [false, true] {
            reset_vlacku_stage_counters();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result =
                super::run_vlacku_requests(dictionary, &literal_request, &options_with(&token));
            let match_chunks = super::take_regex_match_chunks();
            let entries = super::take_pattern_entries_tested();
            assert!(
                observer.trigger_fired(),
                "literal regex-match trigger must fire"
            );
            assert_eq!(entries, 1, "literal regex search stops before entry 1");
            if after_first_clear {
                // `CompiledRegex::Literal` executes one O(|headword|) match per
                // entry after its stage poll; once entry 0's poll trips the
                // flag, `search.valsi-pattern`'s raw-entry poll stops before
                // entry 1 enters `is_match_cancellable`.
                assert!(
                    observer.work_saw(valsi_stage, &token),
                    "raw-entry poll stops immediately after entry 0's literal match"
                );
                assert_eq!(match_chunks, 1);
            } else {
                assert!(
                    observer.work_saw(stage, &token),
                    "literal regex-match work must see the root flag"
                );
                assert_eq!(match_chunks, 0);
            }
            assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
        }

        // Also verify chunked byte-step NFA evaluation on a < 256-state NFA
        // without `State::Union` when target length puts `(states * positions * C)`
        // above `REGEX_STOCK_MATCH_STEP_BUDGET`.
        let small_nfa = super::compile_regex_pattern_cancellable(
            "/(?-u:(?:[\\x00-\\x7f]?){80})zzzz/",
            &CancellationToken::never(),
        )
        .expect("clear compile")
        .expect("valid small NFA");
        let long_target = "a".repeat(6_000);
        assert!(
            !small_nfa.uses_stock_for_target(&long_target),
            "169-state NFA on 6,000-byte target exceeds stock step budget"
        );
        assert!(
            small_nfa.polled_nfa().unwrap().nfa.states().len() < WorkCounter::CHUNK,
            "visited_gen setup uses < 1 chunk so first poll occurs during NFA stepping"
        );
        for after_first_clear in [false, true] {
            reset_vlacku_stage_counters();
            let mut scratch = super::PatternScratch::empty();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result = small_nfa.is_match_cancellable(&long_target, &mut scratch, &token);
            let match_chunks = super::take_regex_match_chunks();
            assert!(observer.trigger_fired());
            assert!(observer.work_saw(stage, &token));
            assert_eq!(match_chunks, usize::from(after_first_clear));
            assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_segmented_lookup() {
        let dictionary = jbotci_dictionary_data::english();
        let request = [VlackuRequest::valsi("mi do ti ta")];
        let stage = jbotci_interrupt::CancellationStage::new("search.segmented-lookup");

        reset_vlacku_stage_counters();
        let clear =
            super::run_vlacku_requests(dictionary, &request, &VlackuSearchOptions::default())
                .expect("clear segmented lookup completes");
        assert_eq!(clear.cards.len(), 4);
        assert_eq!(super::take_segmented_lookups(), 4);

        for after_first_clear in [false, true] {
            reset_vlacku_stage_counters();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result = super::run_vlacku_requests(dictionary, &request, &options_with(&token));
            let lookups = super::take_segmented_lookups();
            let cards = super::take_cards_built();
            assert!(
                observer.trigger_fired(),
                "segmented-lookup trigger must fire"
            );
            assert!(
                observer.work_saw(stage, &token),
                "segmented-lookup work must see the root flag"
            );
            assert_eq!(cards, 0, "card building must not start");
            if after_first_clear {
                assert_eq!(
                    lookups, 1,
                    "after-first-clear resolves word 0 and stops at word 1"
                );
            } else {
                assert_eq!(lookups, 0, "at-first-work stops before word 0 is resolved");
            }
            assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_candidate_windowing() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.candidates");
        let cases = [
            (
                "segmented cmavo candidates",
                VlackuRequest::valsi("mi do ti ta"),
                VlackuSearchOptions::default().with_data(data! {
                    skip: 1,
                    count: 2,
                    word_types: vec![WordTypeFilter::Cmavo],
                }),
                2usize,
            ),
            (
                "exact phrase plus segmented words",
                VlackuRequest::valsi("ma u"),
                VlackuSearchOptions::default().with_data(data! {
                    count: 2,
                }),
                2usize,
            ),
            (
                "lujvo source candidates",
                VlackuRequest::lujvo("bramau"),
                VlackuSearchOptions::default().with_data(data! {
                    count: 2,
                }),
                2usize,
            ),
        ];

        // Exact rafsi lookup reaches `search.candidates` too; even a unique
        // gismu rafsi stops at candidate 0 on `arm_at_first_work`.
        {
            reset_vlacku_stage_counters();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            observer.arm_at_first_work(&source, stage);
            let result = super::run_vlacku_requests(
                dictionary,
                &[VlackuRequest::rafsi("kla")],
                &options_with(&token),
            );
            assert!(observer.trigger_fired());
            assert!(observer.work_saw(stage, &token));
            assert_eq!(super::take_candidates_tested(), 0);
            assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
        }

        for (label, request, base_options, expected_cards) in &cases {
            reset_vlacku_stage_counters();
            let clear =
                super::run_vlacku_requests(dictionary, std::slice::from_ref(request), base_options)
                    .expect("clear candidate windowing completes");
            assert_eq!(clear.cards.len(), *expected_cards, "{label}");
            assert!(super::take_candidates_tested() >= 2, "{label}");

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let options = base_options.clone().with_data(data! {
                    cancellation: token.clone(),
                });
                let result =
                    super::run_vlacku_requests(dictionary, std::slice::from_ref(request), &options);
                let tested = super::take_candidates_tested();
                let cards = super::take_cards_built();
                assert!(observer.trigger_fired(), "{label}: trigger must fire");
                assert!(
                    observer.work_saw(stage, &token),
                    "{label}: candidates work must see the root flag"
                );
                assert_eq!(cards, 0, "{label}: card building must not start");
                if after_first_clear {
                    assert_eq!(
                        tested, 1,
                        "{label}: after-first-clear tests candidate 0 and stops at candidate 1"
                    );
                } else {
                    assert_eq!(
                        tested, 0,
                        "{label}: at-first-work stops before candidate 0 is tested"
                    );
                }
                assert!(
                    matches!(result, Err(jbotci_interrupt::Interrupted)),
                    "{label}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_card_building_and_chunked_field_copy() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.cards");
        let cases = [
            (
                "valsi glob window cards",
                VlackuRequest::valsi("*"),
                VlackuSearchOptions::default().with_data(data! {
                    skip: 10,
                    count: 4,
                    decompose_lujvo: true,
                }),
                4usize,
            ),
            (
                "rafsi glob window cards",
                VlackuRequest::rafsi("*"),
                VlackuSearchOptions::default().with_data(data! {
                    skip: 5,
                    count: 4,
                }),
                4usize,
            ),
            (
                "valsi slash regex cards",
                VlackuRequest::valsi("/^kl/"),
                VlackuSearchOptions::default().with_data(data! {
                    count: 4,
                }),
                4usize,
            ),
            (
                "candidate window cards",
                VlackuRequest::valsi("mi do ti ta"),
                VlackuSearchOptions::default().with_data(data! {
                    count: 4,
                }),
                4usize,
            ),
            (
                "sound window cards",
                VlackuRequest::sound("[a]"),
                VlackuSearchOptions::default().with_data(data! {
                    count: 4,
                }),
                4usize,
            ),
        ];

        for (label, request, base_options, expected_cards) in &cases {
            reset_vlacku_stage_counters();
            let clear =
                super::run_vlacku_requests(dictionary, std::slice::from_ref(request), base_options)
                    .expect("clear card building completes");
            assert_eq!(clear.cards.len(), *expected_cards, "{label}");
            assert_eq!(super::take_cards_built(), *expected_cards, "{label}");

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let options = base_options.clone().with_data(data! {
                    cancellation: token.clone(),
                });
                let result =
                    super::run_vlacku_requests(dictionary, std::slice::from_ref(request), &options);
                let started = super::take_cards_built();
                let converted = super::take_output_items_converted();
                assert!(observer.trigger_fired(), "{label}: trigger must fire");
                assert!(
                    observer.work_saw(stage, &token),
                    "{label}: cards work must see the root flag"
                );
                assert_eq!(converted, 0, "{label}: output conversion must not start");
                if after_first_clear {
                    assert_eq!(
                        started, 1,
                        "{label}: after-first-clear starts at most card 0"
                    );
                } else {
                    assert_eq!(
                        started, 0,
                        "{label}: at-first-work stops before card 0 starts"
                    );
                }
                assert!(
                    matches!(result, Err(jbotci_interrupt::Interrupted)),
                    "{label}"
                );
            }
        }

        // Single-card exact lookup of `aigne` (4,642-byte notes field, headword
        // pre-analyzed before `search.cards`) proves `WorkCounter::clone_str`
        // chunk-polls mid-card inside `search.cards`.
        reset_vlacku_stage_counters();
        let source = CancellationSource::new();
        let token = source.token();
        let observer = jbotci_interrupt::StageObserver::begin();
        observer.arm_after_first_clear(&source, stage);
        let result = super::run_vlacku_requests(
            dictionary,
            &[VlackuRequest::valsi("aigne")],
            &VlackuSearchOptions::default().with_data(data! {
                count: 1,
                cancellation: token.clone(),
            }),
        );
        assert!(observer.trigger_fired(), "aigne card trigger must fire");
        assert!(
            observer.work_saw(stage, &token),
            "chunked field copy inside search.cards must see the tripped flag"
        );
        assert_eq!(
            (super::take_cards_built(), super::take_cards_finished()),
            (1, 0),
            "card 0 starts and stops mid-copy before finishing"
        );
        assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_sound_unfiltered_vote_check() {
        let dictionary = jbotci_dictionary_data::english();
        let request = [VlackuRequest::sound("[a]")];
        let base_options = VlackuSearchOptions::default().with_data(data! {
            skip: 5,
            count: 5,
            min_votes: Some(1_000_000),
        });
        let stage = jbotci_interrupt::CancellationStage::new("search.sound-unfiltered");

        reset_vlacku_stage_counters();
        let clear = super::run_vlacku_requests(dictionary, &request, &base_options)
            .expect("clear unfiltered sound check completes");
        assert!(clear.cards.is_empty());
        assert!(clear.vote_filter_hid_results);
        assert!(super::take_sound_unfiltered_scored() >= 6);

        for after_first_clear in [false, true] {
            reset_vlacku_stage_counters();
            let source = CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let options = base_options.clone().with_data(data! {
                cancellation: token.clone(),
            });
            let result = super::run_vlacku_requests(dictionary, &request, &options);
            let scored = super::take_sound_unfiltered_scored();
            assert!(
                observer.trigger_fired(),
                "sound-unfiltered trigger must fire"
            );
            assert!(
                observer.work_saw(stage, &token),
                "sound-unfiltered work must see the root flag"
            );
            if after_first_clear {
                assert_eq!(
                    scored, 1,
                    "after-first-clear scores entry 0 and stops at entry 1"
                );
            } else {
                assert_eq!(scored, 0, "at-first-work stops before entry 0 is scored");
            }
            assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_output_conversion() {
        let dictionary = jbotci_dictionary_data::english();
        let stage = jbotci_interrupt::CancellationStage::new("search.output");
        let batches: [&[VlackuRequest]; 2] = [
            &[VlackuRequest::valsi("*")],
            &[
                VlackuRequest::valsi("klama"),
                VlackuRequest::rafsi("kla"),
                VlackuRequest::valsi("xyzzy"),
            ],
        ];

        for requests in batches {
            let base_options = VlackuSearchOptions::default().with_data(data! {
                count: 4,
            });
            reset_vlacku_stage_counters();
            let clear = super::run_vlacku_requests(dictionary, requests, &base_options)
                .expect("clear output conversion completes");
            let expected_items = clear.cards.len() + clear.diagnostics.len();
            assert!(expected_items >= 3);
            assert_eq!(super::take_output_items_converted(), expected_items);

            for after_first_clear in [false, true] {
                reset_vlacku_stage_counters();
                let source = CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let options = base_options.clone().with_data(data! {
                    cancellation: token.clone(),
                });
                let result = super::run_vlacku_requests(dictionary, requests, &options);
                let converted = super::take_output_items_converted();
                assert!(observer.trigger_fired(), "search.output trigger must fire");
                assert!(
                    observer.work_saw(stage, &token),
                    "search.output work must see the root flag"
                );
                if after_first_clear {
                    assert_eq!(
                        converted, 1,
                        "after-first-clear converts item 0 and stops at item 1"
                    );
                } else {
                    assert_eq!(
                        converted, 0,
                        "at-first-work stops before item 0 is converted"
                    );
                }
                assert!(matches!(result, Err(jbotci_interrupt::Interrupted)));
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compiled_regex_matches_reference_regex_engine_and_enforces_size_limit() {
        let dictionary = jbotci_dictionary_data::english();
        let valid_patterns = [
            "/kla/",
            "/^kl/",
            "/ma$/",
            "/^klama$/",
            "/(?-i)KLA/",
            "/(?-i)kla/",
            "/^(?:kl|ba|pr)[aeiou]/",
            // Unicode classes
            "/\\p{L}+\\s+\\p{L}+/",
            "/\\p{Greek}+/",
            "/[\\p{L}&&[^\\p{ASCII}]]+/",
            "/\\w+/",
            "/\\d+/",
            // Case folding under default (?i) and override (?-i): Kelvin sign
            // U+212A, Latin long s U+017F, and sharp s U+00DF / U+1E9E
            "/kelvin/",
            "/^\u{212a}elvin$/",
            "/(?-i)kelvin/",
            "/^s+$/",
            "/^\u{017f}+$/",
            "/mass/",
            "/(?-i)s/",
            "/\u{00df}/",
            "/\u{1e9e}/",
            "/^\u{00df}+$/",
            "/(?-i)\u{00df}/",
            // Anchors with and without (?m) / (?Rm) across embedded newlines
            "/(?m:^kl)/",
            "/(?m)klama$/",
            "/(?m)^bajra$/",
            "/(?Rm)^bajra$/",
            "/\\Aklama/",
            "/bajra\\z/",
            // Word boundaries (Unicode and ASCII)
            "/\\bma\\b/",
            "/\\Bma\\B/",
            "/\\b\u{03b1}\u{03b2}\\b/",
            "/(?-u:\\b)ma(?-u:\\b)/",
            "/(?-u:\\B)ma(?-u:\\B)/",
            r"/(?-u:\b{start-half}\b{end-half})/",
            r"/(?:[a&&b])?(?-u:\b{start-half}\b{end-half})/",
            "/\u{2603}?\\b/",
            // Empty matches
            "/a*/",
            "/(?:)*/",
            "/(a*)*/",
            "/a{0}/",
            "/^/",
            "/$/",
            "/^$/",
            "/((?:)+)klama/",
            // An empty class makes the HIR minimum inconclusive.
            r"/klama|[a&&b]/",
            r"/klama|[^\s\S]/",
            r"/klama(?:[a&&b])?/",
            r"/kla[^\s\S]*ma/",
            r"/^klama(?:\P{any})*$/",
            r"/^(kla|\P{any})ma$/",
            r"/[a&&b]|^kla/",
            r"/(?:[a&&b])*/",
            r"/(?:[a&&b])?(?-u:\B)/",
            r"/[a&&b]/",
            // Multi-byte dots, quantifiers, and byte classes
            "/[aeiou]{3,4}/",
            "/^.{1}$/",
            "/^.{2}$/",
            "/^.{1,3}$/",
            "/(?s)^.{3}$/",
            "/(?-u:\\x63)/",
            "/(?-u:[a-z]{4,5})/",
            "/(?:a?){4}ma/",
            "/a*?ma/",
            "/a+?ma/",
        ];
        let mut targets = vec![
            String::new(),
            "a".to_owned(),
            "bbb".to_owned(),
            "ma".to_owned(),
            "klama".to_owned(),
            "KLAMA".to_owned(),
            "\u{212a}lama".to_owned(),
            "\u{212a}elvin".to_owned(),
            "kelvin".to_owned(),
            "KELVIN".to_owned(),
            "\u{017f}".to_owned(),
            "s".to_owned(),
            "S".to_owned(),
            "ma\u{017f}s".to_owned(),
            "\u{00df}".to_owned(),
            "\u{1e9e}".to_owned(),
            "ss".to_owned(),
            "\u{00df}\u{1e9e}".to_owned(),
            "\u{03b1}\u{03b2}".to_owned(),
            " \u{03b1}\u{03b2} ".to_owned(),
            "\u{0448}\u{043e}\u{0438}".to_owned(),
            "\u{2603}".to_owned(),
            "\u{2603}\u{2603}a".to_owned(),
            "aaaaaaaaéa".to_owned(),
            "\u{1f4a9}".to_owned(),
            "\u{1d11e}\n\u{2603}".to_owned(),
            "ca ma".to_owned(),
            "sakla".to_owned(),
            "miaou".to_owned(),
            "bangejebo'iso".to_owned(),
            "klama\nbajra".to_owned(),
            "klama\r\nbajra\r\nzarci".to_owned(),
            "\nbajra\n".to_owned(),
        ];
        // Deterministically generated multi-script, multi-line targets.
        let alphabet = [
            "a",
            "A",
            "c",
            "ma",
            "kla",
            "\n",
            "\r\n",
            " ",
            "\u{212a}",
            "\u{017f}",
            "\u{00df}",
            "\u{1e9e}",
            "\u{03b1}",
            "\u{2603}",
            "\u{1f4a9}",
            "9",
            "_",
        ];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        for len in 0..40 {
            let mut sample = String::new();
            for _ in 0..(len % 14) {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                let piece = alphabet[((state >> 32) as usize) % alphabet.len()];
                sample.push_str(piece);
            }
            targets.push(sample);
        }

        let mut scratch = PatternScratch::empty();
        for raw in valid_patterns {
            let body = &raw[1..raw.len() - 1];
            let reference = regex::Regex::new(&format!("(?i){body}"))
                .unwrap_or_else(|err| panic!("reference regex `{raw}` failed: {err}"));
            let compiled = compile_regex_pattern_cancellable(raw, &CancellationToken::never())
                .expect("clear token")
                .unwrap_or_else(|err| panic!("stoppable regex `{raw}` failed: {err}"));

            for target in &targets {
                let actual = compiled
                    .is_match_cancellable(target, &mut scratch, &CancellationToken::never())
                    .expect("clear token");
                assert_eq!(
                    actual,
                    reference.is_match(target),
                    "pattern {raw} on {target:?}"
                );
            }
            for entry in dictionary.pattern_index().iter().step_by(37) {
                let actual = compiled
                    .is_match_cancellable(
                        entry.word_key.searchable_text(),
                        &mut scratch,
                        &CancellationToken::never(),
                    )
                    .expect("clear token");
                assert_eq!(
                    actual,
                    reference.is_match(entry.word_key.searchable_text()),
                    "pattern {raw} on dictionary key {:?}",
                    entry.word_key
                );
            }
        }

        for invalid in [
            "/",
            "//",
            "/[unclosed/",
            "/(?-u:.)/",
            "/(?-u:\\xff)/",
            "/(abc/",
        ] {
            let result = compile_regex_pattern_cancellable(invalid, &CancellationToken::never())
                .expect("clear token");
            assert!(result.is_err(), "expected `{invalid}` to be rejected");
        }

        // Admission and match parity sweep across repetition counts from well
        // under to well over the 10 MiB limit (including exact binary-searched
        // cutoff neighborhoods and Wonder's `/(\p{L}){800}/`).
        #[invariant(
            !label.is_empty()
                && *high_reject > 1
                && !coarse.is_empty()
                && !unit_match.is_empty()
                && !unit_miss.is_empty()
        )]
        struct SweepFamily<'a> {
            label: &'a str,
            high_reject: usize,
            coarse: &'a [usize],
            unit_match: &'a str,
            unit_miss: &'a str,
            make_body: fn(usize) -> String,
        }

        let families = [
            new!(SweepFamily {
                label: "captured Unicode letter class (\\p{L}){n}",
                high_reject: 1_200,
                coarse: &[1, 2, 5, 20, 50, 100, 150, 200, 300, 400, 600, 800, 1_200],
                unit_match: "\u{03b1}",
                unit_miss: "1",
                make_body: |n| format!("(\\p{{L}}){{{n}}}"),
            }),
            new!(SweepFamily {
                label: "non-capturing Unicode letter class \\p{L}{n}",
                high_reject: 1_200,
                coarse: &[1, 10, 50, 100, 200, 300, 500, 800, 1_200],
                unit_match: "\u{212a}",
                unit_miss: "9",
                make_body: |n| format!("\\p{{L}}{{{n}}}"),
            }),
            new!(SweepFamily {
                label: "ASCII byte class (?-u:[\\x61-\\x66\\x70-\\x7a]){n}",
                high_reject: 300_000,
                coarse: &[1, 10, 500, 5_000, 25_000, 75_000, 150_000, 250_000, 300_000],
                unit_match: "c",
                unit_miss: "g",
                make_body: |n| format!("(?-u:[\\x61-\\x66\\x70-\\x7a]){{{n}}}"),
            }),
            new!(SweepFamily {
                label: "literal under default (?i) a{n}",
                high_reject: 350_000,
                coarse: &[
                    1, 10, 500, 5_000, 50_000, 120_000, 200_000, 300_000, 350_000,
                ],
                unit_match: "A",
                unit_miss: "b",
                make_body: |n| format!("a{{{n}}}"),
            }),
            new!(SweepFamily {
                label: "case-sensitive literal (?-i:a){n}",
                high_reject: 350_000,
                coarse: &[
                    1, 10, 500, 5_000, 50_000, 120_000, 200_000, 300_000, 350_000,
                ],
                unit_match: "a",
                unit_miss: "A",
                make_body: |n| format!("(?-i:a){{{n}}}"),
            }),
        ];

        let check_count = |family: &SweepFamily<'_>,
                           n: usize,
                           scratch: &mut PatternScratch|
         -> bool {
            let body = (family.make_body)(n);
            let raw = format!("/{body}/");
            let reference = regex::Regex::new(&format!("(?i){body}"));
            let actual = compile_regex_pattern_cancellable(&raw, &CancellationToken::never())
                .expect("clear token");
            assert_eq!(
                actual.is_ok(),
                reference.is_ok(),
                "{} at n={n}: actual_ok={} reference_ok={}",
                family.label,
                actual.is_ok(),
                reference.is_ok()
            );
            match (actual, reference) {
                (Ok(compiled), Ok(ref_re)) => {
                    // For moderate n, also verify match parity around the exact
                    // length threshold n - 1, n, and n + 1.
                    if n <= 2_048 {
                        let short = family.unit_match.repeat(n.saturating_sub(1));
                        let exact = family.unit_match.repeat(n);
                        let padded = format!(
                            "{}{}{}",
                            family.unit_miss,
                            family.unit_match.repeat(n),
                            family.unit_miss
                        );
                        let broken = format!(
                            "{}{}{}",
                            family.unit_match.repeat(n / 2),
                            family.unit_miss,
                            family.unit_match.repeat(n - (n / 2))
                        );
                        for sample in [&short, &exact, &padded, &broken] {
                            let got = compiled
                                .is_match_cancellable(sample, scratch, &CancellationToken::never())
                                .expect("clear token");
                            assert_eq!(
                                got,
                                ref_re.is_match(sample),
                                "{} match mismatch at n={n} on len={}",
                                family.label,
                                sample.len()
                            );
                        }
                    }
                    true
                }
                (Err(actual_err), Err(ref_err)) => {
                    let expected_err = format!("Invalid regex pattern `{raw}`: {ref_err}");
                    assert_eq!(
                        actual_err, expected_err,
                        "{} error text mismatch at n={n}",
                        family.label
                    );
                    false
                }
                _ => unreachable!("checked is_ok parity above"),
            }
        };

        for family in &families {
            assert!(
                check_count(family, 1, &mut scratch),
                "{} must accept n=1",
                family.label
            );
            assert!(
                !check_count(family, family.high_reject, &mut scratch),
                "{} must reject n={}",
                family.label,
                family.high_reject
            );
            for &n in family.coarse {
                let _ = check_count(family, n, &mut scratch);
            }
            // Binary-search the exact maximum accepted repetition count and
            // check every integer across [max_ok - 3 ..= max_ok + 3].
            let mut low = 1usize;
            let mut high = family.high_reject;
            while low + 1 < high {
                let mid = low + (high - low) / 2;
                if check_count(family, mid, &mut scratch) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            println!(
                "REGEX_SWEEP_CUTOFF {}: max_accepted={low} first_rejected={high}",
                family.label
            );
            for n in low.saturating_sub(3)..=(high + 3).min(family.high_reject) {
                if n >= 1 {
                    let ok = check_count(family, n, &mut scratch);
                    assert_eq!(
                        ok,
                        n <= low,
                        "{} non-monotone threshold at n={n} (cutoff={low})",
                        family.label
                    );
                }
            }
        }
        let sampled_dict_keys = dictionary.pattern_index().iter().step_by(37).count();

        // Literal-strategy admission and match parity for both upstream
        // bypasses before `Core::new` (`Pre::from_prefixes` and
        // `Pre::from_alternation_literals` in `regex-automata`
        // `meta/strategy.rs`).
        let splitmix_hex_160 = |seed_index: usize| -> String {
            let mut state = (seed_index as u64)
                .wrapping_add(1)
                .wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let mut out = String::with_capacity(160);
            for _ in 0..10 {
                state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                z ^= z >> 31;
                use std::fmt::Write as _;
                let _ = write!(&mut out, "{z:016x}");
            }
            out
        };

        // 1. `Pre::from_prefixes` sub-strategies:
        //    - Memchr (1 single-byte literal)
        //    - Memchr2 / Memchr3 (2 and 3 single-byte literals)
        //    - Memmem (1 multi-byte case-exact literal)
        //    - Teddy (<= 64 multi-byte exact literals, including default (?i) fold)
        //    - ByteSet (10 single-byte exact literals)
        //    - AhoCorasick DFA (120 exact 12-byte literals: > 64 so Teddy declines,
        //      <= 250 so Extractor stays exact, <= 500 so Aho-Corasick picks DFA)
        let prefix_ac_dfa_body = format!(
            "(?-i:{})",
            (0..120)
                .map(|idx| splitmix_hex_160(idx)[..12].to_owned())
                .collect::<Vec<_>>()
                .join("|")
        );
        let prefix_literal_patterns = vec![
            ("Memchr", "/(?-i:q)/".to_owned()),
            ("Memchr2", "/(?-i:q|x)/".to_owned()),
            ("Memchr3", "/(?-i:q|x|z)/".to_owned()),
            ("Memmem", "/(?-i:klamapramibajra)/".to_owned()),
            ("Teddy folded", "/klama|bajra/".to_owned()),
            ("ByteSet", "/(?-i:[abcdefghij])/".to_owned()),
            ("AhoCorasick DFA", format!("/{prefix_ac_dfa_body}/")),
        ];
        let mut prefix_targets = targets.clone();
        prefix_targets.push("zzklamapramibajrazz".to_owned());
        prefix_targets.push(splitmix_hex_160(0)[..12].to_owned());
        prefix_targets.push(splitmix_hex_160(119)[..12].to_owned());
        for (label, raw) in &prefix_literal_patterns {
            let body = &raw[1..raw.len() - 1];
            let reference = regex::Regex::new(&format!("(?i){body}"))
                .unwrap_or_else(|err| panic!("{label} reference compile failed: {err}"));
            let compiled = compile_regex_pattern_cancellable(raw, &CancellationToken::never())
                .expect("clear token")
                .unwrap_or_else(|err| panic!("{label} compile failed: {err}"));
            assert!(
                compiled.polled_nfa().is_some(),
                "{label} stays within the 10 MiB Thompson NFA budget"
            );
            for sample in &prefix_targets {
                let got = compiled
                    .is_match_cancellable(sample, &mut scratch, &CancellationToken::never())
                    .expect("clear token");
                assert_eq!(got, reference.is_match(sample), "{label} on {sample:?}");
            }
        }

        // 2. `Pre::from_alternation_literals`: > 3,000 case-exact 160-byte
        //    literals whose Thompson NFA representation exceeds 30 MiB (> 10 MiB
        //    limit), accepted by stock `Regex::new` via Aho-Corasick
        //    `ContiguousNFA` and handled via `CompiledRegex::Literal`.
        let large_literals = (0..3_200).map(splitmix_hex_160).collect::<Vec<_>>();
        let large_alt_body = format!("(?-i:{})", large_literals.join("|"));
        let large_alt_raw = format!("/{large_alt_body}/");
        let ref_large_alt = regex::Regex::new(&format!("(?i){large_alt_body}"))
            .expect("stock Regex::new accepts > 3,000-literal alternation via Aho-Corasick");
        let compiled_large_alt =
            compile_regex_pattern_cancellable(&large_alt_raw, &CancellationToken::never())
                .expect("clear token")
                .expect("vlacku accepts > 3,000-literal alternation matching stock Regex::new");
        assert!(
            compiled_large_alt.polled_nfa().is_none(),
            "> 3,000-literal 160-byte alternation exceeds 10 MiB NFA limit and takes Literal fallback"
        );
        let mut mutated_first = large_literals[0].clone();
        mutated_first.replace_range(
            159..160,
            if mutated_first.ends_with('0') {
                "1"
            } else {
                "0"
            },
        );
        let large_alt_samples = [
            String::new(),
            "klama".to_owned(),
            large_literals[0].clone(),
            large_literals[1_600].clone(),
            large_literals[3_199].clone(),
            format!("prefix-{}!suffix", large_literals[2_048]),
            large_literals[0][..159].to_owned(),
            mutated_first,
        ];
        for sample in &large_alt_samples {
            let got = compiled_large_alt
                .is_match_cancellable(sample, &mut scratch, &CancellationToken::never())
                .expect("clear token");
            assert_eq!(
                got,
                ref_large_alt.is_match(sample),
                "large literal alternation mismatch on len={}",
                sample.len()
            );
        }
        // Public `run_vlacku_requests` coverage on both zero-match and
        // dictionary-matching > 3,000-literal alternations (Valsi and Rafsi).
        let zero_match_valsi = super::run_vlacku_requests(
            dictionary,
            &[VlackuRequest::valsi(&large_alt_raw)],
            &VlackuSearchOptions::default(),
        )
        .expect("clear token");
        assert_eq!(zero_match_valsi.outcome, VlackuOutcome::ValidMissing);
        assert!(zero_match_valsi.cards.is_empty());

        let mut dict_literals = large_literals.clone();
        dict_literals[1_500] = "klama".to_owned();
        dict_literals[2_500] = "kla".to_owned();
        let dict_large_raw = format!("/(?-i:{})/", dict_literals.join("|"));
        let hit_valsi = super::run_vlacku_requests(
            dictionary,
            &[VlackuRequest::valsi(&dict_large_raw)],
            &VlackuSearchOptions::default().with_data(data! { count: 5 }),
        )
        .expect("clear token");
        assert_eq!(hit_valsi.outcome, VlackuOutcome::Found);
        assert!(!hit_valsi.cards.is_empty());
        let hit_rafsi = super::run_vlacku_requests(
            dictionary,
            &[VlackuRequest::rafsi(&dict_large_raw)],
            &VlackuSearchOptions::default().with_data(data! { count: 5 }),
        )
        .expect("clear token");
        assert_eq!(hit_rafsi.outcome, VlackuOutcome::Found);
        assert!(!hit_rafsi.cards.is_empty());

        // Controls: adding an explicit capture or start anchor disables the
        // upstream literal bypass, forcing `Core::new` where both stock
        // `Regex::new` and `compile_regex_pattern_cancellable` reject at the
        // 10 MiB NFA limit with identical error text.
        for control_prefix in ["()", "^"] {
            let control_body = format!("{control_prefix}{large_alt_body}");
            let control_raw = format!("/{control_body}/");
            let ref_err = regex::Regex::new(&format!("(?i){control_body}"))
                .expect_err("Core::new rejects > 30 MiB NFA under 10 MiB limit");
            let actual_err =
                compile_regex_pattern_cancellable(&control_raw, &CancellationToken::never())
                    .expect("clear token")
                    .expect_err("vlacku rejects control pattern matching stock Regex::new");
            assert_eq!(
                actual_err,
                format!("Invalid regex pattern `{control_raw}`: {ref_err}")
            );
        }

        // Near-bound parity on both sides of `REGEX_STOCK_MATCH_STEP_BUDGET`:
        // exact boundary `max_stock_len` (`<= budget`, stock engine) and
        // `max_stock_len + 1` (`> budget`, polled Thompson matcher), covering
        // forward-only ASCII, forward-only Unicode classes (`\w{n}`, `\p{L}{n}`,
        // `[^x]{n}`), all three reverse strategies (`ReverseAnchored`,
        // `ReverseSuffix`, `ReverseInner`), impossible-match short-circuits,
        // `State::Union` empty-branch fan-out, asymmetric `LiteralTrie`, and
        // `can_split_utf8_empty` on non-ASCII.
        let boundary_raw = "/^(?-i:(?:a?){100}a{100}a*)$/";
        let boundary_ref = regex::Regex::new("(?i)^(?-i:(?:a?){100}a{100}a*)$").unwrap();
        let boundary_compiled =
            compile_regex_pattern_cancellable(boundary_raw, &CancellationToken::never())
                .expect("clear token")
                .expect("boundary pattern compiles");
        let _ = boundary_compiled
            .polled_nfa()
            .expect("boundary NFA fits 10 MiB");
        let max_stock_positions = boundary_compiled.max_stock_positions;
        assert!(
            max_stock_positions >= 102,
            "boundary pattern allows targets >= 101 bytes below budget (got {max_stock_positions})"
        );
        let max_stock_len = max_stock_positions - 1;
        let min_polled_len = max_stock_positions;
        for (expect_stock, len) in [
            (true, max_stock_len.saturating_sub(1)),
            (true, max_stock_len),
            (false, min_polled_len),
            (false, min_polled_len + 1),
        ] {
            let all_a = "a".repeat(len);
            let tail_b = format!("{}b", "a".repeat(len.saturating_sub(1)));
            assert_eq!(
                boundary_compiled.uses_stock_for_target(&all_a),
                expect_stock,
                "budget routing mismatch at len={len}"
            );
            for sample in [&all_a, &tail_b] {
                let got = boundary_compiled
                    .is_match_cancellable(sample, &mut scratch, &CancellationToken::never())
                    .expect("clear token");
                assert_eq!(
                    got,
                    boundary_ref.is_match(sample),
                    "near-bound parity mismatch at len={} (stock={expect_stock})",
                    sample.len()
                );
            }
        }

        // Ordinary Unicode-class patterns (`\w{n}zzz`, `\p{L}{n}zzz`,
        // `[^x]{n}zzz`) keep `max_stock_positions` well above every dictionary
        // headword without building `polled`, and agree with `regex::Regex` on
        // both sides of their strategy-aware routing boundary.
        for (unicode_raw, match_tail, miss_tail) in [
            (r"/\w{80}zzz/", "ZZZ", "qqq"),
            (r"/\p{L}{80}zzz/", "zZz", "123"),
            (r"/[^x]{80}zzz/", "zzz", "xxx"),
        ] {
            let body = &unicode_raw[1..unicode_raw.len() - 1];
            let reference = regex::Regex::new(&format!("(?i){body}")).unwrap();
            let compiled =
                compile_regex_pattern_cancellable(unicode_raw, &CancellationToken::never())
                    .expect("clear token")
                    .expect("Unicode-class pattern compiles");
            assert!(
                compiled.max_stock_positions > 1_000,
                "{unicode_raw} must stay on stock across dictionary headwords (got {})",
                compiled.max_stock_positions
            );
            let u_max_stock_len = compiled.max_stock_positions - 1;
            for (expect_stock, target_len) in [
                (true, u_max_stock_len - 1),
                (true, u_max_stock_len),
                (false, u_max_stock_len + 1),
                (false, u_max_stock_len + 2),
            ] {
                // Build exact byte-length targets mixing 2-byte `é` (`U+00E9`)
                // and ASCII `a` before the 3-byte tail.
                let prefix_bytes = target_len - 3;
                let e_copies = prefix_bytes / 2;
                let a_copies = prefix_bytes % 2;
                let prefix = format!("{}{}", "é".repeat(e_copies), "a".repeat(a_copies));
                let hit = format!("{prefix}{match_tail}");
                let miss = format!("{prefix}{miss_tail}");
                assert_eq!(hit.len(), target_len);
                assert_eq!(miss.len(), target_len);
                assert!(
                    !compiled.is_impossible_for_target(&hit),
                    "{unicode_raw} near-bound len={target_len} must be matchable"
                );
                assert_eq!(
                    compiled.fits_stock_budget_for_target(&hit),
                    expect_stock,
                    "{unicode_raw} routing mismatch at len={target_len}"
                );
                for sample in [&hit, &miss] {
                    let got = compiled
                        .is_match_cancellable(sample, &mut scratch, &CancellationToken::never())
                        .expect("clear token");
                    assert_eq!(
                        got,
                        reference.is_match(sample),
                        "{unicode_raw} near-bound parity at len={target_len} (stock={expect_stock})"
                    );
                }
                if expect_stock {
                    assert!(
                        compiled.polled.get().is_none(),
                        "{unicode_raw} below-bound match must not build lazy NFA"
                    );
                } else {
                    assert!(
                        compiled.polled.get().is_some(),
                        "{unicode_raw} above-bound match must build and run polled NFA"
                    );
                }
            }
        }

        // Reverse-eligible Unicode-class patterns (`ReverseAnchored`,
        // `ReverseSuffix`, `ReverseInner`) charge reverse UTF-8 sequence
        // fan-out and match `regex::Regex` on both sides of their tighter
        // routing boundary.
        for (rev_raw, suffix_hit, suffix_miss) in [
            (r"/\w{3,4}$/", "éab", "éa!"),
            (r"/(?-i:\w{3}000)/", "éa000", "éa001"),
            (r"/(?-i:\w{3}###)\w/", "éa###ž", "éa###!"),
        ] {
            let body = &rev_raw[1..rev_raw.len() - 1];
            let reference = regex::Regex::new(&format!("(?i){body}")).unwrap();
            let compiled = compile_regex_pattern_cancellable(rev_raw, &CancellationToken::never())
                .expect("clear token")
                .expect("reverse-eligible pattern compiles");
            assert!(
                compiled.max_stock_positions >= 20 && compiled.max_stock_positions <= 500,
                "{rev_raw} charges reverse Unicode fan-out (got max_stock_positions={})",
                compiled.max_stock_positions
            );
            let r_max_stock_len = compiled.max_stock_positions - 1;
            for (expect_stock, target_len) in [
                (true, r_max_stock_len - 1),
                (true, r_max_stock_len),
                (false, r_max_stock_len + 1),
                (false, r_max_stock_len + 2),
            ] {
                let hit = format!("{}{suffix_hit}", "!".repeat(target_len - suffix_hit.len()));
                let miss = format!(
                    "{}{suffix_miss}",
                    "!".repeat(target_len - suffix_miss.len())
                );
                assert_eq!(hit.len(), target_len);
                assert_eq!(miss.len(), target_len);
                assert_eq!(
                    compiled.fits_stock_budget_for_target(&hit),
                    expect_stock,
                    "{rev_raw} reverse routing mismatch at len={target_len}"
                );
                for sample in [&hit, &miss] {
                    let got = compiled
                        .is_match_cancellable(sample, &mut scratch, &CancellationToken::never())
                        .expect("clear token");
                    assert_eq!(
                        got,
                        reference.is_match(sample),
                        "{rev_raw} reverse near-bound parity at len={target_len}"
                    );
                }
            }
        }

        // Proven length bounds reject targets before the lazy NFA build.
        for (imp_raw, imp_target, ok_target) in [
            (r"/\w{180}$/", "a".repeat(179), "a".repeat(180)),
            (r"/^\w{5}$/", "a".repeat(21), "é".repeat(5)),
        ] {
            let body = &imp_raw[1..imp_raw.len() - 1];
            let reference = regex::Regex::new(&format!("(?i){body}")).unwrap();
            let compiled = compile_regex_pattern_cancellable(imp_raw, &CancellationToken::never())
                .expect("clear token")
                .expect("impossible-check pattern compiles");
            assert!(
                compiled.is_impossible_for_target(&imp_target),
                "{imp_raw} must detect impossible target len={}",
                imp_target.len()
            );
            let got_imp = compiled
                .is_match_cancellable(&imp_target, &mut scratch, &CancellationToken::never())
                .expect("clear token");
            assert!(!got_imp);
            assert_eq!(got_imp, reference.is_match(&imp_target));
            assert!(
                compiled.polled.get().is_none(),
                "{imp_raw} impossible target must not build lazy NFA"
            );
            if !ok_target.is_empty() {
                let got_ok = compiled
                    .is_match_cancellable(&ok_target, &mut scratch, &CancellationToken::never())
                    .expect("clear token");
                assert_eq!(got_ok, reference.is_match(&ok_target));
            }
        }

        let empty_union_raw = format!("/(?:{})klama/", "|".repeat(1_000));
        let asym_trie_raw = format!(
            "/\\b(?-i:{}|b)$/",
            (0..60)
                .map(|idx| format!("{}{idx:02}", "a".repeat(30)))
                .collect::<Vec<_>>()
                .join("|")
        );
        let split_utf8_raw = "/(?:a?){12}z|(?-u:\\B)/".to_owned();
        let split_utf8_target = format!("{}\u{2603}", "a ".repeat(40));
        for raw in [&empty_union_raw, &asym_trie_raw, &split_utf8_raw] {
            let body = &raw[1..raw.len() - 1];
            let reference = regex::Regex::new(&format!("(?i){body}")).unwrap();
            let compiled = compile_regex_pattern_cancellable(raw, &CancellationToken::never())
                .expect("clear token")
                .unwrap();
            if raw == &split_utf8_raw {
                assert!(
                    !compiled.uses_stock_for_target(&split_utf8_target),
                    "can_split_utf8_empty on non-ASCII target routes to polled matcher"
                );
            }
            for sample in [
                "",
                "klama",
                "zzzklamazzz",
                &format!("{}00", "a".repeat(30)),
                &split_utf8_target,
            ] {
                let got = compiled
                    .is_match_cancellable(sample, &mut scratch, &CancellationToken::never())
                    .expect("clear token");
                assert_eq!(
                    got,
                    reference.is_match(sample),
                    "edge pattern on {sample:?}"
                );
            }
        }

        println!(
            "REGEX_PARITY_SUMMARY: patterns={} prefix_literal_patterns={} large_literal_alts=3200 synthetic_and_generated_targets={} sampled_dict_keys={} total_feature_pairs={}",
            valid_patterns.len(),
            prefix_literal_patterns.len(),
            targets.len(),
            sampled_dict_keys,
            valid_patterns.len() * (targets.len() + sampled_dict_keys)
        );

        for fast_body in [
            "zzzzzzzz",
            "klama",
            "^kla",
            "^.a.a.a$",
            "klama|cliva|litru",
            "^(?:[bcdfgjklmnprstvxz][aeiou]){4}$",
            "[aeiou]{4}",
            "a.*e.*i.*o.*u",
            "^kla$",
            "zzzz",
            "(?:a?){200}a{200}q",
            "(?:a|k)",
            "(?:[a-z]|m)",
            "(?:|a){20}",
            "a{2}{3}?",
        ] {
            let fast = fast_ascii_step_states_upper_bound(fast_body)
                .unwrap_or_else(|| panic!("expected fast ASCII bound for {fast_body:?}"));
            let hir = regex_automata_syntax::parse_with(
                &format!("(?i){fast_body}"),
                &RegexSyntaxConfig::new().utf8(true),
            )
            .unwrap();
            let exact = hir_root_rev_step_states_upper_bound(&hir);
            assert!(
                fast >= exact,
                "fast ASCII bound {fast} < exact Hir bound {exact} for {fast_body:?}"
            );
            assert!(
                RegexStockWork::per_position(fast.saturating_mul(REGEX_STOCK_STEPS_PER_STATE_BYTE))
                    .max_positions()
                    <= hir_stock_work(&hir).max_positions(),
                "fast ASCII rate < exact strategy rate for {fast_body:?}"
            );
        }
        for bailout_body in [r"\w+", "[^a]", "[[:alpha:]]", "(?-i:a)", "ß"] {
            assert!(
                fast_ascii_step_states_upper_bound(bailout_body).is_none(),
                "expected Hir fallback for {bailout_body:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_class_patterns_match_stock_on_both_routes() {
        let mut scratch = PatternScratch::empty();
        let cancellation = CancellationToken::never();
        for body in [
            r"klama|[a&&b]",
            r"klama|[^\s\S]",
            r"klama(?:[a&&b])?",
            r"kla[^\s\S]*ma",
            r"^klama(?:\P{any})*$",
            r"^(kla|\P{any})ma$",
            r"[a&&b]|^kla",
            r"(?:[a&&b])*",
            r"[a&&b]",
        ] {
            // The fail branch raises the structural bound without adding a
            // match. It still fits the 10 MiB compiler limit.
            for (body, expect_stock) in [
                (body.to_owned(), true),
                (format!("{body}|[a&&b](?-i:a){{180000}}"), false),
            ] {
                let raw = format!("/{body}/");
                let compiled = compile_regex_pattern_cancellable(&raw, &cancellation)
                    .unwrap()
                    .unwrap();
                let stock = regex::Regex::new(&format!("(?i){body}")).unwrap();
                for target in ["klama", "bajra"] {
                    assert!(!compiled.is_impossible_for_target(target), "{raw}");
                    assert_eq!(
                        compiled.fits_stock_budget_for_target(target),
                        expect_stock,
                        "{raw}"
                    );
                    assert_eq!(
                        compiled
                            .is_match_cancellable(target, &mut scratch, &cancellation)
                            .unwrap(),
                        stock.is_match(target),
                        "{raw} on {target:?}",
                    );
                }
                if expect_stock {
                    assert!(compiled.polled.get().is_none(), "{raw}");
                } else {
                    assert!(compiled.polled.get().is_some_and(Option::is_some), "{raw}");
                }
            }
        }

        let body = r"(?:[a&&b])?(?-u:\B)";
        let compiled = compile_regex_pattern_cancellable(&format!("/{body}/"), &cancellation)
            .unwrap()
            .unwrap();
        let stock = regex::Regex::new(&format!("(?i){body}")).unwrap();
        for (target, expect_stock) in [("klama", true), ("☃", false)] {
            assert!(!compiled.is_impossible_for_target(target));
            assert_eq!(compiled.fits_stock_budget_for_target(target), expect_stock);
            assert_eq!(
                compiled
                    .is_match_cancellable(target, &mut scratch, &cancellation)
                    .unwrap(),
                stock.is_match(target),
            );
        }
        assert!(compiled.polled.get().is_some_and(Option::is_some));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn utf8_split_assertions_route_empty_matches_to_polled_engine() {
        let cancellation = CancellationToken::never();
        let target = "aaaaaaaaéa";
        for (body, can_split) in [
            (r"(?-u:\B)", true),
            (r"(?-u:\b{start-half})", true),
            (r"(?-u:\b{end-half})", true),
            (r"(?-u:\b{start-half}\b{end-half})", true),
            (r"(?:[a&&b])?(?-u:\b{start-half}\b{end-half})", true),
            (r"a(?-u:\b{start-half}\b{end-half})", false),
            (r"\b{start-half}\b{end-half}", false),
        ] {
            let raw = format!("/{body}/");
            let compiled = compile_regex_pattern_cancellable(&raw, &cancellation)
                .unwrap()
                .unwrap();
            assert!(!compiled.is_impossible_for_target(target), "{raw}");
            assert!(compiled.fits_stock_budget_for_target("aaaaaaaaaa"), "{raw}");
            assert_eq!(
                compiled.fits_stock_budget_for_target(target),
                !can_split,
                "{raw} on {target:?}",
            );
            let stock = regex::Regex::new(&format!("(?i){body}")).unwrap();
            assert_eq!(
                compiled
                    .is_match_cancellable(target, &mut PatternScratch::empty(), &cancellation)
                    .unwrap(),
                stock.is_match(target),
                "{raw} on {target:?}",
            );
            assert_eq!(
                compiled.polled.get().is_some_and(Option::is_some),
                can_split,
                "{raw} on {target:?}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixed_unicode_reverse_anchor_accounts_for_one_scan() {
        let mut scratch = PatternScratch::empty();
        let cancellation = CancellationToken::never();
        for (body, suffix) in [
            (r"\w{5}\d$", "éαअ𐐀a١".to_owned()),
            (r"\w{10}\d$", format!("{}1", "é".repeat(10))),
            (r"\w{12}$", "a".repeat(12)),
            (r"\w{40}$", "éαअ𐐀a".repeat(8)),
            (r"\p{L}{20}$", "éαअ𐐀a".repeat(4)),
            (r"a(\w{20})$", format!("a{}", "éαअ𐐀a".repeat(4))),
        ] {
            let raw = format!("/{body}/");
            let compiled = compile_regex_pattern_cancellable(&raw, &cancellation)
                .unwrap()
                .unwrap();
            assert!(compiled.stock_work.fixed_steps > 0, "{raw}");
            let positions = compiled.max_stock_positions;
            assert!(positions > 369, "{raw} cutoff={positions}");
            let stock = regex::Regex::new(&format!("(?i){body}")).unwrap();
            for (target_len, expect_stock) in [(positions - 1, true), (positions, false)] {
                let target = format!("{}{suffix}", "!".repeat(target_len - suffix.len()));
                assert_eq!(
                    compiled.fits_stock_budget_for_target(&target),
                    expect_stock,
                    "{raw}"
                );
                assert!(stock.is_match(&target), "{raw}");
                let miss = "!".repeat(target_len);
                for sample in [&target, &miss] {
                    assert_eq!(
                        compiled
                            .is_match_cancellable(sample, &mut scratch, &cancellation)
                            .unwrap(),
                        stock.is_match(sample),
                        "{raw} at {target_len} bytes",
                    );
                }
                assert_eq!(compiled.polled.get().is_none(), expect_stock, "{raw}");
            }
        }

        // These shapes can start one fragment at several positions or require
        // more look-around. Keep the general per-position bound for them.
        for body in [
            r"\w{3,4}$",
            r"(?:\w?){10}$",
            r"(?:\w{5}|\w{6})\d$",
            r"\b\w{10}$",
        ] {
            let compiled = compile_regex_pattern_cancellable(&format!("/{body}/"), &cancellation)
                .unwrap()
                .unwrap();
            assert_eq!(compiled.stock_work.fixed_steps, 0, "{body}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn locked_regex_versions_match_the_routing_proofs() {
        let lock: toml::Table = toml::from_str(include_str!("../../../Cargo.lock"))
            .unwrap_or_else(|err| panic!("Cannot read Cargo.lock: {err}"));
        let packages = lock["package"].as_array().expect("Cargo.lock package list");
        for (name, cited) in [
            ("regex", "1.13.2"),
            ("regex-automata", "0.4.19"),
            ("regex-syntax", "0.8.12"),
        ] {
            let locked: Vec<_> = packages
                .iter()
                .filter(|package| package["name"].as_str() == Some(name))
                .map(|package| package["version"].as_str().expect("locked package version"))
                .collect();
            assert_eq!(
                locked,
                [cited],
                "Review the vlacku routing and matcher proofs before updating {name}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn routing_step_state_analysis_grows_linearly_with_eligible_children_and_captures() {
        let mut scratch = PatternScratch::empty();

        // Each repeated pair has four HIR nodes before capture wrappers.
        // Every split is eligible beyond eight children. The reverse pass
        // visits the first 2n - 1 children once, which costs 4n - 2 calls.
        for n in [8usize, 16, 32, 64, 120] {
            let mut nested = "(".repeat(n - 1);
            nested.push_str("[ab]+[cd]+");
            for _ in 1..n {
                nested.push_str(")[ab]+[cd]+");
            }
            for (shape, expr, forward_calls, builds) in [
                ("uncaptured", "[ab]+[cd]+".repeat(n), 4 * n + 1, 0),
                ("flat captures", "([ab]+)([cd]+)".repeat(n), 6 * n + 1, 1),
                ("nested captures", nested, 6 * n - 1, 1),
            ] {
                let body = format!("(?-i:{expr})");
                let _ = take_hir_step_state_bound_calls();
                let _ = take_hir_rev_step_state_bound_calls();
                let _ = take_hir_flatten_concat_builds();
                let compiled = compile_regex_pattern_cancellable(
                    &format!("/{body}/"),
                    &CancellationToken::never(),
                )
                .expect("clear token")
                .expect("valid pattern");
                let reverse_calls = 4 * n - 2;
                assert_eq!(
                    take_hir_step_state_bound_calls(),
                    forward_calls + reverse_calls,
                    "{shape}, n={n}"
                );
                assert_eq!(
                    take_hir_rev_step_state_bound_calls(),
                    reverse_calls,
                    "{shape}, n={n}"
                );
                assert_eq!(take_hir_flatten_concat_builds(), builds, "{shape}, n={n}");
                println!(
                    "{shape}, n={n}: {} calls, {reverse_calls} reverse calls, {builds} concat builds",
                    forward_calls + reverse_calls
                );

                if builds == 0 {
                    let forward_states = 5 + 4 * n;
                    assert_eq!(
                        compiled.stock_work.steps_per_position,
                        (5 + reverse_calls) * REGEX_STOCK_REV_INNER_REV_RATE
                            + forward_states * REGEX_STOCK_REV_INNER_FWD_RATE,
                    );
                }
                let reference = regex::Regex::new(&format!("(?i){body}")).unwrap();
                for target in ["ac".repeat(n), "b".repeat(2 * n)] {
                    let got = compiled
                        .is_match_cancellable(&target, &mut scratch, &CancellationToken::never())
                        .expect("clear token");
                    assert_eq!(got, reference.is_match(&target), "{shape}, n={n}");
                }
            }
        }

        // Verify single-pass `collect_flattened_concat_for_reverse_inner`
        // produces the exact same `Hir` as upstream's bottom-up `flatten` across
        // nested captures, literal-merging across capture boundaries, and
        // nested alternations.
        #[requires(true)]
        #[ensures(true)]
        fn reference_bottom_up_flatten(hir: &Hir) -> Hir {
            match *hir.kind() {
                HirKind::Empty => Hir::empty(),
                HirKind::Literal(hir::Literal(ref bytes)) => Hir::literal(bytes.clone()),
                HirKind::Class(ref cls) => Hir::class(cls.clone()),
                HirKind::Look(ref look) => Hir::look(*look),
                HirKind::Repetition(ref rep) => {
                    Hir::repetition(rep.with(reference_bottom_up_flatten(&rep.sub)))
                }
                HirKind::Capture(hir::Capture { ref sub, .. }) => reference_bottom_up_flatten(sub),
                HirKind::Alternation(ref subs) => {
                    Hir::alternation(subs.iter().map(reference_bottom_up_flatten).collect())
                }
                HirKind::Concat(ref subs) => {
                    Hir::concat(subs.iter().map(reference_bottom_up_flatten).collect())
                }
            }
        }
        for expr in [
            "(?-i:(((foo)(bar))([ab]+))zzz)",
            "(?-i:(ab1|ab2|cd)zzz)",
            "(?-i:((((a)(b))((c)(d)))+)zzz)",
            "(?-i:((((([ab]+[cd]+)[ab]+)[cd]+)[ab]+)[cd]+))",
        ] {
            let parsed =
                regex_automata_syntax::parse_with(expr, &RegexSyntaxConfig::new().utf8(true))
                    .unwrap();
            assert_eq!(
                flatten_hir_captures_for_reverse_inner(&parsed).unwrap(),
                reference_bottom_up_flatten(&parsed),
                "single-pass concat flattening must match upstream bottom-up flatten for {expr:?}"
            );
        }

        // Captures under alternation can expose a growing list of branches.
        // The fallback prices the source HIR once without copying that list.
        for n in [8usize, 16, 32, 64, 120] {
            let branch = (0..n)
                .map(|i| format!("(alt{i})"))
                .collect::<Vec<_>>()
                .join("|");
            let expr = format!(
                "(?-i:[ab]+{}{branch}{}zzz)",
                "(".repeat(n),
                "|xx)".repeat(n)
            );
            let hir =
                regex_automata_syntax::parse_with(&expr, &RegexSyntaxConfig::new().utf8(true))
                    .expect("valid nested alternation");
            let _ = take_hir_step_state_bound_calls();
            let _ = take_hir_flatten_concat_builds();
            let upper = hir_max_reverse_inner_step_states(&hir).expect("conservative bound");
            let calls = take_hir_step_state_bound_calls();
            assert_eq!(calls, 5 * n + 4);
            assert_eq!(take_hir_flatten_concat_builds(), 0);
            println!("nested alternation, n={n}: {calls} calls, 0 concat builds");
            let normalized = reference_bottom_up_flatten(&hir);
            assert!(upper >= hir_root_rev_step_states_upper_bound(&normalized));
        }
        for expr in [
            r"(?-i:[ab]+((\x{007F})|(\x{0080}))zzz)",
            r"(?-i:[ab]+(([\x{0700}-\x{0800}])|([\x{0750}-\x{0860}]))zzz)",
            r"(?-i:\w+(([a-z][ab])|([a-z][cd]))zzz)",
        ] {
            let hir = regex_automata_syntax::parse_with(expr, &RegexSyntaxConfig::new().utf8(true))
                .unwrap();
            let normalized = reference_bottom_up_flatten(&hir);
            assert!(
                hir_max_reverse_inner_step_states(&hir).unwrap()
                    >= hir_root_rev_step_states_upper_bound(&normalized),
                "conservative bound must cover classes and prefixes exposed by {expr:?}",
            );
        }

        // 4. Forward-only Unicode concatenation whose inner literal fails
        // `has_no_earlier_match` (`concat.len() == 3 <= 8`, `"zzz"` is not
        // disjoint from `\p{L}+`): lazy cursor stays at 0 so zero reverse
        // `Utf8Sequences` evaluations run.
        let _ = take_hir_step_state_bound_calls();
        let _ = take_hir_rev_step_state_bound_calls();
        let forward_only = compile_regex_pattern_cancellable(
            r"/(?-i:\p{L}+zzz\p{L}+)/",
            &CancellationToken::never(),
        )
        .expect("clear token")
        .expect("valid forward-only Unicode pattern");
        assert_eq!(take_hir_rev_step_state_bound_calls(), 0);
        assert!(forward_only.uses_stock_for_target("klamazzzbajra"));
    }
}

#[cfg(test)]
mod bounded_dictionary_tests {
    use super::*;
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn definition_cards_reject_excess_entries_and_do_not_charge_duplicates() {
        let dictionary = jbotci_dictionary_data::english();
        let words = jbotci_morphology::segment_words_with_modifiers("klama bajra").unwrap();
        let expected = dictionary_cards_for_word_likes(dictionary, &words);
        assert!(expected.len() >= 2);
        let exact = std::num::NonZeroUsize::new(expected.len()).unwrap();
        assert_eq!(
            dictionary_cards_for_word_likes_with_limit(dictionary, &words, exact).unwrap(),
            expected
        );
        let below = std::num::NonZeroUsize::new(expected.len() - 1).unwrap();
        assert_eq!(
            dictionary_cards_for_word_likes_with_limit(dictionary, &words, below)
                .unwrap_err()
                .limit,
            below
        );
        let repeated =
            jbotci_morphology::segment_words_with_modifiers("klama bajra klama bajra").unwrap();
        assert_eq!(
            dictionary_cards_for_word_likes_with_limit(dictionary, &repeated, exact).unwrap(),
            expected
        );
    }
}
