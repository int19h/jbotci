//! Proc macros for syntax grammar declarations.
//!
//! Generated model fields and enum payloads share contained nodes through `Arc`,
//! including nodes inside options, sequences and free-modifier wrappers. Explicit
//! `Box`/`Arc` layers are preserved. Tokens and scalars retain their value types.
//!
//! An enum rule branch names one rule and becomes one variant that wraps that
//! rule's output, even when the named rule is itself an enum rule. To put the
//! variants of another enum rule into an enum without that wrapper, write a
//! `splice other_rule` entry instead of a branch. The entry stands for the
//! branches of `other_rule`, in order, as if they were written in its place; see
//! `resolve_enum_splices`.

//! A leading `warnings { pub enum ExperimentalConstruct { ... } }` block declares warnings.
//! Each entry is `Category => ("code", "message"),`.
//! Prefix an entry with `runtime` when runtime code emits it.
//! Grammar categories require a `.warn(Category)` or `warn_if` emission site.
//! The macro rejects unknown categories and unused grammar categories.
//! The block generates the enum, `ALL`, `RUNTIME_EMITTED`, `code()` and `message()`.

//! `terminal "label" name = parser => enum { ... }` declares one terminal and its AST schema.
//! Its parser defines recovery metadata and anchors. The nested products define AST fields only.
//! `.project(strict_mapper, recovered_mapper, target_rule)` maps parsed values into a model.
//! A projection consumes no input and keeps the receiver's recovery metadata.
//!
//! Product rules accept parser-only statements between their fields.
//! `assert parser;` requires a successful probe without consuming input.
//! `assert !parser;` requires a failed probe.
//! `warn_if parser => Construct;` always succeeds without consuming input.
//! A successful strict probe emits `Construct` at its first input token.
//! A failed probe emits nothing. An empty match at end of input has no anchor.
//! Both outcomes discard all errors, candidates and warnings from the probe.
//! Recovered generation also probes the strict parser, so the probe never recovers.
//! `when feature(Name)` or `when !feature(Name)` can condition the warning.
//! The same conditions select enum arms. A false condition skips the arm entirely.
//! Inside a field, use `probe.warn_if(Construct).ignore_then(parser)`.
//! The inline probe returns `()` and consumes no input. It has no recovery
//! sequence position or anchors. It uses private memo and recovery state.
//! Use this form before an existing field parser
//! to keep recovery field indices unchanged. Use the statement form after the
//! fields when the warning tests a continuation at the current input position.
//! A statement before existing fields shifts their recovery sequence indices.
//! A vector or chain field accepts `.preceded_by(prefix)` to discard a prefix
//! result before parsing its original value. Inline warning prefixes keep the
//! original recovery anchors and do not add a memoized collection alias.

mod warnings;
use warnings::WarningCatalog;

mod containment;
use containment::Containment;

mod start_set;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires,
};
use bityzba_contract_syntax::{ident_from_name, path_is_ident, token_key, unraw};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::{ToTokens, format_ident, quote};
use syn::{
    Attribute, Expr, ExprArray, ExprCall, ExprMethodCall, ExprPath, ExprTuple, GenericArgument,
    Ident, Lit, LitStr, Meta, Path, PathArguments, Result, Token, Type, braced, bracketed,
    parenthesized,
    parse::{Parse, ParseStream},
    parse_macro_input, parse_quote,
    punctuated::Punctuated,
};

#[requires(true)]
#[ensures(true)]
#[proc_macro]
pub fn syntax_grammar(input: TokenStream) -> TokenStream {
    let grammar = parse_macro_input!(input as SyntaxGrammar);
    grammar.expand().into()
}

mod kw {
    syn::custom_keyword!(warnings);
    syn::custom_keyword!(runtime);
    syn::custom_keyword!(terminal);
    syn::custom_keyword!(alias);
    syn::custom_keyword!(assert);
    syn::custom_keyword!(warn_if);
    syn::custom_keyword!(env);
    syn::custom_keyword!(feature);
    syn::custom_keyword!(field);
    syn::custom_keyword!(model);
    syn::custom_keyword!(recursive);
    syn::custom_keyword!(rule);
    syn::custom_keyword!(splice);
    syn::custom_keyword!(strict_parsers);
    syn::custom_keyword!(tree_model);
    syn::custom_keyword!(when);
    syn::custom_keyword!(chain);
    syn::custom_keyword!(one_or_more);
    syn::custom_keyword!(zero_or_more);
}

#[invariant(true)]
struct SyntaxGrammar {
    warnings: Option<WarningCatalog>,
    tree_model: Option<syn::File>,
    generate_model: bool,
    model_outputs: Option<BTreeSet<String>>,
    env: Option<Type>,
    generate_parsers: bool,
    recursive: Vec<RecursiveRule>,
    rules: Vec<Rule>,
}

impl SyntaxGrammar {
    #[requires(true)]
    #[ensures(true)]
    fn expand(&self) -> TokenStream2 {
        if let Some(warnings) = &self.warnings
            && let Err(error) = warnings.validate_uses(&self.rules)
        {
            return error.into_compile_error();
        }
        let warnings = self.warnings.as_ref().map(WarningCatalog::expand);
        let type_env = GrammarTypeEnv::new(&self.recursive, &self.rules);
        if let Err(error) = validate_spliced_variants(&self.rules, &type_env) {
            return error.into_compile_error();
        }
        let model_outputs = self.resolved_model_outputs();
        let model_all_rules_local = self.generate_model && self.model_outputs.is_none();
        let tree_model = if self.generate_model {
            match self.expand_generated_tree_model(&type_env) {
                Ok(tree_model) => Some(tree_model),
                Err(error) => return error.into_compile_error(),
            }
        } else {
            self.tree_model.as_ref().map(expand_tree_model_block)
        };
        let Some(env) = &self.env else {
            return quote! {
                #warnings
                #tree_model
            };
        };
        let env = compact_tokens(env);
        let recovered_module = quote!(self::recovered);
        let recursive = self.recursive.iter().map(RecursiveRule::expand);
        let rules = match self
            .rules
            .iter()
            .map(|rule| rule.expand_metadata(&type_env))
            .collect::<Result<Vec<_>>>()
        {
            Ok(rules) => rules,
            Err(error) => return error.into_compile_error(),
        };
        let anchor_metadata = match expand_recovery_anchor_metadata(&self.rules, &type_env) {
            Ok(metadata) => metadata,
            Err(error) => return error.into_compile_error(),
        };
        let rule_lookup_arms = self.rules.iter().enumerate().map(|(index, rule)| {
            let name = unraw(rule.name()).to_string();
            quote!(#name => Some(&SYNTAX_GRAMMAR_RULES[#index]))
        });
        let parser_functions = if self.generate_parsers {
            match self
                .rules
                .iter()
                .filter(|rule| {
                    !self.generate_model
                        || rule
                            .output(&type_env)
                            .is_some_and(|output| self.rule_has_local_parser(output))
                })
                .map(|rule| {
                    rule.expand_strict_parser(
                        &type_env,
                        self.generate_model,
                        &model_outputs,
                        model_all_rules_local,
                        rule.output(&type_env)
                            .is_some_and(|output| self.generates_model_output(output)),
                        StrictParserFlavor::Normal,
                    )
                })
                .collect::<Result<Vec<_>>>()
            {
                Ok(functions) => functions,
                Err(error) => return error.into_compile_error(),
            }
        } else {
            Vec::new()
        };
        let recovery_checkpoint_parser_functions = if self.generate_parsers && self.generate_model {
            match self
                .rules
                .iter()
                .filter(|rule| {
                    rule.output(&type_env)
                        .is_some_and(|output| self.rule_has_local_parser(output))
                })
                .map(|rule| {
                    rule.expand_strict_parser(
                        &type_env,
                        self.generate_model,
                        &model_outputs,
                        model_all_rules_local,
                        rule.output(&type_env)
                            .is_some_and(|output| self.generates_model_output(output)),
                        StrictParserFlavor::RecoveryCheckpoint,
                    )
                })
                .collect::<Result<Vec<_>>>()
            {
                Ok(functions) => functions,
                Err(error) => return error.into_compile_error(),
            }
        } else {
            Vec::new()
        };
        let recovered_parser_functions = if self.generate_parsers && self.generate_model {
            match self
                .rules
                .iter()
                .filter(|rule| {
                    !self.generate_model
                        || rule
                            .output(&type_env)
                            .is_some_and(|output| self.rule_has_local_parser(output))
                })
                .map(|rule| {
                    rule.expand_recovered_parser(
                        &type_env,
                        &model_outputs,
                        model_all_rules_local,
                        &recovered_module,
                        rule.output(&type_env)
                            .is_some_and(|output| self.generates_model_output(output)),
                    )
                })
                .collect::<Result<Vec<_>>>()
            {
                Ok(functions) => functions,
                Err(error) => return error.into_compile_error(),
            }
        } else {
            Vec::new()
        };
        let recursive_family = if self.generate_parsers {
            match self.expand_strict_recursive_family(StrictParserFlavor::Normal) {
                Ok(family) => family,
                Err(error) => return error.into_compile_error(),
            }
        } else {
            None
        };
        let recovery_checkpoint_recursive_family = if self.generate_parsers && self.generate_model {
            match self.expand_strict_recursive_family(StrictParserFlavor::RecoveryCheckpoint) {
                Ok(family) => family,
                Err(error) => return error.into_compile_error(),
            }
        } else {
            None
        };
        let recovered_recursive_family = if self.generate_parsers && self.generate_model {
            match self.expand_recovered_recursive_family(&recovered_module) {
                Ok(family) => family,
                Err(error) => return error.into_compile_error(),
            }
        } else {
            None
        };
        let start_atoms = if self.generate_parsers {
            start_set::expand_start_atoms(&self.rules)
        } else {
            TokenStream2::new()
        };
        quote! {
            #warnings
            #tree_model

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) struct SyntaxGrammarRecursiveRule {
                pub name: &'static str,
                pub output: &'static str,
            }

            #[derive(Debug, Clone, Copy)]
            pub(crate) struct SyntaxGrammarField {
                pub kind: &'static str,
                pub name: &'static str,
                pub parser: &'static str,
                pub recovery: SyntaxGrammarRecoveryExpr,
                pub recovery_boundary: bool,
                pub conditions: &'static [SyntaxGrammarCondition],
            }

            pub(crate) type SyntaxGrammarCondition = ::jbotci_dialect::DialectFeatureCondition;


            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) enum SyntaxGrammarRecoveryExpr {
                Cmavo(Cmavo),
                Selmaho(Selmaho),
                WordCategory(crate::SyntaxWordCategory),
                Opt(&'static SyntaxGrammarRecoveryExpr),
                Many(&'static SyntaxGrammarRecoveryExpr),
                Many1(&'static SyntaxGrammarRecoveryExpr),
                Boxed(&'static SyntaxGrammarRecoveryExpr),
                Arc(&'static SyntaxGrammarRecoveryExpr),
                WithFreeModifiers {
                    inner: &'static SyntaxGrammarRecoveryExpr,
                    condition: Option<SyntaxGrammarCondition>,
                },
                Ignored(&'static SyntaxGrammarRecoveryExpr),
                NotNextSelmaho(Selmaho),
                Lookahead(&'static SyntaxGrammarRecoveryExpr),
                Not(&'static SyntaxGrammarRecoveryExpr),
                Choice(&'static [SyntaxGrammarRecoveryExpr]),
                Sequence(&'static [SyntaxGrammarRecoveryExpr]),
                RelationWord,
                Rule(&'static str),
                Opaque(&'static str),
            }

            #[derive(Debug, Clone, Copy)]
            pub(crate) struct SyntaxGrammarRule {
                pub kind: &'static str,
                pub name: &'static str,
                pub arguments: &'static [&'static str],
                pub output: &'static str,
                pub context: Option<&'static str>,
                pub fields: &'static [SyntaxGrammarField],
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) enum SyntaxGrammarAnchorToken {
                Cmavo(Cmavo),
                Selmaho(Selmaho),
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) enum SyntaxGrammarAnchorOrigin {
                LiteralRun,
                RepetitionElementFirst,
                FieldFirst,
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) struct SyntaxGrammarAnchorTokenSet {
                pub tokens: &'static [SyntaxGrammarAnchorToken],
                pub conditions: &'static [SyntaxGrammarCondition],
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) struct SyntaxGrammarAnchorRun {
                pub start_tokens: &'static [SyntaxGrammarAnchorToken],
                pub resume_field: usize,
                pub origin: SyntaxGrammarAnchorOrigin,
                pub boundary_resync: bool,
                pub conditions: &'static [SyntaxGrammarCondition],
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) struct SyntaxGrammarFieldAnchors {
                pub field_index: usize,
                pub field_name: &'static str,
                pub anchors: &'static [SyntaxGrammarAnchorRun],
            }

            /// A parser step that reads the word which ends its rule.
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) struct SyntaxGrammarClosingSite {
                pub rule: &'static str,
                /// The `constructor_name` of the node that the rule makes.
                pub constructor: &'static str,
                pub parser_step: usize,
                pub field_name: &'static str,
                pub cmavo: Cmavo,
                pub conditions: &'static [SyntaxGrammarCondition],
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) struct SyntaxGrammarRuleAnchorMetadata {
                pub rule: &'static str,
                pub first: &'static [SyntaxGrammarAnchorTokenSet],
                pub fields: &'static [SyntaxGrammarFieldAnchors],
                pub closing_sites: &'static [SyntaxGrammarClosingSite],
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub(crate) struct SyntaxGrammarSubtextContainer {
                pub rule: &'static str,
                pub opener_field: usize,
                pub opener_tokens: &'static [SyntaxGrammarAnchorToken],
                pub text_field: usize,
                pub closer_field: usize,
                pub closer_tokens: &'static [SyntaxGrammarAnchorToken],
            }

            pub(crate) const SYNTAX_GRAMMAR_ENV: &str = #env;
            #start_atoms
            #(#parser_functions)*
            #(#recovery_checkpoint_parser_functions)*
            #(#recovered_parser_functions)*
            #recursive_family
            #recovery_checkpoint_recursive_family
            #recovered_recursive_family

            pub(crate) const SYNTAX_GRAMMAR_RECURSIVE_RULES: &[SyntaxGrammarRecursiveRule] = &[
                #(#recursive),*
            ];
            pub(crate) const SYNTAX_GRAMMAR_RULES: &[SyntaxGrammarRule] = &[
                #(#rules),*
            ];
            #anchor_metadata

            #[bityzba::requires(!name.is_empty())]
            #[bityzba::ensures(ret.as_ref().is_none_or(|rule| rule.name == name))]
            pub(crate) fn syntax_grammar_rule_by_name(
                name: &str,
            ) -> Option<&'static SyntaxGrammarRule> {
                match name {
                    #(#rule_lookup_arms,)*
                    _ => None,
                }
            }
        }
    }
}

impl Parse for SyntaxGrammar {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let warnings = if input.peek(kw::warnings) {
            Some(input.parse()?)
        } else {
            None
        };
        let tree_model = if input.peek(kw::tree_model) {
            Some(parse_tree_model_block(input)?)
        } else {
            None
        };

        let (generate_model, model_outputs) = if input.peek(kw::model) {
            input.parse::<kw::model>()?;
            let model_outputs = if input.peek(syn::token::Brace) {
                Some(parse_model_output_filter(input)?)
            } else {
                None
            };
            input.parse::<Token![;]>()?;
            (true, model_outputs)
        } else {
            (false, None)
        };

        let env = if input.peek(kw::env) {
            input.parse::<kw::env>()?;
            let env = input.parse()?;
            input.parse::<Token![;]>()?;
            Some(env)
        } else {
            None
        };

        let generate_parsers = if env.is_some() && input.peek(kw::strict_parsers) {
            input.parse::<kw::strict_parsers>()?;
            input.parse::<Token![;]>()?;
            true
        } else {
            false
        };

        let mut recursive = Vec::new();
        let mut parsed_rules = Vec::new();
        while !input.is_empty() {
            if input.peek(kw::recursive) {
                if !recursive.is_empty() {
                    return Err(input.error("duplicate `recursive` block"));
                }
                recursive = parse_recursive_block(input)?;
            } else if input.peek(kw::alias) {
                parsed_rules.push(new!(ParsedRule::Resolved(Rule::Alias(input.parse()?))));
            } else if input.peek(kw::terminal) {
                parsed_rules.push(new!(ParsedRule::Resolved(Rule::Terminal(
                    parse_terminal_rule(input)?
                ))));
            } else if input.peek(kw::rule) || input.peek(Token![#]) {
                parsed_rules.push(parse_explicit_rule(input)?);
            } else {
                return Err(input.error("expected `recursive`, `alias`, `terminal`, or `rule`"));
            }
        }
        validate_unique_recursive_rules(&recursive)?;
        let rules = resolve_enum_splices(UniqueParsedRules::new(parsed_rules)?)?;
        validate_unique_rules(rules.iter().flat_map(Rule::model_rules).map(Rule::name))?;

        Ok(Self {
            warnings,
            tree_model,
            generate_model,
            model_outputs,
            env,
            generate_parsers,
            recursive,
            rules,
        })
    }
}

#[requires(true)]
#[ensures(true)]
fn validate_unique_recursive_rules(rules: &[RecursiveRule]) -> Result<()> {
    let mut names = BTreeSet::new();
    for rule in rules {
        if !names.insert(unraw(&rule.name).to_string()) {
            return Err(syn::Error::new_spanned(
                &rule.name,
                "duplicate recursive rule declaration",
            ));
        }
    }
    Ok(())
}

/// Rule names must be unique, and so must the syntax type each name denotes. A branch's public
/// field is named for the rule whose syntax type the branch yields ([`EnumBranch::field_name`]),
/// which is only well-defined while that mapping is injective: `foo_bar` and `foo__bar` would both
/// denote `FooBarSyntax`, and the field name would then depend on which rule sorts first.
#[requires(true)]
#[ensures(true)]
fn validate_unique_rules<'a>(rule_names: impl Iterator<Item = &'a Ident>) -> Result<()> {
    let mut names = BTreeSet::new();
    let mut syntax_types = BTreeMap::new();
    for name in rule_names {
        if !names.insert(unraw(name).to_string()) {
            return Err(syn::Error::new_spanned(
                name,
                "duplicate grammar rule declaration",
            ));
        }
        let syntax_type = syntax_type_ident_for_rule(&unraw(name).to_string()).to_string();
        if let Some(previous) = syntax_types.insert(syntax_type.clone(), unraw(name).to_string()) {
            return Err(syn::Error::new_spanned(
                name,
                format!(
                    "grammar rule `{}` denotes syntax type `{syntax_type}`, as does rule \
                     `{previous}`; branch fields are named for the one rule of their output type",
                    unraw(name)
                ),
            ));
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn parse_tree_model_block(input: ParseStream<'_>) -> Result<syn::File> {
    input.parse::<kw::tree_model>()?;
    let content;
    braced!(content in input);
    let attrs = content.call(syn::Attribute::parse_inner)?;
    let mut items = Vec::new();
    while !content.is_empty() {
        items.push(content.parse()?);
    }
    Ok(syn::File {
        shebang: None,
        frontmatter: None,
        attrs,
        items,
    })
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|outputs| !outputs.is_empty()))]
fn parse_model_output_filter(input: ParseStream<'_>) -> Result<BTreeSet<String>> {
    let content;
    braced!(content in input);
    let mut outputs = BTreeSet::new();
    while !content.is_empty() {
        let ident: Ident = content.parse()?;
        outputs.insert(unraw(&ident).to_string());
        if content.peek(Token![,]) {
            content.parse::<Token![,]>()?;
        } else if !content.is_empty() {
            return Err(content.error("expected `,` between generated model output names"));
        }
    }
    if outputs.is_empty() {
        return Err(content.error("generated model output filter cannot be empty"));
    }
    Ok(outputs)
}

#[requires(true)]
#[ensures(true)]
fn expand_tree_model_block(file: &syn::File) -> TokenStream2 {
    let attrs = &file.attrs;
    let items = &file.items;
    quote! {
        jbotci_tree::tree_model! {
            #(#attrs)*
            #(#items)*
        }
    }
}

impl SyntaxGrammar {
    #[requires(true)]
    #[ensures(true)]
    fn resolved_model_outputs(&self) -> Option<BTreeSet<String>> {
        if !self.generate_model {
            return None;
        }
        if let Some(outputs) = &self.model_outputs {
            return Some(outputs.clone());
        }
        let outputs = self
            .rules
            .iter()
            .flat_map(Rule::model_rules)
            .filter_map(|rule| match rule {
                Rule::Alias(_) => None,
                Rule::Terminal(_) => {
                    unreachable!("terminal schemas contain only products and their enum")
                }
                Rule::Struct(rule) => simple_type_ident(&rule.output),
                Rule::Enum(rule) => simple_type_ident(&rule.output),
            })
            .map(|ident| unraw(ident).to_string())
            .collect::<BTreeSet<_>>();
        Some(outputs)
    }

    #[requires(true)]
    #[ensures(true)]
    fn generates_model_output(&self, output: &Type) -> ::core::primitive::bool {
        output_is_generated_model(self.generate_model, &self.resolved_model_outputs(), output)
    }

    #[requires(true)]
    #[ensures(true)]
    fn generates_model_output_name(&self, output: &str) -> ::core::primitive::bool {
        self.generate_model
            && self
                .resolved_model_outputs()
                .as_ref()
                .is_none_or(|outputs| outputs.contains(output))
    }

    #[requires(true)]
    #[ensures(true)]
    fn rule_has_local_parser(&self, output: &Type) -> ::core::primitive::bool {
        !self.generate_model || self.model_outputs.is_none() || self.generates_model_output(output)
    }

    #[requires(true)]
    #[ensures(true)]
    fn parser_type_tokens(&self, output: &Type) -> TokenStream2 {
        parser_type_tokens(output, self.generate_model, &self.resolved_model_outputs())
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_generated_tree_model(&self, type_env: &GrammarTypeEnv) -> Result<TokenStream2> {
        let attrs = self
            .tree_model
            .as_ref()
            .map(|file| file.attrs.as_slice())
            .unwrap_or(&[]);
        let manual_items = self
            .tree_model
            .as_ref()
            .map(|file| file.items.as_slice())
            .unwrap_or(&[]);
        let generated_model = self.generated_tree_model_items(type_env)?;
        let generated_items = generated_model.tree_items;
        let support_items = generated_model.support_items;
        Ok(quote! {
            jbotci_tree::tree_model! {
                #(#attrs)*
                #(#manual_items)*
                #(#generated_items)*
            }
            #support_items
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn generated_tree_model_items(&self, type_env: &GrammarTypeEnv) -> Result<GeneratedTreeModel> {
        let mut structs = BTreeMap::<String, GeneratedStructModel>::new();
        let mut enums = BTreeMap::<String, Vec<GeneratedVariantModel>>::new();
        let mut enum_declarations = BTreeMap::<String, (Vec<Attribute>, Ident)>::new();
        let mut chain_link_element_fields = BTreeSet::<(String, String)>::new();
        let mut constructor_labels = BTreeMap::<String, String>::new();
        let mut elidable_terminator_fields = BTreeMap::<String, String>::new();
        for rule in self.rules.iter().flat_map(Rule::model_rules) {
            collect_chain_link_element_fields_for_rule(
                rule,
                type_env,
                &mut chain_link_element_fields,
            )?;
            let rule = match rule {
                Rule::Alias(_) => continue,
                Rule::Terminal(_) => unreachable!("terminal schemas contain no terminals"),
                Rule::Struct(rule) => rule,
                Rule::Enum(rule) => {
                    let Some(output) = simple_type_ident(&rule.output) else {
                        continue;
                    };
                    if !self.generates_model_output_name(&unraw(output).to_string()) {
                        continue;
                    }
                    let enum_name = unraw(output).to_string();
                    if let Some((_, existing_rule)) = enum_declarations
                        .insert(enum_name.clone(), (rule.attrs.clone(), rule.name.clone()))
                    {
                        return Err(syn::Error::new_spanned(
                            &rule.name,
                            format!(
                                "cannot generate one enum `{enum_name}` from both `{}` and `{}`; generated model ownership must be one rule per enum",
                                unraw(&existing_rule),
                                unraw(&rule.name),
                            ),
                        ));
                    }
                    let enum_constructor = generated_constructor_name(output);
                    constructor_labels.insert(enum_constructor.clone(), rule.context.value());
                    for branch in &rule.branches {
                        let Some(branch_output) = rule.branch_output(branch, type_env) else {
                            return Err(syn::Error::new_spanned(
                                &branch.name,
                                "enum branches must reference a known type-producing rule or recursive parser argument",
                            ));
                        };
                        let variant = enum_variant_ident_for_output(branch_output, &branch.name)?;
                        let variant_constructor = unraw(&variant).to_string();
                        constructor_labels.insert(
                            variant_constructor.clone(),
                            self.rule_context_label(&branch.name)
                                .unwrap_or_else(|| rule.context.value()),
                        );
                        let target_constructor =
                            simple_type_ident(branch_output).map(generated_constructor_name);
                        let field_name = branch.field_name(branch_output, type_env)?;
                        let field = new!(GeneratedFieldModel {
                            attrs: branch
                                .attrs
                                .iter()
                                .filter(|attr| path_is_ident(attr.path(), "doc"))
                                .cloned()
                                .collect(),
                            name: field_name,
                            ty: branch.containment(branch_output, type_env).stored_type(),
                        });
                        push_generated_variant(
                            &mut enums,
                            unraw(output).to_string(),
                            GeneratedVariantModel::from_data(data!(GeneratedVariantModel {
                                attrs: branch.attrs.clone(),
                                variant,
                                branch_name: branch.name.clone(),
                                rule_name: rule.name.clone(),
                                target_constructor,
                                fields: vec![field],
                                tuple: true,
                            })),
                        )?;
                    }
                    continue;
                }
            };
            let Some(output) = simple_type_ident(&rule.output) else {
                continue;
            };
            if !self.generates_model_output_name(&unraw(output).to_string()) {
                continue;
            }
            let key = unraw(output).to_string();
            for (field, cmavo) in rule.generated_elidable_terminator_fields()? {
                if let Some(existing) =
                    elidable_terminator_fields.insert(field.clone(), cmavo.clone())
                    && existing != cmavo
                {
                    return Err(syn::Error::new_spanned(
                        &rule.name,
                        format!(
                            "field `{field}` is annotated with both `{existing}` and `{cmavo}` elidable terminators",
                        ),
                    ));
                }
            }
            let plan = rule.field_plan();
            let fields = rule.generated_model_fields_from_plan(&plan, type_env)?;
            if let Some(context) = &rule.context {
                constructor_labels.insert(generated_constructor_name(output), context.value());
            }
            if let Some(existing) = structs.get(&key) {
                return Err(syn::Error::new_spanned(
                    &rule.name,
                    format!(
                        "cannot generate one struct `{key}` from both `{}` and `{}`; generated model ownership must be one rule per struct",
                        unraw(&existing.rule_name),
                        unraw(&rule.name)
                    ),
                ));
            }
            structs.insert(
                key,
                new!(GeneratedStructModel {
                    attrs: rule.attrs.clone(),
                    visibility: quote!(pub),
                    ident: output.clone(),
                    rule_name: rule.name.clone(),
                    parser_step_count: plan.parser_step_count,
                    field_indices: plan.model_field_indices(),
                    fields,
                }),
            );
        }
        for output in enums.keys() {
            if structs.contains_key(output) {
                return Err(syn::Error::new_spanned(
                    ident_from_name(output, proc_macro2::Span::call_site())?,
                    format!(
                        "cannot generate `{output}` as both a struct and an enum; use an explicit enum rule for alternatives"
                    ),
                ));
            }
        }
        require_generated_model_documentation(&structs, &enums, &enum_declarations)?;

        let mut items = Vec::new();
        items.extend(structs.values().map(GeneratedStructModel::expand));
        for (name, variants) in &enums {
            let ident = ident_from_name(name, proc_macro2::Span::call_site())?;
            let (attrs, _) = enum_declarations
                .get(name)
                .expect("every generated enum has its declaration metadata");
            let doc_attrs = attrs
                .iter()
                .filter(|attr| path_is_ident(attr.path(), "doc"));
            let other_attrs = attrs
                .iter()
                .filter(|attr| !path_is_ident(attr.path(), "doc"));
            // Variant arms already state the invariant. A global `true` beside
            // them is redundant. An enum with no variants keeps the sole marker.
            let global_invariant = variants
                .is_empty()
                .then(|| quote!(#[bityzba::invariant(true)]));
            let invariants = variants.iter().map(GeneratedVariantModel::invariant_attr);
            items.push(quote! {
                #(#doc_attrs)*
                #global_invariant
                #(#invariants)*
                #(#other_attrs)*
                #[derive(Debug, Clone, PartialEq, Eq, ::serde::Serialize)]
                pub enum #ident {
                    #(#variants,)*
                }
            });
        }
        let chain_link_element_fields = chain_link_element_fields
            .iter()
            .map(|(constructor, field)| quote!((#constructor, #field)));
        let constructor_label_items = constructor_labels
            .iter()
            .map(|(constructor, label)| quote!((#constructor, #label)));
        let elidable_terminator_items = elidable_terminator_fields
            .iter()
            .map(|(field, cmavo)| {
                let cmavo = ident_from_name(cmavo, proc_macro2::Span::call_site())?;
                Ok(quote!(GeneratedModelElidableTerminator {
                    field: #field,
                    cmavo: Cmavo::#cmavo,
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        let struct_schema_items = structs.values().map(|model| model.expand_schema(&structs));
        let variant_schema_items = enums
            .iter()
            .map(|(enum_name, variants)| {
                let enum_ident = ident_from_name(enum_name, proc_macro2::Span::call_site())?;
                let enum_constructor = generated_constructor_name(&enum_ident);
                Ok(variants
                    .iter()
                    .map(|variant| variant.expand_schema(&enum_constructor, &structs))
                    .collect::<Vec<_>>())
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten();
        let field_schema_items = struct_schema_items.chain(variant_schema_items);
        let support_items = quote! {
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub enum GeneratedModelConstructorShape {
                NamedStruct,
                TupleNewtype,
                DispatchVariant,
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct GeneratedModelFieldSchema {
                pub name: &'static str,
                pub positional: bool,
                pub model_index: usize,
                pub parser_index: Option<usize>,
                pub primary: bool,
                pub skip: bool,
                pub has_with_free_modifiers: bool,
                pub is_optional: bool,
                pub is_sequence: bool,
                pub is_chain: bool,
                pub value_struct_constructor: Option<&'static str>,
                pub chain_link_struct_constructor: Option<&'static str>,
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct GeneratedModelConstructorSchema {
                pub enum_constructor: Option<&'static str>,
                pub constructor: &'static str,
                pub rule_name: &'static str,
                pub shape: GeneratedModelConstructorShape,
                pub target_constructor: Option<&'static str>,
                pub parser_step_count: usize,
                pub fields: &'static [GeneratedModelFieldSchema],
            }

            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct GeneratedModelElidableTerminator {
                pub field: &'static str,
                pub cmavo: Cmavo,
            }



            #[doc(hidden)]
            pub const GENERATED_MODEL_CHAIN_LINK_TREE_ELEMENT_FIELDS: &[(&str, &str)] = &[
                #(#chain_link_element_fields,)*
            ];

            #[doc(hidden)]
            pub const GENERATED_MODEL_CONSTRUCTOR_LABELS: &[(&str, &str)] = &[
                #(#constructor_label_items,)*
            ];

            #[doc(hidden)]
            pub const GENERATED_MODEL_ELIDABLE_TERMINATORS: &[GeneratedModelElidableTerminator] = &[
                #(#elidable_terminator_items,)*
            ];

            #[doc(hidden)]
            pub const GENERATED_MODEL_FIELD_SCHEMAS: &[GeneratedModelConstructorSchema] = &[
                #(#field_schema_items,)*
            ];
        };
        Ok(GeneratedTreeModel {
            tree_items: items,
            support_items,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn rule_context_label(&self, name: &Ident) -> Option<String> {
        let name = unraw(name).to_string();
        self.rules
            .iter()
            .flat_map(Rule::model_rules)
            .find(|rule| *rule.name() == name)
            .and_then(Rule::context_label)
    }
}

#[invariant(true)]
struct GeneratedTreeModel {
    tree_items: Vec<TokenStream2>,
    support_items: TokenStream2,
}

#[requires(true)]
#[ensures(true)]
fn collect_chain_link_element_fields_for_rule(
    rule: &Rule,
    type_env: &GrammarTypeEnv,
    fields: &mut BTreeSet<(String, String)>,
) -> Result<()> {
    let Some(argument_types) = rule.argument_types(type_env) else {
        return Ok(());
    };
    match rule {
        Rule::Alias(rule) => collect_chain_link_element_fields_for_parser_expr(
            &rule.parser,
            type_env,
            &argument_types,
            fields,
        ),
        Rule::Struct(rule) => {
            for field in &rule.fields {
                collect_chain_link_element_fields_for_parser_expr(
                    &field.parser,
                    type_env,
                    &argument_types,
                    fields,
                )?;
            }
            Ok(())
        }
        Rule::Enum(_) => Ok(()),
        Rule::Terminal(rule) => {
            for model in &rule.models {
                collect_chain_link_element_fields_for_rule(model, type_env, fields)?;
            }
            Ok(())
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn collect_chain_link_element_fields_for_parser_expr(
    expr: &ParserExpr,
    type_env: &GrammarTypeEnv,
    argument_types: &BTreeMap<String, Type>,
    fields: &mut BTreeSet<(String, String)>,
) -> Result<()> {
    match expr {
        ParserExpr::Rust(expr) => {
            if let Expr::Array(array) = expr
                && let Some(vector) = array_vector_expr(array)
            {
                collect_chain_link_element_fields_for_parser_expr(
                    &ParserExpr::Vector(vector),
                    type_env,
                    argument_types,
                    fields,
                )?;
            }
        }
        ParserExpr::Vector(expr) => {
            for item in &expr.items {
                collect_chain_link_element_fields_for_vector_item(
                    item,
                    type_env,
                    argument_types,
                    fields,
                )?;
            }
        }
        ParserExpr::Chain(expr) => {
            let link =
                parser_output_type(&expr.links, type_env, argument_types).ok_or_else(|| {
                    syn::Error::new_spanned(
                        expr.to_token_stream(),
                        "cannot infer chain link output type for generated Tree metadata",
                    )
                })?;
            let link_ty = syn::parse2::<Type>(link).map_err(|error| {
                syn::Error::new_spanned(
                    expr.to_token_stream(),
                    format!("cannot parse chain link output type: {error}"),
                )
            })?;
            let link_ident = simple_type_ident(&link_ty).ok_or_else(|| {
                syn::Error::new_spanned(
                    expr.to_token_stream(),
                    "chain link parser must produce a generated struct type",
                )
            })?;
            fields.insert((
                generated_constructor_name(link_ident),
                unraw(&expr.element).to_string(),
            ));
            collect_chain_link_element_fields_for_parser_expr(
                &expr.first,
                type_env,
                argument_types,
                fields,
            )?;
            collect_chain_link_element_fields_for_parser_expr(
                &expr.links,
                type_env,
                argument_types,
                fields,
            )?;
        }
        ParserExpr::Postfix { receiver, .. } => {
            collect_chain_link_element_fields_for_parser_expr(
                receiver,
                type_env,
                argument_types,
                fields,
            )?;
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn collect_chain_link_element_fields_for_vector_item(
    item: &VectorItem,
    type_env: &GrammarTypeEnv,
    argument_types: &BTreeMap<String, Type>,
    fields: &mut BTreeSet<(String, String)>,
) -> Result<()> {
    let parser = match item {
        VectorItem::One(parser)
        | VectorItem::Spread(parser)
        | VectorItem::ZeroOrMore(parser)
        | VectorItem::ZeroOrMoreSpread(parser)
        | VectorItem::OneOrMore(parser)
        | VectorItem::OneOrMoreSpread(parser)
        | VectorItem::Assert { parser, .. } => parser,
    };
    collect_chain_link_element_fields_for_parser_expr(parser, type_env, argument_types, fields)
}

#[requires(true)]
#[ensures(true)]
fn push_generated_variant(
    enums: &mut BTreeMap<String, Vec<GeneratedVariantModel>>,
    output: String,
    variant: GeneratedVariantModel,
) -> Result<()> {
    let variants = enums.entry(output).or_default();
    if let Some(existing) = variants
        .iter()
        .find(|existing| unraw(&existing.variant) == unraw(&variant.variant))
    {
        return Err(syn::Error::new_spanned(
            &variant.rule_name,
            format!(
                "cannot generate enum variant `{}` from both `{}` and `{}`; generated model ownership must be one rule per enum variant",
                unraw(&variant.variant),
                unraw(&existing.rule_name),
                unraw(&variant.rule_name)
            ),
        ));
    }
    variants.push(variant);
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn token_streams_match(left: &TokenStream2, right: &TokenStream2) -> ::core::primitive::bool {
    token_key(left.clone()) == token_key(right.clone())
}

#[requires(true)]
#[ensures(true)]
fn type_token_streams_match(left: &TokenStream2, right: &TokenStream2) -> ::core::primitive::bool {
    if token_streams_match(left, right) {
        return true;
    }
    let Ok(left) = syn::parse2::<Type>(left.clone()) else {
        return false;
    };
    let Ok(right) = syn::parse2::<Type>(right.clone()) else {
        return false;
    };
    canonical_type_key(&left)
        .is_some_and(|left| canonical_type_key(&right).is_some_and(|right| left == right))
}

#[requires(true)]
#[ensures(true)]
fn canonical_type_key(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(path) if path.qself.is_none() => canonical_path_key(&path.path),
        Type::Tuple(tuple) => {
            let elems = tuple
                .elems
                .iter()
                .map(canonical_type_key)
                .collect::<Option<Vec<_>>>()?
                .join(",");
            Some(format!("({elems})"))
        }
        Type::Paren(paren) => canonical_type_key(&paren.elem),
        Type::Group(group) => canonical_type_key(&group.elem),
        Type::Reference(reference) => {
            let inner = canonical_type_key(&reference.elem)?;
            let mut prefix = String::from("&");
            if let Some(lifetime) = &reference.lifetime {
                prefix.push_str(&token_key(lifetime.to_token_stream()));
                prefix.push(' ');
            }
            if reference.mutability.is_some() {
                prefix.push_str("mut ");
            }
            Some(format!("{prefix}{inner}"))
        }
        _ => Some(token_key(ty.to_token_stream())),
    }
}

/// A path ending in `Vec` or `Vec1` names the grammar's collection type.
/// Grammars must keep these names unshadowed.
#[requires(true)]
#[ensures(true)]
fn canonical_path_key(path: &Path) -> Option<String> {
    let last_segment = path.segments.last()?;
    let is_vector_collection =
        unraw(&last_segment.ident) == "Vec" || unraw(&last_segment.ident) == "Vec1";
    if is_vector_collection {
        return canonical_path_arguments(&last_segment.arguments)
            .map(|args| format!("{}{}", unraw(&last_segment.ident), args));
    }

    let segments = path
        .segments
        .iter()
        .map(|segment| {
            let ident = &segment.ident;
            canonical_path_arguments(&segment.arguments)
                .map(|args| format!("{}{}", token_key(quote!(#ident)), args))
        })
        .collect::<Option<Vec<_>>>()?
        .join("::");
    if path.leading_colon.is_some() {
        Some(format!("::{segments}"))
    } else {
        Some(segments)
    }
}

#[requires(true)]
#[ensures(true)]
fn canonical_path_arguments(arguments: &PathArguments) -> Option<String> {
    match arguments {
        PathArguments::None => Some(String::new()),
        PathArguments::AngleBracketed(arguments) => {
            let arguments = arguments
                .args
                .iter()
                .map(|argument| match argument {
                    GenericArgument::Type(ty) => canonical_type_key(ty),
                    _ => Some(token_key(argument.to_token_stream())),
                })
                .collect::<Option<Vec<_>>>()?
                .join(",");
            Some(format!("<{arguments}>"))
        }
        PathArguments::Parenthesized(arguments) => Some(token_key(arguments.to_token_stream())),
    }
}

#[requires(name.chars().any(|ch| ch != '_' && ch != '-' && ch != ' '))]
#[ensures(!ret.is_empty())]
fn pascal_case_name(name: &str) -> String {
    let mut out = String::new();
    let mut uppercase_next = true;
    for ch in name.chars() {
        if ch == '_' || ch == '-' || ch == ' ' {
            uppercase_next = true;
            continue;
        }
        if uppercase_next {
            out.extend(ch.to_uppercase());
            uppercase_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

#[requires(true)]
#[ensures(true)]
fn syntax_type_ident_for_rule(name: &str) -> Ident {
    let base = pascal_case_name(name);
    format_ident!("{base}Syntax")
}

#[requires(true)]
#[ensures(true)]
fn syntax_type_for_rule(name: &Ident) -> Type {
    let ident = syntax_type_ident_for_rule(&unraw(name).to_string());
    parse_quote!(#ident)
}

/// Requires `///` documentation on every generated model type, enum, enum variant and field.
///
/// The generated model is the public syntax tree of the crate that declares the grammar, and its
/// documentation comes only from the grammar declaration. This check reports every undocumented
/// item at once, so that one build lists all of them. Each error points at the grammar rule,
/// branch or field that declares the item, because the generated type and variant names have no
/// source location of their own.
///
/// An enum variant's payload field takes its documentation from the same branch, so checking the
/// variant also covers its field.
#[requires(enums.keys().all(|name| enum_declarations.contains_key(name)))]
#[ensures(true)]
fn require_generated_model_documentation(
    structs: &BTreeMap<String, GeneratedStructModel>,
    enums: &BTreeMap<String, Vec<GeneratedVariantModel>>,
    enum_declarations: &BTreeMap<String, (Vec<Attribute>, Ident)>,
) -> Result<()> {
    let mut errors = Vec::new();
    let mut require = |attrs: &[Attribute], site: &Ident, item: String| {
        if let Err(error) = require_documentation(attrs, site, &item) {
            errors.push(error);
        }
    };
    for model in structs.values() {
        let ty = unraw(&model.ident);
        require(&model.attrs, &model.rule_name, format!("model type `{ty}`"));
        for field in &model.fields {
            let name = &field.name;
            require(
                &field.attrs,
                name,
                format!("model field `{}` of `{ty}`", unraw(name)),
            );
        }
    }
    for (name, variants) in enums {
        let (attrs, rule_name) = &enum_declarations[name];
        require(attrs, rule_name, format!("model enum `{name}`"));
        for variant in variants {
            let variant_name = unraw(&variant.variant);
            require(
                &variant.attrs,
                &variant.branch_name,
                format!("enum variant `{name}::{variant_name}`"),
            );
        }
    }
    let mut errors = errors.into_iter();
    match errors.next() {
        None => Ok(()),
        Some(mut first) => {
            for error in errors {
                first.combine(error);
            }
            Err(first)
        }
    }
}

/// Checks that `attrs` hold at least one `///` line with text in it.
#[requires(!item.is_empty())]
#[ensures(ret.is_err() || attrs.iter().any(|attr| path_is_ident(attr.path(), "doc")))]
fn require_documentation(attrs: &[Attribute], site: &Ident, item: &str) -> Result<()> {
    let documented = attrs.iter().any(|attr| {
        path_is_ident(attr.path(), "doc")
            && matches!(
                &attr.meta,
                Meta::NameValue(name_value)
                    if matches!(
                        &name_value.value,
                        Expr::Lit(expr)
                            if matches!(&expr.lit, Lit::Str(doc) if !doc.value().trim().is_empty())
                    )
            )
    });
    if documented {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            site,
            format!("generated {item} needs `///` documentation"),
        ))
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_constructor_name(output: &Ident) -> String {
    let output = unraw(output).to_string();
    output
        .strip_suffix("Syntax")
        .unwrap_or(output.as_str())
        .to_owned()
}

#[requires(true)]
#[ensures(true)]
fn enum_variant_ident_for_output(output: &Type, fallback: &Ident) -> Result<Ident> {
    let Some(output) = simple_type_ident(output) else {
        let variant = pascal_case_name(&unraw(fallback).to_string());
        return ident_from_name(&variant, fallback.span());
    };
    let span = output.span();
    let output = unraw(output).to_string();
    let variant = output.strip_suffix("Syntax").unwrap_or(&output);
    ident_from_name(variant, span)
}

#[invariant(field_indices.len() == fields.len(), "each generated struct field carries its plan indices")]
struct GeneratedStructModel {
    attrs: Vec<Attribute>,
    visibility: TokenStream2,
    ident: Ident,
    rule_name: Ident,
    parser_step_count: usize,
    field_indices: Vec<(usize, Option<usize>)>,
    fields: Vec<GeneratedFieldModel>,
}

impl GeneratedStructModel {
    #[requires(true)]
    #[ensures(true)]
    fn expand(&self) -> TokenStream2 {
        let doc_attrs = self
            .attrs
            .iter()
            .filter(|attr| path_is_ident(attr.path(), "doc"));
        let other_attrs = self
            .attrs
            .iter()
            .filter(|attr| !path_is_ident(attr.path(), "doc"));
        let visibility = &self.visibility;
        let ident = &self.ident;
        if self.fields.len() == 1 {
            let fields = self
                .fields
                .iter()
                .map(GeneratedFieldModel::expand_tuple_struct);
            return quote! {
                #(#doc_attrs)*
                #[bityzba::invariant(true)]
                #(#other_attrs)*
                #[derive(Debug, Clone, PartialEq, Eq, ::serde::Serialize)]
                #visibility struct #ident(#(#fields),*);
            };
        }
        let fields = self
            .fields
            .iter()
            .map(GeneratedFieldModel::expand_named_struct);
        quote! {
            #(#doc_attrs)*
            #[bityzba::invariant(true)]
            #(#other_attrs)*
            #[derive(Debug, Clone, PartialEq, Eq, ::serde::Serialize)]
            #visibility struct #ident {
                #(#fields,)*
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_schema(&self, structs: &BTreeMap<String, GeneratedStructModel>) -> TokenStream2 {
        let constructor = generated_constructor_name(&self.ident);
        let rule_name = unraw(&self.rule_name).to_string();
        let positional = self.fields.len() == 1;
        let shape = if positional {
            quote!(GeneratedModelConstructorShape::TupleNewtype)
        } else {
            quote!(GeneratedModelConstructorShape::NamedStruct)
        };
        let parser_step_count = self.parser_step_count;
        let fields = self.fields.iter().zip(&self.field_indices).map(
            |(field, &(model_index, parser_index))| {
                field.expand_schema(positional, model_index, parser_index, structs)
            },
        );
        quote! {
            GeneratedModelConstructorSchema {
                enum_constructor: None,
                constructor: #constructor,
                rule_name: #rule_name,
                shape: #shape,
                target_constructor: None,
                parser_step_count: #parser_step_count,
                fields: &[#(#fields,)*],
            }
        }
    }
}

#[invariant(!fields.is_empty(), "generated enum variants carry at least one field")]
struct GeneratedVariantModel {
    attrs: Vec<Attribute>,
    variant: Ident,
    /// The grammar branch that declares this variant; errors about the variant point at it.
    branch_name: Ident,
    rule_name: Ident,
    target_constructor: Option<String>,
    fields: Vec<GeneratedFieldModel>,
    tuple: bool,
}

impl GeneratedVariantModel {
    #[requires(true)]
    #[ensures(true)]
    fn invariant_attr(&self) -> TokenStream2 {
        let variant = &self.variant;
        if self.tuple {
            quote!(#[bityzba::invariant(::#variant(..) => true)])
        } else {
            quote!(#[bityzba::invariant(::#variant => true)])
        }
    }

    #[requires(!enum_constructor.is_empty())]
    #[ensures(true)]
    fn expand_schema(
        &self,
        enum_constructor: &str,
        structs: &BTreeMap<String, GeneratedStructModel>,
    ) -> TokenStream2 {
        let constructor = unraw(&self.variant).to_string();
        let rule_name = unraw(&self.rule_name).to_string();
        let target_constructor = match &self.target_constructor {
            Some(target) => quote!(Some(#target)),
            None => quote!(None),
        };
        let positional = self.tuple;
        let fields = self
            .fields
            .iter()
            .enumerate()
            .map(|(index, field)| field.expand_schema(positional, index, None, structs));
        quote! {
            GeneratedModelConstructorSchema {
                enum_constructor: Some(#enum_constructor),
                constructor: #constructor,
                rule_name: #rule_name,
                shape: GeneratedModelConstructorShape::DispatchVariant,
                target_constructor: #target_constructor,
                parser_step_count: 1usize,
                fields: &[#(#fields,)*],
            }
        }
    }
}

impl ToTokens for GeneratedVariantModel {
    fn to_tokens(&self, tokens: &mut TokenStream2) {
        let attrs = &self.attrs;
        let variant = &self.variant;
        let expanded = if self.tuple {
            let types = self
                .fields
                .iter()
                .map(GeneratedFieldModel::expand_tuple_variant);
            quote!(#(#attrs)* #variant(#(#types),*))
        } else {
            let fields = self
                .fields
                .iter()
                .map(GeneratedFieldModel::expand_variant_named);
            quote!(#(#attrs)* #variant { #(#fields,)* })
        };
        tokens.extend(expanded);
    }
}

#[invariant(
    attrs
        .iter()
        .all(|attr| matches!(&attr.style, syn::AttrStyle::Outer)),
    "generated field attributes must be outer"
)]
struct GeneratedFieldModel {
    attrs: Vec<Attribute>,
    name: Ident,
    ty: Type,
}

impl GeneratedFieldModel {
    #[requires(true)]
    #[ensures(true)]
    fn expand_named_struct(&self) -> TokenStream2 {
        let attrs = &self.attrs;
        let name = &self.name;
        let ty = &self.ty;
        quote!(#(#attrs)* pub #name: #ty)
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_variant_named(&self) -> TokenStream2 {
        let attrs = &self.attrs;
        let name = &self.name;
        let ty = &self.ty;
        quote!(#(#attrs)* #name: #ty)
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_tuple_struct(&self) -> TokenStream2 {
        let attrs = &self.attrs;
        let field_name = unraw(&self.name).to_string();
        let ty = &self.ty;
        quote!(#(#attrs)* #[tree_field_name = #field_name] pub #ty)
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_tuple_variant(&self) -> TokenStream2 {
        let attrs = &self.attrs;
        let ty = &self.ty;
        quote!(#(#attrs)* #ty)
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_schema(
        &self,
        positional: bool,
        model_index: usize,
        parser_index: Option<usize>,
        structs: &BTreeMap<String, GeneratedStructModel>,
    ) -> TokenStream2 {
        let name = unraw(&self.name).to_string();
        let parser_index = match parser_index {
            Some(index) => quote!(Some(#index)),
            None => quote!(None),
        };
        let (primary, skip) = generated_field_tree_child_flags(&self.attrs);
        let has_with_free_modifiers =
            generated_type_mentions_wrapper(&self.ty, "WithFreeModifiers");
        let is_optional = generated_type_outer_wrapper_is(&self.ty, &["Option"]);
        let is_sequence =
            generated_type_outer_wrapper_is(&self.ty, &["Vec", "Vec1", "SmallVec", "SmallVec1"])
                || matches!(&self.ty, Type::Array(_));
        let is_chain = generated_type_outer_wrapper_is(&self.ty, &["Chain"]);
        let (value_struct, chain_link_struct) = generated_field_target_structs(&self.ty, structs);
        let value_struct_constructor = match value_struct {
            Some(target) => quote!(Some(#target)),
            None => quote!(None),
        };
        let chain_link_struct_constructor = match chain_link_struct {
            Some(target) => quote!(Some(#target)),
            None => quote!(None),
        };
        quote! {
            GeneratedModelFieldSchema {
                name: #name,
                positional: #positional,
                model_index: #model_index,
                parser_index: #parser_index,
                primary: #primary,
                skip: #skip,
                has_with_free_modifiers: #has_with_free_modifiers,
                is_optional: #is_optional,
                is_sequence: #is_sequence,
                is_chain: #is_chain,
                value_struct_constructor: #value_struct_constructor,
                chain_link_struct_constructor: #chain_link_struct_constructor,
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn peel_generated_field_wrappers(ty: &Type) -> &Type {
    match ty {
        Type::Paren(paren) => peel_generated_field_wrappers(&paren.elem),
        Type::Group(group) => peel_generated_field_wrappers(&group.elem),
        Type::Array(array) => peel_generated_field_wrappers(&array.elem),
        Type::Path(path) if path.qself.is_none() => {
            if let Some(segment) = path.path.segments.last() {
                let wrapper = unraw(&segment.ident).to_string();
                if matches!(
                    wrapper.as_str(),
                    "Option"
                        | "Box"
                        | "Arc"
                        | "Vec"
                        | "Vec1"
                        | "SmallVec"
                        | "SmallVec1"
                        | "WithFreeModifiers"
                ) && let PathArguments::AngleBracketed(arguments) = &segment.arguments
                    && let Some(inner) = arguments.args.iter().find_map(|arg| match arg {
                        GenericArgument::Type(inner) => Some(inner),
                        _ => None,
                    })
                {
                    return peel_generated_field_wrappers(inner);
                }
            }
            ty
        }
        _ => ty,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_struct_constructor_if_known(
    ty: &Type,
    structs: &BTreeMap<String, GeneratedStructModel>,
) -> Option<String> {
    let ident = simple_type_ident(ty)?;
    let key = unraw(ident).to_string();
    structs
        .contains_key(&key)
        .then(|| generated_constructor_name(ident))
}

#[requires(true)]
#[ensures(true)]
fn generated_field_target_structs(
    ty: &Type,
    structs: &BTreeMap<String, GeneratedStructModel>,
) -> (Option<String>, Option<String>) {
    let peeled = peel_generated_field_wrappers(ty);
    if let Type::Path(path) = peeled
        && path.qself.is_none()
        && let Some(segment) = path.path.segments.last()
        && unraw(&segment.ident) == "Chain"
        && let PathArguments::AngleBracketed(arguments) = &segment.arguments
    {
        let mut type_args = arguments.args.iter().filter_map(|arg| match arg {
            GenericArgument::Type(inner) => Some(inner),
            _ => None,
        });
        if let (Some(first_ty), Some(link_ty)) = (type_args.next(), type_args.next()) {
            let first_peeled = peel_generated_field_wrappers(first_ty);
            let link_peeled = peel_generated_field_wrappers(link_ty);
            return (
                generated_struct_constructor_if_known(first_peeled, structs),
                generated_struct_constructor_if_known(link_peeled, structs),
            );
        }
    }
    (generated_struct_constructor_if_known(peeled, structs), None)
}

#[requires(true)]
#[ensures(true)]
fn generated_field_tree_child_flags(attrs: &[Attribute]) -> (bool, bool) {
    let mut primary = false;
    let mut skip = false;
    for attr in attrs {
        if !path_is_ident(attr.path(), "tree_child") {
            continue;
        }
        if let Ok(lit) = attr.parse_args::<syn::LitBool>() {
            if !lit.value {
                skip = true;
            }
        } else if let Ok(ident) = attr.parse_args::<Ident>()
            && unraw(&ident) == "primary"
        {
            primary = true;
        }
    }
    (primary, skip)
}

#[requires(!targets.is_empty())]
#[ensures(true)]
fn generated_type_outer_wrapper_is(ty: &Type, targets: &[&str]) -> ::core::primitive::bool {
    match ty {
        Type::Paren(paren) => generated_type_outer_wrapper_is(&paren.elem, targets),
        Type::Group(group) => generated_type_outer_wrapper_is(&group.elem, targets),
        Type::Path(path) if path.qself.is_none() => {
            path.path.segments.last().is_some_and(|segment| {
                targets
                    .iter()
                    .any(|target| unraw(&segment.ident) == *target)
            })
        }
        _ => false,
    }
}

#[requires(!wrapper.is_empty())]
#[ensures(true)]
fn generated_type_mentions_wrapper(ty: &Type, wrapper: &str) -> ::core::primitive::bool {
    match ty {
        Type::Paren(paren) => generated_type_mentions_wrapper(&paren.elem, wrapper),
        Type::Group(group) => generated_type_mentions_wrapper(&group.elem, wrapper),
        Type::Tuple(tuple) => tuple
            .elems
            .iter()
            .any(|elem| generated_type_mentions_wrapper(elem, wrapper)),
        Type::Array(array) => generated_type_mentions_wrapper(&array.elem, wrapper),
        Type::Path(path) if path.qself.is_none() => path.path.segments.last().is_some_and(|segment| {
            if unraw(&segment.ident) == wrapper {
                return true;
            }
            let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
                return false;
            };
            arguments.args.iter().any(|argument| {
                matches!(argument, GenericArgument::Type(inner) if generated_type_mentions_wrapper(inner, wrapper))
            })
        }),
        _ => false,
    }
}

impl SyntaxGrammar {
    #[requires(true)]
    #[ensures(true)]
    fn expand_strict_recursive_family(
        &self,
        flavor: StrictParserFlavor,
    ) -> Result<Option<TokenStream2>> {
        if self.recursive.is_empty() {
            return Ok(None);
        }
        let all_recursive_names = self
            .recursive
            .iter()
            .map(|rule| unraw(&rule.name).to_string())
            .collect::<BTreeSet<_>>();
        let recursive_rules = self
            .recursive
            .iter()
            .filter(|rule| !self.generate_model || self.rule_has_local_parser(&rule.output))
            .collect::<Vec<_>>();
        if recursive_rules.is_empty() {
            return Ok(None);
        }
        if !all_recursive_names.contains("free_modifier") {
            return Err(syn::Error::new_spanned(
                &recursive_rules[0].name,
                "recursive parsers require the free_modifier rule",
            ));
        }
        let local_recursive_names = recursive_rules
            .iter()
            .map(|rule| unraw(&rule.name).to_string())
            .collect::<BTreeSet<_>>();
        let family_ident = flavor.recursive_family_type();
        let family_function = flavor.recursive_family_function();
        let fields = recursive_rules.iter().map(|rule| {
            let name = &rule.name;
            let output = self.parser_type_tokens(&rule.output);
            quote!(#name: BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output>>)
        });
        let declarations = recursive_rules.iter().map(|rule| {
            let name = &rule.name;
            quote!(let mut #name = __generated_recursive_family.declare();)
        });
        let paired_family_declarations = if flavor.records_recovery_checkpoints() {
            let external = (local_recursive_names != all_recursive_names).then(|| {
                quote!(let __generated_external_normal_strict_family =
                    super::strict_generated_parser_family();)
            });
            quote! {
                let __generated_normal_strict_family = strict_generated_parser_family();
                #external
            }
        } else {
            quote!()
        };
        let definitions = recursive_rules
            .iter()
            .map(|recursive| {
                let rule = self
                    .rules
                    .iter()
                    .find(|rule| unraw(&recursive.name) == unraw(rule.name()))
                    .ok_or_else(|| {
                        syn::Error::new_spanned(
                            &recursive.name,
                            "recursive parser declaration has no matching rule",
                        )
                    })?;
                let parser_name = flavor.rule_parser_name(&unraw(rule.name()).to_string());
                let parser_arguments = rule
                    .arguments()
                    .iter()
                    .map(|argument| {
                        let argument_name = unraw(&argument).to_string();
                        if local_recursive_names.contains(&argument_name) {
                            Ok(quote!(#argument.clone().map(
                                generated_runtime::SharedSyntaxOutput::into_owned
                            )))
                        } else if all_recursive_names.contains(&argument_name) {
                            Ok(quote!(super::#family_function()
                                .#argument
                                .map(generated_runtime::SharedSyntaxOutput::into_owned)))
                        } else {
                            Err(syn::Error::new_spanned(
                                argument,
                                "recursive parser argument is not declared in the recursive block",
                            ))
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                let normal_parser_arguments = if flavor.records_recovery_checkpoints() {
                    rule.arguments()
                        .iter()
                        .map(|argument| {
                            let argument_name = unraw(&argument).to_string();
                            if local_recursive_names.contains(&argument_name) {
                                Ok(quote!(__generated_normal_strict_family
                                    .#argument
                                    .clone()
                                    .map(generated_runtime::SharedSyntaxOutput::into_owned)))
                            } else if all_recursive_names.contains(&argument_name) {
                                Ok(quote!(__generated_external_normal_strict_family
                                    .#argument
                                    .clone()
                                    .map(generated_runtime::SharedSyntaxOutput::into_owned)))
                            } else {
                                Err(syn::Error::new_spanned(
                                    argument,
                                    "normal strict parser argument is not declared in the recursive block",
                                ))
                            }
                        })
                        .collect::<Result<Vec<_>>>()?
                } else {
                    Vec::new()
                };
                let hidden_free_modifier = if local_recursive_names.contains("free_modifier") {
                    let free_modifier = format_ident!("free_modifier");
                    quote!(#free_modifier.clone().map(
                        generated_runtime::SharedSyntaxOutput::into_owned
                    ).boxed())
                } else {
                    quote!(
                        super::#family_function()
                            .free_modifier
                            .map(generated_runtime::SharedSyntaxOutput::into_owned)
                            .boxed()
                    )
                };
                let hidden_normal_free_modifier = flavor
                    .records_recovery_checkpoints()
                    .then(|| {
                        if local_recursive_names.contains("free_modifier") {
                            quote!(__generated_normal_strict_family
                                .free_modifier
                                .clone()
                                .map(generated_runtime::SharedSyntaxOutput::into_owned)
                                .boxed(),)
                        } else {
                            quote!(__generated_external_normal_strict_family
                                .free_modifier
                                .clone()
                                .map(generated_runtime::SharedSyntaxOutput::into_owned)
                                .boxed(),)
                        }
                    });
                let name = &recursive.name;
                Ok(quote! {
                    #name.define(#parser_name(
                        #(#parser_arguments,)*
                        #(#normal_parser_arguments,)*
                        #hidden_free_modifier,
                        #hidden_normal_free_modifier
                    ));
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let outputs = recursive_rules.iter().map(|rule| {
            let name = &rule.name;
            quote!(#name: __generated_recursive_family.own(#name).boxed())
        });
        let root_functions = recursive_rules.iter().map(|rule| {
            let root_name = &rule.name;
            let function = flavor.recursive_root_function(&unraw(root_name).to_string());
            let shared_function =
                flavor.recursive_shared_root_function(&unraw(root_name).to_string());
            let output = self.parser_type_tokens(&rule.output);
            quote! {
                #[allow(unused_variables)]
                pub(crate) fn #shared_function<'tokens>() -> BoxedParser<
                    'tokens,
                    generated_runtime::SharedSyntaxOutput<#output>,
                > {
                    #family_function().#root_name
                }

                #[allow(unused_variables)]
                pub(crate) fn #function<'tokens>() -> BoxedParser<'tokens, #output> {
                    #shared_function()
                        .map(generated_runtime::SharedSyntaxOutput::into_owned)
                        .boxed()
                }
            }
        });
        Ok(Some(quote! {

            #[bityzba::invariant(true)]
            struct #family_ident<'tokens> {
                #(#fields,)*
            }

            pub(crate) fn #family_function<'tokens>() -> #family_ident<'tokens> {
                let __generated_recursive_family = RecursiveFamily::new();
                #paired_family_declarations
                #(#declarations)*
                #(#definitions)*
                #family_ident {
                    #(#outputs,)*
                }
            }

            #(#root_functions)*
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_recovered_recursive_family(
        &self,
        recovered_module: &TokenStream2,
    ) -> Result<Option<TokenStream2>> {
        if self.recursive.is_empty() {
            return Ok(None);
        }
        let all_recursive_names = self
            .recursive
            .iter()
            .map(|rule| unraw(&rule.name).to_string())
            .collect::<BTreeSet<_>>();
        let recursive_rules = self
            .recursive
            .iter()
            .filter(|rule| !self.generate_model || self.rule_has_local_parser(&rule.output))
            .collect::<Vec<_>>();
        if recursive_rules.is_empty() {
            return Ok(None);
        }
        if !all_recursive_names.contains("free_modifier") {
            return Err(syn::Error::new_spanned(
                &recursive_rules[0].name,
                "recursive parsers require the free_modifier rule",
            ));
        }
        let local_recursive_names = recursive_rules
            .iter()
            .map(|rule| unraw(&rule.name).to_string())
            .collect::<BTreeSet<_>>();
        let family_ident = format_ident!("RecoveredGeneratedParserFamily");
        let fields = recursive_rules.iter().map(|rule| {
            let name = &rule.name;
            let output = recovered_rule_function_output_tokens(&rule.output, recovered_module);
            quote!(#name: BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output>>)
        });
        let declarations = recursive_rules.iter().map(|rule| {
            let name = &rule.name;
            quote!(let mut #name = __generated_recursive_family.declare();)
        });
        let external_normal_strict_family =
            (local_recursive_names != all_recursive_names).then(|| {
                quote!(let __generated_external_normal_strict_family =
                    super::strict_generated_parser_family();)
            });
        let paired_family_declarations = quote! {
            let __generated_normal_strict_family = strict_generated_parser_family();
            #external_normal_strict_family
        };
        let definitions =
            recursive_rules
                .iter()
                .map(|recursive| {
                    let rule = self
                        .rules
                        .iter()
                        .find(|rule| unraw(&recursive.name) == unraw(rule.name()))
                        .ok_or_else(|| {
                            syn::Error::new_spanned(
                                &recursive.name,
                                "recursive parser declaration has no matching rule",
                            )
                        })?;
                    let parser_name = format_ident!("recovered_{}_parser", unraw(rule.name()));
                    let parser_arguments = rule
                    .arguments()
                    .iter()
                    .map(|argument| {
                        let argument_name = unraw(&argument).to_string();
                        if local_recursive_names.contains(&argument_name) {
                            Ok(quote!(#argument.clone().map(
                                generated_runtime::SharedSyntaxOutput::into_owned
                            )))
                        } else if all_recursive_names.contains(&argument_name) {
                            Ok(quote!(super::recovered_generated_parser_family().#argument.map(
                                generated_runtime::SharedSyntaxOutput::into_owned
                            )))
                        } else {
                            Err(syn::Error::new_spanned(
                                argument,
                                "recursive parser argument is not declared in the recursive block",
                            ))
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                    let strict_parser_arguments = rule
                        .arguments()
                        .iter()
                        .map(|argument| {
                            let argument_name = unraw(&argument).to_string();
                            if local_recursive_names.contains(&argument_name) {
                                Ok(quote!(__generated_normal_strict_family
                                    .#argument
                                    .clone()
                                    .map(generated_runtime::SharedSyntaxOutput::into_owned)))
                            } else if all_recursive_names.contains(&argument_name) {
                                Ok(quote!(__generated_external_normal_strict_family
                                    .#argument
                                    .clone()
                                    .map(generated_runtime::SharedSyntaxOutput::into_owned)))
                            } else {
                                Err(syn::Error::new_spanned(
                                    argument,
                                    "strict parser argument is not declared in the recursive block",
                                ))
                            }
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let hidden_free_modifier = if local_recursive_names.contains("free_modifier") {
                        let free_modifier = format_ident!("free_modifier");
                        quote!(#free_modifier.clone().map(
                        generated_runtime::SharedSyntaxOutput::into_owned
                    ).boxed())
                    } else {
                        quote!(
                            super::recovered_generated_parser_family()
                                .free_modifier
                                .map(generated_runtime::SharedSyntaxOutput::into_owned)
                                .boxed()
                        )
                    };
                    let hidden_strict_free_modifier =
                        if local_recursive_names.contains("free_modifier") {
                            quote!(
                                __generated_normal_strict_family
                                    .free_modifier
                                    .clone()
                                    .map(generated_runtime::SharedSyntaxOutput::into_owned)
                                    .boxed()
                            )
                        } else {
                            quote!(
                                __generated_external_normal_strict_family
                                    .free_modifier
                                    .clone()
                                    .map(generated_runtime::SharedSyntaxOutput::into_owned)
                                    .boxed()
                            )
                        };
                    let name = &recursive.name;
                    Ok(quote! {
                        #name.define(#parser_name(
                            #(#parser_arguments,)*
                            #(#strict_parser_arguments,)*
                            #hidden_free_modifier,
                            #hidden_strict_free_modifier,
                        ));
                    })
                })
                .collect::<Result<Vec<_>>>()?;
        let outputs = recursive_rules.iter().map(|rule| {
            let name = &rule.name;
            quote!(#name: __generated_recursive_family.own(#name).boxed())
        });
        let root_functions = recursive_rules.iter().map(|rule| {
            let root_name = &rule.name;
            let function = format_ident!("recovered_generated_{}_parser", unraw(&root_name));
            let shared_function =
                format_ident!("recovered_generated_{}_shared_parser", unraw(&root_name));
            let output = recovered_rule_function_output_tokens(&rule.output, recovered_module);
            quote! {
                #[allow(unused_variables)]
                pub(crate) fn #shared_function<'tokens>() -> BoxedParser<
                    'tokens,
                    generated_runtime::SharedSyntaxOutput<#output>,
                > {
                    recovered_generated_parser_family().#root_name
                }

                #[allow(unused_variables)]
                pub(crate) fn #function<'tokens>() -> BoxedParser<'tokens, #output> {
                    #shared_function()
                        .map(generated_runtime::SharedSyntaxOutput::into_owned)
                        .boxed()
                }
            }
        });
        Ok(Some(quote! {

            #[bityzba::invariant(true)]
            struct #family_ident<'tokens> {
                #(#fields,)*
            }

            pub(crate) fn recovered_generated_parser_family<'tokens>() -> #family_ident<'tokens> {
                let __generated_recursive_family = RecursiveFamily::new();
                #paired_family_declarations
                #(#declarations)*
                #(#definitions)*
                #family_ident {
                    #(#outputs,)*
                }
            }

            #(#root_functions)*
        }))
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_recursive_block(input: ParseStream<'_>) -> Result<Vec<RecursiveRule>> {
    input.parse::<kw::recursive>()?;
    let content;
    braced!(content in input);
    let mut rules = Vec::new();
    while !content.is_empty() {
        rules.push(content.parse()?);
    }
    Ok(rules)
}

#[invariant(true)]
struct RecursiveRule {
    name: Ident,
    output: Type,
}

impl RecursiveRule {
    #[requires(true)]
    #[ensures(true)]
    fn expand(&self) -> TokenStream2 {
        let name = unraw(&self.name).to_string();
        let output = compact_tokens(&self.output);
        quote! {
            SyntaxGrammarRecursiveRule {
                name: #name,
                output: #output,
            }
        }
    }
}

impl Parse for RecursiveRule {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let name = input.parse()?;
        input.parse::<Token![:]>()?;
        let output = input.parse()?;
        input.parse::<Token![;]>()?;
        Ok(Self { name, output })
    }
}

#[invariant(::Chain(_) => true)]
#[invariant(::Postfix => true)]
#[invariant(::Rust(_) => true)]
#[invariant(::Vector(_) => true)]
enum ParserExpr {
    Rust(Expr),
    Vector(VectorExpr),
    Chain(ChainExpr),
    Postfix {
        receiver: Box<ParserExpr>,
        method: Ident,
        args: Vec<Expr>,
    },
}

impl ParserExpr {
    #[requires(true)]
    #[ensures(true)]
    fn compact_tokens(&self) -> String {
        match self {
            Self::Rust(Expr::Path(path)) => {
                unqualified_parser_name(path).unwrap_or_else(|| compact_tokens(path))
            }
            Self::Rust(expr) => compact_tokens(expr),
            Self::Vector(expr) => compact_tokens(expr.to_token_stream()),
            Self::Chain(expr) => compact_tokens(expr.to_token_stream()),
            Self::Postfix { .. } => compact_tokens(self.to_token_stream()),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn to_token_stream(&self) -> TokenStream2 {
        match self {
            Self::Rust(expr) => quote!(#expr),
            Self::Vector(expr) => expr.to_token_stream(),
            Self::Chain(expr) => expr.to_token_stream(),
            Self::Postfix {
                receiver,
                method,
                args,
            } => {
                let receiver = receiver.to_token_stream();
                quote!(#receiver.#method(#(#args),*))
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn rust_tokens(&self) -> TokenStream2 {
        self.to_token_stream()
    }

    #[requires(true)]
    #[ensures(true)]
    fn postfix(self, method: Ident, args: Vec<Expr>) -> Self {
        Self::Postfix {
            receiver: Box::new(self),
            method,
            args,
        }
    }
}

impl From<Expr> for ParserExpr {
    fn from(expr: Expr) -> Self {
        Self::Rust(expr)
    }
}

impl Parse for ParserExpr {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let mut expr = if input.peek(kw::chain) {
            Self::Chain(input.parse()?)
        } else if input.peek(syn::token::Bracket) {
            Self::Vector(input.parse()?)
        } else {
            return input.parse().map(Self::Rust);
        };
        while input.peek(Token![.]) {
            input.parse::<Token![.]>()?;
            let method = input.parse()?;
            let content;
            parenthesized!(content in input);
            let mut args = Vec::new();
            while !content.is_empty() {
                args.push(content.parse()?);
                if content.peek(Token![,]) {
                    content.parse::<Token![,]>()?;
                } else if !content.is_empty() {
                    return Err(content.error("expected `,` between parser method arguments"));
                }
            }
            expr = Self::Postfix {
                receiver: Box::new(expr),
                method,
                args,
            };
        }
        Ok(expr)
    }
}

#[invariant(true)]
struct ChainExpr {
    first: Box<ParserExpr>,
    links: Box<ParserExpr>,
    links_kind: ChainLinksKind,
    element: Ident,
}

#[derive(Clone, Copy)]
enum ChainLinksKind {
    ZeroOrMore,
    OneOrMore,
}

impl Parse for ChainExpr {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        input.parse::<kw::chain>()?;
        let content;
        parenthesized!(content in input);
        let mut first = None;
        let mut links = None;
        let mut links_kind = None;
        let mut element = None;
        while !content.is_empty() {
            if content.peek(kw::zero_or_more) {
                content.parse::<kw::zero_or_more>()?;
                content.parse::<Token![:]>()?;
                links = Some(Box::new(content.parse()?));
                links_kind = Some(ChainLinksKind::ZeroOrMore);
            } else if content.peek(kw::one_or_more) {
                content.parse::<kw::one_or_more>()?;
                content.parse::<Token![:]>()?;
                links = Some(Box::new(content.parse()?));
                links_kind = Some(ChainLinksKind::OneOrMore);
            } else {
                let label: Ident = content.parse()?;
                content.parse::<Token![:]>()?;
                match unraw(&label).to_string().as_str() {
                    "first" => first = Some(Box::new(content.parse()?)),
                    "element" => element = Some(content.parse()?),
                    _ => {
                        return Err(syn::Error::new_spanned(
                            label,
                            "expected `first`, `zero_or_more`, `one_or_more`, or `element` in chain expression",
                        ));
                    }
                }
            }
            if content.peek(Token![,]) {
                content.parse::<Token![,]>()?;
            } else if !content.is_empty() {
                return Err(content.error("expected `,` between chain expression entries"));
            }
        }
        let first = first.ok_or_else(|| content.error("chain expression needs `first: ...`"))?;
        let links = links.ok_or_else(|| {
            content.error("chain expression needs `zero_or_more: ...` or `one_or_more: ...`")
        })?;
        let links_kind =
            links_kind.ok_or_else(|| content.error("chain expression needs link cardinality"))?;
        let element =
            element.ok_or_else(|| content.error("chain expression needs `element: field_name`"))?;
        Ok(Self {
            first,
            links,
            links_kind,
            element,
        })
    }
}

impl ToTokens for ChainExpr {
    fn to_tokens(&self, tokens: &mut TokenStream2) {
        let first = self.first.to_token_stream();
        let links = self.links.to_token_stream();
        let element = &self.element;
        let links_kind = match self.links_kind {
            ChainLinksKind::ZeroOrMore => quote!(zero_or_more),
            ChainLinksKind::OneOrMore => quote!(one_or_more),
        };
        tokens.extend(quote!(chain(first: #first, #links_kind: #links, element: #element)));
    }
}

#[invariant(!items.is_empty(), "vector parser expressions need at least one item")]
struct VectorExpr {
    items: Vec<VectorItem>,
}

#[invariant(::Assert => true)]
#[invariant(::One(_) => true)]
#[invariant(::OneOrMore(_) => true)]
#[invariant(::OneOrMoreSpread(_) => true)]
#[invariant(::Spread(_) => true)]
#[invariant(::ZeroOrMore(_) => true)]
#[invariant(::ZeroOrMoreSpread(_) => true)]
enum VectorItem {
    One(ParserExpr),
    Spread(ParserExpr),
    ZeroOrMore(ParserExpr),
    ZeroOrMoreSpread(ParserExpr),
    OneOrMore(ParserExpr),
    OneOrMoreSpread(ParserExpr),
    Assert { negated: bool, parser: ParserExpr },
}

impl Parse for VectorExpr {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        let content;
        bracketed!(content in input);
        let mut items = Vec::new();
        while !content.is_empty() {
            let item = if content.peek(kw::assert) {
                content.parse::<kw::assert>()?;
                let negated = content.peek(Token![!]);
                if negated {
                    content.parse::<Token![!]>()?;
                }
                VectorItem::Assert {
                    negated,
                    parser: content.parse()?,
                }
            } else if content.peek(Token![..]) {
                content.parse::<Token![..]>()?;
                VectorItem::Spread(content.parse()?)
            } else if content.peek(kw::zero_or_more) {
                content.parse::<kw::zero_or_more>()?;
                if content.peek(Token![..]) {
                    content.parse::<Token![..]>()?;
                    VectorItem::ZeroOrMoreSpread(content.parse()?)
                } else {
                    VectorItem::ZeroOrMore(content.parse()?)
                }
            } else if content.peek(kw::one_or_more) {
                content.parse::<kw::one_or_more>()?;
                if content.peek(Token![..]) {
                    content.parse::<Token![..]>()?;
                    VectorItem::OneOrMoreSpread(content.parse()?)
                } else {
                    VectorItem::OneOrMore(content.parse()?)
                }
            } else {
                VectorItem::One(content.parse()?)
            };
            items.push(item);
            if content.peek(Token![;]) {
                content.parse::<Token![;]>()?;
            } else if !content.is_empty() {
                return Err(content.error("expected `;` between vector parser items"));
            }
        }
        if items.is_empty() {
            return Err(content.error("vector parser expressions need at least one item"));
        }
        Ok(Self::from_data(data!(VectorExpr { items })))
    }
}

impl ToTokens for VectorExpr {
    fn to_tokens(&self, tokens: &mut TokenStream2) {
        let items = self.items.iter().map(VectorItem::to_token_stream);
        tokens.extend(quote!([#(#items;)*]));
    }
}

impl VectorItem {
    #[requires(true)]
    #[ensures(true)]
    fn to_token_stream(&self) -> TokenStream2 {
        match self {
            Self::One(expr) => {
                let expr = expr.to_token_stream();
                quote!(#expr)
            }
            Self::Spread(expr) => {
                let expr = expr.to_token_stream();
                quote!(..#expr)
            }
            Self::ZeroOrMore(expr) => {
                let expr = expr.to_token_stream();
                quote!(zero_or_more #expr)
            }
            Self::ZeroOrMoreSpread(expr) => {
                let expr = expr.to_token_stream();
                quote!(zero_or_more ..#expr)
            }
            Self::OneOrMore(expr) => {
                let expr = expr.to_token_stream();
                quote!(one_or_more #expr)
            }
            Self::OneOrMoreSpread(expr) => {
                let expr = expr.to_token_stream();
                quote!(one_or_more ..#expr)
            }
            Self::Assert { negated, parser } => {
                let parser = parser.to_token_stream();
                if *negated {
                    quote!(assert !#parser)
                } else {
                    quote!(assert #parser)
                }
            }
        }
    }
}

#[invariant(::Alias(_) => true)]
#[invariant(::Enum(_) => true)]
#[invariant(::Struct(_) => true)]
#[invariant(::Terminal(_) => true)]
enum Rule {
    Alias(AliasRule),
    Struct(NodeRule),
    Enum(EnumRule),
    Terminal(TerminalRule),
}

/// One grammar terminal and the model types that its result uses.
#[invariant(!models.is_empty() && matches!(&models[0], Rule::Enum(model) if unraw(&model.name) == unraw(&parser.name)
    && model.branches.len() + 1 == models.len()
    && model.branches.iter().zip(&models[1..]).all(|(branch, model)| {
        matches!(model, Rule::Struct(product) if unraw(&product.name) == unraw(&branch.name))
    })))]
struct TerminalRule {
    parser: AliasRule,
    models: Vec<Rule>,
}

impl Rule {
    /// Terminal schemas generate model types, not additional grammar productions.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn model_rules(&self) -> &[Rule] {
        match self {
            Self::Terminal(rule) => &rule.models,
            _ => std::slice::from_ref(self),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn name(&self) -> &Ident {
        match self {
            Rule::Alias(rule) => &rule.name,
            Rule::Struct(rule) => &rule.name,
            Rule::Enum(rule) => &rule.name,
            Rule::Terminal(rule) => &rule.parser.name,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn output<'a>(&'a self, type_env: &'a GrammarTypeEnv) -> Option<&'a Type> {
        type_env.rules.get(&unraw(self.name()).to_string())
    }

    #[requires(true)]
    #[ensures(true)]
    fn declared_output(&self) -> Option<&Type> {
        match self {
            Rule::Alias(_) => None,
            Rule::Struct(rule) => Some(&rule.output),
            Rule::Enum(rule) => Some(&rule.output),
            Rule::Terminal(rule) => rule.models[0].declared_output(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn context_label(&self) -> Option<String> {
        match self {
            Rule::Alias(rule) => rule.context.as_ref().map(LitStr::value),
            Rule::Struct(rule) => rule.context.as_ref().map(LitStr::value),
            Rule::Enum(rule) => Some(rule.context.value()),
            Rule::Terminal(rule) => rule.parser.context.as_ref().map(LitStr::value),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_metadata(&self, type_env: &GrammarTypeEnv) -> Result<TokenStream2> {
        match self {
            Rule::Alias(rule) => rule.expand_metadata("alias", type_env),
            Rule::Struct(rule) => rule.expand_metadata("struct", type_env),
            Rule::Enum(rule) => rule.expand_metadata(type_env),
            Rule::Terminal(rule) => rule.parser.expand_metadata("terminal", type_env),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn arguments(&self) -> &[Ident] {
        match self {
            Rule::Alias(rule) => &rule.arguments,
            Rule::Struct(rule) => &rule.arguments,
            Rule::Enum(rule) => &rule.arguments,
            Rule::Terminal(rule) => &rule.parser.arguments,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn argument_types(&self, type_env: &GrammarTypeEnv) -> Option<BTreeMap<String, Type>> {
        match self {
            Rule::Alias(rule) => rule.argument_types(type_env),
            Rule::Struct(rule) => rule.argument_types(type_env),
            Rule::Enum(rule) => rule.argument_types(type_env),
            Rule::Terminal(rule) => rule.parser.argument_types(type_env),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_strict_parser(
        &self,
        type_env: &GrammarTypeEnv,
        generate_model: bool,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        use_model_construction: bool,
        flavor: StrictParserFlavor,
    ) -> Result<TokenStream2> {
        match self {
            Rule::Alias(rule) => rule.expand_strict_parser(
                type_env,
                generate_model,
                model_outputs,
                model_all_rules_local,
                flavor,
            ),
            Rule::Terminal(rule) => rule.parser.expand_strict_parser(
                type_env,
                generate_model,
                model_outputs,
                model_all_rules_local,
                flavor,
            ),
            Rule::Struct(rule) => rule.expand_strict_parser(
                type_env,
                generate_model,
                model_outputs,
                model_all_rules_local,
                use_model_construction,
                flavor,
            ),
            Rule::Enum(rule) => rule.expand_strict_parser(
                type_env,
                generate_model,
                model_outputs,
                model_all_rules_local,
                use_model_construction,
                flavor,
            ),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_recovered_parser(
        &self,
        type_env: &GrammarTypeEnv,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        recovered_module: &TokenStream2,
        use_model_construction: bool,
    ) -> Result<TokenStream2> {
        match self {
            Rule::Alias(rule) => rule.expand_recovered_parser(
                type_env,
                model_outputs,
                model_all_rules_local,
                recovered_module,
            ),
            Rule::Terminal(rule) => rule.parser.expand_recovered_parser(
                type_env,
                model_outputs,
                model_all_rules_local,
                recovered_module,
            ),
            Rule::Struct(rule) => rule.expand_recovered_parser(
                type_env,
                model_outputs,
                model_all_rules_local,
                recovered_module,
                use_model_construction,
            ),
            Rule::Enum(rule) => rule.expand_recovered_parser(
                type_env,
                model_outputs,
                model_all_rules_local,
                recovered_module,
                use_model_construction,
            ),
        }
    }
}

#[invariant(true)]
struct AliasRule {
    name: Ident,
    arguments: Vec<Ident>,
    context: Option<LitStr>,
    parser: ParserExpr,
}

impl AliasRule {
    #[requires(true)]
    #[ensures(true)]
    fn expand_metadata(
        &self,
        kind: &'static str,
        type_env: &GrammarTypeEnv,
    ) -> Result<TokenStream2> {
        let name = unraw(&self.name).to_string();
        let arguments = self.arguments.iter().map(|ident| unraw(ident).to_string());
        let output = type_env
            .rules
            .get(&name)
            .ok_or_else(|| {
                syn::Error::new_spanned(
                    &self.name,
                    "cannot infer alias output type; add or fix a parser expression whose output is inferable",
                )
            })
            .map(compact_tokens)?;
        let context = self.context.as_ref().map_or_else(
            || quote!(None),
            |context| {
                let value = context.value();
                quote!(Some(#value))
            },
        );
        let argument_names = self
            .arguments
            .iter()
            .map(|ident| unraw(ident).to_string())
            .collect::<BTreeSet<_>>();
        let parser = self.parser.compact_tokens();
        let recovery = classify_parser_expr(&self.parser, &argument_names, type_env)?.expand()?;
        Ok(quote! {
            SyntaxGrammarRule {
                kind: #kind,
                name: #name,
                arguments: &[#(#arguments),*],
                output: #output,
                context: #context,
                fields: &[
                    SyntaxGrammarField {
                    kind: #kind,
                    name: "",
                    parser: #parser,
                    recovery: #recovery,
                    recovery_boundary: false,
                    conditions: &[],
                    }
                ],
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_strict_parser(
        &self,
        type_env: &GrammarTypeEnv,
        generate_model: bool,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        flavor: StrictParserFlavor,
    ) -> Result<TokenStream2> {
        let argument_types = self.argument_types(type_env).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate strict alias parser because an argument is not a declared recursive rule",
            )
        })?;
        let output = type_env.rules.get(&unraw(&self.name).to_string()).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate strict alias parser because its output type cannot be inferred",
            )
        })?;
        let argument_names = self.argument_name_set();
        let free_modifier_parser = format_ident!("__generated_free_modifier");
        let generation = StrictParserGeneration {
            type_env,
            generate_model,
            model_outputs,
            model_all_rules_local,
            flavor,
        };
        let parser = strict_parser_expr_tokens(
            &self.parser,
            &argument_names,
            &generation,
            &free_modifier_parser,
            StrictParserCallMode::Local,
        )?;
        let name = flavor.rule_parser_name(&unraw(&self.name).to_string());
        let output = parser_type_tokens(output, generate_model, model_outputs);
        let argument_tokens = strict_parser_argument_tokens(
            &self.arguments,
            &argument_types,
            generate_model,
            model_outputs,
            flavor.records_recovery_checkpoints(),
        );
        let argument_generic_params = &argument_tokens.generic_params;
        let argument_params = &argument_tokens.params;
        let argument_where_clause = &argument_tokens.where_clause;
        let hidden_free_modifier = strict_free_modifier_param_tokens(flavor);
        let rule_name = unraw(&self.name).to_string();
        let context = self.context.as_ref().map_or_else(
            || quote!(None),
            |context| {
                let context = context.value();
                quote!(Some(#context))
            },
        );
        Ok(quote! {
            #[allow(unused_variables)]
            pub(crate) fn #name<'tokens #(, #argument_generic_params)*>(
                #(#argument_params,)*
                #hidden_free_modifier
            ) -> BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output>>
            #argument_where_clause
            {
                generated_runtime::rule_wrapper(
                    #rule_name,
                    #context,
                    #parser
                )
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_recovered_parser(
        &self,
        type_env: &GrammarTypeEnv,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        recovered_module: &TokenStream2,
    ) -> Result<TokenStream2> {
        let argument_types = self.argument_types(type_env).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate recovered alias parser because an argument is not a declared recursive rule",
            )
        })?;
        let output = type_env.rules.get(&unraw(&self.name).to_string()).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate recovered alias parser because its output type cannot be inferred",
            )
        })?;
        let argument_names = self.argument_name_set();
        let free_modifier_parser = format_ident!("__generated_free_modifier");
        let generation = RecoveredParserGeneration {
            type_env,
            model_outputs,
            model_all_rules_local,
            recovered_module,
        };
        let parser = recovered_parser_expr_tokens(
            &self.parser,
            &argument_names,
            &generation,
            &free_modifier_parser,
            RecoveredParserCallMode::Local,
        )?;
        let name = format_ident!("recovered_{}_parser", unraw(&self.name));
        let output = recovered_parser_value_type_tokens(output, model_outputs, recovered_module);
        let argument_tokens = recovered_parser_argument_tokens(
            &self.arguments,
            &argument_types,
            model_outputs,
            recovered_module,
        );
        let argument_generic_params = &argument_tokens.generic_params;
        let argument_params = &argument_tokens.params;
        let argument_where_clause = &argument_tokens.where_clause;
        let hidden_free_modifier = recovered_free_modifier_param_tokens(recovered_module);
        let rule_name = unraw(&self.name).to_string();
        let context = self.context.as_ref().map_or_else(
            || quote!(None),
            |context| {
                let context = context.value();
                quote!(Some(#context))
            },
        );
        Ok(quote! {
            #[allow(unused_variables)]
            pub(crate) fn #name<'tokens #(, #argument_generic_params)*>(
                #(#argument_params,)*
                #hidden_free_modifier
            ) -> BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output>>
            #argument_where_clause
            {
                generated_runtime::rule_wrapper(
                    #rule_name,
                    #context,
                    #parser
                )
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn argument_types(&self, type_env: &GrammarTypeEnv) -> Option<BTreeMap<String, Type>> {
        let mut arguments = BTreeMap::new();
        for argument in &self.arguments {
            let ty = type_env
                .recursive
                .get(&unraw(&argument).to_string())?
                .clone();
            arguments.insert(unraw(&argument).to_string(), ty);
        }
        Some(arguments)
    }

    #[requires(true)]
    #[ensures(true)]
    fn argument_name_set(&self) -> BTreeSet<String> {
        self.arguments
            .iter()
            .map(|ident| unraw(ident).to_string())
            .collect::<BTreeSet<_>>()
    }
}

impl Parse for AliasRule {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        input.parse::<kw::alias>()?;
        if !input.peek(LitStr) {
            return Err(input.error("alias rules must use `alias \"context\" name = parser;`"));
        }
        let context = Some(input.parse()?);
        let name = input.parse()?;
        let arguments = parse_optional_arguments(input)?;
        if !input.peek(Token![=]) {
            return Err(input.error(
                "alias rules must use `=`; use parser method chains for parser-only assertions",
            ));
        }
        input.parse::<Token![=]>()?;
        let parser: ParserExpr = input.parse()?;
        input.parse::<Token![;]>()?;
        Ok(Self {
            name,
            arguments,
            context,
            parser,
        })
    }
}

#[invariant(!branches.is_empty(), "enum rules need at least one branch")]
struct EnumRule {
    attrs: Vec<Attribute>,
    name: Ident,
    arguments: Vec<Ident>,
    output: Type,
    context: LitStr,
    branches: Vec<EnumBranch>,
}

#[invariant(true)]
#[derive(Clone)]
struct EnumBranch {
    attrs: Vec<Attribute>,
    conditions: Vec<Condition>,
    name: Ident,
    /// An explicit public field name (`branch as field`), for a published name that predates the
    /// construct-naming rule and must stay stable; see [`EnumBranch::field_name`].
    field_override: Option<Ident>,
    /// Whether the rule wrote this branch itself or a `splice` entry copied it.
    origin: EnumBranchOrigin,
}

/// Where the branch of an enum rule comes from.
///
/// A spliced branch is an ordinary branch of the rule that splices it: it gives that rule's enum
/// a variant and that rule's parser an arm. The origin only makes error messages name the
/// `splice` entry, because the branch itself was written in another rule.
#[invariant(::Own => true)]
#[invariant(::Spliced => true)]
#[derive(Clone)]
enum EnumBranchOrigin {
    /// The rule's own body declares the branch.
    Own,
    /// A `splice` entry of the rule's body copied the branch.
    Spliced {
        /// The rule name in the `splice` entry of this rule's body. Errors point here.
        splice: Ident,
        /// The enum rule whose own body declares the branch. It is the spliced rule itself, or a
        /// rule that the spliced rule splices in turn.
        source: Ident,
    },
}

impl EnumBranchOrigin {
    /// Names the branch `name` with this origin, for an error message.
    #[requires(!name.is_empty())]
    #[ensures(ret.contains(name))]
    fn describe(&self, name: &str) -> String {
        match self {
            Self::Own => format!("branch `{name}`"),
            Self::Spliced { splice, source } => {
                let splice = unraw(splice);
                let source = unraw(source);
                if splice == source {
                    format!("branch `{name}` from `splice {splice}`")
                } else {
                    format!("branch `{name}` of `{source}` from `splice {splice}`")
                }
            }
        }
    }
}

/// One entry of an enum rule body as written: a branch, or a `splice` of another enum rule.
#[invariant(::Branch(_) => true)]
#[invariant(::Splice(_) => true)]
enum EnumItem {
    Branch(EnumBranch),
    Splice(EnumSplice),
}

/// A `splice other_rule,` entry of an enum rule body.
///
/// The entry stands for the branches of the enum rule `other_rule`, in their order, as if they were
/// written in its place. Each copy keeps its attributes, documentation, field name
/// and `when feature(...)` conditions. The conditions written before `splice` apply to every copy.
#[invariant(true)]
struct EnumSplice {
    conditions: Vec<Condition>,
    rule: Ident,
}

/// An enum rule as parsed, before its `splice` entries are resolved against the other rules.
#[invariant(!items.is_empty(), "enum rules need at least one branch")]
struct EnumRuleDecl {
    attrs: Vec<Attribute>,
    name: Ident,
    arguments: Vec<Ident>,
    output: Type,
    context: LitStr,
    items: Vec<EnumItem>,
}

/// A grammar rule as parsed. Only an enum rule depends on other rules (through `splice`), so every
/// other rule is complete as written.
#[invariant(
    ::Resolved(rule) => !matches!(rule, Rule::Enum(_)),
    "an enum rule stays a declaration until its splices are resolved"
)]
#[invariant(::Enum(_) => true)]
enum ParsedRule {
    Resolved(Rule),
    Enum(EnumRuleDecl),
}

impl ParsedRule {
    #[requires(true)]
    #[ensures(true)]
    fn name(&self) -> &Ident {
        match self.as_data() {
            data!(ParsedRule::Resolved(rule)) => rule.name(),
            data!(ParsedRule::Enum(rule)) => &rule.name,
        }
    }
}

#[requires(content.peek(kw::splice) && content.peek2(Ident))]
#[ensures(ret.as_ref().is_ok_and(|splice| splice.conditions.len() == old(conditions.len())) || ret.is_err())]
fn parse_enum_splice(
    content: ParseStream<'_>,
    attrs: Vec<Attribute>,
    conditions: Vec<Condition>,
) -> Result<EnumSplice> {
    content.parse::<kw::splice>()?;
    if let Some(attr) = attrs.first() {
        return Err(syn::Error::new_spanned(
            attr,
            "a `splice` entry takes no attributes: each spliced variant keeps the documentation \
             and attributes of its own branch; explain the splice with a `//` comment",
        ));
    }
    let rule = content.parse()?;
    if content.peek(Token![as]) {
        return Err(content.error(
            "a `splice` entry has no field to rename; each spliced branch keeps its own field name",
        ));
    }
    Ok(EnumSplice { conditions, rule })
}

/// Resolves the `splice` entries of every enum rule into copies of the spliced branches.
///
/// Splicing is a copy, not a nested call: the copies are ordinary branches of the splicing rule,
/// so its enum gets their variants and its ordered choice gets their arms, exactly as if the
/// branches were written out by hand. The parser therefore makes the same attempts in the same
/// order, with the same rule frames, memo entries and error contexts, as the hand-written list. A
/// delegating arm that called the spliced rule's parser would instead add that rule's frame to
/// every error context and trace inside it.
///
/// The spliced rule stays an ordinary rule, with its own enum and parser, so other rules can still
/// call it by name. A copied branch is parsed with the splicing rule's parser arguments, so the
/// splicing rule must declare every argument of the spliced rule, as a call of that rule must; and
/// a branch that calls a rule in the spliced rule must not become a call of a same-named parser
/// argument in the splicing rule.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|rules| rules.len() == old(parsed.rules.len())) || ret.is_err())]
fn resolve_enum_splices(parsed: UniqueParsedRules) -> Result<Vec<Rule>> {
    let mut resolved = BTreeMap::new();
    {
        let declarations = SpliceDeclarations::new(&parsed);
        let mut visiting = Vec::new();
        for rule in &parsed.rules {
            if let data!(ParsedRule::Enum(declaration)) = rule.as_data() {
                resolve_enum_branches(declaration, &declarations, &mut resolved, &mut visiting)?;
            }
        }
    }
    Ok(parsed
        .into_data()
        .rules
        .into_iter()
        .map(|rule| match rule.into_data() {
            data!(ParsedRule::Resolved(rule)) => rule,
            data!(ParsedRule::Enum(declaration)) => {
                let declaration = declaration.into_data();
                let branches = resolved
                    .remove(&unraw(&declaration.name).to_string())
                    .expect("every enum rule was resolved");
                Rule::Enum(EnumRule::from_data(data!(EnumRule {
                    attrs: declaration.attrs,
                    name: declaration.name,
                    arguments: declaration.arguments,
                    output: declaration.output,
                    context: declaration.context,
                    branches,
                })))
            }
        })
        .collect())
}

/// The parsed rules of a grammar, in declaration order.
///
/// Rule names are unique, and so are the syntax types that the names denote; see
/// [`validate_unique_rules`]. The splice resolver indexes the rules by name, so it takes this type
/// rather than a plain list. Both invariants allocate over the whole grammar, so they are expensive
/// contracts; the constructor always runs the same check with an error for the user.
#[expensive_invariant(
    rules
        .iter()
        .map(|rule| unraw(rule.name()).to_string())
        .collect::<BTreeSet<_>>()
        .len()
        == rules.len(),
    "rule names are unique"
)]
#[expensive_invariant(
    rules
        .iter()
        .map(|rule| syntax_type_ident_for_rule(&unraw(rule.name()).to_string()).to_string())
        .collect::<BTreeSet<_>>()
        .len()
        == rules.len(),
    "the syntax types that rule names denote are unique"
)]
struct UniqueParsedRules {
    rules: Vec<ParsedRule>,
}

impl UniqueParsedRules {
    /// Checks that the rule names and the syntax types they denote are unique, with an error at
    /// the first rule that repeats one.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|unique| unique.rules.len() == old(rules.len())) || ret.is_err())]
    fn new(rules: Vec<ParsedRule>) -> Result<Self> {
        validate_unique_rules(rules.iter().map(ParsedRule::name))?;
        Ok(Self::from_data(data!(UniqueParsedRules { rules })))
    }
}

/// The rules that a `splice` entry can name, by rule name.
#[invariant(
    enums.keys().all(|name| !other_rule_kinds.contains_key(name)),
    "rule names are unique"
)]
struct SpliceDeclarations<'a> {
    enums: BTreeMap<String, &'a EnumRuleDecl>,
    /// The kind of every rule that is not an enum rule, to explain a rejected splice.
    other_rule_kinds: BTreeMap<String, &'static str>,
}

impl<'a> SpliceDeclarations<'a> {
    #[requires(true)]
    #[ensures(ret.enums.len() + ret.other_rule_kinds.len() == parsed.rules.len())]
    fn new(parsed: &'a UniqueParsedRules) -> Self {
        let mut enums = BTreeMap::new();
        let mut other_rule_kinds = BTreeMap::new();
        for rule in &parsed.rules {
            match rule.as_data() {
                data!(ParsedRule::Enum(declaration)) => {
                    enums.insert(unraw(&declaration.name).to_string(), declaration);
                }
                data!(ParsedRule::Resolved(Rule::Alias(alias))) => {
                    other_rule_kinds.insert(unraw(&alias.name).to_string(), "an alias");
                }
                data!(ParsedRule::Resolved(Rule::Struct(rule))) => {
                    other_rule_kinds.insert(unraw(&rule.name).to_string(), "a struct rule");
                }
                data!(ParsedRule::Resolved(Rule::Terminal(rule))) => {
                    other_rule_kinds.insert(unraw(&rule.parser.name).to_string(), "terminal");
                }
                data!(ParsedRule::Resolved(Rule::Enum(rule))) => {
                    unreachable!(
                        "the `ParsedRule` invariant keeps enum rule `{}` a declaration",
                        rule.name
                    )
                }
            }
        }
        Self::from_data(data!(SpliceDeclarations {
            enums,
            other_rule_kinds,
        }))
    }
}

/// The branches of `declaration`, with every `splice` entry replaced by the branches it copies.
///
/// `resolved` memoizes the branch list of every enum rule resolved so far. `visiting` is the path
/// of enum rules whose resolution is in progress, outermost first; it detects a splice cycle.
#[requires(declarations.enums.contains_key(&unraw(&declaration.name).to_string()))]
#[requires(visiting.iter().all(|name| !resolved.contains_key(name)))]
#[ensures(ret.as_ref().is_ok_and(|branches| branches.len() >= declaration.items.len()) || ret.is_err())]
#[ensures(ret.is_err() || resolved.contains_key(&unraw(&declaration.name).to_string()))]
#[ensures(ret.is_err() || visiting.len() == old(visiting.len()))]
fn resolve_enum_branches(
    declaration: &EnumRuleDecl,
    declarations: &SpliceDeclarations<'_>,
    resolved: &mut BTreeMap<String, Vec<EnumBranch>>,
    visiting: &mut Vec<String>,
) -> Result<Vec<EnumBranch>> {
    let name = unraw(&declaration.name).to_string();
    if let Some(branches) = resolved.get(&name) {
        return Ok(branches.clone());
    }
    visiting.push(name.clone());
    let mut branches = Vec::new();
    for item in &declaration.items {
        match item {
            EnumItem::Branch(branch) => branches.push(branch.clone()),
            EnumItem::Splice(splice) => append_spliced_branches(
                declaration,
                splice,
                declarations,
                resolved,
                visiting,
                &mut branches,
            )?,
        }
    }
    visiting.pop();
    resolved.insert(name, branches.clone());
    Ok(branches)
}

/// Appends to `branches` the copies that the entry `splice` of `parent` stands for.
#[requires(visiting.last() == Some(&unraw(&parent.name).to_string()))]
#[ensures(ret.is_err() || branches.len() > old(branches.len()))]
#[ensures(ret.is_err() || visiting.len() == old(visiting.len()))]
fn append_spliced_branches(
    parent: &EnumRuleDecl,
    splice: &EnumSplice,
    declarations: &SpliceDeclarations<'_>,
    resolved: &mut BTreeMap<String, Vec<EnumBranch>>,
    visiting: &mut Vec<String>,
    branches: &mut Vec<EnumBranch>,
) -> Result<()> {
    let target_name = unraw(&splice.rule).to_string();
    let Some(target) = declarations.enums.get(&target_name).copied() else {
        let found = match declarations.other_rule_kinds.get(&target_name) {
            Some(kind) => format!("`{target_name}` is {kind}"),
            None => format!("`{target_name}` is not a rule of this grammar"),
        };
        return Err(syn::Error::new_spanned(
            &splice.rule,
            format!("`splice` copies the branches of an enum rule, but {found}"),
        ));
    };
    if let Some(start) = visiting.iter().position(|name| name == &target_name) {
        let cycle = visiting[start..]
            .iter()
            .map(String::as_str)
            .chain([target_name.as_str()])
            .collect::<Vec<_>>()
            .join("` splices `");
        return Err(syn::Error::new_spanned(
            &splice.rule,
            format!("enum rules cannot splice each other in a cycle: `{cycle}`"),
        ));
    }
    let parent_arguments = parent
        .arguments
        .iter()
        .map(|ident| unraw(ident).to_string())
        .collect::<BTreeSet<_>>();
    let target_arguments = target
        .arguments
        .iter()
        .map(|ident| unraw(ident).to_string())
        .collect::<BTreeSet<_>>();
    let missing = target
        .arguments
        .iter()
        .filter(|argument| !parent_arguments.contains(&unraw(&argument).to_string()))
        .map(|argument| format!("`{}`", unraw(argument)))
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(syn::Error::new_spanned(
            &splice.rule,
            format!(
                "`{}` splices `{target_name}`, so it parses the spliced branches with its own \
                 parser arguments and must declare every argument of `{target_name}`; it lacks {}",
                unraw(&parent.name),
                missing.join(", "),
            ),
        ));
    }
    let spliced = resolve_enum_branches(target, declarations, resolved, visiting)?;
    for branch in spliced {
        let branch_name = unraw(&branch.name).to_string();
        let origin = EnumBranchOrigin::Spliced {
            splice: splice.rule.clone(),
            source: match &branch.origin {
                EnumBranchOrigin::Own => target.name.clone(),
                EnumBranchOrigin::Spliced { source, .. } => source.clone(),
            },
        };
        if parent_arguments.contains(&branch_name) && !target_arguments.contains(&branch_name) {
            return Err(syn::Error::new_spanned(
                &splice.rule,
                format!(
                    "the {} calls the rule `{branch_name}`, but `{}` declares a parser argument \
                     `{branch_name}`, which the spliced branch would use instead",
                    origin.describe(&branch_name),
                    unraw(&parent.name),
                ),
            ));
        }
        let mut conditions = splice.conditions.clone();
        for condition in branch.conditions {
            if !conditions.contains(&condition) {
                conditions.push(condition);
            }
        }
        branches.push(EnumBranch {
            conditions,
            origin,
            ..branch
        });
    }
    Ok(())
}

/// Rejects an enum rule that gets one variant twice because of a `splice` entry.
///
/// A variant is named for the output type of its branch, so the check needs the type environment.
/// Two branches of the rule's own body that collide are left to the generated model, which reports
/// them as before.
#[requires(true)]
#[ensures(true)]
fn validate_spliced_variants(rules: &[Rule], type_env: &GrammarTypeEnv) -> Result<()> {
    for rule in rules {
        let Rule::Enum(rule) = rule else {
            continue;
        };
        let mut variants = BTreeMap::<String, &EnumBranch>::new();
        for branch in &rule.branches {
            let branch_name = unraw(&branch.name).to_string();
            let Some(output) = rule.branch_output(branch, type_env) else {
                // An unknown branch is reported where the enum rule is expanded.
                continue;
            };
            let variant = unraw(&enum_variant_ident_for_output(output, &branch.name)?).to_string();
            let Some(previous) = variants.get(&variant).copied() else {
                variants.insert(variant, branch);
                continue;
            };
            let spliced_site =
                [branch, previous]
                    .into_iter()
                    .find_map(|candidate| match &candidate.origin {
                        EnumBranchOrigin::Own => None,
                        EnumBranchOrigin::Spliced { splice, .. } => Some(splice),
                    });
            let Some(spliced_site) = spliced_site else {
                continue;
            };
            return Err(syn::Error::new_spanned(
                spliced_site,
                format!(
                    "enum rule `{}` gets variant `{variant}` from both the {} and the {}",
                    unraw(&rule.name),
                    previous.origin.describe(&unraw(&previous.name).to_string()),
                    branch.origin.describe(&branch_name),
                ),
            ));
        }
    }
    Ok(())
}

impl EnumBranch {
    /// The public model field for this branch: the construct it produces, never the parser used
    /// to reach it.
    ///
    /// A branch can name an alias or a recursive parser. Its field name follows the output
    /// type. A change to the parser route therefore keeps the public field name unchanged.
    /// An explicit `as` override retains an existing published name.
    #[requires(
        simple_type_ident(output).is_none_or(|output| type_env
            .rules
            .keys()
            .filter(|rule| unraw(&syntax_type_ident_for_rule(rule)) == unraw(output))
            .count()
            <= 1),
        "at most one rule denotes the branch's output type (see `validate_unique_rules`)"
    )]
    #[ensures(ret.is_err() || self.field_override.as_ref().is_none_or(|field| ret.as_ref().ok() == Some(field)))]
    fn field_name(&self, output: &Type, type_env: &GrammarTypeEnv) -> Result<Ident> {
        if let Some(field) = &self.field_override {
            return Ok(field.clone());
        }
        let Some(output) = simple_type_ident(output) else {
            return Ok(self.name.clone());
        };
        if let Some(rule) = type_env
            .rules
            .keys()
            .find(|rule| unraw(&syntax_type_ident_for_rule(rule)) == unraw(output))
        {
            ident_from_name(rule, self.name.span())
        } else {
            Ok(self.name.clone())
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn containment(&self, ty: &Type, type_env: &GrammarTypeEnv) -> Containment {
        Containment::new(ty, &type_env.model_nodes)
    }
}

impl EnumRule {
    /// The output type of `branch`, resolved the way the parsers call the branch: a parser
    /// argument of this rule first, then a grammar rule, then a recursive parser.
    ///
    /// The model, the parsers and the splice collision check all name a variant for this type, so
    /// they must resolve it in the same order. A branch name can denote both a parser argument and
    /// a rule, and the two can have different types, for example when the rule is an alias.
    #[requires(self.branches.iter().any(|candidate| unraw(&candidate.name) == unraw(&branch.name)))]
    #[ensures(
        !self.arguments.iter().any(|argument| unraw(argument) == unraw(&branch.name))
            || ret.is_none_or(|output| type_env.recursive.get(&unraw(&branch.name).to_string()) == Some(output))
    )]
    fn branch_output<'a>(
        &self,
        branch: &EnumBranch,
        type_env: &'a GrammarTypeEnv,
    ) -> Option<&'a Type> {
        let name = unraw(&branch.name).to_string();
        if self
            .arguments
            .iter()
            .any(|argument| unraw(argument) == name)
        {
            return type_env.recursive.get(&name);
        }
        type_env
            .rules
            .get(&name)
            .or_else(|| type_env.recursive.get(&name))
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_metadata(&self, type_env: &GrammarTypeEnv) -> Result<TokenStream2> {
        let name = unraw(&self.name).to_string();
        let arguments = self.arguments.iter().map(|ident| unraw(ident).to_string());
        let output = compact_tokens(
            type_env
                .rules
                .get(&name)
                .ok_or_else(|| syn::Error::new_spanned(&self.name, "missing enum output type"))?,
        );
        let context = self.context.value();
        let argument_names = self.argument_name_set();
        let mut fields = Vec::new();
        for branch in &self.branches {
            let branch_name = unraw(&branch.name).to_string();
            if !type_env.rule_known_for_recovery(&branch_name, &argument_names) {
                return Err(syn::Error::new_spanned(
                    &branch.name,
                    "enum branches must reference a known grammar rule or recursive parser argument",
                ));
            }
            let conditions = branch.conditions.iter().map(Condition::expand);
            fields.push(quote! {
                SyntaxGrammarField {
                    kind: "variant",
                    name: #branch_name,
                    parser: #branch_name,
                    recovery: SyntaxGrammarRecoveryExpr::Rule(#branch_name),
                    recovery_boundary: false,
                    conditions: &[#(#conditions),*],
                }
            });
        }
        Ok(quote! {
            SyntaxGrammarRule {
                kind: "enum",
                name: #name,
                arguments: &[#(#arguments),*],
                output: #output,
                context: Some(#context),
                fields: &[#(#fields),*],
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_strict_parser(
        &self,
        type_env: &GrammarTypeEnv,
        generate_model: bool,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        use_model_construction: bool,
        flavor: StrictParserFlavor,
    ) -> Result<TokenStream2> {
        let argument_types = self.argument_types(type_env).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate strict enum parser because an argument is not a declared recursive rule",
            )
        })?;
        let argument_names = self.argument_name_set();
        let free_modifier_parser = format_ident!("__generated_free_modifier");
        let generation = StrictParserGeneration {
            type_env,
            generate_model,
            model_outputs,
            model_all_rules_local,
            flavor,
        };
        let output_tokens = parser_type_tokens(&self.output, generate_model, model_outputs);
        let alternatives = self
            .branches
            .iter()
            .map(|branch| {
                let branch_name = unraw(&branch.name).to_string();
                let branch_is_argument = argument_names.contains(&branch_name);
                let branch_output = self.branch_output(branch, type_env).ok_or_else(|| {
                    syn::Error::new_spanned(
                        &branch.name,
                        if branch_is_argument {
                            "enum branch argument is not declared for this rule"
                        } else {
                            "enum branch does not name a rule, recursive parser, or rule argument"
                        },
                    )
                })?;
                let variant = enum_variant_ident_for_output(branch_output, &branch.name)?;
                let field = &branch.field_name(branch_output, type_env)?;
                let branch_parser = if branch_is_argument {
                    strict_argument_parser_tokens(
                        &branch_name,
                        &argument_names,
                        &generation,
                        StrictParserCallMode::Local,
                    )?
                } else if type_env.rules.contains_key(&branch_name) {
                    strict_rule_call_by_argument_names(
                        &branch.name,
                        type_env
                            .rule_arguments_for_call(&branch_name)
                            .ok_or_else(|| {
                                syn::Error::new_spanned(
                                    &branch.name,
                                    "cannot find argument list for enum branch rule",
                                )
                            })?,
                        &argument_names,
                        &generation,
                        &free_modifier_parser,
                        StrictParserCallMode::Local,
                    )?
                } else {
                    strict_argument_parser_tokens(
                        &branch_name,
                        &argument_names,
                        &generation,
                        StrictParserCallMode::Local,
                    )?
                };
                let value =
                    if output_is_generated_model(generate_model, model_outputs, &self.output) {
                        branch
                            .containment(branch_output, type_env)
                            .lower(quote!(#field), &quote!(WithFreeModifiers))
                    } else {
                        quote!(#field)
                    };
                let body = if use_model_construction {
                    quote!(#output_tokens::#variant(#value))
                } else {
                    quote!(bityzba::new!(#output_tokens::#variant { #field: #value }))
                };
                Ok(EnumChoiceAlternative {
                    parser: quote!(#branch_parser.map(|#field| #body)),
                    conditions: &branch.conditions,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let parser = enum_choice_chain(alternatives, &self.name)?;
        let name = flavor.rule_parser_name(&unraw(&self.name).to_string());
        let argument_tokens = strict_parser_argument_tokens(
            &self.arguments,
            &argument_types,
            generate_model,
            model_outputs,
            flavor.records_recovery_checkpoints(),
        );
        let argument_generic_params = &argument_tokens.generic_params;
        let argument_params = &argument_tokens.params;
        let argument_where_clause = &argument_tokens.where_clause;
        let hidden_free_modifier = strict_free_modifier_param_tokens(flavor);
        let rule_name = unraw(&self.name).to_string();
        let context = self.context.value();
        Ok(quote! {
            #[allow(unused_variables)]
            pub(crate) fn #name<'tokens #(, #argument_generic_params)*>(
                #(#argument_params,)*
                #hidden_free_modifier
            ) -> BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output_tokens>>
            #argument_where_clause
            {
                generated_runtime::rule_wrapper(
                    #rule_name,
                    Some(#context),
                    #parser
                )
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_recovered_parser(
        &self,
        type_env: &GrammarTypeEnv,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        recovered_module: &TokenStream2,
        use_model_construction: bool,
    ) -> Result<TokenStream2> {
        let argument_types = self.argument_types(type_env).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate recovered enum parser because an argument is not a declared recursive rule",
            )
        })?;
        let argument_names = self.argument_name_set();
        let free_modifier_parser = format_ident!("__generated_free_modifier");
        let generation = RecoveredParserGeneration {
            type_env,
            model_outputs,
            model_all_rules_local,
            recovered_module,
        };
        let output_tokens = recovered_rule_function_output_tokens(&self.output, recovered_module);
        let alternatives = self
            .branches
            .iter()
            .map(|branch| {
                let branch_name = unraw(&branch.name).to_string();
                let branch_is_argument = argument_names.contains(&branch_name);
                let branch_output = self.branch_output(branch, type_env).ok_or_else(|| {
                    syn::Error::new_spanned(
                        &branch.name,
                        if branch_is_argument {
                            "enum branch argument is not declared for this rule"
                        } else {
                            "enum branch does not name a rule, recursive parser, or rule argument"
                        },
                    )
                })?;
                let variant = enum_variant_ident_for_output(branch_output, &branch.name)?;
                let field = &branch.field_name(branch_output, type_env)?;
                let branch_parser = if branch_is_argument {
                    recovered_argument_parser_tokens(
                        &branch_name,
                        &argument_names,
                        &generation,
                        RecoveredParserCallMode::Local,
                        true,
                    )?
                } else if type_env.rules.contains_key(&branch_name) {
                    recovered_rule_call_by_argument_names(
                        &branch.name,
                        type_env
                            .rule_arguments_for_call(&branch_name)
                            .ok_or_else(|| {
                                syn::Error::new_spanned(
                                    &branch.name,
                                    "cannot find argument list for enum branch rule",
                                )
                            })?,
                        &argument_names,
                        &generation,
                        &free_modifier_parser,
                        RecoveredParserCallMode::Local,
                    )?
                } else {
                    recovered_argument_parser_tokens(
                        &branch_name,
                        &argument_names,
                        &generation,
                        RecoveredParserCallMode::Local,
                        true,
                    )?
                };
                let value = if output_is_generated_model(true, model_outputs, &self.output) {
                    branch.containment(branch_output, type_env).lower(
                        quote!(#field),
                        &quote!(#recovered_module::WithFreeModifiers),
                    )
                } else {
                    quote!(#field)
                };
                let body = if use_model_construction {
                    quote!(#output_tokens::#variant(#value))
                } else {
                    quote!(bityzba::new!(#output_tokens::#variant { #field: #value }))
                };
                Ok(EnumChoiceAlternative {
                    parser: quote!(#branch_parser.map(|#field| #body)),
                    conditions: &branch.conditions,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let parser = enum_choice_chain(alternatives, &self.name)?;
        let name = format_ident!("recovered_{}_parser", unraw(&self.name));
        let argument_tokens = recovered_parser_argument_tokens(
            &self.arguments,
            &argument_types,
            model_outputs,
            recovered_module,
        );
        let argument_generic_params = &argument_tokens.generic_params;
        let argument_params = &argument_tokens.params;
        let argument_where_clause = &argument_tokens.where_clause;
        let hidden_free_modifier = recovered_free_modifier_param_tokens(recovered_module);
        let rule_name = unraw(&self.name).to_string();
        let context = self.context.value();
        Ok(quote! {
            #[allow(unused_variables)]
            pub(crate) fn #name<'tokens #(, #argument_generic_params)*>(
                #(#argument_params,)*
                #hidden_free_modifier
            ) -> BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output_tokens>>
            #argument_where_clause
            {
                generated_runtime::rule_wrapper(
                    #rule_name,
                    Some(#context),
                    #parser
                )
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn argument_types(&self, type_env: &GrammarTypeEnv) -> Option<BTreeMap<String, Type>> {
        let mut arguments = BTreeMap::new();
        for argument in &self.arguments {
            let ty = type_env
                .recursive
                .get(&unraw(&argument).to_string())?
                .clone();
            arguments.insert(unraw(&argument).to_string(), ty);
        }
        Some(arguments)
    }

    #[requires(true)]
    #[ensures(true)]
    fn argument_name_set(&self) -> BTreeSet<String> {
        self.arguments
            .iter()
            .map(|ident| unraw(ident).to_string())
            .collect::<BTreeSet<_>>()
    }
}

#[invariant(
    matches!(field.kind, FieldKind::Field | FieldKind::Require) == parser_step_index.is_some(),
    "exactly Field and Require items occupy parser sequence steps"
)]
#[invariant(
    matches!(field.kind, FieldKind::Field | FieldKind::Computed) == model_field_index.is_some(),
    "exactly Field and Computed items occupy stored model fields"
)]
#[invariant(
    next_stored_field.is_none() || matches!(field.kind, FieldKind::Field),
    "only parsed fields forward trailing skips to a following stored field"
)]
struct NodeRuleFieldPlanEntry<'a> {
    field: &'a FieldItem,
    parser_step_index: Option<usize>,
    model_field_index: Option<usize>,
    next_stored_field: Option<Ident>,
}

#[invariant(
    *parser_step_count <= entries.len(),
    "parser steps cannot exceed declared rule items"
)]
struct NodeRuleFieldPlan<'a> {
    entries: Vec<NodeRuleFieldPlanEntry<'a>>,
    parser_step_count: usize,
}

impl<'a> NodeRuleFieldPlan<'a> {
    #[requires(true)]
    #[ensures(ret.len() == self.parser_step_count)]
    fn parser_entries(&self) -> Vec<&NodeRuleFieldPlanEntry<'a>> {
        self.entries
            .iter()
            .filter(|entry| entry.parser_step_index.is_some())
            .collect()
    }

    #[requires(true)]
    #[expensive_ensures(ret.iter().all(|entry| entry.model_field_index.is_some()))]
    fn model_entries(&self) -> Vec<&NodeRuleFieldPlanEntry<'a>> {
        self.entries
            .iter()
            .filter(|entry| entry.model_field_index.is_some())
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn model_field_indices(&self) -> Vec<(usize, Option<usize>)> {
        self.entries
            .iter()
            .filter_map(|entry| Some((entry.model_field_index?, entry.parser_step_index)))
            .collect()
    }
}

#[invariant(true)]
struct NodeRule {
    attrs: Vec<Attribute>,
    name: Ident,
    arguments: Vec<Ident>,
    output: Type,
    context: Option<LitStr>,
    fields: Vec<FieldItem>,
}

impl NodeRule {
    #[requires(true)]
    #[ensures(ret.entries.len() == self.fields.len())]
    fn field_plan(&self) -> NodeRuleFieldPlan<'_> {
        let mut next_parser_step = 0usize;
        let mut next_model_field = 0usize;
        let mut raw_entries = Vec::with_capacity(self.fields.len());
        for field in &self.fields {
            let parser_step_index = if matches!(field.kind, FieldKind::Field | FieldKind::Require) {
                let index = next_parser_step;
                next_parser_step += 1;
                Some(index)
            } else {
                None
            };
            let model_field_index = if matches!(field.kind, FieldKind::Field | FieldKind::Computed)
            {
                let index = next_model_field;
                next_model_field += 1;
                Some(index)
            } else {
                None
            };
            raw_entries.push((field, parser_step_index, model_field_index, None));
        }
        let mut following_stored: Option<Ident> = None;
        for (field, _, _, next_stored) in raw_entries.iter_mut().rev() {
            if matches!(field.kind, FieldKind::Field) {
                *next_stored = following_stored.clone();
            }
            if matches!(field.kind, FieldKind::Field | FieldKind::Computed) {
                following_stored = field.name.clone();
            }
        }
        let entries = raw_entries
            .into_iter()
            .map(
                |(field, parser_step_index, model_field_index, next_stored_field)| {
                    new!(NodeRuleFieldPlanEntry {
                        field,
                        parser_step_index,
                        model_field_index,
                        next_stored_field,
                    })
                },
            )
            .collect();
        new!(NodeRuleFieldPlan {
            entries,
            parser_step_count: next_parser_step,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn containment_bindings(
        &self,
        plan: &NodeRuleFieldPlan<'_>,
        type_env: &GrammarTypeEnv,
        argument_types: &BTreeMap<String, Type>,
        free_modifier_wrapper: &TokenStream2,
        recovered_field_mode: bool,
    ) -> Result<TokenStream2> {
        let bindings = plan
            .model_entries()
            .into_iter()
            .map(|entry| {
                let field = entry.field;
                let raw = field.parser_result_field(type_env, argument_types)?;
                let name = &raw.name;
                let containment = field.containment(&raw.ty, type_env)?;
                if !containment.changes() {
                    return Ok(TokenStream2::new());
                }
                if recovered_field_mode {
                    let lowered = containment.lower(quote!(__raw), free_modifier_wrapper);
                    Ok(quote!(let #name = #name.map(|__raw| #lowered);))
                } else {
                    let value = containment.lower(quote!(#name), free_modifier_wrapper);
                    Ok(quote!(let #name = #value;))
                }
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(quote!(#(#bindings)*))
    }

    #[requires(true)]
    #[ensures(true)]
    fn generated_model_fields_from_plan(
        &self,
        plan: &NodeRuleFieldPlan<'_>,
        type_env: &GrammarTypeEnv,
    ) -> Result<Vec<GeneratedFieldModel>> {
        let argument_types = self.argument_types(type_env).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot infer generated model field types because a rule argument is not a declared recursive rule",
            )
        })?;
        plan.model_entries()
            .into_iter()
            .map(|entry| entry.field.generated_model_field(type_env, &argument_types))
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn generated_elidable_terminator_fields(&self) -> Result<Vec<(String, String)>> {
        self.fields
            .iter()
            .filter_map(|field| match field.elidable_terminator_cmavo() {
                Ok(Some(cmavo)) => Some(
                    field
                        .name
                        .as_ref()
                        .map(|name| Ok((unraw(name).to_string(), cmavo)))
                        .unwrap_or_else(|| {
                            Err(syn::Error::new_spanned(
                                field.parser.to_token_stream(),
                                "elidable terminator annotations require a named parser field",
                            ))
                        }),
                ),
                Ok(None) => None,
                Err(error) => Some(Err(error)),
            })
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_metadata(
        &self,
        kind: &'static str,
        type_env: &GrammarTypeEnv,
    ) -> Result<TokenStream2> {
        let name = unraw(&self.name).to_string();
        let arguments = self.arguments.iter().map(|ident| unraw(ident).to_string());
        let output = compact_tokens(&self.output);
        let context = self.context.as_ref().map_or_else(
            || quote!(None),
            |context| {
                let value = context.value();
                quote!(Some(#value))
            },
        );
        let argument_names = self
            .arguments
            .iter()
            .map(|ident| unraw(ident).to_string())
            .collect::<BTreeSet<_>>();
        let fields = self
            .fields
            .iter()
            .map(|field| field.expand(&argument_names, type_env))
            .collect::<Result<Vec<_>>>()?;
        Ok(quote! {
            SyntaxGrammarRule {
                kind: #kind,
                name: #name,
                arguments: &[#(#arguments),*],
                output: #output,
                context: #context,
                fields: &[#(#fields),*],
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_strict_parser(
        &self,
        type_env: &GrammarTypeEnv,
        generate_model: bool,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        use_model_construction: bool,
        flavor: StrictParserFlavor,
    ) -> Result<TokenStream2> {
        let argument_types = self.argument_types(type_env).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate strict struct parser because an argument is not a declared recursive rule",
            )
        })?;
        let argument_names = self.argument_name_set();
        let plan = self.field_plan();
        let sequence_items = plan.parser_entries();
        let free_modifier_parser = format_ident!("__generated_free_modifier");
        let generation = StrictParserGeneration {
            type_env,
            generate_model,
            model_outputs,
            model_all_rules_local,
            flavor,
        };
        let (parser, pattern) = strict_sequence_parser_tokens(
            &unraw(&self.name).to_string(),
            &sequence_items,
            &argument_names,
            &generation,
            &free_modifier_parser,
            StrictParserCallMode::Local,
        )?;
        let name = flavor.rule_parser_name(&unraw(&self.name).to_string());
        let output = &self.output;
        let output_tokens = parser_type_tokens(output, generate_model, model_outputs);
        let argument_tokens = strict_parser_argument_tokens(
            &self.arguments,
            &argument_types,
            generate_model,
            model_outputs,
            flavor.records_recovery_checkpoints(),
        );
        let argument_generic_params = &argument_tokens.generic_params;
        let argument_params = &argument_tokens.params;
        let argument_where_clause = &argument_tokens.where_clause;
        let hidden_free_modifier = strict_free_modifier_param_tokens(flavor);
        let body = if is_unit_type(output) {
            let let_bindings = self
                .fields
                .iter()
                .filter(|&field| matches!(field.kind, FieldKind::Computed | FieldKind::TempLet))
                .map(|field| {
                    let name = field.name.as_ref().expect("let field items have names");
                    let value = field.parser.rust_tokens();
                    quote!(let #name = #value;)
                });
            quote!({
                #(#let_bindings)*
                ()
            })
        } else if use_model_construction && matches!(output, Type::Tuple(_)) {
            let let_bindings = self
                .fields
                .iter()
                .filter(|&field| matches!(field.kind, FieldKind::Computed | FieldKind::TempLet))
                .map(|field| {
                    let name = field.name.as_ref().expect("let field items have names");
                    let value = field.parser.rust_tokens();
                    quote!(let #name = #value;)
                });
            let values = plan.model_entries().into_iter().filter_map(|entry| {
                let name = entry.field.name.as_ref()?;
                Some(quote!(#name))
            });
            quote!({
                #(#let_bindings)*
                (#(#values,)*)
            })
        } else if is_path_type(output) {
            let containment_bindings =
                if output_is_generated_model(generate_model, model_outputs, output) {
                    self.containment_bindings(
                        &plan,
                        type_env,
                        &argument_types,
                        &quote!(WithFreeModifiers),
                        false,
                    )?
                } else {
                    TokenStream2::new()
                };
            let let_bindings = self
                .fields
                .iter()
                .filter(|&field| matches!(field.kind, FieldKind::Computed | FieldKind::TempLet))
                .map(|field| {
                    let name = field.name.as_ref().expect("let field items have names");
                    let value = field.parser.rust_tokens();
                    quote!(let #name = #value;)
                });
            let constructed_fields = plan
                .model_entries()
                .into_iter()
                .filter_map(|entry| entry.field.name.as_ref())
                .collect::<Vec<_>>();
            if use_model_construction {
                if constructed_fields.len() == 1 {
                    let field = constructed_fields[0];
                    quote!({
                        #(#let_bindings)*
                        #containment_bindings
                        #output_tokens(#field)
                    })
                } else {
                    let assignments = constructed_fields.iter().map(|name| quote!(#name,));
                    quote!({
                        #(#let_bindings)*
                        #containment_bindings
                        #output_tokens { #(#assignments)* }
                    })
                }
            } else {
                let assignments = constructed_fields.iter().map(|name| quote!(#name,));
                quote!({
                    #(#let_bindings)*
                    #containment_bindings
                    bityzba::new!(struct #output_tokens { #(#assignments)* })
                })
            }
        } else {
            return Err(syn::Error::new_spanned(
                &self.output,
                "strict parser generation supports unit, tuple, and path output types",
            ));
        };
        let rule_name = unraw(&self.name).to_string();
        let parser_body = quote!(#parser.map(|#pattern| #body));
        let context = self.context.as_ref().map_or_else(
            || quote!(None),
            |context| {
                let context = context.value();
                quote!(Some(#context))
            },
        );
        Ok(quote! {
            #[allow(unused_variables)]
            pub(crate) fn #name<'tokens #(, #argument_generic_params)*>(
                #(#argument_params,)*
                #hidden_free_modifier
            ) -> BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output_tokens>>
            #argument_where_clause
            {
                generated_runtime::rule_wrapper(
                    #rule_name,
                    #context,
                    #parser_body
                )
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_recovered_parser(
        &self,
        type_env: &GrammarTypeEnv,
        model_outputs: &Option<BTreeSet<String>>,
        model_all_rules_local: bool,
        recovered_module: &TokenStream2,
        use_model_construction: bool,
    ) -> Result<TokenStream2> {
        let argument_types = self.argument_types(type_env).ok_or_else(|| {
            syn::Error::new_spanned(
                &self.name,
                "cannot generate recovered struct parser because an argument is not a declared recursive rule",
            )
        })?;
        let argument_names = self.argument_name_set();
        let plan = self.field_plan();
        let sequence_items = plan.parser_entries();
        let free_modifier_parser = format_ident!("__generated_free_modifier");
        let generation = RecoveredParserGeneration {
            type_env,
            model_outputs,
            model_all_rules_local,
            recovered_module,
        };
        let (parser, pattern) = recovered_sequence_parser_tokens(
            &unraw(&self.name).to_string(),
            &sequence_items,
            &argument_names,
            &generation,
            &free_modifier_parser,
            RecoveredParserCallMode::Local,
            RecoveredFieldInstrumentation::Directive,
        )?;
        let (plain_parser, plain_pattern) = recovered_sequence_parser_tokens(
            &unraw(&self.name).to_string(),
            &sequence_items,
            &argument_names,
            &generation,
            &free_modifier_parser,
            RecoveredParserCallMode::Local,
            RecoveredFieldInstrumentation::Checkpoint,
        )?;
        if !token_streams_match(&pattern, &plain_pattern) {
            return Err(syn::Error::new_spanned(
                &self.name,
                "recovered and plain rule parsers must produce the same sequence shape",
            ));
        }
        let name = format_ident!("recovered_{}_parser", unraw(&self.name));
        let output = &self.output;
        let output_tokens = recovered_rule_function_output_tokens(output, recovered_module);
        let argument_tokens = recovered_parser_argument_tokens(
            &self.arguments,
            &argument_types,
            model_outputs,
            recovered_module,
        );
        let argument_generic_params = &argument_tokens.generic_params;
        let argument_params = &argument_tokens.params;
        let argument_where_clause = &argument_tokens.where_clause;
        let hidden_free_modifier = recovered_free_modifier_param_tokens(recovered_module);
        let is_generated_model_struct = use_model_construction
            && is_path_type(output)
            && output_is_generated_model(true, model_outputs, output);
        if !is_generated_model_struct {
            return Err(syn::Error::new_spanned(
                &self.output,
                "recovered struct parser requires a generated model struct output so field prefixes and trailing skips are retained",
            ));
        }
        let let_bindings = self
            .fields
            .iter()
            .filter(|&field| matches!(field.kind, FieldKind::Computed | FieldKind::TempLet))
            .map(|field| {
                let name = field.name.as_ref().expect("let field items have names");
                let value = field.parser.rust_tokens();
                if matches!(field.kind, FieldKind::Computed) {
                    quote!(
                        let mut #name = #recovered_module::RecoveredField::clean(
                            #recovered_module::Recovered::valid(#value),
                        );
                    )
                } else {
                    quote!(let #name = #value;)
                }
            });
        let constructed_fields = plan
            .model_entries()
            .into_iter()
            .filter_map(|entry| entry.field.name.as_ref())
            .collect::<Vec<_>>();
        let trailing_forwards = plan.entries.iter().filter_map(|entry| {
            if !matches!(entry.field.kind, FieldKind::Field) {
                return None;
            }
            let name = entry.field.name.as_ref()?;
            let trailing_ident = recovered_trailing_skip_ident(name);
            if let Some(next_field) = &entry.next_stored_field {
                Some(quote! {
                    if let Some(__skip) = #trailing_ident {
                        #next_field = #next_field.with_prepended_prefix(
                            ::std::iter::once(#recovered_module::RecoveryError::new(__skip)),
                        );
                    }
                })
            } else {
                Some(quote! {
                    if let Some(__skip) = #trailing_ident {
                        __node_trailing.push(#recovered_module::RecoveryError::new(__skip));
                    }
                })
            }
        });
        let containment_bindings = self.containment_bindings(
            &plan,
            type_env,
            &argument_types,
            &quote!(#recovered_module::WithFreeModifiers),
            true,
        )?;
        let body = if constructed_fields.len() == 1 {
            let field = constructed_fields[0];
            quote!({
                #(#let_bindings)*
                let mut __node_trailing = #recovered_module::NodeTrailing::empty();
                #(#trailing_forwards)*
                #containment_bindings
                #output_tokens(#field, __node_trailing)
            })
        } else {
            let assignments = constructed_fields.iter().map(|name| quote!(#name,));
            quote!({
                #(#let_bindings)*
                let mut __node_trailing = #recovered_module::NodeTrailing::empty();
                #(#trailing_forwards)*
                #containment_bindings
                #output_tokens {
                    #(#assignments)*
                    trailing: __node_trailing,
                }
            })
        };
        let rule_name = unraw(&self.name).to_string();
        let recovered_factory_argument_clones = self
            .arguments
            .iter()
            .map(|argument| quote!(let #argument = #argument.clone();));
        let strict_factory_argument_clones = self.arguments.iter().map(|argument| {
            let strict_argument = format_ident!("__strict_{}", unraw(argument));
            quote!(let #strict_argument = #strict_argument.clone();)
        });
        // Construct the plain body once with the parser family. Recovery stays
        // behind a factory so its much larger body occupies no parser-graph
        // storage until this rule is evaluated on the cold recovery path.
        let parser_body = quote!({
            let __generated_recovered_factory = {
                #(#recovered_factory_argument_clones)*
                #(#strict_factory_argument_clones)*
                let __generated_free_modifier = __generated_free_modifier.clone();
                let __generated_strict_free_modifier =
                    __generated_strict_free_modifier.clone();
                move || #parser
            };
            let __generated_plain_parser = #plain_parser;
            generated_runtime::recovery_rule_parser(
                #rule_name,
                __generated_recovered_factory,
                __generated_plain_parser,
            )
            .map(|#pattern| #body)
        });
        let context = self.context.as_ref().map_or_else(
            || quote!(None),
            |context| {
                let context = context.value();
                quote!(Some(#context))
            },
        );
        Ok(quote! {
            #[allow(unused_variables)]
            pub(crate) fn #name<'tokens #(, #argument_generic_params)*>(
                #(#argument_params,)*
                #hidden_free_modifier
            ) -> BoxedParser<'tokens, generated_runtime::SharedSyntaxOutput<#output_tokens>>
            #argument_where_clause
            {
                generated_runtime::rule_wrapper(
                    #rule_name,
                    #context,
                    #parser_body
                )
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn argument_types(&self, type_env: &GrammarTypeEnv) -> Option<BTreeMap<String, Type>> {
        let mut arguments = BTreeMap::new();
        for argument in &self.arguments {
            let ty = type_env
                .recursive
                .get(&unraw(&argument).to_string())?
                .clone();
            arguments.insert(unraw(&argument).to_string(), ty);
        }
        Some(arguments)
    }

    #[requires(true)]
    #[ensures(true)]
    fn argument_name_set(&self) -> BTreeSet<String> {
        self.arguments
            .iter()
            .map(|ident| unraw(ident).to_string())
            .collect::<BTreeSet<_>>()
    }
}

/// Generated code for a probe's construct label: `Some(label)` or `None`.
#[requires(label.is_none_or(|label| !label.is_empty()))]
#[ensures(true)]
fn construct_label_tokens(label: Option<&str>) -> TokenStream2 {
    match label {
        Some(label) => quote!(Some(#label)),
        None => quote!(None),
    }
}

#[invariant(true)]
struct GrammarTypeEnv {
    recursive: BTreeMap<String, Type>,
    rules: BTreeMap<String, Type>,
    rule_arguments: BTreeMap<String, Vec<String>>,
    generated_struct_fields: BTreeMap<String, BTreeMap<String, Type>>,
    model_nodes: BTreeSet<String>,
    /// The context label of every labelled rule and alias, by name.
    rule_labels: BTreeMap<String, String>,
    grammar_rules: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrictParserCallMode {
    Local,
    External,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StrictParserFlavor {
    Normal,
    RecoveryCheckpoint,
}

impl StrictParserFlavor {
    #[requires(!rule.is_empty())]
    #[ensures(true)]
    fn rule_parser_name(self, rule: &str) -> Ident {
        match self {
            Self::Normal => format_ident!("strict_{rule}_parser"),
            Self::RecoveryCheckpoint => {
                format_ident!("recovery_checkpoint_strict_{rule}_parser")
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn recursive_family_type(self) -> Ident {
        match self {
            Self::Normal => format_ident!("StrictGeneratedParserFamily"),
            Self::RecoveryCheckpoint => {
                format_ident!("RecoveryCheckpointStrictGeneratedParserFamily")
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn recursive_family_function(self) -> Ident {
        match self {
            Self::Normal => format_ident!("strict_generated_parser_family"),
            Self::RecoveryCheckpoint => {
                format_ident!("recovery_checkpoint_strict_generated_parser_family")
            }
        }
    }

    #[requires(!rule.is_empty())]
    #[ensures(true)]
    fn recursive_root_function(self, rule: &str) -> Ident {
        match self {
            Self::Normal => format_ident!("strict_generated_{rule}_parser"),
            Self::RecoveryCheckpoint => {
                format_ident!("recovery_checkpoint_strict_generated_{rule}_parser")
            }
        }
    }

    #[requires(!rule.is_empty())]
    #[ensures(true)]
    fn recursive_shared_root_function(self, rule: &str) -> Ident {
        match self {
            Self::Normal => format_ident!("strict_generated_{rule}_shared_parser"),
            Self::RecoveryCheckpoint => {
                format_ident!("recovery_checkpoint_strict_generated_{rule}_shared_parser")
            }
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::RecoveryCheckpoint))]
    fn records_recovery_checkpoints(self) -> ::core::primitive::bool {
        matches!(self, Self::RecoveryCheckpoint)
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveredParserCallMode {
    Local,
    External,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveredFieldInstrumentation {
    Directive,
    Checkpoint,
}

#[invariant(true)]
#[derive(Clone, Copy)]
struct StrictParserGeneration<'a> {
    type_env: &'a GrammarTypeEnv,
    generate_model: bool,
    model_outputs: &'a Option<BTreeSet<String>>,
    model_all_rules_local: bool,
    flavor: StrictParserFlavor,
}

impl StrictParserGeneration<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn rule_has_local_parser(&self, name: &str) -> ::core::primitive::bool {
        self.model_all_rules_local || self.rule_is_generated_model(name)
    }

    #[requires(true)]
    #[ensures(true)]
    fn rule_is_generated_model(&self, name: &str) -> ::core::primitive::bool {
        self.type_env.rules.get(name).is_some_and(|output| {
            output_is_generated_model(self.generate_model, self.model_outputs, output)
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn recursive_has_local_parser(&self, name: &str) -> ::core::primitive::bool {
        self.model_all_rules_local || self.recursive_is_generated_model(name)
    }

    #[requires(true)]
    #[ensures(true)]
    fn recursive_is_generated_model(&self, name: &str) -> ::core::primitive::bool {
        self.type_env.recursive.get(name).is_some_and(|output| {
            output_is_generated_model(self.generate_model, self.model_outputs, output)
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn external_recursive_parser(&self, name: &Ident) -> TokenStream2 {
        let family = self.flavor.recursive_family_function();
        quote!(super::#family()
            .#name
            .map(generated_runtime::SharedSyntaxOutput::into_owned))
    }

    #[requires(true)]
    #[ensures(true)]
    fn external_free_modifier_parser(&self) -> TokenStream2 {
        let name = format_ident!("free_modifier");
        if self.recursive_has_local_parser("free_modifier") {
            self.external_recursive_parser(&name)
        } else {
            quote!(__generated_free_modifier.clone())
        }
    }
}

#[invariant(true)]
struct RecoveredParserGeneration<'a> {
    type_env: &'a GrammarTypeEnv,
    model_outputs: &'a Option<BTreeSet<String>>,
    model_all_rules_local: bool,
    recovered_module: &'a TokenStream2,
}

impl RecoveredParserGeneration<'_> {
    #[requires(true)]
    #[ensures(ret.flavor == StrictParserFlavor::Normal)]
    fn normal_strict_generation(&self) -> StrictParserGeneration<'_> {
        StrictParserGeneration {
            type_env: self.type_env,
            generate_model: true,
            model_outputs: self.model_outputs,
            model_all_rules_local: self.model_all_rules_local,
            flavor: StrictParserFlavor::Normal,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn rule_has_local_parser(&self, name: &str) -> ::core::primitive::bool {
        self.model_all_rules_local || self.rule_is_generated_model(name)
    }

    #[requires(true)]
    #[ensures(true)]
    fn rule_is_generated_model(&self, name: &str) -> ::core::primitive::bool {
        self.type_env
            .rules
            .get(name)
            .is_some_and(|output| output_is_generated_model(true, self.model_outputs, output))
    }

    #[requires(true)]
    #[ensures(true)]
    fn recursive_has_local_parser(&self, name: &str) -> ::core::primitive::bool {
        self.model_all_rules_local || self.recursive_is_generated_model(name)
    }

    #[requires(true)]
    #[ensures(true)]
    fn recursive_is_generated_model(&self, name: &str) -> ::core::primitive::bool {
        self.type_env
            .recursive
            .get(name)
            .is_some_and(|output| output_is_generated_model(true, self.model_outputs, output))
    }

    #[requires(true)]
    #[ensures(true)]
    fn external_recursive_parser(&self, name: &Ident) -> TokenStream2 {
        quote!(super::recovered_generated_parser_family().#name.map(
            generated_runtime::SharedSyntaxOutput::into_owned
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn external_free_modifier_parser(&self) -> TokenStream2 {
        let name = format_ident!("free_modifier");
        if self.recursive_has_local_parser("free_modifier") {
            self.external_recursive_parser(&name)
        } else {
            quote!(__generated_free_modifier.clone())
        }
    }
}

impl GrammarTypeEnv {
    #[requires(true)]
    #[ensures(true)]
    fn new(recursive: &[RecursiveRule], rules: &[Rule]) -> Self {
        let grammar_rules = rules
            .iter()
            .map(|rule| unraw(rule.name()).to_string())
            .collect();
        let rules = rules.iter().flat_map(Rule::model_rules).collect::<Vec<_>>();
        let mut type_env = Self {
            grammar_rules,
            recursive: recursive
                .iter()
                .map(|rule| (unraw(&rule.name).to_string(), rule.output.clone()))
                .collect(),
            rules: BTreeMap::new(),
            rule_arguments: rules
                .iter()
                .map(|rule| {
                    (
                        unraw(rule.name()).to_string(),
                        rule.arguments()
                            .iter()
                            .map(|ident| unraw(ident).to_string())
                            .collect::<Vec<_>>(),
                    )
                })
                .collect(),
            generated_struct_fields: BTreeMap::new(),
            model_nodes: rules
                .iter()
                .filter_map(|rule| {
                    if matches!(rule, Rule::Alias(_)) {
                        return None;
                    }
                    simple_type_ident(rule.declared_output()?).map(ToString::to_string)
                })
                .collect(),
            rule_labels: rules
                .iter()
                .filter_map(|rule| Some((unraw(rule.name()).to_string(), rule.context_label()?)))
                .collect(),
        };

        for rule in &rules {
            if let Some(output) = rule.declared_output() {
                type_env
                    .rules
                    .insert(unraw(rule.name()).to_string(), output.clone());
            }
        }

        loop {
            let mut inserted = false;
            for rule in &rules {
                let Rule::Alias(alias) = rule else {
                    continue;
                };
                let name = unraw(&alias.name).to_string();
                if type_env.rules.contains_key(&name) {
                    continue;
                }
                let Some(argument_types) = alias.argument_types(&type_env) else {
                    continue;
                };
                let Some(output) = parser_output_type(&alias.parser, &type_env, &argument_types)
                    .and_then(|tokens| syn::parse2::<Type>(tokens).ok())
                else {
                    continue;
                };
                type_env.rules.insert(name, output);
                inserted = true;
            }
            if !inserted {
                break;
            }
        }

        type_env.generated_struct_fields = rules
            .iter()
            .filter_map(|rule| {
                let Rule::Struct(rule) = rule else {
                    return None;
                };
                let output = unraw(simple_type_ident(&rule.output)?).to_string();
                let argument_types = rule.argument_types(&type_env)?;
                let fields = rule
                    .fields
                    .iter()
                    .filter_map(|field| {
                        let name = unraw(field.name.as_ref()?).to_string();
                        let ty = field_type_for_chain_metadata(field, &type_env, &argument_types)?;
                        let ty = if matches!(field.kind, FieldKind::Field | FieldKind::Computed) {
                            field.containment(&ty, &type_env).ok()?.stored_type()
                        } else {
                            ty
                        };
                        Some((name, ty))
                    })
                    .collect::<BTreeMap<_, _>>();
                Some((output, fields))
            })
            .collect();

        type_env
    }
}

impl GrammarTypeEnv {
    /// The construct label that a failing positive probe of `target` reports, as generated
    /// code: `Some(label)` when `target` names a labelled rule or alias, and `None` otherwise.
    ///
    /// `lookahead` and `ignored` do not change the construct that a probe tests, so the label
    /// is looked up through them. This keeps `assert rule.lookahead();`, which wraps one
    /// lookahead in another, reporting the rule label.
    #[requires(true)]
    #[ensures(true)]
    fn probe_construct_tokens(&self, target: &ParserExpr) -> TokenStream2 {
        construct_label_tokens(self.parser_expr_probe_label(target))
    }

    /// The same as `probe_construct_tokens`, for a probe target written as a plain Rust
    /// expression.
    #[requires(true)]
    #[ensures(true)]
    fn rust_probe_construct_tokens(&self, target: &Expr) -> TokenStream2 {
        construct_label_tokens(self.rust_expr_probe_label(target))
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|label| !label.is_empty()))]
    fn parser_expr_probe_label(&self, target: &ParserExpr) -> Option<&str> {
        match target {
            ParserExpr::Rust(expr) => self.rust_expr_probe_label(expr),
            ParserExpr::Postfix {
                receiver,
                method,
                args,
            } if args.is_empty()
                && (unraw(method) == "lookahead" || unraw(method) == "ignored") =>
            {
                self.parser_expr_probe_label(receiver)
            }
            ParserExpr::Vector(_) | ParserExpr::Chain(_) | ParserExpr::Postfix { .. } => None,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|label| !label.is_empty()))]
    fn rust_expr_probe_label(&self, target: &Expr) -> Option<&str> {
        let rule = match target {
            Expr::Paren(paren) => return self.rust_expr_probe_label(&paren.expr),
            Expr::MethodCall(method)
                if method.args.is_empty()
                    && (unraw(&method.method) == "lookahead"
                        || unraw(&method.method) == "ignored") =>
            {
                return self.rust_expr_probe_label(&method.receiver);
            }
            Expr::Path(path) => path.path.get_ident()?,
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Path(path) => path.path.get_ident()?,
                _ => return None,
            },
            _ => return None,
        };
        self.rule_labels
            .get(&unraw(rule).to_string())
            .map(String::as_str)
            .filter(|label| !label.is_empty())
    }

    #[requires(true)]
    #[ensures(true)]
    fn rule_known_for_recovery(
        &self,
        name: &str,
        arguments: &BTreeSet<String>,
    ) -> ::core::primitive::bool {
        arguments.contains(name)
            || (self.grammar_rules.contains(name) && self.rules.contains_key(name))
    }

    #[requires(true)]
    #[ensures(true)]
    fn rule_arguments_for_call(&self, rule: &str) -> Option<&[String]> {
        self.rule_arguments.get(rule).map(Vec::as_slice)
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_struct_rule(&self, rule: &str) -> ::core::primitive::bool {
        self.rules
            .get(rule)
            .and_then(simple_type_ident)
            .is_some_and(|output| {
                self.generated_struct_fields
                    .contains_key(&unraw(output).to_string())
            })
    }

    #[requires(true)]
    #[ensures(true)]
    fn generated_struct_field_type(
        &self,
        struct_ty: &TokenStream2,
        field: &Ident,
    ) -> Option<TokenStream2> {
        let ty = syn::parse2::<Type>(struct_ty.clone()).ok()?;
        let output = simple_type_ident(&ty)?;
        self.generated_struct_fields
            .get(&unraw(output).to_string())?
            .get(&unraw(field).to_string())
            .map(|ty| quote!(#ty))
    }
}

#[requires(true)]
#[ensures(true)]
fn field_type_for_chain_metadata(
    field: &FieldItem,
    type_env: &GrammarTypeEnv,
    argument_types: &BTreeMap<String, Type>,
) -> Option<Type> {
    match (&field.ty, &field.kind) {
        (Some(ty), _) => Some(ty.clone()),
        (None, FieldKind::Field) => parser_output_type(&field.parser, type_env, argument_types)
            .and_then(|ty| syn::parse2::<Type>(ty).ok()),
        (None, FieldKind::Computed | FieldKind::TempLet | FieldKind::Require) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_free_modifier_param_tokens(flavor: StrictParserFlavor) -> TokenStream2 {
    if flavor.records_recovery_checkpoints() {
        quote!(
            __generated_free_modifier: BoxedParser<'tokens, FreeModifierSyntax>,
            __generated_strict_free_modifier: BoxedParser<'tokens, FreeModifierSyntax>,
        )
    } else {
        quote!(__generated_free_modifier: BoxedParser<'tokens, FreeModifierSyntax>,)
    }
}

#[invariant(generic_params.len() == params.len())]
struct StrictParserArgumentTokens {
    generic_params: Vec<Ident>,
    params: Vec<TokenStream2>,
    where_clause: TokenStream2,
}

#[requires(true)]
#[ensures(true)]
fn strict_parser_argument_tokens(
    arguments: &[Ident],
    argument_types: &BTreeMap<String, Type>,
    generate_model: bool,
    model_outputs: &Option<BTreeSet<String>>,
    include_normal_pair: bool,
) -> StrictParserArgumentTokens {
    let mut generic_params = Vec::new();
    let mut params = Vec::new();
    let mut where_predicates = Vec::new();
    for (index, argument) in arguments.iter().enumerate() {
        let generic = format_ident!("__Argument{index}Parser");
        let ty = argument_types
            .get(&unraw(&argument).to_string())
            .expect("argument types are populated from recursive declarations");
        let ty = parser_type_tokens(ty, generate_model, model_outputs);
        generic_params.push(generic.clone());
        params.push(quote!(#argument: #generic));
        where_predicates.push(quote!(
            #generic: Parser<'tokens, #ty> + Clone + 'tokens
        ));
    }
    if include_normal_pair {
        for (index, argument) in arguments.iter().enumerate() {
            let generic = format_ident!("__StrictArgument{index}Parser");
            let ty = argument_types
                .get(&unraw(&argument).to_string())
                .expect("argument types are populated from recursive declarations");
            let ty = parser_type_tokens(ty, generate_model, model_outputs);
            let strict_argument = format_ident!("__strict_{}", unraw(argument));
            generic_params.push(generic.clone());
            params.push(quote!(#strict_argument: #generic));
            where_predicates.push(quote!(
                #generic: Parser<'tokens, #ty> + Clone + 'tokens
            ));
        }
    }
    let where_clause = if where_predicates.is_empty() {
        quote!()
    } else {
        quote!(where #(#where_predicates,)*)
    };
    new!(StrictParserArgumentTokens {
        generic_params,
        params,
        where_clause,
    })
}

#[requires(true)]
#[ensures(true)]
fn recovered_free_modifier_param_tokens(recovered_module: &TokenStream2) -> TokenStream2 {
    quote!(
        __generated_free_modifier: BoxedParser<'tokens, #recovered_module::FreeModifierSyntax>,
        __generated_strict_free_modifier: BoxedParser<'tokens, FreeModifierSyntax>,
    )
}

#[requires(true)]
#[ensures(true)]
fn recovered_parser_argument_tokens(
    arguments: &[Ident],
    argument_types: &BTreeMap<String, Type>,
    model_outputs: &Option<BTreeSet<String>>,
    recovered_module: &TokenStream2,
) -> StrictParserArgumentTokens {
    let mut generic_params = Vec::new();
    let mut params = Vec::new();
    let mut where_predicates = Vec::new();
    for (index, argument) in arguments.iter().enumerate() {
        let generic = format_ident!("__Argument{index}RecoveredParser");
        let ty = argument_types
            .get(&unraw(&argument).to_string())
            .expect("argument types are populated from recursive declarations");
        let ty = if output_is_generated_model(true, model_outputs, ty) {
            recovered_rule_function_output_tokens(ty, recovered_module)
        } else {
            recovered_parser_value_type_tokens(ty, model_outputs, recovered_module)
        };
        generic_params.push(generic.clone());
        params.push(quote!(#argument: #generic));
        where_predicates.push(quote!(
            #generic: Parser<'tokens, #ty> + Clone + 'tokens
        ));
    }
    for (index, argument) in arguments.iter().enumerate() {
        let strict_generic = format_ident!("__StrictArgument{index}Parser");
        let ty = argument_types
            .get(&unraw(&argument).to_string())
            .expect("argument types are populated from recursive declarations");
        let strict_ty = parser_type_tokens(ty, true, model_outputs);
        generic_params.push(strict_generic.clone());
        let strict_argument = format_ident!("__strict_{}", unraw(argument));
        params.push(quote!(#strict_argument: #strict_generic));
        where_predicates.push(quote!(
            #strict_generic: Parser<'tokens, #strict_ty> + Clone + 'tokens
        ));
    }
    let where_clause = if where_predicates.is_empty() {
        quote!()
    } else {
        quote!(where #(#where_predicates,)*)
    };
    new!(StrictParserArgumentTokens {
        generic_params,
        params,
        where_clause,
    })
}

#[requires(true)]
#[ensures(true)]
fn strict_sequence_parser_tokens(
    rule_name: &str,
    entries: &[&NodeRuleFieldPlanEntry<'_>],
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<(TokenStream2, TokenStream2)> {
    let Some(first_entry) = entries.first() else {
        return Ok((quote!(generated_runtime::empty()), quote!(())));
    };
    let first = first_entry.field;
    let first_index = first_entry
        .parser_step_index
        .expect("parser sequence entries carry a parser step index");
    let mut parser = if generation.flavor.records_recovery_checkpoints()
        && matches!(first.kind, FieldKind::Field)
    {
        recovery_checkpoint_strict_field_parser_expr_tokens(
            rule_name,
            first_index,
            &first.parser,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?
    } else {
        strict_parser_expr_tokens(
            &first.parser,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?
    };
    let mut pattern = sequence_item_pattern(first);
    for entry in entries.iter().skip(1) {
        let field = entry.field;
        let field_index = entry
            .parser_step_index
            .expect("parser sequence entries carry a parser step index");
        let next = if generation.flavor.records_recovery_checkpoints()
            && matches!(field.kind, FieldKind::Field)
        {
            recovery_checkpoint_strict_field_parser_expr_tokens(
                rule_name,
                field_index,
                &field.parser,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?
        } else {
            strict_parser_expr_tokens(
                &field.parser,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?
        };
        let name = sequence_item_pattern(field);
        parser = quote!(#parser.then(#next));
        pattern = quote!((#pattern, #name));
    }
    Ok((parser, pattern))
}

// These postfixes keep the vector output. Its elements still need the field's
// repetition checkpoints and recovery actions through every outer postfix.
#[requires(true)]
#[ensures(true)]
fn repeated_vector_field<'a>(
    parser: &'a ParserExpr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeSet<String>,
) -> Option<&'a VectorExpr> {
    match parser {
        ParserExpr::Vector(vector) => Some(vector),
        ParserExpr::Postfix {
            receiver,
            method,
            args,
        } => match (unraw(method).to_string().as_str(), args.len()) {
            ("preceded_by" | "elidable_terminator" | "reject_output", 1) | ("lookahead", 0) => {
                repeated_vector_field(receiver, type_env, arguments)
            }
            // This method discards the vector even if the next parser happens
            // to return the same type. Its elements do not belong to the field.
            ("ignore_then", 1) => None,
            _ => {
                // A conversion can keep the element type while it changes
                // the vector's cardinality. Element recovery still belongs here.
                let argument_types = argument_type_map(arguments, type_env)?;
                let before = parser_output_type(receiver, type_env, &argument_types)?;
                let after = parser_output_type(parser, type_env, &argument_types)?;
                let before_element = vector_collection_element_type(&before)?;
                let after_element = vector_collection_element_type(&after)?;
                type_token_streams_match(&before_element, &after_element)
                    .then(|| repeated_vector_field(receiver, type_env, arguments))
                    .flatten()
            }
        },
        ParserExpr::Rust(_) | ParserExpr::Chain(_) => None,
    }
}

#[requires({
    let mut base = parser;
    while let ParserExpr::Postfix { receiver, .. } = base {
        base = receiver;
    }
    matches!(base, ParserExpr::Vector(_))
})]
#[requires(!inner.is_empty())]
#[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|tokens| !tokens.is_empty()))]
fn vector_field_postfix_tokens<F>(
    parser: &ParserExpr,
    inner: TokenStream2,
    apply_postfix: &F,
) -> Result<TokenStream2>
where
    F: Fn(&ParserExpr, &Ident, &[Expr], TokenStream2) -> Result<TokenStream2>,
{
    match parser {
        ParserExpr::Vector(_) => Ok(inner),
        ParserExpr::Postfix {
            receiver,
            method,
            args,
        } => {
            let inner = vector_field_postfix_tokens(receiver, inner, apply_postfix)?;
            apply_postfix(receiver, method, args, inner)
        }
        ParserExpr::Rust(_) | ParserExpr::Chain(_) => {
            unreachable!("vector field postfixes end at a vector")
        }
    }
}

#[requires(!rule_name.is_empty())]
#[ensures(true)]
fn recovery_checkpoint_strict_field_parser_expr_tokens(
    rule_name: &str,
    field_index: usize,
    parser: &ParserExpr,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    if let Some(vector) = repeated_vector_field(parser, generation.type_env, arguments)
        && let [item] = vector.items.as_slice()
    {
        let repeated = match item {
            VectorItem::ZeroOrMore(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        0usize,
                        #inner.boxed()
                    )
                })
            }
            VectorItem::ZeroOrMoreSpread(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        0usize,
                        #inner.boxed()
                    )
                    .map(|__chunks| {
                        let mut __items = Vec::new();
                        for __chunk in __chunks {
                            __items.extend(__chunk);
                        }
                        __items
                    })
                })
            }
            VectorItem::OneOrMore(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        1usize,
                        #inner.boxed()
                    )
                    .map(|__items| {
                        vec1::Vec1::try_from_vec(__items)
                            .expect("strict non-empty vector parser preserves cardinality")
                    })
                })
            }
            VectorItem::OneOrMoreSpread(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        1usize,
                        #inner.boxed()
                    )
                    .map(|__chunks| {
                        let mut __items = Vec::new();
                        for __chunk in __chunks {
                            __items.extend(__chunk);
                        }
                        vec1::Vec1::try_from_vec(__items)
                            .expect("strict non-empty spread vector parser preserves cardinality")
                    })
                })
            }
            VectorItem::One(_) | VectorItem::Spread(_) | VectorItem::Assert { .. } => None,
        };
        if let Some(repeated) = repeated {
            if matches!(parser, ParserExpr::Vector(_)) {
                return Ok(repeated);
            }
            let inner =
                vector_field_postfix_tokens(parser, repeated, &|receiver, method, args, inner| {
                    strict_postfix_with_inner_tokens(
                        receiver,
                        method,
                        args,
                        inner,
                        arguments,
                        generation,
                        free_modifier_parser,
                        mode,
                    )
                })?;
            // Keep prefix and postfix failures inside this field's recovery.
            return Ok(quote!(generated_runtime::recovery_checkpoint_field_parser(
                #rule_name,
                #field_index,
                #inner
            )));
        }
    }

    let inner =
        strict_parser_expr_tokens(parser, arguments, generation, free_modifier_parser, mode)?;
    Ok(quote!(generated_runtime::recovery_checkpoint_field_parser(
        #rule_name,
        #field_index,
        #inner
    )))
}

#[requires(true)]
#[ensures(true)]
fn recovered_sequence_parser_tokens(
    rule_name: &str,
    entries: &[&NodeRuleFieldPlanEntry<'_>],
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
    instrumentation: RecoveredFieldInstrumentation,
) -> Result<(TokenStream2, TokenStream2)> {
    let Some(first_entry) = entries.first() else {
        return Ok((quote!(generated_runtime::empty()), quote!(())));
    };
    let first = first_entry.field;
    let first_index = first_entry
        .parser_step_index
        .expect("parser sequence entries carry a parser step index");
    let mut parser = if matches!(first.kind, FieldKind::Field) {
        match instrumentation {
            RecoveredFieldInstrumentation::Directive => recovered_field_parser_expr_tokens(
                rule_name,
                first_index,
                first.recovery_boundary()?,
                &first.parser,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?,
            RecoveredFieldInstrumentation::Checkpoint => {
                recovery_checkpoint_recovered_field_parser_expr_tokens(
                    rule_name,
                    first_index,
                    &first.parser,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?
            }
        }
    } else {
        recovered_parser_expr_tokens(
            &first.parser,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?
    };
    let mut pattern = recovered_sequence_item_pattern(first);
    for entry in entries.iter().skip(1) {
        let field = entry.field;
        let field_index = entry
            .parser_step_index
            .expect("parser sequence entries carry a parser step index");
        let next = if matches!(field.kind, FieldKind::Field) {
            match instrumentation {
                RecoveredFieldInstrumentation::Directive => recovered_field_parser_expr_tokens(
                    rule_name,
                    field_index,
                    field.recovery_boundary()?,
                    &field.parser,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?,
                RecoveredFieldInstrumentation::Checkpoint => {
                    recovery_checkpoint_recovered_field_parser_expr_tokens(
                        rule_name,
                        field_index,
                        &field.parser,
                        arguments,
                        generation,
                        free_modifier_parser,
                        mode,
                    )?
                }
            }
        } else {
            recovered_parser_expr_tokens(
                &field.parser,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?
        };
        let name = recovered_sequence_item_pattern(field);
        parser = quote!(#parser.then(#next));
        pattern = quote!((#pattern, #name));
    }
    Ok((parser, pattern))
}

#[requires(!rule_name.is_empty())]
#[ensures(true)]
fn recovery_checkpoint_recovered_field_parser_expr_tokens(
    rule_name: &str,
    field_index: usize,
    parser: &ParserExpr,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    if let Some(vector) = repeated_vector_field(parser, generation.type_env, arguments)
        && let [item] = vector.items.as_slice()
    {
        let repeated = match item {
            VectorItem::ZeroOrMore(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        0usize,
                        #inner.boxed()
                    )
                })
            }
            VectorItem::ZeroOrMoreSpread(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        0usize,
                        #inner.boxed()
                    )
                    .map(|__chunks| {
                        let mut __items = Vec::new();
                        for __chunk in __chunks {
                            __items.extend(__chunk);
                        }
                        __items
                    })
                })
            }
            VectorItem::OneOrMore(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        1usize,
                        #inner.boxed()
                    )
                    .map(|__items| {
                        vec1::Vec1::try_from_vec(__items)
                            .expect("recovered plain non-empty vector parser preserves cardinality")
                    })
                })
            }
            VectorItem::OneOrMoreSpread(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovery_checkpoint_recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        1usize,
                        #inner.boxed()
                    )
                    .map(|__chunks| {
                        let mut __items = Vec::new();
                        for __chunk in __chunks {
                            __items.extend(__chunk);
                        }
                        vec1::Vec1::try_from_vec(__items)
                            .expect("recovered plain non-empty spread vector parser preserves cardinality")
                    })
                })
            }
            VectorItem::One(_) | VectorItem::Spread(_) | VectorItem::Assert { .. } => None,
        };
        if let Some(repeated) = repeated {
            if matches!(parser, ParserExpr::Vector(_)) {
                return Ok(quote!((#repeated).map(generated_runtime::clean_recovered_field_pair)));
            }
            let inner =
                vector_field_postfix_tokens(parser, repeated, &|receiver, method, args, inner| {
                    recovered_postfix_with_inner_tokens(
                        receiver,
                        method,
                        args,
                        inner,
                        arguments,
                        generation,
                        free_modifier_parser,
                        mode,
                    )
                })?;
            // Keep prefix and postfix failures inside this field's recovery.
            return Ok(quote!(generated_runtime::recovery_checkpoint_field_parser(
                #rule_name,
                #field_index,
                #inner
            )
            .map(generated_runtime::clean_recovered_field_pair)));
        }
    }

    let inner =
        recovered_parser_expr_tokens(parser, arguments, generation, free_modifier_parser, mode)?;
    Ok(quote!(generated_runtime::recovery_checkpoint_field_parser(
        #rule_name,
        #field_index,
        #inner
    )
    .map(generated_runtime::clean_recovered_field_pair)))
}

#[requires(!rule_name.is_empty())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
fn recovered_field_parser_expr_tokens(
    rule_name: &str,
    field_index: usize,
    recovery_boundary: bool,
    parser: &ParserExpr,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    if let Some(vector) = repeated_vector_field(parser, generation.type_env, arguments)
        && let [item] = vector.items.as_slice()
    {
        let repeated = match item {
            VectorItem::ZeroOrMore(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        0usize,
                        #recovery_boundary,
                        #inner.boxed()
                    )
                })
            }
            VectorItem::ZeroOrMoreSpread(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        0usize,
                        #recovery_boundary,
                        #inner.boxed()
                    )
                    .map(|__chunks| {
                        let mut __items = Vec::new();
                        for __chunk in __chunks {
                            __items.extend(__chunk);
                        }
                        __items
                    })
                })
            }
            VectorItem::OneOrMore(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        1usize,
                        #recovery_boundary,
                        #inner.boxed()
                    )
                    .map(|__items| {
                        vec1::Vec1::try_from_vec(__items)
                            .expect("recovered non-empty vector parser preserves cardinality")
                    })
                })
            }
            VectorItem::OneOrMoreSpread(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                Some(quote! {
                    generated_runtime::recovered_greedy_many_field_parser(
                        #rule_name,
                        #field_index,
                        1usize,
                        #recovery_boundary,
                        #inner.boxed()
                    )
                    .map(|__chunks| {
                        let mut __items = Vec::new();
                        for __chunk in __chunks {
                            __items.extend(__chunk);
                        }
                        vec1::Vec1::try_from_vec(__items)
                            .expect("recovered non-empty spread vector parser preserves cardinality")
                    })
                })
            }
            VectorItem::One(_) | VectorItem::Spread(_) | VectorItem::Assert { .. } => None,
        };
        if let Some(repeated) = repeated {
            if matches!(parser, ParserExpr::Vector(_)) {
                return Ok(quote!((#repeated).map(generated_runtime::clean_recovered_field_pair)));
            }
            let inner =
                vector_field_postfix_tokens(parser, repeated, &|receiver, method, args, inner| {
                    recovered_postfix_with_inner_tokens(
                        receiver,
                        method,
                        args,
                        inner,
                        arguments,
                        generation,
                        free_modifier_parser,
                        mode,
                    )
                })?;
            // Keep prefix and postfix failures inside this field's recovery.
            return Ok(quote!(generated_runtime::recovered_field_parser(
                #rule_name,
                #field_index,
                #inner
            )));
        }
    }

    let inner =
        recovered_parser_expr_tokens(parser, arguments, generation, free_modifier_parser, mode)?;
    Ok(quote!(generated_runtime::recovered_field_parser(
        #rule_name,
        #field_index,
        #inner
    )))
}

#[requires(true)]
#[ensures(true)]
fn recovered_trailing_skip_ident(name: &Ident) -> Ident {
    format_ident!("__trailing_skip_{}", unraw(name))
}

#[requires(true)]
#[ensures(true)]
fn recovered_sequence_item_pattern(field: &FieldItem) -> TokenStream2 {
    match field.kind {
        FieldKind::Field => {
            let name = field.name.as_ref().expect("field items have names");
            let trailing_ident = recovered_trailing_skip_ident(name);
            quote!((mut #name, #trailing_ident))
        }
        FieldKind::Require => quote!(_),
        FieldKind::Computed | FieldKind::TempLet => {
            unreachable!("computed items are not parser sequence items")
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn sequence_item_pattern(field: &FieldItem) -> TokenStream2 {
    match field.kind {
        FieldKind::Field => field
            .name
            .as_ref()
            .expect("field items have names")
            .to_token_stream(),
        FieldKind::Require => quote!(_),
        FieldKind::Computed | FieldKind::TempLet => {
            unreachable!("computed items are not parser sequence items")
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_parser_expr_tokens(
    expr: &ParserExpr,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    match expr {
        ParserExpr::Rust(expr) => {
            strict_rust_parser_expr_tokens(expr, arguments, generation, free_modifier_parser, mode)
        }
        ParserExpr::Vector(expr) => strict_vector_parser_expr_tokens(
            expr,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        ParserExpr::Chain(expr) => {
            strict_chain_parser_expr_tokens(expr, arguments, generation, free_modifier_parser, mode)
        }
        ParserExpr::Postfix {
            receiver,
            method,
            args,
        } => strict_postfix_parser_expr_tokens(
            receiver,
            method,
            args,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_chain_parser_expr_tokens(
    expr: &ChainExpr,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    let first = strict_parser_expr_tokens(
        &expr.first,
        arguments,
        generation,
        free_modifier_parser,
        mode,
    )?;
    let link = strict_parser_expr_tokens(
        &expr.links,
        arguments,
        generation,
        free_modifier_parser,
        mode,
    )?;
    let links = match expr.links_kind {
        ChainLinksKind::ZeroOrMore => quote!(generated_runtime::strict_greedy_many_parser(
            #link.boxed()
        )),
        ChainLinksKind::OneOrMore => quote! {
            generated_runtime::strict_greedy_many1_parser(#link.boxed()).map(|__links| {
                vec1::Vec1::try_from_vec(__links)
                    .expect("chain parser expression has statically non-zero link cardinality")
            })
        },
    };
    Ok(quote! {
        #first
            .then(#links)
            .map(|(first, links)| ::jbotci_tree::Chain::new(first, links))
    })
}

#[requires(!inner.is_empty())]
#[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|tokens| !tokens.is_empty()))]
fn inline_warning_probe_tokens(inner: TokenStream2, construct: &Expr) -> Result<TokenStream2> {
    let construct =
        required_path_expr_last_segment(construct, "warn_if requires a construct path")?;
    let construct = ident_from_name(&construct, proc_macro2::Span::call_site())?;
    Ok(quote!(generated_runtime::inline_warn_if(#inner, ExperimentalConstruct::#construct)))
}

/// A model projection receives a value, so it cannot consume parser input.
#[requires(!inner.is_empty())]
#[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|tokens| !tokens.is_empty()))]
fn project_parser_tokens(
    inner: TokenStream2,
    strict_mapper: &Expr,
    recovered_mapper: &Expr,
    target: &Expr,
    type_env: &GrammarTypeEnv,
    use_recovered_mapper: bool,
) -> Result<TokenStream2> {
    let (Expr::Path(strict_mapper), Expr::Path(recovered_mapper)) =
        (strict_mapper, recovered_mapper)
    else {
        return Err(syn::Error::new_spanned(
            target,
            "project() requires strict and recovered mapper function paths",
        ));
    };
    let name = required_path_expr_last_segment(target, "project() requires a target rule")?;
    if !type_env.rules.contains_key(&name) {
        return Err(syn::Error::new_spanned(
            target,
            "project() names an unknown target rule",
        ));
    }
    let mapper = if use_recovered_mapper {
        recovered_mapper
    } else {
        strict_mapper
    };
    Ok(quote!(#inner.map(#mapper)))
}

#[requires(true)]
#[ensures(true)]
fn strict_postfix_parser_expr_tokens(
    receiver: &ParserExpr,
    method: &Ident,
    args: &[Expr],
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    let inner =
        strict_parser_expr_tokens(receiver, arguments, generation, free_modifier_parser, mode)?;
    strict_postfix_with_inner_tokens(
        receiver,
        method,
        args,
        inner,
        arguments,
        generation,
        free_modifier_parser,
        mode,
    )
}

#[requires(!inner.is_empty())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
fn strict_postfix_with_inner_tokens(
    receiver: &ParserExpr,
    method: &Ident,
    args: &[Expr],
    inner: TokenStream2,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    match (unraw(method).to_string().as_str(), args.len()) {
        ("project", 3) => project_parser_tokens(
            inner,
            &args[0],
            &args[1],
            &args[2],
            generation.type_env,
            false,
        ),
        ("warn_if", 2) => {
            let construct =
                required_path_expr_last_segment(&args[0], "warn_if requires a construct path")?;
            let construct = ident_from_name(&construct, proc_macro2::Span::call_site())?;
            let gates = &args[1];
            Ok(
                quote!(generated_runtime::warn_if(#inner, ExperimentalConstruct::#construct, #gates)),
            )
        }
        ("elidable_terminator", 1) => Ok(inner),
        ("lookahead", 0) => {
            let expected = generation.type_env.probe_construct_tokens(receiver);
            Ok(quote!(generated_runtime::lookahead(#inner, #expected)))
        }
        ("not", 0) => Ok(quote!(generated_runtime::not(#inner))),
        ("ignored", 0) => Ok(quote!(#inner.map(|_| ()))),
        ("recursive_output", 1) => {
            let target = required_path_expr_last_segment(
                args.first().expect("length checked"),
                "recursive_output() requires a recursive parser path",
            )?;
            if !generation.type_env.recursive.contains_key(&target) {
                return Err(syn::Error::new_spanned(
                    args.first().expect("length checked"),
                    "recursive_output() names an unknown recursive parser",
                ));
            }
            Ok(inner)
        }
        ("reject_output", 1) => {
            let rejection = output_rejection_argument(args.first().expect("length checked"))?;
            Ok(quote!(generated_runtime::reject_output(#inner, #rejection)))
        }
        ("map_to", 1) => {
            let target = required_path_expr_last_segment(
                args.first().expect("length checked"),
                "map_to() requires a grammar rule path",
            )?;
            if !generation.type_env.rules.contains_key(&target) {
                return Err(syn::Error::new_spanned(
                    args.first().expect("length checked"),
                    "map_to() names an unknown grammar rule",
                ));
            }
            if generation.type_env.is_struct_rule(&target) {
                Ok(quote!(generated_runtime::recovered_map_to_struct_parser(
                    #target,
                    #inner,
                )))
            } else {
                Ok(quote!(#inner.map(Into::into)))
            }
        }
        ("preceded_by", 1) => {
            let prefix = strict_rust_parser_expr_tokens(
                args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#prefix.ignore_then(#inner)))
        }
        ("ignore_then", 1) => {
            let parser = strict_rust_parser_expr_tokens(
                args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#inner.ignore_then(#parser)))
        }
        ("wf_when", 1) => {
            let feature = required_path_expr_last_segment(
                args.first().expect("length checked"),
                "wf_when() requires a feature path",
            )?;
            let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
            let free_modifier =
                strict_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
            Ok(quote! {
                generated_runtime::with_free_modifier_list(
                    #inner,
                    generated_runtime::feature_free_modifier_list_parser(
                        ::jbotci_dialect::DialectFeature::#feature,
                        generated_runtime::strict_free_modifier_list_parser(#free_modifier),
                    ),
                )
            })
        }
        ("wf" | "prohibited_wf", 0) => {
            let free_modifier =
                strict_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
            let free_modifier_list = if unraw(method) == "prohibited_wf" {
                quote!(generated_runtime::strict_cll_prohibited_free_modifier_list_parser(
                    #free_modifier
                ))
            } else {
                quote!(generated_runtime::strict_free_modifier_list_parser(#free_modifier))
            };
            Ok(quote! {
                generated_runtime::with_free_modifier_list(#inner, #free_modifier_list)
            })
        }
        _ => Err(syn::Error::new_spanned(
            method,
            "unsupported parser postfix method in strict parser generation",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_vector_parser_expr_tokens(
    expr: &VectorExpr,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    let mut parsers = Vec::new();
    let mut bindings = Vec::new();
    let mut statements = Vec::new();
    for (index, item) in expr.items.iter().enumerate() {
        let binding = format_ident!("__vector_item_{index}");
        match item {
            VectorItem::One(expr) => {
                parsers.push(strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?);
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.push(#binding);));
            }
            VectorItem::Spread(expr) => {
                parsers.push(strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?);
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.extend(#binding);));
            }
            VectorItem::ZeroOrMore(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::strict_greedy_many_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.extend(#binding);));
            }
            VectorItem::ZeroOrMoreSpread(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::strict_greedy_many_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote! {
                    for __chunk in #binding {
                        __items.extend(__chunk);
                    }
                });
            }
            VectorItem::OneOrMore(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::strict_greedy_many1_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.extend(#binding);));
            }
            VectorItem::OneOrMoreSpread(expr) => {
                let inner = strict_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::strict_greedy_many1_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote! {
                    for __chunk in #binding {
                        __items.extend(__chunk);
                    }
                });
            }
            VectorItem::Assert { negated, parser } => {
                let construct = generation.type_env.probe_construct_tokens(parser);
                let parser = strict_parser_expr_tokens(
                    parser,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                let parser = if *negated {
                    quote!(generated_runtime::not(#parser))
                } else {
                    quote!(generated_runtime::lookahead(#parser, #construct).map(|_| ()))
                };
                parsers.push(parser);
                bindings.push(quote!(_));
            }
        }
    }
    let parser = strict_sequence_expr_chain(parsers)?;
    let pattern = nested_sequence_pattern(bindings);
    let returns_vec1 =
        vector_output_is_vec1(expr, generation.type_env, arguments).ok_or_else(|| {
            syn::Error::new_spanned(
                expr.to_token_stream(),
                "cannot infer vector parser output type during strict parser generation",
            )
        })?;
    let finish = if returns_vec1 {
        quote! {
            vec1::Vec1::try_from_vec(__items)
                .expect("vector parser expression has statically non-zero cardinality")
        }
    } else {
        quote!(__items)
    };
    Ok(quote! {
        #parser.map(|#pattern| {
            let mut __items = Vec::new();
            #(#statements)*
            #finish
        })
    })
}

#[requires(true)]
#[ensures(true)]
fn recovered_parser_expr_tokens(
    expr: &ParserExpr,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    match expr {
        ParserExpr::Rust(expr) => recovered_rust_parser_expr_tokens(
            expr,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        ParserExpr::Vector(expr) => recovered_vector_parser_expr_tokens(
            expr,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        ParserExpr::Chain(expr) => recovered_chain_parser_expr_tokens(
            expr,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        ParserExpr::Postfix {
            receiver,
            method,
            args,
        } => recovered_postfix_parser_expr_tokens(
            receiver,
            method,
            args,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_chain_parser_expr_tokens(
    expr: &ChainExpr,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    let first = recovered_parser_expr_tokens(
        &expr.first,
        arguments,
        generation,
        free_modifier_parser,
        mode,
    )?;
    let link = recovered_parser_expr_tokens(
        &expr.links,
        arguments,
        generation,
        free_modifier_parser,
        mode,
    )?;
    Ok(match expr.links_kind {
        ChainLinksKind::ZeroOrMore => quote! {
            generated_runtime::recovered_chain_zero_or_more_parser(#first.boxed(), #link.boxed())
        },
        ChainLinksKind::OneOrMore => quote! {
            generated_runtime::recovered_chain_one_or_more_parser(#first.boxed(), #link.boxed())
        },
    })
}

#[requires(true)]
#[ensures(true)]
fn recovered_postfix_parser_expr_tokens(
    receiver: &ParserExpr,
    method: &Ident,
    args: &[Expr],
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    if unraw(method) == "warn_if" {
        let strict_generation = generation.normal_strict_generation();
        let strict_free_modifier = format_ident!("__generated_strict_free_modifier");
        let inner = strict_parser_expr_tokens(
            receiver,
            arguments,
            &strict_generation,
            &strict_free_modifier,
            StrictParserCallMode::Local,
        )?;
        let bindings = strict_argument_bindings(arguments)?;
        let construct =
            required_path_expr_last_segment(&args[0], "warn_if requires a construct path")?;
        let construct = ident_from_name(&construct, proc_macro2::Span::call_site())?;
        let gates = &args[1];
        return Ok(quote!({ #(#bindings)* generated_runtime::warn_if(#inner,
            ExperimentalConstruct::#construct, #gates) }));
    }
    let inner =
        recovered_parser_expr_tokens(receiver, arguments, generation, free_modifier_parser, mode)?;
    recovered_postfix_with_inner_tokens(
        receiver,
        method,
        args,
        inner,
        arguments,
        generation,
        free_modifier_parser,
        mode,
    )
}

#[requires(!inner.is_empty())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
fn recovered_postfix_with_inner_tokens(
    receiver: &ParserExpr,
    method: &Ident,
    args: &[Expr],
    inner: TokenStream2,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    match (unraw(method).to_string().as_str(), args.len()) {
        ("project", 3) => project_parser_tokens(
            inner,
            &args[0],
            &args[1],
            &args[2],
            generation.type_env,
            true,
        ),
        ("elidable_terminator", 1) => Ok(inner),
        ("lookahead", 0) => {
            let expected = generation.type_env.probe_construct_tokens(receiver);
            Ok(quote!(generated_runtime::lookahead(#inner, #expected)))
        }
        ("not", 0) => Ok(quote!(generated_runtime::not(#inner))),
        ("ignored", 0) => Ok(quote!(#inner.map(|_| ()))),
        ("recursive_output", 1) => {
            let target = required_path_expr_last_segment(
                args.first().expect("length checked"),
                "recursive_output() requires a recursive parser path",
            )?;
            generation.type_env.recursive.get(&target).ok_or_else(|| {
                syn::Error::new_spanned(
                    args.first().expect("length checked"),
                    "recursive_output() names an unknown recursive parser",
                )
            })?;
            Ok(quote!(generated_runtime::recovered_recursive_output(
                #inner,
                stringify!(#target),
            )))
        }
        ("reject_output", 1) => {
            let rejection = output_rejection_argument(args.first().expect("length checked"))?;
            Ok(quote!(generated_runtime::reject_output(#inner, #rejection)))
        }
        ("map_to", 1) => {
            let target = required_path_expr_last_segment(
                args.first().expect("length checked"),
                "map_to() requires a grammar rule path",
            )?;
            if !generation.type_env.rules.contains_key(&target) {
                return Err(syn::Error::new_spanned(
                    args.first().expect("length checked"),
                    "map_to() names an unknown grammar rule",
                ));
            }
            if generation.type_env.is_struct_rule(&target) {
                Ok(quote!(generated_runtime::recovered_map_to_struct_parser(
                    #target,
                    #inner,
                )))
            } else {
                Ok(quote!(#inner.map(Into::into)))
            }
        }
        ("preceded_by", 1) => {
            let prefix = recovered_rust_parser_expr_tokens(
                args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#prefix.ignore_then(#inner)))
        }
        ("ignore_then", 1) => {
            let parser = recovered_rust_parser_expr_tokens(
                args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#inner.ignore_then(#parser)))
        }
        ("wf_when", 1) => {
            let feature = required_path_expr_last_segment(
                args.first().expect("length checked"),
                "wf_when() requires a feature path",
            )?;
            let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
            let free_modifier =
                recovered_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
            let recovered_module = generation.recovered_module;
            Ok(quote! {
                #inner
                    .then(generated_runtime::feature_free_modifier_list_parser(
                        ::jbotci_dialect::DialectFeature::#feature,
                        generated_runtime::recovered_free_modifier_list_parser(#free_modifier),
                    ))
                    .map(|(value, free_modifiers)| #recovered_module::WithFreeModifiers {
                        value,
                        free_modifiers,
                    })
            })
        }
        ("wf" | "prohibited_wf", 0) => {
            let free_modifier =
                recovered_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
            let free_modifier_list = if unraw(method) == "prohibited_wf" {
                quote!(generated_runtime::recovered_cll_prohibited_free_modifier_list_parser(
                    #free_modifier
                ))
            } else {
                quote!(generated_runtime::recovered_free_modifier_list_parser(#free_modifier))
            };
            let recovered_module = generation.recovered_module;
            Ok(quote! {
                #inner
                    .then(#free_modifier_list)
                    .map(|(value, free_modifiers)| #recovered_module::WithFreeModifiers {
                        value,
                        free_modifiers,
                    })
            })
        }
        _ => Err(syn::Error::new_spanned(
            method,
            "unsupported parser postfix method in recovered parser generation",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_vector_parser_expr_tokens(
    expr: &VectorExpr,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    let mut parsers = Vec::new();
    let mut bindings = Vec::new();
    let mut statements = Vec::new();
    for (index, item) in expr.items.iter().enumerate() {
        let binding = format_ident!("__vector_item_{index}");
        match item {
            VectorItem::One(expr) => {
                parsers.push(recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?);
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.push(#binding);));
            }
            VectorItem::Spread(expr) => {
                parsers.push(recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?);
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.extend(#binding);));
            }
            VectorItem::ZeroOrMore(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::recovered_greedy_many_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.extend(#binding);));
            }
            VectorItem::ZeroOrMoreSpread(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::recovered_greedy_many_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote! {
                    for __chunk in #binding {
                        __items.extend(__chunk);
                    }
                });
            }
            VectorItem::OneOrMore(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::recovered_greedy_many1_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote!(__items.extend(#binding);));
            }
            VectorItem::OneOrMoreSpread(expr) => {
                let inner = recovered_parser_expr_tokens(
                    expr,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                parsers.push(quote!(generated_runtime::recovered_greedy_many1_parser(
                    #inner.boxed()
                )));
                bindings.push(quote!(#binding));
                statements.push(quote! {
                    for __chunk in #binding {
                        __items.extend(__chunk);
                    }
                });
            }
            VectorItem::Assert { negated, parser } => {
                let construct = generation.type_env.probe_construct_tokens(parser);
                let parser = recovered_parser_expr_tokens(
                    parser,
                    arguments,
                    generation,
                    free_modifier_parser,
                    mode,
                )?;
                let parser = if *negated {
                    quote!(generated_runtime::not(#parser))
                } else {
                    quote!(generated_runtime::lookahead(#parser, #construct).map(|_| ()))
                };
                parsers.push(parser);
                bindings.push(quote!(_));
            }
        }
    }
    let parser = strict_sequence_expr_chain(parsers)?;
    let pattern = nested_sequence_pattern(bindings);
    let returns_vec1 =
        vector_output_is_vec1(expr, generation.type_env, arguments).ok_or_else(|| {
            syn::Error::new_spanned(
                expr.to_token_stream(),
                "cannot infer vector parser output type during recovered parser generation",
            )
        })?;
    let finish = if returns_vec1 {
        quote! {
            vec1::Vec1::try_from_vec(__items)
                .expect("vector parser expression has statically non-zero cardinality")
        }
    } else {
        quote!(__items)
    };
    Ok(quote! {
        #parser.map(|#pattern| {
            let mut __items = Vec::new();
            #(#statements)*
            #finish
        })
    })
}

#[requires(true)]
#[ensures(true)]
fn nested_sequence_pattern(mut bindings: Vec<TokenStream2>) -> TokenStream2 {
    if bindings.is_empty() {
        return quote!(());
    }
    let mut pattern = bindings.remove(0);
    for binding in bindings {
        pattern = quote!((#pattern, #binding));
    }
    pattern
}

#[requires(true)]
#[ensures(true)]
fn strict_rust_parser_expr_tokens(
    expr: &Expr,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    match expr {
        Expr::Call(call) => {
            strict_call_parser_expr_tokens(call, arguments, generation, free_modifier_parser, mode)
        }
        Expr::MethodCall(method) => strict_method_parser_expr_tokens(
            method,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        Expr::Path(path) => {
            strict_path_parser_expr_tokens(path, arguments, generation, free_modifier_parser, mode)
        }
        Expr::Tuple(tuple) => strict_tuple_parser_expr_tokens(
            tuple,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        Expr::Array(array) => strict_vector_parser_expr_tokens(
            &array_vector_expr(array).ok_or_else(|| {
                syn::Error::new_spanned(
                    array,
                    "strict parser generation cannot infer an empty vector parser expression",
                )
            })?,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        _ => Err(syn::Error::new_spanned(
            expr,
            "unsupported parser expression in strict parser generation",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_method_parser_expr_tokens(
    method: &ExprMethodCall,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    if unraw(&method.method) == "warn_if" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        inline_warning_probe_tokens(inner, method.args.first().expect("length checked"))
    } else if unraw(&method.method) == "elidable_terminator" && method.args.len() == 1 {
        strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )
    } else if unraw(&method.method) == "warn" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let construct = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "warn() requires a generated construct path",
        )?;
        let construct = ident_from_name(&construct, proc_macro2::Span::call_site())?;
        Ok(quote! {
            #inner.map_with(
                |value, extra: &mut MapExtra<'tokens, '_>| {
                    extra.state().warn(ExperimentalConstruct::#construct, &value);
                    value
                },
            )
        })
    } else if unraw(&method.method) == "not_next_selmaho" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let selmaho = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "not_next_selmaho() requires a selma'o path",
        )?;
        let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
        Ok(quote! {
            #inner
                .then(generated_runtime::not_next_selmaho(Selmaho::#selmaho))
                .map(|(value, _)| value)
        })
    } else if unraw(&method.method) == "followed_by" && method.args.len() == 1 {
        let guard_expr = method.args.first().expect("length checked");
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let guard = strict_rust_parser_expr_tokens(
            guard_expr,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let guard_expected = generation.type_env.rust_probe_construct_tokens(guard_expr);
        Ok(quote!(generated_runtime::followed_by(#inner, #guard, #guard_expected)))
    } else if unraw(&method.method) == "complete_before_selmaho" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let selmaho = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "complete_before_selmaho() requires a selma'o path",
        )?;
        let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
        Ok(quote!(generated_runtime::complete_before_selmaho(
            #inner,
            Selmaho::#selmaho,
            "complete form before selma'o",
        )))
    } else if unraw(&method.method) == "lookahead" && method.args.is_empty() {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let expected = generation
            .type_env
            .rust_probe_construct_tokens(&method.receiver);
        Ok(quote!(generated_runtime::lookahead(#inner, #expected)))
    } else if unraw(&method.method) == "not" && method.args.is_empty() {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        Ok(quote!(generated_runtime::not(#inner)))
    } else if unraw(&method.method) == "ignored" && method.args.is_empty() {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        Ok(quote!(#inner.map(|_| ())))
    } else if unraw(&method.method) == "recursive_output" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let target = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "recursive_output() requires a recursive parser path",
        )?;
        if !generation.type_env.recursive.contains_key(&target) {
            return Err(syn::Error::new_spanned(
                method.args.first().expect("length checked"),
                "recursive_output() names an unknown recursive parser",
            ));
        }
        Ok(inner)
    } else if unraw(&method.method) == "reject_output" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let rejection = output_rejection_argument(method.args.first().expect("length checked"))?;
        Ok(quote!(generated_runtime::reject_output(#inner, #rejection)))
    } else if unraw(&method.method) == "project" && method.args.len() == 3 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        project_parser_tokens(
            inner,
            &method.args[0],
            &method.args[1],
            &method.args[2],
            generation.type_env,
            false,
        )
    } else if unraw(&method.method) == "map_to" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let target = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "map_to() requires a grammar rule path",
        )?;
        if !generation.type_env.rules.contains_key(&target) {
            return Err(syn::Error::new_spanned(
                method.args.first().expect("length checked"),
                "map_to() names an unknown grammar rule",
            ));
        }
        Ok(quote!(#inner.map(Into::into)))
    } else if unraw(&method.method) == "ignore_then" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let parser = strict_rust_parser_expr_tokens(
            method.args.first().expect("length checked"),
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        Ok(quote!(#inner.ignore_then(#parser)))
    } else if unraw(&method.method) == "wf_when" && method.args.len() == 1 {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let feature = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "wf_when() requires a feature path",
        )?;
        let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
        let free_modifier =
            strict_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
        Ok(quote! {
            generated_runtime::with_free_modifier_list(
                #inner,
                generated_runtime::feature_free_modifier_list_parser(
                    ::jbotci_dialect::DialectFeature::#feature,
                    generated_runtime::strict_free_modifier_list_parser(#free_modifier),
                ),
            )
        })
    } else if (unraw(&method.method) == "wf" || unraw(&method.method) == "prohibited_wf")
        && method.args.is_empty()
    {
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let free_modifier =
            strict_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
        let free_modifier_list = if unraw(&method.method) == "prohibited_wf" {
            quote!(generated_runtime::strict_cll_prohibited_free_modifier_list_parser(
                #free_modifier
            ))
        } else {
            quote!(generated_runtime::strict_free_modifier_list_parser(#free_modifier))
        };
        Ok(quote! {
            #inner
                .then(#free_modifier_list)
                .map(|(value, free_modifiers)| WithFreeModifiers::new(value, free_modifiers))
        })
    } else {
        Err(syn::Error::new_spanned(
            method,
            "unsupported parser method in strict parser generation",
        ))
    }
}

/// Checks that a call of a parameterized rule passes the rule's own parameters.
///
/// A rule's memo entry is keyed by the rule name and the input position alone. Two calls that
/// passed different recursive parsers for the same parameter would parse different languages
/// under one memo key, and the second call would replay the first call's result. Each argument
/// must therefore name the callee's parameter at its position, which makes every call of a rule
/// the same parser. Strict generation lowers every rule body, so this check sees every call.
#[requires(!function.is_empty())]
#[ensures(true)]
fn validate_rule_call_arguments(
    call: &ExprCall,
    function: &str,
    type_env: &GrammarTypeEnv,
) -> Result<()> {
    let parameters = type_env
        .rule_arguments_for_call(function)
        .unwrap_or_default();
    if call.args.len() != parameters.len() {
        return Err(syn::Error::new_spanned(
            call,
            format!(
                "rule `{function}` takes {} parser arguments, but this call passes {}",
                parameters.len(),
                call.args.len()
            ),
        ));
    }
    for (argument, parameter) in call.args.iter().zip(parameters) {
        let names_parameter = matches!(
            argument,
            Expr::Path(path) if path.qself.is_none() && path_is_ident(&path.path, parameter)
        );
        if !names_parameter {
            return Err(syn::Error::new_spanned(
                argument,
                format!(
                    "rule `{function}` must receive its own parameter `{parameter}` here: rule \
                     memo entries are keyed by rule name, so every call must pass the same parsers"
                ),
            ));
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn strict_call_parser_expr_tokens(
    call: &ExprCall,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    let function = call_name(call).ok_or_else(|| {
        syn::Error::new_spanned(call, "strict parser calls must use a named function")
    })?;
    if generation.type_env.rules.contains_key(&function) {
        validate_rule_call_arguments(call, &function, generation.type_env)?;
        return strict_rule_call_parser_tokens(
            &function,
            call.args.iter(),
            arguments,
            generation,
            free_modifier_parser,
            mode,
        );
    }
    match (function.as_str(), call.args.len()) {
        ("cmavo", 1) => {
            let cmavo = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "cmavo() requires a cmavo path",
            )?;
            let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
            Ok(quote!(cmavo(Cmavo::#cmavo)))
        }
        ("selmaho", 1) => {
            let selmaho = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "selmaho() requires a selma'o path",
            )?;
            let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
            Ok(quote!(selmaho(Selmaho::#selmaho)))
        }
        ("word_category", 1) => {
            let category = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "word_category() requires a word category path",
            )?;
            let category = ident_from_name(&category, proc_macro2::Span::call_site())?;
            Ok(quote!(generated_runtime::word_category(SyntaxWordCategory::#category)))
        }
        ("quote_marker", 1) => {
            let cmavo = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "quote_marker() requires a cmavo path",
            )?;
            let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
            Ok(quote!(generated_runtime::quote_marker(Cmavo::#cmavo)))
        }
        ("word_not_cmavo", _) if !call.args.is_empty() => {
            let terminators = call
                .args
                .iter()
                .map(|argument| {
                    let cmavo = required_path_expr_last_segment(
                        argument,
                        "word_not_cmavo() requires cmavo paths",
                    )?;
                    let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
                    Ok(quote!(Cmavo::#cmavo))
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(quote!(generated_runtime::word_not_cmavo(&[#(#terminators),*])))
        }
        ("feature", 2) => {
            let feature = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "feature() requires a feature path",
            )?;
            let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
            let inner = strict_rust_parser_expr_tokens(
                call.args.iter().nth(1).expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(generated_runtime::feature_gate(
                ::jbotci_dialect::DialectFeature::#feature,
                #inner,
            )))
        }
        ("feature", 1) => {
            let feature = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "feature() requires a feature path",
            )?;
            let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
            Ok(quote!(generated_runtime::feature_gate(
                ::jbotci_dialect::DialectFeature::#feature,
                generated_runtime::empty(),
            )))
        }
        ("tanru_unit_relation_word", 0) => {
            Ok(quote!(generated_runtime::tanru_unit_relation_word()))
        }
        ("text_leading_cmevla_word", 0) => {
            Ok(quote!(generated_runtime::text_leading_cmevla_word()))
        }
        ("opt", 1) => {
            let inner = strict_rust_parser_expr_tokens(
                call.args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(generated_runtime::strict_optional(#inner)))
        }
        ("boxed", 1) => {
            let inner = strict_rust_parser_expr_tokens(
                call.args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#inner.map(Box::new)))
        }

        ("arc", 1) => {
            let inner = strict_rust_parser_expr_tokens(
                call.args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#inner.map(std::sync::Arc::new)))
        }
        ("choice", 1) => {
            let alternatives = call
                .args
                .first()
                .map(choice_alternative_exprs)
                .map(|exprs| {
                    strict_choice_alternative_parser_tokens(
                        exprs,
                        arguments,
                        generation,
                        free_modifier_parser,
                        mode,
                    )
                })
                .expect("length checked")?;
            strict_choice_chain(alternatives, call)
        }
        ("choice", _) => {
            let alternatives = strict_choice_alternative_parser_tokens(
                call.args.iter().collect(),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            strict_choice_chain(alternatives, call)
        }

        _ => Err(syn::Error::new_spanned(
            call,
            "unsupported parser call in strict parser generation",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_path_parser_expr_tokens(
    path: &ExprPath,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    if path.qself.is_none()
        && path.path.segments.len() == 1
        && let Some(segment) = path.path.segments.first()
    {
        let name = unraw(&segment.ident).to_string();
        if arguments.contains(&name) {
            return strict_argument_parser_tokens(&name, arguments, generation, mode);
        }
        if generation.type_env.rules.contains_key(&name) {
            return strict_rule_call_parser_tokens(
                &name,
                std::iter::empty(),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            );
        }
    }
    Err(syn::Error::new_spanned(
        path,
        "unknown parser rule or argument in strict parser generation",
    ))
}

#[requires(true)]
#[ensures(true)]
fn strict_tuple_parser_expr_tokens(
    tuple: &ExprTuple,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    let parts = tuple
        .elems
        .iter()
        .map(|expr| {
            strict_rust_parser_expr_tokens(expr, arguments, generation, free_modifier_parser, mode)
        })
        .collect::<Result<Vec<_>>>()?;
    strict_sequence_expr_chain(parts)
}

#[requires(!function.is_empty())]
#[ensures(true)]
fn strict_rule_call_parser_tokens<'a>(
    function: &str,
    argument_exprs: impl Iterator<Item = &'a Expr>,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    if !generation.type_env.rules.contains_key(function) {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            format!("unknown grammar rule `{function}` in strict parser generation"),
        ));
    }
    let call_mode = if mode == StrictParserCallMode::External
        || (generation.generate_model && !generation.rule_has_local_parser(function))
    {
        StrictParserCallMode::External
    } else {
        StrictParserCallMode::Local
    };
    let argument_exprs = argument_exprs.collect::<Vec<_>>();
    let parser_arguments = argument_exprs
        .iter()
        .map(|argument| {
            strict_rust_parser_expr_tokens(
                argument,
                arguments,
                generation,
                free_modifier_parser,
                call_mode,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let normal_generation = StrictParserGeneration {
        flavor: StrictParserFlavor::Normal,
        ..*generation
    };
    let normal_free_modifier_parser = format_ident!("__generated_strict_free_modifier");
    let normal_parser_arguments = if generation.flavor.records_recovery_checkpoints() {
        argument_exprs
            .iter()
            .map(|argument| {
                let bindings = strict_argument_bindings(arguments)?;
                let parser = strict_rust_parser_expr_tokens(
                    argument,
                    arguments,
                    &normal_generation,
                    &normal_free_modifier_parser,
                    StrictParserCallMode::Local,
                )?;
                Ok(quote!({ #(#bindings)* (#parser).clone() }))
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    Ok(strict_rule_call_tokens(
        function,
        parser_arguments,
        normal_parser_arguments,
        generation,
        free_modifier_parser,
        call_mode,
    ))
}

#[requires(true)]
#[ensures(true)]
fn strict_rule_call_by_argument_names(
    function: &Ident,
    argument_names: &[String],
    available_arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    let function_name = unraw(function).to_string();
    if !generation.type_env.rules.contains_key(&function_name) {
        return Err(syn::Error::new_spanned(
            function,
            "unknown grammar rule in strict parser generation",
        ));
    }
    let call_mode = if mode == StrictParserCallMode::External
        || (generation.generate_model && !generation.rule_has_local_parser(&function_name))
    {
        StrictParserCallMode::External
    } else {
        StrictParserCallMode::Local
    };
    let parser_arguments = argument_names
        .iter()
        .map(|argument| {
            strict_argument_parser_tokens(argument, available_arguments, generation, call_mode)
        })
        .collect::<Result<Vec<_>>>()?;
    let normal_parser_arguments = if generation.flavor.records_recovery_checkpoints() {
        argument_names
            .iter()
            .map(|argument| {
                let argument = format_ident!("__strict_{argument}");
                quote!(#argument.clone())
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(strict_rule_call_tokens(
        &function_name,
        parser_arguments,
        normal_parser_arguments,
        generation,
        free_modifier_parser,
        call_mode,
    ))
}

#[requires(!function.is_empty())]
#[ensures(true)]
fn strict_rule_call_tokens(
    function: &str,
    parser_arguments: Vec<TokenStream2>,
    normal_parser_arguments: Vec<TokenStream2>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    call_mode: StrictParserCallMode,
) -> TokenStream2 {
    let parser_name = generation.flavor.rule_parser_name(function);
    let parser_name = if call_mode == StrictParserCallMode::External {
        quote!(super::#parser_name)
    } else {
        quote!(#parser_name)
    };
    let free_modifier =
        strict_free_modifier_argument_tokens(generation, free_modifier_parser, call_mode);
    let normal_free_modifier = generation
        .flavor
        .records_recovery_checkpoints()
        .then(|| quote!(__generated_strict_free_modifier.clone()));
    quote!(#parser_name(
        #(#parser_arguments,)*
        #(#normal_parser_arguments,)*
        #free_modifier,
        #normal_free_modifier
    ).map(generated_runtime::SharedSyntaxOutput::into_owned))
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|bindings| bindings.len() == arguments.len()))]
fn strict_argument_bindings(arguments: &BTreeSet<String>) -> Result<Vec<TokenStream2>> {
    arguments
        .iter()
        .map(|argument| {
            let binding = ident_from_name(argument, proc_macro2::Span::call_site())?;
            let strict_argument = format_ident!("__strict_{argument}");
            Ok(quote!(let #binding = #strict_argument.clone();))
        })
        .collect()
}

#[requires(!argument.is_empty())]
#[ensures(true)]
fn strict_argument_parser_tokens(
    argument: &str,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    mode: StrictParserCallMode,
) -> Result<TokenStream2> {
    if !arguments.contains(argument) {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            format!("parser argument `{argument}` is not available in this strict parser"),
        ));
    }
    let ident = ident_from_name(argument, proc_macro2::Span::call_site())?;
    if mode == StrictParserCallMode::External && generation.recursive_has_local_parser(argument) {
        Ok(generation.external_recursive_parser(&ident))
    } else {
        Ok(quote!(#ident.clone()))
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_free_modifier_argument_tokens(
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> TokenStream2 {
    if mode == StrictParserCallMode::External {
        generation.external_free_modifier_parser()
    } else {
        quote!(#free_modifier_parser.clone())
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_sequence_expr_chain(mut parts: Vec<TokenStream2>) -> Result<TokenStream2> {
    if parts.is_empty() {
        return Ok(quote!(generated_runtime::empty()));
    }
    let mut parser = parts.remove(0);
    for part in parts {
        parser = quote!(#parser.then(#part));
    }
    Ok(parser)
}

#[requires(true)]
#[ensures(true)]
fn choice_alternative_exprs(expr: &Expr) -> Vec<&Expr> {
    if let Expr::Tuple(ExprTuple { elems, .. }) = expr {
        elems.iter().collect()
    } else {
        vec![expr]
    }
}

#[requires(true)]
#[ensures(true)]
fn strict_choice_alternative_parser_tokens(
    exprs: Vec<&Expr>,
    arguments: &BTreeSet<String>,
    generation: &StrictParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: StrictParserCallMode,
) -> Result<Vec<TokenStream2>> {
    let Some(first_expr) = exprs.first() else {
        return Ok(Vec::new());
    };
    let argument_types = argument_type_map(arguments, generation.type_env).ok_or_else(|| {
        syn::Error::new_spanned(
            *first_expr,
            "cannot infer parser argument types during strict choice generation",
        )
    })?;
    let outputs = exprs
        .iter()
        .map(|expr| {
            rust_parser_output_type(expr, generation.type_env, &argument_types).ok_or_else(|| {
                syn::Error::new_spanned(
                    *expr,
                    "cannot infer choice alternative output type during strict parser generation",
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let target_output = common_choice_output_type(&outputs).ok_or_else(|| {
        syn::Error::new_spanned(
            *first_expr,
            "choice alternatives have incompatible output types during strict parser generation",
        )
    })?;
    exprs
        .iter()
        .zip(outputs.iter())
        .map(|(expr, output)| {
            let parser = strict_rust_parser_expr_tokens(
                expr,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            coerce_choice_parser_output(parser, output, &target_output).ok_or_else(|| {
                syn::Error::new_spanned(
                    *expr,
                    "choice alternative output cannot be coerced to the common output type",
                )
            })
        })
        .collect()
}

/// One arm of a generated enum parser, with the dialect conditions that it exists under.
#[invariant(true)]
struct EnumChoiceAlternative<'a> {
    parser: TokenStream2,
    conditions: &'a [Condition],
}

/// The ordered choice over the arms of a generated enum parser.
///
/// An arm under `when feature(...)` becomes a `choice_feature_cons` cell, which skips the arm
/// while a feature is off instead of running a gate that fails: a disabled arm is not part of
/// the grammar, so it must not add an expectation to the choice's error. A lone arm keeps its
/// gate, because it is the whole choice.
#[requires(true)]
#[ensures(true)]
fn enum_choice_chain(
    mut alternatives: Vec<EnumChoiceAlternative<'_>>,
    span: impl ToTokens,
) -> Result<TokenStream2> {
    if alternatives.is_empty() {
        return Err(syn::Error::new_spanned(
            span,
            "strict parser choice must have at least one alternative",
        ));
    }
    if alternatives.len() == 1 {
        let alternative = alternatives.pop().expect("length checked");
        return Ok(alternative
            .conditions
            .iter()
            .rev()
            .fold(alternative.parser, |parser, condition| {
                condition.expand_strict_gate(parser)
            }));
    }
    let list = alternatives.into_iter().rev().fold(
        quote!(generated_runtime::choice_nil()),
        |rest, alternative| {
            let parser = alternative.parser;
            if alternative.conditions.is_empty() {
                quote!(generated_runtime::choice_cons(#parser, #rest))
            } else {
                let features = alternative.conditions.iter().map(|condition| {
                    let feature = &condition.feature;
                    let negated = condition.negated;
                    quote!(::jbotci_dialect::DialectFeatureCondition {
                        feature: ::jbotci_dialect::DialectFeature::#feature,
                        negated: #negated,
                    })
                });
                quote!(generated_runtime::choice_feature_cons(
                    &[#(#features),*],
                    #parser,
                    #rest,
                ))
            }
        },
    );
    Ok(quote!(generated_runtime::strict_ordered_choice(#list)))
}

#[requires(true)]
#[ensures(true)]
fn strict_choice_chain(
    mut alternatives: Vec<TokenStream2>,
    span: impl ToTokens,
) -> Result<TokenStream2> {
    if alternatives.is_empty() {
        return Err(syn::Error::new_spanned(
            span,
            "strict parser choice must have at least one alternative",
        ));
    }
    if alternatives.len() == 1 {
        return Ok(alternatives.pop().expect("length checked"));
    }
    let list = alternatives.into_iter().rev().fold(
        quote!(generated_runtime::choice_nil()),
        |rest, alternative| quote!(generated_runtime::choice_cons(#alternative, #rest)),
    );
    Ok(quote!(generated_runtime::strict_ordered_choice(#list)))
}

#[requires(true)]
#[ensures(true)]
fn recovered_rust_parser_expr_tokens(
    expr: &Expr,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    match expr {
        Expr::Call(call) => recovered_call_parser_expr_tokens(
            call,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        Expr::MethodCall(method) => recovered_method_parser_expr_tokens(
            method,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        Expr::Path(path) => recovered_path_parser_expr_tokens(
            path,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        Expr::Tuple(tuple) => recovered_tuple_parser_expr_tokens(
            tuple,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        Expr::Array(array) => recovered_vector_parser_expr_tokens(
            &array_vector_expr(array).ok_or_else(|| {
                syn::Error::new_spanned(
                    array,
                    "recovered parser generation cannot infer an empty vector parser expression",
                )
            })?,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        ),
        _ => Err(syn::Error::new_spanned(
            expr,
            "unsupported parser expression in recovered parser generation",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_method_parser_expr_tokens(
    method: &ExprMethodCall,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    if unraw(&method.method) == "warn_if" && method.args.len() == 1 {
        let strict_generation = generation.normal_strict_generation();
        let strict_free_modifier = format_ident!("__generated_strict_free_modifier");
        let inner = strict_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            &strict_generation,
            &strict_free_modifier,
            StrictParserCallMode::Local,
        )?;
        let bindings = strict_argument_bindings(arguments)?;
        let probe =
            inline_warning_probe_tokens(inner, method.args.first().expect("length checked"))?;
        Ok(quote!({ #(#bindings)* #probe }))
    } else if unraw(&method.method) == "elidable_terminator" && method.args.len() == 1 {
        recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )
    } else if unraw(&method.method) == "warn" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let construct = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "warn() requires a generated construct path",
        )?;
        let construct = ident_from_name(&construct, proc_macro2::Span::call_site())?;
        let recovered_module = generation.recovered_module;
        Ok(quote! {
            #inner.map_with(
                |value, extra: &mut MapExtra<'tokens, '_>| {
                    if let #recovered_module::Recovered::Valid(token) = &value {
                        extra.state().warn(ExperimentalConstruct::#construct, token.as_ref());
                    }
                    value
                },
            )
        })
    } else if unraw(&method.method) == "not_next_selmaho" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let selmaho = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "not_next_selmaho() requires a selma'o path",
        )?;
        let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
        Ok(quote! {
            #inner
                .then(generated_runtime::not_next_selmaho(Selmaho::#selmaho))
                .map(|(value, _)| value)
        })
    } else if unraw(&method.method) == "followed_by" && method.args.len() == 1 {
        let guard_expr = method.args.first().expect("length checked");
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let guard = recovered_rust_parser_expr_tokens(
            guard_expr,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let guard_expected = generation.type_env.rust_probe_construct_tokens(guard_expr);
        Ok(quote!(generated_runtime::followed_by(#inner, #guard, #guard_expected)))
    } else if unraw(&method.method) == "complete_before_selmaho" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let selmaho = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "complete_before_selmaho() requires a selma'o path",
        )?;
        let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
        Ok(quote!(generated_runtime::complete_before_selmaho(
            #inner,
            Selmaho::#selmaho,
            "complete form before selma'o",
        )))
    } else if unraw(&method.method) == "lookahead" && method.args.is_empty() {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let expected = generation
            .type_env
            .rust_probe_construct_tokens(&method.receiver);
        Ok(quote!(generated_runtime::lookahead(#inner, #expected)))
    } else if unraw(&method.method) == "not" && method.args.is_empty() {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        Ok(quote!(generated_runtime::not(#inner)))
    } else if unraw(&method.method) == "ignored" && method.args.is_empty() {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        Ok(quote!(#inner.map(|_| ())))
    } else if unraw(&method.method) == "recursive_output" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let target = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "recursive_output() requires a recursive parser path",
        )?;
        generation.type_env.recursive.get(&target).ok_or_else(|| {
            syn::Error::new_spanned(
                method.args.first().expect("length checked"),
                "recursive_output() names an unknown recursive parser",
            )
        })?;
        Ok(quote!(generated_runtime::recovered_recursive_output(
            #inner,
            stringify!(#target),
        )))
    } else if unraw(&method.method) == "reject_output" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let rejection = output_rejection_argument(method.args.first().expect("length checked"))?;
        Ok(quote!(generated_runtime::reject_output(#inner, #rejection)))
    } else if unraw(&method.method) == "project" && method.args.len() == 3 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        project_parser_tokens(
            inner,
            &method.args[0],
            &method.args[1],
            &method.args[2],
            generation.type_env,
            true,
        )
    } else if unraw(&method.method) == "map_to" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let target = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "map_to() requires a grammar rule path",
        )?;
        if !generation.type_env.rules.contains_key(&target) {
            return Err(syn::Error::new_spanned(
                method.args.first().expect("length checked"),
                "map_to() names an unknown grammar rule",
            ));
        }
        if generation.type_env.is_struct_rule(&target) {
            Ok(quote!(generated_runtime::recovered_map_to_struct_parser(
                #target,
                #inner,
            )))
        } else {
            Ok(quote!(#inner.map(Into::into)))
        }
    } else if unraw(&method.method) == "ignore_then" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let parser = recovered_rust_parser_expr_tokens(
            method.args.first().expect("length checked"),
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        Ok(quote!(#inner.ignore_then(#parser)))
    } else if unraw(&method.method) == "wf_when" && method.args.len() == 1 {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let feature = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "wf_when() requires a feature path",
        )?;
        let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
        let free_modifier =
            recovered_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
        let recovered_module = generation.recovered_module;
        Ok(quote! {
            #inner
                .then(generated_runtime::feature_free_modifier_list_parser(
                    ::jbotci_dialect::DialectFeature::#feature,
                    generated_runtime::recovered_free_modifier_list_parser(#free_modifier),
                ))
                .map(|(value, free_modifiers)| #recovered_module::WithFreeModifiers {
                    value,
                    free_modifiers,
                })
        })
    } else if (unraw(&method.method) == "wf" || unraw(&method.method) == "prohibited_wf")
        && method.args.is_empty()
    {
        let inner = recovered_rust_parser_expr_tokens(
            &method.receiver,
            arguments,
            generation,
            free_modifier_parser,
            mode,
        )?;
        let free_modifier =
            recovered_free_modifier_argument_tokens(generation, free_modifier_parser, mode);
        let free_modifier_list = if unraw(&method.method) == "prohibited_wf" {
            quote!(generated_runtime::recovered_cll_prohibited_free_modifier_list_parser(
                #free_modifier
            ))
        } else {
            quote!(generated_runtime::recovered_free_modifier_list_parser(#free_modifier))
        };
        let recovered_module = generation.recovered_module;
        Ok(quote! {
            #inner
                .then(#free_modifier_list)
                .map(|(value, free_modifiers)| #recovered_module::WithFreeModifiers {
                    value,
                    free_modifiers,
                })
        })
    } else {
        Err(syn::Error::new_spanned(
            method,
            "unsupported parser method in recovered parser generation",
        ))
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_call_parser_expr_tokens(
    call: &ExprCall,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    let function = call_name(call).ok_or_else(|| {
        syn::Error::new_spanned(call, "recovered parser calls must use a named function")
    })?;
    if generation.type_env.rules.contains_key(&function) {
        return recovered_rule_call_parser_tokens(
            &function,
            call.args.iter(),
            arguments,
            generation,
            free_modifier_parser,
            mode,
            true,
        );
    }
    let recovered_module = generation.recovered_module;
    match (function.as_str(), call.args.len()) {
        ("cmavo", 1) => {
            let cmavo = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "cmavo() requires a cmavo path",
            )?;
            let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
            Ok(quote!(cmavo(Cmavo::#cmavo).map(#recovered_module::Recovered::valid)))
        }
        ("selmaho", 1) => {
            let selmaho = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "selmaho() requires a selma'o path",
            )?;
            let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
            Ok(quote!(selmaho(Selmaho::#selmaho).map(#recovered_module::Recovered::valid)))
        }
        ("word_category", 1) => {
            let category = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "word_category() requires a word category path",
            )?;
            let category = ident_from_name(&category, proc_macro2::Span::call_site())?;
            Ok(
                quote!(generated_runtime::word_category(SyntaxWordCategory::#category).map(#recovered_module::Recovered::valid)),
            )
        }
        ("quote_marker", 1) => {
            let cmavo = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "quote_marker() requires a cmavo path",
            )?;
            let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
            Ok(
                quote!(generated_runtime::quote_marker(Cmavo::#cmavo).map(#recovered_module::Recovered::valid)),
            )
        }
        ("word_not_cmavo", _) if !call.args.is_empty() => {
            let terminators = call
                .args
                .iter()
                .map(|argument| {
                    let cmavo = required_path_expr_last_segment(
                        argument,
                        "word_not_cmavo() requires cmavo paths",
                    )?;
                    let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
                    Ok(quote!(Cmavo::#cmavo))
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(
                quote!(generated_runtime::word_not_cmavo(&[#(#terminators),*]).map(#recovered_module::Recovered::valid)),
            )
        }
        ("feature", 2) => {
            let feature = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "feature() requires a feature path",
            )?;
            let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
            let inner = recovered_rust_parser_expr_tokens(
                call.args.iter().nth(1).expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(generated_runtime::feature_gate(
                ::jbotci_dialect::DialectFeature::#feature,
                #inner,
            )))
        }
        ("feature", 1) => {
            let feature = required_path_expr_last_segment(
                call.args.first().expect("length checked"),
                "feature() requires a feature path",
            )?;
            let feature = ident_from_name(&feature, proc_macro2::Span::call_site())?;
            Ok(quote!(generated_runtime::feature_gate(
                ::jbotci_dialect::DialectFeature::#feature,
                generated_runtime::empty(),
            )))
        }
        ("tanru_unit_relation_word", 0) => Ok(
            quote!(generated_runtime::tanru_unit_relation_word().map(#recovered_module::Recovered::valid)),
        ),
        ("text_leading_cmevla_word", 0) => Ok(
            quote!(generated_runtime::text_leading_cmevla_word().map(#recovered_module::Recovered::valid)),
        ),
        ("opt", 1) => {
            let inner = recovered_rust_parser_expr_tokens(
                call.args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(generated_runtime::strict_optional(#inner)))
        }
        ("boxed", 1) => {
            let inner = recovered_rust_parser_expr_tokens(
                call.args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#inner.map(Box::new)))
        }

        ("arc", 1) => {
            let inner = recovered_rust_parser_expr_tokens(
                call.args.first().expect("length checked"),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            Ok(quote!(#inner.map(std::sync::Arc::new)))
        }
        ("choice", 1) => {
            let alternatives = call
                .args
                .first()
                .map(choice_alternative_exprs)
                .map(|exprs| {
                    recovered_choice_alternative_parser_tokens(
                        exprs,
                        arguments,
                        generation,
                        free_modifier_parser,
                        mode,
                    )
                })
                .expect("length checked")?;
            strict_choice_chain(alternatives, call)
        }
        ("choice", _) => {
            let alternatives = recovered_choice_alternative_parser_tokens(
                call.args.iter().collect(),
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            strict_choice_chain(alternatives, call)
        }

        _ => Err(syn::Error::new_spanned(
            call,
            "unsupported parser call in recovered parser generation",
        )),
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_path_parser_expr_tokens(
    path: &ExprPath,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    if path.qself.is_none()
        && path.path.segments.len() == 1
        && let Some(segment) = path.path.segments.first()
    {
        let name = unraw(&segment.ident).to_string();
        if arguments.contains(&name) {
            return recovered_argument_parser_tokens(&name, arguments, generation, mode, true);
        }
        if generation.type_env.rules.contains_key(&name) {
            return recovered_rule_call_parser_tokens(
                &name,
                std::iter::empty(),
                arguments,
                generation,
                free_modifier_parser,
                mode,
                true,
            );
        }
    }
    Err(syn::Error::new_spanned(
        path,
        "unknown parser rule or argument in recovered parser generation",
    ))
}

#[requires(true)]
#[ensures(true)]
fn recovered_tuple_parser_expr_tokens(
    tuple: &ExprTuple,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    let parts = tuple
        .elems
        .iter()
        .map(|expr| {
            recovered_rust_parser_expr_tokens(
                expr,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    if parts.len() == 2 {
        let mut iter = parts.into_iter();
        let left = iter.next().expect("checked length 2");
        let right = iter.next().expect("checked length 2");
        return Ok(quote!(generated_runtime::recovered_pair_parser(#left, #right)));
    }
    strict_sequence_expr_chain(parts)
}

#[requires(true)]
#[ensures(true)]
fn recovered_rule_argument_expr_tokens(
    expr: &Expr,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    if let Expr::Path(path) = expr
        && path.qself.is_none()
        && path.path.segments.len() == 1
        && let Some(segment) = path.path.segments.first()
    {
        let name = unraw(&segment.ident).to_string();
        if arguments.contains(&name) {
            return recovered_argument_parser_tokens(&name, arguments, generation, mode, false);
        }
        if generation.type_env.rules.contains_key(&name) {
            return recovered_rule_call_parser_tokens(
                &name,
                std::iter::empty(),
                arguments,
                generation,
                free_modifier_parser,
                mode,
                false,
            );
        }
    }
    if let Expr::Call(call) = expr {
        let Some(function) = call_name(call) else {
            return recovered_rust_parser_expr_tokens(
                expr,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            );
        };
        if generation.type_env.rules.contains_key(&function) {
            return recovered_rule_call_parser_tokens(
                &function,
                call.args.iter(),
                arguments,
                generation,
                free_modifier_parser,
                mode,
                false,
            );
        }
    }
    recovered_rust_parser_expr_tokens(expr, arguments, generation, free_modifier_parser, mode)
}

#[requires(!function.is_empty())]
#[ensures(true)]
fn recovered_rule_call_parser_tokens<'a>(
    function: &str,
    argument_exprs: impl Iterator<Item = &'a Expr>,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
    wrap_generated_model_output: bool,
) -> Result<TokenStream2> {
    if !generation.type_env.rules.contains_key(function) {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            format!("unknown grammar rule `{function}` in recovered parser generation"),
        ));
    }
    let call_mode = if mode == RecoveredParserCallMode::External
        || !generation.rule_has_local_parser(function)
    {
        RecoveredParserCallMode::External
    } else {
        RecoveredParserCallMode::Local
    };
    let argument_exprs = argument_exprs.collect::<Vec<_>>();
    let parser_arguments = argument_exprs
        .iter()
        .map(|argument| {
            recovered_rule_argument_expr_tokens(
                argument,
                arguments,
                generation,
                free_modifier_parser,
                call_mode,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let strict_generation = generation.normal_strict_generation();
    let strict_free_modifier_parser = format_ident!("__generated_strict_free_modifier");
    let strict_parser_arguments = argument_exprs
        .iter()
        .map(|argument| {
            let parser = strict_rust_parser_expr_tokens(
                argument,
                arguments,
                &strict_generation,
                &strict_free_modifier_parser,
                StrictParserCallMode::Local,
            )?;
            let bindings = strict_argument_bindings(arguments)?;
            Ok(quote!({ #(#bindings)* (#parser).clone() }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(recovered_rule_call_tokens(
        function,
        parser_arguments,
        strict_parser_arguments,
        generation,
        free_modifier_parser,
        call_mode,
        wrap_generated_model_output,
    ))
}

#[requires(true)]
#[ensures(true)]
fn recovered_rule_call_by_argument_names(
    function: &Ident,
    argument_names: &[String],
    available_arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<TokenStream2> {
    let function_name = unraw(function).to_string();
    if !generation.type_env.rules.contains_key(&function_name) {
        return Err(syn::Error::new_spanned(
            function,
            "unknown grammar rule in recovered parser generation",
        ));
    }
    let call_mode = if mode == RecoveredParserCallMode::External
        || !generation.rule_has_local_parser(&function_name)
    {
        RecoveredParserCallMode::External
    } else {
        RecoveredParserCallMode::Local
    };
    let parser_arguments = argument_names
        .iter()
        .map(|argument| {
            recovered_argument_parser_tokens(
                argument,
                available_arguments,
                generation,
                call_mode,
                false,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let strict_parser_arguments = argument_names
        .iter()
        .map(|argument| {
            let strict_argument = format_ident!("__strict_{argument}");
            quote!(#strict_argument.clone())
        })
        .collect();
    Ok(recovered_rule_call_tokens(
        &function_name,
        parser_arguments,
        strict_parser_arguments,
        generation,
        free_modifier_parser,
        call_mode,
        true,
    ))
}

#[requires(!function.is_empty())]
#[ensures(true)]
fn recovered_rule_call_tokens(
    function: &str,
    parser_arguments: Vec<TokenStream2>,
    strict_parser_arguments: Vec<TokenStream2>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    call_mode: RecoveredParserCallMode,
    wrap_generated_model_output: bool,
) -> TokenStream2 {
    let parser_name = format_ident!("recovered_{}_parser", function);
    let parser_name = if call_mode == RecoveredParserCallMode::External {
        quote!(super::#parser_name)
    } else {
        quote!(#parser_name)
    };
    let free_modifier =
        recovered_free_modifier_argument_tokens(generation, free_modifier_parser, call_mode);
    let strict_free_modifier = quote!(__generated_strict_free_modifier.clone());
    let parser = quote!(#parser_name(
        #(#parser_arguments,)*
        #(#strict_parser_arguments,)*
        #free_modifier,
        #strict_free_modifier,
    ).map(generated_runtime::SharedSyntaxOutput::into_owned));
    if wrap_generated_model_output && generation.rule_is_generated_model(function) {
        let recovered_module = generation.recovered_module;
        quote!(#parser.map(#recovered_module::Recovered::valid))
    } else {
        parser
    }
}

#[requires(!argument.is_empty())]
#[ensures(true)]
fn recovered_argument_parser_tokens(
    argument: &str,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    mode: RecoveredParserCallMode,
    wrap_generated_model_output: bool,
) -> Result<TokenStream2> {
    if !arguments.contains(argument) {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            format!("parser argument `{argument}` is not available in this recovered parser"),
        ));
    }
    let ident = ident_from_name(argument, proc_macro2::Span::call_site())?;
    let parser = if mode == RecoveredParserCallMode::External
        && generation.recursive_has_local_parser(argument)
    {
        generation.external_recursive_parser(&ident)
    } else {
        quote!(#ident.clone())
    };
    if wrap_generated_model_output && generation.recursive_is_generated_model(argument) {
        let recovered_module = generation.recovered_module;
        Ok(quote!(#parser.map(#recovered_module::Recovered::valid)))
    } else {
        Ok(parser)
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_free_modifier_argument_tokens(
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> TokenStream2 {
    if mode == RecoveredParserCallMode::External {
        generation.external_free_modifier_parser()
    } else {
        quote!(#free_modifier_parser.clone())
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_choice_alternative_parser_tokens(
    exprs: Vec<&Expr>,
    arguments: &BTreeSet<String>,
    generation: &RecoveredParserGeneration<'_>,
    free_modifier_parser: &Ident,
    mode: RecoveredParserCallMode,
) -> Result<Vec<TokenStream2>> {
    let Some(first_expr) = exprs.first() else {
        return Ok(Vec::new());
    };
    let argument_types = argument_type_map(arguments, generation.type_env).ok_or_else(|| {
        syn::Error::new_spanned(
            *first_expr,
            "cannot infer parser argument types during recovered choice generation",
        )
    })?;
    let outputs = exprs
        .iter()
        .map(|expr| {
            rust_parser_output_type(expr, generation.type_env, &argument_types)
                .and_then(|ty| syn::parse2::<Type>(ty).ok())
                .map(|ty| {
                    recovered_field_type_tokens(
                        &ty,
                        generation.model_outputs,
                        generation.recovered_module,
                    )
                })
                .ok_or_else(|| {
                    syn::Error::new_spanned(
                        *expr,
                        "cannot infer choice alternative output type during recovered parser generation",
                    )
                })
        })
        .collect::<Result<Vec<_>>>()?;
    let target_output = common_choice_output_type(&outputs).ok_or_else(|| {
        syn::Error::new_spanned(
            *first_expr,
            "choice alternatives have incompatible output types during recovered parser generation",
        )
    })?;
    exprs
        .iter()
        .zip(outputs.iter())
        .map(|(expr, output)| {
            let parser = recovered_rust_parser_expr_tokens(
                expr,
                arguments,
                generation,
                free_modifier_parser,
                mode,
            )?;
            coerce_choice_parser_output(parser, output, &target_output).ok_or_else(|| {
                syn::Error::new_spanned(
                    *expr,
                    "choice alternative output cannot be coerced to the common recovered output type",
                )
            })
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn parser_output_type(
    expr: &ParserExpr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    match expr {
        ParserExpr::Rust(expr) => rust_parser_output_type(expr, type_env, arguments),
        ParserExpr::Vector(expr) => vector_parser_output_type(expr, type_env, arguments),
        ParserExpr::Chain(expr) => chain_parser_output_type(expr, type_env, arguments),
        ParserExpr::Postfix {
            receiver,
            method,
            args,
        } => postfix_parser_output_type(receiver, method, args, type_env, arguments),
    }
}

#[requires(true)]
#[ensures(true)]
fn chain_parser_output_type(
    expr: &ChainExpr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    let first = parser_output_type(&expr.first, type_env, arguments)?;
    let link = parser_output_type(&expr.links, type_env, arguments)?;
    let element = type_env.generated_struct_field_type(&link, &expr.element)?;
    // The link is already constructed, so its field has its stored type while
    // the first parser still returns its declared result. Compare the same
    // containment shape without changing the chain parser's output contract.
    let first_type = syn::parse2::<Type>(first.clone()).ok()?;
    let stored_first = Containment::new(&first_type, &type_env.model_nodes).stored_type();
    if !type_token_streams_match(&quote!(#stored_first), &element) {
        return None;
    }
    let links = match expr.links_kind {
        ChainLinksKind::ZeroOrMore => quote!(Vec<#link>),
        ChainLinksKind::OneOrMore => quote!(vec1::Vec1<#link>),
    };
    Some(quote!(::jbotci_tree::Chain<#first, #links>))
}

#[requires(true)]
#[ensures(true)]
fn postfix_parser_output_type(
    receiver: &ParserExpr,
    method: &Ident,
    args: &[Expr],
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    match (unraw(method).to_string().as_str(), args.len()) {
        ("project", 3) => {
            let target = required_path_expr_last_segment(&args[2], "project target").ok()?;
            type_env.rules.get(&target).map(|ty| quote!(#ty))
        }
        ("elidable_terminator" | "preceded_by", 1) => {
            parser_output_type(receiver, type_env, arguments)
        }
        ("recursive_output", 1) => {
            let target = required_path_expr_last_segment(&args[0], "recursive parser").ok()?;
            type_env.recursive.get(&target).map(|ty| quote!(#ty))
        }
        ("lookahead", 0) => parser_output_type(receiver, type_env, arguments),
        ("reject_output", 1) => parser_output_type(receiver, type_env, arguments),
        ("map_to", 1) => {
            let target = required_path_expr_last_segment(&args[0], "map_to target").ok()?;
            type_env.rules.get(&target).map(|ty| quote!(#ty))
        }
        ("not" | "ignored", 0) => Some(quote!(())),
        ("ignore_then", 1) => {
            rust_parser_output_type(args.first().expect("length checked"), type_env, arguments)
        }
        ("wf" | "prohibited_wf", 0) | ("wf_when", 1) => {
            let inner = parser_output_type(receiver, type_env, arguments)?;
            Some(quote!(WithFreeModifiers<#inner, FreeModifierSyntax>))
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn vector_parser_output_type(
    expr: &VectorExpr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    let element = vector_element_type(expr, type_env, arguments)?;
    if vector_min_cardinality(expr, type_env, arguments)? > 0 {
        Some(quote!(vec1::Vec1<#element>))
    } else {
        Some(quote!(Vec<#element>))
    }
}

#[requires(true)]
#[ensures(true)]
fn vector_output_is_vec1(
    expr: &VectorExpr,
    type_env: &GrammarTypeEnv,
    argument_names: &BTreeSet<String>,
) -> Option<bool> {
    let arguments = argument_type_map(argument_names, type_env)?;
    Some(vector_min_cardinality(expr, type_env, &arguments)? > 0)
}

#[requires(true)]
#[ensures(true)]
fn argument_type_map(
    argument_names: &BTreeSet<String>,
    type_env: &GrammarTypeEnv,
) -> Option<BTreeMap<String, Type>> {
    argument_names
        .iter()
        .map(|name| Some((name.clone(), type_env.recursive.get(name)?.clone())))
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn vector_element_type(
    expr: &VectorExpr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    let mut element: Option<TokenStream2> = None;
    for item in &expr.items {
        let item_element = match item {
            VectorItem::One(expr) => Some(parser_output_type(expr, type_env, arguments)?),
            VectorItem::Spread(expr) => {
                let output = parser_output_type(expr, type_env, arguments)?;
                vector_collection_element_type(&output)
            }
            VectorItem::ZeroOrMoreSpread(expr) | VectorItem::OneOrMoreSpread(expr) => {
                let output = parser_output_type(expr, type_env, arguments)?;
                vector_collection_element_type(&output)
            }
            VectorItem::ZeroOrMore(expr) | VectorItem::OneOrMore(expr) => {
                Some(parser_output_type(expr, type_env, arguments)?)
            }
            VectorItem::Assert { .. } => None,
        };
        let Some(item_element) = item_element else {
            continue;
        };
        if let Some(element) = &element {
            if !type_token_streams_match(element, &item_element) {
                return None;
            }
        } else {
            element = Some(item_element);
        }
    }
    element
}

#[requires(true)]
#[ensures(true)]
fn vector_min_cardinality(
    expr: &VectorExpr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<usize> {
    let mut min = 0usize;
    for item in &expr.items {
        match item {
            VectorItem::One(_) | VectorItem::OneOrMore(_) => min += 1,
            VectorItem::OneOrMoreSpread(expr) => {
                let output = parser_output_type(expr, type_env, arguments)?;
                if vector_collection_is_vec1(&output)? {
                    min += 1;
                }
            }
            VectorItem::Spread(expr) => {
                let output = parser_output_type(expr, type_env, arguments)?;
                if vector_collection_is_vec1(&output)? {
                    min += 1;
                }
            }
            VectorItem::ZeroOrMore(_)
            | VectorItem::ZeroOrMoreSpread(_)
            | VectorItem::Assert { .. } => {}
        }
    }
    Some(min)
}

#[requires(true)]
#[ensures(true)]
fn vector_collection_element_type(output: &TokenStream2) -> Option<TokenStream2> {
    let ty = syn::parse2::<Type>(output.clone()).ok()?;
    vector_collection_type_parts(&ty).map(|(_, element)| quote!(#element))
}

#[requires(true)]
#[ensures(true)]
fn vector_collection_is_vec1(output: &TokenStream2) -> Option<bool> {
    let ty = syn::parse2::<Type>(output.clone()).ok()?;
    vector_collection_type_parts(&ty).map(|(is_vec1, _)| is_vec1)
}

#[requires(true)]
#[ensures(true)]
fn vector_collection_type_parts(ty: &Type) -> Option<(bool, &Type)> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    let is_vec1 = if unraw(&segment.ident) == "Vec1" {
        true
    } else if unraw(&segment.ident) == "Vec" {
        false
    } else {
        return None;
    };
    let PathArguments::AngleBracketed(args) = &segment.arguments else {
        return None;
    };
    let element = args.args.iter().find_map(|arg| match arg {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })?;
    Some((is_vec1, element))
}

#[requires(true)]
#[ensures(true)]
fn rust_parser_output_type(
    expr: &Expr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    match expr {
        Expr::Call(call) => call_rust_parser_output_type(call, type_env, arguments),
        Expr::MethodCall(method) => method_rust_parser_output_type(method, type_env, arguments),
        Expr::Path(path) => path_rust_parser_output_type(path, type_env, arguments),
        Expr::Tuple(tuple) => tuple_rust_parser_output_type(tuple, type_env, arguments),
        Expr::Array(array) => {
            vector_parser_output_type(&array_vector_expr(array)?, type_env, arguments)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn method_rust_parser_output_type(
    method: &ExprMethodCall,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    if unraw(&method.method) == "warn_if" && method.args.len() == 1 {
        Some(quote!(()))
    } else if unraw(&method.method) == "warn"
        || unraw(&method.method) == "elidable_terminator"
        || unraw(&method.method) == "not_next_selmaho"
        || unraw(&method.method) == "followed_by"
        || unraw(&method.method) == "lookahead"
        || unraw(&method.method) == "reject_output"
    {
        rust_parser_output_type(&method.receiver, type_env, arguments)
    } else if unraw(&method.method) == "project" && method.args.len() == 3 {
        let target =
            required_path_expr_last_segment(&method.args[2], "project() requires a target rule")
                .ok()?;
        type_env.rules.get(&target).map(|ty| quote!(#ty))
    } else if unraw(&method.method) == "map_to" && method.args.len() == 1 {
        let target = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "map_to target",
        )
        .ok()?;
        type_env.rules.get(&target).map(|ty| quote!(#ty))
    } else if unraw(&method.method) == "recursive_output" && method.args.len() == 1 {
        let target = required_path_expr_last_segment(
            method.args.first().expect("length checked"),
            "recursive_output target",
        )
        .ok()?;
        type_env.recursive.get(&target).map(|ty| quote!(#ty))
    } else if unraw(&method.method) == "not" || unraw(&method.method) == "ignored" {
        Some(quote!(()))
    } else if unraw(&method.method) == "ignore_then" && method.args.len() == 1 {
        rust_parser_output_type(
            method.args.first().expect("length checked"),
            type_env,
            arguments,
        )
    } else if ((unraw(&method.method) == "wf" || unraw(&method.method) == "prohibited_wf")
        && method.args.is_empty())
        || (unraw(&method.method) == "wf_when" && method.args.len() == 1)
    {
        let inner = rust_parser_output_type(&method.receiver, type_env, arguments)?;
        Some(quote!(WithFreeModifiers<#inner, FreeModifierSyntax>))
    } else {
        None
    }
}

#[requires(true)]
#[ensures(true)]
fn call_rust_parser_output_type(
    call: &ExprCall,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    let function = call_name(call)?;
    if let Some(ty) = type_env.rules.get(&function) {
        return Some(quote!(#ty));
    }
    match (function.as_str(), call.args.len()) {
        ("cmavo" | "selmaho" | "word_category" | "quote_marker", 1)
        | ("tanru_unit_relation_word" | "text_leading_cmevla_word", 0) => Some(quote!(Token)),
        ("word_not_cmavo", _) if !call.args.is_empty() => Some(quote!(Token)),
        ("feature", 1) => Some(quote!(())),
        ("opt", 1) => {
            let inner = rust_parser_output_type(
                call.args.first().expect("length checked"),
                type_env,
                arguments,
            )?;
            Some(quote!(Option<#inner>))
        }
        ("boxed", 1) => {
            let inner = rust_parser_output_type(
                call.args.first().expect("length checked"),
                type_env,
                arguments,
            )?;
            Some(quote!(Box<#inner>))
        }

        ("arc", 1) => {
            let inner = rust_parser_output_type(
                call.args.first().expect("length checked"),
                type_env,
                arguments,
            )?;
            Some(quote!(std::sync::Arc<#inner>))
        }
        ("feature", 2) => rust_parser_output_type(
            call.args.iter().nth(1).expect("length checked"),
            type_env,
            arguments,
        ),
        ("choice", 1) => choice_output_type(
            call.args.first().expect("length checked"),
            type_env,
            arguments,
        ),
        ("choice", _) => choice_outputs_same(call.args.iter(), type_env, arguments),

        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn choice_output_type(
    expr: &Expr,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    if let Expr::Tuple(ExprTuple { elems, .. }) = expr {
        choice_outputs_same(elems.iter(), type_env, arguments)
    } else {
        rust_parser_output_type(expr, type_env, arguments)
    }
}

#[requires(true)]
#[ensures(true)]
fn choice_outputs_same<'a>(
    exprs: impl Iterator<Item = &'a Expr>,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    let outputs = exprs
        .map(|expr| rust_parser_output_type(expr, type_env, arguments))
        .collect::<Option<Vec<_>>>()?;
    common_choice_output_type(&outputs)
}

#[requires(true)]
#[ensures(true)]
fn common_choice_output_type(outputs: &[TokenStream2]) -> Option<TokenStream2> {
    let first = outputs.first()?;
    if outputs
        .iter()
        .all(|output| type_token_streams_match(output, first))
    {
        return Some(first.clone());
    }

    let mut element: Option<TokenStream2> = None;
    let mut saw_vec = false;
    for output in outputs {
        let item_element = vector_collection_element_type(output)?;
        if let Some(element) = &element {
            if !type_token_streams_match(element, &item_element) {
                return None;
            }
        } else {
            element = Some(item_element);
        }
        if !vector_collection_is_vec1(output)? {
            saw_vec = true;
        }
    }

    let element = element?;
    if saw_vec {
        Some(quote!(Vec<#element>))
    } else {
        Some(quote!(vec1::Vec1<#element>))
    }
}

#[requires(true)]
#[ensures(true)]
fn coerce_choice_parser_output(
    parser: TokenStream2,
    source: &TokenStream2,
    target: &TokenStream2,
) -> Option<TokenStream2> {
    if type_token_streams_match(source, target) {
        return Some(parser);
    }

    let source_element = vector_collection_element_type(source)?;
    let target_element = vector_collection_element_type(target)?;
    if type_token_streams_match(&source_element, &target_element)
        && vector_collection_is_vec1(source)?
        && !vector_collection_is_vec1(target)?
    {
        return Some(quote! {
            #parser.map(|__items| __items.into_iter().collect::<Vec<_>>())
        });
    }

    None
}

#[requires(true)]
#[ensures(true)]
fn sequence_output_type<'a>(
    exprs: impl Iterator<Item = &'a Expr>,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    let mut outputs = exprs
        .map(|expr| rust_parser_output_type(expr, type_env, arguments))
        .collect::<Option<Vec<_>>>()?;
    if outputs.is_empty() {
        return Some(quote!(()));
    }
    let mut output = outputs.remove(0);
    for next in outputs {
        output = quote!((#output, #next));
    }
    Some(output)
}

#[requires(true)]
#[ensures(true)]
fn tuple_rust_parser_output_type(
    tuple: &ExprTuple,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    sequence_output_type(tuple.elems.iter(), type_env, arguments)
}

#[requires(true)]
#[ensures(true)]
fn path_rust_parser_output_type(
    path: &ExprPath,
    type_env: &GrammarTypeEnv,
    arguments: &BTreeMap<String, Type>,
) -> Option<TokenStream2> {
    if path.qself.is_none()
        && path.path.segments.len() == 1
        && let Some(segment) = path.path.segments.first()
    {
        let name = unraw(&segment.ident).to_string();
        if let Some(ty) = arguments.get(&name).or_else(|| type_env.rules.get(&name)) {
            return Some(quote!(#ty));
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn simple_type_ident(output: &Type) -> Option<&Ident> {
    let Type::Path(path) = output else {
        return None;
    };
    if path.qself.is_some() || path.path.segments.len() != 1 {
        return None;
    }
    let segment = path.path.segments.first()?;
    if !matches!(segment.arguments, PathArguments::None) {
        return None;
    }
    Some(&segment.ident)
}

#[requires(true)]
#[ensures(true)]
fn parser_type_tokens(
    output: &Type,
    generate_model: bool,
    model_outputs: &Option<BTreeSet<String>>,
) -> TokenStream2 {
    if output_is_generated_model(generate_model, model_outputs, output)
        && let Some(output_ident) = simple_type_ident(output)
    {
        quote!(self::#output_ident)
    } else {
        quote!(#output)
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_rule_function_output_tokens(
    output: &Type,
    recovered_module: &TokenStream2,
) -> TokenStream2 {
    if let Some(output_ident) = simple_type_ident(output) {
        quote!(#recovered_module::#output_ident)
    } else {
        recovered_parser_value_type_tokens(output, &None, recovered_module)
    }
}

#[requires(true)]
#[ensures(true)]
fn recovered_parser_value_type_tokens(
    output: &Type,
    model_outputs: &Option<BTreeSet<String>>,
    recovered_module: &TokenStream2,
) -> TokenStream2 {
    if output_is_generated_model(true, model_outputs, output)
        && let Some(output_ident) = simple_type_ident(output)
    {
        return quote!(#recovered_module::#output_ident);
    }
    recovered_field_type_tokens(output, model_outputs, recovered_module)
}

#[requires(true)]
#[ensures(true)]
fn recovered_field_type_tokens(
    ty: &Type,
    model_outputs: &Option<BTreeSet<String>>,
    recovered_module: &TokenStream2,
) -> TokenStream2 {
    match ty {
        Type::Path(path) if path.qself.is_none() => {
            let Some(segment) = path.path.segments.last() else {
                return quote!(#recovered_module::Recovered<#ty>);
            };
            if is_wrapper_ident(&segment.ident) {
                return recovered_wrapper_type_tokens(
                    &segment.ident,
                    &segment.arguments,
                    model_outputs,
                    recovered_module,
                );
            }
            if output_is_generated_model(true, model_outputs, ty)
                && let Some(output_ident) = simple_type_ident(ty)
            {
                return quote!(#recovered_module::Recovered<#recovered_module::#output_ident>);
            }
            quote!(#recovered_module::Recovered<#ty>)
        }
        Type::Tuple(tuple) => {
            let elems = tuple
                .elems
                .iter()
                .map(|elem| recovered_field_type_tokens(elem, model_outputs, recovered_module));
            quote!((#(#elems,)*))
        }
        Type::Array(array) => {
            let elem = recovered_field_type_tokens(&array.elem, model_outputs, recovered_module);
            let len = &array.len;
            quote!([#elem; #len])
        }
        _ => quote!(#recovered_module::Recovered<#ty>),
    }
}

#[requires(true)]
#[ensures(true)]
fn is_wrapper_ident(ident: &Ident) -> ::core::primitive::bool {
    matches!(
        unraw(ident).to_string().as_str(),
        "Arc"
            | "Box"
            | "Chain"
            | "Option"
            | "SmallVec"
            | "SmallVec1"
            | "Vec"
            | "Vec1"
            | "WithFreeModifiers"
    )
}

#[requires(true)]
#[ensures(true)]
fn first_type_argument(arguments: &PathArguments) -> Option<&Type> {
    nth_type_argument(arguments, 0)
}

#[requires(true)]
#[ensures(true)]
fn nth_type_argument(arguments: &PathArguments, index: usize) -> Option<&Type> {
    let PathArguments::AngleBracketed(arguments) = arguments else {
        return None;
    };
    arguments
        .args
        .iter()
        .filter_map(|argument| match argument {
            GenericArgument::Type(ty) => Some(ty),
            _ => None,
        })
        .nth(index)
}

#[requires(true)]
#[ensures(true)]
fn recovered_wrapper_type_tokens(
    wrapper: &Ident,
    arguments: &PathArguments,
    model_outputs: &Option<BTreeSet<String>>,
    recovered_module: &TokenStream2,
) -> TokenStream2 {
    let Some(inner) = first_type_argument(arguments) else {
        return quote!(#wrapper);
    };
    let wrapper_name = unraw(wrapper).to_string();
    match wrapper_name.as_str() {
        "Box" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            quote!(Box<#inner>)
        }
        "Arc" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            quote!(std::sync::Arc<#inner>)
        }
        "Option" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            quote!(Option<#inner>)
        }
        "Vec" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            quote!(Vec<#inner>)
        }
        "Vec1" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            quote!(vec1::Vec1<#inner>)
        }
        "SmallVec" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            quote!(smallvec::SmallVec<#inner>)
        }
        "SmallVec1" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            quote!(vec1::smallvec_v1::SmallVec1<#inner>)
        }
        "WithFreeModifiers" => {
            let inner = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            let modifier = nth_type_argument(arguments, 1)
                .map(|modifier| {
                    recovered_field_type_tokens(modifier, model_outputs, recovered_module)
                })
                .unwrap_or_else(
                    || quote!(#recovered_module::Recovered<#recovered_module::FreeModifierSyntax>),
                );
            quote!(#recovered_module::WithFreeModifiers<#inner, #modifier>)
        }
        "Chain" => {
            let links = nth_type_argument(arguments, 1).unwrap_or(inner);
            let first = recovered_field_type_tokens(inner, model_outputs, recovered_module);
            let links = recovered_field_type_tokens(links, model_outputs, recovered_module);
            quote!(::jbotci_tree::Chain<#first, #links>)
        }
        _ => quote!(#recovered_module::Recovered<#wrapper>),
    }
}

#[requires(true)]
#[ensures(true)]
fn output_is_generated_model(
    generate_model: bool,
    model_outputs: &Option<BTreeSet<String>>,
    output: &Type,
) -> ::core::primitive::bool {
    if !generate_model {
        return false;
    }
    type_mentions_generated_model(output, model_outputs)
}

#[requires(true)]
#[ensures(true)]
fn type_mentions_generated_model(
    ty: &Type,
    model_outputs: &Option<BTreeSet<String>>,
) -> ::core::primitive::bool {
    match ty {
        Type::Path(path) => {
            if path.qself.is_none()
                && path.path.segments.len() == 1
                && model_outputs.as_ref().is_none_or(|outputs| {
                    outputs.contains(&unraw(&path.path.segments[0].ident).to_string())
                })
            {
                return true;
            }
            path.path.segments.iter().any(|segment| {
                let PathArguments::AngleBracketed(args) = &segment.arguments else {
                    return false;
                };
                args.args.iter().any(|argument| match argument {
                    GenericArgument::Type(ty) => type_mentions_generated_model(ty, model_outputs),
                    GenericArgument::AssocType(assoc) => {
                        type_mentions_generated_model(&assoc.ty, model_outputs)
                    }
                    _ => false,
                })
            })
        }
        Type::Tuple(tuple) => tuple
            .elems
            .iter()
            .any(|ty| type_mentions_generated_model(ty, model_outputs)),
        Type::Paren(paren) => type_mentions_generated_model(&paren.elem, model_outputs),
        Type::Group(group) => type_mentions_generated_model(&group.elem, model_outputs),
        Type::Reference(reference) => type_mentions_generated_model(&reference.elem, model_outputs),
        _ => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_path_type(output: &Type) -> ::core::primitive::bool {
    matches!(output, Type::Path(_))
}

#[requires(true)]
#[ensures(true)]
fn is_unit_type(output: &Type) -> ::core::primitive::bool {
    matches!(output, Type::Tuple(tuple) if tuple.elems.is_empty())
}

#[requires(true)]
#[ensures(true)]
fn parse_terminal_rule(input: ParseStream<'_>) -> Result<TerminalRule> {
    let attrs = input.call(Attribute::parse_outer)?;
    input.parse::<kw::terminal>()?;
    let context: LitStr = input.parse()?;
    let name: Ident = input.parse()?;
    let arguments = parse_optional_arguments(input)?;
    input.parse::<Token![=]>()?;
    let parser = input.parse()?;
    input.parse::<Token![=>]>()?;
    input.parse::<Token![enum]>()?;
    let content;
    braced!(content in input);
    let mut branches = Vec::new();
    let mut products = Vec::new();
    while !content.is_empty() {
        let attrs = content.call(Attribute::parse_outer)?;
        let branch_name: Ident = content.parse()?;
        let field_override = if content.peek(Token![as]) {
            content.parse::<Token![as]>()?;
            Some(content.parse()?)
        } else {
            None
        };
        content.parse::<Token![->]>()?;
        content.parse::<Token![struct]>()?;
        let fields;
        braced!(fields in content);
        products.push(Rule::Struct(NodeRule {
            attrs: attrs.clone(),
            output: syntax_type_for_rule(&branch_name),
            name: branch_name.clone(),
            arguments: arguments.clone(),
            context: Some(context.clone()),
            fields: parse_explicit_struct_fields(&fields)?,
        }));
        branches.push(EnumBranch {
            attrs,
            conditions: Vec::new(),
            name: branch_name,
            field_override,
            origin: EnumBranchOrigin::Own,
        });
        if content.peek(Token![,]) {
            content.parse::<Token![,]>()?;
        } else if !content.is_empty() {
            return Err(content.error("expected `,` between terminal model products"));
        }
    }
    if branches.is_empty() {
        return Err(content.error("a terminal model needs at least one product"));
    }
    let mut models = Vec::with_capacity(products.len() + 1);
    models.push(Rule::Enum(EnumRule::from_data(data!(EnumRule {
        attrs,
        name: name.clone(),
        arguments: arguments.clone(),
        output: syntax_type_for_rule(&name),
        context: context.clone(),
        branches,
    }))));
    models.extend(products);
    Ok(new!(TerminalRule {
        parser: AliasRule {
            name,
            arguments,
            context: Some(context),
            parser,
        },
        models,
    }))
}

#[requires(true)]
#[ensures(true)]
fn parse_explicit_rule(input: ParseStream<'_>) -> Result<ParsedRule> {
    let fork = input.fork();
    fork.call(Attribute::parse_outer)?;
    if fork.peek(kw::terminal) {
        return Ok(new!(ParsedRule::Resolved(Rule::Terminal(
            parse_terminal_rule(input)?
        ))));
    }
    let attrs = input.call(Attribute::parse_outer)?;
    input.parse::<kw::rule>()?;
    let context: LitStr = input.parse()?;
    let name: Ident = input.parse()?;
    let arguments = parse_optional_arguments(input)?;
    input.parse::<Token![->]>()?;
    if input.peek(Token![struct]) {
        input.parse::<Token![struct]>()?;
        let content;
        braced!(content in input);
        let fields = parse_explicit_struct_fields(&content)?;
        Ok(new!(ParsedRule::Resolved(Rule::Struct(NodeRule {
            attrs,
            output: syntax_type_for_rule(&name),
            name,
            arguments,
            context: Some(context),
            fields,
        }))))
    } else if input.peek(Token![enum]) {
        input.parse::<Token![enum]>()?;
        let content;
        braced!(content in input);
        let mut items = Vec::new();
        while !content.is_empty() {
            let attrs = content.call(Attribute::parse_outer)?;
            let mut conditions = Vec::new();
            while content.peek(kw::when) {
                conditions.push(content.parse()?);
            }
            // `splice` is a keyword only when a rule name follows it, so a branch that names a
            // rule called `splice` keeps its meaning.
            if content.peek(kw::splice) && content.peek2(Ident) {
                items.push(EnumItem::Splice(parse_enum_splice(
                    &content, attrs, conditions,
                )?));
                if content.peek(Token![,]) {
                    content.parse::<Token![,]>()?;
                } else if content.peek(Token![;]) {
                    content.parse::<Token![;]>()?;
                } else if !content.is_empty() {
                    return Err(content.error("expected `,` or `;` between enum branches"));
                }
                continue;
            }
            let name: Ident = content.parse()?;
            let field_override = if content.peek(Token![as]) {
                content.parse::<Token![as]>()?;
                Some(content.parse()?)
            } else {
                None
            };
            items.push(EnumItem::Branch(EnumBranch {
                attrs,
                conditions,
                name,
                field_override,
                origin: EnumBranchOrigin::Own,
            }));
            if content.peek(Token![,]) {
                content.parse::<Token![,]>()?;
            } else if content.peek(Token![;]) {
                content.parse::<Token![;]>()?;
            } else if !content.is_empty() {
                return Err(content.error("expected `,` or `;` between enum branches"));
            }
        }
        if items.is_empty() {
            return Err(content.error("enum rules need at least one branch"));
        }
        Ok(new!(ParsedRule::Enum(EnumRuleDecl::from_data(data!(
            EnumRuleDecl {
                attrs,
                output: syntax_type_for_rule(&name),
                name,
                arguments,
                context,
                items,
            }
        )))))
    } else {
        Err(input.error("expected `struct` or `enum` after `->`"))
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_explicit_struct_fields(input: ParseStream<'_>) -> Result<Vec<FieldItem>> {
    let mut fields = Vec::new();
    while !input.is_empty() {
        fields.push(parse_explicit_struct_field(input)?);
    }
    Ok(fields)
}

#[requires(true)]
#[ensures(true)]
fn parse_explicit_struct_field(input: ParseStream<'_>) -> Result<FieldItem> {
    let attrs = input.call(Attribute::parse_outer)?;
    let mut conditions = Vec::new();
    while input.peek(kw::when) {
        conditions.push(input.parse()?);
    }

    if input.peek(kw::field) {
        input.parse::<kw::field>()?;
        let name = input.parse()?;
        let ty = if input.peek(Token![:]) {
            input.parse::<Token![:]>()?;
            Some(input.parse()?)
        } else {
            None
        };
        let kind = if input.peek(Token![<]) {
            input.parse::<Token![<]>()?;
            input.parse::<Token![-]>()?;
            FieldKind::Field
        } else if input.peek(Token![=]) {
            input.parse::<Token![=]>()?;
            FieldKind::Computed
        } else {
            return Err(input.error("expected `<-` for a parser field or `=` for a computed field"));
        };
        let parser = if matches!(kind, FieldKind::Field) {
            input.parse()?
        } else {
            input.parse::<Expr>()?.into()
        };
        input.parse::<Token![;]>()?;
        Ok(FieldItem::from_data(data!(FieldItem {
            attrs,
            conditions,
            kind,
            name: Some(name),
            ty,
            parser,
        })))
    } else if input.peek(Token![let]) {
        input.parse::<Token![let]>()?;
        let name = input.parse()?;
        let ty = if input.peek(Token![:]) {
            input.parse::<Token![:]>()?;
            Some(input.parse()?)
        } else {
            None
        };
        input.parse::<Token![=]>()?;
        let parser = input.parse::<Expr>()?.into();
        input.parse::<Token![;]>()?;
        Ok(FieldItem::from_data(data!(FieldItem {
            attrs,
            conditions,
            kind: FieldKind::TempLet,
            name: Some(name),
            ty,
            parser,
        })))
    } else if input.peek(kw::warn_if) {
        input.parse::<kw::warn_if>()?;
        let parser: ParserExpr = input.parse()?;
        input.parse::<Token![=>]>()?;
        let construct: Expr = input.parse()?;
        input.parse::<Token![;]>()?;
        let gates = conditions.iter().map(|condition| {
            let feature = &condition.feature;
            let negated = condition.negated;
            quote!(::jbotci_dialect::DialectFeatureCondition {
                feature: ::jbotci_dialect::DialectFeature::#feature,
                negated: #negated,
            })
        });
        let gates: Expr = syn::parse2(quote!(&[#(#gates),*]))?;
        Ok(FieldItem::from_data(data!(FieldItem {
            attrs,
            conditions,
            kind: FieldKind::Require,
            name: None,
            ty: None,
            parser: parser.postfix(parse_quote!(warn_if), vec![construct, gates]),
        })))
    } else if input.peek(kw::assert) {
        input.parse::<kw::assert>()?;
        let negated = input.peek(Token![!]);
        if negated {
            input.parse::<Token![!]>()?;
        }
        let parser: ParserExpr = input.parse()?;
        input.parse::<Token![;]>()?;
        let parser = if negated {
            parser.postfix(parse_quote!(not), Vec::new())
        } else {
            parser
                .postfix(parse_quote!(lookahead), Vec::new())
                .postfix(parse_quote!(ignored), Vec::new())
        };
        Ok(FieldItem::from_data(data!(FieldItem {
            attrs,
            conditions,
            kind: FieldKind::Require,
            name: None,
            ty: None,
            parser,
        })))
    } else {
        Err(input.error("expected `field`, `let`, `assert`, or `warn_if`"))
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_optional_arguments(input: ParseStream<'_>) -> Result<Vec<Ident>> {
    if !input.peek(syn::token::Paren) {
        return Ok(Vec::new());
    }
    let content;
    parenthesized!(content in input);
    Ok(Punctuated::<Ident, Token![,]>::parse_terminated(&content)?
        .into_iter()
        .collect())
}

#[invariant(matches!(kind, FieldKind::Require) == name.is_none(), "only parser-only field items are nameless")]
#[invariant(!matches!(kind, FieldKind::Require) || ty.is_none(), "parser-only field items do not have output types")]
struct FieldItem {
    attrs: Vec<Attribute>,
    conditions: Vec<Condition>,
    kind: FieldKind,
    name: Option<Ident>,
    ty: Option<Type>,
    parser: ParserExpr,
}

impl FieldItem {
    #[requires(true)]
    #[ensures(true)]
    fn expand(
        &self,
        arguments: &BTreeSet<String>,
        type_env: &GrammarTypeEnv,
    ) -> Result<TokenStream2> {
        let kind = self.kind.as_str();
        let name = self
            .name
            .as_ref()
            .map_or_else(String::new, |ident| unraw(ident).to_string());
        let parser = self.parser.compact_tokens();
        let recovery = classify_parser_expr(&self.parser, arguments, type_env)?.expand()?;
        let recovery_boundary = self.recovery_boundary()?;
        let conditions = self.conditions.iter().map(Condition::expand);
        Ok(quote! {
            SyntaxGrammarField {
                kind: #kind,
                name: #name,
                parser: #parser,
                recovery: #recovery,
                recovery_boundary: #recovery_boundary,
                conditions: &[#(#conditions),*],
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn generated_model_field(
        &self,
        type_env: &GrammarTypeEnv,
        argument_types: &BTreeMap<String, Type>,
    ) -> Result<GeneratedFieldModel> {
        let field = self.parser_result_field(type_env, argument_types)?;
        let ty = self.containment(&field.ty, type_env)?.stored_type();
        Ok(field.with_data(data! { ty: ty }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn containment(&self, ty: &Type, type_env: &GrammarTypeEnv) -> Result<Containment> {
        Ok(Containment::new(ty, &type_env.model_nodes))
    }

    #[requires(true)]
    #[ensures(true)]
    fn parser_result_field(
        &self,
        type_env: &GrammarTypeEnv,
        argument_types: &BTreeMap<String, Type>,
    ) -> Result<GeneratedFieldModel> {
        if !self.conditions.is_empty() {
            return Err(syn::Error::new_spanned(
                self.name
                    .as_ref()
                    .map_or_else(|| self.parser.to_token_stream(), Ident::to_token_stream),
                "conditional generated model fields need explicit model support before they can be emitted",
            ));
        }
        let name = self.name.clone().ok_or_else(|| {
            syn::Error::new_spanned(self.parser.to_token_stream(), "model fields need a name")
        })?;
        self.recovery_boundary()?;
        let ty = match (&self.ty, &self.kind) {
            (Some(ty), _) => ty.clone(),
            (None, FieldKind::Field) => {
                let tokens = parser_output_type(&self.parser, type_env, argument_types).ok_or_else(|| {
                    syn::Error::new_spanned(
                        self.parser.to_token_stream(),
                        "cannot infer generated model field type from parser expression; add an explicit `: Type` annotation",
                    )
                })?;
                syn::parse2(tokens).map_err(|error| {
                    syn::Error::new_spanned(
                        self.name.as_ref().unwrap_or(&name),
                        format!("cannot normalize inferred generated model field type: {error}"),
                    )
                })?
            }
            (None, FieldKind::Computed) => {
                return Err(syn::Error::new_spanned(
                    self.parser.to_token_stream(),
                    "computed generated model fields require an explicit `: Type` annotation",
                ));
            }
            (None, FieldKind::TempLet | FieldKind::Require) => {
                unreachable!("parser-only fields are filtered before model field generation")
            }
        };
        Ok(new!(GeneratedFieldModel {
            attrs: self
                .attrs
                .iter()
                .filter(|attr| {
                    !path_is_ident(attr.path(), "recovery_boundary")
                        && !path_is_ident(attr.path(), "required_terminator")
                })
                .cloned()
                .collect(),
            name,
            ty,
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovery_boundary(&self) -> Result<bool> {
        Ok(self.parser_field_marker("recovery_boundary")?.is_some())
    }

    /// Find the attribute `name`, which takes no arguments and is valid only on a parser field.
    #[requires(!name.is_empty())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|attr| attr.is_none() || matches!(self.kind, FieldKind::Field)))]
    fn parser_field_marker(&self, name: &str) -> Result<Option<&Attribute>> {
        let mut attrs = self
            .attrs
            .iter()
            .filter(|attr| path_is_ident(attr.path(), name));
        let Some(attr) = attrs.next() else {
            return Ok(None);
        };
        if let Some(duplicate) = attrs.next() {
            return Err(syn::Error::new_spanned(
                duplicate,
                format!("duplicate {name} annotation"),
            ));
        }
        if !matches!(self.kind, FieldKind::Field) {
            return Err(syn::Error::new_spanned(
                attr,
                format!("{name} is only valid on parser fields"),
            ));
        }
        if !matches!(attr.meta, Meta::Path(_)) {
            return Err(syn::Error::new_spanned(
                attr,
                format!("{name} does not take arguments"),
            ));
        }
        Ok(Some(attr))
    }

    /// The cmavo that this field reads to end its rule, optional or required.
    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|cmavo| cmavo.as_ref().is_none_or(|cmavo| !cmavo.is_empty())))]
    fn terminator_cmavo(&self) -> Result<Option<String>> {
        let elidable = self.elidable_terminator_cmavo()?;
        let required = self.required_terminator_cmavo()?;
        if elidable.is_some() && required.is_some() {
            return Err(syn::Error::new_spanned(
                self.parser.to_token_stream(),
                "a terminator is either elidable or required",
            ));
        }
        Ok(elidable.or(required))
    }

    /// An optional terminator states its role with `.elidable_terminator(..)`. A rule that cannot
    /// end without its terminator marks the field with `#[required_terminator]` instead.
    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|cmavo| cmavo.as_ref().is_none_or(|cmavo| !cmavo.is_empty())))]
    fn required_terminator_cmavo(&self) -> Result<Option<String>> {
        let Some(attr) = self.parser_field_marker("required_terminator")? else {
            return Ok(None);
        };
        let cmavo = match &self.parser {
            ParserExpr::Rust(expr) => elidable_terminator_terminal_cmavo(expr),
            ParserExpr::Vector(_) | ParserExpr::Chain(_) | ParserExpr::Postfix { .. } => None,
        };
        cmavo.map(Some).ok_or_else(|| {
            syn::Error::new_spanned(
                attr,
                "required_terminator must annotate a field that reads one cmavo",
            )
        })
    }

    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|cmavo| cmavo.as_ref().is_none_or(|cmavo| !cmavo.is_empty())))]
    fn elidable_terminator_cmavo(&self) -> Result<Option<String>> {
        match &self.parser {
            ParserExpr::Rust(Expr::MethodCall(method))
                if unraw(&method.method) == "elidable_terminator" =>
            {
                self.elidable_terminator_cmavo_from_rust_method(method)
            }
            ParserExpr::Postfix {
                receiver,
                method,
                args,
            } if unraw(method) == "elidable_terminator" => {
                self.elidable_terminator_cmavo_from_parser_postfix(receiver, args)
            }
            ParserExpr::Rust(_)
            | ParserExpr::Vector(_)
            | ParserExpr::Chain(_)
            | ParserExpr::Postfix { .. } => Ok(None),
        }
    }

    #[requires(unraw(&method.method) == "elidable_terminator")]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|cmavo| cmavo.as_ref().is_some_and(|cmavo| !cmavo.is_empty())))]
    fn elidable_terminator_cmavo_from_rust_method(
        &self,
        method: &ExprMethodCall,
    ) -> Result<Option<String>> {
        self.validate_elidable_terminator_field()?;
        let cmavo = elidable_terminator_marker_arg(
            method.args.len(),
            method.args.first(),
            self.parser.to_token_stream(),
        )?;
        let parsed = optional_elidable_terminator_cmavo_expr(&method.receiver).ok_or_else(|| {
            syn::Error::new_spanned(
                method.receiver.to_token_stream(),
                "elidable_terminator() must annotate an optional cmavo or selma'o terminator parser",
            )
        })?;
        validate_elidable_terminator_match(&method.receiver, &cmavo, &parsed)?;
        Ok(Some(cmavo))
    }

    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|cmavo| cmavo.as_ref().is_some_and(|cmavo| !cmavo.is_empty())))]
    fn elidable_terminator_cmavo_from_parser_postfix(
        &self,
        receiver: &ParserExpr,
        args: &[Expr],
    ) -> Result<Option<String>> {
        self.validate_elidable_terminator_field()?;
        let cmavo = elidable_terminator_marker_arg(
            args.len(),
            args.first(),
            self.parser.to_token_stream(),
        )?;
        let parsed = optional_elidable_terminator_cmavo(receiver).ok_or_else(|| {
            syn::Error::new_spanned(
                receiver.to_token_stream(),
                "elidable_terminator() must annotate an optional cmavo or selma'o terminator parser",
            )
        })?;
        validate_elidable_terminator_match(receiver.to_token_stream(), &cmavo, &parsed)?;
        Ok(Some(cmavo))
    }

    #[requires(true)]
    #[ensures(ret.is_ok() -> matches!(self.kind, FieldKind::Field))]
    fn validate_elidable_terminator_field(&self) -> Result<()> {
        if matches!(self.kind, FieldKind::Field) {
            Ok(())
        } else {
            Err(syn::Error::new_spanned(
                self.parser.to_token_stream(),
                "elidable terminator annotations are only valid on parser fields",
            ))
        }
    }
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|cmavo| !cmavo.is_empty()))]
fn elidable_terminator_marker_arg(
    args_len: usize,
    first_arg: Option<&Expr>,
    span: impl ToTokens,
) -> Result<String> {
    if args_len != 1 {
        return Err(syn::Error::new_spanned(
            span,
            "elidable_terminator() requires one cmavo path",
        ));
    }
    required_path_expr_last_segment(
        first_arg.expect("length checked"),
        "elidable_terminator() requires a cmavo path",
    )
}

#[requires(!cmavo.is_empty())]
#[requires(!parsed.is_empty())]
#[ensures(ret.is_ok() -> cmavo == parsed)]
fn validate_elidable_terminator_match(
    span: impl ToTokens,
    cmavo: &str,
    parsed: &str,
) -> Result<()> {
    if parsed == cmavo {
        Ok(())
    } else {
        Err(syn::Error::new_spanned(
            span,
            format!(
                "elidable_terminator({cmavo}) does not match optional terminator parser `{parsed}`",
            ),
        ))
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|cmavo| !cmavo.is_empty()))]
fn optional_elidable_terminator_cmavo(expr: &ParserExpr) -> Option<String> {
    match expr {
        ParserExpr::Rust(expr) => optional_elidable_terminator_cmavo_expr(expr),
        ParserExpr::Vector(_) | ParserExpr::Chain(_) | ParserExpr::Postfix { .. } => None,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|cmavo| !cmavo.is_empty()))]
fn optional_elidable_terminator_cmavo_expr(expr: &Expr) -> Option<String> {
    let Expr::Call(call) = expr else {
        return None;
    };
    if call_name(call)? != "opt" || call.args.len() != 1 {
        return None;
    }
    elidable_terminator_terminal_cmavo(call.args.first().expect("length checked"))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|cmavo| !cmavo.is_empty()))]
fn elidable_terminator_terminal_cmavo(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Call(call) => {
            let name = call_name(call)?;
            match (name.as_str(), call.args.len()) {
                ("cmavo" | "selmaho", 1) => call.args.first().and_then(path_expr_last_segment),
                ("arc" | "boxed", 1) => {
                    elidable_terminator_terminal_cmavo(call.args.first().expect("length checked"))
                }
                ("feature", 2) => elidable_terminator_terminal_cmavo(
                    call.args.iter().nth(1).expect("length checked"),
                ),
                _ => None,
            }
        }
        Expr::MethodCall(method) => match (
            unraw(&method.method).to_string().as_str(),
            method.args.len(),
        ) {
            ("wf" | "prohibited_wf" | "lookahead", 0)
            | ("wf_when", 1)
            | ("warn" | "reject_output", 1) => elidable_terminator_terminal_cmavo(&method.receiver),
            _ => None,
        },
        Expr::Group(group) => elidable_terminator_terminal_cmavo(&group.expr),
        Expr::Paren(paren) => elidable_terminator_terminal_cmavo(&paren.expr),
        _ => None,
    }
}

enum FieldKind {
    Field,
    Computed,
    TempLet,
    Require,
}

impl FieldKind {
    #[requires(true)]
    #[ensures(true)]
    fn as_str(&self) -> &'static str {
        match self {
            FieldKind::Field => "field",
            FieldKind::Computed => "field",
            FieldKind::TempLet => "let",
            FieldKind::Require => "require",
        }
    }
}

/// A `when feature(Name)` condition. `Name` is a `DialectFeature` variant.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Condition {
    feature: Ident,
    negated: bool,
}

impl Condition {
    #[requires(true)]
    #[ensures(true)]
    fn expand(&self) -> TokenStream2 {
        let feature = &self.feature;
        let negated = self.negated;
        quote! {
            SyntaxGrammarCondition {
                feature: ::jbotci_dialect::DialectFeature::#feature,
                negated: #negated,
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_strict_gate(&self, parser: TokenStream2) -> TokenStream2 {
        let feature = &self.feature;
        let negated = self.negated;
        quote! {
            generated_runtime::feature_condition_gate(
                ::jbotci_dialect::DialectFeatureCondition {
                    feature: ::jbotci_dialect::DialectFeature::#feature,
                    negated: #negated,
                },
                #parser,
            )
        }
    }
}

impl Parse for Condition {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        input.parse::<kw::when>()?;
        let negated = input.peek(Token![!]);
        if negated {
            input.parse::<Token![!]>()?;
        }
        if !input.peek(kw::feature) {
            return Err(input.error("expected `feature` condition"));
        }
        input.parse::<kw::feature>()?;
        let content;
        parenthesized!(content in input);
        Ok(Self {
            feature: content.parse()?,
            negated,
        })
    }
}

#[invariant(::Arc(_) => true)]
#[invariant(::Boxed(_) => true)]
#[invariant(::Choice(_) => true)]
#[invariant(::Cmavo(_) => true)]
#[invariant(::Ignored(_) => true)]
#[invariant(::Lookahead(_) => true)]
#[invariant(::Many(_) => true)]
#[invariant(::Many1(_) => true)]
#[invariant(::Not(_) => true)]
#[invariant(::NotNextSelmaho(_) => true)]
#[invariant(::Opaque(_) => true)]
#[invariant(::Opt(_) => true)]
#[invariant(::Rule(_) => true)]
#[invariant(::Selmaho(_) => true)]
#[invariant(::Sequence(_) => true)]
#[invariant(::WithFreeModifiers => true)]
#[invariant(::WordCategory(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum RecoveryExpr {
    Cmavo(String),
    Selmaho(String),
    WordCategory(String),
    Opt(Box<RecoveryExpr>),
    Many(Box<RecoveryExpr>),
    Many1(Box<RecoveryExpr>),
    Boxed(Box<RecoveryExpr>),
    Arc(Box<RecoveryExpr>),
    WithFreeModifiers {
        inner: Box<RecoveryExpr>,
        condition: Option<AnchorCondition>,
    },
    Ignored(Box<RecoveryExpr>),
    NotNextSelmaho(String),
    Lookahead(Box<RecoveryExpr>),
    Not(Box<RecoveryExpr>),
    Choice(Vec<RecoveryExpr>),
    Sequence(Vec<RecoveryExpr>),
    RelationWord,
    Rule(String),
    Opaque(String),
}

impl RecoveryExpr {
    #[requires(true)]
    #[ensures(true)]
    fn expand(self) -> Result<TokenStream2> {
        Ok(match self {
            RecoveryExpr::Cmavo(cmavo) => {
                let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
                quote!(SyntaxGrammarRecoveryExpr::Cmavo(Cmavo::#cmavo))
            }
            RecoveryExpr::Selmaho(selmaho) => {
                let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
                quote!(SyntaxGrammarRecoveryExpr::Selmaho(Selmaho::#selmaho))
            }
            RecoveryExpr::WordCategory(category) => {
                let category = ident_from_name(&category, proc_macro2::Span::call_site())?;
                quote!(SyntaxGrammarRecoveryExpr::WordCategory(crate::SyntaxWordCategory::#category))
            }
            RecoveryExpr::Opt(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Opt(&#inner))
            }
            RecoveryExpr::Many(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Many(&#inner))
            }
            RecoveryExpr::Many1(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Many1(&#inner))
            }
            RecoveryExpr::Boxed(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Boxed(&#inner))
            }
            RecoveryExpr::Arc(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Arc(&#inner))
            }
            RecoveryExpr::WithFreeModifiers { inner, condition } => {
                let inner = inner.expand()?;
                let condition = if let Some(condition) = condition {
                    let condition = condition.expand()?;
                    quote!(Some(#condition))
                } else {
                    quote!(None)
                };
                quote!(SyntaxGrammarRecoveryExpr::WithFreeModifiers {
                    inner: &#inner,
                    condition: #condition,
                })
            }

            RecoveryExpr::Ignored(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Ignored(&#inner))
            }
            RecoveryExpr::NotNextSelmaho(selmaho) => {
                let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
                quote!(SyntaxGrammarRecoveryExpr::NotNextSelmaho(Selmaho::#selmaho))
            }

            RecoveryExpr::Lookahead(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Lookahead(&#inner))
            }
            RecoveryExpr::Not(inner) => {
                let inner = inner.expand()?;
                quote!(SyntaxGrammarRecoveryExpr::Not(&#inner))
            }
            RecoveryExpr::Choice(alternatives) => {
                let alternatives = alternatives
                    .into_iter()
                    .map(RecoveryExpr::expand)
                    .collect::<Result<Vec<_>>>()?;
                quote!(SyntaxGrammarRecoveryExpr::Choice(&[#(#alternatives),*]))
            }
            RecoveryExpr::Sequence(parts) => {
                let parts = parts
                    .into_iter()
                    .map(RecoveryExpr::expand)
                    .collect::<Result<Vec<_>>>()?;
                quote!(SyntaxGrammarRecoveryExpr::Sequence(&[#(#parts),*]))
            }

            RecoveryExpr::RelationWord => quote!(SyntaxGrammarRecoveryExpr::RelationWord),
            RecoveryExpr::Rule(rule) => quote!(SyntaxGrammarRecoveryExpr::Rule(#rule)),
            RecoveryExpr::Opaque(text) => quote!(SyntaxGrammarRecoveryExpr::Opaque(#text)),
        })
    }
}

#[requires(true)]
#[ensures(true)]
fn classify_parser_expr(
    expr: &ParserExpr,
    arguments: &BTreeSet<String>,
    type_env: &GrammarTypeEnv,
) -> Result<RecoveryExpr> {
    match expr {
        ParserExpr::Rust(expr) => classify_recovery_expr(expr, arguments, type_env),
        ParserExpr::Vector(expr) => Ok(RecoveryExpr::Sequence(
            expr.items
                .iter()
                .map(|item| match item {
                    VectorItem::One(expr) | VectorItem::Spread(expr) => {
                        classify_parser_expr(expr, arguments, type_env)
                    }
                    VectorItem::ZeroOrMore(expr) | VectorItem::ZeroOrMoreSpread(expr) => {
                        classify_parser_expr(expr, arguments, type_env)
                            .map(Box::new)
                            .map(RecoveryExpr::Many)
                    }
                    VectorItem::OneOrMore(expr) | VectorItem::OneOrMoreSpread(expr) => {
                        classify_parser_expr(expr, arguments, type_env)
                            .map(Box::new)
                            .map(RecoveryExpr::Many1)
                    }
                    VectorItem::Assert { negated, parser } => {
                        let inner = classify_parser_expr(parser, arguments, type_env)?;
                        if *negated {
                            Ok(RecoveryExpr::Not(Box::new(inner)))
                        } else {
                            Ok(RecoveryExpr::Lookahead(Box::new(inner)))
                        }
                    }
                })
                .collect::<Result<Vec<_>>>()?,
        )),
        ParserExpr::Chain(expr) => {
            let links =
                match expr.links_kind {
                    ChainLinksKind::ZeroOrMore => RecoveryExpr::Many(Box::new(
                        classify_parser_expr(&expr.links, arguments, type_env)?,
                    )),
                    ChainLinksKind::OneOrMore => RecoveryExpr::Many1(Box::new(
                        classify_parser_expr(&expr.links, arguments, type_env)?,
                    )),
                };
            Ok(RecoveryExpr::Sequence(vec![
                classify_parser_expr(&expr.first, arguments, type_env)?,
                links,
            ]))
        }
        ParserExpr::Postfix {
            receiver,
            method,
            args,
        } => classify_postfix_recovery_expr(receiver, method, args, arguments, type_env),
    }
}

#[requires(true)]
#[ensures(true)]
fn classify_postfix_recovery_expr(
    receiver: &ParserExpr,
    method: &Ident,
    args: &[Expr],
    arguments: &BTreeSet<String>,
    type_env: &GrammarTypeEnv,
) -> Result<RecoveryExpr> {
    let inner = || classify_parser_expr(receiver, arguments, type_env).map(Box::new);
    match (unraw(method).to_string().as_str(), args.len()) {
        ("warn_if", 2) => Ok(RecoveryExpr::Opt(Box::new(RecoveryExpr::Lookahead(
            inner()?
        )))),
        ("wf", 0) | ("prohibited_wf", 0) => Ok(RecoveryExpr::WithFreeModifiers {
            inner: inner()?,
            condition: None,
        }),
        ("wf_when", 1) => Ok(RecoveryExpr::WithFreeModifiers {
            inner: inner()?,
            condition: Some(wf_when_anchor_condition(
                args.first().expect("length checked"),
            )?),
        }),
        ("warn", 1)
        | ("elidable_terminator", 1)
        | ("reject_output", 1)
        | ("map_to", 1)
        | ("recursive_output", 1)
        | ("project", 3) => classify_parser_expr(receiver, arguments, type_env),
        ("ignored", 0) => Ok(RecoveryExpr::Ignored(inner()?)),
        ("not", 0) => Ok(RecoveryExpr::Not(inner()?)),
        ("lookahead", 0) => Ok(RecoveryExpr::Lookahead(inner()?)),
        ("preceded_by", 1) => {
            let prefix = args.first().expect("length checked");
            if matches!(prefix, Expr::MethodCall(probe)
                if unraw(&probe.method) == "warn_if" && probe.args.len() == 1)
            {
                classify_parser_expr(receiver, arguments, type_env)
            } else {
                Ok(RecoveryExpr::Sequence(vec![
                    classify_recovery_expr(prefix, arguments, type_env)?,
                    classify_parser_expr(receiver, arguments, type_env)?,
                ]))
            }
        }
        ("ignore_then", 1) => Ok(RecoveryExpr::Sequence(vec![
            classify_parser_expr(receiver, arguments, type_env)?,
            classify_recovery_expr(args.first().expect("length checked"), arguments, type_env)?,
        ])),
        _ => {
            let receiver = receiver.to_token_stream();
            Ok(RecoveryExpr::Opaque(compact_tokens(
                quote!(#receiver.#method(#(#args),*)),
            )))
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn classify_recovery_expr(
    expr: &Expr,
    arguments: &BTreeSet<String>,
    type_env: &GrammarTypeEnv,
) -> Result<RecoveryExpr> {
    match expr {
        Expr::Call(call) => classify_call_recovery_expr(call, arguments, type_env),
        Expr::MethodCall(method) => classify_method_recovery_expr(method, arguments, type_env),
        Expr::Path(path) => classify_path_recovery_expr(path, arguments, type_env),
        Expr::Tuple(tuple) => Ok(RecoveryExpr::Sequence(
            tuple
                .elems
                .iter()
                .map(|expr| classify_recovery_expr(expr, arguments, type_env))
                .collect::<Result<Vec<_>>>()?,
        )),
        Expr::Array(array) => {
            if let Some(expr) = array_vector_expr(array) {
                classify_parser_expr(&ParserExpr::Vector(expr), arguments, type_env)
            } else {
                Ok(RecoveryExpr::Opaque(compact_tokens(expr)))
            }
        }
        _ => Ok(RecoveryExpr::Opaque(compact_tokens(expr))),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|expr| !expr.items.is_empty()))]
fn array_vector_expr(array: &ExprArray) -> Option<VectorExpr> {
    if array.elems.is_empty() {
        return None;
    }
    Some(VectorExpr::from_data(data!(VectorExpr {
        items: array
            .elems
            .iter()
            .cloned()
            .map(ParserExpr::Rust)
            .map(VectorItem::One)
            .collect(),
    })))
}

#[requires(true)]
#[ensures(true)]
fn classify_method_recovery_expr(
    method: &ExprMethodCall,
    arguments: &BTreeSet<String>,
    type_env: &GrammarTypeEnv,
) -> Result<RecoveryExpr> {
    let inner = || classify_recovery_expr(&method.receiver, arguments, type_env).map(Box::new);
    match (
        unraw(&method.method).to_string().as_str(),
        method.args.len(),
    ) {
        ("warn_if", 1) => Ok(RecoveryExpr::Sequence(Vec::new())),
        ("ignore_then", 1)
            if matches!(method.receiver.as_ref(), Expr::MethodCall(probe)
            if unraw(&probe.method) == "warn_if" && probe.args.len() == 1) =>
        {
            classify_recovery_expr(
                method.args.first().expect("length checked"),
                arguments,
                type_env,
            )
        }
        ("elidable_terminator", 1) => classify_recovery_expr(&method.receiver, arguments, type_env),
        ("wf", 0) | ("prohibited_wf", 0) => Ok(RecoveryExpr::WithFreeModifiers {
            inner: inner()?,
            condition: None,
        }),
        ("wf_when", 1) => Ok(RecoveryExpr::WithFreeModifiers {
            inner: inner()?,
            condition: Some(wf_when_anchor_condition(
                method.args.first().expect("length checked"),
            )?),
        }),
        ("warn", 1)
        | ("reject_output", 1)
        | ("map_to", 1)
        | ("recursive_output", 1)
        | ("project", 3) => classify_recovery_expr(&method.receiver, arguments, type_env),

        ("ignored", 0) => Ok(RecoveryExpr::Ignored(inner()?)),
        ("ignore_then", 1) => Ok(RecoveryExpr::Sequence(vec![
            classify_recovery_expr(&method.receiver, arguments, type_env)?,
            classify_recovery_expr(
                method.args.first().expect("length checked"),
                arguments,
                type_env,
            )?,
        ])),
        ("not_next_selmaho", 1) => {
            let selmaho = required_path_expr_last_segment(
                method.args.first().expect("length checked"),
                "not_next_selmaho() requires a selma'o path",
            )?;
            Ok(RecoveryExpr::Sequence(vec![
                classify_recovery_expr(&method.receiver, arguments, type_env)?,
                RecoveryExpr::NotNextSelmaho(selmaho),
            ]))
        }

        ("lookahead", 0) => Ok(RecoveryExpr::Lookahead(inner()?)),
        ("not", 0) => Ok(RecoveryExpr::Not(inner()?)),
        _ => Ok(RecoveryExpr::Opaque(compact_tokens(method))),
    }
}

#[requires(true)]
#[ensures(true)]
fn classify_call_recovery_expr(
    call: &ExprCall,
    arguments: &BTreeSet<String>,
    type_env: &GrammarTypeEnv,
) -> Result<RecoveryExpr> {
    let Some(name) = call_name(call) else {
        return Ok(RecoveryExpr::Opaque(compact_tokens(call)));
    };
    Ok(match (name.as_str(), call.args.len()) {
        ("cmavo", 1) => call
            .args
            .first()
            .and_then(path_expr_last_segment)
            .map(RecoveryExpr::Cmavo)
            .unwrap_or_else(|| RecoveryExpr::Opaque(compact_tokens(call))),
        ("selmaho", 1) => call
            .args
            .first()
            .and_then(path_expr_last_segment)
            .map(RecoveryExpr::Selmaho)
            .unwrap_or_else(|| RecoveryExpr::Opaque(compact_tokens(call))),
        ("word_category", 1) => call
            .args
            .first()
            .and_then(path_expr_last_segment)
            .map(RecoveryExpr::WordCategory)
            .unwrap_or_else(|| RecoveryExpr::Opaque(compact_tokens(call))),
        ("quote_marker", 1) => call
            .args
            .first()
            .and_then(path_expr_last_segment)
            .map(RecoveryExpr::Cmavo)
            .unwrap_or_else(|| RecoveryExpr::Opaque(compact_tokens(call))),
        ("opt", 1) => RecoveryExpr::Opt(Box::new(classify_recovery_expr(
            &call.args[0],
            arguments,
            type_env,
        )?)),
        ("feature", 1) => RecoveryExpr::Opaque(compact_tokens(call)),
        ("boxed", 1) => RecoveryExpr::Boxed(Box::new(classify_recovery_expr(
            &call.args[0],
            arguments,
            type_env,
        )?)),

        ("arc", 1) => RecoveryExpr::Arc(Box::new(classify_recovery_expr(
            &call.args[0],
            arguments,
            type_env,
        )?)),
        ("choice", 1) => RecoveryExpr::Choice(
            call.args
                .first()
                .map(choice_alternative_exprs)
                .unwrap_or_default()
                .into_iter()
                .map(|expr| classify_recovery_expr(expr, arguments, type_env))
                .collect::<Result<Vec<_>>>()?,
        ),
        ("choice", _) => RecoveryExpr::Choice(
            call.args
                .iter()
                .map(|expr| classify_recovery_expr(expr, arguments, type_env))
                .collect::<Result<Vec<_>>>()?,
        ),
        ("text_leading_cmevla_word", 0) => RecoveryExpr::WordCategory("Cmevla".to_owned()),
        ("tanru_unit_relation_word", 0) => RecoveryExpr::RelationWord,

        _ if type_env.rule_known_for_recovery(&name, arguments) => RecoveryExpr::Rule(name),
        _ if call.args.is_empty() => RecoveryExpr::Opaque(compact_tokens(call)),
        _ => RecoveryExpr::Opaque(compact_tokens(call)),
    })
}

#[requires(true)]
#[ensures(true)]
fn classify_path_recovery_expr(
    path: &ExprPath,
    arguments: &BTreeSet<String>,
    type_env: &GrammarTypeEnv,
) -> Result<RecoveryExpr> {
    let text = unqualified_parser_name(path).unwrap_or_else(|| compact_tokens(path));
    if type_env.rule_known_for_recovery(&text, arguments) {
        Ok(RecoveryExpr::Rule(text))
    } else if path.qself.is_none() && path.path.segments.len() == 1 {
        Err(syn::Error::new_spanned(
            path,
            format!("unknown grammar rule `{text}` in recovery metadata"),
        ))
    } else {
        Ok(RecoveryExpr::Opaque(text))
    }
}

#[requires(true)]
#[ensures(true)]
fn unqualified_parser_name(path: &ExprPath) -> Option<String> {
    if path.qself.is_some() {
        return None;
    }
    path.path.get_ident().map(|ident| unraw(ident).to_string())
}

#[requires(true)]
#[ensures(true)]
fn call_name(call: &ExprCall) -> Option<String> {
    let Expr::Path(path) = call.func.as_ref() else {
        return None;
    };
    path.path
        .segments
        .last()
        .map(|segment| unraw(&segment.ident).to_string())
}

#[requires(true)]
#[ensures(true)]
fn path_expr_last_segment(expr: &Expr) -> Option<String> {
    let Expr::Path(path) = expr else {
        return None;
    };
    path.path
        .segments
        .last()
        .map(|segment| unraw(&segment.ident).to_string())
}

#[requires(!message.is_empty())]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|segment| !segment.is_empty()))]
fn required_path_expr_last_segment(expr: &Expr, message: &'static str) -> Result<String> {
    path_expr_last_segment(expr).ok_or_else(|| syn::Error::new_spanned(expr, message))
}

#[requires(true)]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|condition| !condition.feature.is_empty()))]
fn wf_when_anchor_condition(expr: &Expr) -> Result<AnchorCondition> {
    let feature = required_path_expr_last_segment(expr, "wf_when() requires a feature path")?;
    Ok(AnchorCondition::from_data(data!(AnchorCondition {
        feature,
        negated: false,
    })))
}

/// The refinement value passed to `reject_output()`.
#[requires(true)]
#[ensures(true)]
fn output_rejection_argument(expr: &Expr) -> Result<TokenStream2> {
    let Expr::Path(path) = expr else {
        return Err(syn::Error::new_spanned(
            expr,
            "reject_output() requires a path to an output rejection value",
        ));
    };
    Ok(quote!(#path))
}

#[requires(true)]
#[ensures(true)]
fn compact_tokens(tokens: impl ToTokens) -> String {
    token_key(tokens.to_token_stream())
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect()
}

#[invariant(::Cmavo(cmavo) => !cmavo.is_empty())]
#[invariant(::Selmaho(selmaho) => !selmaho.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum AnchorToken {
    Cmavo(String),
    Selmaho(String),
}

impl AnchorToken {
    #[requires(!cmavo.is_empty())]
    #[ensures(true)]
    fn cmavo(cmavo: String) -> Self {
        Self::from_data(data!(AnchorToken::Cmavo(cmavo)))
    }

    #[requires(!selmaho.is_empty())]
    #[ensures(true)]
    fn selmaho(selmaho: String) -> Self {
        Self::from_data(data!(AnchorToken::Selmaho(selmaho)))
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand(&self) -> Result<TokenStream2> {
        Ok(match self.as_data() {
            data!(AnchorToken::Cmavo(cmavo)) => {
                let cmavo = ident_from_name(&cmavo, proc_macro2::Span::call_site())?;
                quote!(SyntaxGrammarAnchorToken::Cmavo(Cmavo::#cmavo))
            }
            data!(AnchorToken::Selmaho(selmaho)) => {
                let selmaho = ident_from_name(&selmaho, proc_macro2::Span::call_site())?;
                quote!(SyntaxGrammarAnchorToken::Selmaho(Selmaho::#selmaho))
            }
        })
    }
}

#[invariant(!feature.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct AnchorCondition {
    feature: String,
    negated: bool,
}

impl AnchorCondition {
    #[requires(true)]
    #[ensures(!ret.feature.is_empty())]
    fn from_condition(condition: &Condition) -> Self {
        Self::from_data(data!(AnchorCondition {
            feature: unraw(&condition.feature).to_string(),
            negated: condition.negated,
        }))
    }

    #[requires(!self.feature.is_empty())]
    #[ensures(true)]
    fn expand(&self) -> Result<TokenStream2> {
        let feature = ident_from_name(&self.feature, proc_macro2::Span::call_site())?;
        let negated = self.negated;
        Ok(quote! {
            SyntaxGrammarCondition {
                feature: ::jbotci_dialect::DialectFeature::#feature,
                negated: #negated,
            }
        })
    }
}

#[invariant(!tokens.is_empty())]
#[invariant(conditions.iter().all(|condition| !condition.feature.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FirstEntry {
    tokens: BTreeSet<AnchorToken>,
    conditions: Vec<AnchorCondition>,
}

impl FirstEntry {
    #[requires(!tokens.is_empty())]
    #[ensures(!ret.tokens.is_empty())]
    fn new(tokens: BTreeSet<AnchorToken>, conditions: Vec<AnchorCondition>) -> Self {
        Self::from_data(data!(FirstEntry { tokens, conditions }))
    }

    #[requires(true)]
    #[ensures(!ret.tokens.is_empty())]
    fn with_conditions(&self, conditions: &[AnchorCondition]) -> Self {
        Self::from_data(data!(FirstEntry {
            tokens: self.tokens.clone(),
            conditions: combine_anchor_conditions(conditions, &self.conditions),
        }))
    }

    #[requires(!self.tokens.is_empty())]
    #[ensures(true)]
    fn expand(&self) -> Result<TokenStream2> {
        let tokens = expand_anchor_token_slice(&self.tokens)?;
        let conditions = expand_anchor_condition_slice(&self.conditions)?;
        Ok(quote! {
            SyntaxGrammarAnchorTokenSet {
                tokens: #tokens,
                conditions: #conditions,
            }
        })
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum AnchorRunOrigin {
    LiteralRun,
    RepetitionElementFirst,
    FieldFirst,
}

impl AnchorRunOrigin {
    #[requires(true)]
    #[ensures(true)]
    fn expand(self) -> TokenStream2 {
        match self {
            Self::LiteralRun => quote!(SyntaxGrammarAnchorOrigin::LiteralRun),
            Self::RepetitionElementFirst => {
                quote!(SyntaxGrammarAnchorOrigin::RepetitionElementFirst)
            }
            Self::FieldFirst => quote!(SyntaxGrammarAnchorOrigin::FieldFirst),
        }
    }
}

#[invariant(!start_tokens.is_empty())]
#[invariant(conditions.iter().all(|condition| !condition.feature.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct AnchorRunSpec {
    start_tokens: BTreeSet<AnchorToken>,
    resume_field: usize,
    origin: AnchorRunOrigin,
    boundary_resync: bool,
    conditions: Vec<AnchorCondition>,
}

impl AnchorRunSpec {
    #[requires(!start_tokens.is_empty())]
    #[ensures(!ret.start_tokens.is_empty())]
    fn new(
        start_tokens: BTreeSet<AnchorToken>,
        resume_field: usize,
        origin: AnchorRunOrigin,
        boundary_resync: bool,
        conditions: Vec<AnchorCondition>,
    ) -> Self {
        Self::from_data(data!(AnchorRunSpec {
            start_tokens,
            resume_field,
            origin,
            boundary_resync,
            conditions,
        }))
    }

    #[requires(!self.start_tokens.is_empty())]
    #[ensures(true)]
    fn expand(&self) -> Result<TokenStream2> {
        let start_tokens = expand_anchor_token_slice(&self.start_tokens)?;
        let resume_field = self.resume_field;
        let origin = self.origin.expand();
        let boundary_resync = self.boundary_resync;
        let conditions = expand_anchor_condition_slice(&self.conditions)?;
        Ok(quote! {
            SyntaxGrammarAnchorRun {
                start_tokens: #start_tokens,
                resume_field: #resume_field,
                origin: #origin,
                boundary_resync: #boundary_resync,
                conditions: #conditions,
            }
        })
    }
}

#[invariant(!field_name.is_empty())]
#[invariant(anchors.iter().all(|anchor| !anchor.start_tokens.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FieldAnchorSpec {
    field_index: usize,
    field_name: String,
    anchors: Vec<AnchorRunSpec>,
}

impl FieldAnchorSpec {
    #[requires(true)]
    #[ensures(ret.field_index == field_index)]
    fn new(field_index: usize, field_name: String, anchors: Vec<AnchorRunSpec>) -> Self {
        Self::from_data(data!(FieldAnchorSpec {
            field_index,
            field_name,
            anchors,
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand(&self) -> Result<TokenStream2> {
        let field_index = self.field_index;
        let field_name = &self.field_name;
        let anchors = self
            .anchors
            .iter()
            .map(AnchorRunSpec::expand)
            .collect::<Result<Vec<_>>>()?;
        Ok(quote! {
            SyntaxGrammarFieldAnchors {
                field_index: #field_index,
                field_name: #field_name,
                anchors: &[#(#anchors),*],
            }
        })
    }
}

#[invariant(!rule.is_empty() && !constructor.is_empty())]
#[invariant(!field_name.is_empty() && !cmavo.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ClosingSiteSpec {
    rule: String,
    constructor: String,
    parser_step: usize,
    field_name: String,
    cmavo: String,
    conditions: Vec<AnchorCondition>,
}

impl ClosingSiteSpec {
    #[requires(true)]
    #[ensures(true)]
    fn expand(&self) -> Result<TokenStream2> {
        let rule = &self.rule;
        let constructor = &self.constructor;
        let parser_step = self.parser_step;
        let field_name = &self.field_name;
        let cmavo = ident_from_name(&self.cmavo, proc_macro2::Span::call_site())?;
        let conditions = expand_anchor_condition_slice(&self.conditions)?;
        Ok(quote! {
            SyntaxGrammarClosingSite {
                rule: #rule,
                constructor: #constructor,
                parser_step: #parser_step,
                field_name: #field_name,
                cmavo: Cmavo::#cmavo,
                conditions: #conditions,
            }
        })
    }
}

#[invariant(!rule.is_empty())]
#[invariant(opener_field < text_field && text_field < closer_field)]
#[invariant(!opener_tokens.is_empty())]
#[invariant(!closer_tokens.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct SubtextContainerSpec {
    rule: String,
    opener_field: usize,
    opener_tokens: BTreeSet<AnchorToken>,
    text_field: usize,
    closer_field: usize,
    closer_tokens: BTreeSet<AnchorToken>,
}

impl SubtextContainerSpec {
    #[requires(!opener_tokens.is_empty())]
    #[requires(!closer_tokens.is_empty())]
    #[ensures(!ret.opener_tokens.is_empty())]
    #[ensures(!ret.closer_tokens.is_empty())]
    fn new(
        rule: String,
        opener_field: usize,
        opener_tokens: BTreeSet<AnchorToken>,
        text_field: usize,
        closer_field: usize,
        closer_tokens: BTreeSet<AnchorToken>,
    ) -> Self {
        Self::from_data(data!(SubtextContainerSpec {
            rule,
            opener_field,
            opener_tokens,
            text_field,
            closer_field,
            closer_tokens,
        }))
    }

    #[requires(!self.opener_tokens.is_empty())]
    #[requires(!self.closer_tokens.is_empty())]
    #[ensures(true)]
    fn expand(&self) -> Result<TokenStream2> {
        let rule = &self.rule;
        let opener_field = self.opener_field;
        let opener_tokens = expand_anchor_token_slice(&self.opener_tokens)?;
        let text_field = self.text_field;
        let closer_field = self.closer_field;
        let closer_tokens = expand_anchor_token_slice(&self.closer_tokens)?;
        Ok(quote! {
            SyntaxGrammarSubtextContainer {
                rule: #rule,
                opener_field: #opener_field,
                opener_tokens: #opener_tokens,
                text_field: #text_field,
                closer_field: #closer_field,
                closer_tokens: #closer_tokens,
            }
        })
    }
}

#[invariant(rule_indices.values().all(|index| *index < rules.len()))]
#[invariant(rule_indices.keys().all(|name| !name.is_empty()))]
struct RecoveryAnchorAnalyzer<'a> {
    rules: &'a [Rule],
    type_env: &'a GrammarTypeEnv,
    rule_indices: BTreeMap<String, usize>,
    first_cache: RefCell<BTreeMap<String, Vec<FirstEntry>>>,
    first_visiting: RefCell<BTreeSet<String>>,
    nullable_cache: RefCell<BTreeMap<String, bool>>,
    nullable_visiting: RefCell<BTreeSet<String>>,
}

impl<'a> RecoveryAnchorAnalyzer<'a> {
    #[requires(true)]
    #[ensures(ret.rules.len() == rules.len())]
    fn new(rules: &'a [Rule], type_env: &'a GrammarTypeEnv) -> Self {
        Self::from_data(data!(RecoveryAnchorAnalyzer {
            rules,
            type_env,
            rule_indices: rules
                .iter()
                .enumerate()
                .map(|(index, rule)| (unraw(rule.name()).to_string(), index))
                .collect(),
            first_cache: RefCell::new(BTreeMap::new()),
            first_visiting: RefCell::new(BTreeSet::new()),
            nullable_cache: RefCell::new(BTreeMap::new()),
            nullable_visiting: RefCell::new(BTreeSet::new()),
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_metadata(&self) -> Result<TokenStream2> {
        let mut rule_items = Vec::new();
        for rule in self.rules {
            rule_items.push(self.expand_rule_metadata(rule)?);
        }
        let rule_lookup_arms = self.rules.iter().enumerate().map(|(index, rule)| {
            let name = unraw(rule.name()).to_string();
            quote!(#name => Some(&SYNTAX_GRAMMAR_RECOVERY_ANCHORS[#index]))
        });
        let mut closing_site_arms = Vec::new();
        for (rule_index, rule) in self.rules.iter().enumerate() {
            for (site_index, site) in self.closing_site_specs(rule)?.iter().enumerate() {
                let constructor = &site.constructor;
                let field_name = &site.field_name;
                closing_site_arms.push(quote!((#constructor, #field_name) => Some(
                    &SYNTAX_GRAMMAR_RECOVERY_ANCHORS[#rule_index].closing_sites[#site_index]
                )));
            }
        }
        let container_items = self
            .subtext_containers()?
            .iter()
            .map(SubtextContainerSpec::expand)
            .collect::<Result<Vec<_>>>()?;
        Ok(quote! {
            pub(crate) const SYNTAX_GRAMMAR_RECOVERY_ANCHORS: &[SyntaxGrammarRuleAnchorMetadata] = &[
                #(#rule_items),*
            ];

            pub(crate) const SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS: &[SyntaxGrammarSubtextContainer] = &[
                #(#container_items),*
            ];

            /// The closing step that fills `field_name` of the syntax node `constructor`.
            #[bityzba::requires(!constructor.is_empty() && !field_name.is_empty())]
            #[bityzba::ensures(ret.is_none_or(|site| site.constructor == constructor && site.field_name == field_name))]
            pub(crate) fn syntax_grammar_closing_site(
                constructor: &str,
                field_name: &str,
            ) -> Option<&'static SyntaxGrammarClosingSite> {
                match (constructor, field_name) {
                    #(#closing_site_arms,)*
                    _ => None,
                }
            }

            #[bityzba::requires(!name.is_empty())]
            #[bityzba::ensures(ret.as_ref().is_none_or(|metadata| metadata.rule == name))]
            pub(crate) fn syntax_grammar_anchor_metadata_by_rule_name(
                name: &str,
            ) -> Option<&'static SyntaxGrammarRuleAnchorMetadata> {
                match name {
                    #(#rule_lookup_arms,)*
                    _ => None,
                }
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_rule_metadata(&self, rule: &Rule) -> Result<TokenStream2> {
        let name = unraw(rule.name()).to_string();
        let first = self.rule_first_entries(&name)?;
        let first_items = first
            .iter()
            .map(FirstEntry::expand)
            .collect::<Result<Vec<_>>>()?;
        let field_items = self
            .field_anchor_specs(rule)?
            .iter()
            .map(FieldAnchorSpec::expand)
            .collect::<Result<Vec<_>>>()?;
        let closing_site_items = self
            .closing_site_specs(rule)?
            .iter()
            .map(ClosingSiteSpec::expand)
            .collect::<Result<Vec<_>>>()?;
        Ok(quote! {
            SyntaxGrammarRuleAnchorMetadata {
                rule: #name,
                first: &[#(#first_items),*],
                fields: &[#(#field_items),*],
                closing_sites: &[#(#closing_site_items),*],
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn closing_site_specs(&self, rule: &Rule) -> Result<Vec<ClosingSiteSpec>> {
        let Rule::Struct(rule) = rule else {
            return Ok(Vec::new());
        };
        let plan = rule.field_plan();
        let mut specs = Vec::new();
        for entry in &plan.entries {
            let Some(cmavo) = entry.field.terminator_cmavo()? else {
                continue;
            };
            let (Some(field_name), Some(output)) =
                (&entry.field.name, simple_type_ident(&rule.output))
            else {
                return Err(syn::Error::new_spanned(
                    entry.field.parser.to_token_stream(),
                    "a terminator needs a named field in a rule with a named output type",
                ));
            };
            specs.push(new!(ClosingSiteSpec {
                rule: unraw(&rule.name).to_string(),
                constructor: unraw(output).to_string(),
                parser_step: entry
                    .parser_step_index
                    .expect("parsed field occupies a parser step"),
                field_name: unraw(field_name).to_string(),
                cmavo: cmavo,
                conditions: anchor_conditions_from(&entry.field.conditions),
            }));
        }
        Ok(specs)
    }

    #[requires(true)]
    #[ensures(true)]
    fn field_anchor_specs(&self, rule: &Rule) -> Result<Vec<FieldAnchorSpec>> {
        let Rule::Struct(rule) = rule else {
            return Ok(Vec::new());
        };
        let argument_names = rule.argument_name_set();
        let plan = rule.field_plan();
        let mut specs = Vec::new();
        for (decl_index, entry) in plan.entries.iter().enumerate() {
            if !matches!(entry.field.kind, FieldKind::Field) {
                continue;
            }
            let parser_index = entry
                .parser_step_index
                .expect("parsed field occupies a parser step");
            specs.push(FieldAnchorSpec::new(
                parser_index,
                entry
                    .field
                    .name
                    .as_ref()
                    .map_or_else(String::new, |ident| unraw(ident).to_string()),
                self.anchor_runs_from_field(&plan, &argument_names, decl_index)?,
            ));
        }
        Ok(specs)
    }

    #[requires(start_decl_index <= plan.entries.len())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|runs| runs.iter().all(|run| !run.start_tokens.is_empty())))]
    fn anchor_runs_from_field(
        &self,
        plan: &NodeRuleFieldPlan<'_>,
        argument_names: &BTreeSet<String>,
        start_decl_index: usize,
    ) -> Result<Vec<AnchorRunSpec>> {
        let mut runs = Vec::new();
        let mut decl_index = start_decl_index;
        while decl_index < plan.entries.len() {
            let entry = &plan.entries[decl_index];
            let field = entry.field;
            if !matches!(field.kind, FieldKind::Field) {
                decl_index += 1;
                continue;
            }
            let parser_index = entry
                .parser_step_index
                .expect("parsed field occupies a parser step");
            let expr = classify_parser_expr(&field.parser, argument_names, self.type_env)?;
            let conditions = anchor_conditions_from(&field.conditions);
            if literal_start_tokens(&expr).is_some() {
                let boundary_resync = field.recovery_boundary()?;
                let (literal_entries, after_run) =
                    self.literal_run_first_entries(plan, argument_names, decl_index)?;
                for literal_entry in literal_entries {
                    let literal_entry = literal_entry.into_data();
                    push_anchor_run(
                        &mut runs,
                        literal_entry.tokens,
                        parser_index,
                        AnchorRunOrigin::LiteralRun,
                        boundary_resync,
                        literal_entry.conditions,
                    );
                }
                decl_index = after_run;
                continue;
            }
            let origin = anchor_origin_for_non_literal_expr(&expr);
            let boundary_resync = field.recovery_boundary()?;
            for first_entry in self.expr_first_entries(&expr)? {
                let first_entry = first_entry.into_data();
                push_anchor_run(
                    &mut runs,
                    first_entry.tokens,
                    parser_index,
                    origin,
                    boundary_resync,
                    combine_anchor_conditions(&conditions, &first_entry.conditions),
                );
            }
            decl_index += 1;
        }
        Ok(runs)
    }

    #[requires(start_decl_index < plan.entries.len())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|(_, field)| *field > start_decl_index))]
    #[expensive_ensures(ret.is_err() || ret.as_ref().is_ok_and(|(entries, _)| entries.iter().all(|entry| !entry.tokens.is_empty())))]
    fn literal_run_first_entries(
        &self,
        plan: &NodeRuleFieldPlan<'_>,
        argument_names: &BTreeSet<String>,
        start_decl_index: usize,
    ) -> Result<(Vec<FirstEntry>, usize)> {
        let mut entries = Vec::new();
        let mut decl_index = start_decl_index;
        while decl_index < plan.entries.len() {
            let field = plan.entries[decl_index].field;
            if !matches!(field.kind, FieldKind::Field) {
                break;
            }
            let expr = classify_parser_expr(&field.parser, argument_names, self.type_env)?;
            if literal_start_tokens(&expr).is_none() {
                break;
            }
            let field_conditions = anchor_conditions_from(&field.conditions);
            for entry in self.expr_first_entries(&expr)? {
                push_first_entry(&mut entries, entry.with_conditions(&field_conditions));
            }
            decl_index += 1;
            if !self.expr_nullable(&expr)? {
                break;
            }
        }
        Ok((entries, decl_index))
    }

    #[requires(!rule_name.is_empty())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|entries| entries.iter().all(|entry| !entry.tokens.is_empty())))]
    fn rule_first_entries(&self, rule_name: &str) -> Result<Vec<FirstEntry>> {
        if let Some(cached) = self.first_cache.borrow().get(rule_name) {
            return Ok(cached.clone());
        }
        if !self
            .first_visiting
            .borrow_mut()
            .insert(rule_name.to_owned())
        {
            // The DSL generates PEG parsers, so true left recursion (including through
            // nullable prefixes) is invalid. A cycle here must pass through a consumed
            // token before returning to this rule, so breaking it contributes no FIRST
            // token and keeps the memoized result exact rather than heuristic.
            return Ok(Vec::new());
        }
        let entries = if let Some(index) = self.rule_indices.get(rule_name).copied() {
            match &self.rules[index] {
                Rule::Terminal(terminal) => {
                    let rule = &terminal.parser;
                    let argument_names = rule.argument_name_set();
                    let expr = classify_parser_expr(&rule.parser, &argument_names, self.type_env)?;
                    self.expr_first_entries(&expr)?
                }
                Rule::Alias(rule) => {
                    let argument_names = rule.argument_name_set();
                    let expr = classify_parser_expr(&rule.parser, &argument_names, self.type_env)?;
                    self.expr_first_entries(&expr)?
                }
                Rule::Struct(rule) => {
                    let argument_names = rule.argument_name_set();
                    self.struct_first_entries(rule, &argument_names)?
                }
                Rule::Enum(rule) => self.enum_first_entries(rule)?,
            }
        } else {
            Vec::new()
        };
        self.first_visiting.borrow_mut().remove(rule_name);
        self.first_cache
            .borrow_mut()
            .insert(rule_name.to_owned(), entries.clone());
        Ok(entries)
    }

    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|entries| entries.iter().all(|entry| !entry.tokens.is_empty())))]
    fn struct_first_entries(
        &self,
        rule: &NodeRule,
        argument_names: &BTreeSet<String>,
    ) -> Result<Vec<FirstEntry>> {
        let mut entries = Vec::new();
        for field in &rule.fields {
            match field.kind {
                FieldKind::Field => {
                    let expr = classify_parser_expr(&field.parser, argument_names, self.type_env)?;
                    let conditions = anchor_conditions_from(&field.conditions);
                    for entry in self.expr_first_entries(&expr)? {
                        push_first_entry(&mut entries, entry.with_conditions(&conditions));
                    }
                    if !self.expr_nullable(&expr)? {
                        break;
                    }
                }
                FieldKind::Require | FieldKind::Computed | FieldKind::TempLet => {}
            }
        }
        Ok(entries)
    }

    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|entries| entries.iter().all(|entry| !entry.tokens.is_empty())))]
    fn enum_first_entries(&self, rule: &EnumRule) -> Result<Vec<FirstEntry>> {
        let mut entries = Vec::new();
        for branch in &rule.branches {
            let conditions = anchor_conditions_from(&branch.conditions);
            for entry in self.rule_first_entries(&unraw(&branch.name).to_string())? {
                push_first_entry(&mut entries, entry.with_conditions(&conditions));
            }
        }
        Ok(entries)
    }

    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|entries| entries.iter().all(|entry| !entry.tokens.is_empty())))]
    fn expr_first_entries(&self, expr: &RecoveryExpr) -> Result<Vec<FirstEntry>> {
        let mut entries = Vec::new();
        match expr {
            RecoveryExpr::Cmavo(cmavo) => {
                push_first_entry(&mut entries, first_entry(AnchorToken::cmavo(cmavo.clone())));
            }
            RecoveryExpr::Selmaho(selmaho) => {
                push_first_entry(
                    &mut entries,
                    first_entry(AnchorToken::selmaho(selmaho.clone())),
                );
            }
            RecoveryExpr::Opt(inner)
            | RecoveryExpr::Many(inner)
            | RecoveryExpr::Many1(inner)
            | RecoveryExpr::Boxed(inner)
            | RecoveryExpr::Arc(inner)
            | RecoveryExpr::Ignored(inner)
            | RecoveryExpr::WithFreeModifiers { inner, .. } => {
                // The feature gates only the trailing modifiers, not the inner parser.
                entries.extend(self.expr_first_entries(inner)?);
            }
            RecoveryExpr::Choice(alternatives) => {
                for alternative in alternatives {
                    for entry in self.expr_first_entries(alternative)? {
                        push_first_entry(&mut entries, entry);
                    }
                }
            }
            RecoveryExpr::Sequence(parts) => {
                for part in parts {
                    for entry in self.expr_first_entries(part)? {
                        push_first_entry(&mut entries, entry);
                    }
                    if !self.expr_nullable(part)? {
                        break;
                    }
                }
            }
            RecoveryExpr::Rule(rule) => {
                entries.extend(self.rule_first_entries(rule)?);
            }
            RecoveryExpr::WordCategory(_)
            | RecoveryExpr::Lookahead(_)
            | RecoveryExpr::Not(_)
            | RecoveryExpr::NotNextSelmaho(_)
            | RecoveryExpr::RelationWord
            | RecoveryExpr::Opaque(_) => {}
        }
        Ok(entries)
    }

    #[requires(true)]
    #[ensures(true)]
    fn expr_nullable(&self, expr: &RecoveryExpr) -> Result<bool> {
        Ok(match expr {
            RecoveryExpr::Opt(_) | RecoveryExpr::Many(_) => true,
            RecoveryExpr::Boxed(inner)
            | RecoveryExpr::Arc(inner)
            | RecoveryExpr::WithFreeModifiers { inner, .. }
            | RecoveryExpr::Ignored(inner)
            | RecoveryExpr::Many1(inner) => self.expr_nullable(inner)?,
            RecoveryExpr::Choice(alternatives) => {
                let mut nullable = false;
                for alternative in alternatives {
                    nullable |= self.expr_nullable(alternative)?;
                }
                nullable
            }
            RecoveryExpr::Sequence(parts) => {
                let mut nullable = true;
                for part in parts {
                    nullable &= self.expr_nullable(part)?;
                    if !nullable {
                        break;
                    }
                }
                nullable
            }
            RecoveryExpr::Lookahead(_) | RecoveryExpr::Not(_) | RecoveryExpr::NotNextSelmaho(_) => {
                true
            }
            RecoveryExpr::Rule(rule) => self.rule_nullable(rule)?,
            RecoveryExpr::Cmavo(_)
            | RecoveryExpr::Selmaho(_)
            | RecoveryExpr::WordCategory(_)
            | RecoveryExpr::RelationWord
            | RecoveryExpr::Opaque(_) => false,
        })
    }

    #[requires(!rule_name.is_empty())]
    #[ensures(true)]
    fn rule_nullable(&self, rule_name: &str) -> Result<bool> {
        if let Some(cached) = self.nullable_cache.borrow().get(rule_name) {
            return Ok(*cached);
        }
        if !self
            .nullable_visiting
            .borrow_mut()
            .insert(rule_name.to_owned())
        {
            // As with FIRST sets, a nullable cycle would imply PEG left recursion.
            // Generated grammar rules are non-left-recursive, so a recursive visit is
            // only a defensive guard and cannot make the current rule nullable.
            return Ok(false);
        }
        let nullable = if let Some(index) = self.rule_indices.get(rule_name).copied() {
            match &self.rules[index] {
                Rule::Terminal(terminal) => {
                    let rule = &terminal.parser;
                    let argument_names = rule.argument_name_set();
                    let expr = classify_parser_expr(&rule.parser, &argument_names, self.type_env)?;
                    self.expr_nullable(&expr)?
                }
                Rule::Alias(rule) => {
                    let argument_names = rule.argument_name_set();
                    let expr = classify_parser_expr(&rule.parser, &argument_names, self.type_env)?;
                    self.expr_nullable(&expr)?
                }
                Rule::Struct(rule) => {
                    let argument_names = rule.argument_name_set();
                    let mut nullable = true;
                    for field in &rule.fields {
                        if matches!(field.kind, FieldKind::Field) {
                            let expr = classify_parser_expr(
                                &field.parser,
                                &argument_names,
                                self.type_env,
                            )?;
                            nullable &= self.expr_nullable(&expr)?;
                            if !nullable {
                                break;
                            }
                        }
                    }
                    nullable
                }
                Rule::Enum(rule) => {
                    let mut nullable = false;
                    for branch in &rule.branches {
                        nullable |= self.rule_nullable(&unraw(&branch.name).to_string())?;
                    }
                    nullable
                }
            }
        } else {
            false
        };
        self.nullable_visiting.borrow_mut().remove(rule_name);
        self.nullable_cache
            .borrow_mut()
            .insert(rule_name.to_owned(), nullable);
        Ok(nullable)
    }

    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|containers| containers.iter().all(|container| !container.opener_tokens.is_empty() && !container.closer_tokens.is_empty())))]
    fn subtext_containers(&self) -> Result<Vec<SubtextContainerSpec>> {
        let mut containers = Vec::new();
        for rule in self.rules {
            let Rule::Struct(rule) = rule else {
                continue;
            };
            let argument_names = rule.argument_name_set();
            let plan = rule.field_plan();
            for (decl_index, entry) in plan.entries.iter().enumerate() {
                if !matches!(entry.field.kind, FieldKind::Field) {
                    continue;
                }
                let text_parser_index = entry
                    .parser_step_index
                    .expect("parsed field occupies a parser step");
                let expr =
                    classify_parser_expr(&entry.field.parser, &argument_names, self.type_env)?;
                if !expr_is_rule_reference(&expr, "text")
                    && !expr_is_rule_reference(&expr, "text_body")
                {
                    continue;
                }
                let Some((opener_field, opener_tokens)) =
                    previous_literal_field(&plan, &argument_names, decl_index, self.type_env)?
                else {
                    continue;
                };
                let Some((closer_field, closer_tokens)) =
                    next_literal_field(&plan, &argument_names, decl_index, self.type_env)?
                else {
                    continue;
                };
                containers.push(SubtextContainerSpec::new(
                    unraw(&rule.name).to_string(),
                    opener_field,
                    opener_tokens,
                    text_parser_index,
                    closer_field,
                    closer_tokens,
                ));
            }
        }
        Ok(containers)
    }
}

#[requires(true)]
#[ensures(true)]
fn expand_recovery_anchor_metadata(
    rules: &[Rule],
    type_env: &GrammarTypeEnv,
) -> Result<TokenStream2> {
    RecoveryAnchorAnalyzer::new(rules, type_env).expand_metadata()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|tokens| !tokens.is_empty()))]
fn literal_start_tokens(expr: &RecoveryExpr) -> Option<BTreeSet<AnchorToken>> {
    match expr {
        // A trailing guard consumes nothing. The receiver still supplies the
        // literal that recovery must find before the guard can apply.
        RecoveryExpr::Sequence(parts)
            if matches!(parts.as_slice(), [_, RecoveryExpr::NotNextSelmaho(_)]) =>
        {
            literal_start_tokens(&parts[0])
        }
        RecoveryExpr::Cmavo(cmavo) => Some(BTreeSet::from([AnchorToken::cmavo(cmavo.clone())])),
        RecoveryExpr::Selmaho(selmaho) => {
            Some(BTreeSet::from([AnchorToken::selmaho(selmaho.clone())]))
        }
        RecoveryExpr::Opt(inner)
        | RecoveryExpr::Boxed(inner)
        | RecoveryExpr::Arc(inner)
        | RecoveryExpr::WithFreeModifiers { inner, .. }
        | RecoveryExpr::Ignored(inner) => literal_start_tokens(inner),
        RecoveryExpr::Choice(alternatives) => {
            let mut tokens = BTreeSet::new();
            for alternative in alternatives {
                if let Some(alternative_tokens) = literal_start_tokens(alternative) {
                    tokens.extend(alternative_tokens);
                }
            }
            (!tokens.is_empty()).then_some(tokens)
        }
        RecoveryExpr::Many(_)
        | RecoveryExpr::Many1(_)
        | RecoveryExpr::Lookahead(_)
        | RecoveryExpr::Not(_)
        | RecoveryExpr::NotNextSelmaho(_)
        | RecoveryExpr::Sequence(_)
        | RecoveryExpr::WordCategory(_)
        | RecoveryExpr::RelationWord
        | RecoveryExpr::Rule(_)
        | RecoveryExpr::Opaque(_) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn anchor_origin_for_non_literal_expr(expr: &RecoveryExpr) -> AnchorRunOrigin {
    match expr {
        RecoveryExpr::Boxed(inner)
        | RecoveryExpr::Arc(inner)
        | RecoveryExpr::WithFreeModifiers { inner, .. }
        | RecoveryExpr::Ignored(inner) => anchor_origin_for_non_literal_expr(inner),
        RecoveryExpr::Sequence(parts) => {
            let mut consuming = parts.iter().filter(|part| {
                !matches!(
                    part,
                    RecoveryExpr::Lookahead(_)
                        | RecoveryExpr::Not(_)
                        | RecoveryExpr::NotNextSelmaho(_)
                )
            });
            match (consuming.next(), consuming.next()) {
                (Some(inner), None) => anchor_origin_for_non_literal_expr(inner),
                _ => AnchorRunOrigin::FieldFirst,
            }
        }
        RecoveryExpr::Many(_) | RecoveryExpr::Many1(_) => AnchorRunOrigin::RepetitionElementFirst,
        _ => AnchorRunOrigin::FieldFirst,
    }
}

#[requires(true)]
#[ensures(true)]
fn expr_is_rule_reference(expr: &RecoveryExpr, rule_name: &str) -> ::core::primitive::bool {
    match expr {
        RecoveryExpr::Rule(rule) => rule == rule_name,
        RecoveryExpr::Boxed(inner)
        | RecoveryExpr::Arc(inner)
        | RecoveryExpr::WithFreeModifiers { inner, .. }
        | RecoveryExpr::Ignored(inner)
        | RecoveryExpr::Opt(inner) => expr_is_rule_reference(inner, rule_name),
        _ => false,
    }
}

#[requires(true)]
#[ensures(ret.iter().all(|condition| !condition.feature.is_empty()))]
fn anchor_conditions_from(conditions: &[Condition]) -> Vec<AnchorCondition> {
    conditions
        .iter()
        .map(AnchorCondition::from_condition)
        .collect()
}

#[requires(true)]
#[ensures(ret.len() >= base.len())]
fn combine_anchor_conditions(
    base: &[AnchorCondition],
    additional: &[AnchorCondition],
) -> Vec<AnchorCondition> {
    let mut conditions = base.to_vec();
    for condition in additional {
        if !conditions.contains(condition) {
            conditions.push(condition.clone());
        }
    }
    conditions
}

#[requires(true)]
#[ensures(!ret.tokens.is_empty())]
fn first_entry(token: AnchorToken) -> FirstEntry {
    FirstEntry::new(BTreeSet::from([token]), Vec::new())
}

#[requires(!entry.tokens.is_empty())]
#[ensures(entries.iter().all(|entry| !entry.tokens.is_empty()))]
fn push_first_entry(entries: &mut Vec<FirstEntry>, entry: FirstEntry) {
    let existing_index = entries
        .iter()
        .position(|existing| existing.conditions == entry.conditions);
    let entry = entry.into_data();
    if let Some(existing_index) = existing_index {
        let existing = entries.remove(existing_index).into_data();
        let mut tokens = existing.tokens;
        tokens.extend(entry.tokens);
        entries.insert(
            existing_index,
            FirstEntry::from_data(data!(FirstEntry {
                tokens,
                conditions: existing.conditions,
            })),
        );
    } else {
        entries.push(FirstEntry::from_data(entry));
    }
}

#[requires(!tokens.is_empty())]
#[ensures(runs.iter().all(|run| !run.start_tokens.is_empty()))]
fn push_anchor_run(
    runs: &mut Vec<AnchorRunSpec>,
    tokens: BTreeSet<AnchorToken>,
    resume_field: usize,
    origin: AnchorRunOrigin,
    boundary_resync: bool,
    conditions: Vec<AnchorCondition>,
) {
    let existing_index = runs.iter().position(|existing| {
        existing.resume_field == resume_field
            && existing.origin == origin
            && existing.boundary_resync == boundary_resync
            && existing.conditions == conditions
    });
    if let Some(existing_index) = existing_index {
        let existing = runs.remove(existing_index).into_data();
        let mut start_tokens = existing.start_tokens;
        start_tokens.extend(tokens);
        runs.insert(
            existing_index,
            AnchorRunSpec::from_data(data!(AnchorRunSpec {
                start_tokens,
                resume_field: existing.resume_field,
                origin: existing.origin,
                boundary_resync: existing.boundary_resync,
                conditions: existing.conditions,
            })),
        );
    } else {
        runs.push(AnchorRunSpec::new(
            tokens,
            resume_field,
            origin,
            boundary_resync,
            conditions,
        ));
    }
}

#[requires(before_decl_index <= plan.entries.len())]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|value| value.as_ref().is_none_or(|(_, tokens)| !tokens.is_empty())))]
fn previous_literal_field(
    plan: &NodeRuleFieldPlan<'_>,
    argument_names: &BTreeSet<String>,
    before_decl_index: usize,
    type_env: &GrammarTypeEnv,
) -> Result<Option<(usize, BTreeSet<AnchorToken>)>> {
    for decl_index in (0..before_decl_index).rev() {
        let entry = &plan.entries[decl_index];
        if !matches!(entry.field.kind, FieldKind::Field) {
            continue;
        }
        let parser_index = entry
            .parser_step_index
            .expect("parsed field occupies a parser step");
        let expr = classify_parser_expr(&entry.field.parser, argument_names, type_env)?;
        if let Some(tokens) = literal_start_tokens(&expr) {
            return Ok(Some((parser_index, tokens)));
        }
    }
    Ok(None)
}

#[requires(after_decl_index < plan.entries.len())]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|value| value.as_ref().is_none_or(|(_, tokens)| !tokens.is_empty())))]
fn next_literal_field(
    plan: &NodeRuleFieldPlan<'_>,
    argument_names: &BTreeSet<String>,
    after_decl_index: usize,
    type_env: &GrammarTypeEnv,
) -> Result<Option<(usize, BTreeSet<AnchorToken>)>> {
    for entry in plan.entries.iter().skip(after_decl_index + 1) {
        if !matches!(entry.field.kind, FieldKind::Field) {
            continue;
        }
        let parser_index = entry
            .parser_step_index
            .expect("parsed field occupies a parser step");
        let expr = classify_parser_expr(&entry.field.parser, argument_names, type_env)?;
        if let Some(tokens) = literal_start_tokens(&expr) {
            return Ok(Some((parser_index, tokens)));
        }
    }
    Ok(None)
}

#[requires(true)]
#[ensures(true)]
fn expand_anchor_token_slice(tokens: &BTreeSet<AnchorToken>) -> Result<TokenStream2> {
    let tokens = tokens
        .iter()
        .map(AnchorToken::expand)
        .collect::<Result<Vec<_>>>()?;
    Ok(quote!(&[#(#tokens),*]))
}

#[requires(true)]
#[ensures(true)]
fn expand_anchor_condition_slice(conditions: &[AnchorCondition]) -> Result<TokenStream2> {
    let conditions = conditions
        .iter()
        .map(AnchorCondition::expand)
        .collect::<Result<Vec<_>>>()?;
    Ok(quote!(&[#(#conditions),*]))
}

#[cfg(test)]
mod tests {
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_schema_keeps_model_fields_out_of_parser_metadata() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote::quote! {
            model;
            env SyntaxGrammarEnv;
            strict_parsers;
            /// One opaque replacement unit.
            terminal "replacement phrase" text_replacement_free_modifier = word_category(ReplacementQuote).wf().project(project_strict, project_recovered, text_replacement_free_modifier) => enum {
                /// The full replacement retains both markers.
                full_text_replacement_free_modifier -> struct {
                    /// The opening marker.
                    field lohai <- cmavo(Lohai);
                    /// The closing marker.
                    field lehai <- cmavo(Lehai);
                },
            }
        }).expect("terminal grammar");
        assert_eq!(grammar.rules.len(), 1);
        let env = GrammarTypeEnv::new(&grammar.recursive, &grammar.rules);
        assert!(
            !env.rule_known_for_recovery("full_text_replacement_free_modifier", &BTreeSet::new())
        );
        let anchors = RecoveryAnchorAnalyzer::new(&grammar.rules, &env);
        assert!(
            anchors
                .rule_first_entries("text_replacement_free_modifier")
                .unwrap()
                .is_empty()
        );
        assert!(
            !anchors
                .rule_nullable("text_replacement_free_modifier")
                .unwrap()
        );
        assert!(
            anchors
                .field_anchor_specs(&grammar.rules[0])
                .unwrap()
                .is_empty()
        );
        let metadata = grammar.rules[0].expand_metadata(&env).unwrap().to_string();
        assert!(metadata.contains("kind : \"terminal\""), "{metadata}");
        assert!(metadata.contains("SyntaxGrammarRecoveryExpr :: WordCategory (crate :: SyntaxWordCategory :: ReplacementQuote)"), "{metadata}");
        assert!(!metadata.contains("full_text_replacement_free_modifier"));
        let expanded = grammar.expand().to_string();
        assert!(!expanded.contains("compile_error"), "{expanded}");
        assert!(expanded.contains("pub lohai : Token"));
        assert!(expanded.contains("pub lehai : Token"));
        assert!(!expanded.contains("fn full_text_replacement_free_modifier_parser"));
        assert!(expanded.contains("generated_runtime :: word_category"));
        assert!(metadata.contains("WithFreeModifiers"), "{metadata}");
        assert!(expanded.contains("map (project_strict)"), "{expanded}");
        assert!(expanded.contains("map (project_recovered)"), "{expanded}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_schema_rejects_an_empty_model_and_name_collisions() {
        assert!(
            syn::parse2::<SyntaxGrammar>(quote::quote! {
                terminal "quote" quote = word_category(ReplacementQuote) => enum {}
            })
            .is_err()
        );
        let result = syn::parse2::<SyntaxGrammar>(quote::quote! {
            terminal "quote" quote = word_category(ReplacementQuote) => enum {
                /// A marker.
                marker -> struct { field word <- cmavo(Lohai); },
            }
            rule "marker" marker -> struct { field word <- cmavo(Lohai); }
        });
        assert!(
            result.is_err(),
            "a terminal model name cannot hide a grammar rule"
        );
    }

    use super::*;
    use quote::quote;

    #[requires(true)]
    #[ensures(true)]
    fn generated_tree_model_items(expanded: TokenStream2) -> Vec<syn::Item> {
        let expanded = syn::parse2::<syn::File>(expanded)
            .expect("successful grammar expansion must be valid Rust syntax");
        let tree_model = expanded
            .items
            .into_iter()
            .find_map(|item| match item {
                syn::Item::Macro(item)
                    if item
                        .mac
                        .path
                        .segments
                        .last()
                        .is_some_and(|segment| unraw(&segment.ident) == "tree_model") =>
                {
                    Some(item.mac.tokens)
                }
                _ => None,
            })
            .expect("generated grammar expansion contains a tree-model macro");
        syn::parse2::<syn::File>(tree_model)
            .expect("generated tree-model contents must be valid Rust items")
            .items
    }

    /// The variant names of the generated enum `name`, in declaration order.
    #[requires(!name.is_empty())]
    #[ensures(!ret.is_empty())]
    fn generated_enum_variants(expanded: TokenStream2, name: &str) -> Vec<String> {
        generated_tree_model_items(expanded)
            .into_iter()
            .find_map(|item| match item {
                syn::Item::Enum(item) if unraw(&item.ident) == name => Some(item),
                _ => None,
            })
            .expect("requested generated enum is present")
            .variants
            .iter()
            .map(|variant| unraw(&variant.ident).to_string())
            .collect()
    }

    /// The text of the generated function `name` in `expanded`, up to the next generated function.
    #[requires(!name.is_empty())]
    #[ensures(ret.starts_with("fn "))]
    fn generated_function_text<'a>(expanded: &'a str, name: &str) -> &'a str {
        let start = expanded
            .find(&format!("fn {name} <"))
            .unwrap_or_else(|| panic!("generated function `{name}` is present: {expanded}"));
        let rest = &expanded[start..];
        let end = rest[1..].find("fn ").map_or(rest.len(), |end| end + 1);
        &rest[..end]
    }

    #[requires(!name.is_empty())]
    #[ensures(unraw(&ret.ident) == name)]
    fn generated_struct(expanded: TokenStream2, name: &str) -> syn::ItemStruct {
        generated_tree_model_items(expanded)
            .into_iter()
            .find_map(|item| match item {
                syn::Item::Struct(item) if unraw(&item.ident) == name => Some(item),
                _ => None,
            })
            .expect("requested generated struct is present")
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_field_model_accepts_only_outer_attributes() {
        let inner = GeneratedFieldModel::try_from_data(data!(GeneratedFieldModel {
            attrs: vec![syn::parse_quote!(#![doc = "bad"])],
            name: syn::parse_quote!(field),
            ty: syn::parse_quote!(Token),
        }));
        assert!(inner.is_err());

        let outer = GeneratedFieldModel::try_from_data(data!(GeneratedFieldModel {
            attrs: vec![syn::parse_quote!(#[doc = "ok"])],
            name: syn::parse_quote!(field),
            ty: syn::parse_quote!(Token),
        }));
        assert!(outer.is_ok());
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn type_token_comparison_normalizes_paths_without_erasing_reference_mutability() {
        assert!(type_token_streams_match(
            &quote!(std::vec::Vec<Option<Token>>),
            &quote!(Vec<Option<Token>>),
        ));
        assert!(type_token_streams_match(
            &quote!(Option<std::vec::Vec<Token>>),
            &quote!(Option<Vec<Token>>),
        ));
        assert!(!type_token_streams_match(
            &quote!(&Token),
            &quote!(&mut Token),
        ));
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn type_keys_keep_raw_keywords_and_macro_arguments() {
        for (literal, constant) in [
            (quote!(Flag<{ true }>), quote!(Flag<{ r#true }>)),
            (quote!(Flag<{ false }>), quote!(Flag<{ r#false }>)),
            (quote!(Flag<true>), quote!(Flag<r#true>)),
            (
                quote!(Flag<{ value!(name) }>),
                quote!(Flag<{ value!(r#name) }>),
            ),
        ] {
            assert!(!type_token_streams_match(&literal, &constant));
        }
        assert_eq!(compact_tokens(quote!(value!(r#name))), "value!(r#name)");
        assert_eq!(compact_tokens(quote!(r#true)), "r#true");
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_build_blocks() {
        let result = syn::parse2::<SyntaxGrammar>(quote! {
            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
                build |token| ItemSyntax { token };
            }
        });

        let error = match result {
            Ok(_) => panic!("build blocks must be rejected"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("expected `field`, `let`, `assert`, or `warn_if`"),
            "unexpected error: {error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_does_not_support_recovered_build_blocks() {
        let result = syn::parse2::<SyntaxGrammar>(quote! {
            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
                recovered_build |token| ItemSyntax { token };
            }
        });

        assert!(
            result.is_err(),
            "recovered_build blocks must be unsupported"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_old_node_and_product_rules() {
        let node_result = syn::parse2::<SyntaxGrammar>(quote! {
            node item -> ItemSyntax {
                fields {
                    /// The computed `token` component retained by the `item` syntax node.
                    field token = cmavo(Be);
                }
            }
        });
        let product_result = syn::parse2::<SyntaxGrammar>(quote! {
            product item -> ItemSyntax {
                fields {
                    /// The computed `token` component retained by the `item` syntax node.
                    field token = cmavo(Be);
                }
            }
        });

        for result in [node_result, product_result] {
            let error = match result {
                Ok(_) => panic!("old type-bearing rules must be rejected"),
                Err(error) => error,
            };
            assert!(
                error
                    .to_string()
                    .contains("expected `recursive`, `alias`, `terminal`, or `rule`"),
                "unexpected error: {error}"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_old_struct_body_forms() {
        let old_fields = syn::parse2::<SyntaxGrammar>(quote! {
            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                fields {
                    /// The computed `token` component retained by the `item` syntax node.
                    field token = cmavo(Be);
                }
            }
        });
        let old_default = syn::parse2::<SyntaxGrammar>(quote! {
            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                default token = cmavo(Be);
            }
        });
        let old_scratch = syn::parse2::<SyntaxGrammar>(quote! {
            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                scratch token = cmavo(Be);
            }
        });
        let old_construct = syn::parse2::<SyntaxGrammar>(quote! {
            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                construct variant Item;
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }
        });

        for result in [old_fields, old_default, old_scratch, old_construct] {
            let error = match result {
                Ok(_) => panic!("old struct-body form must be rejected"),
                Err(error) => error,
            };
            assert!(
                error
                    .to_string()
                    .contains("expected `field`, `let`, `assert`, or `warn_if`"),
                "unexpected error: {error}"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_old_typed_alias_rules() {
        let result = syn::parse2::<SyntaxGrammar>(quote! {
            alias item_alias(item) -> ItemSyntax {
                item;
            }
        });

        let error = match result {
            Ok(_) => panic!("old typed alias rules must be rejected"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("alias rules must use `alias \"context\" name = parser;`"),
            "unexpected error: {error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_alias_bodies() {
        let result = syn::parse2::<SyntaxGrammar>(quote! {
            alias "item" item_alias {
                assert !cmavo(Bo);
                item;
            }
        });

        let error = match result {
            Ok(_) => panic!("alias body rules must be rejected"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("alias rules must use `=`"),
            "unexpected error: {error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_duplicate_recursive_blocks() {
        let result = syn::parse2::<SyntaxGrammar>(quote! {
            recursive {
                item: ItemSyntax;
            }

            recursive {
                other_item: OtherItemSyntax;
            }
        });

        let error = match result {
            Ok(_) => panic!("duplicate recursive blocks must be rejected"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("duplicate `recursive` block"),
            "unexpected error: {error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_duplicate_recursive_names() {
        let result = syn::parse2::<SyntaxGrammar>(quote! {
            recursive {
                item: ItemSyntax;
                item: OtherItemSyntax;
            }
        });

        let error = match result {
            Ok(_) => panic!("duplicate recursive declarations must be rejected"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("duplicate recursive rule declaration"),
            "unexpected error: {error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_duplicate_rule_names() {
        let result = syn::parse2::<SyntaxGrammar>(quote! {
            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }

            alias "item alias" item = cmavo(Bo);
        });

        let error = match result {
            Ok(_) => panic!("duplicate rule declarations must be rejected"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("duplicate grammar rule declaration"),
            "unexpected error: {error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_accepts_vector_parser_method_suffixes() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            env SyntaxGrammarEnv;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `tokens` component retained by the `item` syntax node.
                field tokens <- [one_or_more cmavo(Be)].wf();
            }
        })
        .expect("vector parser method suffix parses");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("SyntaxGrammarRecoveryExpr :: WithFreeModifiers"),
            "vector `.wf()` should be represented as a normal parser suffix: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_accepts_feature_controlled_free_modifier_suffixes() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            env SyntaxGrammarEnv;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The token and its feature-controlled free-modifier slot.
                field token <- cmavo(Be).wf_when(UnrestrictedFree);
            }
        })
        .expect("feature-controlled free-modifier suffix parses");

        let expanded = grammar.expand().to_string();
        let feature_condition_count = expanded
            .matches("feature : :: jbotci_dialect :: DialectFeature :: UnrestrictedFree")
            .count();
        assert!(
            expanded.contains("cmavo(Be).wf_when(UnrestrictedFree)")
                && expanded.contains("SyntaxGrammarRecoveryExpr :: WithFreeModifiers")
                && expanded.contains("condition : Some")
                && feature_condition_count == 1,
            "`.wf_when(feature)` must keep its feature condition only on the modifier boundary: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_chain_requires_link_element_field() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }

            /// Syntax model for link parsed by the `link` grammar rule.
            rule "link" link -> struct {
                /// The source-ordered `connector` component retained by the `link` syntax node.
                field connector <- cmavo(Bo);
                /// The source-ordered `item` component retained by the `link` syntax node.
                field item <- item;
            }

            /// Syntax model for chain parsed by the `chain` grammar rule.
            rule "chain" chain -> struct {
                /// The source-ordered `run` component retained by the `chain` syntax node.
                field run <- chain(first: item, zero_or_more: link, element: missing);
            }
        })
        .expect("grammar tokens parse before model expansion");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains("cannot infer generated model field type"),
            "bad chain element fields should fail during generated model expansion: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn enum_branch_prefers_same_named_parser_argument_over_rule() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            recursive {
                free_modifier: FreeModifierSyntax;
                item: ItemSyntax;
            }
            /// A free modifier for the test grammar.
            rule "free modifier" free_modifier -> struct {
                /// The token in the test free modifier.
                field token <- cmavo(Be);
            }


            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item(item) -> struct {
                /// The source-ordered `inner` component retained by the `item` syntax node.
                field inner <- item;
            }

            /// Syntax model for wrapper parsed by the `wrapper` grammar rule.
            rule "wrapper" wrapper(item) -> enum {
                /// The `item` alternative of wrapper.
                item,
            }
        })
        .expect("grammar parses before expansion");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("item . clone () . map"),
            "enum branch should wrap the parser argument: {expanded}"
        );
        assert!(
            expanded.contains("WrapperSyntax :: Item (:: std :: sync :: Arc :: new (item))"),
            "enum branch should construct the wrapper from the parser argument: {expanded}"
        );
    }

    /// A positive assertion inside a vector is a probe like any other: both the strict and the
    /// recovered generators pass the probed construct's label to `lookahead`.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn vector_assertions_pass_the_construct_label_to_lookahead() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }

            /// Syntax model for token list parsed by the `token_list` grammar rule.
            rule "token list" token_list -> struct {
                /// The source-ordered `tokens` component retained by the `token_list` syntax node.
                field tokens <- [
                    assert item;
                    cmavo(Be);
                    assert cmavo(Bo);
                    cmavo(Bo);
                ];
            }
        })
        .expect("grammar parses before expansion");

        let expanded = grammar.expand().to_string();
        assert!(
            !expanded.contains("compile_error"),
            "the grammar expands: {expanded}"
        );
        let calls = expanded
            .match_indices("generated_runtime :: lookahead (")
            .map(|(start, _)| {
                // The call's arguments run to the matching closing parenthesis.
                let arguments = &expanded[start + "generated_runtime :: lookahead (".len()..];
                let mut depth = 1usize;
                let end = arguments
                    .char_indices()
                    .find(|(_, character)| {
                        match character {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        depth == 0
                    })
                    .map(|(index, _)| index)
                    .expect("the lookahead call is closed");
                arguments[..end].to_owned()
            })
            .collect::<Vec<_>>();
        let labelled = calls
            .iter()
            .filter(|arguments| arguments.ends_with(", Some (\"item\")"))
            .count();
        let unlabelled = calls
            .iter()
            .filter(|arguments| arguments.ends_with(", None"))
            .count();
        assert_eq!(
            labelled + unlabelled,
            calls.len(),
            "every lookahead call passes a construct label: {calls:#?}"
        );
        let recovered = expanded
            .find("fn recovered_token_list_parser")
            .expect("the recovered parser is generated");
        let strict_labelled = expanded[..recovered].matches(", Some (\"item\")").count();
        let recovered_labelled = expanded[recovered..].matches(", Some (\"item\")").count();
        assert!(
            strict_labelled >= 1 && recovered_labelled >= 1,
            "the strict and the recovered generators both label the probe: {expanded}"
        );
        assert!(
            unlabelled >= 2,
            "an unlabelled probe passes None: {calls:#?}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_single_field_structs_are_newtypes() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }
        })
        .expect("grammar parses before expansion");

        let expanded = grammar.expand();
        let expanded_text = expanded.to_string();
        let item = generated_struct(expanded, "ItemSyntax");
        let syn::Fields::Unnamed(fields) = &item.fields else {
            panic!("single-field generated structs must be tuple newtypes")
        };
        assert_eq!(fields.unnamed.len(), 1);
        let field = fields
            .unnamed
            .first()
            .expect("tuple-newtype field count was checked");
        assert!(matches!(field.vis, syn::Visibility::Public(_)));
        assert!(type_token_streams_match(
            &field.ty.to_token_stream(),
            &quote!(Token),
        ));
        let docs = field
            .attrs
            .iter()
            .filter_map(|attr| {
                if let Meta::NameValue(name_value) = &attr.meta
                    && name_value.path.is_ident("doc")
                    && let Expr::Lit(expr) = &name_value.value
                    && let Lit::Str(doc) = &expr.lit
                {
                    Some(doc.value())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            docs.len(),
            1,
            "generated tuple-newtype field retains its documentation"
        );
        assert_eq!(
            docs[0].trim(),
            "The source-ordered `token` component retained by the `item` syntax node."
        );

        assert!(
            expanded_text.contains("ItemSyntax (token)"),
            "single-field generated struct parser should construct a newtype: {expanded_text}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_enum_has_variant_arms_without_a_global_true_marker() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }

            /// Syntax model for choice parsed by the `choice` grammar rule.
            rule "choice" choice -> enum {
                /// The `item` alternative of choice.
                item,
            }
        })
        .expect("grammar parses");
        let expanded = grammar.expand();
        let text = expanded.to_string();
        assert!(
            !text.contains("compile_error"),
            "the grammar expands: {text}"
        );
        let items = generated_tree_model_items(expanded);
        let mut saw_struct = false;
        let mut saw_enum = false;
        for item in &items {
            match item {
                syn::Item::Struct(item) => {
                    let (whole_true, variant_arm) = generated_invariant_shape(&item.attrs);
                    assert!(
                        whole_true && !variant_arm,
                        "generated struct `{}` keeps the sole true marker",
                        item.ident
                    );
                    saw_struct = true;
                }
                syn::Item::Enum(item) => {
                    let (whole_true, variant_arm) = generated_invariant_shape(&item.attrs);
                    assert!(
                        !whole_true && variant_arm,
                        "generated enum `{}` has variant arms and no global true marker",
                        item.ident
                    );
                    saw_enum = true;
                }
                _ => {}
            }
        }
        assert!(saw_struct, "the grammar generates a struct");
        assert!(saw_enum, "the grammar generates an enum");
    }

    /// `true` is a whole-item marker. A token stream that contains `=>` is a variant arm.
    #[requires(true)]
    #[ensures(true)]
    fn generated_invariant_shape(attrs: &[syn::Attribute]) -> (bool, bool) {
        let mut whole_true = false;
        let mut variant_arm = false;
        for attr in attrs {
            let Some(name) = bityzba_contract_syntax::bityzba_attribute_name(attr.path()) else {
                continue;
            };
            if name != "invariant" && name != "expensive_invariant" {
                continue;
            }
            let syn::Meta::List(list) = &attr.meta else {
                continue;
            };
            let text = list.tokens.to_string();
            if text.contains("=>") {
                variant_arm = true;
            } else if text.trim() == "true" {
                whole_true = true;
            }
        }
        (whole_true, variant_arm)
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn grammar_rejects_duplicate_generated_enum_variants() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }

            /// Syntax model for choice parsed by the `choice` grammar rule.
            rule "choice" choice -> enum {
                /// The `item` alternative of choice.
                item,
                /// The `item` alternative of choice.
                item,
            }
        })
        .expect("grammar parses before generated model expansion");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("cannot generate enum variant")
                && expanded.contains("generated model ownership must be one rule per enum variant"),
            "unexpected expansion: {expanded}"
        );
    }

    /// The rules that the splice tests share: `leaf` is an enum rule whose second branch exists
    /// only under a feature, and `own_item` is a struct rule. `extra_recursive` declares more
    /// recursive parsers next to `item`.
    #[requires(true)]
    #[ensures(true)]
    fn splice_test_rules(extra_recursive: TokenStream2) -> TokenStream2 {
        quote! {
            recursive {
                free_modifier: FreeModifierSyntax;
                item: ItemSyntax;
                #extra_recursive
            }
            /// A free modifier for the test grammar.
            rule "free modifier" free_modifier -> struct {
                /// The token in the test free modifier.
                field token <- cmavo(Be);
            }


            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }

            /// Syntax model for own item parsed by the `own_item` grammar rule.
            rule "own item" own_item -> struct {
                /// The source-ordered `token` component retained by the `own_item` syntax node.
                field token <- cmavo(Bo);
            }

            /// Syntax model for leaf first parsed by the `leaf_first` grammar rule.
            rule "leaf first" leaf_first -> struct {
                /// The source-ordered `token` component retained by the `leaf_first` syntax node.
                field token <- selmaho(Fa);
            }

            /// Syntax model for leaf second parsed by the `leaf_second` grammar rule.
            rule "leaf second" leaf_second(item) -> struct {
                /// The source-ordered `inner` component retained by the `leaf_second` syntax node.
                field inner <- arc(item);
            }

            /// Syntax model for leaf parsed by the `leaf` grammar rule.
            rule "leaf" leaf(item) -> enum {
                /// The first leaf.
                leaf_first,
                /// The second leaf, which exists only under `Cbm`.
                when feature(Cbm) leaf_second,
            }
        }
    }

    /// Expands a grammar with the shared splice test rules, the given extra rules, and strict,
    /// recovery-checkpoint and recovered parsers.
    #[requires(true)]
    #[ensures(true)]
    fn expand_splice_test_grammar(rules: TokenStream2) -> TokenStream2 {
        expand_splice_test_grammar_with_recursive(TokenStream2::new(), rules)
    }

    #[requires(true)]
    #[ensures(true)]
    fn expand_splice_test_grammar_with_recursive(
        extra_recursive: TokenStream2,
        rules: TokenStream2,
    ) -> TokenStream2 {
        let shared = splice_test_rules(extra_recursive);
        syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;
            #shared
            #rules
        })
        .map_or_else(syn::Error::into_compile_error, |grammar| grammar.expand())
    }

    /// The rules that splice `leaf`: `parent` next to a branch of its own, and `outer` through
    /// `parent` under a condition of its own.
    #[requires(true)]
    #[ensures(true)]
    fn spliced_rules() -> TokenStream2 {
        quote! {
            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent(item) -> enum {
                /// The branch of the parent's own.
                own_item,
                // The leaves.
                splice leaf,
            }

            /// Syntax model for outer parsed by the `outer` grammar rule.
            rule "outer" outer(item) -> enum {
                when feature(Exp) splice parent,
            }
        }
    }

    /// A splice is exactly the spliced branches written out by hand: the model, the metadata, the
    /// recovery anchors and the strict, recovery-checkpoint and recovered parsers all expand to the
    /// same tokens. The splicing conditions come first, and the spliced branch keeps its own.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_expands_exactly_like_the_written_out_branches() {
        let spliced = expand_splice_test_grammar(spliced_rules()).to_string();
        let written_out = expand_splice_test_grammar(quote! {
            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent(item) -> enum {
                /// The branch of the parent's own.
                own_item,
                /// The first leaf.
                leaf_first,
                /// The second leaf, which exists only under `Cbm`.
                when feature(Cbm) leaf_second,
            }

            /// Syntax model for outer parsed by the `outer` grammar rule.
            rule "outer" outer(item) -> enum {
                /// The branch of the parent's own.
                when feature(Exp) own_item,
                /// The first leaf.
                when feature(Exp) leaf_first,
                /// The second leaf, which exists only under `Cbm`.
                when feature(Exp) when feature(Cbm) leaf_second,
            }
        })
        .to_string();
        assert!(
            !spliced.contains("compile_error"),
            "the spliced grammar expands: {spliced}"
        );
        assert_eq!(spliced, written_out);
    }

    /// The spliced enum gets the leaf variants directly, with no wrapper variant for `leaf`, and its
    /// parsers parse each leaf directly. `leaf` stays a rule with its own enum and parsers, so other
    /// rules can still call it by name.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_copies_variants_and_keeps_the_spliced_rule() {
        let expanded = expand_splice_test_grammar(spliced_rules());
        let text = expanded.to_string();
        assert!(
            !text.contains("compile_error"),
            "the grammar expands: {text}"
        );
        assert_eq!(
            generated_enum_variants(expanded.clone(), "ParentSyntax"),
            ["OwnItem", "LeafFirst", "LeafSecond"],
        );
        assert_eq!(
            generated_enum_variants(expanded.clone(), "OuterSyntax"),
            ["OwnItem", "LeafFirst", "LeafSecond"],
        );
        assert_eq!(
            generated_enum_variants(expanded, "LeafSyntax"),
            ["LeafFirst", "LeafSecond"],
        );
        for parser in [
            "strict_parent_parser",
            "recovery_checkpoint_strict_parent_parser",
            "recovered_parent_parser",
        ] {
            let parser = generated_function_text(&text, parser);
            assert!(
                parser.contains("leaf_first_parser") && parser.contains("leaf_second_parser"),
                "`{parser}` parses each spliced leaf directly",
            );
            assert!(
                !parser.contains("_leaf_parser"),
                "`{parser}` does not delegate to the parser of `leaf`",
            );
            assert!(
                parser.contains("ParentSyntax :: LeafFirst (")
                    && parser.contains("ParentSyntax :: LeafSecond ("),
                "`{parser}` builds the spliced variants of its own enum",
            );
        }
        for parser in [
            "strict_leaf_parser",
            "recovery_checkpoint_strict_leaf_parser",
            "recovered_leaf_parser",
        ] {
            generated_function_text(&text, parser);
        }
        assert!(text.contains("\"leaf\" => Some (& SYNTAX_GRAMMAR_RULES"));
    }

    /// A spliced arm keeps its own feature gate, and a condition on the `splice` entry gates every
    /// spliced arm, in the strict and the recovered parsers and in the rule metadata.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_keeps_feature_gates_of_spliced_arms() {
        let text = expand_splice_test_grammar(spliced_rules()).to_string();
        let cbm = "choice_feature_cons (& [:: jbotci_dialect :: DialectFeatureCondition { feature : :: jbotci_dialect :: DialectFeature :: Cbm , negated : false , }] ,";
        let exp_cbm = "choice_feature_cons (& [:: jbotci_dialect :: DialectFeatureCondition { feature : :: jbotci_dialect :: DialectFeature :: Exp , negated : false , } , \
                       :: jbotci_dialect :: DialectFeatureCondition { feature : :: jbotci_dialect :: DialectFeature :: Cbm , negated : false , }] ,";
        let exp = "choice_feature_cons (& [:: jbotci_dialect :: DialectFeatureCondition { feature : :: jbotci_dialect :: DialectFeature :: Exp , negated : false , }] ,";
        for parser in ["strict_parent_parser", "recovered_parent_parser"] {
            let parser_text = generated_function_text(&text, parser);
            assert_eq!(
                parser_text.matches(cbm).count(),
                1,
                "{parser}: {parser_text}"
            );
            assert!(
                !parser_text.contains(":: jbotci_dialect :: DialectFeature :: Exp"),
                "{parser}"
            );
        }
        for parser in ["strict_outer_parser", "recovered_outer_parser"] {
            let parser_text = generated_function_text(&text, parser);
            assert_eq!(
                parser_text.matches(exp).count(),
                2,
                "{parser}: {parser_text}"
            );
            assert_eq!(
                parser_text.matches(exp_cbm).count(),
                1,
                "{parser}: {parser_text}"
            );
        }
        let outer_metadata = &text[text
            .find("SyntaxGrammarRule { kind : \"enum\" , name : \"outer\"")
            .expect("outer metadata is present")..];
        let outer_metadata = &outer_metadata[..outer_metadata[1..]
            .find("SyntaxGrammarRule {")
            .map_or(outer_metadata.len(), |offset| offset + 1)];
        assert!(
            outer_metadata.contains(
                "name : \"leaf_second\" , parser : \"leaf_second\" , recovery : \
                 SyntaxGrammarRecoveryExpr :: Rule (\"leaf_second\") , recovery_boundary : false , \
                 conditions : & [SyntaxGrammarCondition { feature : :: jbotci_dialect :: DialectFeature :: Exp , negated : false , } , \
                 SyntaxGrammarCondition { feature : :: jbotci_dialect :: DialectFeature :: Cbm , negated : false , }]"
            ),
            "the metadata of `outer` lists both conditions of the spliced arm: {outer_metadata}"
        );
    }

    /// Expands a splice test grammar that must fail, and returns its compile error.
    #[requires(true)]
    #[ensures(ret.contains("compile_error"))]
    fn splice_compile_error(rules: TokenStream2) -> String {
        let expanded = expand_splice_test_grammar(rules).to_string();
        assert!(
            expanded.contains("compile_error"),
            "the grammar is rejected: {expanded}"
        );
        expanded
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_rejects_a_variant_that_the_parent_already_has() {
        let error = splice_compile_error(quote! {
            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent(item) -> enum {
                /// The first leaf, written in the parent too.
                leaf_first,
                splice leaf,
            }
        });
        assert!(
            error.contains(
                "enum rule `parent` gets variant `LeafFirst` from both the branch `leaf_first` \
                 and the branch `leaf_first` from `splice leaf`"
            ),
            "{error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_rejects_two_splices_that_share_a_variant() {
        let error = splice_compile_error(quote! {
            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent(item) -> enum {
                /// The branch of the parent's own.
                own_item,
                splice leaf,
            }

            /// Syntax model for outer parsed by the `outer` grammar rule.
            rule "outer" outer(item) -> enum {
                splice parent,
                splice leaf,
            }
        });
        assert!(
            error.contains(
                "enum rule `outer` gets variant `LeafFirst` from both the branch `leaf_first` of \
                 `leaf` from `splice parent` and the branch `leaf_first` from `splice leaf`"
            ),
            "{error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_rejects_a_rule_that_is_not_an_enum_rule() {
        for (target, found) in [
            ("own_item", "`own_item` is a struct rule"),
            ("leaf_alias", "`leaf_alias` is an alias"),
            ("missing", "`missing` is not a rule of this grammar"),
            ("item", "`item` is a struct rule"),
        ] {
            let target = format_ident!("{target}");
            let error = splice_compile_error(quote! {
                alias "leaf" leaf_alias(item) = leaf(item);

                /// Syntax model for parent parsed by the `parent` grammar rule.
                rule "parent" parent(item) -> enum {
                    splice #target,
                }
            });
            assert!(
                error.contains(&format!(
                    "`splice` copies the branches of an enum rule, but {found}"
                )),
                "{error}"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_rejects_a_cycle() {
        let error = splice_compile_error(quote! {
            /// Syntax model for first parsed by the `first` grammar rule.
            rule "first" first(item) -> enum {
                /// The first leaf.
                leaf_first,
                splice second,
            }

            /// Syntax model for second parsed by the `second` grammar rule.
            rule "second" second(item) -> enum {
                /// The branch of its own.
                own_item,
                splice first,
            }
        });
        assert!(
            error.contains(
                "enum rules cannot splice each other in a cycle: `first` splices `second` splices \
                 `first`"
            ),
            "{error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_requires_every_argument_of_the_spliced_rule() {
        let error = splice_compile_error(quote! {
            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent -> enum {
                splice leaf,
            }
        });
        assert!(
            error.contains(
                "`parent` splices `leaf`, so it parses the spliced branches with its own parser \
                 arguments and must declare every argument of `leaf`; it lacks `item`"
            ),
            "{error}"
        );
    }

    /// A spliced branch that calls a rule must stay a rule call: a parser argument of the same
    /// name in the splicing rule would silently turn it into a different parser.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_rejects_a_branch_that_a_parser_argument_would_shadow() {
        let expanded = expand_splice_test_grammar_with_recursive(
            quote!(leaf_first: LeafFirstSyntax;),
            quote! {
                /// Syntax model for parent parsed by the `parent` grammar rule.
                rule "parent" parent(item, leaf_first) -> enum {
                    splice leaf,
                }
            },
        );
        let error = expanded.to_string();
        assert!(
            error.contains(
                "the branch `leaf_first` from `splice leaf` calls the rule `leaf_first`, but \
                 `parent` declares a parser argument `leaf_first`, which the spliced branch would \
                 use instead"
            ),
            "{error}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_entries_take_no_attributes_or_field_names() {
        let error = splice_compile_error(quote! {
            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent(item) -> enum {
                /// A splice has no variant of its own to document.
                splice leaf,
            }
        });
        assert!(
            error.contains("a `splice` entry takes no attributes"),
            "{error}"
        );
        let error = splice_compile_error(quote! {
            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent(item) -> enum {
                splice leaf as leaves,
            }
        });
        assert!(
            error.contains("a `splice` entry has no field to rename"),
            "{error}"
        );
    }

    /// Expands a grammar without a generated model, with strict parsers, an `item` rule, an alias
    /// `p` of it, and a recursive parser argument `p` of the qualified type `crate::ItemSyntax`.
    #[requires(true)]
    #[ensures(true)]
    fn expand_argument_branch_grammar(rules: TokenStream2) -> String {
        syn::parse2::<SyntaxGrammar>(quote! {
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            recursive {
                free_modifier: FreeModifierSyntax;
                p: crate::ItemSyntax;
            }
            /// A free modifier for the test grammar.
            rule "free modifier" free_modifier -> struct {
                /// The token in the test free modifier.
                field token <- cmavo(Be);
            }


            rule "item" item -> struct {
                field token <- cmavo(Be);
            }

            alias "item" p = item;

            rule "leaf" leaf(p) -> enum {
                p,
            }

            #rules
        })
        .map_or_else(syn::Error::into_compile_error, |grammar| grammar.expand())
        .to_string()
    }

    /// A spliced branch that calls a parser argument names its variant for the argument type, as
    /// the parsers do, and not for a rule of the same name. Here the argument `p` has the qualified
    /// type `crate::ItemSyntax`, so its variant is `P`, while the alias `p` would give `Item`, the
    /// variant of the `item` branch.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_names_an_argument_branch_variant_for_the_argument_type() {
        let spliced = expand_argument_branch_grammar(quote! {
            rule "parent" parent(p) -> enum {
                item,
                splice leaf,
            }
        });
        let written_out = expand_argument_branch_grammar(quote! {
            rule "parent" parent(p) -> enum {
                item,
                p,
            }
        });
        assert!(
            !spliced.contains("compile_error"),
            "the grammar expands: {spliced}"
        );
        assert!(
            spliced.contains("ParentSyntax :: P {") && spliced.contains("ParentSyntax :: Item {"),
            "the parser builds the variants `Item` and `P`: {spliced}"
        );
        assert_eq!(spliced, written_out);
    }

    /// Two branches that give the same variant collide when one of them calls a parser argument.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn splice_rejects_a_collision_through_an_argument_branch() {
        let expanded = expand_splice_test_grammar_with_recursive(
            quote!(p: ItemSyntax;),
            quote! {
                /// Syntax model for p leaf parsed by the `p_leaf` grammar rule.
                rule "p leaf" p_leaf(p) -> enum {
                    /// The recursive parser `p`.
                    p,
                }

                /// Syntax model for parent parsed by the `parent` grammar rule.
                rule "parent" parent(p) -> enum {
                    /// The `item` rule.
                    item,
                    splice p_leaf,
                }
            },
        );
        let error = expanded.to_string();
        assert!(
            error.contains(
                "enum rule `parent` gets variant `Item` from both the branch `item` and the branch \
                 `p` from `splice p_leaf`"
            ),
            "{error}"
        );
    }

    /// `splice` is a keyword only before a rule name, so a branch may still name a rule called
    /// `splice`.
    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn a_branch_may_name_a_rule_called_splice() {
        let expanded = expand_splice_test_grammar(quote! {
            /// Syntax model for splice parsed by the `splice` grammar rule.
            rule "splice" splice -> struct {
                /// The source-ordered `token` component retained by the `splice` syntax node.
                field token <- cmavo(Be);
            }

            /// Syntax model for parent parsed by the `parent` grammar rule.
            rule "parent" parent -> enum {
                /// The `splice` rule.
                splice,
                /// The branch of the parent's own.
                own_item,
            }
        });
        assert!(
            !expanded.to_string().contains("compile_error"),
            "the grammar expands: {expanded}"
        );
        assert_eq!(
            generated_enum_variants(expanded, "ParentSyntax"),
            ["Splice", "OwnItem"],
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn rule_call_with_another_parser_for_a_parameter_reports_compile_error() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            recursive {
                item: ItemSyntax;
            }

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item(item) -> enum {
                /// Uses the `group` product form.
                group,
            }

            /// Syntax model for group parsed by the `group` grammar rule.
            rule "group" group(item) -> struct {
                /// The opening marker.
                field ke <- cmavo(Ke);
                /// The grouped item.
                field inner <- item;
            }

            /// Syntax model for wrapper parsed by the `wrapper` grammar rule.
            rule "wrapper" wrapper(item) -> struct {
                /// The wrapped group, called with a parser other than its parameter.
                field group <- group(wrapper);
            }
        })
        .expect("grammar parses before strict parser generation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains("rule `group` must receive its own parameter `item` here"),
            "a call that passes another parser for a parameter should be reported: {expanded}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn grammar_names_normalize_raw_rules_fields_and_arguments() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;
            recursive {
                r#type: TypeSyntax;
                free_modifier: FreeModifierSyntax;
            }
            /// The free modifier for this grammar.
            rule "free modifier" free_modifier -> struct {
                /// Its marker.
                field token <- cmavo(Vau);
            }
            /// The recursive input.
            rule "type" r#type -> struct {
                /// Its marker.
                field token <- cmavo(Ke);
            }
            /// A wrapper that uses the raw parser argument.
            rule "wrapper" r#wrapper(r#type) -> struct {
                /// Its parsed value.
                field r#match <- r#type;
            }
            /// A caller with a plain reference to the raw rule name.
            rule "caller" caller(r#type) -> struct {
                /// Its parsed wrapper.
                field wrapped <- wrapper(r#type);
            }
        })
        .unwrap();
        let expanded = grammar.expand().to_string();
        assert!(!expanded.contains("compile_error"), "{expanded}");
        assert!(expanded.contains("struct TypeSyntax"));
        assert!(expanded.contains("strict_wrapper_parser"));
        assert!(expanded.contains("recovered_wrapper_parser"));
        assert!(expanded.contains("__strict_type"));
        assert!(expanded.contains("r#match"));
        assert!(expanded.contains("r#type"));
        assert!(!expanded.contains("\"r#type\""));
        assert!(!expanded.contains("\"r#match\""));
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn strict_parser_unknown_call_reports_compile_error() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token: std::sync::Arc<Token> <- arc(unknown_parser());
            }
        })
        .expect("grammar parses before strict parser generation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains("unsupported parser call in strict parser generation"),
            "unknown strict parser calls should be reported: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn strict_parser_unknown_method_reports_compile_error() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token: std::sync::Arc<Token> <- arc(cmavo(Be).unknown_method());
            }
        })
        .expect("grammar parses before strict parser generation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains("unsupported parser method in strict parser generation"),
            "unknown strict parser methods should be reported: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn then_is_not_a_supported_field_parser_combinator() {
        // Sequencing in the DSL uses tuple expressions. `.then` appears in
        // emitted chumsky code, but is not an accepted DSL method.
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;
            rule "item" item -> struct {
                field pair: (Token, Token) <- cmavo(Be).then(cmavo(Be));
            }
        })
        .unwrap();
        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("unsupported parser method in strict parser generation"),
            "{expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn strict_recursive_root_without_rule_reports_compile_error() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;

            recursive {
                free_modifier: FreeModifierSyntax;
                item: ItemSyntax;
            }
            /// A free modifier for the test grammar.
            rule "free modifier" free_modifier -> struct {
                /// The token in the test free modifier.
                field token <- cmavo(Be);
            }


            /// Syntax model for other parsed by the `other` grammar rule.
            rule "other" other -> struct {
                /// The source-ordered `token` component retained by the `other` syntax node.
                field token <- cmavo(Be);
            }
        })
        .expect("grammar parses before strict recursive parser generation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains("recursive parser declaration has no matching rule"),
            "missing recursive root rules should be reported: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_model_types_require_documentation() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            rule "undocumented" undocumented -> struct {
                /// The source-ordered `token` component retained by the `undocumented` syntax node.
                field token <- cmavo(Be);
            }
        })
        .expect("grammar parses before documentation validation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains(
                    "generated model type `UndocumentedSyntax` needs `///` documentation"
                ),
            "undocumented model types must be rejected: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_enum_variants_require_documentation() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            /// A documented enum.
            rule "choice" choice -> enum {
                item,
            }

            /// A documented item.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }
        })
        .expect("grammar parses before documentation validation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains(
                    "generated enum variant `ChoiceSyntax::Item` needs `///` documentation"
                ),
            "undocumented enum variants must be rejected: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_model_enums_require_documentation() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            rule "choice" choice -> enum {
                /// The item alternative.
                item,
            }

            /// A documented item.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }
        })
        .expect("grammar parses before documentation validation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded
                    .contains("generated model enum `ChoiceSyntax` needs `///` documentation"),
            "undocumented model enums must be rejected: {expanded}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_model_fields_require_documentation() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            /// A documented item.
            rule "item" item -> struct {
                field token <- cmavo(Be);
            }
        })
        .expect("grammar parses before documentation validation");

        let expanded = grammar.expand().to_string();
        assert!(
            expanded.contains("compile_error")
                && expanded.contains(
                    "generated model field `token` of `ItemSyntax` needs `///` documentation"
                ),
            "undocumented model fields must be rejected: {expanded}",
        );
    }

    #[requires(true)]
    #[ensures(true)]
    #[test]
    fn generated_models_preserve_non_text_rustdoc_attributes() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;

            /// A documented item.
            #[doc(hidden)]
            #[doc(alias = "schema item")]
            rule "item" item -> struct {
                /// The BE token stored by the item.
                field token <- cmavo(Be);
            }
        })
        .expect("grammar parses before documentation validation");

        let item = generated_struct(grammar.expand(), "ItemSyntax");
        let mut has_hidden = false;
        let mut has_schema_item_alias = false;
        for attr in &item.attrs {
            let Meta::List(list) = &attr.meta else {
                continue;
            };
            if !list.path.is_ident("doc") {
                continue;
            }
            match list
                .parse_args::<Meta>()
                .expect("generated model contains valid Rustdoc metadata")
            {
                Meta::Path(path) => has_hidden |= path.is_ident("hidden"),
                Meta::NameValue(name_value) if name_value.path.is_ident("alias") => {
                    has_schema_item_alias |= matches!(
                        name_value.value,
                        Expr::Lit(expr)
                            if matches!(
                                &expr.lit,
                                Lit::Str(value) if value.value() == "schema item"
                            )
                    );
                }
                _ => {}
            }
        }
        assert!(
            has_hidden,
            "the hidden Rustdoc marker must survive model expansion"
        );
        assert!(
            has_schema_item_alias,
            "the literal-preserving Rustdoc alias must survive model expansion"
        );
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn negated_conditions_and_warning_probes_generate_strict_and_recovered_parsers() {
        let grammar = syn::parse2::<SyntaxGrammar>(quote! {
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;
            /// A continuation to probe.
            rule "item" item -> struct {
                /// Its source token.
                field token <- cmavo(Be);
            }
            /// A conditional ordered choice.
            rule "choice" selection -> enum {
                /// The arm exists only without CBM.
                when !feature(Cbm) item,
                /// The fallback arm.
                selection_fallback,
            }
            /// The fallback product.
            rule "fallback" selection_fallback -> struct {
                /// Its source token.
                field token <- cmavo(Bo);
            }
            /// A product with a warning probe.
            rule "wrapper" wrapper -> struct {
                when feature(Cbm) warn_if item => ExperimentalAnchorMetadata;
                /// The real input token.
                field token <- cmavo(Be);
            }
        })
        .expect("the grammar parses");
        let text = grammar.expand().to_string();
        assert!(!text.contains("compile_error"));
        for name in ["strict_selection_parser", "recovered_selection_parser"] {
            let parser = generated_function_text(&text, name);
            assert!(parser.contains("choice_feature_cons"));
            assert!(parser.contains("negated : true"));
        }
        for name in [
            "strict_wrapper_parser",
            "recovery_checkpoint_strict_wrapper_parser",
            "recovered_wrapper_parser",
        ] {
            let parser = generated_function_text(&text, name);
            assert!(parser.contains("generated_runtime :: warn_if"));
            assert!(!parser.contains("warn_if (recovered_item_parser"));
            assert!(parser.contains("strict_item_parser"));
        }
        assert!(
            text.contains("feature : :: jbotci_dialect :: DialectFeature :: Cbm , negated : true")
        );
    }
    #[requires(!parser.is_empty())]
    #[ensures(!ret.rules.is_empty())]
    fn inline_probe_test_grammar(parser: TokenStream2) -> SyntaxGrammar {
        syn::parse2(quote! {
            warnings {
                pub enum ExperimentalConstruct {
                    Probe => ("syntax.warning.probe", "probe"),
                }
            }
            tree_model {}
            model;
            env generated_runtime::SyntaxGrammarEnv;
            strict_parsers;
            recursive {
                item: ItemSyntax;
                free_modifier: FreeModifierSyntax;
            }
            /// The free modifier required by recursive parser generation.
            rule "free modifier" free_modifier -> struct {
                /// Its source word.
                field token <- cmavo(Vau);
            }
            /// A recursive input item.
            rule "item" item -> struct {
                /// Its source word.
                field token <- cmavo(Be);
            }
            /// A product with a probe inside its middle field.
            rule "wrapper" wrapper(item) -> struct {
                /// The leading word.
                field first <- cmavo(Bo);
                /// The item after the leading word.
                field middle <- arc(#parser);
                /// The final word.
                field last <- cmavo(Ba);
            }
        })
        .expect("the inline probe grammar parses")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn inline_warning_probe_generates_strict_and_recovered_parsers() {
        let grammar = inline_probe_test_grammar(quote!(item.warn_if(Probe).ignore_then(item)));
        let text = grammar.expand().to_string();
        assert!(!text.contains("compile_error"), "{text}");
        for name in [
            "strict_wrapper_parser",
            "recovery_checkpoint_strict_wrapper_parser",
            "recovered_wrapper_parser",
        ] {
            let parser = generated_function_text(&text, name);
            assert!(
                parser.contains("generated_runtime :: inline_warn_if"),
                "{parser}"
            );
            assert!(
                parser.contains("ExperimentalConstruct :: Probe"),
                "{parser}"
            );
            assert!(
                !parser.contains("inline_warn_if (recovered_item_parser"),
                "{parser}"
            );
        }
        let recovered = generated_function_text(&text, "recovered_wrapper_parser");
        assert!(
            recovered.contains("let item = __strict_item . clone ()"),
            "{recovered}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn inline_warning_probe_preserves_recovery_anchor_metadata() {
        for parser in [
            quote!(item),
            quote!(cmavo(Be)),
            quote!(opt(item)),
            quote!(item.wf()),
        ] {
            let plain = inline_probe_test_grammar(parser.clone());
            let warned =
                inline_probe_test_grammar(quote!(cmavo(Ba).warn_if(Probe).ignore_then(#parser)));
            let plain_env = GrammarTypeEnv::new(&plain.recursive, &plain.rules);
            let warned_env = GrammarTypeEnv::new(&warned.recursive, &warned.rules);
            let plain_metadata = expand_recovery_anchor_metadata(&plain.rules, &plain_env)
                .unwrap()
                .to_string();
            let warned_metadata = expand_recovery_anchor_metadata(&warned.rules, &warned_env)
                .unwrap()
                .to_string();
            assert_eq!(plain_metadata, warned_metadata, "{parser}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn conditional_free_modifiers_keep_unconditional_inner_starts() {
        let env = GrammarTypeEnv::new(&[], &[]);
        let analyzer = RecoveryAnchorAnalyzer::new(&[], &env);
        let arguments = BTreeSet::new();
        for (parser, wrapped_parser) in [
            (
                parse_quote!(selmaho(A)),
                parse_quote!(selmaho(A).wf_when(UnrestrictedFree)),
            ),
            (
                parse_quote!(opt(selmaho(A))),
                parse_quote!(opt(selmaho(A)).wf_when(UnrestrictedFree)),
            ),
            (
                parse_quote!((opt(selmaho(Na)), selmaho(A))),
                parse_quote!((opt(selmaho(Na)), selmaho(A)).wf_when(UnrestrictedFree)),
            ),
        ] {
            let plain = classify_recovery_expr(&parser, &arguments, &env).unwrap();
            let wrapped = classify_recovery_expr(&wrapped_parser, &arguments, &env).unwrap();
            let entries = analyzer.expr_first_entries(&wrapped).unwrap();
            assert!(!entries.is_empty());
            assert!(entries.iter().all(|entry| entry.conditions.is_empty()));
            assert_eq!(entries, analyzer.expr_first_entries(&plain).unwrap());
            assert_eq!(
                analyzer.expr_nullable(&wrapped).unwrap(),
                analyzer.expr_nullable(&plain).unwrap()
            );
            assert_eq!(literal_start_tokens(&wrapped), literal_start_tokens(&plain));
            assert_eq!(
                anchor_origin_for_non_literal_expr(&wrapped),
                anchor_origin_for_non_literal_expr(&plain)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn guarded_fields_keep_consumed_tokens_and_anchor_origins() {
        let env = GrammarTypeEnv::new(&[], &[]);
        let analyzer = RecoveryAnchorAnalyzer::new(&[], &env);
        let arguments = BTreeSet::new();
        let plain = classify_recovery_expr(&parse_quote!(cmavo(Cu)), &arguments, &env).unwrap();
        let guarded = classify_recovery_expr(
            &parse_quote!(cmavo(Cu).not_next_selmaho(Cu)),
            &arguments,
            &env,
        )
        .unwrap();
        assert_eq!(
            analyzer.expr_first_entries(&plain).unwrap(),
            analyzer.expr_first_entries(&guarded).unwrap()
        );
        assert!(!analyzer.expr_nullable(&guarded).unwrap());
        assert_eq!(literal_start_tokens(&plain), literal_start_tokens(&guarded));

        let vector = syn::parse2::<ParserExpr>(quote!([zero_or_more cmavo(Be)])).unwrap();
        let guarded_vector = syn::parse2::<ParserExpr>(
            quote!([zero_or_more cmavo(Be)].preceded_by(cmavo(Cu).not())),
        )
        .unwrap();
        let plain = classify_parser_expr(&vector, &arguments, &env).unwrap();
        let guarded = classify_parser_expr(&guarded_vector, &arguments, &env).unwrap();
        assert_eq!(
            analyzer.expr_first_entries(&plain).unwrap(),
            analyzer.expr_first_entries(&guarded).unwrap()
        );
        assert_eq!(
            anchor_origin_for_non_literal_expr(&plain),
            anchor_origin_for_non_literal_expr(&guarded)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prefixed_vector_warning_keeps_its_type_and_recovery_anchors() {
        let grammar = |parser: TokenStream2, warned: bool| {
            let catalog = if warned {
                quote! {
                    warnings {
                        pub enum ExperimentalConstruct {
                            Probe => ("syntax.warning.probe", "probe"),
                        }
                    }
                }
            } else {
                quote!()
            };
            syn::parse2::<SyntaxGrammar>(quote! {
                #catalog
                tree_model {}
                model;
                env generated_runtime::SyntaxGrammarEnv;
                strict_parsers;
                recursive {
                    item: ItemSyntax;
                    free_modifier: FreeModifierSyntax;
                }
                /// A free modifier for the recursive model.
                rule "free modifier" free_modifier -> struct {
                    /// Its source word.
                    field token <- cmavo(Vau);
                }
                /// A recursive item.
                rule "item" item -> struct {
                    /// Its source word.
                    field token <- cmavo(Be);
                }
                /// A product with a vector field.
                rule "wrapper" wrapper(item) -> struct {
                    /// The parsed items.
                    field values <- #parser;
                }
            })
            .unwrap()
        };
        for parser in [quote!([zero_or_more item]), quote!([one_or_more item])] {
            let plain = grammar(parser.clone(), false);
            let warned = grammar(quote!(#parser.preceded_by(cmavo(Ba).warn_if(Probe))), true);
            let plain_env = GrammarTypeEnv::new(&plain.recursive, &plain.rules);
            let warned_env = GrammarTypeEnv::new(&warned.recursive, &warned.rules);
            assert_eq!(
                expand_recovery_anchor_metadata(&plain.rules, &plain_env)
                    .unwrap()
                    .to_string(),
                expand_recovery_anchor_metadata(&warned.rules, &warned_env)
                    .unwrap()
                    .to_string(),
                "{parser}"
            );
            let plain_expanded = plain.expand();
            let warned_expanded = warned.expand();
            assert!(
                !plain_expanded.to_string().contains("compile_error"),
                "{plain_expanded}"
            );
            assert!(
                !warned_expanded.to_string().contains("compile_error"),
                "{warned_expanded}"
            );
            let plain_output = generated_struct(plain_expanded, "WrapperSyntax");
            let warned_output = generated_struct(warned_expanded, "WrapperSyntax");
            assert_eq!(
                plain_output.fields.to_token_stream().to_string(),
                warned_output.fields.to_token_stream().to_string(),
                "{parser}"
            );
        }
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vector_postfixes_keep_element_recovery_and_field_boundaries() {
        for vector in [
            quote!([zero_or_more item]),
            quote!([one_or_more item]),
            quote!([zero_or_more..[item]]),
            quote!([one_or_more..[item]]),
        ] {
            for parser in [
                quote!(#vector.preceded_by(cmavo(Cu).not())),
                quote!(#vector.preceded_by(cmavo(Cu).not()).preceded_by(cmavo(Zohu).lookahead())),
                quote!(#vector.reject_output(RejectEmpty)),
                quote!(#vector.map_to(items)),
                quote!(#vector.map_to(optional_items)),
                quote!(#vector.map_to(items).preceded_by(cmavo(Cu).not())),
                quote!(#vector.lookahead()),
                quote!(#vector.preceded_by(cmavo(Cu).not()).lookahead()),
            ] {
                let grammar = syn::parse2::<SyntaxGrammar>(quote! {
                    tree_model {}
                    model;
                    env generated_runtime::SyntaxGrammarEnv;
                    strict_parsers;
                    recursive {
                        item: ItemSyntax;
                        free_modifier: FreeModifierSyntax;
                    }
                    /// A free modifier.
                    rule "free modifier" free_modifier -> struct {
                        /// Its word.
                        field token <- cmavo(Vau);
                    }
                    /// A repeated item.
                    rule "item" item -> struct {
                        /// Its word.
                        field token <- cmavo(Be);
                    }
                    alias "items" items(item) = #vector;
                    alias "optional items" optional_items(item) = [zero_or_more item];
                    /// A vector after another field.
                    rule "wrapper" wrapper(item) -> struct {
                        /// The first word.
                        field first <- cmavo(Ba);
                        /// The repeated items.
                        #[recovery_boundary]
                        field values <- #parser;
                    }
                })
                .unwrap();
                let text = grammar.expand().to_string();
                assert!(!text.contains("compile_error"), "{parser}: {text}");
                for (name, helper) in [
                    (
                        "recovery_checkpoint_strict_wrapper_parser",
                        "recovery_checkpoint_greedy_many_field_parser",
                    ),
                    (
                        "recovered_wrapper_parser",
                        "recovery_checkpoint_recovered_greedy_many_field_parser",
                    ),
                    (
                        "recovered_wrapper_parser",
                        "recovered_greedy_many_field_parser",
                    ),
                ] {
                    let body = generated_function_text(&text, name);
                    let marker = format!("generated_runtime :: {helper} (\"wrapper\" , 1usize ,");
                    assert_eq!(body.matches(&marker).count(), 1, "{parser}: {body}");
                    let repeated_start = body.find(&marker).unwrap();
                    let outer = if helper == "recovered_greedy_many_field_parser" {
                        "recovered_field_parser"
                    } else {
                        "recovery_checkpoint_field_parser"
                    };
                    let outer_marker =
                        format!("generated_runtime :: {outer} (\"wrapper\" , 1usize ,");
                    let outer_start = body[..repeated_start].rfind(&outer_marker).unwrap();
                    let prefix_count = parser.to_string().matches("preceded_by").count();
                    assert_eq!(
                        body[outer_start..repeated_start]
                            .matches("ignore_then")
                            .count(),
                        prefix_count,
                        "each prefix is inside the field handler and outside the repetition: {body}"
                    );
                    if helper == "recovered_greedy_many_field_parser" {
                        let count = if vector.to_string().contains("one_or_more") {
                            "1usize"
                        } else {
                            "0usize"
                        };
                        assert!(
                            body[repeated_start..]
                                .starts_with(&format!("{marker} {count} , true ,")),
                            "{body}"
                        );
                    }
                    assert!(
                        !body.contains("generated_runtime :: recovered_greedy_many_parser"),
                        "{parser}: {body}"
                    );
                    let paths = if name == "recovered_wrapper_parser" {
                        2
                    } else {
                        1
                    };
                    let expected_prefixes =
                        parser.to_string().matches("preceded_by").count() * paths;
                    assert_eq!(
                        body.matches("ignore_then").count(),
                        expected_prefixes,
                        "each prefix applies once: {body}"
                    );
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_struct_parser_rejects_non_model_output_at_compile_time() {
        let grammar: SyntaxGrammar = syn::parse2(quote! {
            tree_model {}
            model;
            env SyntaxGrammarEnv;
            strict_parsers;

            /// Syntax model for item parsed by the `item` grammar rule.
            rule "item" item -> struct {
                /// The source-ordered `token` component retained by the `item` syntax node.
                field token <- cmavo(Be);
            }
        })
        .unwrap();
        let type_env = GrammarTypeEnv::new(&grammar.recursive, &grammar.rules);
        let Rule::Struct(ref struct_rule) = grammar.rules[0] else {
            panic!("expected struct rule");
        };
        let recovered_module = quote!(self::recovered);
        let err = struct_rule
            .expand_recovered_parser(&type_env, &None, true, &recovered_module, false)
            .expect_err("non-model struct rule must fail recovered parser generation");
        assert!(
            err.to_string()
                .contains("recovered struct parser requires a generated model struct output"),
            "unexpected error message: {err}"
        );
    }
}
