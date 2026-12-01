use crate::{auth_middleware::AuthenticatedUser, AppState};
use axum::{
    extract::{Extension, State},
    http::StatusCode,
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
struct RegisterPushDeviceInput {
    token: String,
    platform: String,
}

pub(super) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/notifications/devices", post(register))
}

async fn register(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<RegisterPushDeviceInput>,
) -> Result<StatusCode, StatusCode> {
    let token = input.token.trim();
    if token.is_empty() || token.len() > 1024 {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !matches!(input.platform.as_str(), "android" | "ios" | "web") {
        return Err(StatusCode::BAD_REQUEST);
    }

    state
        .register_push_device(user.user_id, token, &input.platform)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}
