use super::*;

#[invariant(::Vlacku(_) => true)]
#[invariant(::Gimfihi(_) => true)]
#[invariant(::Gentufa(_) => true)]
#[derive(Clone, PartialEq, Eq)]
pub(super) enum StartupScrollRequest {
    Vlacku(VlackuWebState),
    Gimfihi(GimfihiWebState),
    Gentufa(GentufaComputeInputs),
}

#[invariant(matches!(
    (request, destination.app_route()),
    (StartupScrollRequest::Vlacku(_), AppRoute::Vlacku)
        | (StartupScrollRequest::Gimfihi(_), AppRoute::Gimfihi)
        | (StartupScrollRequest::Gentufa(_), AppRoute::Gentufa)
))]
struct StartupScrollVisit {
    destination: JbotciRoute,
    request: StartupScrollRequest,
    restore_pending: bool,
}

#[invariant(true)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PaneRender {
    Waiting,
    WaitingWithPane,
    Ready,
    Failed,
}

impl PaneRender {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn for_result(matches: bool, loading: bool, failed: bool) -> Self {
        if !matches {
            Self::Waiting
        } else if failed {
            Self::Failed
        } else if loading {
            Self::WaitingWithPane
        } else {
            Self::Ready
        }
    }
}

#[invariant(matches!(
    (request.as_ref(), location.app_route()),
    (None, AppRoute::Cukta | AppRoute::Settings)
        | (Some(StartupScrollRequest::Vlacku(_)), AppRoute::Vlacku)
        | (Some(StartupScrollRequest::Gimfihi(_)), AppRoute::Gimfihi)
        | (Some(StartupScrollRequest::Gentufa(_)), AppRoute::Gentufa)
))]
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ScrollRender {
    pub(super) location: JbotciRoute,
    pub(super) synchronized: bool,
    pub(super) displayed: AppRoute,
    pub(super) pane: PaneRender,
    pub(super) request: Option<StartupScrollRequest>,
}

#[invariant(true)]
enum RestoreVisit {
    Book,
    Startup,
}

#[invariant(url.starts_with('/'))]
#[invariant(*y >= 0)]
#[invariant(applied_y.is_none_or(|applied| applied >= 0))]
struct BoundPane {
    element: web_sys::HtmlElement,
    url: String,
    y: i32,
    applied_y: Option<i32>,
}

#[invariant(true)]
#[derive(Clone)]
pub(super) struct BookFontWait {
    task: Rc<Cell<Option<Task>>>,
    available: Signal<bool>,
}

impl BookFontWait {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn use_new() -> Self {
        let wait = Self {
            task: use_hook(|| Rc::new(Cell::new(None))),
            available: use_signal(|| true),
        };
        let on_drop = wait.clone();
        use_drop(move || on_drop.cancel());
        wait
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn cancel(&self) {
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn defer(&self, anchor: &web_sys::Element) -> bool {
        let mut available = self.available;
        if !*available.read() {
            return false;
        }
        let Some(document) = anchor.owner_document() else {
            return false;
        };
        let fonts = js_sys::Reflect::get(document.as_ref(), &JsValue::from_str("fonts"));
        let status =
            fonts.and_then(|fonts| js_sys::Reflect::get(&fonts, &JsValue::from_str("status")));
        if status.ok().and_then(|status| status.as_string()).as_deref() != Some("loading") {
            return false;
        }

        // Font loading can move the target after the first layout. Wake the
        // effect so it checks the current visit before it measures the anchor.
        self.task.set(Some(spawn(async move {
            available.set(super::browser_dom::wait_for_fonts(document).await.is_ok());
        })));
        true
    }
}

#[requires(true)]
#[ensures(matches!(ret, CuktaScrollVisit::Initial | CuktaScrollVisit::History))]
pub(super) fn initial_book_scroll_visit() -> CuktaScrollVisit {
    let navigation_type = web_sys::window()
        .and_then(|window| window.performance())
        .and_then(|performance| {
            performance
                .get_entries_by_type("navigation")
                .get(0)
                .dyn_into::<web_sys::PerformanceNavigationTiming>()
                .ok()
        })
        .map(|entry| entry.type_());
    if navigation_type == Some(web_sys::NavigationType::BackForward) {
        CuktaScrollVisit::History
    } else {
        CuktaScrollVisit::Initial
    }
}

#[requires(true)]
#[ensures(ret.starts_with('/'))]
fn browser_scroll_url() -> String {
    format!(
        "{}{}{}",
        current_path(),
        current_query(),
        current_hash().unwrap_or_default()
    )
}

#[requires(true)]
#[ensures(true)]
fn main_pane(route: AppRoute) -> Option<web_sys::HtmlElement> {
    if route == AppRoute::Cukta {
        cukta_scroll_container()
    } else {
        scroll_container_by_selector("[data-app-scroll='main']")
    }
}

#[requires(true)]
#[ensures(true)]
fn bound_pane_for_render(base_path: &str, render: &ScrollRender) -> Option<BoundPane> {
    let url = browser_scroll_url();
    if !render.synchronized
        || jbotci_route_from_href(base_path, &url).as_ref() != Some(&render.location)
        || render.displayed != render.location.app_route()
    {
        return None;
    }
    let element = main_pane(render.displayed)?;
    let y = element.scroll_top().max(0);
    Some(new!(BoundPane {
        element,
        url,
        y,
        applied_y: None,
    }))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn use_shell_pane_scroll(
    base_path: String,
    render: ScrollRender,
    mut book: Signal<Option<CuktaPendingScroll>>,
) -> (Callback<web_sys::Event>, Callback<web_sys::Event>) {
    let initial_request = render.request.clone();
    let initial_location = render.location.clone();
    let mut startup = use_signal(move || {
        initial_request.clone().map(|request| {
            new!(StartupScrollVisit {
                destination: initial_location.clone(),
                request,
                restore_pending: true,
            })
        })
    });
    let pane = use_hook(|| Rc::new(std::cell::RefCell::new(None::<BoundPane>)));
    let font_wait = BookFontWait::use_new();

    let callback_pane = pane.clone();
    let scroll_location = render.location.clone();
    let history_base_path = base_path.clone();
    let on_history = use_callback(move |_: web_sys::Event| {
        let location = jbotci_route_from_href(&history_base_path, &browser_scroll_url());
        book.set(
            location
                .as_ref()
                .and_then(|route| cukta_visit(route, CuktaScrollVisit::History)),
        );
        if startup.peek().is_some() {
            startup.set(None);
        }
    });
    let on_scroll = use_callback(move |event: web_sys::Event| {
        let mut bound = callback_pane.borrow_mut();
        let Some(current) = bound.take_if(|current| {
            current.url == browser_scroll_url()
                && event.target().as_ref() == Some(current.element.as_ref())
        }) else {
            return;
        };
        let y = current.element.scroll_top().max(0);
        let max = (current.element.scroll_height() - current.element.client_height()).max(0);
        let prior = current.y;
        let applied = current.applied_y == Some(y);
        let bound = bound.insert(current.with_data(data! { y: y, applied_y: None }));
        if !pane_scroll_moved(prior, y, max) {
            return;
        }
        if !applied {
            if book
                .peek()
                .as_ref()
                .is_some_and(|visit| cukta_reader_owns_restore(visit, &scroll_location))
            {
                book.set(None);
            }
            if startup
                .peek()
                .as_ref()
                .is_some_and(|visit| visit.restore_pending)
            {
                startup.with_mut(|visit| {
                    *visit = visit
                        .take()
                        .map(|visit| visit.with_data(data! { restore_pending: false }));
                });
            }
        }
        session_storage_set(&scroll_storage_key(&bound.url), &y.to_string());
    });

    use_effect(use_reactive((&render,), move |(render,)| {
        font_wait.cancel();
        let (startup_matches, startup_may_restore) = {
            let startup = startup.read();
            let matching = startup.as_ref().filter(|visit| {
                visit.destination == render.location
                    && Some(&visit.request) == render.request.as_ref()
            });
            (
                matching.is_some(),
                matching.is_some_and(|visit| visit.restore_pending),
            )
        };
        if !startup_matches && startup.peek().is_some() {
            startup.set(None);
        }
        let book_matches = book
            .read()
            .as_ref()
            .is_some_and(|visit| visit.destination == render.location);
        let Some(mut next_pane) = bound_pane_for_render(&base_path, &render) else {
            pane.borrow_mut().take();
            return;
        };
        match render.pane {
            PaneRender::Failed => {
                if book_matches {
                    book.set(None);
                }
                if startup_matches {
                    startup.set(None);
                }
                pane.borrow_mut().take();
                return;
            }
            PaneRender::Waiting => {
                pane.borrow_mut().take();
                return;
            }
            PaneRender::WaitingWithPane
                if render.displayed != AppRoute::Cukta && !startup_matches =>
            {
                // Only the original startup request can own a waiting tool pane.
                // It keeps that ownership when the reader takes over scrolling.
                pane.borrow_mut().take();
                return;
            }
            PaneRender::WaitingWithPane | PaneRender::Ready => {}
        }

        let restore = if book_matches {
            Some(RestoreVisit::Book)
        } else if startup_may_restore {
            Some(RestoreVisit::Startup)
        } else {
            None
        };
        let ready = render.pane == PaneRender::Ready;
        let anchor = if ready && book_matches {
            book.peek()
                .as_ref()
                .and_then(|visit| cukta_pending_scroll_anchor(visit, &next_pane.element))
        } else {
            None
        };
        let defer = anchor
            .as_ref()
            .is_some_and(|anchor| font_wait.defer(anchor));
        let applies = restore.is_some() && ready && !defer;
        if ready && startup_matches {
            startup.set(None);
        }
        if applies {
            match restore {
                Some(RestoreVisit::Book) => {
                    let visit = book.write().take();
                    if let Some(visit) = visit {
                        apply_cukta_pending_scroll(
                            visit,
                            &next_pane.element,
                            &next_pane.url,
                            anchor,
                        );
                    }
                }
                Some(RestoreVisit::Startup) => {
                    next_pane
                        .element
                        .set_scroll_top(stored_pane_scroll(&next_pane.url));
                }
                None => {}
            }
            let y = next_pane.element.scroll_top().max(0);
            let applied_y = (y != next_pane.y).then_some(y);
            next_pane = next_pane.with_data(data! { applied_y: applied_y });
        }
        let mut bound = pane.borrow_mut();
        if !applies
            && let Some(previous) = bound.as_ref()
            && previous.element == next_pane.element
            && previous.url == next_pane.url
        {
            next_pane = next_pane.with_data(data! { y: previous.y, applied_y: previous.applied_y });
        }
        bound.replace(next_pane);
    }));

    (on_scroll, on_history)
}
