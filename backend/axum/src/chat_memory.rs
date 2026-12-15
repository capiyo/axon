//! MongoDB-backed chat and transcript persistence.
//! String identifiers are used in Mongo documents to match the rest of Axon's
//! Mongo schema. Original message rows remain authoritative; vectors are derived.
use crate::mongo_backend::{MongoBackend, MongoBackendError};
use crate::supervisor::SupervisorRun;
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use mongodb::{bson::{doc, Bson}, options::IndexOptions, IndexModel};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum ChatMemoryError {
    #[error("MongoDB operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("MongoDB backend operation failed: {0}")]
    Backend(#[from] MongoBackendError),
    #[error("retrieval trace serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("stored retrieval trace contains an invalid identifier")]
    InvalidTrace,
    #[error("supervisor memory item is invalid")]
    InvalidSupervisorMemoryItem,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chat {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub owner_id: Uuid,
    pub title: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived: bool,
    #[serde(default)]
    pub unread_count: i64,
    #[serde(default)]
    pub is_liked: bool,
    #[serde(default)]
    pub message_count: i64,
    #[serde(default)]
    pub last_message: Option<ChatMessage>,
    #[serde(default)]
    pub involved_agents: Vec<String>,
}

/// Identity of the agent that wrote a session message. Ids are strings so the
/// stored document and the API share one shape.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageAuthor {
    pub agent_id: String,
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    pub role: String,
    pub stage: String,
    #[serde(default)]
    pub node_id: Option<String>,
    pub run_id: String,
}

impl MessageAuthor {
    /// Idempotency key: one message per (run, node, stage).
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}",
            self.run_id,
            self.node_id.as_deref().unwrap_or("-"),
            self.stage
        )
    }

    /// Bound lengths and accept only https avatars, so stored identity can
    /// never carry markup, scripts or arbitrary schemes into a client.
    pub fn sanitized(mut self) -> Self {
        let clip = |value: &str, max: usize| value.trim().chars().take(max).collect::<String>();
        self.display_name = clip(&self.display_name, 80);
        self.role = clip(&self.role, 40);
        self.stage = clip(&self.stage, 60);
        self.avatar_url = self
            .avatar_url
            .map(|url| clip(&url, 500))
            .filter(|url| url.starts_with("https://") && !url.contains(char::is_whitespace));
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: Uuid,
    pub chat_id: Uuid,
    pub role: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
    pub answered_by: Option<String>,
    #[serde(default)]
    pub source_run_id: Option<Uuid>,
    #[serde(default = "default_index_status")]
    pub index_status: String,
    #[serde(default)]
    pub author: Option<MessageAuthor>,
}

/// Private, durable outbox item for indexing supervisor run evidence into the
/// chat vector space. It is not exposed as a visible transcript message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupervisorMemoryIndexItem {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub owner_id: Uuid,
    pub chat_id: Uuid,
    pub run_id: Uuid,
    pub source_id: Uuid,
    pub source_kind: String,
    pub content: String,
    pub content_hash: String,
    pub created_at: DateTime<Utc>,
    pub index_status: String,
}

#[derive(Debug, Clone)]
pub struct SupervisorMemoryItemInput {
    pub workspace_id: Uuid,
    pub owner_id: Uuid,
    pub chat_id: Uuid,
    pub run_id: Uuid,
    pub source_id: Uuid,
    pub source_kind: String,
    pub content: String,
}

#[derive(Clone, Copy)]
struct SupervisorMemoryIndexScope<'a> {
    workspace_id: Uuid,
    owner_id: Uuid,
    chat_id: Uuid,
    run_id: Uuid,
    source_id: Uuid,
    source_kind: &'a str,
    content_hash: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SupervisorMemoryIndexDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    chat_id: String,
    run_id: String,
    source_id: String,
    source_kind: String,
    content: String,
    content_hash: String,
    created_at: String,
    index_status: String,
}

fn supervisor_memory_content_hash(content: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

fn supervisor_memory_item_id(run_id: Uuid, source_kind: &str, source_id: Uuid) -> Uuid {
    Uuid::new_v5(&run_id, format!("{source_kind}:{source_id}").as_bytes())
}

fn supervisor_memory_item_is_current(
    document: &SupervisorMemoryIndexDocument,
    scope: &SupervisorMemoryIndexScope<'_>,
) -> bool {
    document.workspace_id == scope.workspace_id.to_string()
        && document.owner_id == scope.owner_id.to_string()
        && document.chat_id == scope.chat_id.to_string()
        && document.run_id == scope.run_id.to_string()
        && document.source_id == scope.source_id.to_string()
        && document.source_kind == scope.source_kind
        && document.content_hash == scope.content_hash
}

fn supervisor_memory_item_from_document(
    document: SupervisorMemoryIndexDocument,
) -> Option<SupervisorMemoryIndexItem> {
    Some(SupervisorMemoryIndexItem {
        id: Uuid::parse_str(&document.id).ok()?,
        workspace_id: Uuid::parse_str(&document.workspace_id).ok()?,
        owner_id: Uuid::parse_str(&document.owner_id).ok()?,
        chat_id: Uuid::parse_str(&document.chat_id).ok()?,
        run_id: Uuid::parse_str(&document.run_id).ok()?,
        source_id: Uuid::parse_str(&document.source_id).ok()?,
        source_kind: document.source_kind,
        content: document.content,
        content_hash: document.content_hash,
        created_at: parse_time(&document.created_at),
        index_status: document.index_status,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: Uuid,
    pub chat_id: Uuid,
    #[serde(rename = "type")]
    pub entry_type: String,
    pub text: String,
    pub reason: Option<String>,
    pub source_message_id: Option<Uuid>,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub approved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatDetail {
    pub chat: Chat,
    pub messages: Vec<ChatMessage>,
    pub memory: Vec<MemoryEntry>,
    pub resume_brief: String,
    #[serde(default)]
    pub supervisor_runs: Vec<SupervisorRun>,
}

/// Per-answer audit record. It stores source identifiers and numerical
/// explanations, never the raw prompt or private message text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskMemoryRetrievalTrace {
    pub trace_id: Uuid,
    pub workspace_id: Uuid,
    pub requester_user_id: Uuid,
    pub task_id: Uuid,
    pub source_chat_id: Option<Uuid>,
    pub prompt_fingerprint: String,
    pub created_at: DateTime<Utc>,
    pub memories: Vec<TaskMemoryRetrievalHit>,
    #[serde(default)]
    pub followed_links: Vec<crate::memory_store::MemoryLinkTrace>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskMemoryRetrievalHit {
    pub memory_id: Option<Uuid>,
    pub chat_id: Option<Uuid>,
    pub message_id: Option<Uuid>,
    pub source_kind: String,
    pub role: String,
    pub relevance: f64,
    pub score: crate::qoin_algorithm::QoinVectorScore,
    #[serde(default)]
    pub followed_links: Vec<crate::memory_store::MemoryLinkTrace>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskMemoryRetrievalTraceDocument {
    trace_id: String,
    workspace_id: String,
    requester_user_id: String,
    task_id: String,
    source_chat_id: Option<String>,
    prompt_fingerprint: String,
    created_at: String,
    memories_json: String,
    #[serde(default)]
    followed_links_json: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateChat {
    pub title: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateMessage {
    pub role: String,
    pub content: String,
    pub answered_by: Option<String>,
    #[serde(default)]
    pub client_message_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateMemoryEntry {
    #[serde(rename = "type")]
    pub entry_type: String,
    pub text: String,
    pub reason: Option<String>,
    pub source_message_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EditMemoryEntry {
    pub text: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    title: String,
    created_at: String,
    updated_at: String,
    archived: bool,
    #[serde(default)]
    message_count: i64,
    #[serde(default)]
    involved_agents: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatMessageDocument {
    id: String,
    chat_id: String,
    role: String,
    content: String,
    created_at: String,
    answered_by: Option<String>,
    #[serde(default)]
    source_run_id: Option<String>,
    #[serde(default = "default_index_status")]
    index_status: String,
    #[serde(default)]
    author: Option<MessageAuthor>,
    #[serde(default)]
    author_key: Option<String>,
    /// Durable intake outbox state is stored on the originating message itself.
    /// This closes the crash window between accepting a user message and
    /// scheduling its autonomous supervisor run.
    #[serde(default = "default_supervisor_intake_status")]
    supervisor_intake_status: String,
    #[serde(default)]
    supervisor_intake_attempts: u32,
    #[serde(default)]
    supervisor_intake_next_attempt_at: Option<String>,
    #[serde(default)]
    supervisor_intake_last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingSupervisorIntake {
    pub message_id: Uuid,
    pub chat_id: Uuid,
    pub workspace_id: Uuid,
    pub owner_id: Uuid,
    pub title: String,
    pub objective: String,
    pub attempts: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MemoryEntryDocument {
    id: String,
    chat_id: String,
    entry_type: String,
    text: String,
    reason: Option<String>,
    source_message_id: Option<String>,
    status: String,
    created_at: String,
    approved_at: Option<String>,
}

#[derive(Clone)]
pub struct ChatMemoryStore {
    backend: MongoBackend,
}

const MAX_AGENT_MESSAGE_CHARS: usize = 8_000;

fn default_index_status() -> String {
    "pending".to_owned()
}

fn default_supervisor_intake_status() -> String {
    "not_required".to_owned()
}

fn task_trace_scope_filter(
    workspace_id: Uuid,
    task_id: Uuid,
    requester_user_id: Uuid,
) -> mongodb::bson::Document {
    doc! {
        "workspace_id": workspace_id.to_string(),
        "task_id": task_id.to_string(),
        "requester_user_id": requester_user_id.to_string(),
    }
}

fn actor_id(actor: &str) -> Option<Uuid> {
    actor
        .strip_prefix("human:")
        .and_then(|value| Uuid::parse_str(value).ok())
}

fn parse_time(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn chat_from_document(document: ChatDocument) -> Option<Chat> {
    Some(Chat {
        id: Uuid::parse_str(&document.id).ok()?,
        workspace_id: Uuid::parse_str(&document.workspace_id).ok()?,
        owner_id: Uuid::parse_str(&document.owner_id).ok()?,
        title: document.title,
        created_at: parse_time(&document.created_at),
        updated_at: parse_time(&document.updated_at),
        archived: document.archived,
        unread_count: 0,
        is_liked: false,
        message_count: document.message_count,
        last_message: None,
        involved_agents: document.involved_agents,
    })
}

fn message_from_document(document: ChatMessageDocument) -> Option<ChatMessage> {
    Some(ChatMessage {
        id: Uuid::parse_str(&document.id).ok()?,
        chat_id: Uuid::parse_str(&document.chat_id).ok()?,
        role: document.role,
        content: document.content,
        created_at: parse_time(&document.created_at),
        answered_by: document.answered_by,
        source_run_id: document
            .source_run_id
            .and_then(|id| Uuid::parse_str(&id).ok()),
        index_status: document.index_status,
        author: document.author,
    })
}

fn memory_from_document(document: MemoryEntryDocument) -> Option<MemoryEntry> {
    Some(MemoryEntry {
        id: Uuid::parse_str(&document.id).ok()?,
        chat_id: Uuid::parse_str(&document.chat_id).ok()?,
        entry_type: document.entry_type,
        text: document.text,
        reason: document.reason,
        source_message_id: document
            .source_message_id
            .and_then(|id| Uuid::parse_str(&id).ok()),
        status: document.status,
        created_at: parse_time(&document.created_at),
        approved_at: document.approved_at.as_deref().map(parse_time),
    })
}

fn memory_document(entry: &MemoryEntry) -> MemoryEntryDocument {
    MemoryEntryDocument {
        id: entry.id.to_string(),
        chat_id: entry.chat_id.to_string(),
        entry_type: entry.entry_type.clone(),
        text: entry.text.clone(),
        reason: entry.reason.clone(),
        source_message_id: entry.source_message_id.map(|id| id.to_string()),
        status: entry.status.clone(),
        created_at: entry.created_at.to_rfc3339(),
        approved_at: entry.approved_at.map(|value| value.to_rfc3339()),
    }
}

impl ChatMemoryStore {
    pub fn new(backend: MongoBackend) -> Self {
        Self { backend }
    }

    pub async fn ensure_supervisor_memory_indexes(&self) -> Result<(), ChatMemoryError> {
        let collection = self
            .backend
            .collection::<SupervisorMemoryIndexDocument>("supervisor_memory_items");
        collection
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        collection
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "created_at": 1, "id": 1 })
                    .build(),
                None,
            )
            .await?;
        Ok(())
    }

    /// Upsert one immutable run-evidence item. The deterministic identifier and
    /// content hash make repeated completion/recovery calls idempotent.
    pub async fn enqueue_supervisor_memory_item(
        &self,
        input: SupervisorMemoryItemInput,
    ) -> Result<Option<SupervisorMemoryIndexItem>, ChatMemoryError> {
        let SupervisorMemoryItemInput {
            workspace_id,
            owner_id,
            chat_id,
            run_id,
            source_id,
            source_kind,
            content,
        } = input;
        let source_kind = source_kind.as_str();
        const ALLOWED_KINDS: &[&str] = &[
            "supervisor_prompt",
            "supervisor_output",
            "supervisor_decision",
            "supervisor_verdict",
            "supervisor_discussion",
            // Run-local, unverified evidence. It is indexed immediately into
            // the source Session private vector space and is not promoted to
            // accepted workspace memory by this outbox path.
            "supervisor_provisional",
            // Successful task-scoped tool output is private Session evidence.
            "agent_tool_result",
        ];
        if !ALLOWED_KINDS.contains(&source_kind)
            || content.trim().is_empty()
            || content.len() > 128_000
        {
            return Err(ChatMemoryError::InvalidSupervisorMemoryItem);
        }
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }

        let id = supervisor_memory_item_id(run_id, source_kind, source_id);
        let content_hash = supervisor_memory_content_hash(&content);
        let collection = self
            .backend
            .collection::<SupervisorMemoryIndexDocument>("supervisor_memory_items");
        if let Some(existing) = collection
            .find_one(doc! { "id": id.to_string() }, None)
            .await?
        {
            let scope = SupervisorMemoryIndexScope {
                workspace_id,
                owner_id,
                chat_id,
                run_id,
                source_id,
                source_kind,
                content_hash: &content_hash,
            };
            if supervisor_memory_item_is_current(&existing, &scope) {
                return Ok(supervisor_memory_item_from_document(existing));
            }
            if existing.workspace_id != workspace_id.to_string()
                || existing.owner_id != owner_id.to_string()
                || existing.chat_id != chat_id.to_string()
                || existing.run_id != run_id.to_string()
                || existing.source_id != source_id.to_string()
                || existing.source_kind != source_kind
            {
                return Ok(None);
            }
            let now = Utc::now();
            collection
                .update_one(
                    doc! { "id": id.to_string() },
                    doc! { "$set": {
                        "content": &content,
                        "content_hash": &content_hash,
                        "created_at": now.to_rfc3339(),
                        "index_status": "pending"
                    }},
                    None,
                )
                .await?;
            return Ok(collection
                .find_one(doc! { "id": id.to_string() }, None)
                .await?
                .and_then(supervisor_memory_item_from_document));
        }

        let now = Utc::now();
        let document = SupervisorMemoryIndexDocument {
            id: id.to_string(),
            workspace_id: workspace_id.to_string(),
            owner_id: owner_id.to_string(),
            chat_id: chat_id.to_string(),
            run_id: run_id.to_string(),
            source_id: source_id.to_string(),
            source_kind: source_kind.to_owned(),
            content,
            content_hash,
            created_at: now.to_rfc3339(),
            index_status: "pending".to_owned(),
        };
        collection
            .replace_one(
                doc! { "id": id.to_string() },
                document,
                mongodb::options::ReplaceOptions::builder()
                    .upsert(true)
                    .build(),
            )
            .await?;
        Ok(collection
            .find_one(doc! { "id": id.to_string() }, None)
            .await?
            .and_then(supervisor_memory_item_from_document))
    }

    pub async fn list_supervisor_memory_index_items_page(
        &self,
        offset: u64,
        limit: i64,
    ) -> Result<Vec<SupervisorMemoryIndexItem>, ChatMemoryError> {
        let mut cursor = self
            .backend
            .collection::<SupervisorMemoryIndexDocument>("supervisor_memory_items")
            .find(
                doc! {},
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "created_at": 1, "id": 1 })
                    .skip(Some(offset))
                    .limit(Some(limit.clamp(1, 500)))
                    .build(),
            )
            .await?;
        let mut items = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            if let Some(item) = supervisor_memory_item_from_document(document) {
                items.push(item);
            }
        }
        Ok(items)
    }

    pub async fn set_supervisor_memory_index_status(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        owner_id: Uuid,
        run_id: Uuid,
        item_id: Uuid,
        status: &str,
    ) -> Result<bool, ChatMemoryError> {
        if !["pending", "indexed", "failed"].contains(&status) {
            return Ok(false);
        }
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        let result = self
            .backend
            .update_one(
                "supervisor_memory_items",
                doc! {
                    "id": item_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                    "chat_id": chat_id.to_string(),
                    "run_id": run_id.to_string(),
                },
                doc! { "$set": { "index_status": status } },
                false,
            )
            .await?;
        Ok(result.matched_count > 0)
    }

    async fn chat_for_owner(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        owner_id: Uuid,
    ) -> Result<Option<Chat>, ChatMemoryError> {
        let document = self
            .backend
            .collection::<ChatDocument>("chats")
            .find_one(
                doc! {
                    "id": chat_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                },
                None,
            )
            .await?;
        Ok(document.and_then(chat_from_document))
    }

    async fn messages_for_chat(&self, chat_id: Uuid) -> Result<Vec<ChatMessage>, ChatMemoryError> {
        let mut cursor = self
            .backend
            .collection::<ChatMessageDocument>("chat_messages")
            .find(
                doc! { "chat_id": chat_id.to_string() },
                // Do not cap transcript history here: the embedding backfill
                // and chat-detail path must see every persisted message so
                // centroids represent the complete conversation.
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "created_at": 1, "id": 1 })
                    .build(),
            )
            .await?;
        let mut messages = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            if let Some(message) = message_from_document(document) {
                messages.push(message);
            }
        }
        Ok(messages)
    }

    async fn memory_for_chat(&self, chat_id: Uuid) -> Result<Vec<MemoryEntry>, ChatMemoryError> {
        let mut cursor = self
            .backend
            .collection::<MemoryEntryDocument>("chat_memory_entries")
            .find(
                doc! { "chat_id": chat_id.to_string() },
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "created_at": 1, "id": 1 })
                    .limit(Some(2_000))
                    .build(),
            )
            .await?;
        let mut entries = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            if let Some(entry) = memory_from_document(document) {
                entries.push(entry);
            }
        }
        Ok(entries)
    }

    async fn last_message_for_chat(
        &self,
        chat_id: Uuid,
    ) -> Result<Option<ChatMessage>, ChatMemoryError> {
        let mut cursor = self
            .backend
            .collection::<ChatMessageDocument>("chat_messages")
            .find(
                doc! { "chat_id": chat_id.to_string() },
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "created_at": -1, "id": -1 })
                    .limit(Some(1))
                    .build(),
            )
            .await?;
        match cursor.try_next().await? {
            Some(document) => Ok(message_from_document(document)),
            None => Ok(None),
        }
    }

    async fn unread_count_for_chat(
        &self,
        chat_id: Uuid,
        user_id: Uuid,
    ) -> Result<i64, ChatMemoryError> {
        let read_state = self
            .backend
            .collection::<mongodb::bson::Document>("chat_read_states")
            .find_one(
                doc! {
                    "chat_id": chat_id.to_string(),
                    "user_id": user_id.to_string(),
                },
                None,
            )
            .await?;
        let read_at = read_state.and_then(|state| state.get_str("read_at").ok().map(str::to_owned));
        let filter = match read_at {
            Some(read_at) => doc! {
                "chat_id": chat_id.to_string(),
                "role": "assistant",
                "created_at": { "$gt": read_at },
            },
            None => doc! {
                "chat_id": chat_id.to_string(),
                "role": "assistant",
            },
        };
        let count = self
            .backend
            .collection::<mongodb::bson::Document>("chat_messages")
            .count_documents(filter, None)
            .await?;
        Ok(count.min(i64::MAX as u64) as i64)
    }

    async fn is_liked(&self, chat_id: Uuid, user_id: Uuid) -> Result<bool, ChatMemoryError> {
        Ok(self
            .backend
            .collection::<mongodb::bson::Document>("chat_reactions")
            .find_one(
                doc! {
                    "chat_id": chat_id.to_string(),
                    "user_id": user_id.to_string(),
                    "reaction": "like",
                },
                None,
            )
            .await?
            .is_some())
    }

    /// Enumerate all persisted conversations for one-time startup embedding backfill.
    /// The caller still indexes each transcript under its original owner ID.
    pub async fn list_chats_for_embedding_backfill_page(
        &self,
        offset: u64,
        limit: i64,
    ) -> Result<Vec<Chat>, ChatMemoryError> {
        let mut cursor = self
            .backend
            .collection::<ChatDocument>("chats")
            .find(
                doc! {},
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "created_at": 1, "id": 1 })
                    .skip(Some(offset))
                    .limit(Some(limit.clamp(1, 1_000)))
                    .build(),
            )
            .await?;
        let mut chats = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            if let Some(chat) = chat_from_document(document) {
                chats.push(chat);
            }
        }
        Ok(chats)
    }

    pub async fn list_chats_for_user(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
    ) -> Result<Vec<Chat>, ChatMemoryError> {
        let mut cursor = self
            .backend
            .collection::<ChatDocument>("chats")
            .find(
                doc! {
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                    "archived": false,
                },
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "updated_at": -1, "id": -1 })
                    .limit(Some(500))
                    .build(),
            )
            .await?;
        let mut chats = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            let Some(mut chat) = chat_from_document(document) else {
                continue;
            };
            // ChatDocument.message_count is atomically incremented on every append.
            // Reuse it rather than counting the full message collection per card.
            chat.last_message = self.last_message_for_chat(chat.id).await?;
            // Backfill legacy chat documents that predate the persisted counter.
            if chat.message_count == 0 && chat.last_message.is_some() {
                let message_count = self
                    .backend
                    .collection::<mongodb::bson::Document>("chat_messages")
                    .count_documents(doc! { "chat_id": chat.id.to_string() }, None)
                    .await?;
                chat.message_count = message_count.min(i64::MAX as u64) as i64;
            }
            chat.unread_count = self.unread_count_for_chat(chat.id, owner_id).await?;
            chat.is_liked = self.is_liked(chat.id, owner_id).await?;
            chats.push(chat);
        }
        Ok(chats)
    }

    pub async fn create_chat(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        _actor: &str,
        title: String,
    ) -> Result<Chat, ChatMemoryError> {
        let now = Utc::now();
        let chat = Chat {
            id: Uuid::new_v4(),
            workspace_id,
            owner_id,
            title,
            created_at: now.clone(),
            updated_at: now.clone(),
            archived: false,
            unread_count: 0,
            is_liked: false,
            message_count: 0,
            last_message: None,
            involved_agents: Vec::new(),
        };
        self.backend
            .insert_one(
                "chats",
                ChatDocument {
                    id: chat.id.to_string(),
                    workspace_id: workspace_id.to_string(),
                    owner_id: owner_id.to_string(),
                    title: chat.title.clone(),
                    created_at: now.to_rfc3339(),
                    updated_at: now.to_rfc3339(),
                    archived: false,
                    message_count: 0,
                    involved_agents: Vec::new(),
                },
            )
            .await?;
        Ok(chat)
    }

    pub async fn get_chat_for_user(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        owner_id: Uuid,
    ) -> Result<Option<ChatDetail>, ChatMemoryError> {
        let Some(mut chat) = self.chat_for_owner(workspace_id, chat_id, owner_id).await? else {
            return Ok(None);
        };
        let messages = self.messages_for_chat(chat_id).await?;
        let memory = self.memory_for_chat(chat_id).await?;
        chat.message_count = messages.len() as i64;
        chat.last_message = messages.last().cloned();
        chat.unread_count = self.unread_count_for_chat(chat_id, owner_id).await?;
        chat.is_liked = self.is_liked(chat_id, owner_id).await?;
        let resume_brief = memory
            .iter()
            .filter(|entry| entry.status == "approved")
            .map(|entry| format!("- [{}] {}", entry.entry_type, entry.text))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(Some(ChatDetail {
            chat,
            messages,
            memory,
            resume_brief: resume_brief.chars().take(8_000).collect(),
            supervisor_runs: Vec::new(),
        }))
    }

    async fn reconcile_chat_message_summary(
        &self,
        workspace_id: Uuid,
        owner_id: Uuid,
        chat_id: Uuid,
        message: &ChatMessage,
    ) -> Result<(), ChatMemoryError> {
        let count = self.backend
            .collection::<mongodb::bson::Document>("chat_messages")
            .count_documents(doc! { "chat_id": chat_id.to_string() }, None)
            .await?;
        self.backend.update_one(
            "chats",
            doc! {
                "id": chat_id.to_string(),
                "workspace_id": workspace_id.to_string(),
                "owner_id": owner_id.to_string(),
            },
            doc! {
                "$set": { "message_count": count.min(i64::MAX as u64) as i64 },
                "$max": { "updated_at": message.created_at.to_rfc3339() },
            },
            false,
        ).await?;
        Ok(())
    }

    pub async fn append_message(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        actor: &str,
        input: CreateMessage,
    ) -> Result<Option<ChatMessage>, ChatMemoryError> {
        self.append_message_with_status(workspace_id, chat_id, actor, input)
            .await
            .map(|result| result.map(|(message, _created)| message))
    }

    /// Returns whether this call inserted the message. Replayed client IDs
    /// return the original message with created = false, so handlers do not
    /// repeat notifications, audit events, or autonomous intake side effects.
    pub async fn append_message_with_status(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        actor: &str,
        input: CreateMessage,
    ) -> Result<Option<(ChatMessage, bool)>, ChatMemoryError> {
        let Some(owner_id) = actor_id(actor) else {
            return Ok(None);
        };
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let message_id = input.client_message_id.unwrap_or_else(Uuid::new_v4);
        let messages = self.backend.collection::<ChatMessageDocument>("chat_messages");
        // A client keeps the same UUID when retrying a send. Return the first
        // persisted message instead of creating a duplicate transcript row.
        if input.client_message_id.is_some() {
            if let Some(existing) = messages
                .find_one(
                    doc! {
                        "id": message_id.to_string(),
                        "chat_id": chat_id.to_string(),
                    },
                    None,
                )
                .await?
            {
                let Some(message) = message_from_document(existing) else {
                    return Ok(None);
                };
                self.reconcile_chat_message_summary(workspace_id, owner_id, chat_id, &message)
                    .await?;
                return Ok(Some((message, false)));
            }
        }

        let now = Utc::now();
        let message = ChatMessage {
            id: message_id,
            chat_id,
            role: input.role,
            content: input.content,
            created_at: now.clone(),
            answered_by: input.answered_by,
            source_run_id: None,
            index_status: default_index_status(),
            author: None,
        };
        let insert = self.backend
            .insert_one(
                "chat_messages",
                ChatMessageDocument {
                    id: message.id.to_string(),
                    chat_id: chat_id.to_string(),
                    role: message.role.clone(),
                    content: message.content.clone(),
                    created_at: now.to_rfc3339(),
                    answered_by: message.answered_by.clone(),
                    source_run_id: None,
                    index_status: message.index_status.clone(),
                    author: message.author.clone(),
                    author_key: None,
                    supervisor_intake_status: if message.role == "user" {
                        "pending".to_owned()
                    } else {
                        "not_required".to_owned()
                    },
                    supervisor_intake_attempts: 0,
                    supervisor_intake_next_attempt_at: None,
                    supervisor_intake_last_error: None,
                },
            )
            .await;
        if let Err(error) = insert {
            // Two identical requests can race after both observe no existing
            // row. The unique message-id index elects one writer; the loser
            // reads and returns the winning persisted message.
            if input.client_message_id.is_some() {
                if let Some(existing) = messages
                    .find_one(
                        doc! {
                            "id": message.id.to_string(),
                            "chat_id": chat_id.to_string(),
                        },
                        None,
                    )
                    .await?
                {
                    let Some(existing_message) = message_from_document(existing) else {
                        return Ok(None);
                    };
                    self.reconcile_chat_message_summary(
                        workspace_id,
                        owner_id,
                        chat_id,
                        &existing_message,
                    )
                    .await?;
                    return Ok(Some((existing_message, false)));
                }
            }
            return Err(error.into());
        }
        self.backend.update_one(
            "chats",
            doc! {
                "id": chat_id.to_string(),
                "workspace_id": workspace_id.to_string(),
                "owner_id": owner_id.to_string(),
            },
            doc! { "$set": { "updated_at": now.to_rfc3339() }, "$inc": { "message_count": 1_i64 } },
            false,
        ).await?;
        Ok(Some((message, true)))
    }

    /// Return durable user-message intake work that is pending or due for retry.
    /// The message row itself is the outbox record, so a process crash after
    /// MongoDB accepts the message cannot lose the autonomous trigger.
    pub async fn list_pending_supervisor_intakes(
        &self,
        limit: usize,
    ) -> Result<Vec<PendingSupervisorIntake>, ChatMemoryError> {
        let now = Utc::now();
        let now_text = now.to_rfc3339();
        // Backfill the last day of pre-outbox messages so a deployment that
        // interrupted intake before this schema existed can still recover it.
        let legacy_cutoff = (now - chrono::Duration::hours(24)).to_rfc3339();
        let collection = self.backend.collection::<ChatMessageDocument>("chat_messages");
        let mut cursor = collection.find(
            doc! {
                "role": "user",
                "$or": [
                    {
                        "supervisor_intake_status": { "$in": ["pending", "retry"] },
                        "$or": [
                            { "supervisor_intake_next_attempt_at": { "$exists": false } },
                            { "supervisor_intake_next_attempt_at": Bson::Null },
                            { "supervisor_intake_next_attempt_at": { "$lte": &now_text } }
                        ]
                    },
                    {
                        "supervisor_intake_status": { "$exists": false },
                        "created_at": { "$gte": &legacy_cutoff }
                    }
                ]
            },
            mongodb::options::FindOptions::builder()
                .sort(doc! { "created_at": 1, "id": 1 })
                .limit(Some(limit.clamp(1, 500) as i64))
                .build(),
        ).await?;
        let mut pending = Vec::new();
        while let Some(message) = cursor.try_next().await? {
            let (Ok(message_id), Ok(chat_id)) =
                (Uuid::parse_str(&message.id), Uuid::parse_str(&message.chat_id))
            else { continue; };
            let Some(chat) = self.backend.collection::<ChatDocument>("chats")
                .find_one(doc! { "id": chat_id.to_string() }, None)
                .await? else { continue; };
            let (Ok(workspace_id), Ok(owner_id)) =
                (Uuid::parse_str(&chat.workspace_id), Uuid::parse_str(&chat.owner_id))
            else { continue; };
            pending.push(PendingSupervisorIntake {
                message_id,
                chat_id,
                workspace_id,
                owner_id,
                title: message.content.lines().next().unwrap_or("New conversation")
                    .trim().chars().take(160).collect::<String>(),
                objective: message.content,
                attempts: message.supervisor_intake_attempts,
            });
        }
        Ok(pending)
    }

    /// Mark an intake as started or schedule a bounded exponential retry.
    /// The update is idempotent and scoped to the exact persisted message.
    pub async fn record_supervisor_intake_result(
        &self,
        message_id: Uuid,
        started: bool,
        retryable: bool,
        error_code: Option<&str>,
        attempts: u32,
    ) -> Result<(), ChatMemoryError> {
        let now = Utc::now();
        let update = if started {
            doc! {
                "$set": {
                    "supervisor_intake_status": "started",
                    "supervisor_intake_attempts": i64::from(attempts),
                    "supervisor_intake_updated_at": now.to_rfc3339()
                },
                "$unset": {
                    "supervisor_intake_next_attempt_at": "",
                    "supervisor_intake_last_error": ""
                }
            }
        } else if retryable {
            let delay = 30_u64.saturating_mul(1_u64 << attempts.min(5)).min(900);
            let next = now.clone() + chrono::Duration::seconds(delay as i64);
            doc! {
                "$set": {
                    "supervisor_intake_status": "retry",
                    "supervisor_intake_attempts": i64::from(attempts),
                    "supervisor_intake_next_attempt_at": next.to_rfc3339(),
                    "supervisor_intake_last_error": error_code.unwrap_or("unknown")
                        .chars().take(80).collect::<String>(),
                    "supervisor_intake_updated_at": now.to_rfc3339()
                }
            }
        } else {
            doc! {
                "$set": {
                    "supervisor_intake_status": "blocked",
                    "supervisor_intake_attempts": i64::from(attempts),
                    "supervisor_intake_last_error": error_code.unwrap_or("unknown")
                        .chars().take(80).collect::<String>(),
                    "supervisor_intake_updated_at": now.to_rfc3339()
                },
                "$unset": { "supervisor_intake_next_attempt_at": "" }
            }
        };
        // The message may have been archived after acceptance; its outbox state
        // still needs updating so the retry does not become permanently stuck.
        self.backend.update_one(
            "chat_messages",
            doc! { "id": message_id.to_string(), "role": "user" },
            update,
            false,
        ).await?;
        Ok(())
    }

    pub async fn set_message_index_status(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        owner_id: Uuid,
        message_id: Uuid,
        status: &str,
    ) -> Result<bool, ChatMemoryError> {
        if !["pending", "indexed", "failed"].contains(&status) {
            return Ok(false);
        }
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        let result = self
            .backend
            .update_one(
                "chat_messages",
                doc! {
                    "id": message_id.to_string(),
                    "chat_id": chat_id.to_string(),
                },
                doc! { "$set": { "index_status": status } },
                false,
            )
            .await?;
        Ok(result.matched_count > 0)
    }

    /// Publish a terminal supervisor result into the originating Session. The run marker
    /// makes retries idempotent at the application level.
    pub async fn append_supervisor_response(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        owner_id: Uuid,
        run_id: Uuid,
        content: String,
    ) -> Result<Option<ChatMessage>, ChatMemoryError> {
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let collection = self
            .backend
            .collection::<ChatMessageDocument>("chat_messages");
        if let Some(existing) = collection
            .find_one(
                doc! {
                    "chat_id": chat_id.to_string(),
                    "source_run_id": run_id.to_string(),
                },
                None,
            )
            .await?
        {
            let Some(message_id) = Uuid::parse_str(&existing.id).ok() else {
                return Ok(None);
            };
            let now = Utc::now();
            self.backend
                .update_one(
                    "chat_messages",
                    doc! {
                        "chat_id": chat_id.to_string(),
                        "source_run_id": run_id.to_string(),
                    },
                    doc! {
                        "$set": {
                            "content": &content,
                            "created_at": now.to_rfc3339(),
                            "answered_by": "Future",
                            "index_status": "pending",
                        }
                    },
                    false,
                )
                .await?;
            self.backend
                .update_one(
                    "chats",
                    doc! {
                        "id": chat_id.to_string(),
                        "workspace_id": workspace_id.to_string(),
                        "owner_id": owner_id.to_string(),
                    },
                    doc! { "$set": { "updated_at": now.to_rfc3339() } },
                    false,
                )
                .await?;
            return Ok(Some(ChatMessage {
                id: message_id,
                chat_id,
                role: "assistant".into(),
                content,
                created_at: now,
                answered_by: Some("Future".into()),
                source_run_id: Some(run_id),
                index_status: default_index_status(),
                author: None,
            }));
        }

        let now = Utc::now();
        let message = ChatMessage {
            id: Uuid::new_v4(),
            chat_id,
            role: "assistant".into(),
            content,
            created_at: now.clone(),
            answered_by: Some("Future".into()),
            source_run_id: Some(run_id),
            index_status: default_index_status(),
            author: None,
        };
        self.backend
            .insert_one(
                "chat_messages",
                ChatMessageDocument {
                    id: message.id.to_string(),
                    chat_id: chat_id.to_string(),
                    role: message.role.clone(),
                    content: message.content.clone(),
                    created_at: now.to_rfc3339(),
                    answered_by: message.answered_by.clone(),
                    source_run_id: Some(run_id.to_string()),
                    index_status: message.index_status.clone(),
                    author: message.author.clone(),
                    author_key: None,
                    supervisor_intake_status: "not_required".to_owned(),
                    supervisor_intake_attempts: 0,
                    supervisor_intake_next_attempt_at: None,
                    supervisor_intake_last_error: None,
                },
            )
            .await?;
        self.backend
            .update_one(
                "chats",
                doc! {
                    "id": chat_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                },
                doc! {
                    "$set": { "updated_at": now.to_rfc3339() },
                    "$inc": { "message_count": 1_i64 },
                },
                false,
            )
            .await?;
        Ok(Some(message))
    }

    /// Post one message authored by a specific agent. Idempotent by
    /// (run, node, stage): a retry returns Ok(None) instead of duplicating.
    pub async fn append_agent_message(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        owner_id: Uuid,
        author: MessageAuthor,
        content: String,
    ) -> Result<Option<ChatMessage>, ChatMemoryError> {
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let author = author.sanitized();
        let key = author.key();
        let existing = self
            .backend
            .collection::<ChatMessageDocument>("chat_messages")
            .find_one(
                doc! { "chat_id": chat_id.to_string(), "author_key": &key },
                None,
            )
            .await?;
        if existing.is_some() {
            return Ok(None);
        }
        let now = Utc::now();
        let message = ChatMessage {
            id: Uuid::new_v4(),
            chat_id,
            role: "assistant".to_owned(),
            content: content.chars().take(MAX_AGENT_MESSAGE_CHARS).collect(),
            created_at: now,
            answered_by: Some(author.display_name.clone()),
            source_run_id: None,
            index_status: default_index_status(),
            author: Some(author.clone()),
        };
        self.backend
            .collection::<ChatMessageDocument>("chat_messages")
            .insert_one(
                ChatMessageDocument {
                    id: message.id.to_string(),
                    chat_id: chat_id.to_string(),
                    role: message.role.clone(),
                    content: message.content.clone(),
                    created_at: now.to_rfc3339(),
                    answered_by: message.answered_by.clone(),
                    source_run_id: None,
                    index_status: message.index_status.clone(),
                    author: Some(author),
                    author_key: Some(key),
                    supervisor_intake_status: "not_required".to_owned(),
                    supervisor_intake_attempts: 0,
                    supervisor_intake_next_attempt_at: None,
                    supervisor_intake_last_error: None,
                },
                None,
            )
            .await?;
        self.backend
            .update_one(
                "chats",
                doc! {
                    "id": chat_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                },
                doc! {
                    "$set": { "updated_at": now.to_rfc3339() },
                    "$inc": { "message_count": 1_i64 },
                },
                false,
            )
            .await?;
        Ok(Some(message))
    }

    /// Store the model-backed agent roles assigned to the latest supervised run
    /// so Chat cards can show who is working on the Session.
    pub async fn set_chat_involved_agents(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        owner_id: Uuid,
        agents: Vec<String>,
    ) -> Result<bool, ChatMemoryError> {
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        self.backend
            .update_one(
                "chats",
                doc! {
                    "id": chat_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                },
                doc! {
                    "$set": {
                        "involved_agents": agents,
                        "updated_at": Utc::now().to_rfc3339(),
                    }
                },
                false,
            )
            .await?;
        Ok(true)
    }

    pub async fn mark_chat_read(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, ChatMemoryError> {
        if self
            .chat_for_owner(workspace_id, chat_id, user_id)
            .await?
            .is_none()
        {
            return Ok(false);
        }
        self.backend
            .update_one(
                "chat_read_states",
                doc! { "chat_id": chat_id.to_string(), "user_id": user_id.to_string() },
                doc! { "$set": {
                    "chat_id": chat_id.to_string(),
                    "user_id": user_id.to_string(),
                    "read_at": Utc::now().to_rfc3339(),
                }},
                true,
            )
            .await?;
        Ok(true)
    }

    pub async fn toggle_chat_like(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        user_id: Uuid,
        _actor: &str,
    ) -> Result<Option<bool>, ChatMemoryError> {
        if self
            .chat_for_owner(workspace_id, chat_id, user_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let collection = self
            .backend
            .collection::<mongodb::bson::Document>("chat_reactions");
        let filter = doc! {
            "chat_id": chat_id.to_string(),
            "user_id": user_id.to_string(),
            "reaction": "like",
        };
        if collection.find_one(filter.clone(), None).await?.is_some() {
            collection.delete_one(filter, None).await?;
            Ok(Some(false))
        } else {
            self.backend
                .insert_one(
                    "chat_reactions",
                    doc! {
                        "chat_id": chat_id.to_string(),
                        "user_id": user_id.to_string(),
                        "reaction": "like",
                        "created_at": Utc::now().to_rfc3339(),
                    },
                )
                .await?;
            Ok(Some(true))
        }
    }

    pub async fn persist_task_memory_retrieval_trace(
        &self,
        trace: TaskMemoryRetrievalTrace,
    ) -> Result<(), ChatMemoryError> {
        let document = TaskMemoryRetrievalTraceDocument {
            trace_id: trace.trace_id.to_string(),
            workspace_id: trace.workspace_id.to_string(),
            requester_user_id: trace.requester_user_id.to_string(),
            task_id: trace.task_id.to_string(),
            source_chat_id: trace.source_chat_id.map(|id| id.to_string()),
            prompt_fingerprint: trace.prompt_fingerprint,
            created_at: trace.created_at.to_rfc3339(),
            memories_json: serde_json::to_string(&trace.memories)?,
            followed_links_json: serde_json::to_string(&trace.followed_links)?,
        };
        self.backend
            .insert_one("task_memory_retrieval_traces", document)
            .await?;
        Ok(())
    }

    pub async fn latest_task_memory_retrieval_trace(
        &self,
        workspace_id: Uuid,
        task_id: Uuid,
        requester_user_id: Uuid,
    ) -> Result<Option<TaskMemoryRetrievalTrace>, ChatMemoryError> {
        let mut cursor = self
            .backend
            .collection::<TaskMemoryRetrievalTraceDocument>("task_memory_retrieval_traces")
            .find(
                task_trace_scope_filter(workspace_id, task_id, requester_user_id),
                mongodb::options::FindOptions::builder()
                    .sort(doc! { "created_at": -1 })
                    .limit(Some(1))
                    .build(),
            )
            .await?;
        let Some(document) = cursor.try_next().await? else {
            return Ok(None);
        };
        Ok(Some(TaskMemoryRetrievalTrace {
            trace_id: Uuid::parse_str(&document.trace_id)
                .map_err(|_| ChatMemoryError::InvalidTrace)?,
            workspace_id: Uuid::parse_str(&document.workspace_id)
                .map_err(|_| ChatMemoryError::InvalidTrace)?,
            requester_user_id: Uuid::parse_str(&document.requester_user_id)
                .map_err(|_| ChatMemoryError::InvalidTrace)?,
            task_id: Uuid::parse_str(&document.task_id)
                .map_err(|_| ChatMemoryError::InvalidTrace)?,
            source_chat_id: document
                .source_chat_id
                .map(|id| Uuid::parse_str(&id))
                .transpose()
                .map_err(|_| ChatMemoryError::InvalidTrace)?,
            prompt_fingerprint: document.prompt_fingerprint,
            created_at: parse_time(&document.created_at),
            memories: serde_json::from_str(&document.memories_json)?,
            followed_links: if document.followed_links_json.is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&document.followed_links_json)?
            },
        }))
    }

    pub async fn archive_chat(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        actor: &str,
    ) -> Result<bool, ChatMemoryError> {
        let Some(owner_id) = actor_id(actor) else {
            return Ok(false);
        };
        let result = self
            .backend
            .update_one(
                "chats",
                doc! {
                    "id": chat_id.to_string(),
                    "workspace_id": workspace_id.to_string(),
                    "owner_id": owner_id.to_string(),
                },
                doc! { "$set": { "archived": true, "updated_at": Utc::now().to_rfc3339() } },
                false,
            )
            .await?;
        Ok(result.modified_count > 0)
    }

    pub async fn create_memory_entry(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        actor: &str,
        input: CreateMemoryEntry,
    ) -> Result<Option<MemoryEntry>, ChatMemoryError> {
        let Some(owner_id) = actor_id(actor) else {
            return Ok(None);
        };
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        if let Some(message_id) = input.source_message_id {
            if self
                .backend
                .collection::<ChatMessageDocument>("chat_messages")
                .find_one(
                    doc! {
                        "id": message_id.to_string(),
                        "chat_id": chat_id.to_string(),
                    },
                    None,
                )
                .await?
                .is_none()
            {
                return Ok(None);
            }
        }
        let entry = MemoryEntry {
            id: Uuid::new_v4(),
            chat_id,
            entry_type: input.entry_type,
            text: input.text,
            reason: input.reason,
            source_message_id: input.source_message_id,
            status: "proposed".to_owned(),
            created_at: Utc::now(),
            approved_at: None,
        };
        self.backend
            .insert_one("chat_memory_entries", memory_document(&entry))
            .await?;
        Ok(Some(entry))
    }

    pub async fn mutate_memory_entry(
        &self,
        workspace_id: Uuid,
        chat_id: Uuid,
        entry_id: Uuid,
        actor: &str,
        action: &str,
        edit: Option<EditMemoryEntry>,
    ) -> Result<Option<MemoryEntry>, ChatMemoryError> {
        let Some(owner_id) = actor_id(actor) else {
            return Ok(None);
        };
        if self
            .chat_for_owner(workspace_id, chat_id, owner_id)
            .await?
            .is_none()
        {
            return Ok(None);
        }
        let collection = self
            .backend
            .collection::<MemoryEntryDocument>("chat_memory_entries");
        let filter = doc! { "id": entry_id.to_string(), "chat_id": chat_id.to_string() };
        let Some(document) = collection.find_one(filter.clone(), None).await? else {
            return Ok(None);
        };
        let Some(mut entry) = memory_from_document(document) else {
            return Ok(None);
        };
        match action {
            "approve" => {
                entry.status = "approved".to_owned();
                entry.approved_at = Some(Utc::now());
            }
            "reject" => {
                entry.status = "rejected".to_owned();
                entry.approved_at = None;
            }
            "edit" => {
                let Some(edit) = edit else {
                    return Ok(None);
                };
                entry.text = edit.text;
                entry.reason = edit.reason;
                entry.status = "proposed".to_owned();
                entry.approved_at = None;
            }
            "delete" => {
                collection.delete_one(filter, None).await?;
                return Ok(None);
            }
            _ => return Ok(None),
        }
        collection
            .replace_one(filter, memory_document(&entry), None)
            .await?;
        Ok(Some(entry))
    }
}

#[cfg(test)]
mod retrieval_trace_scope_tests {
    use super::*;

    #[test]
    fn retrieval_trace_filter_isolated_by_workspace_task_and_requester() {
        let workspace = Uuid::new_v4();
        let task = Uuid::new_v4();
        let requester = Uuid::new_v4();
        let expected = task_trace_scope_filter(workspace, task, requester);
        assert_eq!(
            expected.get_str("workspace_id").unwrap(),
            workspace.to_string()
        );
        assert_eq!(expected.get_str("task_id").unwrap(), task.to_string());
        assert_eq!(
            expected.get_str("requester_user_id").unwrap(),
            requester.to_string()
        );
        assert_ne!(
            expected,
            task_trace_scope_filter(Uuid::new_v4(), task, requester)
        );
        assert_ne!(
            expected,
            task_trace_scope_filter(workspace, task, Uuid::new_v4())
        );
    }
}

#[cfg(test)]
mod supervisor_memory_index_tests {
    use super::*;

    #[test]
    fn supervisor_memory_item_ids_are_stable_per_run_kind_and_source() {
        let run_id = Uuid::new_v4();
        let source_id = Uuid::new_v4();
        let first = supervisor_memory_item_id(run_id, "supervisor_output", source_id);
        let repeated = supervisor_memory_item_id(run_id, "supervisor_output", source_id);
        let other_kind = supervisor_memory_item_id(run_id, "supervisor_verdict", source_id);
        assert_eq!(first, repeated);
        assert_ne!(first, other_kind);
    }

    #[test]
    fn unchanged_run_evidence_is_idempotent_and_changed_content_is_reindexed() {
        let workspace_id = Uuid::new_v4();
        let owner_id = Uuid::new_v4();
        let chat_id = Uuid::new_v4();
        let run_id = Uuid::new_v4();
        let source_id = Uuid::new_v4();
        let content_hash = supervisor_memory_content_hash("accepted output");
        let document = SupervisorMemoryIndexDocument {
            id: supervisor_memory_item_id(run_id, "supervisor_output", source_id).to_string(),
            workspace_id: workspace_id.to_string(),
            owner_id: owner_id.to_string(),
            chat_id: chat_id.to_string(),
            run_id: run_id.to_string(),
            source_id: source_id.to_string(),
            source_kind: "supervisor_output".into(),
            content: "accepted output".into(),
            content_hash: content_hash.clone(),
            created_at: Utc::now().to_rfc3339(),
            index_status: "indexed".into(),
        };

        let scope = SupervisorMemoryIndexScope {
            workspace_id,
            owner_id,
            chat_id,
            run_id,
            source_id,
            source_kind: "supervisor_output",
            content_hash: &content_hash,
        };
        assert!(supervisor_memory_item_is_current(&document, &scope));
        let changed_scope = SupervisorMemoryIndexScope {
            content_hash: &supervisor_memory_content_hash("corrected output"),
            ..scope
        };
        assert!(!supervisor_memory_item_is_current(
            &document,
            &changed_scope
        ));
        let other_owner_scope = SupervisorMemoryIndexScope {
            owner_id: Uuid::new_v4(),
            ..scope
        };
        assert!(!supervisor_memory_item_is_current(
            &document,
            &other_owner_scope
        ));
    }
}

#[cfg(test)]
mod message_author_tests {
    use super::MessageAuthor;

    fn author(avatar: Option<&str>, node: Option<&str>, stage: &str) -> MessageAuthor {
        MessageAuthor {
            agent_id: "m1".into(),
            display_name: "  Backend Agent  ".into(),
            avatar_url: avatar.map(str::to_owned),
            role: "backend".into(),
            stage: stage.into(),
            node_id: node.map(str::to_owned),
            run_id: "r1".into(),
        }
    }

    #[test]
    fn key_is_unique_per_run_node_and_stage() {
        assert_eq!(
            author(None, Some("n1"), "deliverable").key(),
            "r1:n1:deliverable"
        );
        assert_eq!(
            author(None, None, "debate_round_1_a").key(),
            "r1:-:debate_round_1_a"
        );
        assert_ne!(
            author(None, Some("n1"), "a").key(),
            author(None, Some("n2"), "a").key()
        );
    }

    #[test]
    fn sanitize_trims_clips_and_allows_only_https_avatars() {
        let ok = author(Some("https://cdn.example.com/a.png"), None, "s").sanitized();
        assert_eq!(ok.display_name, "Backend Agent");
        assert_eq!(
            ok.avatar_url.as_deref(),
            Some("https://cdn.example.com/a.png")
        );
        for bad in [
            "http://x/a.png",
            "javascript:alert(1)",
            "data:image/png;base64,AA",
            "https://x/a b.png",
        ] {
            assert_eq!(
                author(Some(bad), None, "s").sanitized().avatar_url,
                None,
                "{bad}"
            );
        }
        let long = MessageAuthor {
            display_name: "x".repeat(500),
            ..author(None, None, "s")
        }
        .sanitized();
        assert_eq!(long.display_name.chars().count(), 80);
    }
}
