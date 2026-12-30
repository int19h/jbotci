use super::reading::*;
use super::*;
use bityzba::requires;
#[requires(true)]
#[ensures(true)]
fn keys(text: &str) -> Vec<String> {
    read(text, Mode::Fragment)
        .map(|reading| {
            reading
                .pieces
                .iter()
                .filter_map(|piece| piece.spelling(text).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}
#[test]
#[requires(true)]
#[ensures(true)]
fn word_keys() {
    assert_eq!(keys("zo zoi"), Vec::<&str>::from(["zo", "zoi"]));
    assert_eq!(
        keys("lo'u si le'u"),
        Vec::<&str>::from(["lo'u", "si", "le'u"])
    );
    assert_eq!(keys(".ybu"), Vec::<&str>::from(["ybu"]));
    assert_eq!(keys("co,i"), Vec::<&str>::from(["coi"]));
    assert_eq!(keys("шой"), Vec::<&str>::from(["coi"]));
}
#[test]
#[requires(true)]
#[ensures(true)]
fn prepared_readings() {
    let compressed = include_bytes!(concat!(env!("OUT_DIR"), "/readings.json.bz2"));
    let mut table: Table =
        serde_json::from_reader(bzip2::read::BzDecoder::new(&compressed[..])).unwrap();
    let mut hits = 0;
    let mut misses = 0;
    for (_, _, chapter) in crate::EMBEDDED_CLL_CHAPTERS {
        let xml = sanitize_xml_entities(&crate::decode_chapter_xml(chapter).unwrap());
        let document = roxmltree::Document::parse(&xml).unwrap();
        candidates(&document, |mode, text| {
            if table
                .get(&mode)
                .is_some_and(|entries| entries.contains_key(&text))
            {
                hits += 1;
            } else {
                misses += 1;
            }
            assert_eq!(
                lookup(&table, &text, mode).as_deref(),
                read(&text, mode).as_ref(),
                "{mode:?} {text:?}"
            );
        });
    }
    eprintln!("Prepared {hits} candidate occurrences, {misses} misses");
    assert!(hits > 0);
    assert_eq!(misses, 0);
    for text in ["na.a", ".nu,iork.", "zoi gy. mi .gy.", "naa"] {
        for mode in [Mode::Line, Mode::Fragment] {
            let direct = read(text, mode);
            let entries = table.entry(mode).or_default();
            entries.remove(text);
            assert_eq!(lookup(&table, text, mode).as_deref(), direct.as_ref());
            let encoded = serde_json::to_vec(&direct).unwrap();
            table
                .entry(mode)
                .or_default()
                .insert(text.to_owned(), serde_json::from_slice(&encoded).unwrap());
            assert_eq!(lookup(&table, text, mode).as_deref(), direct.as_ref());
        }
    }
    let quote = read("zoi gy. mi .gy.", Mode::Line).unwrap();
    assert!(matches!(quote.pieces[2].key, Key::Opaque));
    assert_eq!(
        quote
            .pieces
            .iter()
            .map(|p| p.start..p.end)
            .collect::<Vec<_>>(),
        [0..3, 4..6, 8..10, 12..14]
    );
    assert!(read("naa", Mode::Line).is_none());
    assert_eq!(keys("na.a"), Vec::<&str>::from(["na", "a"]));
    assert_eq!(keys(".nu,iork."), Vec::<&str>::from(["nuiork"]));
    assert_eq!(
        keys("zoi gy. mi .gy."),
        Vec::<&str>::from(["zoi", "gy", "gy"])
    );
    assert_eq!(keys("naa"), Vec::<&str>::from([]));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn example_phrases_follow_the_printed_words() {
    let site = embedded_cll_site().unwrap();
    let targets = CuktaTargetFilter {
        sections: false,
        paragraphs: false,
        examples: true,
    };
    let mut errors = Vec::new();
    for (label, query, expected) in [
        ("Example 13.70", "pei", true),
        ("Example 13.70", "o'u", true),
        ("Example 13.70", "pei.o'u", true),
        ("Example 13.70", "pei o'u", true),
        ("Example 13.70", "peio'u", false),
        ("Example 14.30", "na.a", true),
        ("Example 14.30", "na .a", true),
        ("Example 14.30", "naa", false),
        ("Example 14.30", "klama djan", false),
        ("Example 14.30", ".djan. klama", false),
        ("Example 14.30", "la .djan. na", true),
        ("Example 8.29", "la .nuiork.", true),
        ("Example 8.29", "nu", false),
        ("Example 8.29", "iork", false),
        ("Example 6.85", "john", false),
        ("Example 19.49", "john", false),
        ("Example 19.49", "zoi gy", true),
        ("Example 19.49", "gy cu", true),
        ("Example 19.49", "gy gy", false),
        ("Example 19.52", "sku", false),
        ("Example 19.79", "gy", false),
        ("Example 22.4", "bra", false),
        ("Example 7.39", "b", false),
        ("Example 12.33", "b", false),
        ("Example 12.33", "balsoi", true),
        ("Example 12.34", "b", false),
        ("Example 2.10", "x", false),
        ("Example 3.16", "pu je nai ca je ba", true),
        ("Example 17.26", "a bu", true),
    ] {
        assert!(site.search_chunks.iter().any(|c| c.label == label));
        let mut skip = 0;
        let found = loop {
            let page = cukta_word_search_matches(
                site,
                query,
                CuktaSearchWindow::after(skip, MAX_CUKTA_RESULT_COUNT),
                targets,
            );
            if page.iter().any(|hit| hit.chunk.label == label) {
                break true;
            }
            if page.len() < MAX_CUKTA_RESULT_COUNT {
                break false;
            }
            skip += page.len();
        };
        if found != expected {
            errors.push((label, query, found));
        }
    }
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn phrases_preserve_order_duplicates_and_erased_words() {
    let readings = crate::search::ImportReadings::default();
    let tags = |lines: &[&str]| {
        let mut words = CllWordTags::default();
        for line in lines {
            readings.line(&mut words, line);
        }
        words
    };
    let words = tags(&["mi si do"]);
    assert!(words.contains("mi si"));
    assert!(words.contains("si do"));
    assert!(!words.contains("mi do"));
    assert!(!words.contains("mi mi"));
    assert!(!words.contains("mi # do"));
    let words = tags(&["mi", "do"]);
    assert!(!words.contains("mi do"));
    assert!(!words.contains("mi mi"));
    let words = tags(&["mi mi do"]);
    assert!(words.contains("mi mi"));
    let words = tags(&["la .djan."]);
    assert!(words.contains("djan"));
    assert!(words.contains(".djan."));
    assert!(words.contains("la djan"));
    assert!(!words.contains("ladjan"));
    let words = tags(&["pujenaicajeba"]);
    assert!(words.contains("pu je nai ca je ba"));
}

thread_local! {
    static LOOKUPS: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

#[requires(true)]
#[ensures(true)]
pub(super) fn check_lookup(mode: Mode, text: &str, cached: Option<&Option<Reading>>) {
    let Some((hits, misses)) = LOOKUPS.get() else {
        return;
    };
    if let Some(reading) = cached {
        assert_eq!(reading, &read(text, mode), "{mode:?} {text:?}");
        LOOKUPS.set(Some((hits + 1, misses)));
    } else {
        LOOKUPS.set(Some((hits, misses + 1)));
        eprintln!("uncached {mode:?} {text:?}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn imported_readings_match_the_reader() {
    LOOKUPS.set(Some((0, 0)));
    load_embedded_cll_site().unwrap();
    let (hits, misses) = LOOKUPS.take().unwrap();
    eprintln!("vendored lookups: {hits} hits, {misses} misses");
    assert!(hits > 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn phrase_window_counts_only_matching_examples() {
    let site = embedded_cll_site().unwrap();
    let targets = CuktaTargetFilter {
        sections: false,
        paragraphs: false,
        examples: true,
    };
    for (skip, expected) in ["Example 13.70", "Example 13.71", "Example 13.72"]
        .iter()
        .enumerate()
    {
        let page =
            cukta_word_search_matches(site, "pei o'u", CuktaSearchWindow::after(skip, 1), targets);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].rank, skip + 1);
        assert_eq!(page[0].chunk.label, *expected);
    }
    assert!(
        cukta_word_search_matches(site, "pei o'u", CuktaSearchWindow::after(3, 1), targets)
            .is_empty()
    );
}

use crate::visitor::{CllBlockVisitor, walk_block, walk_inline};
const SCRIPTS: [LojbanOrthography; 3] = [
    LojbanOrthography::Latin,
    LojbanOrthography::Cyrillic,
    LojbanOrthography::Zbalermorna,
];

#[invariant(true)]
struct Copies<'a> {
    chunks: &'a [CllSearchChunk],
    section: &'a CllSearchChunk,
    detail: Option<&'a CllSearchChunk>,
    misses: usize,
    checks: usize,
}

impl Copies<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn displayed(&mut self, kind: &str, render: impl Fn(CllTextContext) -> String) {
        let latin = render(CllTextContext::new(LojbanOrthography::Latin));
        for script in SCRIPTS {
            let shown = render(CllTextContext::new(script));
            self.check(kind, script, &latin, &shown);
            if kind == "rafsi" {
                self.check(
                    "bare",
                    script,
                    latin.trim_matches('-'),
                    shown.trim_matches('-'),
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn body(&mut self, body: &[CllInline], lojban: bool) {
        if lojban {
            self.displayed("line", |ctx| {
                inline_text_in_scope(
                    body,
                    ctx.with_scope(CllLanguageScope::lojban_if(true)),
                    &unlimited_text_scope(),
                )
            });
        } else {
            self.visit_inline_run(body);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn check(&mut self, kind: &str, script: LojbanOrthography, source: &str, text: &str) {
        for c in std::iter::once(self.section).chain(self.detail) {
            self.checks += 1;
            if !c.tagged_words.contains(text) {
                // A speaker, place or opaque body separates runs. The full line
                // cannot be a contiguous query, even when copied verbatim.
                if kind == "line"
                    && (crate::xml_space::split_plain_space(source)
                        .next()
                        .is_some_and(|label| matches!(label, "A:" | "B:"))
                        || crate::xml_space::split_plain_space(source)
                            .any(|s| CllPlace::parse(s).is_some())
                        || read(source, Mode::Line)
                            .is_some_and(|r| r.pieces.iter().any(|p| matches!(p.key, Key::Opaque))))
                {
                    eprintln!("boundary {script:?} {source:?}");
                    continue;
                }
                // Cyrillic display can lose a glide or hesitation distinction.
                // A different lexical reading cannot stand for the original one.
                if script == LojbanOrthography::Cyrillic
                    && matches!(kind, "term" | "line" | "table")
                    && c.tagged_words.contains(source)
                    && keys(source) != keys(text)
                {
                    eprintln!("different reading {source:?} {text:?}");
                    continue;
                }
                self.misses += 1;
                eprintln!("MISS {kind} {script:?} {} {text:?}", c.anchor_id);
            }
        }
    }
}

#[contract_trait]
impl CllBlockVisitor for Copies<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn visit_block(&mut self, block: &CllBlock) {
        match block {
            CllBlock::Paragraph { text, inlines, .. } if self.detail.is_none() => {
                self.detail = self.chunks.iter().find(|c| {
                    c.kind == CllSearchChunkKind::Paragraph
                        && c.section_id == self.section.section_id
                        && c.text == *text
                });
                self.visit_inline_run(inlines);
                self.detail = None;
            }
            CllBlock::InterlinearGloss { lines, .. } => {
                for line in lines {
                    match line {
                        CllInterlinearLine::Row { row } if row.kind.is_lojban() => {
                            self.displayed("line", |ctx| {
                                let (row, ctx) = row.for_render(ctx);
                                row.cells
                                    .iter()
                                    .map(|cell| {
                                        inline_text_in_scope(cell, ctx, &unlimited_text_scope())
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            })
                        }
                        CllInterlinearLine::Row { row } => {
                            for cell in &row.cells {
                                self.visit_inline_run(cell);
                            }
                        }
                        CllInterlinearLine::Note { note } => self.visit_inline_run(&note.inlines),
                    }
                }
            }
            CllBlock::Lojbanization { lines, .. } => {
                for line in lines {
                    self.body(&line.body, line.kind.is_lojban());
                    if let Some(comment) = &line.comment {
                        self.visit_inline_run(&comment.inlines);
                    }
                }
            }
            CllBlock::LujvoMaking { parts, .. } => {
                for part in parts {
                    if part.kind != CllLujvoPartKind::Rafsi {
                        self.body(&part.body, part.kind == CllLujvoPartKind::Jbo);
                    }
                    if let Some(comment) = &part.comment {
                        self.visit_inline_run(&comment.inlines);
                    }
                }
            }
            CllBlock::CmavoList {
                titles,
                headers,
                rows,
                ..
            } => {
                for line in titles.iter().chain(headers) {
                    self.visit_inline_run(line);
                }
                for cell in rows.iter().flatten() {
                    if cell.word_inlines().is_none() {
                        self.visit_inline_run(cell.inlines());
                    } else if !cell.valsi_words().is_empty()
                        || cell.inlines().iter().any(|i| {
                            matches!(
                                i,
                                CllInline::Link {
                                    kind: CllLinkKind::Dictionary,
                                    ..
                                } | CllInline::LanguageSpan {
                                    kind: CllLanguageSpanKind::MarkedValsi,
                                    ..
                                }
                            )
                        })
                    {
                        self.displayed("table", |ctx| {
                            cmavo_list_cell_text_in_scope(cell, ctx, &unlimited_text_scope())
                        });
                    }
                }
            }
            CllBlock::Media { .. } => {}
            _ => walk_block(self, block),
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn visit_inline(&mut self, inline: &CllInline) {
        // Prose jbophrase alone marks layout. Descend to any explicit citations.
        if self
            .detail
            .is_some_and(|c| c.kind == CllSearchChunkKind::Example)
        {
            // The gloss and translation of an example supply no citations.
            return;
        }
        let kind = match inline {
            CllInline::LanguageSpan {
                kind:
                    CllLanguageSpanKind::Phrase {
                        role: Some(CllPhraseRole::CitedForm),
                    },
                ..
            } => "cited",
            CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::Phrase { role: None },
                language: Some(lang),
                ..
            } if lang.is_lojban() => "phrase",
            CllInline::LanguageSpan {
                kind: CllLanguageSpanKind::MarkedValsi | CllLanguageSpanKind::WordGroup,
                ..
            }
            | CllInline::Link {
                kind: CllLinkKind::Dictionary,
                ..
            } => "term",
            CllInline::Link {
                kind: CllLinkKind::Rafsi,
                ..
            } => "rafsi",
            _ => return walk_inline(self, inline),
        };
        self.displayed(kind, |ctx| {
            inline_text_in_scope(std::slice::from_ref(inline), ctx, &unlimited_text_scope())
        });
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn copied_book_sources() {
    let site = embedded_cll_site().unwrap();
    let chunks = &site.search_chunks;
    let mut total = 0;
    let mut misses = 0;
    for section in chunks
        .iter()
        .filter(|c| c.kind == CllSearchChunkKind::Section)
    {
        let mut copies = Copies {
            chunks,
            section,
            detail: None,
            misses: 0,
            checks: 0,
        };
        copies.visit_blocks(&site.sections_by_id[&section.section_id].blocks);
        for chunk in chunks
            .iter()
            .filter(|c| c.kind == CllSearchChunkKind::Example && c.section_id == section.section_id)
        {
            let ex = &site.examples_by_id[&chunk.anchor_id];
            copies.detail = Some(chunk);
            if let [CllBlock::Paragraph { inlines, .. }] = ex.blocks.as_slice() {
                match inlines.as_slice() {
                    [CllInline::Text(shown)] => {
                        // This Latin-only display combines pronunciations and English
                        // with the Lojban. Use the line boundaries to select its text.
                        for line in ex.lojban.lines() {
                            let printed = shown.matches(line).next().expect("printed Lojban line");
                            copies.check("line", LojbanOrthography::Latin, printed, printed);
                        }
                    }
                    [
                        CllInline::LanguageSpan {
                            kind: CllLanguageSpanKind::JboPhrase,
                            ..
                        },
                    ] => copies.displayed("line", |ctx| {
                        inline_text_in_scope(inlines, ctx, &unlimited_text_scope())
                    }),
                    _ => assert!(ex.lojban.is_empty(), "unhandled paragraph {}", ex.label),
                }
            } else {
                copies.visit_blocks(&ex.blocks);
            }
        }
        total += copies.checks;
        misses += copies.misses;
    }
    eprintln!("checked {total}, missed {misses}");
    assert!(total > 0);
    assert_eq!(misses, 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn copied_citations_and_pairs() {
    let site = embedded_cll_site().unwrap();
    for (id, phrase) in [
        ("section-tcita", "mi morsi ba'o le nu mi jmive"),
        ("section-changes-tenses", "mi morsi ba'o le nu mi jmive"),
        ("section-oddball-orthographies", "do .io .ui"),
        ("section-quantified-descriptions", "ci bakni"),
        ("section-pro-sumti", "su'o da"),
        ("section-eliding-ke-kehe", "se gleki"),
    ] {
        let mut hits = 0;
        for c in site.search_chunks.iter().filter(|c| {
            c.section_id == id
                && (c.kind == CllSearchChunkKind::Section
                    || (c.kind == CllSearchChunkKind::Paragraph
                        && c.text.contains(phrase)
                        && (phrase != "se gleki" || c.text.contains("more enjoyable"))))
        }) {
            assert!(c.tagged_words.contains(phrase), "{id} {phrase}");
            for pair in phrase
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
            {
                assert!(c.tagged_words.contains(&pair.join(" ")));
            }
            hits += 1;
        }
        assert_eq!(
            hits,
            if id == "section-oddball-orthographies" {
                1
            } else {
                2
            }
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn printed_brackets_and_breaks() {
    let site = embedded_cll_site().unwrap();
    for (num, text, expected) in [
        ("14.55", "zarci vau", true),
        ("14.56", "zarci vau", true),
        ("14.56", "vau vau", true),
        ("17.26", "a bu boi", true),
        ("17.26", "boi dunda", true),
        ("17.27", "ro boi prenu", true),
        ("7.39", "zarci mi", false),
        ("12.34", "sonci gi'e", false),
        ("19.49", "gy gy", false),
        ("22.4", "bra", false),
        ("22.4", "ra'oi cu", false),
    ] {
        let c = site
            .search_chunks
            .iter()
            .find(|c| c.label == format!("Example {num}"))
            .unwrap();
        assert_eq!(c.tagged_words.contains(text), expected, "{num} {text}");
        assert!(!c.tagged_words.contains("[") && !c.tagged_words.contains("]"));
    }
    assert_eq!(
        serde_json::to_string(&site.examples_by_id["c22e2d4"].blocks)
            .unwrap()
            .matches(r#""target":"bra""#)
            .count(),
        2
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn copied_rafsi() {
    let site = embedded_cll_site().unwrap();
    for (word, other) in [("-nar-", "nal"), ("-nal-", "nar"), ("-ger-", "zda")] {
        let c = site
            .search_chunks
            .iter()
            .find(|c| c.kind == CllSearchChunkKind::Paragraph && c.text.contains(word))
            .unwrap();
        for script in SCRIPTS {
            let shown = jbotci_orthography::display_lojban_text(script, word);
            assert!(c.tagged_words.contains(&shown), "{shown}");
            assert!(c.tagged_words.contains(shown.trim_matches('-')));
        }
        assert!(!c.tagged_words.contains(&word[2..4]));
        assert!(
            !c.tagged_words
                .contains(&format!("{} {other}", word.trim_matches('-')))
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn copied_literals_reject_wrapped_keys() {
    for (kind, text) in [("Book", " mi"), ("Rule", "/KU#/"), ("Rafsi", "-nar-")] {
        let tags = serde_json::json!({"runs":[],"literals":[{(kind):text}]});
        assert!(
            serde_json::from_value::<CllWordTags>(tags).is_err(),
            "{kind}"
        );
    }
}
