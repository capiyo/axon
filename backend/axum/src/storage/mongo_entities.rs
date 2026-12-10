//! Transactional MongoDB persistence for core entities, audit events and task leases.
use crate::{
    audit::AuditEvent,
    mongo_backend::{MongoBackend, MongoBackendError},
    storage::{
        AgentCredentialIdentity, EntityKind, IssuedAgentCredential, StorageError, StorageMutation,
        StoredEntity,
    },
};
use chrono::Utc;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, to_document},
    options::{FindOneAndUpdateOptions, FindOptions, ReturnDocument, UpdateOptions},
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
    #[error("MongoDB document violates the Axon storage schema: {0}")]
    InvalidDocument(&'static str),
    #[error("supervisor artifact write rejected because its fencing token is stale")]
    StaleFencingToken,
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
struct UserDocument {
    id: String,
    provider: String,
    subject: String,
    email: String,
    display_name: Option<String>,
    avatar_url: Option<String>,
    #[serde(default)]
    headline: Option<String>,
    #[serde(default)]
    bio: Option<String>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    services: Vec<String>,
    #[serde(default)]
    location: Option<String>,
    #[serde(default)]
    discoverable: bool,
    personal_workspace_id: Option<String>,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct WorkspaceMembershipDocument {
    workspace_id: String,
    user_id: String,
    role: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentCredentialDocument {
    credential_id: String,
    workspace_id: String,
    agent_id: String,
    owner_user_id: String,
    secret_hash: String,
    created_at: String,
    expires_at: String,
    revoked_at: Option<String>,
    last_used_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectDocument {
    id: String,
    workspace_id: String,
    name: String,
    created_by_user_id: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectMembershipDocument {
    project_id: String,
    user_id: String,
    role: String,
    created_at: String,
    revoked_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DailySpendDocument {
    user_id: String,
    usage_date: String,
    spent_micros: i64,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProviderAttemptDocument {
    run_id: String,
    node_id: String,
    agent_id: String,
    provider_id: String,
    model_id: String,
    provider_attempt: i32,
    outcome: String,
    error_kind: Option<String>,
    #[serde(default)]
    latency_ms: Option<i64>,
    #[serde(default)]
    verified_outcome: Option<bool>,
    occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProviderDailyUsageDocument {
    agent_id: String,
    usage_date: String,
    requests: i64,
    tokens: i64,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AuditSequenceDocument {
    workspace_id: String,
    sequence: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NotificationDocument {
    id: String,
    recipient_id: String,
    workspace_id: Option<String>,
    event_type: String,
    entity_type: String,
    entity_id: String,
    title: String,
    body: String,
    created_at: String,
    read_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MongoNotification {
    pub id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub event_type: String,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub title: String,
    pub body: String,
    pub created_at: chrono::DateTime<Utc>,
    pub read_at: Option<chrono::DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MongoNotificationPage {
    pub items: Vec<MongoNotification>,
    pub unread_count: i64,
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

    pub async fn ensure_provider_usage_indexes(&self) -> Result<(), MongoEntityError> {
        self.backend
            .collection::<ProviderAttemptDocument>("provider_attempts")
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(doc! { "run_id": 1, "node_id": 1, "provider_attempt": 1, "agent_id": 1 })
                    .options(
                        mongodb::options::IndexOptions::builder()
                            .unique(true)
                            .build(),
                    )
                    .build(),
                None,
            )
            .await?;

        self.backend
            .collection::<ProviderDailyUsageDocument>("provider_daily_usage")
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(doc! { "agent_id": 1, "usage_date": 1 })
                    .options(
                        mongodb::options::IndexOptions::builder()
                            .unique(true)
                            .build(),
                    )
                    .build(),
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn provider_daily_usage(
        &self,
        agent_id: Uuid,
        usage_date: &str,
    ) -> Result<(u64, u64), MongoEntityError> {
        let collection = self
            .backend
            .collection::<ProviderDailyUsageDocument>("provider_daily_usage");
        let usage = collection
            .find_one(
                doc! { "agent_id": agent_id.to_string(), "usage_date": usage_date },
                None,
            )
            .await?;
        Ok(usage
            .map(|item| {
                (
                    u64::try_from(item.requests).unwrap_or(0),
                    u64::try_from(item.tokens).unwrap_or(0),
                )
            })
            .unwrap_or((0, 0)))
    }

    /// Atomically reserve one daily request and its estimated token budget.
    /// A rejected reservation does not increment either counter.
    pub async fn reserve_provider_daily_quota(
        &self,
        agent_id: Uuid,
        usage_date: &str,
        request_limit: Option<u32>,
        token_limit: Option<u64>,
        estimated_tokens: u64,
    ) -> Result<bool, MongoEntityError> {
        let collection = self
            .backend
            .collection::<ProviderDailyUsageDocument>("provider_daily_usage");
        let key = doc! { "agent_id": agent_id.to_string(), "usage_date": usage_date };
        let now = Utc::now().to_rfc3339();
        if let Err(error) = collection
            .update_one(
                key.clone(),
                doc! { "$setOnInsert": {
                    "agent_id": agent_id.to_string(),
                    "usage_date": usage_date,
                    "requests": 0_i64,
                    "tokens": 0_i64,
                    "updated_at": &now
                }},
                UpdateOptions::builder().upsert(true).build(),
            )
            .await
        {
            // A concurrent first reservation may win the unique-key insert.
            if !error.to_string().contains("E11000") {
                return Err(error.into());
            }
        }

        let mut conditions = Vec::new();
        if let Some(limit) = request_limit {
            conditions.push(mongodb::bson::Bson::Document(doc! {
                "$lt": ["$requests", i64::from(limit)]
            }));
        }
        if let Some(limit) = token_limit {
            conditions.push(mongodb::bson::Bson::Document(doc! {
                "$lte": [
                    { "$add": ["$tokens", estimated_tokens.min(i64::MAX as u64) as i64] },
                    limit.min(i64::MAX as u64) as i64
                ]
            }));
        }
        let mut filter = key;
        if !conditions.is_empty() {
            filter.insert("$expr", doc! { "$and": conditions });
        }
        let reserved = collection
            .find_one_and_update(
                filter,
                doc! { "$inc": {
                    "requests": 1_i64,
                    "tokens": estimated_tokens.min(i64::MAX as u64) as i64
                }, "$set": { "updated_at": now }},
                FindOneAndUpdateOptions::builder()
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?;
        Ok(reserved.is_some())
    }

    /// Reconcile the reservation with provider-reported token usage after a call.
    pub async fn reconcile_provider_daily_tokens(
        &self,
        agent_id: Uuid,
        usage_date: &str,
        reserved_tokens: u64,
        actual_tokens: u64,
    ) -> Result<(), MongoEntityError> {
        let delta =
            actual_tokens.min(i64::MAX as u64) as i64 - reserved_tokens.min(i64::MAX as u64) as i64;
        self.backend.collection::<ProviderDailyUsageDocument>("provider_daily_usage")
            .update_one(
                doc! { "agent_id": agent_id.to_string(), "usage_date": usage_date },
                doc! { "$inc": { "tokens": delta }, "$set": { "updated_at": Utc::now().to_rfc3339() }},
                None,
            ).await?;
        Ok(())
    }

    pub async fn mark_latest_provider_attempt_verified(
        &self,
        run_id: Uuid,
        node_id: Uuid,
        agent_id: Uuid,
        task_attempt: u8,
        passed: bool,
    ) -> Result<Option<u64>, MongoEntityError> {
        let first_attempt = i32::from(task_attempt).saturating_mul(8).saturating_add(1);
        let last_attempt = first_attempt.saturating_add(7);
        let updated = self
            .backend
            .collection::<ProviderAttemptDocument>("provider_attempts")
            .find_one_and_update(
                doc! {
                    "run_id": run_id.to_string(),
                    "node_id": node_id.to_string(),
                    "agent_id": agent_id.to_string(),
                    "provider_attempt": { "$gte": first_attempt, "$lte": last_attempt },
                    "outcome": "succeeded",
                    "verified_outcome": mongodb::bson::Bson::Null
                },
                doc! { "$set": { "verified_outcome": passed } },
                FindOneAndUpdateOptions::builder()
                    .sort(doc! { "provider_attempt": -1 })
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?;
        Ok(updated
            .and_then(|attempt| attempt.latency_ms)
            .map(|latency| u64::try_from(latency).unwrap_or(0)))
    }

    pub async fn mark_provider_attempt_verified(
        &self,
        run_id: Uuid,
        node_id: Uuid,
        agent_id: Uuid,
        provider_attempt: u8,
        passed: bool,
    ) -> Result<bool, MongoEntityError> {
        let result = self
            .backend
            .collection::<ProviderAttemptDocument>("provider_attempts")
            .update_one(
                doc! {
                    "run_id": run_id.to_string(),
                    "node_id": node_id.to_string(),
                    "agent_id": agent_id.to_string(),
                    "provider_attempt": i32::from(provider_attempt),
                    "outcome": "succeeded",
                    "verified_outcome": mongodb::bson::Bson::Null
                },
                doc! { "$set": { "verified_outcome": passed } },
                None,
            )
            .await?;
        Ok(result.modified_count == 1)
    }

    pub async fn record_provider_attempt(
        &self,
        run_id: Uuid,
        node_id: Uuid,
        agent_id: Uuid,
        provider_id: &str,
        model_id: &str,
        provider_attempt: u8,
        outcome: &str,
        error_kind: Option<&str>,
        latency_ms: Option<u64>,
    ) -> Result<(), MongoEntityError> {
        self.backend
            .collection::<ProviderAttemptDocument>("provider_attempts")
            .replace_one(
                doc! {
                    "run_id": run_id.to_string(),
                    "node_id": node_id.to_string(),
                    "provider_attempt": i32::from(provider_attempt),
                    "agent_id": agent_id.to_string()
                },
                ProviderAttemptDocument {
                    run_id: run_id.to_string(),
                    node_id: node_id.to_string(),
                    agent_id: agent_id.to_string(),
                    provider_id: provider_id.to_owned(),
                    model_id: model_id.to_owned(),
                    provider_attempt: i32::from(provider_attempt),
                    outcome: outcome.to_owned(),
                    error_kind: error_kind.map(str::to_owned),
                    latency_ms: latency_ms.map(|value| value.min(i64::MAX as u64) as i64),
                    verified_outcome: None,
                    occurred_at: Utc::now().to_rfc3339(),
                },
                mongodb::options::ReplaceOptions::builder()
                    .upsert(true)
                    .build(),
            )
            .await?;
        Ok(())
    }

    pub async fn ping(&self) -> Result<(), MongoEntityError> {
        self.backend.ping().await?;
        Ok(())
    }

    /// Append a standalone audit event using the same workspace sequence as entity writes.
    pub async fn append_audit_event(
        &self,
        mut event: AuditEvent,
    ) -> Result<AuditEvent, MongoEntityError> {
        let workspace_id = event.workspace_id.ok_or(
            MongoEntityError::InvalidDocument("tool audit events require a workspace"),
        )?;
        event.sequence = self.next_audit_sequence(workspace_id).await?;
        let document = AuditDocument {
            event_id: event.event_id,
            workspace_id: Some(workspace_id.to_string()),
            occurred_at: event.occurred_at.to_rfc3339(),
            event: event.clone(),
        };
        self.audit_events.insert_one(document, None).await?;
        Ok(event)
    }

    async fn next_audit_sequence(&self, workspace_id: Uuid) -> Result<u64, MongoEntityError> {
        let counters = self
            .backend
            .collection::<AuditSequenceDocument>("audit_sequences");
        let counter = counters.find_one_and_update(
            doc! { "workspace_id": workspace_id.to_string() },
            doc! { "$inc": { "sequence": 1_i64 }, "$setOnInsert": { "workspace_id": workspace_id.to_string() } },
            FindOneAndUpdateOptions::builder()
                .upsert(true)
                .return_document(ReturnDocument::After)
                .build(),
        ).await?.ok_or(MongoEntityError::InvalidDocument("audit sequence counter was not returned"))?;
        u64::try_from(counter.sequence)
            .map_err(|_| MongoEntityError::InvalidDocument("audit sequence is negative"))
    }

    /// Persist a task output/verdict in the same transaction that writes to the
    /// graph document guarded by the current fencing token. Updating the graph
    /// document inside the transaction forces lease takeovers to conflict rather
    /// than allowing a stale snapshot read followed by an artifact insert.
    pub async fn persist_supervisor_artifact_fenced(
        &self,
        artifact: crate::model::Artifact,
        fencing_token: u64,
        mut event: AuditEvent,
    ) -> Result<(Uuid, Option<AuditEvent>), MongoEntityError> {
        if !self.backend.transactions_supported() {
            return Err(MongoEntityError::InvalidDocument(
                "fenced supervisor artifact writes require MongoDB replica-set transactions",
            ));
        }
        let run_id = artifact.run_id;
        let node_id = artifact.node_id;
        let attempt_number = artifact.attempt_number;
        let kind = artifact.kind;
        let token = i64::try_from(fencing_token).map_err(|_| {
            MongoEntityError::InvalidDocument("fencing token exceeds MongoDB integer range")
        })?;
        event.sequence = self.next_audit_sequence(artifact.workspace_id).await?;
        if event.workspace_id != Some(artifact.workspace_id)
            || event.entity_id != artifact.id.to_string()
            || event.entity_type != "artifact"
        {
            return Err(MongoEntityError::InvalidDocument(
                "fenced artifact audit event does not match its artifact",
            ));
        }
        let audit = AuditDocument {
            event_id: event.event_id,
            workspace_id: Some(artifact.workspace_id.to_string()),
            occurred_at: event.occurred_at.to_rfc3339(),
            event,
        };
        let now = Utc::now().to_rfc3339();
        let mut session = self.backend.client().start_session(None).await?;
        session.start_transaction(None).await?;

        let graphs = self
            .backend
            .collection::<mongodb::bson::Document>("supervisor_task_graphs");
        let fence = graphs
            .update_one_with_session(
                doc! {
                    "run_id": run_id.to_string(),
                    "fencing_token": token,
                    "lease_expires_at": { "$gt": &now }
                },
                doc! { "$inc": { "artifact_write_sequence": 1_i64 } },
                None,
                &mut session,
            )
            .await?;

        if fence.matched_count != 1 {
            let _ = session.abort_transaction().await;
            return Err(MongoEntityError::StaleFencingToken);
        }

        let stored = EntityDocument {
            kind: "artifact".to_owned(),
            id: artifact.id.to_string(),
            workspace_id: Some(artifact.workspace_id.to_string()),
            created_at: artifact.captured_at.to_rfc3339(),
            payload: StoredEntity::Artifact(artifact.clone()),
        };
        match self
            .entities
            .insert_one_with_session(stored, None, &mut session)
            .await
        {
            Ok(_) => {}
            Err(error) if error.to_string().contains("E11000") => {
                let _ = session.abort_transaction().await;
                let existing = self
                    .entities
                    .find_one(
                        doc! {
                            "kind": "artifact",
                            "payload.record.run_id": run_id.to_string(),
                            "payload.record.node_id": node_id.to_string(),
                            "payload.record.attempt_number": i32::from(attempt_number),
                            "payload.record.kind": match kind {
                                crate::model::ArtifactKind::Output => "output",
                                crate::model::ArtifactKind::Verdict => "verdict",
                            }
                        },
                        None,
                    )
                    .await?;
                let existing_id = existing
                    .and_then(|document| Uuid::parse_str(&document.id).ok())
                    .ok_or(MongoEntityError::InvalidDocument(
                        "artifact idempotency index matched but the artifact could not be loaded",
                    ))?;
                return Ok((existing_id, None));
            }
            Err(error) => {
                let _ = session.abort_transaction().await;
                return Err(MongoEntityError::Mongo(error));
            }
        }

        self.audit_events
            .insert_one_with_session(audit.clone(), None, &mut session)
            .await?;
        session.commit_transaction().await?;
        Ok((artifact.id, Some(audit.event)))
    }

    /// Entity changes and their audit record commit in one MongoDB transaction.
    pub async fn apply(&self, mutation: StorageMutation) -> Result<(), MongoEntityError> {
        if !self.backend.transactions_supported() {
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
                    .replace_one(
                        doc! { "kind": &stored.kind, "id": &stored.id },
                        stored,
                        mongodb::options::ReplaceOptions::builder()
                            .upsert(true)
                            .build(),
                    )
                    .await?;
            }
            let mut event = mutation.audit;
            if let Some(workspace_id) = event.workspace_id {
                event.sequence = self.next_audit_sequence(workspace_id).await?;
            }
            self.audit_events
                .insert_one(
                    AuditDocument {
                        event_id: event.event_id,
                        workspace_id: event.workspace_id.map(|id| id.to_string()),
                        occurred_at: event.occurred_at.to_rfc3339(),
                        event,
                    },
                    None,
                )
                .await?;
            return Ok(());
        }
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

        let mut event = mutation.audit;
        if let Some(workspace_id) = event.workspace_id {
            event.sequence = self.next_audit_sequence(workspace_id).await?;
        }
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
            .sort(doc! { "event.sequence": 1 })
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

    pub async fn daily_model_spend(
        &self,
        user_id: Uuid,
        usage_date: &str,
    ) -> Result<u64, MongoEntityError> {
        let spend = self
            .backend
            .collection::<DailySpendDocument>("model_daily_spend");
        let record = spend
            .find_one(
                doc! {
                    "user_id": user_id.to_string(),
                    "usage_date": usage_date,
                },
                None,
            )
            .await?;
        Ok(record
            .map(|value| value.spent_micros.max(0) as u64)
            .unwrap_or(0))
    }

    /// Reserve budget with a single conditional increment. Competing requests
    /// cannot push the daily total above the caller's configured limit.
    pub async fn reserve_model_spend(
        &self,
        user_id: Uuid,
        workspace_id: Uuid,
        usage_date: &str,
        amount_micros: u64,
        daily_limit_micros: u64,
    ) -> Result<bool, MongoEntityError> {
        let Ok(amount) = i64::try_from(amount_micros) else {
            return Ok(false);
        };
        let Ok(limit) = i64::try_from(daily_limit_micros) else {
            return Ok(false);
        };
        if amount > limit {
            return Ok(false);
        }

        let now = Utc::now().to_rfc3339();
        let spend = self
            .backend
            .collection::<DailySpendDocument>("model_daily_spend");
        let result = spend
            .find_one_and_update(
                doc! {
                    "user_id": user_id.to_string(),
                    "usage_date": usage_date,
                    "spent_micros": { "$lte": limit - amount },
                },
                doc! {
                    "$inc": { "spent_micros": amount },
                    "$set": { "updated_at": &now },
                    "$setOnInsert": {
                        "user_id": user_id.to_string(),
                        "usage_date": usage_date,
                    }
                },
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await;
        let Some(record) = (match result {
            Ok(value) => value,
            Err(error) if error.to_string().contains("E11000") => return Ok(false),
            Err(error) => return Err(error.into()),
        }) else {
            return Ok(false);
        };

        let mut event = AuditEvent::attributed(
            format!("human:{user_id}"),
            Some(workspace_id),
            "assignment_budget.reserved",
            "daily_model_budget",
            format!("{user_id}:{usage_date}"),
            serde_json::json!({
                "reserved_micros": amount_micros,
                "daily_limit_micros": daily_limit_micros,
                "spent_micros": record.spent_micros,
            }),
        );
        event.sequence = self.next_audit_sequence(workspace_id).await?;
        self.audit_events
            .insert_one(
                AuditDocument {
                    event_id: event.event_id,
                    workspace_id: Some(workspace_id.to_string()),
                    occurred_at: event.occurred_at.to_rfc3339(),
                    event,
                },
                None,
            )
            .await?;
        Ok(true)
    }

    /// Provision or refresh a Google identity and its canonical personal workspace.
    /// The unique provider/subject index makes concurrent first logins converge.
    pub async fn ensure_google_user(
        &self,
        subject: &str,
        email: &str,
        display_name: Option<&str>,
        avatar_url: Option<&str>,
    ) -> Result<crate::storage::UserWorkspace, MongoEntityError> {
        let users = self.backend.collection::<UserDocument>("users");
        let candidate_id = Uuid::new_v4();
        let now = Utc::now().to_rfc3339();
        let mut profile_update = doc! { "email": email };
        if let Some(display_name) = display_name {
            profile_update.insert("display_name", display_name);
        }
        if let Some(avatar_url) = avatar_url {
            profile_update.insert("avatar_url", avatar_url);
        }
        let user = users
            .find_one_and_update(
                doc! { "provider": "google", "subject": subject },
                doc! {
                    "$set": profile_update,
                    "$setOnInsert": {
                        "id": candidate_id.to_string(),
                        "provider": "google",
                        "subject": subject,
                        "created_at": &now,
                        "personal_workspace_id": mongodb::bson::Bson::Null,
                    }
                },
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?
            .ok_or_else(|| {
                MongoEntityError::InvalidDocument("Google user upsert returned no document")
            })?;

        let user_id = Uuid::parse_str(&user.id)
            .map_err(|_| MongoEntityError::InvalidDocument("stored user id is invalid"))?;
        let workspace = if let Some(workspace_id) = user.personal_workspace_id.as_deref() {
            self.load_workspace(workspace_id).await?
        } else {
            let candidate = crate::model::Workspace {
                id: Uuid::new_v4(),
                name: "Personal workspace".to_owned(),
                created_at: Utc::now(),
            };
            let entity = StoredEntity::Workspace(candidate.clone());
            let stored = EntityDocument {
                kind: "workspace".to_owned(),
                id: candidate.id.to_string(),
                workspace_id: None,
                created_at: candidate.created_at.to_rfc3339(),
                payload: entity,
            };
            self.entities
                .replace_one(
                    doc! { "kind": "workspace", "id": &stored.id },
                    stored,
                    mongodb::options::ReplaceOptions::builder()
                        .upsert(true)
                        .build(),
                )
                .await?;

            let linked = users.find_one_and_update(
                doc! { "id": user_id.to_string(), "personal_workspace_id": mongodb::bson::Bson::Null },
                doc! { "$set": { "personal_workspace_id": candidate.id.to_string() } },
                FindOneAndUpdateOptions::builder()
                    .return_document(ReturnDocument::After)
                    .build(),
            ).await?;
            match linked.and_then(|record| record.personal_workspace_id) {
                Some(id) if id == candidate.id.to_string() => {
                    let mut event = AuditEvent::attributed(
                        format!("human:{user_id}"),
                        Some(candidate.id),
                        "workspace.personal_created",
                        "workspace",
                        candidate.id.to_string(),
                        serde_json::json!({"provisioned_by":"google_oauth"}),
                    );
                    event.sequence = self.next_audit_sequence(candidate.id).await?;
                    self.audit_events
                        .insert_one(
                            AuditDocument {
                                event_id: event.event_id,
                                workspace_id: event.workspace_id.map(|id| id.to_string()),
                                occurred_at: event.occurred_at.to_rfc3339(),
                                event,
                            },
                            None,
                        )
                        .await?;
                    candidate
                }
                Some(id) => self.load_workspace(&id).await?,
                None => {
                    let canonical = users
                        .find_one(doc! { "id": user_id.to_string() }, None)
                        .await?
                        .and_then(|record| record.personal_workspace_id)
                        .ok_or_else(|| {
                            MongoEntityError::InvalidDocument("personal workspace pointer missing")
                        })?;
                    self.load_workspace(&canonical).await?
                }
            }
        };

        let memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        memberships
            .update_one(
                doc! { "workspace_id": workspace.id.to_string(), "user_id": user_id.to_string() },
                doc! { "$setOnInsert": {
                    "workspace_id": workspace.id.to_string(),
                    "user_id": user_id.to_string(),
                    "role": "owner",
                    "created_at": Utc::now().to_rfc3339(),
                }},
                mongodb::options::UpdateOptions::builder()
                    .upsert(true)
                    .build(),
            )
            .await?;
        Ok(crate::storage::UserWorkspace { user_id, workspace })
    }

    pub async fn ensure_firebase_user(
        &self,
        project_id: &str,
        uid: &str,
        email: Option<&str>,
        display_name: Option<&str>,
        avatar_url: Option<&str>,
    ) -> Result<crate::storage::UserWorkspace, MongoEntityError> {
        let users = self.backend.collection::<UserDocument>("users");
        let subject = format!("{project_id}:{uid}");
        let candidate_id = Uuid::new_v4();
        let now = Utc::now().to_rfc3339();

        let mut profile_update = doc! {};
        if let Some(email) = email {
            profile_update.insert("email", email);
        }
        if let Some(display_name) = display_name {
            profile_update.insert("display_name", display_name);
        }
        if let Some(avatar_url) = avatar_url {
            profile_update.insert("avatar_url", avatar_url);
        }

        // MongoDB rejects an update document that targets the same path in
        // both $set and $setOnInsert. When Firebase supplies an email, keep it
        // exclusively in $set; only initialize the required field on inserts
        // where the identity provider did not return an email.
        let mut insert_fields = doc! {
            "id": candidate_id.to_string(),
            "provider": "firebase",
            "subject": &subject,
            "created_at": &now,
            "personal_workspace_id": mongodb::bson::Bson::Null,
        };
        if email.is_none() {
            insert_fields.insert("email", "");
        }

        let user = users
            .find_one_and_update(
                doc! { "provider": "firebase", "subject": &subject },
                doc! {
                    "$set": profile_update,
                    "$setOnInsert": insert_fields,
                },
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?
            .ok_or_else(|| {
                MongoEntityError::InvalidDocument("Firebase user upsert returned no document")
            })?;

        let user_id = Uuid::parse_str(&user.id)
            .map_err(|_| MongoEntityError::InvalidDocument("stored user id is invalid"))?;
        let workspace = if let Some(workspace_id) = user.personal_workspace_id.as_deref() {
            self.load_workspace(workspace_id).await?
        } else {
            let candidate = crate::model::Workspace {
                id: Uuid::new_v4(),
                name: "Personal workspace".to_owned(),
                created_at: Utc::now(),
            };
            let stored = EntityDocument {
                kind: "workspace".to_owned(),
                id: candidate.id.to_string(),
                workspace_id: None,
                created_at: candidate.created_at.to_rfc3339(),
                payload: StoredEntity::Workspace(candidate.clone()),
            };

            self.entities
                .replace_one(
                    doc! { "kind": "workspace", "id": &stored.id },
                    stored,
                    mongodb::options::ReplaceOptions::builder()
                        .upsert(true)
                        .build(),
                )
                .await?;

            let linked = users
                .find_one_and_update(
                    doc! {
                        "id": user_id.to_string(),
                        "personal_workspace_id": mongodb::bson::Bson::Null
                    },
                    doc! {
                        "$set": {
                            "personal_workspace_id": candidate.id.to_string()
                        }
                    },
                    FindOneAndUpdateOptions::builder()
                        .return_document(ReturnDocument::After)
                        .build(),
                )
                .await?;

            match linked.and_then(|record| record.personal_workspace_id) {
                Some(id) if id == candidate.id.to_string() => {
                    let mut event = AuditEvent::attributed(
                        format!("human:{user_id}"),
                        Some(candidate.id),
                        "workspace.personal_created",
                        "workspace",
                        candidate.id.to_string(),
                        serde_json::json!({"provisioned_by":"firebase_auth"}),
                    );
                    event.sequence = self.next_audit_sequence(candidate.id).await?;
                    self.audit_events
                        .insert_one(
                            AuditDocument {
                                event_id: event.event_id,
                                workspace_id: event.workspace_id.map(|id| id.to_string()),
                                occurred_at: event.occurred_at.to_rfc3339(),
                                event,
                            },
                            None,
                        )
                        .await?;
                    candidate
                }
                Some(id) => self.load_workspace(&id).await?,
                None => {
                    let canonical = users
                        .find_one(doc! { "id": user_id.to_string() }, None)
                        .await?
                        .and_then(|record| record.personal_workspace_id)
                        .ok_or_else(|| {
                            MongoEntityError::InvalidDocument("personal workspace pointer missing")
                        })?;
                    self.load_workspace(&canonical).await?
                }
            }
        };

        let memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        memberships
            .update_one(
                doc! {
                    "workspace_id": workspace.id.to_string(),
                    "user_id": user_id.to_string()
                },
                doc! {
                    "$setOnInsert": {
                        "workspace_id": workspace.id.to_string(),
                        "user_id": user_id.to_string(),
                        "role": "owner",
                        "created_at": Utc::now().to_rfc3339(),
                    }
                },
                mongodb::options::UpdateOptions::builder()
                    .upsert(true)
                    .build(),
            )
            .await?;

        Ok(crate::storage::UserWorkspace { user_id, workspace })
    }

    async fn load_workspace(&self, id: &str) -> Result<crate::model::Workspace, MongoEntityError> {
        let document = self
            .entities
            .find_one(doc! { "kind": "workspace", "id": id }, None)
            .await?
            .ok_or_else(|| {
                MongoEntityError::InvalidDocument("personal workspace document missing")
            })?;
        match document.payload {
            StoredEntity::Workspace(workspace) => Ok(workspace),
            _ => Err(MongoEntityError::InvalidDocument(
                "workspace document has invalid entity kind",
            )),
        }
    }

    pub async fn create_project_for_user(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
        name: String,
    ) -> Result<crate::model::Project, MongoEntityError> {
        let memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        if memberships
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": user_id.to_string(),
                    "role": "owner",
                },
                None,
            )
            .await?
            .is_none()
        {
            return Err(MongoEntityError::InvalidDocument(
                "workspace owner authorization required to create project",
            ));
        }
        let project = crate::model::Project {
            id: Uuid::new_v4(),
            workspace_id,
            name,
            created_by_user_id: user_id,
            created_at: Utc::now(),
        };
        let document = ProjectDocument {
            id: project.id.to_string(),
            workspace_id: workspace_id.to_string(),
            name: project.name.clone(),
            created_by_user_id: user_id.to_string(),
            created_at: project.created_at.to_rfc3339(),
        };
        let membership = ProjectMembershipDocument {
            project_id: project.id.to_string(),
            user_id: user_id.to_string(),
            role: "owner".to_owned(),
            created_at: project.created_at.to_rfc3339(),
            revoked_at: None,
        };
        let mut event = AuditEvent::attributed(
            format!("human:{user_id}"),
            Some(workspace_id),
            "project.created",
            "project",
            project.id.to_string(),
            serde_json::json!({"name": project.name}),
        );
        event.sequence = self.next_audit_sequence(workspace_id).await?;
        let audit = AuditDocument {
            event_id: event.event_id,
            workspace_id: Some(workspace_id.to_string()),
            occurred_at: event.occurred_at.to_rfc3339(),
            event,
        };
        let mut session = self.backend.client().start_session(None).await?;
        session.start_transaction(None).await?;
        self.backend
            .collection::<ProjectDocument>("projects")
            .insert_one_with_session(document, None, &mut session)
            .await?;
        self.backend
            .collection::<ProjectMembershipDocument>("project_memberships")
            .insert_one_with_session(membership, None, &mut session)
            .await?;
        self.audit_events
            .insert_one_with_session(audit, None, &mut session)
            .await?;
        session.commit_transaction().await?;
        Ok(project)
    }

    pub async fn list_user_projects(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<crate::model::Project>, MongoEntityError> {
        let active_workspace_membership = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": user_id.to_string(),
                },
                None,
            )
            .await?;
        if active_workspace_membership.is_none() {
            return Ok(Vec::new());
        }
        let memberships = self
            .backend
            .collection::<ProjectMembershipDocument>("project_memberships");
        let mut cursor = memberships
            .find(
                doc! {
                    "user_id": user_id.to_string(), "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
            )
            .await?;
        let mut ids = Vec::new();
        while let Some(membership) = cursor.try_next().await? {
            ids.push(membership.project_id);
        }
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let projects = self.backend.collection::<ProjectDocument>("projects");
        let mut cursor = projects
            .find(
                doc! {
                    "workspace_id": workspace_id.to_string(), "id": { "$in": ids },
                },
                None,
            )
            .await?;
        let mut result = Vec::new();
        while let Some(project) = cursor.try_next().await? {
            result.push(crate::model::Project {
                id: Uuid::parse_str(&project.id)
                    .map_err(|_| MongoEntityError::InvalidDocument("project id is invalid"))?,
                workspace_id: Uuid::parse_str(&project.workspace_id).map_err(|_| {
                    MongoEntityError::InvalidDocument("project workspace id is invalid")
                })?,
                name: project.name,
                created_by_user_id: Uuid::parse_str(&project.created_by_user_id).map_err(|_| {
                    MongoEntityError::InvalidDocument("project creator id is invalid")
                })?,
                created_at: chrono::DateTime::parse_from_rfc3339(&project.created_at)
                    .map_err(|_| MongoEntityError::InvalidDocument("project timestamp is invalid"))?
                    .with_timezone(&Utc),
            });
        }
        result.sort_by_key(|project| (project.created_at, project.id));
        Ok(result)
    }

    pub async fn is_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, MongoEntityError> {
        if self
            .backend
            .collection::<ProjectDocument>("projects")
            .find_one(
                doc! {
                    "id": project_id.to_string(), "workspace_id": workspace_id.to_string(),
                },
                None,
            )
            .await?
            .is_none()
        {
            return Ok(false);
        }
        if self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(), "user_id": user_id.to_string(),
                },
                None,
            )
            .await?
            .is_none()
        {
            return Ok(false);
        }
        Ok(self
            .backend
            .collection::<ProjectMembershipDocument>("project_memberships")
            .find_one(
                doc! {
                    "project_id": project_id.to_string(), "user_id": user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
            )
            .await?
            .is_some())
    }

    pub async fn issue_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<IssuedAgentCredential, StorageError> {
        let mut session = self
            .backend
            .client()
            .start_session(None)
            .await
            .map_err(MongoEntityError::from)?;
        session
            .start_transaction(None)
            .await
            .map_err(MongoEntityError::from)?;
        let membership = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .find_one_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": owner_user_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        if membership.is_none() {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let entity = self
            .entities
            .find_one_with_session(
                doc! {
                    "kind": "agent",
                    "id": agent_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let Some(entity) = entity else {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectNotFound);
        };
        if !matches!(entity.payload, StoredEntity::Agent(ref agent)
            if agent.id == agent_id && agent.workspace_id == workspace_id
                && agent.created_by_user_id == Some(owner_user_id))
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        let credential_id = Uuid::new_v4();
        let secret = Uuid::new_v4().simple().to_string();
        let token = format!("axn_{credential_id}.{secret}");
        let now = Utc::now();
        let expires_at = now + chrono::Duration::days(90);
        self.backend
            .collection::<AgentCredentialDocument>("agent_credentials")
            .insert_one_with_session(
                AgentCredentialDocument {
                    credential_id: credential_id.to_string(),
                    workspace_id: workspace_id.to_string(),
                    agent_id: agent_id.to_string(),
                    owner_user_id: owner_user_id.to_string(),
                    secret_hash: super::agent_credential_hash(&secret),
                    created_at: now.to_rfc3339(),
                    expires_at: expires_at.to_rfc3339(),
                    revoked_at: None,
                    last_used_at: None,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let mut event = AuditEvent::attributed(
            format!("human:{owner_user_id}"),
            Some(workspace_id),
            "agent.credential_issued",
            "agent",
            agent_id.to_string(),
            serde_json::json!({"credential_id": credential_id, "expires_at": expires_at}),
        );
        event.sequence = self.next_audit_sequence(workspace_id).await?;
        self.audit_events
            .insert_one_with_session(
                AuditDocument {
                    event_id: event.event_id,
                    workspace_id: Some(workspace_id.to_string()),
                    occurred_at: event.occurred_at.to_rfc3339(),
                    event,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        session
            .commit_transaction()
            .await
            .map_err(MongoEntityError::from)?;
        Ok(IssuedAgentCredential {
            credential_id,
            token,
            created_at: now,
            expires_at,
        })
    }

    pub async fn rotate_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<Option<IssuedAgentCredential>, StorageError> {
        let mut session = self
            .backend
            .client()
            .start_session(None)
            .await
            .map_err(MongoEntityError::from)?;
        session
            .start_transaction(None)
            .await
            .map_err(MongoEntityError::from)?;
        if self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .find_one_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": owner_user_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .is_none()
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Ok(None);
        }
        let entity = self
            .entities
            .find_one_with_session(
                doc! {
                    "kind": "agent",
                    "id": agent_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let Some(entity) = entity else {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Ok(None);
        };
        if !matches!(entity.payload, StoredEntity::Agent(ref agent)
            if agent.created_by_user_id == Some(owner_user_id))
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        let now = Utc::now();
        let credentials = self
            .backend
            .collection::<AgentCredentialDocument>("agent_credentials");
        let revoked = credentials
            .update_one_with_session(
                doc! {
                    "credential_id": credential_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "agent_id": agent_id.to_string(),
                    "owner_user_id": owner_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                doc! { "$set": { "revoked_at": now.to_rfc3339() } },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        if revoked.modified_count != 1 {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Ok(None);
        }

        let new_id = Uuid::new_v4();
        let secret = Uuid::new_v4().simple().to_string();
        let token = format!("axn_{new_id}.{secret}");
        let expires_at = now + chrono::Duration::days(90);
        credentials
            .insert_one_with_session(
                AgentCredentialDocument {
                    credential_id: new_id.to_string(),
                    workspace_id: workspace_id.to_string(),
                    agent_id: agent_id.to_string(),
                    owner_user_id: owner_user_id.to_string(),
                    secret_hash: super::agent_credential_hash(&secret),
                    created_at: now.to_rfc3339(),
                    expires_at: expires_at.to_rfc3339(),
                    revoked_at: None,
                    last_used_at: None,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let mut event = AuditEvent::attributed(
            format!("human:{owner_user_id}"),
            Some(workspace_id),
            "agent.credential_rotated",
            "agent",
            agent_id.to_string(),
            serde_json::json!({"credential_id": credential_id, "new_credential_id": new_id}),
        );
        event.sequence = self.next_audit_sequence(workspace_id).await?;
        self.audit_events
            .insert_one_with_session(
                AuditDocument {
                    event_id: event.event_id,
                    workspace_id: Some(workspace_id.to_string()),
                    occurred_at: event.occurred_at.to_rfc3339(),
                    event,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        session
            .commit_transaction()
            .await
            .map_err(MongoEntityError::from)?;
        Ok(Some(IssuedAgentCredential {
            credential_id: new_id,
            token,
            created_at: now,
            expires_at,
        }))
    }

    pub async fn revoke_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let mut session = self
            .backend
            .client()
            .start_session(None)
            .await
            .map_err(MongoEntityError::from)?;
        session
            .start_transaction(None)
            .await
            .map_err(MongoEntityError::from)?;
        let member = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .find_one_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": owner_user_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let entity = self
            .entities
            .find_one_with_session(
                doc! {
                    "kind": "agent",
                    "id": agent_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let is_owner = entity.is_some_and(|document| {
            matches!(document.payload, StoredEntity::Agent(ref agent)
            if agent.created_by_user_id == Some(owner_user_id))
        });
        if member.is_none() || !is_owner {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Ok(false);
        }
        let now = Utc::now();
        let result = self
            .backend
            .collection::<AgentCredentialDocument>("agent_credentials")
            .update_one_with_session(
                doc! {
                    "credential_id": credential_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "agent_id": agent_id.to_string(),
                    "owner_user_id": owner_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                doc! { "$set": { "revoked_at": now.to_rfc3339() } },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        if result.modified_count == 1 {
            let mut event = AuditEvent::attributed(
                format!("human:{owner_user_id}"),
                Some(workspace_id),
                "agent.credential_revoked",
                "agent",
                agent_id.to_string(),
                serde_json::json!({"credential_id": credential_id}),
            );
            event.sequence = self.next_audit_sequence(workspace_id).await?;
            self.audit_events
                .insert_one_with_session(
                    AuditDocument {
                        event_id: event.event_id,
                        workspace_id: Some(workspace_id.to_string()),
                        occurred_at: event.occurred_at.to_rfc3339(),
                        event,
                    },
                    None,
                    &mut session,
                )
                .await
                .map_err(MongoEntityError::from)?;
        }
        session
            .commit_transaction()
            .await
            .map_err(MongoEntityError::from)?;
        Ok(result.modified_count == 1)
    }

    pub async fn authenticate_agent_credential(
        &self,
        token: &str,
    ) -> Result<Option<AgentCredentialIdentity>, StorageError> {
        let Some((credential_id, secret)) = super::parse_agent_credential_token(token) else {
            return Ok(None);
        };
        let now = Utc::now();
        let credentials = self
            .backend
            .collection::<AgentCredentialDocument>("agent_credentials");
        let credential = credentials
            .find_one(
                doc! {
                    "credential_id": credential_id.to_string(),
                    "secret_hash": super::agent_credential_hash(&secret),
                    "revoked_at": mongodb::bson::Bson::Null,
                    "expires_at": { "$gt": now.to_rfc3339() },
                },
                None,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let Some(credential) = credential else {
            return Ok(None);
        };
        let owner_id = Uuid::parse_str(&credential.owner_user_id)
            .map_err(|_| StorageError::InvalidStoredIdentifier)?;
        let workspace_id = Uuid::parse_str(&credential.workspace_id)
            .map_err(|_| StorageError::InvalidStoredIdentifier)?;
        let agent_id = Uuid::parse_str(&credential.agent_id)
            .map_err(|_| StorageError::InvalidStoredIdentifier)?;
        if self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": owner_id.to_string(),
                },
                None,
            )
            .await
            .map_err(MongoEntityError::from)?
            .is_none()
        {
            return Ok(None);
        }
        let entity = self
            .entities
            .find_one(
                doc! {
                    "kind": "agent",
                    "id": agent_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                },
                None,
            )
            .await
            .map_err(MongoEntityError::from)?;
        if !entity.is_some_and(|document| {
            matches!(document.payload, StoredEntity::Agent(ref agent)
            if agent.created_by_user_id == Some(owner_id))
        }) {
            return Ok(None);
        }
        let user = self
            .backend
            .collection::<UserDocument>("users")
            .find_one(
                doc! {
                    "id": owner_id.to_string(),
                },
                None,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let Some(user) = user else {
            return Ok(None);
        };
        let personal_workspace_id = user
            .personal_workspace_id
            .as_deref()
            .ok_or(StorageError::InvalidStoredIdentifier)
            .and_then(|value| {
                Uuid::parse_str(value).map_err(|_| StorageError::InvalidStoredIdentifier)
            })?;
        credentials
            .update_one(
                doc! { "credential_id": credential_id.to_string() },
                doc! { "$set": { "last_used_at": now.to_rfc3339() } },
                None,
            )
            .await
            .map_err(MongoEntityError::from)?;
        Ok(Some(AgentCredentialIdentity {
            credential_id,
            agent_id,
            workspace_id,
            owner_user_id: owner_id,
            identity_subject: user.subject,
            email: Some(user.email),
            personal_workspace_id,
        }))
    }

    pub async fn set_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
        role: crate::model::ProjectRole,
    ) -> Result<crate::model::ProjectMembership, StorageError> {
        let mut session = self
            .backend
            .client()
            .start_session(None)
            .await
            .map_err(MongoEntityError::from)?;
        session
            .start_transaction(None)
            .await
            .map_err(MongoEntityError::from)?;

        let projects = self.backend.collection::<ProjectDocument>("projects");
        if projects
            .find_one_with_session(
                doc! {
                    "id": project_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .is_none()
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectNotFound);
        }

        let workspace_memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        if workspace_memberships
            .find_one_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": actor_user_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .is_none()
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        let memberships = self
            .backend
            .collection::<ProjectMembershipDocument>("project_memberships");
        let actor_membership = memberships
            .find_one_with_session(
                doc! {
                    "project_id": project_id.to_string(),
                    "user_id": actor_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        let Some(actor_membership) = actor_membership else {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        };
        if actor_membership.role != "owner" && actor_membership.role != "admin" {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        if role != crate::model::ProjectRole::Member
            && role != crate::model::ProjectRole::Viewer
            && actor_membership.role != "owner"
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        let target_membership = memberships
            .find_one_with_session(
                doc! {
                    "project_id": project_id.to_string(),
                    "user_id": target_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        if target_membership
            .as_ref()
            .is_some_and(|item| item.role == "owner")
            && role != crate::model::ProjectRole::Owner
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        if actor_membership.role == "admin"
            && target_membership
                .as_ref()
                .is_some_and(|item| item.role == "admin" || item.role == "owner")
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        if workspace_memberships
            .find_one_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": target_user_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .is_none()
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectWorkspaceMembershipRequired);
        }

        let now = Utc::now();
        let saved = memberships
            .find_one_and_update_with_session(
                doc! {
                    "project_id": project_id.to_string(),
                    "user_id": target_user_id.to_string(),
                },
                doc! {
                    "$set": {
                        "role": role.as_str(),
                        "revoked_at": mongodb::bson::Bson::Null,
                    },
                    "$setOnInsert": {
                        "project_id": project_id.to_string(),
                        "user_id": target_user_id.to_string(),
                        "created_at": now.to_rfc3339(),
                    },
                },
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .ok_or(MongoEntityError::InvalidDocument(
                "project membership upsert returned no document",
            ))?;
        let created_at = chrono::DateTime::parse_from_rfc3339(&saved.created_at)
            .map_err(|_| {
                MongoEntityError::InvalidDocument("project membership timestamp is invalid")
            })?
            .with_timezone(&Utc);

        let mut event = AuditEvent::attributed(
            format!("human:{actor_user_id}"),
            Some(workspace_id),
            "project.member_set",
            "project",
            project_id.to_string(),
            serde_json::json!({"user_id": target_user_id, "role": role.as_str()}),
        );
        event.sequence = self.next_audit_sequence(workspace_id).await?;
        self.audit_events
            .insert_one_with_session(
                AuditDocument {
                    event_id: event.event_id,
                    workspace_id: Some(workspace_id.to_string()),
                    occurred_at: event.occurred_at.to_rfc3339(),
                    event,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        session
            .commit_transaction()
            .await
            .map_err(MongoEntityError::from)?;

        Ok(crate::model::ProjectMembership {
            project_id,
            user_id: target_user_id,
            role,
            created_at,
        })
    }

    pub async fn revoke_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let mut session = self
            .backend
            .client()
            .start_session(None)
            .await
            .map_err(MongoEntityError::from)?;
        session
            .start_transaction(None)
            .await
            .map_err(MongoEntityError::from)?;

        if self
            .backend
            .collection::<ProjectDocument>("projects")
            .find_one_with_session(
                doc! {
                    "id": project_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .is_none()
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectNotFound);
        }
        if self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .find_one_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": actor_user_id.to_string(),
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .is_none()
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        let memberships = self
            .backend
            .collection::<ProjectMembershipDocument>("project_memberships");
        let actor_role = memberships
            .find_one_with_session(
                doc! {
                    "project_id": project_id.to_string(),
                    "user_id": actor_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .map(|item| item.role);
        if !matches!(actor_role.as_deref(), Some("owner" | "admin")) {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let target_role = memberships
            .find_one_with_session(
                doc! {
                    "project_id": project_id.to_string(),
                    "user_id": target_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?
            .map(|item| item.role);
        if target_role.as_deref() == Some("owner")
            || (actor_role.as_deref() == Some("admin") && target_role.as_deref() == Some("admin"))
        {
            session
                .abort_transaction()
                .await
                .map_err(MongoEntityError::from)?;
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        let now = Utc::now();
        let changed = memberships
            .update_one_with_session(
                doc! {
                    "project_id": project_id.to_string(),
                    "user_id": target_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                    "role": { "$ne": "owner" },
                },
                doc! { "$set": { "revoked_at": now.to_rfc3339() } },
                None,
                &mut session,
            )
            .await
            .map_err(MongoEntityError::from)?;
        if changed.modified_count == 1 {
            let mut event = AuditEvent::attributed(
                format!("human:{actor_user_id}"),
                Some(workspace_id),
                "project.member_revoked",
                "project",
                project_id.to_string(),
                serde_json::json!({"user_id": target_user_id}),
            );
            event.sequence = self.next_audit_sequence(workspace_id).await?;
            self.audit_events
                .insert_one_with_session(
                    AuditDocument {
                        event_id: event.event_id,
                        workspace_id: Some(workspace_id.to_string()),
                        occurred_at: event.occurred_at.to_rfc3339(),
                        event,
                    },
                    None,
                    &mut session,
                )
                .await
                .map_err(MongoEntityError::from)?;
        }
        session
            .commit_transaction()
            .await
            .map_err(MongoEntityError::from)?;
        Ok(changed.modified_count == 1)
    }

    pub async fn add_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<crate::model::WorkspaceMembership, MongoEntityError> {
        let memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        let owner = memberships
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": actor_user_id.to_string(),
                    "role": "owner",
                },
                None,
            )
            .await?;
        if owner.is_none() {
            return Err(MongoEntityError::InvalidDocument(
                "workspace owner authorization required",
            ));
        }
        let users = self.backend.collection::<UserDocument>("users");
        if users
            .find_one(doc! { "id": target_user_id.to_string() }, None)
            .await?
            .is_none()
        {
            return Err(MongoEntityError::InvalidDocument(
                "workspace member user does not exist",
            ));
        }
        let now = Utc::now();
        let membership = memberships
            .find_one_and_update(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": target_user_id.to_string(),
                },
                doc! { "$setOnInsert": {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": target_user_id.to_string(),
                    "role": "member",
                    "created_at": now.to_rfc3339(),
                }},
                FindOneAndUpdateOptions::builder()
                    .upsert(true)
                    .return_document(ReturnDocument::After)
                    .build(),
            )
            .await?
            .ok_or(MongoEntityError::InvalidDocument(
                "workspace membership upsert returned no document",
            ))?;
        let role = membership.role.clone();
        let created_at = chrono::DateTime::parse_from_rfc3339(&membership.created_at)
            .map_err(|_| {
                MongoEntityError::InvalidDocument("workspace membership timestamp is invalid")
            })?
            .with_timezone(&Utc);
        if membership.created_at == now.to_rfc3339() && role == "member" {
            let mut event = AuditEvent::attributed(
                format!("human:{actor_user_id}"),
                Some(workspace_id),
                "workspace.member_added",
                "workspace",
                workspace_id.to_string(),
                serde_json::json!({"user_id": target_user_id, "role": role}),
            );
            event.sequence = self.next_audit_sequence(workspace_id).await?;
            self.audit_events
                .insert_one(
                    AuditDocument {
                        event_id: event.event_id,
                        workspace_id: Some(workspace_id.to_string()),
                        occurred_at: event.occurred_at.to_rfc3339(),
                        event,
                    },
                    None,
                )
                .await?;
        }
        Ok(crate::model::WorkspaceMembership {
            workspace_id,
            user_id: target_user_id,
            role,
            created_at,
        })
    }

    pub async fn revoke_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, MongoEntityError> {
        let memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        if memberships
            .find_one(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": actor_user_id.to_string(),
                    "role": "owner",
                },
                None,
            )
            .await?
            .is_none()
        {
            return Err(MongoEntityError::InvalidDocument(
                "workspace owner authorization required",
            ));
        }

        let now = Utc::now();
        let mut event = AuditEvent::attributed(
            format!("human:{actor_user_id}"),
            Some(workspace_id),
            "workspace.member_revoked",
            "workspace",
            workspace_id.to_string(),
            serde_json::json!({"user_id": target_user_id}),
        );
        event.sequence = self.next_audit_sequence(workspace_id).await?;
        let audit = AuditDocument {
            event_id: event.event_id,
            workspace_id: Some(workspace_id.to_string()),
            occurred_at: event.occurred_at.to_rfc3339(),
            event,
        };

        let mut session = self.backend.client().start_session(None).await?;
        session.start_transaction(None).await?;
        let removed = memberships
            .delete_one_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "user_id": target_user_id.to_string(),
                    "role": "member",
                },
                None,
                &mut session,
            )
            .await?;
        if removed.deleted_count == 0 {
            session.abort_transaction().await?;
            return Ok(false);
        }
        self.backend
            .collection::<mongodb::bson::Document>("agent_credentials")
            .update_many_with_session(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "owner_user_id": target_user_id.to_string(),
                    "revoked_at": mongodb::bson::Bson::Null,
                },
                doc! { "$set": { "revoked_at": now.to_rfc3339() } },
                None,
                &mut session,
            )
            .await?;
        let projects = self
            .backend
            .collection::<mongodb::bson::Document>("projects");
        let mut project_cursor = projects
            .find_with_session(
                doc! { "workspace_id": workspace_id.to_string() },
                None,
                &mut session,
            )
            .await?;
        let mut project_ids = Vec::new();
        while project_cursor.advance(&mut session).await? {
            if let Ok(id) = project_cursor.current().get_str("id") {
                project_ids.push(id.to_owned());
            }
        }
        if !project_ids.is_empty() {
            self.backend
                .collection::<mongodb::bson::Document>("project_memberships")
                .update_many_with_session(
                    doc! {
                        "project_id": { "$in": project_ids },
                        "user_id": target_user_id.to_string(),
                        "revoked_at": mongodb::bson::Bson::Null,
                        "role": { "$ne": "owner" },
                    },
                    doc! { "$set": { "revoked_at": now.to_rfc3339() } },
                    None,
                    &mut session,
                )
                .await?;
        }
        self.audit_events
            .insert_one_with_session(audit, None, &mut session)
            .await?;
        session.commit_transaction().await?;
        Ok(true)
    }

    pub async fn create_workspace_for_user(
        &self,
        user_id: Uuid,
        name: String,
        actor: String,
    ) -> Result<crate::model::Workspace, MongoEntityError> {
        let users = self.backend.collection::<UserDocument>("users");
        if users
            .find_one(doc! { "id": user_id.to_string() }, None)
            .await?
            .is_none()
        {
            return Err(MongoEntityError::InvalidDocument(
                "workspace owner does not exist",
            ));
        }

        let workspace = crate::model::Workspace {
            id: Uuid::new_v4(),
            name,
            created_at: Utc::now(),
        };
        let stored = EntityDocument {
            kind: "workspace".to_owned(),
            id: workspace.id.to_string(),
            workspace_id: None,
            created_at: workspace.created_at.to_rfc3339(),
            payload: StoredEntity::Workspace(workspace.clone()),
        };
        let membership = WorkspaceMembershipDocument {
            workspace_id: workspace.id.to_string(),
            user_id: user_id.to_string(),
            role: "owner".to_owned(),
            created_at: workspace.created_at.to_rfc3339(),
        };
        let mut event = AuditEvent::attributed(
            actor,
            Some(workspace.id),
            "workspace.created",
            "workspace",
            workspace.id.to_string(),
            serde_json::json!({"name": workspace.name}),
        );
        event.sequence = self.next_audit_sequence(workspace.id).await?;
        let audit = AuditDocument {
            event_id: event.event_id,
            workspace_id: Some(workspace.id.to_string()),
            occurred_at: event.occurred_at.to_rfc3339(),
            event,
        };

        let mut session = self.backend.client().start_session(None).await?;
        session.start_transaction(None).await?;
        self.entities
            .replace_one_with_session(
                doc! { "kind": "workspace", "id": &stored.id },
                stored,
                mongodb::options::ReplaceOptions::builder()
                    .upsert(true)
                    .build(),
                &mut session,
            )
            .await?;
        self.backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships")
            .insert_one_with_session(membership, None, &mut session)
            .await?;
        self.audit_events
            .insert_one_with_session(audit, None, &mut session)
            .await?;
        session.commit_transaction().await?;
        Ok(workspace)
    }

    pub async fn is_workspace_member(
        &self,
        user_id: Uuid,
        workspace_id: Uuid,
    ) -> Result<bool, MongoEntityError> {
        let memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        Ok(memberships
            .find_one(
                doc! {
                    "user_id": user_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                },
                None,
            )
            .await?
            .is_some())
    }

    pub async fn list_user_workspaces(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<crate::model::Workspace>, MongoEntityError> {
        let memberships = self
            .backend
            .collection::<WorkspaceMembershipDocument>("workspace_memberships");
        let mut cursor = memberships
            .find(doc! { "user_id": user_id.to_string() }, None)
            .await?;
        let mut workspaces = Vec::new();
        while let Some(membership) = cursor.try_next().await? {
            workspaces.push(self.load_workspace(&membership.workspace_id).await?);
        }
        workspaces.sort_by_key(|workspace| (workspace.created_at, workspace.id));
        Ok(workspaces)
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

    /// Remove a push token only when it belongs to the authenticated user.
    pub async fn unregister_push_device(
        &self,
        user_id: Uuid,
        token: &str,
    ) -> Result<(), MongoEntityError> {
        if token.trim().is_empty() || token.len() > 1024 {
            return Err(MongoEntityError::InvalidDocument("push token is invalid"));
        }
        let devices = self
            .backend
            .collection::<mongodb::bson::Document>("push_devices");
        devices
            .delete_one(doc! { "_id": token, "user_id": user_id.to_string() }, None)
            .await?;
        Ok(())
    }

    pub fn entity_document(
        entity: &StoredEntity,
    ) -> Result<mongodb::bson::Document, MongoEntityError> {
        Ok(to_document(entity)?)
    }
    /// Persist an in-app notification. Self-notifications are ignored.
    pub async fn create_notification(
        &self,
        recipient_id: Uuid,
        workspace_id: Option<Uuid>,
        event_type: &str,
        entity_type: &str,
        entity_id: Uuid,
        title: &str,
        body: &str,
        actor_id: Uuid,
    ) -> Result<bool, MongoEntityError> {
        if recipient_id.is_nil() || recipient_id == actor_id {
            return Ok(false);
        }
        let notifications = self
            .backend
            .collection::<NotificationDocument>("notifications");
        notifications
            .insert_one(
                NotificationDocument {
                    id: Uuid::new_v4().to_string(),
                    recipient_id: recipient_id.to_string(),
                    workspace_id: workspace_id.map(|id| id.to_string()),
                    event_type: event_type.to_owned(),
                    entity_type: entity_type.to_owned(),
                    entity_id: entity_id.to_string(),
                    title: title.chars().take(160).collect(),
                    body: body.chars().take(220).collect(),
                    created_at: Utc::now().to_rfc3339(),
                    read_at: None,
                },
                None,
            )
            .await?;
        Ok(true)
    }

    pub async fn list_notifications(
        &self,
        user_id: Uuid,
        requested_limit: i64,
        requested_offset: i64,
    ) -> Result<MongoNotificationPage, MongoEntityError> {
        let notifications = self
            .backend
            .collection::<NotificationDocument>("notifications");
        let filter = doc! { "recipient_id": user_id.to_string() };
        let unread_count = notifications
            .count_documents(
                doc! { "recipient_id": user_id.to_string(), "read_at": mongodb::bson::Bson::Null },
                None,
            )
            .await? as i64;
        let options = FindOptions::builder()
            .sort(doc! { "created_at": -1, "id": -1 })
            .limit(Some(requested_limit.clamp(1, 50)))
            .skip(Some(requested_offset.max(0) as u64))
            .build();
        let mut cursor = notifications.find(filter, options).await?;
        let mut items = Vec::new();
        while let Some(record) = cursor.try_next().await? {
            let created_at = chrono::DateTime::parse_from_rfc3339(&record.created_at)
                .map(|value| value.with_timezone(&Utc))
                .map_err(|_| {
                    MongoEntityError::InvalidDocument("notification created_at is invalid")
                })?;
            let read_at = record
                .read_at
                .as_deref()
                .map(|value| {
                    chrono::DateTime::parse_from_rfc3339(value)
                        .map(|time| time.with_timezone(&Utc))
                        .map_err(|_| {
                            MongoEntityError::InvalidDocument("notification read_at is invalid")
                        })
                })
                .transpose()?;
            items.push(MongoNotification {
                id: Uuid::parse_str(&record.id)
                    .map_err(|_| MongoEntityError::InvalidDocument("notification id is invalid"))?,
                workspace_id: record
                    .workspace_id
                    .as_deref()
                    .and_then(|value| Uuid::parse_str(value).ok()),
                event_type: record.event_type,
                entity_type: record.entity_type,
                entity_id: Uuid::parse_str(&record.entity_id).map_err(|_| {
                    MongoEntityError::InvalidDocument("notification entity_id is invalid")
                })?,
                title: record.title,
                body: record.body,
                created_at,
                read_at,
            });
        }
        Ok(MongoNotificationPage {
            items,
            unread_count,
        })
    }

    pub async fn mark_notification_read(
        &self,
        notification_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, MongoEntityError> {
        let notifications = self
            .backend
            .collection::<NotificationDocument>("notifications");
        let result = notifications.update_one(
            doc! { "id": notification_id.to_string(), "recipient_id": user_id.to_string(), "read_at": mongodb::bson::Bson::Null },
            doc! { "$set": { "read_at": Utc::now().to_rfc3339() } },
            None,
        ).await?;
        Ok(result.modified_count == 1)
    }

    pub async fn mark_all_notifications_read(
        &self,
        user_id: Uuid,
    ) -> Result<u64, MongoEntityError> {
        let notifications = self
            .backend
            .collection::<NotificationDocument>("notifications");
        let result = notifications
            .update_many(
                doc! { "recipient_id": user_id.to_string(), "read_at": mongodb::bson::Bson::Null },
                doc! { "$set": { "read_at": Utc::now().to_rfc3339() } },
                None,
            )
            .await?;
        Ok(result.modified_count)
    }

    /// List registered device tokens for one user. Tokens remain scoped to the
    /// authenticated Axon user and are never exposed to clients.
    pub async fn list_push_devices(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<(String, String)>, MongoEntityError> {
        let devices = self
            .backend
            .collection::<mongodb::bson::Document>("push_devices");
        let mut cursor = devices
            .find(doc! { "user_id": user_id.to_string() }, None)
            .await?;
        let mut result = Vec::new();
        while let Some(device) = cursor.try_next().await? {
            let token = device.get_str("token").unwrap_or_default().to_owned();
            let platform = device.get_str("platform").unwrap_or_default().to_owned();
            if !token.is_empty() && matches!(platform.as_str(), "android" | "web" | "ios") {
                result.push((token, platform));
            }
        }
        Ok(result)
    }

    /// Register or refresh one FCM/APNs device token for an authenticated user.
    /// The token is keyed by its own value so re-registration updates ownership
    /// instead of creating duplicate device records.
    pub async fn register_push_device(
        &self,
        user_id: Uuid,
        token: &str,
        platform: &str,
    ) -> Result<(), MongoEntityError> {
        if token.trim().is_empty() || token.len() > 1024 {
            return Err(MongoEntityError::InvalidDocument("push token is invalid"));
        }
        if !matches!(platform, "android" | "ios" | "web") {
            return Err(MongoEntityError::InvalidDocument(
                "push platform is invalid",
            ));
        }

        let devices = self
            .backend
            .collection::<mongodb::bson::Document>("push_devices");
        let now = Utc::now().to_rfc3339();
        devices
            .update_one(
                doc! { "_id": token },
                doc! {
                    "$set": {
                        "user_id": user_id.to_string(),
                        "token": token,
                        "platform": platform,
                        "updated_at": &now,
                    },
                    "$setOnInsert": { "created_at": &now }
                },
                mongodb::options::UpdateOptions::builder()
                    .upsert(true)
                    .build(),
            )
            .await?;
        Ok(())
    }
}
