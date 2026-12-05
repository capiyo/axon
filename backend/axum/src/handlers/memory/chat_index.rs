pub async fn index_chat_message(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id, message_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(input): Json<IndexChatMessageInput>,
) -> ApiResult<StatusCode> {
    require_member(&state, user.user_id, workspace_id).await?;
    if input.workspace_id != workspace_id
        || input.chat_id != chat_id
        || input.message_id != message_id
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Workspace, chat, and message path identifiers must match the payload.",
        ));
    }
    coordinator(&state)?
        .index_chat_message(input, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Chat message must exist and have a valid Qoin vector.",
            )
        })?;
    Ok(StatusCode::CREATED)
}


/// Return geometry derived from this user's chats in one exact model-version
/// partition. The authenticated user is part of the MongoDB query scope.
pub async fn get_chat_geometry(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    axum::extract::Query(query): axum::extract::Query<ChatGeometryQuery>,
) -> ApiResult<Json<crate::memory_store::ChatGeometrySnapshot>> {
    require_member(&state, user.user_id, workspace_id).await?;
    let model_version = query
        .model_version
        .or_else(|| {
            state
                .memory_vector_provider
                .as_ref()
                .map(|provider| provider.model_version().to_owned())
        })
        .ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Memory vector provider is unavailable."))?;
    if model_version.trim().is_empty() || model_version.len() > 256 {
        return Err(error(StatusCode::BAD_REQUEST, "A valid model_version is required."));
    }
    let store = state.memory_store.as_ref().ok_or_else(|| {
        error(StatusCode::SERVICE_UNAVAILABLE, "Chat geometry storage is unavailable.")
    })?;
    let snapshot = store
        .chat_geometry_snapshot(workspace_id, user.user_id, &model_version)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load chat geometry."))?;
    Ok(Json(snapshot))
}

#[derive(Debug, Deserialize)]
pub struct ChatGeometryQuery {
    pub model_version: Option<String>,
}
