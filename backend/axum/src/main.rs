use future_api::{
    app,
    cache::{CacheLayer, CachingMemoryVectorProvider},
    chat_geometry::ChatGeometryWorker,
    chat_memory::ChatMemoryStore,
    config::BackendConfig,
    memory::MemoryRepository,
    memory_architecture::MemoryEpochCoordinator,
    memory_documents::{MemoryDocumentRepository, MongoMemoryDocumentRepository},
    memory_outbox::MemoryOutbox,
    memory_store::MemoryStore,
    memory_vector_provider::{
        LexicalMemoryVectorProvider, MemoryVectorProvider, OpenAiCompatibleMemoryVectorProvider,
    },
    mongo_backend::MongoBackend,
    provider_pool::reload_providers,
    storage::mongo_entities::MongoEntityRepository,
    task_graph_store::MongoTaskGraphStore,
    AppState,
};
use std::{env, net::SocketAddr, sync::Arc};
use tokio::net::TcpListener;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

fn env_value(name: &str, legacy_name: &str) -> Option<String> {
    env::var(name).ok().or_else(|| env::var(legacy_name).ok())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "future_api=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let firebase_project_id =
        env::var("FIREBASE_PROJECT_ID").map_err(|_| "FIREBASE_PROJECT_ID must be configured")?;
    let verifier = future_api::firebase_auth::FirebaseVerifier::new(firebase_project_id.clone())?;
    let firebase_messaging =
        future_api::firebase_messaging::FirebaseMessagingSender::from_environment()?.map(Arc::new);
    if let Some(sender) = &firebase_messaging {
        if sender.project_id() != firebase_project_id {
            return Err(
                "Firebase service-account project_id must match FIREBASE_PROJECT_ID".into(),
            );
        }
    }
    if firebase_messaging.is_none() {
        tracing::warn!(
            "Firebase push delivery is disabled; configure FIREBASE_SERVICE_ACCOUNT_JSON or FIREBASE_CLIENT_EMAIL and FIREBASE_PRIVATE_KEY"
        );
    }

    let config = BackendConfig::from_env()?;
    let settings = config
        .mongo
        .as_ref()
        .ok_or("FUTURE_MONGODB_URI is required; MongoDB is the only persistence backend")?;
    let backend = MongoBackend::connect(
        &settings.uri,
        &settings.database,
        settings.connect_timeout,
        settings.server_selection_timeout,
        settings.max_pool_size,
    )
    .await?;

    let cache = Arc::new(CacheLayer::new(&backend).await?);
    let memory_epochs = MemoryEpochCoordinator::new(backend.clone())
        .with_qoin_scoring_version(config.qoin_memory_scoring.effective_version());
    memory_epochs.ensure_indexes().await?;
    tokio::spawn(memory_epochs.clone().run_hourly());
    let chat_geometry = ChatGeometryWorker::from_environment(backend.clone());
    chat_geometry.ensure_indexes().await?;
    tokio::spawn(chat_geometry.clone().run());
    let task_graph_store = if backend.transactions_supported() {
        Some(Arc::new(MongoTaskGraphStore::new(backend.clone()).await?))
    } else {
        None
    };
    let entity_repository = Arc::new(MongoEntityRepository::new(backend.clone()));
    entity_repository.ensure_provider_usage_indexes().await?;
    let memory_documents: Arc<dyn MemoryDocumentRepository> = Arc::new(
        MongoMemoryDocumentRepository::from_backend(backend.clone(), &settings.collection).await?,
    );
    let capability_memory =
        Arc::new(MemoryRepository::connect(&settings.uri, &settings.database).await?);
    let agent_memory = MemoryStore::new(backend.clone());
    let semantic_embeddings = OpenAiCompatibleMemoryVectorProvider::from_environment()?;
    if let Some(provider) = semantic_embeddings.as_ref() {
        let provider = provider.clone();
        let geometry = chat_geometry.clone();
        tokio::spawn(async move {
            loop {
                match provider.discover_models().await {
                    Ok(models) => {
                        let discovered = models.len();
                        if let Err(error) = geometry
                            .register_discovered_models("openai-compatible", &models)
                            .await
                        {
                            tracing::warn!(%error, "embedding model catalog persistence failed");
                        } else {
                            tracing::info!(discovered, "embedding model catalog discovery completed");
                        }
                    }
                    Err(error) => tracing::warn!(%error, "embedding model catalog discovery unavailable"),
                }
                tokio::time::sleep(std::time::Duration::from_secs(6 * 60 * 60)).await;
            }
        });
    }
    let memory_vector_provider: Arc<dyn MemoryVectorProvider> = match semantic_embeddings {
        Some(provider) => {
            tracing::info!(model_version = %provider.model_version(), "semantic chat embeddings enabled");
            Arc::new(provider)
        }
        None => {
            tracing::warn!(
                "semantic embeddings are not configured; using deterministic lexical fallback"
            );
            let dimension = config
                .qoin_algorithm_scoring
                .dimension_for(future_api::qoin_algorithm::MEMORY_MODEL_VERSION)
                .unwrap_or(future_api::qoin_algorithm::DEFAULT_EMBEDDING_DIMENSION);
            Arc::new(LexicalMemoryVectorProvider::with_dimension(dimension)?)
        }
    };

    let simulator_enabled = env_value("FUTURE_ENABLE_SIMULATOR", "FORUM_ENABLE_SIMULATOR")
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let chat_store = ChatMemoryStore::new(backend.clone());
    chat_store.ensure_supervisor_memory_indexes().await?;

    let state = AppState::default();
    let state = if let Some(store) = task_graph_store.as_ref() {
        state.with_task_graph_store(store.clone())
    } else {
        state.with_execution_disabled_reason("mongodb_not_replica_set")
    };
    let state = state
        .with_cache(cache.clone())
        .with_mongo_entity_repository(Some(entity_repository))
        .await?
        .with_chat_memory_store(Some(chat_store))
        .with_agent_memory_store(Some(agent_memory))
        .with_memory_document_repository(Some(memory_documents.clone()))
        .with_memory_outbox(Some(MemoryOutbox::new(
            backend.clone(),
            memory_documents.clone(),
        )))
        .with_memory_epoch_coordinator(Some(memory_epochs))
        .with_memory_repository(Some(capability_memory))
        .with_qoin_memory_scoring_config(config.qoin_memory_scoring)
        .with_qoin_algorithm_scoring_config(config.qoin_algorithm_scoring)
        .with_memory_vector_provider(Some(Arc::new(CachingMemoryVectorProvider::new(
            memory_vector_provider,
            cache.clone(),
        ))))
        .with_firebase_messaging_sender(firebase_messaging.clone())
        .with_firebase_verifier(verifier, simulator_enabled);

    if let Err(error) = reload_providers(&state).await {
        tracing::error!(%error, "provider configuration reload failed; API remains available without newly loaded provider runtimes");
    }

    // Backfill and retry persisted chat vectors. Message writes enqueue their
    // own asynchronous indexing; this worker recovers pending/failed rows and
    // lazily refreshes stale model versions without re-embedding unchanged text.
    if let (Some(chat_store), Some(memory_store), Some(vector_provider)) = (
        state.chat_memory.clone(),
        state.memory_store.clone(),
        state.memory_vector_provider.clone(),
    ) {
        tokio::spawn(async move {
            loop {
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
                                    vector_provider.as_ref(),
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
                                vector_provider.as_ref(),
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
                                vector_provider.as_ref(),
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
                tracing::info!(indexed_messages, "chat and supervisor memory vector retry/backfill pass completed");
                tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            }
        });
    }

    // Resume assigned supervisor runs from their last MongoDB checkpoint.
    // This is independent of whether the originating browser Session remains open.
    if let Some(task_graph_store) = task_graph_store.as_ref() {
        let recovered_nodes = task_graph_store.recover_interrupted().await?;
        tracing::info!(
            recovered_nodes,
            "interrupted supervisor DAG nodes recovered from MongoDB"
        );
        future_api::resume_pending_supervisor_runs(state.clone()).await;
    } else {
        tracing::warn!(
            reason = "mongodb_not_replica_set",
            "autonomous supervisor execution recovery is disabled; chat and other API features remain available"
        );
    }

    let platform_port = env::var("PORT").ok();
    let host = env_value("FUTURE_HOST", "FORUM_HOST").unwrap_or_else(|| {
        if platform_port.is_some() {
            "0.0.0.0".to_owned()
        } else {
            "127.0.0.1".to_owned()
        }
    });
    let port = env_value("FUTURE_PORT", "FORUM_PORT")
        .or(platform_port)
        .unwrap_or_else(|| "8080".to_owned())
        .parse::<u16>()?;
    let address: SocketAddr = format!("{host}:{port}").parse()?;

    backend.ping().await?;
    let listener = TcpListener::bind(address).await?;
    tracing::info!(
        %address,
        database = %settings.database,
        entity_repository = "mongodb",
        memory_documents = "mongodb",
        agent_memory = "mongodb",
        simulator_enabled,
        firebase_messaging_enabled = firebase_messaging.is_some(),
        "Axon API listening with MongoDB as the authoritative persistence backend"
    );

    axum::serve(listener, app(state)).await?;
    Ok(())
}
