use super::*;

/// A native modal owns keyboard focus until the browser closes it.
#[allow(non_snake_case)]
#[requires(!id.is_empty() && !class.is_empty() && !label.is_empty())]
#[ensures(true)]
#[component]
pub(super) fn NativeModal(
    id: &'static str,
    class: &'static str,
    label: &'static str,
    description_id: Option<&'static str>,
    children: Element,
    on_dismiss: EventHandler<()>,
) -> Element {
    rsx! {
        dialog {
            id,
            class,
            aria_label: label,
            aria_describedby: description_id,
            onmounted: move |_| {
                #[cfg(any(target_arch = "wasm32", feature = "desktop"))]
                spawn(async move {
                    let id = serde_json::to_string(id).expect("dialog ID is serializable");
                    let script = format!(r#"
                        const dialog = Array.from(jbotciShell.querySelectorAll('dialog'))
                            .find(element => element.id === {id});
                        if (dialog && !dialog.open) {{
                            let notified = false;
                            const notify = () => {{
                                if (!notified && dialog.isConnected) {{
                                    notified = true;
                                    dialog.querySelector('[data-modal-dismiss]')?.click();
                                }}
                            }};
                            dialog.addEventListener('cancel', () => {{
                                dialog.close();
                                notify();
                            }});
                            dialog.addEventListener('close', notify, {{ once: true }});
                            dialog.showModal();
                        }}
                        return null;
                    "#);
                    let _ = eval_in_app_shell(&script).await;
                });
            },
            {children}
            button {
                r#type: "button",
                hidden: true,
                "data-modal-dismiss": "1",
                onclick: move |_| on_dismiss.call(()),
            }
        }
    }
}
