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
    fn multi_head_attention_ranks_matching_keys() {
        let id = Uuid::new_v4();
        let query = AttentionQuery {
            query: q(vec![1.0, 0.0, 1.0, 0.0]),
            heads: 2,
            tags: BTreeSet::new(),
            dependency_ids: BTreeSet::new(),
        };
        let ranked = qkv_attention(
            &query,
            &[
                memory(Uuid::new_v4(), vec![0.0, 1.0, 0.0, 1.0], 1.0),
                memory(id, vec![1.0, 0.0, 1.0, 0.0], 0.8),
            ],
        )
        .unwrap();
        assert_eq!(ranked[0].memory_id, id);
    }
    #[test]
    fn session_centroid_alignment_changes_qkv_ranking() {
        let relevant = Uuid::new_v4();
        let unrelated = Uuid::new_v4();
        let query = AttentionQuery {
            query: q(vec![1.0, 0.0]),
            heads: 1,
            tags: BTreeSet::new(),
            dependency_ids: BTreeSet::new(),
        };
        let memories = vec![
            memory(relevant, vec![1.0, 0.0], 0.5),
            memory(unrelated, vec![1.0, 0.0], 0.5),
        ];
        let centroids = std::collections::HashMap::from([
            (relevant, q(vec![1.0, 0.0])),
            (unrelated, q(vec![-1.0, 0.0])),
        ]);
        let ranked = qkv_attention_with_session_centroids(&query, &memories, &centroids, 0.20).unwrap();
        assert_eq!(ranked[0].memory_id, relevant);
        assert!(ranked[0].total > ranked[1].total);
    }

    #[test]
    fn centroid_attention_rejects_model_or_dimension_mismatch() {
        let id = Uuid::new_v4();
        let query = AttentionQuery {
            query: q(vec![1.0, 0.0]),
            heads: 1,
            tags: BTreeSet::new(),
            dependency_ids: BTreeSet::new(),
        };
        let memories = vec![memory(id, vec![1.0, 0.0], 0.5)];
        let mut wrong_version = q(vec![1.0, 0.0]);
        wrong_version.model_version = "another-model".into();
        let centroids = std::collections::HashMap::from([(id, wrong_version)]);
        assert_eq!(
            qkv_attention_with_session_centroids(&query, &memories, &centroids, 0.20).unwrap_err(),
            AttentionError::InvalidVector
        );
    }

    #[test]
    fn attention_rejects_vectors_from_different_qoin_model_versions() {
        let mut historical = memory(Uuid::new_v4(), vec![1.0, 0.0, 1.0, 0.0], 0.8);
        historical.key.model_version = "edge-map-v0".into();
        let query = AttentionQuery {
            query: q(vec![1.0, 0.0, 1.0, 0.0]),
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
    fn relevant_attention_does_not_collapse_among_one_thousand_candidates() {
        let relevant_id = Uuid::new_v4();
        let query = AttentionQuery {
            query: q(vec![1.0, 0.0]),
            heads: 1,
            tags: BTreeSet::new(),
            dependency_ids: BTreeSet::new(),
        };
        let mut candidates = Vec::with_capacity(1_000);
        candidates.push(memory(relevant_id, vec![1.0, 0.0], 0.0));
        for _ in 1..1_000 {
            // A highly successful but semantically orthogonal memory must not
            // win solely because the candidate softmax was diluted by corpus size.
            candidates.push(memory(Uuid::new_v4(), vec![0.0, 1.0], 1.0));
        }
        let ranked = qkv_attention(&query, &candidates).unwrap();
        assert_eq!(ranked[0].memory_id, relevant_id);
        assert!((ranked[0].attention - 1.0).abs() < 1e-12);
        assert_eq!(ranked.len(), 1_000);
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

