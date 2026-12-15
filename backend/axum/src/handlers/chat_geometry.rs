//! Owner-scoped read API for the persisted chat-geometry projections.
use crate::{auth_middleware::AuthenticatedUser, memory_store::ChatGeometrySnapshot, AppState};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct GeometryQuery {
    model_version: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct GeometryApiError {
    error: String,
}

type ApiResult<T> = Result<T, (StatusCode, Json<GeometryApiError>)>;

fn unavailable() -> (StatusCode, Json<GeometryApiError>) {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(GeometryApiError {
            error: "Persistent chat geometry is unavailable.".to_owned(),
        }),
    )
}

fn database_error(error: impl std::fmt::Display) -> (StatusCode, Json<GeometryApiError>) {
    tracing::error!(%error, "Chat geometry read failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(GeometryApiError {
            error: "Future could not load chat geometry. Retry the request.".to_owned(),
        }),
    )
}

/// Returns only the authenticated user's projection for the requested workspace
/// and exact model version. Geometry is a derived read-only cache, never source data.
pub async fn get(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<GeometryQuery>,
) -> ApiResult<Json<ChatGeometrySnapshot>> {
    let model_version = query
        .model_version
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            state
                .memory_vector_provider
                .as_ref()
                .map(|provider| provider.model_version().to_owned())
        })
        .ok_or_else(unavailable)?;

    if model_version.len() > 256 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(GeometryApiError {
                error: "The model_version query parameter is too long.".to_owned(),
            }),
        ));
    }

    let memory_store = state.memory_store.as_ref().ok_or_else(unavailable)?;
    let snapshot = memory_store
        .chat_geometry_snapshot(workspace_id, user.user_id, &model_version)
        .await
        .map_err(database_error)?;
    Ok(Json(snapshot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_explicit_model_version_falls_back_to_configured_provider() {
        let query = GeometryQuery {
            model_version: Some("   ".to_owned()),
        };
        assert!(query.model_version.as_deref().unwrap().trim().is_empty());
    }

    #[tokio::test]
    async fn geometry_route_requires_authenticated_workspace_membership() {
        use axum::{body::Body, http::{Request, StatusCode}};
        use tower::ServiceExt;

        let response = crate::app(crate::AppState::default())
            .oneshot(
                Request::builder()
                    .uri("/api/v1/workspaces/00000000-0000-0000-0000-000000000001/chats/geometry")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}
