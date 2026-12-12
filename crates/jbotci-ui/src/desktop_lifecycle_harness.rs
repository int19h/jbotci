use std::time::Duration;

use bityzba::{new, requires};
use dioxus::prelude::*;

use super::{
    CuktaEditionFitClaim, CuktaEditionReleaseFit, CuktaEditionReleaseFitState, DesktopBridgeSlot,
    DesktopShellMount, GentufaToolbarLayout, ReferenceInteractionState, TopbarNavLayout,
    TopbarSettingsLayout, VlackuControlsLayout, VlackuControlsState, mount_bridge,
    use_desktop_bridge_slot, use_desktop_mount_id, use_desktop_page_observer,
    use_shell_dom_handlers, use_vlacku_filters_dismissal,
};

#[requires(true)]
#[ensures(true)]
pub fn run() {
    dioxus::LaunchBuilder::desktop()
        .with_cfg(dioxus::desktop::Config::new().with_menu(None))
        .launch(retained_view);
}

#[requires(true)]
#[ensures(true)]
fn retained_view() -> Element {
    let mounted = use_signal(|| true);
    use_effect(move || {
        spawn(async move {
            if let Err(error) = exercise_retained_view(mounted).await {
                eprintln!("{error}");
                std::process::exit(1);
            }
            println!("Rust component drop disposed all five bridges in the retained view");
            dioxus::desktop::window().close();
        });
    });
    rsx! {
        div { id: "retained-view",
            if mounted() {
                BridgeProbe {}
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
async fn exercise_retained_view(mut mounted: Signal<bool>) -> Result<(), String> {
    document::eval(
        r#"
        const bridges = () => window[Symbol.for("jbotci.domBridges")];
        const active = ["shell-layout", "shell-tooltip", "retained-page", "retained-retry"];
        const deadline = performance.now() + 5000;
        async function until(predicate, message) {
            while (!predicate()) {
                if (performance.now() >= deadline) {
                    throw new Error(message + ": " + [...(bridges()?.keys() ?? [])].sort());
                }
                await new Promise(resolve => setTimeout(resolve, 10));
            }
        }
        await until(() => active.every(name => bridges()?.has(name)), "Bridges did not install");
        document.getElementById("open-filters").click();
        await until(() => bridges()?.has("vlacku-filters"), "Filter bridge did not install");
        window.retainedViewMarker = document.getElementById("retained-view");
        return null;
        "#,
    )
    .join::<()>()
    .await
    .map_err(|error| format!("Desktop bridge installation probe failed: {error}"))?;

    mounted.set(false);

    let failure = document::eval(
        r#"
        const deadline = performance.now() + 5000;
        const bridges = () => window[Symbol.for("jbotci.domBridges")];
        while (bridges()?.size || document.getElementById("bridge-probe")) {
            if (performance.now() >= deadline) {
                if (document.getElementById("bridge-probe")) {
                    return "The Rust probe element remains mounted";
                }
                return "Bridges remain after Rust component drop: " + [...bridges().keys()].sort();
            }
            await new Promise(resolve => setTimeout(resolve, 10));
        }
        if (document.getElementById("retained-view") !== window.retainedViewMarker) {
            return "The webview document changed";
        }
        return null;
        "#,
    )
    .join::<Option<String>>()
    .await
    .map_err(|error| format!("Desktop bridge disposal probe failed: {error}"))?;
    failure.map_or(Ok(()), Err)
}

#[allow(non_snake_case)]
#[requires(true)]
#[ensures(true)]
fn BridgeProbe() -> Element {
    let mount = use_desktop_mount_id();
    let absent = use_desktop_mount_id();
    use_context_provider(move || DesktopShellMount(mount));
    let mut controls = VlackuControlsState {
        layout: use_signal(|| VlackuControlsLayout::Compact),
        filters_open: use_signal(|| false),
    };
    use_vlacku_filters_dismissal(controls, mount);
    let mut mount_shell = use_shell_dom_handlers(
        mount,
        use_signal(|| false),
        use_signal(|| TopbarSettingsLayout::BothInline),
        use_signal(|| false),
        use_signal(|| TopbarNavLayout::Full),
        use_signal(|| false),
        CuktaEditionReleaseFitState {
            verdict: use_signal(|| {
                new!(CuktaEditionReleaseFit {
                    key: None,
                    fits: false,
                })
            }),
            claim: use_signal(CuktaEditionFitClaim::new),
        },
        controls,
        use_signal(|| GentufaToolbarLayout::OneRow),
        use_signal(ReferenceInteractionState::default),
    );
    let page = use_desktop_page_observer(
        "retained-page",
        mount,
        "observePageBoxes(bridge, root => [root.querySelector('main')]);",
        || {},
    );
    let retry = use_desktop_bridge_slot();

    rsx! {
        div {
            id: "bridge-probe",
            "data-jbotci-mount": "{mount}",
            onmounted: move |_| {
                mount_shell();
                page.call(());
                spawn(async move {
                    mount_bridge(retry, "retained-retry", absent, "() => {}", |(): (), _| {});
                    wait_for_failed_install(retry).await;
                    mount_bridge(
                        retry,
                        "retained-retry",
                        mount,
                        "() => { throw new Error('Injected bridge install failure'); }",
                        |(): (), _| {},
                    );
                    wait_for_failed_install(retry).await;
                    mount_bridge(retry, "retained-retry", mount, "() => {}", |(): (), _| {});
                });
            },
            main { class: "spa-main",
                button {
                    id: "open-filters",
                    onclick: move |_| controls.filters_open.set(true),
                    "Open filters"
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(slot.peek().is_none())]
async fn wait_for_failed_install(slot: DesktopBridgeSlot) {
    for _ in 0..100 {
        if slot.peek().is_none() {
            return;
        }
        futures_timer::Delay::new(Duration::from_millis(25)).await;
    }
    eprintln!("A failed bridge kept its owner slot");
    std::process::exit(1);
}
