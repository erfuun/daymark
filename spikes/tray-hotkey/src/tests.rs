//! Step 5b: GPUI test harness on Windows.

use std::time::Duration;

use gpui::{div, prelude::*, Entity, TestAppContext, Window};
use gpui_component::input::{Input, InputState};

struct Harness {
    input: Entity<InputState>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(Input::new(&self.input))
    }
}

/// Required: render a gpui-component Input, simulate typing, await a future.
#[gpui::test]
async fn input_accepts_typing_and_awaits_a_future(cx: &mut TestAppContext) {
    cx.update(gpui_component::init);
    let (view, cx) = cx.add_window_view(|window, cx| Harness {
        input: cx.new(|cx| InputState::new(window, cx)),
    });
    let input = view.read_with(cx, |v, _| v.input.clone());
    cx.update(|window, cx| input.update(cx, |s, cx| s.focus(window, cx)));

    cx.simulate_input("hello");
    assert_eq!(input.read_with(cx, |s, _| s.value()), "hello");

    // A GPUI-native future (background executor) resolves under the test scheduler.
    let v = cx.executor().spawn(async { 21 * 2 }).await;
    assert_eq!(v, 42);
}

fn tokio_rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_time()
        .build()
        .unwrap()
}

/// Records whether a GPUI test can await work done on an external tokio runtime
/// with the default (deterministic) test scheduler. Finding: it cannot. The test
/// scheduler panics "Parking forbidden" as soon as it has nothing runnable while
/// the oneshot is still pending on a tokio thread.
#[gpui::test]
#[should_panic(expected = "Parking forbidden")]
async fn external_tokio_without_allow_parking(_cx: &mut TestAppContext) {
    let rt = tokio_rt();
    let (tx, rx) = tokio::sync::oneshot::channel();
    rt.spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = tx.send(7u32);
    });
    assert_eq!(rx.await.unwrap(), 7);
    rt.shutdown_background();
}

/// Same, after `cx.executor().allow_parking()`.
#[gpui::test]
async fn external_tokio_with_allow_parking(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let rt = tokio_rt();
    let (tx, rx) = tokio::sync::oneshot::channel();
    rt.spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = tx.send(7u32);
    });
    assert_eq!(rx.await.unwrap(), 7);
    rt.shutdown_background();
}
