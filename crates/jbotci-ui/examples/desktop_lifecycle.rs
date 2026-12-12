use bityzba::requires;

#[requires(true)]
#[ensures(true)]
fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    jbotci_ui::desktop_lifecycle_harness::run();
}
