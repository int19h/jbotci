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
