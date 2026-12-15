use crate::auth_middleware::AuthenticatedUser;
use crate::{
    audit::AuditEvent,
    model::{
        Agent, Artifact, ConnectionMode, CreateArtifact, CreateWorkspace, RegisterAgent, Workspace,
    },
    storage::StoredEntity,
    AppState,
};
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use serde::Serialize;
use std::sync::Arc;
use uuid::Uuid;

type ApiResult<T> = Result<T, (StatusCode, Json<ApiError>)>;

#[derive(Serialize)]
pub struct Health {
    status: &'static str,
    service: &'static str,
    storage: &'static str,
    authentication: &'static str,
}

pub async fn list_audit_events(
    State(state): State<AppState>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<Vec<AuditEvent>>> {
    if !state.workspaces.read().await.contains_key(&workspace_id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ApiError {
                error: "Workspace not found.".into(),
            }),
        ));
    }
    Ok(Json(state.list_audit_events(workspace_id).await.map_err(
        |cause| storage_failure("loading audit events", cause),
    )?))
}

#[derive(Debug, Serialize)]
pub struct Readiness {
    pub ready: bool,
    pub mongodb_ready: bool,
    pub memory_documents_ready: bool,
    pub critical_workers_ready: bool,
    pub background_workers: Vec<crate::worker_health::WorkerHealth>,
}

pub async fn readiness(State(state): State<AppState>) -> (StatusCode, Json<Readiness>) {
    let mongodb_ready = state.storage_is_ready().await;
    let memory_documents_ready = match state.memory_documents.as_ref() {
        Some(repository) => repository.ping().await.is_ok(),
        None => false,
    };
    let critical_workers_ready = state.worker_health.required_workers_ready();
    let ready = mongodb_ready && memory_documents_ready && critical_workers_ready;
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(Readiness {
            ready,
            mongodb_ready,
            memory_documents_ready,
            critical_workers_ready,
            background_workers: state.worker_health.snapshot(),
        }),
    )
}

pub async fn health(State(state): State<AppState>) -> Json<Health> {
    Json(Health {
        status: "ok",
        service: "axon-api",
        storage: if state.storage_is_durable() {
            "mongodb"
        } else {
            "unavailable"
        },
        authentication: if state.google_verifier.is_some() {
            "google_id_token"
        } else {
            "not_configured"
        },
    })
}

#[derive(Debug, Serialize)]
pub struct ApiError {
    error: String,
}

fn storage_failure(
    context: &'static str,
    cause: impl std::fmt::Display,
) -> (StatusCode, Json<ApiError>) {
    tracing::error!(error = %cause, operation = context, "System API storage operation failed");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError {
            error: format!("Future could not complete the operation of {context}. Retry the request. If it continues, share the X-Request-ID with support."),
        }),
    )
}

fn bad_request(message: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiError {
            error: message.into(),
        }),
    )
}

pub async fn create_workspace(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<CreateWorkspace>,
) -> ApiResult<(StatusCode, Json<Workspace>)> {
    let name = input.name.trim();
    if name.is_empty() || name.len() > 120 {
        return Err(bad_request(
            "Workspace name must contain between 1 and 120 characters.",
        ));
    }

    let workspace = state
        .create_workspace_for_user(
            user.user_id,
            name.to_owned(),
            format!("human:{}", user.user_id),
        )
        .await
        .map_err(|cause| storage_failure("creating your workspace", cause))?;
    state
        .workspaces
        .write()
        .await
        .insert(workspace.id, workspace.clone());

    Ok((StatusCode::CREATED, Json(workspace)))
}

#[derive(Debug, Serialize)]
pub struct AuthSession {
    pub user_id: Uuid,
    pub email: Option<String>,
    pub personal_workspace_id: Uuid,
    pub is_platform_admin: bool,
}

pub async fn auth_session(Extension(user): Extension<Arc<AuthenticatedUser>>) -> Json<AuthSession> {
    Json(AuthSession {
        user_id: user.user_id,
        email: user.email.clone(),
        personal_workspace_id: user.personal_workspace_id,
        is_platform_admin: user.is_platform_admin,
    })
}

pub async fn list_workspaces(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> ApiResult<Json<Vec<Workspace>>> {
    let items = state
        .list_user_workspaces(user.user_id)
        .await
        .map_err(|cause| storage_failure("loading your workspaces", cause))?;
    Ok(Json(items))
}

pub async fn register_agent(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    Json(input): Json<RegisterAgent>,
) -> ApiResult<(StatusCode, Json<Agent>)> {
    if !user.is_platform_admin {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ApiError {
                error: "Agent discovery, qualification and registration are managed automatically by Future.".into(),
            }),
        ));
    }
    if !state.workspaces.read().await.contains_key(&workspace_id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ApiError {
                error: "Workspace not found.".into(),
            }),
        ));
    }

    let display_name = input.display_name.trim();
    let provider = input.provider.trim();
    if display_name.is_empty()
        || display_name.len() > 100
        || provider.is_empty()
        || provider.len() > 80
    {
        return Err(bad_request(
            "Agent display name and provider must be non-empty and within their length limits.",
        ));
    }

    let agent = Agent {
        id: Uuid::new_v4(),
        workspace_id,
        created_by_user_id: Some(user.user_id),
        display_name: display_name.to_owned(),
        provider: provider.to_owned(),
        avatar_url: None,
        connection_mode: ConnectionMode::Manual,
        created_at: Utc::now(),
        // Manually registered workspace agents do not inherit provider-pool
        // capabilities or trust. They must be explicitly configured before
        // participating in autonomous task routing.
        external_provider_id: String::new(),
        model_id: String::new(),
        roles: Vec::new(),
        skills: Vec::new(),
        context_length: 0,
        rate_limit_per_minute: None,
        rate_limit_per_day: None,
        token_limit_per_minute: None,
        token_limit_per_day: None,
        success_rate: 0.0,
        verified_runs: 0,
        average_latency_ms: 0,
        status: "manual".to_owned(),
        discovered: false,
        registry_model_id: None,
        canary_passed: false,
        canary_checked_at: None,
        capability_evidence: Vec::new(),
        local: false,
        data_may_be_trained_on: true,
    };
    state
        .persist_entity(
            StoredEntity::Agent(agent.clone()),
            Vec::new(),
            AuditEvent::attributed(
                format!("human:{}", user.user_id),
                Some(workspace_id),
                "agent.registered",
                "agent",
                agent.id.to_string(),
                serde_json::json!({"provider": agent.provider, "connection_mode": "manual"}),
            ),
        )
        .await
        .map_err(|cause| storage_failure("registering the agent", cause))?;
    state.agents.write().await.insert(agent.id, agent.clone());

    Ok((StatusCode::CREATED, Json(agent)))
}

pub async fn create_artifact(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    Json(input): Json<CreateArtifact>,
) -> ApiResult<(StatusCode, Json<Artifact>)> {
    if !state.workspaces.read().await.contains_key(&workspace_id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ApiError {
                error: "Workspace not found.".into(),
            }),
        ));
    }

    let title = input.title.trim();
    if title.is_empty()
        || title.len() > 200
        || input.content.is_empty()
        || input.content.len() > 512_000
    {
        return Err(bad_request(
            "Artifact title must be 1–200 characters and content must be 1–512000 bytes.",
        ));
    }

    if let Some(agent_id) = input.source_agent_id {
        let agents = state.agents.read().await;
        if !agents
            .get(&agent_id)
            .is_some_and(|agent| agent.workspace_id == workspace_id)
        {
            return Err(bad_request(
                "Source agent must belong to the target workspace.",
            ));
        }
    }

    let artifact = Artifact {
        id: Uuid::new_v4(),
        workspace_id,
        title: title.to_owned(),
        content: input.content,
        source_agent_id: input.source_agent_id,
        captured_at: Utc::now(),
        run_id: Uuid::nil(),
        node_id: Uuid::nil(),
        provider_id: String::new(),
        model_id: String::new(),
        attempt_number: 0,
        input_tokens: 0,
        output_tokens: 0,
        kind: crate::model::ArtifactKind::Output,
        verdict_passed: None,
    };
    state
        .persist_entity(
            StoredEntity::Artifact(artifact.clone()),
            Vec::new(),
            AuditEvent::attributed(
                format!("human:{}", user.user_id),
                Some(workspace_id),
                "artifact.created",
                "artifact",
                artifact.id.to_string(),
                serde_json::json!({ "title": artifact.title, "source_agent_id": artifact.source_agent_id }),
            ),
        )
        .await
        .map_err(|cause| storage_failure("creating the artifact", cause))?;
    state
        .artifacts
        .write()
        .await
        .insert(artifact.id, artifact.clone());

    Ok((StatusCode::CREATED, Json(artifact)))
}

pub async fn list_agents(
    State(state): State<AppState>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<Vec<Agent>>> {
    if !state.workspaces.read().await.contains_key(&workspace_id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ApiError {
                error: "Workspace not found.".into(),
            }),
        ));
    }

    let mut agents: Vec<_> = state
        .agents
        .read()
        .await
        .values()
        .filter(|agent| {
            agent.workspace_id == workspace_id
                // Provider-pool agents are global configured runtimes (nil
                // workspace), shared by eligible workspace members. They
                // must be visible here; otherwise the UI reports zero agents
                // even when the backend has loaded provider runtimes.
                || (agent.workspace_id.is_nil()
                    && matches!(&agent.connection_mode, ConnectionMode::Configured))
        })
        .cloned()
        .collect();
    agents.sort_by_key(|agent| (agent.workspace_id.is_nil(), agent.created_at));
    Ok(Json(agents))
}

pub async fn list_artifacts(
    State(state): State<AppState>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<Vec<Artifact>>> {
    if !state.workspaces.read().await.contains_key(&workspace_id) {
        return Err((
            StatusCode::NOT_FOUND,
            Json(ApiError {
                error: "Workspace not found.".into(),
            }),
        ));
    }

    let mut artifacts: Vec<_> = state
        .artifacts
        .read()
        .await
        .values()
        .filter(|artifact| artifact.workspace_id == workspace_id)
        .cloned()
        .collect();
    artifacts.sort_by_key(|artifact| artifact.captured_at);
    Ok(Json(artifacts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn health_reports_mongodb_unavailable_without_a_repository() {
        let response = crate::app(AppState::default())
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["storage"], "unavailable");
        assert_eq!(value["authentication"], "not_configured");
    }

    #[tokio::test]
    async fn readiness_fails_closed_without_mongodb_and_memory_documents() {
        let response = crate::app(AppState::default())
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["ready"], false);
        assert_eq!(value["mongodb_ready"], false);
        assert_eq!(value["memory_documents_ready"], false);
    }
}
