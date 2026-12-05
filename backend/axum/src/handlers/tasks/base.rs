use crate::auth_middleware::AuthenticatedUser;
use crate::{
    audit::AuditEvent,
    model::{Artifact, CreateTask, SubmitTask, Task, TaskStatus, TaskTransition, TransitionTask},
    storage::StoredEntity,
    AppState,
};
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Arc};
use uuid::Uuid;

type TaskResult<T> = Result<T, (StatusCode, Json<TaskApiError>)>;

#[derive(Debug, Serialize)]
pub struct TaskApiError {
    error: String,
    current_version: Option<u64>,
}

fn storage_failure(operation: &'static str, cause: impl std::fmt::Display) -> (StatusCode, Json<TaskApiError>) {
    tracing::error!(error = %cause, operation, "Task API storage operation failed");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("Future could not complete the operation of {operation}. Retry the request. If it continues, share the X-Request-ID with support."),
    )
}

fn error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<TaskApiError>) {
    (
        status,
        Json(TaskApiError {
            error: message.into(),
            current_version: None,
        }),
    )
}

