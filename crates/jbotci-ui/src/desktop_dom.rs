use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

use bityzba::{invariant, new, requires};
use dioxus::core::{Runtime, Task};
use dioxus::prelude::{CopyValue, ReadableExt, WritableExt, document, spawn, use_drop, use_hook};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::DesktopTooltipPlacement;

static NEXT_MOUNT: AtomicU64 = AtomicU64::new(0);

// A native eval can reach the webview after a replacement. The attribute
// identifies the specific element that asked to install the bridge.
#[invariant(*value < u64::MAX)]
#[derive(Clone, Copy)]
pub(super) struct DesktopMountId {
    value: u64,
}

impl std::fmt::Display for DesktopMountId {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.value.fmt(f)
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn use_desktop_mount_id() -> DesktopMountId {
    use_hook(|| {
        new!(DesktopMountId {
            value: NEXT_MOUNT
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                    next.checked_add(1)
                })
                .expect("desktop mount IDs exhausted"),
        })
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

#[invariant(!name.is_empty() && *name == connection.name)]
pub(super) struct DesktopDomBridge {
    name: &'static str,
    connection: DesktopBridgeConnection,
}

#[invariant(true)]
struct DesktopBridgeConnection {
    name: &'static str,
    eval: document::Eval,
    reader: Cell<Option<Task>>,
}

pub(super) type DesktopBridgeSlot = CopyValue<Option<DesktopDomBridge>>;

impl DesktopDomBridge {
    #[requires(!name.is_empty())]
    #[ensures(ret.name == name)]
    fn install<M: DeserializeOwned + 'static>(
        mut slot: DesktopBridgeSlot,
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
            let reported_failure = loop {
                match incoming.recv::<DesktopBridgeMessage<M>>().await {
                    Ok(DesktopBridgeMessage::Event(message)) => on_message(message, eval),
                    Ok(DesktopBridgeMessage::Failed(error)) => {
                        eprintln!("Desktop DOM bridge {name}: {error}");
                        break true;
                    }
                    Err(error) => {
                        eprintln!("Desktop DOM bridge {name}: {error}");
                        break false;
                    }
                }
            };
            let current_reader = Runtime::current().current_task();
            let bridge = {
                let mut installed = slot.write();
                if installed
                    .as_ref()
                    .is_some_and(|bridge| bridge.connection.reader.get() == current_reader)
                {
                    installed.take()
                } else {
                    None
                }
            };
            if let Some(bridge) = bridge {
                // Let the reader return normally. A Failed message already ends the script.
                bridge.connection.reader.take();
                if !reported_failure {
                    bridge.connection.stop();
                }
            }
        });
        new!(DesktopDomBridge {
            name,
            connection: DesktopBridgeConnection {
                name,
                eval,
                reader: Cell::new(Some(reader)),
            },
        })
    }
}

impl DesktopBridgeConnection {
    #[requires(true)]
    #[ensures(true)]
    fn stop(&self) {
        if let Err(error) = self.eval.send(DesktopBridgeCommand::Stop) {
            eprintln!("Desktop DOM bridge {}: {error}", self.name);
        }
    }
}

impl Drop for DesktopBridgeConnection {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if let Some(reader) = self.reader.take() {
            reader.cancel();
            self.stop();
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn use_desktop_bridge_slot() -> DesktopBridgeSlot {
    let slot = use_hook(|| CopyValue::new(None));
    use_drop(move || clear_desktop_bridge(slot));
    slot
}

#[requires(true)]
#[ensures(true)]
pub(super) fn clear_desktop_bridge(mut slot: DesktopBridgeSlot) {
    let bridge = slot.write().take();
    drop(bridge);
}

#[requires(!name.is_empty())]
#[ensures(true)]
pub(super) fn mount_bridge<M: DeserializeOwned + 'static>(
    mut slot: DesktopBridgeSlot,
    name: &'static str,
    mount: DesktopMountId,
    handler: &str,
    on_message: impl FnMut(M, document::Eval) + 'static,
) {
    if slot.peek().is_none() {
        slot.set(Some(DesktopDomBridge::install(
            slot, name, mount, handler, on_message,
        )));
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
        let handler = format!(
            "(bridge) => {{ {}\n{boxes} }}",
            include_str!("desktop/observe.js")
        );
        mount_bridge(slot, name, mount, &handler, move |(), _| on_resize.call(()));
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
const jbotciShellKey = "{mount}";
{script}"#
    ))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn dispose_shell_controllers(mount: DesktopMountId) {
    let _ = document::eval(&format!(
        r#"const shells = window[Symbol.for("jbotci.shellControllers")];
const controllers = shells?.get("{mount}");
if (!controllers) return null;
shells.delete("{mount}");
for (const dispose of [...controllers.values()]) dispose();
return null;"#
    ));
}
