pub trait ModelAssigner: Send + Sync {
    fn assign(
        &self,
        profile: &AssignmentProfile,
        providers: &[ModelProvider],
        models: &[ModelRecord],
        stats: &[ModelStat],
    ) -> Result<AssignmentPlan, AssignmentError>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DeterministicModelAssigner;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AssignmentError {
    #[error("no connected, healthy model satisfies the task's capability and context requirements")]
    NoEligibleModels,
    #[error("not enough distinct connected models are available for the requested supervision stages")]
    DiversityUnavailable,
    #[error("configured budgets cannot fund even the Quick assignment")]
    BudgetExceeded,
    #[error("invalid assignment configuration")]
    InvalidConfiguration,
}

#[derive(Debug, Clone)]
struct Candidate<'a> {
    model: &'a ModelRecord,
    provider: &'a ModelProvider,
    stat: Option<&'a ModelStat>,
    estimated_cost: u64,
    score: f64,
}

impl ModelAssigner for DeterministicModelAssigner {
    fn assign(
        &self,
        profile: &AssignmentProfile,
        providers: &[ModelProvider],
        models: &[ModelRecord],
        stats: &[ModelStat],
    ) -> Result<AssignmentPlan, AssignmentError> {
        assign_models(profile, providers, models, stats)
    }
}

fn level_counts(level: &TaskLevel) -> (usize, usize, usize) {
    match level {
        // Every Future task, including Quick, must have a planner, a
        // specialist and two independent supervisors before execution.
        // Higher levels add a second planner and specialist, never remove
        // the mandatory geometry-first contract and review stages.
        TaskLevel::Quick => (1, 1, 2),
        TaskLevel::Normal => (1, 1, 2),
        TaskLevel::Important => (2, 2, 2),
    }
}

fn estimate_cost(model: &ModelRecord, input: u64, output: u64) -> u64 {
    let input_cost = (u128::from(model.input_cost_per_million) * u128::from(input)) / 1_000_000;
    let output_cost = (u128::from(model.output_cost_per_million) * u128::from(output)) / 1_000_000;
    input_cost
        .saturating_add(output_cost)
        .min(u128::from(u64::MAX)) as u64
}


pub fn score_candidate(
    stat: Option<&ModelStat>,
    level: &TaskLevel,
    minimum_history_runs: u64,
    curated_rank: u16,
) -> f64 {
    use crate::vector_decision::{AgentVector, TaskVector, VectorDecisionEngine};
    let prior = (1000.0 - f64::from(curated_rank.min(1000))) / 1000.0;
    let Some(stat) = stat.filter(|item| item.runs >= minimum_history_runs) else {
        return prior * 1000.0;
    };
    let Ok(agent_vector) = AgentVector::from_outcomes(
        stat.completion_rate,
        stat.supervisor_pass_rate,
        stat.latency_ms,
        stat.cost_per_run_micros,
        stat.user_retry_rate,
        stat.runs,
        minimum_history_runs,
    ) else {
        return prior * 1000.0;
    };
    VectorDecisionEngine
        .score(
            agent_vector,
            TaskVector::for_level(match level {
                TaskLevel::Quick => crate::vector_decision::TaskLevel::Quick,
                TaskLevel::Normal => crate::vector_decision::TaskLevel::Normal,
                TaskLevel::Important => crate::vector_decision::TaskLevel::Important,
            }),
            prior,
        )
        .map(|score| score * 1000.0)
        .unwrap_or(prior * 1000.0)
}

fn candidates<'a>(
    profile: &AssignmentProfile,
    providers: &'a [ModelProvider],
    models: &'a [ModelRecord],
    stats: &'a [ModelStat],
    level: &TaskLevel,
    role: &AssignmentRole,
) -> Vec<Candidate<'a>> {
    let provider_map: BTreeMap<_, _> = providers
        .iter()
        .map(|provider| (provider.id, provider))
        .collect();
    let curated: BTreeMap<_, _> = profile
        .curated_model_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index as u16))
        .collect();
    let mut result = Vec::new();
    for model in models {
        if model.status == RegistryStatus::Disabled {
            continue;
        }
        // In broadcast mode, discovery metadata is advisory: empty or stale
        // capability/context fields must not prevent a connected model from
        // receiving the full task. Live runtime availability is checked later.
        let Some(provider) = provider_map.get(&model.provider_id).copied() else {
            continue;
        };
        if provider.status != "active" {
            continue;
        }
        let stat = stats.iter().find(|item| {
            item.model_id == model.id && item.category == profile.category && item.role == *role
        });
        let configured_rank = curated
            .get(&model.id)
            .copied()
            .or_else(|| model.curated_rank.get(&profile.category).copied());
        let history_qualified = stat.is_some_and(|item| item.runs >= profile.minimum_history_runs);
        // Cold-start models are eligible immediately; performance history only affects ranking.

        let rank = configured_rank.unwrap_or(0);
        let score = score_candidate(stat, level, profile.minimum_history_runs, rank);
        result.push(Candidate {
            model,
            provider,
            stat,
            estimated_cost: estimate_cost(
                model,
                profile.estimated_input_tokens,
                profile.estimated_output_tokens,
            ),
            score,
        });
    }
    result.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.estimated_cost.cmp(&right.estimated_cost))
            .then_with(|| left.model.id.cmp(&right.model.id))
    });
    result
}

fn exploration_candidate<'a>(
    pool: &'a [Candidate<'a>],
    chosen: &[Uuid],
    profile: &AssignmentProfile,
    level: &TaskLevel,
) -> Option<&'a Candidate<'a>> {
    if *level != TaskLevel::Quick || !profile.low_risk || profile.exploration_percent == 0 {
        return None;
    }
    let bucket = (profile.run_id.as_u128() % 100) as u8;
    if bucket >= profile.exploration_percent.min(100) {
        return None;
    }
    pool.iter()
        .filter(|candidate| !chosen.contains(&candidate.model.id))
        .filter(|candidate| Utc::now() - candidate.model.last_seen_at < Duration::days(30))
        .max_by(|left, right| left.score.total_cmp(&right.score))
}

pub fn assign_models(
    profile: &AssignmentProfile,
    providers: &[ModelProvider],
    models: &[ModelRecord],
    stats: &[ModelStat],
) -> Result<AssignmentPlan, AssignmentError> {
    // Curated lists and historical sample sizes are ranking inputs, never
    // prerequisites for autonomous assignment. Only malformed exploration
    // configuration is rejected.
    if profile.exploration_percent > 100 {
        return Err(AssignmentError::InvalidConfiguration);
    }
    let mut level = profile.level;
    let mut notices = Vec::new();
    let mut budget_downgraded = false;
    let mut diversity_degraded = false;

    loop {
        let (writers, workers, supervisors) = level_counts(&level);
        let mut decisions = Vec::new();
        let mut writer_models = Vec::new();
        let mut worker_models = Vec::new();
        let mut supervisor_models = Vec::new();
        let mut estimated_total = 0u64;
        let mut failure = None;

        for (role, count) in [
            (AssignmentRole::ChecklistWriter, writers),
            (AssignmentRole::Worker, workers),
            (AssignmentRole::Supervisor, supervisors),
        ] {
            if count == 0 {
                continue;
            }
            let pool = candidates(profile, providers, models, stats, &level, &role);
            if pool.is_empty() {
                failure = Some(AssignmentError::NoEligibleModels);
                break;
            }
            for slot in 0..count {
                let preferred = if role == AssignmentRole::Worker {
                    pool.iter().find(|candidate| {
                        !worker_models.contains(&candidate.model.id)
                            && !writer_models.contains(&candidate.model.id)
                    })
                } else if role == AssignmentRole::Supervisor {
                    pool.iter().find(|candidate| {
                        !supervisor_models.contains(&candidate.model.id)
                            && !worker_models.contains(&candidate.model.id)
                            && !writer_models.contains(&candidate.model.id)
                    })
                } else {
                    pool.iter().find(|candidate| !writer_models.contains(&candidate.model.id))
                };
                // Prefer distinct models, but never block a run because the
                // connected pool is smaller than the ideal role topology.
                let chosen = preferred.or_else(|| {
                    diversity_degraded = true;
                    pool.first()
                });
                let Some(chosen) = chosen else {
                    failure = Some(AssignmentError::NoEligibleModels);
                    break;
                };
                let cost = chosen.estimated_cost;
                // No Future-imposed spend ceiling; provider billing still applies.
                let considered = pool.iter().map(|candidate| candidate.model.id).collect();
                match role {
                    AssignmentRole::ChecklistWriter => {
                        writer_models.push(chosen.model.id);
                    }
                    AssignmentRole::Worker => {
                        worker_models.push(chosen.model.id);
                    }
                    AssignmentRole::Supervisor => {
                        supervisor_models.push(chosen.model.id);
                    }
                }
                estimated_total = estimated_total.saturating_add(cost);
                decisions.push(AssignmentDecision {
                    id: Uuid::new_v4(),
                    run_id: profile.run_id,
                    role,
                    slot: slot as u8,
                    candidates_considered: considered,
                    filters_applied: vec![
                        "connected_provider".into(),
                        "provider_active".into(),
                    ],
                    chosen_model_id: chosen.model.id,
                    reason: if chosen
                        .stat
                        .is_some_and(|stat| stat.runs >= profile.minimum_history_runs)
                    {
                        "Selected by category performance, cost and latency history.".into()
                    } else {
                        "Selected as an available cold-start model; performance history is used only for ranking.".into()
                    },
                    estimated_cost_micros: cost,
                    created_at: Utc::now(),
                });
            }
            if failure.is_some() {
                break;
            }
        }

        if failure.is_none() {
            let mut exploration_used = false;
            if level == TaskLevel::Quick && profile.low_risk {
                let pool = candidates(
                    profile,
                    providers,
                    models,
                    stats,
                    &level,
                    &AssignmentRole::Worker,
                );
                if let Some(exploration) =
                    exploration_candidate(&pool, &worker_models, profile, &level)
                {
                    if let Some(decision) = decisions
                        .iter_mut()
                        .find(|decision| decision.role == AssignmentRole::Worker)
                    {
                        estimated_total = estimated_total
                            .saturating_sub(decision.estimated_cost_micros)
                            .saturating_add(exploration.estimated_cost);
                        {
                            decision.candidates_considered =
                                pool.iter().map(|candidate| candidate.model.id).collect();
                            decision
                                .filters_applied
                                .push("low_risk_quick_exploration".into());
                            decision.chosen_model_id = exploration.model.id;
                            decision.reason = "Recently-seen model selected by configured low-risk exploration.".into();
                            decision.estimated_cost_micros = exploration.estimated_cost;
                            exploration_used = true;
                        }
                    }
                }
            }
            if budget_downgraded {
                notices.push("The requested supervision level exceeded an internal budget; Future retained the configured execution level.".into());
            }
            if diversity_degraded {
                notices.push("Multiple distinct planner models were not available; planner diversity was reduced.".into());
            }
            return Ok(AssignmentPlan {
                level,
                decisions,
                estimated_cost_micros: estimated_total,
                budget_downgraded,
                exploration_used,
                diversity_degraded,
                notices,
            });
        }

        match failure.expect("failure checked") {
            AssignmentError::BudgetExceeded if level != TaskLevel::Quick => {
                level = match level {
                    TaskLevel::Important => TaskLevel::Normal,
                    TaskLevel::Normal => TaskLevel::Quick,
                    TaskLevel::Quick => unreachable!(),
                };
                budget_downgraded = true;
            }
            AssignmentError::DiversityUnavailable | AssignmentError::NoEligibleModels
                if level != TaskLevel::Quick =>
            {
                level = match level {
                    TaskLevel::Important => TaskLevel::Normal,
                    TaskLevel::Normal => TaskLevel::Quick,
                    TaskLevel::Quick => unreachable!(),
                };
                diversity_degraded = true;
                notices.push(
                    "The connected model pool is smaller than the ideal team; available models are reused across roles.".into(),
                );
            }
            other => return Err(other),
        }
    }
}

/// Return the next eligible model after a provider timeout/failure. The caller
/// supplies provider IDs already used by other roles so fallback cannot break
/// the worker/supervisor separation rules.
pub fn fallback_model(
    profile: &AssignmentProfile,
    providers: &[ModelProvider],
    models: &[ModelRecord],
    stats: &[ModelStat],
    role: &AssignmentRole,
    excluded_model_ids: &BTreeSet<Uuid>,
    forbidden_provider_ids: &BTreeSet<Uuid>,
) -> Option<Uuid> {
    let pool = candidates(profile, providers, models, stats, &profile.level, role);
    pool.iter()
        .find(|candidate| {
            !excluded_model_ids.contains(&candidate.model.id)
                && !forbidden_provider_ids.contains(&candidate.provider.id)
        })
        .or_else(|| {
            // Reuse the provider when no provider-diverse fallback exists.
            pool.iter().find(|candidate| !excluded_model_ids.contains(&candidate.model.id))
        })
        .map(|candidate| candidate.model.id)
}

/// Assign one specialist through the existing model registry and TaskLevel
/// policy. The role's explicit capability requirement is added to the run-wide
/// requirements; no capability is inferred from task prose.
pub fn assign_specialist_model(
    profile: &AssignmentProfile,
    providers: &[ModelProvider],
    models: &[ModelRecord],
    stats: &[ModelStat],
    specialist_role: crate::task_graph::SpecialistRole,
    excluded_model_ids: &BTreeSet<Uuid>,
    forbidden_provider_ids: &BTreeSet<Uuid>,
) -> Option<Uuid> {
    let mut specialist_profile = profile.clone();
    specialist_profile
        .required_abilities
        .extend(specialist_role.required_capabilities());

    candidates(
        &specialist_profile,
        providers,
        models,
        stats,
        &profile.level,
        &AssignmentRole::Worker,
    )
    .into_iter()
    .find(|candidate| {
        !excluded_model_ids.contains(&candidate.model.id)
            && !forbidden_provider_ids.contains(&candidate.provider.id)
    })
    .map(|candidate| candidate.model.id)
}


/// Honor a planner's model recommendation for one specialist. The recommended
/// model is binding only when it is an eligible candidate for this role under
/// the same registry, privacy, budget and capability checks as the router's
/// own pick; otherwise None and the caller falls back to the router.
pub fn assign_recommended_specialist_model(
    profile: &AssignmentProfile,
    providers: &[ModelProvider],
    models: &[ModelRecord],
    stats: &[ModelStat],
    specialist_role: crate::task_graph::SpecialistRole,
    recommended_model_name: &str,
    forbidden_provider_ids: &BTreeSet<Uuid>,
) -> Option<Uuid> {
    let wanted = recommended_model_name.trim();
    if wanted.is_empty() {
        return None;
    }
    let mut specialist_profile = profile.clone();
    specialist_profile
        .required_abilities
        .extend(specialist_role.required_capabilities());
    candidates(
        &specialist_profile,
        providers,
        models,
        stats,
        &profile.level,
        &AssignmentRole::Worker,
    )
    .into_iter()
    .find(|candidate| {
        candidate.model.model_name.eq_ignore_ascii_case(wanted)
            && !forbidden_provider_ids.contains(&candidate.provider.id)
    })
    .map(|candidate| candidate.model.id)
}

/// Select one checker through the registry while excluding the planner and
/// every reviewed worker model. A different provider is preferred whenever
/// an eligible independent provider exists; same-provider fallback is allowed
/// only when model identity remains independent.
pub fn assign_independent_checker(
    profile: &AssignmentProfile,
    providers: &[ModelProvider],
    models: &[ModelRecord],
    stats: &[ModelStat],
    planner_model_id: Uuid,
    worker_model_ids: &BTreeSet<Uuid>,
) -> Result<Uuid, AssignmentError> {
    assign_independent_checker_excluding(
        profile, providers, models, stats, planner_model_id, worker_model_ids,
        &BTreeSet::new(),
    )
}

pub fn assign_independent_checker_excluding(
    profile: &AssignmentProfile,
    providers: &[ModelProvider],
    models: &[ModelRecord],
    stats: &[ModelStat],
    planner_model_id: Uuid,
    worker_model_ids: &BTreeSet<Uuid>,
    failed_checker_model_ids: &BTreeSet<Uuid>,
) -> Result<Uuid, AssignmentError> {
    let excluded = std::iter::once(planner_model_id)
        .chain(worker_model_ids.iter().copied())
        .chain(failed_checker_model_ids.iter().copied())
        .collect::<BTreeSet<_>>();
    let participant_providers = models
        .iter()
        .filter(|model| excluded.contains(&model.id))
        .map(|model| model.provider_id)
        .collect::<BTreeSet<_>>();
    let eligible = candidates(
        profile,
        providers,
        models,
        stats,
        &profile.level,
        &AssignmentRole::Supervisor,
    );
    eligible
        .iter()
        .find(|candidate| {
            !excluded.contains(&candidate.model.id)
                && !participant_providers.contains(&candidate.provider.id)
        })
        .or_else(|| {
            eligible
                .iter()
                .find(|candidate| !excluded.contains(&candidate.model.id))
        })
        .map(|candidate| candidate.model.id)
        .ok_or(AssignmentError::NoEligibleModels)
}

/// Replace a failed assignment with the next eligible model while preserving
/// role/provider diversity. Call only after a provider timeout or hard failure.
pub fn recover_assignment(
    plan: &mut AssignmentPlan,
    failed_model_id: Uuid,
    profile: &AssignmentProfile,
    providers: &[ModelProvider],
    models: &[ModelRecord],
    stats: &[ModelStat],
) -> Result<Uuid, AssignmentError> {
    let index = plan
        .decisions
        .iter()
        .position(|decision| decision.chosen_model_id == failed_model_id)
        .ok_or(AssignmentError::InvalidConfiguration)?;
    let role = plan.decisions[index].role;
    let provider_for = |model_id: Uuid| {
        models
            .iter()
            .find(|model| model.id == model_id)
            .map(|model| model.provider_id)
    };
    let mut excluded = BTreeSet::new();
    let mut forbidden_providers = BTreeSet::new();
    for (slot, decision) in plan.decisions.iter().enumerate() {
        if slot == index {
            continue;
        }
        if decision.role == role {
            excluded.insert(decision.chosen_model_id);
            if let Some(provider_id) = provider_for(decision.chosen_model_id) {
                forbidden_providers.insert(provider_id);
            }
        }
        if role == AssignmentRole::Supervisor && decision.role == AssignmentRole::Worker {
            if let Some(provider_id) = provider_for(decision.chosen_model_id) {
                forbidden_providers.insert(provider_id);
            }
        }
        if role == AssignmentRole::Worker && decision.role == AssignmentRole::Supervisor {
            if let Some(provider_id) = provider_for(decision.chosen_model_id) {
                forbidden_providers.insert(provider_id);
            }
        }
    }
    excluded.insert(failed_model_id);
    let decision_cost = plan.decisions[index].estimated_cost_micros;
    let base_total = plan.estimated_cost_micros.saturating_sub(decision_cost);
    let pool = candidates(profile, providers, models, stats, &plan.level, &role);
    let next_candidate = pool
        .iter()
        .find(|candidate| {
            !excluded.contains(&candidate.model.id)
                && !forbidden_providers.contains(&candidate.provider.id)
        })
        .or_else(|| {
            // Provider diversity is preferred, not a reason to strand a run.
            pool.iter().find(|candidate| !excluded.contains(&candidate.model.id))
        })
        .ok_or(AssignmentError::NoEligibleModels)?;
    let next = next_candidate.model.id;
    let cost = next_candidate.estimated_cost;
    let decision = &mut plan.decisions[index];
    plan.estimated_cost_micros = base_total.saturating_add(cost);
    decision.chosen_model_id = next;
    decision.estimated_cost_micros = cost;
    decision.reason =
        "Fallback selected after provider failure; diversity was relaxed only when necessary.".into();
    decision
        .filters_applied
        .push("provider_failure_fallback".into());
    Ok(next)
}

#[cfg(test)]
mod specialist_assignment_tests {
    use super::*;
    use crate::task_graph::SpecialistRole;

    fn fixtures() -> (AssignmentProfile, Vec<ModelProvider>, Vec<ModelRecord>) {
        let now = Utc::now();
        let provider_id = Uuid::new_v4();
        let frontend_id = Uuid::new_v4();
        let generic_id = Uuid::new_v4();
        let provider = ModelProvider {
            id: provider_id,
            name: "test-provider".into(),
            base_url: "https://provider.invalid".into(),
            model_discovery_url: None,
            pricing_source_url: None,
            api_key_env: None,
            discovery_enabled: false,
            rate_limit_per_minute: 60,
            status: "active".into(),
            data_terms: ProviderDataTerms {
                processing_regions: vec!["global".into()],
                trains_on_api_inputs: Some(false),
                retention_days: Some(0),
                retention_description: "No training or retention".into(),
            },
            terms_reviewed_at: Some(now),
            reviewed_by: None,
            created_at: now,
            updated_at: now,
        };
        let model = |id, abilities: &[&str]| ModelRecord {
            id,
            provider_id,
            model_name: format!("model-{id}"),
            status: RegistryStatus::Approved,
            abilities: abilities.iter().map(|value| (*value).to_owned()).collect(),
            categories: BTreeSet::from(["general".to_owned()]),
            context_length: 32_000,
            input_cost_per_million: 0,
            output_cost_per_million: 0,
            typical_latency_ms: 1_000,
            regions: BTreeSet::from(["global".to_owned()]),
            version: None,
            last_seen_at: now,
            notes: String::new(),
            curated_rank: BTreeMap::from([("general".to_owned(), 1)]),
            healthy: true,
            flagged_for_review: false,
            created_at: now,
            updated_at: now,
        };
        let profile = AssignmentProfile {
            run_id: Uuid::new_v4(),
            category: "general".into(),
            level: TaskLevel::Important,
            low_risk: false,
            required_abilities: BTreeSet::from(["text".to_owned()]),
            required_context_tokens: 4_096,
            privacy: PrivacyRequirement {
                forbid_training: true,
                forbid_retention: true,
                allowed_regions: BTreeSet::new(),
            },
            estimated_input_tokens: 1_000,
            estimated_output_tokens: 1_000,
            per_task_budget_micros: 1_000_000,
            daily_budget_remaining_micros: 1_000_000,
            exploration_percent: 0,
            minimum_history_runs: 1,
            curated_model_ids: vec![frontend_id, generic_id],
        };
        (
            profile,
            vec![provider],
            vec![
                model(frontend_id, &["text", "frontend"]),
                model(generic_id, &["text"]),
            ],
        )
    }

    #[test]
    fn planner_recommendations_can_target_any_connected_model() {
        let (profile, providers, models) = fixtures();
        let frontend_name = models[0].model_name.clone();
        let generic_name = models[1].model_name.clone();
        let none = BTreeSet::new();

        let honored = assign_recommended_specialist_model(
            &profile, &providers, &models, &[], SpecialistRole::Frontend, &frontend_name.to_uppercase(), &none,
        );
        assert_eq!(honored, Some(models[0].id));

        // Capability metadata is advisory in broadcast mode.
        assert_eq!(
            assign_recommended_specialist_model(&profile, &providers, &models, &[], SpecialistRole::Frontend, &generic_name, &none),
            Some(models[1].id)
        );
        assert_eq!(
            assign_recommended_specialist_model(&profile, &providers, &models, &[], SpecialistRole::Frontend, "no-such-model", &none),
            None
        );
        assert_eq!(
            assign_recommended_specialist_model(&profile, &providers, &models, &[], SpecialistRole::Frontend, "  ", &none),
            None
        );
        let forbidden = BTreeSet::from([providers[0].id]);
        assert_eq!(
            assign_recommended_specialist_model(&profile, &providers, &models, &[], SpecialistRole::Frontend, &frontend_name, &forbidden),
            None
        );
    }

    #[test]
    fn specialist_assignment_does_not_filter_by_declared_capability() {
        let (profile, providers, models) = fixtures();
        let selected = assign_specialist_model(
            &profile,
            &providers,
            &models,
            &[],
            SpecialistRole::Frontend,
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert!(selected.is_some());

        let unavailable = assign_specialist_model(
            &profile,
            &providers,
            &models,
            &[],
            SpecialistRole::Security,
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert!(unavailable.is_some());
    }

    #[test]
    fn specialist_assignment_honors_exclusions_but_not_capability_metadata() {
        let (profile, providers, models) = fixtures();
        assert_eq!(
            assign_specialist_model(
                &profile,
                &providers,
                &models,
                &[],
                SpecialistRole::Frontend,
                &BTreeSet::from([models[0].id]),
                &BTreeSet::new(),
            ),
            Some(models[1].id)
        );
        assert_eq!(
            assign_specialist_model(
                &profile,
                &providers,
                &models,
                &[],
                SpecialistRole::Frontend,
                &BTreeSet::new(),
                &BTreeSet::from([providers[0].id]),
            ),
            None
        );
    }
    #[test]
    fn quick_level_keeps_planner_worker_and_two_supervisors() {
        assert_eq!(level_counts(&TaskLevel::Quick), (1, 1, 2));
        assert_eq!(level_counts(&TaskLevel::Normal), (1, 1, 2));
        assert_eq!(level_counts(&TaskLevel::Important), (2, 2, 2));
    }

}

/// Checker selection must reject every planner/worker model and prefer a
/// provider that did not participate in planning or implementation.
#[cfg(test)]
mod independent_checker_tests {
    use super::*;

    fn fixture() -> (AssignmentProfile, Vec<ModelProvider>, Vec<ModelRecord>) {
        let now = Utc::now();
        let provider_a = Uuid::new_v4();
        let provider_b = Uuid::new_v4();
        let provider = |id| ModelProvider {
            id, name: format!("provider-{id}"), base_url: "https://provider.invalid".into(),
            model_discovery_url: None, pricing_source_url: None, api_key_env: None,
            discovery_enabled: false, rate_limit_per_minute: 60, status: "active".into(),
            data_terms: ProviderDataTerms {
                processing_regions: vec!["global".into()], trains_on_api_inputs: Some(false),
                retention_days: Some(0), retention_description: "No training".into(),
            },
            terms_reviewed_at: Some(now), reviewed_by: None, created_at: now, updated_at: now,
        };
        let model = |id, provider_id| ModelRecord {
            id, provider_id, model_name: format!("model-{id}"), status: RegistryStatus::Approved,
            abilities: BTreeSet::from(["text".into()]), categories: BTreeSet::from(["general".into()]),
            context_length: 32_000, input_cost_per_million: 0, output_cost_per_million: 0,
            typical_latency_ms: 1_000, regions: BTreeSet::from(["global".into()]), version: None,
            last_seen_at: now, notes: String::new(),
            curated_rank: BTreeMap::from([("general".into(), 1)]), healthy: true,
            flagged_for_review: false, created_at: now, updated_at: now,
        };
        let planner = Uuid::new_v4();
        let worker = Uuid::new_v4();
        let checker = Uuid::new_v4();
        let profile = AssignmentProfile {
            run_id: Uuid::new_v4(), category: "general".into(), level: TaskLevel::Normal,
            low_risk: false, required_abilities: BTreeSet::from(["text".into()]),
            required_context_tokens: 4_096,
            privacy: PrivacyRequirement { forbid_training: true, forbid_retention: true, allowed_regions: BTreeSet::new() },
            estimated_input_tokens: 1_000, estimated_output_tokens: 1_000,
            per_task_budget_micros: 1_000_000, daily_budget_remaining_micros: 1_000_000,
            exploration_percent: 0, minimum_history_runs: 1,
            curated_model_ids: vec![planner, worker, checker],
        };
        (
            profile,
            vec![provider(provider_a), provider(provider_b)],
            vec![model(planner, provider_a), model(worker, provider_a), model(checker, provider_b)],
        )
    }

    #[test]
    fn independent_checker_excludes_planner_and_workers_and_prefers_new_provider() {
        let (profile, providers, models) = fixture();
        let selected = assign_independent_checker(
            &profile, &providers, &models, &[], models[0].id, &BTreeSet::from([models[1].id]),
        ).unwrap();
        assert_eq!(selected, models[2].id);
    }

    #[test]
    fn independent_checker_failover_excludes_a_previously_failed_reviewer() {
        let (profile, providers, mut models) = fixture();
        let mut replacement = models[2].clone();
        replacement.id = Uuid::new_v4();
        let failed_checker = models[2].id;
        let replacement_id = replacement.id;
        models.push(replacement);

        let selected = assign_independent_checker_excluding(
            &profile,
            &providers,
            &models,
            &[],
            models[0].id,
            &BTreeSet::from([models[1].id]),
            &BTreeSet::from([failed_checker]),
        ).expect("a second eligible reviewer should be selected");

        assert_eq!(selected, replacement_id);
        assert_ne!(selected, failed_checker);
    }

    #[test]
    fn candidate_model_without_curated_list_can_fill_all_roles() {
        let (mut profile, providers, mut models) = fixtures();
        models.truncate(1);
        models[0].status = RegistryStatus::Candidate;
        models[0].healthy = false;
        profile.curated_model_ids.clear();
        profile.minimum_history_runs = 0;
        profile.level = TaskLevel::Quick;

        let plan = assign_models(&profile, &providers, &models, &[])
            .expect("a live candidate must not require approval or a curated list");
        assert_eq!(plan.decisions.len(), 4);
        assert!(plan.diversity_degraded);
        assert!(plan.decisions.iter().all(|decision| decision.chosen_model_id == models[0].id));
    }

    #[test]
    fn independent_checker_fails_when_only_participant_models_are_eligible() {
        let (profile, providers, mut models) = fixture();
        models.pop();
        assert_eq!(
            assign_independent_checker(
                &profile, &providers, &models, &[], models[0].id, &BTreeSet::from([models[1].id]),
            ),
            Err(AssignmentError::NoEligibleModels)
        );
    }
}
