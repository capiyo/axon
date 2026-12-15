//! Recover and backfill persisted chat and supervisor-memory vectors.
use crate::{
    chat_memory::ChatMemoryStore,
    memory_architecture::{IndexChatMessageInput, MemoryEpochCoordinator},
    memory_store::MemoryStore,
    memory_vector_provider::MemoryVectorProvider,
};
use std::collections::BTreeSet;

async fn index_qoin_epoch_message(
    coordinator: Option<&MemoryEpochCoordinator>,
    workspace_id: uuid::Uuid,
    owner_id: uuid::Uuid,
    chat_id: uuid::Uuid,
    message_id: uuid::Uuid,
    source_kind: &str,
    content: &str,
    provider: &dyn MemoryVectorProvider,
) -> Result<(), String> {
    let coordinator = coordinator
        .ok_or_else(|| "Qoin memory epoch coordinator is unavailable".to_owned())?;
    let vector = provider
        .key_for_text(content)
        .await
        .map_err(|error| format!("Qoin vector generation failed: {error}"))?;
    coordinator
        .index_chat_message(
            IndexChatMessageInput {
                workspace_id,
                chat_id,
                message_id,
                vector,
                tags: BTreeSet::from([source_kind.to_owned()]),
                dependency_ids: BTreeSet::new(),
                evidence_score: 0.5,
            },
            owner_id,
        )
        .await
        .map_err(|error| format!("Qoin memory epoch indexing failed: {error}"))
}

/// Run one bounded-page pass over pending chat messages and supervisor memory.
/// Returns the number of messages successfully indexed during this pass.
pub async fn run_vector_backfill_pass(
    chat_store: &ChatMemoryStore,
    memory_store: &MemoryStore,
    provider: &dyn MemoryVectorProvider,
    epoch_coordinator: Option<MemoryEpochCoordinator>,
    health: Option<crate::worker_health::WorkerHealthRegistry>,
) -> usize {
    let mut offset = 0u64;
    let mut indexed_messages = 0usize;
    let mut had_failures = false;
    loop {
        let chats = match chat_store
            .list_chats_for_embedding_backfill_page(offset, 500)
            .await
        {
            Ok(chats) => chats,
            Err(error) => {
                had_failures = true;
                tracing::error!(%error, offset, "historical chat embedding retry page failed");
                break;
            }
        };
        if chats.is_empty() {
            break;
        }
        offset += chats.len() as u64;
        for chat in chats {
            let detail = match chat_store
                .get_chat_for_user(chat.workspace_id, chat.id, chat.owner_id)
                .await
            {
                Ok(Some(detail)) => detail,
                Ok(None) => continue,
                Err(error) => {
                    had_failures = true;
                    tracing::warn!(%error, chat_id = %chat.id, "historical chat could not be loaded for embedding");
                    continue;
                }
            };
            for message in &detail.messages {
                let status = match memory_store
                    .index_chat_message(
                        detail.chat.workspace_id,
                        detail.chat.owner_id,
                        message.chat_id,
                        message.id,
                        &message.role,
                        &message.content,
                        message.created_at.clone(),
                        provider,
                    )
                    .await
                {
                    Ok(()) => match index_qoin_epoch_message(
                        epoch_coordinator.as_ref(),
                        detail.chat.workspace_id,
                        detail.chat.owner_id,
                        message.chat_id,
                        message.id,
                        &message.role,
                        &message.content,
                        provider,
                    ).await {
                        Ok(()) => {
                            indexed_messages += 1;
                            "indexed"
                        }
                        Err(error) => {
                            had_failures = true;
                            tracing::warn!(
                                %error,
                                chat_id = %detail.chat.id,
                                message_id = %message.id,
                                "chat message Qoin epoch indexing failed; scheduled retry retained"
                            );
                            "failed"
                        }
                    },
                    Err(error) => {
                        had_failures = true;
                        tracing::warn!(
                            %error,
                            chat_id = %detail.chat.id,
                            message_id = %message.id,
                            "chat message embedding failed; scheduled retry retained"
                        );
                        "failed"
                    }
                };
                if let Err(status_error) = chat_store
                    .set_message_index_status(
                        detail.chat.workspace_id,
                        detail.chat.id,
                        detail.chat.owner_id,
                        message.id,
                        status,
                    )
                    .await
                {
                    had_failures = true;
                    tracing::warn!(%status_error, message_id = %message.id, "chat index status update failed");
                }
            }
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
            let summary = format!(
                "Conversation title: {}\nApproved conversation memories:\n{}\nRecent conversation history:\n{}",
                detail.chat.title,
                approved_memory,
                recent_messages,
            );
            if let Err(error) = memory_store
                .index_chat_summary(
                    detail.chat.workspace_id,
                    detail.chat.owner_id,
                    detail.chat.id,
                    &summary,
                    detail.chat.updated_at.clone(),
                    provider,
                )
                .await
            {
                had_failures = true;
                tracing::warn!(%error, chat_id = %detail.chat.id, "historical chat summary embedding failed");
            }
        }
    }
    let mut memory_offset = 0u64;
    loop {
        let items = match chat_store
            .list_supervisor_memory_index_items_page(memory_offset, 500)
            .await
        {
            Ok(items) => items,
            Err(error) => {
                had_failures = true;
                tracing::error!(%error, memory_offset, "supervisor memory vector retry page failed");
                break;
            }
        };
        if items.is_empty() {
            break;
        }
        memory_offset += items.len() as u64;
        for item in items {
            let status = match memory_store
                .index_chat_message(
                    item.workspace_id,
                    item.owner_id,
                    item.chat_id,
                    item.id,
                    &item.source_kind,
                    &item.content,
                    item.created_at.clone(),
                    provider,
                )
                .await
            {
                Ok(()) => match index_qoin_epoch_message(
                    epoch_coordinator.as_ref(),
                    item.workspace_id,
                    item.owner_id,
                    item.chat_id,
                    item.id,
                    &item.source_kind,
                    &item.content,
                    provider,
                ).await {
                    Ok(()) => {
                        indexed_messages += 1;
                        "indexed"
                    }
                    Err(error) => {
                        had_failures = true;
                        tracing::warn!(
                            %error,
                            run_id = %item.run_id,
                            item_id = %item.id,
                            "supervisor evidence Qoin epoch indexing failed; retry retained"
                        );
                        "failed"
                    }
                },
                Err(error) => {
                    had_failures = true;
                    tracing::warn!(
                        %error,
                        run_id = %item.run_id,
                        item_id = %item.id,
                        "supervisor run evidence embedding failed; retry retained"
                    );
                    "failed"
                }
            };
            if let Err(status_error) = chat_store
                .set_supervisor_memory_index_status(
                    item.workspace_id,
                    item.chat_id,
                    item.owner_id,
                    item.run_id,
                    item.id,
                    status,
                )
                .await
            {
                had_failures = true;
                tracing::warn!(%status_error, item_id = %item.id, "supervisor memory index status update failed");
            }
        }
    }
    if let Some(health) = health {
        if had_failures {
            health.mark_failure("vector_backfill", "one or more vector backfill operations failed");
        } else {
            health.mark_success("vector_backfill");
        }
    }
    indexed_messages
}
