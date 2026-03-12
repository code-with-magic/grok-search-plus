use crate::app::AppState;
use crate::cli::{Command, parse_args};
use crate::http_compat::build_router;
use crate::tools::GrokSearchServer;
use anyhow::Result;
use rmcp::{ServiceExt, transport::stdio};
use tokio_util::sync::CancellationToken;

pub async fn run(state: AppState) -> Result<()> {
    match parse_args(std::env::args()) {
        Command::Stdio => run_stdio(state).await,
        Command::Http(args) => run_http(state, &args.bind).await,
        Command::Help => {
            print_help();
            Ok(())
        }
    }
}

async fn run_stdio(state: AppState) -> Result<()> {
    let service = GrokSearchServer::new(state).serve(stdio()).await?;
    let _ = service.waiting().await?;
    Ok(())
}

async fn run_http(state: AppState, bind: &str) -> Result<()> {
    let cancellation_token = CancellationToken::new();
    let router = build_router(state, cancellation_token.clone());
    let listener = tokio::net::TcpListener::bind(bind).await?;
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            cancellation_token.cancel();
        })
        .await?;
    Ok(())
}

fn print_help() {
    println!(
        "grok-search\n\nUSAGE:\n  grok-search\n  grok-search http --bind 127.0.0.1:8000\n  grok-search --help\n"
    );
}
