//! Generate heap-queue drops for `tree_model!` nodes.

use std::collections::{BTreeMap, BTreeSet};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Fields, GenericArgument, Ident, Item, ItemEnum, ItemStruct, PathArguments, Type};

#[invariant(true)]
struct Release {
    code: TokenStream,
    releases: bool,
}

#[requires(true)]
#[ensures(true)]
fn empty_release() -> Release {
    Release {
        code: TokenStream::new(),
        releases: false,
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn node_drop_impls(
    items: &[Item],
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> TokenStream {
    let cyclic_nodes = compute_cyclic_nodes(items, node_names, aliases);
    let self_box_targets = compute_self_box_targets(items, aliases);
    let impls = items.iter().filter_map(|item| match item {
        Item::Struct(item) => Some(struct_drop(item, &cyclic_nodes, &self_box_targets, aliases)),
        Item::Enum(item) => Some(enum_drop(item, &cyclic_nodes, &self_box_targets, aliases)),
        Item::Type(_) => None,
        _ => None,
    });
    quote!(#(#impls)*)
}

#[requires(true)]
#[ensures(true)]
fn compute_cyclic_nodes(
    items: &[Item],
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> BTreeSet<String> {
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for item in items {
        match item {
            Item::Struct(item) => {
                let refs = edges.entry(item.ident.to_string()).or_default();
                for field in &item.fields {
                    collect_referenced_nodes(&field.ty, node_names, aliases, refs);
                }
            }
            Item::Enum(item) => {
                let refs = edges.entry(item.ident.to_string()).or_default();
                for variant in &item.variants {
                    for field in &variant.fields {
                        collect_referenced_nodes(&field.ty, node_names, aliases, refs);
                    }
                }
            }
            _ => {}
        }
    }

    let mut in_cycle = BTreeSet::new();
    for start in node_names {
        let mut stack: Vec<&String> = edges
            .get(start)
            .into_iter()
            .flat_map(|neighbors| neighbors.iter())
            .collect();
        let mut visited = BTreeSet::new();
        while let Some(node) = stack.pop() {
            if node == start {
                in_cycle.insert(start.clone());
                break;
            }
            if !visited.insert(node) {
                continue;
            }
            if let Some(neighbors) = edges.get(node) {
                stack.extend(neighbors.iter());
            }
        }
    }

    let mut reaches_cycle = in_cycle.clone();
    let mut changed = true;
    while changed {
        changed = false;
        for (node, neighbors) in &edges {
            if !reaches_cycle.contains(node)
                && neighbors
                    .iter()
                    .any(|neighbor| reaches_cycle.contains(neighbor))
            {
                reaches_cycle.insert(node.clone());
                changed = true;
            }
        }
    }
    reaches_cycle
}

#[requires(true)]
#[ensures(true)]
fn collect_referenced_nodes(
    ty: &Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
    out: &mut BTreeSet<String>,
) {
    let mut seen_aliases = BTreeSet::new();
    collect_referenced_nodes_seen(ty, node_names, aliases, &mut seen_aliases, out);
}

#[requires(true)]
#[ensures(true)]
fn collect_referenced_nodes_seen(
    ty: &Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
    out: &mut BTreeSet<String>,
) {
    match ty {
        Type::Paren(paren) => {
            collect_referenced_nodes_seen(&paren.elem, node_names, aliases, seen_aliases, out);
        }
        Type::Group(group) => {
            collect_referenced_nodes_seen(&group.elem, node_names, aliases, seen_aliases, out);
        }
        Type::Array(array) => {
            collect_referenced_nodes_seen(&array.elem, node_names, aliases, seen_aliases, out);
        }
        Type::Tuple(tuple) => {
            for elem in &tuple.elems {
                collect_referenced_nodes_seen(elem, node_names, aliases, seen_aliases, out);
            }
        }
        Type::Path(path) => {
            if path.qself.is_some() {
                return;
            }
            let Some(segment) = path.path.segments.last() else {
                return;
            };
            let args = type_arguments(&segment.arguments);
            if path.path.segments.len() == 1 && args.is_empty() {
                let name = segment.ident.to_string();
                if node_names.contains(&name) {
                    out.insert(name);
                    return;
                }
                if seen_aliases.insert(name.clone())
                    && let Some(alias) = aliases.get(&name)
                {
                    collect_referenced_nodes_seen(alias, node_names, aliases, seen_aliases, out);
                    seen_aliases.remove(&name);
                }
                return;
            }
            if segment.ident == "WithFreeModifiers"
                && args.len() < 2
                && node_names.contains("FreeModifierSyntax")
            {
                out.insert(String::from("FreeModifierSyntax"));
            }
            for arg in args {
                collect_referenced_nodes_seen(arg, node_names, aliases, seen_aliases, out);
            }
        }
        _ => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn compute_self_box_targets(
    items: &[Item],
    aliases: &BTreeMap<String, Type>,
) -> BTreeMap<String, Ident> {
    let mut targets = BTreeMap::new();
    for item in items {
        let Item::Enum(item) = item else {
            continue;
        };
        let outer_name = item.ident.to_string();
        let has_self_box = item.variants.iter().any(|variant| {
            variant
                .fields
                .iter()
                .any(|field| box_of_specific_node(&field.ty, &outer_name, aliases))
        });
        if has_self_box {
            let drop_ident = if super::enum_uses_data_patterns(item) {
                format_ident!("{}Data", item.ident)
            } else {
                item.ident.clone()
            };
            targets.insert(outer_name, drop_ident);
        }
    }
    targets
}

#[requires(true)]
#[ensures(true)]
fn struct_drop(
    item: &ItemStruct,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
) -> TokenStream {
    let uses_data = super::item_needs_new_macro(&Item::Struct(item.clone()));
    let drop_ident = if uses_data {
        format_ident!("{}Data", item.ident)
    } else {
        item.ident.clone()
    };
    let body = fields_release(
        &item.fields,
        quote!(self),
        cyclic_nodes,
        self_box_targets,
        aliases,
    );
    if !body.releases {
        return TokenStream::new();
    }
    drop_impl(&drop_ident, &body.code)
}

#[requires(true)]
#[ensures(true)]
fn enum_drop(
    item: &ItemEnum,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
) -> TokenStream {
    let uses_data = super::enum_uses_data_patterns(item);
    let outer_ident = &item.ident;
    let drop_ident = if uses_data {
        format_ident!("{}Data", outer_ident)
    } else {
        outer_ident.clone()
    };
    let mut releases = false;
    let arms = item.variants.iter().map(|variant| {
        let name = &variant.ident;
        match &variant.fields {
            Fields::Unit => quote!(Self::#name => {}),
            Fields::Named(fields) => {
                let mut bound_fields = Vec::new();
                let mut has_ignored = false;
                let mut code = TokenStream::new();
                for field in &fields.named {
                    let binding = field.ident.clone().expect("named field");
                    let part = release_type(
                        &field.ty,
                        quote!(#binding),
                        cyclic_nodes,
                        self_box_targets,
                        aliases,
                    );
                    if part.releases {
                        releases = true;
                        bound_fields.push(binding);
                        code.extend(part.code);
                    } else {
                        has_ignored = true;
                    }
                }
                if bound_fields.is_empty() {
                    quote!(Self::#name { .. } => {})
                } else if has_ignored {
                    quote!(Self::#name { #(#bound_fields,)* .. } => { #code })
                } else {
                    quote!(Self::#name { #(#bound_fields,)* } => { #code })
                }
            }
            Fields::Unnamed(fields) => {
                let mut patterns = Vec::new();
                let mut code = TokenStream::new();
                for (index, field) in fields.unnamed.iter().enumerate() {
                    let binding = format_ident!("__field_{index}");
                    let part = release_type(
                        &field.ty,
                        quote!(#binding),
                        cyclic_nodes,
                        self_box_targets,
                        aliases,
                    );
                    if part.releases {
                        releases = true;
                        patterns.push(quote!(#binding));
                        code.extend(part.code);
                    } else {
                        patterns.push(quote!(_));
                    }
                }
                quote!(Self::#name(#(#patterns),*) => { #code })
            }
        }
    });
    let body = quote!(match self { #(#arms)* });
    if !releases {
        return TokenStream::new();
    }
    let mut tokens = drop_impl(&drop_ident, &body);
    if self_box_targets.contains_key(&outer_ident.to_string()) {
        tokens.extend(flatten_box_slot_impl(
            item,
            outer_ident,
            &drop_ident,
            uses_data,
            cyclic_nodes,
            self_box_targets,
            aliases,
        ));
    }
    tokens
}

#[requires(true)]
#[ensures(true)]
fn flatten_box_slot_impl(
    item: &ItemEnum,
    outer_ident: &Ident,
    drop_ident: &Ident,
    uses_data: bool,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
) -> TokenStream {
    let outer_name = outer_ident.to_string();
    let scrutinee = if uses_data {
        quote!(&mut (**__jbotci_slot).0)
    } else {
        quote!(&mut **__jbotci_slot)
    };
    let mut arms = Vec::new();
    let mut has_leaf_variant = false;
    for variant in &item.variants {
        let Some(next_index) = variant
            .fields
            .iter()
            .position(|field| box_of_specific_node(&field.ty, &outer_name, aliases))
        else {
            has_leaf_variant = true;
            continue;
        };
        let variant_ident = &variant.ident;
        let bindings = (0..variant.fields.len())
            .map(|index| format_ident!("__jbotci_field_{index}"))
            .collect::<Vec<_>>();
        let pattern = match &variant.fields {
            Fields::Named(fields) => {
                let entries = fields.named.iter().zip(&bindings).map(|(field, binding)| {
                    let field_name = field.ident.as_ref().expect("named field");
                    quote!(#field_name: #binding)
                });
                quote!(Self::#variant_ident { #(#entries,)* })
            }
            Fields::Unnamed(_) => quote!(Self::#variant_ident(#(#bindings,)*)),
            Fields::Unit => continue,
        };
        let mut reads = Vec::new();
        let mut cleanups = Vec::new();
        for (index, (field, binding)) in variant.fields.iter().zip(&bindings).enumerate() {
            if index == next_index {
                reads.push(quote! {
                    let __jbotci_next = unsafe { ::std::ptr::read(#binding) };
                });
                continue;
            }
            if box_of_node(&field.ty, cyclic_nodes, aliases).is_some() {
                reads.push(quote! {
                    let #binding = unsafe { ::std::ptr::read(#binding) };
                });
                cleanups.push(quote! {
                    ::jbotci_tree::node_drop::enqueue_node(*#binding);
                });
            } else if is_node(&field.ty, cyclic_nodes, aliases) {
                reads.push(quote! {
                    let #binding = unsafe { ::std::ptr::read(#binding) };
                });
                cleanups.push(quote! {
                    ::jbotci_tree::node_drop::enqueue_node(#binding);
                });
            } else if recovered_node(&field.ty, cyclic_nodes, aliases).is_some() {
                reads.push(quote! {
                    let #binding = unsafe { ::std::ptr::read(#binding) };
                });
                cleanups.push(quote! {
                    ::jbotci_tree::node_drop::enqueue_taken_recovered(#binding);
                });
            } else if box_of_recovered_node(&field.ty, cyclic_nodes, aliases).is_some() {
                reads.push(quote! {
                    let #binding = unsafe { ::std::ptr::read(#binding) };
                });
                cleanups.push(quote! {
                    ::jbotci_tree::node_drop::enqueue_taken_recovered(*#binding);
                });
            } else if recovered_of_boxed_node(&field.ty, cyclic_nodes, aliases).is_some() {
                reads.push(quote! {
                    let #binding = unsafe { ::std::ptr::read(#binding) };
                });
                cleanups.push(quote! {
                    ::jbotci_tree::node_drop::enqueue_taken_boxed_recovered(#binding);
                });
            } else {
                let part = release_type(
                    &field.ty,
                    quote!(&mut #binding),
                    cyclic_nodes,
                    self_box_targets,
                    aliases,
                );
                if part.releases {
                    let part_code = part.code;
                    reads.push(quote! {
                        let mut #binding = unsafe { ::std::ptr::read(#binding) };
                    });
                    cleanups.push(quote! {
                        #part_code
                        drop(#binding);
                    });
                } else {
                    reads.push(quote! {
                        let #binding = unsafe { ::std::ptr::read(#binding) };
                    });
                    cleanups.push(quote! {
                        drop(#binding);
                    });
                }
            }
        }
        arms.push(quote! {
            #pattern => {
                // SAFETY: Every field of `**__jbotci_slot` is moved out once via
                // `ptr::read` below with no intervening fallible operation, then
                // `*__jbotci_slot` is overwritten with `__jbotci_next` and the old
                // box allocation is freed via `free_moved_box` without running its
                // destructor.
                #(#reads)*
                let __jbotci_old_raw = ::std::boxed::Box::into_raw(unsafe {
                    ::std::ptr::read(__jbotci_slot)
                });
                unsafe { ::std::ptr::write(__jbotci_slot, __jbotci_next) };
                unsafe { ::jbotci_tree::node_drop::free_moved_box(__jbotci_old_raw) };
                #(#cleanups)*
            }
        });
    }
    if has_leaf_variant {
        arms.push(quote! {
            __jbotci_leaf => {
                // SAFETY: Caller guarantees `*__jbotci_slot` is undergoing
                // destruction and will not be observed by ordinary code. This
                // terminal release pass detaches owned children before field drop
                // glue later drops the surviving `Box` (which runs
                // `__jbotci_release_owned_children` a second, idempotent time
                // before final field destruction).
                unsafe { __jbotci_leaf.__jbotci_release_owned_children() };
                break;
            }
        });
    }
    quote! {
        impl #drop_ident {
            /// # Safety
            /// Must only be called during destruction of the owning node (inside
            /// `Drop::drop`, `with_unique_arc`, or a terminal release pass prior
            /// to final destruction). After return, `*__jbotci_slot` holds the
            /// terminal leaf whose children have already been released; only
            /// subsequent idempotent destruction release operations (such as the
            /// leaf's own `Drop::drop`) and final field destruction may inspect
            /// `*__jbotci_slot`. Ordinary reads, dereferences, or escape to user
            /// code are forbidden.
            unsafe fn __jbotci_flatten_box_slot(__jbotci_slot: &mut ::std::boxed::Box<#outer_ident>) {
                loop {
                    match #scrutinee {
                        #(#arms)*
                    }
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn drop_impl(ident: &Ident, body: &TokenStream) -> TokenStream {
    quote! {
        impl #ident {
            /// # Safety
            /// Must only be called during destruction of `self` — either from
            /// `Drop::drop(&mut self)` immediately before field drop glue runs,
            /// or from a terminal release pass (such as `__jbotci_flatten_box_slot`)
            /// prior to `Drop::drop(&mut self)`, which will run this method a
            /// second time before final field destruction.
            ///
            /// Every release operation performed here is idempotent on
            /// already-released fields (empty containers, `Recovered::Released`,
            /// and immortal sentinel `Arc`s with strong count >= 2). After
            /// return, only repeat destruction release operations and final field
            /// destruction may inspect `self`; ordinary reads, dereferences, or
            /// escape to user code are forbidden.
            unsafe fn __jbotci_release_owned_children(&mut self) {
                #body
            }
        }

        impl Drop for #ident {
            fn drop(&mut self) {
                // SAFETY: `drop` runs only during destruction of `self`,
                // satisfying both `drop_tree_node` and the supplied
                // `Self::__jbotci_release_owned_children` callback (whether on a
                // first pass or as an idempotent repeat pass after
                // `__jbotci_flatten_box_slot`); only the compiler's field drop
                // glue runs afterwards, with no ordinary observation or escape to
                // user code.
                unsafe {
                    ::jbotci_tree::node_drop::drop_tree_node(
                        self,
                        Self::__jbotci_release_owned_children,
                    );
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn fields_release(
    fields: &Fields,
    receiver: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
) -> Release {
    let mut code = TokenStream::new();
    let mut releases = false;
    for (index, field) in fields.iter().enumerate() {
        let place = match &field.ident {
            Some(name) => quote!((&mut #receiver.#name)),
            None => {
                let index = syn::Index::from(index);
                quote!((&mut #receiver.#index))
            }
        };
        let part = release_type(&field.ty, place, cyclic_nodes, self_box_targets, aliases);
        releases |= part.releases;
        code.extend(part.code);
    }
    Release { code, releases }
}

#[requires(true)]
#[ensures(true)]
fn release_type(
    ty: &Type,
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
) -> Release {
    let mut seen = BTreeSet::new();
    release_type_seen(
        ty,
        place,
        cyclic_nodes,
        self_box_targets,
        aliases,
        &mut seen,
    )
}

#[requires(true)]
#[ensures(true)]
fn release_type_seen(
    ty: &Type,
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    match ty {
        Type::Paren(paren) => release_type_seen(
            &paren.elem,
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        Type::Group(group) => release_type_seen(
            &group.elem,
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        Type::Array(array) => release_sequence(
            Some(&array.elem),
            false,
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        Type::Tuple(tuple) => release_projected(
            place,
            tuple
                .elems
                .iter()
                .enumerate()
                .map(|(index, elem)| {
                    let index = syn::Index::from(index);
                    (quote!(#index), elem)
                })
                .collect(),
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        Type::Path(path) => release_path(
            path,
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        _ => empty_release(),
    }
}

#[requires(true)]
#[ensures(true)]
fn release_path(
    path: &syn::TypePath,
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    if path.qself.is_some() {
        return empty_release();
    }
    let Some(segment) = path.path.segments.last() else {
        return empty_release();
    };
    let args = type_arguments(&segment.arguments);
    if path.path.segments.len() == 1 && args.is_empty() {
        let name = segment.ident.to_string();
        if aliases.contains_key(&name) {
            if !seen_aliases.insert(name.clone()) {
                return empty_release();
            }
            let part = release_type_seen(
                &aliases[&name],
                place,
                cyclic_nodes,
                self_box_targets,
                aliases,
                seen_aliases,
            );
            seen_aliases.remove(&name);
            return part;
        }
    }
    let name = segment.ident.to_string();
    if path.path.segments.len() == 1 && cyclic_nodes.contains(&name) && args.is_empty() {
        // The child node drops itself. A by-value field has one extra frame.
        return empty_release();
    }
    match name.as_str() {
        "Arc" => release_arc_type(
            args.first().copied(),
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        "Option" => release_option(
            args.first().copied(),
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        "Vec" | "SmallVec" => release_sequence(
            sequence_elem(name.as_str(), &args),
            true,
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        "Vec1" | "SmallVec1" => release_sequence(
            sequence_elem(name.as_str(), &args),
            false,
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        "Box" => {
            let Some(inner) = args.first().copied() else {
                return empty_release();
            };
            if let Some(target_name) = resolve_node_name(inner, cyclic_nodes, aliases) {
                if let Some(target_drop) = self_box_targets.get(&target_name) {
                    return Release {
                        code: quote! {
                            // SAFETY: Called only during destruction (`Drop::drop`,
                            // `with_unique_arc`, or a terminal release pass in
                            // `__jbotci_flatten_box_slot`); only repeat idempotent
                            // release passes and final field destruction may inspect
                            // `*#place` afterwards, with no ordinary read, dereference,
                            // or escape to user code.
                            unsafe { #target_drop::__jbotci_flatten_box_slot(#place) };
                        },
                        releases: true,
                    };
                }
                // A required `Box<Node>` without direct self-box recursion has no empty
                // stand-in. Its drop stays one frame deeper than the node drop.
                // `Option<Box<Node>>` and `Vec<Box<Node>>` move the node out before that drop.
                return empty_release();
            }
            release_type_seen(
                inner,
                quote!(#place.as_mut()),
                cyclic_nodes,
                self_box_targets,
                aliases,
                seen_aliases,
            )
        }
        "WithFreeModifiers" => release_with_free_modifiers(
            &args,
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        "Chain" => {
            let mut fields = Vec::new();
            if let Some(first) = args.first().copied() {
                fields.push((quote!(first), first));
            }
            if let Some(links) = args.get(1).copied() {
                fields.push((quote!(links), links));
            }
            release_projected(
                place,
                fields,
                cyclic_nodes,
                self_box_targets,
                aliases,
                seen_aliases,
            )
        }
        "Recovered" => release_recovered(
            args.first().copied(),
            place,
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        ),
        _ => empty_release(),
    }
}

#[requires(true)]
#[ensures(true)]
fn release_arc_type(
    inner: Option<&Type>,
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    let Some(inner) = inner else {
        return empty_release();
    };
    if is_node(inner, cyclic_nodes, aliases) {
        return Release {
            code: quote! {
                // SAFETY: Called only during destruction (`Drop::drop`, `with_unique_arc`,
                // or a terminal release pass in `__jbotci_flatten_box_slot`); the sentinel
                // `Arc` left in `#place` is only touched by repeat idempotent release
                // passes and final field drop glue, and never dereferenced or exposed.
                unsafe { ::jbotci_tree::node_drop::release_arc(#place) };
            },
            releases: true,
        };
    }
    if recovered_node(inner, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                // SAFETY: Called only during destruction (`Drop::drop`, `with_unique_arc`,
                // or a terminal release pass in `__jbotci_flatten_box_slot`); the sentinel
                // `Arc` left in `#place` is only touched by repeat idempotent release
                // passes and final field drop glue, and never dereferenced or exposed.
                unsafe { ::jbotci_tree::node_drop::release_arc_recovered(#place) };
            },
            releases: true,
        };
    }
    if !contains_node(inner, cyclic_nodes, aliases) {
        return empty_release();
    }
    let inner_release = release_type_seen(
        inner,
        quote!(__jbotci_arc_value),
        cyclic_nodes,
        self_box_targets,
        aliases,
        seen_aliases,
    );
    if !inner_release.releases {
        return empty_release();
    }
    let inner_code = inner_release.code;
    Release {
        code: quote! {
            // SAFETY: Called only during destruction (`Drop::drop`, an enclosing
            // `with_unique_arc`, or a terminal release pass in `__jbotci_flatten_box_slot`);
            // the sentinel `Arc` left in `#place` is only touched by repeat idempotent
            // release passes and final field drop glue, and `with_unique_arc` drops
            // `__jbotci_arc_value` right after this closure without ordinary observation
            // or escape to user code.
            unsafe {
                ::jbotci_tree::node_drop::with_unique_arc(#place, |__jbotci_arc_value| {
                    #inner_code
                });
            }
        },
        releases: true,
    }
}

#[requires(true)]
#[ensures(true)]
fn release_option(
    inner: Option<&Type>,
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    let Some(inner) = inner else {
        return empty_release();
    };
    if is_node(inner, cyclic_nodes, aliases) {
        return Release {
            code: quote! {
                if let Some(__jbotci_node) = #place.take() {
                    ::jbotci_tree::node_drop::enqueue_node(__jbotci_node);
                }
            },
            releases: true,
        };
    }
    if let Some(boxed) = box_of_node(inner, cyclic_nodes, aliases) {
        let _ = boxed;
        return Release {
            code: quote! {
                if let Some(__jbotci_boxed) = #place.take() {
                    ::jbotci_tree::node_drop::enqueue_node(*__jbotci_boxed);
                }
            },
            releases: true,
        };
    }
    if recovered_node(inner, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                if let Some(__jbotci_recovered) = #place.take() {
                    ::jbotci_tree::node_drop::enqueue_taken_recovered(__jbotci_recovered);
                }
            },
            releases: true,
        };
    }
    if box_of_recovered_node(inner, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                if let Some(__jbotci_boxed) = #place.take() {
                    ::jbotci_tree::node_drop::enqueue_taken_recovered(*__jbotci_boxed);
                }
            },
            releases: true,
        };
    }
    if recovered_of_boxed_node(inner, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                if let Some(__jbotci_recovered) = #place.take() {
                    ::jbotci_tree::node_drop::enqueue_taken_boxed_recovered(__jbotci_recovered);
                }
            },
            releases: true,
        };
    }
    let inner_release = release_type_seen(
        inner,
        quote!(__jbotci_item),
        cyclic_nodes,
        self_box_targets,
        aliases,
        seen_aliases,
    );
    if !inner_release.releases {
        return empty_release();
    }
    let inner_code = inner_release.code;
    Release {
        code: quote! {
            if let Some(__jbotci_item) = #place.as_mut() {
                #inner_code
            }
        },
        releases: true,
    }
}

#[requires(true)]
#[ensures(true)]
fn release_projected(
    place: TokenStream,
    fields: Vec<(TokenStream, &Type)>,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    let mut code = TokenStream::new();
    let mut releases = false;
    for (field, ty) in fields {
        let part = release_type_seen(
            ty,
            quote!((&mut __jbotci_base.#field)),
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        );
        releases |= part.releases;
        code.extend(part.code);
    }
    if !releases {
        return empty_release();
    }
    Release {
        code: quote! {
            {
                let __jbotci_base = #place;
                #code
            }
        },
        releases: true,
    }
}

#[requires(true)]
#[ensures(true)]
fn release_with_free_modifiers(
    args: &[&Type],
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    let mut code = TokenStream::new();
    let mut releases = false;
    if let Some(value) = args.first().copied() {
        let part = release_type_seen(
            value,
            quote!((&mut __jbotci_base.value)),
            cyclic_nodes,
            self_box_targets,
            aliases,
            seen_aliases,
        );
        releases |= part.releases;
        code.extend(part.code);
    }
    // `free_modifiers` stores `Vec<F>`. `F` is the second type argument.
    // A missing argument uses the recovered default element.
    let modifiers: Type = match args.get(1).copied() {
        Some(modifiers) => syn::parse_quote!(Vec<#modifiers>),
        None => syn::parse_quote!(Vec<Recovered<FreeModifierSyntax>>),
    };
    let part = release_type_seen(
        &modifiers,
        quote!((&mut __jbotci_base.free_modifiers)),
        cyclic_nodes,
        self_box_targets,
        aliases,
        seen_aliases,
    );
    releases |= part.releases;
    code.extend(part.code);
    if !releases {
        return empty_release();
    }
    Release {
        code: quote! {
            {
                let __jbotci_base = #place;
                #code
            }
        },
        releases: true,
    }
}

#[requires(true)]
#[ensures(true)]
fn release_sequence(
    elem: Option<&Type>,
    can_take: bool,
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    let Some(elem) = elem else {
        return empty_release();
    };
    if can_take && is_node(elem, cyclic_nodes, aliases) {
        return Release {
            code: quote! {
                for __jbotci_node in ::std::mem::take(#place) {
                    ::jbotci_tree::node_drop::enqueue_node(__jbotci_node);
                }
            },
            releases: true,
        };
    }
    if can_take && box_of_node(elem, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                for __jbotci_boxed in ::std::mem::take(#place) {
                    ::jbotci_tree::node_drop::enqueue_node(*__jbotci_boxed);
                }
            },
            releases: true,
        };
    }
    if can_take && recovered_node(elem, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                for __jbotci_recovered in ::std::mem::take(#place) {
                    ::jbotci_tree::node_drop::enqueue_taken_recovered(__jbotci_recovered);
                }
            },
            releases: true,
        };
    }
    if can_take && box_of_recovered_node(elem, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                for __jbotci_boxed in ::std::mem::take(#place) {
                    ::jbotci_tree::node_drop::enqueue_taken_recovered(*__jbotci_boxed);
                }
            },
            releases: true,
        };
    }
    if can_take && recovered_of_boxed_node(elem, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                for __jbotci_recovered in ::std::mem::take(#place) {
                    ::jbotci_tree::node_drop::enqueue_taken_boxed_recovered(__jbotci_recovered);
                }
            },
            releases: true,
        };
    }
    let inner = release_type_seen(
        elem,
        quote!(__jbotci_item),
        cyclic_nodes,
        self_box_targets,
        aliases,
        seen_aliases,
    );
    if !inner.releases {
        return empty_release();
    }
    let inner_code = inner.code;
    Release {
        code: quote! {
            for __jbotci_item in #place.iter_mut() {
                #inner_code
            }
        },
        releases: true,
    }
}

#[requires(true)]
#[ensures(true)]
fn release_recovered(
    inner: Option<&Type>,
    place: TokenStream,
    cyclic_nodes: &BTreeSet<String>,
    self_box_targets: &BTreeMap<String, Ident>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> Release {
    let Some(inner) = inner else {
        return empty_release();
    };
    if is_node(inner, cyclic_nodes, aliases) {
        return Release {
            code: quote! {
                // SAFETY: Called only during destruction (`Drop::drop`, `with_unique_arc`,
                // or a terminal release pass in `__jbotci_flatten_box_slot`); the
                // `Recovered::Released` placeholder left in `#place` is only touched by
                // repeat idempotent release passes and final field drop glue, and never
                // observed by ordinary code.
                unsafe { ::jbotci_tree::node_drop::enqueue_recovered_node(#place) };
            },
            releases: true,
        };
    }
    if box_of_node(inner, cyclic_nodes, aliases).is_some() {
        return Release {
            code: quote! {
                // SAFETY: Called only during destruction (`Drop::drop`, `with_unique_arc`,
                // or a terminal release pass in `__jbotci_flatten_box_slot`); the
                // `Recovered::Released` placeholder left in `#place` is only touched by
                // repeat idempotent release passes and final field drop glue, and never
                // observed by ordinary code.
                unsafe { ::jbotci_tree::node_drop::enqueue_recovered_boxed_node(#place) };
            },
            releases: true,
        };
    }
    let valid = release_type_seen(
        inner,
        quote!(__jbotci_recovered.as_mut()),
        cyclic_nodes,
        self_box_targets,
        aliases,
        seen_aliases,
    );
    let prefix = release_type_seen(
        inner,
        quote!(__jbotci_prefix.value.as_mut()),
        cyclic_nodes,
        self_box_targets,
        aliases,
        seen_aliases,
    );
    if !valid.releases && !prefix.releases {
        return empty_release();
    }
    let valid_code = valid.code;
    let prefix_code = prefix.code;
    Release {
        code: quote! {
            match #place {
                ::jbotci_tree::Recovered::Valid(__jbotci_recovered) => { #valid_code }
                ::jbotci_tree::Recovered::Prefix(__jbotci_prefix) => { #prefix_code }
                ::jbotci_tree::Recovered::Error(_) | ::jbotci_tree::Recovered::Released(_) => {}
            }
        },
        releases: true,
    }
}

#[requires(true)]
#[ensures(true)]
fn sequence_elem<'a>(wrapper: &str, args: &[&'a Type]) -> Option<&'a Type> {
    let inner = args.first().copied()?;
    if matches!(wrapper, "SmallVec" | "SmallVec1")
        && let Type::Array(array) = inner
    {
        return Some(&array.elem);
    }
    Some(inner)
}

#[requires(true)]
#[ensures(true)]
fn type_arguments(arguments: &PathArguments) -> Vec<&Type> {
    let PathArguments::AngleBracketed(arguments) = arguments else {
        return Vec::new();
    };
    arguments
        .args
        .iter()
        .filter_map(|argument| match argument {
            GenericArgument::Type(ty) => Some(ty),
            _ => None,
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn is_node(ty: &Type, node_names: &BTreeSet<String>, aliases: &BTreeMap<String, Type>) -> bool {
    resolve_node_name(ty, node_names, aliases).is_some()
}

#[requires(true)]
#[ensures(true)]
fn resolve_node_name(
    ty: &Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> Option<String> {
    let mut seen = BTreeSet::new();
    resolve_node_name_seen(ty, node_names, aliases, &mut seen)
}

#[requires(true)]
#[ensures(true)]
fn resolve_node_name_seen(
    ty: &Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
    seen: &mut BTreeSet<String>,
) -> Option<String> {
    match ty {
        Type::Paren(paren) => resolve_node_name_seen(&paren.elem, node_names, aliases, seen),
        Type::Group(group) => resolve_node_name_seen(&group.elem, node_names, aliases, seen),
        Type::Path(path) => {
            if path.qself.is_some() || path.path.segments.len() != 1 {
                return None;
            }
            let segment = path.path.segments.last()?;
            if !matches!(segment.arguments, PathArguments::None) {
                return None;
            }
            let name = segment.ident.to_string();
            if node_names.contains(&name) {
                return Some(name);
            }
            if !seen.insert(name.clone()) {
                return None;
            }
            let resolved = aliases
                .get(&name)
                .and_then(|alias| resolve_node_name_seen(alias, node_names, aliases, seen));
            seen.remove(&name);
            resolved
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn box_of_specific_node(ty: &Type, target_name: &str, aliases: &BTreeMap<String, Type>) -> bool {
    let mut seen = BTreeSet::new();
    box_of_specific_node_seen(ty, target_name, aliases, &mut seen)
}

#[requires(true)]
#[ensures(true)]
fn box_of_specific_node_seen(
    ty: &Type,
    target_name: &str,
    aliases: &BTreeMap<String, Type>,
    seen: &mut BTreeSet<String>,
) -> bool {
    match ty {
        Type::Paren(paren) => box_of_specific_node_seen(&paren.elem, target_name, aliases, seen),
        Type::Group(group) => box_of_specific_node_seen(&group.elem, target_name, aliases, seen),
        Type::Path(path) => {
            if path.qself.is_some() {
                return false;
            }
            let Some(segment) = path.path.segments.last() else {
                return false;
            };
            if path.path.segments.len() == 1
                && matches!(segment.arguments, PathArguments::None)
                && let Some(alias) = aliases.get(&segment.ident.to_string())
            {
                let name = segment.ident.to_string();
                if !seen.insert(name.clone()) {
                    return false;
                }
                let matched = box_of_specific_node_seen(alias, target_name, aliases, seen);
                seen.remove(&name);
                return matched;
            }
            if segment.ident != "Box" {
                return false;
            }
            let Some(inner) = type_arguments(&segment.arguments).into_iter().next() else {
                return false;
            };
            let target_set = BTreeSet::from([target_name.to_owned()]);
            resolve_node_name(inner, &target_set, aliases).is_some()
        }
        _ => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn box_of_node<'a>(
    ty: &'a Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> Option<&'a Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    let segment = path.path.segments.last()?;
    if segment.ident != "Box" {
        return None;
    }
    let inner = type_arguments(&segment.arguments).into_iter().next()?;
    is_node(inner, node_names, aliases).then_some(inner)
}

#[requires(true)]
#[ensures(true)]
fn box_of_recovered_node<'a>(
    ty: &'a Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> Option<&'a Type> {
    let inner = wrapper_type_argument(ty, "Box")?;
    recovered_node(inner, node_names, aliases)
}

#[requires(true)]
#[ensures(true)]
fn recovered_of_boxed_node<'a>(
    ty: &'a Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> Option<&'a Type> {
    let inner = wrapper_type_argument(ty, "Recovered")?;
    box_of_node(inner, node_names, aliases)
}

#[requires(!name.is_empty())]
#[ensures(true)]
fn wrapper_type_argument<'a>(ty: &'a Type, name: &str) -> Option<&'a Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    let segment = path.path.segments.last()?;
    if segment.ident != name {
        return None;
    }
    type_arguments(&segment.arguments).into_iter().next()
}

#[requires(true)]
#[ensures(true)]
fn recovered_node<'a>(
    ty: &'a Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> Option<&'a Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    if path.qself.is_some() {
        return None;
    }
    let segment = path.path.segments.last()?;
    if segment.ident != "Recovered" {
        return None;
    }
    let inner = type_arguments(&segment.arguments).into_iter().next()?;
    is_node(inner, node_names, aliases).then_some(inner)
}

#[requires(true)]
#[ensures(true)]
fn contains_node(
    ty: &Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
) -> bool {
    let mut seen = BTreeSet::new();
    contains_node_seen(ty, node_names, aliases, &mut seen)
}

#[requires(true)]
#[ensures(true)]
fn contains_node_seen(
    ty: &Type,
    node_names: &BTreeSet<String>,
    aliases: &BTreeMap<String, Type>,
    seen_aliases: &mut BTreeSet<String>,
) -> bool {
    match ty {
        Type::Paren(paren) => contains_node_seen(&paren.elem, node_names, aliases, seen_aliases),
        Type::Group(group) => contains_node_seen(&group.elem, node_names, aliases, seen_aliases),
        Type::Array(array) => contains_node_seen(&array.elem, node_names, aliases, seen_aliases),
        Type::Tuple(tuple) => tuple
            .elems
            .iter()
            .any(|elem| contains_node_seen(elem, node_names, aliases, seen_aliases)),
        Type::Path(path) => {
            if path.qself.is_some() {
                return false;
            }
            let Some(segment) = path.path.segments.last() else {
                return false;
            };
            let args = type_arguments(&segment.arguments);
            if path.path.segments.len() == 1 && args.is_empty() {
                let name = segment.ident.to_string();
                if node_names.contains(&name) {
                    return true;
                }
                if seen_aliases.insert(name.clone())
                    && let Some(alias) = aliases.get(&name)
                {
                    let found = contains_node_seen(alias, node_names, aliases, seen_aliases);
                    seen_aliases.remove(&name);
                    return found;
                }
                return false;
            }
            let bare_modifiers = segment.ident == "WithFreeModifiers" && args.is_empty();
            args.into_iter()
                .any(|arg| contains_node_seen(arg, node_names, aliases, seen_aliases))
                || bare_modifiers
        }
        _ => false,
    }
}
