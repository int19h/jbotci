use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use crate::{ExperimentalConstruct, Token, WithIndicators, WithIndicatorsData};
use bityzba::{data, invariant, new, requires};
use jbotci_diagnostics::{TraceEventKind, TraceLevel};
use jbotci_morphology::{Cmavo, Selmaho, Word, WordKind, WordLike, WordLikeData};

use super::{
    BoxedParser, ParserState, SpannedToken, SyntaxFound, SyntaxFoundData, SyntaxParseCustomKind,
    SyntaxParseError,
    location::FailureSite,
    parser_core::{InputRef, Parser, RichReason, SimpleSpan, Spanned, custom},
};
use crate::{
    SyntaxConstructContext, SyntaxError, SyntaxErrorKind, SyntaxExpectation, SyntaxExpectedToken,
    SyntaxExpectedTokenData, SyntaxWordCategory, syntax_construct_depth,
    syntax_construct_generic_incomplete_parent, syntax_construct_is_descendant_of,
    syntax_construct_is_known, syntax_construct_uses_generic_incomplete_attribution,
    syntax_expectation_summary_message,
};

#[requires(true)]
#[bityzba::ensures(!ret.is_empty())]
pub(super) fn cmavo_trace_label(cmavo: Cmavo) -> &'static str {
    cmavo.canonical_text()
}

#[requires(true)]
#[bityzba::ensures(!ret.is_empty())]
pub(super) fn selmaho_trace_label(selmaho: Selmaho) -> &'static str {
    selmaho.name()
}

/// Categories that `tanru_unit_relation_word` records.
///
/// The brivla alternative reads `selbri_word` for its label and its expected
/// token. Its predicate stays `is_brivla_relation_word`, because a goha is a
/// selbri word and not a brivla. The cmevla alternative passes `cmevla` to
/// `word_category`, so that label and that predicate come from one field.
/// The trace registry inserts both labels for a relation-word terminal.
#[invariant(*selbri_word == SyntaxWordCategory::SelbriWord)]
#[invariant(*cmevla == SyntaxWordCategory::Cmevla)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TanruUnitRelationWordCategories {
    pub(super) selbri_word: SyntaxWordCategory,
    pub(super) cmevla: SyntaxWordCategory,
}

#[requires(true)]
#[bityzba::ensures(ret.selbri_word == SyntaxWordCategory::SelbriWord)]
#[bityzba::ensures(ret.cmevla == SyntaxWordCategory::Cmevla)]
pub(super) fn tanru_unit_relation_word_categories() -> TanruUnitRelationWordCategories {
    new!(TanruUnitRelationWordCategories {
        selbri_word: SyntaxWordCategory::SelbriWord,
        cmevla: SyntaxWordCategory::Cmevla,
    })
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn cmavo<'tokens>(cmavo: Cmavo) -> BoxedParser<'tokens, Token> {
    token_matching(
        "cmavo",
        cmavo_trace_label(cmavo),
        vec![new!(SyntaxExpectedToken::Cmavo(cmavo))],
        move |word, state| parser_word_is_cmavo(state, word, cmavo),
    )
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn selmaho<'tokens>(selmaho: Selmaho) -> BoxedParser<'tokens, Token> {
    token_matching_with_experimental_context(
        selmaho.name(),
        selmaho_trace_label(selmaho),
        vec![new!(SyntaxExpectedToken::Selmaho(selmaho))],
        ExperimentalCmavoContext::Selmaho(selmaho),
        move |word, state| parser_word_is_selmaho(state, word, selmaho),
    )
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn pa_word<'tokens>() -> BoxedParser<'tokens, Token> {
    selmaho(Selmaho::Pa)
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn relation_word<'tokens>() -> BoxedParser<'tokens, Token> {
    token_matching(
        "selbri word",
        SyntaxWordCategory::SelbriWord.trace_label(),
        vec![new!(SyntaxExpectedToken::WordCategory(
            SyntaxWordCategory::SelbriWord,
        ))],
        |word, _state| is_relation_word(word),
    )
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn cmevla_word<'tokens>() -> BoxedParser<'tokens, Token> {
    token_matching(
        "CMEVLA",
        SyntaxWordCategory::Cmevla.trace_label(),
        vec![new!(SyntaxExpectedToken::WordCategory(
            SyntaxWordCategory::Cmevla
        ))],
        |word, _state| is_cmevla_word(word),
    )
}

#[requires(!label.is_empty())]
#[requires(!debug_label.is_empty())]
#[requires(!expected.is_empty())]
#[bityzba::ensures(true)]
pub(super) fn token_matching<'tokens>(
    label: &'static str,
    debug_label: &'static str,
    expected: Vec<SyntaxExpectedToken>,
    bridi: impl Fn(&Token, &mut ParserState) -> bool + Clone + 'tokens,
) -> BoxedParser<'tokens, Token> {
    token_matching_with_experimental_context(
        label,
        debug_label,
        expected,
        ExperimentalCmavoContext::Label(label),
        bridi,
    )
}

#[requires(!label.is_empty())]
#[requires(!debug_label.is_empty())]
#[requires(!expected.is_empty())]
#[bityzba::ensures(true)]
pub(super) fn token_matching_with_experimental_context<'tokens>(
    label: &'static str,
    debug_label: &'static str,
    expected: Vec<SyntaxExpectedToken>,
    experimental_context: ExperimentalCmavoContext,
    bridi: impl Fn(&Token, &mut ParserState) -> bool + Clone + 'tokens,
) -> BoxedParser<'tokens, Token> {
    let expected: Arc<[SyntaxExpectedToken]> = Arc::from(expected);
    custom::<_, Token>(move |input: &mut InputRef<'tokens, '_>| {
        let position = input.position();
        let checkpoint = input.save();
        let cursor = input.cursor();
        let is_continuation_sentinel = input.next_is_continuation_sentinel();
        match input.next() {
            Some(word)
                if !is_continuation_sentinel && {
                    let state = input.state();
                    bridi(&word, state)
                } =>
            {
                // The full token span, the same helper the failure paths
                // below report: a terminal success and a terminal failure
                // on the same token agree, including a leading `ba'e` and
                // a trailing indicator (#1176).
                let span = input.token_span_since(&cursor);
                let state: &mut ParserState = input.state();
                warn_experimental_cmavo(state, experimental_context, &word);
                state.trace_event(
                    TraceLevel::Primitives,
                    TraceEventKind::TerminalSuccess,
                    debug_label,
                    span.start,
                    span.end,
                    || Some(word.core_word().to_string()),
                );
                Ok(word)
            }
            Some(word) => {
                let span = input.token_span_since(&cursor);
                let site = FailureSite::new(position, input.position());
                input.rewind(checkpoint);
                let byte_start = span.start;
                let byte_end = span.end;
                input.state().trace_event(
                    TraceLevel::Primitives,
                    TraceEventKind::TerminalFailure,
                    debug_label,
                    byte_start,
                    byte_end,
                    || Some(expected_token_detail(&expected)),
                );
                Err(SyntaxParseError::expected_found_shared(
                    span,
                    Arc::clone(&expected),
                    new!(SyntaxFound::Token(word)),
                )
                .at_site(site))
            }
            None => {
                let span = input.token_span_since(&cursor);
                let site = FailureSite::new(position, input.position());
                input.rewind(checkpoint);
                let byte_start = span.start;
                let byte_end = span.end;
                input.state().trace_event(
                    TraceLevel::Primitives,
                    TraceEventKind::TerminalFailure,
                    debug_label,
                    byte_start,
                    byte_end,
                    || Some(expected_token_detail(&expected)),
                );
                Err(SyntaxParseError::expected_found_shared(
                    span,
                    Arc::clone(&expected),
                    new!(SyntaxFound::EndOfInput),
                )
                .at_site(site))
            }
        }
    })
    .labelled(debug_label)
    .as_terminal()
    .boxed()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(::Label(_) => true)]
#[invariant(::Selmaho(_) => true)]
pub(super) enum ExperimentalCmavoContext {
    Label(&'static str),
    Selmaho(Selmaho),
}

#[requires(!expected.is_empty())]
#[bityzba::ensures(!ret.is_empty())]
fn expected_token_detail(expected: &[SyntaxExpectedToken]) -> String {
    format!(
        "expected {}",
        expected
            .iter()
            .map(SyntaxExpectedToken::summary_text)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[requires(true)]
#[bityzba::ensures(true)]
fn warn_experimental_cmavo(
    state: &mut ParserState,
    context: ExperimentalCmavoContext,
    word: &Token,
) {
    if let data!(WordLike::SelmahoQuotedWord { mahoi, .. }) = word.core_word().as_data()
        && let Some(construct) = experimental_construct_for_cmavo(
            ExperimentalCmavoContext::Selmaho(Selmaho::Zo),
            Cmavo::Mahoi,
        )
    {
        state.warn_word(construct, word, mahoi);
    } else if let Some(cmavo) = parser_word_cmavo(state, word)
        && let Some(construct) = experimental_construct_for_cmavo(context, cmavo)
    {
        state.warn(construct, word);
    }
    warn_experimental_indicators(state, word);
}

#[requires(true)]
#[bityzba::ensures(true)]
fn experimental_construct_for_cmavo(
    context: ExperimentalCmavoContext,
    cmavo: Cmavo,
) -> Option<ExperimentalConstruct> {
    match (context, cmavo) {
        (ExperimentalCmavoContext::Selmaho(Selmaho::Coi), Cmavo::Ahoi | Cmavo::Ohai) => {
            Some(ExperimentalConstruct::ExperimentalDictionaryCoiVocative)
        }
        (ExperimentalCmavoContext::Selmaho(Selmaho::Doi), Cmavo::Dahoi) => {
            Some(ExperimentalConstruct::ExperimentalDictionaryDoiVocative)
        }
        (ExperimentalCmavoContext::Selmaho(Selmaho::Faha), Cmavo::Xeihe) => {
            Some(ExperimentalConstruct::ExperimentalDictionaryFahaTag)
        }
        (ExperimentalCmavoContext::Selmaho(Selmaho::Pa), Cmavo::Suhai | Cmavo::Xehe) => {
            Some(ExperimentalConstruct::ExperimentalDictionaryPaNumber)
        }
        (ExperimentalCmavoContext::Selmaho(Selmaho::Ui | Selmaho::Ui3a), Cmavo::Lihoi) => {
            Some(ExperimentalConstruct::ExperimentalDictionaryUiIndicator)
        }
        (ExperimentalCmavoContext::Selmaho(Selmaho::Soi), _) => {
            Some(ExperimentalConstruct::ExperimentalSoiAdverbial)
        }
        (ExperimentalCmavoContext::Label("cmavo"), Cmavo::Fihoi) => {
            Some(ExperimentalConstruct::ExperimentalFihoiAdverbial)
        }
        (ExperimentalCmavoContext::Label("cmavo"), Cmavo::Lohai | Cmavo::Sahai | Cmavo::Lehai) => {
            Some(ExperimentalConstruct::ExperimentalLohAiReplacementFree)
        }
        _ if is_general_experimental_cmavo_for_context(context, cmavo) => {
            Some(ExperimentalConstruct::ExperimentalCmavo)
        }
        _ => None,
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn warn_experimental_indicators(state: &mut ParserState, word: &Token) {
    warn_experimental_indicators_inner(state, word.as_indicators(), word);
}

#[requires(true)]
#[bityzba::ensures(true)]
fn warn_experimental_indicators_inner(
    state: &mut ParserState,
    word: &WithIndicators<WordLike>,
    context: &Token,
) {
    let data!(WithIndicators::WithIndicator {
        base,
        indicator,
        nai,
        ..
    }) = word.as_data()
    else {
        return;
    };

    warn_experimental_indicators_inner(state, base, context);

    if let Some(cmavo_context) = indicator_cmavo_context(indicator)
        && let Some(cmavo) = indicator.cmavo()
        && let Some(construct) = experimental_construct_for_cmavo(cmavo_context, cmavo)
    {
        state.warn_word(construct, context, indicator);
    }

    if let Some(nai) = nai
        && let Some(construct) = experimental_construct_for_cmavo(
            ExperimentalCmavoContext::Selmaho(Selmaho::Nai),
            Cmavo::Nai,
        )
    {
        state.warn_word(construct, context, nai);
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn indicator_cmavo_context(indicator: &Word) -> Option<ExperimentalCmavoContext> {
    let cmavo = indicator.cmavo()?;
    if cmavo.is_selmaho(Selmaho::Noi) {
        Some(ExperimentalCmavoContext::Selmaho(Selmaho::Noi))
    } else if cmavo.is_selmaho(Selmaho::Ui) {
        Some(ExperimentalCmavoContext::Selmaho(Selmaho::Ui))
    } else if cmavo.is_selmaho(Selmaho::Cai) {
        Some(ExperimentalCmavoContext::Selmaho(Selmaho::Cai))
    } else if cmavo == Cmavo::Y {
        Some(ExperimentalCmavoContext::Selmaho(Selmaho::Y))
    } else {
        None
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn parser_word_cmavo(state: &mut ParserState, word: &Token) -> Option<Cmavo> {
    state.token_cmavo(word)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn parser_word_is_cmavo(state: &mut ParserState, word: &Token, cmavo: Cmavo) -> bool {
    parser_word_cmavo(state, word) == Some(cmavo)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn parser_word_is_selmaho(state: &mut ParserState, word: &Token, selmaho: Selmaho) -> bool {
    parser_word_cmavo(state, word).is_some_and(|cmavo| selmaho.contains(cmavo))
}

#[requires(true)]
#[bityzba::ensures(true)]
fn is_general_experimental_cmavo_for_context(
    context: ExperimentalCmavoContext,
    cmavo: Cmavo,
) -> bool {
    match context {
        ExperimentalCmavoContext::Selmaho(Selmaho::Bai) => matches!(
            cmavo,
            Cmavo::Behei
                | Cmavo::Dehiha
                | Cmavo::Dehihe
                | Cmavo::Dehihi
                | Cmavo::Dehiho
                | Cmavo::Dehihu
                | Cmavo::Kahai
                | Cmavo::Kihoi
                | Cmavo::Kohau
                | Cmavo::Muhai
                | Cmavo::Tihuha
                | Cmavo::Tihuhi
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::By) => matches!(
            cmavo,
            Cmavo::Ahy | Cmavo::Ehy | Cmavo::Ihy | Cmavo::Iy | Cmavo::Ohy | Cmavo::Uhy | Cmavo::Uy
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Caha) => matches!(cmavo, Cmavo::Bihai),
        ExperimentalCmavoContext::Selmaho(Selmaho::Coi) => matches!(
            cmavo,
            Cmavo::Cohoi | Cmavo::Dihai | Cmavo::Kihai | Cmavo::Sahei
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Cuhe) => {
            matches!(cmavo, Cmavo::Bahau | Cmavo::Puhau)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Daho) => {
            matches!(cmavo, Cmavo::Daiho | Cmavo::Dohai)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Doi) => matches!(cmavo, Cmavo::Dahei),
        ExperimentalCmavoContext::Selmaho(Selmaho::Faha) => {
            matches!(cmavo, Cmavo::Duhoi | Cmavo::Zuhau)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Goha) => {
            matches!(cmavo, Cmavo::Ceihi | Cmavo::Gaiho | Cmavo::Xehu)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Goi) => matches!(cmavo, Cmavo::Voihe),
        ExperimentalCmavoContext::Selmaho(Selmaho::Jai) => {
            matches!(cmavo, Cmavo::Jahei | Cmavo::Johai)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Koha) => matches!(
            cmavo,
            Cmavo::Dihei
                | Cmavo::Foha
                | Cmavo::Fohe
                | Cmavo::Fohi
                | Cmavo::Foho
                | Cmavo::Fohu
                | Cmavo::Mihai
                | Cmavo::Nauho
                | Cmavo::Nauhu
                | Cmavo::Xai
                | Cmavo::Zuhai
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Kuhau) => matches!(cmavo, Cmavo::Kuhau),
        ExperimentalCmavoContext::Selmaho(Selmaho::Kuhoi) => matches!(cmavo, Cmavo::Kuhoi),
        ExperimentalCmavoContext::Selmaho(Selmaho::Lahe) => matches!(cmavo, Cmavo::Zohei),
        ExperimentalCmavoContext::Selmaho(Selmaho::Le) => matches!(
            cmavo,
            Cmavo::Lehei
                | Cmavo::Leihe
                | Cmavo::Leihi
                | Cmavo::Lohei
                | Cmavo::Loihe
                | Cmavo::Loihi
                | Cmavo::Mehei
                | Cmavo::Mohoi
                | Cmavo::Moihoi
                | Cmavo::Rihoi
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Li) => matches!(
            cmavo,
            Cmavo::Bohai | Cmavo::Lihai | Cmavo::Lihei | Cmavo::Maiho
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Lohoi) => matches!(cmavo, Cmavo::Lohoi),
        ExperimentalCmavoContext::Selmaho(Selmaho::Lu) => {
            matches!(cmavo, Cmavo::Lahau | Cmavo::Tuhai)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Me) => matches!(cmavo, Cmavo::Mehau),
        ExperimentalCmavoContext::Selmaho(Selmaho::Moi) => {
            matches!(cmavo, Cmavo::Ceiha | Cmavo::Moiho)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Nahe) => matches!(cmavo, Cmavo::Nahei),
        ExperimentalCmavoContext::Selmaho(Selmaho::Nai) => matches!(cmavo, Cmavo::Jahai),
        ExperimentalCmavoContext::Selmaho(Selmaho::Nohoi) => {
            matches!(cmavo, Cmavo::Nohoi | Cmavo::Pohoi)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Noi) => matches!(cmavo, Cmavo::Voihi),
        ExperimentalCmavoContext::Selmaho(Selmaho::Nu) => {
            matches!(cmavo, Cmavo::Kaihu | Cmavo::Poihi | Cmavo::Xehei)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Pa) => matches!(
            cmavo,
            Cmavo::Faihu | Cmavo::Rohoi | Cmavo::Sohai | Cmavo::Suhoi | Cmavo::Xohe
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Roi) => matches!(
            cmavo,
            Cmavo::Bahoi | Cmavo::Dehei | Cmavo::Muhei | Cmavo::Vahei
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Se) => matches!(
            cmavo,
            Cmavo::Suhai | Cmavo::Suhei | Cmavo::Tohai | Cmavo::Vohai | Cmavo::Xohai
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Sei) => matches!(cmavo, Cmavo::Seihe),
        ExperimentalCmavoContext::Selmaho(Selmaho::Ui) => matches!(
            cmavo,
            Cmavo::Aihi
                | Cmavo::Cuhei
                | Cmavo::Ehei
                | Cmavo::Fuhau
                | Cmavo::Jihei
                | Cmavo::Juhoi
                | Cmavo::Kohoi
                | Cmavo::Oiha
                | Cmavo::Seihi
                | Cmavo::Sihau
                | Cmavo::Sohei
                | Cmavo::Uehi
                | Cmavo::Xoho
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Vuhu) => matches!(cmavo, Cmavo::Joihi),
        ExperimentalCmavoContext::Selmaho(Selmaho::Xi) => matches!(
            cmavo,
            Cmavo::Fauhe | Cmavo::Tehai | Cmavo::Xihe | Cmavo::Xihi
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Y) => matches!(cmavo, Cmavo::Ieho),
        ExperimentalCmavoContext::Selmaho(Selmaho::Zohoi) => {
            matches!(cmavo, Cmavo::Lahoi | Cmavo::Zohoi)
        }
        ExperimentalCmavoContext::Selmaho(Selmaho::Zaho) => matches!(
            cmavo,
            Cmavo::Cohaha
                | Cmavo::Cohauha
                | Cmavo::Cohuha
                | Cmavo::Sauha
                | Cmavo::Xaho
                | Cmavo::Xohu
        ),
        ExperimentalCmavoContext::Selmaho(Selmaho::Zo) => matches!(cmavo, Cmavo::Mahoi),
        ExperimentalCmavoContext::Selmaho(Selmaho::Zohu) => {
            matches!(cmavo, Cmavo::Cehai | Cmavo::Gehai | Cmavo::Kehau)
        }
        _ => false,
    }
}
#[requires(true)]
#[bityzba::ensures(true)]
pub(crate) fn is_koha_argument(word: &Token) -> bool {
    word.is_selmaho(Selmaho::Koha)
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(crate) fn is_relation_word(word: &Token) -> bool {
    is_relation_indicators(word.as_indicators())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn is_relation_indicators(word: &WithIndicators<WordLike>) -> bool {
    if let data!(WithIndicators::WithIndicator { base, .. }) = word.as_data() {
        return is_relation_indicators(base);
    }

    if word.is_selmaho(Selmaho::Goha) {
        return true;
    }

    match word.as_data() {
        data!(WithIndicators::Plain(word_like))
        | data!(WithIndicators::Emphasized { word_like, .. }) => {
            word_like_is_relation_word(word_like)
        }
        _ => false,
    }
}

#[requires(true)]
#[bityzba::ensures(ret == (is_relation_word(word) && !word.is_selmaho(Selmaho::Goha)))]
pub(crate) fn is_brivla_relation_word(word: &Token) -> bool {
    is_relation_word(word) && !word.is_selmaho(Selmaho::Goha)
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(crate) fn word_like_is_relation_word(word_like: &WordLike) -> bool {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => {
            matches!(
                word.kind(),
                WordKind::Gismu | WordKind::Lujvo | WordKind::Fuhivla
            )
        }
        data!(WordLike::ZeiCompound { .. }) => true,
        _ => false,
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(crate) fn is_cmevla_word(word: &Token) -> bool {
    is_cmevla_indicators(word.as_indicators())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn is_cmevla_indicators(word: &WithIndicators<WordLike>) -> bool {
    match word.as_data() {
        data!(WithIndicators::Plain(word_like))
        | data!(WithIndicators::Emphasized { word_like, .. }) => {
            word_like_kind(word_like).is_some_and(|kind| kind == WordKind::Cmevla)
        }
        data!(WithIndicators::WithIndicator { base, .. }) => is_cmevla_indicators(base),
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(crate) fn is_letter_word(word: &Token) -> bool {
    is_letter_indicators(word.as_indicators())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn is_letter_indicators(word: &WithIndicators<WordLike>) -> bool {
    match word.as_data() {
        data!(WithIndicators::Plain(word_like))
        | data!(WithIndicators::Emphasized { word_like, .. }) => match word_like.as_data() {
            data!(WordLike::LerfuWord { .. }) => true,
            data!(WordLike::PlainWord(word)) => {
                word.kind() == WordKind::Cmavo
                    && word.cmavo().is_some_and(|cmavo| {
                        (!matches!(cmavo, Cmavo::A | Cmavo::E | Cmavo::I | Cmavo::O | Cmavo::U)
                            && cmavo.is_selmaho(Selmaho::By))
                            || cmavo == Cmavo::Sehe
                            || cmavo == Cmavo::Y
                    })
            }
            _ => false,
        },
        data!(WithIndicators::WithIndicator { base, .. }) => is_letter_indicators(base),
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
pub(crate) fn word_like_kind(word_like: &WordLike) -> Option<WordKind> {
    let data!(WordLike::PlainWord(word)) = word_like.as_data() else {
        return None;
    };
    Some(word.kind())
}

#[requires(true)]
#[bityzba::ensures(ret.iter().all(|token| token.span.start <= token.span.end))]
pub(super) fn spanned_tokens(words: &[Token]) -> Vec<SpannedToken> {
    words
        .iter()
        .cloned()
        .map(|word| {
            let range = word_byte_range(&word).expect("syntax tokens have source byte ranges");
            Spanned {
                inner: word,
                span: SimpleSpan::from(range),
            }
        })
        .collect()
}

#[requires(true)]
#[bityzba::ensures(ret.as_ref().is_none_or(|range| range.start <= range.end))]
pub(super) fn word_byte_range(word: &Token) -> Option<Range<usize>> {
    word_indicators_byte_range(word.as_indicators())
}

#[requires(true)]
#[bityzba::ensures(ret.as_ref().is_none_or(|range| range.start <= range.end))]
fn word_indicators_byte_range(word: &WithIndicators<WordLike>) -> Option<Range<usize>> {
    match word.as_data() {
        data!(WithIndicators::Plain(word_like)) => word_like_byte_range(word_like),
        data!(WithIndicators::Emphasized {
            bahe,
            extra_bahe,
            word_like,
        }) => word_like_byte_range(word_like).map(|range| {
            let start = extra_bahe
                .iter()
                .fold(bahe.span().byte_start, |start, bahe| {
                    start.min(bahe.span().byte_start)
                });
            let end = extra_bahe.iter().fold(bahe.span().byte_end, |end, bahe| {
                end.max(bahe.span().byte_end)
            });
            start.min(range.start)..end.max(range.end)
        }),
        data!(WithIndicators::WithIndicator {
            base,
            indicator_bahe,
            indicator,
            nai_bahe,
            nai,
        }) => word_indicators_byte_range(base).map(|range| {
            let indicator_start = indicator_bahe
                .iter()
                .fold(indicator.span().byte_start, |start, bahe| {
                    start.min(bahe.span().byte_start)
                });
            let end = nai
                .as_ref()
                .map(|nai| {
                    nai_bahe.iter().fold(nai.span().byte_end, |end, bahe| {
                        end.max(bahe.span().byte_end)
                    })
                })
                .unwrap_or_else(|| indicator.span().byte_end);
            range.start
                ..end
                    .max(indicator_start)
                    .max(indicator.span().byte_end)
                    .max(range.end)
        }),
    }
}

#[requires(true)]
#[bityzba::ensures(ret.as_ref().is_none_or(|range| range.start <= range.end))]
fn word_like_byte_range(word_like: &WordLike) -> Option<Range<usize>> {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => Some(word.span().byte_start..word.span().byte_end),
        data!(WordLike::QuotedWord { zo, word }) => {
            Some(zo.span().byte_start..word.span().byte_end)
        }
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
            Some(mahoi.span().byte_start..word.span().byte_end)
        }
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            closing_delimiter,
            ..
        }) => Some(zoi.span().byte_start..closing_delimiter.span().byte_end),
        data!(WordLike::QuotedWords { lohu, lehu, .. }) => {
            Some(lohu.span().byte_start..lehu.span().byte_end)
        }
        data!(WordLike::DelimitedWordQuote {
            marker,
            quoted_text,
        }) => Some(marker.span().byte_start..quoted_text.span.byte_end),
        data!(WordLike::ReplacementQuote { runs, lehai }) => Some(
            runs.first()
                .map_or(lehai.span().byte_start, |run| run.marker.span().byte_start)
                ..lehai.span().byte_end,
        ),
        data!(WordLike::LerfuWord { base, bu }) => {
            word_like_byte_range(base).map(|range| range.start..bu.span().byte_end.max(range.end))
        }
        data!(WordLike::ZeiCompound { left, right, .. }) => word_like_byte_range(left)
            .map(|range| range.start..right.span().byte_end.max(range.end)),
    }
}

#[cfg(test)]
#[requires(true)]
#[bityzba::ensures(true)]
pub(super) fn syntax_error(
    errors: Vec<SyntaxParseError<'_>>,
    error_context_depth: usize,
) -> SyntaxError {
    render_located_syntax_error(merge_farthest_errors(errors), error_context_depth)
}

#[requires(true)]
#[bityzba::ensures(matches!(ret, SyntaxError::Parse { .. }))]
pub(super) fn render_located_syntax_error(
    error: Option<SyntaxParseError<'_>>,
    error_context_depth: usize,
) -> SyntaxError {
    let Some(error) = error else {
        return SyntaxError::Parse {
            kind: SyntaxErrorKind::InvalidConstruct,
            byte_start: 0,
            byte_end: 0,
            reason: "unknown Chumsky syntax error".to_owned(),
            expected: Vec::new(),
            expectations: Vec::new(),
            contexts: Vec::new(),
        };
    };
    let preferred_context = error.preferred_context();
    let error = error.into_report_error();

    let expectations = error.expectations();
    let expected = error.expected_strings();
    let current_context = error.current_context().or(preferred_context);
    let contexts = error.report_contexts(error_context_depth);
    let kind_contexts = error.report_contexts(usize::MAX);
    let summary_context = error.summary_context().or_else(|| current_context.clone());
    let kind = syntax_error_kind(
        &error,
        &expectations,
        current_context.as_ref(),
        &kind_contexts,
    );
    let reason = syntax_error_reason(
        error.reason(),
        &expected,
        &expectations,
        summary_context
            .as_ref()
            .map(|context| context.construct.as_str()),
    );

    let byte_start = error.span().start.min(error.span().end);
    let byte_end = error.span().start.max(error.span().end);
    SyntaxError::Parse {
        kind,
        byte_start,
        byte_end,
        reason,
        expected,
        expectations,
        contexts,
    }
}

#[requires(true)]
#[bityzba::ensures(matches!(ret, SyntaxError::Parse { ref reason, .. } if !reason.is_empty()) || !matches!(ret, SyntaxError::Parse { .. }))]
pub(super) fn syntax_error_with_diagnostic_candidate<'tokens>(
    errors: Vec<SyntaxParseError<'tokens>>,
    diagnostic_candidate: Option<SyntaxParseError<'tokens>>,
    error_context_depth: usize,
) -> SyntaxError {
    render_located_syntax_error(
        select_located_syntax_error(errors, diagnostic_candidate),
        error_context_depth,
    )
}

#[requires(true)]
#[bityzba::ensures(ret.as_ref().is_none_or(|error| error.site().is_some()))]
pub(super) fn select_located_syntax_error<'tokens>(
    mut errors: Vec<SyntaxParseError<'tokens>>,
    diagnostic_candidate: Option<SyntaxParseError<'tokens>>,
) -> Option<SyntaxParseError<'tokens>> {
    if let Some(candidate) = diagnostic_candidate {
        let root_farthest_start = errors.iter().map(SyntaxParseError::failure_location).max();
        if root_farthest_start.is_none_or(|start| candidate.failure_location() > start)
            && diagnostic_candidate_refines_root_context(&candidate, &errors)
            || root_farthest_start.is_some_and(|start| {
                candidate.failure_location() == start
                    && diagnostic_candidate_matches_root_context(&candidate, &errors)
            })
        {
            errors.push(candidate);
        }
    }
    merge_farthest_errors(errors)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn diagnostic_candidate_refines_root_context(
    candidate: &SyntaxParseError<'_>,
    errors: &[SyntaxParseError<'_>],
) -> bool {
    let Some(root_farthest_start) = errors.iter().map(SyntaxParseError::failure_location).max()
    else {
        return true;
    };
    let Some(candidate_context) = candidate.preferred_context() else {
        return true;
    };
    errors
        .iter()
        .filter(|error| error.failure_location() == root_farthest_start)
        .any(|error| match error.preferred_context() {
            None => true,
            Some(root) => {
                candidate_context.construct == root.construct
                    || syntax_construct_is_descendant_of(
                        &candidate_context.construct,
                        &root.construct,
                    )
            }
        })
}

#[requires(true)]
#[bityzba::ensures(true)]
fn diagnostic_candidate_matches_root_context(
    candidate: &SyntaxParseError<'_>,
    errors: &[SyntaxParseError<'_>],
) -> bool {
    let Some(root_farthest_start) = errors.iter().map(SyntaxParseError::failure_location).max()
    else {
        return true;
    };
    let candidate_context = candidate.preferred_context();
    errors
        .iter()
        .filter(|error| error.failure_location() == root_farthest_start)
        .any(
            |error| match (error.preferred_context(), candidate_context.as_ref()) {
                (None, _) | (_, None) => true,
                (Some(root), Some(candidate)) => root.construct == candidate.construct,
            },
        )
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_error_kind(
    error: &SyntaxParseError<'_>,
    expectations: &[SyntaxExpectation],
    context: Option<&SyntaxConstructContext>,
    contexts: &[SyntaxConstructContext],
) -> SyntaxErrorKind {
    if let Some(found) = error.found() {
        if let data!(SyntaxFound::Token(token)) = found.as_data() {
            return syntax_error_kind_for_token(token);
        }
    }
    if error.custom_kind() == Some(SyntaxParseCustomKind::BridiTailKeContinuationConflict) {
        return SyntaxErrorKind::InvalidBridiTailConnection;
    }
    if error
        .found()
        .is_some_and(|found| matches!(found.as_data(), data!(SyntaxFound::EndOfInput)))
        || error.span().start == error.span().end
    {
        return syntax_incomplete_kind(context, expectations, contexts);
    }
    match error.reason() {
        RichReason::Custom(_) => SyntaxErrorKind::InvalidConstruct,
        RichReason::ExpectedFound { .. } => SyntaxErrorKind::UnexpectedWord,
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_error_kind_for_token(token: &Token) -> SyntaxErrorKind {
    syntax_error_kind_for_word_like(token.core_word())
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_error_kind_for_word_like(word_like: &WordLike) -> SyntaxErrorKind {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => match word.kind() {
            WordKind::Cmavo => SyntaxErrorKind::UnexpectedCmavo,
            WordKind::Gismu | WordKind::Lujvo | WordKind::Fuhivla => {
                SyntaxErrorKind::UnexpectedBrivla
            }
            WordKind::Cmevla => SyntaxErrorKind::UnexpectedCmevla,
        },
        data!(WordLike::QuotedWord { .. })
        | data!(WordLike::SelmahoQuotedWord { .. })
        | data!(WordLike::DelimitedNonLojbanQuote { .. })
        | data!(WordLike::ReplacementQuote { .. })
        | data!(WordLike::QuotedWords { .. })
        | data!(WordLike::DelimitedWordQuote { .. }) => SyntaxErrorKind::UnexpectedQuote,
        data!(WordLike::LerfuWord { .. }) => SyntaxErrorKind::UnexpectedLerfu,
        data!(WordLike::ZeiCompound { .. }) => SyntaxErrorKind::UnexpectedZeiCompound,
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind(
    context: Option<&SyntaxConstructContext>,
    expectations: &[SyntaxExpectation],
    contexts: &[SyntaxConstructContext],
) -> SyntaxErrorKind {
    if let Some(kind) = syntax_incomplete_kind_from_committed_expectations(expectations, context) {
        return kind;
    }
    if let Some(context) = context
        && let Some(kind) = syntax_incomplete_kind_for_generic_context(&context.construct, contexts)
    {
        return kind;
    }
    if let Some(context) = context
        && let Some(kind) = syntax_incomplete_kind_for_construct(&context.construct)
    {
        return kind;
    }
    syntax_incomplete_kind_from_expectations(expectations).unwrap_or(SyntaxErrorKind::UnexpectedEnd)
}

#[requires(!construct.is_empty())]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind_for_generic_context(
    construct: &str,
    contexts: &[SyntaxConstructContext],
) -> Option<SyntaxErrorKind> {
    if !syntax_construct_uses_generic_incomplete_attribution(construct) {
        return None;
    }
    let mut selected = None;
    for context in contexts.iter().skip(1) {
        if let Some(candidate) = syntax_incomplete_kind_candidate_for_construct(&context.construct)
        {
            selected = select_committed_incomplete_kind_candidate(selected, candidate);
        }
    }
    selected.map(|candidate| candidate.kind)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind_from_committed_expectations(
    expectations: &[SyntaxExpectation],
    context: Option<&SyntaxConstructContext>,
) -> Option<SyntaxErrorKind> {
    let mut selected = None;
    for expectation in expectations {
        let data!(crate::SyntaxExpectationReason::ContinueCurrent { construct }) =
            expectation.reason.as_data()
        else {
            continue;
        };
        if !incomplete_expectation_context_is_compatible(construct, context) {
            continue;
        }
        let candidate = syntax_incomplete_kind_candidate_for_construct(construct)?;
        selected = select_committed_incomplete_kind_candidate(selected, candidate);
    }
    selected.map(|candidate| candidate.kind)
}

#[requires(!construct.is_empty())]
#[bityzba::ensures(true)]
fn incomplete_expectation_context_is_compatible(
    construct: &str,
    context: Option<&SyntaxConstructContext>,
) -> bool {
    let Some(context) = context else {
        return true;
    };
    if syntax_construct_uses_generic_incomplete_attribution(&context.construct) {
        return true;
    }
    construct == context.construct
        || syntax_construct_is_descendant_of(construct, &context.construct)
        || syntax_construct_is_descendant_of(&context.construct, construct)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind_from_expectations(
    expectations: &[SyntaxExpectation],
) -> Option<SyntaxErrorKind> {
    let mut selected = None;
    for expectation in expectations {
        let candidate =
            syntax_incomplete_kind_candidate_for_expectation_reason(&expectation.reason)?;
        selected = select_incomplete_kind_candidate(selected, candidate);
    }
    selected.map(|candidate| candidate.kind)
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind_candidate_for_expectation_reason(
    reason: &crate::SyntaxExpectationReason,
) -> Option<IncompleteKindCandidate> {
    match reason.as_data() {
        data!(crate::SyntaxExpectationReason::ContinueCurrent { construct })
        | data!(crate::SyntaxExpectationReason::StartNested { construct }) => {
            syntax_incomplete_kind_candidate_for_construct(construct)
        }
        data!(crate::SyntaxExpectationReason::EndThenStart { starts, ends }) => {
            if starts == "end of input" {
                syntax_incomplete_kind_candidate_for_constructs(ends.iter().map(String::as_str))
            } else {
                syntax_incomplete_kind_candidate_for_construct(starts)
            }
        }
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind_candidate_for_constructs<'a>(
    constructs: impl Iterator<Item = &'a str>,
) -> Option<IncompleteKindCandidate> {
    let mut selected = None;
    for construct in constructs {
        let candidate = syntax_incomplete_kind_candidate_for_construct(construct)?;
        selected = select_incomplete_kind_candidate(selected, candidate);
    }
    selected
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct IncompleteKindCandidate {
    kind: SyntaxErrorKind,
    depth: usize,
}

#[requires(true)]
#[bityzba::ensures(true)]
fn select_incomplete_kind_candidate(
    selected: Option<IncompleteKindCandidate>,
    candidate: IncompleteKindCandidate,
) -> Option<IncompleteKindCandidate> {
    match selected {
        None => Some(candidate),
        Some(selected) if candidate.depth < selected.depth => Some(candidate),
        Some(selected) => Some(selected),
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn select_committed_incomplete_kind_candidate(
    selected: Option<IncompleteKindCandidate>,
    candidate: IncompleteKindCandidate,
) -> Option<IncompleteKindCandidate> {
    match selected {
        None => Some(candidate),
        Some(selected) if candidate.depth > selected.depth => Some(candidate),
        Some(selected) => Some(selected),
    }
}

#[requires(!construct.is_empty())]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind_candidate_for_construct(
    construct: &str,
) -> Option<IncompleteKindCandidate> {
    let kind = syntax_incomplete_kind_for_construct(construct)?;
    let depth = if syntax_construct_is_known(construct) {
        syntax_construct_depth(construct)
    } else {
        usize::MAX
    };
    Some(IncompleteKindCandidate { kind, depth })
}

#[requires(!construct.is_empty())]
#[bityzba::ensures(true)]
fn syntax_incomplete_kind_for_construct(construct: &str) -> Option<SyntaxErrorKind> {
    if syntax_construct_uses_generic_incomplete_attribution(construct) {
        let parent = syntax_construct_generic_incomplete_parent(construct)?;
        return syntax_incomplete_kind_for_construct(parent);
    }
    if is_forethought_connection_construct(construct) {
        Some(SyntaxErrorKind::IncompleteForethoughtConnection)
    } else if construct == "mex"
        || construct == "number sumti"
        || syntax_construct_is_descendant_of("mex", construct)
        || syntax_construct_is_descendant_of("number sumti", construct)
    {
        Some(SyntaxErrorKind::IncompleteMekso)
    } else if construct == "quote" || syntax_construct_is_descendant_of("quote", construct) {
        Some(SyntaxErrorKind::IncompleteQuote)
    } else if construct == "free modifier"
        || syntax_construct_is_descendant_of("free modifier", construct)
    {
        Some(SyntaxErrorKind::IncompleteFreeModifier)
    } else if construct == "sumti" || syntax_construct_is_descendant_of("sumti", construct) {
        Some(SyntaxErrorKind::IncompleteSumti)
    } else if construct == "selbri"
        || construct == "tanru"
        || construct == "tanru unit"
        || syntax_construct_is_descendant_of("selbri", construct)
    {
        Some(SyntaxErrorKind::IncompleteSelbri)
    } else if construct == "bridi" || construct == "subbridi" {
        Some(SyntaxErrorKind::IncompleteBridi)
    } else if construct == "term"
        || construct == "terms"
        || construct == "tail terms"
        || construct == "termset"
        || construct == "tag"
        || construct == "place tag"
        || construct == "NA KU term"
        || syntax_construct_is_descendant_of("term", construct)
        || syntax_construct_is_descendant_of("terms", construct)
    {
        Some(SyntaxErrorKind::IncompleteTerm)
    } else if construct == "statement"
        || construct == "fragment"
        || construct == "prenex"
        || construct == "text group"
        || syntax_construct_is_descendant_of("statement", construct)
    {
        Some(SyntaxErrorKind::IncompleteStatement)
    } else if construct == "text" {
        Some(SyntaxErrorKind::IncompleteText)
    } else {
        None
    }
}

#[requires(!construct.is_empty())]
#[bityzba::ensures(true)]
fn is_forethought_connection_construct(construct: &str) -> bool {
    construct == "forethought bridi branch"
        || (construct.starts_with("forethought ") && construct.ends_with(" connection"))
}

#[requires(true)]
#[bityzba::ensures(!ret.is_empty())]
fn syntax_error_reason(
    reason: &RichReason<'_, Token, Cow<'static, str>>,
    expected: &[String],
    expectations: &[crate::SyntaxExpectation],
    summary_scope: Option<&str>,
) -> String {
    if !expectations.is_empty() {
        return syntax_expectation_summary_message(expectations, summary_scope);
    }
    match reason {
        RichReason::Custom(message) => message.to_string(),
        RichReason::ExpectedFound { .. } if expected.is_empty() => "unexpected input".to_owned(),
        RichReason::ExpectedFound { .. } => format!("expected {}", expected.join(", ")),
    }
}

#[requires(true)]
#[bityzba::ensures(true)]
fn merge_farthest_errors(errors: Vec<SyntaxParseError<'_>>) -> Option<SyntaxParseError<'_>> {
    let farthest_start = errors
        .iter()
        .map(SyntaxParseError::failure_location)
        .max()?;
    errors
        .into_iter()
        .filter(|error| error.failure_location() == farthest_start)
        .reduce(SyntaxParseError::merge_for_parser)
}
