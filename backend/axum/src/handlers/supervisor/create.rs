fn discovered_model_id(provider_id: Uuid, model_name: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(provider_id.as_bytes());
    digest.update([0]);
    digest.update(model_name.trim().to_ascii_lowercase().as_bytes());
    let hash = digest.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash[..16]);
    // Mark the deterministic SHA-256-derived identifier with UUID version/variant bits.
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

pub(crate) async fn discover_models_for_task(
    state: &AppState,
    providers: &[ModelProvider],
) -> Result<usize, crate::storage::StorageError> {
    use crate::model_discovery::{ConfiguredHttpCatalog, ModelCatalogSource};

    let source = ConfiguredHttpCatalog::new();
    let existing = state.list_entities(EntityKind::Model, None).await?;
    let mut known: std::collections::BTreeSet<(Uuid, String)> = existing
        .iter()
        .filter_map(|entity| match entity {
            StoredEntity::Model(model) => Some((
                model.provider_id,
                model.model_name.trim().to_ascii_lowercase(),
            )),
            _ => None,
        })
        .collect();
    let mut discovered_count = 0usize;

    for provider in providers
        .iter()
        .filter(|provider| provider.discovery_enabled && provider.status == "active")
    {
        let catalog = match source.discover(provider).await {
            Ok(catalog) => catalog,
            Err(error) => {
                tracing::warn!(provider_id = %provider.id, %error, "per-task model discovery failed; using the last persisted registry snapshot");
                continue;
            }
        };
        let prices: std::collections::BTreeMap<_, _> = match source.prices(provider).await {
            Ok(prices) => prices
                .into_iter()
                .map(|price| (price.model_name.clone(), price))
                .collect(),
            Err(error) => {
                tracing::warn!(provider_id = %provider.id, %error, "provider pricing refresh failed; discovered models retain unknown/zero pricing");
                std::collections::BTreeMap::new()
            }
        };

        for item in catalog {
            let key = (provider.id, item.model_name.trim().to_ascii_lowercase());
            if item.model_name.trim().is_empty()
                || item.categories.is_empty()
                || item.abilities.is_empty()
                || item.context_length == 0
                || item.retired
                || !known.insert(key)
            {
                continue;
            }
            let price = prices.get(&item.model_name);
            let now = Utc::now();
            let model = ModelRecord {
                id: discovered_model_id(provider.id, &item.model_name),
                provider_id: provider.id,
                model_name: item.model_name.trim().to_owned(),
                status: crate::model_registry::RegistryStatus::Candidate,
                abilities: item.abilities,
                categories: item.categories,
                context_length: item.context_length,
                input_cost_per_million: price.map_or(0, |value| value.input_cost_per_million),
                output_cost_per_million: price.map_or(0, |value| value.output_cost_per_million),
                typical_latency_ms: item.typical_latency_ms,
                regions: item.regions,
                version: item.version,
                last_seen_at: now,
                notes: "Discovered during task intake. Candidate requires evaluation and explicit approval before assignment.".into(),
                curated_rank: Default::default(),
                healthy: false,
                flagged_for_review: false,
                created_at: now,
                updated_at: now,
            };
            state
                .persist_entity(
                    StoredEntity::Model(model.clone()),
                    Vec::new(),
                    AuditEvent::attributed(
                        "system:model_discovery",
                        None,
                        "model.candidate_discovered_on_task",
                        "model",
                        model.id.to_string(),
                        serde_json::json!({
                            "provider_id": provider.id,
                            "model_name": model.model_name,
                            "task_discovery": true
                        }),
                    ),
                )
                .await?;
            discovered_count += 1;
        }
    }

    Ok(discovered_count)
}

/// A duplicate intake is also a recovery opportunity: the process may
/// have crashed after persisting the run but before publishing its Session
/// status or launching the driver. Reconcile both idempotently.
async fn recover_existing_source_run(
    state: &AppState,
    user: Arc<AuthenticatedUser>,
    run: &SupervisorRun,
) {
    if run_is_terminal(run) {
        return;
    }
    if let (Some(chat_id), Some(chat_store)) = (run.source_chat_id, state.chat_memory.as_ref()) {
        let notice = "Future recovered this request from its saved checkpoint and is continuing execution.".to_owned();
        match chat_store.append_supervisor_response(
            run.workspace_id, chat_id, user.user_id, run.id, notice,
        ).await {
            Ok(Some(message)) => {
                state.publish_realtime(crate::realtime::RealtimeEvent::new_for_user(
                    run.workspace_id,
                    Some(chat_id),
                    user.user_id,
                    "supervisor.session.updated",
                    serde_json::json!({"run_id":run.id,"status":run.status,"message_id":message.id}),
                )).await;
            }
            Ok(None) => tracing::warn!(run_id = %run.id, "recovered run has no accessible source Session"),
            Err(error) => tracing::error!(%error, run_id = %run.id, "recovered run Session status could not be reconciled"),
        }
        if let Some(cache) = &state.cache {
            let namespace = format!("chat-detail:{}:{}", run.workspace_id, user.user_id);
            if let Err(error) = cache.invalidate_namespace(&namespace).await {
                tracing::warn!(%error, run_id = %run.id, "source Session cache invalidation failed during duplicate intake recovery");
            }
        }
    }
    tokio::spawn(drive_run_autonomously(
        state.clone(), user, run.workspace_id, run.id,
    ));
}

pub async fn create_run(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    Json(input): Json<CreateSupervisorRun>,
) -> ApiResult<(StatusCode, Json<SupervisorRun>)> {
    if input.title.trim().is_empty()
        || input.title.trim().len() > 200
        || input.objective.trim().is_empty()
        || input.objective.len() > 20_000
    {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "Supervisor run title must be 1–200 characters and objective 1–20000 characters.",
        ));
    }
    if !state.workspaces.read().await.contains_key(&workspace_id)
        || !state
            .is_workspace_member(user.user_id, workspace_id)
            .await
            .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
                api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Workspace membership could not be checked.",
                )
            })?
    {
        return Err(api_error(StatusCode::NOT_FOUND, "Workspace not found."));
    }
    let source_chat_id = input.source_chat_id;
    let source_message_id = input.source_message_id;
    if source_message_id.is_some() && source_chat_id.is_none() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "An originating message ID requires its source Session ID.",
        ));
    }
    if let Some(chat_id) = source_chat_id {
        let Some(chat_store) = state.chat_memory.as_ref() else {
            return Err(api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Persistent chat storage is unavailable.",
            ));
        };
        let owned_chat = chat_store
            .get_chat_for_user(workspace_id, chat_id, user.user_id)
            .await
            .map_err(|_| api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "The source Chat could not be verified.",
            ))?;
        if owned_chat.is_none() {
            return Err(api_error(StatusCode::NOT_FOUND, "Chat not found."));
        }
        if let Some(message_id) = source_message_id {
            let belongs_to_session = owned_chat.as_ref().is_some_and(|detail| {
                detail.messages.iter().any(|message| {
                    message.id == message_id && message.role == "user"
                })
            });
            if !belongs_to_session {
                return Err(api_error(StatusCode::NOT_FOUND, "Originating user message not found in this Session."));
            }
        }
    }
    let mut run =
        SupervisorRun::new(workspace_id, input.title, input.objective).map_err(supervisor_error)?;
    run.created_by = user.user_id;
    run.source_chat_id = source_chat_id;
    run.source_message_id = source_message_id;
    if let Some(message_id) = source_message_id {
        let stable_key = format!(
            "future-autonomous-run:{workspace_id}:{}:{message_id}",
            user.user_id,
        );
        run.id = Uuid::new_v5(&Uuid::NAMESPACE_URL, stable_key.as_bytes());
    }

    // Serialize repeated intake for the same originating message. The run ID
    // is deterministic for chat-triggered work, so retries return the saved run.
    let idempotency_lock = if source_message_id.is_some() {
        Some(state.lock_supervisor_run(run.id).await)
    } else {
        None
    };
    let _idempotency_guard = if let Some(lock) = idempotency_lock.as_ref() {
        Some(lock.lock().await)
    } else {
        None
    };
    if let Some(message_id) = source_message_id {
        if let Some(existing) = state.supervisor_runs.read().await.get(&run.id).cloned() {
            recover_existing_source_run(&state, user.clone(), &existing).await;
            return Ok((StatusCode::OK, Json(existing)));
        }
        let persisted = state.list_entities(EntityKind::SupervisorRun, None).await
            .map_err(|cause| {
                tracing::error!(error = %cause, module = module_path!(), "API operation failed");
                api_error(StatusCode::INTERNAL_SERVER_ERROR, "Existing autonomous runs could not be checked.")
            })?;
        if let Some(existing) = persisted.into_iter().find_map(|entity| match entity {
            StoredEntity::SupervisorRun(existing)
                if existing.id == run.id || existing.source_message_id == Some(message_id) => Some(existing),
            _ => None,
        }) {
            state.supervisor_runs.write().await.insert(existing.id, existing.clone());
            recover_existing_source_run(&state, user.clone(), &existing).await;
            return Ok((StatusCode::OK, Json(existing)));
        }
    }

    let providers: Vec<ModelProvider> = state
        .list_entities(EntityKind::Provider, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Model providers could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| {
            if let StoredEntity::Provider(item) = entity {
                Some(item)
            } else {
                None
            }
        })
        .collect();
    let discovered_candidates = discover_models_for_task(&state, &providers)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "New model candidates could not be persisted.",
            )
        })?;
    if discovered_candidates > 0 {
        tracing::info!(workspace_id = %workspace_id, discovered_candidates, "per-task model discovery completed");
    }
    let models: Vec<ModelRecord> = state
        .list_entities(EntityKind::Model, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Model registry could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| {
            if let StoredEntity::Model(item) = entity {
                Some(item)
            } else {
                None
            }
        })
        .collect();
    let stats: Vec<ModelStat> = state
        .list_entities(EntityKind::ModelStat, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Model statistics could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| {
            if let StoredEntity::ModelStat(item) = entity {
                Some(item)
            } else {
                None
            }
        })
        .collect();

    let mut required_abilities = input.required_abilities;
    if required_abilities.is_empty() {
        required_abilities.insert("text".into());
    }
    let objective_tokens = (run.objective.len() as u64 / 4).max(1);
    let privacy = input.privacy.unwrap_or(PrivacyRequirement {
        forbid_training: true,
        forbid_retention: true,
        allowed_regions: Default::default(),
    });
    let usage_date = Utc::now().date_naive().to_string();
    let daily_budget_limit = std::env::var("FUTURE_DAILY_BUDGET_MICROS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000_000u64);
    let spent_today = state
        .daily_model_spend(user.user_id, &usage_date)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Daily model budget could not be loaded.",
            )
        })?;
    let low_risk = is_low_risk_quick(&input.level, &run.title, &run.objective);
    let curated_model_ids = configured_curated_models(&input.category);
    let mut profile = AssignmentProfile {
        run_id: run.id,
        category: if input.category.trim().is_empty() {
            "general".into()
        } else {
            input.category.trim().to_ascii_lowercase()
        },
        level: input.level,
        low_risk,
        required_abilities,
        required_context_tokens: input.required_context_tokens.max(objective_tokens + 4096),
        privacy,
        estimated_input_tokens: objective_tokens + 4096,
        estimated_output_tokens: 2048,
        per_task_budget_micros: std::env::var("FUTURE_TASK_BUDGET_MICROS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2_000_000),
        daily_budget_remaining_micros: daily_budget_limit.saturating_sub(spent_today),
        exploration_percent: std::env::var("FUTURE_EXPLORATION_PERCENT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(5),
        minimum_history_runs: std::env::var("FUTURE_MIN_MODEL_HISTORY_RUNS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10),
        curated_model_ids,
    };
    run.assignment_category = Some(profile.category.clone());
    let risk = task_risk_score(&run.title, &run.objective);
    let ambiguity = task_ambiguity(&run.title, &run.objective);
    let policy_escalated =
        (risk >= 0.80 || ambiguity >= 0.75) && profile.level != TaskLevel::Important;
    if policy_escalated {
        // Quick tasks with material risk or ambiguity require the checklist and
        // independent review stages rather than bypassing supervision.
        profile.level = TaskLevel::Important;
    }
    run.assignment_profile = Some(profile.clone());
    let assignment_engine = state.assignment_engine();
    let mut assignment = assignment_engine.assign(&profile, &providers, &models, &stats);
    if let Ok(plan) = &assignment {
        let reserved = state
            .reserve_model_spend(
                user.user_id,
                workspace_id,
                &usage_date,
                plan.estimated_cost_micros,
                daily_budget_limit,
            )
            .await
            .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
                api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Daily model budget could not be reserved.",
                )
            })?;
        if !reserved {
            let refreshed_spend = state
                .daily_model_spend(user.user_id, &usage_date)
                .await
                .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
                    api_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Daily model budget could not be refreshed.",
                    )
                })?;
            profile.daily_budget_remaining_micros =
                daily_budget_limit.saturating_sub(refreshed_spend);
            assignment = assignment_engine.assign(&profile, &providers, &models, &stats);
            if let Ok(retry_plan) = &assignment {
                let retry_reserved = state
                    .reserve_model_spend(
                        user.user_id,
                        workspace_id,
                        &usage_date,
                        retry_plan.estimated_cost_micros,
                        daily_budget_limit,
                    )
                    .await
                    .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
                        api_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Daily model budget could not be reserved.",
                        )
                    })?;
                if !retry_reserved {
                    assignment = Err(crate::model_registry::AssignmentError::BudgetExceeded);
                }
            }
        }
    }
    if policy_escalated
        && assignment
            .as_ref()
            .is_ok_and(|plan| plan.level != TaskLevel::Important)
    {
        // Do not silently trade away mandatory supervision to satisfy a budget.
        assignment = Err(crate::model_registry::AssignmentError::BudgetExceeded);
    }
    let has_alternative = assignment.as_ref().is_ok_and(|plan| {
        plan.decisions
            .iter()
            .any(|decision| decision.candidates_considered.len() > 1)
    });
    let capability_fit = assignment
        .as_ref()
        .ok()
        .map(|plan| {
            let scores = plan
                .decisions
                .iter()
                .filter_map(|decision| {
                    let model = models
                        .iter()
                        .find(|model| model.id == decision.chosen_model_id)?;
                    let stat = stats.iter().find(|stat| {
                        stat.model_id == decision.chosen_model_id
                            && stat.category == profile.category
                            && stat.role == decision.role
                    });
                    let curated_rank = profile
                        .curated_model_ids
                        .iter()
                        .position(|id| *id == decision.chosen_model_id)
                        .map(|rank| rank as u16)
                        .or_else(|| model.curated_rank.get(&profile.category).copied())
                        .unwrap_or(0);
                    Some(
                        crate::model_registry::score_candidate(
                            stat,
                            &plan.level,
                            profile.minimum_history_runs,
                            curated_rank,
                        ) / 1000.0,
                    )
                })
                .collect::<Vec<_>>();
            if scores.is_empty() {
                0.10
            } else {
                scores.iter().sum::<f64>() / scores.len() as f64
            }
        })
        .unwrap_or(0.10);
    let action = crate::vector_decision::VectorDecisionEngine.choose_action(
        crate::vector_decision::DecisionContext {
            capability_fit,
            evidence_completeness: 1.0,
            ambiguity,
            risk,
            eligible_alternative_exists: has_alternative,
            can_split: ambiguity >= 0.75,
        },
        crate::vector_decision::DecisionThresholds::default(),
    );
    let action_notice = match action {
        crate::vector_decision::AgentAction::Execute => {
            Some("Vector policy selected execution.".to_string())
        }
        crate::vector_decision::AgentAction::Delegate => {
            Some("Vector policy recommends delegation.".to_string())
        }
        crate::vector_decision::AgentAction::Split => Some(
            "Vector policy requires task decomposition in the checklist before workers proceed."
                .to_string(),
        ),
        crate::vector_decision::AgentAction::RequestEvidence => {
            Some("Vector policy requires more evidence before execution.".to_string())
        }
        crate::vector_decision::AgentAction::Escalate => {
            Some("Vector policy escalated this task to higher supervision.".to_string())
        }
        crate::vector_decision::AgentAction::Abstain => Some(
            "Vector policy abstained because no eligible agent assignment was available."
                .to_string(),
        ),
    };
    match assignment {
        Ok(plan) => {
            run.assignment_level = Some(plan.level);
            // Quick runs follow the same geometry -> planner -> two-supervisor
            // contract gate as every other level. Quick changes team size and
            // budget only; it must never bypass planning before worker execution.
            let mut notices = plan.notices;
            if policy_escalated {
                notices.push(
                    "Vector policy upgraded the requested level to Important due to risk or ambiguity."
                        .into(),
                );
            }
            if let Some(notice) = action_notice.clone() {
                notices.push(notice);
            }
            run.assignment_notice = if notices.is_empty() {
                None
            } else {
                Some(notices.join(" "))
            };
            run.planner_model_id = plan
                .decisions
                .iter()
                .find(|decision| decision.role == AssignmentRole::ChecklistWriter)
                .map(|decision| decision.chosen_model_id);
            // Worker/specialist models are selected only after the planner graph
            // and two-supervisor contract approval. Keep only the planner and
            // supervisor assignments at intake.
            run.assignment_decisions = plan.decisions.iter()
                .filter(|decision| decision.role != AssignmentRole::Worker)
                .cloned()
                .collect();
        }
        Err(error) => {
            run.assignment_level = None;
            let mut notice = format!(
                "No AI assignment was made: {error}. Future will pause safely if no approved planner or supervisor is available; you do not need to add or assign agents."
            );
            if let Some(action_notice) = action_notice {
                notice.push(' ');
                notice.push_str(&action_notice);
            }
            if policy_escalated {
                notice.push_str(
                    " Vector policy requires Important supervision due to risk or ambiguity.",
                );
            }
            run.assignment_notice = Some(notice);
        }
    }
    let run = persist_created_run(&state, &user, run).await?;
    state.publish_realtime(crate::realtime::RealtimeEvent::new_for_user(
        run.workspace_id,
        run.source_chat_id,
        run.created_by,
        "supervisor.run.created",
        serde_json::json!({"run_id":run.id,"status":run.status,"title":run.title}),
    )).await;
    if let (Some(chat_id), Some(chat_store)) =
        (run.source_chat_id, state.chat_memory.as_ref())
    {
        let involved_agents = run
            .assignment_decisions
            .iter()
            .filter_map(|decision| {
                let model = models.iter().find(|model| model.id == decision.chosen_model_id)?;
                let provider = providers.iter().find(|provider| provider.id == model.provider_id)?;
                let role = match &decision.role {
                    crate::model_registry::AssignmentRole::ChecklistWriter => "Planner",
                    crate::model_registry::AssignmentRole::Worker => "Worker",
                    crate::model_registry::AssignmentRole::Supervisor => "Reviewer",
                };
                Some(format!("{role} · {} ({})", model.model_name, provider.name))
            })
            .collect::<Vec<_>>();
        if let Err(error) = chat_store
            .set_chat_involved_agents(
                run.workspace_id,
                chat_id,
                run.created_by,
                involved_agents,
            )
            .await
        {
            tracing::warn!(%error, run_id = %run.id, chat_id = %chat_id, "could not update Session agent participants");
        }
        let session_message = if run.assignment_decisions.is_empty() {
            let notice = run.assignment_notice.clone().unwrap_or_else(|| {
                "Future could not assign an approved and healthy agent team to this request. The run is saved for manual work.".into()
            });
            format!("Future saved your request and is starting geometry-first processing. {notice}")
        } else {
            "Future has started coordinating this request through its planning, worker and independent review stages. This message will update when the run completes or pauses.".into()
        };
        if let Err(error) = chat_store
            .append_supervisor_response(
                run.workspace_id,
                chat_id,
                run.created_by,
                run.id,
                session_message,
            )
            .await
        {
            tracing::warn!(%error, run_id = %run.id, chat_id = %chat_id, "could not publish supervisor status to the source Session");
        }
        state.publish_realtime(crate::realtime::RealtimeEvent::new_for_user(
            run.workspace_id,
            Some(chat_id),
            run.created_by,
            "supervisor.session.updated",
            serde_json::json!({"run_id":run.id,"status":run.status}),
        )).await;
        if let Some(cache) = &state.cache {
            let namespace = format!("chat-detail:{}:{}", run.workspace_id, run.created_by);
            if let Err(error) = cache.invalidate_namespace(&namespace).await {
                tracing::warn!(%error, run_id = %run.id, "source Session cache invalidation failed after run creation");
            }
        }
    }
    if source_message_id.is_some() || !run.assignment_decisions.is_empty() {
        // A meaningful Session prompt always enters the durable pipeline, even
        // when the assignment engine cannot yet find a qualified team. Geometry
        // and planning still run; the supervisor gate then records a blocked
        // review state rather than silently leaving the prompt unprocessed.
        tokio::spawn(drive_run_autonomously(
            state.clone(),
            user.clone(),
            workspace_id,
            run.id,
        ));
    }
    Ok((StatusCode::CREATED, Json(run)))
}

