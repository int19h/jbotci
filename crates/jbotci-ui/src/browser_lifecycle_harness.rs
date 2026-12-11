use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Waker};

use bityzba::requires;
use wasm_bindgen::prelude::*;

type Renderer = Pin<Box<dyn Future<Output = ()>>>;

thread_local! {
    static RENDERER: RefCell<Option<Renderer>> = const { RefCell::new(None) };
}

#[wasm_bindgen]
#[requires(true)]
#[ensures(true)]
pub fn mount() {
    RENDERER.with_borrow_mut(|renderer| {
        assert!(renderer.is_none());
        let (dom, config) = super::browser_history::web_app();
        *renderer = Some(Box::pin(async { dioxus::web::run(dom, config).await }));
    });
    pump();
}

#[wasm_bindgen]
#[requires(true)]
#[ensures(true)]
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

#[wasm_bindgen]
#[requires(true)]
#[ensures(true)]
pub fn unmount() {
    RENDERER.with_borrow_mut(|renderer| drop(renderer.take()));
}
