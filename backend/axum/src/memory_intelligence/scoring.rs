// Deterministic vector retrieval and historical reconstruction primitives.
//
// The immutable event log remains the source of truth. Vectors are a
// searchable index, never the only surviving representation of a memory.
// Encryption belongs at the storage/KMS boundary; no custom cipher is used.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub const QOIN_MEMORY_SCORING_VERSION: &str = "axon-qoin-memory-v3";
pub const LEGACY_QOIN_MEMORY_SCORING_VERSION: &str = "axon-qoin-memory-v1";

fn default_feedback_weight() -> f64 {
    0.25
}

fn default_qkv_attention_weight() -> f64 {
    0.20
}

fn default_geometry_neighbour_weight() -> f64 {
    0.10
}

fn default_geometry_neighbour_max_boost() -> f64 {
    0.08
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QoinScoringWeights {
    pub semantic: f64,
    pub context: f64,
    pub dependency: f64,
    pub outcome: f64,
    pub failure: f64,
    pub evidence: f64,
    pub recency: f64,
    pub tags: f64,
}

impl Default for QoinScoringWeights {
    fn default() -> Self {
        Self {
            semantic: 0.30,
            context: 0.15,
            dependency: 0.18,
            outcome: 0.10,
            failure: 0.12,
            evidence: 0.10,
            recency: 0.05,
            tags: 0.08,
        }
    }
}

impl QoinScoringWeights {
    fn total(&self) -> f64 {
        self.semantic
            + self.context
            + self.dependency
            + self.outcome
            + self.failure
            + self.evidence
            + self.recency
            + self.tags
    }

    fn validate(&self) -> bool {
        let values = [
            self.semantic,
            self.context,
            self.dependency,
            self.outcome,
            self.failure,
            self.evidence,
            self.recency,
            self.tags,
        ];
        values
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0)
            && self.total().is_finite()
            && self.total() > 0.0
    }
}

/// Versioned, serializable scoring policy. Returning this policy with each
/// retrieval result makes the ranking reproducible and reviewable.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QoinScoringConfig {
    pub version: String,
    pub weights: QoinScoringWeights,
    pub relevant_threshold: f64,
    pub conditional_threshold: f64,
    pub recency_half_life_days: f64,
    pub strong_failure_signal_threshold: f64,
    pub strong_semantic_similarity_threshold: f64,
    pub weak_evidence_threshold: f64,
    #[serde(default = "default_feedback_weight")]
    pub feedback_weight: f64,
    /// Share of the final retrieval score contributed by normalized QKV rank.
    #[serde(default = "default_qkv_attention_weight")]
    pub qkv_attention_weight: f64,
    /// Weight applied to similarity-weighted neighbouring-chat relevance.
    #[serde(default = "default_geometry_neighbour_weight")]
    pub geometry_neighbour_weight: f64,
    /// Hard upper bound for the additive neighbouring-chat boost.
    #[serde(default = "default_geometry_neighbour_max_boost")]
    pub geometry_neighbour_max_boost: f64,
}

impl Default for QoinScoringConfig {
    fn default() -> Self {
        Self {
            version: QOIN_MEMORY_SCORING_VERSION.into(),
            weights: QoinScoringWeights::default(),
            relevant_threshold: 0.72,
            conditional_threshold: 0.42,
            recency_half_life_days: 30.0,
            strong_failure_signal_threshold: 0.65,
            strong_semantic_similarity_threshold: 0.75,
            weak_evidence_threshold: 0.25,
            feedback_weight: default_feedback_weight(),
            qkv_attention_weight: default_qkv_attention_weight(),
            geometry_neighbour_weight: default_geometry_neighbour_weight(),
            geometry_neighbour_max_boost: default_geometry_neighbour_max_boost(),
        }
    }
}

impl QoinScoringConfig {
    /// Stable identifier for the complete scoring policy, not just its label.
    /// Immutable epochs store this value so changing weights without bumping
    /// the human-readable version cannot silently alter a pinned session.
    pub fn effective_version(&self) -> String {
        let material = format!(
            "{}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}|{:016x}",
            self.version,
            self.weights.semantic.to_bits(),
            self.weights.context.to_bits(),
            self.weights.dependency.to_bits(),
            self.weights.outcome.to_bits(),
            self.weights.failure.to_bits(),
            self.weights.evidence.to_bits(),
            self.weights.recency.to_bits(),
            self.weights.tags.to_bits(),
            self.relevant_threshold.to_bits(),
            self.conditional_threshold.to_bits(),
            self.recency_half_life_days.to_bits(),
            self.strong_failure_signal_threshold.to_bits(),
        );
        let material = format!(
            "{material}|{:016x}|{:016x}",
            self.strong_semantic_similarity_threshold.to_bits(),
            self.weak_evidence_threshold.to_bits(),
        );
        let material = format!(
            "{material}|{:016x}|{:016x}",
            self.feedback_weight.to_bits(),
            self.qkv_attention_weight.to_bits(),
        );
        let material = format!(
            "{material}|{:016x}|{:016x}",
            self.geometry_neighbour_weight.to_bits(),
            self.geometry_neighbour_max_boost.to_bits(),
        );
        let digest = Sha256::digest(material.as_bytes());
        format!("{}:{digest:x}", self.version)
    }

    pub fn validate(&self) -> Result<(), VectorError> {
        let thresholds = [
            self.relevant_threshold,
            self.conditional_threshold,
            self.strong_failure_signal_threshold,
            self.strong_semantic_similarity_threshold,
            self.weak_evidence_threshold,
            self.feedback_weight,
            self.qkv_attention_weight,
            self.geometry_neighbour_weight,
            self.geometry_neighbour_max_boost,
        ];
        if self.version.trim().is_empty()
            || self.version.len() > 80
            || !self.weights.validate()
            || thresholds
                .iter()
                .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            || self.conditional_threshold > self.relevant_threshold
            || !self.recency_half_life_days.is_finite()
            || self.recency_half_life_days <= 0.0
        {
            return Err(VectorError::InvalidScoringConfig);
        }
        Ok(())
    }

    /// Load the two geometry-scoring controls without changing other policy defaults.
    /// Invalid values fail closed instead of silently changing the ranking policy.
    pub fn from_environment() -> Result<Self, VectorError> {
        fn read_weight(name: &str) -> Result<Option<f64>, VectorError> {
            match std::env::var(name) {
                Ok(value) => value.parse::<f64>().map(Some)
                    .map_err(|_| VectorError::InvalidScoringConfig),
                Err(std::env::VarError::NotPresent) => Ok(None),
                Err(std::env::VarError::NotUnicode(_)) => Err(VectorError::InvalidScoringConfig),
            }
        }

        let mut config = Self::default();
        if let Some(value) = read_weight("FUTURE_QOIN_GEOMETRY_NEIGHBOUR_WEIGHT")? {
            config.geometry_neighbour_weight = value;
        }
        if let Some(value) = read_weight("FUTURE_QOIN_GEOMETRY_NEIGHBOUR_MAX_BOOST")? {
            config.geometry_neighbour_max_boost = value;
        }
        config.validate()?;
        Ok(config)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryVisibility {
    AgentPrivate,
    TaskShared,
    ProjectShared,
    WorkspaceShared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Proposed,
    Approved,
    Rejected,
    Superseded,
    Deleted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryVector {
    /// Embedding supplied by a configured embedding provider or Qoin adapter.
    pub semantic: Vec<f32>,
    /// Explicit normalized decision dimensions in [0, 1].
    pub context: f32,
    pub outcome: f32,
    pub failure: f32,
    pub evidence: f32,
}

impl MemoryVector {
    pub fn validate(&self) -> Result<(), VectorError> {
        if self.semantic.iter().any(|v| !v.is_finite()) {
            return Err(VectorError::NonFiniteComponent);
        }
        for value in [self.context, self.outcome, self.failure, self.evidence] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(VectorError::DimensionOutOfRange);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum VectorError {
    #[error("vector contains a non-finite component")]
    NonFiniteComponent,
    #[error("vector component is outside its supported range")]
    DimensionOutOfRange,
    #[error("vector dimensions do not match the configured model")]
    DimensionMismatch,
    #[error("Qoin scoring configuration is invalid")]
    InvalidScoringConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexedMemory {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub chat_id: Uuid,
    pub task_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub owner_agent_id: Option<Uuid>,
    pub visibility: MemoryVisibility,
    pub status: MemoryStatus,
    pub vector: MemoryVector,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
    pub outcome_labels: BTreeSet<String>,
    pub source_event_ids: Vec<Uuid>,
    pub created_at_unix: i64,
    pub superseded_by: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryQuery {
    pub workspace_id: Uuid,
    pub requester_agent_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub semantic: Vec<f32>,
    pub context: f32,
    pub outcome: f32,
    pub failure: f32,
    pub evidence: f32,
    pub now_unix: i64,
    pub tags: BTreeSet<String>,
    pub dependency_ids: BTreeSet<Uuid>,
    pub outcome_labels: BTreeSet<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub semantic: f64,
    pub context: f64,
    pub dependency: f64,
    pub outcome: f64,
    pub failure: f64,
    pub evidence: f64,
    pub recency: f64,
    pub tags: f64,
    #[serde(default)]
    pub qkv_attention: f64,
    pub total: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelevanceClass {
    Relevant,
    ConditionallyRelevant,
    Irrelevant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedMemory {
    pub memory_id: Uuid,
    pub score: ScoreBreakdown,
    pub classification: RelevanceClass,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetrievalResult {
    pub candidates_examined: usize,
    pub excluded_by_scope_or_status: usize,
    pub scoring_config: QoinScoringConfig,
    pub ranked: Vec<RankedMemory>,
}

/// Rank only approved, visible memories in the requested workspace. A semantic
/// vector is optional, but if present its dimensionality must match the query.
pub fn retrieve_memories(
    query: &MemoryQuery,
    memories: &[IndexedMemory],
) -> Result<RetrievalResult, VectorError> {
    retrieve_memories_with_config(query, memories, &QoinScoringConfig::default())
}

pub fn retrieve_memories_with_config(
    query: &MemoryQuery,
    memories: &[IndexedMemory],
    config: &QoinScoringConfig,
) -> Result<RetrievalResult, VectorError> {
    config.validate()?;
    if query.semantic.iter().any(|v| !v.is_finite()) {
        return Err(VectorError::NonFiniteComponent);
    }
    for value in [query.context, query.outcome, query.failure, query.evidence] {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(VectorError::DimensionOutOfRange);
        }
    }
    let mut ranked = Vec::new();
    let mut excluded = 0;
    for memory in memories {
        if memory.workspace_id != query.workspace_id
            || memory.status != MemoryStatus::Approved
            || memory.superseded_by.is_some()
            || !visible_to(memory, query)
        {
            excluded += 1;
            continue;
        }
        memory.vector.validate()?;
        if !query.semantic.is_empty()
            && !memory.vector.semantic.is_empty()
            && query.semantic.len() != memory.vector.semantic.len()
        {
            return Err(VectorError::DimensionMismatch);
        }
        let score = score_memory(query, memory, config);
        let classification = if score.total >= config.relevant_threshold {
            RelevanceClass::Relevant
        } else if score.total >= config.conditional_threshold {
            RelevanceClass::ConditionallyRelevant
        } else {
            RelevanceClass::Irrelevant
        };
        let mut reasons = Vec::new();
        if score.dependency > 0.0 {
            reasons.push("shares an explicit task or artifact dependency".into());
        }
        if score.failure >= config.strong_failure_signal_threshold {
            reasons.push("contains a closely matching failure signal".into());
        }
        if score.semantic >= config.strong_semantic_similarity_threshold {
            reasons.push("has strong semantic-vector similarity".into());
        }
        if score.evidence < config.weak_evidence_threshold {
            reasons.push("historical evidence is weak".into());
        }
        ranked.push(RankedMemory {
            memory_id: memory.id,
            score,
            classification,
            reasons,
        });
    }
    ranked.sort_by(|a, b| {
        b.score
            .total
            .total_cmp(&a.score.total)
            .then_with(|| a.memory_id.as_bytes().cmp(b.memory_id.as_bytes()))
    });
    ranked.truncate(query.limit.max(1));
    Ok(RetrievalResult {
        candidates_examined: memories.len(),
        excluded_by_scope_or_status: excluded,
        scoring_config: config.clone(),
        ranked,
    })
}

/// One directed projection of an undirected chat-geometry edge. All scope fields
/// are checked again at ranking time; a caller cannot accidentally mix partitions.
#[derive(Debug, Clone, PartialEq)]
pub struct GeometryNeighbourEdge {
    pub workspace_id: Uuid,
    pub owner_id: Uuid,
    pub model_version: String,
    pub source_chat_id: Uuid,
    pub target_chat_id: Uuid,
    pub similarity: f64,
}

/// Compute bounded relevance boosts from already-ranked neighbouring chats.
/// Lexical feature-hashing spaces are explicitly excluded from graph propagation.
pub fn geometry_neighbour_boosts(
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
    candidate_chat_scores: &BTreeMap<Uuid, f64>,
    edges: &[GeometryNeighbourEdge],
    config: &QoinScoringConfig,
) -> Result<BTreeMap<Uuid, f64>, VectorError> {
    config.validate()?;
    if model_version == crate::memory_vector_provider::LEXICAL_MEMORY_VECTOR_VERSION
        || model_version.starts_with("lexical:")
        || model_version.starts_with("qoin-algorithm-memory-")
    {
        return Ok(BTreeMap::new());
    }
    if config.geometry_neighbour_weight == 0.0 || config.geometry_neighbour_max_boost == 0.0 {
        return Ok(BTreeMap::new());
    }
    if candidate_chat_scores.values().any(|score| !score.is_finite() || !(0.0..=1.0).contains(score)) {
        return Err(VectorError::DimensionOutOfRange);
    }

    let mut weighted = BTreeMap::<Uuid, (f64, f64)>::new();
    for edge in edges {
        if edge.workspace_id != workspace_id
            || edge.owner_id != owner_id
            || edge.model_version != model_version
        {
            continue;
        }
        if !edge.similarity.is_finite() || !(0.0..=1.0).contains(&edge.similarity) {
            return Err(VectorError::DimensionOutOfRange);
        }
        if edge.source_chat_id == edge.target_chat_id {
            continue;
        }
        if let Some(source_score) = candidate_chat_scores.get(&edge.source_chat_id) {
            let entry = weighted.entry(edge.target_chat_id).or_insert((0.0, 0.0));
            entry.0 += edge.similarity * source_score;
            entry.1 += edge.similarity;
        }
        if let Some(target_score) = candidate_chat_scores.get(&edge.target_chat_id) {
            let entry = weighted.entry(edge.source_chat_id).or_insert((0.0, 0.0));
            entry.0 += edge.similarity * target_score;
            entry.1 += edge.similarity;
        }
    }

    Ok(weighted.into_iter().filter_map(|(chat_id, (sum, weight))| {
        (weight > 0.0).then_some((
            chat_id,
            (config.geometry_neighbour_weight * (sum / weight))
                .clamp(0.0, config.geometry_neighbour_max_boost),
        ))
    }).collect())
}

/// Blend normalized multi-head QKV relevance into Qoin's weighted memory score.
/// Attention scores are percentile ranks in [0, 1], avoiding softmax dilution
/// as the candidate corpus grows.
pub fn apply_qkv_attention(
    result: &mut RetrievalResult,
    attention_scores: &BTreeMap<Uuid, f64>,
    limit: usize,
) -> Result<(), VectorError> {
    let weight = result.scoring_config.qkv_attention_weight;
    if !weight.is_finite() || !(0.0..=1.0).contains(&weight) {
        return Err(VectorError::InvalidScoringConfig);
    }
    for ranked in &mut result.ranked {
        let attention = attention_scores
            .get(&ranked.memory_id)
            .copied()
            .unwrap_or(0.0);
        if !attention.is_finite() || !(0.0..=1.0).contains(&attention) {
            return Err(VectorError::DimensionOutOfRange);
        }
        ranked.score.qkv_attention = attention;
        ranked.score.total =
            (1.0 - weight) * ranked.score.total + weight * attention;
        ranked.classification = if ranked.score.total >= result.scoring_config.relevant_threshold {
            RelevanceClass::Relevant
        } else if ranked.score.total >= result.scoring_config.conditional_threshold {
            RelevanceClass::ConditionallyRelevant
        } else {
            RelevanceClass::Irrelevant
        };
        if attention >= 0.80 {
            ranked
                .reasons
                .push("QKV multi-head attention ranked this memory among the strongest contextual matches.".into());
        }
    }
    result.ranked.sort_by(|left, right| {
        right
            .score
            .total
            .total_cmp(&left.score.total)
            .then_with(|| left.memory_id.as_bytes().cmp(right.memory_id.as_bytes()))
    });
    result.ranked.truncate(limit.max(1));
    Ok(())
}

fn visible_to(memory: &IndexedMemory, query: &MemoryQuery) -> bool {
    match memory.visibility {
        MemoryVisibility::AgentPrivate => {
            memory.owner_agent_id.is_some() && memory.owner_agent_id == query.requester_agent_id
        }
        MemoryVisibility::TaskShared => memory.task_id.is_some() && memory.task_id == query.task_id,
        MemoryVisibility::ProjectShared => {
            memory.project_id.is_some() && memory.project_id == query.project_id
        }
        MemoryVisibility::WorkspaceShared => true,
    }
}

fn score_memory(
    query: &MemoryQuery,
    memory: &IndexedMemory,
    config: &QoinScoringConfig,
) -> ScoreBreakdown {
    let semantic = cosine_similarity(&query.semantic, &memory.vector.semantic);
    let context = 1.0 - (query.context as f64 - memory.vector.context as f64).abs();
    let dependency = overlap(&query.dependency_ids, &memory.dependency_ids);
    let outcome = if query.outcome_labels.is_empty() {
        1.0 - (query.outcome as f64 - memory.vector.outcome as f64).abs()
    } else {
        overlap(&query.outcome_labels, &memory.outcome_labels)
    };
    let failure = 1.0 - (query.failure as f64 - memory.vector.failure as f64).abs();
    let evidence = memory.vector.evidence as f64 * query.evidence as f64;
    let age_days = query.now_unix.saturating_sub(memory.created_at_unix).max(0) as f64 / 86_400.0;
    let recency = (1.0 / (1.0 + age_days / config.recency_half_life_days)).clamp(0.0, 1.0);
    let tags = overlap(&query.tags, &memory.tags);
    let weights = &config.weights;
    let total = (weights.semantic * semantic
        + weights.context * context
        + weights.dependency * dependency
        + weights.outcome * outcome
        + weights.failure * failure
        + weights.evidence * evidence
        + weights.recency * recency
        + weights.tags * tags)
        / weights.total();
    ScoreBreakdown {
        semantic,
        context,
        dependency,
        outcome,
        failure,
        evidence,
        recency,
        tags,
        qkv_attention: 0.0,
        total,
    }
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let dot: f64 = a.iter().zip(b).map(|(x, y)| *x as f64 * *y as f64).sum();
    let na = a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    let nb = b.iter().map(|x| (*x as f64).powi(2)).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    ((dot / (na * nb) + 1.0) * 0.5).clamp(0.0, 1.0)
}

fn overlap<T: Ord>(a: &BTreeSet<T>, b: &BTreeSet<T>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    a.intersection(b).count() as f64 / a.union(b).count() as f64
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalState {
    pub text: String,
    pub status: MemoryStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoricalAction {
    Created,
    Approved,
    Edited,
    Rejected,
    Superseded,
    Deleted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoricalEvent {
    pub sequence: u64,
    pub event_id: Uuid,
    pub memory_id: Uuid,
    pub action: HistoricalAction,
    /// Full event snapshot, not a lossy summary.
    pub snapshot: HistoricalState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconstructionReport {
    pub reconstructed: BTreeMap<Uuid, HistoricalState>,
    pub event_count: usize,
    pub issues: Vec<String>,
    pub matches_expected: Option<bool>,
}

/// Redraw a historical state by replaying immutable snapshots. Gaps are not
/// fabricated; invalid transitions are reported and excluded from the result.
pub fn reconstruct_history(
    events: &[HistoricalEvent],
    expected: Option<&BTreeMap<Uuid, HistoricalState>>,
) -> ReconstructionReport {
    let mut ordered = events.to_vec();
    ordered.sort_by_key(|event| event.sequence);
    let mut issues = Vec::new();
    let mut state = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut seen_event_ids = BTreeSet::new();
    for event in &ordered {
        if !seen_event_ids.insert(event.event_id) {
            issues.push(format!("duplicate event id {}", event.event_id));
            continue;
        }
        if !seen.insert(event.sequence) {
            issues.push(format!("duplicate event sequence {}", event.sequence));
            continue;
        }
        let exists = state.contains_key(&event.memory_id);
        let valid = match event.action {
            HistoricalAction::Created => !exists && event.snapshot.status == MemoryStatus::Proposed,
            HistoricalAction::Approved => exists && event.snapshot.status == MemoryStatus::Approved,
            HistoricalAction::Edited => exists && event.snapshot.status == MemoryStatus::Proposed,
            HistoricalAction::Rejected => exists && event.snapshot.status == MemoryStatus::Rejected,
            HistoricalAction::Superseded => {
                exists && event.snapshot.status == MemoryStatus::Superseded
            }
            HistoricalAction::Deleted => exists && event.snapshot.status == MemoryStatus::Deleted,
        };
        if !valid {
            issues.push(format!(
                "invalid {:?} transition for memory {}",
                event.action, event.memory_id
            ));
            continue;
        }
        state.insert(event.memory_id, event.snapshot.clone());
    }
    let matches_expected = expected.map(|expected_state| {
        let matches = &state == expected_state;
        if !matches {
            issues.push("reconstructed state differs from independently expected state".into());
        }
        matches
    });
    ReconstructionReport {
        reconstructed: state,
        event_count: ordered.len(),
        issues,
        matches_expected,
    }
}

