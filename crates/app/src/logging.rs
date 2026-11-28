//! File logging: a daily rolling file under `%LOCALAPPDATA%\Daymark\logs`.
//!
//! The filter is fixed. HTTP and TLS crates are switched off entirely, because at debug and
//! trace level they can print request headers, and the `Authorization` header carries the token.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::Layer;

/// Crates that may log request headers. Always off, whatever the level.
const HEADER_TARGETS: &[&str] = &[
    "hyper",
    "hyper_util",
    "h2",
    "http",
    "reqwest",
    "octocrab",
    "rustls",
    "tower",
    "tower_http",
];

/// The tracing filter: Daymark's own crates at `info`, everything else at `warn`, and the
/// HTTP stack off.
pub fn filter() -> Targets {
    HEADER_TARGETS.iter().fold(
        Targets::new()
            .with_default(LevelFilter::WARN)
            .with_target("daymark", LevelFilter::INFO),
        |f, t| f.with_target(*t, LevelFilter::OFF),
    )
}

/// Starts logging to `dir`. Keep the returned guard alive until exit so buffered lines are
/// flushed.
pub fn init(dir: &Path) -> Result<WorkerGuard, String> {
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("daymark")
        .filename_suffix("log")
        .max_log_files(14)
        .build(dir)
        .map_err(|e| format!("could not open the log folder {}: {e}", dir.display()))?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(writer)
                .with_ansi(false)
                .with_filter(filter()),
        )
        .try_init()
        .map_err(|e| format!("could not start logging: {e}"))?;
    // With no console in release builds, a panic would otherwise vanish without a trace.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default_hook(info);
    }));
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use tracing::Level;

    use super::*;

    #[test]
    fn filter_never_enables_http_crates() {
        let f = filter();
        for target in HEADER_TARGETS {
            for level in [
                Level::ERROR,
                Level::WARN,
                Level::INFO,
                Level::DEBUG,
                Level::TRACE,
            ] {
                assert!(!f.would_enable(target, &level), "{target} at {level}");
            }
        }
        assert!(!f.would_enable("hyper::proto::h1::io", &Level::ERROR));
        assert!(!f.would_enable("octocrab::service", &Level::ERROR));
    }

    #[test]
    fn filter_keeps_daymark_info_and_others_at_warn() {
        let f = filter();
        for target in [
            "daymark",
            "daymark::engine",
            "daymark_github",
            "daymark_store",
        ] {
            assert!(f.would_enable(target, &Level::INFO), "{target}");
            assert!(!f.would_enable(target, &Level::DEBUG), "{target}");
        }
        assert!(f.would_enable("tray_icon", &Level::WARN));
        assert!(!f.would_enable("tray_icon", &Level::INFO));
    }
}
