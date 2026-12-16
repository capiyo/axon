use crate::auth_middleware::AuthenticatedUser;
use crate::{
    agent_runtime::AgentRuntime,
    audit::AuditEvent,
    model_registry::{
        AssignmentDecision, AssignmentProfile, AssignmentRole, ModelProvider, ModelRecord,
        ModelStat, PrivacyRequirement, TaskLevel,
    },
    storage::{EntityKind, StoredEntity},
    supervisor::{
        ChecklistItem, ChecklistProposal, DeterministicCheck, EvidenceReference, SupervisorError,
        SupervisorDebateTurn, SupervisorReview, SupervisorRun, SupervisorRunStatus, SupervisorVerdict, WorkerResult,
    },
    AppState,
};
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use crate::{
    memory_documents::MemoryDocument,
    memory_vector_provider::{LexicalMemoryVectorProvider, MemoryVectorProvider},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, sync::Arc};
use uuid::Uuid;

pub type ApiResult<T> = Result<T, (StatusCode, Json<ApiError>)>;

#[derive(Debug, Serialize)]
pub struct ApiError {
    error: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateSupervisorRun {
    pub title: String,
    pub objective: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default = "default_level")]
    pub level: TaskLevel,
    #[serde(default)]
    pub required_abilities: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub required_context_tokens: u64,
    #[serde(default)]
    pub privacy: Option<PrivacyRequirement>,
    /// Optional Chat whose Session initiated this supervised run.
    #[serde(default)]
    pub source_chat_id: Option<Uuid>,
    /// User message that triggered this run; used for durable idempotency.
    #[serde(default)]
    pub source_message_id: Option<Uuid>,
}
fn default_category() -> String {
    "general".into()
}
fn default_level() -> TaskLevel {
    TaskLevel::Normal
}

fn is_low_risk_quick(level: &TaskLevel, title: &str, objective: &str) -> bool {
    if *level != TaskLevel::Quick || objective.len() > 4_000 {
        return false;
    }
    let text = format!("{title} {objective}").to_ascii_lowercase();
    let high_risk_terms = [
        "delete",
        "drop table",
        "truncate",
        "migration",
        "deploy",
        "production",
        "security",
        "authentication",
        "authorization",
        "password",
        "secret",
        "payment",
        "financial",
        "medical",
        "legal",
        "execute command",
        "shell",
        "database",
        "credential",
        "account access",
    ];
    !high_risk_terms.iter().any(|term| text.contains(term))
}

fn task_risk_score(title: &str, objective: &str) -> f64 {
    let text = format!("{title} {objective}").to_ascii_lowercase();
    let high_risk_terms = [
        "delete",
        "drop table",
        "truncate",
        "migration",
        "deploy",
        "production",
        "security",
        "authentication",
        "authorization",
        "password",
        "secret",
        "payment",
        "financial",
        "medical",
        "legal",
        "execute command",
        "shell",
        "database",
        "credential",
        "account access",
    ];
    if high_risk_terms.iter().any(|term| text.contains(term)) {
        0.95
    } else {
        0.25
    }
}

fn task_ambiguity(title: &str, objective: &str) -> f64 {
    let text = format!("{title} {objective}").to_ascii_lowercase();
    let vague_terms = [
        "somehow",
        "maybe",
        "some stuff",
        "etc",
        "as needed",
        "make it better",
        "figure it out",
    ];
    let vague_count = vague_terms
        .iter()
        .filter(|term| text.contains(**term))
        .count();
    if vague_count >= 2 || objective.len() > 8_000 {
        0.85
    } else if vague_count == 1 || objective.len() > 4_000 {
        0.65
    } else {
        0.20
    }
}

fn configured_curated_models(category: &str) -> Vec<Uuid> {
    let suffix: String = category
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    let key = format!("FUTURE_CURATED_MODELS_{suffix}");
    std::env::var(key)
        .unwrap_or_default()
        .split(',')
        .filter_map(|value| Uuid::parse_str(value.trim()).ok())
        .take(6)
        .collect()
}

async fn persist_created_run(
    state: &AppState,
    user: &AuthenticatedUser,
    run: SupervisorRun,
) -> ApiResult<SupervisorRun> {
    let related_entities = run
        .assignment_decisions
        .iter()
        .cloned()
        .map(StoredEntity::AssignmentDecision)
        .collect();
    state
        .persist_entity(
            StoredEntity::SupervisorRun(run.clone()),
            related_entities,
            AuditEvent::attributed(
                format!("human:{}", user.user_id),
                Some(run.workspace_id),
                "supervisor_run.created",
                "supervisor_run",
                run.id.to_string(),
                json!({
                    "status": run.status, "assignment_level": run.assignment_level,
                    "assignment_decisions": run.assignment_decisions.len(),
                    "assignment_notice": run.assignment_notice
                }),
            ),
        )
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Supervisor run could not be persisted.",
            )
        })?;
    state
        .supervisor_runs
        .write()
        .await
        .insert(run.id, run.clone());
    state.publish_realtime(crate::realtime::RealtimeEvent::new_for_user(
        run.workspace_id,
        run.source_chat_id,
        user.user_id,
        "supervisor.run.updated",
        json!({"run_id":run.id,"status":run.status,"version":run.version,"event":"supervisor_run.created"}),
    )).await;
    if let Err((status, _)) = persist_run_prompt_memory(state, &run).await {
        tracing::warn!(%status, run_id = %run.id, "original prompt memory indexing failed; the source chat remains indexed independently");
    }

    let session_status = match &run.status {
        SupervisorRunStatus::CollectingChecklists => run.geometry_failure.as_deref().unwrap_or(
            if !run.geometry_completed {
                "Future is mapping your prompt through Qoin geometry and retrieving relevant memory before planning."
            } else {
                "Qoin geometry and memory retrieval are complete. Future is preparing the execution plan."
            }
        ),
        SupervisorRunStatus::Discussing => {
            if !run.planning_contract_approved {
                "The planner has prepared a task graph. Two independent supervisors are debating it before specialist assignment."
            } else {
                "The two supervisors approved the execution plan. Specialists are aligning interfaces, schemas and assumptions."
            }
        }
        SupervisorRunStatus::ReadyForWorkers => {
            "Planning is complete. The assigned worker agents are ready to execute."
        }
        SupervisorRunStatus::WorkersRunning => {
            "Worker agents are executing the task and preparing deliverables."
        }
        SupervisorRunStatus::AwaitingChecks => {
            "Worker deliverables are saved. Future is checking their evidence."
        }
        SupervisorRunStatus::AwaitingReviews => {
            "Deterministic checks are complete. Independent supervisors are reviewing the deliverables."
        }
        SupervisorRunStatus::RepairRequired => {
            "The review requested changes. Future is starting a bounded repair round."
        }
        SupervisorRunStatus::Accepted => {
            "The supervised run completed and was accepted by review."
        }
        SupervisorRunStatus::Failed => {
            "The run was not accepted after the maximum repair rounds."
        }
        SupervisorRunStatus::NeedsHuman => run.needs_human_report.as_deref().unwrap_or(
            "The run needs human review and has not been marked complete."
        ),
    };
    if let (Some(chat_id), Some(chat_store)) =
        (run.source_chat_id, state.chat_memory.as_ref())
    {
        if let Err(error) = chat_store
            .append_supervisor_response(
                run.workspace_id,
                chat_id,
                run.created_by,
                run.id,
                session_status.to_owned(),
            )
            .await
        {
            tracing::warn!(%error, run_id = %run.id, "could not publish supervisor stage to source Session");
        }
        if let Some(cache) = &state.cache {
            let namespace = format!("chat-detail:{}:{}", run.workspace_id, run.created_by);
            if let Err(error) = cache.invalidate_namespace(&namespace).await {
                tracing::warn!(%error, run_id = %run.id, "source Session cache invalidation failed");
            }
        }
    }
    Ok(run)
}

#[derive(Debug, Deserialize)]
pub struct RecordChecks {
    pub checks: Vec<DeterministicCheck>,
}

fn require_run_owner(user: &AuthenticatedUser, run: &SupervisorRun) -> ApiResult<()> {
    if run.source_chat_id.is_some() && run.created_by != user.user_id {
        return Err(api_error(
            StatusCode::NOT_FOUND,
            "Supervisor run not found.",
        ));
    }
    Ok(())
}

async fn require_workspace_member(
    state: &AppState,
    user: &AuthenticatedUser,
    workspace_id: Uuid,
) -> ApiResult<()> {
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
    Ok(())
}

fn api_error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    (
        status,
        Json(ApiError {
            error: message.into(),
        }),
    )
}

fn supervisor_error(error: SupervisorError) -> (StatusCode, Json<ApiError>) {
    let status = match &error {
        SupervisorError::InvalidRunState
        | SupervisorError::DuplicateSubmission
        | SupervisorError::DuplicateDiscussionProposal
        | SupervisorError::RepairNotAvailable
        | SupervisorError::DiscussionRoundLimit
        | SupervisorError::MissingContract
        | SupervisorError::ContractImmutable
        | SupervisorError::ArbiterMustBeIndependent => StatusCode::CONFLICT,
        SupervisorError::DiscussionBudgetExceeded => StatusCode::PAYLOAD_TOO_LARGE,
        _ => StatusCode::BAD_REQUEST,
    };
    api_error(status, error.to_string())
}

async fn persist_contract_memory(
    state: &AppState,
    run: &mut SupervisorRun,
) -> ApiResult<()> {
    let Some(contract) = run.contract.clone() else {
        return Ok(());
    };
    if run.contract_memory_id == Some(contract.id) {
        return Ok(());
    }
    let repository = state.memory_documents.as_ref().ok_or_else(|| {
        api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Versioned contract memory storage is unavailable.",
        )
    })?;
    let provider: Arc<dyn MemoryVectorProvider> = state
        .memory_vector_provider
        .clone()
        .unwrap_or_else(|| Arc::new(LexicalMemoryVectorProvider::default()));
    let content = serde_json::to_string_pretty(&contract).map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The shared contract could not be serialized.",
        )
    })?;
    let value_payload = serde_json::to_value(&contract).map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The shared contract could not be serialized.",
        )
    })?;
    let now = contract.created_at;
    let mut document = MemoryDocument {
        memory_id: contract.id,
        workspace_id: run.workspace_id,
        project_id: None,
        task_id: Some(run.id),
        owner_id: None,
        scope: "task_shared".into(),
        document_type: "supervisor_contract".into(),
        version: contract.version,
        title: format!("Shared contract for {}", run.title),
        content,
        content_format: "application/json".into(),
        tags: vec!["supervisor".into(), "contract".into()],
        source: run.id.to_string(),
        source_kind: "supervisor_contract".into(),
        source_event_sequence: run.version,
        created_at: now,
        updated_at: now,
        content_hash: String::new(),
        key_metadata: serde_json::json!({}),
        value_payload,
        qkv_version: provider.model_version().to_owned(),
        qoin_vector_version: Some(provider.model_version().to_owned()),
        status: "ready".into(),
        retention_policy: Some("task_lifecycle".into()),
    };
    let key_text = format!("{} {}", document.title, document.content);
    let key = provider.key_for_text(&key_text).await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "The configured memory vector provider could not index the shared contract.",
        )
    })?;
    document.key_metadata = serde_json::json!({
        "qkv_key": key,
        "qkv_key_version": provider.model_version(),
        "qkv_source_hash": document.calculate_qkv_source_hash(),
    });
    document.content_hash = document.calculate_content_hash();
    document.validate().map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The shared contract failed memory-document validation.",
        )
    })?;
    repository.put_version(document).await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The immutable shared contract could not be persisted.",
        )
    })?;
    run.contract_memory_id = Some(contract.id);
    Ok(())
}

fn stable_run_memory_id(run_id: Uuid, kind: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("future-run-memory:{run_id}:{kind}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

async fn persist_run_memory_document(
    repository: &dyn crate::memory_documents::MemoryDocumentRepository,
    provider: &dyn MemoryVectorProvider,
    run: &SupervisorRun,
    memory_id: Uuid,
    version: u64,
    scope: &str,
    owner_id: Option<Uuid>,
    document_type: &str,
    title: String,
    content: String,
    value_payload: serde_json::Value,
    tags: Vec<String>,
    dependency_ids: Vec<Uuid>,
    fencing_token: Option<u64>,
) -> ApiResult<()> {
    let now = run.updated_at.max(run.created_at);
    let mut document = MemoryDocument {
        memory_id,
        workspace_id: run.workspace_id,
        project_id: None,
        task_id: (scope == "task_shared").then_some(run.id),
        owner_id,
        scope: scope.to_owned(),
        document_type: document_type.to_owned(),
        version,
        title,
        content,
        content_format: if document_type == "supervisor_accepted_deliverable" { "text/plain".into() } else { "application/json".into() },
        tags,
        source: run.id.to_string(),
        source_kind: document_type.to_owned(),
        source_event_sequence: run.version,
        created_at: run.created_at,
        updated_at: now,
        content_hash: String::new(),
        key_metadata: serde_json::json!({ "dependency_ids": dependency_ids.iter().map(ToString::to_string).collect::<Vec<_>>() }),
        value_payload,
        qkv_version: provider.model_version().to_owned(),
        qoin_vector_version: Some(provider.model_version().to_owned()),
        status: "ready".into(),
        retention_policy: Some("task_lifecycle".into()),
    };
    let key_text = format!("{} {} {}", document.title, document.content, document.tags.join(" "));
    let key = provider.key_for_text(&key_text).await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(StatusCode::SERVICE_UNAVAILABLE, "The configured memory vector provider could not index an accepted supervisor record.")
    })?;
    document.key_metadata["qkv_key"] = serde_json::to_value(key).unwrap_or(serde_json::Value::Null);
    document.key_metadata["qkv_key_version"] = serde_json::json!(provider.model_version());
    document.key_metadata["qkv_source_hash"] = serde_json::json!(document.calculate_qkv_source_hash());
    document.content_hash = document.calculate_content_hash();
    document.validate().map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(StatusCode::INTERNAL_SERVER_ERROR, "An accepted supervisor memory record failed validation.")
    })?;
    let write = if let Some(token) = fencing_token {
        repository.put_version_fenced(document, run.id, token).await
    } else {
        repository.put_version(document).await
    };
    write.map_err(|cause| {
        tracing::error!(error = %cause, run_id = %run.id, fencing_token = ?fencing_token, "API operation failed");
        if matches!(cause, crate::memory_documents::MemoryDocumentError::StaleFencingToken) {
            api_error(StatusCode::CONFLICT, "The supervisor lease was lost before the accepted deliverable memory write.")
        } else {
            api_error(StatusCode::INTERNAL_SERVER_ERROR, "An accepted supervisor memory record could not be persisted.")
        }
    })?;
    Ok(())
}

async fn persist_run_prompt_memory(state: &AppState, run: &SupervisorRun) -> ApiResult<()> {
    let repository = state.memory_documents.as_ref().ok_or_else(|| {
        api_error(StatusCode::SERVICE_UNAVAILABLE, "Versioned supervisor memory storage is unavailable.")
    })?;
    let provider: Arc<dyn MemoryVectorProvider> = state.memory_vector_provider.clone()
        .unwrap_or_else(|| Arc::new(LexicalMemoryVectorProvider::default()));
    let prompt_id = stable_run_memory_id(run.id, "prompt");
    persist_run_memory_document(
        repository.as_ref(), provider.as_ref(), run, prompt_id, 1,
        "task_shared", None, "supervisor_prompt",
        format!("Original prompt — {}", run.title),
        serde_json::to_string(&serde_json::json!({ "title": run.title, "objective": run.objective, "source_chat_id": run.source_chat_id })).unwrap_or_default(),
        serde_json::json!({ "title": run.title, "objective": run.objective, "source_chat_id": run.source_chat_id }),
        vec!["supervisor".into(), "original_prompt".into()],
        vec![run.id],
        None,
    ).await
}

async fn persist_terminal_run_memory(state: &AppState, run: &SupervisorRun, fencing_token: Option<u64>) -> ApiResult<()> {
    let repository = state.memory_documents.as_ref().ok_or_else(|| {
        api_error(StatusCode::SERVICE_UNAVAILABLE, "Versioned supervisor memory storage is unavailable.")
    })?;
    let provider: Arc<dyn MemoryVectorProvider> = state.memory_vector_provider.clone()
        .unwrap_or_else(|| Arc::new(LexicalMemoryVectorProvider::default()));
    let verdict_id = stable_run_memory_id(run.id, "final-verdict");
    let verdict_content = serde_json::to_string_pretty(&serde_json::json!({
        "status": run.status,
        "decision": run.decision,
        "deliverable_verdicts": run.deliverable_verdicts,
        "needs_human_report": run.needs_human_report,
        "repair_rounds_used": run.repair_rounds_used,
    })).unwrap_or_default();
    let accepted = run.status == SupervisorRunStatus::Accepted;
    persist_run_memory_document(
        repository.as_ref(), provider.as_ref(), run, verdict_id, run.version.max(1),
        if accepted { "task_shared" } else { "agent_private" },
        if accepted { None } else { Some(run.created_by) },
        "supervisor_final_verdict",
        format!("Final verification — {}", run.title),
        verdict_content.clone(),
        serde_json::from_str(&verdict_content).unwrap_or(serde_json::Value::Null),
        vec!["supervisor".into(), "final_verdict".into()],
        vec![run.id],
        fencing_token,
    ).await?;

    if !accepted { return Ok(()); }
    let fencing_token = fencing_token.ok_or_else(|| api_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Accepted deliverable memory writes require a current supervisor lease.",
    ))?;
    let artifacts = state.list_entities(EntityKind::Artifact, None).await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        api_error(StatusCode::INTERNAL_SERVER_ERROR, "Accepted deliverables could not be loaded for memory persistence.")
    })?.into_iter().filter_map(|entity| match entity {
        StoredEntity::Artifact(artifact)
            if artifact.workspace_id == run.workspace_id
                && artifact.run_id == run.id
                && run.worker_results.iter().any(|result| result.artifact_ids.iter().any(|id| id == &artifact.id.to_string())) => Some(artifact),
        _ => None,
    }).collect::<Vec<_>>();
    for artifact in artifacts {
        let contract_id = run.contract.as_ref().map(|contract| contract.id);
        let payload = serde_json::json!({
            "artifact_id": artifact.id,
            "node_id": artifact.node_id,
            "title": artifact.title,
            "content": artifact.content,
            "contract_id": contract_id,
        });
        persist_run_memory_document(
            repository.as_ref(), provider.as_ref(), run, artifact.id, artifact.attempt_number.max(1) as u64,
            "task_shared", None, "supervisor_accepted_deliverable",
            artifact.title.clone(), artifact.content.clone(),
            payload, vec!["supervisor".into(), "accepted_deliverable".into()],
            std::iter::once(run.id).chain(contract_id).collect(),
            Some(fencing_token),
        ).await?;
        if let (Some(memory_store), Some(contract_id)) = (state.memory_store.as_ref(), contract_id) {
            if let Err(error) = memory_store.upsert_structural_link(
                run.workspace_id, artifact.id, contract_id,
                crate::memory_store::MemoryLinkKind::DeliverableOf, None,
            ).await {
                tracing::warn!(%error, run_id = %run.id, artifact_id = %artifact.id, "accepted deliverable relationship link will be retried");
            }
        }
        if run.repair_rounds_used > 0 {
            if let Some(previous) = run.previous_worker_results.iter().find(|result| result.worker_id == artifact.node_id.to_string()) {
                for previous_id in &previous.artifact_ids {
                    if let Ok(previous_id) = Uuid::parse_str(previous_id) {
                        if let Some(memory_store) = state.memory_store.as_ref() {
                            if let Err(error) = memory_store.upsert_structural_link(
                                run.workspace_id, artifact.id, previous_id,
                                crate::memory_store::MemoryLinkKind::RepairOf, None,
                            ).await {
                                tracing::warn!(%error, run_id = %run.id, artifact_id = %artifact.id, "repair relationship link will be retried");
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

async fn persist_terminal_run_memory_fenced(state: &AppState, run: &SupervisorRun) -> ApiResult<()> {
    let store = state.task_graph_store.as_ref().ok_or_else(|| {
        api_error(StatusCode::SERVICE_UNAVAILABLE, "Fenced supervisor task graph storage is unavailable for terminal deliverable persistence.")
    })?;
    let owner_id = Uuid::new_v4();
    let lease_duration = std::time::Duration::from_secs(120);
    let fencing_token = store.claim_run_lease(run.id, owner_id, lease_duration).await
        .map_err(|cause| {
            tracing::error!(error = %cause, run_id = %run.id, "terminal deliverable lease could not be claimed");
            api_error(StatusCode::INTERNAL_SERVER_ERROR, "The terminal deliverable lease could not be claimed.")
        })?
        .ok_or_else(|| api_error(StatusCode::CONFLICT, "Terminal deliverable persistence is already leased by another worker."))?;

    let heartbeat_store = Arc::clone(store);
    let run_id = run.id;
    // Keep lease renewal scoped to this persistence operation. JoinSet drop
    // aborts the heartbeat if the parent request is cancelled.
    let mut heartbeat_tasks = tokio::task::JoinSet::new();
    heartbeat_tasks.spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(40)).await;
            match heartbeat_store.renew_run_lease(run_id, owner_id, fencing_token, lease_duration).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    tracing::error!(%error, run_id = %run_id, "terminal deliverable lease heartbeat failed");
                    break;
                }
            }
        }
    });
    let result = persist_terminal_run_memory(state, run, Some(fencing_token)).await;
    heartbeat_tasks.abort_all();
    while heartbeat_tasks.join_next().await.is_some() {}
    if let Err(error) = store.release_run_lease(run.id, owner_id, fencing_token).await {
        tracing::warn!(%error, run_id = %run.id, "terminal deliverable lease release failed");
    }
    result
}

async fn persist_run(
    state: &AppState,
    user: &AuthenticatedUser,
    mut run: SupervisorRun,
    event_type: &'static str,
) -> ApiResult<SupervisorRun> {
    persist_contract_memory(state, &mut run).await?;
    match &run.status {
        SupervisorRunStatus::Accepted => persist_terminal_run_memory_fenced(state, &run).await?,
        SupervisorRunStatus::NeedsHuman => persist_terminal_run_memory(state, &run, None).await?,
        _ => {}
    }
    if let Some(memory_store) = state.memory_store.as_ref() {
        if let Some(contract) = run.contract.as_ref() {
            if let Err(error) = memory_store.upsert_structural_link(
                run.workspace_id, contract.id, run.id,
                crate::memory_store::MemoryLinkKind::ContractOf, None,
            ).await {
                tracing::warn!(%error, run_id = %run.id, "contract relationship link will be retried");
            }
        }
        if let Some(chat_id) = run.source_chat_id {
            if let Err(error) = memory_store.upsert_structural_link(
                run.workspace_id, run.id, chat_id,
                crate::memory_store::MemoryLinkKind::DerivedFrom, Some(run.created_by),
            ).await {
                tracing::warn!(%error, run_id = %run.id, "source chat relationship link will be retried");
            }
        }
    }
    state
        .persist_entity(
            StoredEntity::SupervisorRun(run.clone()),
            Vec::new(),
            AuditEvent::attributed(
                format!("human:{}", user.user_id),
                Some(run.workspace_id),
                event_type,
                "supervisor_run",
                run.id.to_string(),
                json!({
                    "status": run.status,
                    "version": run.version,
                    "repair_rounds_used": run.repair_rounds_used
                }),
            ),
        )
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Supervisor run could not be persisted.",
            )
        })?;
    state
        .supervisor_runs
        .write()
        .await
        .insert(run.id, run.clone());
    let session_status = match &run.status {
        SupervisorRunStatus::CollectingChecklists => run.geometry_failure.as_deref().unwrap_or(
            if !run.geometry_completed {
                "Future is mapping your prompt through Qoin geometry and retrieving relevant memory before planning."
            } else {
                "Qoin geometry and memory retrieval are complete. Future is preparing the execution plan."
            }
        ),
        SupervisorRunStatus::Discussing => {
            if !run.planning_contract_approved {
                "The planner has prepared a task graph. Two independent supervisors are debating it before specialist assignment."
            } else {
                "The two supervisors approved the execution plan. Specialists are aligning interfaces, schemas and assumptions."
            }
        }
        SupervisorRunStatus::ReadyForWorkers => {
            "Planning is complete. The assigned worker agents are ready to execute."
        }
        SupervisorRunStatus::WorkersRunning => {
            "Worker agents are executing the task and preparing deliverables."
        }
        SupervisorRunStatus::AwaitingChecks => {
            "Worker deliverables are saved. Future is checking their evidence."
        }
        SupervisorRunStatus::AwaitingReviews => {
            "Deterministic checks are complete. Independent supervisors are reviewing the deliverables."
        }
        SupervisorRunStatus::RepairRequired => {
            "The review requested changes. Future is starting a bounded repair round."
        }
        SupervisorRunStatus::Accepted => {
            "The supervised run completed and was accepted by review."
        }
        SupervisorRunStatus::Failed => {
            "The run was not accepted after the maximum repair rounds."
        }
        SupervisorRunStatus::NeedsHuman => run.needs_human_report.as_deref().unwrap_or(
            "The run needs human review and has not been marked complete."
        ),
    };
    if let (Some(chat_id), Some(chat_store)) =
        (run.source_chat_id, state.chat_memory.as_ref())
    {
        if let Err(error) = chat_store
            .append_supervisor_response(
                run.workspace_id,
                chat_id,
                run.created_by,
                run.id,
                session_status.to_owned(),
            )
            .await
        {
            tracing::warn!(%error, run_id = %run.id, "could not publish supervisor stage to source Session");
        }
        if let Some(cache) = &state.cache {
            let namespace = format!("chat-detail:{}:{}", run.workspace_id, run.created_by);
            if let Err(error) = cache.invalidate_namespace(&namespace).await {
                tracing::warn!(%error, run_id = %run.id, "source Session cache invalidation failed");
            }
        }
    }
    Ok(run)
}

async fn find_run(
    state: &AppState,
    workspace_id: Uuid,
    run_id: Uuid,
) -> Result<SupervisorRun, (StatusCode, Json<ApiError>)> {
    let runs = state.supervisor_runs.read().await;
    runs.get(&run_id)
        .filter(|run| run.workspace_id == workspace_id)
        .cloned()
        .ok_or_else(|| api_error(StatusCode::NOT_FOUND, "Supervisor run not found."))
}


#[cfg(test)]
mod supervisor_access_tests {
    use super::*;

    fn test_user(user_id: Uuid) -> AuthenticatedUser {
        AuthenticatedUser {
            user_id,
            identity_subject: format!("test:{user_id}"),
            email: None,
            personal_workspace_id: Uuid::new_v4(),
            is_platform_admin: false,
        }
    }

    #[test]
    fn chat_linked_runs_are_private_to_their_creator() {
        let owner_id = Uuid::new_v4();
        let other_id = Uuid::new_v4();
        let mut run = SupervisorRun::new(
            Uuid::new_v4(),
            "Private Chat run".into(),
            "Verify Chat-linked supervisor access.".into(),
        )
        .unwrap();
        run.created_by = owner_id;
        run.source_chat_id = Some(Uuid::new_v4());

        assert!(require_run_owner(&test_user(owner_id), &run).is_ok());
        assert!(require_run_owner(&test_user(other_id), &run).is_err());

        // Workspace-level runs without a private Chat origin remain collaborative.
        run.source_chat_id = None;
        assert!(require_run_owner(&test_user(other_id), &run).is_ok());
    }
}
