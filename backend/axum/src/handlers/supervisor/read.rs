#[derive(Debug, Clone, Serialize)]
pub struct DeliverableStatusResponse {
    pub node_id: Uuid,
    pub key: String,
    pub summary: String,
    pub acceptance_criteria: Vec<String>,
    pub owner_role: crate::task_graph::SpecialistRole,
    pub artifact_id: Option<String>,
    pub status: String,
    pub criteria: Vec<crate::supervisor::CriterionVerdict>,
}

pub async fn get_contract(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<crate::supervisor::Contract>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    run.contract.clone().map(Json).ok_or_else(|| {
        api_error(StatusCode::NOT_FOUND, "Shared contract not found.")
    })
}

pub async fn get_discussion_transcript(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<crate::supervisor::DiscussionProposal>>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    if run.discussion_proposals.is_empty() {
        return Err(api_error(StatusCode::NOT_FOUND, "Discussion transcript not found."));
    }
    Ok(Json(run.discussion_proposals))
}

pub async fn get_deliverable_status(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<DeliverableStatusResponse>>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    if run.planned_nodes.is_empty() {
        return Err(api_error(StatusCode::NOT_FOUND, "Deliverable status not found."));
    }
    let statuses = run.planned_nodes.iter().filter_map(|node| {
        let deliverable = node.deliverable.as_ref()?;
        let verdict = run.deliverable_verdicts.iter().find(|item| item.node_id == node.id);
        let criteria = verdict.map(|item| item.criteria.clone()).unwrap_or_default();
        let is_repair_target = run.repair_target_node_ids.contains(&node.id);
        let status = match verdict {
            None if run.status == crate::supervisor::SupervisorRunStatus::NeedsHuman => "unverifiable",
            None => "pending",
            Some(_) if is_repair_target && run.status == crate::supervisor::SupervisorRunStatus::NeedsHuman => "unverifiable",
            Some(_) if is_repair_target && run.status == crate::supervisor::SupervisorRunStatus::RepairRequired => "repair_required",
            Some(item) if item.criteria.iter().all(|criterion| criterion.status == crate::supervisor::CriterionVerdictStatus::Met) => "passed",
            Some(item) if item.criteria.iter().any(|criterion| criterion.status == crate::supervisor::CriterionVerdictStatus::NotMet) => "repair_required",
            Some(_) => "unverifiable",
        };
        Some(DeliverableStatusResponse {
            node_id: node.id,
            key: deliverable.key.clone(),
            summary: deliverable.summary.clone(),
            acceptance_criteria: deliverable.acceptance_criteria.clone(),
            owner_role: deliverable.owner_role,
            artifact_id: verdict.map(|item| item.artifact_id.clone()),
            status: status.into(),
            criteria,
        })
    }).collect::<Vec<_>>();
    if statuses.is_empty() {
        return Err(api_error(StatusCode::NOT_FOUND, "Deliverable status not found."));
    }
    Ok(Json(statuses))
}

pub async fn get_chat_links(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<crate::memory_store::MemoryLink>>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let run = find_run(&state, workspace_id, run_id).await?;
    require_run_owner(&user, &run)?;
    let chat_id = run.source_chat_id.ok_or_else(|| {
        api_error(StatusCode::NOT_FOUND, "Source chat not found.")
    })?;
    let chat_store = state.chat_memory.as_ref().ok_or_else(|| {
        api_error(StatusCode::NOT_FOUND, "Source chat not found.")
    })?;
    let detail = chat_store.get_chat_for_user(workspace_id, chat_id, user.user_id).await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "Supervisor source chat lookup failed");
            api_error(StatusCode::INTERNAL_SERVER_ERROR, "Future could not load the source conversation.")
        })?
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "Source chat not found."))?;
    let memory_store = state.memory_store.as_ref().ok_or_else(|| {
        api_error(StatusCode::SERVICE_UNAVAILABLE, "Memory relationship storage is unavailable.")
    })?;
    let mut links = memory_store.links_for_entity(workspace_id, user.user_id, chat_id).await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "Supervisor chat relationship lookup failed");
            api_error(StatusCode::INTERNAL_SERVER_ERROR, "Future could not load the conversation's memory relationships.")
        })?;
    for message in detail.messages {
        let message_links = memory_store.links_for_entity(workspace_id, user.user_id, message.id).await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "Chat relationships could not be loaded."))?;
        for link in message_links {
            if !links.iter().any(|existing| existing.from_id == link.from_id && existing.to_id == link.to_id && existing.kind == link.kind) {
                links.push(link);
            }
        }
    }
    links.sort_by(|left, right| left.kind.as_str().cmp(right.kind.as_str())
        .then_with(|| left.from_id.as_bytes().cmp(right.from_id.as_bytes()))
        .then_with(|| left.to_id.as_bytes().cmp(right.to_id.as_bytes())));
    Ok(Json(links))
}
