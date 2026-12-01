//! MongoDB-native memory document lifecycle and retrieval metadata.
//! The document repository is authoritative; writes and lifecycle transitions are
//! synchronous, versioned MongoDB operations rather than a SQLite outbox.
use crate::{
    memory_documents::{MemoryDocument, MemoryDocumentError, MemoryDocumentRepository},
    mongo_backend::MongoBackend,
};
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use mongodb::{
    bson::doc,
    options::{FindOneAndUpdateOptions, ReturnDocument},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum MemoryOutboxError {
    #[error("MongoDB backend operation failed: {0}")]
    Backend(#[from] crate::mongo_backend::MongoBackendError),
    #[error("MongoDB memory metadata operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("MongoDB memory document operation failed: {0}")]
    Document(#[from] MemoryDocumentError),
    #[error("memory metadata serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("memory document version conflicts with authoritative metadata")]
    VersionConflict,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryOutboxEvent {
    pub event_id: Uuid,
    pub document: MemoryDocument,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthorizedMemoryDocumentVersion {
    pub version: u64,
    pub content_hash: String,
    pub source_event_sequence: u64,
    pub qkv_version: String,
    pub qoin_vector_version: Option<String>,
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub owner_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordedMemoryFeedback {
    pub feedback_id: Uuid,
    pub memory_id: Uuid,
    pub document_version: u64,
    pub event_type: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLifecycleAction {
    Archive,
    Restore,
    Delete,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryReconciliationIssue {
    pub memory_id: Uuid,
    pub version: u64,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryReconciliationReport {
    pub authoritative_versions_scanned: usize,
    pub mongo_documents_scanned: usize,
    pub pending_outbox_events: u64,
    pub processing_outbox_events: u64,
    pub dead_letter_outbox_events: u64,
    pub scan_limit_reached: bool,
    pub issues: Vec<MemoryReconciliationIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryEventSequence {
    workspace_id: String,
    sequence: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryEventDocument {
    event_id: String,
    workspace_id: String,
    chat_id: String,
    sequence: i64,
    memory_id: String,
    version: i64,
    actor_user_id: String,
    event_type: String,
    occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryFeedbackDocument {
    feedback_id: String,
    workspace_id: String,
    session_id: String,
    agent_id: String,
    actor_user_id: String,
    memory_id: String,
    document_version: i64,
    event_type: String,
    evidence_json: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionPinnedDocument {
    memory_id: String,
    version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionEpochDocument {
    #[serde(rename = "_id")]
    id: String,
    epoch_id: String,
    workspace_id: String,
    session_id: String,
    agent_id: String,
    owner_user_id: String,
    task_id: Option<String>,
    project_id: Option<String>,
    qoin_scoring_version: String,
    documents: Vec<SessionPinnedDocument>,
    created_at: String,
}

#[derive(Clone)]
pub struct MemoryOutbox {
    backend: MongoBackend,
    repository: Arc<dyn MemoryDocumentRepository>,
}

impl MemoryOutbox {
    pub fn new(backend: MongoBackend, repository: Arc<dyn MemoryDocumentRepository>) -> Self {
        Self {
            backend,
            repository,
        }
    }

    async fn next_sequence(&self, workspace_id: Uuid) -> Result<u64, MemoryOutboxError> {
        let counter = self
            .backend
            .collection::<MemoryEventSequence>("memory_event_sequences")
            .find_one_and_update(
                doc! { "workspace_id": workspace_id.to_string() },
                doc! {
                    "$inc": { "sequence": 1_i64 },
                    "$setOnInsert": { "workspace_id": workspace_id.to_string() },
                },
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?
            .ok_or(MemoryOutboxError::VersionConflict)?;
        u64::try_from(counter.sequence).map_err(|_| MemoryOutboxError::VersionConflict)
    }

    async fn record_event(
        &self,
        document: &MemoryDocument,
        actor_user_id: Uuid,
        event_type: &str,
    ) -> Result<(), MemoryOutboxError> {
        let sequence = i64::try_from(document.source_event_sequence)
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        self.backend
            .insert_one(
                "memory_events",
                MemoryEventDocument {
                    event_id: Uuid::new_v4().to_string(),
                    workspace_id: document.workspace_id.to_string(),
                    chat_id: document.workspace_id.to_string(),
                    sequence,
                    memory_id: document.memory_id.to_string(),
                    version: i64::try_from(document.version)
                        .map_err(|_| MemoryOutboxError::VersionConflict)?,
                    actor_user_id: actor_user_id.to_string(),
                    event_type: event_type.to_owned(),
                    occurred_at: Utc::now().to_rfc3339(),
                },
            )
            .await?;
        Ok(())
    }

    /// Persist the immutable document version and its lifecycle event in MongoDB.
    pub async fn enqueue(
        &self,
        document: &mut MemoryDocument,
        actor_user_id: Uuid,
    ) -> Result<(), MemoryOutboxError> {
        document
            .validate()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        if document.status != "proposed" {
            return Err(MemoryOutboxError::VersionConflict);
        }
        document.source_event_sequence = self.next_sequence(document.workspace_id).await?;
        document
            .validate()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        self.repository.put_version(document.clone()).await?;
        self.record_event(document, actor_user_id, "proposed")
            .await?;
        Ok(())
    }

    pub async fn approve(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        version: u64,
        actor_user_id: Uuid,
    ) -> Result<bool, MemoryOutboxError> {
        let Some(mut document) = self.repository.get_version(memory_id, version).await? else {
            return Ok(false);
        };
        if document.workspace_id != workspace_id || document.status != "proposed" {
            return Ok(false);
        }
        document.version = version
            .checked_add(1)
            .ok_or(MemoryOutboxError::VersionConflict)?;
        document.status = "ready".to_owned();
        document.updated_at = Utc::now();
        document.source_event_sequence = self.next_sequence(workspace_id).await?;
        document
            .validate()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        self.repository.put_version(document.clone()).await?;
        self.record_event(&document, actor_user_id, "approved")
            .await?;
        Ok(true)
    }

    pub async fn transition_lifecycle(
        &self,
        repository: &dyn MemoryDocumentRepository,
        workspace_id: Uuid,
        memory_id: Uuid,
        version: u64,
        actor_user_id: Uuid,
        action: MemoryLifecycleAction,
    ) -> Result<bool, MemoryOutboxError> {
        let Some(mut document) = repository.get_version(memory_id, version).await? else {
            return Ok(false);
        };
        if document.workspace_id != workspace_id {
            return Ok(false);
        }
        let next_status = match action {
            MemoryLifecycleAction::Archive if document.status == "ready" => "archived",
            MemoryLifecycleAction::Restore if document.status == "archived" => "ready",
            MemoryLifecycleAction::Delete if document.status != "deleted" => "deleted",
            _ => return Ok(false),
        };
        document.version = version
            .checked_add(1)
            .ok_or(MemoryOutboxError::VersionConflict)?;
        document.status = next_status.to_owned();
        document.updated_at = Utc::now();
        document.source_event_sequence = self.next_sequence(workspace_id).await?;
        document
            .validate()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        repository.put_version(document.clone()).await?;
        self.record_event(&document, actor_user_id, next_status)
            .await?;
        Ok(true)
    }

    fn is_visible(
        document: &MemoryDocument,
        requester_agent_id: Uuid,
        task_id: Option<Uuid>,
        project_id: Option<Uuid>,
    ) -> bool {
        match document.scope.as_str() {
            "workspace_shared" => true,
            "agent_private" => document.owner_id == Some(requester_agent_id),
            "task_shared" => document.task_id.is_some() && document.task_id == task_id,
            "project_shared" => document.project_id.is_some() && document.project_id == project_id,
            _ => false,
        }
    }

    pub async fn list_authorized_document_refs(
        &self,
        workspace_id: Uuid,
        requester_agent_id: Uuid,
        _requester_user_id: Uuid,
        task_id: Option<Uuid>,
        project_id: Option<Uuid>,
        limit: usize,
    ) -> Result<Vec<(Uuid, u64)>, MemoryOutboxError> {
        let documents = self
            .repository
            .list_workspace_documents(workspace_id, 5_000)
            .await?;
        let mut latest = HashMap::<Uuid, MemoryDocument>::new();
        for document in documents {
            if document.workspace_id != workspace_id
                || document.status != "ready"
                || !Self::is_visible(&document, requester_agent_id, task_id, project_id)
            {
                continue;
            }
            let replace = latest
                .get(&document.memory_id)
                .is_none_or(|existing| existing.version < document.version);
            if replace {
                latest.insert(document.memory_id, document);
            }
        }
        let mut documents = latest.into_values().collect::<Vec<_>>();
        documents.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
        Ok(documents
            .into_iter()
            .take(limit.clamp(1, 200))
            .map(|document| (document.memory_id, document.version))
            .collect())
    }

    pub async fn get_authorized_document(
        &self,
        repository: &dyn MemoryDocumentRepository,
        workspace_id: Uuid,
        memory_id: Uuid,
        version: u64,
        requester_agent_id: Uuid,
        _requester_user_id: Uuid,
        task_id: Option<Uuid>,
        project_id: Option<Uuid>,
    ) -> Result<Option<MemoryDocument>, MemoryOutboxError> {
        let Some(document) = repository.get_version(memory_id, version).await? else {
            return Ok(None);
        };
        if document.workspace_id != workspace_id
            || document.status != "ready"
            || document.validate().is_err()
            || !Self::is_visible(&document, requester_agent_id, task_id, project_id)
        {
            return Ok(None);
        }
        Ok(Some(document))
    }

    /// Return the immutable document versions pinned to a chat session for one
    /// agent. The first authorized read creates the epoch; later reads reuse its
    /// exact version list and scoring-policy version.
    pub async fn list_session_authorized_documents(
        &self,
        repository: &dyn MemoryDocumentRepository,
        workspace_id: Uuid,
        session_id: Uuid,
        agent_id: Uuid,
        requester_user_id: Uuid,
        limit: usize,
        qoin_scoring_version: &str,
    ) -> Result<Option<(Uuid, Option<Uuid>, Option<String>, Vec<MemoryDocument>)>, MemoryOutboxError>
    {
        let chat = self
            .backend
            .collection::<mongodb::bson::Document>("chats")
            .find_one(
                doc! {
                    "id": session_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": requester_user_id.to_string(),
                    "archived": { "$ne": true },
                },
                None,
            )
            .await?;
        let Some(chat) = chat else {
            return Ok(None);
        };
        let task_id = chat
            .get_str("task_id")
            .ok()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        let project_id = chat
            .get_str("project_id")
            .ok()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;

        let epoch_key = format!("{workspace_id}:{session_id}:{agent_id}");
        let epochs = self
            .backend
            .collection::<SessionEpochDocument>("memory_session_epochs");
        let mut epoch = epochs.find_one(doc! { "_id": &epoch_key }, None).await?;

        if epoch.is_none() {
            let refs = self
                .list_authorized_document_refs(
                    workspace_id,
                    agent_id,
                    requester_user_id,
                    task_id,
                    project_id,
                    limit,
                )
                .await?;
            let mut pinned = Vec::with_capacity(refs.len());
            for (memory_id, version) in refs {
                let Some(document) = repository.get_version(memory_id, version).await? else {
                    continue;
                };
                if document.workspace_id == workspace_id
                    && document.status == "ready"
                    && Self::is_visible(&document, agent_id, task_id, project_id)
                    && document.validate().is_ok()
                {
                    pinned.push(SessionPinnedDocument {
                        memory_id: memory_id.to_string(),
                        version: i64::try_from(version)
                            .map_err(|_| MemoryOutboxError::VersionConflict)?,
                    });
                }
            }
            let candidate = SessionEpochDocument {
                id: epoch_key.clone(),
                epoch_id: Uuid::new_v4().to_string(),
                workspace_id: workspace_id.to_string(),
                session_id: session_id.to_string(),
                agent_id: agent_id.to_string(),
                owner_user_id: requester_user_id.to_string(),
                task_id: task_id.map(|id| id.to_string()),
                project_id: project_id.map(|id| id.to_string()),
                qoin_scoring_version: qoin_scoring_version.to_owned(),
                documents: pinned,
                created_at: Utc::now().to_rfc3339(),
            };
            match epochs.insert_one(candidate.clone(), None).await {
                Ok(_) => epoch = Some(candidate),
                Err(insert_error) => {
                    epoch = epochs.find_one(doc! { "_id": &epoch_key }, None).await?;
                    if epoch.is_none() {
                        return Err(MemoryOutboxError::Mongo(insert_error));
                    }
                }
            }
        }

        let epoch = epoch.ok_or(MemoryOutboxError::VersionConflict)?;
        if epoch.workspace_id != workspace_id.to_string()
            || epoch.session_id != session_id.to_string()
            || epoch.agent_id != agent_id.to_string()
            || epoch.owner_user_id != requester_user_id.to_string()
        {
            return Ok(None);
        }
        let epoch_id =
            Uuid::parse_str(&epoch.epoch_id).map_err(|_| MemoryOutboxError::VersionConflict)?;
        let pinned_task_id = epoch
            .task_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        let pinned_project_id = epoch
            .project_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        let mut documents = Vec::with_capacity(epoch.documents.len().min(limit));
        for pin in epoch.documents.iter().take(limit.clamp(1, 100)) {
            let memory_id =
                Uuid::parse_str(&pin.memory_id).map_err(|_| MemoryOutboxError::VersionConflict)?;
            let version =
                u64::try_from(pin.version).map_err(|_| MemoryOutboxError::VersionConflict)?;
            let Some(document) = repository.get_version(memory_id, version).await? else {
                return Err(MemoryOutboxError::VersionConflict);
            };
            if document.workspace_id != workspace_id
                || document.status != "ready"
                || !Self::is_visible(&document, agent_id, pinned_task_id, pinned_project_id)
                || document.validate().is_err()
            {
                return Err(MemoryOutboxError::VersionConflict);
            }
            documents.push(document);
        }
        Ok(Some((
            epoch_id,
            pinned_task_id,
            Some(epoch.qoin_scoring_version),
            documents,
        )))
    }

    pub async fn list_authorized_document_versions(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        requester_agent_id: Uuid,
        _requester_user_id: Uuid,
        task_id: Option<Uuid>,
        project_id: Option<Uuid>,
        before_version: Option<u64>,
        requested_limit: usize,
    ) -> Result<Vec<AuthorizedMemoryDocumentVersion>, MemoryOutboxError> {
        let mut versions = self.repository.list_versions(memory_id).await?;
        versions.retain(|document| {
            document.workspace_id == workspace_id
                && document.status == "ready"
                && before_version.is_none_or(|before| document.version < before)
                && Self::is_visible(document, requester_agent_id, task_id, project_id)
                && document.validate().is_ok()
        });
        versions.sort_by_key(|document| std::cmp::Reverse(document.version));
        Ok(versions
            .into_iter()
            .take(requested_limit.clamp(1, 101))
            .map(|document| AuthorizedMemoryDocumentVersion {
                version: document.version,
                content_hash: document.content_hash,
                source_event_sequence: document.source_event_sequence,
                qkv_version: document.qkv_version,
                qoin_vector_version: document.qoin_vector_version,
                scope: document.scope,
                project_id: document.project_id,
                owner_id: document.owner_id,
                task_id: document.task_id,
            })
            .collect())
    }

    pub async fn feedback_signals(
        &self,
        workspace_id: Uuid,
        versions: &[(Uuid, u64)],
    ) -> Result<HashMap<(Uuid, u64), (f32, f32)>, MemoryOutboxError> {
        if versions.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = versions
            .iter()
            .map(|(id, _)| id.to_string())
            .collect::<Vec<_>>();
        let mut cursor = self
            .backend
            .collection::<MemoryFeedbackDocument>("memory_retrieval_feedback")
            .find(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "memory_id": { "$in": ids },
                },
                None,
            )
            .await?;
        let wanted = versions.iter().copied().collect::<HashSet<_>>();
        let mut counts = HashMap::<(Uuid, u64), (u64, u64)>::new();
        while let Some(feedback) = cursor.try_next().await? {
            let Ok(memory_id) = Uuid::parse_str(&feedback.memory_id) else {
                continue;
            };
            let Ok(version) = u64::try_from(feedback.document_version) else {
                continue;
            };
            if !wanted.contains(&(memory_id, version)) {
                continue;
            }
            let entry = counts.entry((memory_id, version)).or_default();
            match feedback.event_type.as_str() {
                "helpful" | "selected" | "reused" => entry.0 = entry.0.saturating_add(1),
                "irrelevant" | "contradicted" | "incorrect" => entry.1 = entry.1.saturating_add(1),
                _ => {}
            }
        }
        Ok(counts
            .into_iter()
            .map(|(key, (positive, negative))| {
                let total = (positive + negative) as f32;
                (
                    key,
                    (
                        (positive as f32 + 1.0) / (total + 2.0),
                        (negative as f32 + 1.0) / (total + 2.0),
                    ),
                )
            })
            .collect())
    }

    pub async fn record_retrieval_feedback(
        &self,
        workspace_id: Uuid,
        session_id: Uuid,
        agent_id: Uuid,
        actor_user_id: Uuid,
        memory_id: Uuid,
        document_version: u64,
        event_type: &str,
        evidence: &Value,
    ) -> Result<Option<RecordedMemoryFeedback>, MemoryOutboxError> {
        const ALLOWED: &[&str] = &[
            "retrieved",
            "selected",
            "ignored",
            "reused",
            "helpful",
            "irrelevant",
            "contradicted",
            "incorrect",
        ];
        if !ALLOWED.contains(&event_type) || serde_json::to_vec(evidence)?.len() > 4_096 {
            return Err(MemoryOutboxError::VersionConflict);
        }
        let membership = self
            .backend
            .collection::<mongodb::bson::Document>("workspace_memberships")
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": actor_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
            )
            .await?;
        if membership.is_none() {
            return Ok(None);
        }
        let epoch_key = format!("{workspace_id}:{session_id}:{agent_id}");
        let epoch = self
            .backend
            .collection::<SessionEpochDocument>("memory_session_epochs")
            .find_one(doc! { "_id": &epoch_key }, None)
            .await?;
        let Some(epoch) = epoch else {
            return Ok(None);
        };
        if epoch.workspace_id != workspace_id.to_string()
            || epoch.session_id != session_id.to_string()
            || epoch.agent_id != agent_id.to_string()
            || epoch.owner_user_id != actor_user_id.to_string()
            || !epoch.documents.iter().any(|pin| {
                pin.memory_id == memory_id.to_string()
                    && u64::try_from(pin.version).ok() == Some(document_version)
            })
        {
            return Ok(None);
        }
        let task_id = epoch
            .task_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        let project_id = epoch
            .project_id
            .as_deref()
            .map(Uuid::parse_str)
            .transpose()
            .map_err(|_| MemoryOutboxError::VersionConflict)?;
        let Some(document) = self
            .repository
            .get_version(memory_id, document_version)
            .await?
        else {
            return Ok(None);
        };
        if document.workspace_id != workspace_id
            || document.status != "ready"
            || !Self::is_visible(&document, agent_id, task_id, project_id)
            || document.validate().is_err()
        {
            return Ok(None);
        }
        let feedback = RecordedMemoryFeedback {
            feedback_id: Uuid::new_v4(),
            memory_id,
            document_version,
            event_type: event_type.to_owned(),
            created_at: Utc::now(),
        };
        let row = MemoryFeedbackDocument {
            feedback_id: feedback.feedback_id.to_string(),
            workspace_id: workspace_id.to_string(),
            session_id: session_id.to_string(),
            agent_id: agent_id.to_string(),
            actor_user_id: actor_user_id.to_string(),
            memory_id: memory_id.to_string(),
            document_version: i64::try_from(document_version)
                .map_err(|_| MemoryOutboxError::VersionConflict)?,
            event_type: event_type.to_owned(),
            evidence_json: serde_json::to_string(evidence)?,
            created_at: feedback.created_at.to_rfc3339(),
        };
        self.backend
            .insert_one("memory_retrieval_feedback", row)
            .await?;
        Ok(Some(feedback))
    }

    pub async fn reconcile_workspace(
        &self,
        repository: &dyn MemoryDocumentRepository,
        workspace_id: Uuid,
        requested_limit: usize,
    ) -> Result<MemoryReconciliationReport, MemoryOutboxError> {
        let limit = requested_limit.clamp(1, 5_000);
        let documents = repository
            .list_workspace_documents(workspace_id, limit)
            .await?;
        let mut issues = Vec::new();
        let mut seen = HashSet::new();
        for document in &documents {
            if document.workspace_id != workspace_id || document.validate().is_err() {
                issues.push(MemoryReconciliationIssue {
                    memory_id: document.memory_id,
                    version: document.version,
                    kind: "invalid_document".to_owned(),
                });
            }
            if !seen.insert((document.memory_id, document.version)) {
                issues.push(MemoryReconciliationIssue {
                    memory_id: document.memory_id,
                    version: document.version,
                    kind: "duplicate_version".to_owned(),
                });
            }
        }
        Ok(MemoryReconciliationReport {
            authoritative_versions_scanned: documents.len(),
            mongo_documents_scanned: documents.len(),
            pending_outbox_events: 0,
            processing_outbox_events: 0,
            dead_letter_outbox_events: 0,
            scan_limit_reached: documents.len() >= limit,
            issues,
        })
    }

    /// Mongo writes are synchronous; there is no dead-letter queue to retry.
    /// This endpoint remains idempotent and confirms that the immutable version exists.
    pub async fn retry_dead_letter(
        &self,
        workspace_id: Uuid,
        memory_id: Uuid,
        version: u64,
        _actor_user_id: Uuid,
    ) -> Result<bool, MemoryOutboxError> {
        let Some(document) = self.repository.get_version(memory_id, version).await? else {
            return Ok(false);
        };
        Ok(document.workspace_id == workspace_id && document.validate().is_ok())
    }
}
