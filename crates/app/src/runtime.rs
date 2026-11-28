//! The tokio runtime, and the bridge that lets GPUI tasks await work on it.
//!
//! GPUI's foreground executor is not a tokio runtime, so anything that needs tokio (the engine,
//! octocrab, `spawn_blocking` for `gh`) runs through [`Rt::run`]. Tests can inject their own
//! runtime handle with [`Rt::new`] (GPUI tests then need `cx.executor().allow_parking()`, see
//! `spikes/tray-hotkey/FINDINGS.md` §5b), or use `Rt::inline`, which runs the work on whatever
//! executor awaits it, so GPUI tests stay deterministic.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::Notify;

/// A handle to the tokio runtime the app's async work runs on.
#[derive(Clone, Debug)]
pub struct Rt(Inner);

#[derive(Clone, Debug)]
enum Inner {
    Tokio(Handle),
    /// Test only: run the future where it is awaited. Work that needs tokio (timers,
    /// `spawn_blocking`) panics here, so tests using it avoid those paths.
    #[cfg(test)]
    Inline,
}

/// What [`Rt::run`] returns.
pub type RtFuture<T> = Pin<Box<dyn Future<Output = Result<T, TaskFailed>> + Send + 'static>>;

impl Rt {
    /// Wraps an existing runtime handle.
    pub fn new(handle: Handle) -> Rt {
        Rt(Inner::Tokio(handle))
    }

    /// Runs each future on the executor that awaits it (GPUI tests).
    #[cfg(test)]
    pub fn inline() -> Rt {
        Rt(Inner::Inline)
    }

    /// Starts the app's runtime on its own thread, kept alive for the life of the process.
    pub fn start() -> Result<Rt, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("tokio-rt".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("daymark-tokio")
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = tx.send(Err(format!("could not start the tokio runtime: {e}")));
                        return;
                    }
                };
                let _ = tx.send(Ok(rt.handle().clone()));
                rt.block_on(std::future::pending::<()>());
            })
            .map_err(|e| format!("could not spawn the runtime thread: {e}"))?;
        let handle = rx
            .recv()
            .map_err(|_| "the runtime thread exited during startup".to_string())??;
        Ok(Rt::new(handle))
    }

    /// Runs `f` on the runtime and returns a future, awaitable from any executor (including
    /// GPUI's), that resolves to its output, or to [`TaskFailed`] if `f` panicked or the
    /// runtime shut down first. A panic in `f` never reaches the awaiting (UI) thread.
    pub fn run<F>(&self, f: F) -> RtFuture<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        match &self.0 {
            Inner::Tokio(handle) => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                handle.spawn(async move {
                    let _ = tx.send(f.await);
                });
                Box::pin(async move { rx.await.map_err(|_| TaskFailed) })
            }
            #[cfg(test)]
            Inner::Inline => Box::pin(async move { Ok(f.await) }),
        }
    }

    /// Runs blocking `f` (such as a child process) on the runtime's blocking pool, and gives
    /// up waiting after `timeout`: the future then resolves to `Ok(None)` while `f` finishes in
    /// the background. `Rt::inline` calls `f` where the future is awaited and ignores the
    /// timeout.
    pub fn run_blocking<T, F>(&self, timeout: Duration, f: F) -> RtFuture<Option<T>>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        match &self.0 {
            Inner::Tokio(_) => {
                let done = self.run(async move {
                    tokio::time::timeout(timeout, tokio::task::spawn_blocking(f)).await
                });
                Box::pin(async move {
                    match done.await? {
                        Ok(Ok(value)) => Ok(Some(value)),
                        // `f` panicked.
                        Ok(Err(_)) => Err(TaskFailed),
                        Err(_elapsed) => Ok(None),
                    }
                })
            }
            #[cfg(test)]
            Inner::Inline => Box::pin(async move { Ok(Some(f())) }),
        }
    }
}

/// Sleeps for `wait`, or until `wake` is notified, whichever comes first. Returns whether it
/// was woken. A notification sent while nobody waits is kept, so it ends the next wait at once.
/// Needs the tokio time driver: run it through [`Rt::run`].
pub async fn wait_or_wake(wait: Duration, wake: Arc<Notify>) -> bool {
    tokio::select! {
        () = tokio::time::sleep(wait) => false,
        () = wake.notified() => true,
    }
}

/// A task handed to [`Rt::run`] panicked or was dropped before finishing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a background task failed (it panicked or the runtime stopped)")]
pub struct TaskFailed;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn wait_or_wake_sleeps_the_full_wait() {
        let wake = Arc::new(Notify::new());
        let start = tokio::time::Instant::now();
        assert!(!wait_or_wake(Duration::from_secs(300), wake).await);
        assert_eq!(start.elapsed(), Duration::from_secs(300));
    }

    #[tokio::test(start_paused = true)]
    async fn wait_or_wake_ends_early_when_notified() {
        let wake = Arc::new(Notify::new());
        let start = tokio::time::Instant::now();
        let waker = wake.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            waker.notify_one();
        });
        assert!(wait_or_wake(Duration::from_secs(300), wake.clone()).await);
        assert_eq!(start.elapsed(), Duration::from_secs(5));

        // A notification sent before the wait ends the next wait at once.
        wake.notify_one();
        assert!(wait_or_wake(Duration::from_secs(300), wake).await);
        assert_eq!(start.elapsed(), Duration::from_secs(5));
    }

    #[test]
    fn run_bridges_to_another_executor() {
        let rt = Rt::start().unwrap();
        let fut = rt.run(async {
            // Needs the tokio time driver: proves the work ran on the app runtime.
            tokio::time::sleep(Duration::from_millis(10)).await;
            std::thread::current().name().map(str::to_string)
        });
        // A separate current-thread runtime stands in for GPUI's executor.
        let other = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let thread = other.block_on(fut).unwrap();
        assert_eq!(thread.as_deref(), Some("daymark-tokio"));
    }

    #[test]
    fn run_allows_spawn_blocking() {
        let rt = Rt::start().unwrap();
        let fut = rt.run(async { tokio::task::spawn_blocking(|| 6 * 7).await.unwrap() });
        let other = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert_eq!(other.block_on(fut), Ok(42));
    }

    #[test]
    fn run_blocking_answers_or_times_out() {
        let rt = Rt::start().unwrap();
        let other = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let quick = rt.run_blocking(Duration::from_secs(5), || 6 * 7);
        assert_eq!(other.block_on(quick), Ok(Some(42)));
        let slow = rt.run_blocking(Duration::from_millis(20), || {
            std::thread::sleep(Duration::from_millis(500));
            1
        });
        assert_eq!(other.block_on(slow), Ok(None));
        let boom = rt.run_blocking(Duration::from_secs(5), || {
            if std::hint::black_box(true) {
                panic!("boom (expected by this test)");
            }
            1
        });
        assert_eq!(other.block_on(boom), Err(TaskFailed));
    }

    #[test]
    fn a_panicking_task_yields_an_error() {
        let rt = Rt::start().unwrap();
        let fut = rt.run(async {
            if std::hint::black_box(true) {
                panic!("boom (expected by this test)");
            }
            1
        });
        let other = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert_eq!(other.block_on(fut), Err(TaskFailed));
        // The runtime survives the panic.
        assert_eq!(other.block_on(rt.run(async { 2 })), Ok(2));
    }
}
