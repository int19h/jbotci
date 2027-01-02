/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

use std::collections::BTreeSet;
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use bityzba_contract_syntax::{bityzba_attribute_name, hidden_exits, unraw};
use proc_macro2::{Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Fields, File, Ident, ImplItem, Item, ItemEnum, ItemFn, ItemImpl, ItemMod,
    ItemStruct, ItemTrait, Macro, ReturnType, TraitItem, TraitItemFn, Type,
};
use walkdir::WalkDir;

/// Source scanner that enforces explicit bityzba contract decisions.
#[derive(Debug)]
pub struct ContractScanner {
    manifest_dir: PathBuf,
}

impl ContractScanner {
    /// Create a scanner for a Cargo package directory.
    pub fn new(manifest_dir: impl Into<PathBuf>) -> Self {
        Self {
            manifest_dir: manifest_dir.into(),
        }
    }

    /// Create a scanner for the package currently being built by Cargo.
    pub fn from_cargo_env() -> Result<Self, ContractScanError> {
        let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| ContractScanError::setup("CARGO_MANIFEST_DIR is not set"))?;
        Ok(Self::new(manifest_dir))
    }

    /// Scan the package and return all missing-contract diagnostics at once.
    pub fn scan(&self) -> Result<(), ContractScanError> {
        self.scan_inner(false)
    }

    fn scan_for_build_script(&self) -> Result<(), ContractScanError> {
        self.scan_inner(true)
    }

    fn scan_inner(&self, emit_rerun_if_changed: bool) -> Result<(), ContractScanError> {
        if emit_rerun_if_changed {
            for path in self.rerun_if_changed_paths() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }

        let files = self.rust_files()?;
        let mut diagnostics = Vec::new();

        for path in files {
            let contents = fs::read_to_string(&path).map_err(|error| {
                ContractScanError::setup(format!("failed to read {}: {error}", path.display()))
            })?;
            let display_path = display_path(&self.manifest_dir, &path);
            match syn::parse_file(&contents) {
                Ok(file) => {
                    let mut scanner = FileScanner::new(display_path);
                    scanner.scan_file(&file);
                    diagnostics.extend(scanner.diagnostics);
                }
                Err(error) => diagnostics.push(Diagnostic::new(
                    display_path,
                    error.span().start().line,
                    format!("failed to parse Rust source for bityzba contract scan: {error}"),
                    "fix the parse error before contract scanning can continue",
                )),
            }
        }

        if diagnostics.is_empty() {
            Ok(())
        } else {
            Err(ContractScanError::diagnostics(diagnostics))
        }
    }

    fn rust_files(&self) -> Result<Vec<PathBuf>, ContractScanError> {
        let mut files = Vec::new();

        for root in ["src", "tests", "benches", "examples"] {
            let root = self.manifest_dir.join(root);
            if !root.exists() {
                continue;
            }
            for entry in WalkDir::new(&root) {
                let entry = entry.map_err(|error| {
                    ContractScanError::setup(format!("failed to walk {}: {error}", root.display()))
                })?;
                if entry.file_type().is_file()
                    && entry.path().extension().is_some_and(|ext| ext == "rs")
                {
                    files.push(entry.path().to_owned());
                }
            }
        }

        let build_script = self.manifest_dir.join("build.rs");
        if build_script.is_file() {
            files.push(build_script);
        }

        files.sort();
        files.dedup();
        Ok(files)
    }

    fn rerun_if_changed_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();

        for root in ["src", "tests", "benches", "examples"] {
            let path = self.manifest_dir.join(root);
            // Cargo treats a watched path that does not exist as stale on every
            // invocation, so only emit paths that the scanner can actually read.
            if path.is_dir() {
                paths.push(path);
            }
        }

        let build_script = self.manifest_dir.join("build.rs");
        if build_script.is_file() {
            paths.push(build_script);
        }

        paths
    }
}

/// Scan the current Cargo package and fail the build when explicit bityzba
/// contract markers are missing.
pub fn require_contracts() -> Result<(), ContractScanError> {
    ContractScanner::from_cargo_env()?.scan_for_build_script()
}

/// Error returned when contract scanning fails.
pub struct ContractScanError {
    kind: ContractScanErrorKind,
}

enum ContractScanErrorKind {
    Setup(String),
    Diagnostics(Vec<Diagnostic>),
}

impl ContractScanError {
    fn setup(message: impl Into<String>) -> Self {
        Self {
            kind: ContractScanErrorKind::Setup(message.into()),
        }
    }

    fn diagnostics(diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            kind: ContractScanErrorKind::Diagnostics(diagnostics),
        }
    }
}

impl fmt::Display for ContractScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ContractScanErrorKind::Setup(message) => f.write_str(message),
            ContractScanErrorKind::Diagnostics(diagnostics) => {
                for (index, diagnostic) in diagnostics.iter().enumerate() {
                    if index > 0 {
                        writeln!(f)?;
                    }
                    writeln!(
                        f,
                        "{}:{}: {}",
                        diagnostic.path, diagnostic.line, diagnostic.message
                    )?;
                    write!(f, "help: {}", diagnostic.help)?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Debug for ContractScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for ContractScanError {}

struct Diagnostic {
    path: String,
    line: usize,
    message: String,
    help: &'static str,
}

impl Diagnostic {
    fn new(path: String, line: usize, message: impl Into<String>, help: &'static str) -> Self {
        Self {
            path,
            line,
            message: message.into(),
            help,
        }
    }
}

struct FileScanner {
    path: String,
    diagnostics: Vec<Diagnostic>,
}

impl FileScanner {
    fn new(path: String) -> Self {
        Self {
            path,
            diagnostics: Vec::new(),
        }
    }

    fn scan_file(&mut self, file: &File) {
        self.scan_items(&file.items);
    }

    fn scan_items(&mut self, items: &[Item]) {
        for item in items {
            self.scan_item(item);
        }
    }

    fn scan_item(&mut self, item: &Item) {
        match item {
            Item::Fn(item) => self.scan_free_function(item),
            Item::Struct(item) => self.scan_struct(item),
            Item::Enum(item) => self.scan_enum(item),
            Item::Trait(item) => self.scan_trait(item),
            Item::Impl(item) => self.scan_impl(item),
            Item::Mod(item) => self.scan_mod(item),
            Item::Macro(item) => self.scan_tree_model_macro(&item.mac),
            _ => {}
        }
    }

    /// Parse one `tree_model!` body and apply the item rules to it.
    ///
    /// Call this for an item, including an item in an inline module, and from
    /// the function-body visitor. The visitor reaches a call that is a
    /// statement, an expression, or a closure body. Const, static, and
    /// associated-constant initializers are not walked. Other macro calls stay
    /// opaque, and `macro_rules!` bodies are not expanded.
    ///
    /// A parsed body is scanned once, through its items. This function does not
    /// walk the same tokens again.
    fn scan_tree_model_macro(&mut self, mac: &Macro) {
        let Some(segment) = mac.path.segments.last() else {
            return;
        };
        if unraw(&segment.ident) != "tree_model" {
            return;
        }
        // The closing delimiter is the end-of-input span. `parse2` would
        // report that error at call site, which is line 1 column 0.
        match mac.parse_body::<File>() {
            Ok(file) => self.scan_file(&file),
            Err(error) => {
                let start = error.span().start();
                self.diagnostics.push(Diagnostic::new(
                    self.path.clone(),
                    start.line,
                    format!(
                        "failed to parse tree_model! body for bityzba contract scan at {line}:{column}: {error}",
                        line = start.line,
                        column = start.column,
                    ),
                    "fix the tree_model! body so it parses as items before contract scanning can continue",
                ));
            }
        }
    }

    fn scan_mod(&mut self, item: &ItemMod) {
        if let Some((_brace, items)) = &item.content {
            self.scan_items(items);
        }
    }

    fn scan_free_function(&mut self, item: &ItemFn) {
        self.require_contract_attribute_order(
            &item.attrs,
            "function",
            &unraw(&item.sig.ident).to_string(),
            item.sig.ident.span(),
        );
        self.require_function_contracts(
            &item.attrs,
            &item.sig.output,
            "function",
            &unraw(&item.sig.ident).to_string(),
            item.sig.ident.span(),
        );
        if has_exit_contract(&item.attrs) {
            self.reject_hidden_exits(&item.block, "function", &item.sig.ident);
        }
        self.scan_block(&item.block);
    }

    fn scan_struct(&mut self, item: &ItemStruct) {
        let name = unraw(&item.ident).to_string();
        self.require_contract_attribute_order(&item.attrs, "struct", &name, item.ident.span());
        self.reject_redundant_true_markers(&item.attrs, "struct", &name, item.ident.span());
        if matches!(item.fields, Fields::Named(_)) && !has_type_invariant(&item.attrs) {
            self.diagnostics.push(Diagnostic::new(
                self.path.clone(),
                item.ident.span().start().line,
                format!("missing bityzba type invariant on struct `{name}`"),
                "add `#[invariant(...)]`; reason carefully about what the type invariant must be, and only use `#[invariant(true)]` when the field types already express the invariant",
            ));
        }
    }

    fn scan_enum(&mut self, item: &ItemEnum) {
        let name = unraw(&item.ident).to_string();
        self.require_contract_attribute_order(&item.attrs, "enum", &name, item.ident.span());
        self.reject_redundant_true_markers(&item.attrs, "enum", &name, item.ident.span());
        let has_data_variants = item
            .variants
            .iter()
            .any(|variant| !matches!(variant.fields, Fields::Unit));

        if has_data_variants && !has_type_invariant(&item.attrs) {
            self.diagnostics.push(Diagnostic::new(
                self.path.clone(),
                item.ident.span().start().line,
                format!("missing bityzba type invariant on enum `{name}`"),
                "add `#[invariant(...)]`; reason carefully about what the type invariant must be, and only use `#[invariant(true)]` when the variant data already expresses the invariant",
            ));
        }

        let variant_invariants = enum_variant_invariants(&item.attrs);
        for variant in &item.variants {
            if matches!(variant.fields, Fields::Unit) {
                continue;
            }
            let variant_name = unraw(&variant.ident).to_string();
            if !variant_invariants.contains(&variant_name) {
                self.diagnostics.push(Diagnostic::new(
                    self.path.clone(),
                    variant.ident.span().start().line,
                    format!(
                        "missing bityzba invariant on data-carrying enum variant `{name}::{variant_name}`"
                    ),
                    "add `#[invariant(::Variant => ...)]`; use `#[invariant(::Variant => true)]` only when the variant data already expresses the invariant",
                ));
            }
        }
    }

    fn scan_trait(&mut self, item: &ItemTrait) {
        let name = unraw(&item.ident).to_string();
        self.reject_redundant_true_markers(&item.attrs, "trait", &name, item.ident.span());
        if !has_attr_named(&item.attrs, "contract_trait") {
            self.diagnostics.push(Diagnostic::new(
                self.path.clone(),
                item.ident.span().start().line,
                format!("missing bityzba contract_trait on trait `{name}`"),
                "add `#[contract_trait]` and explicit contracts to each trait method",
            ));
        }

        for trait_item in &item.items {
            if let TraitItem::Fn(method) = trait_item {
                self.scan_trait_method(&name, method);
            }
        }
    }

    fn scan_trait_method(&mut self, trait_name: &str, method: &TraitItemFn) {
        self.require_contract_attribute_order(
            &method.attrs,
            "trait method",
            &format!("{trait_name}::{}", unraw(&method.sig.ident)),
            method.sig.ident.span(),
        );
        self.require_function_contracts(
            &method.attrs,
            &method.sig.output,
            "trait method",
            &format!("{trait_name}::{}", unraw(&method.sig.ident)),
            method.sig.ident.span(),
        );
        // The contracts of a trait method run around the call of its body, so
        // each exit of a default body passes them.
        if let Some(block) = &method.default {
            self.scan_block(block);
        }
    }

    fn scan_impl(&mut self, item: &ItemImpl) {
        // Impl-block attributes are copied onto the type's methods. A
        // whole-item true marker beside another marker of the same kind is
        // redundant here, the same as on the type itself.
        self.reject_redundant_true_markers(
            &item.attrs,
            "impl",
            &impl_subject_name(&item.self_ty),
            item.self_ty.span(),
        );
        let impl_has_exit_contract = has_exit_contract(&item.attrs);
        for impl_item in &item.items {
            if let ImplItem::Fn(method) = impl_item {
                if item.trait_.is_none() {
                    self.require_contract_attribute_order(
                        &method.attrs,
                        "method",
                        &unraw(&method.sig.ident).to_string(),
                        method.sig.ident.span(),
                    );
                    self.require_function_contracts(
                        &method.attrs,
                        &method.sig.output,
                        "method",
                        &unraw(&method.sig.ident).to_string(),
                        method.sig.ident.span(),
                    );
                } else {
                    // Trait impl methods do not repeat the missing-contract
                    // check. The trait states those markers. A copied true
                    // marker beside a real marker of the same kind is still
                    // redundant on this item.
                    self.reject_redundant_true_markers(
                        &method.attrs,
                        "method",
                        &unraw(&method.sig.ident).to_string(),
                        method.sig.ident.span(),
                    );
                }
                // An invariant of the impl block goes onto each method with a
                // receiver.
                if has_exit_contract(&method.attrs)
                    || (impl_has_exit_contract && method.sig.receiver().is_some())
                {
                    self.reject_hidden_exits(&method.block, "method", &method.sig.ident);
                }
                self.scan_block(&method.block);
            }
        }
    }

    /// Reject an exit that the contract macros cannot see, because the exit
    /// contracts do not run for it.
    fn reject_hidden_exits(&mut self, block: &Block, item_kind: &str, name: &Ident) {
        let item_name = unraw(name);
        for exit in hidden_exits(block) {
            let macro_name = &exit.macro_name;
            let (problem, help) = if exit.macro_returns {
                (
                    "can return from",
                    "write the condition with `if` and an explicit `return`",
                )
            } else {
                (
                    "hides a `?` or a `return` of",
                    "bind the value before the macro, for example with `let value = expression?;`, and pass the bound value to the macro",
                )
            };
            self.diagnostics.push(Diagnostic::new(
                self.path.clone(),
                exit.span.start().line,
                format!(
                    "macro `{macro_name}!` {problem} {item_kind} `{item_name}`, and the exit contracts of the {item_kind} do not run there"
                ),
                help,
            ));
        }
    }

    fn scan_block(&mut self, block: &Block) {
        let mut visitor = FunctionBodyScanner { scanner: self };
        visitor.visit_block(block);
    }

    fn require_contract_attribute_order(
        &mut self,
        attrs: &[Attribute],
        item_kind: &str,
        item_name: &str,
        span: Span,
    ) {
        let mut highest_rank = 0u8;
        let mut highest_name = None::<&'static str>;
        for attr in attrs {
            let Some((rank, name)) = contract_attr_rank(attr) else {
                continue;
            };
            if rank < highest_rank {
                let line = attr.path().segments.last().map_or_else(
                    || span.start().line,
                    |segment| segment.ident.span().start().line,
                );
                self.diagnostics.push(Diagnostic::new(
                    self.path.clone(),
                    line,
                    format!(
                        "bityzba contract attribute `{name}` appears after `{}` on {item_kind} `{item_name}`",
                        highest_name.unwrap_or("a later contract attribute")
                    ),
                    "order bityzba contract attributes as `requires`, then `ensures`, then `invariant`",
                ));
            } else {
                highest_rank = rank;
                highest_name = Some(name);
            }
        }
    }

    fn require_function_contracts(
        &mut self,
        attrs: &[Attribute],
        output: &ReturnType,
        item_kind: &str,
        item_name: &str,
        span: Span,
    ) {
        self.reject_redundant_true_markers(attrs, item_kind, item_name, span);
        let line = span.start().line;
        if !has_precondition(attrs) {
            self.diagnostics.push(Diagnostic::new(
                self.path.clone(),
                line,
                format!("missing bityzba precondition on {item_kind} `{item_name}`"),
                "add `#[requires(...)]`; reason carefully about what the precondition must be, and only use `#[requires(true)]` as a last resort",
            ));
        }
        if !has_postcondition(attrs) {
            self.diagnostics.push(Diagnostic::new(
                self.path.clone(),
                line,
                format!("missing bityzba postcondition on {item_kind} `{item_name}`"),
                "add `#[ensures(...)]`; reason carefully about what the postcondition must be, and only use `#[ensures(true)]` as a last resort",
            ));
        }
        if is_result_return_type(output) {
            for attr in attrs {
                if !is_result_postcondition_without_err_escape(attr) {
                    continue;
                }
                let attr_line = attr
                    .path()
                    .segments
                    .last()
                    .map_or(line, |segment| segment.ident.span().start().line);
                self.diagnostics.push(Diagnostic::new(
                    self.path.clone(),
                    attr_line,
                    format!(
                        "Result-returning {item_kind} `{item_name}` has an `is_ok_and` postcondition without a Result error escape"
                    ),
                    "write Result postconditions with an explicit `ret.is_err()` or `ret.as_ref().err()` escape so legitimate Err returns do not panic",
                ));
            }
        }
    }

    /// Reject a whole-item `true` marker that sits beside another marker of the
    /// same attribute. `requires` and `expensive_requires` are different kinds.
    /// The same split applies to `ensures` and to `invariant`.
    ///
    /// A variant arm is not a whole-item marker. `#[invariant(::Other => true)]`
    /// stays even when another arm has a real predicate. A whole-item
    /// `#[invariant(true)]` does not stay beside those arms, or beside a real
    /// whole-item predicate of the same kind.
    fn reject_redundant_true_markers(
        &mut self,
        attrs: &[Attribute],
        item_kind: &str,
        item_name: &str,
        span: Span,
    ) {
        const KINDS: &[&str] = &[
            "requires",
            "expensive_requires",
            "ensures",
            "expensive_ensures",
        ];
        for kind in KINDS {
            let mut true_lines = Vec::new();
            let mut real_markers = 0usize;
            for attr in attrs {
                if contract_attr_name(attr) != Some(*kind) {
                    continue;
                }
                if attribute_is_true_marker(attr) {
                    true_lines.push(attribute_line(attr, span));
                } else {
                    real_markers += 1;
                }
            }
            if real_markers == 0 {
                continue;
            }
            for line in true_lines {
                self.push_redundant_true(kind, item_kind, item_name, line);
            }
        }

        // Invariant names stay out of `KINDS`. `attribute_is_true_marker` also
        // accepts `::Variant => true`, and that arm is a required per-variant
        // decision. Only a whole-item `true` is redundant.
        const INVARIANT_KINDS: &[&str] = &["invariant", "expensive_invariant"];
        for kind in INVARIANT_KINDS {
            let classes = attrs
                .iter()
                .filter(|attr| contract_attr_name(attr) == Some(*kind))
                .map(|attr| (attr, classify_invariant_attribute(attr)))
                .collect::<Vec<_>>();
            let covered = classes
                .iter()
                .any(|(_, class)| class.whole_item_real || class.variant_arm);
            if !covered {
                continue;
            }
            for (attr, class) in classes {
                if class.whole_item_true && !class.whole_item_real {
                    self.push_redundant_true(
                        kind,
                        item_kind,
                        item_name,
                        attribute_line(attr, span),
                    );
                }
            }
        }
    }

    fn push_redundant_true(&mut self, kind: &str, item_kind: &str, item_name: &str, line: usize) {
        self.diagnostics.push(Diagnostic::new(
            self.path.clone(),
            line,
            format!("redundant bityzba `{kind}(true)` marker on {item_kind} `{item_name}`"),
            "remove this `true` marker because another marker of the same kind already states the contract",
        ));
    }
}

struct FunctionBodyScanner<'scanner> {
    scanner: &'scanner mut FileScanner,
}

impl<'ast> Visit<'ast> for FunctionBodyScanner<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        self.scanner.scan_item(item);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        // Statement, expression, and closure macro calls arrive here. An item
        // macro is scanned from `visit_item` and must not be scanned again.
        self.scanner.scan_tree_model_macro(mac);
    }

    fn visit_block(&mut self, block: &'ast Block) {
        visit::visit_block(self, block);
    }
}

fn contract_attr_rank(attr: &Attribute) -> Option<(u8, &'static str)> {
    match contract_attr_name(attr)? {
        "requires" | "expensive_requires" => Some((0, "requires")),
        "ensures" | "expensive_ensures" => Some((1, "ensures")),
        "invariant" | "expensive_invariant" => Some((2, "invariant")),
        _ => None,
    }
}

fn has_precondition(attrs: &[Attribute]) -> bool {
    has_any_attr_named(attrs, &["requires", "expensive_requires"])
}

fn has_postcondition(attrs: &[Attribute]) -> bool {
    has_any_attr_named(attrs, &["ensures", "expensive_ensures"])
}

fn has_type_invariant(attrs: &[Attribute]) -> bool {
    has_any_attr_named(attrs, &["invariant", "expensive_invariant"])
}

/// Tell if a contract with a predicate runs when the function ends.
fn has_exit_contract(attrs: &[Attribute]) -> bool {
    const EXIT_CONTRACTS: &[&str] = &[
        "ensures",
        "expensive_ensures",
        "test_ensures",
        "invariant",
        "expensive_invariant",
        "test_invariant",
    ];
    attrs.iter().any(|attr| {
        bityzba_attribute_name(attr.path())
            .is_some_and(|name| EXIT_CONTRACTS.iter().any(|contract| name == contract))
            && !attribute_is_true_marker(attr)
    })
}

fn has_any_attr_named(attrs: &[Attribute], names: &[&str]) -> bool {
    attrs
        .iter()
        .any(|attr| contract_attr_name(attr).is_some_and(|name| names.contains(&name)))
}

fn has_attr_named(attrs: &[Attribute], name: &str) -> bool {
    has_any_attr_named(attrs, &[name])
}

fn attribute_is_true_marker(attr: &Attribute) -> bool {
    let syn::Meta::List(list) = &attr.meta else {
        return false;
    };
    bityzba_contract_syntax::contract_attribute_is_true_marker(list.tokens.clone())
}

fn attribute_line(attr: &Attribute, fallback: Span) -> usize {
    attr.path().segments.last().map_or_else(
        || fallback.start().line,
        |segment| segment.ident.span().start().line,
    )
}

/// Whole-item and variant-arm parts of one invariant attribute.
///
/// A whole-item `true` is the literal predicate `true`, after the optional
/// description is dropped. `::Variant => true` is a variant arm, never a
/// whole-item marker.
struct InvariantAttributeClass {
    whole_item_true: bool,
    whole_item_real: bool,
    variant_arm: bool,
}

fn classify_invariant_attribute(attr: &Attribute) -> InvariantAttributeClass {
    let mut class = InvariantAttributeClass {
        whole_item_true: false,
        whole_item_real: false,
        variant_arm: false,
    };
    let syn::Meta::List(list) = &attr.meta else {
        return class;
    };
    for segment in bityzba_contract_syntax::predicate_segments(list.tokens.clone()) {
        if bityzba_contract_syntax::parse_variant_invariant_segment(segment.clone()).is_some() {
            class.variant_arm = true;
        } else if bityzba_contract_syntax::segment_is_true_marker(segment) {
            class.whole_item_true = true;
        } else {
            class.whole_item_real = true;
        }
    }
    class
}

fn impl_subject_name(ty: &Type) -> String {
    match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| unraw(&segment.ident).to_string())
            .unwrap_or_else(|| "impl".to_owned()),
        Type::Group(group) => impl_subject_name(&group.elem),
        Type::Paren(paren) => impl_subject_name(&paren.elem),
        _ => "impl".to_owned(),
    }
}

fn contract_attr_name(attr: &Attribute) -> Option<&'static str> {
    const NAMES: &[&str] = &[
        "contract_trait",
        "requires",
        "expensive_requires",
        "ensures",
        "expensive_ensures",
        "invariant",
        "expensive_invariant",
    ];

    let name = bityzba_attribute_name(attr.path())?;
    NAMES.iter().copied().find(|&candidate| name == candidate)
}

fn is_result_return_type(output: &ReturnType) -> bool {
    match output {
        ReturnType::Default => false,
        ReturnType::Type(_, ty) => type_ends_with_result(ty),
    }
}

fn type_ends_with_result(ty: &Type) -> bool {
    match ty {
        Type::Group(ty) => type_ends_with_result(&ty.elem),
        Type::Paren(ty) => type_ends_with_result(&ty.elem),
        Type::Path(ty) => ty
            .path
            .segments
            .last()
            .is_some_and(|segment| unraw(&segment.ident) == "Result"),
        _ => false,
    }
}

fn is_result_postcondition_without_err_escape(attr: &Attribute) -> bool {
    if !has_any_attr_named(
        std::slice::from_ref(attr),
        &["ensures", "expensive_ensures"],
    ) {
        return false;
    }
    let syn::Meta::List(list) = &attr.meta else {
        return false;
    };
    // This is intentionally syntactic: it catches the project-standard
    // `ret.as_ref().is_ok_and(...)` form and requires the same postcondition to
    // expose an explicit `ret.is_err()` or `ret.as_ref().err()` escape. It does
    // not try to prove arbitrary Result predicates equivalent.
    token_stream_has_ret_method(list.tokens.clone(), "is_ok_and")
        && !token_stream_has_ret_error_escape(list.tokens.clone())
}

fn token_stream_has_ret_error_escape(tokens: TokenStream) -> bool {
    token_stream_has_ret_method_outside_method_args(tokens.clone(), "is_err", &["is_ok_and"])
        || token_stream_has_ret_method_outside_method_args(tokens, "err", &["is_ok_and"])
}

fn token_stream_has_ret_method(tokens: TokenStream, name: &str) -> bool {
    let tokens = tokens.into_iter().collect::<Vec<_>>();
    tokens.iter().enumerate().any(|(index, token)| match token {
        TokenTree::Ident(ident)
            if unraw(ident) == "ret" && ret_chain_has_method(&tokens[index + 1..], name) =>
        {
            true
        }
        TokenTree::Group(group) => token_stream_has_ret_method(group.stream(), name),
        _ => false,
    })
}

fn token_stream_has_ret_method_outside_method_args(
    tokens: TokenStream,
    name: &str,
    skipped_method_args: &[&str],
) -> bool {
    let tokens = tokens.into_iter().collect::<Vec<_>>();
    tokens.iter().enumerate().any(|(index, token)| match token {
        TokenTree::Ident(ident)
            if unraw(ident) == "ret" && ret_chain_has_method(&tokens[index + 1..], name) =>
        {
            true
        }
        TokenTree::Group(group) if !group_is_method_args(&tokens, index, skipped_method_args) => {
            token_stream_has_ret_method_outside_method_args(
                group.stream(),
                name,
                skipped_method_args,
            )
        }
        _ => false,
    })
}

fn group_is_method_args(tokens: &[TokenTree], index: usize, method_names: &[&str]) -> bool {
    let Some(TokenTree::Ident(method)) = index.checked_sub(1).and_then(|index| tokens.get(index))
    else {
        return false;
    };
    if !method_names.iter().any(|name| unraw(method) == *name) {
        return false;
    }
    matches!(
        index.checked_sub(2).and_then(|index| tokens.get(index)),
        Some(TokenTree::Punct(punct)) if punct.as_char() == '.'
    )
}

fn ret_chain_has_method(tokens: &[TokenTree], name: &str) -> bool {
    let mut index = 0usize;
    while index < tokens.len() {
        match tokens.get(index) {
            Some(TokenTree::Punct(punct)) if punct.as_char() == '.' => {
                index += 1;
            }
            _ => return false,
        }
        let Some(TokenTree::Ident(method)) = tokens.get(index) else {
            return false;
        };
        if unraw(method) == name {
            return true;
        }
        index += 1;
        if matches!(tokens.get(index), Some(TokenTree::Group(_))) {
            index += 1;
        }
    }
    false
}

fn enum_variant_invariants(attrs: &[Attribute]) -> BTreeSet<String> {
    let mut variants = BTreeSet::new();
    for attr in attrs {
        if !has_any_attr_named(
            std::slice::from_ref(attr),
            &["invariant", "expensive_invariant"],
        ) {
            continue;
        }
        let syn::Meta::List(list) = &attr.meta else {
            continue;
        };
        for segment in bityzba_contract_syntax::attribute_segments(list.tokens.clone()) {
            if let Some(variant) = variant_invariant_name(segment) {
                variants.insert(variant);
            }
        }
    }
    variants
}

fn variant_invariant_name(segment: TokenStream) -> Option<String> {
    bityzba_contract_syntax::parse_variant_invariant_segment(segment)
        .and_then(Result::ok)
        .map(|parsed| unraw(&parsed.variant_ident).to_string())
}

fn display_path(manifest_dir: &Path, path: &Path) -> String {
    let path = path.strip_prefix(manifest_dir).unwrap_or(path);
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{ContractScanner, FileScanner};

    #[test]
    fn raw_and_plain_variant_spellings_satisfy_the_same_contract() {
        let mut scanner = FileScanner::new("raw.rs".to_owned());
        scanner.scan_file(&syn::parse_quote! {
            #[bityzba::r#invariant(::Present => *value > 0)]
            enum r#Choice {
                r#Present { value: usize },
            }
        });
        let messages = scanner
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect::<Vec<_>>();
        assert!(messages.is_empty(), "{messages:?}");
    }

    #[test]
    fn rerun_paths_track_existing_source_roots_and_build_script() {
        let package = temp_package_dir("bityzba-rerun-paths");
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(package.join("build.rs"), "fn main() {}\n").unwrap();
        let scanner = ContractScanner::new(&package);

        let paths = scanner
            .rerun_if_changed_paths()
            .into_iter()
            .map(|path| path.strip_prefix(&package).unwrap().to_owned())
            .collect::<Vec<_>>();

        assert_eq!(paths, vec![PathBuf::from("src"), PathBuf::from("build.rs")]);

        fs::remove_dir_all(package).unwrap();
    }

    fn temp_package_dir(prefix: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("{prefix}-{unique}"))
    }
}
