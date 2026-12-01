pub async fn list_runs(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<Vec<SupervisorRun>>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let mut runs: Vec<_> = state
        .supervisor_runs
        .read()
        .await
        .values()
        .filter(|run| {
            run.workspace_id == workspace_id
                && (run.source_chat_id.is_none() || run.created_by == user.user_id)
        })
        .cloned()
        .collect();
    runs.sort_by_key(|run| std::cmp::Reverse(run.updated_at.clone()));
    Ok(Json(runs))
}

pub async fn get_run(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<SupervisorRun>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let runs = state.supervisor_runs.read().await;
    let run = runs
        .get(&run_id)
        .filter(|run| run.workspace_id == workspace_id)
        .cloned()
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "Supervisor run not found."))?;
    require_run_owner(&user, &run)?;
    Ok(Json(run))
}

pub async fn submit_checklist(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
    Json(proposal): Json<ChecklistProposal>,
) -> ApiResult<Json<SupervisorRun>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run_lock = state.lock_supervisor_run(run_id).await;
    let _guard = run_lock.lock().await;
    let mut run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    run.submit_checklist(proposal).map_err(supervisor_error)?;
    let event = if run.status == SupervisorRunStatus::ReadyForWorkers {
        "supervisor_run.checklists_merged"
    } else {
        "supervisor_run.checklist_submitted"
    };
    Ok(Json(persist_run(&state, &user, run, event).await?))
}

pub async fn submit_worker_result(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
    Json(result): Json<WorkerResult>,
) -> ApiResult<Json<SupervisorRun>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run_lock = state.lock_supervisor_run(run_id).await;
    let _guard = run_lock.lock().await;
    let mut run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    run.submit_worker_result(result).map_err(supervisor_error)?;
    let event = if run.status == SupervisorRunStatus::AwaitingChecks {
        "supervisor_run.workers_completed"
    } else {
        "supervisor_run.worker_submitted"
    };
    Ok(Json(persist_run(&state, &user, run, event).await?))
}

pub async fn record_checks(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<RecordChecks>,
) -> ApiResult<Json<SupervisorRun>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run_lock = state.lock_supervisor_run(run_id).await;
    let _guard = run_lock.lock().await;
    let mut run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    run.record_checks(input.checks).map_err(supervisor_error)?;
    Ok(Json(
        persist_run(&state, &user, run, "supervisor_run.checks_recorded").await?,
    ))
}

