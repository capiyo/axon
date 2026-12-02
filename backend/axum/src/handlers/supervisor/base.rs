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
        SupervisorReview, SupervisorRun, SupervisorRunStatus, SupervisorVerdict, WorkerResult,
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
    let key = format!("AXON_CURATED_MODELS_{suffix}");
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
        .map_err(|_| {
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
        SupervisorRunStatus::CollectingChecklists => {
            "Axon is preparing the acceptance checklist with independent planning agents."
        }
        SupervisorRunStatus::Discussing => {
            "Specialists are aligning interfaces, schemas and assumptions before work begins."
        }
        SupervisorRunStatus::ReadyForWorkers => {
            "Planning is complete. The assigned worker agents are ready to execute."
        }
        SupervisorRunStatus::WorkersRunning => {
            "Worker agents are executing the task and preparing deliverables."
        }
        SupervisorRunStatus::AwaitingChecks => {
            "Worker deliverables are saved. Axon is checking their evidence."
        }
        SupervisorRunStatus::AwaitingReviews => {
            "Deterministic checks are complete. Independent supervisors are reviewing the deliverables."
        }
        SupervisorRunStatus::RepairRequired => {
            "The review requested changes. Axon is starting a bounded repair round."
        }
        SupervisorRunStatus::Accepted => {
            "The supervised run completed and was accepted by review."
        }
        SupervisorRunStatus::Failed => {
            "The run was not accepted after the maximum repair rounds."
        }
        SupervisorRunStatus::NeedsHuman => {
            "The run needs human review because the repair limit was reached."
        }
        SupervisorRunStatus::NeedsHuman => {
            "The run needs human review because the repair limit was reached."
        }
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
            .map_err(|_| {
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
    let content = serde_json::to_string_pretty(&contract).map_err(|_| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The shared contract could not be serialized.",
        )
    })?;
    let value_payload = serde_json::to_value(&contract).map_err(|_| {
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
    let key = provider.key_for_text(&key_text).await.map_err(|_| {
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
    document.validate().map_err(|_| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The shared contract failed memory-document validation.",
        )
    })?;
    repository.put_version(document).await.map_err(|_| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The immutable shared contract could not be persisted.",
        )
    })?;
    run.contract_memory_id = Some(contract.id);
    Ok(())
}

async fn persist_run(
    state: &AppState,
    user: &AuthenticatedUser,
    mut run: SupervisorRun,
    event_type: &'static str,
) -> ApiResult<SupervisorRun> {
    persist_contract_memory(state, &mut run).await?;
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
        .map_err(|_| {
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
        SupervisorRunStatus::CollectingChecklists => {
            "Axon is preparing the acceptance checklist with independent planning agents."
        }
        SupervisorRunStatus::Discussing => {
            "Specialists are aligning interfaces, schemas and assumptions before work begins."
        }
        SupervisorRunStatus::ReadyForWorkers => {
            "Planning is complete. The assigned worker agents are ready to execute."
        }
        SupervisorRunStatus::WorkersRunning => {
            "Worker agents are executing the task and preparing deliverables."
        }
        SupervisorRunStatus::AwaitingChecks => {
            "Worker deliverables are saved. Axon is checking their evidence."
        }
        SupervisorRunStatus::AwaitingReviews => {
            "Deterministic checks are complete. Independent supervisors are reviewing the deliverables."
        }
        SupervisorRunStatus::RepairRequired => {
            "The review requested changes. Axon is starting a bounded repair round."
        }
        SupervisorRunStatus::Accepted => {
            "The supervised run completed and was accepted by review."
        }
        SupervisorRunStatus::Failed => {
            "The run was not accepted after the maximum repair rounds."
        }
        SupervisorRunStatus::NeedsHuman => {
            "The run needs human review because the repair limit was reached."
        }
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
