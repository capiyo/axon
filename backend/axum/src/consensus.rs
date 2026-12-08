//! Geometric consensus over broadcast outputs.
//!
//! When several runtimes each produce an output for the same task node and more
//! than one passes independent verification, this module orders the *already
//! verified* candidates by how close each embedding sits to the group centroid.
//! It never accepts or rejects work: the independent checker stays the only
//! gate. Pure and deterministic; callers must embed all candidates with the
//! same model version.

use crate::chat_geometry::math::{cosine_similarity, normalized_centroid};
use uuid::Uuid;

/// Fewer than three candidates cannot define a meaningful centre: with two,
/// both are equidistant from their centroid.
pub const MIN_CONSENSUS_CANDIDATES: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct ConsensusCandidate {
    pub id: Uuid,
    pub vector: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CandidateScore {
    pub id: Uuid,
    pub centroid_similarity: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConsensusReport {
    /// One score per candidate, in input order.
    pub scores: Vec<CandidateScore>,
    /// The candidate closest to the centroid. Ties go to the earliest input.
    pub preferred: Uuid,
    /// Candidates whose centroid similarity is below the threshold.
    pub outliers: Vec<Uuid>,
}

/// Returns `None` when consensus cannot be computed (too few candidates,
/// mismatched or non-finite vectors, zero-norm vectors or centroid). Callers
/// must then fall back to their existing selection rule.
pub fn analyze(candidates: &[ConsensusCandidate], outlier_threshold: f64) -> Option<ConsensusReport> {
    if candidates.len() < MIN_CONSENSUS_CANDIDATES || !outlier_threshold.is_finite() {
        return None;
    }
    let vectors: Vec<Vec<f32>> = candidates.iter().map(|c| c.vector.clone()).collect();
    let centroid = normalized_centroid(&vectors).ok()?;
    let mut scores = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let similarity = cosine_similarity(&candidate.vector, &centroid)?;
        scores.push(CandidateScore { id: candidate.id, centroid_similarity: similarity });
    }
    let mut best = 0usize;
    for (index, score) in scores.iter().enumerate() {
        if score.centroid_similarity > scores[best].centroid_similarity {
            best = index;
        }
    }
    let outliers = scores
        .iter()
        .filter(|score| score.centroid_similarity < outlier_threshold)
        .map(|score| score.id)
        .collect();
    Some(ConsensusReport { preferred: scores[best].id, scores, outliers })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(vector: Vec<f32>) -> ConsensusCandidate {
        ConsensusCandidate { id: Uuid::new_v4(), vector }
    }

    #[test]
    fn agreeing_candidates_prefer_the_most_central_and_flag_no_outliers() {
        let a = candidate(vec![1.0, 0.0, 0.0]);
        let b = candidate(vec![0.9, 0.1, 0.0]);
        let c = candidate(vec![0.8, 0.2, 0.0]);
        let report = analyze(&[a.clone(), b.clone(), c.clone()], 0.5).expect("report");
        assert_eq!(report.preferred, b.id);
        assert!(report.outliers.is_empty());
        assert_eq!(report.scores.len(), 3);
    }

    #[test]
    fn a_single_outlier_is_flagged_and_never_preferred() {
        let a = candidate(vec![1.0, 0.0, 0.0]);
        let b = candidate(vec![0.95, 0.05, 0.0]);
        let c = candidate(vec![0.9, 0.1, 0.0]);
        let odd = candidate(vec![0.0, 0.0, 1.0]);
        let report = analyze(&[a, b, c, odd.clone()], 0.5).expect("report");
        assert_eq!(report.outliers, vec![odd.id]);
        assert_ne!(report.preferred, odd.id);
    }

    #[test]
    fn total_disagreement_flags_everyone_but_still_names_a_candidate() {
        let a = candidate(vec![1.0, 0.0, 0.0]);
        let b = candidate(vec![0.0, 1.0, 0.0]);
        let c = candidate(vec![0.0, 0.0, 1.0]);
        let report = analyze(&[a.clone(), b.clone(), c.clone()], 0.9).expect("report");
        assert_eq!(report.outliers.len(), 3);
        // Equidistant: the earliest input wins deterministically.
        assert_eq!(report.preferred, a.id);
    }

    #[test]
    fn fewer_than_three_candidates_yield_no_report() {
        let a = candidate(vec![1.0, 0.0]);
        let b = candidate(vec![0.0, 1.0]);
        assert!(analyze(&[a.clone()], 0.5).is_none());
        assert!(analyze(&[a, b], 0.5).is_none());
    }

    #[test]
    fn mismatched_dimensions_and_bad_values_yield_no_report() {
        let a = candidate(vec![1.0, 0.0]);
        let b = candidate(vec![1.0, 0.0, 0.0]);
        let c = candidate(vec![0.0, 1.0]);
        assert!(analyze(&[a.clone(), b, c.clone()], 0.5).is_none());
        let nan = candidate(vec![f32::NAN, 0.0]);
        assert!(analyze(&[a.clone(), nan, c.clone()], 0.5).is_none());
        let zero = candidate(vec![0.0, 0.0]);
        assert!(analyze(&[a, zero, c], 0.5).is_none());
    }

    #[test]
    fn non_finite_threshold_is_rejected() {
        let a = candidate(vec![1.0, 0.0]);
        let b = candidate(vec![0.9, 0.1]);
        let c = candidate(vec![0.8, 0.2]);
        assert!(analyze(&[a, b, c], f64::NAN).is_none());
    }
}
