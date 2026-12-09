use crate::{
    auth_middleware::AuthenticatedUser,
    chat_memory::{
        Chat, ChatDetail, CreateChat, CreateMemoryEntry, CreateMessage, EditMemoryEntry,
    },
    AppState,
};
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    Json,
};
use serde::Serialize;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

pub type ApiResult<T> = Result<T, (StatusCode, Json<ApiError>)>;

#[derive(Debug, Serialize)]
pub struct ApiError {
    error: String,
}

fn internal_error(
    operation: &'static str,
    cause: impl std::fmt::Display,
    message: &'static str,
) -> (StatusCode, Json<ApiError>) {
    tracing::error!(error = %cause, operation, "Chat API operation failed");
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        &format!("{message} If this continues, share the X-Request-ID with support."),
    )
}

fn error(status: StatusCode, message: &str) -> (StatusCode, Json<ApiError>) {
    (
        status,
        Json(ApiError {
            error: message.into(),
        }),
    )
}

fn store(
    state: &AppState,
) -> Result<&crate::chat_memory::ChatMemoryStore, (StatusCode, Json<ApiError>)> {
    state.chat_memory.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Persistent chat storage is unavailable.",
        )
    })
}

fn actor(user: &AuthenticatedUser) -> String {
    format!("human:{}", user.user_id)
}

async fn attach_supervisor_runs(state: &AppState, owner_id: Uuid, detail: &mut ChatDetail) {
    let mut runs = state
        .supervisor_runs
        .read()
        .await
        .values()
        .filter(|run| {
            run.workspace_id == detail.chat.workspace_id
                && run.created_by == owner_id
                && run.source_chat_id == Some(detail.chat.id)
        })
        .cloned()
        .collect::<Vec<_>>();
    runs.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    runs.truncate(5);
    detail.supervisor_runs = runs;
}

async fn index_chat_message_epoch(
    coordinator: Option<crate::memory_architecture::MemoryEpochCoordinator>,
    workspace_id: Uuid,
    owner_id: Uuid,
    message: &crate::chat_memory::ChatMessage,
    provider: &dyn crate::memory_vector_provider::MemoryVectorProvider,
) -> Result<(), String> {
    let coordinator =
        coordinator.ok_or_else(|| "memory epoch coordinator is unavailable".to_owned())?;
    let vector = provider
        .key_for_text(&message.content)
        .await
        .map_err(|error| format!("chat message embedding failed: {error}"))?;
    coordinator
        .index_chat_message(
            crate::memory_architecture::IndexChatMessageInput {
                workspace_id,
                chat_id: message.chat_id,
                message_id: message.id,
                vector,
                tags: std::collections::BTreeSet::new(),
                dependency_ids: std::collections::BTreeSet::new(),
                evidence_score: 0.5,
            },
            owner_id,
        )
        .await
        .map_err(|error| format!("chat memory epoch indexing failed: {error}"))
}

async fn index_chat_history(
    state: &AppState,
    workspace_id: Uuid,
    owner_id: Uuid,
    messages: &[crate::chat_memory::ChatMessage],
) {
    let (Some(memory_store), Some(vector_provider)) = (
        state.memory_store.as_ref(),
        state.memory_vector_provider.as_ref(),
    ) else {
        return;
    };
    for message in messages {
        let status = match memory_store
            .index_chat_message(
                workspace_id,
                owner_id,
                message.chat_id,
                message.id,
                &message.role,
                &message.content,
                message.created_at.clone(),
                vector_provider.as_ref(),
            )
            .await
        {
            Ok(()) => match index_chat_message_epoch(
                state.memory_epochs.clone(),
                workspace_id,
                owner_id,
                message,
                vector_provider.as_ref(),
            )
            .await
            {
                Ok(()) => "indexed",
                Err(index_error) => {
                    tracing::warn!(
                        %index_error,
                        %workspace_id,
                        chat_id = %message.chat_id,
                        message_id = %message.id,
                        "chat message geometry indexed but memory epoch indexing failed"
                    );
                    "failed"
                }
            },
            Err(index_error) => {
                tracing::warn!(
                    %index_error,
                    %workspace_id,
                    chat_id = %message.chat_id,
                    message_id = %message.id,
                    "chat message saved but numerical history indexing failed"
                );
                "failed"
            }
        };
        if let Some(chat_store) = state.chat_memory.as_ref() {
            if let Err(status_error) = chat_store
                .set_message_index_status(
                    workspace_id,
                    message.chat_id,
                    owner_id,
                    message.id,
                    status,
                )
                .await
            {
                tracing::warn!(%status_error, message_id = %message.id, "chat message index status could not be updated");
            }
        }
    }
}

/// Deterministic cost guard: greetings and acknowledgements never start a
/// supervisor run. Anything else, including very short task requests, does.
pub(super) fn is_trivial_message(content: &str) -> bool {
    const TRIVIAL: &[&str] = &[
        "hi",
        "hello",
        "hey",
        "yo",
        "thanks",
        "thank you",
        "thank you so much",
        "thanks a lot",
        "thx",
        "ty",
        "ok",
        "okay",
        "k",
        "cool",
        "great",
        "nice",
        "good",
        "awesome",
        "perfect",
        "yes",
        "no",
        "yep",
        "nope",
        "sure",
        "bye",
        "goodbye",
        "good morning",
        "good evening",
        "good night",
        "got it",
        "noted",
        "alright",
        "lol",
    ];
    let normalized = content
        .to_lowercase()
        .chars()
        .map(|character| {
            if character.is_alphanumeric() {
                character
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    normalized.is_empty() || TRIVIAL.contains(&normalized.as_str())
}

/// Route conversational/explanation turns through the normal chat answer path.
/// Only explicit requests to produce or change something start autonomous agents.
pub(super) fn requires_agent_execution(content: &str) -> bool {
    if is_trivial_message(content) { return false; }
    let normalized = content.to_ascii_lowercase().chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect::<String>();
    let normalized = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    const ACTIONS: &[&str] = &[
        "implement", "build", "create", "make", "develop", "code", "write", "fix",
        "debug", "refactor", "modify", "change", "update", "integrate", "migrate",
        "deploy", "configure", "install", "remove", "delete", "add", "generate",
        "design", "test", "edit", "rewrite", "optimize", "connect", "hook", "wire",
        "ship", "commit", "push", "pull request",
    ];
    if ACTIONS.iter().any(|action| normalized.split_whitespace().any(|word| word == *action)
        || normalized.contains(action)) { return true; }
    const EXPLANATION_PREFIXES: &[&str] = &[
        "what is ", "what are ", "what does ", "why is ", "why are ", "why does ",
        "how does ", "how do ", "how is ", "how are ", "explain ", "define ",
        "meaning of ", "difference between ", "who is ", "when did ", "where is ",
        "tell me about ", "can you explain ", "could you explain ",
    ];
    if EXPLANATION_PREFIXES.iter().any(|prefix| normalized.starts_with(prefix)) { return false; }
    !(normalized.split_whitespace().count() <= 24 && content.trim_end().ends_with('?'))
}

async fn index_chat_message_before_intake(
    state: &AppState,
    workspace_id: Uuid,
    owner_id: Uuid,
    message: &crate::chat_memory::ChatMessage,
) {
    let (Some(chat_store), Some(memory_store), Some(vector_provider)) = (
        state.chat_memory.as_ref(),
        state.memory_store.as_ref(),
        state.memory_vector_provider.as_ref(),
    ) else {
        tracing::warn!(
            %workspace_id,
            chat_id = %message.chat_id,
            message_id = %message.id,
            "chat geometry indexing is unavailable; autonomous execution will remain blocked by its geometry gate"
        );
        return;
    };
    let status = match memory_store
        .index_chat_message(
            workspace_id,
            owner_id,
            message.chat_id,
            message.id,
            &message.role,
            &message.content,
            message.created_at.clone(),
            vector_provider.as_ref(),
        )
        .await
    {
        Ok(()) => match index_chat_message_epoch(
            state.memory_epochs.clone(),
            workspace_id,
            owner_id,
            message,
            vector_provider.as_ref(),
        )
        .await
        {
            Ok(()) => "indexed",
            Err(index_error) => {
                tracing::warn!(
                    %index_error,
                    %workspace_id,
                    chat_id = %message.chat_id,
                    message_id = %message.id,
                    "chat message vector indexed but Qoin memory epoch indexing failed"
                );
                "failed"
            }
        },
        Err(index_error) => {
            tracing::warn!(
                %index_error,
                %workspace_id,
                chat_id = %message.chat_id,
                message_id = %message.id,
                "chat message geometry indexing failed; durable backfill will retry"
            );
            "failed"
        }
    };
    if let Err(status_error) = chat_store
        .set_message_index_status(workspace_id, message.chat_id, owner_id, message.id, status)
        .await
    {
        tracing::warn!(%status_error, message_id = %message.id, "chat message geometry index status could not be updated");
    }
}

async fn index_chat_detail(state: &AppState, owner_id: Uuid, detail: &ChatDetail) {
    index_chat_history(state, detail.chat.workspace_id, owner_id, &detail.messages).await;
    let (Some(memory_store), Some(vector_provider)) = (
        state.memory_store.as_ref(),
        state.memory_vector_provider.as_ref(),
    ) else {
        return;
    };
    let approved_memory = detail
        .memory
        .iter()
        .filter(|entry| entry.status == "approved")
        .take(30)
        .map(|entry| format!("- [{}] {}", entry.entry_type, entry.text))
        .collect::<Vec<_>>()
        .join("\n");
    let recent_messages = detail
        .messages
        .iter()
        .rev()
        .take(24)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|message| {
            format!(
                "[{}] {}",
                message.role,
                message.content.chars().take(1_200).collect::<String>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let accepted_agent_work = detail
        .supervisor_runs
        .iter()
        .filter(|run| run.status == crate::supervisor::SupervisorRunStatus::Accepted)
        .take(5)
        .map(|run| {
            let deliverables = run
                .worker_results
                .iter()
                .map(|result| format!("- {}", result.summary))
                .collect::<Vec<_>>()
                .join("\n");
            let review = run
                .decision
                .as_ref()
                .map(|decision| decision.reasons.join("\n"))
                .unwrap_or_default();
            format!(
                "Accepted project work: {}\nObjective: {}\nDeliverables:\n{}\nReview:\n{}",
                run.title, run.objective, deliverables, review
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let summary = format!(
        "Conversation title: {}\nApproved conversation memories:\n{}\nAccepted agent work:\n{}\nRecent conversation history:\n{}",
        detail.chat.title,
        approved_memory,
        accepted_agent_work,
        recent_messages,
    )
    .chars()
    .take(12_000)
    .collect::<String>();
    if let Err(index_error) = memory_store
        .index_chat_summary(
            detail.chat.workspace_id,
            owner_id,
            detail.chat.id,
            &summary,
            detail.chat.updated_at.clone(),
            vector_provider.as_ref(),
        )
        .await
    {
        tracing::warn!(
            %index_error,
            chat_id = %detail.chat.id,
            "chat summary embedding could not be updated"
        );
    }
}

async fn require_workspace_member(
    state: &AppState,
    user: &AuthenticatedUser,
    workspace_id: Uuid,
) -> ApiResult<()> {
    match state.is_workspace_member(user.user_id, workspace_id).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(error(StatusCode::NOT_FOUND, "Workspace not found.")),
        Err(cause) => Err(internal_error(
            "checking workspace membership",
            cause,
            "Future could not verify workspace access.",
        )),
    }
}

pub async fn list_chats(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
) -> ApiResult<Json<Vec<Chat>>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let chats = store(&state)?
        .list_chats_for_user(workspace_id, user.user_id)
        .await
        .map_err(|cause| internal_error("loading chats", cause, "Future could not load chats."))?;
    Ok(Json(chats))
}

pub async fn create_chat(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(workspace_id): Path<Uuid>,
    Json(input): Json<CreateChat>,
) -> ApiResult<(StatusCode, Json<Chat>)> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let title = input.title.trim();
    if title.is_empty() || title.len() > 160 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Chat title must contain 1–160 characters.",
        ));
    }
    let chat = store(&state)?
        .create_chat(workspace_id, user.user_id, &actor(&user), title.to_owned())
        .await
        .map_err(|cause| {
            internal_error(
                "creating a chat",
                cause,
                "Future could not create the conversation.",
            )
        })?;
    Ok((StatusCode::CREATED, Json(chat)))
}

pub async fn get_chat(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ChatDetail>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let cache_namespace = format!("chat-detail:{}:{}", workspace_id, user.user_id);
    let cache_key = chat_id.to_string();
    if let Some(cache) = &state.cache {
        match cache.get(&cache_namespace, &cache_key).await {
            Ok(Some(value)) => {
                if let Ok(mut detail) = serde_json::from_value::<ChatDetail>(value) {
                    attach_supervisor_runs(&state, user.user_id, &mut detail).await;
                    index_chat_detail(&state, user.user_id, &detail).await;
                    return Ok(Json(detail));
                }
                let _ = cache.invalidate(&cache_namespace, &cache_key).await;
            }
            Ok(None) => {}
            Err(cache_error) => tracing::warn!(%cache_error, "chat detail cache read failed"),
        }
    }
    let detail = store(&state)?
        .get_chat_for_user(workspace_id, chat_id, user.user_id)
        .await
        .map_err(|cause| {
            internal_error(
                "loading a chat",
                cause,
                "Future could not load this conversation.",
            )
        })?;
    let mut detail = detail.ok_or_else(|| error(StatusCode::NOT_FOUND, "Chat not found."))?;
    attach_supervisor_runs(&state, user.user_id, &mut detail).await;
    index_chat_history(&state, workspace_id, user.user_id, &detail.messages).await;
    if let Some(cache) = &state.cache {
        match serde_json::to_value(&detail) {
            Ok(value) => {
                if let Err(cache_error) = cache
                    .set(&cache_namespace, &cache_key, value, Duration::from_secs(20))
                    .await
                {
                    tracing::warn!(%cache_error, "chat detail cache write failed");
                }
            }
            Err(cache_error) => {
                tracing::warn!(%cache_error, "chat detail cache serialization failed")
            }
        }
    }
    Ok(Json(detail))
}

pub async fn mark_chat_read(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let updated = store(&state)?
        .mark_chat_read(workspace_id, chat_id, user.user_id)
        .await
        .map_err(|cause| {
            internal_error(
                "updating chat read state",
                cause,
                "Future could not update the read status.",
            )
        })?;
    if updated {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(error(StatusCode::NOT_FOUND, "Chat not found."))
    }
}

pub async fn toggle_chat_like(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let is_liked = store(&state)?
        .toggle_chat_like(workspace_id, chat_id, user.user_id, &actor(&user))
        .await
        .map_err(|cause| {
            internal_error(
                "updating a chat reaction",
                cause,
                "Future could not update your reaction.",
            )
        })?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Chat not found."))?;
    Ok(Json(serde_json::json!({"is_liked": is_liked})))
}

pub async fn append_message(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id)): Path<(Uuid, Uuid)>,
    Json(mut input): Json<CreateMessage>,
) -> ApiResult<(StatusCode, Json<crate::chat_memory::ChatMessage>)> {
    require_workspace_member(&state, &user, workspace_id).await?;
    input.role = input.role.trim().to_ascii_lowercase();
    if !["user", "assistant", "system"].contains(&input.role.as_str()) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Message role must be user, assistant, or system.",
        ));
    }
    if input.content.trim().is_empty() || input.content.len() > 256_000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Message content must contain 1–256000 bytes.",
        ));
    }
    if input.role != "assistant" && input.answered_by.is_some() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "answered_by is only valid for assistant messages.",
        ));
    }
    input.content = input.content.trim().to_owned();
    let message = store(&state)?
        .append_message(workspace_id, chat_id, &actor(&user), input)
        .await
        .map_err(|cause| {
            internal_error(
                "saving a chat message",
                cause,
                "Future could not save your message.",
            )
        })?;
    let message = message.ok_or_else(|| error(StatusCode::NOT_FOUND, "Chat not found."))?;
    state.publish_realtime(crate::realtime::RealtimeEvent::new_for_user(
        workspace_id,
        Some(chat_id),
        user.user_id,
        "chat.message.created",
        serde_json::json!({"message_id": message.id, "role": message.role, "created_at": message.created_at}),
    )).await;
    if let Ok(Some(detail)) = store(&state)?
        .get_chat_for_user(workspace_id, chat_id, user.user_id)
        .await
    {
        if detail.chat.owner_id != user.user_id {
            if let Err(notification_error) = state
                .create_notification(
                    detail.chat.owner_id,
                    Some(workspace_id),
                    "chat.message",
                    "chat",
                    chat_id,
                    "New message in your conversation",
                    &message.content.chars().take(180).collect::<String>(),
                    user.user_id,
                )
                .await
            {
                tracing::warn!(%notification_error, chat_id = %chat_id, "chat message notification could not be delivered");
            }
        }
    }
    // Finish the first geometry write before autonomous intake starts. Every
    // downstream agent must be able to retrieve this prompt from Qoin memory;
    // the durable backfill worker remains responsible for transient failures.
    index_chat_message_before_intake(&state, workspace_id, user.user_id, &message).await;

    // Every human message is an autonomous-workflow trigger. Keep the chat
    // write response fast while handing the persisted message to the existing
    // supervisor intake path; that path persists the run and starts execution.
    let intake_limits = crate::intake_guard::IntakeLimits::from_env();
    let intake_decision = if message.role == "user" && requires_agent_execution(&message.content) {
        let runs = state.supervisor_runs.read().await;
        let decision = crate::intake_guard::evaluate_intake(
            runs.values(), user.user_id, chrono::Utc::now(), &intake_limits,
        );
        if decision != crate::intake_guard::IntakeDecision::Allow {
            decision
        } else {
            let active_runs = runs.values().filter(|run| {
                run.created_by == user.user_id && !matches!(
                    &run.status,
                    crate::supervisor::SupervisorRunStatus::Accepted
                        | crate::supervisor::SupervisorRunStatus::Failed
                        | crate::supervisor::SupervisorRunStatus::NeedsHuman
                )
            }).count();
            if state.try_reserve_intake_slot(user.user_id, active_runs, intake_limits.max_active_runs) {
                crate::intake_guard::IntakeDecision::Allow
            } else {
                crate::intake_guard::IntakeDecision::TooManyActive
            }
        }
    } else {
        crate::intake_guard::IntakeDecision::Allow
    };
    if let (Some(notice), Some(chat_store)) = (intake_decision.notice(&intake_limits), state.chat_memory.as_ref()) {
        let author = crate::chat_memory::MessageAuthor {
            agent_id: "future".to_owned(),
            display_name: "Future".to_owned(),
            avatar_url: None,
            role: "system".to_owned(),
            stage: format!("intake_limit_{}", message.id),
            node_id: None,
            run_id: message.id.to_string(),
        };
        if let Err(error) = chat_store
            .append_agent_message(workspace_id, chat_id, user.user_id, author, notice)
            .await
        {
            tracing::warn!(%error, chat_id = %chat_id, "intake limit notice could not be stored");
        }
    }
    if message.role == "user"
        && requires_agent_execution(&message.content)
        && intake_decision == crate::intake_guard::IntakeDecision::Allow
    {
        let supervisor_state = state.clone();
        let supervisor_user = (*user).clone();
        let objective = message.content.clone();
        let message_id = message.id;
        let title = objective
            .lines()
            .next()
            .unwrap_or("New conversation")
            .trim()
            .chars()
            .take(160)
            .collect::<String>();
        let title = if title.is_empty() {
            "New conversation".to_owned()
        } else {
            title
        };
        let reservation_user_id = supervisor_user.user_id;
        tokio::spawn(async move {
            let request = crate::handlers::supervisor::CreateSupervisorRun {
                title,
                objective,
                category: "general".to_owned(),
                level: crate::model_registry::TaskLevel::Normal,
                required_abilities: Default::default(),
                required_context_tokens: 0,
                privacy: None,
                source_chat_id: Some(chat_id),
                source_message_id: Some(message_id),
            };
            let create_result = crate::handlers::supervisor::create_run(
                State(supervisor_state.clone()),
                Extension(Arc::new(supervisor_user)),
                Path(workspace_id),
                Json(request),
            ).await;
            supervisor_state.release_intake_slot(reservation_user_id);
            if let Err((status, _)) = create_result {
                tracing::error!(
                    %status,
                    %workspace_id,
                    %chat_id,
                    message_id = %message_id,
                    "autonomous supervisor intake failed after the user message was persisted"
                );
            }
        });
    }

    if let Some(cache) = &state.cache {
        let namespace = format!("chat-detail:{}:{}", workspace_id, user.user_id);
        if let Err(cache_error) = cache.invalidate_namespace(&namespace).await {
            tracing::warn!(%cache_error, "chat detail cache invalidation failed");
        }
    }
    Ok((StatusCode::CREATED, Json(message)))
}

pub async fn archive_chat(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let archived = store(&state)?
        .archive_chat(workspace_id, chat_id, &actor(&user))
        .await
        .map_err(|cause| {
            internal_error(
                "archiving a chat",
                cause,
                "Future could not archive this conversation.",
            )
        })?;
    if archived {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(error(StatusCode::NOT_FOUND, "Chat not found."))
    }
}

pub async fn create_memory_entry(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id)): Path<(Uuid, Uuid)>,
    Json(mut input): Json<CreateMemoryEntry>,
) -> ApiResult<(StatusCode, Json<crate::chat_memory::MemoryEntry>)> {
    require_workspace_member(&state, &user, workspace_id).await?;
    input.entry_type = input.entry_type.trim().to_ascii_lowercase();
    if !["decision", "fact", "constraint", "open_task", "note"].contains(&input.entry_type.as_str())
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Memory type must be decision, fact, constraint, open_task, or note.",
        ));
    }
    if input.text.trim().is_empty() || input.text.len() > 4000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Memory text must contain 1–4000 bytes.",
        ));
    }
    input.text = input.text.trim().to_owned();
    let entry = store(&state)?
        .create_memory_entry(workspace_id, chat_id, &actor(&user), input)
        .await
        .map_err(|cause| {
            internal_error(
                "creating a chat memory entry",
                cause,
                "Future could not save this memory entry.",
            )
        })?;
    entry
        .map(|item| (StatusCode::CREATED, Json(item)))
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Chat not found."))
}

pub async fn mutate_memory_entry(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, chat_id, entry_id, action)): Path<(Uuid, Uuid, Uuid, String)>,
    input: Option<Json<EditMemoryEntry>>,
) -> ApiResult<Json<crate::chat_memory::MemoryEntry>> {
    require_workspace_member(&state, &user, workspace_id).await?;
    let action = action.to_ascii_lowercase();
    if !["approve", "reject", "edit", "delete"].contains(&action.as_str()) {
        return Err(error(StatusCode::NOT_FOUND, "Memory action not found."));
    }
    let edit = if action == "edit" {
        let Some(Json(value)) = input else {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "An edited memory text is required.",
            ));
        };
        if value.text.trim().is_empty() || value.text.len() > 4000 {
            return Err(error(
                StatusCode::BAD_REQUEST,
                "Memory text must contain 1–4000 bytes.",
            ));
        }
        Some(EditMemoryEntry {
            text: value.text.trim().to_owned(),
            reason: value.reason,
        })
    } else {
        None
    };
    let entry = store(&state)?
        .mutate_memory_entry(
            workspace_id,
            chat_id,
            entry_id,
            &actor(&user),
            &action,
            edit,
        )
        .await
        .map_err(|cause| {
            internal_error(
                "updating a chat memory entry",
                cause,
                "Future could not update this memory entry.",
            )
        })?;
    entry
        .map(Json)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Memory entry not found."))
}

#[cfg(test)]
mod trivial_message_tests {
    use super::is_trivial_message;

    #[test]
    fn greetings_and_acknowledgements_are_trivial() {
        for text in [
            "Thanks!",
            "  hi ",
            "Thank you.",
            "OK",
            "good morning!!",
            "🙂",
            "",
        ] {
            assert!(is_trivial_message(text), "{text:?} should be trivial");
        }
    }

    #[test]
    fn explanations_do_not_create_autonomous_runs() {
        for text in ["What is QKV attention?", "How does the session centroid help memory?", "Explain vector embeddings", "Why are centroids useful?", "What is the difference between a planner and a worker?"] {
            assert!(!super::requires_agent_execution(text), "{text:?} should stay on the chat-answer path");
        }
    }

    #[test]
    fn explicit_implementation_requests_enter_autonomous_pipeline() {
        for text in ["Build a todo app", "Please explain how QKV works, then implement it in the planner", "Fix login bug", "Can you create the backend API?", "Integrate centroid retrieval into every agent"] {
            assert!(super::requires_agent_execution(text), "{text:?} should enter agent execution");
        }
    }

    #[test]
    fn real_requests_start_runs_even_when_short() {
        for text in [
            "need ecommerce",
            "build a todo app",
            "Hi, I need an ecommerce site",
            "fix login bug",
        ] {
            assert!(!is_trivial_message(text), "{text:?} must start a run");
        }
    }
}
