use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

const RESULTS_CHANGED_MESSAGE: &str = "Results changed. Search again.";

#[invariant(::Effective(key) => !key.is_empty())]
#[invariant(::Independent => true)]
#[invariant(::Discovering => true)]
#[derive(Clone, Debug, PartialEq, Eq)]
enum SearchModel {
    Independent,
    Discovering,
    Effective(String),
}

#[requires(true)]
#[ensures(true)]
fn needs_hits(input: &WebRoute) -> bool {
    match input {
        WebRoute::Vlacku(s) => s.mode == VlackuWebMode::Meaning && !s.query.trim().is_empty(),
        WebRoute::Cukta(s) => {
            matches!(&s.view, CuktaWebView::Search(q) if q.mode == CuktaWebMode::Meaning && !q.query.trim().is_empty())
        }
        _ => false,
    }
}

#[invariant(*visit > 0 && *generation > 0)]
#[invariant(needs_hits(input) == !matches!(model.as_data(), data!(SearchModel::Independent)))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct ListKey {
    visit: u64,
    generation: u64,
    input: WebRoute,
    model: SearchModel,
}

#[invariant(::Failed { reason, .. } => !reason.is_empty())]
#[invariant(::Hits => true)]
#[invariant(::Page => true)]
#[invariant(::Displayed => true)]
#[derive(Clone, Debug, PartialEq, Eq)]
enum ListStage {
    Hits,
    Page,
    Displayed,
    Failed { reason: String, reportable: bool },
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|next| next != base))]
fn larger_page(base: &WebRoute) -> Option<WebRoute> {
    let target = match base {
        WebRoute::Vlacku(s) if s.count < VLACKU_WEB_MAX_COUNT => {
            WebRoute::Vlacku(vlacku_load_more_state(s))
        }
        WebRoute::Gimfihi(s) if s.count < GIMFIHI_MAX_COUNT => {
            WebRoute::Gimfihi(gimfihi_load_more_state(s))
        }
        WebRoute::Cukta(s) => {
            let CuktaWebView::Search(q) = &s.view else {
                return None;
            };
            if q.count >= CUKTA_WEB_MAX_COUNT {
                return None;
            }
            let mut next = q.clone();
            next.count = next.count.saturating_mul(2).clamp(1, CUKTA_WEB_MAX_COUNT);
            WebRoute::Cukta(CuktaWebState {
                view: CuktaWebView::Search(next),
            })
        }
        _ => return None,
    };
    Some(target)
}

#[invariant(*id > 0)]
#[invariant(!matches!(stage.as_data(), data!(ListStage::Hits)) || needs_hits(&key.input))]
#[invariant(!matches!(stage.as_data(), data!(ListStage::Failed { .. })) || *expand)]
#[invariant(!matches!(stage.as_data(), data!(ListStage::Displayed)) || !*expand)]
#[derive(Clone, Debug, PartialEq, Eq)]
struct ListRequest {
    id: u64,
    key: Rc<ListKey>,
    expand: bool,
    stage: ListStage,
}

impl ListRequest {
    #[requires(true)]
    #[ensures(ret == (self.expand && matches!(self.stage.as_data(), data!(ListStage::Hits) | data!(ListStage::Page))))]
    fn pending(&self) -> bool {
        self.expand && !matches!(self.stage.as_data(), data!(ListStage::Failed { .. }))
    }

    #[requires(true)]
    #[ensures(ret -> self.key.as_ref() == live)]
    fn accepts(&self, live: &ListKey, sent: &Self) -> bool {
        self.key.as_ref() == live
            && self == sent
            && matches!(
                self.stage.as_data(),
                data!(ListStage::Hits) | data!(ListStage::Page)
            )
    }
}

/// The shell keeps these handles together. Only the transition below
/// can publish a worker reply or a cached result.
#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct ListOwner {
    model: Memo<SearchModel>,
    live: Memo<Option<Rc<ListKey>>>,
    current: Signal<Option<ListRequest>>,
    path: Signal<String>,
    settings: Signal<EmbeddingSettingsState>,
    activity: Signal<AsyncActivityState>,
    search: Signal<Option<LatestAsyncTask>>,
    page: Signal<Option<LatestAsyncTask>>,
    sent: Signal<Option<WebComputeRequest>>,
    dictionary: Signal<VlackuWebState>,
    dictionary_draft: Signal<VlackuDraftState>,
    words: Signal<VlackuAsyncResultState>,
    book: Signal<CuktaWebState>,
    book_draft: Signal<CuktaWebState>,
    chapter: Signal<CuktaAsyncPageState>,
    generation: Signal<GimfihiWebState>,
    candidates: Signal<GimfihiAsyncResultState>,
    cache: Signal<BTreeMap<String, GimfihiAsyncResultState>>,
}

/// Count writes, including a second submission of the same value.
/// Dioxus can recompute a memo both on read and in its queued task.
/// A recomputation must never create a new request.
#[requires(true)]
#[ensures(ret.load(Ordering::Relaxed) > 0)]
fn use_revision(subscribe: impl FnOnce()) -> Arc<AtomicU64> {
    use_hook(|| {
        let revision = Arc::new(AtomicU64::new(1));
        let writer = revision.clone();
        let context = dioxus::core::ReactiveContext::new_with_callback(
            move || {
                writer.fetch_add(1, Ordering::Relaxed);
            },
            dioxus::core::current_scope_id(),
            std::panic::Location::caller(),
        );
        context.run_in(subscribe);
        revision
    })
}

#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(super) fn use_list_owner(
    route: Signal<AppRoute>,
    path: &str,
    settings: Signal<EmbeddingSettingsState>,
    activity: Signal<AsyncActivityState>,
    dictionary: Signal<VlackuWebState>,
    dictionary_draft: Signal<VlackuDraftState>,
    words: Signal<VlackuAsyncResultState>,
    book: Signal<CuktaWebState>,
    book_draft: Signal<CuktaWebState>,
    chapter: Signal<CuktaAsyncPageState>,
    generation: Signal<GimfihiWebState>,
    candidates: Signal<GimfihiAsyncResultState>,
) -> ListOwner {
    let visits = use_revision(move || {
        drop(route.read());
        drop(dictionary.read());
        drop(book.read());
        drop(generation.read());
    });
    let model = use_memo(move || {
        let state = settings.read();
        state
            .webgpu_available
            .map_or(new!(SearchModel::Discovering), |_| {
                new!(SearchModel::Effective(state.effective_model_key.clone()))
            })
    });
    let model_changes = use_revision(move || drop(model.read()));
    let live = use_memo(move || {
        let input = match *route.read() {
            AppRoute::Vlacku => WebRoute::Vlacku(dictionary.read().clone()),
            AppRoute::Cukta => WebRoute::Cukta(book.read().clone()),
            AppRoute::Gimfihi => WebRoute::Gimfihi(generation.read().clone()),
            _ => return None,
        };
        let visit = visits.load(Ordering::Relaxed);
        let mut generation = visit;
        let model = if needs_hits(&input) {
            let current = model.read().clone();
            generation += model_changes.load(Ordering::Relaxed);
            current
        } else {
            new!(SearchModel::Independent)
        };
        Some(Rc::new(new!(ListKey {
            visit,
            generation,
            input,
            model
        })))
    });
    ListOwner {
        live,
        model,
        current: use_signal(|| None),
        path: use_signal(|| path.to_owned()),
        settings,
        activity,
        search: use_signal(|| None),
        page: use_signal(|| None),
        sent: use_signal(|| None),
        dictionary,
        dictionary_draft,
        words,
        book,
        book_draft,
        chapter,
        generation,
        candidates,
        cache: use_signal(BTreeMap::new),
    }
}

impl ListOwner {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn sync(mut self) {
        let live = self.key();
        let previous = self.current.peek().clone();
        if previous.as_ref().map(|r| &r.key) == live.as_ref() {
            return;
        }
        if let Some(old) = &previous {
            let discovery = live.as_ref().is_some_and(|key| {
                key.visit == old.key.visit && old.key.model == new!(SearchModel::Discovering)
            });
            if !discovery {
                cancel_latest_task(self.search);
                cancel_latest_task(self.page);
                self.sent.set(None);
                match &old.key.input {
                    WebRoute::Vlacku(_) => {
                        cancel_compute_channel(COMPUTE_CHANNEL_VLACKU);
                        cancel_embedding_channel(EMBEDDING_CHANNEL_VLACKU_SEMANTIC);
                    }
                    WebRoute::Cukta(_) => {
                        cancel_compute_channel(COMPUTE_CHANNEL_CUKTA);
                        cancel_embedding_channel(EMBEDDING_CHANNEL_CUKTA_SEMANTIC);
                        if !matches!(
                            live.as_deref().map(|key| &key.input),
                            Some(WebRoute::Cukta(_))
                        ) {
                            self.chapter.write().state = None;
                        }
                    }
                    _ => cancel_compute_channel(COMPUTE_CHANNEL_GIMFIHI),
                }
            }
        }
        if let Some(key) = live {
            self.start(key, false);
        } else {
            self.current.set(None);
        }
    }

    #[requires(!expand || larger_page(&key.input).is_some())]
    #[ensures(true)]
    fn start(mut self, key: Rc<ListKey>, expand: bool) {
        let previous = self.current.peek().clone();
        let discovery = previous.as_ref().is_some_and(|old| {
            old.key.visit == key.visit && old.key.model == new!(SearchModel::Discovering)
        });
        let id = previous
            .as_ref()
            .map_or(1, |r| r.id + u64::from(!discovery));
        let stage = if needs_hits(&key.input) {
            new!(ListStage::Hits)
        } else {
            new!(ListStage::Page)
        };
        let req = new!(ListRequest {
            id,
            key: key.clone(),
            expand,
            stage
        });
        self.current.set(Some(req.clone()));
        let target = if expand {
            larger_page(&key.input).unwrap()
        } else {
            key.input.clone()
        };
        let path = self.path.peek().clone();
        let setup = self.settings.peek().phase.is_setup();
        match target {
            WebRoute::Vlacku(state) => {
                if !expand {
                    self.words.with_mut(|page| {
                        if needs_hits(&key.input) {
                            apply_vlacku_semantic_pending_page(
                                page,
                                &path,
                                &state,
                                &VlackuSemanticResultState::default(),
                            );
                        } else {
                            page.loading = true;
                            page.error = None;
                            page.state = Some(state.clone());
                        }
                    });
                }
                match key.model.as_data() {
                    data!(SearchModel::Effective(model)) => {
                        let model = model.clone();
                        let reply = self.receiver(
                            req,
                            false,
                            move |owner, r, loaded: VlackuSemanticResultState| {
                                if !owner.search_error(
                                    &r,
                                    loaded.failed,
                                    loaded.reportable,
                                    loaded.message.as_deref(),
                                ) {
                                    let request = vlacku_compute_request(
                                        &path,
                                        loaded.state.as_ref().unwrap(),
                                        &loaded,
                                    );
                                    owner.compute(r, request, loaded.failed, loaded.reportable);
                                }
                            },
                        );
                        spawn_latest_tracked(
                            self.search,
                            self.activity,
                            AsyncTaskKind::Vlacku,
                            async move {
                                reply(load_vlacku_semantic_result(state, &model, setup).await);
                            },
                        );
                    }
                    data!(SearchModel::Independent) => self.compute(
                        req,
                        vlacku_compute_request(
                            &path,
                            &state,
                            &VlackuSemanticResultState::default(),
                        ),
                        false,
                        false,
                    ),
                    data!(SearchModel::Discovering) => {}
                }
            }
            WebRoute::Cukta(state) => {
                let pending = needs_hits(&key.input);
                if !expand && !discovery {
                    let shown = matches!(&self.chapter.peek().page.page_kind, CuktaPageKind::Search{results,..} if !results.is_empty());
                    self.chapter.with_mut(|page| {
                        page.loading = !pending || !shown;
                        page.semantic_loading = pending;
                        page.semantic_failed = false;
                        page.semantic_reportable = false;
                        page.error = None;
                    });
                    if pending && !shown {
                        let controls = cukta_compute_request(
                            &path,
                            &state,
                            &CuktaSemanticResultState::default(),
                        );
                        self.compute(req.clone(), controls.request.clone(), false, false);
                    }
                }
                match key.model.as_data() {
                    data!(SearchModel::Effective(model)) => {
                        let model = model.clone();
                        let CuktaWebView::Search(query) = state.view.clone() else {
                            unreachable!()
                        };
                        let reply = self.receiver(
                            req,
                            false,
                            move |owner, r, loaded: CuktaSemanticResultState| {
                                if !owner.search_error(
                                    &r,
                                    loaded.failed,
                                    loaded.reportable,
                                    loaded.message.as_deref(),
                                ) {
                                    let data!(CuktaComputePage {
                                        request,
                                        semantic_failed
                                    }) = cukta_compute_request(&path, &state, &loaded).into_data();
                                    owner.compute(r, request, semantic_failed, loaded.reportable);
                                }
                            },
                        );
                        spawn_latest_tracked(
                            self.search,
                            self.activity,
                            AsyncTaskKind::Cukta,
                            async move {
                                reply(load_cukta_semantic_result(query, &model, setup).await);
                            },
                        );
                    }
                    data!(SearchModel::Independent) => self.compute(
                        req,
                        cukta_compute_request(&path, &state, &CuktaSemanticResultState::default())
                            .request
                            .clone(),
                        false,
                        false,
                    ),
                    data!(SearchModel::Discovering) => {}
                }
            }
            WebRoute::Gimfihi(state) => {
                let cache_key = gimfihi_generation_cache_key(&state);
                let cached = self
                    .cache
                    .peek()
                    .get(&cache_key)
                    .cloned()
                    .and_then(|raw| gimfihi_cached_result_for_state(&path, &state, raw));
                if let Some(page) = cached {
                    self.receiver(req, false, |owner, r, page| {
                        owner.publish_candidates(r, page, false)
                    })(page);
                } else if !gimfihi_state_has_any_source_word(&state) {
                    self.receiver(req, false, |owner, r, page| {
                        owner.publish_candidates(r, page, false)
                    })(gimfihi_idle_result_state(&state));
                } else {
                    if !expand {
                        let mut page = gimfihi_idle_result_state(&state);
                        page.loading = true;
                        self.candidates.set(page);
                    }
                    self.compute(
                        req,
                        WebComputeRequest::GimfihiPage {
                            base_path: path,
                            state,
                        },
                        false,
                        false,
                    );
                }
            }
            _ => unreachable!(),
        }
    }

    /// Capture the ticket before dispatch. Tasks can only deliver a value.
    #[requires(true)]
    #[ensures(true)]
    fn receiver<T>(
        self,
        sent: ListRequest,
        controls: bool,
        apply: impl FnOnce(Self, ListRequest, T),
    ) -> impl FnOnce(T) {
        move |value| {
            let Some(live) = self.key() else { return };
            let current = self.current.peek().clone();
            // The controls page belongs to the visit. It contains no hits and
            // can stay open while the first model becomes known.
            let sent = if controls
                && sent.key.visit == live.visit
                && sent.key.input == live.input
                && sent.key.model == new!(SearchModel::Discovering)
            {
                sent.with_data(data! {key: live.clone()})
            } else {
                sent
            };
            if current.as_ref().is_some_and(|r| r.accepts(&live, &sent)) {
                apply(self, sent, value);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn search_error(
        mut self,
        req: &ListRequest,
        failed: bool,
        reportable: bool,
        message: Option<&str>,
    ) -> bool {
        if req.expand && failed {
            let reason = message
                .filter(|message| !message.is_empty())
                .unwrap_or("Search failed.")
                .to_owned();
            self.current.set(Some(req.clone().with_data(
                data! { stage: new!(ListStage::Failed { reason, reportable }) },
            )));
            return true;
        }
        false
    }

    #[requires(true)]
    #[ensures(true)]
    fn compute(
        mut self,
        mut req: ListRequest,
        request: WebComputeRequest,
        failed: bool,
        reportable: bool,
    ) {
        let controls = matches!(
            request,
            WebComputeRequest::CuktaSemanticPage { loading: true, .. }
        );
        if !controls {
            req = req.with_data(data! {stage: new!(ListStage::Page)});
            self.current.set(Some(req.clone()));
        }
        if compute_request_is_open(self.page, self.sent, &request) {
            return;
        }
        let (channel, kind) = match &req.key.input {
            WebRoute::Vlacku(_) => (COMPUTE_CHANNEL_VLACKU, AsyncTaskKind::Vlacku),
            WebRoute::Cukta(_) => (COMPUTE_CHANNEL_CUKTA, AsyncTaskKind::Cukta),
            _ => (COMPUTE_CHANNEL_GIMFIHI, AsyncTaskKind::Gimfihi),
        };
        self.sent.set(Some(request.clone()));
        cancel_compute_channel(channel);
        let reply = self.receiver(req, controls, move |owner, r, response| {
            owner.publish(r, response, failed, reportable, controls)
        });
        spawn_latest_tracked(self.page, self.activity, kind, async move {
            reply(compute_request(channel, request).await);
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn error(mut self, req: ListRequest, reason: String) {
        if req.expand {
            let reason = if reason.is_empty() {
                "Request failed.".to_owned()
            } else {
                reason
            };
            self.current.set(Some(req.with_data(
                data! {stage: new!(ListStage::Failed { reason, reportable: true })},
            )));
            return;
        }
        match &req.key.input {
            WebRoute::Vlacku(state) => self.words.set(vlacku_async_error_state(state, &reason)),
            WebRoute::Cukta(state) => self
                .chapter
                .set(cukta_async_error_state(state.clone(), &reason)),
            WebRoute::Gimfihi(state) => self
                .candidates
                .set(gimfihi_async_error_state(state, &reason)),
            _ => unreachable!(),
        }
        self.complete(req);
    }

    #[requires(true)]
    #[ensures(true)]
    fn publish(
        mut self,
        req: ListRequest,
        response: Result<WebComputeResponse, String>,
        semantic_failed: bool,
        semantic_reportable: bool,
        controls: bool,
    ) {
        let response = match response {
            Ok(response) => response,
            Err(reason) => {
                if controls {
                    if let WebRoute::Cukta(state) = &req.key.input {
                        self.chapter
                            .set(cukta_async_error_state(state.clone(), &reason));
                    }
                    return;
                }
                return self.error(req, reason);
            }
        };
        let target = if req.expand {
            larger_page(&req.key.input).unwrap()
        } else {
            req.key.input.clone()
        };
        match (target, response) {
            (WebRoute::Vlacku(state), WebComputeResponse::VlackuPage { mut result, meta }) => {
                if req.expand {
                    if let Some(message) = result.errors.first() {
                        return self.error(req, message.clone());
                    }
                    let shown = self.words.peek();
                    let old = &shown.result.cards;
                    if !vlacku_expansion_keeps_prefix(old, &result.cards) {
                        return self.error(req, RESULTS_CHANGED_MESSAGE.to_owned());
                    }
                    let mut raw = result.into_data();
                    raw.cards[..old.len()].clone_from_slice(old);
                    result = VlackuWebResult::from_data(raw);
                }
                self.words.set(VlackuAsyncResultState {
                    state: Some(state.clone()),
                    result,
                    meta: Some(meta),
                    loading: false,
                    semantic_failed,
                    semantic_reportable,
                    error: None,
                });
                if req.expand {
                    if matches!(&req.key.input,WebRoute::Vlacku(base) if self.dictionary_draft.peek().web_state()==*base)
                    {
                        self.dictionary_draft.write().apply_state(state.clone());
                    }
                    self.dictionary.set(state);
                }
                schedule_vlacku_jvozba_pane_metrics_sync();
            }
            (WebRoute::Cukta(state), WebComputeResponse::CuktaPage { mut page, meta }) => {
                if req.expand {
                    let shown = self.chapter.peek();
                    let mut raw = page.into_data();
                    if let CuktaPageKind::Error { message } = raw.page_kind {
                        return self.error(req, message);
                    }
                    let (
                        CuktaPageKind::Search { results: old, .. },
                        CuktaPageKind::Search { results, .. },
                    ) = (&shown.page.page_kind, &mut raw.page_kind)
                    else {
                        return self.error(req, RESULTS_CHANGED_MESSAGE.to_owned());
                    };
                    if !cukta_expansion_keeps_prefix(old, results) {
                        return self.error(req, RESULTS_CHANGED_MESSAGE.to_owned());
                    }
                    results[..old.len()].clone_from_slice(old);
                    page = CuktaPageData::from_data(raw);
                }
                self.chapter.set(CuktaAsyncPageState {
                    state: Some(state.clone()),
                    page,
                    meta: Some(meta),
                    loading: false,
                    semantic_loading: controls,
                    semantic_failed,
                    semantic_reportable,
                    error: None,
                });
                if controls {
                    return;
                }
                if req.expand {
                    if matches!(&req.key.input,WebRoute::Cukta(base) if *self.book_draft.peek()==*base)
                    {
                        self.book_draft.set(state.clone());
                    }
                    self.book.set(state);
                }
            }
            (WebRoute::Gimfihi(state), WebComputeResponse::GimfihiPage { result, meta }) => {
                return self.publish_candidates(
                    req,
                    GimfihiAsyncResultState {
                        state: Some(state),
                        result,
                        meta: Some(meta),
                        loading: false,
                        error: None,
                    },
                    true,
                );
            }
            _ => return self.error(req, "Unexpected page response.".to_owned()),
        }
        self.complete(req);
    }

    #[requires(page.state.is_some())]
    #[ensures(true)]
    fn publish_candidates(
        mut self,
        req: ListRequest,
        mut page: GimfihiAsyncResultState,
        cache: bool,
    ) {
        let state = page.state.as_ref().unwrap().clone();
        if cache && page.result.output.is_some() {
            self.cache.with_mut(|entries| {
                entries.insert(gimfihi_generation_cache_key(&state), page.clone());
                while entries.len() > 16 {
                    entries.pop_first();
                }
            });
        }
        if req.expand {
            if let Some(message) = page.result.errors.first() {
                return self.error(req, message.clone());
            }
            let shown = self.candidates.peek();
            let Some(output) = &mut page.result.output else {
                return self.error(req, RESULTS_CHANGED_MESSAGE.to_owned());
            };
            let Some(merged) =
                shown.result.output.as_ref().and_then(|old| {
                    gimfihi_expanded_candidates(&old.candidates, &output.candidates)
                })
            else {
                return self.error(req, RESULTS_CHANGED_MESSAGE.to_owned());
            };
            output.candidates = merged;
            self.generation.set(state);
        }
        self.candidates.set(page);
        self.complete(req);
    }

    #[requires(true)]
    #[ensures(true)]
    fn complete(mut self, req: ListRequest) {
        let key = self.key().unwrap();
        self.current.set(Some(req.with_data(
            data! { key: key, expand: false, stage: new!(ListStage::Displayed) },
        )));
    }
}

impl ListOwner {
    // Memo reads force dirty inputs to refresh before a click or a reply.
    #[requires(true)]
    #[ensures(true)]
    fn key(self) -> Option<Rc<ListKey>> {
        drop(self.model.read());
        self.live.read().clone()
    }

    #[requires(true)]
    #[ensures(true)]
    fn more(self, key: &ListKey) -> bool {
        (match &key.input {
            WebRoute::Vlacku(_) => self.words.peek().result.has_more,
            WebRoute::Cukta(_) => matches!(
                &self.chapter.peek().page.page_kind,
                CuktaPageKind::Search { has_more: true, .. }
            ),
            WebRoute::Gimfihi(state) => self
                .candidates
                .peek()
                .result
                .output
                .as_ref()
                .is_some_and(|output| state.count < output.filtered_count),
            _ => false,
        }) && larger_page(&key.input).is_some()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn control(self) -> LoadMore {
        let Some(key) = self.key() else {
            return LoadMore::default();
        };
        let current = self.current.read();
        let Some(request) = current.as_ref().filter(|r| r.key == key) else {
            return LoadMore::default();
        };
        if !request.expand && request.stage != new!(ListStage::Displayed) {
            return LoadMore::default();
        }
        let guard_key = key.clone();
        new!(LoadMore {
            guard: Some(Rc::new(move || {
                let live = self.key()?;
                let current = self.current.peek();
                let r = current.as_ref()?;
                (live == guard_key
                    && r.key == live
                    && !r.pending()
                    && (r.expand || r.stage == new!(ListStage::Displayed)))
                .then_some(self)
            })),
            pending: request.pending(),
            failure: match request.stage.as_data() {
                data!(ListStage::Failed { reason, .. }) => Some(reason.clone()),
                _ => None,
            },
            failure_report: match request.stage.as_data() {
                data!(ListStage::Failed {
                    reason,
                    reportable: true
                }) => {
                    let failed_route =
                        larger_page(&key.input).expect("a failed expansion has a larger page");
                    let (_tab, text) = match &failed_route {
                        WebRoute::Vlacku(state) => ("Dictionary", state.query.clone()),
                        WebRoute::Cukta(state) => (
                            "Book",
                            match &state.view {
                                CuktaWebView::Search(search) => search.query.clone(),
                                CuktaWebView::Section { reference } => reference.clone(),
                                CuktaWebView::Index => String::new(),
                            },
                        ),
                        WebRoute::Gimfihi(state) => (
                            "Gismu making",
                            state
                                .sources
                                .iter()
                                .map(|source| source.word.as_str())
                                .collect::<Vec<_>>()
                                .join("\n"),
                        ),
                        _ => unreachable!(),
                    };
                    Some(new!(struct super::problem_report::ProblemReport {
                        version: super::problem_report::version(),
                        browser: super::problem_report::browser_name(),
                        page: Some(super::problem_report::page_address(&self.path.read(), &failed_route)),
                        error: Some(reason.clone()),
                        text: Some(text),
                    }))
                }
                _ => None,
            },
        })
    }
}

#[invariant(!(self.pending && self.failure.is_some()))]
#[derive(Clone, Default)]
pub(super) struct LoadMore {
    guard: Option<Rc<dyn Fn() -> Option<ListOwner>>>,
    pending: bool,
    failure: Option<String>,
    failure_report: Option<super::problem_report::ProblemReport>,
}

impl LoadMore {
    /// The owner supplies a guard for every displayed list, even at the
    /// last page and while an expansion waits or shows an error.
    #[requires(true)]
    #[ensures(ret == self.guard.is_none())]
    pub(super) fn waiting_for_replacement(&self) -> bool {
        self.guard.is_none()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn select(&self, word: &str) {
        if let Some(mut owner) = self.guard.as_ref().and_then(|guard| guard()) {
            let next = gimfihi_state_with_highlight(&owner.generation.peek(), word);
            owner.generation.set(next);
            // Project the cached result before the next draw.
            owner.sync();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn append(self, children: &mut Vec<PageFindNode>, has_more: bool) {
        let Some(guard) = self.guard.clone().filter(|_| has_more) else {
            return;
        };
        let pending = self.pending;
        children.push(page_find_wrap(
            page_find_text("Load more"),
            move |children| {
                let guard = guard.clone();
                rsx! {
                    div { class: "load-more-wrap",
                        button {
                            class: "btn-parse load-more-link", r#type: "button",
                            aria_disabled: pending.then_some("true"),
                            onclick: move |_| {
                                if let Some(owner) = guard()
                                    && let Some(key) = owner.key()
                                    && owner.more(&key) {
                                    owner.start(key, true);
                                }
                            },
                            {children}
                        }
                    }
                }
            },
        ));
        if let Some(error) = &self.failure {
            let notice = load_more_error_view(error);
            let report = self.failure_report.clone();
            children.push(page_find_wrap(notice, move |children| {
                let report = report.clone();
                rsx! { div { {children}
                    if cfg!(target_arch = "wasm32") {
                        if let Some(report) = report { super::problem_report::ProblemReportButton { report } }
                    }
                } }
            }));
        }
    }
}
/// The identity of one dictionary card, for the changed-results check.
/// Scores are not part of it: a score can drift without replacing a card.
#[requires(true)]
#[ensures(true)]
fn vlacku_card_identity(card: &VlackuWebCard) -> (Option<EntryIndex>, &str) {
    (card.entry_index, &card.word)
}

/// True when the larger reply starts with the cards already on screen.
#[requires(true)]
#[ensures(true)]
pub(super) fn vlacku_expansion_keeps_prefix(old: &[VlackuWebCard], new: &[VlackuWebCard]) -> bool {
    new.len() >= old.len()
        && old
            .iter()
            .zip(new.iter())
            .all(|(before, after)| vlacku_card_identity(before) == vlacku_card_identity(after))
}

/// The identity of one book search card, for the changed-results check.
#[requires(true)]
#[ensures(true)]
fn cukta_card_identity(card: &CuktaSearchResultCard) -> (&str, &str) {
    (&card.href, &card.label)
}

/// True when the larger reply starts with the cards already on screen.
#[requires(true)]
#[ensures(true)]
pub(super) fn cukta_expansion_keeps_prefix(
    old: &[CuktaSearchResultCard],
    new: &[CuktaSearchResultCard],
) -> bool {
    new.len() >= old.len()
        && old
            .iter()
            .zip(new.iter())
            .all(|(before, after)| cukta_card_identity(before) == cukta_card_identity(after))
}

/// Merge a larger gimfihi reply into the order already on screen.
///
/// The ranked reply can place the highlighted word at its rank, while the
/// small reply appended it after the window. The expanded view keeps every
/// old row in place and appends only the words that are new, so the
/// highlighted row never moves. Returns `None` when a ranked old word is
/// gone or the ranked old words changed their order.
#[requires(true)]
#[ensures(true)]
pub(super) fn gimfihi_expanded_candidates(
    old: &[GimfihiCandidate],
    new: &[GimfihiCandidate],
) -> Option<Vec<GimfihiCandidate>> {
    // The only row outside the ranked prefix can be the highlight.
    // It can move into the next window at any rank.
    let highlight = old
        .iter()
        .find(|item| item.highlighted)
        .map(|item| item.word.as_str());
    if highlight.is_some_and(|word| !new.iter().any(|item| item.word == word)) {
        return None;
    }
    let mut ranked = new
        .iter()
        .filter(|item| Some(item.word.as_str()) != highlight);
    for item in old.iter().filter(|item| !item.highlighted) {
        if ranked.next()?.word != item.word {
            return None;
        }
    }
    let mut merged = old.to_vec();
    merged.extend(ranked.cloned());
    Some(merged)
}

/// The failure shown just below Load more, as an alert that Page Find can
/// search. A known semantic notice keeps its Settings link.
#[requires(true)]
#[ensures(true)]
pub(super) fn load_more_error_view(error: &str) -> PageFindNode {
    if semantic_notice_link(error).is_some() {
        let notice = semantic_search_message_view("dictionary-empty", error);
        return page_find_wrap(notice, |children| {
            rsx! { div { role: "alert", class: "load-more-error", {children} } }
        });
    }
    let text = error.to_owned();
    page_find_wrap(page_find_text(text.as_str()), |children| {
        rsx! { div { role: "alert", class: "spa-error load-more-error", {children} } }
    })
}

#[cfg(any(test, all(target_arch = "wasm32", feature = "web-page-find-tests")))]
impl ListOwner {
    /// Seed the owner from injected test signals without starting a worker.
    ///
    /// Displayed cases record a completed request for the live key and cache
    /// finished gimfi'i outputs so candidate clicks run the app's highlight
    /// path. Waiting cases leave `current` empty so `control()` reports
    /// `waiting_for_replacement()`.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn seed_injected(mut self) {
        let Some(key) = self.key() else {
            self.current.set(None);
            return;
        };
        let displayed = match &key.input {
            WebRoute::Vlacku(state) => {
                let page = self.words.peek();
                !page.loading && page.state.as_ref() == Some(state)
            }
            WebRoute::Cukta(state) => {
                let page = self.chapter.peek();
                !page.loading && !page.semantic_loading && page.state.as_ref() == Some(state)
            }
            WebRoute::Gimfihi(state) => {
                let page = self.candidates.peek();
                !page.loading && page.state.as_ref() == Some(state)
            }
            _ => false,
        };
        if !displayed {
            self.current.set(None);
            return;
        }
        if let WebRoute::Gimfihi(state) = &key.input {
            let page = self.candidates.peek().clone();
            if page.result.output.is_some() {
                self.cache
                    .write()
                    .insert(gimfihi_generation_cache_key(state), page);
            }
        }
        self.current.set(Some(new!(ListRequest {
            id: 1,
            key,
            expand: false,
            stage: new!(ListStage::Displayed),
        })));
    }
}

#[cfg(test)]
impl LoadMore {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn test_control() -> Self {
        new!(LoadMore {
            guard: Some(Rc::new(|| None)),
            pending: false,
            failure: None,
            failure_report: None
        })
    }
}

#[cfg(test)]
#[path = "load_more_tests.rs"]
mod tests;
