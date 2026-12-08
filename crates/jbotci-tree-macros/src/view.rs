//! Generate shallow borrowed views from the exact tree fields and variants.

use super::*;

#[invariant(true)]
struct ProjectedField {
    ty: proc_macro2::TokenStream,
    strict: proc_macro2::TokenStream,
    recovered: proc_macro2::TokenStream,
}

#[requires(true)]
#[ensures(true)]
fn source_type(
    ty: &Type,
    recovered: bool,
    nodes: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> Type {
    let mut ty = ty.clone();
    match &mut ty {
        Type::Path(path) => {
            for segment in &mut path.path.segments {
                if let PathArguments::AngleBracketed(args) = &mut segment.arguments {
                    for arg in &mut args.args {
                        if let GenericArgument::Type(inner) = arg {
                            *inner = source_type(inner, recovered, nodes, aliases);
                        }
                    }
                }
            }
            if path.qself.is_none() && path.path.segments.len() == 1 {
                let name = unraw(&path.path.segments[0].ident).to_string();
                if nodes.contains(&name)
                    || aliases.contains_key(&name)
                    || name == "WithFreeModifiers"
                    || name == "Recovered"
                {
                    if recovered {
                        let original = &path.path;
                        path.path = parse_quote!(super::recovered::#original);
                    } else {
                        let original = &path.path;
                        path.path = parse_quote!(super::#original);
                    }
                }
            }
        }
        Type::Array(array) => {
            *array.elem = source_type(&array.elem, recovered, nodes, aliases);
        }
        Type::Tuple(tuple) => {
            for elem in &mut tuple.elems {
                *elem = source_type(elem, recovered, nodes, aliases);
            }
        }
        _ => (),
    }
    ty
}

#[requires(true)]
#[ensures(true)]
fn field_view(
    ty: &Type,
    strict: proc_macro2::TokenStream,
    recovered: proc_macro2::TokenStream,
    nodes: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
    projectors: &mut Vec<(String, proc_macro2::TokenStream)>,
) -> syn::Result<ProjectedField> {
    if let Type::Path(path) = ty {
        let segment = path.path.segments.last().unwrap();
        let name = unraw(&segment.ident).to_string();
        if path.path.segments.len() == 1 {
            if let Some(alias) = aliases.get(&name) {
                return field_view(alias, strict, recovered, nodes, aliases, projectors);
            }
            if nodes.contains(&name) {
                let reference = format_ident!("{}Ref", name);
                return Ok(ProjectedField {
                    ty: quote!(Slot<#reference<'tree>>),
                    strict: quote!(Slot::Valid(#reference::Strict(#strict))),
                    recovered: quote!(slot(#recovered, #reference::Recovered)),
                });
            }
        }
        let args = type_arguments(&segment.arguments);
        match name.as_str() {
            "Box" | "Arc" => {
                return field_view(
                    args[0],
                    quote!(&**#strict),
                    quote!(&**#recovered),
                    nodes,
                    aliases,
                    projectors,
                );
            }
            "Option" => {
                let inner = field_view(
                    args[0],
                    quote!(value),
                    quote!(value),
                    nodes,
                    aliases,
                    projectors,
                )?;
                let ProjectedField {
                    ty,
                    strict: s,
                    recovered: r,
                } = inner;
                return Ok(ProjectedField {
                    ty: quote!(Option<#ty>),
                    strict: quote!((#strict).as_ref().map(|value| #s)),
                    recovered: quote!((#recovered).as_ref().map(|value| #r)),
                });
            }
            "Vec" | "Vec1" | "SmallVec" | "SmallVec1" => {
                let inner = match args[0] {
                    Type::Array(array) => array.elem.as_ref(),
                    other => other,
                };
                let projection = field_view(
                    inner,
                    quote!(value),
                    quote!(value),
                    nodes,
                    aliases,
                    projectors,
                )?;
                let ProjectedField {
                    ty: v,
                    strict: s,
                    recovered: r,
                } = projection;
                let strict_type = source_type(inner, false, nodes, aliases);
                let recovered_type = source_type(
                    &transform_type_for_recovery(inner, nodes, aliases)?,
                    true,
                    nodes,
                    aliases,
                );
                let key = token_key(quote!(#inner));
                let index = projectors
                    .iter()
                    .position(|(existing, _)| existing == &key)
                    .unwrap_or(projectors.len());
                let projector = format_ident!("Projection{index}");
                if index == projectors.len() {
                    projectors.push((key, quote! {
                    #[bityzba::invariant(true)]
                    #[derive(Debug, Clone, Copy)]
                    pub struct #projector;
                    #[bityzba::contract_trait]
                    impl<'tree> ::jbotci_tree::view::Projection<'tree, #strict_type, #recovered_type> for #projector {
                        type View = #v;
                        #[inline]
                        #[bityzba::requires(true)] #[bityzba::ensures(true)]
                        fn strict(value: &'tree #strict_type) -> Self::View { #s }
                        #[inline]
                        #[bityzba::requires(true)] #[bityzba::ensures(true)]
                        fn recovered(value: &'tree #recovered_type) -> Self::View { #r }
                    }
                }));
                }
                return Ok(ProjectedField {
                    ty: quote!(Sequence<'tree, #strict_type, #recovered_type, #v, #projector>),
                    strict: quote!(Sequence::strict((#strict).as_slice())),
                    recovered: quote!(Sequence::recovered((#recovered).as_slice())),
                });
            }
            "Chain" => {
                let first = field_view(
                    args[0],
                    quote!(first),
                    quote!(first),
                    nodes,
                    aliases,
                    projectors,
                )?;
                let links = field_view(
                    args[1],
                    quote!(links),
                    quote!(links),
                    nodes,
                    aliases,
                    projectors,
                )?;
                let ProjectedField {
                    ty: f,
                    strict: fs,
                    recovered: fr,
                } = first;
                let ProjectedField {
                    ty: l,
                    strict: ls,
                    recovered: lr,
                } = links;
                return Ok(ProjectedField {
                    ty: quote!(ChainView<#f, #l>),
                    strict: quote!({ let ::jbotci_tree::Chain { first, links } = #strict; ChainView { first: #fs, links: #ls } }),
                    recovered: quote!({ let ::jbotci_tree::Chain { first, links } = #recovered; ChainView { first: #fr, links: #lr } }),
                });
            }
            "WithFreeModifiers" => {
                let value = field_view(
                    args[0],
                    quote!(value),
                    quote!(value),
                    nodes,
                    aliases,
                    projectors,
                )?;
                let modifier = args
                    .get(1)
                    .copied()
                    .cloned()
                    .unwrap_or_else(|| parse_quote!(FreeModifierSyntax));
                let modifiers: Type = parse_quote!(Vec<#modifier>);
                let modifiers = field_view(
                    &modifiers,
                    quote!(free_modifiers),
                    quote!(free_modifiers),
                    nodes,
                    aliases,
                    projectors,
                )?;
                let ProjectedField {
                    ty: v,
                    strict: vs,
                    recovered: vr,
                } = value;
                let ProjectedField {
                    ty: f,
                    strict: fs,
                    recovered: fr,
                } = modifiers;
                return Ok(ProjectedField {
                    ty: quote!(WithFreeModifiersView<#v, #f>),
                    strict: quote!({ let super::WithFreeModifiers { value, free_modifiers } = #strict; WithFreeModifiersView { value: #vs, free_modifiers: #fs } }),
                    recovered: quote!({ let super::recovered::WithFreeModifiers { value, free_modifiers } = #recovered; WithFreeModifiersView { value: #vr, free_modifiers: #fr } }),
                });
            }
            _ => (),
        }
    }
    match ty {
        Type::Tuple(tuple) => {
            let fields = tuple
                .elems
                .iter()
                .enumerate()
                .map(|(i, ty)| {
                    let i = syn::Index::from(i);
                    field_view(
                        ty,
                        quote!(&(#strict).#i),
                        quote!(&(#recovered).#i),
                        nodes,
                        aliases,
                        projectors,
                    )
                })
                .collect::<syn::Result<Vec<_>>>()?;
            let types = fields.iter().map(|f| &f.ty);
            let s = fields.iter().map(|f| &f.strict);
            let r = fields.iter().map(|f| &f.recovered);
            Ok(ProjectedField {
                ty: quote!((#(#types,)*)),
                strict: quote!((#(#s,)*)),
                recovered: quote!((#(#r,)*)),
            })
        }
        Type::Array(_) => Err(syn::Error::new_spanned(
            ty,
            "standalone arrays are not supported by tree views",
        )),
        _ => Ok(ProjectedField {
            ty: quote!(Slot<&'tree #ty>),
            strict: quote!(Slot::Valid(#strict)),
            recovered: quote!(slot(#recovered, |value| value)),
        }),
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn expand(
    items: &[Item],
    nodes: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
    atoms: &BTreeMap<String, Type>,
    use_recovered_fields: bool,
) -> syn::Result<proc_macro2::TokenStream> {
    let mut projectors = Vec::new();
    let mut definitions = Vec::new();
    let mut methods = Vec::new();
    let mut descents = Vec::new();
    for item in items {
        let (ident, strict_uses_data, cases) = match item {
            Item::Struct(item) => (
                &item.ident,
                uses_data_wrapper(&item.attrs),
                vec![(None, &item.fields)],
            ),
            Item::Enum(item) => (
                &item.ident,
                uses_data_wrapper(&item.attrs),
                item.variants
                    .iter()
                    .map(|v| (Some(&v.ident), &v.fields))
                    .collect(),
            ),
            Item::Type(_) => continue,
            _ => unreachable!(),
        };
        let reference = format_ident!("{}Ref", unraw(ident));
        let view = format_ident!("{}View", unraw(ident));
        let method = walk_method_ident_for_type(ident);
        let function = walk_function_ident_for_type(ident)?;
        let mut view_cases = Vec::new();
        let mut view_invariants = Vec::new();
        let mut strict_cases = Vec::new();
        let mut recovered_cases = Vec::new();
        let mut recovered_trailing_cases = Vec::new();
        let mut walk_cases = Vec::new();
        let mut accessors = Vec::new();
        for (variant, fields) in cases {
            let has_recovered_fields = use_recovered_fields
                && match variant {
                    None => true,
                    Some(_) => variant_has_recovered_fields(fields),
                };
            let bindings = fields
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    f.ident
                        .clone()
                        .unwrap_or_else(|| format_ident!("field_{i}"))
                })
                .collect::<Vec<_>>();
            let projections = fields
                .iter()
                .zip(&bindings)
                .map(|(f, b)| {
                    if has_recovered_fields {
                        let inner = field_view(
                            &f.ty,
                            quote!(#b),
                            quote!((#b).payload()),
                            nodes,
                            aliases,
                            &mut projectors,
                        )?;
                        let ProjectedField {
                            ty: inner_ty,
                            strict: inner_strict,
                            recovered: inner_recovered,
                        } = inner;
                        Ok(ProjectedField {
                            ty: quote!(FieldView<'tree, #inner_ty>),
                            strict: quote!(FieldView::strict(#inner_strict)),
                            recovered: quote!(FieldView::recovered((#b).prefix(), #inner_recovered)),
                        })
                    } else {
                        field_view(
                            &f.ty,
                            quote!(#b),
                            quote!(#b),
                            nodes,
                            aliases,
                            &mut projectors,
                        )
                    }
                })
                .collect::<syn::Result<Vec<_>>>()?;
            if variant.is_none() {
                for (index, field) in fields.iter().enumerate() {
                    let getter = field
                        .ident
                        .as_ref()
                        .map(|name| format_ident!("field_{}", unraw(name)))
                        .unwrap_or_else(|| format_ident!("field_{index}"));
                    let selected = fields
                        .iter()
                        .zip(&bindings)
                        .enumerate()
                        .map(|(selected, (source, binding))| {
                            if selected == index {
                                quote!(#binding)
                            } else if matches!(fields, Fields::Named(_)) {
                                let name = source.ident.as_ref().unwrap();
                                quote!(#name: _)
                            } else {
                                quote!(_)
                            }
                        })
                        .collect::<Vec<_>>();
                    let strict_pattern = match fields {
                        Fields::Named(_) => quote!({#(#selected,)*}),
                        Fields::Unnamed(_) => quote!((#(#selected,)*)),
                        Fields::Unit => quote!(),
                    };
                    let recovered_pattern = match fields {
                        Fields::Named(_) if has_recovered_fields => {
                            quote!({#(#selected,)* trailing: _})
                        }
                        Fields::Unnamed(_) if has_recovered_fields => quote!((#(#selected,)* _)),
                        _ => strict_pattern.clone(),
                    };
                    let ProjectedField {
                        ty,
                        strict,
                        recovered,
                    } = &projections[index];
                    let strict_accessor_arm = if strict_uses_data {
                        quote! {
                            Self::Strict(value) => {
                                let ::bityzba::data!(super::#ident #strict_pattern) = value.as_data();
                                #strict
                            }
                        }
                    } else {
                        quote!(Self::Strict(super::#ident #strict_pattern) => #strict)
                    };
                    accessors.push(quote! {
                        #[inline(always)]
                        #[bityzba::requires(true)] #[bityzba::ensures(true)]
                        pub fn #getter(self) -> #ty {
                            match self {
                                #strict_accessor_arm,
                                Self::Recovered(super::recovered::#ident #recovered_pattern) => #recovered,
                            }
                        }
                    });
                }
            }
            let types = projections.iter().map(|f| &f.ty).collect::<Vec<_>>();
            let strict_values = projections.iter().map(|f| &f.strict).collect::<Vec<_>>();
            let recovered_values = projections.iter().map(|f| &f.recovered).collect::<Vec<_>>();
            let mut walked = Vec::new();
            let mut walk_bindings = Vec::new();
            let mut named_walk_bindings = Vec::new();
            for (field, binding) in fields.iter().zip(&bindings) {
                if tree_child_flags(&field.attrs)?.skip {
                    walk_bindings.push(quote!(_));
                    named_walk_bindings.push(quote!(#binding: _));
                } else {
                    walked.push(binding);
                    walk_bindings.push(quote!(#binding));
                    named_walk_bindings.push(quote!(#binding));
                }
            }
            let visibility = variant.is_none().then(|| quote!(pub));
            let (definition, strict_pattern, recovered_pattern, view_pattern, s_value, r_value) =
                if has_recovered_fields {
                    match fields {
                        Fields::Named(_) => (
                            quote!({#(#visibility #bindings: #types,)* #visibility trailing: TrailingSlice<'tree>,}),
                            quote!({#(#bindings,)*}),
                            quote!({#(#bindings,)* trailing: __trailing}),
                            quote!({#(#named_walk_bindings,)* trailing: __trailing}),
                            quote!({#(#bindings: #strict_values,)* trailing: &[],}),
                            quote!({#(#bindings: #recovered_values,)* trailing: __trailing.as_slice(),}),
                        ),
                        Fields::Unnamed(_) => (
                            quote!((#(#visibility #types,)* #visibility TrailingSlice<'tree>,)),
                            quote!((#(#bindings,)*)),
                            quote!((#(#bindings,)* __trailing)),
                            quote!((#(#walk_bindings,)* __trailing)),
                            quote!((#(#strict_values,)* &[],)),
                            quote!((#(#recovered_values,)* __trailing.as_slice(),)),
                        ),
                        Fields::Unit => {
                            (quote!(), quote!(), quote!(), quote!(), quote!(), quote!())
                        }
                    }
                } else {
                    match fields {
                        Fields::Named(_) => (
                            quote!({#(#visibility #bindings: #types,)*}),
                            quote!({#(#bindings,)*}),
                            quote!({#(#bindings,)*}),
                            quote!({#(#named_walk_bindings,)*}),
                            quote!({#(#bindings: #strict_values,)*}),
                            quote!({#(#bindings: #recovered_values,)*}),
                        ),
                        Fields::Unnamed(_) => (
                            quote!((#(#visibility #types,)*)),
                            quote!((#(#bindings,)*)),
                            quote!((#(#bindings,)*)),
                            quote!((#(#walk_bindings,)*)),
                            quote!((#(#strict_values,)*)),
                            quote!((#(#recovered_values,)*)),
                        ),
                        Fields::Unit => {
                            (quote!(), quote!(), quote!(), quote!(), quote!(), quote!())
                        }
                    }
                };
            let walk_trailing = has_recovered_fields.then(|| {
                quote! {
                    for _ in __trailing {
                        walker.walk_error();
                    }
                }
            });
            if let Some(variant) = variant {
                let invariant = if matches!(fields, Fields::Unnamed(_)) {
                    let extra = usize::from(has_recovered_fields);
                    let slots = (0..(fields.len() + extra)).map(|_| quote!(_));
                    quote!(#[bityzba::invariant(::#variant(#(#slots),*) => true)])
                } else {
                    quote!(#[bityzba::invariant(::#variant => true)])
                };
                view_invariants.push(invariant);
                view_cases.push(quote!(#variant #definition));
                let strict_case_pat = if strict_uses_data {
                    quote!(::bityzba::data!(super::#ident::#variant #strict_pattern))
                } else {
                    quote!(super::#ident::#variant #strict_pattern)
                };
                strict_cases.push(quote!(#strict_case_pat => #view::#variant #s_value));
                recovered_cases.push(
                    quote!(super::recovered::#ident::#variant #recovered_pattern => #view::#variant #r_value),
                );
                if use_recovered_fields {
                    let trailing_arm = match fields {
                        Fields::Named(_) if has_recovered_fields => {
                            quote!(super::recovered::#ident::#variant { trailing, .. } => trailing.as_slice())
                        }
                        Fields::Unnamed(_) => {
                            quote!(super::recovered::#ident::#variant(..) => &[])
                        }
                        Fields::Named(_) => {
                            quote!(super::recovered::#ident::#variant { .. } => &[])
                        }
                        Fields::Unit => {
                            quote!(super::recovered::#ident::#variant => &[])
                        }
                    };
                    recovered_trailing_cases.push(trailing_arm);
                }
                walk_cases.push(quote! {
                    #view::#variant #view_pattern => {
                        #(Walkable::walk_with(#walked, walker);)*
                        #walk_trailing
                    }
                });
            } else {
                let semicolon =
                    matches!(fields, Fields::Unnamed(_) | Fields::Unit).then(|| quote!(;));
                view_cases.push(quote!(pub struct #view<'tree> #definition #semicolon));
                let strict_case_pat = if strict_uses_data {
                    quote!(::bityzba::data!(super::#ident #strict_pattern))
                } else {
                    quote!(super::#ident #strict_pattern)
                };
                strict_cases.push(quote!(#strict_case_pat => #view #s_value));
                recovered_cases
                    .push(quote!(super::recovered::#ident #recovered_pattern => #view #r_value));
                if use_recovered_fields {
                    let trailing_arm = match fields {
                        Fields::Named(_) => {
                            quote!(super::recovered::#ident { trailing, .. } => trailing.as_slice())
                        }
                        Fields::Unnamed(_) => {
                            let wildcards = (0..fields.len()).map(|_| quote!(_));
                            quote!(super::recovered::#ident(#(#wildcards,)* trailing) => trailing.as_slice())
                        }
                        Fields::Unit => {
                            quote!(super::recovered::#ident => &[])
                        }
                    };
                    recovered_trailing_cases.push(trailing_arm);
                }
                walk_cases.push(quote! {
                    #view #view_pattern => {
                        #(Walkable::walk_with(#walked, walker);)*
                        #walk_trailing
                    }
                });
            }
        }
        let trailing_method = use_recovered_fields.then(|| {
            quote! {
                #[bityzba::requires(true)]
                #[bityzba::ensures(matches!(self, Self::Strict(_)) -> ret.is_empty())]
                #[inline(always)]
                pub fn trailing(self) -> TrailingSlice<'tree> {
                    match self {
                        Self::Strict(_) => &[],
                        Self::Recovered(value) => match value { #(#recovered_trailing_cases,)* },
                    }
                }
            }
        });
        let definition = if matches!(item, Item::Enum(_)) {
            quote!(pub enum #view<'tree> { #(#view_cases,)* })
        } else {
            quote!(#(#view_cases)*)
        };
        // A struct view has no variant arms, so it keeps the sole true marker.
        // An enum view already has one arm per variant. The reference enum
        // always has Strict and Recovered arms. A global true beside those
        // arms is redundant.
        let view_invariant = view_invariants
            .is_empty()
            .then(|| quote!(#[bityzba::invariant(true)]));
        let strict_match_target = if strict_uses_data {
            quote!(value.as_data())
        } else {
            quote!(value)
        };
        definitions.push(quote! {
            #view_invariant
            #(#view_invariants)*
            #[derive(Debug, Clone, Copy)]
            #definition
            #[bityzba::invariant(::Strict(_) => true)]
            #[bityzba::invariant(::Recovered(_) => true)]
            #[derive(Debug, Clone, Copy)]
            pub enum #reference<'tree> { Strict(&'tree super::#ident), Recovered(&'tree super::recovered::#ident) }
            impl<'tree> #reference<'tree> {
                #(#accessors)*
                #trailing_method
                #[bityzba::requires(true)]
                #[bityzba::ensures(true)]
                #[inline(always)]
                pub fn get(self) -> #view<'tree> {
                    match self {
                        Self::Strict(value) => match #strict_match_target { #(#strict_cases,)* },
                        Self::Recovered(value) => match value { #(#recovered_cases,)* },
                    }
                }
                #[bityzba::requires(true)]
                #[bityzba::ensures(matches!(self, Self::Strict(_)) -> !ret)]
                pub fn has_errors(self) -> bool {
                    match self {
                        Self::Strict(_) => false,
                        Self::Recovered(value) => ::jbotci_tree::RecoveredFieldState::recovery_error_slots(value) > 0,
                    }
                }
            }
            #[bityzba::contract_trait]
            impl<'tree> Inspect for #reference<'tree> {
                type View = #view<'tree>;
                #[inline(always)]
                fn inspect(self) -> Self::View { self.get() }
                #[inline]
                fn needs_recovery_evidence(self) -> bool { matches!(self, Self::Recovered(_)) }
            }
            #[bityzba::contract_trait]
            impl<'tree> AsView<'tree> for super::#ident {
                type Ref = #reference<'tree>;
                type Kind = ::jbotci_tree::view::StrictSource;
                #[bityzba::requires(true)]
                #[bityzba::ensures(ret.valid().is_some())]
                fn as_view(&'tree self) -> Slot<Self::Ref> { Slot::Valid(#reference::Strict(self)) }
            }
            #[bityzba::contract_trait]
            impl<'tree> AsView<'tree> for super::recovered::#ident {
                type Ref = #reference<'tree>;
                type Kind = ::jbotci_tree::view::RecoveredSource;
                #[bityzba::requires(true)]
                #[bityzba::ensures(ret.valid().is_some())]
                fn as_view(&'tree self) -> Slot<Self::Ref> { Slot::Valid(#reference::Recovered(self)) }
            }
            #[bityzba::contract_trait]
            impl<'tree> AsView<'tree> for super::recovered::Recovered<super::recovered::#ident> {
                type Ref = #reference<'tree>;
                type Kind = ::jbotci_tree::view::RecoveredSource;
                #[bityzba::requires(true)]
                #[bityzba::ensures(ret.valid().is_some() == matches!(self, super::recovered::Recovered::Valid(_)))]
                fn as_view(&'tree self) -> Slot<Self::Ref> { slot(self, #reference::Recovered) }
            }
            #[bityzba::contract_trait]
            impl<'tree> Walkable<'tree> for #reference<'tree> {
                #[bityzba::requires(true)]
                #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) { walker.#method(self); }
            }
        });
        methods.push(quote! {
            #[bityzba::requires(true)]
            #[bityzba::ensures(true)]
            fn #method(&mut self, node: #reference<'tree>) { walk::#function(self, node); }
        });
        descents.push(quote! {
            #[bityzba::requires(true)]
            #[bityzba::ensures(true)]
            pub fn #function<'tree, W: Walker<'tree> + ?Sized>(walker: &mut W, node: #reference<'tree>) {
                match node.get() { #(#walk_cases,)* }
            }
        });
    }
    let atom_impls = atoms.values().map(|ty| {
        let variant = atom_variant_ident(ty)?;
        Ok(quote! {
            #[bityzba::contract_trait]
            impl<'tree> Inspect for &'tree #ty {
                type View = Self;
                fn inspect(self) -> Self { self }
                fn needs_recovery_evidence(self) -> bool { false }
            }
            #[bityzba::contract_trait]
            impl<'tree> Walkable<'tree> for &'tree #ty {
                #[bityzba::requires(true)]
                #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) { walker.walk_atom(super::AtomRef::#variant(self)); }
            }
        })
    }).collect::<syn::Result<Vec<_>>>()?;
    let projectors = projectors.iter().map(|(_, definition)| definition);
    let recovered_field_exports = use_recovered_fields.then(|| {
        quote! {
            pub type FieldView<'tree, V> =
                ::jbotci_tree::view::FieldView<'tree, V, super::RecoveryTreeItem>;
            pub type TrailingSlice<'tree> =
                &'tree [::jbotci_tree::RecoveryError<super::RecoveryTreeItem>];
        }
    });
    let valid_fn = if use_recovered_fields {
        quote! {
            #[bityzba::contract_trait]
            pub trait ValidSlot {
                type Value: Inspect;
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn valid_slot(&self) -> Option<Self::Value>;
            }
            #[bityzba::contract_trait]
            impl<V: Inspect> ValidSlot for Slot<V> {
                type Value = V;
                #[inline(always)]
                #[bityzba::requires(true)] #[bityzba::ensures(ret.is_some() == self.valid().is_some())]
                fn valid_slot(&self) -> Option<V> { (*self).valid() }
            }
            #[bityzba::contract_trait]
            impl<'tree, V: Inspect> ValidSlot for FieldView<'tree, Slot<V>> {
                type Value = V;
                #[inline(always)]
                #[bityzba::requires(true)] #[bityzba::ensures(ret.is_some() == self.valid().is_some())]
                fn valid_slot(&self) -> Option<V> { (*self).valid() }
            }
            #[bityzba::contract_trait]
            impl<T: ValidSlot + ?Sized> ValidSlot for &T {
                type Value = T::Value;
                #[inline(always)]
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn valid_slot(&self) -> Option<Self::Value> { (**self).valid_slot() }
            }
            /// Project a valid child slot or clean valid field. Prefix and Error give no view.
            #[bityzba::requires(true)]
            #[bityzba::ensures(ret.is_some() == value.valid_slot().is_some())]
            #[inline(always)]
            pub fn valid<S: ValidSlot>(value: S) -> Option<<S::Value as Inspect>::View> {
                value.valid_slot().map(Inspect::inspect)
            }
        }
    } else {
        quote! {
            /// Project a valid child slot. Prefix and Error give no view.
            #[bityzba::requires(true)]
            #[bityzba::ensures(ret.is_some() == value.borrow().valid().is_some())]
            #[inline(always)]
            pub fn valid<V: Inspect>(value: impl ::std::borrow::Borrow<Slot<V>>) -> Option<V::View> {
                value.borrow().valid().map(Inspect::inspect)
            }
        }
    };
    let walkable_field_view = use_recovered_fields.then(|| {
        quote! {
            #[bityzba::contract_trait]
            impl<'tree, V: Walkable<'tree>> Walkable<'tree> for FieldView<'tree, V> {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) {
                    for _ in self.prefix {
                        walker.walk_error();
                    }
                    self.payload.walk_with(walker);
                }
            }
        }
    });
    Ok(quote! {
        /// Shallow read-only projections shared by strict and recovered nodes.
        pub mod view {
            use super::*;
            pub use ::jbotci_tree::view::{Slot, Sequence, ChainView, WithFreeModifiersView};
            #recovered_field_exports
            #[bityzba::requires(true)]
            #[bityzba::ensures(ret.valid().is_some() == matches!(value, super::recovered::Recovered::Valid(_)))]
            #[inline]
            pub fn slot<'tree, T, V: Copy>(value: &'tree super::recovered::Recovered<T>, project: impl FnOnce(&'tree T) -> V) -> Slot<V> {
                match value {
                    super::recovered::Recovered::Valid(value) => Slot::Valid(project(value)),
                    super::recovered::Recovered::Prefix(prefix) => Slot::Prefix(project(&prefix.value)),
                    super::recovered::Recovered::Error(_) => Slot::Error,
                }
            }
            #[bityzba::contract_trait]
            pub trait Inspect: Copy {
                type View;
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn inspect(self) -> Self::View;
                /// Strict nodes and parsed atomic values need no recovery proof.
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn needs_recovery_evidence(self) -> bool;
            }
            #valid_fn
            #[bityzba::contract_trait]
            pub trait AsView<'tree> {
                type Ref: Walkable<'tree>;
                type Kind: ::jbotci_tree::view::SourceKind;
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn as_view(&'tree self) -> Slot<Self::Ref>;
            }
            #[bityzba::contract_trait]
            pub trait Walker<'tree> {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_atom(&mut self, _atom: super::AtomRef<'tree>) {}
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_error(&mut self) {}
                #(#methods)*
            }
            #[bityzba::contract_trait]
            pub trait Walkable<'tree>: Copy {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W);
            }
            #[bityzba::contract_trait]
            impl<'tree, V: Walkable<'tree>> Walkable<'tree> for Slot<V> {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) {
                    match self {
                        Slot::Valid(value) => value.walk_with(walker),
                        Slot::Prefix(value) => { walker.walk_error(); value.walk_with(walker); },
                        Slot::Error => walker.walk_error(),
                    }
                }
            }
            #walkable_field_view
            #[bityzba::contract_trait]
            impl<'tree, V: Walkable<'tree>> Walkable<'tree> for Option<V> {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) { if let Some(value) = self { value.walk_with(walker); } }
            }
            #[bityzba::contract_trait]
            impl<'tree, S, R, V: Walkable<'tree>, P: ::jbotci_tree::view::Projection<'tree, S, R, View = V>> Walkable<'tree> for Sequence<'tree, S, R, V, P> {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) { for value in self { value.walk_with(walker); } }
            }
            #[bityzba::contract_trait]
            impl<'tree, E: Walkable<'tree>, L: Walkable<'tree>> Walkable<'tree> for ChainView<E, L> {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) { self.first.walk_with(walker); self.links.walk_with(walker); }
            }
            #[bityzba::contract_trait]
            impl<'tree, V: Walkable<'tree>, F: Walkable<'tree>> Walkable<'tree> for WithFreeModifiersView<V, F> {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) { self.value.walk_with(walker); self.free_modifiers.walk_with(walker); }
            }
            #[bityzba::contract_trait]
            impl<'tree, A: Walkable<'tree>, B: Walkable<'tree>> Walkable<'tree> for (A, B) {
                #[bityzba::requires(true)] #[bityzba::ensures(true)]
                fn walk_with<W: Walker<'tree> + ?Sized>(self, walker: &mut W) { self.0.walk_with(walker); self.1.walk_with(walker); }
            }
            #(#projectors)*
            #(#atom_impls)*
            #(#definitions)*
            pub mod walk {
                use super::*;
                /// Visit a surviving value without counting its own prefix errors as child errors.
                #[bityzba::requires(true)]
                #[bityzba::ensures(ret == !matches!(value, Slot::Error))]
                pub fn value<'tree, V: Walkable<'tree>, W: Walker<'tree> + ?Sized>(walker: &mut W, value: Slot<V>) -> bool {
                    match value {
                        Slot::Valid(value) | Slot::Prefix(value) => { value.walk_with(walker); true },
                        Slot::Error => false,
                    }
                }
                #(#descents)*
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    // The scanner requires both attributes. rustc counts `requires` as used
    // and reports `ensures` as unused on this module.
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use bityzba_contract_syntax::{bityzba_attribute_name, unraw};
    use quote::quote;
    use syn::{Attribute, Item, parse_quote};

    use super::expand;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_views_keep_a_true_marker_only_without_variant_arms() {
        let file: syn::File = parse_quote! {
            pub struct Leaf {
                pub value: usize,
            }
            pub enum Choice {
                Empty,
                Full(usize),
            }
        };
        for use_recovered_fields in [false, true] {
            let expanded = expand(
                &file.items,
                &BTreeSet::new(),
                &BTreeMap::new(),
                &BTreeMap::new(),
                use_recovered_fields,
            )
            .expect("view expansion");
            let parsed = syn::parse2::<syn::File>(quote!(#expanded)).expect("view tokens parse");
            let mut saw_struct = false;
            let mut saw_enum = false;
            let mut saw_reference = false;
            visit_generated_items(&parsed.items, &mut |item| match item {
                Item::Struct(item) if unraw(&item.ident).to_string().ends_with("View") => {
                    let (whole_true, variant_arm) = invariant_shape(&item.attrs);
                    assert!(
                        whole_true && !variant_arm,
                        "struct view `{}` keeps the sole true marker",
                        item.ident
                    );
                    saw_struct = true;
                }
                Item::Enum(item) if unraw(&item.ident).to_string().ends_with("View") => {
                    let (whole_true, variant_arm) = invariant_shape(&item.attrs);
                    assert!(
                        !whole_true && variant_arm,
                        "enum view `{}` has variant arms and no global true marker",
                        item.ident
                    );
                    saw_enum = true;
                }
                Item::Enum(item) if unraw(&item.ident).to_string().ends_with("Ref") => {
                    let (whole_true, variant_arm) = invariant_shape(&item.attrs);
                    assert!(
                        !whole_true && variant_arm,
                        "reference enum `{}` has Strict and Recovered arms and no global true marker",
                        item.ident
                    );
                    saw_reference = true;
                }
                _ => {}
            });
            assert!(saw_struct, "a struct view is generated");
            assert!(saw_enum, "an enum view is generated");
            assert!(saw_reference, "a reference enum is generated");
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_generated_items(items: &[Item], visit: &mut dyn FnMut(&Item)) {
        for item in items {
            visit(item);
            if let Item::Mod(item) = item
                && let Some((_, nested)) = &item.content
            {
                visit_generated_items(nested, visit);
            }
        }
    }

    /// `true` is a whole-item marker. A token stream that contains `=>` is a variant arm.
    #[requires(true)]
    #[ensures(true)]
    fn invariant_shape(attrs: &[Attribute]) -> (bool, bool) {
        let mut whole_true = false;
        let mut variant_arm = false;
        for attr in attrs {
            let Some(name) = bityzba_attribute_name(attr.path()) else {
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
}
