//! MongoDB-backed persistence for scoped agent memory and allocation audit records.
use crate::{
    memory_architecture::{
        pareto_select, qkv_attention, AttentionMemory, AttentionQuery, ParetoPolicy,
    },
    memory_system::{
        allocate_context, lexical_relevance, MemoryAllocation, MemoryError, MemoryRecord,
        RetrievalContext,
    },
    memory_vector_provider::{MemoryVectorProvider, MemoryVectorProviderError},
};
use chrono::Utc;
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum MemoryStoreError {
    #[error("MongoDB operation failed: {0}")]
    Database(String),
    #[error("memory serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error(transparent)]
    Policy(#[from] MemoryError),
    #[error(transparent)]
    Vector(#[from] MemoryVectorProviderError),
    #[error(transparent)]
    Attention(#[from] crate::memory_architecture::AttentionError),
    #[error("memory record was not found in this workspace")]
    NotFound,
}

#[derive(Clone)]
pub struct MemoryStore {
    repository: Arc<MongoMemoryRepository>,
}

fn chat_message_content_hash(content: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

fn chat_vector_scope_filter(
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
) -> mongodb::bson::Document {
    mongodb::bson::doc! {
        "workspace_id": workspace_id.to_string(),
        "owner_id": owner_id.to_string(),
        "model_version": model_version,
    }
}

fn scope_label(value: crate::memory_system::MemoryScope) -> &'static str {
    match value {
        crate::memory_system::MemoryScope::Workspace => "workspace",
        crate::memory_system::MemoryScope::Task => "task",
        crate::memory_system::MemoryScope::Agent => "agent",
        crate::memory_system::MemoryScope::Execution => "execution",
    }
}

fn sensitivity_label(value: crate::memory_system::MemorySensitivity) -> &'static str {
    match value {
        crate::memory_system::MemorySensitivity::Public => "public",
        crate::memory_system::MemorySensitivity::Internal => "internal",
        crate::memory_system::MemorySensitivity::Confidential => "confidential",
        crate::memory_system::MemorySensitivity::Secret => "secret",
    }
}

fn verification_label(value: crate::memory_system::Verification) -> &'static str {
    match value {
        crate::memory_system::Verification::Unverified => "unverified",
        crate::memory_system::Verification::Proposed => "proposed",
        crate::memory_system::Verification::Verified => "verified",
        crate::memory_system::Verification::Rejected => "rejected",
    }
}

impl MemoryStore {
    pub fn new(backend: crate::mongo_backend::MongoBackend) -> Self {
        Self {
            repository: Arc::new(MongoMemoryRepository::new(backend)),
        }
    }

    pub async fn put(&self, record: MemoryRecord, actor: &str) -> Result<(), MemoryStoreError> {
        self.repository.put(record, actor).await
    }

    pub async fn grant(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        agent_id: Uuid,
        actor: &str,
    ) -> Result<(), MemoryStoreError> {
        self.repository
            .grant(workspace_id, memory_id, agent_id, actor)
            .await
    }

    pub async fn revoke(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        agent_id: Uuid,
        actor: &str,
    ) -> Result<bool, MemoryStoreError> {
        self.repository
            .revoke(workspace_id, memory_id, agent_id, actor)
            .await
    }

    pub async fn review(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        approved: bool,
        actor: &str,
    ) -> Result<MemoryRecord, MemoryStoreError> {
        self.repository
            .review(workspace_id, memory_id, approved, actor)
            .await
    }

    pub async fn purge_expired(
        &self,
        workspace_id: Uuid,
        now: chrono::DateTime<Utc>,
    ) -> Result<u64, MemoryStoreError> {
        self.repository.purge_expired(workspace_id, now).await
    }

    pub async fn allocate(
        &self,
        context: &RetrievalContext,
        query: &str,
        token_budget: usize,
    ) -> Result<MemoryAllocation, MemoryStoreError> {
        self.repository.allocate(context, query, token_budget).await
    }

    /// Allocate context using QKV attention over provider-generated memory keys.
    pub async fn allocate_attended(
        &self,
        context: &RetrievalContext,
        query: &str,
        token_budget: usize,
        vector_provider: &dyn MemoryVectorProvider,
        heads: usize,
    ) -> Result<MemoryAllocation, MemoryStoreError> {
        self.repository
            .allocate_attended(context, query, token_budget, vector_provider, heads)
            .await
    }

    /// Index one original chat message. Workspace and owner are both part
    /// of the key so private conversations are never shared across members.
    pub async fn index_chat_message(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        chat_id: Uuid,
        message_id: Uuid,
        role: &str,
        content: &str,
        created_at: chrono::DateTime<Utc>,
        provider: &dyn MemoryVectorProvider,
    ) -> Result<(), MemoryStoreError> {
        if self
            .repository
            .chat_vector_is_current(
                workspace_id,
                owner_id,
                message_id,
                created_at.clone(),
                content,
                provider.model_version(),
            )
            .await?
        {
            return Ok(());
        }
        let vector = provider.key_for_text(content).await?;
        self.repository
            .persist_chat_vector(
                workspace_id,
                owner_id,
                chat_id,
                message_id,
                role,
                content,
                created_at,
                vector,
            )
            .await
    }

    /// Index a rolling chat-level summary alongside individual message vectors.
    pub async fn index_chat_summary(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        chat_id: Uuid,
        summary: &str,
        updated_at: chrono::DateTime<Utc>,
        provider: &dyn MemoryVectorProvider,
    ) -> Result<(), MemoryStoreError> {
        use sha2::{Digest, Sha256};
        let digest =
            Sha256::digest([b"axon-chat-summary:".as_slice(), chat_id.as_bytes()].concat());
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        bytes[6] = (bytes[6] & 0x0f) | 0x50;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let summary_id = Uuid::from_bytes(bytes);
        if self
            .repository
            .chat_vector_is_current(
                workspace_id,
                owner_id,
                summary_id,
                updated_at.clone(),
                summary,
                provider.model_version(),
            )
            .await?
        {
            return Ok(());
        }
        let vector = provider.key_for_text(summary).await?;
        self.repository
            .persist_chat_vector(
                workspace_id,
                owner_id,
                chat_id,
                summary_id,
                "chat_summary",
                summary,
                updated_at,
                vector,
            )
            .await
    }

    /// Retrieve the most relevant historical messages and chat summaries belonging to this user.
    pub async fn retrieve_chat_history(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        query: &str,
        token_budget: usize,
        provider: &dyn MemoryVectorProvider,
        preferred_chat_id: Option<Uuid>,
        heads: usize,
    ) -> Result<Vec<ChatHistoryHit>, MemoryStoreError> {
        self.repository
            .retrieve_chat_history(
                workspace_id,
                owner_id,
                query,
                token_budget,
                provider,
                preferred_chat_id,
                heads,
            )
            .await
    }

    /// Read a single model-version geometry partition. No cross-version
    /// fallback or merging is performed.
    pub async fn chat_geometry_snapshot(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        model_version: &str,
    ) -> Result<ChatGeometrySnapshot, MemoryStoreError> {
        self.repository
            .chat_geometry_snapshot(workspace_id, owner_id, model_version)
            .await
    }

    /// Create and persist a versioned numerical key for a durable memory record.
    pub async fn index_record(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        content: &str,
        provider: &dyn MemoryVectorProvider,
    ) -> Result<crate::memory_architecture::QoinVector, MemoryStoreError> {
        let vector = provider.key_for_text(content).await?;
        self.repository
            .persist_vector(workspace_id, memory_id, vector.clone())
            .await?;
        Ok(vector)
    }

    /// Load only the records selected by an allocation, scoped to its workspace.
    pub async fn selected_records(
        &self,
        context: &RetrievalContext,
        memory_ids: &[Uuid],
    ) -> Result<Vec<MemoryRecord>, MemoryStoreError> {
        self.repository.selected_records(context, memory_ids).await
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoAgentMemoryDocument {
    id: String,
    workspace_id: String,
    scope: String,
    scope_id: Option<String>,
    owner_agent_id: Option<String>,
    sensitivity: String,
    verification: String,
    content: String,
    source: String,
    confidence: f64,
    authority: f64,
    created_at: String,
    expires_at: Option<String>,
    version: i64,
    token_cost: i64,
    updated_at: String,
    payload_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatMessageVectorDocument {
    workspace_id: String,
    owner_id: String,
    chat_id: String,
    message_id: String,
    role: String,
    content: String,
    #[serde(default)]
    content_hash: String,
    model_version: String,
    values: Vec<f32>,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatCentroidScopeDocument {
    chat_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatEdgeScopeDocument {
    workspace_id: String,
    owner_id: String,
    model_version: String,
    source_chat_id: String,
    target_chat_id: String,
    similarity: f64,
}

/// Read-only snapshot of derived chat geometry for one exact workspace,
/// owner, and embedding-model version partition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatGeometrySnapshot {
    pub model_version: String,
    pub stats: Option<serde_json::Value>,
    pub centroids: Vec<serde_json::Value>,
    pub coordinates: Vec<serde_json::Value>,
    pub edges: Vec<serde_json::Value>,
    pub clusters: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatHistoryHit {
    pub workspace_id: Uuid,
    pub chat_id: Uuid,
    pub message_id: Option<Uuid>,
    pub source_kind: String,
    pub role: String,
    pub content: String,
    pub created_at: chrono::DateTime<Utc>,
    pub attention: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoAgentMemoryVectorDocument {
    workspace_id: String,
    memory_id: String,
    model_version: String,
    values: Vec<f32>,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoAgentMemoryVersionDocument {
    memory_id: String,
    version: i64,
    payload_json: String,
    actor: String,
    event_type: String,
    occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoAgentMemoryGrantDocument {
    memory_id: String,
    agent_id: String,
    granted_by: String,
    granted_at: String,
    revoked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoAgentMemoryAllocationDocument {
    id: String,
    workspace_id: String,
    task_id: Option<String>,
    agent_id: String,
    token_budget: i64,
    tokens_allocated: i64,
    selected_json: String,
    excluded_json: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoMemoryAuditDocument {
    event_id: Uuid,
    workspace_id: Option<String>,
    occurred_at: String,
    event: crate::audit::AuditEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoMemoryAuditSequenceDocument {
    workspace_id: String,
    sequence: i64,
}

#[derive(Clone)]
struct MongoMemoryRepository {
    backend: crate::mongo_backend::MongoBackend,
}

#[rustfmt::skip]
impl MongoMemoryRepository {
    fn new(backend: crate::mongo_backend::MongoBackend) -> Self { Self { backend } }

    fn db_error(error: mongodb::error::Error) -> MemoryStoreError {
        MemoryStoreError::Database(error.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    async fn audit(
        &self,
        session: &mut mongodb::ClientSession,
        workspace_id: Uuid,
        actor: &str,
        event_type: &str,
        entity_type: &str,
        entity_id: Uuid,
        metadata: serde_json::Value,
    ) -> Result<(), MemoryStoreError> {
        let sequence = self.backend.collection::<MongoMemoryAuditSequenceDocument>("audit_sequences")
            .find_one_and_update_with_session(
                mongodb::bson::doc! { "workspace_id": workspace_id.to_string() },
                mongodb::bson::doc! {
                    "$inc": { "sequence": 1_i64 },
                    "$setOnInsert": { "workspace_id": workspace_id.to_string() },
                },
                mongodb::options::FindOneAndUpdateOptions::builder()
                    .upsert(true).return_document(mongodb::options::ReturnDocument::After).build(),
                session,
            ).await.map_err(Self::db_error)?;
        let mut event = crate::audit::AuditEvent::attributed(
            actor.to_owned(), Some(workspace_id), event_type, entity_type, entity_id.to_string(), metadata,
        );
        event.sequence = sequence.map(|item| item.sequence.max(0) as u64).unwrap_or(1);
        self.backend.collection::<MongoMemoryAuditDocument>("audit_events")
            .insert_one_with_session(MongoMemoryAuditDocument {
                event_id: event.event_id,
                workspace_id: Some(workspace_id.to_string()),
                occurred_at: event.occurred_at.to_rfc3339(),
                event,
            }, None, session).await.map_err(Self::db_error)?;
        Ok(())
    }

    fn memory_doc(record: &MemoryRecord, updated_at: &str, payload_json: String) -> Result<MongoAgentMemoryDocument, MemoryStoreError> {
        Ok(MongoAgentMemoryDocument {
            id: record.id.to_string(),
            workspace_id: record.workspace_id.to_string(),
            scope: scope_label(record.scope).to_owned(),
            scope_id: record.scope_id.map(|id| id.to_string()),
            owner_agent_id: record.owner_agent_id.map(|id| id.to_string()),
            sensitivity: sensitivity_label(record.sensitivity).to_owned(),
            verification: verification_label(record.verification).to_owned(),
            content: record.content.clone(),
            source: record.source.clone(),
            confidence: record.confidence,
            authority: record.authority,
            created_at: record.created_at.to_rfc3339(),
            expires_at: record.expires_at.map(|value| value.to_rfc3339()),
            version: i64::try_from(record.version).map_err(|_| MemoryStoreError::Policy(MemoryError::InvalidRecord))?,
            token_cost: i64::try_from(record.token_cost).map_err(|_| MemoryStoreError::Policy(MemoryError::InvalidRecord))?,
            updated_at: updated_at.to_owned(),
            payload_json,
        })
    }

    async fn put(&self, record: MemoryRecord, actor: &str) -> Result<(), MemoryStoreError> {
        record.validate()?;
        let payload = serde_json::to_string(&record)?;
        let now = Utc::now().to_rfc3339();
        let memories = self.backend.collection::<MongoAgentMemoryDocument>("agent_memories");
        let mut session = self.backend.client().start_session(None).await.map_err(Self::db_error)?;
        session.start_transaction(None).await.map_err(Self::db_error)?;
        let existing = memories.find_one_with_session(
            mongodb::bson::doc! { "id": record.id.to_string() }, None, &mut session,
        ).await.map_err(Self::db_error)?;
        if let Some(existing) = &existing {
            if existing.workspace_id != record.workspace_id.to_string() {
                session.abort_transaction().await.map_err(Self::db_error)?;
                return Err(MemoryStoreError::NotFound);
            }
            if existing.version as u64 + 1 != record.version {
                session.abort_transaction().await.map_err(Self::db_error)?;
                return Err(MemoryStoreError::Policy(MemoryError::InvalidRecord));
            }
        }
        let is_new = existing.is_none();
        let event_type = if is_new { "proposed" } else {
            match record.verification {
                crate::memory_system::Verification::Verified => "approved",
                crate::memory_system::Verification::Rejected => "rejected",
                _ => "revised",
            }
        };
        let document = Self::memory_doc(&record, &now, payload.clone())?;
        memories.replace_one_with_session(
            mongodb::bson::doc! { "id": record.id.to_string() },
            document,
            mongodb::options::ReplaceOptions::builder().upsert(true).build(),
            &mut session,
        ).await.map_err(Self::db_error)?;
        self.backend.collection::<MongoAgentMemoryVersionDocument>("agent_memory_versions")
            .insert_one_with_session(MongoAgentMemoryVersionDocument {
                memory_id: record.id.to_string(),
                version: i64::try_from(record.version).map_err(|_| MemoryStoreError::Policy(MemoryError::InvalidRecord))?,
                payload_json: payload,
                actor: actor.to_owned(),
                event_type: event_type.to_owned(),
                occurred_at: now.clone(),
            }, None, &mut session).await.map_err(Self::db_error)?;
        self.audit(&mut session, record.workspace_id, actor,
            if is_new { "agent_memory.proposed" } else {
                match record.verification {
                    crate::memory_system::Verification::Verified => "agent_memory.approved",
                    crate::memory_system::Verification::Rejected => "agent_memory.rejected",
                    _ => "agent_memory.revised",
                }
            }, "agent_memory", record.id, json!({
                "scope": record.scope, "verification": record.verification, "version": record.version
            })).await?;
        session.commit_transaction().await.map_err(Self::db_error)?;
        Ok(())
    }

    async fn grant(&self, workspace_id: Uuid, memory_id: Uuid, agent_id: Uuid, actor: &str) -> Result<(), MemoryStoreError> {
        let mut session = self.backend.client().start_session(None).await.map_err(Self::db_error)?;
        session.start_transaction(None).await.map_err(Self::db_error)?;
        let memory = self.backend.collection::<MongoAgentMemoryDocument>("agent_memories")
            .find_one_with_session(mongodb::bson::doc! {
                "id": memory_id.to_string(), "workspace_id": workspace_id.to_string(), "verification": "verified",
            }, None, &mut session).await.map_err(Self::db_error)?;
        if memory.is_none() {
            session.abort_transaction().await.map_err(Self::db_error)?;
            return Err(MemoryStoreError::NotFound);
        }
        let now = Utc::now().to_rfc3339();
        self.backend.collection::<MongoAgentMemoryGrantDocument>("agent_memory_grants")
            .update_one_with_session(
                mongodb::bson::doc! { "memory_id": memory_id.to_string(), "agent_id": agent_id.to_string() },
                mongodb::bson::doc! { "$set": {
                    "memory_id": memory_id.to_string(), "agent_id": agent_id.to_string(),
                    "granted_by": actor, "granted_at": &now, "revoked_at": mongodb::bson::Bson::Null,
                }},
                mongodb::options::UpdateOptions::builder().upsert(true).build(),
                &mut session,
            ).await.map_err(Self::db_error)?;
        self.audit(&mut session, workspace_id, actor, "agent_memory.shared", "agent_memory", memory_id,
            json!({"agent_id": agent_id})).await?;
        session.commit_transaction().await.map_err(Self::db_error)?;
        Ok(())
    }

    async fn revoke(&self, workspace_id: Uuid, memory_id: Uuid, agent_id: Uuid, actor: &str) -> Result<bool, MemoryStoreError> {
        let mut session = self.backend.client().start_session(None).await.map_err(Self::db_error)?;
        session.start_transaction(None).await.map_err(Self::db_error)?;
        if self.backend.collection::<MongoAgentMemoryDocument>("agent_memories")
            .find_one_with_session(mongodb::bson::doc! {
                "id": memory_id.to_string(), "workspace_id": workspace_id.to_string(),
            }, None, &mut session).await.map_err(Self::db_error)?.is_none() {
            session.abort_transaction().await.map_err(Self::db_error)?;
            return Err(MemoryStoreError::NotFound);
        }
        let now = Utc::now().to_rfc3339();
        let result = self.backend.collection::<MongoAgentMemoryGrantDocument>("agent_memory_grants")
            .update_one_with_session(
                mongodb::bson::doc! {
                    "memory_id": memory_id.to_string(), "agent_id": agent_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                mongodb::bson::doc! { "$set": { "revoked_at": &now } },
                None,
                &mut session,
            ).await.map_err(Self::db_error)?;
        if result.modified_count > 0 {
            self.audit(&mut session, workspace_id, actor, "agent_memory.share_revoked", "agent_memory", memory_id,
                json!({"agent_id": agent_id})).await?;
        }
        session.commit_transaction().await.map_err(Self::db_error)?;
        Ok(result.modified_count > 0)
    }

    async fn review(&self, workspace_id: Uuid, memory_id: Uuid, approved: bool, actor: &str) -> Result<MemoryRecord, MemoryStoreError> {
        let mut cursor = self.backend.collection::<MongoAgentMemoryVersionDocument>("agent_memory_versions")
            .find(
                mongodb::bson::doc! { "memory_id": memory_id.to_string() },
                mongodb::options::FindOptions::builder().sort(mongodb::bson::doc! { "version": -1 }).limit(Some(1)).build(),
            ).await.map_err(Self::db_error)?;
        let version = cursor.try_next().await.map_err(Self::db_error)?.ok_or(MemoryStoreError::NotFound)?;
        let mut record: MemoryRecord = serde_json::from_str(&version.payload_json)?;
        if record.workspace_id != workspace_id { return Err(MemoryStoreError::NotFound); }
        if matches!(record.verification, crate::memory_system::Verification::Verified | crate::memory_system::Verification::Rejected) {
            return Err(MemoryStoreError::Policy(MemoryError::InvalidRecord));
        }
        record.verification = if approved { crate::memory_system::Verification::Verified } else { crate::memory_system::Verification::Rejected };
        record.version = record.version.checked_add(1).ok_or(MemoryStoreError::Policy(MemoryError::InvalidRecord))?;
        self.put(record.clone(), actor).await?;
        Ok(record)
    }

    async fn purge_expired(&self, workspace_id: Uuid, now: chrono::DateTime<Utc>) -> Result<u64, MemoryStoreError> {
        let cutoff = now.to_rfc3339();
        let mut cursor = self.backend.collection::<MongoAgentMemoryDocument>("agent_memories")
            .find(mongodb::bson::doc! {
                "workspace_id": workspace_id.to_string(),
                "expires_at": { "$ne": mongodb::bson::Bson::Null, "$lte": &cutoff },
            }, None).await.map_err(Self::db_error)?;
        let mut ids = Vec::new();
        while let Some(record) = cursor.try_next().await.map_err(Self::db_error)? {
            ids.push(record.id);
        }
        if ids.is_empty() { return Ok(0); }

        let mut session = self.backend.client().start_session(None).await.map_err(Self::db_error)?;
        session.start_transaction(None).await.map_err(Self::db_error)?;
        let mut removed = 0u64;
        for id in ids {
            let deleted = self.backend.collection::<MongoAgentMemoryDocument>("agent_memories")
                .delete_one_with_session(
                    mongodb::bson::doc! {
                        "id": &id,
                        "workspace_id": workspace_id.to_string(),
                        "expires_at": { "$ne": mongodb::bson::Bson::Null, "$lte": &cutoff },
                    },
                    None,
                    &mut session,
                ).await.map_err(Self::db_error)?;
            if deleted.deleted_count == 0 { continue; }

            self.backend.collection::<MongoAgentMemoryGrantDocument>("agent_memory_grants")
                .delete_many_with_session(
                    mongodb::bson::doc! { "memory_id": &id },
                    None,
                    &mut session,
                ).await.map_err(Self::db_error)?;
            self.backend.collection::<MongoAgentMemoryVersionDocument>("agent_memory_versions")
                .delete_many_with_session(
                    mongodb::bson::doc! { "memory_id": &id },
                    None,
                    &mut session,
                ).await.map_err(Self::db_error)?;
            let memory_id = Uuid::parse_str(&id)
                .map_err(|_| MemoryStoreError::Policy(MemoryError::InvalidRecord))?;
            self.audit(
                &mut session,
                workspace_id,
                "system:memory-ttl",
                "agent_memory.expired",
                "agent_memory",
                memory_id,
                json!({}),
            ).await?;
            removed += 1;
        }
        session.commit_transaction().await.map_err(Self::db_error)?;
        Ok(removed)
    }

    async fn chat_vector_is_current(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        message_id: Uuid,
        created_at: chrono::DateTime<Utc>,
        content: &str,
        model_version: &str,
    ) -> Result<bool, MemoryStoreError> {
        Ok(self
            .backend
            .collection::<MongoChatMessageVectorDocument>("chat_message_vectors")
            .find_one(
                mongodb::bson::doc! {
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                    "message_id": message_id.to_string(),
                    "created_at": created_at.to_rfc3339(),
                    "content": content,
                    "content_hash": chat_message_content_hash(content),
                    "model_version": model_version,
                },
                None,
            )
            .await
            .map_err(Self::db_error)?
            .is_some())
    }

    async fn persist_chat_vector(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        chat_id: Uuid,
        message_id: Uuid,
        role: &str,
        content: &str,
        created_at: chrono::DateTime<Utc>,
        vector: crate::memory_architecture::QoinVector,
    ) -> Result<(), MemoryStoreError> {
        vector.validate()?;
        let document = MongoChatMessageVectorDocument {
            workspace_id: workspace_id.to_string(),
            owner_id: owner_id.to_string(),
            chat_id: chat_id.to_string(),
            message_id: message_id.to_string(),
            role: role.to_owned(),
            content: content.to_owned(),
            content_hash: chat_message_content_hash(content),
            model_version: vector.model_version,
            values: vector.values,
            created_at: created_at.to_rfc3339(),
        };
        self.backend.collection::<MongoChatMessageVectorDocument>("chat_message_vectors")
            .replace_one(
                {
                    let mut filter = chat_vector_scope_filter(
                        workspace_id,
                        owner_id,
                        &document.model_version,
                    );
                    filter.insert("message_id", message_id.to_string());
                    filter
                },
                document,
                mongodb::options::ReplaceOptions::builder().upsert(true).build(),
            )
            .await
            .map_err(Self::db_error)?;
        Ok(())
    }

    async fn read_geometry_collection(
        &self,
        collection: &'static str,
        filter: mongodb::bson::Document,
    ) -> Result<Vec<serde_json::Value>, MemoryStoreError> {
        let mut cursor = self.backend
            .collection::<mongodb::bson::Document>(collection)
            .find(
                filter,
                mongodb::options::FindOptions::builder()
                    .sort(mongodb::bson::doc! { "chat_id": 1, "source_chat_id": 1 })
                    .limit(Some(10_000))
                    .build(),
            )
            .await
            .map_err(Self::db_error)?;
        let mut values = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            values.push(serde_json::to_value(document)?);
        }
        Ok(values)
    }

    async fn chat_geometry_snapshot(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        model_version: &str,
    ) -> Result<ChatGeometrySnapshot, MemoryStoreError> {
        use mongodb::bson::Document;
        let filter = chat_vector_scope_filter(workspace_id, owner_id, model_version);
        let stats = self.backend
            .collection::<Document>("embedding_stats")
            .find_one(filter.clone(), None)
            .await
            .map_err(Self::db_error)?
            .map(serde_json::to_value)
            .transpose()?;
        let centroids = self.read_geometry_collection("chat_centroids", filter.clone()).await?;
        let coordinates = self.read_geometry_collection("chat_coords", filter.clone()).await?;
        let edges = self.read_geometry_collection("chat_edges", filter.clone()).await?;
        let clusters = self.read_geometry_collection("chat_clusters", filter).await?;
        Ok(ChatGeometrySnapshot {
            model_version: model_version.to_owned(),
            stats,
            centroids,
            coordinates,
            edges,
            clusters,
        })
    }

    async fn geometry_neighbour_boosts(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        model_version: &str,
        candidate_chat_scores: &std::collections::BTreeMap<Uuid, f64>,
    ) -> Result<std::collections::BTreeMap<Uuid, f64>, MemoryStoreError> {
        if model_version == crate::memory_vector_provider::LEXICAL_MEMORY_VECTOR_VERSION
            || model_version.starts_with("lexical:")
            || model_version.starts_with("qoin-algorithm-memory-")
        {
            return Ok(std::collections::BTreeMap::new());
        }
        let config = crate::memory_intelligence::QoinScoringConfig::from_environment()
            .map_err(|_| MemoryStoreError::Database(
                "invalid Qoin geometry-neighbour scoring configuration".to_owned()
            ))?;
        if config.geometry_neighbour_weight == 0.0 || config.geometry_neighbour_max_boost == 0.0 {
            return Ok(std::collections::BTreeMap::new());
        }

        let filter = chat_vector_scope_filter(workspace_id, owner_id, model_version);
        let stats = self.backend.collection::<mongodb::bson::Document>("embedding_stats")
            .find_one(filter.clone(), None)
            .await
            .map_err(Self::db_error)?;
        if !stats.as_ref().and_then(|document| document.get_bool("neural_eligible").ok()).unwrap_or(false) {
            return Ok(std::collections::BTreeMap::new());
        }

        let mut centroid_cursor = self.backend
            .collection::<MongoChatCentroidScopeDocument>("chat_centroids")
            .find(filter.clone(), None)
            .await
            .map_err(Self::db_error)?;
        let mut centroid_ids = std::collections::HashSet::new();
        while let Some(document) = centroid_cursor.try_next().await.map_err(Self::db_error)? {
            if let Ok(chat_id) = Uuid::parse_str(&document.chat_id) {
                centroid_ids.insert(chat_id);
            }
        }

        let mut edge_cursor = self.backend
            .collection::<MongoChatEdgeScopeDocument>("chat_edges")
            .find(filter, None)
            .await
            .map_err(Self::db_error)?;
        let mut edges = Vec::new();
        while let Some(edge) = edge_cursor.try_next().await.map_err(Self::db_error)? {
            let (Ok(edge_workspace), Ok(edge_owner), Ok(source), Ok(target)) = (
                Uuid::parse_str(&edge.workspace_id),
                Uuid::parse_str(&edge.owner_id),
                Uuid::parse_str(&edge.source_chat_id),
                Uuid::parse_str(&edge.target_chat_id),
            ) else {
                continue;
            };
            if !centroid_ids.contains(&source) || !centroid_ids.contains(&target) {
                continue;
            }
            edges.push(crate::memory_intelligence::GeometryNeighbourEdge {
                workspace_id: edge_workspace,
                owner_id: edge_owner,
                model_version: edge.model_version,
                source_chat_id: source,
                target_chat_id: target,
                similarity: edge.similarity,
            });
        }

        crate::memory_intelligence::geometry_neighbour_boosts(
            workspace_id,
            owner_id,
            model_version,
            candidate_chat_scores,
            &edges,
            &config,
        )
        .map_err(|_| MemoryStoreError::Database(
            "Qoin geometry-neighbour scoring rejected invalid inputs".to_owned()
        ))
    }

    async fn retrieve_chat_history(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        query: &str,
        token_budget: usize,
        provider: &dyn MemoryVectorProvider,
        preferred_chat_id: Option<Uuid>,
        heads: usize,
    ) -> Result<Vec<ChatHistoryHit>, MemoryStoreError> {
        if token_budget == 0 {
            return Ok(Vec::new());
        }
        let query_key = provider.key_for_text(query).await?;
        let mut cursor = self.backend.collection::<MongoChatMessageVectorDocument>("chat_message_vectors")
            .find(
                chat_vector_scope_filter(workspace_id, owner_id, provider.model_version()),
                mongodb::options::FindOptions::builder()
                    .sort(mongodb::bson::doc! { "created_at": -1 })
                    .limit(Some(5_000))
                    .build(),
            )
            .await
            .map_err(Self::db_error)?;
        let mut documents = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            documents.push(document);
        }
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        let mut memories = Vec::new();
        for document in &documents {
            let Ok(message_id) = Uuid::parse_str(&document.message_id) else {
                continue;
            };
            let Ok(chat_id) = Uuid::parse_str(&document.chat_id) else {
                continue;
            };
            let Ok(created_at) = chrono::DateTime::parse_from_rfc3339(&document.created_at) else {
                continue;
            };
            let created_at = created_at.with_timezone(&Utc);
            let key = if document.model_version == provider.model_version() {
                crate::memory_architecture::QoinVector {
                    values: document.values.clone(),
                    model_version: document.model_version.clone(),
                }
            } else {
                let refreshed = provider.key_for_text(&document.content).await?;
                self.persist_chat_vector(
                    workspace_id,
                    owner_id,
                    chat_id,
                    message_id,
                    &document.role,
                    &document.content,
                    created_at.clone(),
                    refreshed.clone(),
                )
                .await?;
                refreshed
            };
            memories.push((
                AttentionMemory {
                    memory_id: message_id,
                    source_kind: "chat_message".to_owned(),
                    key,
                    value: document.message_id.clone(),
                    outcome_score: 0.5,
                    evidence_score: 1.0,
                    source_event_sequence: created_at.timestamp_millis(),
                    tags: std::collections::BTreeSet::from([
                        "chat_message".to_owned(),
                        document.role.clone(),
                    ]),
                    dependency_ids: std::collections::BTreeSet::from([chat_id]),
                },
                document,
                chat_id,
                message_id,
                created_at,
            ));
        }
        let head_count = if heads == 0 { 2 } else { heads.min(8) };
        let head_count = if query_key.values.len() % head_count == 0 { head_count } else { 1 };
        let query = AttentionQuery {
            query: query_key,
            heads: head_count,
            tags: std::collections::BTreeSet::from(["chat_message".to_owned()]),
            dependency_ids: preferred_chat_id.into_iter().collect(),
        };
        let attention_inputs = memories.iter().map(|item| item.0.clone()).collect::<Vec<_>>();
        let scores = qkv_attention(&query, &attention_inputs)?;
        let by_id = memories
            .into_iter()
            .map(|item| (item.3, item))
            .collect::<std::collections::HashMap<_, _>>();
        let mut candidate_chat_scores = std::collections::BTreeMap::new();
        for score in &scores {
            if let Some((_, _, chat_id, _, _)) = by_id.get(&score.memory_id) {
                candidate_chat_scores.entry(*chat_id)
                    .and_modify(|current: &mut f64| *current = current.max(score.total))
                    .or_insert(score.total);
            }
        }
        let neighbour_boosts = self.geometry_neighbour_boosts(
            workspace_id,
            owner_id,
            provider.model_version(),
            &candidate_chat_scores,
        ).await?;
        let mut ranked = Vec::new();
        for score in scores {
            let Some((_, document, chat_id, message_id, created_at)) =
                by_id.get(&score.memory_id)
            else {
                continue;
            };
            let age_seconds = Utc::now()
                .signed_duration_since(created_at.clone())
                .num_seconds()
                .max(0) as f64;
            let freshness = 1.0 / (1.0 + age_seconds / (30.0 * 24.0 * 60.0 * 60.0));
            let geometry_boost = neighbour_boosts.get(chat_id).copied().unwrap_or(0.0);
            let attention = (0.90 * score.total + 0.10 * freshness + geometry_boost)
                .clamp(0.0, 1.0);
            let is_summary = document.role == "chat_summary";
            ranked.push((
                attention,
                ChatHistoryHit {
                    workspace_id,
                    chat_id: *chat_id,
                    message_id: if is_summary { None } else { Some(*message_id) },
                    source_kind: if is_summary {
                        "chat_summary"
                    } else {
                        "chat_message"
                    }
                    .to_owned(),
                    role: document.role.clone(),
                    content: document.content.clone(),
                    created_at: created_at.clone(),
                    attention,
                },
            ));
        }
        ranked.sort_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then_with(|| right.1.created_at.cmp(&left.1.created_at))
        });
        let mut hits = Vec::new();
        let mut allocated = 0usize;
        for (_, hit) in ranked {
            let token_cost = hit.content.len().saturating_add(3) / 4;
            if allocated.saturating_add(token_cost) > token_budget {
                continue;
            }
            allocated += token_cost;
            hits.push(hit);
            if hits.len() >= 20 {
                break;
            }
        }
        Ok(hits)
    }

    async fn persist_vector(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        vector: crate::memory_architecture::QoinVector,
    ) -> Result<(), MemoryStoreError> {
        vector.validate()?;
        let document = MongoAgentMemoryVectorDocument {
            workspace_id: workspace_id.to_string(),
            memory_id: memory_id.to_string(),
            model_version: vector.model_version,
            values: vector.values,
            updated_at: Utc::now().to_rfc3339(),
        };
        self.backend.collection::<MongoAgentMemoryVectorDocument>("agent_memory_vectors")
            .replace_one(
                mongodb::bson::doc! {
                    "workspace_id": workspace_id.to_string(),
                    "memory_id": memory_id.to_string(),
                },
                document,
                mongodb::options::ReplaceOptions::builder().upsert(true).build(),
            )
            .await
            .map_err(Self::db_error)?;
        Ok(())
    }

    async fn selected_records(
        &self,
        context: &RetrievalContext,
        memory_ids: &[Uuid],
    ) -> Result<Vec<MemoryRecord>, MemoryStoreError> {
        if memory_ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids = memory_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let mut cursor = self.backend.collection::<MongoAgentMemoryDocument>("agent_memories")
            .find(
                mongodb::bson::doc! {
                    "workspace_id": context.workspace_id.to_string(),
                    "id": { "$in": ids },
                },
                None,
            )
            .await
            .map_err(Self::db_error)?;
        let mut scoped_context = context.clone();
        let mut grants = self.backend.collection::<MongoAgentMemoryGrantDocument>("agent_memory_grants")
            .find(
                mongodb::bson::doc! {
                    "agent_id": context.agent_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
            )
            .await
            .map_err(Self::db_error)?;
        while let Some(grant) = grants.try_next().await.map_err(Self::db_error)? {
            if let Ok(memory_id) = Uuid::parse_str(&grant.memory_id) {
                scoped_context.granted_memory_ids.insert(memory_id);
            }
        }
        let mut records = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            let record: MemoryRecord = serde_json::from_str(&document.payload_json)?;
            if record.workspace_id == context.workspace_id
                && crate::memory_system::can_read(&record, &scoped_context)
            {
                records.push(record);
            }
        }
        records.sort_by_key(|record| {
            memory_ids
                .iter()
                .position(|memory_id| *memory_id == record.id)
                .unwrap_or(usize::MAX)
        });
        Ok(records)
    }

    async fn allocate_attended(
        &self,
        context: &RetrievalContext,
        query: &str,
        token_budget: usize,
        vector_provider: &dyn MemoryVectorProvider,
        heads: usize,
    ) -> Result<MemoryAllocation, MemoryStoreError> {
        self.purge_expired(context.workspace_id, context.now).await?;
        let mut cursor = self.backend.collection::<MongoAgentMemoryDocument>("agent_memories")
            .find(mongodb::bson::doc! {
                "workspace_id": context.workspace_id.to_string(),
                "$or": [
                    { "expires_at": mongodb::bson::Bson::Null },
                    { "expires_at": { "$gt": context.now.to_rfc3339() } },
                ],
            }, None).await.map_err(Self::db_error)?;
        let mut records = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            let record: MemoryRecord = serde_json::from_str(&document.payload_json)?;
            records.push(record);
        }

        let mut scoped_context = context.clone();
        let mut grants = self.backend.collection::<MongoAgentMemoryGrantDocument>("agent_memory_grants")
            .find(mongodb::bson::doc! {
                "agent_id": context.agent_id.to_string(),
                "revoked_at": mongodb::bson::Bson::Null,
            }, None).await.map_err(Self::db_error)?;
        while let Some(grant) = grants.try_next().await.map_err(Self::db_error)? {
            if let Ok(id) = Uuid::parse_str(&grant.memory_id) {
                scoped_context.granted_memory_ids.insert(id);
            }
        }

        let query_key = vector_provider.key_for_text(query).await?;
        let candidate_ids = records
            .iter()
            .filter(|record| crate::memory_system::can_read(record, &scoped_context))
            .map(|record| record.id.to_string())
            .collect::<Vec<_>>();
        let mut vector_cursor = self.backend.collection::<MongoAgentMemoryVectorDocument>("agent_memory_vectors")
            .find(
                mongodb::bson::doc! {
                    "workspace_id": context.workspace_id.to_string(),
                    "memory_id": { "$in": candidate_ids },
                    "model_version": vector_provider.model_version(),
                },
                None,
            )
            .await
            .map_err(Self::db_error)?;
        let mut indexed_vectors = std::collections::HashMap::new();
        while let Some(document) = vector_cursor.try_next().await.map_err(Self::db_error)? {
            if let Ok(memory_id) = Uuid::parse_str(&document.memory_id) {
                indexed_vectors.insert(memory_id, crate::memory_architecture::QoinVector {
                    values: document.values,
                    model_version: document.model_version,
                });
            }
        }
        let mut memories = Vec::new();
        for record in records.iter().filter(|record| crate::memory_system::can_read(record, &scoped_context)) {
            let key = if let Some(key) = indexed_vectors.get(&record.id) {
                key.clone()
            } else {
                let Ok(key) = vector_provider.key_for_text(&record.content).await else {
                    continue;
                };
                self.persist_vector(context.workspace_id, record.id, key.clone()).await?;
                key
            };
            let mut tags = std::collections::BTreeSet::new();
            tags.insert(scope_label(record.scope).to_owned());
            tags.insert(sensitivity_label(record.sensitivity).to_owned());
            tags.insert(verification_label(record.verification).to_owned());
            memories.push(AttentionMemory {
                memory_id: record.id,
                source_kind: scope_label(record.scope).to_owned(),
                key,
                value: record.id.to_string(),
                outcome_score: record.confidence as f32,
                evidence_score: record.authority as f32,
                source_event_sequence: i64::try_from(record.version).unwrap_or(i64::MAX),
                tags,
                dependency_ids: std::collections::BTreeSet::new(),
            });
        }

        let head_count = if heads == 0 { 2 } else { heads.min(8) };
        let head_count = if query_key.values.len() % head_count == 0 {
            head_count
        } else {
            1
        };
        let query_vector = AttentionQuery {
            query: query_key,
            heads: head_count,
            tags: std::collections::BTreeSet::new(),
            dependency_ids: std::collections::BTreeSet::new(),
        };
        let scores = qkv_attention(&query_vector, &memories)?;
        let pareto = pareto_select(&scores, &ParetoPolicy::default())?;
        let initial_ids = pareto
            .initial
            .iter()
            .map(|score| score.memory_id)
            .collect::<std::collections::BTreeSet<_>>();
        let initial_relevance = scores
            .iter()
            .filter(|score| initial_ids.contains(&score.memory_id))
            .map(|score| (score.memory_id, score.total.clamp(0.0, 1.0)))
            .collect::<Vec<_>>();
        let initial_allocation =
            allocate_context(&records, &scoped_context, &initial_relevance, token_budget)?;
        let remaining_budget = token_budget.saturating_sub(initial_allocation.tokens_allocated);
        let deferred_allocation = if remaining_budget > 0 {
            let deferred_relevance = scores
                .iter()
                .filter(|score| !initial_ids.contains(&score.memory_id))
                .map(|score| (score.memory_id, score.total.clamp(0.0, 1.0)))
                .collect::<Vec<_>>();
            Some(allocate_context(
                &records,
                &scoped_context,
                &deferred_relevance,
                remaining_budget,
            )?)
        } else {
            None
        };
        let mut selected = initial_allocation.selected;
        let mut excluded = initial_allocation.excluded;
        if let Some(deferred) = deferred_allocation {
            for mut item in deferred.selected {
                item.rank = selected.len() + 1;
                selected.push(item);
            }
            excluded.extend(deferred.excluded);
        }
        let tokens_allocated = selected.iter().map(|item| item.token_cost).sum();
        let selected_ids = selected
            .iter()
            .map(|item| item.memory_id)
            .collect::<std::collections::BTreeSet<_>>();
        excluded.retain(|memory_id| !selected_ids.contains(memory_id));
        excluded.sort();
        excluded.dedup();
        let allocation = MemoryAllocation {
            workspace_id: context.workspace_id,
            task_id: context.task_id,
            agent_id: context.agent_id,
            token_budget,
            tokens_allocated,
            selected,
            excluded,
        };
        let attention_by_id = scores
            .iter()
            .map(|score| (score.memory_id, score.total))
            .collect::<std::collections::BTreeMap<_, _>>();
        let selected_audit = allocation.selected.iter().map(|item| json!({
            "memory_id": item.memory_id,
            "token_cost": item.token_cost,
            "utility": item.utility,
            "rank": item.rank,
            "qkv_attention": attention_by_id.get(&item.memory_id).copied().unwrap_or(0.0),
        })).collect::<Vec<_>>();
        let allocation_id = Uuid::new_v4();
        let occurred_at = Utc::now().to_rfc3339();
        let mut session = self.backend.client().start_session(None).await.map_err(Self::db_error)?;
        session.start_transaction(None).await.map_err(Self::db_error)?;
        self.backend.collection::<MongoAgentMemoryAllocationDocument>("agent_memory_allocations")
            .insert_one_with_session(MongoAgentMemoryAllocationDocument {
                id: allocation_id.to_string(),
                workspace_id: allocation.workspace_id.to_string(),
                task_id: allocation.task_id.map(|id| id.to_string()),
                agent_id: allocation.agent_id.to_string(),
                token_budget: i64::try_from(allocation.token_budget).unwrap_or(i64::MAX),
                tokens_allocated: i64::try_from(allocation.tokens_allocated).unwrap_or(i64::MAX),
                selected_json: serde_json::to_string(&json!({
                    "selected": selected_audit,
                    "pareto_initial_count": pareto.initial.len(),
                    "pareto_deferred_count": pareto.deferred.len(),
                    "pareto_achieved_coverage": pareto.achieved_coverage,
                    "pareto_budget_exhausted": pareto.budget_exhausted,
                }))?,
                excluded_json: serde_json::to_string(&allocation.excluded)?,
                created_at: occurred_at.clone(),
            }, None, &mut session).await.map_err(Self::db_error)?;
        self.audit(
            &mut session,
            allocation.workspace_id,
            &format!("agent:{}", allocation.agent_id),
            "agent_memory.qkv_allocated",
            "agent_memory_allocation",
            allocation_id,
            json!({
                "task_id": allocation.task_id,
                "token_budget": allocation.token_budget,
                "tokens_allocated": allocation.tokens_allocated,
                "selected_count": allocation.selected.len(),
                "excluded_count": allocation.excluded.len(),
                "qkv_heads": head_count,
                "qkv_model_version": query_vector.query.model_version,
                "pareto_achieved_coverage": pareto.achieved_coverage,
            }),
        ).await?;
        session.commit_transaction().await.map_err(Self::db_error)?;
        Ok(allocation)
    }

    async fn allocate(&self, context: &RetrievalContext, query: &str, token_budget: usize) -> Result<MemoryAllocation, MemoryStoreError> {
        self.purge_expired(context.workspace_id, context.now).await?;
        let mut cursor = self.backend.collection::<MongoAgentMemoryDocument>("agent_memories")
            .find(mongodb::bson::doc! {
                "workspace_id": context.workspace_id.to_string(),
                "$or": [
                    { "expires_at": mongodb::bson::Bson::Null },
                    { "expires_at": { "$gt": context.now.to_rfc3339() } },
                ],
            }, None).await.map_err(Self::db_error)?;
        let mut records = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            let record: MemoryRecord = serde_json::from_str(&document.payload_json)?;
            records.push(record);
        }
        let grants = self.backend.collection::<MongoAgentMemoryGrantDocument>("agent_memory_grants")
            .find(mongodb::bson::doc! {
                "agent_id": context.agent_id.to_string(),
                "revoked_at": mongodb::bson::Bson::Null,
            }, None).await.map_err(Self::db_error)?;
        let mut grant_cursor = grants;
        let mut scoped_context = context.clone();
        while let Some(grant) = grant_cursor.try_next().await.map_err(Self::db_error)? {
            if let Ok(id) = Uuid::parse_str(&grant.memory_id) { scoped_context.granted_memory_ids.insert(id); }
        }
        let relevance = records.iter()
            .map(|record| (record.id, lexical_relevance(query, &record.content)))
            .collect::<Vec<_>>();
        let allocation = allocate_context(&records, &scoped_context, &relevance, token_budget)?;
        let selected_audit = allocation.selected.iter().map(|item| json!({
            "memory_id": item.memory_id, "token_cost": item.token_cost,
            "utility": item.utility, "rank": item.rank
        })).collect::<Vec<_>>();
        let allocation_id = Uuid::new_v4();
        let occurred_at = Utc::now().to_rfc3339();
        let mut session = self.backend.client().start_session(None).await.map_err(Self::db_error)?;
        session.start_transaction(None).await.map_err(Self::db_error)?;
        self.backend.collection::<MongoAgentMemoryAllocationDocument>("agent_memory_allocations")
            .insert_one_with_session(MongoAgentMemoryAllocationDocument {
                id: allocation_id.to_string(),
                workspace_id: allocation.workspace_id.to_string(),
                task_id: allocation.task_id.map(|id| id.to_string()),
                agent_id: allocation.agent_id.to_string(),
                token_budget: i64::try_from(allocation.token_budget).unwrap_or(i64::MAX),
                tokens_allocated: i64::try_from(allocation.tokens_allocated).unwrap_or(i64::MAX),
                selected_json: serde_json::to_string(&selected_audit)?,
                excluded_json: serde_json::to_string(&allocation.excluded)?,
                created_at: occurred_at.clone(),
            }, None, &mut session).await.map_err(Self::db_error)?;
        self.audit(&mut session, allocation.workspace_id, &format!("agent:{}", allocation.agent_id),
            "agent_memory.allocated", "agent_memory_allocation", allocation_id, json!({
                "task_id": allocation.task_id, "token_budget": allocation.token_budget,
                "tokens_allocated": allocation.tokens_allocated, "selected_count": allocation.selected.len(),
                "excluded_count": allocation.excluded.len()
            })).await?;
        session.commit_transaction().await.map_err(Self::db_error)?;
        Ok(allocation)
    }
}


#[cfg(test)]
mod chat_vector_scope_tests {
    use super::*;

    #[test]
    fn chat_vector_filter_isolated_by_workspace_and_owner() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let filter = chat_vector_scope_filter(workspace, owner, "qoin-algorithm-memory-v1");
        assert_eq!(filter.get_str("workspace_id").unwrap(), workspace.to_string());
        assert_eq!(filter.get_str("owner_id").unwrap(), owner.to_string());
        assert_ne!(filter, chat_vector_scope_filter(Uuid::new_v4(), owner, "qoin-algorithm-memory-v1"));
        assert_ne!(filter, chat_vector_scope_filter(workspace, Uuid::new_v4(), "qoin-algorithm-memory-v1"));
        assert_ne!(filter, chat_vector_scope_filter(workspace, owner, "legacy-market-vector-v0"));
    }
}
