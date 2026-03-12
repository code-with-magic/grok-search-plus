use grok_search::{app::AppState, config::Config, logging::init_logging, server::run};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::default();
    init_logging(&config);
    if config.using_deprecated_guda_env() {
        tracing::warn!("Detected deprecated GUDA_* environment variables. They are still supported for migration but no longer documented.");
    }
    run(AppState::new(config)).await
}
