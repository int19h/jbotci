use bityzba::requires;

#[requires(true)]
#[ensures(true)]
fn main() {
    #[cfg(target_arch = "wasm32")]
    std::hint::black_box(jbotci_ui::browser_page_find_harness::mount as fn(String));
}
