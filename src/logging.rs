use crate::config::Config;
use std::sync::{Mutex, OnceLock};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

static LOGGING_INIT: OnceLock<()> = OnceLock::new();
static LOGGING_GUARD: OnceLock<Mutex<Option<WorkerGuard>>> = OnceLock::new();

pub fn init_logging(config: &Config) {
    LOGGING_INIT.get_or_init(|| {
        let filter = EnvFilter::try_new(config.log_level()).unwrap_or_else(|_| EnvFilter::new("info"));
        let registry = tracing_subscriber::registry()
            .with(filter)
            .with(fmt::layer().with_writer(std::io::stderr));

        if std::fs::create_dir_all(config.log_dir()).is_ok() {
            let file_appender = tracing_appender::rolling::daily(config.log_dir(), "grok_search.log");
            let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
            let slot = LOGGING_GUARD.get_or_init(|| Mutex::new(None));
            *slot.lock().expect("logging guard mutex poisoned") = Some(guard);
            registry
                .with(fmt::layer().with_ansi(false).with_writer(non_blocking))
                .init();
        } else {
            registry.init();
        }
    });
}
