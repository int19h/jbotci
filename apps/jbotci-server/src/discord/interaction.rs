//! The interaction endpoint: what Discord sends, and what jbotci does about it.
//!
//! Four kinds arrive at one URL and are handled as four different things: a
//! ping, a slash command, the ⚙️ button, and a form submission. Two deadlines
//! shape everything here. Discord drops an interaction that is not answered
//! within three seconds, and a modal can only be opened by that immediate
//! answer, never after a deferred one, so opening a form does its own work
//! inline while running a tool defers first and edits the message afterwards.
//!
//! What a message says is the state: the ⚙️ button's identifier and the input
//! block beside it rebuild the request, so a form opens correctly after every
//! cache is gone and the process has restarted. Message revisions, per-message
//! locks and reading the published message before writing it are what keep a
//! slow submission from overwriting a newer one.

use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use serde_json::Value;
use tokio::time::{Duration, Instant};

#[cfg(feature = "memory_probe")]
use super::assemble::PreparationProbe;
use super::assemble::{
    AssembleError, AssembleErrorData, AssembledMessage, assemble_admitted, retain_delivery,
};
use super::codec::{
    HeaderDecodeError, INPUT_ATTACHMENT_FILENAME, INPUT_COMPONENT_ID, ModalHeader, PageControl,
    RequestHeader, decode_input_block,
};
use super::components::{
    InteractionResponse, MAX_CONTENT_UNITS, MessageComponent, MessagePayload, PayloadError,
    TYPE_BUTTON, TextDisplay, bound_content, message_fingerprint,
};
use super::dedupe::{Admission, DeliveryTicket, RecentInteractions};
use super::links::{AppLinkTooLarge, app_link};
use super::locks::{MessageGuard, MessageLocks};
use super::modal::{Submission, SubmissionError, build as build_modal, parse_submission};
#[cfg(feature = "memory_probe")]
use super::operations;
use super::operations::{
    CompletedOperation, OperationContext, OperationError, PreflightError, run_request,
};
use super::present::{markdown, render_failure, render_validation_error, render_with_limits};
use super::request::{BuildTag, PublishedRequest, Revision, Snowflake};
#[cfg(feature = "memory_probe")]
use super::request::{DiscordRequest, GentufaOptions, GentufaRequest, SourceText};
use super::schema::{CommandDecodeError, decode_command};
use super::transport::{DiscordApi, InteractionToken, PreparedDelivery, TransportError};
use crate::ToolServices;
use crate::work::{WorkError, WorkGovernor, WorkKeepalive};

/// How long opening a form may take in production. Discord drops an
/// interaction that is not answered within three seconds, and only an
/// immediate answer can be a form. The service reads the budget from
/// `DiscordConfig::form_budget`.
pub(super) const MODAL_BUDGET: Duration = Duration::from_millis(2200);
/// Most bytes a source attachment may carry back into a form.
const SOURCE_ATTACHMENT_CAP: usize = 1 << 20;
/// How long to wait for Discord to create the message its acknowledgement
/// promised, and how often to look.
const ORIGINAL_CREATION_BUDGET: Duration = Duration::from_secs(5);
const ORIGINAL_RETRY_PAUSE: Duration = Duration::from_millis(150);
/// Interactions remembered for duplicate delivery.
const RECENT_INTERACTIONS: usize = 512;
/// Waiters allowed per message, and messages tracked at once.
const LOCKED_MESSAGES: usize = 256;
const WAITERS_PER_MESSAGE: usize = 4;

/// Where this deployment's Discord app lives.
#[invariant(!public_key.is_empty())]
#[invariant(!api_base.is_empty() && !public_base_url.is_empty())]
#[invariant(!form_budget.is_zero())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiscordConfig {
    /// The application's Ed25519 public key, hex, for request signatures.
    pub(crate) public_key: String,
    /// The Discord API root, so tests can point at their own server.
    pub(crate) api_base: String,
    /// The public root of the web app, for "Open in app" links.
    pub(crate) public_base_url: String,
    /// How long reading a message's published state may take when a click
    /// opens a form, turns a page, or submits a form. Production uses
    /// `MODAL_BUDGET`. The budget is also the real socket timeout of the
    /// attachment fetch, so a test that does not test the budget sets a long
    /// one: a paused Tokio clock does not stop the socket timeout.
    pub(crate) form_budget: Duration,
}

/// Everything one interaction needs, shared by every handler.
#[invariant(Arc::ptr_eq(governor, &tools.execution.governor))]
#[derive(Debug)]
pub(crate) struct DiscordService {
    config: DiscordConfig,
    tools: ToolServices,
    api: DiscordApi,
    governor: Arc<WorkGovernor>,
    locks: Arc<MessageLocks>,
    recent: Arc<RecentInteractions>,
    build_tag: BuildTag,
}

#[invariant(true)]
#[derive(Debug)]
struct PreparedResult {
    /// The status text is charged to the admission that `message` holds, so
    /// it comes first and drops before the admission ends (#1335).
    #[cfg_attr(not(feature = "memory_probe"), allow(dead_code))]
    tool_status: String,
    message: AssembledMessage,
}

impl DiscordService {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(config: DiscordConfig, tools: ToolServices) -> Self {
        let api = DiscordApi::with_limit(
            &config.api_base,
            jbotci_output::budget::ByteLimit::new(tools.execution.policy.response_bytes)
                .expect("validated policy"),
        );
        new!(DiscordService {
            config,
            governor: Arc::clone(&tools.execution.governor),
            tools,
            api,
            locks: Arc::new(MessageLocks::new(LOCKED_MESSAGES, WAITERS_PER_MESSAGE)),
            recent: Arc::new(RecentInteractions::new(RECENT_INTERACTIONS)),
            build_tag: BuildTag::current(),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn public_key(&self) -> &str {
        &self.config.public_key
    }

    /// Answer one interaction. The returned response is what Discord reads
    /// immediately; work that outlives it continues in a spawned task under
    /// the same delivery ticket.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn handle(self: &Arc<Self>, body: &Value) -> InteractionResponse {
        let Some(interaction) = Interaction::read(body) else {
            return InteractionResponse::ephemeral(
                "This interaction is not one jbotci understands.",
            );
        };
        match interaction {
            Interaction::Ping => InteractionResponse::Pong,
            Interaction::Command(command) => self.handle_command(command).await,
            Interaction::Component(component) => self.handle_component(component).await,
            Interaction::ModalSubmit(submit) => self.handle_modal_submit(submit).await,
        }
    }

    /// A slash command publishes a result: acknowledge first, then compute and
    /// edit the message the acknowledgement created.
    #[requires(true)]
    #[ensures(true)]
    async fn handle_command(self: &Arc<Self>, command: CommandInteraction) -> InteractionResponse {
        let ticket = match self.recent.admit(&command.id) {
            Admission::First(ticket) => ticket,
            // A redelivery of a command already being handled: acknowledge it
            // the same way and let the first delivery finish the work.
            Admission::Duplicate => return InteractionResponse::DeferredChannelMessage,
            Admission::AtCapacity => {
                return InteractionResponse::ephemeral(
                    "jbotci is handling as much as it can right now; try again in a moment.",
                );
            }
        };
        let request = match decode_command(&command.data) {
            Ok(request) => request,
            Err(error) => return ephemeral_about("Not run.", &command_error_text(&error)),
        };
        // A request whose form could not offer its own link is refused before
        // anything is published, so every published result can reopen.
        if let Err(error) = app_link(&request, &self.config.public_base_url) {
            return ephemeral_about("Not run.", &error.to_string());
        }
        let published = PublishedRequest {
            request,
            revision: Revision::INITIAL,
            initiator: command.actor.clone(),
            build_tag: self.build_tag.clone(),
        };
        let service = Arc::clone(self);
        let ticket = Arc::new(ticket);
        let failure_context = crate::failure::current()
            .with_operation(crate::failure::discord_operation(published.request.tool()));
        tokio::spawn(crate::failure::scope(failure_context, async move {
            service.publish_command(command, published, ticket).await;
        }));
        InteractionResponse::DeferredChannelMessage
    }

    /// Compute and publish a command's first result. Discord creates the
    /// message its acknowledgement promised a moment later, so this waits for
    /// it; and a replayed command whose message already carries a result
    /// leaves it alone, because the reader may have edited it since and
    /// recomputing would put the defaults back.
    #[requires(true)]
    #[ensures(true)]
    async fn publish_command(
        &self,
        command: CommandInteraction,
        published: PublishedRequest,
        ticket: Arc<DeliveryTicket>,
    ) {
        let published = Arc::new(published);
        let deadline = Instant::now() + self.tools.execution.policy.deadline;
        let keepalive: WorkKeepalive = ticket.clone();
        let target = Target {
            application_id: command.application_id.clone(),
            token: command.token.clone(),
        };
        match self
            .await_original(&target, deadline, Some(keepalive.clone()))
            .await
        {
            Ok(message) => {
                if RequestHeader::of_message(&message).is_some() {
                    // Already published, and possibly edited since.
                    return;
                }
            }
            Err(error) => {
                // Whether a result is already published is now unknown, and a
                // first result written over an edited one would lose the
                // reader's work. Publishing on a guess is the worse outcome,
                // so this says what happened and writes nothing.
                self.report_rest_error(
                    &target,
                    "jbotci could not read its own message back, so nothing was published.",
                    &error,
                    deadline,
                    Some(keepalive.clone()),
                )
                .await;
                return;
            }
        }
        // A slash command that cannot run yet is still a result: it carries
        // its ⚙️ form so the reader can complete it.
        let message = match self
            .run_for_publication(
                &published,
                deadline,
                Some(keepalive.clone()),
                command.attachment_limit,
            )
            .await
        {
            Ok(message) => message,
            Err(error) => {
                // The acknowledgement already promised a message. A private
                // note beside an indicator that never resolves would leave
                // the reader watching nothing, so the failure becomes the
                // message instead.
                self.publish_failure(
                    &target,
                    Arc::clone(&published),
                    error,
                    deadline,
                    command.attachment_limit,
                    Some(keepalive),
                )
                .await;
                return;
            }
        };
        self.publish_first(
            &target,
            message
                .wire
                .as_ref()
                .expect("admitted message has prepared delivery"),
            message.delivery_deadline(deadline),
            Some(message.delivery_keepalive(Some(keepalive))),
        )
        .await;
    }

    /// Write a first message, once and only once. Every path that publishes
    /// one reads the message immediately beforehand: a replay that saw a
    /// pending message a moment ago must not overwrite a result published in
    /// the meantime, and a read that fails settles nothing either way, so an
    /// unknown state is a reason to write nothing rather than to write over
    /// it. Failures publish through here for the same reason results do.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn publish_first(
        &self,
        target: &Target,
        wire: &std::sync::Arc<PreparedDelivery>,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        match self
            .read_original(target, deadline, keepalive.clone())
            .await
        {
            Ok(current) if RequestHeader::of_message(&current).is_some() => return,
            Ok(_) => {}
            Err(error) => {
                self.report_rest_error(
                    target,
                    "jbotci could not check the message before publishing, so nothing was written.",
                    &error,
                    deadline,
                    keepalive,
                )
                .await;
                return;
            }
        }
        self.write_and_confirm(target, wire, deadline, keepalive)
            .await;
    }

    /// Finish a first publication whose result could not be produced. Where
    /// the request still travels in a message, the failure carries its ⚙️
    /// form and can be corrected there; where it does not, the message says
    /// so and carries no form, because a form that cannot rebuild its request
    /// would promise more than it can keep.
    #[requires(true)]
    #[ensures(true)]
    async fn publish_failure(
        &self,
        target: &Target,
        published: Arc<PublishedRequest>,
        error: ResultError,
        operation_deadline: Instant,
        attachment_limit: Option<u64>,
        keepalive: Option<WorkKeepalive>,
    ) {
        use crate::error::ServerErrorCode;
        let deadline = error.admission().map_or(operation_deadline, |context| {
            context.deadline.min(operation_deadline)
        });
        let code = result_error_code(&error);
        record_result_error(&error);
        if code == Some(ServerErrorCode::OutputLimit)
            || code == Some(ServerErrorCode::MemoryLimit)
            || (code.is_some_and(|code| code.uses_refusal_grace())
                && (error.admission().is_none() || Instant::now() >= deadline))
        {
            self.publish_refusal(target, code.unwrap(), deadline, keepalive)
                .await;
            return;
        }
        let context = match error.admission() {
            Some(context) => context.clone(),
            None => match self.tools.execution.admit(Some(deadline)).await {
                Ok(context) => context,
                Err(error) => {
                    self.publish_refusal(
                        target,
                        ServerErrorCode::from(&error),
                        deadline,
                        keepalive,
                    )
                    .await;
                    return;
                }
            },
        };
        let keepalive = Some(retain_delivery(Some(context.clone()), keepalive));
        let limit = context.execution.policy.tool_limits().render.text;
        #[invariant(::Message(message) => message.wire.is_some())]
        #[invariant(::Text { .. } => true)]
        #[invariant(::OutputLimit => true)]
        #[invariant(::Private { .. } => true)]
        enum PreparedFailure {
            Message(AssembledMessage),
            Text {
                wire: std::sync::Arc<PreparedDelivery>,
            },
            OutputLimit,
            Private {
                wire: PreparedDelivery,
            },
        }
        let admission = context.clone();
        let api = self.api.clone();
        let published_request = published;
        let is_link = matches!(error, ResultError::Link(_));
        let is_internal_failure = matches!(
            &error,
            ResultError::Operation {
                error: OperationError::Search { .. },
                ..
            }
        ) || matches!(&error, ResultError::Assemble { error, .. }
            if matches!(error.as_data(), data!(AssembleError::Bounds(_)))
                || matches!(error.as_data(), data!(AssembleError::Payload(_)))
                || matches!(error.as_data(), data!(AssembleError::AttachmentName(_))));
        let admitted_error = error;
        let attachment_limit = self.attachment_limit(attachment_limit);
        let prepared = context.run_final(move || {
            let Ok(mut rendered) = render_failure(format_args!("{admitted_error}"), &published_request.request, limit) else {
                return new!(PreparedFailure::OutputLimit);
            };
            if is_internal_failure {
                rendered.notice = None;
            }
            if !is_link {
                match assemble_admitted(
                    &rendered,
                    &published_request,
                    attachment_limit,
                    &api,
                    admission.clone(),
                    #[cfg(feature = "memory_probe")]
                    None,
                ) {
                    Ok(message) => return new!(PreparedFailure::Message(message)),
                    Err(error) if matches!(error.as_data(), data!(AssembleError::OutputLimit)) => {
                        return new!(PreparedFailure::OutputLimit);
                    }
                    Err(_) => {}
                }
            }
            let scope = jbotci_output::budget::TextScope::new(limit);
            let reason = scope.format(format_args!("{admitted_error}"));
            let detail = if is_internal_failure {
                "Nothing was published."
            } else {
                "jbotci publishes only a result its ⚙️ form can reopen, so nothing was published here. Run the command again with a smaller request."
            };
            let text = scope.format(format_args!("**Not run:** {}\n{}",
                markdown::escape_in_scope(&reason, &scope),
                markdown::subtext_in_scope(detail, &scope)));
            let Ok(text) = scope.finish(text) else {
                return new!(PreparedFailure::OutputLimit);
            };
            match text_only_payload(&text) {
                Ok(payload) if payload.check_text_size(limit).is_ok() => new!(PreparedFailure::Text {
                    wire: std::sync::Arc::new(api.prepare_message(&payload)),
                }),
                Ok(_) => new!(PreparedFailure::OutputLimit),
                Err(_) => match prepare_private_note(&api, "Nothing was published.", Some(&reason), limit) {
                    Ok(wire) => new!(PreparedFailure::Private { wire }),
                    Err(_) => new!(PreparedFailure::OutputLimit),
                },
            }
        }).await;
        match prepared.map(|prepared| prepared.into_data()) {
            Ok(data!(PreparedFailure::Message(message))) => {
                self.publish_first(
                    target,
                    message
                        .wire
                        .as_ref()
                        .expect("admitted message has prepared delivery"),
                    message.delivery_deadline(deadline),
                    Some(message.delivery_keepalive(keepalive)),
                )
                .await;
            }
            Ok(data!(PreparedFailure::Text { wire })) => {
                self.publish_first(target, &wire, deadline, keepalive).await;
            }
            Ok(data!(PreparedFailure::OutputLimit)) => {
                self.publish_refusal(target, ServerErrorCode::OutputLimit, deadline, keepalive)
                    .await;
            }
            Ok(data!(PreparedFailure::Private { wire })) => {
                self.deliver_private_note(target, wire, deadline, keepalive)
                    .await;
            }
            Err(error) => {
                self.publish_refusal(target, ServerErrorCode::from(&error), deadline, keepalive)
                    .await;
            }
        }
    }

    /// The ⚙️ button opens the form. This answer must be immediate, so the
    /// state is read from the message Discord sent with the interaction, and
    /// only a source that travelled as a file costs a request.
    #[requires(true)]
    #[ensures(true)]
    async fn handle_component(
        self: &Arc<Self>,
        component: ComponentInteraction,
    ) -> InteractionResponse {
        // Two controls sit on a result, and they are told apart by what they
        // are rather than by where they were: the gear opens the form, a page
        // button asks for a page. An identifier that says it is a page button
        // and then is not one belongs to neither, and is refused where it is
        // read rather than tried on the other reader.
        match PageControl::decode(&component.custom_id) {
            Ok(control) => return self.handle_page(component, control).await,
            Err(HeaderDecodeError::UnsupportedSchema { .. }) => {}
            Err(error) => {
                return ephemeral_about(
                    "That page button is not one this build wrote.",
                    &error.to_string(),
                );
            }
        }
        let ticket = match self.recent.admit(&component.id) {
            Admission::First(ticket) => ticket,
            Admission::Duplicate => {
                return InteractionResponse::ephemeral(
                    "That form is already opening; try the button again in a moment.",
                );
            }
            Admission::AtCapacity => {
                return InteractionResponse::ephemeral(
                    "jbotci is handling as much as it can right now; try the ⚙️ button again in a moment.",
                );
            }
        };
        let deadline = Instant::now() + self.config.form_budget;
        let keepalive: WorkKeepalive = Arc::new(ticket);
        let published = match self
            .published_state(&component.message, deadline, Some(keepalive.clone()))
            .await
        {
            Ok(published) => published,
            Err(error) => return ephemeral_about("The form did not open.", &error.to_string()),
        };
        // The link is part of the form. A published state whose link no
        // longer fits (this deployment's address changed since) still opens,
        // saying so rather than refusing to reopen at all.
        let link = match app_link(&published.request, &self.config.public_base_url) {
            Ok(link) => link,
            Err(error) => Some(format!("-# Open in app is unavailable: {error}")),
        };
        match build_modal(&published, link.as_deref()) {
            Ok(modal) => InteractionResponse::Modal(modal),
            Err(error) => ephemeral_about("jbotci could not open the form.", &error.to_string()),
        }
    }

    /// Whether `message` offers `custom_id` as something to press: a button
    /// with that identifier, in the message's components, which is not greyed
    /// out. A greyed button is drawn so the reader can see the direction
    /// exists, and Discord will not send a click for it; one that arrives
    /// anyway asks for what the message does not offer. Only buttons count,
    /// and only where components live: an identifier that appears elsewhere
    /// in the message — on a select, or in whatever else a message carries —
    /// is not a button of it.
    #[requires(true)]
    #[ensures(!custom_id.is_empty() || !ret)]
    fn message_offers(message: &Value, custom_id: &str) -> bool {
        /// Walk what holds components: a row or a container holds more of
        /// them, and a section holds one beside its text.
        #[requires(!custom_id.is_empty())]
        #[ensures(true)]
        fn walk(component: &Value, custom_id: &str) -> bool {
            if component.get("type").and_then(Value::as_u64) == Some(u64::from(TYPE_BUTTON))
                && component.get("custom_id").and_then(Value::as_str) == Some(custom_id)
            {
                return !component
                    .get("disabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            }
            let held = component
                .get("components")
                .and_then(Value::as_array)
                .map(|items| items.iter().any(|item| walk(item, custom_id)))
                .unwrap_or(false);
            held || component
                .get("accessory")
                .is_some_and(|accessory| walk(accessory, custom_id))
        }
        !custom_id.is_empty() && walk(message, custom_id)
    }

    /// A page button turns one page of the message it sits on.
    ///
    /// The button says only which page and which revision it was drawn for.
    /// Everything else, the settings, the source and who published it, is read
    /// from the message when the click arrives, so a control that was forged
    /// or kept from an older message can ask for a page and change nothing
    /// else. A button from a revision the message has moved past is refused.
    #[requires(true)]
    #[ensures(true)]
    async fn handle_page(
        self: &Arc<Self>,
        component: ComponentInteraction,
        control: PageControl,
    ) -> InteractionResponse {
        let ticket = match self.recent.admit(&component.id) {
            Admission::First(ticket) => ticket,
            // A second click of the same button is the same turn.
            Admission::Duplicate => return InteractionResponse::DeferredUpdateMessage,
            Admission::AtCapacity => {
                return InteractionResponse::ephemeral(
                    "jbotci is handling as much as it can right now; try the page again in a moment.",
                );
            }
        };
        let deadline = Instant::now() + self.config.form_budget;
        let ticket = Arc::new(ticket);
        let keepalive: WorkKeepalive = ticket.clone();
        let published = match self
            .published_state(&component.message, deadline, Some(keepalive))
            .await
        {
            Ok(published) => published,
            Err(error) => return ephemeral_about("That page did not open.", &error.to_string()),
        };
        // Only the reader who asked may change what everyone else sees, and
        // the message the click carries is what says who that is.
        if component.actor != published.initiator {
            return InteractionResponse::ephemeral(
                "Only the person who ran this command can turn its pages. Run your own /jbotci to page through your own results.",
            );
        }
        if published.revision != control.from_revision {
            return InteractionResponse::ephemeral(
                "This result changed after that page button was drawn. Use the buttons on the result as it stands now.",
            );
        }
        // What the message offers is what may be pressed. This is the
        // control itself, greyed or missing; the checks below are about the
        // page it asks for.
        if !Self::message_offers(&component.message, &component.custom_id) {
            return InteractionResponse::ephemeral(
                "That page button is not one this result offers. Use the buttons on the result as it stands now.",
            );
        }
        let current = published.request.page();
        if current == control.target {
            // Both of the message's buttons carry a page, and the one that
            // cannot go anywhere carries the page it is already on; a click
            // on it says nothing to do.
            return InteractionResponse::ephemeral("That is the page you are on.");
        }
        // The message offers one step in each direction, and that is all a
        // click may ask for. A well-formed identifier for some other page was
        // not drawn on this message, whatever else is true of it.
        if ![current.previous(), current.next()]
            .into_iter()
            .flatten()
            .any(|offered| offered == control.target)
        {
            return InteractionResponse::ephemeral(
                "That page button is not one of this result's. Use the buttons on the result as it stands now.",
            );
        }
        let Some(request) = published.request.clone().with_page(control.target) else {
            return InteractionResponse::ephemeral("This result does not have pages to turn.");
        };
        let Some(revision) = published.revision.next() else {
            return InteractionResponse::ephemeral(
                "This result has been changed as many times as jbotci records. Run the command again to start over.",
            );
        };
        let next = PublishedRequest {
            request,
            revision,
            initiator: published.initiator.clone(),
            build_tag: self.build_tag.clone(),
        };
        let service = Arc::clone(self);
        let failure_context = crate::failure::current()
            .with_operation(crate::failure::discord_operation(next.request.tool()));
        tokio::spawn(crate::failure::scope(failure_context, async move {
            service
                .apply_page(component, next, published.revision, ticket)
                .await;
        }));
        InteractionResponse::DeferredUpdateMessage
    }

    /// Compute the requested page and write it, under the message's lock and
    /// against the revision the button was drawn for. A page that cannot be
    /// produced changes nothing: the reader keeps the page they were on.
    #[requires(true)]
    #[ensures(true)]
    async fn apply_page(
        &self,
        component: ComponentInteraction,
        next: PublishedRequest,
        opened_from: Revision,
        ticket: Arc<DeliveryTicket>,
    ) {
        let deadline = Instant::now() + self.tools.execution.policy.deadline;
        let keepalive: WorkKeepalive = ticket.clone();
        let target = Target {
            application_id: component.application_id.clone(),
            token: component.token.clone(),
        };
        let Ok(guard) = self.locks.acquire(&component.message_id, deadline).await else {
            self.report_privately(
                &target,
                "jbotci is already changing this result; try the page again in a moment.",
                None,
                deadline,
                Some(keepalive),
            )
            .await;
            return;
        };
        // The lock belongs to the work that writes, as it does for a form.
        let keepalive: WorkKeepalive = Arc::new(Retained {
            _ticket: ticket,
            _guard: guard,
        });
        // The message as Discord holds it now is the authority on both the
        // revision and who may change it.
        match self
            .read_original(&target, deadline, Some(keepalive.clone()))
            .await
        {
            Ok(message) => match RequestHeader::of_message(&message) {
                Some(header) if header.revision != opened_from => {
                    self.report_privately(
                        &target,
                        "This result changed while that page was loading, so nothing was turned. Use the buttons as they stand now.",
                        None, deadline,
                        Some(keepalive.clone()),
                    )
                    .await;
                    return;
                }
                Some(header) if header.initiator != component.actor => {
                    self.report_privately(
                        &target,
                        "Only the person who ran this command can turn its pages, so nothing was changed.",
                        None, deadline,
                        Some(keepalive.clone()),
                    )
                    .await;
                    return;
                }
                // The message as it stands has to offer the control that was
                // pressed, and it has to be a step from the page it is
                // showing. The revision check above already implies both,
                // since turning a page raises the revision; these ask the
                // message itself rather than relying on that.
                Some(header)
                    if !Self::message_offers(&message, &component.custom_id)
                        || ![header.page.previous(), header.page.next()]
                            .into_iter()
                            .flatten()
                            .any(|offered| offered == next.request.page()) =>
                {
                    self.report_privately(
                        &target,
                        "That page button is not one of this result's, so nothing was turned.",
                        None,
                        deadline,
                        Some(keepalive.clone()),
                    )
                    .await;
                    return;
                }
                Some(_) => {}
                None => {
                    self.report_privately(
                        &target,
                        "jbotci could not find its own settings on that message, so no page was turned.",
                        None, deadline,
                        Some(keepalive.clone()),
                    )
                    .await;
                    return;
                }
            },
            Err(error) => {
                self.report_rest_error(
                    &target,
                    "jbotci could not read the result before turning the page.",
                    &error,
                    deadline,
                    Some(keepalive.clone()),
                )
                .await;
                return;
            }
        }
        let message = match self
            .run_for_edit(
                &next,
                deadline,
                Some(keepalive.clone()),
                component.attachment_limit,
                false,
            )
            .await
        {
            Ok(message) => message,
            Err(error) => {
                self.report_result_error(
                    &target,
                    "The page was not turned.",
                    error,
                    deadline,
                    Some(keepalive.clone()),
                )
                .await;
                return;
            }
        };
        self.write_and_confirm(
            &target,
            message
                .wire
                .as_ref()
                .expect("admitted message has prepared delivery"),
            message.delivery_deadline(deadline),
            Some(message.delivery_keepalive(Some(keepalive))),
        )
        .await;
    }

    /// A submitted form applies to the message it was opened from.
    #[requires(true)]
    #[ensures(true)]
    async fn handle_modal_submit(
        self: &Arc<Self>,
        submit: ModalSubmitInteraction,
    ) -> InteractionResponse {
        let ticket = match self.recent.admit(&submit.id) {
            Admission::First(ticket) => ticket,
            Admission::Duplicate => return InteractionResponse::DeferredUpdateMessage,
            Admission::AtCapacity => {
                return InteractionResponse::ephemeral(
                    "jbotci is handling as much as it can right now; try again in a moment.",
                );
            }
        };
        let header = match ModalHeader::decode(&submit.custom_id) {
            Ok(header) => header,
            Err(_) => {
                return InteractionResponse::ephemeral(
                    "That form came from an older version of jbotci. Open it again with the ⚙️ button.",
                );
            }
        };
        // Anyone may read a result and open its form, but only the reader who
        // asked for it may change what everyone else sees.
        if submit.actor != header.initiator {
            return InteractionResponse::ephemeral(
                "Only the person who ran this command can change it. Run your own /jbotci to work with these settings.",
            );
        }
        let deadline = Instant::now() + self.config.form_budget;
        let ticket = Arc::new(ticket);
        let keepalive: WorkKeepalive = ticket.clone();
        let published = match self
            .published_state(&submit.message, deadline, Some(keepalive.clone()))
            .await
        {
            Ok(published) => published,
            Err(error) => return ephemeral_about("Nothing was applied.", &error.to_string()),
        };
        if published.revision != header.revision {
            return InteractionResponse::ephemeral(
                "This result changed while the form was open. Open the ⚙️ form again to work from what it shows now.",
            );
        }
        // The form's identifier and the message both name who asked, and both
        // come back from Discord. They must agree with each other and with
        // whoever is submitting: the message is the published one, so it has
        // the last word.
        if submit.actor != published.initiator {
            return InteractionResponse::ephemeral(
                "Only the person who ran this command can change it. Run your own /jbotci to work with these settings.",
            );
        }
        let submission = match Submission::read(&submit.data) {
            Ok(submission) => submission,
            Err(error) => {
                return ephemeral_about("Nothing was applied.", &submission_error_text(&error));
            }
        };
        let request = match parse_submission(&published.request, &submission) {
            Ok(request) => request,
            Err(error) => {
                return ephemeral_about("Nothing was applied.", &submission_error_text(&error));
            }
        };
        if let Err(error) = app_link(&request, &self.config.public_base_url) {
            return ephemeral_about(
                "Not applied, and the result is unchanged.",
                &error.to_string(),
            );
        }
        let Some(revision) = published.revision.next() else {
            return InteractionResponse::ephemeral(
                "This result has been edited as many times as jbotci records. Run the command again to start over.",
            );
        };
        // The result being replaced was made by whatever build published it;
        // this one is made by the running build. When those differ the reader
        // is told, because the text and the image they are looking at are the
        // work of a different version of jbotci than the one they saw.
        let rebuilt_by_another_build = published.build_tag != self.build_tag;
        let next = PublishedRequest {
            request,
            revision,
            initiator: published.initiator.clone(),
            build_tag: self.build_tag.clone(),
        };
        let service = Arc::clone(self);
        let failure_context = crate::failure::current()
            .with_operation(crate::failure::discord_operation(next.request.tool()));
        tokio::spawn(crate::failure::scope(failure_context, async move {
            service
                .apply_submission(
                    submit,
                    next,
                    header.revision,
                    rebuilt_by_another_build,
                    ticket,
                )
                .await;
        }));
        InteractionResponse::DeferredUpdateMessage
    }

    /// Compute the edited result and write it, under the message's lock and
    /// against the revision the form was opened from. A submission that
    /// cannot run changes nothing: the reader is told privately, and the
    /// message keeps its result, its attachments and its revision.
    #[requires(true)]
    #[ensures(true)]
    async fn apply_submission(
        &self,
        submit: ModalSubmitInteraction,
        next: PublishedRequest,
        opened_from: Revision,
        rebuilt_by_another_build: bool,
        ticket: Arc<DeliveryTicket>,
    ) {
        let deadline = Instant::now() + self.tools.execution.policy.deadline;
        // Until the lock is held, the delivery ticket alone stands for this
        // work; reporting that the lock could not be taken needs nothing more.
        let keepalive: WorkKeepalive = ticket.clone();
        let target = Target {
            application_id: submit.application_id.clone(),
            token: submit.token.clone(),
        };
        let Ok(guard) = self.locks.acquire(&submit.message_id, deadline).await else {
            self.report_privately(
                &target,
                "jbotci is already changing this result; try again in a moment.",
                None,
                deadline,
                Some(keepalive.clone()),
            )
            .await;
            return;
        };
        // From here the lock belongs to the work rather than to whoever is
        // waiting for it. A write whose caller stopped waiting is still a
        // write: releasing the message then would let a second submission
        // read the old revision and publish, only for the first write to land
        // afterwards and overwrite it. Carried in the keepalive, the lock is
        // held for exactly as long as the work that writes.
        let keepalive: WorkKeepalive = Arc::new(Retained {
            _ticket: ticket,
            _guard: guard,
        });
        // The message is read again under the lock: an in-memory revision is
        // not a durable one, and another submission may have landed first.
        match self
            .read_original(&target, deadline, Some(keepalive.clone()))
            .await
        {
            Ok(message) => match RequestHeader::of_message(&message) {
                Some(header) if header.revision != opened_from => {
                    self.report_privately(
                        &target,
                        "This result changed while your form was open, so nothing was applied. Open the ⚙️ form again.",
                        None, deadline,
                        Some(keepalive.clone()),
                    )
                    .await;
                    return;
                }
                // Checked again here against the message as Discord holds
                // it now, which is the only authority on who published it.
                Some(header) if header.initiator != submit.actor => {
                    self.report_privately(
                        &target,
                        "Only the person who ran this command can change it, so nothing was applied.",
                        None, deadline,
                        Some(keepalive.clone()),
                    )
                    .await;
                    return;
                }
                Some(_) => {}
                None => {
                    self.report_privately(
                        &target,
                        "jbotci could not find its own settings on that message, so nothing was applied.",
                        None, deadline,
                        Some(keepalive.clone()),
                    )
                    .await;
                    return;
                }
            },
            Err(error) => {
                self.report_rest_error(
                    &target,
                    "jbotci could not read the result before changing it, so nothing was applied.",
                    &error,
                    deadline,
                    Some(keepalive.clone()),
                )
                .await;
                return;
            }
        }
        let message = match self
            .run_for_edit(
                &next,
                deadline,
                Some(keepalive.clone()),
                submit.attachment_limit,
                rebuilt_by_another_build,
            )
            .await
        {
            Ok(message) => message,
            Err(error) => {
                self.report_result_error(
                    &target,
                    "Nothing was changed.",
                    error,
                    deadline,
                    Some(keepalive.clone()),
                )
                .await;
                return;
            }
        };
        self.write_and_confirm(
            &target,
            message
                .wire
                .as_ref()
                .expect("admitted message has prepared delivery"),
            message.delivery_deadline(deadline),
            Some(message.delivery_keepalive(Some(keepalive))),
        )
        .await;
    }

    /// Run a request for publication: what cannot run yet is still a result,
    /// carrying its ⚙️ form so the reader can complete or correct it.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|message| message.wire.is_some()) || ret.is_err())]
    async fn run_for_publication(
        &self,
        published: &Arc<PublishedRequest>,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
        attachment_limit: Option<u64>,
    ) -> Result<AssembledMessage, ResultError> {
        // A result whose form could not carry its link is refused before
        // anything is published, so every published result of a tool with a
        // page has an exact one to reopen it with.
        app_link(&published.request, &self.config.public_base_url).map_err(ResultError::Link)?;
        let completed = match self
            .run_tool(published, deadline, keepalive, attachment_limit)
            .await
        {
            Ok(completed) => completed,
            Err(PreflightError::Invalid(error)) => {
                let context = self
                    .tools
                    .execution
                    .admit(Some(deadline))
                    .await
                    .map_err(|error| ResultError::Preflight(PreflightError::Admission(error)))?;
                CompletedOperation {
                    outcome: Err(OperationError::Invalid(error)),
                    context,
                }
            }
            Err(error) => return Err(ResultError::Preflight(error)),
        };
        #[cfg(feature = "memory_probe")]
        let observation = Arc::new(std::sync::Mutex::new(PreparationProbe::default()));
        self.prepare_result(
            completed,
            published,
            attachment_limit,
            false,
            true,
            #[cfg(feature = "memory_probe")]
            Arc::clone(&observation),
        )
        .await
        .map(|prepared| prepared.message)
    }

    /// Run a request for an edit. A request that cannot run replaces nothing:
    /// the message it would replace still holds the result the reader asked
    /// for, and losing that to a typo would be worse than not applying it.
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|message| message.wire.is_some()) || ret.is_err())]
    async fn run_for_edit(
        &self,
        published: &PublishedRequest,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
        attachment_limit: Option<u64>,
        rebuilt_by_another_build: bool,
    ) -> Result<AssembledMessage, ResultError> {
        let published = Arc::new(published.clone());
        app_link(&published.request, &self.config.public_base_url).map_err(ResultError::Link)?;
        let outcome = self
            .run_tool(&published, deadline, keepalive, attachment_limit)
            .await
            .map_err(ResultError::Preflight)?;
        #[cfg(feature = "memory_probe")]
        let observation = Arc::new(std::sync::Mutex::new(PreparationProbe::default()));
        self.prepare_result(
            outcome,
            &published,
            attachment_limit,
            rebuilt_by_another_build,
            false,
            #[cfg(feature = "memory_probe")]
            Arc::clone(&observation),
        )
        .await
        .map(|prepared| prepared.message)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|prepared| prepared.message.wire.is_some()) || ret.is_err())]
    async fn prepare_result(
        &self,
        completed: CompletedOperation,
        published: &Arc<PublishedRequest>,
        attachment_limit: Option<u64>,
        rebuilt: bool,
        editable_failure: bool,
        #[cfg(feature = "memory_probe")] observation: Arc<std::sync::Mutex<PreparationProbe>>,
    ) -> Result<PreparedResult, ResultError> {
        let context = completed.context;
        let admission = context.clone();
        let api = self.api.clone();
        let published = Arc::clone(published);
        let attachment_limit = self.attachment_limit(attachment_limit);
        let cancellation = context.token();
        context.run_final_result(move || {
            // Presentation is bounded by the render text limit. Read the flag
            // first so a deadline that already passed does not start it.
            if cancellation.is_cancelled() {
                return Err(ResultError::Operation {
                    error: OperationError::Work(crate::work::WorkError::TimedOut {
                        lane: crate::work::WorkLane::Compute,
                    }),
                    context: admission.clone(),
                });
            }
            let limits = admission.execution.policy.tool_limits();
            let operation_error = |error| ResultError::Operation { error, context: admission.clone() };
            let mut rendered = match completed.outcome {
                Ok(outcome) => render_with_limits(
                    &outcome,
                    &published.request,
                    limits.render,
                    &cancellation,
                ),
                Err(OperationError::Invalid(error)) if editable_failure => {
                    render_validation_error(&error, &published.request, limits.render.text)
                }
                Err(error) => return Err(operation_error(error)),
            }.map_err(|error| operation_error(OperationError::Work(error)))?;
            if rebuilt {
                let scope = jbotci_output::budget::TextScope::new(limits.render.text);
                let note = markdown::subtext_in_scope("Recomputed by a different version of jbotci than the one that produced the previous result.", &scope);
                let notice = match rendered.notice.take() {
                    Some(existing) => scope.format(format_args!("{existing}\n{note}")),
                    None => note,
                };
                rendered.notice = Some(scope.finish(notice).map_err(|_| operation_error(OperationError::Work(crate::work::WorkError::OutputLimit)))?);
            }
            let message = assemble_admitted(
                &rendered,
                &published,
                attachment_limit,
                &api,
                admission.clone(),
                #[cfg(feature = "memory_probe")]
                Some(Arc::clone(&observation)),
            )
            .map_err(|error| ResultError::Assemble {error, context: admission.clone()})?;
            message.payload.check_encoded_size(jbotci_output::budget::ByteLimit::new(admission.execution.policy.response_bytes).expect("validated policy"))
                .map_err(|_| operation_error(OperationError::Work(crate::work::WorkError::OutputLimit)))?;
            let tool_status = rendered.status.into_data().text;
            Ok(PreparedResult { tool_status, message })
        }).await.map_err(|error| ResultError::Operation { error: OperationError::Work(error), context })?
    }

    #[requires(true)]
    #[ensures(true)]
    async fn run_tool(
        &self,
        published: &PublishedRequest,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
        attachment_limit: Option<u64>,
    ) -> Result<CompletedOperation, PreflightError> {
        // `run_request` admits the request itself, so nothing is validated
        // twice and no part of it runs on this thread.
        let context = OperationContext {
            tools: &self.tools,
            deadline,
            keepalive,
            attachment_size_limit: Some(self.attachment_limit(attachment_limit) as u64),
        };
        run_request(published.request.clone(), context).await
    }

    /// What one attachment may weigh: the smaller of what this interaction
    /// allows and what this application will send.
    #[requires(true)]
    #[ensures(ret > 0)]
    fn attachment_limit(&self, interaction_limit: Option<u64>) -> usize {
        interaction_limit
            .and_then(|limit| usize::try_from(limit).ok())
            .filter(|limit| *limit > 0)
            .unwrap_or(DEFAULT_ATTACHMENT_LIMIT)
            .min(DEFAULT_ATTACHMENT_LIMIT)
            .max(1)
    }

    /// Write the message and make sure of the outcome. A write whose verdict
    /// never arrived may still have landed, so the message is read back and
    /// compared with what was meant to be there.
    #[requires(true)]
    #[ensures(true)]
    async fn write_and_confirm(
        &self,
        target: &Target,
        wire: &std::sync::Arc<PreparedDelivery>,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        match self
            .write_original(target, wire, deadline, keepalive.clone())
            .await
        {
            Ok(()) => {}
            Err(WriteError::Ambiguous { reason }) => {
                let landed = match self
                    .read_original(target, deadline, keepalive.clone())
                    .await
                {
                    Ok(current) => {
                        let expected = wire.fingerprint().to_vec();
                        message_fingerprint(&current) == expected
                    }
                    Err(RestError::Lane(error)) => {
                        self.report_code(
                            target,
                            crate::error::ServerErrorCode::from(&error),
                            deadline,
                            keepalive,
                        )
                        .await;
                        return;
                    }
                    Err(_) => false,
                };
                if !landed {
                    self.report_privately(
                        target,
                        "jbotci could not confirm the change; the result may be unchanged. Open the ⚙️ form again to check.",
                        Some(&reason), deadline,
                        keepalive,
                    )
                    .await;
                }
            }
            Err(WriteError::Lane(error)) => {
                self.report_code(
                    target,
                    crate::error::ServerErrorCode::from(&error),
                    deadline,
                    keepalive,
                )
                .await;
            }
            Err(WriteError::Failed { reason }) => {
                self.report_privately(
                    target,
                    "Nothing was changed.",
                    Some(&reason),
                    deadline,
                    keepalive,
                )
                .await;
            }
        }
    }

    /// The published request a message carries. Everything but a source that
    /// travelled as a file is read from the message itself.
    #[requires(true)]
    #[ensures(true)]
    async fn published_state(
        &self,
        message: &Value,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) -> Result<PublishedRequest, StateError> {
        let header = RequestHeader::of_message(message).ok_or(StateError::NoSettings)?;
        let block = match header.store {
            super::request::SourceStore::Inline => {
                input_block_of(message).ok_or(StateError::NoSettings)?
            }
            super::request::SourceStore::Attachment => {
                let url = attachment_url(message, INPUT_ATTACHMENT_FILENAME)
                    .ok_or(StateError::NoSettings)?;
                let api = self.api.clone();
                let bytes = self
                    .run_discord_request(deadline, keepalive, move |remaining| {
                        api.fetch_attachment(&url, SOURCE_ATTACHMENT_CAP, remaining)
                    })
                    .await
                    .map_err(|_| StateError::SourceUnavailable)?
                    .map_err(|_| StateError::SourceUnavailable)?;
                String::from_utf8(bytes).map_err(|_| StateError::SourceUnavailable)?
            }
        };
        let fields =
            decode_input_block(header.tool, header.presence, &block).map_err(StateError::Block)?;
        header.rebuild(fields).map_err(StateError::Rebuild)
    }

    /// The message this interaction belongs to, waiting for Discord to create
    /// it: an acknowledgement promises a message that appears a moment later,
    /// and asking for it too early is not an error.
    #[requires(true)]
    #[ensures(true)]
    async fn await_original(
        &self,
        target: &Target,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) -> Result<Value, RestError> {
        let creation_deadline = (Instant::now() + ORIGINAL_CREATION_BUDGET).min(deadline);
        loop {
            match self
                .read_original(target, deadline, keepalive.clone())
                .await
            {
                Err(RestError::NotCreatedYet) if Instant::now() < creation_deadline => {
                    tokio::time::sleep(ORIGINAL_RETRY_PAUSE).await;
                }
                other => return other,
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn read_original(
        &self,
        target: &Target,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) -> Result<Value, RestError> {
        let api = self.api.clone();
        let application_id = target.application_id.clone();
        let token = target.token.clone();
        match self
            .run_discord_request(deadline, keepalive, move |remaining| {
                // What is left is measured where the call is made, not where
                // it was queued: time spent waiting for a lane belongs to the
                // same deadline and must not be granted twice.
                api.get_original(&application_id, &token, remaining)
            })
            .await
        {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(TransportError::Rejected { status: 404, .. })) => Err(RestError::NotCreatedYet),
            Ok(Err(error)) => Err(RestError::Transport(error)),
            Err(error) => Err(RestError::Lane(error)),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn write_original(
        &self,
        target: &Target,
        wire: &std::sync::Arc<PreparedDelivery>,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) -> Result<(), WriteError> {
        let api = self.api.clone();
        let application_id = target.application_id.clone();
        let token = target.token.clone();
        let wire = Arc::clone(wire);
        match self
            .run_discord_request(deadline, keepalive, move |remaining| {
                api.edit_original_prepared(&application_id, &token, &wire, remaining)
            })
            .await
        {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(if error.may_have_applied() {
                WriteError::Ambiguous {
                    reason: error.to_string(),
                }
            } else {
                WriteError::Failed {
                    reason: error.to_string(),
                }
            }),
            // The lane gave up before the request was made, or while it was in
            // flight; either way the outcome is not known here.
            Err(error) => Err(WriteError::Lane(error)),
        }
    }

    #[requires(!summary.trim().is_empty())]
    #[ensures(true)]
    async fn report_rest_error(
        &self,
        target: &Target,
        summary: &str,
        error: &RestError,
        original: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        match error {
            RestError::Lane(error) => {
                self.report_code(
                    target,
                    crate::error::ServerErrorCode::from(error),
                    original,
                    keepalive,
                )
                .await;
            }
            _ => {
                self.report_privately(target, summary, Some(error), original, keepalive)
                    .await
            }
        }
    }

    #[requires(!summary.trim().is_empty())]
    #[ensures(true)]
    async fn report_result_error(
        &self,
        target: &Target,
        summary: &str,
        error: ResultError,
        operation_deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        record_result_error(&error);
        let operation_deadline = error.admission().map_or(operation_deadline, |context| {
            context.deadline.min(operation_deadline)
        });
        let keepalive = Some(retain_delivery(error.admission().cloned(), keepalive));
        let Some(code) = result_refusal_code(&error) else {
            if let Some(context) = error.admission().cloned() {
                self.report_admitted_error_privately(
                    target,
                    summary,
                    error,
                    context,
                    operation_deadline,
                    keepalive,
                )
                .await;
            } else {
                self.report_privately_until(
                    target,
                    summary,
                    Some(&error),
                    operation_deadline,
                    keepalive,
                )
                .await;
            }
            return;
        };
        self.report_code(target, code, operation_deadline, keepalive)
            .await;
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn text_limit(&self) -> jbotci_output::budget::ByteLimit {
        jbotci_output::budget::ByteLimit::new(self.tools.execution.policy.text_bytes)
            .expect("validated text limit")
    }

    #[requires(true)]
    #[ensures(true)]
    fn code_deadline(&self, code: crate::error::ServerErrorCode, original: Instant) -> Instant {
        if code.uses_refusal_grace() {
            original
                .checked_add(self.tools.execution.policy.error_delivery)
                .unwrap_or(original)
        } else {
            original
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn report_code(
        &self,
        target: &Target,
        code: crate::error::ServerErrorCode,
        original: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        crate::failure::record(code);
        let deadline = self.code_deadline(code, original);
        let api = self.api.clone();
        let target = target.clone();
        let _ = self
            .run_discord_request(deadline, keepalive, move |remaining| {
                api.create_refusal_followup(&target.application_id, &target.token, code, remaining)
            })
            .await;
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn publish_refusal(
        &self,
        target: &Target,
        code: crate::error::ServerErrorCode,
        original: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        crate::failure::record(code);
        let deadline = self.code_deadline(code, original);
        match self
            .read_original(target, deadline, keepalive.clone())
            .await
        {
            Ok(current) if RequestHeader::of_message(&current).is_some() => return,
            Ok(_) => {}
            Err(_) => {
                self.report_code(target, code, original, keepalive).await;
                return;
            }
        }
        let api = self.api.clone();
        let target_owned = target.clone();
        let _ = self
            .run_discord_request(deadline, keepalive, move |remaining| {
                api.edit_original_refusal(
                    &target_owned.application_id,
                    &target_owned.token,
                    code,
                    remaining,
                )
            })
            .await;
    }

    /// Tell the acting reader something only they need to know: a sentence
    /// jbotci wrote, and where there is one, the reason, which came from their
    /// own request. Ordinary reports use the original operation deadline.
    #[requires(!summary.trim().is_empty())]
    #[ensures(true)]
    async fn report_privately(
        &self,
        target: &Target,
        summary: &str,
        reason: Option<&(dyn std::fmt::Display + Sync)>,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        self.report_privately_until(target, summary, reason, deadline, keepalive)
            .await;
    }

    #[requires(!summary.trim().is_empty())]
    #[ensures(true)]
    async fn report_privately_until(
        &self,
        target: &Target,
        summary: &str,
        reason: Option<&(dyn std::fmt::Display + Sync)>,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        let limit = jbotci_output::budget::ByteLimit::new(self.tools.execution.policy.text_bytes)
            .expect("validated text limit");
        let reason = reason
            .map(|reason| {
                jbotci_output::budget::bounded_format(format_args!("{reason}"), limit)
                    .map_err(|_| jbotci_output::budget::OutputLimitError { limit })
            })
            .transpose();
        let note = reason
            .and_then(|reason| prepare_private_note(&self.api, summary, reason.as_deref(), limit));
        let wire = match note {
            Ok(wire) => wire,
            Err(_) => {
                self.report_code(
                    target,
                    crate::error::ServerErrorCode::OutputLimit,
                    deadline,
                    keepalive,
                )
                .await;
                return;
            }
        };
        self.deliver_private_note(target, wire, deadline, keepalive)
            .await;
    }

    #[requires(true)]
    #[ensures(true)]
    async fn report_admitted_error_privately(
        &self,
        target: &Target,
        summary: &str,
        error: ResultError,
        context: crate::execution::AdmittedWorkContext,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        let summary = summary.to_owned();
        let admitted_error = error;
        let limit = context.execution.policy.tool_limits().render.text;
        let api = self.api.clone();
        let note = context.run_final(move || {
            let reason =
                jbotci_output::budget::bounded_format(format_args!("{admitted_error}"), limit)
                    .map_err(|_| jbotci_output::budget::OutputLimitError { limit })?;
            prepare_private_note(&api, &summary, Some(&reason), limit)
        });
        let wire = match note.await {
            Ok(Ok(note)) => note,
            Ok(Err(_)) => {
                self.report_code(
                    target,
                    crate::error::ServerErrorCode::OutputLimit,
                    deadline,
                    keepalive,
                )
                .await;
                return;
            }
            Err(error) => {
                self.report_code(
                    target,
                    crate::error::ServerErrorCode::from(&error),
                    deadline,
                    keepalive,
                )
                .await;
                return;
            }
        };
        self.deliver_private_note(target, wire, deadline, keepalive)
            .await;
    }

    #[requires(true)]
    #[ensures(true)]
    async fn deliver_private_note(
        &self,
        target: &Target,
        wire: PreparedDelivery,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
    ) {
        let api = self.api.clone();
        let application_id = target.application_id.clone();
        let token = target.token.clone();
        let _ = self
            .run_discord_request(deadline, keepalive, move |remaining| {
                api.create_ephemeral_followup_prepared(&application_id, &token, &wire, remaining)
            })
            .await;
    }

    #[doc(hidden)]
    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    pub async fn measure_gentufa_publication_for_probe(
        text: String,
        dialect: Option<String>,
        include_diagram: bool,
        policy: crate::ServerPolicy,
    ) -> super::DiscordMemoryProbe {
        Self::measure_gentufa_preparation(text, dialect, include_diagram, policy, false).await
    }

    #[doc(hidden)]
    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    pub async fn measure_gentufa_preparation_for_probe(
        text: String,
        dialect: Option<String>,
        include_diagram: bool,
        policy: crate::ServerPolicy,
    ) -> super::DiscordMemoryProbe {
        Self::measure_gentufa_preparation(text, dialect, include_diagram, policy, true).await
    }

    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    async fn measure_gentufa_preparation(
        text: String,
        dialect: Option<String>,
        include_diagram: bool,
        policy: crate::ServerPolicy,
        operation_already_complete: bool,
    ) -> super::DiscordMemoryProbe {
        let execution = crate::execution::ServerExecution::new_with_probe(policy);
        let tools = ToolServices::with_execution(Arc::clone(&execution));
        let script = Arc::new(ProbeScript::default());
        let config = new!(DiscordConfig {
            public_key: "00".repeat(32),
            api_base: "http://127.0.0.1:9".to_owned(),
            public_base_url: "https://jbotci.app".to_owned(),
            form_budget: MODAL_BUDGET,
        });
        let api = DiscordApi::with_limit(
            "http://127.0.0.1:9",
            jbotci_output::budget::ByteLimit::new(execution.policy.response_bytes)
                .expect("validated response limit"),
        )
        .with_script(script.clone());
        let service = DiscordService::new(config, tools.clone()).with_data(data! { api: api });
        let target = Target {
            application_id: Snowflake::parse("1").unwrap(),
            token: InteractionToken::parse("probe-token").unwrap(),
        };
        let deadline = Instant::now() + execution.policy.deadline;
        let request = DiscordRequest::Gentufa(GentufaRequest {
            text: SourceText::new(&text).expect("probe text is within the source limit"),
            dialect: dialect.as_ref().map(|dialect| {
                SourceText::new(dialect).expect("fixture dialect is within the source limit")
            }),
            options: GentufaOptions {
                include_diagram,
                ..Default::default()
            },
        });
        let published = Arc::new(PublishedRequest {
            request: request.clone(),
            revision: Revision::INITIAL,
            initiator: Snowflake::parse("1").unwrap(),
            build_tag: BuildTag::current(),
        });
        let completed = if operation_already_complete {
            let warm = ToolServices::with_execution(crate::execution::ServerExecution::new(
                crate::ServerPolicy::default(),
            ));
            let completed = operations::run_request(
                request,
                operations::OperationContext {
                    tools: &warm,
                    deadline,
                    keepalive: None,
                    attachment_size_limit: Some(super::transport::MAX_REQUEST_BYTES as u64),
                },
            )
            .await;
            match completed {
                Ok(completed) => {
                    let outcome = completed.outcome;
                    drop(completed.context);
                    let context = execution.admit(Some(deadline)).await.unwrap();
                    Ok(CompletedOperation { outcome, context })
                }
                Err(error) => Err(error),
            }
        } else {
            operations::run_request(
                request,
                operations::OperationContext {
                    tools: &tools,
                    deadline,
                    keepalive: None,
                    attachment_size_limit: Some(super::transport::MAX_REQUEST_BYTES as u64),
                },
            )
            .await
        };
        let completed = match completed {
            Ok(completed) => completed,
            Err(error) => return super::finish_discord_probe(execution, error.to_string()).await,
        };
        let observation = Arc::new(std::sync::Mutex::new(PreparationProbe::default()));
        let result = service
            .prepare_result(
                completed,
                &published,
                Some(super::transport::MAX_REQUEST_BYTES as u64),
                false,
                true,
                Arc::clone(&observation),
            )
            .await;
        let tool_status = match result {
            Ok(prepared) => {
                let PreparedResult {
                    tool_status,
                    message,
                } = prepared;
                // The status text was charged to the admission that `message`
                // holds. The report keeps an uncharged copy, made here outside
                // every scope, and the charged text is freed before the
                // admission ends (#1335).
                let reported = tool_status.as_str().to_owned();
                drop(tool_status);
                service
                    .publish_first(
                        &target,
                        message
                            .wire
                            .as_ref()
                            .expect("admitted message has prepared delivery"),
                        message.delivery_deadline(deadline),
                        Some(message.delivery_keepalive(None)),
                    )
                    .await;
                reported
            }
            Err(error) => match result_error_code(&error) {
                Some(code) => {
                    service.publish_refusal(&target, code, deadline, None).await;
                    code.as_str().to_owned()
                }
                None => error.to_string(),
            },
        };
        let mut probe = super::finish_discord_probe(execution, tool_status).await;
        probe.requests = script.requests();
        let observation = observation.lock().unwrap();
        probe.before_encoding = observation.before_encoding;
        probe.after_encoding = observation.after_encoding;
        probe.clear_before_encoding = observation.clear_before_encoding;
        probe.crossed_during_encoding = observation.crossed_during_encoding;
        probe
    }

    #[doc(hidden)]
    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    pub async fn measure_private_note_for_probe(
        reason: String,
        policy: crate::ServerPolicy,
    ) -> super::DiscordMemoryProbe {
        let execution = crate::execution::ServerExecution::new_with_probe(policy);
        let script = Arc::new(ProbeScript::default());
        let tools = ToolServices::with_worker_and_execution(Arc::clone(&execution), || {
            |_job| panic!("the private-note probe dispatches no embedding job")
        });
        let config = new!(DiscordConfig {
            public_key: "00".repeat(32),
            api_base: "http://127.0.0.1:9".to_owned(),
            public_base_url: "https://jbotci.app".to_owned(),
            form_budget: MODAL_BUDGET,
        });
        let service = DiscordService::new(config, tools);
        let api = service.api.clone().with_script(script.clone());
        let service = service.with_data(data! { api: api });
        let context = service.tools.execution.admit(None).await.unwrap();
        let account = context.memory_account();
        let error = ResultError::Operation {
            error: OperationError::Internal {
                message: reason,
                cause: crate::failure::Cause::InternalFailure,
            },
            context: context.clone(),
        };
        let target = Target {
            application_id: Snowflake::parse("1").unwrap(),
            token: InteractionToken::parse("probe-token").unwrap(),
        };
        service
            .report_admitted_error_privately(
                &target,
                "Nothing was changed.",
                error,
                context.clone(),
                Instant::now() + Duration::from_secs(3600),
                None,
            )
            .await;
        drop(context);
        let tool_status = if account.memory_limit_exceeded() {
            "memory_limit_exceeded".to_owned()
        } else {
            "encoded".to_owned()
        };
        let mut probe = super::finish_discord_probe(execution, tool_status).await;
        probe.requests = script.requests();
        probe
    }

    /// Time in the queue counts against the budget for the send.
    /// If the budget expires after the job starts, skip the send.
    /// The fetch lane reports that case as `WorkError::TimedOut`.
    #[requires(true)]
    #[ensures(true)]
    async fn run_discord_request<T: Send + 'static>(
        &self,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
        request: impl FnOnce(Duration) -> Result<T, TransportError> + Send + 'static,
    ) -> Result<Result<T, TransportError>, WorkError> {
        let clock = crate::execution::TokioClock::capture();
        self.governor
            .run_fetch_keeping(deadline, keepalive, move |_| {
                let now = jbotci_interrupt::Clock::now(&clock);
                // The fetch lane has admitted this job, so no time left here
                // is the job's own timeout, as in `Lane::run`.
                let remaining = jbotci_interrupt::remaining_before(now, deadline.into_std())
                    .ok_or(WorkError::TimedOut {
                        lane: crate::work::WorkLane::Fetch,
                    })?;
                Ok(request(remaining))
            })
            .await?
    }
}

/// An immediate answer about something the reader's own request produced. The
/// reason is escaped, because Discord renders a message's content as Markdown
/// and a reason quoting the request would otherwise be reformatted by it. This
/// application answers an interaction with inline JSON and uploads no file
/// there, so where a reason can be long the flows put it in the result or in a
/// private note, both of which can carry one.
#[requires(!summary.trim().is_empty())]
#[ensures(true)]
fn ephemeral_about(summary: &str, reason: &str) -> InteractionResponse {
    InteractionResponse::ephemeral(&format!("{summary}\n{}", markdown::escape(reason)))
}

/// The file a private note carries when its reason does not fit in a message.
const PRIVATE_DETAIL_FILENAME: &str = "jbotci-detail.txt";

#[requires(!summary.trim().is_empty())]
#[ensures(true)]
pub(crate) fn prepare_private_note(
    api: &DiscordApi,
    summary: &str,
    reason: Option<&str>,
    text_limit: jbotci_output::budget::ByteLimit,
) -> Result<PreparedDelivery, jbotci_output::budget::OutputLimitError> {
    let (content, detail) = private_note(summary, reason, text_limit)?;
    Ok(api.prepare_followup(
        &content,
        detail
            .as_ref()
            .map(|bytes| (PRIVATE_DETAIL_FILENAME, bytes.as_slice())),
    ))
}

/// What a private note shows, and what it carries. The reason came from the
/// reader's own request, so it is escaped rather than rendered as Markdown;
/// when the note cannot hold all of it, the message shows the beginning and
/// the whole of it travels as a file. Fifty complaints are only useful all
/// together, and an ellipsis is not an answer.
#[requires(!summary.trim().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|note| super::request::utf16_len(&note.0) <= MAX_CONTENT_UNITS) || ret.is_err())]
fn private_note(
    summary: &str,
    reason: Option<&str>,
    limit: jbotci_output::budget::ByteLimit,
) -> Result<(String, Option<Vec<u8>>), jbotci_output::budget::OutputLimitError> {
    let scope = jbotci_output::budget::TextScope::new(limit);
    let Some(reason) = reason else {
        let summary = scope.finish(scope.copy(summary))?;
        return Ok((bound_content(&summary), None));
    };
    let escaped = markdown::escape_in_scope(reason, &scope);
    let whole = scope.format(format_args!("{summary}\n{escaped}"));
    if super::request::utf16_len(&whole) <= MAX_CONTENT_UNITS {
        return Ok((scope.finish(whole)?, None));
    }
    let attached = markdown::subtext_in_scope("The whole of it is attached.", &scope);
    let room = MAX_CONTENT_UNITS
        .saturating_sub(super::request::utf16_len(summary))
        .saturating_sub(super::request::utf16_len(&attached))
        .saturating_sub(2)
        .max(1);
    let (shown, _) = markdown::truncate_units_in_scope(&escaped, room, &scope);
    let content = scope.format(format_args!("{summary}\n{shown}\n{attached}"));
    let detail = scope.copy(reason).into_bytes();
    let content = scope.finish(content)?;
    if content
        .len()
        .checked_add(detail.len())
        .is_none_or(|bytes| bytes > limit.get())
    {
        return Err(jbotci_output::budget::OutputLimitError { limit });
    }
    Ok((content, Some(detail)))
}

/// What running work holds onto for as long as it actually runs, whoever is
/// still waiting for it: the delivery this interaction was admitted under,
/// and the message lock when the work is going to write. Both are released
/// when the last worker carrying this ends, not when a caller gives up.
#[invariant(true)]
#[derive(Debug)]
struct Retained {
    _ticket: Arc<DeliveryTicket>,
    _guard: MessageGuard,
}

/// A message that is only words: no state, no attachments, nothing to reopen.
/// This is what a request that cannot travel in a message leaves behind.
#[requires(!text.trim().is_empty())]
#[ensures(true)]
fn text_only_payload(text: &str) -> Result<MessagePayload, PayloadError> {
    let display =
        TextDisplay::new(None, text.to_owned()).map_err(|_| PayloadError::TextBudget {
            units: super::request::utf16_len(text),
        })?;
    MessagePayload::new(
        vec1::Vec1::new(MessageComponent::TextDisplay(display)),
        Vec::new(),
    )
}

#[cfg(feature = "memory_probe")]
#[invariant(true)]
#[derive(Debug, Default)]
pub(super) struct ProbeScript {
    requests: std::sync::Mutex<Vec<super::DiscordProbeRequest>>,
}

#[cfg(feature = "memory_probe")]
impl ProbeScript {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn requests(&self) -> Vec<super::DiscordProbeRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[cfg(feature = "memory_probe")]
#[bityzba::contract_trait]
impl super::transport::DiscordScript for ProbeScript {
    #[requires(!timeout.is_zero())]
    #[ensures(true)]
    fn send(
        &self,
        method: ureq::http::Method,
        timeout: Duration,
        bytes: &[u8],
    ) -> ureq::http::Response<ureq::Body> {
        self.requests
            .lock()
            .unwrap()
            .push(super::DiscordProbeRequest {
                method: method.to_string(),
                body: bytes.to_vec(),
            });
        ureq::http::Response::new(ureq::Body::builder().data(br#"{"id":"probe"}"#.to_vec()))
    }
}

/// The message one interaction may read and write.
#[invariant(true)]
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub(crate) application_id: Snowflake,
    pub(crate) token: InteractionToken,
}

/// What this application will send as one file, whatever an interaction
/// allows. Discord's own default per-file limit is ten mebibytes.
const DEFAULT_ATTACHMENT_LIMIT: usize = 10 * 1024 * 1024;

/// Errors after admission always retain the original compute lease.
#[invariant(::Link(_) => true)]
#[invariant(::Preflight(_) => true)]
#[invariant(::Operation { .. } => true)]
#[invariant(::Assemble { .. } => true)]
#[derive(Debug, Clone)]
enum ResultError {
    Link(AppLinkTooLarge),
    Preflight(PreflightError),
    Operation {
        error: OperationError,
        context: crate::execution::AdmittedWorkContext,
    },
    Assemble {
        error: AssembleError,
        context: crate::execution::AdmittedWorkContext,
    },
}

impl ResultError {
    #[requires(true)]
    #[ensures(true)]
    fn admission(&self) -> Option<&crate::execution::AdmittedWorkContext> {
        match self {
            Self::Operation { context, .. } | Self::Assemble { context, .. } => Some(context),
            Self::Link(_) | Self::Preflight(_) => None,
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn result_error_code(error: &ResultError) -> Option<crate::error::ServerErrorCode> {
    match error {
        ResultError::Operation {
            error: OperationError::Work(error),
            ..
        }
        | ResultError::Preflight(PreflightError::Admission(error)) => {
            Some(crate::error::ServerErrorCode::from(error))
        }
        ResultError::Assemble { error, .. }
            if matches!(error.as_data(), data!(AssembleError::OutputLimit)) =>
        {
            Some(crate::error::ServerErrorCode::OutputLimit)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn record_result_error(error: &ResultError) {
    if let ResultError::Assemble { error, .. } = error
        && (matches!(error.as_data(), data!(AssembleError::Bounds(_)))
            || matches!(error.as_data(), data!(AssembleError::Payload(_)))
            || matches!(error.as_data(), data!(AssembleError::AttachmentName(_))))
    {
        crate::failure::log(
            crate::failure::current(),
            crate::failure::Cause::EncodingFailed,
            None,
        );
        return;
    }
    if let ResultError::Operation {
        error: OperationError::Internal { cause, .. },
        ..
    } = error
    {
        crate::failure::log(crate::failure::current(), *cause, None);
        return;
    }
    if let ResultError::Operation {
        error: OperationError::Search { cause },
        ..
    } = error
    {
        crate::failure::log(crate::failure::current(), *cause, None);
        return;
    }
    if matches!(
        error,
        ResultError::Operation {
            error: OperationError::Diagram(super::diagram::DiagramError::Render { .. }),
            ..
        }
    ) {
        crate::failure::log(
            crate::failure::current(),
            crate::failure::Cause::PictureFailed,
            None,
        );
        return;
    }
    if result_error_code(error) == Some(crate::error::ServerErrorCode::Failed) {
        crate::failure::log(
            crate::failure::current(),
            crate::failure::Cause::WorkerLost,
            None,
        );
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|code| code.uses_refusal_grace()))]
fn result_refusal_code(error: &ResultError) -> Option<crate::error::ServerErrorCode> {
    result_error_code(error).filter(|code| code.uses_refusal_grace())
}

impl std::fmt::Display for ResultError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link(error) => write!(formatter, "{error}"),
            Self::Preflight(error) => write!(formatter, "{error}"),
            Self::Operation { error, .. } => write!(formatter, "{error}"),
            Self::Assemble { error, .. }
                if matches!(error.as_data(), data!(AssembleError::Bounds(_)))
                    || matches!(error.as_data(), data!(AssembleError::Payload(_)))
                    || matches!(error.as_data(), data!(AssembleError::AttachmentName(_))) =>
            {
                formatter.write_str(&crate::failure::message(
                    crate::error::ServerErrorCode::Failed,
                ))
            }
            Self::Assemble { error, .. } => write!(formatter, "{error}"),
        }
    }
}

/// Why a read of the published message did not produce one.
#[invariant(::NotCreatedYet => true)]
#[invariant(::Transport(_) => true)]
#[invariant(::Lane(_) => true)]
#[derive(Debug)]
enum RestError {
    /// Discord has not created the message its acknowledgement promised.
    NotCreatedYet,
    Transport(TransportError),
    Lane(crate::work::WorkError),
}

impl std::fmt::Display for RestError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotCreatedYet => formatter.write_str("the message was never created"),
            Self::Transport(error) => write!(formatter, "{error}"),
            Self::Lane(error) => write!(formatter, "{error}"),
        }
    }
}

/// Why a message's published state could not be read back.
#[invariant(::NoSettings => true)]
#[invariant(::SourceUnavailable => true)]
#[invariant(::Block(_) => true)]
#[invariant(::Rebuild(_) => true)]
#[derive(Debug)]
enum StateError {
    NoSettings,
    SourceUnavailable,
    Block(super::codec::InputBlockError),
    Rebuild(super::codec::RebuildError),
}

impl std::fmt::Display for StateError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSettings => formatter.write_str(
                "jbotci could not find its settings on that message. Run the command again.",
            ),
            Self::SourceUnavailable => formatter.write_str(
                "jbotci could not read the attached source of that result. Run the command again.",
            ),
            Self::Block(error) => write!(
                formatter,
                "jbotci could not read the source on that message ({error}). Run the command again."
            ),
            Self::Rebuild(error) => write!(
                formatter,
                "jbotci could not rebuild that request ({error}). Run the command again."
            ),
        }
    }
}

/// Whether a failed write may still have landed.
#[invariant(::Ambiguous { .. } => true)]
#[invariant(::Failed { .. } => true)]
#[invariant(::Lane(_) => true)]
#[derive(Debug)]
enum WriteError {
    Lane(crate::work::WorkError),
    Ambiguous { reason: String },
    Failed { reason: String },
}

impl std::fmt::Display for WriteError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lane(error) => write!(formatter, "{error}"),
            Self::Ambiguous { reason } => {
                write!(formatter, "{reason}, and it may or may not have applied")
            }
            Self::Failed { reason } => formatter.write_str(reason),
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn command_error_text(error: &CommandDecodeError) -> String {
    format!("That command could not be read: {error}")
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn submission_error_text(error: &SubmissionError) -> String {
    format!("Nothing was changed: {error}.")
}

/// The input block a published message carries, by its component id.
#[requires(true)]
#[ensures(true)]
fn input_block_of(message: &Value) -> Option<String> {
    #[requires(true)]
    #[ensures(true)]
    fn walk(value: &Value) -> Option<String> {
        match value {
            Value::Object(object) => {
                if object.get("id").and_then(Value::as_u64) == Some(u64::from(INPUT_COMPONENT_ID))
                    && let Some(content) = object.get("content").and_then(Value::as_str)
                {
                    return Some(content.to_owned());
                }
                object.values().find_map(walk)
            }
            Value::Array(items) => items.iter().find_map(walk),
            _ => None,
        }
    }
    walk(message.get("components")?)
}

/// The URL of the attachment named `filename`, as Discord currently signs it.
#[requires(!filename.is_empty())]
#[ensures(true)]
fn attachment_url(message: &Value, filename: &str) -> Option<String> {
    message
        .get("attachments")?
        .as_array()?
        .iter()
        .find(|attachment| attachment.get("filename").and_then(Value::as_str) == Some(filename))
        .and_then(|attachment| attachment.get("url").and_then(Value::as_str))
        .map(str::to_owned)
}

impl RequestHeader {
    /// The settings a published message carries, from its ⚙️ button.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn of_message(message: &Value) -> Option<Self> {
        #[requires(true)]
        #[ensures(true)]
        fn walk(value: &Value) -> Option<RequestHeader> {
            match value {
                Value::Object(object) => {
                    if let Some(custom_id) = object.get("custom_id").and_then(Value::as_str)
                        && let Ok(header) = RequestHeader::decode(custom_id)
                    {
                        return Some(header);
                    }
                    object.values().find_map(walk)
                }
                Value::Array(items) => items.iter().find_map(walk),
                _ => None,
            }
        }
        walk(message.get("components")?)
    }
}

// ---------------------------------------------------------------------------
// What Discord sent
// ---------------------------------------------------------------------------

/// One interaction, as far as jbotci is concerned.
#[invariant(::Ping => true)]
#[invariant(::Command(_) => true)]
#[invariant(::Component(_) => true)]
#[invariant(::ModalSubmit(_) => true)]
#[derive(Debug, Clone)]
enum Interaction {
    Ping,
    Command(CommandInteraction),
    Component(ComponentInteraction),
    ModalSubmit(ModalSubmitInteraction),
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct CommandInteraction {
    id: Snowflake,
    application_id: Snowflake,
    token: InteractionToken,
    actor: Snowflake,
    data: Value,
    /// What Discord will accept as one file for this interaction.
    attachment_limit: Option<u64>,
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct ComponentInteraction {
    id: Snowflake,
    application_id: Snowflake,
    token: InteractionToken,
    actor: Snowflake,
    /// Which control was pressed. The gear opens the form; a page button asks
    /// for a page.
    custom_id: String,
    message_id: Snowflake,
    message: Value,
    attachment_limit: Option<u64>,
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct ModalSubmitInteraction {
    id: Snowflake,
    application_id: Snowflake,
    token: InteractionToken,
    actor: Snowflake,
    custom_id: String,
    data: Value,
    message: Value,
    message_id: Snowflake,
    attachment_limit: Option<u64>,
}

impl Interaction {
    /// Read one interaction. Anything jbotci does not handle, or that is
    /// missing what it needs, is `None`: a guess here would act on the wrong
    /// message or the wrong reader.
    #[requires(true)]
    #[ensures(true)]
    fn read(value: &Value) -> Option<Self> {
        let kind = value.get("type").and_then(Value::as_u64)?;
        if kind == 1 {
            return Some(Self::Ping);
        }
        let id = snowflake(value.get("id"))?;
        let application_id = snowflake(value.get("application_id"))?;
        let token = InteractionToken::parse(value.get("token")?.as_str()?).ok()?;
        let actor = actor_of(value)?;
        let data = value.get("data").cloned().unwrap_or(Value::Null);
        let attachment_limit = value.get("attachment_size_limit").and_then(Value::as_u64);
        match kind {
            2 => Some(Self::Command(CommandInteraction {
                id,
                application_id,
                token,
                actor,
                data,
                attachment_limit,
            })),
            3 => {
                let message = value.get("message").cloned()?;
                Some(Self::Component(ComponentInteraction {
                    id,
                    application_id,
                    token,
                    actor,
                    custom_id: data.get("custom_id")?.as_str()?.to_owned(),
                    message_id: snowflake(message.get("id"))?,
                    message,
                    attachment_limit,
                }))
            }
            5 => {
                let message = value.get("message").cloned()?;
                Some(Self::ModalSubmit(ModalSubmitInteraction {
                    id,
                    application_id,
                    token,
                    actor,
                    custom_id: data.get("custom_id")?.as_str()?.to_owned(),
                    message_id: snowflake(message.get("id"))?,
                    message,
                    data,
                    attachment_limit,
                }))
            }
            _ => None,
        }
    }
}

/// The reader who acted: a guild interaction reports them under `member`, a
/// direct message under `user`.
#[requires(true)]
#[ensures(true)]
fn actor_of(value: &Value) -> Option<Snowflake> {
    value
        .get("member")
        .and_then(|member| member.get("user"))
        .and_then(|user| snowflake(user.get("id")))
        .or_else(|| value.get("user").and_then(|user| snowflake(user.get("id"))))
}

#[requires(true)]
#[ensures(true)]
fn snowflake(value: Option<&Value>) -> Option<Snowflake> {
    Snowflake::parse(value?.as_str()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;
    use std::sync::mpsc;
    use tokio::sync::oneshot;

    use axum::Router;
    use axum::extract::{Path, State};
    use axum::routing::get;
    use serde_json::json;

    use crate::discord::codec::SCHEMA_VERSION;
    use crate::discord::components::{Modal, ModalComponent, ModalControl};
    use crate::discord::operations::OperationError;
    use crate::discord::request::DiscordTool;
    use crate::discord::request::PageNumber;
    use crate::work::paused_blocking::{
        block_on_hang_guard, drain_blocking_thread, join_ready, paused_runtime, wait_for_worker,
    };
    use crate::work::{WorkError, WorkGovernor, WorkLane};

    /// The form budget of every test service. No test tests the real
    /// `MODAL_BUDGET`. The budget is also a real socket timeout, which a
    /// paused Tokio clock does not stop, so a long budget keeps a loaded
    /// runner from failing a form that fetches an attachment (#1312).
    const TEST_FORM_BUDGET: Duration = Duration::from_secs(60);

    const ACTOR: &str = "123456789012345678";
    const OTHER_ACTOR: &str = "222222222222222222";
    const APPLICATION: &str = "111111111111111111";
    const MESSAGE: &str = "999999999999999999";

    #[invariant(!timeout.is_zero())]
    #[derive(Debug, Clone)]
    struct DeadlineSend {
        method: ureq::http::Method,
        timeout: Duration,
        content: Option<String>,
    }

    #[invariant(true)]
    #[derive(Debug, Default)]
    struct DeadlineScript {
        sends: Mutex<Vec<DeadlineSend>>,
        sent: tokio::sync::Notify,
        patch: Mutex<Option<mpsc::Receiver<()>>>,
        followup: Mutex<Option<mpsc::Receiver<()>>>,
    }

    impl DeadlineScript {
        #[requires(true)]
        #[ensures(ret.iter().all(|send| send.method == *method))]
        fn sends(&self, method: &ureq::http::Method) -> Vec<DeadlineSend> {
            self.sends
                .lock()
                .unwrap()
                .iter()
                .filter(|send| send.method == *method)
                .cloned()
                .collect()
        }

        #[requires(true)]
        #[ensures(ret.method == method)]
        async fn first_send(&self, method: ureq::http::Method) -> DeadlineSend {
            loop {
                let sent = self.sent.notified();
                if let Some(send) = self.sends(&method).into_iter().next() {
                    return send;
                }
                sent.await;
            }
        }
    }

    #[bityzba::contract_trait]
    impl super::super::transport::DiscordScript for DeadlineScript {
        fn send(
            &self,
            method: ureq::http::Method,
            timeout: Duration,
            bytes: &[u8],
        ) -> ureq::http::Response<ureq::Body> {
            use ureq::http::Method;
            let (reply, gate, content) = match method {
                Method::GET => (
                    json!({ "id": MESSAGE, "components": [], "attachments": [] }),
                    None,
                    None,
                ),
                Method::PATCH => (
                    json!({ "id": MESSAGE }),
                    self.patch.lock().unwrap().take(),
                    None,
                ),
                Method::POST => {
                    let payload: Value = serde_json::from_slice(bytes).unwrap();
                    let content = payload["content"].as_str().unwrap().to_owned();
                    (
                        json!({ "id": "1" }),
                        self.followup.lock().unwrap().take(),
                        Some(content),
                    )
                }
                _ => panic!("unexpected method {method}"),
            };
            self.sends.lock().unwrap().push(new!(DeadlineSend {
                method,
                timeout,
                content
            }));
            self.sent.notify_one();
            if let Some(gate) = gate {
                let _ = gate.recv();
            }
            ureq::http::Response::new(ureq::Body::builder().data(reply.to_string().into_bytes()))
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn deadline_service(
        policy: crate::ServerPolicy,
        script: Arc<DeadlineScript>,
    ) -> Arc<DiscordService> {
        let config = new!(DiscordConfig {
            public_key: "00".repeat(32),
            api_base: "http://127.0.0.1:1".to_owned(),
            public_base_url: "https://jbotci.app".to_owned(),
            form_budget: TEST_FORM_BUDGET,
        });
        let tools = ToolServices::with_worker_and_execution(
            crate::execution::ServerExecution::new(policy),
            || |_job| panic!("Discord delivery tests do not dispatch embedding jobs"),
        );
        let service = DiscordService::new(config, tools);
        let api = service.api.clone().with_script(script);
        Arc::new(service.with_data(data! { api: api }))
    }

    /// What the fake Discord does with the next write.
    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Reply {
        /// The call is answered as usual.
        Ok,
        /// The message has not been created yet.
        NotCreated,
        /// The write fails outright, and nothing changes.
        Failed,
        /// The write lands, and then the answer is lost.
        AppliedThenLost,
        /// The write is lost, and nothing changes.
        LostAndNotApplied,
        /// Publish the page, then wait for the test to release its response.
        AppliedThenHeld,
    }

    #[invariant(true)]
    #[derive(Debug, Default)]
    struct FakeState {
        original: Mutex<Option<Value>>,
        reads: Mutex<VecDeque<Reply>>,
        writes: Mutex<VecDeque<Reply>>,
        recorded: Mutex<Vec<(String, Value)>>,
        wire_sizes: Mutex<Vec<(usize, usize)>>,
        base_url: Mutex<String>,
        uploads: Mutex<HashMap<String, String>>,
        replacement: Mutex<Option<Value>>,
        held_reply: Mutex<Option<Arc<tokio::sync::Notify>>>,
        patch_applied: tokio::sync::Notify,
    }

    /// A route that panics inside the handler.
    /// The catch-panic layer stores that panic.
    #[allow(unreachable_code)]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_stub_panic() {
        panic!("discord handler sentinel");
    }

    /// A Discord that answers on localhost and remembers what it was asked.
    #[invariant(true)]
    #[derive(Debug)]
    struct FakeDiscord {
        base_url: String,
        state: Arc<FakeState>,
        server: Option<tokio::task::JoinHandle<()>>,
        failures: crate::stub_failure::StubFailures,
    }

    impl Drop for FakeDiscord {
        #[requires(true)]
        #[ensures(true)]
        fn drop(&mut self) {
            // Drop does not enter the runtime.
            // A current-thread runtime and a multi-thread runtime abort the task and report the same slot.
            if let Some(server) = self.server.take() {
                server.abort();
            }
            self.failures.report();
        }
    }

    const DISCORD_STUB_LABEL: &str = "the discord stub server";

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_server_cancellation_is_normal() {
        let task = tokio::spawn(std::future::pending::<()>());
        crate::stub_failure::shutdown_stub_server(task, DISCORD_STUB_LABEL).await;
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_shutdown_stops_the_stub() {
        let mut discord = FakeDiscord::start().await;
        discord.shutdown().await;
        assert!(discord.server.is_none());
    }

    #[tokio::test]
    #[should_panic(expected = "discord stub sentinel")]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_shutdown_reports_a_server_panic() {
        let task = tokio::spawn(async { panic!("discord stub sentinel") });
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        crate::stub_failure::shutdown_stub_server(task, DISCORD_STUB_LABEL).await;
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_drop_on_a_current_thread_runtime_does_not_panic() {
        let discord = FakeDiscord::start().await;
        drop(discord);
    }

    #[tokio::test(flavor = "current_thread")]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_drop_reports_a_handler_panic_on_a_current_thread_runtime() {
        let discord = FakeDiscord::start().await;
        let address = discord
            .base_url
            .trim_start_matches("http://")
            .split('/')
            .next()
            .expect("host:port")
            .to_owned();
        let mut stream = tokio::net::TcpStream::connect(address)
            .await
            .expect("the peer connects");
        let deadline = Instant::now() + Duration::from_secs(60);
        crate::delivery::tests::write_keeping_offset(
            &mut stream,
            b"GET /panic HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            deadline,
        )
        .await
        .expect("the peer writes");
        let mut bytes = Vec::new();
        crate::delivery::tests::read_status_line_keeping_bytes(&mut stream, &mut bytes, deadline)
            .await
            .expect("the stub answers");
        let response = String::from_utf8_lossy(&bytes);
        let status_line = response.split("\r\n").next().expect("a status line");
        assert!(status_line.starts_with("HTTP/1.1 500"), "{response}");
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(discord)));
        let message = caught.expect_err("the handler panic reaches drop");
        let reported =
            jbotci_interrupt::panic_message(message.as_ref(), "the discord stub server panicked");
        assert!(reported.contains("discord handler sentinel"), "{reported}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn discord_drop_during_unwind_does_not_abort() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            runtime.block_on(async {
                let _discord = FakeDiscord::start().await;
                panic!("discord drop unwind sentinel");
            });
        }));
        let message = result.expect_err("the sentinel panic is caught");
        let text =
            jbotci_interrupt::panic_message(message.as_ref(), "the discord stub server panicked");
        assert!(text.contains("discord drop unwind sentinel"), "{text}");
    }

    #[tokio::test]
    #[should_panic(expected = "discord stub sentinel")]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_server_panic_is_a_failure() {
        let task = tokio::spawn(async { panic!("discord stub sentinel") });
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        crate::stub_failure::await_stub_server(task, DISCORD_STUB_LABEL).await;
    }

    #[tokio::test(flavor = "current_thread")]
    #[should_panic(expected = "discord stub sentinel")]
    #[requires(true)]
    #[ensures(true)]
    async fn discord_server_teardown_awaits_a_running_task() {
        let task = tokio::spawn(async {
            tokio::task::yield_now().await;
            panic!("discord stub sentinel");
        });
        tokio::task::yield_now().await;
        assert!(!task.is_finished(), "the server task is still running");
        crate::stub_failure::await_stub_server(task, DISCORD_STUB_LABEL).await;
    }

    impl FakeDiscord {
        /// Stop the stub server.
        /// A handler failure is reported here.
        /// Drop reports the same failure when a test does not call this method.
        #[requires(true)]
        #[ensures(self.server.is_none())]
        async fn shutdown(&mut self) {
            if let Some(server) = self.server.take() {
                crate::stub_failure::shutdown_stub_server(server, DISCORD_STUB_LABEL).await;
            }
            self.failures.report();
        }

        #[requires(true)]
        #[ensures(true)]
        async fn start() -> Self {
            static NEXT_STUB_ID: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(1);
            let stub_id = NEXT_STUB_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let prefix = format!("/stub-{stub_id}");
            let state = Arc::new(FakeState::default());
            let failures = crate::stub_failure::StubFailures::new();
            let router = Router::new()
                .route(
                    &format!("{prefix}/webhooks/{{application}}/{{token}}/messages/@original"),
                    get(read_original).patch(write_original),
                )
                .route(
                    &format!("{prefix}/webhooks/{{application}}/{{token}}"),
                    axum::routing::post(followup),
                )
                .route("/panic", get(discord_stub_panic))
                .route(&format!("{prefix}/uploads/{{filename}}"), get(read_upload))
                .with_state(Arc::clone(&state))
                .layer(tower_http::catch_panic::CatchPanicLayer::custom(
                    failures.on_panic(),
                ));
            let listener = xtask_common::stub_io::bind_loopback(std::net::TcpListener::bind)
                .expect("bind the Discord stub to a free loopback port");
            // Tokio needs a nonblocking socket.
            listener
                .set_nonblocking(true)
                .expect("the Discord stub socket accepts nonblocking mode");
            let listener = tokio::net::TcpListener::from_std(listener)
                .expect("Tokio accepts the Discord stub listener");
            let address = listener.local_addr().expect("an address");
            *state.base_url.lock().expect("state") = format!("http://{address}{prefix}");
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, router).await;
            });
            Self {
                base_url: format!("http://{address}{prefix}"),
                state,
                server: Some(server),
                failures,
            }
        }

        #[requires(true)]
        #[ensures(true)]
        fn publish(&self, message: Value) {
            *self.state.original.lock().expect("state") = Some(message);
        }

        #[requires(true)]
        #[ensures(true)]
        fn original(&self) -> Option<Value> {
            self.state.original.lock().expect("state").clone()
        }

        #[requires(true)]
        #[ensures(true)]
        fn plan_reads(&self, replies: &[Reply]) {
            *self.state.reads.lock().expect("state") = replies.iter().copied().collect();
        }

        #[requires(true)]
        #[ensures(true)]
        fn plan_writes(&self, replies: &[Reply]) {
            *self.state.writes.lock().expect("state") = replies.iter().copied().collect();
        }

        /// Every request, as (method and path, body).
        #[requires(true)]
        #[ensures(true)]
        fn requests(&self) -> Vec<(String, Value)> {
            self.state.recorded.lock().expect("state").clone()
        }

        #[requires(true)]
        #[ensures(true)]
        fn wire_sizes(&self) -> Vec<(usize, usize)> {
            self.state.wire_sizes.lock().expect("state").clone()
        }

        #[requires(!method.is_empty())]
        #[ensures(true)]
        fn count(&self, method: &str) -> usize {
            self.requests()
                .iter()
                .filter(|(what, _)| what.starts_with(method))
                .count()
        }

        /// The complete text a private note carried as a file, in order.
        #[requires(true)]
        #[ensures(true)]
        fn private_details(&self) -> Vec<String> {
            self.requests()
                .iter()
                .filter(|(what, _)| what.starts_with("POST"))
                .filter_map(|(_, body)| {
                    body.get("jbotci_detail")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        }

        /// The private messages the acting reader was sent.
        #[requires(true)]
        #[ensures(true)]
        fn private_messages(&self) -> Vec<String> {
            self.requests()
                .iter()
                .filter(|(what, _)| what.starts_with("POST"))
                .filter_map(|(_, body)| {
                    body.get("content")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn read_upload(
        State(state): State<Arc<FakeState>>,
        Path(filename): Path<String>,
    ) -> String {
        let text = state
            .uploads
            .lock()
            .expect("state")
            .get(&filename)
            .cloned()
            .unwrap_or_default();
        text
    }

    #[requires(true)]
    #[ensures(true)]
    async fn read_original(
        State(state): State<Arc<FakeState>>,
        Path((_application, _token)): Path<(String, String)>,
    ) -> axum::response::Response {
        state
            .recorded
            .lock()
            .expect("state")
            .push(("GET @original".to_owned(), Value::Null));
        match state.reads.lock().expect("state").pop_front() {
            Some(Reply::NotCreated) => {
                return (axum::http::StatusCode::NOT_FOUND, "unknown message").into_response();
            }
            Some(Reply::Failed)
            | Some(Reply::LostAndNotApplied)
            | Some(Reply::AppliedThenLost)
            | Some(Reply::AppliedThenHeld) => {
                return (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "lost").into_response();
            }
            Some(Reply::Ok) | None => {}
        }
        match state.original.lock().expect("state").clone() {
            Some(message) => axum::Json(message).into_response(),
            None => (axum::http::StatusCode::NOT_FOUND, "unknown message").into_response(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn write_original(
        State(state): State<Arc<FakeState>>,
        Path((_application, _token)): Path<(String, String)>,
        headers: axum::http::HeaderMap,
        body: axum::body::Bytes,
    ) -> axum::response::Response {
        let mut payload = payload_json(&headers, &body);
        state
            .wire_sizes
            .lock()
            .expect("state")
            .push((payload_json_size(&headers, &body), body.len()));
        if let Some(uploaded) = uploaded_part(&headers, &body, "files[0]") {
            payload["jbotci_result"] = json!(uploaded);
        }
        for (index, attachment) in payload["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let name = format!("files[{index}]");
            if let Some(filename) = attachment["filename"].as_str()
                && let Some(uploaded) = uploaded_part(&headers, &body, &name)
            {
                state
                    .uploads
                    .lock()
                    .expect("state")
                    .insert(filename.to_owned(), uploaded);
            }
        }
        state
            .recorded
            .lock()
            .expect("state")
            .push(("PATCH @original".to_owned(), payload.clone()));
        let planned = state.writes.lock().expect("state").pop_front();
        let base_url = state.base_url.lock().expect("state").clone();
        let message = discord_message(&payload, &base_url);
        match planned {
            Some(Reply::Failed) => {
                (axum::http::StatusCode::BAD_REQUEST, "rejected").into_response()
            }
            Some(Reply::LostAndNotApplied) => {
                if let Some(replacement) = state.replacement.lock().expect("state").take() {
                    *state.original.lock().expect("state") = Some(replacement);
                }
                (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "lost").into_response()
            }
            Some(Reply::AppliedThenHeld) => {
                *state.original.lock().expect("state") = Some(message.clone());
                let release = state
                    .held_reply
                    .lock()
                    .expect("state")
                    .take()
                    .expect("a held reply");
                state.patch_applied.notify_one();
                release.notified().await;
                axum::Json(message).into_response()
            }
            Some(Reply::AppliedThenLost) => {
                *state.original.lock().expect("state") = Some(message);
                (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "lost").into_response()
            }
            _ => {
                *state.original.lock().expect("state") = Some(message.clone());
                axum::Json(message).into_response()
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    async fn followup(
        State(state): State<Arc<FakeState>>,
        Path((_application, _token)): Path<(String, String)>,
        headers: axum::http::HeaderMap,
        body: axum::body::Bytes,
    ) -> axum::response::Response {
        let mut payload = payload_json(&headers, &body);
        state
            .wire_sizes
            .lock()
            .expect("state")
            .push((payload_json_size(&headers, &body), body.len()));
        // Discord refuses a message whose content is longer than this; the
        // fake refuses it too, so a test cannot pass on a note that would not
        // have been delivered.
        let content = payload["content"].as_str().unwrap_or_default();
        assert!(
            crate::discord::request::utf16_len(content) <= 2000,
            "a private note of {} units would be refused by Discord",
            crate::discord::request::utf16_len(content)
        );
        if let Some(detail) = uploaded_part(&headers, &body, "files[0]") {
            payload["jbotci_detail"] = json!(detail);
        }
        state
            .recorded
            .lock()
            .expect("state")
            .push(("POST followup".to_owned(), payload));
        axum::Json(json!({ "id": "1" })).into_response()
    }

    /// The bytes of one uploaded multipart part, as text.
    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn uploaded_part(
        headers: &axum::http::HeaderMap,
        body: &axum::body::Bytes,
        name: &str,
    ) -> Option<String> {
        let content_type = headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !content_type.starts_with("multipart/") {
            return None;
        }
        let text = String::from_utf8_lossy(body);
        let marker = format!("name=\"{name}\"");
        let start = text.find(&marker)?;
        let after_headers = start + text[start..].find("\r\n\r\n")? + 4;
        let end = text[after_headers..]
            .find("\r\n--")
            .map(|offset| after_headers + offset)
            .unwrap_or(text.len());
        Some(text[after_headers..end].to_owned())
    }

    /// The message Discord would hold after a write: the components as sent,
    /// and the attachments named and addressed as Discord addresses them.
    #[requires(true)]
    #[ensures(true)]
    fn discord_message(payload: &Value, base_url: &str) -> Value {
        let attachments = payload
            .get("attachments")
            .and_then(Value::as_array)
            .map(|attachments| {
                attachments
                    .iter()
                    .enumerate()
                    .map(|(index, attachment)| {
                        let filename = attachment
                            .get("filename")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        json!({
                            "id": index.to_string(),
                            "filename": filename,
                            "url": format!("{base_url}/uploads/{filename}"),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        json!({
            "id": MESSAGE,
            "components": payload.get("components").cloned().unwrap_or(Value::Null),
            "attachments": attachments,
        })
    }

    /// The JSON of a write, whether it came alone or beside uploaded files.
    #[requires(true)]
    #[ensures(true)]
    fn payload_json(headers: &axum::http::HeaderMap, body: &axum::body::Bytes) -> Value {
        let content_type = headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !content_type.starts_with("multipart/") {
            return serde_json::from_slice(body).unwrap_or(Value::Null);
        }
        // Find the payload_json part and read to the next boundary.
        let text = String::from_utf8_lossy(body);
        let marker = "name=\"payload_json\"";
        let Some(start) = text.find(marker) else {
            return Value::Null;
        };
        let after_headers = text[start..]
            .find("\r\n\r\n")
            .map(|offset| start + offset + 4)
            .unwrap_or(start);
        let end = text[after_headers..]
            .find("\r\n--")
            .map(|offset| after_headers + offset)
            .unwrap_or(text.len());
        serde_json::from_str(&text[after_headers..end]).unwrap_or(Value::Null)
    }

    #[requires(true)]
    #[ensures(ret > 0)]
    fn payload_json_size(headers: &axum::http::HeaderMap, body: &axum::body::Bytes) -> usize {
        let content_type = headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !content_type.starts_with("multipart/") {
            return body.len();
        }
        let text = String::from_utf8_lossy(body);
        let marker = "name=\"payload_json\"";
        let start = text.find(marker).expect("payload JSON part");
        let after_headers = start + text[start..].find("\r\n\r\n").expect("part headers") + 4;
        let end = text[after_headers..]
            .find("\r\n--")
            .map(|offset| after_headers + offset)
            .unwrap_or(text.len());
        end - after_headers
    }

    #[requires(true)]
    #[ensures(true)]
    fn new_service(discord: &FakeDiscord) -> Arc<DiscordService> {
        let config = new!(DiscordConfig {
            public_key: "00".repeat(32),
            api_base: discord.base_url.clone(),
            public_base_url: "https://jbotci.app".to_owned(),
            form_budget: TEST_FORM_BUDGET,
        });
        Arc::new(DiscordService::new(config, ToolServices::new()))
    }

    #[requires(true)]
    #[ensures(true)]
    fn service_with_policy(
        discord: &FakeDiscord,
        policy: crate::ServerPolicy,
    ) -> Arc<DiscordService> {
        let config = new!(DiscordConfig {
            public_key: "00".repeat(32),
            api_base: discord.base_url.clone(),
            public_base_url: "https://jbotci.app".to_owned(),
            form_budget: TEST_FORM_BUDGET,
        });
        let tools = ToolServices::with_worker_and_execution(
            crate::execution::ServerExecution::new(policy),
            || |_job| panic!("Discord delivery tests do not dispatch embedding jobs"),
        );
        Arc::new(DiscordService::new(config, tools))
    }
    #[requires(true)]
    #[ensures(true)]
    fn failure_target() -> Target {
        Target {
            application_id: Snowflake::parse(APPLICATION).unwrap(),
            token: InteractionToken::parse("test-token").unwrap(),
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn failure_request() -> PublishedRequest {
        PublishedRequest {
            request: decode_command(
                &command("100001", "vlasei", vec![option("text", "mi")])["data"],
            )
            .unwrap(),
            revision: Revision::INITIAL,
            initiator: Snowflake::parse(ACTOR).unwrap(),
            build_tag: BuildTag::current(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn malformed_jvozba_request() -> PublishedRequest {
        PublishedRequest {
            request: decode_command(
                &command("100002", "jvozba", vec![option("parts", "-blo")])["data"],
            )
            .unwrap(),
            ..failure_request()
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn preflight_overload_uses_reserved_delivery_without_compute_admission() {
        let discord = FakeDiscord::start().await;
        let service = service_with_policy(&discord, crate::ServerPolicy::default());
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let held = service.tools.execution.admit(None).await.unwrap();
        let error = ResultError::Preflight(PreflightError::Admission(WorkError::Overloaded {
            lane: WorkLane::Compute,
        }));
        let started = Instant::now();
        wait_for_worker(
            "the failure publication",
            service.publish_failure(
                &failure_target(),
                Arc::new(malformed_jvozba_request()),
                error,
                Instant::now() + Duration::from_secs(3600),
                None,
                None,
            ),
        )
        .await;
        assert_eq!(
            Instant::now(),
            started,
            "an overload refusal must not wait on compute or any timer"
        );
        let text = discord.original().unwrap().to_string();
        assert!(
            text.contains(crate::error::ServerErrorCode::Busy.message()),
            "{text}"
        );
        assert!(
            !text.contains("custom_id"),
            "the reserved refusal has no editable controls"
        );
        assert_eq!(
            service.tools.execution.governor.snapshot().compute_active,
            1
        );
        drop(held);
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn editable_worker_failure_retains_admission() {
        let discord = FakeDiscord::start().await;
        let service = service_with_policy(&discord, crate::ServerPolicy::default());
        let published = malformed_jvozba_request();
        let deadline = Instant::now() + Duration::from_secs(5);
        let message = service
            .run_for_publication(&Arc::new(published), deadline, None, None)
            .await
            .unwrap();
        assert!(
            message.admission.is_some(),
            "an editable worker failure must retain its compute lease"
        );
        assert_eq!(message.delivery_deadline(deadline), deadline);
        assert!(message.payload.to_json().to_string().contains("Not run"));
        assert_eq!(
            service.tools.execution.governor.snapshot().compute_active,
            1
        );
        drop(message);
        assert_eq!(
            service.tools.execution.governor.snapshot().compute_active,
            0
        );
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn failure_patch_keeps_compute_admission_across_adapters() {
        use crate::AppState;
        use ureq::http::Method;
        use xtask_common::stub_io::PausedClockHold;

        let hold = PausedClockHold::acquire().await;
        for ordinary in [false, true] {
            let policy = crate::ServerPolicy::default();
            let work = policy
                .work
                .with_data(data! {compute_workers: 1, compute_queue: 0});
            let policy = policy.with_data(data! {
                work: work,
                deadline: Duration::from_secs(2),
                error_delivery: Duration::from_secs(1),
            });
            let budget = policy.deadline;
            let (release_patch, patch) = mpsc::channel();
            let script = Arc::new(DeadlineScript {
                patch: Mutex::new(Some(patch)),
                ..DeadlineScript::default()
            });
            let service = deadline_service(policy, Arc::clone(&script));
            let published = malformed_jvozba_request();
            let delivery = if ordinary {
                let context = service.tools.execution.admit(None).await.unwrap();
                let deadline = context.deadline;
                #[cfg(feature = "memory_probe")]
                let observation = Arc::new(std::sync::Mutex::new(PreparationProbe::default()));
                let error = service
                    .prepare_result(
                        CompletedOperation {
                            context,
                            outcome: Err(OperationError::Internal {
                                message: "operation failed".to_owned(),
                                cause: crate::failure::Cause::InternalFailure,
                            }),
                        },
                        &Arc::new(published.clone()),
                        None,
                        false,
                        true,
                        #[cfg(feature = "memory_probe")]
                        Arc::clone(&observation),
                    )
                    .await
                    .unwrap_err();
                assert!(error.admission().is_some());
                let service = service.clone();
                Some(tokio::spawn(async move {
                    service
                        .publish_failure(
                            &failure_target(),
                            Arc::new(published.clone()),
                            error,
                            deadline,
                            None,
                            None,
                        )
                        .await;
                }))
            } else {
                service
                    .handle(&command("100003", "jvozba", vec![option("parts", "-blo")]))
                    .await;
                None
            };
            assert_eq!(
                wait_for_worker("the first PATCH send", script.first_send(Method::PATCH))
                    .await
                    .timeout,
                budget,
            );
            let state = Arc::new(new!(AppState {
                base_path: "/".to_owned(),
                public_dir: std::path::PathBuf::from("/build/jbotci/scratch/issue-945"),
                tool_services: service.tools.clone(),
                discord: None,
                page_meta_builder: crate::production_page_meta_builder,
            }));
            let rest_request = || jbotci_web_core::GentufaWebRequest {
                text: "mi klama".to_owned(),
                options: Default::default(),
            };
            let far = Duration::from_secs(3600);
            let request = || {
                crate::gentufa(
                    axum::Extension(state.clone()),
                    axum::Extension(crate::delivery::OperationDeadline(Instant::now() + far)),
                    axum::Json(rest_request()),
                )
            };
            for expired in [false, true] {
                if expired {
                    tokio::time::advance(budget).await;
                    let followup =
                        wait_for_worker("the first POST send", script.first_send(Method::POST))
                            .await;
                    assert_eq!(
                        followup.content.as_deref(),
                        Some(crate::error::ServerErrorCode::Deadline.message())
                    );
                }
                let response = request().await;
                assert_eq!(
                    response.status(),
                    axum::http::StatusCode::SERVICE_UNAVAILABLE
                );
                assert_eq!(response.headers()["x-jbotci-error"], "server_busy");
            }
            release_patch.send(()).unwrap();
            wait_for_worker("the compute lane to become idle", async {
                while service.tools.execution.governor.snapshot().compute_active != 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await;
            if let Some(delivery) = delivery {
                wait_for_worker("the delivery task", delivery)
                    .await
                    .unwrap();
            }
            assert_eq!(request().await.status(), axum::http::StatusCode::OK);
            assert_eq!(script.sends(&Method::PATCH).len(), 1);
        }
        hold.release().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[requires(true)]
    #[ensures(true)]
    async fn validation_failure_uses_the_reserved_output_refusal_when_text_is_small() {
        let discord = FakeDiscord::start().await;
        let policy =
            crate::ServerPolicy::default().with_data(data! { text_bytes: 64, response_bytes: 1 });
        let service = service_with_policy(&discord, policy);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("100002", "cukta", vec![option("mode", "word")]))
            .await;
        settle(&discord, &service, 1).await;
        let message = discord.original().unwrap();
        let text = message.to_string();
        assert!(
            text.contains(crate::error::ServerErrorCode::OutputLimit.message()),
            "{text}"
        );
        assert!(!text.contains("custom_id"));
        assert!(message["attachments"].as_array().unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn operation_failure_counts_its_reason_and_text_attachment() {
        for bytes in [64, 2700] {
            let discord = FakeDiscord::start().await;
            let policy = crate::ServerPolicy::default().with_data(data! { text_bytes: bytes });
            let service = service_with_policy(&discord, policy);
            discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
            let request = failure_request();
            let context = service.tools.execution.admit(None).await.unwrap();
            let error = ResultError::Operation {
                error: OperationError::Invalid(
                    super::super::operations::RequestValidationError::Dialect {
                        message: "x".repeat(2000),
                    },
                ),
                context,
            };
            if bytes == 2700 {
                assert!(
                    render_failure(
                        format_args!("{error}"),
                        &request.request,
                        service.text_limit()
                    )
                    .is_ok(),
                    "the attachment makes the aggregate exceed the limit"
                );
            }
            service
                .publish_failure(
                    &failure_target(),
                    Arc::new(request.clone()),
                    error,
                    Instant::now() + Duration::from_secs(3600),
                    None,
                    None,
                )
                .await;
            settle(&discord, &service, 1).await;
            let message = discord.original().unwrap();
            let text = message.to_string();
            assert!(
                text.contains(crate::error::ServerErrorCode::OutputLimit.message()),
                "{bytes}: {text}"
            );
            assert!(message["attachments"].as_array().unwrap().is_empty());
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn read_failures_extend_delivery_only_for_typed_work_errors() {
        use ureq::http::Method;
        use xtask_common::stub_io::PausedClockHold;

        let hold = PausedClockHold::acquire().await;
        let script = Arc::new(DeadlineScript::default());
        let policy = crate::ServerPolicy::default().with_data(data! {
            error_delivery: Duration::from_secs(10),
        });
        let service = deadline_service(policy, Arc::clone(&script));
        tokio::time::advance(Duration::from_secs(20)).await;
        let original = Instant::now() - Duration::from_secs(1);
        service
            .report_rest_error(
                &failure_target(),
                "ordinary read failure",
                &RestError::Transport(TransportError::NotSent {
                    reason: "offline".to_owned(),
                }),
                original,
                None,
            )
            .await;
        assert!(script.sends(&Method::POST).is_empty());
        wait_for_worker(
            "the REST error report",
            service.report_rest_error(
                &failure_target(),
                "typed read failure",
                &RestError::Lane(WorkError::TimedOut {
                    lane: WorkLane::Fetch,
                }),
                original,
                None,
            ),
        )
        .await;
        let sends = script.sends(&Method::POST);
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].timeout, Duration::from_secs(9));
        assert_eq!(
            sends[0].content.as_deref(),
            Some(crate::error::ServerErrorCode::Deadline.message())
        );
        tokio::time::advance(Duration::from_secs(9)).await;
        service
            .report_rest_error(
                &failure_target(),
                "expired typed failure",
                &RestError::Lane(WorkError::Overloaded {
                    lane: WorkLane::Fetch,
                }),
                original,
                None,
            )
            .await;
        assert_eq!(script.sends(&Method::POST).len(), 1);
        hold.release().await;
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn stalled_patch_reports_only_a_coded_error_inside_the_original_window() {
        use ureq::http::Method;
        use xtask_common::stub_io::PausedClockHold;

        let hold = PausedClockHold::acquire().await;
        let policy = crate::ServerPolicy::default().with_data(data! {
            deadline: Duration::from_secs(2),
            error_delivery: Duration::from_secs(1),
        });
        let operation_time = policy.deadline;
        let delivery_time = policy.error_delivery;
        let (release_patch, patch) = mpsc::channel();
        let (release_followup, followup) = mpsc::channel();
        let script = Arc::new(DeadlineScript {
            patch: Mutex::new(Some(patch)),
            followup: Mutex::new(Some(followup)),
            ..DeadlineScript::default()
        });
        let service = deadline_service(policy, Arc::clone(&script));
        let original = Instant::now() + operation_time;
        let write_task = {
            let service = service.clone();
            tokio::spawn(async move {
                let wire = Arc::new(
                    service
                        .api
                        .prepare_message(&text_only_payload("normal result").unwrap()),
                );
                service
                    .write_and_confirm(&failure_target(), &wire, original, None)
                    .await;
            })
        };
        assert_eq!(
            wait_for_worker("the first PATCH send", script.first_send(Method::PATCH))
                .await
                .timeout,
            operation_time
        );
        tokio::time::advance(operation_time).await;
        let followup =
            wait_for_worker("the first POST send", script.first_send(Method::POST)).await;
        assert_eq!(followup.timeout, delivery_time);
        assert_eq!(
            followup.content.as_deref(),
            Some(crate::error::ServerErrorCode::Deadline.message())
        );
        tokio::time::advance(delivery_time).await;
        wait_for_worker("the write task", write_task).await.unwrap();
        assert_eq!(script.sends(&Method::PATCH).len(), 1);

        service
            .report_privately(&failure_target(), "ordinary failure", None, original, None)
            .await;
        service
            .report_code(
                &failure_target(),
                crate::error::ServerErrorCode::Deadline,
                original,
                None,
            )
            .await;
        assert_eq!(script.sends(&Method::POST).len(), 1);
        release_patch.send(()).unwrap();
        release_followup.send(()).unwrap();
        hold.release().await;
    }

    #[requires(!subcommand.is_empty())]
    #[ensures(true)]
    fn command(id: &str, subcommand: &str, options: Vec<Value>) -> Value {
        json!({
            "type": 2,
            "id": id,
            "application_id": APPLICATION,
            "token": "test-token",
            "member": { "user": { "id": ACTOR } },
            "data": {
                "name": "jbotci",
                "options": [{ "name": subcommand, "type": 1, "options": options }],
            },
        })
    }

    #[requires(!name.is_empty())]
    #[ensures(true)]
    fn option(name: &str, value: &str) -> Value {
        json!({ "name": name, "value": value })
    }

    /// The ⚙️ button of the message the fake currently holds.
    #[requires(true)]
    #[ensures(true)]
    fn gear_of(message: &Value) -> String {
        #[requires(true)]
        #[ensures(true)]
        fn walk(value: &Value) -> Option<String> {
            match value {
                Value::Object(object) => {
                    if let Some(custom_id) = object.get("custom_id").and_then(Value::as_str)
                        && custom_id.starts_with(SCHEMA_VERSION)
                    {
                        return Some(custom_id.to_owned());
                    }
                    object.values().find_map(walk)
                }
                Value::Array(items) => items.iter().find_map(walk),
                _ => None,
            }
        }
        walk(message).expect("a published message carries its gear")
    }

    #[requires(true)]
    #[ensures(true)]
    fn component_interaction(id: &str, message: &Value, actor: &str) -> Value {
        json!({
            "type": 3,
            "id": id,
            "application_id": APPLICATION,
            "token": "component-token",
            "member": { "user": { "id": actor } },
            "message": message,
            "data": { "custom_id": gear_of(message), "component_type": 2 },
        })
    }

    /// The page buttons a published message carries, as (label, custom id,
    /// disabled).
    #[requires(true)]
    #[ensures(true)]
    fn page_buttons(message: &Value) -> Vec<(String, String, bool)> {
        #[requires(true)]
        #[ensures(into.len() >= old(into.len()))]
        fn walk(value: &Value, into: &mut Vec<(String, String, bool)>) {
            match value {
                Value::Object(object) => {
                    if object.get("type").and_then(Value::as_u64) == Some(1)
                        && let Some(items) = object.get("components").and_then(Value::as_array)
                    {
                        for item in items {
                            let label = item
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned();
                            let custom_id = item
                                .get("custom_id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned();
                            let disabled = item
                                .get("disabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            into.push((label, custom_id, disabled));
                        }
                    }
                    for item in object.values() {
                        walk(item, into);
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        walk(item, into);
                    }
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        walk(message, &mut found);
        found
    }

    /// A click of the button labelled `label` on `message`.
    #[requires(!label.is_empty())]
    #[ensures(true)]
    fn page_click(id: &str, message: &Value, actor: &str, label: &str) -> Value {
        let custom_id = page_buttons(message)
            .into_iter()
            .find(|(button, _, _)| button == label)
            .map(|(_, custom_id, _)| custom_id)
            .unwrap_or_else(|| panic!("no {label} button on {message}"));
        json!({
            "type": 3,
            "id": id,
            "application_id": APPLICATION,
            "token": "component-token",
            "member": { "user": { "id": actor } },
            "message": message,
            "data": { "custom_id": custom_id, "component_type": 2 },
        })
    }

    /// A component click on `message` carrying `custom_id` as it stands.
    #[requires(true)]
    #[ensures(true)]
    fn page_click_with_id(id: &str, message: &Value, actor: &str, custom_id: &str) -> Value {
        json!({
            "type": 3,
            "id": id,
            "application_id": APPLICATION,
            "token": "component-token",
            "member": { "user": { "id": actor } },
            "message": message,
            "data": { "custom_id": custom_id, "component_type": 2 },
        })
    }

    /// A submission of `modal` with `overrides` replacing what it shows.
    #[requires(true)]
    #[ensures(true)]
    fn submission(
        id: &str,
        modal: &Modal,
        message: &Value,
        actor: &str,
        overrides: &[(&str, Value)],
    ) -> Value {
        let mut components = Vec::new();
        for component in modal.components.iter() {
            let ModalComponent::Label(labeled) = component else {
                continue;
            };
            let custom_id = labeled.control.custom_id().as_str().to_owned();
            let value = match &labeled.control {
                ModalControl::TextInput(input) => {
                    json!({ "type": 4, "custom_id": custom_id, "value": input.value.clone().unwrap_or_default() })
                }
                ModalControl::RadioGroup(group) => json!({
                    "type": 21,
                    "custom_id": custom_id,
                    "value": group.options.iter().find(|option| option.default).map(|option| option.value.clone()),
                }),
                ModalControl::CheckboxGroup(group) => json!({
                    "type": 22,
                    "custom_id": custom_id,
                    "values": group.options.iter().filter(|option| option.default).map(|option| option.value.clone()).collect::<Vec<_>>(),
                }),
                ModalControl::StringSelect(select) => json!({
                    "type": 3,
                    "custom_id": custom_id,
                    "values": select.options.iter().filter(|option| option.default).map(|option| option.value.clone()).collect::<Vec<_>>(),
                }),
            };
            components.push(json!({ "type": 18, "component": value }));
        }
        for (custom_id, value) in overrides {
            for component in &mut components {
                if component["component"]["custom_id"] == json!(custom_id) {
                    let mut control = component["component"].clone();
                    control
                        .as_object_mut()
                        .expect("a control")
                        .remove(if value.is_array() { "value" } else { "values" });
                    control[if value.is_array() { "values" } else { "value" }] = value.clone();
                    component["component"] = control;
                }
            }
        }
        json!({
            "type": 5,
            "id": id,
            "application_id": APPLICATION,
            "token": "modal-token",
            "member": { "user": { "id": actor } },
            "message": message,
            "data": { "custom_id": modal.custom_id.as_str(), "components": components },
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn modal_of(response: InteractionResponse) -> Modal {
        match response {
            InteractionResponse::Modal(modal) => modal,
            other => panic!("expected a form, got {other:?}"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn ephemeral_text(response: &InteractionResponse) -> String {
        match response {
            InteractionResponse::EphemeralText { content } => content.clone(),
            other => panic!("expected a private message, got {other:?}"),
        }
    }

    /// Require the exact write count after every delivery finishes.
    #[requires(true)]
    #[ensures(true)]
    async fn settle(discord: &FakeDiscord, service: &DiscordService, writes: usize) {
        quiet(discord, service).await;
        assert_eq!(
            discord.count("PATCH"),
            writes,
            "delivery write count: {:?}",
            discord
                .requests()
                .iter()
                .map(|(what, _)| what)
                .collect::<Vec<_>>()
        );
    }

    /// Wait for delivery completion before inspecting the fake.
    #[requires(true)]
    #[ensures(true)]
    async fn quiet(discord: &FakeDiscord, service: &DiscordService) {
        xtask_common::stub_io::try_wait_for_worker(
            "the recent deliveries to finish",
            service.recent.wait_until_idle(),
        )
        .await
        .unwrap_or_else(|message| {
            panic!(
                "{message}; deliveries did not finish: {:?}",
                discord
                    .requests()
                    .iter()
                    .map(|(what, _)| what)
                    .collect::<Vec<_>>()
            )
        });
    }

    // The form budget and the wait for the original message
    // (`ORIGINAL_CREATION_BUDGET`) are deadlines on the Tokio clock. The clock
    // is paused, and Tokio does not advance a paused clock while a blocking
    // call runs, so a stalled runner cannot spend them. The form budget is
    // also the real socket timeout of an attachment fetch, and the paused
    // clock does not stop that timeout. The test service therefore sets the
    // form budget to `TEST_FORM_BUDGET` (60 s). Other Discord calls get the
    // policy deadline (20 s) as their socket timeout (#1312).
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_command_publishes_a_result_that_its_form_can_reopen() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);

        // Discord has not created the deferred message yet; the first read
        // finds nothing, and the work waits for it rather than giving up.
        discord.plan_reads(&[Reply::NotCreated, Reply::NotCreated]);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let deferred = service
            .handle(&command(
                "1",
                "gentufa",
                vec![option("text", "mi klama lo zarci")],
            ))
            .await;
        assert!(matches!(
            deferred,
            InteractionResponse::DeferredChannelMessage
        ));
        settle(&discord, &service, 1).await;

        let message = discord.original().expect("a published message");
        let text = message.to_string();
        assert!(text.contains("kláma"), "{text}");
        assert!(discord.private_messages().is_empty(), "nothing went wrong");

        // The ⚙️ button opens a form on that state, with its link.
        let modal = modal_of(
            service
                .handle(&component_interaction("2", &message, ACTOR))
                .await,
        );
        assert!(modal.custom_id.as_str().starts_with("j3m.g."));
        let ModalComponent::TextDisplay(link) = modal.components.first() else {
            panic!("the first component is the link");
        };
        assert!(
            link.content
                .contains("https://jbotci.app/gentufa?text=mi+klama+lo+zarci"),
            "{}",
            link.content
        );

        // Submitting it unchanged republishes the same request at the next
        // revision, and changing a setting changes the result.
        let submitted = service
            .handle(&submission(
                "3",
                &modal,
                &message,
                ACTOR,
                &[("view", json!("tree"))],
            ))
            .await;
        assert!(matches!(
            submitted,
            InteractionResponse::DeferredUpdateMessage
        ));
        settle(&discord, &service, 2).await;
        let edited = discord.original().expect("an edited message");
        assert!(
            gear_of(&edited).contains(".2."),
            "the revision moved: {}",
            gear_of(&edited)
        );
        assert!(edited.to_string().contains("bridi"), "the tree view");
        assert!(discord.private_messages().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_replayed_command_never_overwrites_what_the_form_has_changed() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("10", "vlatai", vec![option("text", "klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");

        // The reader edits it through the form.
        let modal = modal_of(
            service
                .handle(&component_interaction("11", &published, ACTOR))
                .await,
        );
        service
            .handle(&submission(
                "12",
                &modal,
                &published,
                ACTOR,
                &[("text", json!("klabajra"))],
            ))
            .await;
        settle(&discord, &service, 2).await;
        let edited = discord.original().expect("an edit");
        assert!(edited.to_string().contains("klabájra"), "the edit landed");

        // The original command is delivered again after a restart, with the
        // dedupe record gone. It must not put its own result back.
        let restarted = new_service(&discord);
        let writes_before = discord.count("PATCH");
        restarted
            .handle(&command("10", "vlatai", vec![option("text", "klama")]))
            .await;
        quiet(&discord, &restarted).await;
        assert_eq!(
            discord.count("PATCH"),
            writes_before,
            "a replayed command wrote again"
        );
        assert_eq!(
            discord.original().expect("a message").to_string(),
            edited.to_string(),
            "the edited result is untouched"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_duplicate_delivery_does_the_work_once() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let first = service
            .handle(&command("20", "vlatai", vec![option("text", "klama")]))
            .await;
        let second = service
            .handle(&command("20", "vlatai", vec![option("text", "klama")]))
            .await;
        assert!(matches!(first, InteractionResponse::DeferredChannelMessage));
        assert!(matches!(
            second,
            InteractionResponse::DeferredChannelMessage
        ));
        settle(&discord, &service, 1).await;
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), 1, "one delivery, one publication");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_form_that_cannot_run_changes_nothing() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("30", "gentufa", vec![option("text", "mi klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let modal = modal_of(
            service
                .handle(&component_interaction("31", &published, ACTOR))
                .await,
        );

        // A dialect that does not parse is reported privately; the message
        // keeps the result it had.
        let response = service
            .handle(&submission(
                "32",
                &modal,
                &published,
                ACTOR,
                &[("dialect", json!("not a dialect(("))],
            ))
            .await;
        assert!(matches!(
            response,
            InteractionResponse::DeferredUpdateMessage
        ));
        quiet(&discord, &service).await;
        let complaint = discord.private_messages().join("\n");
        assert!(complaint.contains("Nothing was changed"), "{complaint}");
        assert!(complaint.contains("dialect"), "{complaint}");
        assert_eq!(
            discord.original().expect("a message").to_string(),
            published.to_string(),
            "the result is exactly as it was"
        );
        assert_eq!(discord.count("PATCH"), 1, "nothing was written");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_incomplete_task_is_published_and_finished_in_its_form() {
        let discord = FakeDiscord::start().await;
        let config = new!(DiscordConfig {
            public_key: "00".repeat(32),
            api_base: discord.base_url.clone(),
            public_base_url: "https://jbotci.app".to_owned(),
            form_budget: TEST_FORM_BUDGET,
        });
        let tools = ToolServices::with_worker_and_execution(
            crate::execution::ServerExecution::new(crate::ServerPolicy::default()),
            || {
                |envelope| {
                    if let crate::EmbeddingJob::CuktaSearch { reply, .. } = envelope.job {
                        let _ = reply.send(Err(crate::SemanticSearchError::unavailable(
                            "model unavailable".to_owned(),
                        )));
                    } else {
                        panic!("unexpected test job");
                    }
                }
            },
        );
        let service = Arc::new(DiscordService::new(config, tools));
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));

        // A search mode with no query is a task waiting to be finished.
        for (id, options) in [
            (40, vec![option("mode", "meaning")]),
            (41, vec![option("mode", "section")]),
        ] {
            *discord.state.original.lock().expect("state") =
                Some(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
            let writes = discord.count("PATCH");
            let private_count = discord.private_messages().len();
            let response = service
                .handle(&command(&id.to_string(), "cukta", options))
                .await;
            assert!(matches!(
                response,
                InteractionResponse::DeferredChannelMessage
            ));
            settle(&discord, &service, writes + 1).await;
            let published = discord.original().expect("a result");
            let text = published.to_string();
            assert!(text.contains("Not run"), "{text}");
            assert!(text.contains("needs something to look for"), "{text}");
            assert_eq!(
                discord.private_messages().len(),
                private_count,
                "it is not an error"
            );

            // The form completes it, and the result appears.
            let modal = modal_of(
                service
                    .handle(&component_interaction(&format!("{id}0"), &published, ACTOR))
                    .await,
            );
            let writes = discord.count("PATCH");
            service
                .handle(&submission(
                    &format!("{id}1"),
                    &modal,
                    &published,
                    ACTOR,
                    &[("query", json!("tanru"))],
                ))
                .await;
            if id == 40 {
                settle(&discord, &service, writes).await;
                let complaint = discord.private_messages().join("\n");
                assert!(
                    complaint.contains("Meaning search is not available now"),
                    "{complaint}"
                );
                assert!(complaint.contains("Word search still works"), "{complaint}");
                assert_eq!(discord.original().expect("a result"), published);
            } else {
                settle(&discord, &service, writes + 1).await;
                let finished = discord.original().expect("a result").to_string();
                assert!(!finished.contains("Not run"), "{finished}");
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn only_the_reader_who_asked_may_change_what_everyone_sees() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("50", "vlatai", vec![option("text", "klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");

        // Anyone may open the form and use its link.
        let modal = modal_of(
            service
                .handle(&component_interaction("51", &published, OTHER_ACTOR))
                .await,
        );
        // Submitting it does nothing but explain why.
        let response = service
            .handle(&submission(
                "52",
                &modal,
                &published,
                OTHER_ACTOR,
                &[("text", json!("bajra"))],
            ))
            .await;
        let text = ephemeral_text(&response);
        assert!(
            text.contains("Only the person who ran this command"),
            "{text}"
        );
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), 1, "nothing was written");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_form_opened_before_a_change_is_refused_rather_than_applied() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("60", "vlatai", vec![option("text", "klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let stale_form = modal_of(
            service
                .handle(&component_interaction("61", &published, ACTOR))
                .await,
        );

        // Someone applies a change first.
        let current_form = modal_of(
            service
                .handle(&component_interaction("62", &published, ACTOR))
                .await,
        );
        service
            .handle(&submission(
                "63",
                &current_form,
                &published,
                ACTOR,
                &[("text", json!("bajra"))],
            ))
            .await;
        settle(&discord, &service, 2).await;
        let current = discord.original().expect("an edit");

        // The older form now describes a result that no longer exists.
        let response = service
            .handle(&submission(
                "64",
                &stale_form,
                &current,
                ACTOR,
                &[("text", json!("cadzu"))],
            ))
            .await;
        let text = ephemeral_text(&response);
        assert!(text.contains("changed while the form was open"), "{text}");
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), 2, "the stale form wrote nothing");
        assert!(
            discord
                .original()
                .expect("a message")
                .to_string()
                .contains("bájra"),
            "the newer result stands"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_write_whose_answer_is_lost_is_confirmed_by_reading_the_message() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));

        // The write lands, but its answer does not come back: reading the
        // message shows the intended result, so nothing is reported.
        discord.plan_writes(&[Reply::AppliedThenLost]);
        service
            .handle(&command("70", "vlatai", vec![option("text", "klama")]))
            .await;
        settle(&discord, &service, 1).await;
        quiet(&discord, &service).await;
        assert!(
            discord.private_messages().is_empty(),
            "an applied write needs no apology: {:?}",
            discord.private_messages()
        );
        let applied = discord.original().expect("a result");
        assert!(applied.to_string().contains("klá"), "the result is there");

        // Now a write that never landed: the message still shows the older
        // result, so the reader is told the change may not have applied.
        let modal = modal_of(
            service
                .handle(&component_interaction("71", &applied, ACTOR))
                .await,
        );
        discord.plan_writes(&[Reply::LostAndNotApplied]);
        service
            .handle(&submission(
                "72",
                &modal,
                &applied,
                ACTOR,
                &[("text", json!("bajra"))],
            ))
            .await;
        settle(&discord, &service, 2).await;
        quiet(&discord, &service).await;
        let complaint = discord.private_messages().join("\n");
        assert!(
            complaint.contains("could not confirm the change"),
            "{complaint}"
        );
        assert!(
            discord
                .original()
                .expect("a message")
                .to_string()
                .contains("klá"),
            "the older result is what the message still shows"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_write_that_lands_as_something_else_is_not_taken_for_success() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("80", "vlatai", vec![option("text", "klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let modal = modal_of(
            service
                .handle(&component_interaction("81", &published, ACTOR))
                .await,
        );

        // The write is lost, and what the message holds is a different result
        // with the same settings: the fingerprint must not match on the
        // header alone.
        let mut impostor = published.clone();
        impostor["components"] = json!([]);
        discord.plan_writes(&[Reply::LostAndNotApplied]);
        *discord.state.replacement.lock().expect("state") = Some(impostor);
        service
            .handle(&submission(
                "82",
                &modal,
                &published,
                ACTOR,
                &[("text", json!("bajra"))],
            ))
            .await;
        quiet(&discord, &service).await;
        let complaint = discord.private_messages().join("\n");
        assert!(
            complaint.contains("could not confirm the change"),
            "a different body is not the write landing: {complaint}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_small_attachment_limit_bounds_what_is_sent() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));

        // A parse whose text is long enough to travel as a file, with an
        // interaction that accepts almost nothing.
        let long = "mi klama lo zarci ".repeat(80);
        let mut interaction = command("90", "gentufa", vec![option("text", &long)]);
        interaction["attachment_size_limit"] = json!(64);
        service.handle(&interaction).await;
        settle(&discord, &service, 1).await;
        // The source cannot travel, so no result is published; the message
        // still has to stop saying it is thinking, and says why instead.
        let published = discord.original().expect("a message");
        let text = published.to_string();
        assert!(
            text.contains("Not run"),
            "the message says what happened: {text}"
        );
        assert!(
            !text.contains("custom_id"),
            "a request that cannot travel carries no form: {text}"
        );

        // The same request with room for its file publishes it.
        let mut interaction = command("91", "gentufa", vec![option("text", &long)]);
        interaction["attachment_size_limit"] = json!(1 << 20);
        let writes = discord.count("PATCH");
        service.handle(&interaction).await;
        settle(&discord, &service, writes + 1).await;
        let published = discord.original().expect("a result");
        assert!(
            published["attachments"]
                .as_array()
                .is_some_and(|attachments| !attachments.is_empty()),
            "the source travelled as a file: {published}"
        );
    }

    // The form budget and the wait for the original message
    // (`ORIGINAL_CREATION_BUDGET`) are deadlines on the Tokio clock. The clock
    // is paused, and Tokio does not advance a paused clock while a blocking
    // call runs, so a stalled runner cannot spend them. The form budget is
    // also the real socket timeout of an attachment fetch, and the paused
    // clock does not stop that timeout. The test service therefore sets the
    // form budget to `TEST_FORM_BUDGET` (60 s). Other Discord calls get the
    // policy deadline (20 s) as their socket timeout (#1312).
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_form_reopens_a_result_whose_source_travelled_as_a_file() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let long = "mi klama lo zarci ".repeat(80);
        service
            .handle(&command("100", "gentufa", vec![option("text", &long)]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        assert!(
            published["attachments"]
                .as_array()
                .is_some_and(|attachments| !attachments.is_empty()),
            "the source is a file"
        );
        // The fake serves that file from its own address, so opening the form
        // has to fetch it back. The fetch has `TEST_FORM_BUDGET` as its socket
        // timeout, so the form opens on the exact source.
        let modal = modal_of(
            service
                .handle(&component_interaction("101", &published, ACTOR))
                .await,
        );
        let ModalComponent::Label(labeled) = &modal.components[1] else {
            panic!("the text field");
        };
        let ModalControl::TextInput(input) = &labeled.control else {
            panic!("a text input");
        };
        assert_eq!(input.value.as_deref(), Some(long.as_str()));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_discord_search_does_not_depend_on_service_availability() {
        const CHILD: &str = "JBOTCI_DISCORD_INVALID_SEARCH_CHILD";
        if let Ok(state) = std::env::var(CHILD) {
            crate::failure::install_panic_hook();
            let fixture = crate::embedding_tests::fixture_cache(
                jbotci_embeddings::VLACKU_CORPUS_ID,
                if state == "up" { "stale" } else { "empty" },
            );
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let discord = FakeDiscord::start().await;
                let config = new!(DiscordConfig {
                    public_key: "00".repeat(32),
                    api_base: discord.base_url.clone(),
                    public_base_url: "https://jbotci.app".to_owned(),
                    form_budget: TEST_FORM_BUDGET,
                });
                let expect_loaded = state == "up";
                let (ready, received) = std::sync::mpsc::sync_channel(1);
                let tools = ToolServices::with_worker_and_execution(
                    crate::execution::ServerExecution::new(crate::ServerPolicy::default()),
                    move || {
                        let (_source, _index, mut cache) = fixture;
                        crate::ensure_embedding_service_loaded(&mut cache);
                        ready
                            .send(matches!(cache, crate::EmbeddingSearchCache::Loaded { .. }))
                            .unwrap();
                        move |job| {
                            let _keep = (&_source, &_index);
                            job.run(&mut cache);
                        }
                    },
                );
                assert_eq!(
                    received
                        .recv_timeout(std::time::Duration::from_secs(30))
                        .unwrap(),
                    expect_loaded
                );
                let service = Arc::new(DiscordService::new(config, tools));
                for tool in ["vlacku", "cukta"] {
                    discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
                    let writes = discord.count("PATCH");
                    let response = service
                        .handle(&command(
                            if tool == "vlacku" { "110" } else { "111" },
                            tool,
                            vec![option("mode", "meaning")],
                        ))
                        .await;
                    let message = match response {
                        InteractionResponse::EphemeralText { content } => content,
                        InteractionResponse::DeferredChannelMessage => {
                            settle(&discord, &service, writes + 1).await;
                            discord.original().unwrap().to_string()
                        }
                        other => panic!("unexpected response: {other:?}"),
                    };
                    assert!(
                        message.contains("query")
                            || message.contains("needs something to look for"),
                        "{message}"
                    );
                    assert!(!message.contains("Reference:"), "{message}");
                }
            });
            return;
        }
        let fixture_parent = crate::embedding_tests::fixture_parent();
        for state in ["up", "down"] {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "discord::interaction::tests::invalid_discord_search_does_not_depend_on_service_availability", "--nocapture"])
                .env(crate::embedding_tests::FIXTURE_PARENT_ENV, fixture_parent.path())
                .env(CHILD, state).output().unwrap();
            assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            let stderr = String::from_utf8(child.stderr).unwrap();
            assert!(!stderr.contains("error="), "{stderr}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn discord_search_failure_process_redacts_log_and_correlates_reference() {
        const CHILD: &str = "JBOTCI_DISCORD_FAILURE_CHILD";
        const SECRET: &str = "privateword1637";
        if let Ok(mode) = std::env::var(CHILD) {
            crate::failure::install_panic_hook();
            let (kind, tool) = mode.split_once(':').unwrap_or((&mode, "vlacku"));
            let fixture = if [
                "stale",
                "missing",
                "damaged",
                "empty",
                "catalog",
                "model",
                "no-pack",
                "catalog-alone",
                "manifest-missing",
                "manifest-truncated",
                "items-missing",
                "items-truncated",
                "shard-truncated",
            ]
            .contains(&kind)
            {
                let corpus = if tool == "cukta" {
                    jbotci_embeddings::CUKTA_CORPUS_ID
                } else {
                    jbotci_embeddings::VLACKU_CORPUS_ID
                };
                Some(crate::embedding_tests::fixture_cache(corpus, kind))
            } else {
                None
            };
            let kind = kind.to_owned();
            let tool = tool.to_owned();
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let discord = FakeDiscord::start().await;
                let config = new!(DiscordConfig {
                    public_key: "00".repeat(32),
                    api_base: discord.base_url.clone(),
                    public_base_url: "https://jbotci.app".to_owned(),
                    form_budget: TEST_FORM_BUDGET,
                });
                let tools = ToolServices::with_worker_and_execution(
                    crate::execution::ServerExecution::new(crate::ServerPolicy::default()),
                    move || {
                        let mut fixture = fixture;
                        move |envelope| {
                            if kind == "panic" {
                                std::panic::panic_any(SECRET.to_owned());
                            }
                            if let Some((_, _, cache)) = fixture.as_mut() {
                                envelope.run(cache);
                                return;
                            }
                            panic!("unexpected test job");
                        }
                    },
                );
                let service = Arc::new(DiscordService::new(config, tools));
                discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
                let request = command(
                    "110",
                    &tool,
                    vec![option("query", SECRET), option("mode", "meaning")],
                );
                if mode == "assembly" {
                    let context = service.tools.execution.admit(None).await.unwrap();
                    let error =
                        crate::discord::components::AttachmentName::new(&format!("{SECRET}/bad"))
                            .unwrap_err();
                    crate::failure::scope(
                        crate::failure::FailureContext::new(
                            crate::failure::Operation::DiscordVlacku,
                        ),
                        service.publish_failure(
                            &failure_target(),
                            Arc::new(failure_request()),
                            ResultError::Assemble {
                                error: new!(AssembleError::AttachmentName(error)),
                                context,
                            },
                            Instant::now() + Duration::from_secs(30),
                            None,
                            None,
                        ),
                    )
                    .await;
                } else {
                    crate::failure::scope(
                        crate::failure::FailureContext::new(crate::failure::Operation::Discord),
                        service.handle(&request),
                    )
                    .await;
                }
                settle(&discord, &service, 1).await;
                // Discord escapes the colon as Markdown, and JSON escapes the
                // backslash. Both escapes are invisible to the reader.
                let message = discord
                    .original()
                    .expect("failure message")
                    .to_string()
                    .replace("\\\\:", ":");
                if [
                    "stale",
                    "missing",
                    "damaged",
                    "empty",
                    "catalog",
                    "model",
                    "no-pack",
                    "catalog-alone",
                    "manifest-missing",
                    "manifest-truncated",
                    "items-missing",
                    "items-truncated",
                    "shard-truncated",
                ]
                .contains(&mode.split(':').next().unwrap())
                {
                    assert!(
                        message.contains("Meaning search is not available now"),
                        "{message}"
                    );
                    assert!(message.contains("Word search still works"), "{message}");
                    assert!(!message.contains("correct the request"), "{message}");
                }
                let reference: String = message
                    .split("Reference: ")
                    .nth(1)
                    .expect("reference")
                    .chars()
                    .take(8)
                    .collect();
                println!("Reference: {reference}.");
            });
            return;
        }
        let fixture_parent = crate::embedding_tests::fixture_parent();
        for mode in [
            "panic",
            "assembly",
            "stale:vlacku",
            "missing:vlacku",
            "damaged:vlacku",
            "stale:cukta",
            "missing:cukta",
            "damaged:cukta",
            "empty:vlacku",
            "empty:cukta",
            "catalog:vlacku",
            "catalog:cukta",
            "model:vlacku",
            "model:cukta",
            "no-pack:vlacku",
            "no-pack:cukta",
            "catalog-alone:vlacku",
            "catalog-alone:cukta",
            "manifest-missing:vlacku",
            "manifest-missing:cukta",
            "manifest-truncated:vlacku",
            "manifest-truncated:cukta",
            "items-missing:vlacku",
            "items-missing:cukta",
            "items-truncated:vlacku",
            "items-truncated:cukta",
            "shard-truncated:vlacku",
            "shard-truncated:cukta",
        ] {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "discord::interaction::tests::discord_search_failure_process_redacts_log_and_correlates_reference", "--nocapture"])
                .env(crate::embedding_tests::FIXTURE_PARENT_ENV, fixture_parent.path())
                .env(CHILD, mode).output().unwrap();
            assert!(
                child.status.success(),
                "{}",
                String::from_utf8_lossy(&child.stderr)
            );
            let stdout = String::from_utf8(child.stdout).unwrap();
            let stderr = String::from_utf8(child.stderr).unwrap();
            assert!(!stdout.contains(SECRET));
            assert!(!stderr.contains(SECRET));
            let operation = if mode.ends_with(":cukta") {
                "DiscordCukta"
            } else {
                "DiscordVlacku"
            };
            assert!(
                stderr.contains(&format!("operation={operation}")),
                "{stderr}"
            );
            if mode == "assembly" {
                assert!(stderr.contains("error=EncodingFailed"), "{stderr}");
            }
            if mode.contains(':') {
                let cause = if mode.starts_with("stale") {
                    "IndexStale"
                } else if mode.starts_with("missing")
                    || mode.starts_with("empty")
                    || mode.starts_with("no-pack")
                    || mode.starts_with("catalog-alone")
                    || mode.starts_with("manifest-missing")
                    || mode.starts_with("items-missing")
                {
                    "IndexMissing"
                } else if mode.starts_with("model") {
                    "ModelUnavailable"
                } else {
                    "IndexDamaged"
                };
                assert!(stderr.contains(&format!("error={cause}")), "{stderr}");
            }
            let reference = stdout
                .split("Reference: ")
                .nth(1)
                .unwrap()
                .split('.')
                .next()
                .unwrap();
            assert_eq!(reference.len(), 8);
            assert!(stderr.contains(&format!("reference={reference}")));
            assert_eq!(stderr.matches("error=").count(), 1);
            println!("{mode}: {}", stderr.lines().next().unwrap());
        }
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_initial_failure_becomes_the_message_it_promised() {
        // Work that cannot produce a result still owes the reader an answer:
        // the acknowledgement already put a thinking indicator on screen, and
        // only editing that message takes it away.
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let published = PublishedRequest {
            request: decode_command(
                &command("110", "vlasei", vec![option("text", "mi klama")])["data"],
            )
            .expect("a request"),
            revision: Revision::INITIAL,
            initiator: Snowflake::parse(ACTOR).expect("snowflake"),
            build_tag: BuildTag::current(),
        };
        let target = Target {
            application_id: Snowflake::parse(APPLICATION).expect("snowflake"),
            token: InteractionToken::parse("test-token").expect("a token"),
        };
        let admission = service.tools.execution.admit(None).await.unwrap();
        wait_for_worker(
            "the failure publication",
            service.publish_failure(
                &target,
                Arc::new(published.clone()),
                ResultError::Operation {
                    error: OperationError::Internal {
                        message: "operation failed".to_owned(),
                        cause: crate::failure::Cause::InternalFailure,
                    },
                    context: admission,
                },
                Instant::now() + Duration::from_secs(3600),
                None,
                None,
            ),
        )
        .await;
        settle(&discord, &service, 1).await;

        let message = discord.original().expect("a message");
        let text = message.to_string();
        assert!(
            text.contains("Not run"),
            "the failure is the message: {text}"
        );
        // And it is an editable result: its form opens on the same request,
        // so the reader can change it and try again.
        let response = service
            .handle(&component_interaction("111", &message, ACTOR))
            .await;
        let modal = modal_of(response);
        let source = modal
            .components
            .iter()
            .find_map(|component| match component {
                ModalComponent::Label(labeled) => match &labeled.control {
                    ModalControl::TextInput(input) => input.value.clone(),
                    _ => None,
                },
                _ => None,
            })
            .expect("the source field");
        assert_eq!(source, "mi klama", "the failed request reopens as it was");
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn memory_failure_publishes_the_canonical_discord_refusal() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let published = PublishedRequest {
            request: decode_command(
                &command("112", "gentufa", vec![option("text", "mi klama")])["data"],
            )
            .expect("a request"),
            revision: Revision::INITIAL,
            initiator: Snowflake::parse(ACTOR).expect("snowflake"),
            build_tag: BuildTag::current(),
        };
        let target = Target {
            application_id: Snowflake::parse(APPLICATION).expect("snowflake"),
            token: InteractionToken::parse("test-token").expect("a token"),
        };
        let admission = service.tools.execution.admit(None).await.unwrap();
        wait_for_worker(
            "the failure publication",
            service.publish_failure(
                &target,
                Arc::new(published.clone()),
                ResultError::Operation {
                    error: OperationError::Work(WorkError::MemoryLimit {
                        lane: WorkLane::Compute,
                    }),
                    context: admission,
                },
                Instant::now() + Duration::from_secs(3600),
                None,
                None,
            ),
        )
        .await;
        let message = discord.original().expect("a refusal");
        assert!(
            message
                .to_string()
                .contains(crate::error::ServerErrorCode::MemoryLimit.message()),
            "{message}"
        );
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn multipart_result_is_discarded_after_memory_wins() {
        let policy = crate::ServerPolicy::default().with_data(data! {
            request_memory_bytes: std::num::NonZeroUsize::MIN,
        });
        let execution = crate::execution::ServerExecution::new(policy);
        let context = execution.admit(None).await.unwrap();
        let long = "mi klama lo zarci ".repeat(200);
        let published = PublishedRequest {
            request: decode_command(
                &command("114", "gentufa", vec![option("text", &long)])["data"],
            )
            .expect("a request"),
            revision: Revision::INITIAL,
            initiator: Snowflake::parse(ACTOR).expect("snowflake"),
            build_tag: BuildTag::current(),
        };
        let rendered = render_failure(
            format_args!("memory test"),
            &published.request,
            context.execution.policy.tool_limits().render.text,
        )
        .expect("rendered failure");
        let admission = context.clone();
        let api = DiscordApi::new("http://127.0.0.1:9");
        let result = context
            .run_final_result(move || {
                let message = assemble_admitted(
                    &rendered,
                    &published,
                    25 * 1024 * 1024,
                    &api,
                    admission.clone(),
                    #[cfg(feature = "memory_probe")]
                    None,
                )?;
                assert!(!message.payload.uploads().is_empty());
                admission.memory_account().charge_for_test(2);
                Ok::<AssembledMessage, AssembleError>(message)
            })
            .await;
        assert!(matches!(
            result,
            Err(WorkError::MemoryLimit {
                lane: WorkLane::Compute
            })
        ));
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn memory_edit_failure_preserves_the_result_and_reports_privately() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("113", "vlasei", vec![option("text", "mi klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let target = Target {
            application_id: Snowflake::parse(APPLICATION).expect("snowflake"),
            token: InteractionToken::parse("test-token").expect("a token"),
        };
        let admission = service.tools.execution.admit(None).await.unwrap();
        let error = ResultError::Operation {
            error: OperationError::Work(WorkError::MemoryLimit {
                lane: WorkLane::Compute,
            }),
            context: admission,
        };
        service
            .report_result_error(
                &target,
                "Nothing was changed.",
                error,
                Instant::now() + Duration::from_secs(3600),
                None,
            )
            .await;
        assert_eq!(discord.original(), Some(published));
        assert!(discord.requests().iter().any(|(method, body)| {
            method == "POST followup"
                && body["content"].as_str()
                    == Some(crate::error::ServerErrorCode::MemoryLimit.message())
        }));
    }

    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_failure_never_replaces_a_result_that_was_already_published() {
        // A failing replay arrives after the first delivery published a real
        // result. The failure path reads the message before writing, exactly
        // as the success path does, so the reader keeps their result.
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("130", "vlasei", vec![option("text", "mi klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");

        let request =
            decode_command(&command("131", "vlasei", vec![option("text", "mi klama")])["data"])
                .expect("a request");
        let state = PublishedRequest {
            request,
            revision: Revision::INITIAL,
            initiator: Snowflake::parse(ACTOR).expect("snowflake"),
            build_tag: BuildTag::current(),
        };
        let target = Target {
            application_id: Snowflake::parse(APPLICATION).expect("snowflake"),
            token: InteractionToken::parse("test-token").expect("a token"),
        };
        let writes = discord.count("PATCH");
        wait_for_worker(
            "the failure publication",
            service.publish_failure(
                &target,
                Arc::new(state.clone()),
                ResultError::Preflight(PreflightError::Admission(WorkError::Overloaded {
                    lane: WorkLane::Compute,
                })),
                Instant::now() + Duration::from_secs(3600),
                None,
                None,
            ),
        )
        .await;
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "nothing was written");
        assert_eq!(
            discord.original().expect("a result"),
            published,
            "the published result is untouched"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn pages_are_turned_on_the_message_and_say_where_they_are() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        // A pattern with many dictionary matches, so the result has pages.
        service
            .handle(&command("200", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("a result");
        let buttons = page_buttons(&first);
        assert_eq!(
            buttons
                .iter()
                .map(|(label, _, disabled)| (label.as_str(), *disabled))
                .collect::<Vec<_>>(),
            vec![("Previous", true), ("Next", false)],
            "the first page cannot go back and can go on"
        );
        assert!(
            first.to_string().contains("1-5"),
            "the result says which results it shows: {first}"
        );
        assert!(
            !first.to_string().contains("1-5 of "),
            "a search that fetched one page knows no total to claim: {first}"
        );

        // Next turns the page on the same message.
        let writes = discord.count("PATCH");
        service
            .handle(&page_click("201", &first, ACTOR, "Next"))
            .await;
        settle(&discord, &service, writes + 1).await;
        let second = discord.original().expect("a result");
        assert!(
            second.to_string().contains("6-10"),
            "the second page shows the next results: {second}"
        );
        assert!(
            page_buttons(&second)
                .iter()
                .any(|(label, _, disabled)| label == "Previous" && !disabled),
            "page two can go back"
        );

        // Following Next to the end reaches a page that says it is the last,
        // however many pages that takes; nothing here assumes a page count.
        let mut current = second.clone();
        let mut walked = 1;
        for step in 0..40 {
            let next_enabled = page_buttons(&current)
                .iter()
                .any(|(label, _, disabled)| label == "Next" && !disabled);
            if !next_enabled {
                break;
            }
            let writes = discord.count("PATCH");
            service
                .handle(&page_click(&format!("29{step}"), &current, ACTOR, "Next"))
                .await;
            settle(&discord, &service, writes + 1).await;
            current = discord.original().expect("a result");
            walked += 1;
        }
        assert!(
            page_buttons(&current)
                .iter()
                .any(|(label, _, disabled)| label == "Next" && *disabled),
            "the last page cannot go on: {current}"
        );
        assert!(
            walked > 2,
            "the fixture must actually cross pages, not stop at the second: {walked}"
        );
        assert!(
            current.to_string().contains(" of "),
            "reaching the end of the results is what makes their number known: {current}"
        );

        // And Previous comes back to where it started.
        let writes = discord.count("PATCH");
        service
            .handle(&page_click("202", &second, ACTOR, "Previous"))
            .await;
        quiet(&discord, &service).await;
        assert_eq!(
            discord.count("PATCH"),
            writes,
            "a button from an earlier revision writes nothing"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_page_button_from_an_older_revision_turns_nothing() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("210", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("a result");

        // The reader turns a page, so the message moves to a new revision.
        let writes = discord.count("PATCH");
        service
            .handle(&page_click("211", &first, ACTOR, "Next"))
            .await;
        settle(&discord, &service, writes + 1).await;
        let second = discord.original().expect("a result");

        // A button from the first version is now stale, and says so instead of
        // applying to what the message shows now.
        let writes = discord.count("PATCH");
        // Discord hands the click the message it was drawn on, so the stale
        // revision is only visible once the work reads the message as it
        // stands. The click is acknowledged and then refuses privately.
        service
            .handle(&page_click("212", &first, ACTOR, "Next"))
            .await;
        quiet(&discord, &service).await;
        let complaint = discord.private_messages().join("\n");
        assert!(
            complaint.contains("changed while that page was loading"),
            "the reader is told why: {complaint}"
        );
        assert_eq!(discord.count("PATCH"), writes, "nothing was written");
        assert_eq!(
            discord.original().expect("a result"),
            second,
            "the message is untouched"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_private_delivery_size_error_does_not_become_an_output_refusal() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("213", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("a result");
        let writes = discord.count("PATCH");
        service
            .handle(&page_click("214", &first, ACTOR, "Next"))
            .await;
        settle(&discord, &service, writes + 1).await;
        let second = discord.original().expect("a result");

        let policy = crate::ServerPolicy::default().with_data(data! { response_bytes: 128 });
        let limited = service_with_policy(&discord, policy);
        limited
            .handle(&page_click("215", &first, ACTOR, "Next"))
            .await;
        quiet(&discord, &limited).await;
        let complaint = discord.private_messages().join("\n");
        assert!(
            complaint.is_empty(),
            "a failed delivery must stay silent: {complaint}"
        );
        assert_eq!(
            discord.original().expect("a result"),
            second,
            "the message is untouched"
        );
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn assembly_stores_delivery_failure_without_mapping_it() {
        let execution = crate::execution::ServerExecution::new(crate::ServerPolicy::default());
        let published = failure_request();
        let rendered = render_failure(
            format_args!("delivery failure"),
            &published.request,
            execution.policy.tool_limits().render.text,
        )
        .expect("rendered failure");
        let context = execution.admit(None).await.unwrap();
        let api = DiscordApi::with_limit(
            "http://127.0.0.1:9",
            jbotci_output::budget::ByteLimit::new(1).unwrap(),
        );
        let message = assemble_admitted(
            &rendered,
            &published,
            25 * 1024 * 1024,
            &api,
            context.clone(),
            #[cfg(feature = "memory_probe")]
            None,
        )
        .expect("delivery preparation is infallible");
        let error = api
            .edit_original_prepared(
                &Snowflake::parse(ACTOR).unwrap(),
                &InteractionToken::parse("probe-token").unwrap(),
                message.wire.as_ref().unwrap(),
                Duration::from_secs(1),
            )
            .expect_err("stored delivery error");
        assert!(matches!(error, TransportError::NotSent { .. }));

        let limited = execution.policy.clone().with_data(data! { text_bytes: 1 });
        let execution = crate::execution::ServerExecution::new(limited);
        let context = execution.admit(None).await.unwrap();
        let error = assemble_admitted(
            &rendered,
            &published,
            25 * 1024 * 1024,
            &api,
            context,
            #[cfg(feature = "memory_probe")]
            None,
        )
        .expect_err("text limit");
        assert!(matches!(error.as_data(), data!(AssembleError::OutputLimit)));
    }

    #[invariant(json < wire)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct DeliverySizes {
        json: usize,
        wire: usize,
    }

    #[requires(true)]
    #[ensures(true)]
    fn pending_original(discord: &FakeDiscord) -> Value {
        let pending = json!({ "id": MESSAGE, "components": [], "attachments": [] });
        discord.publish(pending.clone());
        pending
    }

    #[requires(true)]
    #[ensures(true)]
    fn request_methods(discord: &FakeDiscord) -> Vec<String> {
        discord
            .requests()
            .into_iter()
            .map(|(request, _)| {
                request
                    .split(' ')
                    .next()
                    .expect("request method")
                    .to_owned()
            })
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_main_delivery_note(discord: &FakeDiscord) {
        let note = discord.private_messages().join("\n");
        assert!(note.contains("Nothing was changed."), "{note}");
        assert!(note.contains("Discord was not reachable"), "{note}");
        assert!(
            note.contains("The generated output exceeds the server limit."),
            "{note}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    async fn publish_vlatai(
        discord: &FakeDiscord,
        service: &Arc<DiscordService>,
        id: &str,
        attachment_limit: usize,
    ) {
        let long = "mi klama lo zarci ".repeat(80);
        let mut interaction = command(id, "vlatai", vec![option("text", &long)]);
        interaction["attachment_size_limit"] = json!(attachment_limit);
        service.handle(&interaction).await;
        quiet(discord, service).await;
    }

    #[requires(true)]
    #[ensures(ret.json < ret.wire)]
    async fn vlatai_delivery_sizes() -> DeliverySizes {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        pending_original(&discord);
        publish_vlatai(&discord, &service, "900000000000000001", 1 << 20).await;
        assert_eq!(discord.count("PATCH"), 1);
        let (json, wire) = discord
            .wire_sizes()
            .last()
            .copied()
            .expect("published body size");
        assert!(json < wire, "JSON {json}, whole body {wire}");
        new!(DeliverySizes { json, wire })
    }

    #[requires(true)]
    #[ensures(true)]
    fn response_policy(bytes: usize) -> crate::ServerPolicy {
        crate::ServerPolicy::default().with_data(data! { response_bytes: bytes })
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn first_publication_delivery_failure_preserves_pending_original() {
        let sizes = vlatai_delivery_sizes().await;
        let discord = FakeDiscord::start().await;
        let pending = pending_original(&discord);
        let service = service_with_policy(&discord, response_policy(sizes.json));
        publish_vlatai(&discord, &service, "900000000000000002", 1 << 20).await;
        assert_eq!(request_methods(&discord), ["GET", "GET", "POST"]);
        assert_eq!(discord.original(), Some(pending));
        assert_main_delivery_note(&discord);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn first_publication_delivery_failure_preserves_published_original() {
        let sizes = vlatai_delivery_sizes().await;
        let discord = FakeDiscord::start().await;
        pending_original(&discord);
        let initial = new_service(&discord);
        publish_vlatai(&discord, &initial, "900000000000000003", 1 << 20).await;
        let published = discord.original().expect("published result");
        let before = discord.requests().len();
        let limited = service_with_policy(&discord, response_policy(sizes.json));
        publish_vlatai(&discord, &limited, "900000000000000004", 1 << 20).await;
        assert_eq!(request_methods(&discord)[before..], ["GET".to_owned()]);
        assert_eq!(discord.original(), Some(published));
        assert!(discord.private_messages().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn failure_publication_delivery_failure_preserves_main_effects() {
        let discord = FakeDiscord::start().await;
        let pending = pending_original(&discord);
        let service = service_with_policy(&discord, response_policy(240));
        publish_vlatai(&discord, &service, "900000000000000005", 64).await;
        assert_eq!(request_methods(&discord), ["GET", "GET", "POST"]);
        assert_eq!(discord.original(), Some(pending));
        assert_main_delivery_note(&discord);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn failure_publication_delivery_failure_preserves_published_original() {
        let discord = FakeDiscord::start().await;
        pending_original(&discord);
        let initial = new_service(&discord);
        publish_vlatai(&discord, &initial, "900000000000000006", 1 << 20).await;
        let published = discord.original().expect("published result");
        let before = discord.requests().len();
        let limited = service_with_policy(&discord, response_policy(240));
        publish_vlatai(&discord, &limited, "900000000000000007", 64).await;
        assert_eq!(request_methods(&discord)[before..], ["GET".to_owned()]);
        assert_eq!(discord.original(), Some(published));
        assert!(discord.private_messages().is_empty());
    }

    // The form budget and the wait for the original message
    // (`ORIGINAL_CREATION_BUDGET`) are deadlines on the Tokio clock. The clock
    // is paused, and Tokio does not advance a paused clock while a blocking
    // call runs, so a stalled runner cannot spend them. The form budget is
    // also the real socket timeout of an attachment fetch, and the paused
    // clock does not stop that timeout. The test service therefore sets the
    // form budget to `TEST_FORM_BUDGET` (60 s). Other Discord calls get the
    // policy deadline (20 s) as their socket timeout (#1312).
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn json_preflight_precedes_delivery_preparation() {
        let sizes = vlatai_delivery_sizes().await;
        let discord = FakeDiscord::start().await;
        pending_original(&discord);
        let limited = service_with_policy(&discord, response_policy(sizes.json - 1));
        publish_vlatai(&discord, &limited, "900000000000000008", 1 << 20).await;
        assert_eq!(request_methods(&discord), ["GET", "GET", "PATCH"]);
        assert!(
            discord
                .original()
                .expect("public refusal")
                .to_string()
                .contains("The generated output exceeds the server limit.")
        );

        let discord = FakeDiscord::start().await;
        pending_original(&discord);
        let initial = new_service(&discord);
        publish_vlatai(&discord, &initial, "900000000000000009", 1 << 20).await;
        let published = discord.original().expect("published result");
        let modal = modal_of(
            initial
                .handle(&component_interaction(
                    "900000000000000010",
                    &published,
                    ACTOR,
                ))
                .await,
        );
        let before = discord.requests().len();
        let limited = service_with_policy(&discord, response_policy(sizes.json - 1));
        limited
            .handle(&submission(
                "900000000000000011",
                &modal,
                &published,
                ACTOR,
                &[("text", json!("mi klama lo zarsi ".repeat(80)))],
            ))
            .await;
        quiet(&discord, &limited).await;
        assert_eq!(
            request_methods(&discord)[before..],
            ["GET".to_owned(), "POST".to_owned()]
        );
        assert_eq!(discord.original(), Some(published));
        let note = discord.private_messages().join("\n");
        assert!(note.contains("Nothing was changed."), "{note}");
        assert!(
            note.contains("The generated output exceeds the server limit."),
            "{note}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn delivery_body_edges_preserve_main_effects() {
        let sizes = vlatai_delivery_sizes().await;
        for (limit, published) in [(sizes.wire, true), (sizes.wire - 1, false)] {
            let discord = FakeDiscord::start().await;
            let pending = pending_original(&discord);
            let service = service_with_policy(&discord, response_policy(limit));
            publish_vlatai(&discord, &service, "900000000000000012", 1 << 20).await;
            if published {
                assert_eq!(request_methods(&discord), ["GET", "GET", "PATCH"]);
                assert!(discord.private_messages().is_empty());
            } else {
                assert_eq!(request_methods(&discord), ["GET", "GET", "POST"]);
                assert_eq!(discord.original(), Some(pending));
                assert_main_delivery_note(&discord);
            }
        }
    }

    #[requires(true)]
    #[ensures(ret.json < ret.wire)]
    async fn settings_edit_delivery_sizes() -> DeliverySizes {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        pending_original(&discord);
        publish_vlatai(&discord, &service, "900000000000000013", 1 << 20).await;
        let published = discord.original().expect("published result");
        let modal = modal_of(
            service
                .handle(&component_interaction(
                    "900000000000000014",
                    &published,
                    ACTOR,
                ))
                .await,
        );
        service
            .handle(&submission(
                "900000000000000015",
                &modal,
                &published,
                ACTOR,
                &[("text", json!("mi klama lo zarsi ".repeat(80)))],
            ))
            .await;
        quiet(&discord, &service).await;
        let (json, wire) = discord
            .wire_sizes()
            .last()
            .copied()
            .expect("edited body size");
        assert!(json < wire, "JSON {json}, whole body {wire}");
        new!(DeliverySizes { json, wire })
    }

    // The form budget and the wait for the original message
    // (`ORIGINAL_CREATION_BUDGET`) are deadlines on the Tokio clock. The clock
    // is paused, and Tokio does not advance a paused clock while a blocking
    // call runs, so a stalled runner cannot spend them. The form budget is
    // also the real socket timeout of an attachment fetch, and the paused
    // clock does not stop that timeout. The test service therefore sets the
    // form budget to `TEST_FORM_BUDGET` (60 s). Other Discord calls get the
    // policy deadline (20 s) as their socket timeout (#1312).
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn settings_edit_delivery_failure_preserves_main_effects() {
        let sizes = settings_edit_delivery_sizes().await;
        let discord = FakeDiscord::start().await;
        pending_original(&discord);
        let initial = new_service(&discord);
        publish_vlatai(&discord, &initial, "900000000000000016", 1 << 20).await;
        let published = discord.original().expect("published result");
        let modal = modal_of(
            initial
                .handle(&component_interaction(
                    "900000000000000017",
                    &published,
                    ACTOR,
                ))
                .await,
        );
        let before = discord.requests().len();
        let limited = service_with_policy(&discord, response_policy(sizes.json));
        limited
            .handle(&submission(
                "900000000000000018",
                &modal,
                &published,
                ACTOR,
                &[("text", json!("mi klama lo zarsi ".repeat(80)))],
            ))
            .await;
        quiet(&discord, &limited).await;
        assert_eq!(
            request_methods(&discord)[before..],
            ["GET".to_owned(), "POST".to_owned()]
        );
        assert_eq!(discord.original(), Some(published));
        assert_main_delivery_note(&discord);
    }

    #[requires(true)]
    #[ensures(ret.json < ret.wire)]
    async fn vlacku_page_delivery_sizes() -> DeliverySizes {
        let discord = FakeDiscord::start().await;
        let policy = crate::ServerPolicy::default();
        let service = service_with_policy(&discord, policy);
        pending_original(&discord);
        service
            .handle(&command(
                "900000000000000019",
                "vlacku",
                vec![option("query", &format!("kla*{}", " ".repeat(1400)))],
            ))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("first page");
        service
            .handle(&page_click("900000000000000020", &first, ACTOR, "Next"))
            .await;
        settle(&discord, &service, 2).await;
        let (json, wire) = discord
            .wire_sizes()
            .last()
            .copied()
            .expect("page body size");
        assert!(json < wire, "JSON {json}, whole body {wire}");
        new!(DeliverySizes { json, wire })
    }

    // The form budget and the wait for the original message
    // (`ORIGINAL_CREATION_BUDGET`) are deadlines on the Tokio clock. The clock
    // is paused, and Tokio does not advance a paused clock while a blocking
    // call runs, so a stalled runner cannot spend them. The form budget is
    // also the real socket timeout of an attachment fetch, and the paused
    // clock does not stop that timeout. The test service therefore sets the
    // form budget to `TEST_FORM_BUDGET` (60 s). Other Discord calls get the
    // policy deadline (20 s) as their socket timeout (#1312).
    #[tokio::test(start_paused = true)]
    #[requires(true)]
    #[ensures(true)]
    async fn page_turn_delivery_failure_preserves_main_effects() {
        let sizes = vlacku_page_delivery_sizes().await;
        let discord = FakeDiscord::start().await;
        let initial_policy = crate::ServerPolicy::default();
        let initial = service_with_policy(&discord, initial_policy);
        pending_original(&discord);
        initial
            .handle(&command(
                "900000000000000021",
                "vlacku",
                vec![option("query", &format!("kla*{}", " ".repeat(1400)))],
            ))
            .await;
        settle(&discord, &initial, 1).await;
        let first = discord.original().expect("first page");
        let before = discord.requests().len();
        let limited = service_with_policy(&discord, response_policy(sizes.json));
        limited
            .handle(&page_click("900000000000000022", &first, ACTOR, "Next"))
            .await;
        quiet(&discord, &limited).await;
        assert_eq!(
            request_methods(&discord)[before..],
            ["GET".to_owned(), "POST".to_owned()]
        );
        assert_eq!(discord.original(), Some(first));
        assert_main_delivery_note(&discord);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn only_the_reader_who_asked_may_turn_the_pages() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("220", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");

        let writes = discord.count("PATCH");
        let response = service
            .handle(&page_click("221", &published, OTHER_ACTOR, "Next"))
            .await;
        assert!(
            ephemeral_text(&response).contains("Only the person who ran this command"),
            "{response:?}"
        );
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "nothing was written");
        assert_eq!(discord.original().expect("a result"), published);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_meaning_search_pages_through_its_ranking_rather_than_one_fetch() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command(
                "280",
                "vlacku",
                vec![option("query", "destination"), option("mode", "meaning")],
            ))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("a result");
        // Meaning search needs the embedding index, which a deployment may not
        // have. Where it is missing the result says so and there is nothing to
        // page; that is the honest outcome and not this test's subject.
        if first.to_string().contains("Meaning search") {
            assert!(
                page_buttons(&first).is_empty(),
                "an unavailable search offers no pages: {first}"
            );
            return;
        }
        assert!(
            first.to_string().contains("1-5"),
            "the first page shows the first five: {first}"
        );

        // A ranking is fetched up to the end of the page being shown, so the
        // pages walk through the ranking rather than stopping at the first
        // fetch. Before this was so, page two held one result and offered
        // nothing further.
        let mut current = first;
        for (step, expected) in ["6-10", "11-15", "16-20"].iter().enumerate() {
            assert!(
                page_buttons(&current)
                    .iter()
                    .any(|(label, _, disabled)| label == "Next" && !disabled),
                "there is another page to turn to: {current}"
            );
            let writes = discord.count("PATCH");
            service
                .handle(&page_click(&format!("28{step}1"), &current, ACTOR, "Next"))
                .await;
            settle(&discord, &service, writes + 1).await;
            current = discord.original().expect("a result");
            assert!(
                current.to_string().contains(expected),
                "page {} shows results {expected}: {current}",
                step + 2
            );
            assert!(
                !current.to_string().contains(&format!("{expected} of ")),
                "a ranking cut to this page is not a count of the results: {current}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_book_meaning_search_pages_through_its_ranking_too() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command(
                "290",
                "cukta",
                vec![option("query", "tanru"), option("mode", "meaning")],
            ))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("a result");
        // As with the dictionary, a deployment without the embedding index
        // says so and has nothing to page.
        if first.to_string().contains("Meaning search") {
            assert!(page_buttons(&first).is_empty(), "{first}");
            return;
        }
        assert!(first.to_string().contains("1-5"), "{first}");

        let writes = discord.count("PATCH");
        service
            .handle(&page_click("291", &first, ACTOR, "Next"))
            .await;
        settle(&discord, &service, writes + 1).await;
        let second = discord.original().expect("a result");
        assert!(
            second.to_string().contains("6-10"),
            "the book's ranking pages on: {second}"
        );
        assert!(
            !second.to_string().contains("6-10 of "),
            "a ranking cut to this page is not a count of the results: {second}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn the_same_page_click_delivered_twice_turns_one_page() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("240", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");

        // Discord may deliver one click more than once. The second delivery is
        // the same turn, so it is acknowledged and does no work of its own.
        let writes = discord.count("PATCH");
        let click = page_click("241", &published, ACTOR, "Next");
        let first = service.handle(&click).await;
        let second = service.handle(&click).await;
        // Both are acknowledged the same way — the page is turned by editing
        // the message, not by answering the click — so what says the work
        // happened once is that the message was written once.
        for response in [&first, &second] {
            assert!(
                matches!(response, InteractionResponse::DeferredUpdateMessage),
                "a page click is acknowledged and answered by the edit: {response:?}"
            );
        }
        settle(&discord, &service, writes + 1).await;
        quiet(&discord, &service).await;
        assert_eq!(
            discord.count("PATCH"),
            writes + 1,
            "one click turned one page, however many times it arrived"
        );
        let turned = discord.original().expect("a result");
        assert!(
            turned.to_string().contains("6-10"),
            "the page was turned once: {turned}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_page_turns_after_a_restart_with_every_cache_gone() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("250", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");

        // Nothing about the published request is held in the process: a new
        // service, with no dedupe record and no memory of the command, turns
        // the page from what the message itself carries.
        let restarted = new_service(&discord);
        let writes = discord.count("PATCH");
        restarted
            .handle(&page_click("251", &published, ACTOR, "Next"))
            .await;
        settle(&discord, &restarted, writes + 1).await;
        let turned = discord.original().expect("a result");
        assert!(
            turned.to_string().contains("6-10"),
            "the second page came from the message alone: {turned}"
        );
        assert!(
            page_buttons(&turned)
                .iter()
                .any(|(label, _, disabled)| label == "Previous" && !disabled),
            "and it can go back again"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn only_the_steps_the_message_offers_are_taken() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("300", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("a result");

        // The first page's Previous is drawn greyed, so the message does not
        // offer it: a click on it anyway writes nothing.
        let writes = discord.count("PATCH");
        let response = service
            .handle(&page_click("301", &first, ACTOR, "Previous"))
            .await;
        assert!(
            ephemeral_text(&response).contains("not one this result offers"),
            "{response:?}"
        );

        // A page this message does not offer — properly written, this
        // revision, the reader who asked — is still not one of its buttons.
        let next = page_buttons(&first)
            .into_iter()
            .find(|(label, _, _)| label == "Next")
            .map(|(_, custom_id, _)| custom_id)
            .expect("a Next button");
        let (head, _) = next.rsplit_once('.').expect("a page control");
        let mut leap = page_click("302", &first, ACTOR, "Next");
        leap["data"]["custom_id"] = json!(format!("{head}.9"));
        let response = service.handle(&leap).await;
        assert!(
            ephemeral_text(&response).contains("not one this result offers"),
            "a page identifier the message never drew is not one of its buttons: {response:?}"
        );
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "nothing was written");
        assert_eq!(discord.original().expect("a result"), first);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_a_button_of_the_message_counts_as_one_it_offers() {
        let message = json!({
            "id": MESSAGE,
            "custom_id": "j1p.1.2",
            "resolved": { "buttons": [{ "type": 2, "custom_id": "j1p.1.9" }] },
            "components": [
                {
                    "type": 9,
                    "components": [{ "type": 10, "content": "a result" }],
                    "accessory": { "type": 2, "custom_id": "j1.gear", "style": 2 }
                },
                {
                    "type": 1,
                    "components": [
                        { "type": 2, "custom_id": "j1p.1.1", "label": "Previous", "disabled": true },
                        { "type": 2, "custom_id": "j1p.1.3", "label": "Next" },
                        { "type": 3, "custom_id": "j1p.1.4", "options": [] }
                    ]
                }
            ]
        });

        // A button of the message, not greyed.
        assert!(DiscordService::message_offers(&message, "j1p.1.3"));
        assert!(DiscordService::message_offers(&message, "j1.gear"));
        // Greyed, so not offered.
        assert!(!DiscordService::message_offers(&message, "j1p.1.1"));
        // A select carrying the identifier is not a button.
        assert!(!DiscordService::message_offers(&message, "j1p.1.4"));
        // The identifier elsewhere in the message is not a component of it.
        assert!(!DiscordService::message_offers(&message, "j1p.1.2"));
        assert!(!DiscordService::message_offers(&message, "j1p.1.9"));
        // Nothing offers nothing.
        assert!(!DiscordService::message_offers(&message, ""));
        assert!(!DiscordService::message_offers(&json!({}), "j1p.1.3"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_greyed_button_and_a_result_without_a_pager_turn_nothing() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("320", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;

        // Walk to the last page, where Next is drawn greyed. Discord will not
        // send that click, but one that arrives anyway asks for a page the
        // message does not offer, whatever its identifier says.
        let mut current = discord.original().expect("a result");
        for step in 0..40 {
            if page_buttons(&current)
                .iter()
                .any(|(label, _, disabled)| label == "Next" && *disabled)
            {
                break;
            }
            let writes = discord.count("PATCH");
            service
                .handle(&page_click(&format!("32{step}1"), &current, ACTOR, "Next"))
                .await;
            settle(&discord, &service, writes + 1).await;
            current = discord.original().expect("a result");
        }
        let writes = discord.count("PATCH");
        let response = service
            .handle(&page_click("330", &current, ACTOR, "Next"))
            .await;
        assert!(
            ephemeral_text(&response).contains("not one this result offers"),
            "a greyed button is not offered: {response:?}"
        );
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "nothing was written");

        // A result that fits one page carries no buttons at all, so a page
        // identifier for it — properly written, this revision, this reader —
        // is not one of its own either.
        *discord.state.original.lock().expect("state") =
            Some(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let writes = discord.count("PATCH");
        service
            .handle(&command("340", "vlacku", vec![option("query", "klama")]))
            .await;
        settle(&discord, &service, writes + 1).await;
        let single = discord.original().expect("a result");
        assert!(
            page_buttons(&single).is_empty(),
            "the fixture must be a single page: {single}"
        );
        let header = RequestHeader::of_message(&single).expect("a header");
        let invented = PageControl {
            from_revision: header.revision,
            target: PageNumber::new(2).expect("page"),
        };
        let mut click = page_click_with_id("341", &single, ACTOR, &invented.encode());
        click["id"] = json!("341");
        let writes = discord.count("PATCH");
        let response = service.handle(&mut click).await;
        assert!(
            ephemeral_text(&response).contains("not one this result offers"),
            "a result with no buttons offers none: {response:?}"
        );
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "nothing was written");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_visible_page_can_turn_before_its_previous_delivery_releases_compute() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let release = Arc::new(tokio::sync::Notify::new());
        *discord.state.held_reply.lock().expect("state") = Some(release.clone());
        discord.plan_writes(&[Reply::AppliedThenHeld]);
        let patch_applied = discord.state.patch_applied.notified();
        service
            .handle(&command("500", "vlacku", vec![option("query", "kla*")]))
            .await;
        wait_for_worker("the applied PATCH", patch_applied).await;
        let first = discord.original().expect("the visible page");
        assert_eq!(
            service.tools.execution.governor.snapshot().compute_active,
            1
        );
        let response = service
            .handle(&page_click("501", &first, ACTOR, "Next"))
            .await;
        assert!(matches!(
            response,
            InteractionResponse::DeferredUpdateMessage
        ));
        assert_eq!(service.recent.active_count(), 2);
        release.notify_one();
        settle(&discord, &service, 2).await;
        let second = discord.original().expect("the next page");
        assert!(second.to_string().contains("6-10"), "{second}");
        assert!(
            discord.private_messages().is_empty(),
            "{:?}",
            discord.requests()
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn two_different_clicks_on_one_result_turn_one_page() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("310", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let first = discord.original().expect("a result");

        // The reader turns to the second page, where both directions are
        // offered and enabled.
        let writes = discord.count("PATCH");
        service
            .handle(&page_click("311", &first, ACTOR, "Next"))
            .await;
        settle(&discord, &service, writes + 1).await;
        let second = discord.original().expect("a result");
        assert!(second.to_string().contains("6-10"), "{second}");

        // Now two different clicks on that same result arrive at once, each a
        // button the message offers. They are different interactions, so
        // neither is a repeat of the other: the first to take the message's
        // lock turns its page, and the second finds the message has moved on
        // and turns nothing.
        let writes = discord.count("PATCH");
        let forward = page_click("312", &second, ACTOR, "Next");
        let back = page_click("313", &second, ACTOR, "Previous");
        let (forward_response, back_response) =
            tokio::join!(service.handle(&forward), service.handle(&back));
        for response in [&forward_response, &back_response] {
            assert!(
                matches!(response, InteractionResponse::DeferredUpdateMessage),
                "both clicks are taken up: {response:?}"
            );
        }
        settle(&discord, &service, writes + 1).await;
        quiet(&discord, &service).await;
        assert_eq!(
            discord.count("PATCH"),
            writes + 1,
            "one of the two clicks wrote, and only one"
        );
        let turned = discord.original().expect("a result");
        let shows = turned.to_string();
        assert!(
            shows.contains("11-15") || shows.contains("1-5"),
            "the page that was turned is one of the two that were asked for: {turned}"
        );
        let told = discord.private_messages().join("\n");
        assert!(
            told.contains("changed while that page was loading"),
            "the click that lost the race is told, privately: {told}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn an_identifier_that_claims_to_be_a_page_button_and_is_not_turns_nothing() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("260", "vlacku", vec![option("query", "kla*")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let real = page_buttons(&published)
            .into_iter()
            .find(|(label, _, _)| label == "Next")
            .map(|(_, custom_id, _)| custom_id)
            .expect("a Next button");

        // The same numbers written differently, and a page that is not a
        // number at all. None of these was written by this build, so none of
        // them is read as an instruction, and none falls through to the gear.
        let (head, page) = real.rsplit_once('.').expect("a page control");
        let writes = discord.count("PATCH");
        for forged in [
            format!("{head}.0{page}"),
            format!("{head}.+{page}"),
            format!("{head}.0"),
            format!("{head}."),
            format!("{head}.{page}."),
        ] {
            let mut click = page_click("270", &published, ACTOR, "Next");
            click["id"] = json!(format!("27{}", forged.len()));
            click["data"]["custom_id"] = json!(forged.clone());
            let response = service.handle(&click).await;
            assert!(
                ephemeral_text(&response).contains("not one this build wrote"),
                "{forged}: {response:?}"
            );
        }
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "nothing was written");
        assert_eq!(discord.original().expect("a result"), published);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_result_that_fits_one_page_offers_no_pager() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        // A parse is one result, never a list.
        service
            .handle(&command("230", "gentufa", vec![option("text", "mi klama")]))
            .await;
        settle(&discord, &service, 1).await;
        assert!(
            page_buttons(&discord.original().expect("a result")).is_empty(),
            "a result with no pages carries no page buttons"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_long_refusal_is_shown_in_part_and_travels_whole() {
        // Fifty malformed records are a short request and a long complaint.
        // The reader needs every complaint to fix the request, so the message
        // shows what fits and carries the rest as a file.
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        let records = (0..50)
            .map(|index| format!("??{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        service
            .handle(&command(
                "160",
                "gimfihi",
                vec![option("sources", &records)],
            ))
            .await;
        settle(&discord, &service, 1).await;

        let message = discord.original().expect("a result");
        let shown = message.to_string();
        assert!(shown.contains("Not run"), "the message says so: {shown}");
        let attachments = message["attachments"]
            .as_array()
            .expect("attachments")
            .iter()
            .filter_map(|attachment| attachment["filename"].as_str())
            .collect::<Vec<_>>();
        assert!(
            attachments.contains(&"jbotci-result.txt"),
            "the whole complaint travels with the message: {attachments:?}"
        );
        let uploaded = discord
            .requests()
            .iter()
            .rev()
            .find(|(what, _)| what.starts_with("PATCH"))
            .and_then(|(_, body)| body.get("jbotci_result").cloned())
            .and_then(|value| value.as_str().map(str::to_owned))
            .expect("the attached result");
        assert!(
            uploaded.contains("??49"),
            "the last complaint survives: {}",
            &uploaded[uploaded.len().saturating_sub(200)..]
        );
        // And the form still reopens on the request that caused it.
        let response = service
            .handle(&component_interaction("161", &message, ACTOR))
            .await;
        assert!(
            matches!(response, InteractionResponse::Modal(_)),
            "{response:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn choosing_the_other_scorer_reranks_the_same_result() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command(
                "180",
                "gimfihi",
                vec![option("sources", "eng:5:go, spa:3:[ir], cmn:4:[t͡ɕʰy]")],
            ))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let classic = published.to_string();
        assert!(
            classic.contains("classic") && classic.contains("gorci"),
            "a result says how it was ranked, and by what: {classic}"
        );

        // The form carries the choice; taking the other one edits the same
        // message, and what comes back is a different ranking rather than the
        // same one relabelled.
        let modal = modal_of(
            service
                .handle(&component_interaction("181", &published, ACTOR))
                .await,
        );
        let writes = discord.count("PATCH");
        service
            .handle(&submission(
                "182",
                &modal,
                &published,
                ACTOR,
                &[("scorer", json!(["phonetic"]))],
            ))
            .await;
        settle(&discord, &service, writes + 1).await;
        let edited = discord.original().expect("an edit").to_string();
        assert!(
            edited.contains("phonetic") && edited.contains("cigro"),
            "the phonetic scorer ranked it: {edited}"
        );
        assert!(
            !edited.contains("gorci"),
            "and the classic ranking is gone: {edited}"
        );

        // The form reopens on what the message now says, and the link that
        // comes with it opens the app on the same scorer.
        let now = discord.original().expect("the edited result");
        let reopened = modal_of(
            service
                .handle(&component_interaction("183", &now, ACTOR))
                .await,
        );
        let chosen = reopened
            .components
            .iter()
            .find_map(|component| match component {
                ModalComponent::Label(labeled) => match &labeled.control {
                    ModalControl::StringSelect(select) if select.custom_id.as_str() == "scorer" => {
                        Some(
                            select
                                .options
                                .iter()
                                .filter(|option| option.default)
                                .map(|option| option.value.clone())
                                .collect::<Vec<_>>(),
                        )
                    }
                    _ => None,
                },
                _ => None,
            })
            .expect("a scorer control");
        assert_eq!(chosen, vec!["phonetic".to_owned()]);
        let ModalComponent::TextDisplay(link) = reopened.components.first() else {
            panic!("the first component is the link");
        };
        assert!(
            link.content.contains("phonetic"),
            "the link opens the app on the same scorer: {}",
            link.content
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_gimfihi_form_from_before_the_scorer_is_refused_and_changes_nothing() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command(
                "190",
                "gimfihi",
                vec![option("sources", "eng:5:go")],
            ))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let before = published.to_string();

        // A form as the previous build wrote one: its identifier carries that
        // build's schema, and its controls are the three it had — sources,
        // preset and candidates — with no scorer among them. The identifier's
        // other fields are the same because the header encoder is unchanged
        // from the base commit; only the schema name moved.
        let modal = modal_of(
            service
                .handle(&component_interaction("191", &published, ACTOR))
                .await,
        );
        let mut older = submission("192", &modal, &published, ACTOR, &[]);
        older["data"]["custom_id"] = json!(modal.custom_id.as_str().replacen("j3m.", "j2m.", 1));
        let controls = older["data"]["components"]
            .as_array()
            .expect("controls")
            .iter()
            .filter(|component| component["component"]["custom_id"] != json!("scorer"))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(controls.len(), 3, "the form that build had");
        older["data"]["components"] = json!(controls);

        let writes = discord.count("PATCH");
        let response = service.handle(&older).await;
        assert!(
            ephemeral_text(&response).contains("came from an older version"),
            "the form is refused with the reopen message: {response:?}"
        );
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "and nothing was written");
        assert_eq!(
            discord.original().expect("a result").to_string(),
            before,
            "the result is exactly as it was"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_long_private_note_stays_within_what_discord_accepts() {
        // The same complaint on an edit is told privately instead, and a
        // note Discord will not accept is no note at all.
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service.handle(&command("170", "gimfihi", Vec::new())).await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let modal = modal_of(
            service
                .handle(&component_interaction("171", &published, ACTOR))
                .await,
        );
        let records = (0..50)
            .map(|index| format!("??{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let writes = discord.count("PATCH");
        service
            .handle(&submission(
                "172",
                &modal,
                &published,
                ACTOR,
                &[("sources", json!(records))],
            ))
            .await;
        quiet(&discord, &service).await;

        assert_eq!(discord.count("PATCH"), writes, "the result is unchanged");
        let notes = discord.private_messages();
        let note = notes.last().expect("a private note");
        assert!(note.contains("Nothing was changed"), "{note}");
        // The fake refuses an oversized note the way Discord does, so getting
        // here proves the bound. What matters beyond that is that nothing was
        // lost: the last of the fifty complaints is in the delivered file.
        let details = discord.private_details();
        let detail = details.last().expect("the whole complaint");
        assert!(
            detail.contains("??49"),
            "the last complaint survives: {}",
            &detail[detail.len().saturating_sub(200)..]
        );
        assert!(
            detail.len() > note.len(),
            "the file carries more than the message shows"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_form_whose_owner_disagrees_with_the_message_changes_nothing() {
        // Both the form's identifier and the message name who asked, and both
        // arrive from Discord. If they disagree, the message is the published
        // one and wins: a form claiming otherwise applies nothing.
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("150", "vlasei", vec![option("text", "mi klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");
        let modal = modal_of(
            service
                .handle(&component_interaction("151", &published, ACTOR))
                .await,
        );

        // The same message as if someone else had published it.
        let gear = gear_of(&published);
        let mut fields = gear.split('.').collect::<Vec<_>>();
        assert_eq!(fields[5], ACTOR, "the header's initiator: {gear}");
        fields[5] = OTHER_ACTOR;
        let theirs = fields.join(".");
        let their_message: Value =
            serde_json::from_str(&published.to_string().replace(&gear, &theirs))
                .expect("a message");
        discord.publish(their_message.clone());

        let writes = discord.count("PATCH");
        let response = service
            .handle(&submission("152", &modal, &their_message, ACTOR, &[]))
            .await;
        assert!(
            ephemeral_text(&response).contains("Only the person who ran this command"),
            "{response:?}"
        );
        quiet(&discord, &service).await;
        assert_eq!(discord.count("PATCH"), writes, "nothing was applied");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_result_recomputed_by_another_build_says_so() {
        // A message published before an upgrade is edited afterwards: the
        // text and any image are the work of a different version than the one
        // the reader was looking at, and the result says so once.
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        service
            .handle(&command("140", "vlasei", vec![option("text", "mi klama")]))
            .await;
        settle(&discord, &service, 1).await;
        let published = discord.original().expect("a result");

        // The same message as an older build would have left it: only its
        // build tag differs, and the tag is outside the source digest.
        let gear = gear_of(&published);
        let mut fields = gear.split('.').collect::<Vec<_>>();
        assert_eq!(fields.len(), 8, "the header fields: {gear}");
        assert_eq!(fields[6], BuildTag::current().as_str());
        fields[6] = "oldbuild";
        let older = fields.join(".");
        let older_message: Value =
            serde_json::from_str(&published.to_string().replace(&gear, &older)).expect("a message");
        discord.publish(older_message.clone());

        let modal = modal_of(
            service
                .handle(&component_interaction("141", &older_message, ACTOR))
                .await,
        );
        let writes = discord.count("PATCH");
        service
            .handle(&submission("142", &modal, &older_message, ACTOR, &[]))
            .await;
        settle(&discord, &service, writes + 1).await;
        let edited = discord.original().expect("a result").to_string();
        assert!(
            edited.contains("Recomputed by a different version"),
            "the reader is told which version made this: {edited}"
        );

        // An ordinary edit of a result from this build says nothing of the
        // kind: the note carries information, so it must be rare.
        let current = discord.original().expect("a result");
        let modal = modal_of(
            service
                .handle(&component_interaction("143", &current, ACTOR))
                .await,
        );
        let writes = discord.count("PATCH");
        service
            .handle(&submission("144", &modal, &current, ACTOR, &[]))
            .await;
        settle(&discord, &service, writes + 1).await;
        let edited = discord.original().expect("a result").to_string();
        assert!(
            !edited.contains("Recomputed by a different version"),
            "no version note on an ordinary edit: {edited}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn a_replay_that_cannot_read_the_message_writes_nothing() {
        // A redelivered command re-checks the message immediately before
        // writing. When that check cannot be made at all, whether a result is
        // already published is unknown, and writing would risk replacing an
        // edited result with the command's defaults.
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        discord.publish(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
        discord.plan_reads(&[Reply::Ok, Reply::Failed]);
        service
            .handle(&command("120", "vlasei", vec![option("text", "mi klama")]))
            .await;
        quiet(&discord, &service).await;

        assert_eq!(discord.count("PATCH"), 0, "nothing was written");
        let complaint = discord.private_messages().join("\n");
        assert!(
            complaint.contains("nothing was written"),
            "the reader is told why: {complaint}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_write_that_outlives_its_caller_keeps_the_message_locked() {
        // The message lock belongs to the work that writes.
        // The caller can stop waiting.
        // The lock stays until the closure returns.
        let runtime = paused_runtime();
        block_on_hang_guard(runtime, async {
            let locks = Arc::new(MessageLocks::new(4, 4));
            let governor = WorkGovernor::new(Default::default());
            let recent = Arc::new(RecentInteractions::new(4));
            let message = Snowflake::parse(MESSAGE).expect("snowflake");
            let Admission::First(ticket) = recent.admit(&message) else {
                panic!("first delivery");
            };
            let guard = locks
                .acquire(&message, Instant::now() + Duration::from_secs(5))
                .await
                .expect("the lock");
            let keepalive: WorkKeepalive = Arc::new(Retained {
                _ticket: Arc::new(ticket),
                _guard: guard,
            });
            let (start_tx, start_rx) = oneshot::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let deadline = Instant::now() + Duration::from_secs(1);
            let held = keepalive.clone();
            let outcome = tokio::spawn(async move {
                governor
                    .run_fetch_keeping(deadline, Some(held), move |_cancellation| {
                        start_tx
                            .send(())
                            .expect("the test waits for the worker start");
                        release_rx.recv().expect("the test releases the write");
                    })
                    .await
            });
            wait_for_worker("the write to start", start_rx)
                .await
                .expect("the write starts before the deadline");
            tokio::time::advance(Duration::from_secs(2)).await;
            assert!(
                matches!(
                    join_ready(
                        outcome,
                        "the write caller parked instead of returning TimedOut",
                    )
                    .await,
                    Err(WorkError::TimedOut {
                        lane: WorkLane::Fetch
                    })
                ),
                "the caller stopped waiting for the write"
            );
            drop(keepalive);
            let locks_for_probe = Arc::clone(&locks);
            let message_for_probe = message.clone();
            assert!(
                join_ready(
                    tokio::spawn(async move {
                        locks_for_probe
                            .acquire(&message_for_probe, Instant::now())
                            .await
                    }),
                    "the held message lock parked instead of returning an error",
                )
                .await
                .is_err(),
                "no later edit may enter while the write is in flight"
            );
            release_tx
                .send(())
                .expect("the write is waiting for release");
            drain_blocking_thread().await;
            assert!(
                locks
                    .acquire(&message, Instant::now() + Duration::from_secs(5))
                    .await
                    .is_ok(),
                "the message is free once the work really settles"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_delivery_stands_until_its_work_really_ends() {
        // The caller can stop waiting.
        // The delivery ticket stays until the closure returns.
        // The worker blocks on a channel until the test has read that fact.
        // A late flag fails the test.
        let runtime = paused_runtime();
        block_on_hang_guard(runtime, async {
            let recent = Arc::new(RecentInteractions::new(4));
            let governor = WorkGovernor::new(Default::default());
            let id = Snowflake::parse("123456789012345678").expect("snowflake");
            let Admission::First(ticket) = recent.admit(&id) else {
                panic!("the first delivery");
            };
            let ticket = Arc::new(ticket);
            let keepalive: WorkKeepalive = ticket.clone();
            let (start_tx, start_rx) = oneshot::channel();
            let (check_tx, check_rx) = mpsc::channel();
            let (flag_tx, flag_rx) = oneshot::channel();
            let deadline = Instant::now() + Duration::from_secs(1);
            let timed_out = tokio::spawn(async move {
                governor
                    .run_compute_keeping(deadline, Some(keepalive), move |cancellation| {
                        start_tx
                            .send(())
                            .expect("the test waits for the worker start");
                        check_rx.recv().expect("the test asks for the flag");
                        flag_tx
                            .send(cancellation.is_cancelled())
                            .expect("the test reads the flag");
                        "done"
                    })
                    .await
            });
            wait_for_worker("the work to start", start_rx)
                .await
                .expect("the work starts before the deadline");
            tokio::time::advance(Duration::from_secs(2)).await;
            assert!(
                matches!(
                    join_ready(
                        timed_out,
                        "the delivery caller parked instead of returning TimedOut",
                    )
                    .await,
                    Err(WorkError::TimedOut {
                        lane: WorkLane::Compute
                    })
                ),
                "the caller gave up"
            );
            drop(ticket);
            assert_eq!(
                recent.active_count(),
                1,
                "the delivery still stands while its work runs"
            );
            assert!(
                matches!(recent.admit(&id), Admission::Duplicate),
                "a redelivery does not start the work again"
            );
            check_tx
                .send(())
                .expect("the worker is waiting for the flag check");
            assert!(
                flag_rx.await.expect("the worker sends the flag"),
                "the flag is set before the worker returns the permit"
            );
            drain_blocking_thread().await;
            assert_eq!(
                recent.active_count(),
                0,
                "and it settles when the work ends"
            );
        });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[requires(true)]
    #[ensures(true)]
    async fn every_tool_publishes_a_result_with_a_working_form() {
        let discord = FakeDiscord::start().await;
        let service = new_service(&discord);
        for (index, (tool, options)) in [
            (DiscordTool::Gentufa, vec![option("text", "mi klama")]),
            (DiscordTool::Vlasei, vec![option("text", "mi klama")]),
            (DiscordTool::Vlatai, vec![option("text", "klama")]),
            (DiscordTool::Vlacku, vec![option("query", "klama")]),
            (
                DiscordTool::Cukta,
                vec![option("query", "tanru"), option("mode", "word")],
            ),
            (DiscordTool::Jvozba, vec![option("parts", "klama bajra")]),
            (DiscordTool::Gimfihi, vec![option("sources", "eng:5:go")]),
        ]
        .into_iter()
        .enumerate()
        {
            *discord.state.original.lock().expect("state") =
                Some(json!({ "id": MESSAGE, "components": [], "attachments": [] }));
            let writes = discord.count("PATCH");
            service
                .handle(&command(&format!("2{index}0"), tool.name(), options))
                .await;
            settle(&discord, &service, writes + 1).await;
            let published = discord.original().expect("a result");
            assert!(
                gear_of(&published).starts_with(&format!("j1.{}", tool.code())),
                "{tool}: {}",
                gear_of(&published)
            );
            let modal = modal_of(
                service
                    .handle(&component_interaction(
                        &format!("2{index}1"),
                        &published,
                        ACTOR,
                    ))
                    .await,
            );
            assert_eq!(
                modal.components.first().is_text_display(),
                tool.has_web_page(),
                "{tool}: the link is there exactly when the tool has a page"
            );
            let writes = discord.count("PATCH");
            let response = service
                .handle(&submission(
                    &format!("2{index}2"),
                    &modal,
                    &published,
                    ACTOR,
                    &[],
                ))
                .await;
            assert!(
                matches!(response, InteractionResponse::DeferredUpdateMessage),
                "{tool}: {response:?}"
            );
            settle(&discord, &service, writes + 1).await;
            assert!(
                gear_of(&discord.original().expect("an edit")).contains(".2."),
                "{tool}: the revision moved"
            );
        }
    }
}
