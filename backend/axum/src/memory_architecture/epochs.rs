//! MongoDB-native QKV memory indexing, immutable epochs, and progressive retrieval.
//! MongoDB is the sole durable store. Epoch snapshots pin exact index records so
//! later lifecycle changes cannot silently rewrite an agent's existing context.
use crate::{
    memory_architecture::{
        pareto_select, qkv_attention, AttentionMemory, AttentionQuery, ParetoPolicy, QoinVector,
    },
    mongo_backend::{MongoBackend, MongoBackendError},
};
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{FindOneAndUpdateOptions, ReturnDocument},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum MemoryArchitectureError {
    #[error("MongoDB operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("MongoDB backend operation failed: {0}")]
    Backend(#[from] MongoBackendError),
    #[error("memory attention failed: {0}")]
    Attention(#[from] crate::memory_architecture::AttentionError),
    #[error("memory serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("memory epoch or session was not found")]
    NotFound,
    #[error("memory source is not approved or is outside this workspace")]
    UnauthorizedSource,
    #[error("memory index metadata is invalid")]
    InvalidMetadata,
    #[error("unique index migration found duplicate key values; migration was stopped")]
    DuplicateUniqueIndexValues,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEpoch {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub epoch_number: i64,
    pub published_at: DateTime<Utc>,
    pub source_event_sequence: i64,
    pub indexed_memory_count: i64,
    pub snapshot_digest: String,
    pub qoin_scoring_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexMemoryInput {
    pub workspace_id: Uuid,
    pub chat_id: Uuid,
    pub memory_id: Uuid,
    pub task_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub owner_agent_id: Option<Uuid>,
    pub visibility: String,
    pub vector: QoinVector,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
    pub outcome_score: f32,
    pub evidence_score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexChatMessageInput {
    pub workspace_id: Uuid,
    pub chat_id: Uuid,
    pub message_id: Uuid,
    pub vector: QoinVector,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
    pub evidence_score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoverMemory {
    pub memory_id: Uuid,
    pub source_kind: String,
    pub source_event_sequence: i64,
    pub payload_json: String,
    pub attention_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandoverContext {
    pub session_id: Uuid,
    pub epoch: MemoryEpoch,
    pub initial: Vec<HandoverMemory>,
    pub deferred_count: usize,
    pub achieved_coverage: f64,
    pub budget_exhausted: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HandoverRequest {
    pub workspace_id: Uuid,
    pub agent_id: Uuid,
    pub task_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub query: QoinVector,
    pub heads: usize,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
    #[serde(default)]
    pub pareto: ParetoPolicy,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProgressiveRetrievalRequest {
    pub query: QoinVector,
    pub heads: usize,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProgressiveRetrieval {
    pub session_id: Uuid,
    pub memories: Vec<HandoverMemory>,
    pub remaining_candidates: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IndexedMemory {
    #[serde(rename = "_id")]
    id: String,
    memory_id: String,
    workspace_id: String,
    chat_id: String,
    task_id: Option<String>,
    project_id: Option<String>,
    owner_agent_id: Option<String>,
    owner_user_id: String,
    visibility: String,
    status: String,
    vector: QoinVector,
    payload_json: String,
    tags: BTreeSet<String>,
    dependency_ids: BTreeSet<Uuid>,
    outcome_score: f32,
    evidence_score: f32,
    source_event_sequence: i64,
    source_kind: String,
    indexed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EpochDocument {
    #[serde(rename = "_id")]
    id: String,
    epoch: MemoryEpoch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EpochItemDocument {
    #[serde(rename = "_id")]
    id: String,
    epoch_id: String,
    workspace_id: String,
    item: IndexedMemory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EpochCounter {
    #[serde(rename = "_id")]
    workspace_id: String,
    sequence: i64,
}

/// Append-only provenance for every accepted index operation. Epochs retain the
/// high-water sequence so a snapshot can be audited back to its source events.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryIndexEvent {
    #[serde(rename = "_id")]
    id: String,
    workspace_id: String,
    sequence: i64,
    memory_id: String,
    source_kind: String,
    actor_user_id: String,
    event_type: String,
    occurred_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionDocument {
    #[serde(rename = "_id")]
    id: String,
    session_id: String,
    workspace_id: String,
    agent_id: String,
    owner_user_id: String,
    task_id: Option<String>,
    project_id: Option<String>,
    epoch_id: String,
    initial_memory_ids: Vec<String>,
    deferred_memory_ids: Vec<String>,
    retrieved_memory_ids: Vec<String>,
    created_at: DateTime<Utc>,
}

/// Latest complete Qoin prompt-to-prompt map for one private chat session.
/// Each successful message index rebuilds this document from all indexed
/// messages for the same workspace, owner, chat, and embedding model.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionQoinDocument {
    #[serde(rename = "_id")]
    id: String,
    workspace_id: String,
    owner_user_id: String,
    session_id: String,
    model_version: String,
    revision: i64,
    updated_at: DateTime<Utc>,
    representation: crate::qoin_algorithm::SessionQoinRepresentation,
}

#[derive(Clone)]
pub struct MemoryEpochCoordinator {
    backend: MongoBackend,
    qoin_scoring_version: String,
}

impl MemoryEpochCoordinator {
    pub fn new(backend: MongoBackend) -> Self {
        Self {
            backend,
            qoin_scoring_version: "qoin-memory-default-v1".to_owned(),
        }
    }

    pub fn with_qoin_scoring_version(mut self, version: String) -> Self {
        self.qoin_scoring_version = version;
        self
    }

    pub async fn ensure_indexes(&self) -> Result<(), MemoryArchitectureError> {
        use mongodb::IndexModel;
        let indexes = [
            (
                "memory_vector_index",
                doc! { "workspace_id": 1, "status": 1, "source_event_sequence": -1 },
            ),
            (
                "memory_epochs",
                doc! { "epoch.workspace_id": 1, "epoch.epoch_number": -1 },
            ),
            (
                "memory_epoch_items",
                doc! { "epoch_id": 1, "workspace_id": 1, "item.memory_id": 1 },
            ),
            (
                "agent_memory_sessions",
                doc! { "workspace_id": 1, "agent_id": 1, "session_id": 1, "owner_user_id": 1 },
            ),
            (
                "qoin_session_maps",
                doc! { "workspace_id": 1, "owner_user_id": 1, "session_id": 1, "model_version": 1, "revision": -1 },
            ),
        ];
        for (collection, keys) in indexes {
            self.backend
                .collection::<Document>(collection)
                .create_index(IndexModel::builder().keys(keys).build(), None)
                .await?;
        }
        // A workspace sequence is an audit identity, not merely a sort key.
        // Unique indexes prevent concurrent writers from creating ambiguous
        // event or epoch histories.
        let unique_indexes = [
            (
                "memory_index_events",
                doc! { "workspace_id": 1, "sequence": 1 },
            ),
            (
                "memory_epochs",
                doc! { "epoch.workspace_id": 1, "epoch.epoch_number": 1 },
            ),
        ];
        for (collection, keys) in unique_indexes {
            let documents = self.backend.collection::<Document>(collection);
            let existing_collections = self.backend.database().list_collection_names(None).await?;
            let mut matching_non_unique_name = None;

            if existing_collections.iter().any(|name| name == collection) {
                let mut existing_indexes = documents.list_indexes(None).await?;
                while let Some(existing) = existing_indexes.try_next().await? {
                    if existing.keys != keys {
                        continue;
                    }
                    let is_unique = existing
                        .options
                        .as_ref()
                        .and_then(|options| options.unique)
                        .unwrap_or(false);
                    if !is_unique {
                        matching_non_unique_name =
                            existing.options.and_then(|options| options.name);
                    }
                    break;
                }
            }

            if let Some(index_name) = matching_non_unique_name {
                // A non-unique index may be upgraded only if the existing data
                // already satisfies the intended compound-key constraint.
                let mut grouped_fields = Document::new();
                for (field, _) in &keys {
                    grouped_fields.insert(field, format!("${field}"));
                }
                let mut duplicates = documents
                    .aggregate(
                        vec![
                            doc! { "$group": {
                                "_id": grouped_fields,
                                "count": { "$sum": 1 }
                            }},
                            doc! { "$match": { "count": { "$gt": 1 } } },
                            doc! { "$limit": 1 },
                        ],
                        None,
                    )
                    .await?;
                if duplicates.try_next().await?.is_some() {
                    return Err(MemoryArchitectureError::DuplicateUniqueIndexValues);
                }
                documents.drop_index(index_name.as_str(), None).await?;
            }

            documents
                .create_index(
                    IndexModel::builder()
                        .keys(keys)
                        .options(
                            mongodb::options::IndexOptions::builder()
                                .unique(true)
                                .build(),
                        )
                        .build(),
                    None,
                )
                .await?;
        }
        Ok(())
    }

    async fn next_sequence(&self, workspace_id: Uuid) -> Result<i64, MemoryArchitectureError> {
        let counter = self
            .backend
            .collection::<EpochCounter>("memory_event_sequences")
            .find_one_and_update(
                doc! { "_id": workspace_id.to_string() },
                doc! { "$inc": { "sequence": 1_i64 } },
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?
            .ok_or(MemoryArchitectureError::InvalidMetadata)?;
        Ok(counter.sequence)
    }

    pub async fn index_approved_memory(
        &self,
        input: IndexMemoryInput,
        actor_user_id: Uuid,
    ) -> Result<(), MemoryArchitectureError> {
        input.vector.validate()?;
        if ![
            "agent_private",
            "task_shared",
            "project_shared",
            "workspace_shared",
        ]
        .contains(&input.visibility.as_str())
            || !input.outcome_score.is_finite()
            || !(0.0..=1.0).contains(&input.outcome_score)
            || !input.evidence_score.is_finite()
            || !(0.0..=1.0).contains(&input.evidence_score)
            || (input.visibility == "agent_private" && input.owner_agent_id.is_none())
            || (input.visibility == "task_shared" && input.task_id.is_none())
            || (input.visibility == "project_shared" && input.project_id.is_none())
        {
            return Err(MemoryArchitectureError::InvalidMetadata);
        }
        let chat = self.backend.collection::<Document>("chats").find_one(doc! {
            "id": input.chat_id.to_string(), "workspace_id": input.workspace_id.to_string(), "owner_id": actor_user_id.to_string()
        }, None).await?.ok_or(MemoryArchitectureError::UnauthorizedSource)?;
        let entry = self
            .backend
            .collection::<Document>("chat_memory_entries")
            .find_one(
                doc! {
                    "id": input.memory_id.to_string(), "chat_id": input.chat_id.to_string()
                },
                None,
            )
            .await?
            .ok_or(MemoryArchitectureError::UnauthorizedSource)?;
        if entry.get_str("status").ok() != Some("approved") {
            return Err(MemoryArchitectureError::UnauthorizedSource);
        }
        let sequence = self.next_sequence(input.workspace_id).await?;
        let payload_json = serde_json::to_string(&entry)?;
        let owner_user_id = chat
            .get_str("owner_id")
            .map_err(|_| MemoryArchitectureError::InvalidMetadata)?
            .to_owned();
        let record = IndexedMemory {
            id: format!("{}:memory_entry", input.memory_id),
            memory_id: input.memory_id.to_string(),
            workspace_id: input.workspace_id.to_string(),
            chat_id: input.chat_id.to_string(),
            task_id: input.task_id.map(|v| v.to_string()),
            project_id: input.project_id.map(|v| v.to_string()),
            owner_agent_id: input.owner_agent_id.map(|v| v.to_string()),
            owner_user_id,
            visibility: input.visibility,
            status: "approved".into(),
            vector: input.vector,
            payload_json,
            tags: input.tags,
            dependency_ids: input.dependency_ids,
            outcome_score: input.outcome_score,
            evidence_score: input.evidence_score,
            source_event_sequence: sequence,
            source_kind: "memory_entry".into(),
            indexed_at: Utc::now(),
        };
        self.backend
            .replace_one(
                "memory_vector_index",
                doc! { "_id": &record.id },
                record.clone(),
            )
            .await?;
        self.backend
            .insert_one(
                "memory_index_events",
                MemoryIndexEvent {
                    id: Uuid::new_v4().to_string(),
                    workspace_id: input.workspace_id.to_string(),
                    sequence,
                    memory_id: input.memory_id.to_string(),
                    source_kind: "memory_entry".into(),
                    actor_user_id: actor_user_id.to_string(),
                    event_type: "approved_memory_indexed".into(),
                    occurred_at: Utc::now(),
                },
            )
            .await?;
        Ok(())
    }

    pub async fn index_chat_message(
        &self,
        input: IndexChatMessageInput,
        actor_user_id: Uuid,
    ) -> Result<(), MemoryArchitectureError> {
        input.vector.validate()?;
        if !input.evidence_score.is_finite() || !(0.0..=1.0).contains(&input.evidence_score) {
            return Err(MemoryArchitectureError::InvalidMetadata);
        }
        let chat = self.backend.collection::<Document>("chats").find_one(doc! {
            "id": input.chat_id.to_string(), "workspace_id": input.workspace_id.to_string(), "owner_id": actor_user_id.to_string()
        }, None).await?.ok_or(MemoryArchitectureError::UnauthorizedSource)?;
        let message = self
            .backend
            .collection::<Document>("chat_messages")
            .find_one(
                doc! {
                    "id": input.message_id.to_string(), "chat_id": input.chat_id.to_string()
                },
                None,
            )
            .await?
            .ok_or(MemoryArchitectureError::UnauthorizedSource)?;
        let owner = chat
            .get_str("owner_id")
            .map_err(|_| MemoryArchitectureError::InvalidMetadata)?
            .to_owned();
        let role = message.get_str("role").unwrap_or("unknown");
        let content = message.get_str("content").unwrap_or("");
        let created_at = message.get_str("created_at").unwrap_or("");
        let payload_json = serde_json::json!({
            "id": input.message_id, "chat_id": input.chat_id, "role": role,
            "content": content, "created_at": created_at, "source_kind": "chat_message"
        })
        .to_string();
        let record_id = format!("{}:chat_message", input.message_id);
        let existing = self
            .backend
            .collection::<IndexedMemory>("memory_vector_index")
            .find_one(doc! { "_id": &record_id }, None)
            .await?;
        let unchanged = existing.as_ref().is_some_and(|record| {
            record.workspace_id == input.workspace_id.to_string()
                && record.chat_id == input.chat_id.to_string()
                && record.owner_user_id == owner
                && record.status == "approved"
                && record.vector.model_version == input.vector.model_version
                && record.vector.values == input.vector.values
                && record.payload_json == payload_json
                && record.tags == input.tags
                && record.dependency_ids == input.dependency_ids
                && (record.evidence_score - input.evidence_score).abs() <= f32::EPSILON
        });
        let sequence = if unchanged {
            existing
                .as_ref()
                .map(|record| record.source_event_sequence)
                .ok_or(MemoryArchitectureError::InvalidMetadata)?
        } else {
            self.next_sequence(input.workspace_id).await?
        };
        if !unchanged {
            let record = IndexedMemory {
                id: record_id.clone(),
                memory_id: input.message_id.to_string(),
                workspace_id: input.workspace_id.to_string(),
                chat_id: input.chat_id.to_string(),
                task_id: None,
                project_id: None,
                owner_agent_id: None,
                owner_user_id: owner.clone(),
                visibility: "agent_private".into(),
                status: "approved".into(),
                vector: input.vector.clone(),
                payload_json,
                tags: input.tags.clone(),
                dependency_ids: input.dependency_ids.clone(),
                outcome_score: 0.5,
                evidence_score: input.evidence_score,
                source_event_sequence: sequence,
                source_kind: "chat_message".into(),
                indexed_at: Utc::now(),
            };
            self.backend
                .replace_one("memory_vector_index", doc! { "_id": &record.id }, record)
                .await?;
            self.backend
                .insert_one(
                    "memory_index_events",
                    MemoryIndexEvent {
                        id: Uuid::new_v4().to_string(),
                        workspace_id: input.workspace_id.to_string(),
                        sequence,
                        memory_id: input.message_id.to_string(),
                        source_kind: "chat_message".into(),
                        actor_user_id: actor_user_id.to_string(),
                        event_type: "chat_message_indexed".into(),
                        occurred_at: Utc::now(),
                    },
                )
                .await?;
        }

        // Rebuild the complete session relationship map from every indexed
        // prompt in this chat. The owner and model version are part of the
        // query/key so no other user's vectors can enter this representation.
        let mut cursor = self
            .backend
            .collection::<IndexedMemory>("memory_vector_index")
            .find(
                doc! {
                    "workspace_id": input.workspace_id.to_string(),
                    "chat_id": input.chat_id.to_string(),
                    "owner_user_id": &owner,
                    "source_kind": "chat_message",
                    "status": "approved",
                    "vector.model_version": &input.vector.model_version,
                },
                Some(
                    mongodb::options::FindOptions::builder()
                        .sort(doc! { "source_event_sequence": 1 })
                        .build(),
                ),
            )
            .await?;
        let mut prompts = Vec::new();
        while let Some(item) = cursor.try_next().await? {
            prompts.push(crate::qoin_algorithm::SessionPromptVector {
                prompt_id: item.memory_id,
                sequence: item.source_event_sequence.max(0) as u64,
                vector: item.vector.values,
            });
        }
        if !prompts.is_empty() {
            let representation = crate::qoin_algorithm::map_session(
                &input.chat_id.to_string(),
                &prompts,
                crate::qoin_algorithm::SessionQoinConfig::default(),
            )
            .map_err(|_| MemoryArchitectureError::InvalidMetadata)?;
            let map_id = format!(
                "{}:{}:{}:{}",
                input.workspace_id, owner, input.chat_id, input.vector.model_version
            );
            let collection = self
                .backend
                .collection::<SessionQoinDocument>("qoin_session_maps");
            let current = collection.find_one(doc! { "_id": &map_id }, None).await?;
            let revision = current.map(|document| document.revision + 1).unwrap_or(1);
            self.backend
                .replace_one(
                    "qoin_session_maps",
                    doc! { "_id": &map_id },
                    SessionQoinDocument {
                        id: map_id,
                        workspace_id: input.workspace_id.to_string(),
                        owner_user_id: owner,
                        session_id: input.chat_id.to_string(),
                        model_version: input.vector.model_version.clone(),
                        revision,
                        updated_at: Utc::now(),
                        representation,
                    },
                )
                .await?;
        }
        Ok(())
    }

    pub async fn publish_due_epochs(&self) -> Result<usize, MemoryArchitectureError> {
        let indexes = self
            .backend
            .collection::<IndexedMemory>("memory_vector_index");
        let workspaces = indexes
            .distinct("workspace_id", doc! { "status": "approved" }, None)
            .await?;
        let mut published = 0;
        for workspace in workspaces {
            let Some(workspace_id) = workspace.as_str().and_then(|s| Uuid::parse_str(s).ok())
            else {
                continue;
            };
            let latest = self.latest_epoch(workspace_id).await?;
            if latest.as_ref().is_some_and(|epoch| {
                Utc::now()
                    .signed_duration_since(epoch.published_at.clone())
                    .num_seconds()
                    < 3600
            }) {
                continue;
            }
            let mut cursor = indexes
                .find(
                    doc! { "workspace_id": workspace_id.to_string(), "status": "approved" },
                    None,
                )
                .await?;
            let mut items = Vec::new();
            while let Some(item) = cursor.try_next().await? {
                items.push(item);
            }
            if items.is_empty() {
                continue;
            }
            let counter = self
                .backend
                .collection::<EpochCounter>("memory_epoch_sequences")
                .find_one_and_update(
                    doc! { "_id": workspace_id.to_string() },
                    doc! { "$inc": { "sequence": 1_i64 } },
                    FindOneAndUpdateOptions::builder()
                        .upsert(true)
                        .return_document(ReturnDocument::After)
                        .build(),
                )
                .await?
                .ok_or(MemoryArchitectureError::InvalidMetadata)?;
            items.sort_by(|left, right| left.id.cmp(&right.id));
            let max_sequence = items
                .iter()
                .map(|item| item.source_event_sequence)
                .max()
                .unwrap_or(0);
            let id = Uuid::new_v4();
            let canonical_snapshot = serde_json::to_vec(&items)?;
            let digest_bytes = Sha256::digest(&canonical_snapshot);
            let digest = digest_bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let epoch = MemoryEpoch {
                id,
                workspace_id,
                epoch_number: counter.sequence,
                published_at: Utc::now(),
                source_event_sequence: max_sequence,
                indexed_memory_count: items.len() as i64,
                snapshot_digest: digest,
                qoin_scoring_version: self.qoin_scoring_version.clone(),
            };
            let epoch_id = id.to_string();
            let snapshot_items = items
                .into_iter()
                .map(|item| EpochItemDocument {
                    id: format!("{}:{}", epoch_id, item.id),
                    epoch_id: epoch_id.clone(),
                    workspace_id: workspace_id.to_string(),
                    item,
                })
                .collect::<Vec<_>>();
            // Write all immutable snapshot rows first and publish the epoch
            // manifest last. Readers only discover complete manifests.
            self.backend
                .collection::<EpochItemDocument>("memory_epoch_items")
                .insert_many(snapshot_items, None)
                .await?;
            self.backend
                .insert_one(
                    "memory_epochs",
                    EpochDocument {
                        id: epoch_id,
                        epoch,
                    },
                )
                .await?;
            published += 1;
        }
        Ok(published)
    }

    pub async fn latest_epoch(
        &self,
        workspace_id: Uuid,
    ) -> Result<Option<MemoryEpoch>, MemoryArchitectureError> {
        let latest = self
            .backend
            .collection::<EpochDocument>("memory_epochs")
            .find_one(
                doc! { "epoch.workspace_id": workspace_id.to_string() },
                Some(
                    mongodb::options::FindOneOptions::builder()
                        .sort(doc! { "epoch.epoch_number": -1 })
                        .build(),
                ),
            )
            .await?;
        Ok(latest.map(|document| document.epoch))
    }

    /// Retrieve the latest complete Qoin map for a chat, strictly scoped to
    /// its workspace and owner. Agents must be authorized before this method
    /// is called; no workspace-wide fallback is permitted.
    pub async fn session_qoin_map(
        &self,
        workspace_id: Uuid,
        owner_user_id: Uuid,
        chat_id: Uuid,
    ) -> Result<Option<crate::qoin_algorithm::SessionQoinRepresentation>, MemoryArchitectureError>
    {
        let document = self
            .backend
            .collection::<SessionQoinDocument>("qoin_session_maps")
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "owner_user_id": owner_user_id.to_string(),
                    "session_id": chat_id.to_string(),
                },
                Some(
                    mongodb::options::FindOneOptions::builder()
                        .sort(doc! { "updated_at": -1 })
                        .build(),
                ),
            )
            .await?;
        Ok(document.map(|document| document.representation))
    }

    /// Resolve each candidate to its private session centroid. The query is
    /// constrained by workspace, owner, and embedding model; callers invoke it
    /// only after the candidate visibility policy has been applied.
    async fn session_centroids_for_candidates(
        &self,
        workspace_id: Uuid,
        owner_user_id: Uuid,
        model_version: &str,
        candidate_chat_ids: &std::collections::HashMap<Uuid, String>,
    ) -> Result<std::collections::HashMap<Uuid, QoinVector>, MemoryArchitectureError> {
        let chat_ids = candidate_chat_ids.values().cloned().collect::<BTreeSet<_>>();
        if chat_ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let mut cursor = self.backend.collection::<SessionQoinDocument>("qoin_session_maps")
            .find(doc! {
                "workspace_id": workspace_id.to_string(),
                "owner_user_id": owner_user_id.to_string(),
                "model_version": model_version,
                "session_id": { "$in": chat_ids.into_iter().collect::<Vec<_>>() },
            }, None).await?;
        let mut by_chat = std::collections::HashMap::<String, QoinVector>::new();
        while let Some(document) = cursor.try_next().await? {
            let values = document.representation.session_vector.into_iter()
                .map(|value| value as f32).collect::<Vec<_>>();
            let centroid = QoinVector { values, model_version: document.model_version.clone() };
            if centroid.validate().is_ok() {
                by_chat.insert(document.session_id, centroid);
            }
        }
        Ok(candidate_chat_ids.iter().filter_map(|(memory_id, chat_id)| {
            by_chat.get(chat_id).cloned().map(|centroid| (*memory_id, centroid))
        }).collect())
    }

    pub async fn prepare_handover(
        &self,
        request: HandoverRequest,
        requester_user_id: Uuid,
    ) -> Result<HandoverContext, MemoryArchitectureError> {
        request.query.validate()?;
        let epoch_doc = self
            .backend
            .collection::<EpochDocument>("memory_epochs")
            .find_one(
                doc! { "epoch.workspace_id": request.workspace_id.to_string() },
                Some(
                    mongodb::options::FindOneOptions::builder()
                        .sort(doc! { "epoch.epoch_number": -1 })
                        .build(),
                ),
            )
            .await?
            .ok_or(MemoryArchitectureError::NotFound)?;
        let mut candidates = Vec::new();
        let agent_id_text = request.agent_id.to_string();
        let mut payloads = std::collections::HashMap::new();
        let mut candidate_chat_ids = std::collections::HashMap::new();
        let mut snapshot_cursor = self.backend.collection::<EpochItemDocument>("memory_epoch_items")
            .find(doc! { "epoch_id": &epoch_doc.id, "workspace_id": request.workspace_id.to_string() }, None).await?;
        while let Some(snapshot) = snapshot_cursor.try_next().await? {
            let item = snapshot.item;
            let visible = item.visibility == "workspace_shared"
                || (item.visibility == "agent_private"
                    && item.owner_user_id == requester_user_id.to_string()
                    && item
                        .owner_agent_id
                        .as_deref()
                        .map_or(true, |owner| owner == agent_id_text.as_str()))
                || (item.visibility == "task_shared"
                    && item.task_id == request.task_id.map(|v| v.to_string()))
                || (item.visibility == "project_shared"
                    && item.project_id == request.project_id.map(|v| v.to_string()));
            if !visible || item.vector.model_version != request.query.model_version {
                continue;
            }
            let id = Uuid::parse_str(&item.memory_id)
                .map_err(|_| MemoryArchitectureError::InvalidMetadata)?;
            payloads.insert(id, (item.payload_json.clone(), item.source_event_sequence));
            candidate_chat_ids.insert(id, item.chat_id.clone());
            candidates.push(AttentionMemory {
                memory_id: id,
                source_kind: item.source_kind.clone(),
                key: item.vector.clone(),
                value: id.to_string(),
                outcome_score: item.outcome_score,
                evidence_score: item.evidence_score,
                source_event_sequence: item.source_event_sequence,
                tags: item.tags.clone(),
                dependency_ids: item.dependency_ids.clone(),
            });
        }
        let session_centroids = self.session_centroids_for_candidates(
            request.workspace_id, requester_user_id, &request.query.model_version, &candidate_chat_ids,
        ).await?;
        let ranked = crate::memory_architecture::qkv_attention_with_session_centroids(
            &AttentionQuery {
                query: request.query,
                heads: request.heads,
                tags: request.tags,
                dependency_ids: request.dependency_ids,
            },
            &candidates,
            &session_centroids,
            0.20,
        )?;
        let selection = pareto_select(&ranked, &request.pareto)?;
        let session_id = Uuid::new_v4();
        let initial_ids = selection
            .initial
            .iter()
            .map(|score| score.memory_id.to_string())
            .collect::<Vec<_>>();
        let deferred_ids = selection
            .deferred
            .iter()
            .map(|score| score.memory_id.to_string())
            .collect::<Vec<_>>();
        self.backend
            .insert_one(
                "agent_memory_sessions",
                SessionDocument {
                    id: session_id.to_string(),
                    session_id: session_id.to_string(),
                    workspace_id: request.workspace_id.to_string(),
                    agent_id: request.agent_id.to_string(),
                    owner_user_id: requester_user_id.to_string(),
                    task_id: request.task_id.map(|v| v.to_string()),
                    project_id: request.project_id.map(|v| v.to_string()),
                    epoch_id: epoch_doc.id.clone(),
                    initial_memory_ids: initial_ids,
                    deferred_memory_ids: deferred_ids,
                    retrieved_memory_ids: Vec::new(),
                    created_at: Utc::now(),
                },
            )
            .await?;
        let initial = selection
            .initial
            .iter()
            .filter_map(|score| {
                payloads
                    .get(&score.memory_id)
                    .map(|(payload, sequence)| HandoverMemory {
                        memory_id: score.memory_id,
                        source_kind: candidates
                            .iter()
                            .find(|m| m.memory_id == score.memory_id)
                            .map(|m| m.source_kind.clone())
                            .unwrap_or_else(|| "memory_entry".into()),
                        source_event_sequence: *sequence,
                        payload_json: payload.clone(),
                        attention_score: score.total,
                    })
            })
            .collect();
        Ok(HandoverContext {
            session_id,
            epoch: epoch_doc.epoch,
            initial,
            deferred_count: selection.deferred.len(),
            achieved_coverage: selection.achieved_coverage,
            budget_exhausted: selection.budget_exhausted,
        })
    }

    pub async fn session_scopes(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        session_id: Uuid,
        requester_user_id: Uuid,
    ) -> Result<Option<(Option<Uuid>, Option<Uuid>)>, MemoryArchitectureError> {
        let session = self
            .backend
            .collection::<SessionDocument>("agent_memory_sessions")
            .find_one(
                doc! {
                    "_id": session_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "agent_id": agent_id.to_string(),
                    "owner_user_id": requester_user_id.to_string(),
                },
                None,
            )
            .await?;
        let Some(session) = session else {
            return Ok(None);
        };
        let task_id = session
            .task_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryArchitectureError::InvalidMetadata)?;
        let project_id = session
            .project_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryArchitectureError::InvalidMetadata)?;
        Ok(Some((task_id, project_id)))
    }

    pub async fn retrieve_progressive(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        session_id: Uuid,
        requester_user_id: Uuid,
        request: ProgressiveRetrievalRequest,
    ) -> Result<ProgressiveRetrieval, MemoryArchitectureError> {
        request.query.validate()?;
        let session = self.backend.collection::<SessionDocument>("agent_memory_sessions")
            .find_one(doc! { "_id": session_id.to_string(), "workspace_id": workspace_id.to_string(), "agent_id": agent_id.to_string(), "owner_user_id": requester_user_id.to_string() }, None)
            .await?.ok_or(MemoryArchitectureError::NotFound)?;
        let epoch = self
            .backend
            .collection::<EpochDocument>("memory_epochs")
            .find_one(doc! { "_id": &session.epoch_id }, None)
            .await?
            .ok_or(MemoryArchitectureError::NotFound)?;
        let retrieved = session
            .retrieved_memory_ids
            .iter()
            .cloned()
            .collect::<HashSet<_>>();
        let mut candidates = Vec::new();
        let mut payloads = std::collections::HashMap::new();
        let mut candidate_chat_ids = std::collections::HashMap::new();
        let mut snapshot_cursor = self
            .backend
            .collection::<EpochItemDocument>("memory_epoch_items")
            .find(
                doc! { "epoch_id": &epoch.id, "workspace_id": workspace_id.to_string() },
                None,
            )
            .await?;
        while let Some(snapshot) = snapshot_cursor.try_next().await? {
            let item = snapshot.item;
            if !session.deferred_memory_ids.contains(&item.memory_id)
                || retrieved.contains(&item.memory_id)
                || item.vector.model_version != request.query.model_version
            {
                continue;
            }
            let id = Uuid::parse_str(&item.memory_id)
                .map_err(|_| MemoryArchitectureError::InvalidMetadata)?;
            payloads.insert(id, (item.payload_json.clone(), item.source_event_sequence));
            candidate_chat_ids.insert(id, item.chat_id.clone());
            candidates.push(AttentionMemory {
                memory_id: id,
                source_kind: item.source_kind.clone(),
                key: item.vector.clone(),
                value: id.to_string(),
                outcome_score: item.outcome_score,
                evidence_score: item.evidence_score,
                source_event_sequence: item.source_event_sequence,
                tags: item.tags.clone(),
                dependency_ids: item.dependency_ids.clone(),
            });
        }
        let session_centroids = self.session_centroids_for_candidates(
            workspace_id, requester_user_id, &request.query.model_version, &candidate_chat_ids,
        ).await?;
        let ranked = crate::memory_architecture::qkv_attention_with_session_centroids(
            &AttentionQuery {
                query: request.query,
                heads: request.heads,
                tags: request.tags,
                dependency_ids: request.dependency_ids,
            },
            &candidates,
            &session_centroids,
            0.20,
        )?;
        let limit = request.limit.clamp(1, 100);
        let remaining_candidates = ranked.len().saturating_sub(limit);
        let selected = ranked.into_iter().take(limit).collect::<Vec<_>>();
        let mut memories = Vec::new();
        let mut ids = Vec::new();
        for score in selected {
            if let Some((payload, sequence)) = payloads.get(&score.memory_id) {
                ids.push(score.memory_id.to_string());
                memories.push(HandoverMemory {
                    memory_id: score.memory_id,
                    source_kind: candidates
                        .iter()
                        .find(|m| m.memory_id == score.memory_id)
                        .map(|m| m.source_kind.clone())
                        .unwrap_or_else(|| "memory_entry".into()),
                    source_event_sequence: *sequence,
                    payload_json: payload.clone(),
                    attention_score: score.total,
                });
            }
        }
        if !ids.is_empty() {
            self.backend.update_one("agent_memory_sessions",
                doc! { "_id": session_id.to_string(), "workspace_id": workspace_id.to_string(), "agent_id": agent_id.to_string(), "owner_user_id": requester_user_id.to_string() },
                doc! { "$addToSet": { "retrieved_memory_ids": { "$each": ids } } }, false).await?;
        }
        Ok(ProgressiveRetrieval {
            session_id,
            memories,
            remaining_candidates,
        })
    }

    pub async fn run_hourly(self) {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            match self.publish_due_epochs().await {
                Ok(count) if count > 0 => tracing::info!(
                    published_workspaces = count,
                    "published MongoDB memory epochs"
                ),
                Ok(_) => {}
                Err(error) => tracing::error!(%error, "MongoDB memory epoch publication failed; will retry"),
            }
        }
    }

    /// Publish due epochs continuously and report only completed MongoDB
    /// publication passes as successful worker heartbeats.
    pub async fn run_hourly_with_health(self, health: crate::worker_health::WorkerHealthRegistry) {
        const NAME: &str = "memory_epochs";
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            match self.publish_due_epochs().await {
                Ok(count) => {
                    health.mark_success(NAME);
                    if count > 0 {
                        tracing::info!(published_workspaces = count, "published MongoDB memory epochs");
                    }
                }
                Err(error) => {
                    health.mark_failure(NAME, error.to_string());
                    tracing::error!(%error, "MongoDB memory epoch publication failed; will retry");
                }
            }
        }
    }
}
