//! Durable MongoDB history for workspace-scoped Session execution events.
use crate::{mongo_backend::MongoBackend, realtime::RealtimeEvent};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{FindOneAndUpdateOptions, FindOptions, IndexOptions, ReturnDocument},
    IndexModel,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum RealtimeEventStoreError {
    #[error("MongoDB operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("event sequence could not be allocated")]
    MissingSequence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EventSequence {
    workspace_id: String,
    chat_scope_id: String,
    sequence: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRealtimeEvent {
    event_id: String,
    workspace_id: String,
    chat_scope_id: String,
    sequence: i64,
    recipient_user_id: Option<String>,
    emitted_at: chrono::DateTime<chrono::Utc>,
    event: RealtimeEvent,
}

#[derive(Clone)]
pub struct MongoRealtimeEventStore {
    backend: MongoBackend,
}

impl MongoRealtimeEventStore {
    pub fn new(backend: MongoBackend) -> Self {
        Self { backend }
    }

    pub async fn ensure_indexes(&self) -> Result<(), RealtimeEventStoreError> {
        self.backend.collection::<StoredRealtimeEvent>("session_execution_events")
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "event_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            ).await?;
        self.backend.collection::<StoredRealtimeEvent>("session_execution_events")
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "workspace_id": 1, "chat_scope_id": 1, "sequence": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            ).await?;
        self.backend.collection::<EventSequence>("session_execution_event_sequences")
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "workspace_id": 1, "chat_scope_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            ).await?;
        self.backend.collection::<StoredRealtimeEvent>("session_execution_events")
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "workspace_id": 1, "chat_scope_id": 1, "recipient_user_id": 1, "sequence": 1 })
                    .build(),
                None,
            ).await?;
        Ok(())
    }

    /// Append once by stable event id and return its workspace/Session sequence.
    /// A retry of the same event never allocates a second sequence.
    pub async fn append(&self, event: &RealtimeEvent) -> Result<i64, RealtimeEventStoreError> {
        let workspace_id = event.workspace_id.to_string();
        let chat_scope_id = event.chat_id.map(|id| id.to_string()).unwrap_or_else(|| "_workspace".to_owned());
        let events = self.backend.collection::<StoredRealtimeEvent>("session_execution_events");
        if let Some(existing) = events.find_one(doc! { "event_id": &event.id }, None).await? {
            return Ok(existing.sequence);
        }

        let sequence = self.backend.collection::<EventSequence>("session_execution_event_sequences")
            .find_one_and_update(
                doc! { "workspace_id": &workspace_id, "chat_scope_id": &chat_scope_id },
                doc! {
                    "$inc": { "sequence": 1_i64 },
                    "$setOnInsert": {
                        "workspace_id": &workspace_id,
                        "chat_scope_id": &chat_scope_id
                    }
                },
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?
            .ok_or(RealtimeEventStoreError::MissingSequence)?
            .sequence;

        let mut persisted_event = event.clone();
        persisted_event.sequence = Some(sequence);
        let document = StoredRealtimeEvent {
            event_id: event.id.clone(),
            workspace_id,
            chat_scope_id,
            sequence,
            recipient_user_id: event.recipient_user_id.map(|id| id.to_string()),
            emitted_at: event.emitted_at,
            event: persisted_event,
        };
        match events.insert_one(document, None).await {
            Ok(_) => Ok(sequence),
            Err(error) if error.to_string().contains("E11000") => {
                let existing = events.find_one(doc! { "event_id": &event.id }, None).await?;
                existing.map(|item| item.sequence).ok_or_else(|| error.into())
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Return an ordered, bounded replay window for one workspace/Session.
    /// Private events are visible only to their recipient; workspace events are
    /// visible to every authorized member.
    pub async fn list(
        &self,
        workspace_id: Uuid,
        chat_id: Option<Uuid>,
        user_id: Uuid,
        after_sequence: i64,
        limit: usize,
    ) -> Result<Vec<RealtimeEvent>, RealtimeEventStoreError> {
        let chat_scope_id = chat_id.map(|id| id.to_string()).unwrap_or_else(|| "_workspace".to_owned());
        let mut filter = doc! {
            "workspace_id": workspace_id.to_string(),
            "chat_scope_id": chat_scope_id,
            "sequence": { "$gt": after_sequence.max(0) },
            "$or": [
                { "recipient_user_id": mongodb::bson::Bson::Null },
                { "recipient_user_id": user_id.to_string() }
            ]
        };
        // Keep the query shape explicit so a Session cannot read another
        // Session's execution history by supplying an arbitrary cursor.
        filter.insert("chat_scope_id", chat_scope_id);
        let options = FindOptions::builder()
            .sort(doc! { "sequence": 1 })
            .limit(Some(limit.clamp(1, 500) as i64))
            .build();
        let mut cursor = self.backend.collection::<StoredRealtimeEvent>("session_execution_events")
            .find(filter, options).await?;
        let mut events = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            events.push(document.event);
        }
        Ok(events)
    }
}
