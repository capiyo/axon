use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use mongodb::{bson::doc, options::{FindOptions, FindOneAndUpdateOptions, ReturnDocument}, Collection};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    title: String,
    created_at: String,
    updated_at: String,
    archived: bool,
    memory_version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatMessageDocument {
    id: String,
    chat_id: String,
    role: String,
    content: String,
    created_at: String,
    answered_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatReadDocument {
    chat_id: String,
    user_id: String,
    last_read_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatReactionDocument {
    chat_id: String,
    user_id: String,
    reaction: String,
    created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatAuditDocument {
    event_id: Uuid,
    workspace_id: Option<String>,
    occurred_at: String,
    event: crate::audit::AuditEvent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoMemoryEventDocument {
    event_id: String,
    workspace_id: String,
    chat_id: String,
    memory_entry_id: String,
    event_type: String,
    payload_json: String,
    actor: String,
    occurred_at: String,
    sequence: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoMemorySequenceDocument {
    chat_id: String,
    sequence: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoResumeBriefDocument {
    chat_id: String,
    memory_version: i64,
    last_message_id: Option<String>,
    prompt_version: String,
    brief: String,
    generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MongoChatAuditSequence {
    workspace_id: String,
    sequence: i64,
}

#[derive(Clone)]
struct MongoChatMemoryRepository {
    backend: crate::mongo_backend::MongoBackend,
    chats: Collection<MongoChatDocument>,
    messages: Collection<MongoChatMessageDocument>,
    reads: Collection<MongoChatReadDocument>,
    reactions: Collection<MongoChatReactionDocument>,
    audits: Collection<MongoChatAuditDocument>,
}

impl MongoChatMemoryRepository {
    fn new(backend: crate::mongo_backend::MongoBackend) -> Self {
        Self {
            chats: backend.collection("chats"),
            messages: backend.collection("chat_messages"),
            reads: backend.collection("chat_read_states"),
            reactions: backend.collection("chat_reactions"),
            audits: backend.collection("audit_events"),
            backend,
        }
    }

    fn chat_error(error: mongodb::error::Error) -> sqlx::Error {
        sqlx::Error::Protocol(error.to_string())
    }

    async fn append_audit(
        &self,
        session: &mut mongodb::ClientSession,
        workspace_id: Uuid,
        actor: &str,
        event_type: &str,
        entity_type: &str,
        entity_id: Uuid,
        metadata: serde_json::Value,
    ) -> Result<(), mongodb::error::Error> {
        let sequence = self.backend.collection::<MongoChatAuditSequence>("audit_sequences")
            .find_one_and_update_with_session(
                doc! { "workspace_id": workspace_id.to_string() },
                doc! {
                    "$inc": { "sequence": 1_i64 },
                    "$setOnInsert": { "workspace_id": workspace_id.to_string() },
                },
                FindOneAndUpdateOptions::builder().upsert(true).return_document(ReturnDocument::After).build(),
                session,
            ).await?;
        let mut event = crate::audit::AuditEvent::attributed(
            actor.to_owned(), Some(workspace_id), event_type, entity_type, entity_id.to_string(), metadata,
        );
        event.sequence = sequence.map(|item| item.sequence.max(0) as u64).unwrap_or(1);
        self.audits
            .insert_one_with_session(
                MongoChatAuditDocument {
                    event_id: event.event_id,
                    workspace_id: Some(workspace_id.to_string()),
                    occurred_at: event.occurred_at.to_rfc3339(),
                    event,
                },
                None,
                session,
            )
            .await?;
        Ok(())
    }

    async fn replay_memory(&self, chat_id: Uuid) -> Result<std::collections::HashMap<Uuid, MemoryEntry>, sqlx::Error> {
        let events = self.backend.collection::<MongoMemoryEventDocument>("memory_events");
        let mut cursor = events.find(
            doc! { "chat_id": chat_id.to_string() },
            FindOptions::builder().sort(doc! { "sequence": 1 }).build(),
        ).await.map_err(Self::chat_error)?;
        let mut entries = std::collections::HashMap::new();
        while let Some(event) = cursor.try_next().await.map_err(Self::chat_error)? {
            let entry: MemoryEntry = serde_json::from_str(&event.payload_json)
                .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
            entries.insert(entry.id, entry);
        }
        Ok(entries)
    }

    async fn append_memory_event(
        &self,
        session: &mut mongodb::ClientSession,
        workspace_id: Uuid,
        chat_id: Uuid,
        entry: &MemoryEntry,
        event_type: &str,
        actor: &str,
    ) -> Result<(), sqlx::Error> {
        let counters = self.backend.collection::<MongoMemorySequenceDocument>("memory_event_sequences");
        let sequence = counters.find_one_and_update_with_session(
            doc! { "chat_id": chat_id.to_string() },
            doc! {
                "$inc": { "sequence": 1_i64 },
                "$setOnInsert": { "chat_id": chat_id.to_string() },
            },
            FindOneAndUpdateOptions::builder().upsert(true).return_document(ReturnDocument::After).build(),
            session,
        ).await.map_err(Self::chat_error)?.map(|item| item.sequence).unwrap_or(1);
        let payload_json = serde_json::to_string(entry)
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
        self.backend.collection::<MongoMemoryEventDocument>("memory_events")
            .insert_one_with_session(MongoMemoryEventDocument {
                event_id: Uuid::new_v4().to_string(),
                workspace_id: workspace_id.to_string(),
                chat_id: chat_id.to_string(),
                memory_entry_id: entry.id.to_string(),
                event_type: event_type.to_owned(),
                payload_json,
                actor: actor.to_owned(),
                occurred_at: Utc::now().to_rfc3339(),
                sequence,
            }, None, session).await.map_err(Self::chat_error)?;
        Ok(())
    }

    async fn bump_memory_version(
        &self,
        session: &mut mongodb::ClientSession,
        chat_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<(), sqlx::Error> {
        self.chats.update_one_with_session(
            doc! { "id": chat_id.to_string() },
            doc! { "$inc": { "memory_version": 1_i64 }, "$set": { "updated_at": now.to_rfc3339() } },
            None,
            session,
        ).await.map_err(Self::chat_error)?;
        self.backend.collection::<mongodb::bson::Document>("resume_brief_cache")
            .delete_one_with_session(doc! { "chat_id": chat_id.to_string() }, None, session)
            .await.map_err(Self::chat_error)?;
        Ok(())
    }

    async fn create_memory_entry(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        actor: &str,
        input: CreateMemoryEntry,
    ) -> Result<Option<MemoryEntry>, sqlx::Error> {
        let chat = self.chats.find_one(doc! {
            "id": chat_id.to_string(), "workspace_id": workspace_id.to_string(),
        }, None).await.map_err(Self::chat_error)?;
        if chat.is_none() { return Ok(None); }
        let now = Utc::now();
        let entry = MemoryEntry {
            id: Uuid::new_v4(), chat_id, entry_type: input.entry_type,
            text: input.text, reason: input.reason, source_message_id: input.source_message_id,
            status: "proposed".into(), created_at: now, approved_at: None,
        };
        if let Some(source_id) = entry.source_message_id {
            if self.messages.find_one(doc! {
                "id": source_id.to_string(), "chat_id": chat_id.to_string(),
            }, None).await.map_err(Self::chat_error)?.is_none() { return Ok(None); }
        }
        let mut session = self.backend.client().start_session(None).await.map_err(Self::chat_error)?;
        session.start_transaction(None).await.map_err(Self::chat_error)?;
        self.append_memory_event(&mut session, workspace_id, chat_id, &entry, "created", actor).await?;
        self.bump_memory_version(&mut session, chat_id, now).await?;
        self.append_audit(&mut session, workspace_id, actor, "memory.created", "memory_entry", entry.id,
            serde_json::json!({"chat_id": chat_id, "type": entry.entry_type})).await.map_err(Self::chat_error)?;
        session.commit_transaction().await.map_err(Self::chat_error)?;
        Ok(Some(entry))
    }

    async fn mutate_memory_entry(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        entry_id: Uuid,
        actor: &str,
        operation: &str,
        edit: Option<EditMemoryEntry>,
    ) -> Result<Option<MemoryEntry>, sqlx::Error> {
        let chat = self.chats.find_one(doc! {
            "id": chat_id.to_string(), "workspace_id": workspace_id.to_string(),
        }, None).await.map_err(Self::chat_error)?;
        if chat.is_none() { return Ok(None); }
        let mut current = self.replay_memory(chat_id).await?.remove(&entry_id);
        let Some(mut entry) = current.take() else { return Ok(None); };
        if entry.status == "deleted" { return Ok(None); }
        let event_type = match operation {
            "approve" => { entry.status = "approved".into(); entry.approved_at = Some(Utc::now()); "approved" }
            "reject" => { entry.status = "rejected".into(); entry.approved_at = None; "rejected" }
            "edit" => {
                let Some(edit) = edit else { return Ok(None); };
                entry.text = edit.text; entry.reason = edit.reason; entry.status = "proposed".into();
                entry.approved_at = None; "edited"
            }
            "delete" => { entry.status = "deleted".into(); "deleted" }
            _ => return Ok(None),
        };
        let mut session = self.backend.client().start_session(None).await.map_err(Self::chat_error)?;
        session.start_transaction(None).await.map_err(Self::chat_error)?;
        self.append_memory_event(&mut session, workspace_id, chat_id, &entry, event_type, actor).await?;
        if entry.status != "approved" {
            let index_status = if entry.status == "superseded" { "superseded" } else { "deleted" };
            self.backend.collection::<mongodb::bson::Document>("memory_vector_index")
                .update_many_with_session(
                    doc! { "memory_id": entry.id.to_string() },
                    doc! { "$set": { "status": index_status } },
                    None, &mut session,
                ).await.map_err(Self::chat_error)?;
        }
        self.bump_memory_version(&mut session, chat_id, Utc::now()).await?;
        self.append_audit(&mut session, workspace_id, actor, &format!("memory.{event_type}"), "memory_entry", entry.id,
            serde_json::json!({"chat_id": chat_id, "status": entry.status})).await.map_err(Self::chat_error)?;
        session.commit_transaction().await.map_err(Self::chat_error)?;
        Ok(Some(entry))
    }

    async fn list_chats(&self, workspace_id: Uuid) -> Result<Vec<Chat>, sqlx::Error> {
        let mut cursor = self.chats.find(
            doc! { "workspace_id": workspace_id.to_string(), "archived": false },
            FindOptions::builder().sort(doc! { "updated_at": -1, "id": -1 }).build(),
        ).await.map_err(Self::chat_error)?;
        let mut result = Vec::new();
        while let Some(item) = cursor.try_next().await.map_err(Self::chat_error)? {
            result.push(Self::to_chat(item)?);
        }
        Ok(result)
    }

    async fn create_chat(&self, workspace_id: Uuid, owner_id: Uuid, actor: &str, title: String) -> Result<Chat, sqlx::Error> {
        let membership = self.backend.collection::<mongodb::bson::Document>("workspace_memberships")
            .find_one(doc! { "workspace_id": workspace_id.to_string(), "user_id": owner_id.to_string() }, None)
            .await.map_err(Self::chat_error)?;
        if membership.is_none() { return Err(sqlx::Error::RowNotFound); }
        let now = Utc::now();
        let chat = Chat {
            id: Uuid::new_v4(), workspace_id, owner_id, title,
            created_at: now, updated_at: now, archived: false,
            unread_count: 0, is_liked: false, message_count: 0, last_message: None,
        };
        let mut session = self.backend.client().start_session(None).await.map_err(Self::chat_error)?;
        session.start_transaction(None).await.map_err(Self::chat_error)?;
        self.chats.insert_one_with_session(
            MongoChatDocument {
                id: chat.id.to_string(), workspace_id: workspace_id.to_string(),
                owner_id: owner_id.to_string(), title: chat.title.clone(),
                created_at: now.to_rfc3339(), updated_at: now.to_rfc3339(),
                archived: false, memory_version: 0,
            }, None, &mut session,
        ).await.map_err(Self::chat_error)?;
        self.append_audit(&mut session, workspace_id, actor, "chat.created", "chat", chat.id, serde_json::json!({"chat_id": chat.id}))
            .await.map_err(Self::chat_error)?;
        session.commit_transaction().await.map_err(Self::chat_error)?;
        Ok(chat)
    }

    async fn list_chats_for_user(&self, workspace_id: Uuid, user_id: Uuid) -> Result<Vec<Chat>, sqlx::Error> {
        let mut chats = self.list_chats(workspace_id).await?;
        for chat in &mut chats { self.enrich_chat(chat, user_id).await?; }
        Ok(chats)
    }

    async fn get_chat_for_user(&self, workspace_id: Uuid, chat_id: Uuid, user_id: Uuid) -> Result<Option<ChatDetail>, sqlx::Error> {
        let mut detail = self.get_chat(workspace_id, chat_id).await?;
        if let Some(detail) = detail.as_mut() { self.enrich_chat(&mut detail.chat, user_id).await?; }
        Ok(detail)
    }

    async fn enrich_chat(&self, chat: &mut Chat, user_id: Uuid) -> Result<(), sqlx::Error> {
        chat.message_count = self.messages.count_documents(doc! { "chat_id": chat.id.to_string() }, None).await
            .map_err(Self::chat_error)? as i64;
        let mut cursor = self.messages.find(
            doc! { "chat_id": chat.id.to_string() },
            FindOptions::builder().sort(doc! { "created_at": -1, "id": -1 }).limit(Some(1)).build(),
        ).await.map_err(Self::chat_error)?;
        if let Some(message) = cursor.try_next().await.map_err(Self::chat_error)? {
            chat.last_message = Some(Self::to_message(message)?);
        }
        let read = self.reads.find_one(doc! { "chat_id": chat.id.to_string(), "user_id": user_id.to_string() }, None)
            .await.map_err(Self::chat_error)?;
        let read_at = read.map(|item| item.last_read_at).unwrap_or_default();
        chat.unread_count = self.messages.count_documents(doc! {
            "chat_id": chat.id.to_string(), "role": "assistant", "created_at": { "$gt": read_at },
        }, None).await.map_err(Self::chat_error)? as i64;
        chat.is_liked = self.reactions.find_one(doc! {
            "chat_id": chat.id.to_string(), "user_id": user_id.to_string(), "reaction": "like",
        }, None).await.map_err(Self::chat_error)?.is_some();
        Ok(())
    }

    async fn mark_chat_read(&self, workspace_id: Uuid, chat_id: Uuid, user_id: Uuid) -> Result<bool, sqlx::Error> {
        let exists = self.chats.find_one(doc! {
            "id": chat_id.to_string(), "workspace_id": workspace_id.to_string(),
        }, None).await.map_err(Self::chat_error)?;
        if exists.is_none() { return Ok(false); }
        self.reads.update_one(
            doc! { "chat_id": chat_id.to_string(), "user_id": user_id.to_string() },
            doc! { "$set": {
                "chat_id": chat_id.to_string(), "user_id": user_id.to_string(),
                "last_read_at": Utc::now().to_rfc3339(),
            }},
            mongodb::options::UpdateOptions::builder().upsert(true).build(),
        ).await.map_err(Self::chat_error)?;
        Ok(true)
    }

    async fn toggle_chat_like(&self, workspace_id: Uuid, chat_id: Uuid, user_id: Uuid, actor: &str) -> Result<Option<bool>, sqlx::Error> {
        let mut session = self.backend.client().start_session(None).await.map_err(Self::chat_error)?;
        session.start_transaction(None).await.map_err(Self::chat_error)?;
        let exists = self.chats.find_one_with_session(doc! {
            "id": chat_id.to_string(), "workspace_id": workspace_id.to_string(), "archived": false,
        }, None, &mut session).await.map_err(Self::chat_error)?;
        if exists.is_none() { session.abort_transaction().await.map_err(Self::chat_error)?; return Ok(None); }
        let removed = self.reactions.delete_one_with_session(doc! {
            "chat_id": chat_id.to_string(), "user_id": user_id.to_string(), "reaction": "like",
        }, None, &mut session).await.map_err(Self::chat_error)?;
        let liked = if removed.deleted_count == 1 { false } else {
            self.reactions.insert_one_with_session(MongoChatReactionDocument {
                chat_id: chat_id.to_string(), user_id: user_id.to_string(),
                reaction: "like".into(), created_at: Utc::now().to_rfc3339(),
            }, None, &mut session).await.map_err(Self::chat_error)?;
            true
        };
        self.append_audit(&mut session, workspace_id, actor, if liked { "chat.liked" } else { "chat.unliked" }, "chat", chat_id, serde_json::json!({"is_liked": liked}))
            .await.map_err(Self::chat_error)?;
        session.commit_transaction().await.map_err(Self::chat_error)?;
        Ok(Some(liked))
    }

    async fn get_chat(&self, workspace_id: Uuid, chat_id: Uuid) -> Result<Option<ChatDetail>, sqlx::Error> {
        let document = self.chats.find_one(doc! {
            "id": chat_id.to_string(), "workspace_id": workspace_id.to_string(),
        }, None).await.map_err(Self::chat_error)?;
        let Some(document) = document else { return Ok(None); };
        let memory_version = document.memory_version;
        let chat = Self::to_chat(document)?;
        let mut messages_cursor = self.messages.find(
            doc! { "chat_id": chat_id.to_string() },
            FindOptions::builder().sort(doc! { "created_at": 1, "id": 1 }).build(),
        ).await.map_err(Self::chat_error)?;
        let mut messages = Vec::new();
        while let Some(item) = messages_cursor.try_next().await.map_err(Self::chat_error)? {
            messages.push(Self::to_message(item)?);
        }
        let mut memory = self.replay_memory(chat_id).await?.into_values()
            .filter(|entry| entry.status != "deleted").collect::<Vec<_>>();
        memory.sort_by_key(|entry| entry.created_at);
        let last_message_id = messages.last().map(|message| message.id.to_string());
        let cache = self.backend.collection::<MongoResumeBriefDocument>("resume_brief_cache")
            .find_one(doc! { "chat_id": chat_id.to_string() }, None).await.map_err(Self::chat_error)?;
        let brief = if let Some(cache) = cache {
            if cache.memory_version == memory_version && cache.last_message_id == last_message_id
                && cache.prompt_version == RESUME_PROMPT_VERSION {
                cache.brief
            } else {
                self.regenerate_brief(chat_id, memory_version, last_message_id, &memory, &messages).await?
            }
        } else {
            self.regenerate_brief(chat_id, memory_version, last_message_id, &memory, &messages).await?
        };
        Ok(Some(ChatDetail { chat, messages, memory, resume_brief: brief }))
    }

    async fn regenerate_brief(
        &self,
        chat_id: Uuid,
        memory_version: i64,
        last_message_id: Option<String>,
        memory: &[MemoryEntry],
        messages: &[ChatMessage],
    ) -> Result<String, sqlx::Error> {
        let approved = memory.iter().filter(|entry| entry.status == "approved").collect::<Vec<_>>();
        let recent = messages.iter().rev().take(6).collect::<Vec<_>>();
        let section = |kind: &str| approved.iter().filter(|entry| entry.entry_type == kind)
            .map(|entry| entry.text.as_str()).collect::<Vec<_>>();
        let where_left_off = recent.iter().rev()
            .find(|message| message.role == "user" || message.role == "assistant")
            .map(|message| format!("{}: {}", message.role, message.content))
            .unwrap_or_else(|| "No conversation activity yet.".into());
        let decisions = section("decision");
        let open_tasks = section("open_task");
        let next = section("note").into_iter().chain(section("constraint")).collect::<Vec<_>>();
        let mut lines = vec![
            format!("Where left off: {where_left_off}"),
            format!("Decisions: {}", if decisions.is_empty() { "None recorded".to_owned() } else { decisions.join("; ") }),
            format!("Open tasks: {}", if open_tasks.is_empty() { "None recorded".to_owned() } else { open_tasks.join("; ") }),
            format!("Next / constraints: {}", if next.is_empty() { "No next step recorded".to_owned() } else { next.join("; ") }),
        ];
        let facts = section("fact");
        if !facts.is_empty() { lines.push(format!("Facts: {}", facts.join("; "))); }
        let brief = truncate_words(&lines.join("\n"), 190);
        self.backend.collection::<MongoResumeBriefDocument>("resume_brief_cache").update_one(
            doc! { "chat_id": chat_id.to_string() },
            doc! { "$set": {
                "chat_id": chat_id.to_string(), "memory_version": memory_version,
                "last_message_id": last_message_id, "prompt_version": RESUME_PROMPT_VERSION,
                "brief": &brief, "generated_at": Utc::now().to_rfc3339(),
            }},
            mongodb::options::UpdateOptions::builder().upsert(true).build(),
        ).await.map_err(Self::chat_error)?;
        Ok(brief)
    }

    async fn append_message(&self, workspace_id: Uuid, chat_id: Uuid, actor: &str, input: CreateMessage) -> Result<Option<ChatMessage>, sqlx::Error> {
        let now = Utc::now();
        let message = ChatMessage {
            id: Uuid::new_v4(), chat_id, role: input.role, content: input.content,
            created_at: now, answered_by: input.answered_by,
        };
        let mut session = self.backend.client().start_session(None).await.map_err(Self::chat_error)?;
        session.start_transaction(None).await.map_err(Self::chat_error)?;
        let exists = self.chats.find_one_with_session(doc! {
            "id": chat_id.to_string(), "workspace_id": workspace_id.to_string(), "archived": false,
        }, None, &mut session).await.map_err(Self::chat_error)?;
        if exists.is_none() { session.abort_transaction().await.map_err(Self::chat_error)?; return Ok(None); }
        self.messages.insert_one_with_session(MongoChatMessageDocument {
            id: message.id.to_string(), chat_id: chat_id.to_string(), role: message.role.clone(),
            content: message.content.clone(), created_at: now.to_rfc3339(), answered_by: message.answered_by.clone(),
        }, None, &mut session).await.map_err(Self::chat_error)?;
        self.chats.update_one_with_session(
            doc! { "id": chat_id.to_string() },
            doc! { "$set": { "updated_at": now.to_rfc3339() } },
            None, &mut session,
        ).await.map_err(Self::chat_error)?;
        self.backend.collection::<mongodb::bson::Document>("resume_brief_cache")
            .delete_one_with_session(doc! { "chat_id": chat_id.to_string() }, None, &mut session)
            .await.map_err(Self::chat_error)?;
        self.append_audit(&mut session, workspace_id, actor, "chat.message_created", "chat_message", message.id, serde_json::json!({"chat_id": chat_id, "role": message.role}))
            .await.map_err(Self::chat_error)?;
        session.commit_transaction().await.map_err(Self::chat_error)?;
        Ok(Some(message))
    }

    async fn archive_chat(&self, workspace_id: Uuid, chat_id: Uuid, actor: &str) -> Result<bool, sqlx::Error> {
        let mut session = self.backend.client().start_session(None).await.map_err(Self::chat_error)?;
        session.start_transaction(None).await.map_err(Self::chat_error)?;
        let result = self.chats.update_one_with_session(
            doc! { "id": chat_id.to_string(), "workspace_id": workspace_id.to_string(), "archived": false },
            doc! { "$set": { "archived": true, "updated_at": Utc::now().to_rfc3339() } },
            None, &mut session,
        ).await.map_err(Self::chat_error)?;
        if result.modified_count == 1 {
            self.append_audit(&mut session, workspace_id, actor, "chat.archived", "chat", chat_id, serde_json::json!({"chat_id": chat_id}))
                .await.map_err(Self::chat_error)?;
        }
        session.commit_transaction().await.map_err(Self::chat_error)?;
        Ok(result.modified_count == 1)
    }

    fn to_chat(document: MongoChatDocument) -> Result<Chat, sqlx::Error> {
        Ok(Chat {
            id: Uuid::parse_str(&document.id).map_err(|error| sqlx::Error::Protocol(error.to_string()))?,
            workspace_id: Uuid::parse_str(&document.workspace_id).map_err(|error| sqlx::Error::Protocol(error.to_string()))?,
            owner_id: Uuid::parse_str(&document.owner_id).map_err(|error| sqlx::Error::Protocol(error.to_string()))?,
            title: document.title,
            created_at: DateTime::parse_from_rfc3339(&document.created_at).map_err(|error| sqlx::Error::Protocol(error.to_string()))?.with_timezone(&Utc),
            updated_at: DateTime::parse_from_rfc3339(&document.updated_at).map_err(|error| sqlx::Error::Protocol(error.to_string()))?.with_timezone(&Utc),
            archived: document.archived, unread_count: 0, is_liked: false, message_count: 0, last_message: None,
        })
    }

    fn to_message(document: MongoChatMessageDocument) -> Result<ChatMessage, sqlx::Error> {
        Ok(ChatMessage {
            id: Uuid::parse_str(&document.id).map_err(|error| sqlx::Error::Protocol(error.to_string()))?,
            chat_id: Uuid::parse_str(&document.chat_id).map_err(|error| sqlx::Error::Protocol(error.to_string()))?,
            role: document.role, content: document.content,
            created_at: DateTime::parse_from_rfc3339(&document.created_at).map_err(|error| sqlx::Error::Protocol(error.to_string()))?.with_timezone(&Utc),
            answered_by: document.answered_by,
        })
    }
}

fn chat_mongo_error(error: sqlx::Error) -> sqlx::Error { error }
