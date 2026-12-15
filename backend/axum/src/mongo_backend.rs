//! Shared MongoDB connection, collection registry, and persistence primitives.
//!
//! MongoDB is the backend's durable document store. Collection names and
//! indexes live here so backend repositories share one database contract.

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{ClientOptions, IndexOptions, ReplaceOptions, UpdateOptions},
    results::{DeleteResult, InsertOneResult, UpdateResult},
    Client, Collection, Database, IndexModel,
};
use serde::{de::DeserializeOwned, Serialize};
use std::{future::Future, time::{Duration, Instant}};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MongoBackendError {
    #[error("MongoDB configuration is invalid")]
    InvalidConfiguration,
    #[error("MongoDB operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("Cannot migrate index {index} on collection {collection} to unique: duplicate key values already exist")]
    UniqueIndexMigrationBlocked { collection: String, index: String },
}

#[derive(Clone)]
pub struct MongoBackend {
    client: Client,
    database: Database,
    transactions_supported: bool,
}

/// Build a bounded aggregation that detects whether a compound key contains
/// duplicate values before replacing a non-unique index with a unique one.
fn duplicate_key_pipeline(keys: &Document) -> Vec<Document> {
    let mut grouped_fields = Document::new();
    for (field, _) in keys {
        grouped_fields.insert(field, format!("${field}"));
    }

    vec![
        doc! { "$group": { "_id": grouped_fields, "count": { "$sum": 1 } } },
        doc! { "$match": { "count": { "$gt": 1 } } },
        doc! { "$limit": 1 },
    ]
}

async fn log_index_group<F>(group: &'static str, operation: F) -> Result<(), MongoBackendError>
where
    F: Future<Output = Result<(), MongoBackendError>>,
{
    let started = Instant::now();
    tracing::info!(event = "mongodb.index_group", component = "mongodb", operation = group, status = "started");
    match operation.await {
        Ok(()) => {
            tracing::info!(event = "mongodb.index_group", component = "mongodb", operation = group, status = "completed", elapsed_ms = started.elapsed().as_millis() as u64);
            Ok(())
        }
        Err(error) => {
            tracing::error!(event = "mongodb.index_group", component = "mongodb", operation = group, status = "failed", elapsed_ms = started.elapsed().as_millis() as u64, error = %error);
            Err(error)
        }
    }
}

impl MongoBackend {
    /// Connect and verify MongoDB before the HTTP server starts accepting traffic.
    pub async fn connect(
        uri: &str,
        database_name: &str,
        connect_timeout: Duration,
        server_selection_timeout: Duration,
        max_pool_size: u32,
    ) -> Result<Self, MongoBackendError> {
        if uri.trim().is_empty()
            || database_name.trim().is_empty()
            || connect_timeout.is_zero()
            || server_selection_timeout.is_zero()
            || max_pool_size == 0
        {
            return Err(MongoBackendError::InvalidConfiguration);
        }

        let parse_started = Instant::now();
        tracing::info!(event = "mongodb.uri.parse", component = "mongodb", operation = "parse_options", status = "started");
        let mut options = ClientOptions::parse(uri).await?;
        tracing::info!(event = "mongodb.uri.parse", component = "mongodb", operation = "parse_options", status = "completed", elapsed_ms = parse_started.elapsed().as_millis() as u64);
        options.connect_timeout = Some(connect_timeout);
        options.server_selection_timeout = Some(server_selection_timeout);
        options.max_pool_size = Some(max_pool_size);
        let client_started = Instant::now();
        tracing::info!(event = "mongodb.client.create", component = "mongodb", operation = "with_options", status = "started", max_pool_size);
        let client = Client::with_options(options)?;
        tracing::info!(event = "mongodb.client.create", component = "mongodb", operation = "with_options", status = "completed", elapsed_ms = client_started.elapsed().as_millis() as u64);
        let database = client.database(database_name);
        let ping_started = Instant::now();
        tracing::info!(event = "mongodb.ping", component = "mongodb", operation = "initial_ping", status = "started", database = database_name);
        database.run_command(doc! { "ping": 1 }, None).await?;
        tracing::info!(event = "mongodb.ping", component = "mongodb", operation = "initial_ping", status = "completed", elapsed_ms = ping_started.elapsed().as_millis() as u64, database = database_name);
        let topology_started = Instant::now();
        let transactions_supported = match database.run_command(doc! { "hello": 1 }, None).await {
            Ok(topology) => topology.contains_key("setName"),
            Err(error) => {
                tracing::warn!(%error, "MongoDB topology check failed; transactional autonomous execution is disabled");
                false
            }
        };
        tracing::info!(event = "mongodb.topology.detect", component = "mongodb", operation = "hello", status = "completed", elapsed_ms = topology_started.elapsed().as_millis() as u64, transactions_supported);
        if !transactions_supported {
            tracing::error!(
                reason = "mongodb_not_replica_set",
                "MongoDB is not a replica set; autonomous task-graph execution and fenced artifact writes are disabled. Ordinary API persistence remains available."
            );
        }

        let backend = Self {
            client,
            database,
            transactions_supported,
        };
        // The schema bootstrap contains a large sequence of MongoDB index
        // operations. Keep that future on the heap as well as the top-level
        // startup future; otherwise Windows' main-thread stack can overflow
        // while constructing/polling the bootstrap state machine.
        tracing::info!(event = "mongodb.index_bootstrap", component = "mongodb", operation = "schema_indexes", status = "started");
        let index_started = Instant::now();
        Box::pin(backend.ensure_indexes()).await?;
        tracing::info!(event = "mongodb.index_bootstrap", component = "mongodb", operation = "schema_indexes", status = "completed", elapsed_ms = index_started.elapsed().as_millis() as u64);
        Ok(backend)
    }

    pub fn collection<T>(&self, name: &str) -> Collection<T>
    where
        T: Serialize + DeserializeOwned + Unpin + Send + Sync,
    {
        self.database.collection(name)
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    pub fn transactions_supported(&self) -> bool {
        self.transactions_supported
    }

    pub async fn ping(&self) -> Result<(), MongoBackendError> {
        self.database.run_command(doc! { "ping": 1 }, None).await?;
        Ok(())
    }

    /// Fetch one typed document using a BSON filter.
    pub async fn find_one<T>(
        &self,
        collection: &str,
        filter: Document,
    ) -> Result<Option<T>, MongoBackendError>
    where
        T: Serialize + DeserializeOwned + Unpin + Send + Sync,
    {
        Ok(self
            .collection::<T>(collection)
            .find_one(filter, None)
            .await?)
    }

    /// Fetch a bounded, deterministically sorted set of typed documents.
    pub async fn find_many<T>(
        &self,
        collection: &'static str,
        filter: Document,
        sort: Option<Document>,
        limit: i64,
    ) -> Result<Vec<T>, MongoBackendError>
    where
        T: Serialize + DeserializeOwned + Unpin + Send + Sync,
    {
        let options = mongodb::options::FindOptions::builder()
            .sort(sort)
            .limit(Some(limit.clamp(1, 10_000)))
            .build();
        let mut cursor = self
            .collection::<T>(collection)
            .find(filter, options)
            .await?;
        let mut documents = Vec::new();
        while let Some(document) = cursor.try_next().await? {
            documents.push(document);
        }
        Ok(documents)
    }

    /// Insert an immutable event/document. Duplicate keys remain visible to
    /// callers so they can distinguish an idempotent replay from a new write.
    pub async fn insert_one<T>(
        &self,
        collection: &'static str,
        value: T,
    ) -> Result<InsertOneResult, MongoBackendError>
    where
        T: Serialize + DeserializeOwned + Unpin + Send + Sync,
    {
        Ok(self
            .collection::<T>(collection)
            .insert_one(value, None)
            .await?)
    }

    /// Upsert a complete document by its stable natural/business key.
    pub async fn replace_one<T>(
        &self,
        collection: &'static str,
        filter: Document,
        value: T,
    ) -> Result<UpdateResult, MongoBackendError>
    where
        T: Serialize + DeserializeOwned + Unpin + Send + Sync,
    {
        let options = ReplaceOptions::builder().upsert(true).build();
        Ok(self
            .collection::<T>(collection)
            .replace_one(filter, value, options)
            .await?)
    }

    /// Apply an atomic update. Callers must scope filters by tenant/workspace
    /// whenever the record belongs to a workspace.
    pub async fn update_one(
        &self,
        collection: &'static str,
        filter: Document,
        update: Document,
        upsert: bool,
    ) -> Result<UpdateResult, MongoBackendError> {
        let options = UpdateOptions::builder().upsert(upsert).build();
        Ok(self
            .collection::<Document>(collection)
            .update_one(filter, update, options)
            .await?)
    }

    pub async fn delete_one(
        &self,
        collection: &'static str,
        filter: Document,
    ) -> Result<DeleteResult, MongoBackendError> {
        Ok(self
            .collection::<Document>(collection)
            .delete_one(filter, None)
            .await?)
    }

    async fn ensure_indexes(&self) -> Result<(), MongoBackendError> {
        // Keep each domain's bootstrap future small. A single future containing
        // every index operation can exhaust the Windows thread stack before
        // MongoDB receives the first createIndex request.
        log_index_group("core", self.ensure_core_indexes()).await?;
        log_index_group("chat_events", self.ensure_chat_event_indexes()).await?;
        log_index_group("agent_memory", self.ensure_agent_memory_indexes()).await?;
        log_index_group("explore_social", self.ensure_explore_social_indexes()).await?;
        log_index_group("explore_collections", self.ensure_explore_collection_indexes()).await?;
        log_index_group("model_registry", self.ensure_model_registry_indexes()).await?;
        Ok(())
    }

    async fn ensure_core_indexes(&self) -> Result<(), MongoBackendError> {
        tracing::info!(
            phase = "ensure_core_indexes",
            "MongoDB index bootstrap phase started"
        );
        // Stable natural keys make retryable writes idempotent across restarts.
        self.ensure_index("entities", doc! { "kind": 1, "id": 1 }, true)
            .await?;
        // Only supervisor artifacts carry these fields. The partial filter keeps
        // legacy artifact documents outside the unique idempotency constraint.
        self.database
            .collection::<Document>("entities")
            .create_index(
                IndexModel::builder()
                    .keys(doc! {
                        "payload.record.run_id": 1,
                        "payload.record.node_id": 1,
                        "payload.record.attempt_number": 1,
                        "payload.record.kind": 1
                    })
                    .options(
                        IndexOptions::builder()
                            .unique(true)
                            .partial_filter_expression(doc! {
                                "kind": "artifact",
                                "payload.record.run_id": {
                                    "$gt": "00000000-0000-0000-0000-000000000000"
                                },
                                "payload.record.node_id": {
                                    "$gt": "00000000-0000-0000-0000-000000000000"
                                }
                            })
                            .build(),
                    )
                    .build(),
                None,
            )
            .await?;
        self.ensure_index(
            "entities",
            doc! { "workspace_id": 1, "kind": 1, "created_at": 1 },
            false,
        )
        .await?;
        self.ensure_index("users", doc! { "provider": 1, "subject": 1 }, true)
            .await?;
        self.ensure_index("users", doc! { "email": 1 }, false)
            .await?;
        self.ensure_index("audit_events", doc! { "event_id": 1 }, true)
            .await?;
        self.ensure_index(
            "audit_events",
            doc! { "workspace_id": 1, "occurred_at": 1 },
            false,
        )
        .await?;
        self.ensure_index("audit_sequences", doc! { "workspace_id": 1 }, true)
            .await?;
        self.ensure_index("task_execution_leases", doc! { "task_id": 1 }, true)
            .await?;
        self.ensure_index("task_execution_leases", doc! { "expires_at": 1 }, false)
            .await?;
        self.ensure_index(
            "workspace_memberships",
            doc! { "workspace_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "workspace_memberships",
            doc! { "user_id": 1, "revoked_at": 1 },
            false,
        )
        .await?;
        self.ensure_index("projects", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "projects",
            doc! { "workspace_id": 1, "created_at": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "project_memberships",
            doc! { "project_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index("agent_credentials", doc! { "credential_id": 1 }, true)
            .await?;
        self.ensure_index(
            "agent_credentials",
            doc! { "workspace_id": 1, "agent_id": 1, "revoked_at": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "model_daily_spend",
            doc! { "user_id": 1, "usage_date": 1 },
            true,
        )
        .await?;

        tracing::info!(
            phase = "ensure_core_indexes",
            "MongoDB index bootstrap phase completed"
        );
        Ok(())
    }

    async fn ensure_chat_event_indexes(&self) -> Result<(), MongoBackendError> {
        tracing::info!(
            phase = "ensure_chat_event_indexes",
            "MongoDB index bootstrap phase started"
        );
        // Chat and long-term memory collections.
        self.ensure_index(
            "chats",
            doc! { "workspace_id": 1, "owner_id": 1, "updated_at": -1 },
            false,
        )
        .await?;
        self.ensure_index("chats", doc! { "id": 1 }, true).await?;
        self.ensure_index(
            "chat_read_states",
            doc! { "chat_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "chat_reactions",
            doc! { "chat_id": 1, "user_id": 1, "reaction": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "chat_messages",
            doc! { "chat_id": 1, "created_at": 1, "id": 1 },
            false,
        )
        .await?;
        self.ensure_index("chat_messages", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "chat_messages",
            doc! { "role": 1, "supervisor_intake_status": 1, "supervisor_intake_next_attempt_at": 1, "created_at": 1 },
            false,
        ).await?;
        self.ensure_index(
            "chat_memory_entries",
            doc! { "chat_id": 1, "created_at": 1 },
            false,
        )
        .await?;
        self.ensure_index("chat_memory_entries", doc! { "id": 1 }, true)
            .await?;
        // A chat message can have one vector per embedding model version.
        // Keep the model version in the unique key so a semantic model can be
        // introduced alongside the lexical fallback without overwriting or
        // rejecting the other vector space.
        self.ensure_index(
            "chat_message_vectors",
            doc! { "workspace_id": 1, "owner_id": 1, "message_id": 1, "model_version": 1 },
            true,
        )
        .await?;

        // Migrate the former version-agnostic unique index after the new
        // constraint is active. Existing documents remain valid; this only
        // removes the obsolete uniqueness rule that blocked multi-version
        // backfills.
        let vector_collection = self.database.collection::<Document>("chat_message_vectors");
        let existing_collections = self.database.list_collection_names(None).await?;
        if existing_collections
            .iter()
            .any(|name| name == "chat_message_vectors")
        {
            let mut indexes = vector_collection.list_indexes(None).await?;
            let legacy_keys = doc! { "workspace_id": 1, "owner_id": 1, "message_id": 1 };
            while let Some(index) = indexes.try_next().await? {
                if index.keys == legacy_keys {
                    if let Some(name) = index.options.and_then(|options| options.name) {
                        vector_collection.drop_index(name.as_str(), None).await?;
                    }
                    break;
                }
            }
        }
        self.ensure_index(
            "chat_message_vectors",
            doc! { "workspace_id": 1, "owner_id": 1, "model_version": 1, "created_at": -1 },
            false,
        )
        .await?;
        self.ensure_index(
            "qoin_session_maps",
            doc! {
                "workspace_id": 1,
                "owner_user_id": 1,
                "model_version": 1,
                "session_id": 1
            },
            false,
        )
        .await?;
        self.ensure_index("memory_events", doc! { "event_id": 1 }, true)
            .await?;
        self.ensure_index("memory_event_sequences", doc! { "workspace_id": 1 }, true)
            .await?;
        self.ensure_index(
            "memory_events",
            doc! { "workspace_id": 1, "sequence": 1 },
            true,
        )
        .await?;
        self.ensure_index("memory_events", doc! { "chat_id": 1, "sequence": 1 }, true)
            .await?;
        self.ensure_index("memory_event_sequences", doc! { "chat_id": 1 }, true)
            .await?;
        self.ensure_index("resume_brief_cache", doc! { "chat_id": 1 }, true)
            .await?;

        tracing::info!(
            phase = "ensure_chat_event_indexes",
            "MongoDB index bootstrap phase completed"
        );
        Ok(())
    }

    async fn ensure_agent_memory_indexes(&self) -> Result<(), MongoBackendError> {
        tracing::info!(
            phase = "ensure_agent_memory_indexes",
            "MongoDB index bootstrap phase started"
        );
        self.ensure_index("agent_memories", doc! { "workspace_id": 1, "id": 1 }, true)
            .await?;
        self.ensure_index(
            "agent_memory_vectors",
            doc! { "workspace_id": 1, "memory_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "agent_memory_vectors",
            doc! { "workspace_id": 1, "model_version": 1 },
            false,
        )
        .await?;
        self.ensure_index("agent_memories", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index("agent_memory_allocations", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "agent_memory_versions",
            doc! { "memory_id": 1, "version": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "agent_memory_grants",
            doc! { "memory_id": 1, "agent_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "agent_memory_allocations",
            doc! { "workspace_id": 1, "created_at": -1 },
            false,
        )
        .await?;
        self.ensure_index(
            "memory_epochs",
            doc! { "workspace_id": 1, "agent_id": 1, "epoch": -1 },
            true,
        )
        .await?;
        self.ensure_index(
            "memory_epochs",
            doc! { "workspace_id": 1, "epoch_number": 1 },
            true,
        )
        .await?;
        self.ensure_index("memory_vector_index", doc! { "memory_id": 1 }, true)
            .await?;
        self.ensure_index(
            "memory_vector_index",
            doc! { "workspace_id": 1, "status": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "memory_document_epoch_items",
            doc! { "epoch_id": 1, "memory_id": 1, "document_version": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "memory_epoch_items",
            doc! { "epoch_id": 1, "memory_id": 1 },
            true,
        )
        .await?;
        self.ensure_index("memory_outbox", doc! { "event_id": 1 }, true)
            .await?;
        self.ensure_index(
            "memory_outbox",
            doc! { "status": 1, "available_at": 1, "lease_expires_at": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "memory_retrieval_feedback",
            doc! { "workspace_id": 1, "created_at": -1 },
            false,
        )
        .await?;

        tracing::info!(
            phase = "ensure_agent_memory_indexes",
            "MongoDB index bootstrap phase completed"
        );
        Ok(())
    }

    async fn ensure_explore_social_indexes(&self) -> Result<(), MongoBackendError> {
        tracing::info!(
            phase = "ensure_explore_indexes",
            "MongoDB index bootstrap phase started"
        );
        // Explore/community and model-registry collections.
        self.ensure_index("agent_listings", doc! { "agent_id": 1 }, true)
            .await?;
        self.ensure_index(
            "agent_listings",
            doc! { "category": 1, "updated_at": -1 },
            false,
        )
        .await?;
        self.ensure_index("agent_listings", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "agent_listing_likes",
            doc! { "listing_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "agent_listing_follows",
            doc! { "listing_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index("agent_comments", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "agent_comment_likes",
            doc! { "comment_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index("agent_reports", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "agent_comments",
            doc! { "listing_id": 1, "created_at": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "agent_comment_likes",
            doc! { "comment_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "agent_listing_likes",
            doc! { "listing_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "agent_listing_follows",
            doc! { "listing_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "agent_reports",
            doc! { "status": 1, "created_at": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "notifications",
            doc! { "recipient_id": 1, "created_at": -1 },
            false,
        )
        .await?;

        tracing::info!(
            phase = "ensure_explore_social_indexes",
            "MongoDB index bootstrap phase completed"
        );
        Ok(())
    }

    async fn ensure_explore_collection_indexes(&self) -> Result<(), MongoBackendError> {
        tracing::info!(
            phase = "ensure_explore_collection_indexes",
            "MongoDB index bootstrap phase started"
        );
        self.ensure_index("explore_agent_listings", doc! { "agent_id": 1 }, true)
            .await?;
        self.ensure_index("explore_agent_listings", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "explore_agent_listings",
            doc! { "updated_at": -1, "created_at": -1 },
            false,
        )
        .await?;
        self.ensure_index("explore_agent_comments", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "explore_agent_comments",
            doc! { "listing_id": 1, "status": 1, "created_at": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "explore_agent_comments",
            doc! { "parent_comment_id": 1, "status": 1 },
            false,
        )
        .await?;
        self.ensure_index("explore_agent_reports", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "explore_agent_reports",
            doc! { "listing_id": 1, "status": 1, "created_at": -1 },
            false,
        )
        .await?;
        self.ensure_index(
            "explore_listing_likes",
            doc! { "target_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "explore_listing_follows",
            doc! { "target_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "explore_comment_likes",
            doc! { "target_id": 1, "user_id": 1 },
            true,
        )
        .await?;
        self.ensure_index("push_devices", doc! { "user_id": 1, "platform": 1 }, false)
            .await?;
        self.ensure_index(
            "notifications",
            doc! { "recipient_id": 1, "read_at": 1, "created_at": -1 },
            false,
        )
        .await?;

        tracing::info!(
            phase = "ensure_explore_collection_indexes",
            "MongoDB index bootstrap phase completed"
        );
        Ok(())
    }

    async fn ensure_model_registry_indexes(&self) -> Result<(), MongoBackendError> {
        tracing::info!(
            phase = "ensure_model_registry_indexes",
            "MongoDB index bootstrap phase started"
        );
        self.ensure_index("model_providers", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index("models", doc! { "id": 1 }, true).await?;
        self.ensure_index("model_evaluations", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index(
            "model_stats",
            doc! { "model_id": 1, "category": 1, "role": 1 },
            true,
        )
        .await?;
        self.ensure_index("assignment_decisions", doc! { "id": 1 }, true)
            .await?;
        self.ensure_index("model_change_flags", doc! { "id": 1 }, true)
            .await?;
        // Memory relationship edges are workspace scoped. The unique natural
        // key makes both similarity backfills and supervisor retries idempotent.
        self.ensure_index(
            "memory_links",
            doc! { "from_id": 1, "to_id": 1, "kind": 1 },
            true,
        )
        .await?;
        self.ensure_index(
            "memory_links",
            doc! { "workspace_id": 1, "owner_id": 1, "from_id": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "memory_links",
            doc! { "workspace_id": 1, "owner_id": 1, "to_id": 1 },
            false,
        )
        .await?;
        self.ensure_index(
            "memory_links",
            doc! { "workspace_id": 1, "model_version": 1, "kind": 1 },
            false,
        )
        .await?;
        tracing::info!(
            phase = "ensure_model_registry_indexes",
            "MongoDB index bootstrap phase completed"
        );
        Ok(())
    }

    async fn ensure_index(
        &self,
        collection: &'static str,
        keys: Document,
        unique: bool,
    ) -> Result<(), MongoBackendError> {
        let documents = self.database.collection::<Document>(collection);
        let existing_collections = self.database.list_collection_names(None).await?;
        if !existing_collections.iter().any(|name| name == collection) {
            // listIndexes returns NamespaceNotFound for a brand-new database.
            // createIndex creates the collection and index atomically, making
            // first startup and empty Atlas databases safe.
            let options = IndexOptions::builder().unique(unique).build();
            documents
                .create_index(
                    IndexModel::builder().keys(keys).options(options).build(),
                    None,
                )
                .await?;
            return Ok(());
        }
        let mut indexes = documents.list_indexes(None).await?;

        // MongoDB treats an index's uniqueness as part of its specification.
        // Calling create_index with the same key/name but a changed unique flag
        // fails with IndexKeySpecsConflict. Reconcile an existing same-key index
        // explicitly so deploys remain safe across schema upgrades.
        while let Some(existing) = indexes.try_next().await? {
            if existing.keys != keys {
                continue;
            }

            let existing_unique = existing
                .options
                .as_ref()
                .and_then(|options| options.unique)
                .unwrap_or(false);

            if existing_unique || !unique {
                // An existing unique index also satisfies a non-unique lookup
                // requirement; never weaken an already-enforced constraint.
                return Ok(());
            }

            if unique {
                let pipeline = duplicate_key_pipeline(&keys);
                let mut duplicates = documents.aggregate(pipeline, None).await?;
                if duplicates.try_next().await?.is_some() {
                    let index_name = existing
                        .options
                        .as_ref()
                        .and_then(|options| options.name.clone())
                        .unwrap_or_else(|| "unnamed".to_owned());
                    return Err(MongoBackendError::UniqueIndexMigrationBlocked {
                        collection: collection.to_owned(),
                        index: index_name,
                    });
                }
            }

            if let Some(name) = existing.options.and_then(|options| options.name) {
                documents.drop_index(name.as_str(), None).await?;
            }
            break;
        }

        let options = IndexOptions::builder().unique(unique).build();
        documents
            .create_index(
                IndexModel::builder().keys(keys).options(options).build(),
                None,
            )
            .await?;
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn client(&self) -> &Client {
        &self.client
    }
}

#[cfg(test)]
mod index_migration_tests {
    use super::*;

    #[test]
    fn duplicate_key_pipeline_groups_every_compound_index_field() {
        let pipeline = duplicate_key_pipeline(&doc! {
            "workspace_id": 1,
            "sequence": 1
        });

        assert_eq!(
            pipeline[0]
                .get_document("$group")
                .unwrap()
                .get_document("_id")
                .unwrap(),
            &doc! {
                "workspace_id": "$workspace_id",
                "sequence": "$sequence"
            }
        );
        assert_eq!(pipeline[1], doc! { "$match": { "count": { "$gt": 1 } } });
        assert_eq!(pipeline[2], doc! { "$limit": 1 });
    }
}
