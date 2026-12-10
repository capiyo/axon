//! Private, user-scoped diary storage and API.
//! Entries are isolated by authenticated owner ID in MongoDB; no workspace
//! membership or agent credential can broaden access to another user's diary.
use crate::{auth_middleware::AuthenticatedUser, mongo_backend::MongoBackend, AppState};
use axum::{extract::{Extension, Path, Query, State}, http::StatusCode, routing, Json, Router};
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use mongodb::{bson::doc, options::{IndexOptions, FindOptions}, IndexModel};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

const COLLECTION: &str = "diary_entries";
const MAX_TITLE: usize = 240;
const MAX_CONTENT: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiaryEntry {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct DiaryStore {
    collection: mongodb::Collection<DiaryEntry>,
}

impl DiaryStore {
    pub async fn new(backend: MongoBackend) -> Result<Self, mongodb::error::Error> {
        let collection = backend.collection::<DiaryEntry>(COLLECTION);
        collection.create_index(
            IndexModel::builder()
                .keys(doc! { "owner_id": 1, "updated_at": -1 })
                .options(IndexOptions::builder().name("diary_owner_updated".to_owned()).build())
                .build(),
            None,
        ).await?;
        collection.create_index(
            IndexModel::builder()
                .keys(doc! { "id": 1, "owner_id": 1 })
                .options(IndexOptions::builder().unique(true).name("diary_id_owner_unique".to_owned()).build())
                .build(),
            None,
        ).await?;
        Ok(Self { collection })
    }

    pub(crate) async fn list(&self, owner_id: Uuid, limit: i64) -> Result<Vec<DiaryEntry>, mongodb::error::Error> {
        let options = FindOptions::builder().sort(doc! { "updated_at": -1 }).limit(Some(limit.clamp(1, 100))).build();
        let mut cursor = self.collection.find(doc! { "owner_id": owner_id.to_string() }, options).await?;
        let mut entries = Vec::new();
        while let Some(entry) = cursor.try_next().await? { entries.push(entry); }
        Ok(entries)
    }

    pub(crate) async fn create(&self, entry: DiaryEntry) -> Result<(), mongodb::error::Error> {
        self.collection.insert_one(entry, None).await?;
        Ok(())
    }

    async fn get(&self, owner_id: Uuid, id: Uuid) -> Result<Option<DiaryEntry>, mongodb::error::Error> {
        self.collection.find_one(doc! { "owner_id": owner_id.to_string(), "id": id.to_string() }, None).await
    }

    async fn update(&self, owner_id: Uuid, id: Uuid, title: String, content: String, tags: Vec<String>) -> Result<Option<DiaryEntry>, mongodb::error::Error> {
        let result = self.collection.update_one(
            doc! { "owner_id": owner_id.to_string(), "id": id.to_string() },
            doc! { "$set": { "title": title, "content": content, "tags": tags, "updated_at": mongodb::bson::DateTime::now() } },
            None,
        ).await?;
        if result.matched_count == 0 { return Ok(None); }
        self.get(owner_id, id).await
    }

    async fn delete(&self, owner_id: Uuid, id: Uuid) -> Result<bool, mongodb::error::Error> {
        let result = self.collection.delete_one(doc! { "owner_id": owner_id.to_string(), "id": id.to_string() }, None).await?;
        Ok(result.deleted_count == 1)
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateDiaryEntry {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
}
#[derive(Debug, Deserialize)]
pub struct UpdateDiaryEntry {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
}
#[derive(Debug, Deserialize)]
pub struct DiaryListQuery { pub limit: Option<i64> }

pub(crate) fn validate(title: &str, content: &str, tags: &[String]) -> bool {
    !title.trim().is_empty() && title.chars().count() <= MAX_TITLE
        && !content.trim().is_empty() && content.len() <= MAX_CONTENT
        && tags.len() <= 32 && tags.iter().all(|tag| !tag.trim().is_empty() && tag.len() <= 64)
}
fn unavailable() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"Diary storage is unavailable."})))
}
fn internal() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error":"Diary operation failed."})))
}

async fn list_entries(State(state): State<AppState>, Extension(user): Extension<Arc<AuthenticatedUser>>, Query(query): Query<DiaryListQuery>) -> Result<Json<Vec<DiaryEntry>>, (StatusCode, Json<serde_json::Value>)> {
    let store=state.diary.as_ref().ok_or_else(unavailable)?;
    store.list(user.user_id, query.limit.unwrap_or(50)).await.map(Json).map_err(|error| { tracing::error!(%error,"diary list failed"); internal() })
}
async fn create_entry(State(state): State<AppState>, Extension(user): Extension<Arc<AuthenticatedUser>>, Json(input): Json<CreateDiaryEntry>) -> Result<(StatusCode, Json<DiaryEntry>), (StatusCode, Json<serde_json::Value>)> {
    if !validate(&input.title,&input.content,&input.tags) { return Err((StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"Diary entry is invalid or exceeds field limits."})))); }
    let store=state.diary.as_ref().ok_or_else(unavailable)?;
    let now=Utc::now();
    let entry=DiaryEntry{id:Uuid::new_v4(),owner_id:user.user_id,title:input.title.trim().to_owned(),content:input.content,tags:input.tags,created_at:now,updated_at:now};
    store.create(entry.clone()).await.map_err(|error| { tracing::error!(%error,"diary create failed"); internal() })?;
    Ok((StatusCode::CREATED,Json(entry)))
}
async fn get_entry(State(state): State<AppState>, Extension(user): Extension<Arc<AuthenticatedUser>>, Path(id): Path<Uuid>) -> Result<Json<DiaryEntry>, (StatusCode, Json<serde_json::Value>)> {
    let store=state.diary.as_ref().ok_or_else(unavailable)?;
    store.get(user.user_id,id).await.map_err(|error| { tracing::error!(%error,"diary read failed"); internal() })?.map(Json).ok_or_else(|| (StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"Diary entry not found."}))))
}
async fn update_entry(State(state): State<AppState>, Extension(user): Extension<Arc<AuthenticatedUser>>, Path(id): Path<Uuid>, Json(input): Json<UpdateDiaryEntry>) -> Result<Json<DiaryEntry>, (StatusCode, Json<serde_json::Value>)> {
    if !validate(&input.title,&input.content,&input.tags) { return Err((StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"Diary entry is invalid or exceeds field limits."})))); }
    let store=state.diary.as_ref().ok_or_else(unavailable)?;
    store.update(user.user_id,id,input.title.trim().to_owned(),input.content,input.tags).await.map_err(|error| { tracing::error!(%error,"diary update failed"); internal() })?.map(Json).ok_or_else(|| (StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"Diary entry not found."}))))
}
async fn delete_entry(State(state): State<AppState>, Extension(user): Extension<Arc<AuthenticatedUser>>, Path(id): Path<Uuid>) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    let store=state.diary.as_ref().ok_or_else(unavailable)?;
    if store.delete(user.user_id,id).await.map_err(|error| { tracing::error!(%error,"diary delete failed"); internal() })? { Ok(StatusCode::NO_CONTENT) } else { Err((StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"Diary entry not found."})))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diary_validation_enforces_nonempty_and_bounded_private_content() {
        assert!(validate("A title", "A private note", &[]));
        assert!(!validate(" ", "A private note", &[]));
        assert!(!validate("A title", " ", &[]));
        assert!(!validate("A".repeat(MAX_TITLE + 1).as_str(), "note", &[]));
        assert!(!validate("A title", &"x".repeat(MAX_CONTENT + 1), &[]));
        assert!(!validate("A title", "note", &[" ".into()]));
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/diary", routing::get(list_entries).post(create_entry))
        .route("/api/v1/diary/:entry_id", routing::get(get_entry).put(update_entry).delete(delete_entry))
}
