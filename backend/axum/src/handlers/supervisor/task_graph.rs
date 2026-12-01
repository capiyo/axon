#[derive(Debug, Deserialize)]
pub struct CreateTaskGraph {
    pub nodes: Vec<crate::task_graph::PlannerTaskNode>,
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
    let run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    let store = state.task_graph_store.as_ref().ok_or_else(|| {
        api_error(StatusCode::SERVICE_UNAVAILABLE, "Autonomous task graph execution requires MongoDB replica-set transactions.")
    })?;
    if store.load(run_id).await.map_err(|_| {
        api_error(StatusCode::INTERNAL_SERVER_ERROR, "Existing task graph could not be checked.")
    })?.is_some() {
        return Err(api_error(StatusCode::CONFLICT, "A task graph already exists for this supervisor run."));
    }
    let graph = crate::task_graph::TaskGraph::from_planner(run_id, input.nodes)
        .map_err(|_| api_error(StatusCode::BAD_REQUEST, "Planner task graph is invalid: nodes need unique keys, non-empty objectives, valid dependencies and supported policy fields."))?;
    store.save(&graph).await.map_err(|_| {
        api_error(StatusCode::INTERNAL_SERVER_ERROR, "Planner task graph could not be persisted.")
    })?;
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
    let executor = Arc::new(crate::task_graph_executor::ProviderTaskNodeExecutor::new(state.clone()));
    let graph = store.execute_ready(
        run_id,
        user.user_id,
        std::time::Duration::from_secs(120),
        4,
        executor,
    ).await.map_err(|error| {
        api_error(StatusCode::BAD_GATEWAY, format!("Task graph execution could not complete: {error}"))
    })?;
    Ok(Json(graph))
}
