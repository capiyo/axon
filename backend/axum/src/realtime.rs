//! Authenticated workspace realtime transport.
use crate::{auth_middleware::AuthenticatedUser, AppState};
use axum::{
    extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Extension, Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RealtimeEvent {
    pub id: String,
    pub workspace_id: Uuid,
    pub chat_id: Option<Uuid>,
    /// When set, deliver only to this workspace member (private Session events).
    pub recipient_user_id: Option<Uuid>,
    pub kind: String,
    pub payload: serde_json::Value,
    pub emitted_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    pub sequence: Option<i64>,
}

impl RealtimeEvent {
    pub fn new(workspace_id: Uuid, chat_id: Option<Uuid>, kind: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            workspace_id,
            chat_id,
            recipient_user_id: None,
            kind: kind.into(),
            payload,
            emitted_at: chrono::Utc::now(),
            sequence: None,
        }
    }

    pub fn new_for_user(
        workspace_id: Uuid,
        chat_id: Option<Uuid>,
        recipient_user_id: Uuid,
        kind: impl Into<String>,
        payload: serde_json::Value,
    ) -> Self {
        let mut event = Self::new(workspace_id, chat_id, kind, payload);
        event.recipient_user_id = Some(recipient_user_id);
        event
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/workspaces/:workspace_id/realtime/ticket", post(create_ticket))
        .route("/api/v1/workspaces/:workspace_id/realtime", get(websocket))
        .route("/api/v1/workspaces/:workspace_id/realtime/events", get(list_events))
}

#[derive(Debug, Deserialize)]
struct RealtimeHistoryQuery {
    #[serde(default)]
    chat_id: Option<Uuid>,
    #[serde(default)]
    after: i64,
    #[serde(default = "default_history_limit")]
    limit: usize,
}

fn default_history_limit() -> usize {
    100
}

/// Durable replay endpoint used after reconnects, refreshes and stream gaps.
async fn list_events(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<RealtimeHistoryQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    match state.is_workspace_member(user.user_id, workspace_id).await {
        Ok(true) => {}
        Ok(false) => return Err((StatusCode::NOT_FOUND, Json(json!({"error":"Workspace not found."})))),
        Err(error) => {
            tracing::error!(%error, %workspace_id, "realtime history membership check failed");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"Realtime authorization could not be verified."}))));
        }
    }
    let store = state.realtime_event_store.as_ref().ok_or_else(|| (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({"error":"Durable Session event history is unavailable."})),
    ))?;
    let events = store.list(
        workspace_id,
        query.chat_id,
        user.user_id,
        query.after,
        query.limit,
    ).await.map_err(|error| {
        tracing::error!(%error, %workspace_id, "durable Session event history query failed");
        (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"Session event history could not be loaded."})))
    })?;
    let count = events.len();
    Ok(Json(json!({"events":events,"count":count})))
}

async fn create_ticket(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    match state.is_workspace_member(user.user_id, workspace_id).await {
        Ok(true) => {}
        Ok(false) => return Err((StatusCode::NOT_FOUND, Json(json!({"error":"Workspace not found."})))),
        Err(error) => {
            tracing::error!(%error, %workspace_id, "realtime ticket membership check failed");
            return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error":"Realtime authorization could not be verified."}))));
        }
    }
    let ticket = state.issue_realtime_ticket(user, workspace_id).await;
    Ok(Json(json!({"ticket":ticket,"expires_in_seconds":45})))
}

async fn websocket(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    upgrade: WebSocketUpgrade,
) -> impl IntoResponse {
    match state.is_workspace_member(user.user_id, workspace_id).await {
        Ok(true) => upgrade.on_upgrade(move |socket| stream_events(socket, state, workspace_id, user.user_id)),
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, %workspace_id, "realtime websocket membership check failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn stream_events(mut socket: WebSocket, state: AppState, workspace_id: Uuid, user_id: Uuid) {
    let mut events = state.subscribe_realtime().await;
    let mut heartbeat = tokio::time::interval(Duration::from_secs(25));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            event = events.recv() => {
                match event {
                    Ok(event) if event.workspace_id == workspace_id && event.recipient_user_id.map_or(true, |recipient| recipient == user_id) => {
                        let Ok(serialized) = serde_json::to_string(&event) else { continue; };
                        if socket.send(Message::Text(serialized)).await.is_err() { break; }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        let gap = json!({"kind":"stream.gap","payload":{"skipped":skipped},"workspace_id":workspace_id});
                        if socket.send(Message::Text(gap.to_string())).await.is_err() { break; }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() { break; }
                    }
                    Some(Ok(Message::Text(text))) if text.len() <= 256 && text == "ping" => {
                        if socket.send(Message::Text("pong".to_owned())).await.is_err() { break; }
                    }
                    Some(Ok(_)) => {}
                }
            }
            _ = heartbeat.tick() => {
                if socket.send(Message::Ping(Vec::new())).await.is_err() { break; }
            }
        }
    }
}
