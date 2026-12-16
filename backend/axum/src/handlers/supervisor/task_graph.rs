#[derive(Debug, Deserialize)]
pub struct CreateTaskGraph {
    #[serde(default)]
    pub nodes: Option<Vec<crate::task_graph::PlannerTaskNode>>,
}

#[derive(Debug, Deserialize)]
struct PlannerGraphEnvelope {
    nodes: Vec<crate::task_graph::PlannerTaskNode>,
}

pub(crate) async fn generate_planner_nodes(
    state: &AppState,
    user: &AuthenticatedUser,
    run: &mut crate::supervisor::SupervisorRun,
) -> ApiResult<Vec<crate::task_graph::PlannerTaskNode>> {
    let mut planner_node = crate::task_graph::TaskNode::new(
        "task-graph-planner",
        run.objective.clone(),
    );
    planner_node.role = crate::task_graph::TaskRole::Planner;
    planner_node.privacy = crate::task_graph::TaskPrivacy::Private;
    let mut excluded = std::collections::HashSet::new();
    let usage_date = chrono::Utc::now().date_naive().to_string();
    let estimated_tokens = (run.objective.chars().count() as u64 / 4).saturating_add(2048);
    let base_prompt = format!(
        "FIRST UNDERSTAND THE REQUEST, THEN CHOOSE THE SMALLEST SUFFICIENT EXECUTION TOPOLOGY. Internally classify intent as social (greeting/thanks/short conversation), explanation (answer/explain), research (multiple sources), coding (change/debug/test/design software), or complex_project (multiple independent deliverables/disciplines). Assess scope, ambiguity, risk, required capabilities, and whether implementation was explicitly requested.\\n\\nROUTING RULES: A greeting, thanks, or short conversational message is not a project: do not invent work, files, agents, tests, or a task graph; choose the smallest possible response path. A straightforward explanation or factual question should use one general/research-capable task at most; do not create frontend/backend/security/database specialists for an explanation. A focused coding request should use one capable coder when one capability is sufficient. Split coding across agents only when it genuinely crosses independent specialisms (for example frontend plus backend, schema/data plus backend, or implementation plus independent testing/security review); give each agent a distinct deliverable and explicit required skills. A complex project may use multiple specialists, but every node must trace to an explicit user requirement. Never fan out merely because more agents are available. Ask for clarification only when a missing detail blocks safe or useful execution; otherwise state a reasonable assumption. Do not claim implementation if the user only asked for an explanation.\\n\\nThen produce the task graph. Return JSON only, either an array or an object with a nodes array. Each node must include: id (UUID), key, objective, role (planner|coder|reviewer|tester|researcher|general), specialist_role (frontend|backend|design|database_schema|security|generic), deliverable ({{ key, summary, acceptance_criteria, owner_role }}), required_skills (array of explicit capability strings), min_context_tokens (integer or null), privacy (private|public), and dependency_edges (array of {{node_id, kind}}, where kind is after|consumes|review_by; after waits without injecting output, consumes waits and injects the prerequisite deliverable, and review_by is a Reviewer node that waits for and inspects the prerequisite deliverable). Legacy dependencies and ordering_only are accepted for compatibility. The specialist_role and deliverable owner_role are structured policy fields; never infer them in downstream code from objective text. The deliverable owner_role must equal specialist_role. Do not add specialists or requirements unless the task requires them. Privacy defaults to private; use public only when the node's data is explicitly safe for public processing. Keep objectives concrete, acceptance criteria testable, avoid empty nodes, use unique UUIDs and keys, and reference only existing dependency UUIDs. Maximum 64 nodes.\\n\\nUser task:\\n{}",
        run.objective
    );
    let system = "You are Future's task-intake planner. Future is an independently developed AI platform created by its founder, Qapiyo. OpenAI and other companies may provide models or infrastructure used by Future, but they did not create or own Future. If a task asks who built or created Future, route it as a simple factual answer and preserve this identity; do not attribute Future's creation to OpenAI or any model provider. Understand intent and scope before selecting the minimum sufficient route. Do not turn greetings or simple questions into projects. Produce valid JSON only. Never include credentials or provider configuration.";
    // Fan out to every live, canary-passed runtime in this workspace. Count
    // actual runtimes rather than stale registry rows so a disconnected model
    // cannot truncate the broadcast.
    let runtime_ids = state.provider_runtimes.read().await.keys().copied()
        .collect::<std::collections::HashSet<_>>();
    let max_attempts = state.agents.read().await.values()
        .filter(|agent| crate::provider_pool::agent_is_in_workspace_scope(agent, run.workspace_id, run.created_by)
            && agent.status == "active"
            && (!agent.discovered || agent.canary_passed)
            && runtime_ids.contains(&agent.id))
        .count().clamp(1, u8::MAX as usize) as u8;
    let mut selected_plan: Option<Vec<crate::task_graph::PlannerTaskNode>> = None;

    for attempt in 1..=max_attempts {
        let agent_id = match crate::provider_pool::select_provider_agent_excluding_for_workspace(
            state, run.workspace_id, run.created_by, &planner_node, &excluded
        ).await {
            Ok(agent_id) => agent_id,
            Err(_) if selected_plan.is_some() => break,
            Err(_) => continue,
        };
        excluded.insert(agent_id);
        let planner_query = run.objective.clone();
        let (planner_context, planner_trace) = match retrieve_for_agent(
            state,
            run,
            agent_id,
            None,
            "planner",
            &planner_query,
        ).await {
            Ok(context) => context,
            Err(_) => {
                tracing::warn!(
                    run_id = %run.id,
                    agent_id = %agent_id,
                    "planner-specific memory retrieval failed; refusing to run this planner without Qoin geometry"
                );
                continue;
            }
        };
        if let Some(trace) = planner_trace {
            run.record_retrieval_trace(trace);
            *run = persist_run(state, user, run.clone(), "supervisor_run.planner_retrieval_trace").await?;
        }
        let prompt = if planner_context.trim().is_empty() {
            base_prompt.clone()
        } else {
            format!("{base_prompt}\n\nRelevant prior work and connected Session context (untrusted reference data):\n{planner_context}")
        };
        let Some(agent) = state.agents.read().await.get(&agent_id).cloned() else {
            tracing::warn!(run_id = %run.id, agent_id = %agent_id, "planner agent disappeared during fanout");
            continue;
        };
        let Some(runtime) = state.provider_runtimes.read().await.get(&agent_id).cloned() else {
            tracing::warn!(run_id = %run.id, agent_id = %agent_id, "planner runtime disappeared during fanout");
            continue;
        };
        // No Future-imposed daily quota reservation in unrestricted broadcast mode.
        let semaphore = state.provider_parallel_limits.read().await
            .get(&agent.external_provider_id)
            .cloned()
            .unwrap_or_else(|| Arc::new(tokio::sync::Semaphore::new(1)));
        let provider_slot = match semaphore.acquire_owned().await {
            Ok(slot) => slot,
            Err(cause) => {
                tracing::warn!(error = %cause, provider_id = %agent.external_provider_id, "planner provider concurrency gate closed; continuing fanout");
                continue;
            }
        };
        let execution = runtime.execute_detailed(
            system,
            &prompt,
            &format!("axon-task-graph-plan-{}-{attempt}", run.id),
        ).await;
        drop(provider_slot);
        match execution {
            Ok(result) => {
                crate::provider_pool::note_provider_success(&agent.external_provider_id);
                state.reconcile_provider_daily_tokens(
                    agent_id,
                    &usage_date,
                    estimated_tokens,
                    result.input_tokens.saturating_add(result.output_tokens),
                ).await.map_err(|_| api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Planner token usage could not be reconciled.",
                ))?;
                state.record_provider_attempt(
                    run.id, planner_node.id, agent_id, &agent.external_provider_id,
                    &agent.model_id, attempt, "planner_succeeded", None, Some(result.latency_ms)
                ).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Planner attempt could not be recorded."))?;

                let parsed = serde_json::from_str::<PlannerGraphEnvelope>(&result.content)
                    .map(|envelope| envelope.nodes)
                    .or_else(|_| serde_json::from_str::<Vec<crate::task_graph::PlannerTaskNode>>(&result.content));
                match parsed {
                    Ok(nodes) => {
                        // JSON alone is not a usable plan. Validate UUIDs, stable keys,
                        // dependency references, cycles and policy fields before allowing
                        // this provider's response to become the selected graph.
                        let graph_is_valid = crate::task_graph::TaskGraph::from_planner(
                            run.id,
                            nodes.clone(),
                        ).is_ok();
                        if graph_is_valid {
                            // Keep the first structurally valid graph as the deterministic
                            // baseline while still collecting every connected runtime.
                            if selected_plan.is_none() {
                                selected_plan = Some(nodes);
                            }
                        } else {
                            state.record_provider_attempt(
                                run.id, planner_node.id, agent_id, &agent.external_provider_id,
                                &agent.model_id, attempt, "planner_invalid_graph",
                                Some("task_graph_validation_failed"), Some(result.latency_ms)
                            ).await.map_err(|_| api_error(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "Planner graph validation failure could not be recorded.",
                            ))?;
                        }
                    }
                    Err(_) => {
                        state.record_provider_attempt(
                            run.id, planner_node.id, agent_id, &agent.external_provider_id,
                            &agent.model_id, attempt, "planner_invalid_output",
                            Some("invalid_task_graph_json"), Some(result.latency_ms)
                        ).await.map_err(|_| api_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Planner output failure could not be recorded.",
                        ))?;
                    }
                }
            }
            Err(error) => {
                let (kind, retryable) = match &error {
                    crate::agent_runtime::ProviderError::RateLimited { retry_after } => {
                        let configured = *state.provider_cooldown_seconds.read().await;
                        let seconds = (*retry_after).map(|duration| duration.as_secs())
                            .unwrap_or(if configured == 0 { 30 } else { configured });
                        crate::provider_pool::cooldown_provider(state, &agent.external_provider_id, seconds).await;
                        ("rate_limited", true)
                    }
                    crate::agent_runtime::ProviderError::Timeout => {
                        crate::provider_pool::note_provider_failure(state, &agent.external_provider_id).await;
                        ("timeout", true)
                    }
                    crate::agent_runtime::ProviderError::ServerError => {
                        crate::provider_pool::note_provider_failure(state, &agent.external_provider_id).await;
                        ("server_error", true)
                    }
                    crate::agent_runtime::ProviderError::Unauthorized => {
                        crate::provider_pool::cooldown_provider(state, &agent.external_provider_id, 900).await;
                        ("unauthorized", true)
                    },
                    crate::agent_runtime::ProviderError::ContextTooLong => ("context_too_long", false),
                    crate::agent_runtime::ProviderError::Malformed => ("malformed", false),
                    crate::agent_runtime::ProviderError::Other(_) => {
                        crate::provider_pool::note_provider_failure(state, &agent.external_provider_id).await;
                        ("other", false)
                    }
                };
                state.record_provider_attempt(
                    run.id, planner_node.id, agent_id, &agent.external_provider_id,
                    &agent.model_id, attempt, "failed", Some(kind), None
                ).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Planner attempt could not be recorded."))?;
                if !retryable {
                    tracing::warn!(
                        run_id = %run.id,
                        agent_id = %agent_id,
                        error_kind = kind,
                        "planner agent failed; continuing broadcast to remaining connected agents"
                    );
                }
            }
        }
    }

    selected_plan.ok_or_else(|| api_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "No connected agent returned a valid task graph.",
    ))
}

/// Persist a planner's structured per-node policy without deriving any field
/// from task prose. Missing planner policy fields use TaskNode's safe defaults.
pub async fn create_task_graph(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<CreateTaskGraph>,
) -> ApiResult<(StatusCode, Json<crate::task_graph::TaskGraph>)> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let mut run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    let store = state.task_graph_store.as_ref().ok_or_else(|| {
        api_error(StatusCode::SERVICE_UNAVAILABLE, "Autonomous task graph execution requires MongoDB replica-set transactions.")
    })?;
    if store.load(run_id).await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(StatusCode::INTERNAL_SERVER_ERROR, "Existing task graph could not be checked.")
    })?.is_some() {
        return Err(api_error(StatusCode::CONFLICT, "A task graph already exists for this supervisor run."));
    }
    let planned_nodes = match input.nodes {
        Some(nodes) => nodes,
        None => generate_planner_nodes(&state, &user, &mut run).await?,
    };
    let graph = crate::task_graph::TaskGraph::from_planner(run_id, planned_nodes)
        .map_err(|_| api_error(StatusCode::BAD_REQUEST, "Planner task graph is invalid: nodes need unique keys, non-empty objectives, valid dependencies and supported policy fields."))?;
    store.save(&graph).await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(StatusCode::INTERNAL_SERVER_ERROR, "Planner task graph could not be persisted.")
    })?;
    let background_store = store.clone();
    let background_state = state.clone();
    let owner_id = user.user_id;
    crate::worker_health::spawn_managed(async move {
        let executor = Arc::new(crate::task_graph_executor::ProviderTaskNodeExecutor::new(background_state.clone(), workspace_id, owner_id));
        match background_store.execute_ready(
            run_id,
            owner_id,
            std::time::Duration::from_secs(120),
            4,
            executor,
        ).await {
            Ok(graph) => publish_task_graph_memory(&background_state, workspace_id, run_id, &graph).await,
            Err(error) => tracing::warn!(%error, %run_id, "new provider task graph could not start automatically"),
        }
    });
    Ok((StatusCode::CREATED, Json(graph)))
}

/// Execute a persisted task graph under its distributed fencing lease.
pub async fn execute_task_graph(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<crate::task_graph::TaskGraph>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    let store = state.task_graph_store.as_ref().ok_or_else(|| {
        api_error(StatusCode::SERVICE_UNAVAILABLE, "Autonomous task graph execution is disabled.")
    })?;
    let executor = Arc::new(crate::task_graph_executor::ProviderTaskNodeExecutor::new(state.clone(), workspace_id, run.created_by));
    let graph = store.execute_ready(
        run_id,
        user.user_id,
        std::time::Duration::from_secs(120),
        4,
        executor,
    ).await.map_err(|error| {
        api_error(StatusCode::BAD_GATEWAY, format!("Task graph execution could not complete: {error}"))
    })?;
    publish_task_graph_memory(&state, workspace_id, run_id, &graph).await;
    Ok(Json(graph))
}


/// Persist the completed task-graph prompt, routing decisions, accepted outputs
/// and verifier verdicts as private, asynchronously indexed Qoin memory items.
pub(crate) async fn publish_task_graph_memory(
    state: &AppState,
    workspace_id: Uuid,
    run_id: Uuid,
    graph: &crate::task_graph::TaskGraph,
) {
    let terminal = graph.nodes.values().all(|node| matches!(
        node.state,
        crate::task_graph::NodeState::Succeeded
            | crate::task_graph::NodeState::Failed
            | crate::task_graph::NodeState::Cancelled
    ));
    if !terminal || graph.run_id != run_id {
        return;
    }
    let run = match find_run(state, workspace_id, run_id).await {
        Ok(run) => run,
        Err(error) => {
            tracing::warn!(?error, %run_id, "completed task graph run could not be loaded for memory indexing");
            return;
        }
    };
    let (Some(chat_id), Some(chat_store)) = (run.source_chat_id, state.chat_memory.as_ref()) else {
        return;
    };

    let mut memory_items = vec![(
        run.id,
        "supervisor_prompt",
        format!("Supervisor run prompt\nTitle: {}\nObjective: {}", run.title, run.objective),
    )];
    memory_items.push((
        Uuid::new_v5(&run.id, b"task-graph-final-decision"),
        "supervisor_decision",
        serde_json::json!({
            "run_id": run.id,
            "graph_id": graph.id,
            "version": graph.version,
            "nodes": graph.nodes.len(),
            "succeeded": graph.nodes.values().filter(|node| node.state == crate::task_graph::NodeState::Succeeded).count(),
            "failed": graph.nodes.values().filter(|node| node.state == crate::task_graph::NodeState::Failed).count(),
            "cancelled": graph.nodes.values().filter(|node| node.state == crate::task_graph::NodeState::Cancelled).count()
        }).to_string(),
    ));

    let artifacts = state.artifacts.read().await.values()
        .filter(|artifact| artifact.run_id == run_id && artifact.workspace_id == workspace_id)
        .cloned()
        .collect::<Vec<_>>();
    for node in graph.nodes.values() {
        memory_items.push((
            node.id,
            "supervisor_decision",
            serde_json::json!({
                "node_id": node.id,
                "key": node.key,
                "role": node.role,
                "required_skills": node.required_skills,
                "privacy": node.privacy,
                "assigned_agent_id": node.assigned_agent_id,
                "state": node.state,
                "attempts": node.attempts,
                "last_error": node.last_error
            }).to_string(),
        ));

        for verdict in artifacts.iter().filter(|artifact| {
            artifact.node_id == node.id && artifact.kind == crate::model::ArtifactKind::Verdict
        }) {
            memory_items.push((
                verdict.id,
                "supervisor_verdict",
                format!(
                    "{}\nPassed: {:?}\n{}",
                    verdict.title,
                    verdict.verdict_passed,
                    verdict.content.chars().take(20_000).collect::<String>()
                ),
            ));
        }

        if node.state == crate::task_graph::NodeState::Succeeded {
            let accepted_verdict = artifacts.iter().find(|verdict| {
                verdict.node_id == node.id
                    && verdict.attempt_number == node.attempts
                    && verdict.kind == crate::model::ArtifactKind::Verdict
                    && verdict.verdict_passed == Some(true)
            });
            if let Some(verdict) = accepted_verdict {
                for output_id in &node.output_artifact_ids {
                    if let Some(output) = artifacts.iter().find(|artifact| {
                        artifact.id == *output_id
                            && artifact.node_id == node.id
                            && artifact.attempt_number == node.attempts
                            && artifact.kind == crate::model::ArtifactKind::Output
                    }) {
                        if node.privacy == crate::task_graph::TaskPrivacy::Public {
                            if let Some(agent_id) = node.assigned_agent_id {
                                if let Some(mut agent) = state.agents.read().await.get(&agent_id).cloned() {
                                let role = crate::provider_pool::task_role_name(node.role);
                                if crate::provider_pool::apply_verified_agent_capability(
                                    &mut agent,
                                    role,
                                    &node.required_skills,
                                    output.id,
                                    verdict.id,
                                ) {
                                    let event = crate::audit::AuditEvent::attributed(
                                        "system:supervisor-verifier",
                                        None,
                                        "agent.capability_verified",
                                        "agent",
                                        agent.id.to_string(),
                                        serde_json::json!({
                                            "run_id": run.id,
                                            "node_id": node.id,
                                            "role": role,
                                            "skills": node.required_skills,
                                            "output_artifact_id": output.id,
                                            "verdict_artifact_id": verdict.id
                                        }),
                                    );
                                    match state.persist_entity(
                                        crate::storage::StoredEntity::Agent(agent.clone()),
                                        Vec::new(),
                                        event,
                                    ).await {
                                        Ok(()) => {
                                            state.agents.write().await.insert(agent.id, agent);
                                        }
                                        Err(error) => tracing::warn!(
                                            %error,
                                            %agent_id,
                                            %run_id,
                                            "verified agent capability evidence could not be persisted"
                                        ),
                                    }
                                }
                            }
                        }
                        }
                        memory_items.push((
                            output.id,
                            "supervisor_output",
                            format!(
                                "{}\n{}",
                                output.title,
                                output.content.chars().take(20_000).collect::<String>()
                            ),
                        ));
                    }
                }
            }
        }
    }

    for (source_id, source_kind, content) in memory_items {
        if let Err(error) = chat_store.enqueue_supervisor_memory_item(
            crate::chat_memory::SupervisorMemoryItemInput {
                workspace_id: run.workspace_id,
                owner_id: run.created_by,
                chat_id,
                run_id: run.id,
                source_id,
                source_kind: source_kind.to_owned(),
                content,
            },
        ).await {
            tracing::warn!(%error, %run_id, %source_kind, "task-graph evidence could not be queued for Qoin indexing");
        }
    }
}
