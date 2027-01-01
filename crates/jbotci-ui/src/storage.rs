use super::*;

#[cfg(target_arch = "wasm32")]
#[requires(true)]
#[ensures(true)]
pub(super) fn current_query() -> String {
    web_sys::window()
        .and_then(|window| window.location().search().ok())
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn load_settings() -> UserSettings {
    let mut settings = UserSettings::default();
    if let Some(theme) = storage_get("jbotci.theme").and_then(|value| parse_theme(&value)) {
        settings.theme = theme;
    }
    if let Some(orthography) =
        storage_get("jbotci.script").and_then(|value| parse_orthography(&value))
    {
        settings.orthography = orthography;
    }
    if let Some(stress) =
        storage_get("jbotci.output.stress").and_then(|value| parse_stress_mark(&value))
    {
        settings.stress = stress;
    }
    if let Some(glides) =
        storage_get("jbotci.output.glides").and_then(|value| parse_glide_mark(&value))
    {
        settings.glides = glides;
    }
    if let Some(depth) = storage_get("jbotci.parsing.error-context-depth")
        .and_then(|value| parse_error_context_depth(&value))
    {
        settings.error_context_depth = depth;
    }
    settings
}

#[requires(true)]
#[ensures(true)]
pub(super) fn load_dialect_settings() -> DialectSettings {
    storage_get(DIALECT_SETTINGS_STORAGE_KEY)
        .and_then(|raw| serde_json::from_str::<DialectSettings>(&raw).ok())
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
pub(super) fn load_dialect_settings_for_action(displayed: &DialectSettings) -> DialectSettings {
    dialect_settings_for_action(
        storage_get(DIALECT_SETTINGS_STORAGE_KEY).as_deref(),
        displayed,
    )
}

#[requires(true)]
#[ensures(true)]
pub(super) fn dialect_settings_for_action(
    raw: Option<&str>,
    displayed: &DialectSettings,
) -> DialectSettings {
    raw.and_then(|raw| serde_json::from_str::<DialectSettings>(raw).ok())
        .unwrap_or_else(|| displayed.clone())
}

#[requires(true)]
#[ensures(true)]
pub(super) fn save_dialect_settings(settings: &DialectSettings) {
    if let Ok(raw) = serde_json::to_string(settings) {
        storage_set(DIALECT_SETTINGS_STORAGE_KEY, &raw);
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_theme(value: &str) -> Option<ThemeMode> {
    match value {
        "auto" | "system" => Some(ThemeMode::Auto),
        "day" | "light" => Some(ThemeMode::Day),
        "night" | "dark" => Some(ThemeMode::Night),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_stress_mark(value: &str) -> Option<StressMark> {
    match value {
        "none" => Some(StressMark::None),
        "acute" => Some(StressMark::Acute),
        "caps" => Some(StressMark::Caps),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_glide_mark(value: &str) -> Option<GlideMark> {
    match value {
        "none" => Some(GlideMark::None),
        "breve" => Some(GlideMark::Breve),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_error_context_depth(value: &str) -> Option<usize> {
    value.trim().parse().ok()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn stress_mark_storage_value(mark: StressMark) -> &'static str {
    match mark {
        StressMark::None => "none",
        StressMark::Acute => "acute",
        StressMark::Caps => "caps",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn glide_mark_storage_value(mark: GlideMark) -> &'static str {
    match mark {
        GlideMark::None => "none",
        GlideMark::Breve => "breve",
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn load_vlacku_jvozba_pane_state() -> VlackuJvozbaPaneState {
    let open = matches!(
        storage_get("jbotci.vlacku.jvozba.open.v1").as_deref(),
        Some("1" | "true")
    );
    let mode = storage_get("jbotci.vlacku.jvozba.mode.v1")
        .as_deref()
        .and_then(parse_vlacku_jvozba_mode)
        .unwrap_or(VlackuJvozbaMode::Lujvo);
    let items = storage_get("jbotci.vlacku.jvozba.items.v1")
        .map(|raw| parse_vlacku_jvozba_items(&raw))
        .unwrap_or_default();
    VlackuJvozbaPaneState { open, mode, items }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn save_vlacku_jvozba_pane_state(
    previous: &VlackuJvozbaPaneState,
    state: &VlackuJvozbaPaneState,
) {
    if previous.open != state.open {
        storage_set(
            "jbotci.vlacku.jvozba.open.v1",
            if state.open { "1" } else { "0" },
        );
    }
    if previous.mode != state.mode {
        storage_set(
            "jbotci.vlacku.jvozba.mode.v1",
            match state.mode {
                VlackuJvozbaMode::Lujvo => "lujvo",
                VlackuJvozbaMode::Cmevla => "cmevla",
            },
        );
    }
    if previous.items != state.items {
        storage_set(
            "jbotci.vlacku.jvozba.items.v1",
            &format_vlacku_jvozba_items(&state.items),
        );
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_vlacku_jvozba_mode(value: &str) -> Option<VlackuJvozbaMode> {
    match value {
        "lujvo" => Some(VlackuJvozbaMode::Lujvo),
        "cmevla" => Some(VlackuJvozbaMode::Cmevla),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_vlacku_jvozba_items(raw: &str) -> Vec<VlackuJvozbaItem> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
        if let Some(items) = value.as_array() {
            return items
                .iter()
                .filter_map(parse_vlacku_jvozba_json_item)
                .collect();
        }
    }
    parse_vlacku_jvozba_legacy_items(raw)
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_vlacku_jvozba_json_item(value: &serde_json::Value) -> Option<VlackuJvozbaItem> {
    let object = value.as_object()?;
    let kind_text = object.get("kind")?.as_str()?;
    let item_kind = match kind_text {
        "word" => VlackuJvozbaItemKind::Word,
        "rafsi" | "fixed-rafsi" => VlackuJvozbaItemKind::FixedRafsi,
        _ => return None,
    };
    let item_value = object.get("value")?.as_str()?.trim();
    if item_value.is_empty() {
        return None;
    }
    let source = object
        .get("source")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let indent_level = object
        .get("indentLevel")
        .or_else(|| object.get("indent_level"))
        .and_then(serde_json::Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(0);
    let entry_index = if item_kind == VlackuJvozbaItemKind::Word
        && object
            .get("dictionarySnapshot")
            .and_then(serde_json::Value::as_str)
            == Some(jbotci_web_core::vlacku_dictionary_snapshot_sha256())
    {
        object
            .get("entryIndex")
            .and_then(serde_json::Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .map(EntryIndex)
    } else {
        None
    };
    Some(VlackuJvozbaItem {
        entry_index,
        kind: item_kind,
        value: item_value.to_owned(),
        source,
        indent_level,
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_vlacku_jvozba_legacy_items(raw: &str) -> Vec<VlackuJvozbaItem> {
    raw.lines()
        .filter_map(|line| {
            let (kind, value) = line.split_once('\t')?;
            let item_kind = match kind {
                "word" => VlackuJvozbaItemKind::Word,
                "rafsi" => VlackuJvozbaItemKind::FixedRafsi,
                _ => return None,
            };
            (!value.is_empty()).then(|| VlackuJvozbaItem {
                entry_index: None,
                kind: item_kind,
                value: value.to_owned(),
                source: None,
                indent_level: 0,
            })
        })
        .collect()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn format_vlacku_jvozba_items(items: &[VlackuJvozbaItem]) -> String {
    let values = items
        .iter()
        .map(|item| {
            let mut value = serde_json::json!({
                "kind": match item.kind {
                    VlackuJvozbaItemKind::Word => "word",
                    VlackuJvozbaItemKind::FixedRafsi => "rafsi",
                },
                "value": item.value.as_str(),
                "source": item.source.as_deref(),
                "indentLevel": item.indent_level,
            });
            if let Some(index) = item.entry_index
                && item.kind == VlackuJvozbaItemKind::Word
            {
                value["entryIndex"] = serde_json::json!(index);
                value["dictionarySnapshot"] =
                    serde_json::json!(jbotci_web_core::vlacku_dictionary_snapshot_sha256());
            }
            value
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&values).unwrap_or_else(|_| "[]".to_owned())
}

#[requires(true)]
#[ensures(true)]
pub(super) fn parse_orthography(value: &str) -> Option<GentufaOrthography> {
    match value {
        "latin" => Some(GentufaOrthography::Latin),
        "cyrillic" => Some(GentufaOrthography::Cyrillic),
        "zbalermorna" => Some(GentufaOrthography::Zbalermorna),
        _ => None,
    }
}

#[cfg(target_arch = "wasm32")]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn storage_get(key: &str) -> Option<String> {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(key).ok().flatten())
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn storage_get(key: &str) -> Option<String> {
    native_storage_get(key)
}

#[cfg(target_arch = "wasm32")]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn storage_set(key: &str, value: &str) {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = storage.set_item(key, value);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn storage_set(key: &str, value: &str) {
    let _ = native_storage_set(key, value);
}

#[cfg(target_arch = "wasm32")]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn session_storage_get(key: &str) -> Option<String> {
    web_sys::window()
        .and_then(|window| window.session_storage().ok().flatten())
        .and_then(|storage| storage.get_item(key).ok().flatten())
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn session_storage_get(key: &str) -> Option<String> {
    native_session_storage()
        .lock()
        .ok()
        .and_then(|values| values.get(key).cloned())
}

#[cfg(target_arch = "wasm32")]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn session_storage_set(key: &str, value: &str) {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.session_storage().ok().flatten())
    {
        let _ = storage.set_item(key, value);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn session_storage_set(key: &str, value: &str) {
    if let Ok(mut values) = native_session_storage().lock() {
        values.insert(key.to_owned(), value.to_owned());
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) static NATIVE_SESSION_STORAGE: jbotci_process_table::ProcessTable<
    Mutex<std::collections::HashMap<String, String>>,
> = jbotci_process_table::ProcessTable::new(|| Mutex::new(std::collections::HashMap::new()));

#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn native_session_storage() -> &'static Mutex<std::collections::HashMap<String, String>>
{
    &*NATIVE_SESSION_STORAGE
}

// Test builds keep native settings in memory. No test can read or write
// the real user settings file, and no test must ask for this isolation.
#[cfg(all(not(target_arch = "wasm32"), test))]
pub(super) static NATIVE_SETTINGS_STORAGE: jbotci_process_table::ProcessTable<
    Mutex<std::collections::BTreeMap<String, String>>,
> = jbotci_process_table::ProcessTable::new(|| Mutex::new(std::collections::BTreeMap::new()));

#[cfg(all(not(target_arch = "wasm32"), test))]
#[requires(true)]
#[ensures(true)]
pub(super) fn native_settings_storage() -> &'static Mutex<std::collections::BTreeMap<String, String>>
{
    &*NATIVE_SETTINGS_STORAGE
}

// The embedding setup thread and the UI can save settings at the same time.
#[cfg(not(target_arch = "wasm32"))]
static NATIVE_STORAGE_ACCESS: jbotci_process_table::ProcessTable<Mutex<()>> =
    jbotci_process_table::ProcessTable::new(|| Mutex::new(()));

#[cfg(not(target_arch = "wasm32"))]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn native_storage_get(key: &str) -> Option<String> {
    native_storage_read(key).ok().flatten()
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn native_storage_read(key: &str) -> Result<Option<String>, String> {
    let _access = NATIVE_STORAGE_ACCESS
        .lock()
        .map_err(|_| "failed to lock native settings access".to_owned())?;
    Ok(native_storage_values()?.remove(key))
}

#[cfg(not(target_arch = "wasm32"))]
#[requires(!key.is_empty())]
#[ensures(true)]
pub(super) fn native_storage_set(key: &str, value: &str) -> Result<(), String> {
    let _access = NATIVE_STORAGE_ACCESS
        .lock()
        .map_err(|_| "failed to lock native settings access".to_owned())?;
    let mut values = native_storage_values()?;
    values.insert(key.to_owned(), value.to_owned());
    write_native_storage_values(&values)
}

#[cfg(all(not(target_arch = "wasm32"), test))]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|values| values.keys().all(|key| !key.is_empty())) || ret.is_err())]
pub(super) fn native_storage_values() -> Result<std::collections::BTreeMap<String, String>, String>
{
    native_settings_storage()
        .lock()
        .map(|values| values.clone())
        .map_err(|_| "failed to lock native test settings".to_owned())
}

#[cfg(all(not(target_arch = "wasm32"), not(test)))]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|values| values.keys().all(|key| !key.is_empty())) || ret.is_err())]
pub(super) fn native_storage_values() -> Result<std::collections::BTreeMap<String, String>, String>
{
    let path = native_storage_path()?;
    if !path.is_file() {
        return Ok(std::collections::BTreeMap::new());
    }
    let raw = std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "failed to read native settings `{}`: {error}",
            path.display()
        )
    })?;
    serde_json::from_str(&raw).map_err(|error| {
        format!(
            "failed to parse native settings `{}`: {error}",
            path.display()
        )
    })
}

#[cfg(all(not(target_arch = "wasm32"), test))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn write_native_storage_values(
    values: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    match native_settings_storage().lock() {
        Ok(mut stored) => {
            *stored = values.clone();
            Ok(())
        }
        Err(_) => Err("failed to lock native test settings".to_owned()),
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(test)))]
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.is_empty()))]
pub(super) fn write_native_storage_values(
    values: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let path = native_storage_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "failed to create native settings directory `{}`: {error}",
                parent.display()
            )
        })?;
    }
    let raw = serde_json::to_string_pretty(values)
        .map_err(|error| format!("failed to serialize native settings: {error}"))?;
    std::fs::write(&path, raw).map_err(|error| {
        format!(
            "failed to write native settings `{}`: {error}",
            path.display()
        )
    })
}

#[cfg(all(not(target_arch = "wasm32"), not(test)))]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|path| path.ends_with("ui-settings.json")) || ret.is_err())]
pub(super) fn native_storage_path() -> Result<std::path::PathBuf, String> {
    let dirs = directories::ProjectDirs::from("org", "int19h", "jbotci")
        .ok_or_else(|| "could not resolve native settings directory".to_owned())?;
    Ok(dirs.config_dir().join("ui-settings.json"))
}
