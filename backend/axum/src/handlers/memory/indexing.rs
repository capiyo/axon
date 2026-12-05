pub async fn index_memory(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    Json(input): Json<IndexMemoryInput>,
) -> ApiResult<StatusCode> {
    require_member(&state, user.user_id, workspace_id).await?;
    if input.workspace_id != workspace_id {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Workspace path and payload must match.",
        ));
    }
    if let Some(agent_id) = input.owner_agent_id {
        require_agent_owner(&state, user.user_id, workspace_id, agent_id).await?;
    }
    if let Some(task_id) = input.task_id {
        let tasks = state.tasks.read().await;
        let Some(task) = tasks.get(&task_id) else {
            return Err(error(StatusCode::BAD_REQUEST, "Task scope does not belong to this workspace."));
        };
        if task.workspace_id != workspace_id {
            return Err(error(StatusCode::BAD_REQUEST, "Task scope does not belong to this workspace."));
        }
        if input.visibility == "task_shared" && !input.owner_agent_id.is_some_and(|owner| owner == task.assignee_agent_id) {
            return Err(error(StatusCode::FORBIDDEN, "Task-shared memory must be indexed for the assigned agent."));
        }
    }
    if input.visibility == "project_shared" {
        let project_id = input.project_id.ok_or_else(|| error(StatusCode::BAD_REQUEST, "Project scope identifier is required."))?;
        if !state.is_project_member(workspace_id, project_id, user.user_id).await.map_err(|cause| { tracing::error!(error = %cause, module = module_path!(), "API operation failed"); error(StatusCode::INTERNAL_SERVER_ERROR, "Could not verify project membership.") })? {
            return Err(error(StatusCode::FORBIDDEN, "Project membership is required to index project-shared memory."));
        }
    }
    coordinator(&state)?
        .index_approved_memory(input, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Memory must exist, be approved, and have valid vector metadata.",
            )
        })?;
    Ok(StatusCode::CREATED)
}

#[derive(Debug, Deserialize)]
pub struct WebHandoverRequest {
    pub workspace_id: Uuid,
    pub agent_id: Uuid,
    pub task_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub query: Option<QoinVector>,
    #[serde(default)]
    pub query_text: Option<String>,
    pub heads: usize,
    #[serde(default)]
    pub tags: BTreeSet<String>,
    #[serde(default)]
    pub dependency_ids: BTreeSet<Uuid>,
    #[serde(default)]
    pub pareto: ParetoPolicy,
}

pub async fn prepare_handover(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, agent_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<WebHandoverRequest>,
) -> ApiResult<Json<HandoverContext>> {
    require_member(&state, user.user_id, workspace_id).await?;
    if input.workspace_id != workspace_id || input.agent_id != agent_id {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Workspace and agent path identifiers must match the payload.",
        ));
    }
    require_agent_owner(&state, user.user_id, workspace_id, agent_id).await?;
    if let Some(project_id) = input.project_id {
        if !state.is_project_member(workspace_id, project_id, user.user_id).await.map_err(|cause| { tracing::error!(error = %cause, module = module_path!(), "API operation failed"); error(StatusCode::INTERNAL_SERVER_ERROR, "Could not verify project membership.") })? {
            return Err(error(StatusCode::FORBIDDEN, "Project membership is required for this handover."));
        }
    }
    if let Some(task_id) = input.task_id {
        let tasks = state.tasks.read().await;
        if !tasks.get(&task_id).is_some_and(|task| {
            task.workspace_id == workspace_id && task.assignee_agent_id == agent_id
        }) {
            return Err(error(
                StatusCode::FORBIDDEN,
                "Task is not assigned to this agent in this workspace.",
            ));
        }
    }

    let fallback_provider = LexicalMemoryVectorProvider::default();
    let vector_provider: &dyn MemoryVectorProvider = state
        .memory_vector_provider
        .as_deref()
        .unwrap_or(&fallback_provider);
    let query = if let Some(query_text) = input.query_text.as_deref() {
        if query_text.trim().is_empty() || query_text.len() > 4096 {
            return Err(error(StatusCode::BAD_REQUEST, "query_text must contain 1–4096 bytes."));
        }
        let key = vector_provider.key_for_text(query_text).await.map_err(|provider_error| {
            match provider_error {
                MemoryVectorProviderError::EmptyQuery => error(StatusCode::BAD_REQUEST, "query_text contains no searchable terms."),
                _ => error(StatusCode::SERVICE_UNAVAILABLE, "Memory embedding provider is unavailable."),
            }
        })?;
        validate_memory_key(&key, vector_provider.model_version()).map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(StatusCode::BAD_GATEWAY, "Memory embedding provider returned an invalid or incompatible query key.")
        })?;
        key
    } else if let Some(query) = input.query {
        validate_memory_key(&query, vector_provider.model_version()).map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(StatusCode::BAD_REQUEST, "The supplied handover query key is invalid or incompatible with the configured memory model.")
        })?;
        query
    } else {
        return Err(error(StatusCode::BAD_REQUEST, "query_text is required to prepare a memory handover."));
    };

    let request = HandoverRequest {
        workspace_id,
        agent_id,
        task_id: input.task_id,
        project_id: input.project_id,
        query,
        heads: input.heads,
        tags: input.tags,
        dependency_ids: input.dependency_ids,
        pareto: input.pareto,
    };
    let context = coordinator(&state)?.prepare_handover(request, user.user_id).await
        .map_err(|cause| { tracing::error!(error = %cause, module = module_path!(), "API operation failed"); error(StatusCode::UNPROCESSABLE_ENTITY, "Could not construct a verified memory handover. Check the published epoch, compatible vector model version, and vector dimensions.") })?;
    Ok(Json(context))
}

pub async fn latest_epoch(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<Option<MemoryEpoch>>> {
    require_member(&state, user.user_id, workspace_id).await?;
    let epoch = coordinator(&state)?
        .latest_epoch(workspace_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load memory epoch.",
            )
        })?;
    Ok(Json(epoch))
}

pub async fn progressive_retrieval(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, agent_id, session_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(input): Json<ProgressiveRetrievalRequest>,
) -> ApiResult<Json<ProgressiveRetrieval>> {
    require_member(&state, user.user_id, workspace_id).await?;
    require_agent_owner(&state, user.user_id, workspace_id, agent_id).await?;
    let coordinator = coordinator(&state)?;
    let (task_id, project_id) = coordinator
        .session_scopes(workspace_id, agent_id, session_id, user.user_id)
        .await
        .map_err(|cause| { tracing::error!(error = %cause, module = module_path!(), "API operation failed"); error(StatusCode::INTERNAL_SERVER_ERROR, "Could not verify the memory session.") })?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Memory session was not found for this agent."))?;
    if let Some(task_id) = task_id {
        let tasks = state.tasks.read().await;
        if !tasks.get(&task_id).is_some_and(|task| task.workspace_id == workspace_id && task.assignee_agent_id == agent_id) {
            return Err(error(StatusCode::FORBIDDEN, "The session task is no longer assigned to this agent."));
        }
    }
    if let Some(project_id) = project_id {
        if !state.is_project_member(workspace_id, project_id, user.user_id).await
            .map_err(|cause| { tracing::error!(error = %cause, module = module_path!(), "API operation failed"); error(StatusCode::INTERNAL_SERVER_ERROR, "Could not verify project membership.") })? {
            return Err(error(StatusCode::FORBIDDEN, "Project membership is required to retrieve this session."));
        }
    }
    let result = coordinator
        .retrieve_progressive(workspace_id, agent_id, session_id, user.user_id, input)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Could not retrieve additional context from this agent's pinned memory epoch.",
            )
        })?;
    Ok(Json(result))
}

