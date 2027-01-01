//! Data and address construction for a user-reviewed problem report.

use super::*;

/// Details captured at the point of failure; the resulting text remains editable.
#[invariant(!version.is_empty() && !browser.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProblemReport {
    pub version: String,
    pub browser: String,
    pub page: Option<String>,
    pub error: Option<String>,
    pub text: Option<String>,
}

impl ProblemReport {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn failure(base_path: &str, route: &WebRoute, error: String) -> Self {
        let text = match route {
            WebRoute::Gentufa(state) => state.text.clone(),
            WebRoute::Vlacku(state) => state.query.clone(),
            WebRoute::Cukta(state) => match &state.view {
                CuktaWebView::Search(search) => search.query.clone(),
                CuktaWebView::Section { reference } => reference.clone(),
                CuktaWebView::Index => String::new(),
            },
            WebRoute::Gimfihi(state) => state
                .sources
                .iter()
                .map(|source| source.word.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        new!(ProblemReport {
            version: version(),
            browser: browser_name(),
            page: Some(page_address(base_path, route)),
            error: Some(error),
            text: Some(text)
        })
    }
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn text(&self) -> String {
        let mut report = if self.error.is_some() {
            "What I did:\n".to_owned()
        } else {
            "What I did or saw:\n".to_owned()
        };
        for (label, value) in [("What happened", &self.error), ("Text", &self.text)] {
            if let Some(value) = value {
                report.push_str(&format!("\n\n{label}:\n{value}"));
            }
        }
        if let Some(page) = &self.page {
            report.push_str(&format!("\n\nPage: {page}"));
        }
        report.push_str(&format!(
            "\n\nVersion: {}\nBrowser: {}",
            self.version, self.browser
        ));
        report
    }
}

/// The same build identity shown in Settings.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(super) fn version() -> String {
    match super::shell::build_commit_info() {
        Some(commit) => format!("{} (commit {})", env!("CARGO_PKG_VERSION"), commit.short),
        None => env!("CARGO_PKG_VERSION").to_owned(),
    }
}

/// Percent-encode the UTF-8 bytes of a query parameter.
#[requires(true)]
#[ensures(true)]
fn encode_parameter(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            write!(&mut encoded, "%{byte:02X}").expect("writing to a String cannot fail");
        }
    }
    encoded
}

/// An address and whether the report must be copied separately.
#[invariant(!url.is_empty())]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReportAddress {
    pub url: String,
    pub needs_paste: bool,
}

// Keep generated addresses within common browser and mail-client limits.
const REPORT_ADDRESS_LIMIT: usize = 2000;

/// The two destinations have different subject parameter names.
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub(super) enum ReportDestination {
    Github,
    Email,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn report_address(
    destination: ReportDestination,
    title: &str,
    report: &str,
    limit: usize,
) -> ReportAddress {
    let (base, subject) = match destination {
        ReportDestination::Github => ("https://github.com/int19h/jbotci/issues/new", "title"),
        ReportDestination::Email => ("mailto:jbotci@int19h.org", "subject"),
    };
    let title = encode_parameter(title);
    let full = format!("{base}?{subject}={title}&body={}", encode_parameter(report));
    if full.len() <= limit {
        new!(ReportAddress {
            url: full,
            needs_paste: false,
        })
    } else {
        new!(ReportAddress {
            url: base.to_owned(),
            needs_paste: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn report_text_keeps_all_user_supplied_fields() {
        let report = new!(ProblemReport {
            version: "1".into(),
            browser: "Browser".into(),
            page: Some("https://jbotci.app/gentufa?q=mi".into()),
            error: Some("worker failed".into()),
            text: Some("mi klama\nle zarci".into()),
        });
        assert_eq!(
            report.text(),
            "What I did:\n\n\nWhat happened:\nworker failed\n\nText:\nmi klama\nle zarci\n\nPage: https://jbotci.app/gentufa?q=mi\n\nVersion: 1\nBrowser: Browser"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn settings_report_has_no_failure_details() {
        let report = new!(ProblemReport {
            version: "1".into(),
            browser: "Browser".into(),
            page: None,
            error: None,
            text: None
        });
        assert_eq!(
            report.text(),
            "What I did or saw:\n\n\nVersion: 1\nBrowser: Browser"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn oversized_addresses_use_the_empty_form() {
        let full = report_address(ReportDestination::Github, "Problem", "é &", usize::MAX);
        assert!(full.url.contains("%C3%A9%20%26"));
        assert!(
            report_address(ReportDestination::Email, "Problem", "é &", usize::MAX)
                .url
                .contains("?subject=Problem&body=%C3%A9%20%26")
        );
        assert!(!full.needs_paste);
        assert_eq!(
            report_address(ReportDestination::Github, "Problem", "é &", full.url.len()),
            full
        );
        assert_eq!(
            report_address(
                ReportDestination::Github,
                "Problem",
                "é &",
                full.url.len() - 1
            ),
            new!(ReportAddress {
                url: "https://github.com/int19h/jbotci/issues/new".into(),
                needs_paste: true
            })
        );
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
export async function jbotciCopyProblemReport(text) {
  try {
    if (!navigator.clipboard?.writeText) throw new Error('clipboard unavailable');
    await navigator.clipboard.writeText(text);
    return true;
  } catch (_) {
    const field = document.querySelector('#problem-report-text');
    if (field) { field.focus(); field.select(); }
    throw new Error('copy failed');
  }
}
"#)]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(catch, js_name = jbotciCopyProblemReport)]
    async fn copy_problem_report_js(text: &str) -> Result<(), wasm_bindgen::JsValue>;
}

#[requires(true)]
#[ensures(true)]
async fn copy_problem_report(text: &str) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        copy_problem_report_js(text).await.is_ok()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        super::vlacku::copy_text_to_clipboard_result(text).is_ok()
    }
}

#[requires(true)]
#[ensures(true)]
fn request_copy(
    text: String,
    mut message: dioxus::prelude::Signal<String>,
    success: &'static str,
    ready: Option<dioxus::prelude::Signal<bool>>,
    current: dioxus::prelude::Signal<String>,
) {
    use dioxus::prelude::*;
    spawn(async move {
        let copied = copy_problem_report(&text).await;
        if *current.read() != text {
            return;
        }
        if let Some(mut ready) = ready {
            ready.set(copied);
        }
        message.set(
            if copied {
                success
            } else {
                "Could not copy. The report is selected: copy it yourself."
            }
            .to_owned(),
        );
    });
}

/// Editable preview. The browser opens links only after an explicit action.
#[allow(non_snake_case)]
#[bityzba::requires(true)]
#[bityzba::ensures(true)]
#[dioxus::prelude::component]
pub(super) fn ProblemReportDialog(
    initial: String,
    on_dismiss: dioxus::prelude::EventHandler<()>,
) -> dioxus::prelude::Element {
    use dioxus::prelude::*;
    let mut text = use_signal(|| initial);
    let mut message = use_signal(String::new);
    let mut github_ready = use_signal(|| false);
    let mut email_ready = use_signal(|| false);
    let github = report_address(
        ReportDestination::Github,
        "Problem with jbotci",
        &text.read(),
        REPORT_ADDRESS_LIMIT,
    );
    let email = report_address(
        ReportDestination::Email,
        "Problem with jbotci",
        &text.read(),
        REPORT_ADDRESS_LIMIT,
    );
    let github_paste = github.needs_paste;
    let email_paste = email.needs_paste;
    rsx! {
        super::modal::NativeModal {
            id: "problem-report-dialog",
            class: "settings-confirmation-popout",
            label: "Report this problem",
            description_id: None,
            on_dismiss: move |_| on_dismiss.call(()),
            div { class: "settings-confirmation-card problem-report-card",
                h2 { "Report this problem" }
                label { r#for: "problem-report-text", "Review and edit your report" }
                textarea {
                    id: "problem-report-text",
                    value: "{text}",
                    autofocus: true,
                    onmounted: move |_| {
                        #[cfg(target_arch = "wasm32")]
                        spawn(async move {
                            let _ = super::eval_in_app_shell("const field = jbotciShell.querySelector('#problem-report-text'); if (field) field.setSelectionRange(field.value.indexOf('\\n') + 1, field.value.indexOf('\\n') + 1); return null;").await;
                        });
                    },
                    oninput: move |event| { text.set(event.value()); github_ready.set(false); email_ready.set(false); message.set(String::new()); },
                }
                p { "An issue on GitHub is public. An email goes only to us." }
                p { class: "problem-report-status", role: "status", "{message}" }
                div { class: "settings-actions",
                    if github_paste && !*github_ready.read() {
                        button { class: "settings-action-button problem-report-action", r#type: "button", onclick: move |_| request_copy(text.read().clone(), message, "Copied. Open the form and paste the report.", Some(github_ready), text), "Open a GitHub issue" }
                    } else {
                        a { class: "settings-action-button problem-report-action", href: "{github.url}", target: "_blank", rel: "noopener noreferrer", "Open a GitHub issue" }
                    }
                    if email_paste && !*email_ready.read() {
                        button { class: "settings-action-button problem-report-action", r#type: "button", onclick: move |_| request_copy(text.read().clone(), message, "Copied. Open the email and paste the report.", Some(email_ready), text), "Send an email" }
                    } else {
                        a { class: "settings-action-button problem-report-action", href: "{email.url}", "Send an email" }
                    }
                    button { class: "settings-action-button problem-report-action", r#type: "button", onclick: move |_| request_copy(text.read().clone(), message, "Copied.", None, text), "Copy" }
                    button { class: "settings-action-button problem-report-action", r#type: "button", onclick: move |_| on_dismiss.call(()), "Cancel" }
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
let reportTrigger;
export function rememberReportTrigger() { reportTrigger = document.activeElement; }
export function restoreReportFocus() {
  const trigger = reportTrigger;
  reportTrigger = null;
  requestAnimationFrame(() => {
    const target = trigger?.isConnected ? trigger : document.querySelector('.spa-main');
    if (target) { if (!target.hasAttribute('tabindex') && target !== trigger) target.setAttribute('tabindex', '-1'); target.focus({preventScroll:true}); }
  });
}
"#)]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = rememberReportTrigger)]
    fn remember_report_trigger();
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = restoreReportFocus)]
    pub(super) fn restore_report_focus();
}

/// Register the button label in the page find view.
#[requires(true)]
#[ensures(true)]
pub(super) fn problem_report_button(report: ProblemReport) -> PageFindNode {
    page_find_wrap(page_find_text("Report this problem"), move |children| {
        let report = report.clone();
        rsx! { ProblemReportButton { report, {children} } }
    })
}

/// Append a report button to a searchable message when reporting is available.
#[requires(true)]
#[ensures(true)]
pub(super) fn problem_report_notice(
    notice: PageFindNode,
    report: Option<ProblemReport>,
) -> PageFindNode {
    let button = if cfg!(target_arch = "wasm32") {
        report
            .map(problem_report_button)
            .unwrap_or_else(page_find_empty)
    } else {
        page_find_empty()
    };
    page_find_wrap(
        page_find_seq(vec![notice, button]),
        |children| rsx! { div { {children} } },
    )
}

/// Open a report without sending or saving its contents.
#[allow(non_snake_case)]
#[bityzba::requires(true)]
#[bityzba::ensures(true)]
#[dioxus::prelude::component]
pub(super) fn ProblemReportButton(
    report: ProblemReport,
    children: dioxus::prelude::Element,
) -> dioxus::prelude::Element {
    use dioxus::prelude::*;
    let mut report_dialog = use_context::<Signal<Option<String>>>();
    rsx! {
        button { class: "settings-action-button problem-report-trigger", r#type: "button", onclick: move |_| {
            #[cfg(target_arch = "wasm32")]
            remember_report_trigger();
            report_dialog.set(Some(report.text()));
        }, {children} }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn browser_name() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsValue;
        web_sys::window()
            .and_then(|window| js_sys::Reflect::get(&window, &JsValue::from_str("navigator")).ok())
            .and_then(|navigator| {
                js_sys::Reflect::get(&navigator, &JsValue::from_str("userAgent")).ok()
            })
            .and_then(|value| value.as_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "Unknown".to_owned())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        "Unknown".to_owned()
    }
}

/// Build the address of the failed request on this browser's origin.
#[requires(true)]
#[ensures(true)]
pub(super) fn page_address(base_path: &str, route: &WebRoute) -> String {
    #[cfg(target_arch = "wasm32")]
    let origin = web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .unwrap_or_default();
    #[cfg(not(target_arch = "wasm32"))]
    let origin = String::new();
    format!("{origin}{}", web_route_url(base_path, route))
}
