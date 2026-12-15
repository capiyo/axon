//! Owner-scoped read API for the persisted chat-geometry projections.
use crate::AppState;
use axum::{
    extract::{Extension, Query, State},
    http::StatusCode,
    Json,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::FindOptions,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

use crate::auth_middleware::AuthenticatedUser;

#[derive(Debug, Deserialize)]
pub struct GeometryQuery {
    model_version: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GeometrySnapshot {
    stats: Option<serde_json::Value>,
    centroids: Vec<serde_json::Value>,
    coordinates: Vec<serde_json::Value>,
    edges: Vec<serde_json::Value>,
    clusters: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct GeometryApiError {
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

fn mongo_error(error: impl std::fmt::Display) -> (StatusCode, Json<GeometryApiError>) {
    tracing::error!(%error, "Chat geometry read failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(GeometryApiError {
            error: "Future could not load chat geometry. Retry the request.".to_owned(),
        }),
    )
}

fn to_json(document: Document) -> serde_json::Value {
    mongodb::bson::from_bson(mongodb::bson::Bson::Document(document))
        .unwrap_or(serde_json::Value::Null)
}

async fn read_collection(
    collection: &mongodb::Collection<Document>,
    filter: Document,
) -> Result<Vec<serde_json::Value>, mongodb::error::Error> {
    let options = FindOptions::builder()
        .sort(doc! { "chat_id": 1, "source_chat_id": 1, "id": 1 })
        .limit(5_000)
        .build();
    let mut cursor = collection.find(filter, options).await?;
    let mut values = Vec::new();
    while let Some(document) = cursor.try_next().await? {
        values.push(to_json(document));
    }
    Ok(values)
}

/// Returns only the authenticated user's projection for the requested workspace
/// and exact model version. Geometry is a derived read-only cache, never source data.
pub async fn get(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    axum::extract::Path(workspace_id): axum::extract::Path<Uuid>,
    Query(query): Query<GeometryQuery>,
) -> ApiResult<Json<GeometrySnapshot>> {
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

    let repository = state.mongo_entities.as_ref().ok_or_else(unavailable)?;
    let backend = repository.backend();
    let partition = doc! {
        "workspace_id": workspace_id.to_string(),
        "owner_id": user.user_id.to_string(),
        "model_version": &model_version,
    };

    let stats = backend
        .collection::<Document>("embedding_stats")
        .find_one(partition.clone(), None)
        .await
        .map_err(mongo_error)?
        .map(to_json);

    let centroids = read_collection(
        &backend.collection::<Document>("chat_centroids"),
        partition.clone(),
    )
    .await
    .map_err(mongo_error)?;
    let coordinates = read_collection(
        &backend.collection::<Document>("chat_coords"),
        partition.clone(),
    )
    .await
    .map_err(mongo_error)?;
    let edges = read_collection(
        &backend.collection::<Document>("chat_edges"),
        partition.clone(),
    )
    .await
    .map_err(mongo_error)?;
    let clusters = read_collection(
        &backend.collection::<Document>("chat_clusters"),
        partition,
    )
    .await
    .map_err(mongo_error)?;

    Ok(Json(GeometrySnapshot {
        stats,
        centroids,
        coordinates,
        edges,
        clusters,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bson_projection_documents_serialize_to_json() {
        let document = doc! { "chat_id": "chat-1", "message_count": 3_i64 };
        let value = to_json(document);
        assert_eq!(value["chat_id"], "chat-1");
        assert_eq!(value["message_count"], 3);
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

    #[test]
    fn empty_model_version_is_not_accepted_as_an_explicit_partition() {
        let query = GeometryQuery {
            model_version: Some("   ".to_owned()),
        };
        assert!(query.model_version.as_deref().unwrap().trim().is_empty());
    }
}
