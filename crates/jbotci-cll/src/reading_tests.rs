use super::reading::*;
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
