use super::*;

static NEXT_DIALECT_EDITOR_KEY: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(1);

#[requires(true)]
#[ensures(true)]
fn next_dialect_editor_key() -> usize {
    NEXT_DIALECT_EDITOR_KEY.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn open_dialect_editor(selection: DialectEditorSelection) -> DialectEditorSelection {
    match selection.into_data() {
        data!(DialectEditorSelection::Custom {
            index,
            name,
            draft,
            ..
        }) => new!(DialectEditorSelection::Custom {
            index,
            name,
            key: next_dialect_editor_key(),
            draft
        }),
        data!(DialectEditorSelection::Builtin { name }) => {
            new!(DialectEditorSelection::Builtin { name })
        }
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|found| found < rows.len() && rows[found].name == name))]
pub(super) fn find_custom_dialect(
    rows: &[CustomDialect],
    index: usize,
    name: &str,
) -> Option<usize> {
    if rows.get(index).is_some_and(|row| row.name == name) {
        Some(index)
    } else {
        rows.iter().position(|row| row.name == name)
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|found| found < settings.custom_dialects.len()))]
pub(super) fn change_custom_definition(
    settings: &mut DialectSettings,
    index: usize,
    name: &str,
    definition: &str,
) -> Option<usize> {
    let found = find_custom_dialect(&settings.custom_dialects, index, name)?;
    settings.custom_dialects[found].definition = definition.to_owned();
    Some(found)
}

#[requires(true)]
#[ensures(ret.is_none_or(|found| found < settings.custom_dialects.len()))]
pub(super) fn change_custom_visibility(
    settings: &mut DialectSettings,
    index: usize,
    name: &str,
    visible: bool,
) -> Option<usize> {
    let found = find_custom_dialect(&settings.custom_dialects, index, name)?;
    settings.custom_dialects[found].show_in_gentufa = visible;
    Some(found)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn remove_custom_dialect(
    settings: &mut DialectSettings,
    index: usize,
    name: &str,
) -> bool {
    let Some(found) = find_custom_dialect(&settings.custom_dialects, index, name) else {
        return false;
    };
    settings.custom_dialects.remove(found);
    true
}

#[requires(true)]
#[ensures(true)]
pub(super) fn change_custom_name(
    settings: &mut DialectSettings,
    index: usize,
    name: &str,
    proposed: &str,
) -> Option<Result<(usize, bool), jbotci_dialect::DialectError>> {
    let found = find_custom_dialect(&settings.custom_dialects, index, name)?;
    Some(
        rename_custom_dialect(&mut settings.custom_dialects, found, proposed)
            .map(|changed| (found, changed)),
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn change_builtin_visibility(settings: &mut DialectSettings, name: &str, visible: bool) {
    if visible {
        settings.hidden_builtin_gentufa_dialects.remove(name);
    } else {
        settings
            .hidden_builtin_gentufa_dialects
            .insert(name.to_owned());
    }
}

/// Which dialect editor is open.
///
/// A custom row keeps its position until Add or Delete. The name field may
/// hold a draft, and that draft is not the row's identity.
#[invariant(::Builtin { name } => !name.is_empty())]
#[invariant(::Custom { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DialectEditorSelection {
    Builtin {
        name: &'static str,
    },
    Custom {
        index: usize,
        name: String,
        key: usize,
        draft: Option<String>,
    },
}

/// The settings page. Its view holds every searchable label in the order
/// that the page draws it.
#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
#[component]
pub(super) fn SettingsPage(find: PageFindPresentation) -> Element {
    render_page_find_presentation(&find)
}

/// Build the settings page from the current settings.
///
/// The view resolves the dialect selection, with its fallback, and the
/// remove confirmation here, so the page and its find index draw the same
/// editor and the same dialog in the same place.
#[requires(true)]
#[ensures(true)]
pub(super) fn settings_page_view(
    settings: Signal<UserSettings>,
    dialect_settings: Signal<DialectSettings>,
    selected_dialect: Signal<DialectEditorSelection>,
    removed_notice: Signal<bool>,
    embedding_settings: Signal<EmbeddingSettingsState>,
    embedding_action: Callback<EmbeddingSettingsAction>,
) -> PageFindView {
    let current = *settings.read();
    let dialects = dialect_settings.read().clone();
    let embedding = embedding_settings.read().clone();
    freeze_page_find_view(page_find_wrap(
        page_find_seq(vec![
            settings_header_view(),
            embedding_settings_view(&embedding, embedding_action),
            parsing_settings_view(settings, current),
            output_settings_view(settings, current),
            dialect_settings_view(
                dialect_settings,
                &dialects,
                selected_dialect,
                removed_notice,
            ),
            if cfg!(target_arch = "wasm32") {
                page_find_wrap(
                    super::problem_report::problem_report_button(
                        new!(struct super::problem_report::ProblemReport {
                            version: super::problem_report::version(), browser: super::problem_report::browser_name(), page: None, error: None, text: None,
                        }),
                    ),
                    |children| rsx! { div { class: "settings-report-action", {children} } },
                )
            } else {
                page_find_empty()
            },
        ]),
        |children| {
            rsx! {
                section { class: "spa-page settings-page",
                    div { class: "page-container settings-container", {children} }
                }
            }
        },
    ))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_header_view() -> PageFindNode {
    let mut children = vec![page_find_wrap(page_find_text("Settings"), |children| {
        rsx! { h1 { {children} } }
    })];
    children.extend(settings_commit_link_view());
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { div { class: "settings-page-header", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_section_heading_view(label: &'static str) -> PageFindNode {
    page_find_wrap(page_find_text(label), |children| {
        rsx! {
            div { class: "settings-section-head",
                h2 { {children} }
            }
        }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parsing_settings_view(
    mut settings: Signal<UserSettings>,
    current: UserSettings,
) -> PageFindNode {
    let value = current.error_context_depth.to_string();
    page_find_wrap(
        page_find_seq(vec![
            settings_section_heading_view("Parsing"),
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(page_find_text("Error context depth"), |children| {
                        rsx! { span { class: "settings-field-label", {children} } }
                    }),
                    page_find_excluded(PageFindExclusion::Control, move || {
                        rsx! {
                            input {
                                class: "settings-text-input settings-number-input",
                                r#type: "number",
                                min: "0",
                                step: "1",
                                value: "{value}",
                                aria_label: "Error context depth",
                                oninput: move |event| {
                                    if let Some(depth) = parse_error_context_depth(&event.value()) {
                                        set_error_context_depth(&mut settings, depth);
                                    }
                                },
                            }
                        }
                    }),
                ]),
                |children| {
                    rsx! { label { class: "settings-field settings-number-field", {children} } }
                },
            ),
        ]),
        |children| rsx! { section { class: "settings-section settings-parsing", {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn output_settings_view(
    settings: Signal<UserSettings>,
    current: UserSettings,
) -> PageFindNode {
    let stress_buttons = [
        (StressMark::None, "none"),
        (StressMark::Acute, "acute"),
        (StressMark::Caps, "caps"),
    ]
    .into_iter()
    .map(|(mark, label)| {
        settings_output_toggle_view(label, current.stress == mark, move || {
            let mut settings = settings;
            set_stress_mark(&mut settings, mark);
        })
    })
    .collect();
    let glide_buttons = [(GlideMark::None, "none"), (GlideMark::Breve, "breve")]
        .into_iter()
        .map(|(mark, label)| {
            settings_output_toggle_view(label, current.glides == mark, move || {
                let mut settings = settings;
                set_glide_mark(&mut settings, mark);
            })
        })
        .collect();
    page_find_wrap(
        page_find_seq(vec![
            settings_section_heading_view("Output"),
            page_find_wrap(
                page_find_seq(vec![
                    settings_output_selector_view(
                        "Stress",
                        "Stress mark rendering",
                        stress_buttons,
                    ),
                    settings_output_selector_view("Glides", "Glide mark rendering", glide_buttons),
                ]),
                |children| rsx! { div { class: "settings-output-grid", {children} } },
            ),
        ]),
        |children| rsx! { section { class: "settings-section settings-output", {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_output_selector_view(
    label: &'static str,
    group_label: &'static str,
    buttons: Vec<PageFindNode>,
) -> PageFindNode {
    page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(page_find_text(label), |children| {
                rsx! { p { class: "settings-output-label", {children} } }
            }),
            page_find_wrap(page_find_seq(buttons), move |children| {
                rsx! {
                    div {
                        class: "settings-output-toggle-group",
                        role: "group",
                        aria_label: group_label,
                        {children}
                    }
                }
            }),
        ]),
        |children| rsx! { div { class: "settings-output-selector", {children} } },
    )
}

#[requires(!label.is_empty())]
#[ensures(true)]
pub(super) fn settings_output_toggle_view(
    label: &'static str,
    active: bool,
    select: impl Fn() + Clone + 'static,
) -> PageFindNode {
    page_find_wrap(page_find_text(label), move |children| {
        let select = select.clone();
        rsx! {
            button {
                class: settings_output_toggle_class(active),
                r#type: "button",
                aria_pressed: pressed_attr(active),
                onclick: move |_| select(),
                {children}
            }
        }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn dialect_settings_view(
    dialect_settings: Signal<DialectSettings>,
    current: &DialectSettings,
    mut selected_dialect: Signal<DialectEditorSelection>,
    mut removed_notice: Signal<bool>,
) -> PageFindNode {
    let requested = selected_dialect.read().clone();
    let resolved = resolve_dialect_editor(current, &requested);
    if resolved != requested {
        selected_dialect.set(resolved.clone());
    }
    let builtin_items = builtin_dialect_names()
        .into_iter()
        .map(|name| {
            let selected = match resolved.as_data() {
                data!(DialectEditorSelection::Builtin { name: selected }) => *selected == name,
                _ => false,
            };
            settings_dialect_list_item_view(
                name.to_owned(),
                class_names("settings-dialect-list-item", &[("is-selected", selected)]),
                selected,
                dialect_settings,
                selected_dialect,
                removed_notice,
                new!(DialectEditorSelection::Builtin { name }),
            )
        })
        .collect::<Vec<_>>();
    let custom_items = current
        .custom_dialects
        .iter()
        .enumerate()
        .map(|(index, custom)| {
            let trimmed = custom.name.trim();
            let label = if trimmed.is_empty() {
                "(unnamed)".to_owned()
            } else {
                trimmed.to_owned()
            };
            let selected = match resolved.as_data() {
                data!(DialectEditorSelection::Custom {
                    index: selected_index,
                    ..
                }) => *selected_index == index,
                _ => false,
            };
            let class_name = class_names(
                "settings-dialect-list-item",
                &[
                    ("is-selected", selected),
                    (
                        "is-invalid",
                        custom_dialect_is_valid(&current.custom_dialects, index).is_err(),
                    ),
                ],
            );
            settings_dialect_list_item_view(
                label,
                class_name,
                selected,
                dialect_settings,
                selected_dialect,
                removed_notice,
                new!(DialectEditorSelection::Custom {
                    index,
                    name: custom.name.clone(),
                    key: 0,
                    draft: None
                }),
            )
        })
        .collect::<Vec<_>>();
    let add_button = page_find_wrap(page_find_text("Add dialect"), move |children| {
        rsx! {
            button {
                class: "settings-dialect-add",
                r#type: "button",
                onclick: move |_| {
                    removed_notice.set(false);
                    add_custom_dialect(dialect_settings, selected_dialect, removed_notice)
                },
                { render_add_icon() }
                span { {children} }
            }
        }
    });
    let editor = match resolved.as_data() {
        data!(DialectEditorSelection::Builtin { name }) => match find_builtin_dialect(name) {
            Some(builtin) => builtin_dialect_editor_view(
                dialect_settings,
                current,
                name,
                builtin.definition,
                removed_notice,
            ),
            None => page_find_wrap(page_find_text("Select a dialect to edit it."), |children| {
                rsx! { p { class: "settings-help-text", {children} } }
            }),
        },
        data!(DialectEditorSelection::Custom { index, draft, .. }) => {
            let index = *index;
            let custom = &current.custom_dialects[index];
            let (validation, name_invalid) =
                custom_dialect_editor_feedback(&current.custom_dialects, index, draft.as_deref());
            custom_dialect_editor_view(
                dialect_settings,
                selected_dialect,
                removed_notice,
                index,
                custom,
                draft.clone(),
                validation,
                name_invalid,
            )
        }
    };
    // A new key builds new fields, so undo history stays on one row.
    // The name and definition stay out of the key. Renames and unrelated
    // list changes must not rebuild a field and remove its focus.
    let editor_key = match resolved.as_data() {
        data!(DialectEditorSelection::Builtin { name }) => format!("builtin:{name}"),
        data!(DialectEditorSelection::Custom { key, .. }) => format!("custom:{key}"),
    };
    page_find_wrap(
        page_find_seq(vec![
            settings_section_heading_view("Lojban dialects"),
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(
                        page_find_seq(vec![
                            settings_dialect_list_group_view("Builtins", builtin_items),
                            settings_dialect_list_group_view(
                                "Custom",
                                vec![page_find_seq(custom_items), add_button],
                            ),
                        ]),
                        |children| {
                            rsx! { nav { class: "settings-dialect-list", aria_label: "Dialects", {children} } }
                        },
                    ),
                    page_find_wrap(page_find_keyed(editor_key, editor), |children| {
                        rsx! { div { class: "settings-dialect-editor", {children} } }
                    }),
                ]),
                |children| rsx! { div { class: "settings-dialect-grid", {children} } },
            ),
        ]),
        |children| rsx! { section { class: "settings-section settings-dialects", {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_dialect_list_group_view(
    heading: &'static str,
    items: Vec<PageFindNode>,
) -> PageFindNode {
    let mut children = vec![page_find_wrap(page_find_text(heading), |children| {
        rsx! { p { class: "settings-dialect-list-heading", {children} } }
    })];
    children.extend(items);
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { div { class: "settings-dialect-list-group", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_dialect_list_item_view(
    label: String,
    class_name: String,
    selected: bool,
    dialect_settings: Signal<DialectSettings>,
    selected_dialect: Signal<DialectEditorSelection>,
    mut removed_notice: Signal<bool>,
    target: DialectEditorSelection,
) -> PageFindNode {
    let title = label.clone();
    page_find_wrap(page_find_text(label), move |children| {
        let target = target.clone();
        let title = title.clone();
        rsx! {
            button {
                class: "{class_name}",
                r#type: "button",
                title: "{title}",
                aria_pressed: pressed_attr(selected),
                onclick: move |_| {
                    removed_notice.set(false);
                    select_dialect_editor(dialect_settings, selected_dialect, removed_notice, target.clone())
                },
                {children}
            }
        }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_field_label_view(label: &'static str) -> PageFindNode {
    page_find_wrap(page_find_text(label), |children| {
        rsx! { span { class: "settings-field-label", {children} } }
    })
}

/// The "Show in gentufa" toggle of the dialect editor. Its checkbox is a
/// control; its label is searchable.
#[requires(true)]
#[ensures(true)]
pub(super) fn settings_dialect_gentufa_toggle_view(
    dialect_name: &str,
    checked: bool,
    toggle: impl Fn() + Clone + 'static,
) -> PageFindNode {
    let disabled = !dialect_name_shows_in_gentufa_picker(dialect_name);
    let class_name = settings_dialect_gentufa_toggle_class(checked, disabled);
    let title = settings_dialect_gentufa_toggle_title(dialect_name);
    page_find_wrap(
        page_find_seq(vec![
            page_find_excluded(PageFindExclusion::Control, move || {
                let toggle = toggle.clone();
                rsx! {
                    input {
                        r#type: "checkbox",
                        checked: checked && !disabled,
                        disabled,
                        onchange: move |_| toggle(),
                    }
                }
            }),
            page_find_wrap(page_find_text("Show in gentufa"), |children| {
                rsx! { span { {children} } }
            }),
        ]),
        move |children| rsx! { label { class: "{class_name}", title, {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn builtin_dialect_editor_view(
    dialect_settings: Signal<DialectSettings>,
    current: &DialectSettings,
    name: &str,
    definition: &'static str,
    removed_notice: Signal<bool>,
) -> PageFindNode {
    let show_in_gentufa = builtin_dialect_shows_in_gentufa(current, name);
    let name_value = name.to_owned();
    let name_for_toggle = name.to_owned();
    page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(
                page_find_seq(vec![
                    dialect_removed_notice_view(*removed_notice.read()),
                    page_find_wrap(
                        page_find_seq(vec![
                            settings_field_label_view("Name"),
                            page_find_excluded(PageFindExclusion::Control, move || {
                                rsx! {
                                    input {
                                        class: "settings-text-input settings-dialect-name",
                                        value: "{name_value}",
                                        readonly: true,
                                        spellcheck: "false",
                                        title: "Builtin dialect names cannot be edited.",
                                        aria_label: "Dialect name",
                                    }
                                }
                            }),
                        ]),
                        |children| {
                            rsx! { label { class: "settings-field settings-dialect-name-field", {children} } }
                        },
                    ),
                    settings_dialect_gentufa_toggle_view(name, show_in_gentufa, move || {
                        let mut removed_notice = removed_notice;
                        removed_notice.set(false);
                        toggle_builtin_dialect_gentufa_visibility(
                            dialect_settings,
                            &name_for_toggle,
                            show_in_gentufa,
                        )
                    }),
                ]),
                |children| {
                    rsx! {
                        div { class: "settings-dialect-name-row",
                            div { class: "settings-dialect-name-stack", {children} }
                        }
                    }
                },
            ),
            settings_dialect_definition_view(
                "settings-dialect-definition-wrap is-readonly",
                page_find_excluded(PageFindExclusion::Control, move || {
                    rsx! {
                        pre { class: "settings-dialect-definition-highlight", aria_hidden: "true",
                            { render_dialect_highlight(definition) }
                        }
                        textarea {
                            class: "settings-text-input settings-dialect-definition",
                            value: "{definition}",
                            readonly: true,
                            spellcheck: "false",
                            title: "Builtin dialect definitions cannot be edited.",
                            aria_label: "Builtin dialect definition",
                        }
                    }
                }),
            ),
            jbotci_dialect::DialectFeature::all()
                .iter()
                .find(|feature| feature.name() == name)
                .map_or_else(page_find_empty, |feature| {
                    page_find_wrap(
                        page_find_text(feature.description()),
                        |children| rsx! {p { {children} }},
                    )
                }),
            settings_dialect_validation_view(None),
        ]),
        |children| {
            rsx! { div { class: "settings-dialect-form settings-dialect-readonly", {children} } }
        },
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn custom_dialect_editor_view(
    dialect_settings: Signal<DialectSettings>,
    selected_dialect: Signal<DialectEditorSelection>,
    mut removed_notice: Signal<bool>,
    index: usize,
    custom: &CustomDialect,
    draft: Option<String>,
    validation: Option<String>,
    name_invalid: bool,
) -> PageFindNode {
    let custom_name = draft.unwrap_or_else(|| custom.name.clone());
    let name_invalid_attr = if name_invalid { "true" } else { "false" };
    let custom_definition = custom.definition.clone();
    let show_in_gentufa = custom.show_in_gentufa;
    let saved_name = custom.name.clone();
    page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(
                page_find_seq(vec![
                    page_find_wrap(
                        page_find_seq(vec![
                            dialect_removed_notice_view(*removed_notice.read()),
                            page_find_wrap(
                                page_find_seq(vec![
                                    settings_field_label_view("Name"),
                                    page_find_excluded(PageFindExclusion::Control, move || {
                                        rsx! {
                                            input {
                                                class: "settings-text-input settings-dialect-name",
                                                value: "{custom_name}",
                                                spellcheck: "false",
                                                aria_label: "Dialect name",
                                                aria_invalid: "{name_invalid_attr}",
                                                oninput: move |event| {
                                                    removed_notice.set(false);
                                                    set_dialect_name_draft(
                                                        selected_dialect,
                                                        index,
                                                        event.value(),
                                                    )
                                                },
                                                onkeydown: move |event| {
                                                    if event.key() == Key::Enter {
                                                        event.prevent_default();
                                                        settle_dialect_name_draft(
                                                            dialect_settings,
                                                            selected_dialect,
                                                            removed_notice,
                                                            false,
                                                        );
                                                    } else if event.key() == Key::Escape {
                                                        event.prevent_default();
                                                        clear_dialect_name_draft(selected_dialect);
                                                    }
                                                },
                                                onblur: move |_| {
                                                    settle_dialect_name_draft(
                                                        dialect_settings,
                                                        selected_dialect,
                                                        removed_notice,
                                                        false,
                                                    );
                                                },
                                            }
                                        }
                                    }),
                                ]),
                                |children| {
                                    rsx! { label { class: "settings-field settings-dialect-name-field", {children} } }
                                },
                            ),
                            settings_dialect_gentufa_toggle_view(
                                &saved_name,
                                show_in_gentufa,
                                move || {
                                    let mut removed_notice = removed_notice;
                                    removed_notice.set(false);
                                    toggle_custom_dialect_gentufa_visibility(
                                        dialect_settings,
                                        selected_dialect,
                                        removed_notice,
                                        !show_in_gentufa,
                                    )
                                },
                            ),
                        ]),
                        |children| rsx! { div { class: "settings-dialect-name-stack", {children} } },
                    ),
                    page_find_excluded(PageFindExclusion::Icon, move || {
                        rsx! {
                            div { class: "settings-dialect-name-actions",
                                button {
                                    class: "settings-dialect-icon-button settings-dialect-delete",
                                    r#type: "button",
                                    aria_label: "Delete custom dialect",
                                    title: "Delete custom dialect",
                                    // Keep focus in the name field. A blur applies a valid
                                    // draft before this click. Delete discards that draft.
                                    onmousedown: move |event| {
                                        event.prevent_default();
                                    },
                                    onclick: move |_| {
                                        removed_notice.set(false);
                                        delete_custom_dialect(dialect_settings, selected_dialect, removed_notice)
                                    },
                                    { render_delete_icon() }
                                }
                            }
                        }
                    }),
                ]),
                |children| rsx! { div { class: "settings-dialect-name-row", {children} } },
            ),
            settings_dialect_definition_view(
                "settings-dialect-definition-wrap",
                page_find_excluded(PageFindExclusion::Control, move || {
                    rsx! {
                        pre { class: "settings-dialect-definition-highlight", aria_hidden: "true",
                            { render_dialect_highlight(&custom_definition) }
                        }
                        textarea {
                            class: "settings-text-input settings-dialect-definition",
                            value: "{custom_definition}",
                            spellcheck: "false",
                            aria_label: "Dialect definition",
                            oninput: move |event| {
                                removed_notice.set(false);
                                update_custom_dialect_definition(
                                    dialect_settings,
                                    selected_dialect,
                                    removed_notice,
                                    &event.value(),
                                )
                            },
                        }
                    }
                }),
            ),
            settings_dialect_validation_view(validation),
        ]),
        |children| rsx! { div { class: "settings-dialect-form", {children} } },
    )
}

#[requires(true)]
#[ensures(true)]
fn dialect_removed_notice_view(removed: bool) -> PageFindNode {
    if removed {
        page_find_wrap(
            page_find_text("This dialect was removed or renamed in another tab."),
            |children| rsx! { p { class: "settings-help-text", role: "status", {children} } },
        )
    } else {
        page_find_seq(Vec::new())
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn settings_dialect_definition_view(
    wrap_class: &'static str,
    editor: PageFindNode,
) -> PageFindNode {
    install_dialect_editor_scroll_controller();
    page_find_wrap(
        page_find_seq(vec![
            settings_field_label_view("Definition"),
            page_find_wrap(editor, move |children| {
                rsx! {
                    div {
                        class: wrap_class,
                        "data-dialect-editor": "true",
                        {children}
                    }
                }
            }),
        ]),
        |children| {
            rsx! { label { class: "settings-field settings-dialect-definition-field", {children} } }
        },
    )
}

#[requires(validation.as_ref().is_none_or(|message| !message.is_empty()))]
#[ensures(true)]
pub(super) fn settings_dialect_validation_view(validation: Option<String>) -> PageFindNode {
    match validation {
        Some(message) => page_find_wrap(page_find_text(message), |children| {
            rsx! { p { class: "settings-dialect-validation is-error", {children} } }
        }),
        None => page_find_wrap(page_find_text("Definition is valid."), |children| {
            rsx! { p { class: "settings-dialect-validation is-ok", {children} } }
        }),
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn embedding_settings_view(
    state: &EmbeddingSettingsState,
    embedding_action: Callback<EmbeddingSettingsAction>,
) -> PageFindNode {
    let locked = state.is_busy() || state.webgpu_available.is_none();
    let webgpu_unavailable = state.webgpu_available == Some(false);
    let kv = |label: &'static str, value: &str| {
        page_find_seq(vec![
            page_find_wrap(page_find_text(label), |children| {
                rsx! { span { class: "settings-kv-label", {children} } }
            }),
            page_find_wrap(page_find_text(value), |children| {
                rsx! { span { class: "settings-kv-value", {children} } }
            }),
        ])
    };
    let select_key = state.selected_model_key.clone();
    let status_label = format!("Semantic search status: {}. {}", state.status, state.detail);
    let mut children = vec![
        page_find_wrap(page_find_text("Semantic search"), |children| {
            rsx! { h2 { {children} } }
        }),
        page_find_wrap(
            page_find_seq(vec![
                page_find_wrap(page_find_text("Embedding model"), |children| {
                    rsx! { span { class: "settings-model-select-label", {children} } }
                }),
                page_find_excluded(PageFindExclusion::Control, move || {
                    rsx! {
                        select {
                            class: "settings-select",
                            value: "{select_key}",
                            disabled: locked,
                            onchange: move |event| {
                                let key = event.value();
                                if !key.is_empty() {
                                    embedding_action
                                        .call(new!(EmbeddingSettingsAction::Select(key)));
                                }
                            },
                            for option in embedding_model_options().iter() {
                                {
                                    let disabled = webgpu_unavailable && option.key != F2LLM_80M_MODEL_KEY;
                                    // The select value property does not stick when the
                                    // options are created in the same render. The selected
                                    // option is what the browser shows.
                                    let selected = option.key == select_key;
                                    rsx! {
                                        option {
                                            value: "{option.key}",
                                            selected,
                                            disabled,
                                            "{option.label}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }),
            ]),
            |children| rsx! { label { class: "settings-model-select-row", {children} } },
        ),
        page_find_wrap(
            page_find_seq(vec![
                kv("Status", &state.status),
                kv("Model", &state.model_size),
                kv("Index", &state.index_size),
            ]),
            move |children| rsx! { div { id: "settings-embedding-status", tabindex: "-1", role: "region", aria_label: "{status_label}", class: "settings-kv-grid", {children} } },
        ),
        page_find_wrap(page_find_text(state.detail.as_str()), |children| {
            rsx! { p { class: "settings-help-text", {children} } }
        }),
        state
            .last_setup_failure
            .as_deref()
            .filter(|_| !state.phase.is_busy())
            .map_or_else(
                || page_find_seq(Vec::new()),
                |reason| {
                    page_find_wrap(
                        page_find_text(format!("The last download failed: {reason}")),
                        |children| rsx! { p { class: "settings-help-text", {children} } },
                    )
                },
            ),
        embedding_progress_view(state),
        page_find_wrap(
            page_find_seq(vec![
                settings_action_button_view(
                    "Download",
                    "settings-action-button",
                    "settings-download",
                    locked || state.model_storage_blocked(),
                    move || embedding_action.call(new!(EmbeddingSettingsAction::Download)),
                ),
                settings_action_button_view(
                    "Update",
                    "settings-action-button",
                    "settings-update",
                    locked || state.model_storage_blocked(),
                    move || embedding_action.call(new!(EmbeddingSettingsAction::Update)),
                ),
                settings_action_button_view(
                    "Remove",
                    "settings-action-button danger",
                    "settings-remove",
                    locked,
                    move || embedding_action.call(new!(EmbeddingSettingsAction::OpenRemove)),
                ),
            ]),
            |children| rsx! { div { class: "settings-actions", {children} } },
        ),
    ];
    if state.remove_confirmation_open {
        children.push(embedding_remove_confirmation_view(
            embedding_action,
            locked,
            &state.selected_model_label,
        ));
    }
    page_find_wrap(page_find_seq(children), |children| {
        rsx! { section { class: "settings-section embeddings-settings", {children} } }
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn embedding_remove_confirmation_view(
    embedding_action: Callback<EmbeddingSettingsAction>,
    locked: bool,
    selected_model_label: &str,
) -> PageFindNode {
    page_find_wrap(
        page_find_seq(vec![
            page_find_wrap(
                page_find_text(format!("Remove {selected_model_label}")),
                |children| rsx! { h3 { {children} } },
            ),
            page_find_wrap(
                page_find_text(
                    "This will remove the selected model files and vector index from this device.",
                ),
                |children| rsx! { p { {children} } },
            ),
            page_find_wrap(
                page_find_seq(vec![
                    settings_action_button_view(
                        "Cancel",
                        "settings-action-button",
                        "settings-remove-cancel",
                        locked,
                        move || embedding_action.call(new!(EmbeddingSettingsAction::CancelRemove)),
                    ),
                    settings_action_button_view(
                        "Remove",
                        "settings-action-button danger",
                        "settings-remove-confirm",
                        locked,
                        move || embedding_action.call(new!(EmbeddingSettingsAction::ConfirmRemove)),
                    ),
                ]),
                |children| rsx! { div { class: "settings-actions", {children} } },
            ),
        ]),
        move |children| {
            rsx! {
                NativeModal {
                    id: "settings-remove-dialog",
                    class: "settings-confirmation-popout",
                    label: "Remove embedding model",
                    description_id: None,
                    on_dismiss: move |_| embedding_action.call(new!(EmbeddingSettingsAction::CancelRemove)),
                    div { class: "settings-confirmation-card", {children} }
                }
            }
        },
    )
}

#[requires(!label.is_empty() && !class_name.is_empty() && !id.is_empty())]
#[ensures(true)]
pub(super) fn settings_action_button_view(
    label: &'static str,
    class_name: &'static str,
    id: &'static str,
    disabled: bool,
    action: impl Fn() + Clone + 'static,
) -> PageFindNode {
    page_find_wrap(page_find_text(label), move |children| {
        let action = action.clone();
        rsx! {
            button {
                class: class_name,
                id,
                r#type: "button",
                disabled,
                autofocus: id == "settings-remove-cancel",
                onclick: move |_| action(),
                {children}
            }
        }
    })
}

/// Run one settings control in the shell that created this callback.
///
/// Discovery has no model yet, so every control waits.
/// Removal reserves its run at the click.
/// The worker then deletes the active model or returns that model's status.
#[requires(true)]
#[ensures(true)]
pub(super) fn dispatch_embedding_settings_action(
    mut embedding_settings: Signal<EmbeddingSettingsState>,
    activity: Signal<AsyncActivityState>,
    action: EmbeddingSettingsAction,
) {
    if embedding_settings.peek().webgpu_available.is_none() {
        return;
    }
    match action.as_data() {
        data!(EmbeddingSettingsAction::Select(key)) => {
            select_embedding_model(embedding_settings, activity, key.clone());
        }
        data!(EmbeddingSettingsAction::Download) => start_embedding_setup(
            embedding_settings,
            activity,
            "Downloading model and preparing the embedding index.",
        ),
        data!(EmbeddingSettingsAction::Update) => start_embedding_setup(
            embedding_settings,
            activity,
            "Checking for a compatible vector pack.",
        ),
        data!(EmbeddingSettingsAction::OpenRemove) => {
            embedding_settings.with_mut(|state| {
                if state.webgpu_available.is_none() || state.is_busy() {
                    return;
                }
                state.remove_confirmation_open = true;
            });
        }
        data!(EmbeddingSettingsAction::CancelRemove) => {
            embedding_settings.with_mut(|state| {
                if state.webgpu_available.is_none() {
                    return;
                }
                state.remove_confirmation_open = false;
                schedule_modal_focus("settings-remove");
            });
        }
        data!(EmbeddingSettingsAction::ConfirmRemove) => {
            let key = embedding_settings.peek().selected_model_key.clone();
            remove_selected_embedding_model(embedding_settings, activity, &key);
            if embedding_settings.peek().is_busy() {
                schedule_modal_focus("settings-embedding-status");
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn select_embedding_model(
    mut embedding_settings: Signal<EmbeddingSettingsState>,
    activity: Signal<AsyncActivityState>,
    next_key: String,
) {
    if !is_supported_embedding_model_key(&next_key) || embedding_settings.peek().is_busy() {
        return;
    }
    let Some(token) = embedding_settings.with_mut(|state| {
        state.corpora.clear();
        state.selected_model_key = next_key.clone();
        state.selected_model_label = embedding_model_label(&next_key).to_owned();
        state.effective_model_key = next_key.clone();
        state.status = "unknown".to_owned();
        state.detail = "Checking embedding storage.".to_owned();
        state.last_setup_failure = None;
        state.last_setup_model_files = None;
        state.model_files = None;
        state.model_size = "unknown".to_owned();
        state.index_size = "unknown".to_owned();
        state.progress_kind = None;
        state.progress_label = None;
        state.progress_loaded = None;
        state.progress_total = None;
        state.progress_percent = None;
        state.remove_confirmation_open = false;
        begin_embedding_run(state, EmbeddingSettingsPhase::Refresh)
    }) else {
        return;
    };
    save_embedding_model_key(&next_key);
    configure_embedding_model_key(&next_key);
    spawn_tracked(activity, AsyncTaskKind::Settings, async move {
        refresh_embedding_settings(embedding_settings, token).await;
    });
}

#[requires(!detail.is_empty())]
#[ensures(true)]
pub(super) fn start_embedding_setup(
    mut embedding_settings: Signal<EmbeddingSettingsState>,
    activity: Signal<AsyncActivityState>,
    detail: &str,
) {
    if embedding_settings.peek().is_busy() {
        return;
    }
    let Some(token) = embedding_settings.with_mut(|state| {
        let token = begin_embedding_run(state, EmbeddingSettingsPhase::ManualSetup)?;
        state.last_setup_failure = None;
        state.last_setup_model_files = None;
        state.model_files = None;
        state.detail = detail.to_owned();
        state.progress_kind = Some("setup".to_owned());
        state.progress_label = Some("Embedding setup".to_owned());
        state.progress_loaded = None;
        state.progress_total = None;
        state.progress_percent = None;
        Some(token)
    }) else {
        return;
    };
    spawn_tracked(activity, AsyncTaskKind::Settings, async move {
        poll_embedding_settings_while_busy(embedding_settings, token).await;
    });
    spawn_tracked(activity, AsyncTaskKind::Settings, async move {
        setup_embeddings(embedding_settings, token).await;
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn remove_selected_embedding_model(
    mut embedding_settings: Signal<EmbeddingSettingsState>,
    activity: Signal<AsyncActivityState>,
    selected_model_key: &str,
) {
    let key = selected_model_key.to_owned();
    {
        let state = embedding_settings.peek();
        if state.is_busy() || !state.remove_confirmation_open || state.selected_model_key != key {
            return;
        }
    }
    let Some(token) = embedding_settings.with_mut(|state| {
        let token = begin_embedding_run(state, EmbeddingSettingsPhase::Remove)?;
        state.detail = "Removing selected embedding model and index.".to_owned();
        state.progress_kind = None;
        state.progress_label = None;
        state.progress_loaded = None;
        state.progress_total = None;
        state.progress_percent = None;
        state.remove_confirmation_open = false;
        Some(token)
    }) else {
        return;
    };
    spawn_tracked(activity, AsyncTaskKind::Settings, async move {
        remove_embeddings(embedding_settings, token).await;
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn embedding_progress_view(state: &EmbeddingSettingsState) -> PageFindNode {
    if !state.is_busy() && state.progress_percent.is_none() {
        return page_find_empty();
    }
    let label = embedding_progress_display_label(state);
    let percent = state.progress_percent;
    let aria_label = label.clone();
    page_find_wrap(
        page_find_seq(vec![
            page_find_excluded(PageFindExclusion::Control, move || match percent {
                Some(percent) => rsx! {
                    progress {
                        class: "settings-progress",
                        max: "100",
                        value: "{percent}",
                        aria_label: "{aria_label}",
                    }
                },
                None => rsx! {
                    progress {
                        class: "settings-progress",
                        aria_label: "{aria_label}",
                    }
                },
            }),
            page_find_wrap(page_find_text(label), |children| {
                rsx! { span { class: "settings-progress-label", {children} } }
            }),
        ]),
        |children| rsx! { div { class: "settings-progress-row", {children} } },
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn settings_output_toggle_class(active: bool) -> &'static str {
    if active {
        "settings-output-toggle active"
    } else {
        "settings-output-toggle"
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn settings_dialect_gentufa_toggle_class(checked: bool, disabled: bool) -> String {
    class_names(
        "settings-toggle settings-dialect-gentufa-toggle",
        &[
            ("is-selected", checked && !disabled),
            ("is-disabled", disabled),
        ],
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn settings_dialect_gentufa_toggle_title(dialect_name: &str) -> &'static str {
    if dialect_name_shows_in_gentufa_picker(dialect_name) {
        "Show this dialect as a checkbox in the Gentufa dialect picker."
    } else {
        "Slash-named dialects can be typed in formulas, but they do not appear as Gentufa checkbox options."
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_add_icon() -> Element {
    rsx! {
        svg {
            class: "settings-dialect-button-icon",
            "viewBox": "0 0 24 24",
            "aria-hidden": "true",
            path {
                d: "M11 5h2v6h6v2h-6v6h-2v-6H5v-2h6z",
                fill: "currentColor",
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn render_delete_icon() -> Element {
    rsx! {
        svg {
            class: "settings-dialect-button-icon",
            "viewBox": "0 0 24 24",
            "aria-hidden": "true",
            path {
                d: "M9 3h6l1 2h4v2H4V5h4zM6 9h12l-1 12H7zM10 11v8h2v-8zM14 11v8h2v-8z",
                fill: "currentColor",
            }
        }
    }
}

#[requires(true)]
#[ensures(match ret.as_data() {
    data!(DialectEditorSelection::Custom { index, draft, .. }) => {
        settings.custom_dialects.get(*index).is_some() && draft.is_none()
    }
    data!(DialectEditorSelection::Builtin { name }) => {
        settings.custom_dialects.is_empty() && find_builtin_dialect(name).is_some()
    }
})]
pub(super) fn initial_dialect_settings_selection(
    settings: &DialectSettings,
) -> DialectEditorSelection {
    if settings.custom_dialects.is_empty() {
        new!(DialectEditorSelection::Builtin { name: "cbm" })
    } else {
        new!(DialectEditorSelection::Custom {
            index: 0,
            name: settings.custom_dialects[0].name.clone(),
            key: 0,
            draft: None,
        })
    }
}

#[requires(true)]
#[ensures(match ret.as_data() {
    data!(DialectEditorSelection::Builtin { name }) => find_builtin_dialect(name).is_some(),
    data!(DialectEditorSelection::Custom { index, .. }) => {
        settings.custom_dialects.get(*index).is_some()
    }
})]
pub(super) fn resolve_dialect_editor(
    settings: &DialectSettings,
    selection: &DialectEditorSelection,
) -> DialectEditorSelection {
    match selection.as_data() {
        data!(DialectEditorSelection::Builtin { name }) if find_builtin_dialect(name).is_some() => {
            selection.clone()
        }
        data!(DialectEditorSelection::Custom {
            index,
            name,
            key,
            draft
        }) => match find_custom_dialect(&settings.custom_dialects, *index, name) {
            Some(index) => new!(DialectEditorSelection::Custom {
                index,
                name: name.clone(),
                key: *key,
                draft: draft.clone()
            }),
            None => initial_dialect_settings_selection(settings),
        },
        _ => initial_dialect_settings_selection(settings),
    }
}

#[requires(index < rows.len())]
#[ensures(match &ret {
    (Some(message), true) => !message.is_empty(),
    (Some(message), false) => !message.is_empty(),
    (None, false) => true,
    (None, true) => false,
})]
fn custom_dialect_editor_feedback(
    rows: &[CustomDialect],
    index: usize,
    draft: Option<&str>,
) -> (Option<String>, bool) {
    let name_text = draft.unwrap_or(rows[index].name.as_str());
    if let Err(error) = custom_dialect_name(rows, Some(index), name_text) {
        return (Some(error.message().to_owned()), true);
    }
    match parse_dialect_definition_with_custom_dialects(rows, &rows[index].definition) {
        Ok(_) => (None, false),
        Err(error) => (Some(error.message().to_owned()), false),
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn builtin_dialect_shows_in_gentufa(settings: &DialectSettings, name: &str) -> bool {
    dialect_name_shows_in_gentufa_picker(name)
        && !settings.hidden_builtin_gentufa_dialects.contains(name)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn set_dialect_settings(
    mut dialect_settings: Signal<DialectSettings>,
    next: DialectSettings,
) {
    save_dialect_settings(&next);
    dialect_settings.set(next);
}

#[requires(true)]
#[ensures(true)]
pub(super) fn add_custom_dialect(
    dialect_settings: Signal<DialectSettings>,
    mut selected_dialect: Signal<DialectEditorSelection>,
    removed_notice: Signal<bool>,
) {
    settle_dialect_name_draft(dialect_settings, selected_dialect, removed_notice, true);
    let mut next = load_dialect_settings_for_action(&dialect_settings.read());
    let index = append_custom_dialect(&mut next);
    let name = next.custom_dialects[index].name.clone();
    set_dialect_settings(dialect_settings, next);
    selected_dialect.set(new!(DialectEditorSelection::Custom {
        index,
        name,
        key: next_dialect_editor_key(),
        draft: None
    }));
}

#[requires(true)]
#[ensures(ret + 1 == settings.custom_dialects.len())]
pub(super) fn append_custom_dialect(settings: &mut DialectSettings) -> usize {
    let name = next_custom_dialect_name(&settings.custom_dialects);
    settings.custom_dialects.push(CustomDialect {
        name: name.clone(),
        definition: String::from("()"),
        show_in_gentufa: dialect_name_shows_in_gentufa_picker(&name),
    });
    settings.custom_dialects.len() - 1
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn next_custom_dialect_name(customs: &[CustomDialect]) -> String {
    let existing = customs
        .iter()
        .map(|custom| custom.name.trim().to_owned())
        .collect::<BTreeSet<_>>();
    for index in 1.. {
        let candidate = format!("custom-{index}");
        if !existing.contains(&candidate) {
            return candidate;
        }
    }
    unreachable!("unbounded custom dialect names must contain a free candidate")
}

#[requires(true)]
#[ensures(true)]
pub(super) fn delete_custom_dialect(
    mut dialect_settings: Signal<DialectSettings>,
    mut selected_dialect: Signal<DialectEditorSelection>,
    mut removed_notice: Signal<bool>,
) {
    let selection = selected_dialect.read().clone();
    let data!(DialectEditorSelection::Custom { index, name, .. }) = selection.as_data() else {
        return;
    };
    let index = *index;
    let mut next = load_dialect_settings_for_action(&dialect_settings.read());
    if !remove_custom_dialect(&mut next, index, name) {
        selected_dialect.set(open_dialect_editor(initial_dialect_settings_selection(
            &next,
        )));
        removed_notice.set(true);
        dialect_settings.set(next);
        return;
    }
    let selected = open_dialect_editor(initial_dialect_settings_selection(&next));
    set_dialect_settings(dialect_settings, next);
    selected_dialect.set(selected);
}

#[requires(true)]
#[ensures(true)]
fn set_dialect_name_draft(
    mut selected_dialect: Signal<DialectEditorSelection>,
    index: usize,
    value: String,
) {
    let selection = selected_dialect.read().clone();
    let data!(DialectEditorSelection::Custom { name, key, .. }) = selection.as_data() else {
        return;
    };
    let name = name.clone();
    let key = *key;
    selected_dialect.set(new!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft: Some(value),
    }));
}

#[requires(true)]
#[ensures(true)]
fn clear_dialect_name_draft(mut selected_dialect: Signal<DialectEditorSelection>) {
    let selection = selected_dialect.read().clone();
    if let data!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft: Some(_),
    }) = selection.as_data()
    {
        let index = *index;
        let name = name.clone();
        let key = *key;
        selected_dialect.set(new!(DialectEditorSelection::Custom {
            index,
            name,
            key,
            draft: None
        }));
    }
}

/// Apply a valid name draft once. `discard_invalid` drops a rejected draft
/// instead of leaving it in the field. That is the row-click and Add path.
/// Enter and blur leave the rejected text on screen.
#[requires(true)]
#[ensures(true)]
fn settle_dialect_name_draft(
    mut dialect_settings: Signal<DialectSettings>,
    mut selected_dialect: Signal<DialectEditorSelection>,
    mut removed_notice: Signal<bool>,
    discard_invalid: bool,
) {
    let selection = selected_dialect.read().clone();
    let data!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft: Some(draft),
    }) = selection.into_data()
    else {
        return;
    };
    let mut next = load_dialect_settings_for_action(&dialect_settings.read());
    let Some(result) = change_custom_name(&mut next, index, &name, &draft) else {
        selected_dialect.set(open_dialect_editor(initial_dialect_settings_selection(
            &next,
        )));
        removed_notice.set(true);
        dialect_settings.set(next);
        return;
    };
    let (index, name) = match result {
        Err(_) if !discard_invalid => {
            dialect_settings.set(next);
            return;
        }
        Ok((index, true)) => {
            set_dialect_settings(dialect_settings, next);
            (index, draft.trim().to_owned())
        }
        Ok((index, false)) => {
            dialect_settings.set(next);
            (index, name)
        }
        Err(_) => {
            dialect_settings.set(next);
            (index, name)
        }
    };
    selected_dialect.set(new!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft: None
    }));
}

#[requires(true)]
#[ensures(true)]
fn select_dialect_editor(
    dialect_settings: Signal<DialectSettings>,
    mut selected_dialect: Signal<DialectEditorSelection>,
    removed_notice: Signal<bool>,
    target: DialectEditorSelection,
) {
    settle_dialect_name_draft(dialect_settings, selected_dialect, removed_notice, true);
    selected_dialect.set(open_dialect_editor(target));
}

#[requires(true)]
#[ensures(true)]
pub(super) fn update_custom_dialect_definition(
    mut dialect_settings: Signal<DialectSettings>,
    mut selected_dialect: Signal<DialectEditorSelection>,
    mut removed_notice: Signal<bool>,
    definition: &str,
) {
    let selection = selected_dialect.read().clone();
    let data!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft
    }) = selection.as_data()
    else {
        return;
    };
    let index = *index;
    let mut next = load_dialect_settings_for_action(&dialect_settings.read());
    let Some(index) = change_custom_definition(&mut next, index, name, definition) else {
        selected_dialect.set(open_dialect_editor(initial_dialect_settings_selection(
            &next,
        )));
        removed_notice.set(true);
        dialect_settings.set(next);
        return;
    };
    let name = name.clone();
    let key = *key;
    let draft = draft.clone();
    set_dialect_settings(dialect_settings, next);
    selected_dialect.set(new!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft
    }));
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_custom_dialect_gentufa_visibility(
    mut dialect_settings: Signal<DialectSettings>,
    mut selected_dialect: Signal<DialectEditorSelection>,
    mut removed_notice: Signal<bool>,
    visible: bool,
) {
    let selection = selected_dialect.read().clone();
    let data!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft
    }) = selection.as_data()
    else {
        return;
    };
    let index = *index;
    let mut next = load_dialect_settings_for_action(&dialect_settings.read());
    let Some(index) = change_custom_visibility(&mut next, index, name, visible) else {
        selected_dialect.set(open_dialect_editor(initial_dialect_settings_selection(
            &next,
        )));
        removed_notice.set(true);
        dialect_settings.set(next);
        return;
    };
    let name = name.clone();
    let key = *key;
    let draft = draft.clone();
    set_dialect_settings(dialect_settings, next);
    selected_dialect.set(new!(DialectEditorSelection::Custom {
        index,
        name,
        key,
        draft
    }));
}

#[requires(true)]
#[ensures(true)]
pub(super) fn toggle_builtin_dialect_gentufa_visibility(
    dialect_settings: Signal<DialectSettings>,
    name: &str,
    currently_visible: bool,
) {
    let mut next = load_dialect_settings_for_action(&dialect_settings.read());
    change_builtin_visibility(&mut next, name, !currently_visible);
    set_dialect_settings(dialect_settings, next);
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn embedding_progress_display_label(state: &EmbeddingSettingsState) -> String {
    let label = state.progress_label.as_deref().unwrap_or("Embedding setup");
    let Some(loaded) = state.progress_loaded else {
        return state
            .progress_percent
            .map(|percent| format!("{label} {percent}%"))
            .unwrap_or_else(|| label.to_owned());
    };
    let Some(total) = state.progress_total else {
        return label.to_owned();
    };
    let progress_suffix = state
        .progress_percent
        .map(|percent| format!(" ({percent}%)"))
        .unwrap_or_default();
    match state.progress_kind.as_deref() {
        Some("download") | Some("validate") => {
            format!(
                "{label} {} / {}{progress_suffix}",
                human_bytes(loaded),
                human_bytes(total)
            )
        }
        _ => format!("{label} {loaded}/{total} rows{progress_suffix}"),
    }
}
