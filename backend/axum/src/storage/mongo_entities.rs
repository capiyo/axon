//! Transactional MongoDB persistence for core entities, audit events and task leases.
use crate::{
    audit::AuditEvent,
    mongo_backend::{MongoBackend, MongoBackendError},
    storage::{EntityKind, StorageMutation, StoredEntity},
};
use chrono::Utc;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, to_document},
    options::{FindOneAndUpdateOptions, FindOptions, ReturnDocument},
    Collection,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;
use uuid::Uuid;

const MAX_LIST_LIMIT: i64 = 10_000;

#[derive(Debug, Error)]
pub enum MongoEntityError {
    #[error("MongoDB operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("MongoDB backend failed: {0}")]
    Backend(#[from] MongoBackendError),
    #[error("document serialization failed: {0}")]
    Serialization(#[from] mongodb::bson::ser::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EntityDocument {
    kind: String,
    id: String,
    workspace_id: Option<String>,
    created_at: String,
    payload: StoredEntity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AuditDocument {
    event_id: Uuid,
    workspace_id: Option<String>,
    occurred_at: String,
    event: AuditEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskLeaseDocument {
    task_id: String,
    owner_token: String,
    expires_at: String,
}

#[derive(Clone)]
pub struct MongoEntityRepository {
    backend: MongoBackend,
    entities: Collection<EntityDocument>,
    audit_events: Collection<AuditDocument>,
    task_leases: Collection<TaskLeaseDocument>,
}

impl MongoEntityRepository {
    pub fn new(backend: MongoBackend) -> Self {
        let entities = backend.collection("entities");
        let audit_events = backend.collection("audit_events");
        let task_leases = backend.collection("task_execution_leases");
        Self {
            backend,
            entities,
            audit_events,
            task_leases,
        }
    }

    pub fn backend(&self) -> &MongoBackend {
        &self.backend
    }

    pub async fn ping(&self) -> Result<(), MongoEntityError> {
        self.backend.ping().await?;
        Ok(())
    }

    /// Entity changes and their audit record commit in one MongoDB transaction.
    pub async fn apply(&self, mutation: StorageMutation) -> Result<(), MongoEntityError> {
        let mut session = self.backend.client().start_session(None).await?;
        session.start_transaction(None).await?;
        let mut entities = Vec::with_capacity(1 + mutation.related_entities.len());
        entities.push(mutation.entity);
        entities.extend(mutation.related_entities);

        for entity in entities {
            let stored = EntityDocument {
                kind: entity.kind().as_str().to_owned(),
                id: entity.id().to_string(),
                workspace_id: entity.workspace_id().map(|id| id.to_string()),
                created_at: entity.created_at().to_rfc3339(),
                payload: entity,
            };
            self.entities
                .replace_one_with_session(
                    doc! { "kind": &stored.kind, "id": &stored.id },
                    stored,
                    mongodb::options::ReplaceOptions::builder()
                        .upsert(true)
                        .build(),
                    &mut session,
                )
                .await?;
        }

        let event = mutation.audit;
        let audit = AuditDocument {
            event_id: event.event_id,
            workspace_id: event.workspace_id.map(|id| id.to_string()),
            occurred_at: event.occurred_at.to_rfc3339(),
            event,
        };
        self.audit_events
            .insert_one_with_session(audit, None, &mut session)
            .await?;
        session.commit_transaction().await?;
        Ok(())
    }

    pub async fn list_entities(
        &self,
        kind: EntityKind,
        workspace_id: Option<Uuid>,
        requested_limit: Option<i64>,
    ) -> Result<Vec<StoredEntity>, MongoEntityError> {
        let mut filter = doc! { "kind": kind.as_str() };
        if let Some(workspace_id) = workspace_id {
            filter.insert("workspace_id", workspace_id.to_string());
        }
        let options = FindOptions::builder()
            .sort(doc! { "created_at": 1, "id": 1 })
            .limit(Some(
                requested_limit
                    .unwrap_or(MAX_LIST_LIMIT)
                    .clamp(1, MAX_LIST_LIMIT),
            ))
            .build();
        let mut cursor = self.entities.find(filter, options).await?;
        let mut items = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            items.push(document.payload);
        }
        Ok(items)
    }

    pub async fn list_audit_events(
        &self,
        workspace_id: Uuid,
        requested_limit: Option<i64>,
    ) -> Result<Vec<AuditEvent>, MongoEntityError> {
        let options = FindOptions::builder()
            .sort(doc! { "occurred_at": 1, "event_id": 1 })
            .limit(Some(
                requested_limit
                    .unwrap_or(MAX_LIST_LIMIT)
                    .clamp(1, MAX_LIST_LIMIT),
            ))
            .build();
        let mut cursor = self
            .audit_events
            .find(doc! { "workspace_id": workspace_id.to_string() }, options)
            .await?;
        let mut events = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            events.push(document.event);
        }
        Ok(events)
    }

    /// Acquire or renew a task lease with one atomic conditional update.
    pub async fn claim_task_execution(
        &self,
        task_id: Uuid,
        owner_token: Uuid,
        lease_duration: Duration,
    ) -> Result<bool, MongoEntityError> {
        let now = Utc::now();
        let task_id = task_id.to_string();
        let owner_token = owner_token.to_string();
        let expires_at =
            (now + chrono::Duration::from_std(lease_duration).unwrap_or_default()).to_rfc3339();
        let filter = doc! {
            "task_id": &task_id,
            "$or": [
                { "owner_token": &owner_token },
                { "expires_at": { "$lte": now.to_rfc3339() } },
            ],
        };
        let update = doc! {
            "$set": {
                "task_id": &task_id,
                "owner_token": &owner_token,
                "expires_at": &expires_at,
            }
        };
        let options = FindOneAndUpdateOptions::builder()
            .upsert(true)
            .return_document(ReturnDocument::After)
            .build();
        match self
            .task_leases
            .find_one_and_update(filter, update, options)
            .await
        {
            Ok(Some(lease)) => Ok(lease.owner_token == owner_token),
            Ok(None) => Ok(false),
            Err(error) if error.to_string().contains("E11000") => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    pub async fn release_task_execution(
        &self,
        task_id: Uuid,
        owner_token: Uuid,
    ) -> Result<(), MongoEntityError> {
        self.task_leases
            .delete_one(
                doc! {
                    "task_id": task_id.to_string(),
                    "owner_token": owner_token.to_string(),
                },
                None,
            )
            .await?;
        Ok(())
    }

    pub fn entity_document(
        entity: &StoredEntity,
    ) -> Result<mongodb::bson::Document, MongoEntityError> {
        Ok(to_document(entity)?)
    }
}
