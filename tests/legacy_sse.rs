use std::time::Duration;

use futures::StreamExt;
use grok_search::{app::AppState, config::Config, http_compat::build_router};
use reqwest::Client;
use tokio_util::sync::CancellationToken;

async fn read_sse_event<S, B>(
    stream: &mut S,
    buffer: &mut String,
) -> anyhow::Result<Vec<String>>
where
    S: futures::Stream<Item = Result<B, reqwest::Error>> + Unpin,
    B: AsRef<[u8]>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some((event, rest)) = split_event(buffer) {
            *buffer = rest;
            return Ok(event);
        }

        let now = tokio::time::Instant::now();
        if now >= deadline {
            anyhow::bail!("timed out while reading SSE event");
        }

        let chunk = tokio::time::timeout_at(deadline, stream.next()).await?;
        match chunk {
            Some(Ok(bytes)) => buffer.push_str(&String::from_utf8_lossy(bytes.as_ref())),
            Some(Err(error)) => return Err(error.into()),
            None => {
                if !buffer.is_empty() {
                    anyhow::bail!("unexpected EOF while reading SSE event: {buffer:?}");
                }
                anyhow::bail!("unexpected EOF while reading SSE event");
            }
        }
    }
}

fn split_event(buffer: &str) -> Option<(Vec<String>, String)> {
    let separator = if let Some(index) = buffer.find("\r\n\r\n") {
        (index, 4)
    } else if let Some(index) = buffer.find("\n\n") {
        (index, 2)
    } else {
        return None;
    };

    let (index, separator_len) = separator;
    let raw = &buffer[..index];
    let rest = buffer[index + separator_len..].to_string();
    let lines = raw
        .lines()
        .map(|line| line.trim_end_matches('\r').to_string())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    Some((lines, rest))
}

#[tokio::test]
async fn legacy_sse_transport_supports_initialize_and_list_tools() -> anyhow::Result<()> {
    let cancellation_token = CancellationToken::new();
    let router = build_router(AppState::new(Config::default()), cancellation_token.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                cancellation_token.cancelled().await;
            })
            .await
    });

    let client = Client::builder().no_proxy().build()?;
    let response = client
        .get(format!("http://{addr}/sse"))
        .send()
        .await?
        .error_for_status()?;
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();

    let endpoint_event = read_sse_event(&mut stream, &mut buffer).await?;
    assert!(
        endpoint_event.iter().any(|line| line == "event: endpoint"),
        "missing endpoint event: {endpoint_event:?}"
    );
    let endpoint = endpoint_event
        .iter()
        .find_map(|line| line.strip_prefix("data: "))
        .ok_or_else(|| anyhow::anyhow!("missing endpoint data: {endpoint_event:?}"))?;

    let initialize = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "legacy-sse-test", "version": "0.1.0" }
        }
    });
    let init_status = client
        .post(format!("http://{addr}{endpoint}"))
        .json(&initialize)
        .send()
        .await?;
    assert_eq!(init_status.status(), reqwest::StatusCode::ACCEPTED);

    let initialize_event = read_sse_event(&mut stream, &mut buffer).await?;
    let initialize_payload = initialize_event
        .iter()
        .find_map(|line| line.strip_prefix("data: "))
        .ok_or_else(|| anyhow::anyhow!("missing initialize payload: {initialize_event:?}"))?;
    let initialize_json: serde_json::Value = serde_json::from_str(initialize_payload)?;
    assert_eq!(initialize_json["id"], 1);

    let initialized_notification = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {}
    });
    let notif_status = client
        .post(format!("http://{addr}{endpoint}"))
        .json(&initialized_notification)
        .send()
        .await?;
    assert_eq!(notif_status.status(), reqwest::StatusCode::ACCEPTED);

    let list_tools = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });
    let list_status = client
        .post(format!("http://{addr}{endpoint}"))
        .json(&list_tools)
        .send()
        .await?;
    assert_eq!(list_status.status(), reqwest::StatusCode::ACCEPTED);

    let list_event = read_sse_event(&mut stream, &mut buffer).await?;
    let list_payload = list_event
        .iter()
        .find_map(|line| line.strip_prefix("data: "))
        .ok_or_else(|| anyhow::anyhow!("missing list tools payload: {list_event:?}"))?;
    let list_json: serde_json::Value = serde_json::from_str(list_payload)?;
    assert_eq!(list_json["id"], 2);
    assert!(
        list_json["result"]["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty()),
        "expected non-empty tool list: {list_json}"
    );

    server.abort();
    let _ = server.await;
    Ok(())
}
