use std::{collections::HashMap, convert::Infallible, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use futures::StreamExt;
use rmcp::{
    model::{ClientJsonRpcMessage, ClientRequest},
    serve_server,
    transport::{
        TransportAdapterIdentity, WorkerTransport,
        streamable_http_server::{
            session::{
                ServerSseMessage,
                local::{LocalSessionHandle, SessionConfig, create_local_session},
            },
            tower::{StreamableHttpServerConfig, StreamableHttpService},
        },
    },
};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{Mutex, RwLock, mpsc};
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::app::AppState;
use crate::tools::GrokSearchServer;

#[derive(Clone)]
struct RouterState {
    app: AppState,
    legacy_sse: LegacySseState,
}

#[derive(Clone)]
struct LegacySseState {
    sessions: Arc<RwLock<HashMap<String, Arc<LegacySseSession>>>>,
}

struct LegacySseSession {
    handle: LocalSessionHandle,
    outbound_tx: mpsc::Sender<LegacyOutboundEvent>,
    lifecycle: Mutex<LegacySessionLifecycle>,
}

#[derive(Clone)]
enum LegacyOutboundEvent {
    Endpoint(String),
    Message(ServerSseMessage),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LegacySessionLifecycle {
    AwaitingInitialize,
    Running,
}

#[derive(Deserialize)]
struct MessageQuery {
    #[serde(rename = "sessionId")]
    session_id: String,
}

pub fn build_router(
    state: AppState,
    cancellation_token: CancellationToken,
) -> Router {
    let router_state = RouterState {
        app: state.clone(),
        legacy_sse: LegacySseState {
            sessions: Arc::new(RwLock::new(HashMap::new())),
        },
    };

    let service_state = state.clone();
    let streamable_http = StreamableHttpService::new(
        move || Ok(GrokSearchServer::new(service_state.clone())),
        rmcp::transport::streamable_http_server::session::local::LocalSessionManager::default()
            .into(),
        StreamableHttpServerConfig {
            cancellation_token: cancellation_token.child_token(),
            ..Default::default()
        },
    );

    Router::new()
        .route("/health", get(health))
        .route("/sse", get(legacy_sse_connect))
        .route("/messages", post(legacy_sse_messages))
        .nest_service("/mcp", streamable_http)
        .with_state(router_state)
}

async fn health(State(_state): State<RouterState>) -> impl IntoResponse {
    Json(json!({"status": "ok"}))
}

async fn legacy_sse_connect(State(state): State<RouterState>) -> Response {
    tracing::debug!("legacy SSE connect request received");
    match create_legacy_session(state).await {
        Ok((session_id, outbound_rx)) => legacy_sse_response(session_id, outbound_rx).into_response(),
        Err(response) => response,
    }
}

async fn legacy_sse_messages(
    State(state): State<RouterState>,
    Query(query): Query<MessageQuery>,
    Json(message): Json<ClientJsonRpcMessage>,
) -> Response {
    let session = {
        let sessions = state.legacy_sse.sessions.read().await;
        sessions.get(&query.session_id).cloned()
    };

    let Some(session) = session else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "Unknown legacy SSE session"})),
        )
            .into_response();
    };

    let mut lifecycle = session.lifecycle.lock().await;
    match *lifecycle {
        LegacySessionLifecycle::AwaitingInitialize => match message {
            ClientJsonRpcMessage::Request(request)
                if matches!(request.request, ClientRequest::InitializeRequest(_)) =>
            {
                match session
                    .handle
                    .initialize(ClientJsonRpcMessage::Request(request))
                    .await
                {
                    Ok(response) => {
                        if let Err(error) =
                            attach_legacy_common_stream(&query.session_id, session.clone()).await
                        {
                            tracing::error!(session_id = %query.session_id, %error, "failed to attach legacy SSE common stream after initialize");
                            return (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                Json(json!({"error": error})),
                            )
                                .into_response();
                        }

                        *lifecycle = LegacySessionLifecycle::Running;
                        drop(lifecycle);

                        let send_result = session
                            .outbound_tx
                            .send(LegacyOutboundEvent::Message(ServerSseMessage {
                                event_id: None,
                                message: Some(Arc::new(response)),
                                retry: None,
                            }))
                            .await;
                        if send_result.is_err() {
                            tracing::warn!(session_id = %query.session_id, "legacy SSE initialize response dropped because the SSE stream closed");
                        }

                        StatusCode::ACCEPTED.into_response()
                    }
                    Err(error) => {
                        tracing::error!(session_id = %query.session_id, ?error, "legacy SSE initialize failed");
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({"error": format!("Failed to initialize legacy SSE session: {error}")})),
                        )
                            .into_response()
                    }
                }
            }
            _ => (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "Legacy SSE sessions require initialize as the first /messages request"})),
            )
                .into_response(),
        },
        LegacySessionLifecycle::Running => {
            drop(lifecycle);
            match session.handle.push_message(message, None).await {
                Ok(()) => StatusCode::ACCEPTED.into_response(),
                Err(error) => {
                    tracing::error!(session_id = %query.session_id, ?error, "legacy SSE message forwarding failed");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({"error": format!("Failed to forward legacy SSE message: {error}")})),
                    )
                        .into_response()
                }
            }
        }
    }
}

async fn create_legacy_session(
    state: RouterState,
) -> Result<(String, mpsc::Receiver<LegacyOutboundEvent>), Response> {
    let session_id = Uuid::new_v4().to_string();
    let session_config = SessionConfig {
        channel_capacity: 32,
        keep_alive: Some(Duration::from_secs(300)),
    };
    let (handle, worker) = create_local_session(session_id.clone(), session_config.clone());

    let (outbound_tx, outbound_rx) = mpsc::channel(session_config.channel_capacity);
    let session = Arc::new(LegacySseSession {
        handle: handle.clone(),
        outbound_tx: outbound_tx.clone(),
        lifecycle: Mutex::new(LegacySessionLifecycle::AwaitingInitialize),
    });

    state
        .legacy_sse
        .sessions
        .write()
        .await
        .insert(session_id.clone(), session);

    let transport = WorkerTransport::spawn(worker);
    let service_state = state.app.clone();
    let sessions = state.legacy_sse.sessions.clone();
    let cleanup_session_id = session_id.clone();
    tokio::spawn(async move {
        let service = serve_server::<_, _, _, TransportAdapterIdentity>(
            GrokSearchServer::new(service_state),
            transport,
        )
        .await;

        match service {
            Ok(service) => {
                let _ = service.waiting().await;
            }
            Err(error) => {
                tracing::error!(session_id = %cleanup_session_id, ?error, "legacy SSE service terminated during startup");
            }
        }

        sessions.write().await.remove(&cleanup_session_id);
    });

    let endpoint = format!("/messages?sessionId={session_id}");
    let send_result = handle_legacy_endpoint_event(&session_id, endpoint, &state).await;
    if let Err(response) = send_result {
        return Err(response);
    }

    Ok((session_id, outbound_rx))
}

async fn handle_legacy_endpoint_event(
    session_id: &str,
    endpoint: String,
    state: &RouterState,
) -> Result<(), Response> {
    let session = {
        let sessions = state.legacy_sse.sessions.read().await;
        sessions.get(session_id).cloned()
    };

    let Some(session) = session else {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "Legacy SSE session disappeared before the endpoint event was sent"})),
        )
            .into_response());
    };

    tracing::debug!(session_id = %session_id, endpoint = %endpoint, "queueing legacy SSE endpoint event");
    session
        .outbound_tx
        .send(LegacyOutboundEvent::Endpoint(endpoint))
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "Legacy SSE endpoint stream closed before initialization"})),
            )
                .into_response()
        })?;

    Ok(())
}

async fn attach_legacy_common_stream(
    session_id: &str,
    session: Arc<LegacySseSession>,
) -> Result<(), String> {
    let common_rx = session
        .handle
        .establish_common_channel()
        .await
        .map_err(|error| format!("Failed to establish legacy SSE common stream: {error}"))?;

    let outbound_tx = session.outbound_tx.clone();
    let forward_session_id = session_id.to_owned();
    tokio::spawn(async move {
        let mut receiver = common_rx.inner;
        while let Some(message) = receiver.recv().await {
            if outbound_tx
                .send(LegacyOutboundEvent::Message(message))
                .await
                .is_err()
            {
                tracing::debug!(session_id = %forward_session_id, "legacy SSE stream closed while forwarding session messages");
                break;
            }
        }
    });

    Ok(())
}

fn legacy_sse_response(
    session_id: String,
    outbound_rx: mpsc::Receiver<LegacyOutboundEvent>,
) -> Sse<impl futures::Stream<Item = Result<Event, Infallible>>> {
    let stream = ReceiverStream::new(outbound_rx).map(move |event| {
        match &event {
            LegacyOutboundEvent::Endpoint(endpoint) => {
                tracing::debug!(session_id = %session_id, endpoint = %endpoint, "sending legacy SSE endpoint event");
            }
            LegacyOutboundEvent::Message(message) => {
                tracing::debug!(session_id = %session_id, event_id = ?message.event_id, has_payload = message.message.is_some(), "sending legacy SSE message event");
            }
        }
        Ok(legacy_event(event))
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

fn legacy_event(event: LegacyOutboundEvent) -> Event {
    match event {
        LegacyOutboundEvent::Endpoint(endpoint) => Event::default().event("endpoint").data(endpoint),
        LegacyOutboundEvent::Message(message) => {
            let mut event = Event::default();

            if let Some(event_id) = message.event_id {
                event = event.id(event_id);
            }

            if let Some(retry) = message.retry {
                event = event.retry(retry);
            }

            match message.message {
                Some(message) => {
                    let payload =
                        serde_json::to_string(message.as_ref()).expect("valid server json-rpc message");
                    event.event("message").data(payload)
                }
                None => event.data(""),
            }
        }
    }
}
