//! Axon's historical context architecture.
//!
//! Qoin owns semantic vector production and vector-space conventions. Axon owns
//! authorization, QKV attention, event provenance, epoch publication, Pareto
//! context selection, and task-local progressive retrieval.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QoinVector {
    pub values: Vec<f32>,
    pub model_version: String,
}
impl QoinVector {
    pub fn validate(&self) -> Result<(), AttentionError> {
        if self.values.len() != 7 || self.values.iter().any(|v| !v.is_finite()) {
            return Err(AttentionError::InvalidVector);
        }
        if self.model_version.trim().is_empty() {
            return Err(AttentionError::MissingModelVersion);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttentionMemory {
    pub memory_id: Uuid,
    pub source_kind: String,
    pub key: QoinVector,
    /// The value is a pointer/payload reference, never a lossy replacement for
    /// the immutable event record.
    pub value: String,
    pub outcome_score: f32,
    pub evidence_score: f32,
    pub source_event_sequence: i64,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttentionQuery {
    pub query: QoinVector,
    pub heads: usize,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttentionScore {
    pub memory_id: Uuid,
    pub attention: f64,
    pub outcome: f64,
    pub evidence: f64,
    pub tag_overlap: f64,
    pub dependency_overlap: f64,
    /// RMS distance between the Qoin V1 Attend-projected query and memory key.
    #[serde(default)]
    pub vector_spacing: f64,
    /// Similarity after bounded spacing and signed cosine alignment.
    #[serde(default)]
    pub attend_similarity: f64,
    /// Positive and negative Qoin pressure-blade contributions.
    #[serde(default)]
    pub pulse_positive: f64,
    #[serde(default)]
    pub pulse_negative: f64,
    /// Signed net pressure (positive minus negative).
    #[serde(default)]
    pub pressure_contribution: f64,
    pub total: f64,
    pub source_event_sequence: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParetoPolicy {
    /// The 80/20 principle is a budget heuristic, not a guaranteed law.
    pub initial_share: f64,
    pub target_contribution_coverage: f64,
}
impl Default for ParetoPolicy {
    fn default() -> Self {
        Self {
            initial_share: 0.20,
            target_contribution_coverage: 0.80,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParetoSelection {
    pub initial: Vec<AttentionScore>,
    pub deferred: Vec<AttentionScore>,
    pub achieved_coverage: f64,
    pub budget_exhausted: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AttentionError {
    #[error("query and key vectors must be non-empty, finite, and dimensionally equal")]
    InvalidVector,
    #[error("query dimension must be divisible by the number of attention heads")]
    InvalidHeadCount,
    #[error("vector model version is required")]
    MissingModelVersion,
    #[error("memory score metadata must be finite and in [0, 1]")]
    InvalidScoreMetadata,
    #[error("Pareto policy values must be in (0, 1]")]
    InvalidParetoPolicy,
}

/// Multi-head scaled dot-product attention over Qoin keys. Each head attends
/// to a disjoint vector slice; head probabilities are averaged. The returned
/// value is a ranked set of source references, not synthesized chat content.
/// Qoin V1 Attend transform. The seven feature coordinates interact before
/// memories are compared: each feature attends to all other coordinates using
/// a stable softmax over pairwise products, then the strongest five attended
/// coordinates are retained. This is a deterministic projection, not a
/// learned embedding model.
fn qoin_v1_attend(values: &[f32]) -> Vec<f64> {
    const CLIP: f64 = 3.0;
    const TOP_K: usize = 5;
    let clipped = values.iter().map(|v| (*v as f64).clamp(-CLIP, CLIP)).collect::<Vec<_>>();
    let mut attended = vec![0.0; clipped.len()];
    for row in 0..clipped.len() {
        let logits = clipped.iter().map(|value| clipped[row] * value).collect::<Vec<_>>();
        let max_logit = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let exponentials = logits.iter().map(|value| (value - max_logit).exp()).collect::<Vec<_>>();
        let denominator = exponentials.iter().sum::<f64>();
        let interaction = exponentials.iter().zip(&clipped)
            .map(|(weight, value)| (weight / denominator) * value).sum::<f64>();
        attended[row] = clipped[row] + interaction;
    }
    let mut rank = (0..attended.len()).collect::<Vec<_>>();
    rank.sort_by(|a, b| attended[*b].abs().total_cmp(&attended[*a].abs()).then_with(|| a.cmp(b)));
    let mut selected = vec![false; attended.len()];
    for index in rank.into_iter().take(TOP_K) {
        selected[index] = attended[index].abs() > f64::EPSILON;
    }
    for (index, value) in attended.iter_mut().enumerate() {
        if !selected[index] { *value = 0.0; }
    }
    attended
}

/// Vector spacing is computed after the Qoin Attend projection. It combines
/// bounded RMS distance and signed cosine alignment so opposite-direction
/// states do not look equivalent merely because their magnitudes match.
fn qoin_vector_spacing(query: &[f64], key: &[f64]) -> (f64, f64) {
    let dimensions = query.len().max(1) as f64;
    let squared = query.iter().zip(key).map(|(q, k)| (q - k).powi(2)).sum::<f64>();
    let rms_distance = (squared / dimensions).sqrt();
    let bounded_distance = (rms_distance / 6.0).clamp(0.0, 1.0);
    let q_norm = query.iter().map(|v| v * v).sum::<f64>().sqrt();
    let k_norm = key.iter().map(|v| v * v).sum::<f64>().sqrt();
    let cosine = if q_norm <= f64::EPSILON || k_norm <= f64::EPSILON {
        0.0
    } else {
        (query.iter().zip(key).map(|(q, k)| q * k).sum::<f64>() / (q_norm * k_norm)).clamp(-1.0, 1.0)
    };
    let similarity = (0.7 * (1.0 - bounded_distance) + 0.3 * ((cosine + 1.0) * 0.5)).clamp(0.0, 1.0);
    (bounded_distance, similarity)
}

/// Multi-head memory attention using Qoin V1's feature-interaction geometry.
/// Each head evaluates a disjoint coordinate slice; head scores are normalized
/// across eligible memories. The resulting ranking remains a set of attributed
/// source references—this function never synthesizes memory text.
pub fn qkv_attention(
    query: &AttentionQuery,
    memories: &[AttentionMemory],
) -> Result<Vec<AttentionScore>, AttentionError> {
    query.query.validate()?;
    if query.query.values.len() != 7 {
        return Err(AttentionError::InvalidVector);
    }
    if query.heads == 0 || query.query.values.len() % query.heads != 0 {
        return Err(AttentionError::InvalidHeadCount);
    }
    if memories.is_empty() { return Ok(Vec::new()); }

    let query_attended = qoin_v1_attend(&query.query.values);
    let width = query.query.values.len() / query.heads;
    let mut logits = vec![vec![0.0_f64; memories.len()]; query.heads];
    let mut spacings = vec![0.0_f64; memories.len()];
    let mut similarities = vec![0.0_f64; memories.len()];
    let mut pulse_positive_by_memory = vec![0.0_f64; memories.len()];
    let mut pulse_negative_by_memory = vec![0.0_f64; memories.len()];

    for (index, memory) in memories.iter().enumerate() {
        memory.key.validate()?;
        if memory.key.values.len() != 7
            || memory.key.values.len() != query.query.values.len()
            || memory.key.model_version != query.query.model_version {
            return Err(AttentionError::InvalidVector);
        }
        if !memory.outcome_score.is_finite() || !(0.0..=1.0).contains(&memory.outcome_score)
            || !memory.evidence_score.is_finite() || !(0.0..=1.0).contains(&memory.evidence_score) {
            return Err(AttentionError::InvalidScoreMetadata);
        }
        let key_attended = qoin_v1_attend(&memory.key.values);
        let (spacing, similarity) = qoin_vector_spacing(&query_attended, &key_attended);
        spacings[index] = spacing;
        similarities[index] = similarity;
        // Qoin's seven pressure blades are retained as signed contextual
        // contributions. They are not interpreted as trading instructions.
        const PRESSURE_WEIGHTS: [f64; 7] = [0.30, 0.18, 0.0, -0.10, 0.0, 0.12, -0.08];
        let pressure_blades = (0..7).map(|i|
            (query_attended[i] - key_attended[i]) * PRESSURE_WEIGHTS[i]
        ).collect::<Vec<_>>();
        let pulse_positive = pressure_blades.iter().map(|v| v.max(0.0)).sum::<f64>();
        let pulse_negative = pressure_blades.iter().map(|v| (-v).max(0.0)).sum::<f64>();
        pulse_positive_by_memory[index] = pulse_positive;
        pulse_negative_by_memory[index] = pulse_negative;
        let pulse_pressure = pulse_positive + pulse_negative;
        for head in 0..query.heads {
            let start = head * width;
            let end = start + width;
            let q = &query_attended[start..end];
            let k = &key_attended[start..end];
            let (_, head_similarity) = qoin_vector_spacing(q, k);
            // Attend similarity is reduced by the absolute Pulse pressure.
            // This favors memories whose state is close without erasing the
            // signed feature-level explanation of how the states differ.
            logits[head][index] = (head_similarity - 0.02 * pulse_pressure)
                * (width as f64).sqrt();
        }
    }

    let mut attention = vec![0.0_f64; memories.len()];
    for head_logits in logits {
        let max_logit = head_logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let exponentials = head_logits.iter().map(|logit| (logit - max_logit).exp()).collect::<Vec<_>>();
        let denominator = exponentials.iter().sum::<f64>();
        for (index, weight) in exponentials.iter().enumerate() {
            attention[index] += if denominator > 0.0 { weight / denominator } else { 0.0 };
        }
    }
    for weight in &mut attention { *weight /= query.heads as f64; }

    let mut scored = Vec::with_capacity(memories.len());
    for (index, memory) in memories.iter().enumerate() {
        let tag_overlap = jaccard(&query.tags, &memory.tags);
        let dependency_overlap = jaccard(&query.dependency_ids, &memory.dependency_ids);
        let outcome = memory.outcome_score as f64;
        let evidence = memory.evidence_score as f64;
        let total = 0.65 * attention[index] + 0.15 * outcome + 0.10 * evidence
            + 0.05 * tag_overlap + 0.05 * dependency_overlap;
        let pulse_positive = pulse_positive_by_memory[index];
        let pulse_negative = pulse_negative_by_memory[index];
        scored.push(AttentionScore {
            memory_id: memory.memory_id,
            attention: attention[index],
            outcome,
            evidence,
            tag_overlap,
            dependency_overlap,
            vector_spacing: spacings[index],
            attend_similarity: similarities[index],
            pulse_positive,
            pulse_negative,
            pressure_contribution: pulse_positive - pulse_negative,
            total,
            source_event_sequence: memory.source_event_sequence,
        });
    }
    scored.sort_by(|a, b| b.total.total_cmp(&a.total)
        .then_with(|| b.source_event_sequence.cmp(&a.source_event_sequence))
        .then_with(|| a.memory_id.as_bytes().cmp(b.memory_id.as_bytes())));
    Ok(scored)
}

fn jaccard<T: Ord>(a: &BTreeSet<T>, b: &BTreeSet<T>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    a.intersection(b).count() as f64 / a.union(b).count() as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    fn q(values: Vec<f32>) -> QoinVector {
        QoinVector {
            values,
            model_version: "qoin-test-v1".into(),
        }
    }
    fn memory(id: Uuid, values: Vec<f32>, outcome: f32) -> AttentionMemory {
        AttentionMemory {
            memory_id: id,
            source_kind: "memory_entry".into(),
            key: q(values),
            value: format!("memory:{id}"),
            outcome_score: outcome,
            evidence_score: 0.9,
            source_event_sequence: 1,
            tags: BTreeSet::new(),
            dependency_ids: BTreeSet::new(),
        }
    }
    #[test]
    fn qoin_v1_vectors_require_seven_finite_coordinates() {
        assert_eq!(q(vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6]).validate(), Err(AttentionError::InvalidVector));
        assert_eq!(q(vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, f32::NAN]).validate(), Err(AttentionError::InvalidVector));
    }

    #[test]
    fn vector_spacing_distinguishes_opposite_market_states() {
        let query = qoin_v1_attend(&[1.0, 0.5, 0.2, -0.1, 0.3, 0.4, -0.2]);
        let same = qoin_v1_attend(&[1.0, 0.5, 0.2, -0.1, 0.3, 0.4, -0.2]);
        let opposite = qoin_v1_attend(&[-1.0, -0.5, -0.2, 0.1, -0.3, -0.4, 0.2]);
        let (_, same_similarity) = qoin_vector_spacing(&query, &same);
        let (_, opposite_similarity) = qoin_vector_spacing(&query, &opposite);
        assert!(same_similarity > opposite_similarity);
    }

    #[test]
    fn multi_head_attention_ranks_matching_keys() {
        let id = Uuid::new_v4();
        let query = AttentionQuery {
            query: q(vec![1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]),
            heads: 2,
            tags: BTreeSet::new(),
            dependency_ids: BTreeSet::new(),
        };
        let ranked = qkv_attention(
            &query,
            &[
                memory(Uuid::new_v4(), vec![0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0], 1.0),
                memory(id, vec![1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0], 0.8),
            ],
        )
        .unwrap();
        assert_eq!(ranked[0].memory_id, id);
    }
    #[test]
    fn attention_rejects_vectors_from_different_qoin_model_versions() {
        let mut historical = memory(Uuid::new_v4(), vec![1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0], 0.8);
        historical.key.model_version = "edge-map-v0".into();
        let query = AttentionQuery {
            query: q(vec![1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]),
            heads: 2,
            tags: BTreeSet::new(),
            dependency_ids: BTreeSet::new(),
        };
        assert_eq!(
            qkv_attention(&query, &[historical]).unwrap_err(),
            AttentionError::InvalidVector
        );
    }

    #[test]
    fn pareto_selection_respects_budget_and_reports_real_coverage() {
        let scores = (0..10)
            .map(|i| AttentionScore {
                memory_id: Uuid::new_v4(),
                attention: 0.0,
                outcome: 0.0,
                evidence: 0.0,
                tag_overlap: 0.0,
                dependency_overlap: 0.0,
                vector_spacing: 0.0,
                attend_similarity: 0.0,
                pulse_positive: 0.0,
                pulse_negative: 0.0,
                pressure_contribution: 0.0,
                total: if i == 0 { 9.0 } else { 1.0 },
                source_event_sequence: i,
            })
            .collect::<Vec<_>>();
        let selection = pareto_select(&scores, &ParetoPolicy::default()).unwrap();
        assert_eq!(selection.initial.len(), 2);
        assert!((selection.achieved_coverage - (10.0 / 18.0)).abs() < 1e-9);
        assert!(selection.budget_exhausted);
        assert_eq!(selection.deferred.len(), 8);
    }
}

use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};
use std::time::Duration;

/// SQLite-backed epoch publisher. A separate process may run this coordinator;
/// publication is idempotent per workspace/hour through a unique epoch number.
#[derive(Clone)]
pub struct MemoryEpochCoordinator {
    pool: SqlitePool,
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
}
impl MemoryEpochCoordinator {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Publish due workspaces. Called repeatedly by the supervised hourly
    /// worker; the one-hour guard is enforced transactionally per workspace.
    pub async fn publish_due_epochs(&self) -> Result<usize, sqlx::Error> {
        let workspaces: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT workspace_id FROM chats ORDER BY workspace_id")
                .fetch_all(&self.pool)
                .await?;
        let mut published = 0;
        for workspace in workspaces {
            if self.publish_workspace_if_due(&workspace).await? {
                published += 1;
            }
        }
        Ok(published)
    }

    async fn publish_workspace_if_due(&self, workspace_id: &str) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let latest: Option<String> = sqlx::query_scalar(
            "SELECT published_at FROM memory_epochs WHERE workspace_id = ? ORDER BY epoch_number DESC LIMIT 1"
        ).bind(workspace_id).fetch_optional(&mut *tx).await?;
        if let Some(timestamp) = latest {
            let parsed = DateTime::parse_from_rfc3339(&timestamp)
                .map_err(|error| sqlx::Error::Decode(Box::new(error)))?
                .with_timezone(&Utc);
            if Utc::now().signed_duration_since(parsed).num_seconds() < 3600 {
                tx.rollback().await?;
                return Ok(false);
            }
        }
        let max_sequence: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(sequence), 0) FROM memory_events WHERE workspace_id = ?",
        )
        .bind(workspace_id)
        .fetch_one(&mut *tx)
        .await?;
        let indexed_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM memory_vector_index WHERE workspace_id = ? AND status = 'approved'"
        ).bind(workspace_id).fetch_one(&mut *tx).await?;
        let next_epoch: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(epoch_number), 0) + 1 FROM memory_epochs WHERE workspace_id = ?",
        )
        .bind(workspace_id)
        .fetch_one(&mut *tx)
        .await?;
        let now = Utc::now();
        let id = Uuid::new_v4();
        // This is a reproducibility marker, not a cryptographic integrity hash.
        let marker = format!("source-sequence:{max_sequence};indexed-memories:{indexed_count}");
        sqlx::query(
            "INSERT INTO memory_epochs (id, workspace_id, epoch_number, published_at, source_event_sequence, indexed_memory_count, snapshot_digest) VALUES (?, ?, ?, ?, ?, ?, ?)"
        ).bind(id.to_string()).bind(workspace_id).bind(next_epoch)
            .bind(now.to_rfc3339()).bind(max_sequence).bind(indexed_count).bind(marker)
            .execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO memory_epoch_items (epoch_id, workspace_id, memory_id, chat_id, task_id, project_id, owner_agent_id, visibility, qoin_vector_json, value_payload_json, tags_json, dependency_ids_json, outcome_score, evidence_score, source_event_sequence, model_version, source_kind, indexed_at) SELECT ?, workspace_id, memory_id, chat_id, task_id, project_id, owner_agent_id, visibility, qoin_vector_json, value_payload_json, tags_json, dependency_ids_json, outcome_score, evidence_score, source_event_sequence, model_version, source_kind, indexed_at FROM memory_vector_index WHERE workspace_id = ? AND status = 'approved'"
        ).bind(id.to_string()).bind(workspace_id)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn latest_epoch(
        &self,
        workspace_id: Uuid,
    ) -> Result<Option<MemoryEpoch>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT id, workspace_id, epoch_number, published_at, source_event_sequence, indexed_memory_count, snapshot_digest FROM memory_epochs WHERE workspace_id = ? ORDER BY epoch_number DESC LIMIT 1"
        ).bind(workspace_id.to_string()).fetch_optional(&self.pool).await?;
        row.map(|row| {
            let id: String = row.try_get("id")?;
            let workspace: String = row.try_get("workspace_id")?;
            let published_at: String = row.try_get("published_at")?;
            Ok(MemoryEpoch {
                id: Uuid::parse_str(&id).map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
                workspace_id: Uuid::parse_str(&workspace)
                    .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
                epoch_number: row.try_get("epoch_number")?,
                published_at: DateTime::parse_from_rfc3339(&published_at)
                    .map_err(|error| sqlx::Error::Decode(Box::new(error)))?
                    .with_timezone(&Utc),
                source_event_sequence: row.try_get("source_event_sequence")?,
                indexed_memory_count: row.try_get("indexed_memory_count")?,
                snapshot_digest: row.try_get("snapshot_digest")?,
            })
        })
        .transpose()
    }

    /// Run as a supervised Tokio task. A minute poll avoids a long-running
    /// fixed sleep and recovers naturally after process restarts.
    pub async fn run_hourly(self) {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            match self.publish_due_epochs().await {
                Ok(count) if count > 0 => {
                    tracing::info!(published_workspaces = count, "published memory epochs")
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::error!(%error, "memory epoch publication failed; will retry")
                }
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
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
#[derive(Debug, Clone, Serialize)]
pub struct HandoverMemory {
    pub memory_id: Uuid,
    pub source_kind: String,
    pub source_event_sequence: i64,
    pub payload_json: String,
    pub attention_score: f64,
}
#[derive(Debug, Clone, Serialize)]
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

impl MemoryEpochCoordinator {
    /// Read the original timestamp of a source chat message before mapping it
    /// to the Qoin market state that existed at that moment.
    pub async fn chat_message_context_timestamp_ms(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        message_id: Uuid,
    ) -> Result<i64, sqlx::Error> {
        let created_at: Option<String> = sqlx::query_scalar(
            "SELECT m.created_at FROM chat_messages m JOIN chats c ON c.id = m.chat_id WHERE c.workspace_id = ? AND m.chat_id = ? AND m.id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(chat_id.to_string())
        .bind(message_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let created_at = created_at.ok_or(sqlx::Error::RowNotFound)?;
        let timestamp = DateTime::parse_from_rfc3339(&created_at)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        Ok(timestamp.timestamp_millis())
    }

    /// Read the original creation time from the immutable approved-memory event.
    /// Qoin history lookup uses this timestamp so old memories are never mapped
    /// to the market state that happens to be current when someone indexes them.
    pub async fn approved_memory_context_timestamp_ms(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        memory_id: Uuid,
    ) -> Result<i64, sqlx::Error> {
        let payload: Option<String> = sqlx::query_scalar(
            "SELECT payload_json FROM memory_events WHERE workspace_id = ? AND chat_id = ? AND memory_entry_id = ? ORDER BY sequence DESC LIMIT 1",
        )
        .bind(workspace_id.to_string())
        .bind(chat_id.to_string())
        .bind(memory_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let payload = payload.ok_or(sqlx::Error::RowNotFound)?;
        let value: serde_json::Value =
            serde_json::from_str(&payload).map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        if value.get("status").and_then(serde_json::Value::as_str) != Some("approved") {
            return Err(sqlx::Error::Protocol(
                "only approved memories can be mapped to historical Qoin vectors".into(),
            ));
        }
        let context_timestamp = if let Some(source_message_id) = value
            .get("source_message_id")
            .and_then(serde_json::Value::as_str)
        {
            sqlx::query_scalar::<_, String>(
                "SELECT created_at FROM chat_messages WHERE id = ? AND chat_id = ?",
            )
            .bind(source_message_id)
            .bind(chat_id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?
        } else {
            value
                .get("created_at")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    sqlx::Error::Protocol("memory creation timestamp is missing".into())
                })?
                .to_owned()
        };
        let timestamp = DateTime::parse_from_rfc3339(&context_timestamp)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        Ok(timestamp.timestamp_millis())
    }

    /// Accept only vectors attached to an approved, existing source memory.
    /// The original event payload remains in memory_events and is copied as a
    /// retrieval value only for convenient hydration.
    pub async fn index_approved_memory(&self, input: IndexMemoryInput) -> Result<(), sqlx::Error> {
        input
            .vector
            .validate()
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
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
        {
            return Err(sqlx::Error::Protocol(
                "invalid memory index metadata".into(),
            ));
        }
        if input.visibility == "agent_private" && input.owner_agent_id.is_none()
            || input.visibility == "task_shared" && input.task_id.is_none()
            || input.visibility == "project_shared" && input.project_id.is_none()
        {
            return Err(sqlx::Error::Protocol(
                "visibility scope identifier is required".into(),
            ));
        }
        let source = sqlx::query(
            "SELECT sequence, payload_json FROM memory_events WHERE workspace_id = ? AND chat_id = ? AND memory_entry_id = ? ORDER BY sequence DESC LIMIT 1"
        ).bind(input.workspace_id.to_string()).bind(input.chat_id.to_string())
            .bind(input.memory_id.to_string()).fetch_optional(&self.pool).await?;
        let Some(source) = source else {
            return Err(sqlx::Error::RowNotFound);
        };
        let payload: String = source.try_get("payload_json")?;
        let parsed: serde_json::Value =
            serde_json::from_str(&payload).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
        if parsed.get("status").and_then(|v| v.as_str()) != Some("approved") {
            return Err(sqlx::Error::Protocol(
                "only approved memories may be indexed".into(),
            ));
        }
        let sequence: i64 = source.try_get("sequence")?;
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO memory_vector_index (memory_id, workspace_id, chat_id, task_id, project_id, owner_agent_id, visibility, status, qoin_vector_json, key_metadata_json, value_payload_json, tags_json, dependency_ids_json, outcome_score, evidence_score, source_event_sequence, model_version, indexed_at, source_kind) VALUES (?, ?, ?, ?, ?, ?, ?, 'approved', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'memory_entry') ON CONFLICT(memory_id) DO UPDATE SET workspace_id=excluded.workspace_id, chat_id=excluded.chat_id, task_id=excluded.task_id, project_id=excluded.project_id, owner_agent_id=excluded.owner_agent_id, visibility=excluded.visibility, status='approved', qoin_vector_json=excluded.qoin_vector_json, key_metadata_json=excluded.key_metadata_json, value_payload_json=excluded.value_payload_json, tags_json=excluded.tags_json, dependency_ids_json=excluded.dependency_ids_json, outcome_score=excluded.outcome_score, evidence_score=excluded.evidence_score, source_event_sequence=excluded.source_event_sequence, model_version=excluded.model_version, indexed_at=excluded.indexed_at, source_kind='memory_entry'"
        ).bind(input.memory_id.to_string()).bind(input.workspace_id.to_string())
            .bind(input.chat_id.to_string()).bind(input.task_id.map(|v| v.to_string()))
            .bind(input.project_id.map(|v| v.to_string())).bind(input.owner_agent_id.map(|v| v.to_string()))
            .bind(input.visibility).bind(serde_json::to_string(&input.vector).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
            .bind(serde_json::json!({"tags": &input.tags, "dependencies": &input.dependency_ids}).to_string())
            .bind(payload).bind(serde_json::to_string(&input.tags).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
            .bind(serde_json::to_string(&input.dependency_ids).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
            .bind(input.outcome_score).bind(input.evidence_score).bind(sequence)
            .bind(input.vector.model_version).bind(now).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn prepare_handover(
        &self,
        request: HandoverRequest,
    ) -> Result<HandoverContext, sqlx::Error> {
        request
            .query
            .validate()
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let epoch = self
            .latest_epoch(request.workspace_id)
            .await?
            .ok_or(sqlx::Error::RowNotFound)?;
        let rows = sqlx::query(
            "SELECT e.memory_id, e.source_kind, e.qoin_vector_json, e.value_payload_json, e.tags_json, e.dependency_ids_json, e.outcome_score, e.evidence_score, e.source_event_sequence FROM memory_epoch_items e JOIN memory_vector_index live ON live.memory_id = e.memory_id AND live.status = 'approved' AND live.workspace_id = e.workspace_id AND live.source_kind = e.source_kind AND live.source_event_sequence = e.source_event_sequence AND live.visibility = e.visibility AND live.task_id IS e.task_id AND live.project_id IS e.project_id AND live.owner_agent_id IS e.owner_agent_id AND live.workspace_id = e.workspace_id AND live.source_kind = e.source_kind AND live.source_event_sequence = e.source_event_sequence AND live.visibility = e.visibility AND live.task_id IS e.task_id AND live.project_id IS e.project_id AND live.owner_agent_id IS e.owner_agent_id WHERE e.epoch_id = ? AND e.workspace_id = ? AND (e.visibility = 'workspace_shared' OR (e.visibility = 'agent_private' AND e.owner_agent_id = ?) OR (e.visibility = 'task_shared' AND e.task_id = ?) OR (e.visibility = 'project_shared' AND e.project_id = ?)) ORDER BY e.source_event_sequence DESC"
        ).bind(epoch.id.to_string()).bind(request.workspace_id.to_string()).bind(request.agent_id.to_string())
            .bind(request.task_id.map(|v| v.to_string())).bind(request.project_id.map(|v| v.to_string()))
            .fetch_all(&self.pool).await?;
        let mut memories = Vec::with_capacity(rows.len());
        let mut payloads = std::collections::HashMap::new();
        for row in rows {
            let id_text: String = row.try_get("memory_id")?;
            let id = Uuid::parse_str(&id_text).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            let source_kind: String = row.try_get("source_kind")?;
            let vector_json: String = row.try_get("qoin_vector_json")?;
            let vector: QoinVector =
                serde_json::from_str(&vector_json).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            if vector.model_version != request.query.model_version {
                continue;
            }
            let tags_json: String = row.try_get("tags_json")?;
            let tags: BTreeSet<String> =
                serde_json::from_str(&tags_json).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            let deps_json: String = row.try_get("dependency_ids_json")?;
            let deps_vec: Vec<Uuid> =
                serde_json::from_str(&deps_json).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            let dependencies = deps_vec.into_iter().collect::<BTreeSet<_>>();
            let value: String = row.try_get("value_payload_json")?;
            let outcome: f32 = row.try_get("outcome_score")?;
            let evidence: f32 = row.try_get("evidence_score")?;
            let sequence: i64 = row.try_get("source_event_sequence")?;
            payloads.insert(id, (value, sequence));
            memories.push(AttentionMemory {
                memory_id: id,
                source_kind,
                key: vector,
                value: id.to_string(),
                outcome_score: outcome,
                evidence_score: evidence,
                source_event_sequence: sequence,
                tags,
                dependency_ids: dependencies,
            });
        }
        let query = AttentionQuery {
            query: request.query,
            heads: request.heads,
            tags: request.tags,
            dependency_ids: request.dependency_ids,
        };
        let ranked =
            qkv_attention(&query, &memories).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let selection = pareto_select(&ranked, &request.pareto)
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let session_id = Uuid::new_v4();
        let initial_ids = selection
            .initial
            .iter()
            .map(|s| s.memory_id)
            .collect::<Vec<_>>();
        sqlx::query(
            "INSERT INTO agent_memory_sessions (session_id, workspace_id, agent_id, task_id, memory_epoch_id, initial_memory_ids_json, retrieved_memory_ids_json, created_at, project_id) VALUES (?, ?, ?, ?, ?, ?, '[]', ?, ?)"
        ).bind(session_id.to_string()).bind(request.workspace_id.to_string())
            .bind(request.agent_id.to_string()).bind(request.task_id.map(|v| v.to_string()))
            .bind(epoch.id.to_string()).bind(serde_json::to_string(&initial_ids).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
            .bind(Utc::now().to_rfc3339()).bind(request.project_id.map(|v| v.to_string())).execute(&self.pool).await?;
        let initial = selection
            .initial
            .iter()
            .filter_map(|score| {
                payloads
                    .get(&score.memory_id)
                    .map(|(payload, sequence)| HandoverMemory {
                        memory_id: score.memory_id,
                        source_kind: memories
                            .iter()
                            .find(|memory| memory.memory_id == score.memory_id)
                            .map(|memory| memory.source_kind.clone())
                            .unwrap_or_else(|| "memory_entry".into()),
                        source_event_sequence: *sequence,
                        payload_json: payload.clone(),
                        attention_score: score.total,
                    })
            })
            .collect();
        Ok(HandoverContext {
            session_id,
            epoch,
            initial,
            deferred_count: selection.deferred.len(),
            achieved_coverage: selection.achieved_coverage,
            budget_exhausted: selection.budget_exhausted,
        })
    }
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

impl MemoryEpochCoordinator {
    /// Fetch additional context from the agent's pinned epoch. Results are
    /// recorded in a separate append-only table and never rewrite initial
    /// context or the global memory snapshot.
    pub async fn retrieve_progressive(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        session_id: Uuid,
        request: ProgressiveRetrievalRequest,
    ) -> Result<ProgressiveRetrieval, sqlx::Error> {
        request
            .query
            .validate()
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let session = sqlx::query(
            "SELECT memory_epoch_id, task_id, project_id FROM agent_memory_sessions WHERE session_id = ? AND workspace_id = ? AND agent_id = ?"
        ).bind(session_id.to_string()).bind(workspace_id.to_string()).bind(agent_id.to_string())
            .fetch_optional(&self.pool).await?.ok_or(sqlx::Error::RowNotFound)?;
        let epoch_id: String = session.try_get("memory_epoch_id")?;
        let task_id: Option<String> = session.try_get("task_id")?;
        let project_id: Option<String> = session.try_get("project_id")?;
        let rows = sqlx::query(
            "SELECT e.memory_id, e.source_kind, e.qoin_vector_json, e.value_payload_json, e.tags_json, e.dependency_ids_json, e.outcome_score, e.evidence_score, e.source_event_sequence FROM memory_epoch_items e JOIN memory_vector_index live ON live.memory_id = e.memory_id AND live.status = 'approved' AND live.workspace_id = e.workspace_id AND live.source_kind = e.source_kind AND live.source_event_sequence = e.source_event_sequence AND live.visibility = e.visibility AND live.task_id IS e.task_id AND live.project_id IS e.project_id AND live.owner_agent_id IS e.owner_agent_id WHERE e.epoch_id = ? AND e.workspace_id = ? AND (e.visibility = 'workspace_shared' OR (e.visibility = 'agent_private' AND e.owner_agent_id = ?) OR (e.visibility = 'task_shared' AND e.task_id = ?) OR (e.visibility = 'project_shared' AND e.project_id = ?)) AND NOT EXISTS (SELECT 1 FROM agent_memory_sessions s, json_each(s.initial_memory_ids_json) j WHERE s.session_id = ? AND j.value = e.memory_id) AND NOT EXISTS (SELECT 1 FROM agent_memory_session_retrievals r WHERE r.session_id = ? AND r.memory_id = e.memory_id) ORDER BY e.source_event_sequence DESC"
        ).bind(&epoch_id).bind(workspace_id.to_string()).bind(agent_id.to_string())
            .bind(task_id).bind(project_id).bind(session_id.to_string()).bind(session_id.to_string())
            .fetch_all(&self.pool).await?;
        let mut candidates = Vec::with_capacity(rows.len());
        let mut payloads = std::collections::HashMap::new();
        for row in rows {
            let id_text: String = row.try_get("memory_id")?;
            let id = Uuid::parse_str(&id_text).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            let source_kind: String = row.try_get("source_kind")?;
            let vector_json: String = row.try_get("qoin_vector_json")?;
            let vector: QoinVector =
                serde_json::from_str(&vector_json).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            if vector.model_version != request.query.model_version {
                continue;
            }
            let tags_json: String = row.try_get("tags_json")?;
            let tags: BTreeSet<String> =
                serde_json::from_str(&tags_json).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            let deps_json: String = row.try_get("dependency_ids_json")?;
            let dependencies: Vec<Uuid> =
                serde_json::from_str(&deps_json).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            let payload: String = row.try_get("value_payload_json")?;
            let outcome: f32 = row.try_get("outcome_score")?;
            let evidence: f32 = row.try_get("evidence_score")?;
            let sequence: i64 = row.try_get("source_event_sequence")?;
            payloads.insert(id, (payload, sequence));
            candidates.push(AttentionMemory {
                memory_id: id,
                source_kind,
                key: vector,
                value: id.to_string(),
                outcome_score: outcome,
                evidence_score: evidence,
                source_event_sequence: sequence,
                tags,
                dependency_ids: dependencies.into_iter().collect(),
            });
        }
        let ranked = qkv_attention(
            &AttentionQuery {
                query: request.query,
                heads: request.heads,
                tags: request.tags,
                dependency_ids: request.dependency_ids,
            },
            &candidates,
        )
        .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        let limit = request.limit.max(1);
        let remaining_candidates = ranked.len().saturating_sub(limit);
        let selected = ranked.into_iter().take(limit).collect::<Vec<_>>();
        let mut memories = Vec::with_capacity(selected.len());
        for score in selected {
            if let Some((payload, sequence)) = payloads.get(&score.memory_id) {
                sqlx::query("INSERT OR IGNORE INTO agent_memory_session_retrievals (session_id, memory_id, retrieved_at) VALUES (?, ?, ?)")
                    .bind(session_id.to_string()).bind(score.memory_id.to_string())
                    .bind(Utc::now().to_rfc3339()).execute(&self.pool).await?;
                memories.push(HandoverMemory {
                    memory_id: score.memory_id,
                    source_kind: candidates
                        .iter()
                        .find(|memory| memory.memory_id == score.memory_id)
                        .map(|memory| memory.source_kind.clone())
                        .unwrap_or_else(|| "memory_entry".into()),
                    source_event_sequence: *sequence,
                    payload_json: payload.clone(),
                    attention_score: score.total,
                });
            }
        }
        Ok(ProgressiveRetrieval {
            session_id,
            memories,
            remaining_candidates,
        })
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;
    use crate::{
        chat_memory::{ChatMemoryStore, CreateMemoryEntry},
        storage::{SqliteStorage, Storage},
    };

    #[tokio::test]
    async fn hourly_epoch_pins_pareto_handover_and_progressive_context() {
        let storage = SqliteStorage::connect_in_memory().await.unwrap();
        let account = storage
            .ensure_firebase_user("axon-memory-test", "epoch-user")
            .await
            .unwrap();
        let chats: ChatMemoryStore = storage.chat_memory_store();
        let chat = chats
            .create_chat(
                account.workspace.id,
                account.user_id,
                "test",
                "Memory".into(),
            )
            .await
            .unwrap();
        let first = chats
            .create_memory_entry(
                account.workspace.id,
                chat.id,
                "test",
                CreateMemoryEntry {
                    entry_type: "decision".into(),
                    text: "Use immutable event snapshots.".into(),
                    reason: None,
                    source_message_id: None,
                },
            )
            .await
            .unwrap()
            .unwrap();
        let second = chats
            .create_memory_entry(
                account.workspace.id,
                chat.id,
                "test",
                CreateMemoryEntry {
                    entry_type: "fact".into(),
                    text: "A secondary historical detail.".into(),
                    reason: None,
                    source_message_id: None,
                },
            )
            .await
            .unwrap()
            .unwrap();
        for entry in [&first, &second] {
            chats
                .mutate_memory_entry(
                    account.workspace.id,
                    chat.id,
                    entry.id,
                    "test",
                    "approve",
                    None,
                )
                .await
                .unwrap()
                .unwrap();
        }
        let coordinator = storage.memory_epoch_coordinator();
        for (entry, vector) in [
            (&first, vec![1.0, 0.0, 1.0, 0.0]),
            (&second, vec![-1.0, 0.0, -1.0, 0.0]),
        ] {
            coordinator
                .index_approved_memory(IndexMemoryInput {
                    workspace_id: account.workspace.id,
                    chat_id: chat.id,
                    memory_id: entry.id,
                    task_id: None,
                    project_id: None,
                    owner_agent_id: None,
                    visibility: "workspace_shared".into(),
                    vector: QoinVector {
                        values: vector,
                        model_version: "qoin-v1".into(),
                    },
                    tags: BTreeSet::new(),
                    dependency_ids: BTreeSet::new(),
                    outcome_score: if entry.id == first.id { 0.9 } else { 0.0 },
                    evidence_score: if entry.id == first.id { 0.9 } else { 0.0 },
                })
                .await
                .unwrap();
        }
        assert_eq!(coordinator.publish_due_epochs().await.unwrap(), 1);
        // Re-indexing after publication must not rewrite the already-published
        // epoch. New agents still read the frozen vector until the next epoch.
        coordinator
            .index_approved_memory(IndexMemoryInput {
                workspace_id: account.workspace.id,
                chat_id: chat.id,
                memory_id: first.id,
                task_id: None,
                project_id: None,
                owner_agent_id: None,
                visibility: "workspace_shared".into(),
                vector: QoinVector {
                    values: vec![-1.0, 0.0, -1.0, 0.0],
                    model_version: "qoin-v1".into(),
                },
                tags: BTreeSet::new(),
                dependency_ids: BTreeSet::new(),
                outcome_score: 0.0,
                evidence_score: 0.0,
            })
            .await
            .unwrap();
        let agent_id = Uuid::new_v4();
        let handover = coordinator
            .prepare_handover(HandoverRequest {
                workspace_id: account.workspace.id,
                agent_id,
                task_id: None,
                project_id: None,
                query: QoinVector {
                    values: vec![1.0, 0.0, 1.0, 0.0],
                    model_version: "qoin-v1".into(),
                },
                heads: 2,
                tags: BTreeSet::new(),
                dependency_ids: BTreeSet::new(),
                pareto: ParetoPolicy::default(),
            })
            .await
            .unwrap();
        assert_eq!(handover.initial.len(), 1);
        assert_eq!(handover.initial[0].memory_id, first.id);
        assert_eq!(handover.deferred_count, 1);
        assert!(!handover.budget_exhausted);

        let progressive = coordinator
            .retrieve_progressive(
                account.workspace.id,
                agent_id,
                handover.session_id,
                ProgressiveRetrievalRequest {
                    query: QoinVector {
                        values: vec![1.0, 0.0, 1.0, 0.0],
                        model_version: "qoin-v1".into(),
                    },
                    heads: 2,
                    tags: BTreeSet::new(),
                    dependency_ids: BTreeSet::new(),
                    limit: 5,
                },
            )
            .await
            .unwrap();
        assert_eq!(progressive.memories.len(), 1);
        assert_eq!(progressive.memories[0].memory_id, second.id);
        assert_eq!(progressive.remaining_candidates, 0);
        assert_eq!(coordinator.publish_due_epochs().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn proposed_memory_cannot_enter_the_qoin_index() {
        let storage = SqliteStorage::connect_in_memory().await.unwrap();
        let account = storage
            .ensure_firebase_user("axon-memory-test", "proposed-user")
            .await
            .unwrap();
        let chats = storage.chat_memory_store();
        let chat = chats
            .create_chat(
                account.workspace.id,
                account.user_id,
                "test",
                "Proposed".into(),
            )
            .await
            .unwrap();
        let entry = chats
            .create_memory_entry(
                account.workspace.id,
                chat.id,
                "test",
                CreateMemoryEntry {
                    entry_type: "note".into(),
                    text: "Not approved yet.".into(),
                    reason: None,
                    source_message_id: None,
                },
            )
            .await
            .unwrap()
            .unwrap();
        let result = storage
            .memory_epoch_coordinator()
            .index_approved_memory(IndexMemoryInput {
                workspace_id: account.workspace.id,
                chat_id: chat.id,
                memory_id: entry.id,
                task_id: None,
                project_id: None,
                owner_agent_id: None,
                visibility: "workspace_shared".into(),
                vector: QoinVector {
                    values: vec![1.0, 0.0],
                    model_version: "qoin-v1".into(),
                },
                tags: BTreeSet::new(),
                dependency_ids: BTreeSet::new(),
                outcome_score: 0.5,
                evidence_score: 0.5,
            })
            .await;
        assert!(result.is_err());
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct IndexChatMessageInput {
    pub workspace_id: Uuid,
    pub chat_id: Uuid,
    pub message_id: Uuid,
    pub vector: QoinVector,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
    pub evidence_score: f32,
}
impl MemoryEpochCoordinator {
    /// Index an original chat message. The message row remains authoritative;
    /// the JSON value is a retrieval hydration copy with a stable source ID.
    pub async fn index_chat_message(
        &self,
        input: IndexChatMessageInput,
    ) -> Result<(), sqlx::Error> {
        input
            .vector
            .validate()
            .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
        if !input.evidence_score.is_finite() || !(0.0..=1.0).contains(&input.evidence_score) {
            return Err(sqlx::Error::Protocol(
                "invalid chat-message evidence score".into(),
            ));
        }
        let row = sqlx::query(
            "SELECT m.role, m.content, m.created_at FROM chat_messages m JOIN chats c ON c.id = m.chat_id WHERE c.workspace_id = ? AND m.chat_id = ? AND m.id = ?"
        ).bind(input.workspace_id.to_string()).bind(input.chat_id.to_string())
            .bind(input.message_id.to_string()).fetch_optional(&self.pool).await?
            .ok_or(sqlx::Error::RowNotFound)?;
        let role: String = row.try_get("role")?;
        let content: String = row.try_get("content")?;
        let created_at: String = row.try_get("created_at")?;
        let payload = serde_json::json!({
            "id": input.message_id, "chat_id": input.chat_id, "role": role,
            "content": content, "created_at": created_at, "source_kind": "chat_message"
        })
        .to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO memory_vector_index (memory_id, workspace_id, chat_id, task_id, project_id, owner_agent_id, visibility, status, qoin_vector_json, key_metadata_json, value_payload_json, tags_json, dependency_ids_json, outcome_score, evidence_score, source_event_sequence, model_version, indexed_at, source_kind) VALUES (?, ?, ?, NULL, NULL, NULL, 'workspace_shared', 'approved', ?, ?, ?, ?, ?, 0.5, ?, 0, ?, ?, 'chat_message') ON CONFLICT(memory_id) DO UPDATE SET workspace_id=excluded.workspace_id, chat_id=excluded.chat_id, task_id=NULL, project_id=NULL, owner_agent_id=NULL, visibility='workspace_shared', status='approved', qoin_vector_json=excluded.qoin_vector_json, key_metadata_json=excluded.key_metadata_json, value_payload_json=excluded.value_payload_json, tags_json=excluded.tags_json, dependency_ids_json=excluded.dependency_ids_json, outcome_score=0.5, evidence_score=excluded.evidence_score, source_event_sequence=0, model_version=excluded.model_version, indexed_at=excluded.indexed_at, source_kind='chat_message'"
        ).bind(input.message_id.to_string()).bind(input.workspace_id.to_string())
            .bind(input.chat_id.to_string())
            .bind(serde_json::to_string(&input.vector).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
            .bind(serde_json::json!({"tags": &input.tags, "dependencies": &input.dependency_ids}).to_string())
            .bind(payload)
            .bind(serde_json::to_string(&input.tags).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
            .bind(serde_json::to_string(&input.dependency_ids).map_err(|e| sqlx::Error::Encode(Box::new(e)))?)
            .bind(input.evidence_score).bind(input.vector.model_version).bind(now)
            .execute(&self.pool).await?;
        Ok(())
    }
}

#[cfg(test)]
mod chat_index_tests {
    use super::*;
    use crate::{
        chat_memory::CreateMessage,
        storage::{SqliteStorage, Storage},
    };

    #[tokio::test]
    async fn original_chat_messages_are_snapshotted_and_retrievable() {
        let storage = SqliteStorage::connect_in_memory().await.unwrap();
        let account = storage
            .ensure_firebase_user("axon-chat-index-test", "chat-index-user")
            .await
            .unwrap();
        let chats = storage.chat_memory_store();
        let chat = chats
            .create_chat(
                account.workspace.id,
                account.user_id,
                "test",
                "Raw history".into(),
            )
            .await
            .unwrap();
        let message = chats
            .append_message(
                account.workspace.id,
                chat.id,
                "test",
                CreateMessage {
                    role: "user".into(),
                    content: "The deployment failed after the migration.".into(),
                    answered_by: None,
                },
            )
            .await
            .unwrap()
            .unwrap();
        let coordinator = storage.memory_epoch_coordinator();
        coordinator
            .index_chat_message(IndexChatMessageInput {
                workspace_id: account.workspace.id,
                chat_id: chat.id,
                message_id: message.id,
                vector: QoinVector {
                    values: vec![1.0, 0.0],
                    model_version: "qoin-chat-v1".into(),
                },
                tags: BTreeSet::from(["deployment".to_owned()]),
                dependency_ids: BTreeSet::new(),
                evidence_score: 1.0,
            })
            .await
            .unwrap();
        assert_eq!(coordinator.publish_due_epochs().await.unwrap(), 1);
        let handover = coordinator
            .prepare_handover(HandoverRequest {
                workspace_id: account.workspace.id,
                agent_id: Uuid::new_v4(),
                task_id: None,
                project_id: None,
                query: QoinVector {
                    values: vec![1.0, 0.0],
                    model_version: "qoin-chat-v1".into(),
                },
                heads: 1,
                tags: BTreeSet::from(["deployment".to_owned()]),
                dependency_ids: BTreeSet::new(),
                pareto: ParetoPolicy::default(),
            })
            .await
            .unwrap();
        assert_eq!(handover.initial.len(), 1);
        assert_eq!(handover.initial[0].memory_id, message.id);
        assert_eq!(handover.initial[0].source_kind, "chat_message");
        assert!(handover.initial[0].payload_json.contains("migration"));
    }
}
