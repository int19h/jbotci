//! Discord presentation of typed outcomes.
//!
//! Presenters turn a [`ToolOutcome`] into a [`RenderedResult`]: Discord
//! Markdown chunks, rendered diagnostics, an optional diagram and the status
//! text that closes the input block. They never look at CLI output or format
//! enums, and they never truncate silently: the assembler applies the message
//! budget and turns overflow into an explicit excerpt plus attachment.

pub(crate) mod cukta;
pub(crate) mod diagnostics;
pub(crate) mod gentufa;
pub(crate) mod gimfihi;
pub(crate) mod jvozba;
pub(crate) mod markdown;
pub(crate) mod vlacku;
pub(crate) mod vlasei;
pub(crate) mod vlatai;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};

use self::diagnostics::RenderedDiagnostics;
use super::diagram::DiagramImage;
use super::operations::{PagedResults, RequestValidationError, ToolOutcome};
use super::request::{DiscordRequest, DiscordTool, PageNumber};

/// The status line that closes the input block: the tool name first, then
/// the applied view/page and the diagnostics count, on one line.
#[invariant(text.starts_with(tool.name()) && !text.contains('\n') && !text.contains('\r'))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultStatus {
    pub(crate) tool: DiscordTool,
    pub(crate) text: String,
}

/// What one presenter produced for one request. Every field combination is
/// valid: the status line carries its own invariant and the rest is content.
///
/// A presenter that shows less than it has says so through
/// [`RenderedResult::show_excerpt_of`], which is what makes the assembler
/// attach the complete text. Nothing else in the message may promise a file:
/// only the assembler knows whether one exists.
#[invariant(true)]
#[derive(Debug, Clone)]
pub(crate) struct RenderedResult {
    pub(crate) status: ResultStatus,
    /// Result body chunks in order, each Discord Markdown.
    pub(crate) body: Vec<String>,
    /// Rendered diagnostics: what the message shows, and every diagnostic in
    /// full for the attached result.
    pub(crate) diagnostics: Option<RenderedDiagnostics>,
    /// A short notice kept even under overflow: the explanation of an image
    /// that could not be made, or of a result recomputed by another build.
    pub(crate) notice: Option<String>,
    /// Complete plain text of the result for the attachment.
    pub(crate) full_text: Option<String>,
    /// Whether the body chunks show less than `full_text` holds. The
    /// assembler attaches the complete result whenever this is set, however
    /// short the message turns out to be.
    pub(crate) shows_excerpt: bool,
    pub(crate) image: Option<DiagramImage>,
    /// Where this result sits in a longer list, when it is one. The assembler
    /// turns this into the buttons beside the message; a result that is not a
    /// list leaves it empty and gets none.
    pub(crate) pagination: Option<Pagination>,
}

/// What the message needs to offer page buttons: where the reader is, and
/// which directions exist.
#[invariant(*has_previous == (page.get() > 1), "the first page has nothing before it")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pagination {
    pub(crate) page: PageNumber,
    pub(crate) has_previous: bool,
    pub(crate) has_next: bool,
}

impl Pagination {
    /// The pagination of a page of results.
    #[requires(true)]
    #[ensures(ret.page == results.page && ret.has_next == results.has_more)]
    pub(crate) fn of<T>(results: &PagedResults<T>) -> Self {
        new!(Pagination {
            page: results.page,
            has_previous: results.page.get() > 1,
            has_next: results.has_more,
        })
    }
}

impl RenderedResult {
    #[requires(status.starts_with(tool.name()))]
    #[ensures(ret.tool() == tool)]
    pub(crate) fn new(tool: DiscordTool, status: String) -> Self {
        RenderedResult {
            status: new!(ResultStatus {
                tool,
                text: status.replace(['\n', '\r'], " "),
            }),
            body: Vec::new(),
            diagnostics: None,
            notice: None,
            full_text: None,
            shows_excerpt: false,
            image: None,
            pagination: None,
        }
    }

    #[requires(text_scope.is_exceeded() || status.as_ref().starts_with(tool.name()))]
    #[ensures(ret.tool() == tool)]
    pub(crate) fn new_in_scope(
        tool: DiscordTool,
        status: impl AsRef<str>,
        text_scope: &jbotci_output::budget::TextScope,
    ) -> Self {
        let status = text_scope.copy(status.as_ref());
        Self::new(
            tool,
            if text_scope.is_exceeded() {
                tool.name().to_owned()
            } else {
                status
            },
        )
    }

    /// Record the complete plain text of a result the message shows whole.
    #[requires(true)]
    #[ensures(self.full_text.is_some())]
    pub(crate) fn set_full_text(&mut self, full_text: String) {
        self.full_text = Some(full_text);
    }

    /// Record that the body shows only part of `full_text`. The assembler
    /// attaches the whole of it and says so; presenters never promise a file
    /// themselves, because a promise they cannot keep is worse than a cut.
    #[requires(true)]
    #[ensures(self.shows_excerpt && self.full_text.is_some())]
    pub(crate) fn show_excerpt_of(&mut self, full_text: String) {
        self.full_text = Some(full_text);
        self.shows_excerpt = true;
    }

    /// Attach `diagnostics`, noting when they are shown in part.
    #[requires(true)]
    #[ensures(self.diagnostics.is_some() == old(diagnostics.is_some()))]
    pub(crate) fn set_diagnostics(&mut self, diagnostics: Option<RenderedDiagnostics>) {
        if let Some(diagnostics) = &diagnostics
            && diagnostics.is_excerpt
        {
            self.shows_excerpt = true;
        }
        self.diagnostics = diagnostics;
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn tool(&self) -> DiscordTool {
        self.status.tool
    }
}

/// Status suffix describing the page of a paged result.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub(crate) fn page_status<T>(results: &PagedResults<T>) -> String {
    let page = results.page.get();
    match (results.range(), results.total) {
        // What is shown, and out of how many when that is actually known.
        (Some((first, last)), Some(total)) => format!("{first}-{last} of {total}"),
        (Some((first, last)), None) => format!("{first}-{last}"),
        (None, Some(total)) => format!("page {page}, {total} results"),
        (None, None) => format!("page {page}"),
    }
}

/// Present `outcome` for `request`.
#[requires(true)]
#[ensures(ret.tool() == request.tool())]
fn render_in_scope(
    outcome: &ToolOutcome,
    request: &DiscordRequest,
    text_scope: &jbotci_output::budget::TextScope,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> RenderedResult {
    match (outcome, request) {
        (ToolOutcome::Gentufa(outcome), DiscordRequest::Gentufa(request)) => {
            gentufa::render_in_scope(outcome, request, text_scope)
        }
        (ToolOutcome::Vlasei(outcome), DiscordRequest::Vlasei(request)) => vlasei::render_in_scope(
            &outcome.analysis,
            &outcome.source,
            request,
            text_scope,
            cancellation,
        ),
        (ToolOutcome::Vlatai(report), DiscordRequest::Vlatai(request)) => {
            vlatai::render_in_scope(report, request, text_scope)
        }
        (ToolOutcome::Vlacku(outcome), DiscordRequest::Vlacku(request)) => {
            vlacku::render_in_scope(outcome, request, text_scope)
        }
        (ToolOutcome::Cukta(outcome), DiscordRequest::Cukta(request)) => {
            cukta::render_in_scope(outcome, request, text_scope)
        }
        (ToolOutcome::Jvozba(outcome), DiscordRequest::Jvozba(request)) => {
            jvozba::render_in_scope(outcome, request, text_scope)
        }
        (ToolOutcome::Gimfihi(outcome), DiscordRequest::Gimfihi(request)) => {
            gimfihi::render_in_scope(outcome, request, text_scope)
        }
        (outcome, request) => {
            // The operation layer produces the outcome for the request's own
            // tool; a mismatch is a programming error, reported rather than
            // rendered as someone else's result.
            let mut rendered = RenderedResult::new(
                request.tool(),
                format!("{} · internal error", request.tool()),
            );
            rendered.body.push(markdown::escape(&format!(
                "internal error: {} outcome for a {} request",
                outcome_tool(outcome),
                request.tool()
            )));
            rendered
        }
    }
}

/// Present a request that failed validation, for the slash path where there
/// is no previous result to keep: the problem plus the gear to fix it.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|result| result.tool() == request.tool()) || ret.is_err())]
pub(crate) fn render_validation_error(
    error: &RequestValidationError,
    request: &DiscordRequest,
    limit: jbotci_output::budget::ByteLimit,
) -> Result<RenderedResult, crate::work::WorkError> {
    render_failure(format_args!("{error}"), request, limit)
}

/// Present a failure within the same text budget as a normal result.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|result| result.tool() == request.tool()) || ret.is_err())]
pub(crate) fn render_failure(
    reason: std::fmt::Arguments<'_>,
    request: &DiscordRequest,
    limit: jbotci_output::budget::ByteLimit,
) -> Result<RenderedResult, crate::work::WorkError> {
    let scope = jbotci_output::budget::TextScope::new(limit);
    let reason = scope
        .finish_intermediate(scope.format(reason))
        .map_err(|_| crate::work::WorkError::OutputLimit)?;
    let tool = request.tool();
    let mut rendered =
        RenderedResult::new_in_scope(tool, scope.format(format_args!("{tool} · not run")), &scope);
    let mut shown = scope.buffer();
    for character in reason.chars().take(FAILURE_REASON_CHARS) {
        shown.push(character);
    }
    let shown = shown.into_piece();
    let complete = scope.format(format_args!("Not run: {reason}"));
    rendered.body.push(scope.format(format_args!(
        "**Not run:** {}",
        markdown::escape_in_scope(&shown, &scope)
    )));
    if shown.chars().count() < reason.chars().count() {
        rendered.show_excerpt_of(complete);
    } else {
        rendered.set_full_text(complete);
    }
    rendered.notice = Some(markdown::subtext_in_scope(
        "Use the ⚙️ button to correct the request.",
        &scope,
    ));
    scope
        .finish(String::new())
        .map_err(|_| crate::work::WorkError::OutputLimit)?;
    check_rendered_text(&rendered, limit)?;
    Ok(rendered)
}

/// How much of a failure reason the message itself shows. The whole of it
/// travels with the message either way.
const FAILURE_REASON_CHARS: usize = 500;

#[requires(true)]
#[ensures(true)]
fn outcome_tool(outcome: &ToolOutcome) -> DiscordTool {
    match outcome {
        ToolOutcome::Gentufa(_) => DiscordTool::Gentufa,
        ToolOutcome::Vlasei(_) => DiscordTool::Vlasei,
        ToolOutcome::Vlatai(_) => DiscordTool::Vlatai,
        ToolOutcome::Vlacku(_) => DiscordTool::Vlacku,
        ToolOutcome::Cukta(_) => DiscordTool::Cukta,
        ToolOutcome::Jvozba(_) => DiscordTool::Jvozba,
        ToolOutcome::Gimfihi(_) => DiscordTool::Gimfihi,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_with_limits(
    outcome: &ToolOutcome,
    request: &DiscordRequest,
    limits: jbotci_output::budget::RenderLimits,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<RenderedResult, crate::work::WorkError> {
    let text_scope = jbotci_output::budget::TextScope::new(limits.text);
    let result = render_in_scope(outcome, request, &text_scope, cancellation);
    // A flag set while the view was rendered is the deadline, not a message
    // whose body says the computation stopped.
    if cancellation.is_cancelled() {
        return Err(crate::work::WorkError::TimedOut {
            lane: crate::work::WorkLane::Compute,
        });
    }
    text_scope
        .finish(String::new())
        .map_err(|_| crate::work::WorkError::OutputLimit)?;
    check_rendered_text(&result, limits.text)?;
    Ok(result)
}

#[requires(true)]
#[ensures(true)]
fn check_rendered_text(
    result: &RenderedResult,
    limit: jbotci_output::budget::ByteLimit,
) -> Result<(), crate::work::WorkError> {
    let budget = jbotci_output::budget::OutputBudget::new(limit);
    for text in
        std::iter::once(result.status.text.as_str())
            .chain(result.body.iter().map(String::as_str))
            .chain(result.notice.as_deref())
            .chain(result.full_text.as_deref())
            .chain(result.diagnostics.iter().flat_map(|diagnostics| {
                [diagnostics.shown.as_str(), diagnostics.complete.as_str()]
            }))
    {
        budget
            .charge(text.len())
            .map_err(|_| crate::work::WorkError::OutputLimit)?;
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_output_in_scope(
    result: Result<String, jbotci_output::OutputError>,
    text_scope: &jbotci_output::budget::TextScope,
) -> String {
    match result {
        Ok(text) => text,
        Err(jbotci_output::OutputError::Limit { .. }) => {
            text_scope.reject();
            String::new()
        }
        Err(error) => text_scope.format(format_args!("{error}")),
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn render_cll_in_scope(
    result: Result<String, jbotci_cll::CllError>,
    scope: &jbotci_output::budget::TextScope,
) -> String {
    match result {
        Ok(text) => text,
        Err(jbotci_cll::CllError::OutputLimit { .. }) => {
            scope.reject();
            String::new()
        }
        Err(error) => scope.format(format_args!("{error}")),
    }
}
