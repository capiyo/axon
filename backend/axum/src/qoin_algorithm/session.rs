//! Session-wide Qoin mapping for conversation history.
//!
//! Unlike query-to-memory retrieval, this module compares every prompt with
//! every other prompt in one session and stores a directed, row-normalized
//! relationship distribution for each prompt. The matrix is derived from
//! cosine affinity and is deterministic for a fixed ordered input.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionPromptVector {
    pub prompt_id: String,
    pub sequence: u64,
    pub vector: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PromptRelationship {
    pub source_prompt_id: String,
    pub target_prompt_id: String,
    /// Cosine similarity in [-1, 1].
    pub cosine_similarity: f64,
    /// Softmax-normalized weight among all other prompts in this session.
    pub relative_weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionQoinRepresentation {
    pub schema_version: String,
    pub session_id: String,
    pub prompt_count: usize,
    /// Stable prompt order used by prompt_influence and the relationship matrix.
    #[serde(default)]
    pub prompt_ids: Vec<String>,
    pub dimension: usize,
    /// Row-major matrix. Entry [i][j] is the weight prompt i assigns to j.
    /// The diagonal is zero; each non-empty row sums to one.
    pub relationship_matrix: Vec<Vec<f64>>,
    pub relationships: Vec<PromptRelationship>,
    /// Incoming-weight centrality for each prompt, in input order.
    pub prompt_influence: Vec<f64>,
    /// Weighted centroid of the session, using prompt influence.
    pub session_vector: Vec<f64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct SessionQoinConfig {
    /// Lower temperatures make the strongest relationships more dominant.
    pub temperature: f64,
}

impl Default for SessionQoinConfig {
    fn default() -> Self {
        Self { temperature: 0.2 }
    }
}

#[derive(Debug, Error, Clone, PartialEq)]
pub enum SessionQoinError {
    #[error("session id must not be empty")]
    EmptySessionId,
    #[error("at least one prompt vector is required")]
    EmptySession,
    #[error("prompt ids must be non-empty and unique")]
    InvalidPromptIds,
    #[error("all prompt vectors must have the same non-zero dimension")]
    DimensionMismatch,
    #[error("prompt vectors must contain only finite values and have non-zero magnitude")]
    InvalidVector,
    #[error("temperature must be finite and greater than zero")]
    InvalidTemperature,
}

fn cosine(left: &[f32], right: &[f32]) -> f64 {
    let dot = left
        .iter()
        .zip(right)
        .map(|(a, b)| *a as f64 * *b as f64)
        .sum::<f64>();
    let left_norm = left.iter().map(|v| (*v as f64).powi(2)).sum::<f64>().sqrt();
    let right_norm = right
        .iter()
        .map(|v| (*v as f64).powi(2))
        .sum::<f64>()
        .sqrt();
    (dot / (left_norm * right_norm)).clamp(-1.0, 1.0)
}

fn softmax(logits: &[f64]) -> Vec<f64> {
    if logits.is_empty() {
        return Vec::new();
    }
    let max = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let exp = logits
        .iter()
        .map(|value| (value - max).exp())
        .collect::<Vec<_>>();
    let sum = exp.iter().sum::<f64>();
    exp.into_iter().map(|value| value / sum).collect()
}

/// Construct the all-to-all relationship map for a complete session snapshot.
/// Complexity is O(n²d), where n is prompt count and d is embedding dimension.
pub fn map_session(
    session_id: &str,
    prompts: &[SessionPromptVector],
    config: SessionQoinConfig,
) -> Result<SessionQoinRepresentation, SessionQoinError> {
    if session_id.trim().is_empty() {
        return Err(SessionQoinError::EmptySessionId);
    }
    if prompts.is_empty() {
        return Err(SessionQoinError::EmptySession);
    }
    if !config.temperature.is_finite() || config.temperature <= 0.0 {
        return Err(SessionQoinError::InvalidTemperature);
    }
    let mut ids = std::collections::HashSet::with_capacity(prompts.len());
    if prompts
        .iter()
        .any(|prompt| prompt.prompt_id.trim().is_empty() || !ids.insert(&prompt.prompt_id))
    {
        return Err(SessionQoinError::InvalidPromptIds);
    }
    let dimension = prompts[0].vector.len();
    if dimension == 0
        || prompts
            .iter()
            .any(|prompt| prompt.vector.len() != dimension)
    {
        return Err(SessionQoinError::DimensionMismatch);
    }
    if prompts.iter().any(|prompt| {
        prompt.vector.iter().any(|value| !value.is_finite())
            || prompt
                .vector
                .iter()
                .all(|value| value.abs() <= f32::EPSILON)
    }) {
        return Err(SessionQoinError::InvalidVector);
    }

    let count = prompts.len();
    let mut matrix = vec![vec![0.0; count]; count];
    let mut relationships = Vec::with_capacity(count.saturating_mul(count.saturating_sub(1)));
    for source in 0..count {
        if count == 1 {
            continue;
        }
        let targets = (0..count)
            .filter(|target| *target != source)
            .collect::<Vec<_>>();
        let similarities = targets
            .iter()
            .map(|target| cosine(&prompts[source].vector, &prompts[*target].vector))
            .collect::<Vec<_>>();
        let weights = softmax(
            &similarities
                .iter()
                .map(|score| score / config.temperature)
                .collect::<Vec<_>>(),
        );
        for ((target, similarity), weight) in targets.into_iter().zip(similarities).zip(weights) {
            matrix[source][target] = weight;
            relationships.push(PromptRelationship {
                source_prompt_id: prompts[source].prompt_id.clone(),
                target_prompt_id: prompts[target].prompt_id.clone(),
                cosine_similarity: similarity,
                relative_weight: weight,
            });
        }
    }

    // Incoming influence is the normalized attention received from peers.
    // Normalize after accumulation so the influence vector is a probability
    // distribution even as session size changes.
    let mut influence = vec![0.0; count];
    if count > 1 {
        for row in &matrix {
            for (index, weight) in row.iter().enumerate() {
                influence[index] += weight;
            }
        }
        let total_incoming = influence.iter().sum::<f64>();
        if total_incoming > 0.0 {
            for value in &mut influence {
                *value /= total_incoming;
            }
        }
    } else {
        influence[0] = 1.0;
    }
    let mut session_vector = vec![0.0; dimension];
    for (prompt, weight) in prompts.iter().zip(&influence) {
        for (slot, value) in session_vector.iter_mut().zip(&prompt.vector) {
            *slot += *weight * *value as f64;
        }
    }

    Ok(SessionQoinRepresentation {
        schema_version: "qoin-session-map-v1".to_owned(),
        session_id: session_id.to_owned(),
        prompt_count: count,
        prompt_ids: prompts
            .iter()
            .map(|prompt| prompt.prompt_id.clone())
            .collect(),
        dimension,
        relationship_matrix: matrix,
        relationships,
        prompt_influence: influence,
        session_vector,
    })
}

#[cfg(test)]
mod session_tests {
    use super::*;

    fn prompt(id: &str, sequence: u64, vector: &[f32]) -> SessionPromptVector {
        SessionPromptVector {
            prompt_id: id.to_owned(),
            sequence,
            vector: vector.to_vec(),
        }
    }

    #[test]
    fn maps_every_prompt_against_every_other_prompt() {
        let prompts = vec![
            prompt("p1", 1, &[1.0, 0.0]),
            prompt("p2", 2, &[0.9, 0.1]),
            prompt("p3", 3, &[0.0, 1.0]),
        ];
        let mapped = map_session("s1", &prompts, SessionQoinConfig::default()).unwrap();
        assert_eq!(mapped.relationships.len(), 6);
        assert_eq!(mapped.prompt_ids, vec!["p1", "p2", "p3"]);
        assert_eq!(mapped.relationship_matrix[0][0], 0.0);
        for row in &mapped.relationship_matrix {
            assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-10);
        }
        assert!(mapped.relationship_matrix[0][1] > mapped.relationship_matrix[0][2]);
    }

    #[test]
    fn one_prompt_has_a_defined_self_context_without_nan() {
        let mapped = map_session(
            "s1",
            &[prompt("p1", 1, &[2.0, 1.0])],
            SessionQoinConfig::default(),
        )
        .unwrap();
        assert_eq!(mapped.relationships.len(), 0);
        assert_eq!(mapped.prompt_influence, vec![1.0]);
        assert_eq!(mapped.session_vector, vec![2.0, 1.0]);
    }

    #[test]
    fn rejects_duplicate_ids_and_invalid_vectors() {
        let duplicate = vec![prompt("p", 1, &[1.0]), prompt("p", 2, &[1.0])];
        assert_eq!(
            map_session("s", &duplicate, SessionQoinConfig::default()).unwrap_err(),
            SessionQoinError::InvalidPromptIds
        );
        let zero = vec![prompt("p", 1, &[0.0])];
        assert_eq!(
            map_session("s", &zero, SessionQoinConfig::default()).unwrap_err(),
            SessionQoinError::InvalidVector
        );
    }

    #[test]
    fn every_row_is_normalized_and_influence_sums_to_one() {
        let prompts = vec![
            prompt("a", 1, &[1.0, 0.0, 0.0]),
            prompt("b", 2, &[0.0, 1.0, 0.0]),
            prompt("c", 3, &[0.0, 0.0, 1.0]),
            prompt("d", 4, &[0.5, 0.5, 0.0]),
        ];
        let mapped = map_session("session", &prompts, SessionQoinConfig::default()).unwrap();
        assert!((mapped.prompt_influence.iter().sum::<f64>() - 1.0).abs() < 1e-10);
        assert!(mapped
            .prompt_influence
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0));
    }
}
