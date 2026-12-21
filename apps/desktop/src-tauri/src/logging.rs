use std::path::Path;

use tracing_subscriber::EnvFilter;

/// Default filter: our crates at debug, everything else (Tauri, wry, plugins) at info.
/// Override with `RUST_LOG`.
const DEFAULT_FILTER: &str = "info,drift_desktop_lib=debug,drift_core=debug,drift_store=debug,drift_platform=debug,drift_service=debug";

/// Initializes daily rolling log files named `drift.YYYY-MM-DD.log`, keeping a week.
///
/// Writes happen on a background thread. The worker guard is leaked on purpose so it
/// lives until the process exits; dropping it earlier would silence buffered lines.
pub fn init(log_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(log_dir)?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("drift")
        .filename_suffix("log")
        .max_log_files(7)
        .build(log_dir)?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    Box::leak(Box::new(guard));

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .init();
    Ok(())
}
