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

#[cfg(test)]
#[path = "../../tests/support/live_mongo.rs"]
mod live_mongo_test_support;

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
    #[error("Qoin memory scoring rejected its input: {0:?}")]
    Qoin(crate::qoin_algorithm::AlgorithmError),
    #[error("memory record was not found in this workspace")]
    NotFound,
}

impl From<crate::qoin_algorithm::AlgorithmError> for MemoryStoreError {
    fn from(error: crate::qoin_algorithm::AlgorithmError) -> Self {
        Self::Qoin(error)
    }
}

/// Relationship kinds stored in the workspace-scoped memory graph.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLinkKind {
    Similar,
    DerivedFrom,
    ContractOf,
    DeliverableOf,
    RepairOf,
}

impl MemoryLinkKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Similar => "similar",
            Self::DerivedFrom => "derived_from",
            Self::ContractOf => "contract_of",
            Self::DeliverableOf => "deliverable_of",
            Self::RepairOf => "repair_of",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryLink {
    pub workspace_id: Uuid,
    pub owner_id: Option<Uuid>,
    pub from_id: Uuid,
    pub to_id: Uuid,
    pub kind: MemoryLinkKind,
    pub score: f64,
    pub model_version: String,
    pub created_at: chrono::DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryLinkTrace {
    pub from_id: Uuid,
    pub to_id: Uuid,
    pub kind: MemoryLinkKind,
    pub score: f64,
    pub model_version: String,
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

/// Traverse the existing centroid edges from a source chat. Edge scope is
/// checked again in memory, and stronger centroid relationships are visited
/// first so the bound does not depend on MongoDB cursor order.
fn centroid_connected_chat_ids(
    source_chat_id: Uuid,
    edges: &[MongoChatEdgeScopeDocument],
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
    max_chats: usize,
) -> std::collections::BTreeSet<Uuid> {
    let mut connected = std::collections::BTreeSet::new();
    if max_chats == 0 {
        return connected;
    }
    connected.insert(source_chat_id);
    let mut adjacency: std::collections::HashMap<Uuid, Vec<(Uuid, f64)>> =
        std::collections::HashMap::new();
    for edge in edges {
        if edge.workspace_id != workspace_id.to_string()
            || edge.owner_id != owner_id.to_string()
            || edge.model_version != model_version
            || !edge.similarity.is_finite()
            || !(0.0..=1.0).contains(&edge.similarity)
        {
            continue;
        }
        let (Ok(source), Ok(target)) = (
            Uuid::parse_str(&edge.source_chat_id),
            Uuid::parse_str(&edge.target_chat_id),
        ) else {
            continue;
        };
        adjacency
            .entry(source)
            .or_default()
            .push((target, edge.similarity));
        adjacency
            .entry(target)
            .or_default()
            .push((source, edge.similarity));
    }
    for neighbors in adjacency.values_mut() {
        neighbors.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
    }
    let mut frontier = std::collections::VecDeque::from([source_chat_id]);
    while let Some(chat_id) = frontier.pop_front() {
        if connected.len() >= max_chats {
            break;
        }
        if let Some(neighbors) = adjacency.get(&chat_id) {
            for (neighbor, _) in neighbors {
                if connected.insert(*neighbor) {
                    frontier.push_back(*neighbor);
                }
                if connected.len() >= max_chats {
                    break;
                }
            }
        }
    }
    connected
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

fn rank_similar_chat_vectors(
    source: &crate::memory_architecture::QoinVector,
    candidates: Vec<MongoChatMessageVectorDocument>,
    minimum_alignment: f64,
    maximum_angle_radians: f64,
    minimum_magnitude: f64,
    top_k: usize,
    excluded_message_id: Uuid,
    excluded_chat_id: &str,
) -> Vec<(f64, MongoChatMessageVectorDocument)> {
    let mut ranked = candidates
        .into_iter()
        .filter_map(|candidate| {
            if candidate.message_id == excluded_message_id.to_string()
                || candidate.chat_id == excluded_chat_id
                || candidate.model_version != source.model_version
                || candidate.values.len() != source.values.len()
            {
                return None;
            }
            let source_magnitude = source
                .values
                .iter()
                .map(|value| f64::from(*value).powi(2))
                .sum::<f64>()
                .sqrt();
            let candidate_magnitude = candidate
                .values
                .iter()
                .map(|value| f64::from(*value).powi(2))
                .sum::<f64>()
                .sqrt();
            let score = cosine_similarity(&source.values, &candidate.values);
            let angle = score.clamp(-1.0, 1.0).acos();
            (source_magnitude >= minimum_magnitude
                && candidate_magnitude >= minimum_magnitude
                && score >= minimum_alignment
                && angle <= maximum_angle_radians)
                .then_some((score, candidate))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.message_id.cmp(&right.1.message_id))
    });
    ranked.truncate(top_k.clamp(1, 20));
    ranked
}

fn next_token_allocation(current: usize, token_cost: usize, budget: usize) -> Option<usize> {
    current
        .checked_add(token_cost)
        .filter(|next| *next <= budget)
}

fn one_hop_link_candidates(
    links: &[MemoryLink],
    direct_ids: &std::collections::BTreeSet<Uuid>,
    already_selected: &std::collections::BTreeSet<Uuid>,
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
    maximum: usize,
) -> Vec<(Uuid, Uuid, MemoryLink)> {
    let mut candidates = Vec::new();
    for link in links.iter().filter(|link| {
        link.workspace_id == workspace_id
            && link.owner_id == Some(owner_id)
            && link.kind == MemoryLinkKind::Similar
            && link.model_version == model_version
    }) {
        let pair = if direct_ids.contains(&link.from_id) {
            Some((link.from_id, link.to_id))
        } else if direct_ids.contains(&link.to_id) {
            Some((link.to_id, link.from_id))
        } else {
            None
        };
        if let Some((source, neighbor)) = pair {
            if !already_selected.contains(&neighbor) {
                candidates.push((source, neighbor, link.clone()));
            }
        }
    }
    candidates.sort_by(|left, right| {
        right
            .2
            .score
            .total_cmp(&left.2.score)
            .then_with(|| left.1.as_bytes().cmp(right.1.as_bytes()))
    });
    let mut seen = std::collections::BTreeSet::new();
    candidates.retain(|(_, neighbor, _)| seen.insert(*neighbor));
    candidates.truncate(maximum);
    candidates
}

fn parse_link_kind(value: &str) -> Option<MemoryLinkKind> {
    match value {
        "similar" => Some(MemoryLinkKind::Similar),
        "derived_from" => Some(MemoryLinkKind::DerivedFrom),
        "contract_of" => Some(MemoryLinkKind::ContractOf),
        "deliverable_of" => Some(MemoryLinkKind::DeliverableOf),
        "repair_of" => Some(MemoryLinkKind::RepairOf),
        _ => None,
    }
}

fn cosine_similarity(left: &[f32], right: &[f32]) -> f64 {
    if left.is_empty() || left.len() != right.len() {
        return -1.0;
    }
    let dot = left
        .iter()
        .zip(right)
        .map(|(a, b)| f64::from(*a) * f64::from(*b))
        .sum::<f64>();
    let left_norm = left
        .iter()
        .map(|value| f64::from(*value).powi(2))
        .sum::<f64>()
        .sqrt();
    let right_norm = right
        .iter()
        .map(|value| f64::from(*value).powi(2))
        .sum::<f64>()
        .sqrt();
    if left_norm <= f64::EPSILON || right_norm <= f64::EPSILON {
        return -1.0;
    }
    (dot / (left_norm * right_norm)).clamp(-1.0, 1.0)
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
        qoin_config: &crate::qoin_algorithm::QoinMemoryScoringConfig,
    ) -> Result<MemoryAllocation, MemoryStoreError> {
        self.repository
            .allocate_attended(context, query, token_budget, vector_provider, heads, qoin_config)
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
            // Re-run relationship generation even when the vector is current:
            // this is the idempotent backfill/reconciliation path.
            return self
                .repository
                .link_similar_chat_messages(
                    workspace_id,
                    owner_id,
                    message_id,
                    provider.model_version(),
                    5,
                )
                .await;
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
            .await?;
        self.repository
            .link_similar_chat_messages(
                workspace_id,
                owner_id,
                message_id,
                provider.model_version(),
                5,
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

    /// Add a supervisor-owned structural edge. UUID endpoints and workspace
    /// ownership are checked by the caller; the unique index makes retries safe.
    pub async fn upsert_structural_link(
        &self,
        workspace_id: Uuid,
        from_id: Uuid,
        to_id: Uuid,
        kind: MemoryLinkKind,
        owner_id: Option<Uuid>,
    ) -> Result<(), MemoryStoreError> {
        if kind == MemoryLinkKind::Similar || from_id == to_id {
            return Err(MemoryStoreError::NotFound);
        }
        self.repository
            .upsert_link(MemoryLink {
                workspace_id,
                owner_id,
                from_id,
                to_id,
                kind,
                score: 1.0,
                model_version: "structural-v1".into(),
                created_at: Utc::now(),
            })
            .await
    }

    pub async fn links_for_entity(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        memory_id: Uuid,
    ) -> Result<Vec<MemoryLink>, MemoryStoreError> {
        self.repository
            .links_for_entity(workspace_id, Some(owner_id), memory_id)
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
        self.retrieve_chat_history_with_qoin_config(
            workspace_id,
            owner_id,
            query,
            token_budget,
            provider,
            preferred_chat_id,
            heads,
            &crate::qoin_algorithm::QoinMemoryScoringConfig::default(),
        ).await
    }

    pub async fn retrieve_chat_history_with_qoin_config(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        query: &str,
        token_budget: usize,
        provider: &dyn MemoryVectorProvider,
        preferred_chat_id: Option<Uuid>,
        heads: usize,
        qoin_config: &crate::qoin_algorithm::QoinMemoryScoringConfig,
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
                qoin_config,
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
struct MongoSessionQoinMapDocument {
    workspace_id: String,
    owner_user_id: String,
    model_version: String,
    session_id: String,
    representation: crate::qoin_algorithm::SessionQoinRepresentation,
    updated_at: String,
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
    #[serde(default)]
    pub followed_links: Vec<MemoryLinkTrace>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoMemoryLinkDocument {
    workspace_id: String,
    owner_id: Option<String>,
    from_id: String,
    to_id: String,
    kind: String,
    score: f64,
    model_version: String,
    created_at: String,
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

    async fn upsert_link(&self, link: MemoryLink) -> Result<(), MemoryStoreError> {
        let collection = self.backend.collection::<MongoMemoryLinkDocument>("memory_links");
        let filter = mongodb::bson::doc! {
            "from_id": link.from_id.to_string(),
            "to_id": link.to_id.to_string(),
            "kind": link.kind.as_str(),
        };
        collection.update_one(
            filter,
            mongodb::bson::doc! { "$set": {
                "workspace_id": link.workspace_id.to_string(),
                "owner_id": link.owner_id.map(|id| id.to_string()),
                "from_id": link.from_id.to_string(),
                "to_id": link.to_id.to_string(),
                "kind": link.kind.as_str(),
                "score": link.score,
                "model_version": &link.model_version,
            }, "$setOnInsert": { "created_at": link.created_at.to_rfc3339() } },
            mongodb::options::UpdateOptions::builder().upsert(true).build(),
        ).await.map_err(Self::db_error)?;
        Ok(())
    }

    async fn links_for_entity(
        &self,
        workspace_id: Uuid,
        owner_id: Option<Uuid>,
        memory_id: Uuid,
    ) -> Result<Vec<MemoryLink>, MemoryStoreError> {
        let owner_filter = match owner_id {
            Some(owner) => mongodb::bson::doc! { "$or": [
                { "owner_id": owner.to_string() },
                { "owner_id": mongodb::bson::Bson::Null },
            ]},
            None => mongodb::bson::doc! { "owner_id": mongodb::bson::Bson::Null },
        };
        let filter = mongodb::bson::doc! {
            "workspace_id": workspace_id.to_string(),
            "$and": [
                { "$or": [
                    { "from_id": memory_id.to_string() },
                    { "to_id": memory_id.to_string() },
                ]},
                owner_filter,
            ],
        };
        let mut cursor = self.backend.collection::<MongoMemoryLinkDocument>("memory_links")
            .find(filter, mongodb::options::FindOptions::builder().limit(Some(100)).build())
            .await.map_err(Self::db_error)?;
        let mut links = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            let (Ok(from_id), Ok(to_id)) = (Uuid::parse_str(&document.from_id), Uuid::parse_str(&document.to_id)) else {
                continue;
            };
            let Some(kind) = parse_link_kind(&document.kind) else { continue; };
            links.push(MemoryLink {
                workspace_id,
                owner_id: document.owner_id.as_deref().and_then(|value| Uuid::parse_str(value).ok()),
                from_id, to_id, kind, score: document.score,
                model_version: document.model_version,
                created_at: chrono::DateTime::parse_from_rfc3339(&document.created_at)
                    .map(|value| value.with_timezone(&Utc)).unwrap_or_else(|_| Utc::now()),
            });
        }
        Ok(links)
    }

    async fn similar_links_for_scope(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        model_version: &str,
    ) -> Result<Vec<MemoryLink>, MemoryStoreError> {
        let mut cursor = self.backend.collection::<MongoMemoryLinkDocument>("memory_links")
            .find(mongodb::bson::doc! {
                "workspace_id": workspace_id.to_string(),
                "owner_id": owner_id.to_string(),
                "kind": "similar",
                "model_version": model_version,
            }, mongodb::options::FindOptions::builder().limit(Some(20_000)).build())
            .await.map_err(Self::db_error)?;
        let mut links = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            let (Ok(from_id), Ok(to_id)) = (Uuid::parse_str(&document.from_id), Uuid::parse_str(&document.to_id)) else { continue; };
            links.push(MemoryLink {
                workspace_id, owner_id: Some(owner_id), from_id, to_id,
                kind: MemoryLinkKind::Similar, score: document.score,
                model_version: document.model_version,
                created_at: chrono::DateTime::parse_from_rfc3339(&document.created_at)
                    .map(|value| value.with_timezone(&Utc)).unwrap_or_else(|_| Utc::now()),
            });
        }
        Ok(links)
    }

    async fn link_similar_chat_messages(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        message_id: Uuid,
        model_version: &str,
        top_k: usize,
    ) -> Result<(), MemoryStoreError> {
        let collection = self.backend.collection::<MongoChatMessageVectorDocument>("chat_message_vectors");
        let scope = chat_vector_scope_filter(workspace_id, owner_id, model_version);
        let mut source_filter = scope.clone();
        source_filter.insert("message_id", message_id.to_string());
        let Some(source) = collection.find_one(source_filter, None).await.map_err(Self::db_error)? else {
            return Err(MemoryStoreError::NotFound);
        };
        let source_key = crate::memory_architecture::QoinVector {
            values: source.values.clone(),
            model_version: source.model_version.clone(),
        };
        source_key.validate()?;
        let mut cursor = collection.find(
            scope,
            mongodb::options::FindOptions::builder().sort(mongodb::bson::doc! { "created_at": -1 }).limit(Some(5_000)).build(),
        ).await.map_err(Self::db_error)?;
        let alignment_policy = crate::qoin_algorithm::QoinMemoryScoringConfig::default();
        let mut candidate_documents = Vec::new();
        while let Some(candidate) = cursor.try_next().await.map_err(Self::db_error)? {
            candidate_documents.push(candidate);
        }
        let candidates = rank_similar_chat_vectors(
            &source_key, candidate_documents,
            alignment_policy.minimum_alignment,
            alignment_policy.maximum_angle_radians,
            alignment_policy.minimum_magnitude,
            top_k, message_id, &source.chat_id,
        );
        for (score, candidate) in candidates {
            let to_id = Uuid::parse_str(&candidate.message_id).map_err(|_| MemoryStoreError::NotFound)?;
            self.upsert_link(MemoryLink {
                workspace_id, owner_id: Some(owner_id), from_id: message_id, to_id,
                kind: MemoryLinkKind::Similar, score,
                model_version: model_version.to_owned(), created_at: Utc::now(),
            }).await?;
        }
        Ok(())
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

    /// Build and upsert a bounded, deterministic Qoin relationship map for
    /// every candidate chat. Maps are isolated by workspace, owner and model.
    async fn persist_session_qoin_maps(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        model_version: &str,
        documents: &[MongoChatMessageVectorDocument],
    ) -> Result<(), MemoryStoreError> {
        const MAX_PROMPTS_PER_SESSION: usize = 256;
        let mut sessions = std::collections::BTreeMap::<
            String,
            Vec<&MongoChatMessageVectorDocument>,
        >::new();
        for document in documents {
            if document.model_version == model_version {
                sessions.entry(document.chat_id.clone()).or_default().push(document);
            }
        }

        let collection = self.backend
            .collection::<MongoSessionQoinMapDocument>("qoin_session_maps");
        for (session_id, mut messages) in sessions {
            messages.sort_by(|left, right| {
                left.created_at.cmp(&right.created_at)
                    .then_with(|| left.message_id.cmp(&right.message_id))
            });
            let start = messages.len().saturating_sub(MAX_PROMPTS_PER_SESSION);
            let prompts = messages[start..]
                .iter()
                .enumerate()
                .map(|(sequence, message)| crate::qoin_algorithm::SessionPromptVector {
                    prompt_id: message.message_id.clone(),
                    sequence: sequence as u64,
                    vector: message.values.clone(),
                })
                .collect::<Vec<_>>();
            let representation = match crate::qoin_algorithm::map_session(
                &session_id,
                &prompts,
                crate::qoin_algorithm::SessionQoinConfig::default(),
            ) {
                Ok(representation) => representation,
                Err(error) => {
                    tracing::warn!(
                        %workspace_id,
                        %owner_id,
                        %session_id,
                        %model_version,
                        %error,
                        "Qoin session map skipped because persisted prompt vectors are invalid"
                    );
                    continue;
                }
            };
            let document = MongoSessionQoinMapDocument {
                workspace_id: workspace_id.to_string(),
                owner_user_id: owner_id.to_string(),
                model_version: model_version.to_owned(),
                session_id: session_id.clone(),
                representation,
                updated_at: Utc::now().to_rfc3339(),
            };
            collection.replace_one(
                mongodb::bson::doc! {
                    "workspace_id": workspace_id.to_string(),
                    "owner_user_id": owner_id.to_string(),
                    "model_version": model_version,
                    "session_id": &session_id,
                },
                document,
                mongodb::options::ReplaceOptions::builder().upsert(true).build(),
            ).await.map_err(Self::db_error)?;
        }
        Ok(())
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
        qoin_config: &crate::qoin_algorithm::QoinMemoryScoringConfig,
    ) -> Result<Vec<ChatHistoryHit>, MemoryStoreError> {
        if token_budget == 0 {
            return Ok(Vec::new());
        }
        let query_key = provider.key_for_text(query).await?;
        query_key.validate().map_err(|_| crate::qoin_algorithm::AlgorithmError::InvalidVector)?;
        let mut scoring_config = qoin_config.clone();
        match scoring_config.model_dimensions.get(&query_key.model_version) {
            Some(expected) if *expected != query_key.values.len() => {
                return Err(crate::qoin_algorithm::AlgorithmError::DimensionMismatch.into());
            }
            Some(_) => {}
            None => {
                scoring_config.model_dimensions.insert(
                    query_key.model_version.clone(),
                    query_key.values.len(),
                );
            }
        }
        scoring_config.validate()?;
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

        // Persist the current prompt-to-prompt Qoin map before reading its
        // influence back into the retrieval ranking. This keeps the session
        // geometry operational rather than leaving the collection read-only.
        self.persist_session_qoin_maps(
            workspace_id,
            owner_id,
            provider.model_version(),
            &documents,
        ).await?;

        // Qoin's session map contributes prompt-level influence to retrieval.
        // Load only maps for candidate chats in this exact workspace, owner,
        // and embedding-model partition; prompt_ids preserves matrix order.
        let candidate_chat_ids = documents.iter()
            .map(|document| document.chat_id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let mut session_influence = std::collections::HashMap::<String, f64>::new();
        if !candidate_chat_ids.is_empty() {
            let mut maps = self.backend.collection::<MongoSessionQoinMapDocument>("qoin_session_maps")
                .find(
                    mongodb::bson::doc! {
                        "workspace_id": workspace_id.to_string(),
                        "owner_user_id": owner_id.to_string(),
                        "model_version": provider.model_version(),
                        "session_id": { "$in": candidate_chat_ids.iter().cloned().collect::<Vec<_>>() },
                    },
                    None,
                )
                .await
                .map_err(Self::db_error)?;
            while let Some(map) = maps.try_next().await.map_err(Self::db_error)? {
                let representation = map.representation;
                if representation.prompt_ids.len() != representation.prompt_influence.len() {
                    continue;
                }
                let maximum = representation.prompt_influence.iter()
                    .copied()
                    .filter(|value| value.is_finite() && *value >= 0.0)
                    .fold(0.0_f64, f64::max);
                if maximum <= f64::EPSILON {
                    continue;
                }
                for (prompt_id, influence) in representation.prompt_ids
                    .into_iter()
                    .zip(representation.prompt_influence.into_iter())
                {
                    if influence.is_finite() && influence >= 0.0 {
                        session_influence.insert(prompt_id, (influence / maximum).clamp(0.0, 1.0));
                    }
                }
            }
        }

        let scoped_links = self.similar_links_for_scope(workspace_id, owner_id, provider.model_version()).await?;
        let mut link_neighbors: std::collections::HashMap<Uuid, std::collections::BTreeSet<Uuid>> = std::collections::HashMap::new();
        for link in &scoped_links {
            link_neighbors.entry(link.from_id).or_default().insert(link.to_id);
            link_neighbors.entry(link.to_id).or_default().insert(link.from_id);
        }
        let mut memories = Vec::new();
        let mut qoin_scores = std::collections::BTreeMap::new();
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
            key.validate().map_err(|_| crate::qoin_algorithm::AlgorithmError::InvalidVector)?;
            let age_seconds = Utc::now().signed_duration_since(created_at).num_seconds().max(0) as f64;
            let message_role = match document.role.as_str() {
                "user" => Some(crate::qoin_algorithm::MessageRole::User),
                "assistant" => Some(crate::qoin_algorithm::MessageRole::Assistant),
                "system" => Some(crate::qoin_algorithm::MessageRole::System),
                "tool" => Some(crate::qoin_algorithm::MessageRole::Tool),
                _ => None,
            };
            let dependency_links = link_neighbors.get(&message_id).map(|neighbors| neighbors.len());
            let importance = session_influence.get(&message_id.to_string()).copied();
            let features = crate::qoin_algorithm::normalize_features(
                &crate::qoin_algorithm::MemoryFeatureInput {
                    age_seconds: Some(age_seconds),
                    evidence_score: Some(1.0),
                    outcome: Some(crate::qoin_algorithm::OutcomeState::Unknown),
                    dependency_links,
                    source_reliability: None,
                    importance,
                    message_role,
                },
                &scoring_config,
                None,
            )?;
            let qoin = crate::qoin_algorithm::score_memory(
                &query_key,
                &key,
                &features,
                &scoring_config,
            )?;
            if !qoin.accepted {
                continue;
            }
            qoin_scores.insert(message_id, qoin);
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
                    dependency_ids: {
                        let mut dependencies = std::collections::BTreeSet::from([chat_id]);
                        if let Some(neighbors) = link_neighbors.get(&message_id) {
                            dependencies.extend(neighbors.iter().copied());
                        }
                        dependencies
                    },
                },
                document,
                chat_id,
                message_id,
                created_at,
            ));
        }
        let head_count = if heads == 0 { 2 } else { heads.min(8) };
        let head_count = if query_key.values.len() % head_count == 0 { head_count } else { 1 };
        // A source chat anchors retrieval in its centroid-connected component.
        // The edge query is constrained to the same workspace, owner and exact
        // embedding model version; no cross-tenant or cross-model traversal occurs.
        let mut centroid_connected_chats = std::collections::BTreeSet::new();
        if let Some(source_chat) = preferred_chat_id {
            centroid_connected_chats.insert(source_chat);
            let stats = self.backend
                .collection::<mongodb::bson::Document>("embedding_stats")
                .find_one(chat_vector_scope_filter(workspace_id, owner_id, provider.model_version()), None)
                .await
                .map_err(Self::db_error)?;
            let neural_eligible = stats
                .as_ref()
                .and_then(|document| document.get_bool("neural_eligible").ok())
                .unwrap_or(false);
            if neural_eligible {
                let mut edge_cursor = self.backend
                    .collection::<MongoChatEdgeScopeDocument>("chat_edges")
                    .find(
                        chat_vector_scope_filter(workspace_id, owner_id, provider.model_version()),
                        None,
                    )
                    .await
                    .map_err(Self::db_error)?;
                let mut edges = Vec::new();
                while let Some(edge) = edge_cursor.try_next().await.map_err(Self::db_error)? {
                    edges.push(edge);
                }
                centroid_connected_chats = centroid_connected_chat_ids(
                    source_chat,
                    &edges,
                    workspace_id,
                    owner_id,
                    provider.model_version(),
                    64,
                );
            }
        }
        let query = AttentionQuery {
            query: query_key,
            heads: head_count,
            tags: std::collections::BTreeSet::from(["chat_message".to_owned()]),
            dependency_ids: {
                let mut dependencies = centroid_connected_chats;
                if let Some(preferred_chat) = preferred_chat_id {
                    for document in documents.iter().filter(|item| item.chat_id == preferred_chat.to_string()) {
                        if let Ok(id) = Uuid::parse_str(&document.message_id) {
                            if let Some(neighbors) = link_neighbors.get(&id) {
                                dependencies.extend(neighbors.iter().copied());
                            }
                        }
                    }
                }
                dependencies
            },
        };
        let attention_inputs = memories.iter().map(|item| item.0.clone()).collect::<Vec<_>>();
        let mut scores = qkv_attention(&query, &attention_inputs)?;
        for score in &mut scores {
            if let Some(qoin) = qoin_scores.get(&score.memory_id) {
                let semantic_alignment = ((qoin.semantic_alignment + 1.0) * 0.5).clamp(0.0, 1.0);
                let feature_attention = qoin.feature_score.clamp(0.0, 1.0);
                score.total = (0.60 * score.total
                    + 0.30 * semantic_alignment
                    + 0.10 * feature_attention)
                    .clamp(0.0, 1.0);
            }
        }
        scores.sort_by(|left, right| {
            right.total.total_cmp(&left.total)
                .then_with(|| right.source_event_sequence.cmp(&left.source_event_sequence))
                .then_with(|| left.memory_id.as_bytes().cmp(right.memory_id.as_bytes()))
        });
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
            let qoin_session_weight = session_influence
                .get(&message_id.to_string())
                .copied()
                .unwrap_or(0.0);
            let attention = (0.85 * score.total
                + 0.10 * freshness
                + 0.05 * qoin_session_weight
                + geometry_boost)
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
                    followed_links: Vec::new(),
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
        let mut selected_ids = std::collections::BTreeSet::new();
        let mut allocated = 0usize;
        for (_, hit) in ranked {
            let token_cost = hit.content.len().saturating_add(3) / 4;
            let Some(next_allocated) = next_token_allocation(allocated, token_cost, token_budget) else {
                continue;
            };
            allocated = next_allocated;
            if let Some(id) = hit.message_id { selected_ids.insert(id); }
            hits.push(hit);
            if hits.len() >= 20 { break; }
        }
        // Expand exactly one hop from the direct result set. Neighbors are
        // reloaded only from the already owner/workspace/model-version-scoped
        // candidate set, and every followed edge is attached to the trace.
        let direct_ids = hits.iter().filter_map(|hit| hit.message_id).collect::<std::collections::BTreeSet<_>>();
        let linked_candidates = one_hop_link_candidates(
            &scoped_links, &direct_ids, &selected_ids, workspace_id, owner_id,
            provider.model_version(), 20usize.saturating_sub(hits.len()),
        );
        for (source_id, neighbor_id, link) in linked_candidates {
            if hits.len() >= 20 { break; }
            let Some((_, document, chat_id, message_id, created_at)) = by_id.get(&neighbor_id) else { continue; };
            // Summary vectors already participate in direct attention ranking.
            // Their public hit has message_id=None, so adding the same summary
            // through a message-neighbor edge would duplicate it in the result.
            if document.role == "chat_summary" {
                continue;
            }
            let token_cost = document.content.len().saturating_add(3) / 4;
            let Some(next_allocated) = next_token_allocation(allocated, token_cost, token_budget) else { continue; };
            allocated = next_allocated;
            selected_ids.insert(neighbor_id);
            hits.push(ChatHistoryHit {
                workspace_id,
                chat_id: *chat_id,
                message_id: Some(*message_id),
                source_kind: "chat_message".into(),
                role: document.role.clone(),
                content: document.content.clone(),
                created_at: created_at.clone(),
                attention: link.score,
                followed_links: vec![MemoryLinkTrace {
                    from_id: source_id,
                    to_id: neighbor_id,
                    kind: link.kind,
                    score: link.score,
                    model_version: link.model_version,
                }],
            });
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
        qoin_config: &crate::qoin_algorithm::QoinMemoryScoringConfig,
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
        query_key.validate().map_err(|_| crate::qoin_algorithm::AlgorithmError::InvalidVector)?;
        // Register the active provider's actual vector width by model version.
        // An explicitly configured width is never silently overwritten.
        let mut scoring_config = qoin_config.clone();
        match scoring_config.model_dimensions.get(&query_key.model_version) {
            Some(expected) if *expected != query_key.values.len() => {
                return Err(crate::qoin_algorithm::AlgorithmError::DimensionMismatch.into());
            }
            Some(_) => {}
            None => {
                scoring_config.model_dimensions.insert(
                    query_key.model_version.clone(),
                    query_key.values.len(),
                );
            }
        }
        scoring_config.validate()?;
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
        let mut qoin_scores = std::collections::BTreeMap::new();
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
            key.validate().map_err(|_| crate::qoin_algorithm::AlgorithmError::InvalidVector)?;
            let age_seconds = context.now.signed_duration_since(record.created_at).num_seconds().max(0) as f64;
            let outcome = match record.verification {
                crate::memory_system::Verification::Verified => Some(crate::qoin_algorithm::OutcomeState::Supported),
                crate::memory_system::Verification::Rejected => Some(crate::qoin_algorithm::OutcomeState::Refuted),
                crate::memory_system::Verification::Proposed | crate::memory_system::Verification::Unverified => Some(crate::qoin_algorithm::OutcomeState::Unknown),
            };
            let features = crate::qoin_algorithm::normalize_features(
                &crate::qoin_algorithm::MemoryFeatureInput {
                    age_seconds: Some(age_seconds),
                    evidence_score: Some(record.authority),
                    outcome,
                    dependency_links: None,
                    source_reliability: None,
                    importance: None,
                    message_role: None,
                },
                &scoring_config,
                None,
            )?;
            let qoin = crate::qoin_algorithm::score_memory(
                &query_key,
                &key,
                &features,
                &scoring_config,
            )?;
            // The vector gates are authoritative: weak or dimensionally
            // incompatible memories cannot enter the agent's context.
            if !qoin.accepted {
                continue;
            }
            qoin_scores.insert(record.id, qoin);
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
        let mut scores = qkv_attention(&query_vector, &memories)?;
        for score in &mut scores {
            if let Some(qoin) = qoin_scores.get(&score.memory_id) {
                let semantic_alignment = ((qoin.semantic_alignment + 1.0) * 0.5).clamp(0.0, 1.0);
                let feature_attention = qoin.feature_score.clamp(0.0, 1.0);
                // Preserve multi-head QKV ranking while making the internal
                // Qoin semantic geometry and feature attention materially
                // affect the final memory ordering.
                score.total = (0.60 * score.total
                    + 0.30 * semantic_alignment
                    + 0.10 * feature_attention)
                    .clamp(0.0, 1.0);
            }
        }
        scores.sort_by(|left, right| {
            right.total.total_cmp(&left.total)
                .then_with(|| right.source_event_sequence.cmp(&left.source_event_sequence))
                .then_with(|| left.memory_id.as_bytes().cmp(right.memory_id.as_bytes()))
        });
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
            "qoin_score": qoin_scores.get(&item.memory_id),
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
                "qoin_algorithm_version": crate::qoin_algorithm::MEMORY_MODEL_VERSION,
                "qoin_feature_version": scoring_config.feature_version,
                "qoin_template_version": scoring_config.template_version,
                "qoin_scored_memory_count": qoin_scores.len(),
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
mod centroid_traversal_tests {
    use super::*;

    fn edge(
        workspace_id: Uuid,
        owner_id: Uuid,
        model_version: &str,
        source_chat_id: Uuid,
        target_chat_id: Uuid,
        similarity: f64,
    ) -> MongoChatEdgeScopeDocument {
        MongoChatEdgeScopeDocument {
            workspace_id: workspace_id.to_string(),
            owner_id: owner_id.to_string(),
            model_version: model_version.to_owned(),
            source_chat_id: source_chat_id.to_string(),
            target_chat_id: target_chat_id.to_string(),
            similarity,
        }
    }

    #[test]
    fn chat_twenty_reaches_chat_one_through_centroid_relationships() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let chat_twenty = Uuid::new_v4();
        let chat_one = Uuid::new_v4();
        let chat_seven = Uuid::new_v4();
        let edges = vec![
            edge(
                workspace,
                owner,
                "semantic-v1",
                chat_twenty,
                chat_seven,
                0.91,
            ),
            edge(workspace, owner, "semantic-v1", chat_seven, chat_one, 0.84),
        ];

        let connected =
            centroid_connected_chat_ids(chat_twenty, &edges, workspace, owner, "semantic-v1", 64);

        assert!(connected.contains(&chat_twenty));
        assert!(connected.contains(&chat_seven));
        assert!(connected.contains(&chat_one));
    }

    #[test]
    fn centroid_traversal_respects_scope_and_visits_stronger_edges_first() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let source = Uuid::new_v4();
        let strong = Uuid::new_v4();
        let weak = Uuid::new_v4();
        let foreign = Uuid::new_v4();
        let edges = vec![
            edge(workspace, owner, "semantic-v1", source, weak, 0.75),
            edge(workspace, owner, "semantic-v1", source, strong, 0.98),
            edge(Uuid::new_v4(), owner, "semantic-v1", source, foreign, 1.0),
        ];

        let connected =
            centroid_connected_chat_ids(source, &edges, workspace, owner, "semantic-v1", 2);

        assert!(connected.contains(&source));
        assert!(connected.contains(&strong));
        assert!(!connected.contains(&weak));
        assert!(!connected.contains(&foreign));
    }

    #[test]
    fn chat_twenty_centroid_link_changes_qkv_relevance_for_chat_one() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let chat_twenty = Uuid::new_v4();
        let chat_one = Uuid::new_v4();
        let unrelated_chat = Uuid::new_v4();
        let edges = vec![edge(
            workspace,
            owner,
            "semantic-v1",
            chat_twenty,
            chat_one,
            0.88,
        )];
        let connected =
            centroid_connected_chat_ids(chat_twenty, &edges, workspace, owner, "semantic-v1", 64);
        let vector = crate::memory_architecture::QoinVector {
            values: vec![1.0, 0.0],
            model_version: "semantic-v1".to_owned(),
        };
        let query = AttentionQuery {
            query: vector.clone(),
            heads: 1,
            tags: std::collections::BTreeSet::from(["chat_message".to_owned()]),
            dependency_ids: connected,
        };
        let historical_message_id = Uuid::new_v4();
        let unrelated_message_id = Uuid::new_v4();
        let memories = vec![
            AttentionMemory {
                memory_id: unrelated_message_id,
                source_kind: "chat_message".to_owned(),
                key: vector.clone(),
                value: unrelated_message_id.to_string(),
                outcome_score: 0.5,
                evidence_score: 1.0,
                source_event_sequence: 1,
                tags: std::collections::BTreeSet::from(["chat_message".to_owned()]),
                dependency_ids: std::collections::BTreeSet::from([unrelated_chat]),
            },
            AttentionMemory {
                memory_id: historical_message_id,
                source_kind: "chat_message".to_owned(),
                key: vector,
                value: historical_message_id.to_string(),
                outcome_score: 0.5,
                evidence_score: 1.0,
                source_event_sequence: 1,
                tags: std::collections::BTreeSet::from(["chat_message".to_owned()]),
                dependency_ids: std::collections::BTreeSet::from([chat_one]),
            },
        ];

        let ranked = qkv_attention(&query, &memories).unwrap();

        assert_eq!(ranked[0].memory_id, historical_message_id);
        assert!(ranked[0].dependency_overlap > ranked[1].dependency_overlap);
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
        assert_eq!(
            filter.get_str("workspace_id").unwrap(),
            workspace.to_string()
        );
        assert_eq!(filter.get_str("owner_id").unwrap(), owner.to_string());
        assert_ne!(
            filter,
            chat_vector_scope_filter(Uuid::new_v4(), owner, "qoin-algorithm-memory-v1")
        );
        assert_ne!(
            filter,
            chat_vector_scope_filter(workspace, Uuid::new_v4(), "qoin-algorithm-memory-v1")
        );
        assert_ne!(
            filter,
            chat_vector_scope_filter(workspace, owner, "legacy-market-vector-v0")
        );
    }
}

#[cfg(test)]
mod memory_link_tests {
    use super::*;

    fn vector(values: &[f32], version: &str) -> crate::memory_architecture::QoinVector {
        crate::memory_architecture::QoinVector {
            values: values.to_vec(),
            model_version: version.into(),
        }
    }

    fn chat_message(
        id: Uuid,
        workspace: Uuid,
        owner: Uuid,
        values: &[f32],
        version: &str,
    ) -> MongoChatMessageVectorDocument {
        MongoChatMessageVectorDocument {
            workspace_id: workspace.to_string(),
            owner_id: owner.to_string(),
            chat_id: Uuid::new_v4().to_string(),
            message_id: id.to_string(),
            role: "user".into(),
            content: "test message".into(),
            content_hash: chat_message_content_hash("test message"),
            model_version: version.into(),
            values: values.to_vec(),
            created_at: Utc::now().to_rfc3339(),
        }
    }

    #[test]
    fn similar_chat_vectors_link_but_unrelated_or_different_versions_do_not() {
        let source_id = Uuid::new_v4();
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let source = vector(&[1.0, 0.0, 0.0], "lexical-v1");
        let similar = chat_message(
            Uuid::new_v4(),
            workspace,
            owner,
            &[0.99, 0.01, 0.0],
            "lexical-v1",
        );
        let unrelated = chat_message(
            Uuid::new_v4(),
            workspace,
            owner,
            &[0.0, 1.0, 0.0],
            "lexical-v1",
        );
        let incompatible = chat_message(
            Uuid::new_v4(),
            workspace,
            owner,
            &[1.0, 0.0, 0.0],
            "semantic-v2",
        );
        let ranked = rank_similar_chat_vectors(
            &source,
            vec![similar.clone(), unrelated, incompatible],
            0.15,
            1.42,
            0.05,
            5,
            source_id,
            &Uuid::new_v4().to_string(),
        );
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].1.message_id, similar.message_id);
        assert!(ranked[0].0 >= 0.15);
    }

    #[test]
    fn chat_link_scope_filter_is_workspace_owner_and_model_version_bound() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let expected = chat_vector_scope_filter(workspace, owner, "lexical-v1");
        assert_ne!(
            expected,
            chat_vector_scope_filter(Uuid::new_v4(), owner, "lexical-v1")
        );
        assert_ne!(
            expected,
            chat_vector_scope_filter(workspace, Uuid::new_v4(), "lexical-v1")
        );
        assert_ne!(
            expected,
            chat_vector_scope_filter(workspace, owner, "semantic-v2")
        );
    }

    #[test]
    fn memory_link_upsert_uses_stable_natural_key() {
        let from_id = Uuid::new_v4();
        let to_id = Uuid::new_v4();
        let key_a = mongodb::bson::doc! {
            "from_id": from_id.to_string(), "to_id": to_id.to_string(), "kind": "similar",
        };
        let key_b = mongodb::bson::doc! {
            "from_id": from_id.to_string(), "to_id": to_id.to_string(), "kind": "similar",
        };
        assert_eq!(key_a, key_b);
    }

    #[test]
    fn retrieval_expands_only_one_hop_and_respects_memory_limit() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let c = Uuid::new_v4();
        let link = |from_id, to_id| MemoryLink {
            workspace_id: workspace,
            owner_id: Some(owner),
            from_id,
            to_id,
            kind: MemoryLinkKind::Similar,
            score: 0.9,
            model_version: "lexical-v1".into(),
            created_at: Utc::now(),
        };
        let links = vec![link(a, b), link(b, c)];
        let direct = std::collections::BTreeSet::from([a]);
        let selected = std::collections::BTreeSet::from([a]);
        let expanded = one_hop_link_candidates(
            &links,
            &direct,
            &selected,
            workspace,
            owner,
            "lexical-v1",
            1,
        );
        assert_eq!(expanded.len(), 1);
        assert_eq!(expanded[0].1, b);
        assert_ne!(expanded[0].1, c);
    }

    #[test]
    fn retrieval_never_follows_links_across_workspace_owner_or_vector_version() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let make = |workspace_id, owner_id, model_version: &str| MemoryLink {
            workspace_id,
            owner_id: Some(owner_id),
            from_id: a,
            to_id: b,
            kind: MemoryLinkKind::Similar,
            score: 0.9,
            model_version: model_version.into(),
            created_at: Utc::now(),
        };
        let links = vec![
            make(Uuid::new_v4(), owner, "lexical-v1"),
            make(workspace, Uuid::new_v4(), "lexical-v1"),
            make(workspace, owner, "semantic-v2"),
        ];
        assert!(one_hop_link_candidates(
            &links,
            &std::collections::BTreeSet::from([a]),
            &std::collections::BTreeSet::from([a]),
            workspace,
            owner,
            "lexical-v1",
            10,
        )
        .is_empty());
    }

    struct FixedTestVectorProvider;

    #[async_trait::async_trait]
    impl crate::memory_vector_provider::MemoryVectorProvider for FixedTestVectorProvider {
        fn model_version(&self) -> &str {
            "fixed-test-vector-v1"
        }

        async fn key_for_text(
            &self,
            text: &str,
        ) -> Result<
            crate::memory_architecture::QoinVector,
            crate::memory_vector_provider::MemoryVectorProviderError,
        > {
            let values = if text.contains("same semantic fixture") {
                vec![1.0, 0.0, 0.0]
            } else {
                vec![0.0, 1.0, 0.0]
            };
            Ok(crate::memory_architecture::QoinVector {
                values,
                model_version: self.model_version().into(),
            })
        }
    }

    #[tokio::test]
    async fn mongodb_chat_links_are_workspace_owner_and_version_scoped_and_idempotent() {
        let Some(uri) = super::live_mongo_test_support::mongo_uri(
            "mongodb_chat_links_are_workspace_owner_and_version_scoped_and_idempotent",
        ) else {
            return;
        };
        let database_name = format!("future_memory_link_test_{}", Uuid::new_v4().simple());
        let backend = crate::mongo_backend::MongoBackend::connect(
            &uri,
            &database_name,
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5),
            10,
        )
        .await
        .unwrap();
        assert!(
            backend.transactions_supported(),
            "live MongoDB tests require a replica set with transaction support",
        );
        let memory = MemoryStore::new(backend.clone());
        let provider = FixedTestVectorProvider;
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let other_owner = Uuid::new_v4();
        let other_workspace = Uuid::new_v4();
        let chat_a = Uuid::new_v4();
        let chat_b = Uuid::new_v4();
        let message_a = Uuid::new_v4();
        let message_b = Uuid::new_v4();
        let unrelated = Uuid::new_v4();
        let cross_workspace = Uuid::new_v4();
        let cross_owner = Uuid::new_v4();
        let created_at = Utc::now();

        async {
            let same = "same semantic fixture ecommerce catalog";
            memory
                .index_chat_message(
                    workspace, owner, chat_a, message_a, "user", same, created_at, &provider,
                )
                .await
                .unwrap();
            memory
                .index_chat_message(
                    workspace, owner, chat_b, message_b, "user", same, created_at, &provider,
                )
                .await
                .unwrap();
            memory
                .index_chat_message(
                    workspace,
                    owner,
                    Uuid::new_v4(),
                    unrelated,
                    "user",
                    "unrelated weather rainfall wind temperature forecast climate",
                    created_at,
                    &provider,
                )
                .await
                .unwrap();
            memory
                .index_chat_message(
                    other_workspace,
                    owner,
                    Uuid::new_v4(),
                    cross_workspace,
                    "user",
                    same,
                    created_at,
                    &provider,
                )
                .await
                .unwrap();
            memory
                .index_chat_message(
                    workspace,
                    other_owner,
                    Uuid::new_v4(),
                    cross_owner,
                    "user",
                    same,
                    created_at,
                    &provider,
                )
                .await
                .unwrap();

            let links = memory
                .links_for_entity(workspace, owner, message_b)
                .await
                .unwrap();
            assert_eq!(links.len(), 1);
            assert_eq!(links[0].from_id, message_b);
            assert_eq!(links[0].to_id, message_a);
            assert_eq!(links[0].kind, MemoryLinkKind::Similar);
            assert!(memory
                .links_for_entity(workspace, owner, unrelated)
                .await
                .unwrap()
                .is_empty());
            assert!(memory
                .links_for_entity(other_workspace, owner, cross_workspace)
                .await
                .unwrap()
                .is_empty());
            assert!(memory
                .links_for_entity(workspace, other_owner, cross_owner)
                .await
                .unwrap()
                .is_empty());

            // The backfill path must regenerate the edge without creating a duplicate.
            memory
                .index_chat_message(
                    workspace, owner, chat_b, message_b, "user", same, created_at, &provider,
                )
                .await
                .unwrap();
            assert_eq!(
                memory
                    .links_for_entity(workspace, owner, message_b)
                    .await
                    .unwrap()
                    .len(),
                1
            );

            // Chat-history retrieval must derive and persist a session map,
            // then keep it scoped to this exact workspace, owner and model.
            let second_message = Uuid::new_v4();
            memory
                .index_chat_message(
                    workspace,
                    owner,
                    chat_a,
                    second_message,
                    "assistant",
                    "same semantic fixture follow-up",
                    created_at + chrono::Duration::seconds(1),
                    &provider,
                )
                .await
                .unwrap();
            let history = memory
                .retrieve_chat_history(
                    workspace,
                    owner,
                    "same semantic fixture",
                    4_000,
                    &provider,
                    Some(chat_a),
                    2,
                )
                .await
                .unwrap();
            assert!(!history.is_empty());

            let maps = backend.collection::<MongoSessionQoinMapDocument>("qoin_session_maps");
            let session_map = maps
                .find_one(
                    mongodb::bson::doc! {
                        "workspace_id": workspace.to_string(),
                        "owner_user_id": owner.to_string(),
                        "model_version": provider.model_version(),
                        "session_id": chat_a.to_string(),
                    },
                    None,
                )
                .await
                .unwrap()
                .expect("retrieval must persist the Qoin session map");
            assert_eq!(session_map.representation.prompt_count, 2);
            assert_eq!(session_map.representation.relationships.len(), 2);

            assert!(maps.find_one(
                mongodb::bson::doc! {
                    "workspace_id": other_workspace.to_string(),
                    "owner_user_id": owner.to_string(),
                    "model_version": provider.model_version(),
                    "session_id": chat_a.to_string(),
                },
                None,
            ).await.unwrap().is_none());
            assert!(maps.find_one(
                mongodb::bson::doc! {
                    "workspace_id": workspace.to_string(),
                    "owner_user_id": other_owner.to_string(),
                    "model_version": provider.model_version(),
                    "session_id": chat_a.to_string(),
                },
                None,
            ).await.unwrap().is_none());
        }
        .await;
        // The memory store may never create its legacy `entities` collection;
        // MongoDB reports NamespaceNotFound when dropping that empty test DB.
        let _ = backend.database().drop(None).await;
    }

    #[test]
    fn chat_history_link_expansion_never_exceeds_token_budget() {
        assert_eq!(next_token_allocation(0, 10, 10), Some(10));
        assert_eq!(next_token_allocation(9, 2, 10), None);
        assert_eq!(next_token_allocation(usize::MAX - 1, 4, usize::MAX), None);
    }
}
