use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Waker};

use bityzba::{data, invariant, new, requires};
use dioxus::prelude::*;
use wasm_bindgen::prelude::*;
use web_sys::{Event as BrowserEvent, EventTarget};

use super::browser_dom::DomListener;
use super::platform;
use super::{
    CuktaWebSearchState, CuktaWebState, CuktaWebView, ElementResizeObserver, JbotciRoute,
    VLACKU_SEARCH_DEBOUNCE_MS, VlackuControlsState, VlackuWebState, WebRoute,
};

type Renderer = Pin<Box<dyn Future<Output = ()>>>;

#[invariant(*delay_ms >= 0)]
#[derive(Clone, Copy)]
struct PassRequest {
    delay_ms: i32,
    frames: u8,
    block_body: bool,
}

#[invariant(::Passes(_) => true)]
#[invariant(::Search { delay_ms, .. } => *delay_ms >= 0)]
#[invariant(::CuktaSearch { delay_ms, .. } => *delay_ms >= 0)]
#[invariant(::CancelCuktaSearch => true)]
#[invariant(::Push => true)]
#[invariant(::CancelPush => true)]
#[invariant(::Scroll => true)]
enum Request {
    Passes(PassRequest),
    Search { query: String, delay_ms: i32 },
    CuktaSearch { query: String, delay_ms: i32 },
    CancelCuktaSearch,
    Push,
    CancelPush,
    Scroll,
}

#[invariant(true)]
struct SchedulerProbe {
    target: EventTarget,
    request: Cell<Option<Request>>,
    committed: Cell<Option<Signal<VlackuWebState>>>,
    cukta_committed: Cell<Option<Signal<CuktaWebState>>>,
    bodies: Rc<Cell<u32>>,
}

thread_local! {
    static RENDERER: RefCell<Option<Renderer>> = const { RefCell::new(None) };
    static PROBE: RefCell<Option<Rc<SchedulerProbe>>> = const { RefCell::new(None) };
}

#[requires(true)]
#[ensures(true)]
fn mount_renderer(dom: VirtualDom, config: dioxus::web::Config) {
    RENDERER.with_borrow_mut(|renderer| {
        assert!(renderer.is_none());
        *renderer = Some(Box::pin(async { dioxus::web::run(dom, config).await }));
    });
    pump();
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn mount() {
    let (dom, config) = super::browser_history::web_app();
    mount_renderer(dom, config);
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn pump() {
    RENDERER.with_borrow_mut(|renderer| {
        let renderer = renderer.as_mut().expect("mounted renderer");
        assert!(
            renderer
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    });
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn unmount() {
    RENDERER.with_borrow_mut(|renderer| drop(renderer.take()));
    PROBE.with_borrow_mut(|probe| drop(probe.take()));
}

#[requires(true)]
#[ensures(true)]
fn scheduler_root() -> Element {
    super::use_route_timers();
    let probe = use_context::<Rc<SchedulerProbe>>();
    let committed = use_signal(VlackuWebState::default);
    probe.committed.set(Some(committed));
    let cukta_committed = use_signal(CuktaWebState::default);
    probe.cukta_committed.set(Some(cukta_committed));
    let mut anchor_pending = use_signal(|| false);
    let font_wait = super::pane_scroll::BookFontWait::use_new();
    use_effect(move || {
        font_wait.cancel();
        if *anchor_pending.read()
            && let Some(pane) = super::cukta_scroll_container()
            && let Some(anchor) = super::cukta_anchor_in_pane(&pane, "probe")
            && !font_wait.defer(&anchor)
        {
            anchor_pending.set(false);
            super::scroll_to_cukta_anchor_element(&pane, &anchor);
        }
    });
    let push = use_callback(|route: JbotciRoute| {
        let window = web_sys::window().unwrap();
        window
            .history()
            .unwrap()
            .push_state_with_url(&JsValue::NULL, "", Some(&route.to_string()))
            .unwrap();
    });
    let on_request = use_callback({
        let probe = probe.clone();
        move |_: BrowserEvent| match probe.request.take().expect("scheduled request").into_data() {
            data!(Request::Passes(request)) => {
                let bodies = probe.bodies.clone();
                platform::schedule_layout_passes(request.delay_ms, request.frames, move || {
                    let bodies = bodies.clone();
                    async move {
                        bodies.set(bodies.get() + 1);
                        if request.block_body {
                            let _ = document::eval(
                                "return new Promise(resolve => { window.jbotciProbeResolveEval = resolve; });",
                            )
                            .await;
                        }
                    }
                });
            }
            data!(Request::Search { query, delay_ms }) => {
                super::schedule_vlacku_search_commit(
                    committed,
                    VlackuWebState {
                        query,
                        ..VlackuWebState::default()
                    },
                    delay_ms,
                );
            }
            data!(Request::CuktaSearch { query, delay_ms }) => {
                super::schedule_cukta_search_commit(
                    cukta_committed,
                    CuktaWebState {
                        view: CuktaWebView::Search(CuktaWebSearchState {
                            query,
                            ..CuktaWebSearchState::default()
                        }),
                    },
                    delay_ms,
                );
            }
            data!(Request::CancelCuktaSearch) => super::clear_cukta_search_timer(),
            data!(Request::Push) => {
                let target =
                    JbotciRoute::from_web_route(WebRoute::Vlacku(VlackuWebState::default()), false);
                super::schedule_route_push(push, target, 450, Some(70));
            }
            data!(Request::CancelPush) => super::clear_vlacku_url_timer(),
            data!(Request::Scroll) => anchor_pending.set(true),
        }
    });
    let mut listener = use_hook(|| CopyValue::new(None::<DomListener>));
    use_drop(move || drop(listener.write().take()));
    use_hook(move || {
        listener.set(Some(
            DomListener::attach(&probe.target, "request", false, on_request.into_closure())
                .expect("probe event listener"),
        ));
    });
    VNode::empty()
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn mount_scheduler() {
    let probe = Rc::new(SchedulerProbe {
        target: EventTarget::new().expect("probe event target"),
        request: Cell::new(None),
        committed: Cell::new(None),
        cukta_committed: Cell::new(None),
        bodies: Rc::new(Cell::new(0)),
    });
    PROBE.with_borrow_mut(|slot| *slot = Some(probe.clone()));
    let config =
        dioxus::web::Config::new().history(Rc::new(dioxus::history::MemoryHistory::default()));
    mount_renderer(
        VirtualDom::new(scheduler_root).with_root_context(probe),
        config,
    );
}

#[requires(delay_ms >= 0)]
#[ensures(true)]
#[wasm_bindgen]
pub fn schedule_passes(delay_ms: i32, frames: u8, block_body: bool) {
    dispatch(new!(Request::Passes(new!(PassRequest {
        delay_ms,
        frames,
        block_body,
    }))));
}

#[requires(true)]
#[ensures(true)]
fn dispatch(request: Request) {
    PROBE.with_borrow(|slot| {
        let probe = slot.as_ref().expect("scheduler probe");
        probe.request.set(Some(request));
        probe
            .target
            .dispatch_event(&BrowserEvent::new("request").expect("probe event"))
            .expect("dispatch probe event");
    });
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn search(query: String) {
    search_after(query, VLACKU_SEARCH_DEBOUNCE_MS);
}

#[requires(delay_ms >= 0)]
#[ensures(true)]
#[wasm_bindgen]
pub fn search_after(query: String, delay_ms: i32) {
    dispatch(new!(Request::Search { query, delay_ms }));
}

#[requires(delay_ms >= 0)]
#[ensures(true)]
#[wasm_bindgen]
pub fn cukta_search_after(query: String, delay_ms: i32) {
    dispatch(new!(Request::CuktaSearch { query, delay_ms }));
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn cancel_cukta_search() {
    dispatch(new!(Request::CancelCuktaSearch));
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn committed_cukta_query() -> String {
    let committed = PROBE.with_borrow(|slot| {
        slot.as_ref()
            .expect("scheduler probe")
            .cukta_committed
            .get()
            .expect("Cukta committed signal")
    });
    match &committed.peek().view {
        CuktaWebView::Search(search) => search.query.clone(),
        _ => String::new(),
    }
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn route_timer_slots_match() -> bool {
    super::route_timer_slots_match()
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn committed_query() -> String {
    PROBE.with_borrow(|slot| {
        slot.as_ref()
            .expect("scheduler probe")
            .committed
            .get()
            .expect("committed signal")
            .peek()
            .query
            .clone()
    })
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn queue_route_push() {
    dispatch(new!(Request::Push));
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn cancel_route_push() {
    dispatch(new!(Request::CancelPush));
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn queue_anchor_scroll() {
    dispatch(new!(Request::Scroll));
}

#[requires(true)]
#[ensures(true)]
fn dropdown_root() -> Element {
    let controls = VlackuControlsState::use_new();
    let install = super::use_vlacku_filter_handlers(controls);
    let mut dismissal = use_hook(|| CopyValue::new(None));
    use_drop(move || drop(dismissal.write().take()));
    use_hook(move || dismissal.set(install()));
    VNode::empty()
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn mount_dropdown() {
    let config =
        dioxus::web::Config::new().history(Rc::new(dioxus::history::MemoryHistory::default()));
    mount_renderer(VirtualDom::new(dropdown_root), config);
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn pass_bodies() -> u32 {
    PROBE.with_borrow(|probe| probe.as_ref().expect("scheduler probe").bodies.get())
}

#[requires(true)]
#[ensures(true)]
fn resize_probe() -> Element {
    let mut observer = use_hook(|| CopyValue::new(None));
    use_drop(move || drop(observer.write().take()));
    let resize = use_callback(|(): ()| {});
    rsx! {
        div {
            id: "resize-probe",
            onmounted: move |_| {
                let document = web_sys::window().unwrap().document().unwrap();
                let root = document.get_element_by_id("resize-probe").unwrap();
                let child = root.first_element_child().unwrap();
                observer.set(Some(ElementResizeObserver::attach(root.clone(), &[&root, &child], resize)
                    .expect("probe resize observer")));
            },
            span {}
        }
    }
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn mount_resize_probe() {
    let config =
        dioxus::web::Config::new().history(Rc::new(dioxus::history::MemoryHistory::default()));
    mount_renderer(VirtualDom::new(resize_probe), config);
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn mount_history_probe() {
    let (dom, config) = super::browser_history::early_history_probe();
    mount_renderer(dom, config);
}
