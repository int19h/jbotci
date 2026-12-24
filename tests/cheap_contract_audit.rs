//! Cheap contracts on the recognition path must not scan the input.
//!
//! Cheap `bityzba` contracts (`requires`, `ensures` and `invariant`) run in
//! release builds. #1253 makes the work of one morphology request linear in
//! its length, and the recognition search calls many of its functions once
//! for each word start. A cheap contract there that walks the rest of the
//! input runs a quadratic number of steps in release builds, and the
//! `RequestWork` counters of the linear gates do not count that work. Review
//! R1-H1 of #1253 found four such contracts.
//!
//! This audit reads the cheap contracts of the recognition modules of
//! `jbotci-morphology`: `grammar` and `segment` and every module that they
//! declare, except the modules marked `#[cfg(test)]`. In each contract it finds
//! the calls of the methods in `WALKING_METHODS`, which can walk a whole
//! collection, and the first name of the receiver of each call. A receiver
//! that starts at `ret` reads the result of the body, which the body itself
//! built. A receiver that is an upper-case constant has a fixed size. The
//! audit accepts both. Every other receiver must be in `ALLOWED_SCANS` with
//! the reason why it is small or why the function runs only a few times.
//!
//! The audit reads the source text, so it has gaps. It does not see work
//! inside a function that the contract calls, a comparison of two slices
//! with `==`, or a `ret` that is a view of the input. It also misses walking
//! methods outside `WALKING_METHODS` (such as `fold`, `max` and `is_ascii`),
//! it lets one allowed receiver cover every scan of that receiver in the same
//! item, and it reads no crate other than `jbotci-morphology` (for example,
//! not `jbotci-jvozba`). Review must still look for those.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use bityzba_contract_syntax::bityzba_attribute_name;
use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// The methods that can walk a whole slice, string or iterator.
const WALKING_METHODS: &[&str] = &[
    "all",
    "any",
    "chunks",
    "collect",
    "contains",
    "count",
    "ends_with",
    "filter",
    "find",
    "into_iter",
    "iter",
    "nth",
    "position",
    "rposition",
    "starts_with",
    "sum",
    "to_owned",
    "to_string",
    "to_vec",
    "windows",
];

/// The cheap contracts that scan a receiver other than `ret` or a constant.
/// Each key is `path:item:receiver`.
const ALLOWED_SCANS: &[(&str, &str)] = &[
    (
        "crates/jbotci-morphology/src/grammar.rs:RecoveryDeepSnapshot:warnings",
        "Only the expensive contracts build this snapshot (recovery_deep_snapshot).",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:Segmenter::new:input",
        "The function runs once for each request, and the scan reads that request once.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:Segmenter::push_ignored_characters_advice:self",
        "The function runs once for each request, and the scan reads that request once.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:find_nth_matching_word_index:class",
        "Each class is one fixed selma'o class from Selmaho::ALL.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:previous_word_skipping_y_index:acc",
        "The scan reads the run of y words after the result, which the body walks to find it.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:NormalizedCharEvent:text",
        "The text is the normalization of one Zbalermorna character.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:append_brivla_onset_ends_unsorted:ends",
        "The vector is new for each call and holds the few onset or nucleus ends of one position.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:append_parse_nucleus_ends:ends",
        "The vector is new for each call and holds the few onset or nucleus ends of one position.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:append_parse_onset_ends:ends",
        "The vector is new for each call and holds the few onset or nucleus ends of one position.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:apply_pronunciation_coda:chars",
        "The scan reads the letters of one finished word, which the body also reads.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:fresh_lujvo_part_ranges:ranges",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:initial_rafsi_ranges:ranges",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:lujvo_core_part_ranges_until:ranges",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:lujvo_ranges_to_parts:ranges",
        "The body turns each of these ranges into a part, so the scan reads no more than the body.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:mark_pronunciation_glides:chars",
        "The scan reads the letters of one finished word, which the body also reads.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:normalize_source_chars_checked:chars",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:normalize_source_chars_with_mode:chars",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:normalize_word_checked_with_options:text",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:normalize_zbalermorna_shorthand_payload:text",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:normalize_zbalermorna_text:text",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:parse_previous_pronunciation_coda:chars",
        "The scan reads the letters of one finished word, which the body also reads.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:parse_previous_pronunciation_coda:syllables",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:pronunciation_chars:chars",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:pronunciation_consonantal_syllables:syllables",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:pronunciation_original_text:chars",
        "The scan reads the letters of one finished word, which the body also reads.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:pronunciation_syllable_texts:syllables",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:push_rafsi_with_optional_r_hyphen:ends",
        "The scan reads only the ends that this call added.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:split_pronunciation_after_nuclei:chars",
        "The scan reads the letters of one finished word, which the body also reads.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:split_pronunciation_onset:nucleus",
        "The nucleus is at most a few letters of one syllable.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:strict_pronunciation_syllable_texts:chars",
        "The scan reads the letters of one finished word, which the body also reads.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:strict_pronunciation_syllable_texts:syllables",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment/nucleus.rs:PenultimateEnds:ends",
        "The array holds at most MAX_PENULTIMATE_ENDS ends.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/plan.rs:RafsiPlan:pieces",
        "The constructor builds these pieces, which are the rafsi of one word.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/reader.rs:NameSearchFrame:proposals",
        "The proposals are the layouts of one start. name_proposals gives at most one final, one extended and two hyphen choices for each of at most six ordinary ends, so at most 14 layouts.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/reader.rs:OwnedRafsiPlan:pieces",
        "The constructor builds these pieces, which are the rafsi of one word.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/reader.rs:parse_name_rafsi_plans:plans",
        "The scan reads the result that the body built, so it reads no more than the body wrote.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/search.rs:RafsiSelection:candidate",
        "The roles are a few values of RafsiFormKind.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/search.rs:SuffixBuffer::push_front:text",
        "The text is one rafsi or hyphen of at most a few letters, which the body copies.",
    ),
];

#[test]
#[requires(true)]
#[ensures(true)]
fn cheap_recognition_contracts_scan_only_allowed_data() {
    let found = cheap_contract_scans();
    let allowed = allowed_scan_keys();

    let unexpected = found
        .iter()
        .filter(|(key, _)| !allowed.contains(*key))
        .map(|(key, contract)| format!("{key}\n    {contract}"))
        .collect::<Vec<_>>();
    let stale = allowed
        .iter()
        .filter(|key| !found.contains_key(*key))
        .cloned()
        .collect::<Vec<_>>();

    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "cheap contracts that scan data, not on the allowlist:\n{}\n\nstale allowlist entries:\n{}",
        unexpected.join("\n"),
        stale.join("\n"),
    );
}

/// A turbofish between a method name and its arguments still marks a scan,
/// and a turbofish earlier in the chain does not hide the receiver.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_turbofish_call_is_a_scan_of_its_receiver() {
    let cases = [
        ("items.collect::<Vec<_>>()", "items"),
        ("text.chars().sum::<usize>()", "text"),
        (
            "chars.get(0).map::<u8, fn(&char) -> u8>(f).iter().all(g)",
            "chars",
        ),
        ("ret.collect::<Vec<_>>()", ""),
    ];
    for (expression, expected) in cases {
        let mut receivers = BTreeSet::new();
        walking_receivers(
            expression.parse().expect("the case is Rust"),
            &mut receivers,
        );
        let expected = BTreeSet::from_iter((!expected.is_empty()).then(|| expected.to_owned()));
        assert_eq!(receivers, expected, "{expression}");
    }
}

#[requires(true)]
#[ensures(ret.len() == ALLOWED_SCANS.len())]
fn allowed_scan_keys() -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for (key, reason) in ALLOWED_SCANS {
        assert!(!key.is_empty(), "scan allowlist key must not be empty");
        assert!(
            !reason.is_empty(),
            "scan allowlist reason must not be empty"
        );
        assert!(
            keys.insert((*key).to_owned()),
            "duplicate scan allowlist key: {key}",
        );
    }
    keys
}

/// Every scan in a cheap contract of the recognition modules, by key, with
/// the text of one contract that has it.
#[requires(true)]
#[ensures(true)]
fn cheap_contract_scans() -> BTreeMap<String, String> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source_root = workspace.join("crates/jbotci-morphology/src");
    let mut scans = BTreeMap::new();
    for module in ["grammar", "segment"] {
        scan_module_file(
            workspace,
            &source_root.join(format!("{module}.rs")),
            &mut scans,
        );
    }
    scans
}

/// Scan the module in `file` and every module that it declares in another
/// file, except test modules. The crate uses no `#[path]` attribute, so the
/// file of `mod name;` in `parent.rs` is `parent/name.rs`.
#[requires(file.extension().is_some_and(|ext| ext == "rs"))]
#[ensures(true)]
fn scan_module_file(workspace: &Path, file: &Path, scans: &mut BTreeMap<String, String>) {
    let relative = file
        .strip_prefix(workspace)
        .expect("module file should be under the workspace")
        .to_string_lossy()
        .replace('\\', "/");
    let source = fs::read_to_string(file).expect("Rust source should be readable");
    let parsed = syn::parse_file(&source).expect("Rust source should parse");
    scan_items(&relative, "", &parsed.items, scans);
    let directory = file.with_extension("");
    for item in &parsed.items {
        if let syn::Item::Mod(module) = item
            && module.content.is_none()
            && !is_test_only(&module.attrs)
        {
            scan_module_file(
                workspace,
                &directory.join(format!("{}.rs", module.ident)),
                scans,
            );
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn scan_items(path: &str, prefix: &str, items: &[syn::Item], scans: &mut BTreeMap<String, String>) {
    for item in items {
        match item {
            syn::Item::Fn(function) => {
                let name = format!("{prefix}{}", function.sig.ident);
                scan_attributes(path, &name, &function.attrs, scans);
            }
            syn::Item::Struct(structure) => {
                let name = format!("{prefix}{}", structure.ident);
                scan_attributes(path, &name, &structure.attrs, scans);
            }
            syn::Item::Enum(enumeration) => {
                let name = format!("{prefix}{}", enumeration.ident);
                scan_attributes(path, &name, &enumeration.attrs, scans);
            }
            syn::Item::Impl(implementation) => {
                let owner = match implementation.self_ty.as_ref() {
                    syn::Type::Path(owner) => owner
                        .path
                        .segments
                        .last()
                        .map_or_else(String::new, |segment| segment.ident.to_string()),
                    _ => String::new(),
                };
                for member in &implementation.items {
                    if let syn::ImplItem::Fn(function) = member {
                        let name = format!("{prefix}{owner}::{}", function.sig.ident);
                        scan_attributes(path, &name, &function.attrs, scans);
                    }
                }
            }
            syn::Item::Trait(definition) => {
                for member in &definition.items {
                    if let syn::TraitItem::Fn(function) = member {
                        let name = format!("{prefix}{}::{}", definition.ident, function.sig.ident);
                        scan_attributes(path, &name, &function.attrs, scans);
                    }
                }
            }
            syn::Item::Mod(module) if !is_test_only(&module.attrs) => {
                if let Some((_, inner)) = &module.content {
                    let prefix = format!("{prefix}{}::", module.ident);
                    scan_items(path, &prefix, inner, scans);
                }
            }
            _ => {}
        }
    }
}

/// Whether the attributes include `#[cfg(test)]`.
#[requires(true)]
#[ensures(true)]
fn is_test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .parse_args::<syn::Ident>()
                .is_ok_and(|argument| argument == "test")
    })
}

#[requires(true)]
#[ensures(true)]
fn scan_attributes(
    path: &str,
    item: &str,
    attrs: &[syn::Attribute],
    scans: &mut BTreeMap<String, String>,
) {
    for attribute in attrs {
        let Some(name) = bityzba_attribute_name(attribute.path()) else {
            continue;
        };
        if !matches!(
            name.to_string().as_str(),
            "requires" | "ensures" | "invariant"
        ) {
            continue;
        }
        let syn::Meta::List(list) = &attribute.meta else {
            continue;
        };
        let mut receivers = BTreeSet::new();
        walking_receivers(list.tokens.clone(), &mut receivers);
        for receiver in receivers {
            scans
                .entry(format!("{path}:{item}:{receiver}"))
                .or_insert_with(|| list.tokens.to_string());
        }
    }
}

/// Add the first name of the receiver of each walking method call in
/// `tokens`, other than `ret` and upper-case constants.
#[requires(true)]
#[ensures(true)]
fn walking_receivers(tokens: TokenStream, receivers: &mut BTreeSet<String>) {
    let tokens = tokens.into_iter().collect::<Vec<_>>();
    for (index, token) in tokens.iter().enumerate() {
        if let TokenTree::Group(group) = token {
            walking_receivers(group.stream(), receivers);
        }
        // A turbofish such as `::<Vec<_>>` can stand between the name and
        // the arguments, as in `.collect::<Vec<_>>()`.
        let is_walking_call = matches!(token, TokenTree::Punct(dot) if dot.as_char() == '.')
            && matches!(tokens.get(index + 1), Some(TokenTree::Ident(method))
                if WALKING_METHODS.contains(&method.to_string().as_str()))
            && matches!(tokens.get(turbofish_end(&tokens, index + 2)), Some(TokenTree::Group(arguments))
                if arguments.delimiter() == Delimiter::Parenthesis);
        if !is_walking_call {
            continue;
        }
        let receiver = receiver_root(&tokens[..index]);
        let accepted = receiver == "ret"
            || receiver.chars().all(|letter| {
                letter.is_ascii_uppercase() || letter.is_ascii_digit() || letter == '_'
            });
        if !accepted {
            receivers.insert(receiver);
        }
    }
}

/// The first name of the method chain that ends the token list, such as
/// `chars` in `chars[start..]` or `self` in `self.text.stripped`. A path
/// such as `Selmaho::ALL` gives its last name. A chain that starts with a
/// group gives `(group)`.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn receiver_root(tokens: &[TokenTree]) -> String {
    let mut root = None;
    let mut index = tokens.len();
    while index > 0 {
        match &tokens[index - 1] {
            TokenTree::Group(group)
                if matches!(
                    group.delimiter(),
                    Delimiter::Bracket | Delimiter::Parenthesis
                ) =>
            {
                root = None;
                index -= 1;
            }
            TokenTree::Punct(close) if close.as_char() == '>' => {
                // The turbofish of a method name, as in `.map::<T, _>(f)`.
                match turbofish_start(tokens, index) {
                    Some(start) => index = start,
                    None => break,
                }
            }
            TokenTree::Ident(name) => {
                root = Some(name.to_string());
                index -= 1;
                // A name continues the chain only after `.` or `::`.
                match tokens.get(index.wrapping_sub(1)) {
                    Some(TokenTree::Punct(dot)) if index > 0 && dot.as_char() == '.' => {
                        index -= 1;
                    }
                    Some(TokenTree::Punct(colon)) if index > 1 && colon.as_char() == ':' => {
                        // Keep the last name of a path, which names the constant.
                        return root.expect("a name was read");
                    }
                    _ => break,
                }
            }
            _ => break,
        }
    }
    root.unwrap_or_else(|| "(group)".to_owned())
}

/// The index after the turbofish `::<...>` that starts at `at`, or `at` when
/// no turbofish starts there. The `>` of an arrow `->` does not close an
/// angle bracket.
#[requires(at <= tokens.len())]
#[ensures(ret >= at && ret <= tokens.len())]
fn turbofish_end(tokens: &[TokenTree], at: usize) -> usize {
    let punct = |index: usize| match tokens.get(index) {
        Some(TokenTree::Punct(punct)) => Some(punct.as_char()),
        _ => None,
    };
    if punct(at) != Some(':') || punct(at + 1) != Some(':') || punct(at + 2) != Some('<') {
        return at;
    }
    let mut depth = 0_usize;
    for index in at + 2..tokens.len() {
        match punct(index) {
            Some('<') => depth += 1,
            Some('>') if index == 0 || punct(index - 1) != Some('-') => {
                depth -= 1;
                if depth == 0 {
                    return index + 1;
                }
            }
            _ => {}
        }
    }
    at
}

/// The index of the first `:` of the turbofish `::<...>` that ends just
/// before `end`, or `None` when no turbofish ends there.
#[requires(end <= tokens.len())]
#[ensures(ret.is_none_or(|start| start + 3 < end && turbofish_end(tokens, start) == end))]
fn turbofish_start(tokens: &[TokenTree], end: usize) -> Option<usize> {
    let punct = |index: usize| match tokens.get(index) {
        Some(TokenTree::Punct(punct)) => Some(punct.as_char()),
        _ => None,
    };
    let mut depth = 0_usize;
    for index in (0..end).rev() {
        match punct(index) {
            Some('>') if index == 0 || punct(index - 1) != Some('-') => depth += 1,
            Some('<') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (index >= 2
                        && punct(index - 2) == Some(':')
                        && punct(index - 1) == Some(':'))
                    .then(|| index - 2);
                }
            }
            _ => {}
        }
        if depth == 0 {
            return None;
        }
    }
    None
}
