use crate::{
    auth_middleware::{AuthenticatedAgent, AuthenticatedUser},
    memory_architecture::{
        qkv_attention, AttentionMemory, AttentionQuery, HandoverContext, HandoverRequest, ParetoPolicy,
        IndexChatMessageInput, IndexMemoryInput, MemoryEpoch, ProgressiveRetrieval,
        ProgressiveRetrievalRequest, QoinVector,
    },
    memory_documents::MemoryDocument,
    memory_intelligence::{
        retrieve_memories_with_config, IndexedMemory, MemoryQuery, MemoryStatus, MemoryVector,
        MemoryVisibility, QoinScoringConfig, ScoreBreakdown,
    },
    memory_vector_provider::{
        validate_memory_key, LexicalMemoryVectorProvider, MemoryVectorProvider,
        MemoryVectorProviderError,
    },
    AppState,
};
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use uuid::Uuid;

pub type ApiResult<T> = Result<T, (StatusCode, Json<ApiError>)>;
#[derive(Debug, Serialize)]
pub struct ApiError {
    error: String,
}
fn error(status: StatusCode, message: &str) -> (StatusCode, Json<ApiError>) {
    (
        status,
        Json(ApiError {
            error: message.into(),
        }),
    )
}
async fn require_agent_owner(
    state: &AppState,
    user_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
) -> ApiResult<()> {
    if state.is_agent_owner(user_id, workspace_id, agent_id).await {
        Ok(())
    } else {
        Err(error(
            StatusCode::NOT_FOUND,
            "Agent not found for this user in the workspace.",
        ))
    }
}

async fn require_member(state: &AppState, user_id: Uuid, workspace_id: Uuid) -> ApiResult<()> {
    let member = state
        .is_workspace_member(user_id, workspace_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not verify workspace membership.",
            )
        })?;
    if member {
        Ok(())
    } else {
        Err(error(
            StatusCode::FORBIDDEN,
            "Workspace membership is required.",
        ))
    }
}
fn coordinator(state: &AppState) -> ApiResult<&crate::memory_architecture::MemoryEpochCoordinator> {
    state.memory_epochs.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Memory coordination is unavailable.",
        )
    })
}


