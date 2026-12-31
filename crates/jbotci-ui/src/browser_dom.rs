use std::cell::Cell;
use std::rc::Rc;

use bityzba::{invariant, new, requires};
use futures_channel::oneshot;
use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Document, Event, EventTarget, Window};

#[invariant(!name.is_empty() && *name == registration.name)]
pub(super) struct DomListener {
    name: &'static str,
    registration: ListenerRegistration,
}

#[invariant(true)]
struct ListenerRegistration {
    target: EventTarget,
    name: &'static str,
    capture: bool,
    callback: Closure<dyn FnMut(Event)>,
}

impl DomListener {
    #[requires(!name.is_empty())]
    #[ensures(ret.as_ref().is_ok_and(|listener| listener.name == name && listener.registration.capture == capture) || ret.is_err())]
    pub(super) fn attach(
        target: &EventTarget,
        name: &'static str,
        capture: bool,
        handler: impl FnMut(Event) + 'static,
    ) -> Result<Self, JsValue> {
        let callback = Closure::new(handler);
        target.add_event_listener_with_callback_and_bool(
            name,
            callback.as_ref().unchecked_ref(),
            capture,
        )?;
        Ok(new!(DomListener {
            name,
            registration: ListenerRegistration {
                target: target.clone(),
                name,
                capture,
                callback,
            },
        }))
    }
}

impl Drop for ListenerRegistration {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            self.name,
            self.callback.as_ref().unchecked_ref(),
            self.capture,
        );
    }
}

#[invariant(::Timeout => true)]
#[invariant(::Frame => true)]
enum WaitRegistration {
    Timeout {
        id: i32,
        _callback: Closure<dyn FnMut()>,
    },
    Frame {
        id: i32,
        _callback: Closure<dyn FnMut(f64)>,
    },
}

#[invariant(true)]
pub(super) struct BrowserWait {
    window: Window,
    registration: WaitRegistration,
    pending: Rc<Cell<bool>>,
    ready: oneshot::Receiver<()>,
}

impl BrowserWait {
    #[requires(milliseconds >= 0)]
    #[ensures(true)]
    pub(super) fn timeout(window: Window, milliseconds: i32) -> Result<Self, JsValue> {
        let (sender, ready) = oneshot::channel();
        let pending = Rc::new(Cell::new(true));
        let pending_delivery = pending.clone();
        let callback = Closure::once(move || {
            // The browser can reuse the ID after it delivers the callback.
            pending_delivery.set(false);
            let _ = sender.send(());
        });
        let id = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            milliseconds,
        )?;
        Ok(Self {
            window,
            registration: WaitRegistration::Timeout {
                id,
                _callback: callback,
            },
            pending,
            ready,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn frame(window: Window) -> Result<Self, JsValue> {
        let (sender, ready) = oneshot::channel();
        let pending = Rc::new(Cell::new(true));
        let pending_delivery = pending.clone();
        let callback = Closure::once(move |_: f64| {
            pending_delivery.set(false);
            let _ = sender.send(());
        });
        let id = window.request_animation_frame(callback.as_ref().unchecked_ref())?;
        Ok(Self {
            window,
            registration: WaitRegistration::Frame {
                id,
                _callback: callback,
            },
            pending,
            ready,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) async fn wait(mut self) {
        let _ = (&mut self.ready).await;
    }
}

impl Drop for BrowserWait {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if self.pending.get() {
            match &self.registration {
                WaitRegistration::Timeout { id, .. } => {
                    self.window.clear_timeout_with_handle(*id);
                }
                WaitRegistration::Frame { id, .. } => {
                    let _ = self.window.cancel_animation_frame(*id);
                }
            }
        }
    }
}

// A promise retains its handlers until settlement. Bind a JavaScript function
// so the promise retains an empty target after the Rust listener drops.
#[requires(true)]
#[ensures(true)]
pub(super) async fn wait_for_fonts(document: Document) -> Result<(), JsValue> {
    let fonts = Reflect::get(document.as_ref(), &JsValue::from_str("fonts"))?;
    let promise = Reflect::get(&fonts, &JsValue::from_str("ready"))?.dyn_into::<Promise>()?;
    let target = EventTarget::new()?;
    let name = "settled";
    let event = Event::new(name)?;
    let (sender, receiver) = oneshot::channel();
    let mut sender = Some(sender);
    let _listener = DomListener::attach(&target, name, false, move |_| {
        if let Some(sender) = sender.take() {
            let _ = sender.send(());
        }
    })?;
    let dispatch = Reflect::get(target.as_ref(), &JsValue::from_str("dispatchEvent"))?
        .dyn_into::<Function>()?;
    let settle = dispatch.bind1(target.as_ref(), event.as_ref());
    let then =
        Reflect::get(promise.as_ref(), &JsValue::from_str("then"))?.dyn_into::<Function>()?;
    then.call2(promise.as_ref(), settle.as_ref(), settle.as_ref())?;
    let _ = receiver.await;
    Ok(())
}

#[requires(milliseconds >= 0)]
#[ensures(true)]
pub(super) fn spawn_after_timeout(milliseconds: i32, action: impl FnOnce() + 'static) {
    if let Some(window) = web_sys::window()
        && let Ok(wait) = BrowserWait::timeout(window, milliseconds)
    {
        dioxus::prelude::spawn(async move {
            wait.wait().await;
            action();
        });
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn eval_in_app_shell(script: &str) -> dioxus::document::Eval {
    dioxus::document::eval(&format!(
        "const jbotciShell = document;\nconst jbotciShellKey = \"web\";\n{script}"
    ))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn dispose_shell_controllers() {
    let _ = Function::new_no_args(
        r#"
        const shells = window[Symbol.for("jbotci.shellControllers")];
        const controllers = shells?.get("web");
        if (!controllers) return;
        shells.delete("web");
        for (const dispose of [...controllers.values()]) dispose();
        "#,
    )
    .call0(&JsValue::UNDEFINED);
}
