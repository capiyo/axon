#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod scoring_config_tests {
    use super::*;

    #[test]
    fn default_scoring_policy_is_valid_and_reproducible() {
        let policy = QoinScoringConfig::default();
        assert!(policy.validate().is_ok());
        assert_eq!(policy.version, QOIN_MEMORY_SCORING_VERSION);
        assert!((policy.weights.total() - 1.08).abs() < 1e-12);
    }

    #[test]
    fn effective_policy_version_changes_when_any_scoring_parameter_changes() {
        let baseline = QoinScoringConfig::default();
        let same = QoinScoringConfig::default();
        assert_eq!(baseline.effective_version(), same.effective_version());

        let mut changed_weight = baseline.clone();
        changed_weight.weights.semantic += 0.01;
        assert_ne!(
            baseline.effective_version(),
            changed_weight.effective_version()
        );

        let mut changed_threshold = baseline.clone();
        changed_threshold.relevant_threshold += 0.01;
        assert_ne!(
            baseline.effective_version(),
            changed_threshold.effective_version()
        );

        let mut changed_feedback_weight = baseline.clone();
        changed_feedback_weight.feedback_weight = 0.75;
        assert_ne!(
            baseline.effective_version(),
            changed_feedback_weight.effective_version()
        );

        let mut changed_qkv_weight = baseline.clone();
        changed_qkv_weight.qkv_attention_weight = 0.35;
        assert_ne!(
            baseline.effective_version(),
            changed_qkv_weight.effective_version()
        );
    }

    #[test]
    fn legacy_scoring_config_defaults_feedback_weight_without_breaking_deserialization() {
        let mut value = serde_json::to_value(QoinScoringConfig::default()).unwrap();
        value.as_object_mut().unwrap().remove("feedback_weight");
        value.as_object_mut().unwrap().remove("qkv_attention_weight");
        let parsed: QoinScoringConfig = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.feedback_weight, 0.25);
        assert_eq!(parsed.qkv_attention_weight, 0.20);
        assert_eq!(parsed.geometry_neighbour_weight, 0.10);
        assert_eq!(parsed.geometry_neighbour_max_boost, 0.08);
        assert!(parsed.validate().is_ok());
    }

    #[test]
    fn invalid_weights_and_thresholds_are_rejected() {
        let mut policy = QoinScoringConfig::default();
        policy.weights.semantic = f64::NAN;
        assert_eq!(policy.validate(), Err(VectorError::InvalidScoringConfig));

        let mut policy = QoinScoringConfig::default();
        policy.conditional_threshold = 0.9;
        assert_eq!(policy.validate(), Err(VectorError::InvalidScoringConfig));

        let mut policy = QoinScoringConfig::default();
        policy.feedback_weight = 1.1;
        assert_eq!(policy.validate(), Err(VectorError::InvalidScoringConfig));

        let mut policy = QoinScoringConfig::default();
        policy.qkv_attention_weight = 1.1;
        assert_eq!(policy.validate(), Err(VectorError::InvalidScoringConfig));
    }

    #[test]
    fn weights_are_normalized_by_their_sum() {
        let mut policy = QoinScoringConfig::default();
        policy.weights = QoinScoringWeights {
            semantic: 3.0,
            context: 1.5,
            dependency: 1.8,
            outcome: 1.0,
            failure: 1.2,
            evidence: 1.0,
            recency: 0.5,
            tags: 0.8,
        };
        assert!(policy.validate().is_ok());
        assert!((policy.weights.total() - 10.8).abs() < f64::EPSILON);
    }
}



#[cfg(test)]
mod geometry_neighbour_scoring_tests {
    use super::*;

    #[test]
    fn similarity_weighted_neighbours_receive_only_a_bounded_boost() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let source = Uuid::new_v4();
        let neighbour = Uuid::new_v4();
        let scores = BTreeMap::from([(source, 0.9)]);
        let edges = vec![GeometryNeighbourEdge {
            workspace_id: workspace,
            owner_id: owner,
            model_version: "openai-compatible:embed-v1".into(),
            source_chat_id: source,
            target_chat_id: neighbour,
            similarity: 0.8,
        }];
        let config = QoinScoringConfig {
            geometry_neighbour_weight: 0.5,
            geometry_neighbour_max_boost: 0.08,
            ..QoinScoringConfig::default()
        };
        let boosts = geometry_neighbour_boosts(
            workspace, owner, "openai-compatible:embed-v1", &scores, &edges, &config
        ).unwrap();
        assert_eq!(boosts.get(&neighbour), Some(&0.08));
    }

    #[test]
    fn lexical_vectors_never_propagate_neighbour_relevance() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let source = Uuid::new_v4();
        let neighbour = Uuid::new_v4();
        let scores = BTreeMap::from([(source, 1.0)]);
        let edges = vec![GeometryNeighbourEdge {
            workspace_id: workspace,
            owner_id: owner,
            model_version: crate::memory_vector_provider::LEXICAL_MEMORY_VECTOR_VERSION.into(),
            source_chat_id: source,
            target_chat_id: neighbour,
            similarity: 0.99,
        }];
        let boosts = geometry_neighbour_boosts(
            workspace, owner, crate::memory_vector_provider::LEXICAL_MEMORY_VECTOR_VERSION,
            &scores, &edges, &QoinScoringConfig::default()
        ).unwrap();
        assert!(boosts.is_empty());
    }

    #[test]
    fn neighbour_edges_cannot_cross_workspace_owner_or_model_version() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let source = Uuid::new_v4();
        let neighbour = Uuid::new_v4();
        let scores = BTreeMap::from([(source, 1.0)]);
        let edges = vec![
            GeometryNeighbourEdge {
                workspace_id: Uuid::new_v4(), owner_id: owner,
                model_version: "neural:v1".into(), source_chat_id: source,
                target_chat_id: neighbour, similarity: 1.0,
            },
            GeometryNeighbourEdge {
                workspace_id: workspace, owner_id: Uuid::new_v4(),
                model_version: "neural:v1".into(), source_chat_id: source,
                target_chat_id: neighbour, similarity: 1.0,
            },
            GeometryNeighbourEdge {
                workspace_id: workspace, owner_id: owner,
                model_version: "neural:v2".into(), source_chat_id: source,
                target_chat_id: neighbour, similarity: 1.0,
            },
        ];
        let boosts = geometry_neighbour_boosts(
            workspace, owner, "neural:v1", &scores, &edges, &QoinScoringConfig::default()
        ).unwrap();
        assert!(boosts.is_empty());
    }

    #[test]
    fn disabled_geometry_feature_preserves_the_base_ranking() {
        let workspace = Uuid::new_v4();
        let owner = Uuid::new_v4();
        let source = Uuid::new_v4();
        let neighbour = Uuid::new_v4();
        let scores = BTreeMap::from([(source, 0.7)]);
        let edges = vec![GeometryNeighbourEdge {
            workspace_id: workspace,
            owner_id: owner,
            model_version: "neural:v1".into(),
            source_chat_id: source,
            target_chat_id: neighbour,
            similarity: 0.95,
        }];
        let config = QoinScoringConfig {
            geometry_neighbour_weight: 0.0,
            geometry_neighbour_max_boost: 0.0,
            ..QoinScoringConfig::default()
        };
        let boosts = geometry_neighbour_boosts(
            workspace, owner, "neural:v1", &scores, &edges, &config
        ).unwrap();
        assert!(boosts.is_empty());

        let mut baseline = vec![(source, 0.42), (neighbour, 0.35)];
        let mut with_geometry = baseline.iter().map(|(chat_id, score)| {
            (*chat_id, *score + boosts.get(chat_id).copied().unwrap_or(0.0))
        }).collect::<Vec<_>>();
        let rank = |items: &mut Vec<(Uuid, f64)>| {
            items.sort_by(|left, right| {
                right.1.total_cmp(&left.1).then_with(|| left.0.cmp(&right.0))
            });
        };
        rank(&mut baseline);
        rank(&mut with_geometry);
        assert_eq!(with_geometry, baseline);
    }

    #[test]
    fn geometry_policy_values_are_part_of_the_scoring_hash() {
        let baseline = QoinScoringConfig::default();
        let mut changed = baseline.clone();
        changed.geometry_neighbour_weight += 0.01;
        assert_ne!(baseline.effective_version(), changed.effective_version());
        let mut changed = baseline.clone();
        changed.geometry_neighbour_max_boost += 0.01;
        assert_ne!(baseline.effective_version(), changed.effective_version());
    }
}
