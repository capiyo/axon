use crate::{
    agent_runtime::AgentRuntime,
    audit::{AuditEvent, AuditStore},
    cache::CacheLayer,
    chat_memory::ChatMemoryStore,
    explore::ExploreStore,
    firebase_auth::FirebaseVerifier,
    firebase_messaging::{FirebaseMessagingError, FirebaseMessagingSender},
    google_auth::GoogleVerifier,
    memory::MemoryRepository,
    memory_architecture::MemoryEpochCoordinator,
    memory_documents::MemoryDocumentRepository,
    memory_intelligence::QoinScoringConfig,
    memory_outbox::MemoryOutbox,
    memory_vector_provider::MemoryVectorProvider,
    model::{
        Agent, Artifact, Project, ProjectMembership, ProjectRole, Task, Workspace,
        WorkspaceMembership,
    },
    model_registry::{DeterministicModelAssigner, ModelAssigner},
    qoin_algorithm::QoinMemoryScoringConfig,
    robotics::TelemetryEvent,
    storage::{
        mongo_entities::MongoEntityRepository, AgentCredentialIdentity, EntityKind,
        IssuedAgentCredential, Storage, StorageError, StorageMutation, StoredEntity, UserWorkspace,
    },
    supervisor::SupervisorRun,
    task_graph_store::MongoTaskGraphStore,
    worker_health::WorkerHealthRegistry,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex as StdMutex, Weak},
};
use tokio::sync::{broadcast, RwLock};
use uuid::Uuid;

#[derive(Default)]
pub struct TelemetryStore {
    pub events_by_device: HashMap<String, Vec<TelemetryEvent>>,
    pub last_sequence_by_device: HashMap<String, u64>,
    pub event_ids: HashSet<String>,
}

#[derive(Clone)]
pub struct RealtimeTicket {
    pub user: Arc<crate::auth_middleware::AuthenticatedUser>,
    pub workspace_id: Uuid,
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Clone, Default)]
pub struct AppState {
    /// Runtime status of long-lived background workers; never persisted as domain data.
    pub worker_health: WorkerHealthRegistry,
    pub explore: Option<Arc<ExploreStore>>,
    /// Bounded process-local cache with expiring MongoDB backing.
    pub cache: Option<Arc<CacheLayer>>,
    pub workspaces: Arc<RwLock<HashMap<Uuid, Workspace>>>,
    pub agents: Arc<RwLock<HashMap<Uuid, Agent>>>,
    pub artifacts: Arc<RwLock<HashMap<Uuid, Artifact>>>,
    pub tasks: Arc<RwLock<HashMap<Uuid, Task>>>,
    pub supervisor_runs: Arc<RwLock<HashMap<Uuid, SupervisorRun>>>,
    /// MongoDB-backed executable DAG checkpoints, separate from run snapshots.
    pub task_graph_store: Option<Arc<MongoTaskGraphStore>>,
    /// Reason autonomous execution is unavailable; ordinary chat features remain enabled.
    pub execution_disabled_reason: Option<String>,
    /// Live provider/model adapters; credentials remain encapsulated inside these runtimes.
    pub provider_runtimes: Arc<RwLock<HashMap<Uuid, AgentRuntime>>>,
    /// Sanitized configuration warnings exposed only through platform-admin endpoints.
    pub provider_reload_warnings: Arc<RwLock<Vec<String>>>,
    /// Provider-wide cooldown deadlines set after rate limiting.
    pub provider_cooldowns: Arc<RwLock<HashMap<String, chrono::DateTime<chrono::Utc>>>>,
    pub provider_cooldown_seconds: Arc<RwLock<u64>>,
    pub provider_parallel_limits: Arc<RwLock<HashMap<String, Arc<tokio::sync::Semaphore>>>>,
    /// Process-local minute windows; daily counters remain durable in MongoDB.
    pub provider_minute_usage:
        Arc<tokio::sync::Mutex<HashMap<Uuid, crate::provider_pool::ProviderMinuteUsage>>>,
    /// Selection counts used to spread concurrent work across providers.
    pub provider_selection_counts: Arc<RwLock<HashMap<String, u64>>>,
    /// Per-run process-local locks allow independent projects to execute concurrently.
    pub supervisor_run_locks: Arc<tokio::sync::Mutex<HashMap<Uuid, Weak<tokio::sync::Mutex<()>>>>>,
    /// Atomic process-local reservations close the race between chat intake and run persistence.
    pub intake_reservations: Arc<StdMutex<HashMap<Uuid, usize>>>,
    execution_claims: Arc<tokio::sync::Mutex<HashMap<Uuid, Uuid>>>,
    assignment_engine: Option<Arc<dyn ModelAssigner>>,
    /// Bounded in-memory simulator stream; never treated as durable device telemetry.
    pub telemetry: Arc<RwLock<TelemetryStore>>,
    /// Runtime cache backed by the append-only audit repository.
    pub audit: Arc<RwLock<AuditStore>>,
    storage: Option<Arc<dyn Storage>>,
    /// Shared MongoDB entity/audit repository.
    pub mongo_entities: Option<Arc<MongoEntityRepository>>,
    pub chat_memory: Option<ChatMemoryStore>,
    pub memory_store: Option<crate::memory_store::MemoryStore>,
    /// Long-form document storage with MongoDB-backed authorization and lifecycle.
    pub memory_documents: Option<Arc<dyn MemoryDocumentRepository>>,
    /// Private user-owned diary entries persisted in MongoDB.
    pub diary: Option<Arc<crate::diary::DiaryStore>>,
    /// MongoDB-backed, owner-scoped WhatsApp drafts and approval state.
    pub whatsapp: Option<Arc<crate::whatsapp::WhatsAppStore>>,
    /// Owner-scoped MongoDB archive and intelligence records for WhatsApp conversations.
    pub whatsapp_intelligence: Option<Arc<crate::whatsapp_intelligence::WhatsAppIntelligenceStore>>,
    pub memory: Option<Arc<MemoryRepository>>,
    pub memory_outbox: Option<MemoryOutbox>,
    /// MongoDB-backed immutable QKV memory epochs and progressive retrieval.
    pub memory_epochs: Option<MemoryEpochCoordinator>,
    pub qoin_memory_scoring: QoinScoringConfig,
    pub qoin_algorithm_scoring: QoinMemoryScoringConfig,
    pub memory_vector_provider: Option<Arc<dyn MemoryVectorProvider>>,
    /// Append-only MongoDB event history used for Session replay after reconnect/restart.
    pub realtime_event_store: Option<Arc<crate::realtime_store::MongoRealtimeEventStore>>,
    pub google_verifier: Option<GoogleVerifier>,
    pub firebase_verifier: Option<FirebaseVerifier>,
    pub firebase_messaging: Option<Arc<FirebaseMessagingSender>>,
    pub simulator_enabled: bool,
    /// Workspace-scoped realtime events; subscribers are ephemeral and reconnect from HTTP state.
    pub realtime_events: Arc<RwLock<Option<broadcast::Sender<crate::realtime::RealtimeEvent>>>>,
    /// Short-lived, single-use WebSocket tickets avoid putting Firebase ID tokens in URLs.
    pub realtime_tickets: Arc<RwLock<HashMap<String, RealtimeTicket>>>,
}

impl AppState {
    pub fn with_worker_health(mut self, registry: WorkerHealthRegistry) -> Self {
        self.worker_health = registry;
        self
    }

    /// Reserve one autonomous-run slot while the durable run record is being created.
    /// The persisted run count remains authoritative; reservations only close the
    /// short concurrent-intake window before create_run has written that record.
    pub fn try_reserve_intake_slot(&self, user_id: Uuid, active_runs: usize, maximum: usize) -> bool {
        let Ok(mut reservations) = self.intake_reservations.lock() else {
            return false;
        };
        let reserved = reservations.get(&user_id).copied().unwrap_or(0);
        if active_runs.saturating_add(reserved) >= maximum {
            return false;
        }
        *reservations.entry(user_id).or_insert(0) += 1;
        true
    }

    pub fn release_intake_slot(&self, user_id: Uuid) {
        if let Ok(mut reservations) = self.intake_reservations.lock() {
            let remove = if let Some(count) = reservations.get_mut(&user_id) {
                *count = count.saturating_sub(1);
                *count == 0
            } else {
                false
            };
            if remove {
                reservations.remove(&user_id);
            }
        }
    }

    pub async fn publish_realtime(&self, mut event: crate::realtime::RealtimeEvent) {
        if let Some(store) = &self.realtime_event_store {
            match store.append(&event).await {
                Ok(sequence) => event.sequence = Some(sequence),
                Err(error) => {
                    tracing::error!(%error, event_id = %event.id, workspace_id = %event.workspace_id, "durable Session event append failed; event was not broadcast");
                    return;
                }
            }
        }
        let sender = {
            let mut slot = self.realtime_events.write().await;
            slot.get_or_insert_with(|| tokio::sync::broadcast::channel(512).0).clone()
        };
        let _ = sender.send(event);
    }

    /// Broadcast a transient event without writing it to durable replay history.
    /// Used for token deltas: completed messages are persisted separately.
    pub async fn publish_realtime_ephemeral(&self, event: crate::realtime::RealtimeEvent) {
        let sender = {
            let mut slot = self.realtime_events.write().await;
            slot.get_or_insert_with(|| tokio::sync::broadcast::channel(512).0).clone()
        };
        let _ = sender.send(event);
    }

    pub async fn subscribe_realtime(&self) -> tokio::sync::broadcast::Receiver<crate::realtime::RealtimeEvent> {
        let sender = {
            let mut slot = self.realtime_events.write().await;
            slot.get_or_insert_with(|| tokio::sync::broadcast::channel(512).0).clone()
        };
        sender.subscribe()
    }

    pub async fn issue_realtime_ticket(
        &self,
        user: Arc<crate::auth_middleware::AuthenticatedUser>,
        workspace_id: Uuid,
    ) -> String {
        let now = chrono::Utc::now();
        let mut tickets = self.realtime_tickets.write().await;
        tickets.retain(|_, ticket| ticket.expires_at > now);
        let ticket = format!("wst_{}", Uuid::new_v4().simple());
        tickets.insert(ticket.clone(), RealtimeTicket {
            user,
            workspace_id,
            expires_at: now + chrono::Duration::seconds(45),
        });
        ticket
    }

    pub async fn consume_realtime_ticket(
        &self,
        ticket: &str,
        workspace_id: Uuid,
    ) -> Option<Arc<crate::auth_middleware::AuthenticatedUser>> {
        let mut tickets = self.realtime_tickets.write().await;
        let issued = tickets.remove(ticket)?;
        if issued.workspace_id != workspace_id || issued.expires_at <= chrono::Utc::now() {
            return None;
        }
        Some(issued.user)
    }
    pub fn with_realtime_event_store(
        mut self,
        store: Arc<crate::realtime_store::MongoRealtimeEventStore>,
    ) -> Self {
        self.realtime_event_store = Some(store);
        self
    }

    pub fn with_task_graph_store(mut self, store: Arc<MongoTaskGraphStore>) -> Self {
        self.task_graph_store = Some(store);
        self.execution_disabled_reason = None;
        self
    }

    pub fn with_execution_disabled_reason(mut self, reason: impl Into<String>) -> Self {
        self.task_graph_store = None;
        self.execution_disabled_reason = Some(reason.into());
        self
    }

    pub fn execution_enabled(&self) -> bool {
        self.task_graph_store.is_some() && self.execution_disabled_reason.is_none()
    }

    pub async fn lock_supervisor_run(&self, run_id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self.supervisor_run_locks.lock().await;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(&run_id).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(run_id, Arc::downgrade(&lock));
        lock
    }

    pub async fn with_mongo_entity_repository(
        mut self,
        repository: Option<Arc<MongoEntityRepository>>,
    ) -> Result<Self, StorageError> {
        self.mongo_entities = repository;
        self.explore = self
            .mongo_entities
            .as_ref()
            .map(|repository| Arc::new(ExploreStore::new(repository.clone())));
        if let Some(repository) = &self.mongo_entities {
            self.workspaces.write().await.clear();
            self.agents.write().await.clear();
            self.artifacts.write().await.clear();
            self.tasks.write().await.clear();
            self.supervisor_runs.write().await.clear();

            for entity in repository
                .list_entities(EntityKind::Workspace, None, None)
                .await?
            {
                if let StoredEntity::Workspace(item) = entity {
                    self.workspaces.write().await.insert(item.id, item);
                }
            }
            for entity in repository
                .list_entities(EntityKind::Agent, None, None)
                .await?
            {
                if let StoredEntity::Agent(item) = entity {
                    self.agents.write().await.insert(item.id, item);
                }
            }
            for entity in repository
                .list_entities(EntityKind::Artifact, None, None)
                .await?
            {
                if let StoredEntity::Artifact(item) = entity {
                    self.artifacts.write().await.insert(item.id, item);
                }
            }
            for entity in repository
                .list_entities(EntityKind::Task, None, None)
                .await?
            {
                if let StoredEntity::Task(item) = entity {
                    self.tasks.write().await.insert(item.id, item);
                }
            }
            // Entity snapshots can contain older duplicate documents from
            // pre-index deployments. Recovery must never let an older run
            // checkpoint overwrite a newer planner approval after restart.
            let mut restored_supervisor_runs = HashMap::new();
            for entity in repository
                .list_entities(EntityKind::SupervisorRun, None, None)
                .await?
            {
                if let StoredEntity::SupervisorRun(item) = entity {
                    let should_replace = restored_supervisor_runs
                        .get(&item.id)
                        .is_none_or(|current: &SupervisorRun| {
                            (item.version, &item.updated_at) > (current.version, &current.updated_at)
                        });
                    if should_replace {
                        restored_supervisor_runs.insert(item.id, item);
                    }
                }
            }
            *self.supervisor_runs.write().await = restored_supervisor_runs;

            let workspace_ids: Vec<_> = self.workspaces.read().await.keys().copied().collect();
            let mut events = Vec::new();
            for workspace_id in workspace_ids {
                events.extend(repository.list_audit_events(workspace_id, None).await?);
            }
            self.audit.write().await.restore(events);
        }
        Ok(self)
    }

    pub fn with_cache(mut self, cache: Arc<CacheLayer>) -> Self {
        self.cache = Some(cache);
        self
    }

    pub fn with_explore_store(mut self, store: Arc<ExploreStore>) -> Self {
        self.explore = Some(store);
        self
    }

    pub async fn with_storage(storage: Arc<dyn Storage>) -> Result<Self, StorageError> {
        let chat_memory = Some(storage.chat_memory_store());
        let state = Self {
            storage: Some(storage.clone()),
            chat_memory,
            google_verifier: None,
            firebase_verifier: None,
            simulator_enabled: false,
            ..Self::default()
        };

        for entity in storage.list_entities(EntityKind::Workspace, None).await? {
            match entity {
                StoredEntity::Workspace(item) => {
                    state.workspaces.write().await.insert(item.id, item);
                }
                _ => return Err(StorageError::InvalidStoredEntityKind),
            }
        }
        for entity in storage.list_entities(EntityKind::Agent, None).await? {
            match entity {
                StoredEntity::Agent(item) => {
                    state.agents.write().await.insert(item.id, item);
                }
                _ => return Err(StorageError::InvalidStoredEntityKind),
            }
        }
        for entity in storage.list_entities(EntityKind::Artifact, None).await? {
            match entity {
                StoredEntity::Artifact(item) => {
                    state.artifacts.write().await.insert(item.id, item);
                }
                _ => return Err(StorageError::InvalidStoredEntityKind),
            }
        }
        for entity in storage.list_entities(EntityKind::Task, None).await? {
            match entity {
                StoredEntity::Task(item) => {
                    state.tasks.write().await.insert(item.id, item);
                }
                _ => return Err(StorageError::InvalidStoredEntityKind),
            }
        }
        for entity in storage
            .list_entities(EntityKind::SupervisorRun, None)
            .await?
        {
            match entity {
                StoredEntity::SupervisorRun(item) => {
                    state.supervisor_runs.write().await.insert(item.id, item);
                }
                _ => return Err(StorageError::InvalidStoredEntityKind),
            }
        }

        let workspace_ids: Vec<_> = state.workspaces.read().await.keys().copied().collect();
        let mut audit_events = Vec::new();
        for workspace_id in workspace_ids {
            audit_events.extend(storage.list_audit_events(workspace_id).await?);
        }
        state.audit.write().await.restore(audit_events);

        Ok(state)
    }

    pub fn with_chat_memory_store(mut self, store: Option<ChatMemoryStore>) -> Self {
        self.chat_memory = store;
        self
    }

    pub fn with_agent_memory_store(
        mut self,
        store: Option<crate::memory_store::MemoryStore>,
    ) -> Self {
        self.memory_store = store;
        self
    }

    pub fn with_memory_document_repository(
        mut self,
        repository: Option<Arc<dyn MemoryDocumentRepository>>,
    ) -> Self {
        self.memory_documents = repository;
        self
    }

    pub fn with_whatsapp_store(mut self, store: Option<Arc<crate::whatsapp::WhatsAppStore>>) -> Self {
        self.whatsapp = store;
        self
    }

    pub fn with_whatsapp_intelligence_store(mut self, store: Option<Arc<crate::whatsapp_intelligence::WhatsAppIntelligenceStore>>) -> Self {
        self.whatsapp_intelligence = store;
        self
    }

    pub fn with_diary_store(mut self, store: Option<Arc<crate::diary::DiaryStore>>) -> Self {
        self.diary = store;
        self
    }

    pub fn with_memory_repository(mut self, repository: Option<Arc<MemoryRepository>>) -> Self {
        self.memory = repository;
        self
    }

    pub fn with_memory_outbox(mut self, outbox: Option<MemoryOutbox>) -> Self {
        self.memory_outbox = outbox;
        self
    }

    pub fn with_memory_epoch_coordinator(
        mut self,
        coordinator: Option<MemoryEpochCoordinator>,
    ) -> Self {
        self.memory_epochs = coordinator;
        self
    }

    pub fn assignment_engine(&self) -> Arc<dyn ModelAssigner> {
        self.assignment_engine
            .clone()
            .unwrap_or_else(|| Arc::new(DeterministicModelAssigner))
    }

    pub async fn mark_latest_provider_attempt_verified(
        &self,
        run_id: Uuid,
        node_id: Uuid,
        agent_id: Uuid,
        task_attempt: u8,
        passed: bool,
    ) -> Result<Option<u64>, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .mark_latest_provider_attempt_verified(run_id, node_id, agent_id, task_attempt, passed)
            .await
            .map_err(StorageError::from)
    }

    pub async fn mark_provider_attempt_verified(
        &self,
        run_id: Uuid,
        node_id: Uuid,
        agent_id: Uuid,
        provider_attempt: u8,
        passed: bool,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .mark_provider_attempt_verified(run_id, node_id, agent_id, provider_attempt, passed)
            .await
            .map_err(StorageError::from)
    }

    pub async fn record_provider_attempt(
        &self,
        run_id: Uuid,
        node_id: Uuid,
        agent_id: Uuid,
        provider_id: &str,
        model_id: &str,
        provider_attempt: u8,
        outcome: &str,
        error_kind: Option<&str>,
        latency_ms: Option<u64>,
    ) -> Result<(), StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .record_provider_attempt(
                run_id,
                node_id,
                agent_id,
                provider_id,
                model_id,
                provider_attempt,
                outcome,
                error_kind,
                latency_ms,
            )
            .await
            .map_err(StorageError::from)
    }

    pub async fn provider_daily_usage(
        &self,
        agent_id: Uuid,
        usage_date: &str,
    ) -> Result<(u64, u64), StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .provider_daily_usage(agent_id, usage_date)
            .await
            .map_err(StorageError::from)
    }

    pub async fn reserve_provider_daily_quota(
        &self,
        agent_id: Uuid,
        usage_date: &str,
        request_limit: Option<u32>,
        token_limit: Option<u64>,
        estimated_tokens: u64,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .reserve_provider_daily_quota(
                agent_id,
                usage_date,
                request_limit,
                token_limit,
                estimated_tokens,
            )
            .await
            .map_err(StorageError::from)
    }

    pub async fn reconcile_provider_daily_tokens(
        &self,
        agent_id: Uuid,
        usage_date: &str,
        reserved_tokens: u64,
        actual_tokens: u64,
    ) -> Result<(), StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .reconcile_provider_daily_tokens(agent_id, usage_date, reserved_tokens, actual_tokens)
            .await
            .map_err(StorageError::from)
    }

    pub async fn daily_model_spend(
        &self,
        user_id: Uuid,
        usage_date: &str,
    ) -> Result<u64, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .daily_model_spend(user_id, usage_date)
            .await
            .map_err(StorageError::from)
    }

    pub async fn reserve_model_spend(
        &self,
        user_id: Uuid,
        workspace_id: Uuid,
        usage_date: &str,
        amount_micros: u64,
        daily_limit_micros: u64,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .reserve_model_spend(
                user_id,
                workspace_id,
                usage_date,
                amount_micros,
                daily_limit_micros,
            )
            .await
            .map_err(StorageError::from)
    }

    pub async fn claim_task_execution(
        &self,
        task_id: Uuid,
        owner_token: Uuid,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            repository
                .claim_task_execution(task_id, owner_token, std::time::Duration::from_secs(240))
                .await
                .map_err(StorageError::from)
        } else if let Some(storage) = &self.storage {
            storage
                .claim_task_execution(task_id, owner_token, 240)
                .await
        } else {
            {
                let mut claims = self.execution_claims.lock().await;
                if let std::collections::hash_map::Entry::Vacant(entry) = claims.entry(task_id) {
                    entry.insert(owner_token);
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
        }
    }

    pub async fn release_task_execution(
        &self,
        task_id: Uuid,
        owner_token: Uuid,
    ) -> Result<(), StorageError> {
        if let Some(repository) = &self.mongo_entities {
            repository
                .release_task_execution(task_id, owner_token)
                .await
                .map_err(StorageError::from)
        } else if let Some(storage) = &self.storage {
            storage.release_task_execution(task_id, owner_token).await
        } else {
            {
                let mut claims = self.execution_claims.lock().await;
                if claims.get(&task_id) == Some(&owner_token) {
                    claims.remove(&task_id);
                }
                Ok(())
            }
        }
    }

    pub async fn list_entities(
        &self,
        kind: EntityKind,
        workspace_id: Option<Uuid>,
    ) -> Result<Vec<StoredEntity>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            repository
                .list_entities(kind, workspace_id, None)
                .await
                .map_err(StorageError::from)
        } else {
            match &self.storage {
                Some(storage) => storage.list_entities(kind, workspace_id).await,
                None => Ok(Vec::new()),
            }
        }
    }

    pub async fn record_audit_event(&self, event: AuditEvent) -> Result<(), StorageError> {
        if let Some(repository) = &self.mongo_entities {
            let persisted = repository
                .append_audit_event(event)
                .await
                .map_err(StorageError::from)?;
            self.audit.write().await.restore(vec![persisted]);
        } else {
            self.audit.write().await.append_event(event);
        }
        Ok(())
    }

    pub async fn persist_entity(
        &self,
        entity: StoredEntity,
        related_entities: Vec<StoredEntity>,
        event: AuditEvent,
    ) -> Result<(), StorageError> {
        let mutation = StorageMutation {
            entity,
            related_entities,
            audit: event.clone(),
        };
        if let Some(repository) = &self.mongo_entities {
            repository.apply(mutation).await?;
        } else if let Some(storage) = &self.storage {
            storage.apply(mutation).await?;
        }

        self.audit.write().await.append_event(event);
        Ok(())
    }

    pub fn with_qoin_memory_scoring_config(mut self, config: QoinScoringConfig) -> Self {
        self.qoin_memory_scoring = config;
        self
    }

    pub fn with_qoin_algorithm_scoring_config(mut self, config: QoinMemoryScoringConfig) -> Self {
        self.qoin_algorithm_scoring = config;
        self
    }

    pub fn with_memory_vector_provider(
        mut self,
        provider: Option<Arc<dyn MemoryVectorProvider>>,
    ) -> Self {
        self.memory_vector_provider = provider;
        self
    }

    pub fn with_firebase_messaging_sender(
        mut self,
        sender: Option<Arc<FirebaseMessagingSender>>,
    ) -> Self {
        self.firebase_messaging = sender.clone();
        if let Some(repository) = self.mongo_entities.as_ref() {
            self.explore = Some(Arc::new(
                ExploreStore::new(repository.clone()).with_messaging_sender(sender),
            ));
        }
        self
    }

    pub fn with_firebase_verifier(
        mut self,
        verifier: FirebaseVerifier,
        simulator_enabled: bool,
    ) -> Self {
        self.firebase_verifier = Some(verifier);
        self.simulator_enabled = simulator_enabled;
        self
    }

    pub async fn register_push_device(
        &self,
        user_id: Uuid,
        token: &str,
        platform: &str,
    ) -> Result<(), StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .register_push_device(user_id, token, platform)
            .await
            .map_err(StorageError::from)
    }

    pub async fn unregister_push_device(
        &self,
        user_id: Uuid,
        token: &str,
    ) -> Result<(), StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .unregister_push_device(user_id, token)
            .await
            .map_err(StorageError::from)
    }

    /// Deliver a push to a user's currently registered FCM devices.
    /// All native clients register Firebase Messaging tokens; raw APNs tokens
    /// must never be inserted into the FCM device registry.
    pub async fn send_push_to_user(
        &self,
        user_id: Uuid,
        title: &str,
        body: &str,
        data: &HashMap<String, String>,
    ) -> Result<usize, String> {
        let Some(repository) = self.mongo_entities.as_ref() else {
            return Err("MongoDB device registry is unavailable".into());
        };
        let Some(sender) = self.firebase_messaging.as_ref() else {
            return Ok(0);
        };
        let devices = repository
            .list_push_devices(user_id)
            .await
            .map_err(|error| error.to_string())?;
        let mut delivered = 0;
        for (token, platform) in devices {
            match sender
                .send_to_fcm_token(&token, &platform, title, body, data)
                .await
            {
                Ok(()) => delivered += 1,
                Err(FirebaseMessagingError::UnregisteredToken) => {
                    if let Err(error) = repository.unregister_push_device(user_id, &token).await {
                        tracing::warn!(
                            user_id = %user_id,
                            platform = %platform,
                            %error,
                            "stale FCM token could not be removed"
                        );
                    }
                }
                Err(error) => tracing::warn!(
                    user_id = %user_id,
                    platform = %platform,
                    error = %error,
                    "push notification delivery failed"
                ),
            }
        }
        Ok(delivered)
    }

    pub async fn create_notification(
        &self,
        recipient_id: Uuid,
        workspace_id: Option<Uuid>,
        event_type: &str,
        entity_type: &str,
        entity_id: Uuid,
        title: &str,
        body: &str,
        actor_id: Uuid,
    ) -> Result<bool, String> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or_else(|| "MongoDB notification storage is unavailable".to_owned())?;
        let created = repository
            .create_notification(
                recipient_id,
                workspace_id,
                event_type,
                entity_type,
                entity_id,
                title,
                body,
                actor_id,
            )
            .await
            .map_err(|error| error.to_string())?;
        if created {
            let mut data = HashMap::new();
            data.insert("event_type".to_owned(), event_type.to_owned());
            data.insert("entity_type".to_owned(), entity_type.to_owned());
            data.insert("entity_id".to_owned(), entity_id.to_string());
            let _ = self
                .send_push_to_user(recipient_id, title, body, &data)
                .await;
        }
        Ok(created)
    }

    pub async fn list_notifications(
        &self,
        user_id: Uuid,
        limit: i64,
        offset: i64,
    ) -> Result<crate::storage::mongo_entities::MongoNotificationPage, String> {
        self.mongo_entities
            .as_ref()
            .ok_or_else(|| "MongoDB notification storage is unavailable".to_owned())?
            .list_notifications(user_id, limit, offset)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn mark_notification_read(
        &self,
        notification_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, String> {
        self.mongo_entities
            .as_ref()
            .ok_or_else(|| "MongoDB notification storage is unavailable".to_owned())?
            .mark_notification_read(notification_id, user_id)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn mark_all_notifications_read(&self, user_id: Uuid) -> Result<u64, String> {
        self.mongo_entities
            .as_ref()
            .ok_or_else(|| "MongoDB notification storage is unavailable".to_owned())?
            .mark_all_notifications_read(user_id)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn ensure_firebase_user(
        &self,
        project_id: &str,
        uid: &str,
        email: Option<&str>,
        display_name: Option<&str>,
        avatar_url: Option<&str>,
    ) -> Result<UserWorkspace, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .ensure_firebase_user(project_id, uid, email, display_name, avatar_url)
            .await
            .map_err(StorageError::from)
    }

    pub fn with_google_verifier(
        mut self,
        verifier: GoogleVerifier,
        simulator_enabled: bool,
    ) -> Self {
        self.google_verifier = Some(verifier);
        self.simulator_enabled = simulator_enabled;
        self
    }

    #[cfg(test)]
    pub async fn ensure_test_user(
        &self,
        namespace: &str,
        subject: &str,
    ) -> Result<UserWorkspace, StorageError> {
        let identity_subject = format!("test:{namespace}:{subject}");
        let email = format!("{subject}@example.invalid");
        self.ensure_google_user(&identity_subject, &email, Some(subject), None)
            .await
    }

    pub async fn ensure_google_user(
        &self,
        subject: &str,
        email: &str,
        display_name: Option<&str>,
        avatar_url: Option<&str>,
    ) -> Result<UserWorkspace, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .ensure_google_user(subject, email, display_name, avatar_url)
            .await
            .map_err(StorageError::from)
    }

    pub async fn is_agent_owner(&self, user_id: Uuid, workspace_id: Uuid, agent_id: Uuid) -> bool {
        self.agents
            .read()
            .await
            .get(&agent_id)
            .is_some_and(|agent| {
                agent.workspace_id == workspace_id && agent.created_by_user_id == Some(user_id)
            })
    }

    pub async fn is_workspace_member(
        &self,
        user_id: uuid::Uuid,
        workspace_id: uuid::Uuid,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .is_workspace_member(user_id, workspace_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn list_user_workspaces(
        &self,
        user_id: uuid::Uuid,
    ) -> Result<Vec<Workspace>, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .list_user_workspaces(user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn create_workspace_for_user(
        &self,
        user_id: uuid::Uuid,
        name: String,
        actor: String,
    ) -> Result<Workspace, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .create_workspace_for_user(user_id, name, actor)
            .await
            .map_err(StorageError::from)
    }

    pub async fn issue_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<IssuedAgentCredential, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .issue_agent_credential(workspace_id, agent_id, owner_user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn rotate_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<Option<IssuedAgentCredential>, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .rotate_agent_credential(workspace_id, agent_id, credential_id, owner_user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn revoke_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .revoke_agent_credential(workspace_id, agent_id, credential_id, owner_user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn authenticate_agent_credential(
        &self,
        token: &str,
    ) -> Result<Option<AgentCredentialIdentity>, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .authenticate_agent_credential(token)
            .await
            .map_err(StorageError::from)
    }

    pub async fn add_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<WorkspaceMembership, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .add_workspace_member(workspace_id, actor_user_id, target_user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn revoke_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .revoke_workspace_member(workspace_id, actor_user_id, target_user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn create_project_for_user(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
        name: String,
    ) -> Result<Project, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .create_project_for_user(workspace_id, user_id, name)
            .await
            .map_err(StorageError::from)
    }

    pub async fn list_user_projects(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<Project>, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .list_user_projects(workspace_id, user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn is_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .is_project_member(workspace_id, project_id, user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn set_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
        role: ProjectRole,
    ) -> Result<ProjectMembership, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .set_project_member(
                workspace_id,
                project_id,
                actor_user_id,
                target_user_id,
                role,
            )
            .await
            .map_err(StorageError::from)
    }

    pub async fn revoke_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        let repository = self
            .mongo_entities
            .as_ref()
            .ok_or(StorageError::IdentityStorageUnavailable)?;
        repository
            .revoke_project_member(workspace_id, project_id, actor_user_id, target_user_id)
            .await
            .map_err(StorageError::from)
    }

    pub async fn list_audit_events(
        &self,
        workspace_id: uuid::Uuid,
    ) -> Result<Vec<AuditEvent>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            repository
                .list_audit_events(workspace_id, None)
                .await
                .map_err(StorageError::from)
        } else {
            match &self.storage {
                Some(storage) => storage.list_audit_events(workspace_id).await,
                None => Ok(self.audit.read().await.list_workspace(workspace_id)),
            }
        }
    }

    pub fn storage_is_durable(&self) -> bool {
        self.mongo_entities.is_some() || self.storage.is_some()
    }

    pub async fn storage_is_ready(&self) -> bool {
        let mongo_ready = match &self.mongo_entities {
            Some(repository) => repository.ping().await.is_ok(),
            None => true,
        };
        mongo_ready && (self.mongo_entities.is_some() || self.storage.is_some())
    }
}

#[cfg(test)]
mod supervisor_run_lock_tests {
    use super::*;

    #[tokio::test]
    async fn supervisor_run_locks_are_shared_per_run_and_isolated_between_runs() {
        let state = AppState::default();
        let first_id = Uuid::new_v4();
        let second_id = Uuid::new_v4();

        let first = state.lock_supervisor_run(first_id).await;
        let same = state.lock_supervisor_run(first_id).await;
        let second = state.lock_supervisor_run(second_id).await;

        assert!(Arc::ptr_eq(&first, &same));
        assert!(!Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn intake_reservations_enforce_the_concurrent_run_limit_per_user() {
        let state = AppState::default();
        let user = Uuid::new_v4();
        let other_user = Uuid::new_v4();

        for _ in 0..5 {
            assert!(state.try_reserve_intake_slot(user, 0, 5));
        }
        assert!(!state.try_reserve_intake_slot(user, 0, 5));
        assert!(state.try_reserve_intake_slot(other_user, 0, 5));

        state.release_intake_slot(user);
        assert!(state.try_reserve_intake_slot(user, 0, 5));
    }
}
