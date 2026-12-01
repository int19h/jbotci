//! Cheap drift check ensuring deep recursive model types (and wrappers holding
//! them) are deserialized only through `serde_stacker`
//! (`jbotci_tree::deserialize_json_*` or `serde_stacker::Deserializer`), and
//! that `jbotci_tree::deserialize_json_{str,slice}` does not decode bare
//! `serde_json::Value` instead of `GuardedJsonValue`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use quote::ToTokens;
use syn::visit::{self, Visit};
use walkdir::WalkDir;

const MODEL_CRATE_PREFIXES: &[&str] = &[
    "crates/jbotci-tree/",
    "crates/jbotci-morphology/",
    "crates/jbotci-syntax/",
];

const SERDE_SUPPORT_PATH: &str = "crates/jbotci-tree/src/serde_support.rs";

const DEEP_MODEL_TYPE_NAMES: &[&str] = &[
    "BracketSourceFragment",
    "Chain",
    "GentufaBracketFragment",
    "LujvoPart",
    "LujvoPartData",
    "Recovered",
    "RecoveredPrefix",
    "ReplacementQuoteRun",
    "ReplacementQuoteRunData",
    "ReplacementQuoteWord",
    "ReplacementQuoteWordData",
    "SyntaxRecoveryItem",
    "SyntaxRecoveryItemData",
    "SyntaxWarning",
    "SyntaxWarningData",
    "Token",
    "Verbatim",
    "VerbatimData",
    "WithFreeModifiers",
    "WithIndicators",
    "WithIndicatorsData",
    "Word",
    "WordData",
    "WordLike",
    "WordLikeData",
];

/// Wrappers that embed `GentufaBracketFragment` flattened to depth 2 and
/// deliberately decode with `serde_json`'s default 128-level recursion limit
/// (see `crates/jbotci-ui/src/layout.rs::decode_compute_response`).
const FLATTENED_DEPTH_BOUNDED_WRAPPERS: &[&str] = &["GentufaWebResult", "WebComputeResponse"];

#[invariant(true)]
struct TypeDefCollector {
    defs: BTreeMap<String, BTreeSet<String>>,
}

#[requires(true)]
#[ensures(true)]
fn collect_type_idents(ty: &syn::Type, out: &mut BTreeSet<String>) {
    let mut stack = vec![ty];
    while let Some(current) = stack.pop() {
        match current {
            syn::Type::Path(type_path) => {
                for segment in &type_path.path.segments {
                    out.insert(segment.ident.to_string());
                    if let syn::PathArguments::AngleBracketed(args) = &segment.arguments {
                        for arg in &args.args {
                            if let syn::GenericArgument::Type(inner) = arg {
                                stack.push(inner);
                            }
                        }
                    }
                }
                if let Some(qself) = &type_path.qself {
                    stack.push(&qself.ty);
                }
            }
            syn::Type::Reference(type_ref) => stack.push(&type_ref.elem),
            syn::Type::Slice(type_slice) => stack.push(&type_slice.elem),
            syn::Type::Array(type_array) => stack.push(&type_array.elem),
            syn::Type::Tuple(type_tuple) => stack.extend(type_tuple.elems.iter()),
            syn::Type::Paren(type_paren) => stack.push(&type_paren.elem),
            syn::Type::Group(type_group) => stack.push(&type_group.elem),
            syn::Type::Ptr(type_ptr) => stack.push(&type_ptr.elem),
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for TypeDefCollector {
    #[requires(true)]
    #[ensures(true)]
    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let entry = self.defs.entry(item.ident.to_string()).or_default();
        for field in &item.fields {
            collect_type_idents(&field.ty, entry);
        }
        visit::visit_item_struct(self, item);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        let entry = self.defs.entry(item.ident.to_string()).or_default();
        for variant in &item.variants {
            for field in &variant.fields {
                collect_type_idents(&field.ty, entry);
            }
        }
        visit::visit_item_enum(self, item);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        let entry = self.defs.entry(item.ident.to_string()).or_default();
        collect_type_idents(&item.ty, entry);
        visit::visit_item_type(self, item);
    }
}

#[requires(true)]
#[ensures(true)]
fn is_seed_deep_model_ident(ident: &str) -> bool {
    DEEP_MODEL_TYPE_NAMES.contains(&ident)
        || ident == "generated_model"
        || (ident.len() > "Syntax".len() && ident.ends_with("Syntax"))
}

#[requires(true)]
#[ensures(true)]
fn compute_deep_model_types(defs: &BTreeMap<String, BTreeSet<String>>) -> BTreeSet<String> {
    let mut deep: BTreeSet<String> = DEEP_MODEL_TYPE_NAMES
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    for name in defs.keys() {
        if is_seed_deep_model_ident(name) {
            deep.insert(name.clone());
        }
    }
    loop {
        let mut changed = false;
        for (name, referenced) in defs {
            if FLATTENED_DEPTH_BOUNDED_WRAPPERS.contains(&name.as_str()) || deep.contains(name) {
                continue;
            }
            if referenced
                .iter()
                .any(|ident| is_seed_deep_model_ident(ident) || deep.contains(ident))
            {
                deep.insert(name.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    deep
}

#[invariant(true)]
struct AuditVisitor<'a> {
    rel_path: &'a str,
    is_model_crate: bool,
    deep_types: &'a BTreeSet<String>,
    imports_serde_json_decode: bool,
    in_deserialize_impl: bool,
    enclosing_return_is_deep: bool,
    enclosing_let_is_deep: bool,
    enclosing_return_is_raw_json_value: bool,
    enclosing_let_is_raw_json_value: bool,
    violations: Vec<String>,
}

#[requires(true)]
#[ensures(true)]
fn is_deep_model_ident(ident: &str, deep_types: &BTreeSet<String>) -> bool {
    is_seed_deep_model_ident(ident) || deep_types.contains(ident)
}

#[requires(true)]
#[ensures(true)]
fn path_mentions_deep_model(path: &syn::Path, deep_types: &BTreeSet<String>) -> bool {
    path.segments.iter().any(|segment| {
        if is_deep_model_ident(&segment.ident.to_string(), deep_types) {
            return true;
        }
        if let syn::PathArguments::AngleBracketed(args) = &segment.arguments {
            return args.args.iter().any(|arg| match arg {
                syn::GenericArgument::Type(ty) => type_mentions_deep_model(ty, deep_types),
                _ => false,
            });
        }
        false
    })
}

#[requires(true)]
#[ensures(true)]
fn type_mentions_deep_model(ty: &syn::Type, deep_types: &BTreeSet<String>) -> bool {
    let mut stack = vec![ty];
    while let Some(current) = stack.pop() {
        match current {
            syn::Type::Path(type_path) => {
                if path_mentions_deep_model(&type_path.path, deep_types) {
                    return true;
                }
                if let Some(qself) = &type_path.qself {
                    stack.push(&qself.ty);
                }
            }
            syn::Type::Reference(type_ref) => stack.push(&type_ref.elem),
            syn::Type::Slice(type_slice) => stack.push(&type_slice.elem),
            syn::Type::Array(type_array) => stack.push(&type_array.elem),
            syn::Type::Tuple(type_tuple) => stack.extend(type_tuple.elems.iter()),
            syn::Type::Paren(type_paren) => stack.push(&type_paren.elem),
            syn::Type::Group(type_group) => stack.push(&type_group.elem),
            syn::Type::Ptr(type_ptr) => stack.push(&type_ptr.elem),
            _ => {}
        }
    }
    false
}

#[requires(true)]
#[ensures(true)]
fn path_mentions_raw_json_value(path: &syn::Path) -> bool {
    let last_is_value = path
        .segments
        .last()
        .is_some_and(|segment| segment.ident == "Value");
    let mentions_non_json_value = path
        .segments
        .iter()
        .any(|segment| matches!(segment.ident.to_string().as_str(), "toml" | "TreeValue"));
    if last_is_value && !mentions_non_json_value {
        return true;
    }
    path.segments.iter().any(|segment| {
        if let syn::PathArguments::AngleBracketed(args) = &segment.arguments {
            return args.args.iter().any(|arg| match arg {
                syn::GenericArgument::Type(ty) => type_mentions_raw_json_value(ty),
                _ => false,
            });
        }
        false
    })
}

#[requires(true)]
#[ensures(true)]
fn type_mentions_raw_json_value(ty: &syn::Type) -> bool {
    let mut stack = vec![ty];
    while let Some(current) = stack.pop() {
        match current {
            syn::Type::Path(type_path) => {
                if path_mentions_raw_json_value(&type_path.path) {
                    return true;
                }
                if let Some(qself) = &type_path.qself {
                    stack.push(&qself.ty);
                }
            }
            syn::Type::Reference(type_ref) => stack.push(&type_ref.elem),
            syn::Type::Slice(type_slice) => stack.push(&type_slice.elem),
            syn::Type::Array(type_array) => stack.push(&type_array.elem),
            syn::Type::Tuple(type_tuple) => stack.extend(type_tuple.elems.iter()),
            syn::Type::Paren(type_paren) => stack.push(&type_paren.elem),
            syn::Type::Group(type_group) => stack.push(&type_group.elem),
            syn::Type::Ptr(type_ptr) => stack.push(&type_ptr.elem),
            _ => {}
        }
    }
    false
}

#[requires(true)]
#[ensures(true)]
fn expr_uses_serde_stacker(expr: &syn::Expr) -> bool {
    let tokens = expr.to_token_stream().to_string();
    tokens.contains("serde_stacker")
}

#[requires(true)]
#[ensures(true)]
fn path_tail_two(path: &syn::Path) -> (Option<String>, Option<String>) {
    let len = path.segments.len();
    let last = len
        .checked_sub(1)
        .map(|i| path.segments[i].ident.to_string());
    let prev = len
        .checked_sub(2)
        .map(|i| path.segments[i].ident.to_string());
    (prev, last)
}

#[requires(true)]
#[ensures(true)]
fn use_tree_imports_serde_json_decode(tree: &syn::UseTree, in_serde_json: bool) -> bool {
    let mut stack = vec![(tree, in_serde_json)];
    while let Some((current, under_serde_json)) = stack.pop() {
        match current {
            syn::UseTree::Path(path) => {
                let next_under = under_serde_json || path.ident == "serde_json";
                stack.push((&path.tree, next_under));
            }
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    stack.push((item, under_serde_json));
                }
            }
            syn::UseTree::Name(name) if under_serde_json => {
                if matches!(
                    name.ident.to_string().as_str(),
                    "from_str" | "from_slice" | "from_reader" | "from_value" | "Deserializer"
                ) {
                    return true;
                }
            }
            syn::UseTree::Rename(rename) if under_serde_json => {
                if matches!(
                    rename.ident.to_string().as_str(),
                    "from_str" | "from_slice" | "from_reader" | "from_value" | "Deserializer"
                ) {
                    return true;
                }
            }
            syn::UseTree::Glob(_) if under_serde_json => return true,
            _ => {}
        }
    }
    false
}

#[requires(true)]
#[ensures(true)]
fn is_direct_serde_json_decode_call(path: &syn::Path, imports_serde_json_decode: bool) -> bool {
    let (prev, last) = path_tail_two(path);
    let under_serde_json = path
        .segments
        .iter()
        .any(|segment| segment.ident == "serde_json");
    match (prev.as_deref(), last.as_deref()) {
        (_, Some("from_str" | "from_slice" | "from_reader" | "from_value")) if under_serde_json => {
            true
        }
        (None, Some("from_str" | "from_slice" | "from_reader" | "from_value"))
            if imports_serde_json_decode =>
        {
            true
        }
        (Some("Deserializer"), Some("from_str" | "from_slice" | "from_reader")) => {
            imports_serde_json_decode || under_serde_json
        }
        _ => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_deserialize_json_helper_call(path: &syn::Path) -> bool {
    let (_, last) = path_tail_two(path);
    matches!(
        last.as_deref(),
        Some("deserialize_json_str" | "deserialize_json_slice")
    )
}

#[requires(true)]
#[ensures(true)]
fn is_direct_type_deserialize_call(
    func_path: &syn::ExprPath,
    deep_types: &BTreeSet<String>,
) -> Option<bool> {
    let path = &func_path.path;
    let (prev, last) = path_tail_two(path);
    if last.as_deref() != Some("deserialize") {
        return None;
    }
    if let Some(qself) = &func_path.qself {
        return Some(type_mentions_deep_model(&qself.ty, deep_types));
    }
    if matches!(
        prev.as_deref(),
        Some("Deserialize" | "DeserializeSeed" | "de")
    ) {
        return None;
    }
    Some(path_mentions_deep_model(path, deep_types))
}

#[requires(true)]
#[ensures(true)]
fn is_serde_deserialize_impl(item: &syn::ItemImpl) -> bool {
    item.trait_.as_ref().is_some_and(|(_, path, _)| {
        path.segments
            .last()
            .is_some_and(|segment| segment.ident == "Deserialize")
    })
}

impl<'ast> Visit<'ast> for AuditVisitor<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if use_tree_imports_serde_json_decode(&item.tree, false) {
            self.imports_serde_json_decode = true;
        }
        visit::visit_item_use(self, item);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let prev = self.in_deserialize_impl;
        if is_serde_deserialize_impl(item) {
            self.in_deserialize_impl = true;
        }
        visit::visit_item_impl(self, item);
        self.in_deserialize_impl = prev;
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        let prev_ret = self.enclosing_return_is_deep;
        let prev_let = self.enclosing_let_is_deep;
        let prev_ret_val = self.enclosing_return_is_raw_json_value;
        let prev_let_val = self.enclosing_let_is_raw_json_value;
        self.enclosing_return_is_deep = match &item.sig.output {
            syn::ReturnType::Default => false,
            syn::ReturnType::Type(_, ty) => type_mentions_deep_model(ty, self.deep_types),
        };
        self.enclosing_return_is_raw_json_value = match &item.sig.output {
            syn::ReturnType::Default => false,
            syn::ReturnType::Type(_, ty) => type_mentions_raw_json_value(ty),
        };
        self.enclosing_let_is_deep = false;
        self.enclosing_let_is_raw_json_value = false;
        visit::visit_item_fn(self, item);
        self.enclosing_return_is_deep = prev_ret;
        self.enclosing_let_is_deep = prev_let;
        self.enclosing_return_is_raw_json_value = prev_ret_val;
        self.enclosing_let_is_raw_json_value = prev_let_val;
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        let prev_ret = self.enclosing_return_is_deep;
        let prev_let = self.enclosing_let_is_deep;
        let prev_ret_val = self.enclosing_return_is_raw_json_value;
        let prev_let_val = self.enclosing_let_is_raw_json_value;
        self.enclosing_return_is_deep = match &item.sig.output {
            syn::ReturnType::Default => false,
            syn::ReturnType::Type(_, ty) => type_mentions_deep_model(ty, self.deep_types),
        };
        self.enclosing_return_is_raw_json_value = match &item.sig.output {
            syn::ReturnType::Default => false,
            syn::ReturnType::Type(_, ty) => type_mentions_raw_json_value(ty),
        };
        self.enclosing_let_is_deep = false;
        self.enclosing_let_is_raw_json_value = false;
        visit::visit_impl_item_fn(self, item);
        self.enclosing_return_is_deep = prev_ret;
        self.enclosing_let_is_deep = prev_let;
        self.enclosing_return_is_raw_json_value = prev_ret_val;
        self.enclosing_let_is_raw_json_value = prev_let_val;
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_local(&mut self, local: &'ast syn::Local) {
        let prev_let = self.enclosing_let_is_deep;
        let prev_let_val = self.enclosing_let_is_raw_json_value;
        if let syn::Pat::Type(pat_type) = &local.pat {
            self.enclosing_let_is_deep = type_mentions_deep_model(&pat_type.ty, self.deep_types);
            self.enclosing_let_is_raw_json_value = type_mentions_raw_json_value(&pat_type.ty);
        }
        visit::visit_local(self, local);
        self.enclosing_let_is_deep = prev_let;
        self.enclosing_let_is_raw_json_value = prev_let_val;
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(func_path) = &*call.func {
            let path = &func_path.path;
            if is_direct_serde_json_decode_call(path, self.imports_serde_json_decode) {
                let call_mentions_deep = path_mentions_deep_model(path, self.deep_types)
                    || self.enclosing_let_is_deep
                    || self.enclosing_return_is_deep;
                if self.is_model_crate {
                    self.violations.push(format!(
                        "{}: direct `{}` in model crate bypasses `jbotci_tree::deserialize_json_*`",
                        self.rel_path,
                        path.to_token_stream()
                    ));
                } else if call_mentions_deep {
                    self.violations.push(format!(
                        "{}: direct `{}` decodes deep model type without `serde_stacker`",
                        self.rel_path,
                        path.to_token_stream()
                    ));
                }
            } else if is_deserialize_json_helper_call(path)
                && (path_mentions_raw_json_value(path)
                    || self.enclosing_let_is_raw_json_value
                    || self.enclosing_return_is_raw_json_value)
                && !path
                    .to_token_stream()
                    .to_string()
                    .contains("GuardedJsonValue")
            {
                self.violations.push(format!(
                    "{}: `{}` decodes raw `serde_json::Value` instead of `GuardedJsonValue`",
                    self.rel_path,
                    path.to_token_stream()
                ));
            } else if let Some(target_is_deep) =
                is_direct_type_deserialize_call(func_path, self.deep_types)
                && target_is_deep
                && !self.in_deserialize_impl
                && !call.args.iter().any(expr_uses_serde_stacker)
            {
                self.violations.push(format!(
                    "{}: direct `{}` call without `serde_stacker::Deserializer`",
                    self.rel_path,
                    call.to_token_stream()
                ));
            }
        }
        visit::visit_expr_call(self, call);
    }
}

#[requires(!rel_path.is_empty())]
#[ensures(true)]
fn audit_parsed_file(
    rel_path: &str,
    syntax: &syn::File,
    deep_types: &BTreeSet<String>,
) -> Vec<String> {
    let is_model_crate = MODEL_CRATE_PREFIXES
        .iter()
        .any(|prefix| rel_path.starts_with(prefix));
    let mut visitor = AuditVisitor {
        rel_path,
        is_model_crate,
        deep_types,
        imports_serde_json_decode: false,
        in_deserialize_impl: false,
        enclosing_return_is_deep: false,
        enclosing_let_is_deep: false,
        enclosing_return_is_raw_json_value: false,
        enclosing_let_is_raw_json_value: false,
        violations: Vec::new(),
    };
    visitor.visit_file(syntax);
    visitor.violations
}

#[requires(!rel_path.is_empty())]
#[ensures(true)]
fn audit_source(rel_path: &str, source: &str) -> Vec<String> {
    let syntax = syn::parse_file(source)
        .unwrap_or_else(|error| panic!("failed to parse {rel_path}: {error}"));
    let mut collector = TypeDefCollector {
        defs: BTreeMap::new(),
    };
    collector.visit_file(&syntax);
    let deep_types = compute_deep_model_types(&collector.defs);
    audit_parsed_file(rel_path, &syntax, &deep_types)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn deep_model_deserialization_uses_serde_stacker() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));

    // 1. Verify the shared helper module itself wraps serde_json in serde_stacker.
    let serde_support = fs::read_to_string(repo_root.join(SERDE_SUPPORT_PATH))
        .expect("read jbotci-tree serde_support.rs");
    assert!(
        serde_support.contains("serde_stacker::Deserializer::new"),
        "{SERDE_SUPPORT_PATH} must wrap deserialization in serde_stacker::Deserializer::new"
    );

    // 2. Parse all workspace Rust sources outside vendor/, collect transitive
    // wrapper definitions holding deep models, and audit every decode call.
    let scan_roots = ["crates", "apps", "xtask-common", "xtask-full", "tests"];
    let mut parsed_files: Vec<(String, syn::File)> = Vec::new();
    let mut collector = TypeDefCollector {
        defs: BTreeMap::new(),
    };

    for root in scan_roots {
        let root_path = repo_root.join(root);
        if !root_path.exists() {
            continue;
        }
        for entry in WalkDir::new(&root_path)
            .into_iter()
            .filter_entry(|entry| {
                let name = entry.file_name().to_string_lossy();
                name != "target" && name != "vendor"
            })
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let rel_path = path
                .strip_prefix(repo_root)
                .expect("path inside repo")
                .to_string_lossy()
                .replace('\\', "/");
            if rel_path == SERDE_SUPPORT_PATH
                || rel_path == "tests/deep_model_deserialization_audit.rs"
            {
                continue;
            }
            let source =
                fs::read_to_string(path).unwrap_or_else(|error| panic!("read {rel_path}: {error}"));
            let syntax = syn::parse_file(&source)
                .unwrap_or_else(|error| panic!("failed to parse {rel_path}: {error}"));
            collector.visit_file(&syntax);
            parsed_files.push((rel_path, syntax));
        }
    }

    let deep_types = compute_deep_model_types(&collector.defs);
    let mut violations = Vec::new();
    for (rel_path, syntax) in &parsed_files {
        violations.extend(audit_parsed_file(rel_path, syntax, &deep_types));
    }

    assert!(
        violations.is_empty(),
        "found deep model deserialization bypassing serde_stacker:\n{}",
        violations.join("\n")
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn audit_catches_direct_deep_model_deserialization() {
    let direct_syntax = audit_source(
        "apps/example/src/lib.rs",
        r#"
        fn bad(s: &str) -> TextSyntax {
            serde_json::from_str::<TextSyntax>(s).unwrap()
        }
        "#,
    );
    assert!(!direct_syntax.is_empty());

    let let_typed_indicator = audit_source(
        "apps/example/src/lib.rs",
        r#"
        fn bad(s: &str) {
            let _x: WithIndicators<WordLike> = serde_json::from_str(s).unwrap();
        }
        "#,
    );
    assert!(!let_typed_indicator.is_empty());

    let model_crate_from_value = audit_source(
        "crates/jbotci-morphology/src/example.rs",
        r#"
        fn bad(v: serde_json::Value) {
            let _ = serde_json::from_value::<Word>(v);
        }
        "#,
    );
    assert!(!model_crate_from_value.is_empty());

    let unguarded_deserialize_call = audit_source(
        "apps/example/src/lib.rs",
        r#"
        fn bad(v: &serde_json::Value) {
            let _ = Word::deserialize(v);
        }
        "#,
    );
    assert!(!unguarded_deserialize_call.is_empty());

    let imported_from_str = audit_source(
        "apps/example/src/lib.rs",
        r#"
        use serde_json::from_str;
        fn bad(s: &str) -> SyntaxWarning {
            from_str(s).unwrap()
        }
        "#,
    );
    assert!(!imported_from_str.is_empty());

    // Negative control (Opus L5 #1): wrapper struct (and transitive wrapper) holding a deep model.
    let wrapper_type = audit_source(
        "apps/example/src/lib.rs",
        r#"
        struct Envelope { tree: TextSyntax }
        struct Outer { envelope: Envelope }
        fn bad_direct(s: &str) -> Envelope {
            serde_json::from_str(s).unwrap()
        }
        fn bad_transitive(s: &str) -> Outer {
            serde_json::from_str(s).unwrap()
        }
        "#,
    );
    assert_eq!(wrapper_type.len(), 2, "{wrapper_type:?}");

    // Negative control (Opus L5 #2): trait-qualified `<T as Deserialize>::deserialize`.
    let qualified_deserialize = audit_source(
        "apps/example/src/lib.rs",
        r#"
        struct Envelope { tree: TextSyntax }
        fn bad(v: &serde_json::Value) {
            let _ = <TextSyntax as serde::Deserialize>::deserialize(v);
            let _ = <Envelope as Deserialize>::deserialize(v);
        }
        "#,
    );
    assert_eq!(qualified_deserialize.len(), 2, "{qualified_deserialize:?}");

    // Negative control (Opus L5 #3): `serde_json::value::from_value`.
    let value_module_from_value = audit_source(
        "apps/example/src/lib.rs",
        r#"
        fn bad(v: serde_json::Value) {
            let _ = serde_json::value::from_value::<Word>(v);
        }
        "#,
    );
    assert!(!value_module_from_value.is_empty());

    let model_crate_value_from_value = audit_source(
        "crates/jbotci-morphology/src/example.rs",
        r#"
        fn bad(v: serde_json::Value) {
            let _ = serde_json::value::from_value::<u32>(v);
        }
        "#,
    );
    assert!(!model_crate_value_from_value.is_empty());

    // Negative control (Carbon Low 1): decoding bare `serde_json::Value` through `deserialize_json_slice`.
    let raw_value_slice = audit_source(
        "crates/jbotci-output/src/example.rs",
        r#"
        fn bad(b: &[u8]) -> serde_json::Value {
            jbotci_tree::deserialize_json_slice(b).unwrap()
        }
        "#,
    );
    assert!(!raw_value_slice.is_empty());

    let guarded_helper = audit_source(
        "crates/jbotci-syntax/src/example.rs",
        r#"
        fn good(s: &str) -> TextSyntax {
            jbotci_tree::deserialize_json_str(s).unwrap()
        }
        "#,
    );
    assert!(guarded_helper.is_empty(), "{guarded_helper:?}");

    let guarded_json_value = audit_source(
        "crates/jbotci-output/src/example.rs",
        r#"
        fn good(b: &[u8]) -> serde_json::Value {
            jbotci_tree::deserialize_json_slice::<GuardedJsonValue>(b)
                .unwrap()
                .into_inner()
        }
        "#,
    );
    assert!(guarded_json_value.is_empty(), "{guarded_json_value:?}");
}
