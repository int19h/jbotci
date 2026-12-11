use std::sync::atomic::{AtomicU64, Ordering};

use bityzba::{invariant, requires};
use dioxus::core::Task;
use dioxus::prelude::{CopyValue, ReadableExt, WritableExt, document, spawn, use_drop, use_hook};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::DesktopTooltipPlacement;

static NEXT_MOUNT: AtomicU64 = AtomicU64::new(0);

// A native eval can reach the webview after a replacement. The attribute
// identifies the specific element that asked to install the bridge.
#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct DesktopMountId(u64);

impl std::fmt::Display for DesktopMountId {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn use_desktop_mount_id() -> DesktopMountId {
    use_hook(|| {
        DesktopMountId(
            NEXT_MOUNT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                    next.checked_add(1)
                })
                .expect("desktop mount IDs exhausted"),
        )
    })
}

#[invariant(::Stop => true)]
#[invariant(::Placement(_) => true)]
#[derive(Serialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
pub(super) enum DesktopBridgeCommand {
    Stop,
    Placement(DesktopTooltipPlacement),
}

#[invariant(::Event(_) => true)]
#[invariant(::Failed(_) => true)]
#[derive(Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case")]
enum DesktopBridgeMessage<M> {
    Event(M),
    Failed(String),
}

#[invariant(true)]
pub(super) struct DesktopDomBridge {
    name: &'static str,
    eval: document::Eval,
    reader: Task,
}

impl DesktopDomBridge {
    #[requires(!name.is_empty())]
    #[ensures(ret.name == name)]
    pub(super) fn install<M: DeserializeOwned + 'static>(
        name: &'static str,
        mount: DesktopMountId,
        handler: &str,
        mut on_message: impl FnMut(M, document::Eval) + 'static,
    ) -> Self {
        let script = format!(
            "{}\nawait runBridge({name:?}, \"{mount}\", {handler});",
            include_str!("desktop/bridge.js"),
        );
        let eval = document::eval(&script);
        let mut incoming = eval;
        let reader = spawn(async move {
            loop {
                match incoming.recv::<DesktopBridgeMessage<M>>().await {
                    Ok(DesktopBridgeMessage::Event(message)) => on_message(message, eval),
                    Ok(DesktopBridgeMessage::Failed(error)) => {
                        eprintln!("Desktop DOM bridge {name}: {error}");
                        break;
                    }
                    Err(error) => {
                        eprintln!("Desktop DOM bridge {name}: {error}");
                        break;
                    }
                }
            }
        });
        Self { name, eval, reader }
    }
}

impl Drop for DesktopDomBridge {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.reader.cancel();
        if let Err(error) = self.eval.send(DesktopBridgeCommand::Stop) {
            eprintln!("Desktop DOM bridge {}: {error}", self.name);
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn use_desktop_bridge_slot<T: 'static>() -> CopyValue<Option<T>> {
    let mut slot = use_hook(|| CopyValue::new(None));
    use_drop(move || drop(slot.write().take()));
    slot
}

#[requires(true)]
#[ensures(true)]
pub(super) fn mount_bridge<T: 'static>(
    mut slot: CopyValue<Option<T>>,
    install: impl FnOnce() -> T,
) {
    if slot.peek().is_none() {
        slot.set(Some(install()));
    }
}

#[requires(!name.is_empty())]
#[ensures(true)]
pub(super) fn use_desktop_page_observer(
    name: &'static str,
    mount: DesktopMountId,
    boxes: &'static str,
    on_resize: impl Fn() + 'static,
) -> dioxus::prelude::Callback<()> {
    let slot = use_desktop_bridge_slot();
    let on_resize = dioxus::prelude::use_callback(move |()| on_resize());
    dioxus::prelude::use_callback(move |()| {
        mount_bridge(slot, || {
            let handler = format!(
                "(bridge) => {{ {}\n{boxes} }}",
                include_str!("desktop/observe.js")
            );
            DesktopDomBridge::install(name, mount, &handler, move |(), _| on_resize.call(()))
        });
    })
}

#[invariant(true)]
#[derive(Clone, Copy)]
pub(super) struct DesktopShellMount(pub(super) DesktopMountId);

#[requires(true)]
#[ensures(true)]
pub(super) fn eval_in_app_shell(script: &str) -> document::Eval {
    let Some(DesktopShellMount(mount)) = dioxus::prelude::try_consume_context() else {
        return document::eval("return null;");
    };
    document::eval(&format!(
        r#"const jbotciShell = document.querySelector('[data-jbotci-mount="{mount}"]');
if (!jbotciShell?.isConnected) return null;
{script}"#
    ))
}
