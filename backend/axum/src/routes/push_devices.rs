use crate::{auth_middleware::AuthenticatedUser, AppState};
use axum::{
    extract::{Extension, State},
    http::StatusCode,
    routing::{delete, post},
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
struct PushDeviceInput {
    token: String,
    platform: Option<String>,
}

pub(super) fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v1/notifications/devices",
        post(register).delete(unregister),
    )
}

async fn register(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<PushDeviceInput>,
) -> Result<StatusCode, StatusCode> {
    let token = input.token.trim();
    let platform = input.platform.as_deref().unwrap_or_default();
    if token.is_empty() || token.len() > 1024 {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !matches!(platform, "android" | "ios" | "web") {
        return Err(StatusCode::BAD_REQUEST);
    }

    state
        .register_push_device(user.user_id, token, platform)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unregister(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<PushDeviceInput>,
) -> Result<StatusCode, StatusCode> {
    let token = input.token.trim();
    if token.is_empty() || token.len() > 1024 {
        return Err(StatusCode::BAD_REQUEST);
    }

    state
        .unregister_push_device(user.user_id, token)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}
