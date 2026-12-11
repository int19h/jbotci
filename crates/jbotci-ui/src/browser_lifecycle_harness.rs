use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Waker};

use bityzba::{invariant, new, requires};
use dioxus::prelude::*;
use wasm_bindgen::prelude::*;
use web_sys::{Event as BrowserEvent, EventTarget};

use super::browser_dom::DomListener;
use super::platform;
use super::{JbotciRoute, VlackuControlsState, VlackuWebState, WebRoute};

type Renderer = Pin<Box<dyn Future<Output = ()>>>;

#[invariant(*delay_ms >= 0)]
#[derive(Clone, Copy)]
struct PassRequest {
    delay_ms: i32,
    frames: u8,
    block_body: bool,
}

#[invariant(::Passes(_) => true)]
#[invariant(::Search(_) => true)]
#[invariant(::Push => true)]
#[invariant(::CancelPush => true)]
#[invariant(::Scroll => true)]
enum Request {
    Passes(PassRequest),
    Search(String),
    Push,
    CancelPush,
    Scroll,
}

#[invariant(true)]
struct SchedulerProbe {
    target: EventTarget,
    request: Cell<Option<Request>>,
    committed: Cell<Option<Signal<VlackuWebState>>>,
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
        move |_: BrowserEvent| match probe.request.take().expect("scheduled request") {
            Request::Passes(request) => {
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
            Request::Search(query) => {
                super::schedule_vlacku_search_commit(
                    committed,
                    VlackuWebState {
                        query,
                        ..VlackuWebState::default()
                    },
                );
            }
            Request::Push => {
                let target =
                    JbotciRoute::from_web_route(WebRoute::Vlacku(VlackuWebState::default()), false);
                super::schedule_route_push(push, target, 450, Some(70));
            }
            Request::CancelPush => super::clear_vlacku_url_timer(),
            Request::Scroll => super::scroll_to_cukta_href("#probe"),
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
    dispatch(Request::Passes(new!(PassRequest {
        delay_ms,
        frames,
        block_body,
    })));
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
    dispatch(Request::Search(query));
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
    dispatch(Request::Push);
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn cancel_route_push() {
    dispatch(Request::CancelPush);
}

#[requires(true)]
#[ensures(true)]
#[wasm_bindgen]
pub fn queue_anchor_scroll() {
    dispatch(Request::Scroll);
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
