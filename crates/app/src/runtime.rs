//! The tokio runtime, and the bridge that lets GPUI tasks await work on it.
//!
//! GPUI's foreground executor is not a tokio runtime, so anything that needs tokio (the engine,
//! octocrab, `spawn_blocking` for `gh`) runs through [`Rt::run`]. Tests can inject their own
//! runtime handle with [`Rt::new`] (GPUI tests then need `cx.executor().allow_parking()`, see
//! `spikes/tray-hotkey/FINDINGS.md` §5b).

use std::future::Future;

use tokio::runtime::Handle;

/// A handle to the tokio runtime the app's async work runs on.
#[derive(Clone, Debug)]
pub struct Rt(Handle);

impl Rt {
    /// Wraps an existing runtime handle.
    pub fn new(handle: Handle) -> Rt {
        Rt(handle)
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
    pub fn run<F>(&self, f: F) -> impl Future<Output = Result<F::Output, TaskFailed>> + 'static
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.0.spawn(async move {
            let _ = tx.send(f.await);
        });
        async move { rx.await.map_err(|_| TaskFailed) }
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
