//! Recover and backfill persisted chat and supervisor-memory vectors.
use crate::{
    chat_memory::ChatMemoryStore,
    memory_store::MemoryStore,
    memory_vector_provider::MemoryVectorProvider,
};

/// Run one bounded-page pass over pending chat messages and supervisor memory.
/// Returns the number of messages successfully indexed during this pass.
pub async fn run_vector_backfill_pass(
    chat_store: &ChatMemoryStore,
    memory_store: &MemoryStore,
    provider: &dyn MemoryVectorProvider,
) -> usize {
    let mut offset = 0u64;
    let mut indexed_messages = 0usize;
    loop {
        let chats = match chat_store
            .list_chats_for_embedding_backfill_page(offset, 500)
            .await
        {
            Ok(chats) => chats,
            Err(error) => {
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
                    Ok(()) => {
                        indexed_messages += 1;
                        "indexed"
                    }
                    Err(error) => {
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
                    item.created_at,
                    provider,
                )
                .await
            {
                Ok(()) => {
                    indexed_messages += 1;
                    "indexed"
                }
                Err(error) => {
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
                tracing::warn!(%status_error, item_id = %item.id, "supervisor memory index status update failed");
            }
        }
    }
    indexed_messages
}
