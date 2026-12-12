use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use bityzba::{invariant, new, requires};
use dioxus::core::VirtualDom;
use dioxus::history::History;
use dioxus::prelude::{Callback, spawn, use_callback, use_context, use_drop, use_hook};
use js_sys::Array;
use wasm_bindgen::JsCast;
use web_sys::{ScrollRestoration, Window};

use super::browser_dom::{BrowserWait, DomListener};
use super::shell::App;

type HistoryUpdate = Arc<dyn Fn() + Send + Sync>;

#[invariant(true)]
#[derive(Clone, Copy)]
struct ScrollPosition {
    x: f64,
    y: f64,
}

impl ScrollPosition {
    #[requires(true)]
    #[ensures(ret.length() == 2)]
    fn as_state(self) -> Array {
        Array::of2(&self.x.into(), &self.y.into())
    }
}

#[invariant(prefix.as_ref().is_none_or(|prefix| prefix.starts_with('/') && !prefix.ends_with('/')))]
struct BrowserHistory {
    window: Window,
    history: web_sys::History,
    prefix: Option<String>,
    restore_scroll: Cell<Option<Callback<ScrollPosition>>>,
    pending_update: Cell<Option<HistoryUpdate>>,
    popstate: RefCell<Option<DomListener>>,
}

impl BrowserHistory {
    #[requires(true)]
    #[ensures(true)]
    fn new(window: Window) -> Self {
        let history = window.history().expect("browser history");
        history
            .set_scroll_restoration(ScrollRestoration::Manual)
            .expect("manual browser scroll restoration");
        let prefix = dioxus::cli_config::web_base_path()
            .map(|prefix| prefix.trim_matches('/').to_owned())
            .filter(|prefix| !prefix.is_empty())
            .map(|prefix| format!("/{prefix}"));
        let provider = new!(BrowserHistory {
            window,
            history,
            prefix,
            restore_scroll: Cell::new(None),
            pending_update: Cell::new(None),
            popstate: RefCell::new(None),
        });
        let url = provider.full_path(&provider.current_route());
        provider.save_scroll(Some(&url));
        provider
    }

    #[requires(true)]
    #[ensures(true)]
    fn full_path(&self, route: &str) -> String {
        format!("{}{route}", self.prefix.as_deref().unwrap_or_default())
    }

    #[requires(true)]
    #[ensures(true)]
    fn scroll_position(&self) -> ScrollPosition {
        ScrollPosition {
            x: self.window.scroll_x().unwrap_or_default(),
            y: self.window.scroll_y().unwrap_or_default(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn save_scroll(&self, url: Option<&str>) {
        let _ = self
            .history
            .replace_state_with_url(&self.scroll_position().as_state(), "", url);
    }

    #[requires(true)]
    #[ensures(true)]
    fn install_popstate(&self, update: HistoryUpdate, restore: Callback<ScrollPosition>) {
        let history = self.history.clone();
        let listener = DomListener::attach(self.window.as_ref(), "popstate", false, move |_| {
            update();
            let Ok(state) = history.state() else {
                return;
            };
            let Ok(position) = state.dyn_into::<Array>() else {
                return;
            };
            if let (Some(x), Some(y)) = (position.get(0).as_f64(), position.get(1).as_f64()) {
                restore.call(ScrollPosition { x, y });
            }
        })
        .expect("browser popstate listener");
        drop(self.popstate.replace(Some(listener)));
    }

    #[requires(true)]
    #[ensures(true)]
    fn set_restore(&self, restore: Callback<ScrollPosition>) {
        self.restore_scroll.set(Some(restore));
        if let Some(update) = self.pending_update.take() {
            self.install_popstate(update, restore);
        }
    }
}

impl History for BrowserHistory {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn current_route(&self) -> String {
        let location = self.window.location();
        let full_path = location.pathname().unwrap_or_else(|_| "/".into())
            + &location.search().unwrap_or_default()
            + &location.hash().unwrap_or_default();
        let mut path = full_path.as_str();
        if let Some(prefix) = &self.prefix {
            path = path.strip_prefix(prefix).unwrap_or(prefix);
        }
        if path.is_empty() {
            path = "/";
        }
        path.to_owned()
    }

    #[requires(true)]
    #[ensures(true)]
    fn current_prefix(&self) -> Option<String> {
        self.prefix.clone()
    }

    #[requires(true)]
    #[ensures(true)]
    fn go_back(&self) {
        let _ = self.history.back();
    }

    #[requires(true)]
    #[ensures(true)]
    fn go_forward(&self) {
        let _ = self.history.forward();
    }

    #[requires(true)]
    #[ensures(true)]
    fn push(&self, route: String) {
        if route == self.current_route() {
            return;
        }
        self.save_scroll(None);
        if self
            .history
            .push_state_with_url(
                &self.scroll_position().as_state(),
                "",
                Some(&self.full_path(&route)),
            )
            .is_ok()
        {
            self.window.scroll_to_with_x_and_y(0.0, 0.0);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn replace(&self, route: String) {
        if self
            .history
            .replace_state_with_url(
                &self.scroll_position().as_state(),
                "",
                Some(&self.full_path(&route)),
            )
            .is_ok()
        {
            self.window.scroll_to_with_x_and_y(0.0, 0.0);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn external(&self, url: String) -> bool {
        self.window.location().set_href(&url).is_ok()
    }

    #[requires(true)]
    #[ensures(true)]
    fn updater(&self, update: HistoryUpdate) {
        if let Some(restore) = self.restore_scroll.get() {
            self.install_popstate(update, restore);
        } else {
            self.pending_update.set(Some(update));
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn web_app() -> (VirtualDom, dioxus::web::Config) {
    let history = Rc::new(BrowserHistory::new(
        web_sys::window().expect("browser window"),
    ));
    (
        VirtualDom::new(App).with_root_context(history.clone()),
        dioxus::web::Config::new().history(history),
    )
}

#[cfg(feature = "web-lifecycle-tests")]
#[requires(true)]
#[ensures(true)]
pub(super) fn early_history_probe() -> (VirtualDom, dioxus::web::Config) {
    let history = Rc::new(BrowserHistory::new(
        web_sys::window().expect("browser window"),
    ));
    history.updater(Arc::new(|| {
        web_sys::window()
            .expect("browser window")
            .dispatch_event(&web_sys::Event::new("probe-history-update").unwrap())
            .unwrap();
    }));
    let dom = VirtualDom::new(|| {
        use_browser_history();
        dioxus::core::VNode::empty()
    })
    .with_root_context(history.clone());
    (dom, dioxus::web::Config::new().history(history))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn use_browser_history() {
    let history = use_context::<Rc<BrowserHistory>>();
    let window = history.window.clone();
    let restore = use_callback(move |position: ScrollPosition| {
        if let Ok(frame) = BrowserWait::frame(window.clone()) {
            let window = window.clone();
            spawn(async move {
                frame.wait().await;
                window.scroll_to_with_x_and_y(position.x, position.y);
            });
        }
    });
    use_hook({
        let history = history.clone();
        move || history.set_restore(restore)
    });
    use_drop(move || {
        drop(history.popstate.borrow_mut().take());
        history.restore_scroll.set(None);
        history.pending_update.set(None);
    });
}
