use crate::{
    audit::{AuditEvent, AuditStore},
    chat_memory::ChatMemoryStore,
    explore::ExploreStore,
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
    qoin_vectors::QoinVectorClient,
    robotics::TelemetryEvent,
    storage::{
        mongo_entities::MongoEntityRepository, AgentCredentialIdentity, EntityKind,
        IssuedAgentCredential, Storage, StorageError, StorageMutation, StoredEntity, UserWorkspace,
    },
    supervisor::SupervisorRun,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tokio::sync::RwLock;
use uuid::Uuid;

#[derive(Default)]
pub struct TelemetryStore {
    pub events_by_device: HashMap<String, Vec<TelemetryEvent>>,
    pub last_sequence_by_device: HashMap<String, u64>,
    pub event_ids: HashSet<String>,
}

#[derive(Clone, Default)]
pub struct AppState {
    pub explore: Option<Arc<ExploreStore>>,
    pub workspaces: Arc<RwLock<HashMap<Uuid, Workspace>>>,
    pub agents: Arc<RwLock<HashMap<Uuid, Agent>>>,
    pub artifacts: Arc<RwLock<HashMap<Uuid, Artifact>>>,
    pub tasks: Arc<RwLock<HashMap<Uuid, Task>>>,
    pub supervisor_runs: Arc<RwLock<HashMap<Uuid, SupervisorRun>>>,
    pub supervisor_run_lock: Arc<tokio::sync::Mutex<()>>,
    execution_claims: Arc<tokio::sync::Mutex<HashMap<Uuid, Uuid>>>,
    assignment_engine: Option<Arc<dyn ModelAssigner>>,
    /// Bounded in-memory simulator stream; never treated as durable device telemetry.
    pub telemetry: Arc<RwLock<TelemetryStore>>,
    /// Runtime cache backed by the append-only audit table when SQLite is configured.
    pub audit: Arc<RwLock<AuditStore>>,
    storage: Option<Arc<dyn Storage>>,
    /// Shared MongoDB entity/audit repository during the SQLite-to-Mongo transition.
    pub mongo_entities: Option<Arc<MongoEntityRepository>>,
    pub chat_memory: Option<ChatMemoryStore>,
    pub memory_store: Option<crate::memory_store::MemoryStore>,
    pub memory_epochs: Option<MemoryEpochCoordinator>,
    /// Long-form document storage. Authorization and lifecycle remain in SQLite.
    pub memory_documents: Option<Arc<dyn MemoryDocumentRepository>>,
    pub memory: Option<Arc<MemoryRepository>>,
    pub memory_outbox: Option<MemoryOutbox>,
    pub qoin_vectors: Option<QoinVectorClient>,
    pub qoin_memory_scoring: QoinScoringConfig,
    pub memory_vector_provider: Option<Arc<dyn MemoryVectorProvider>>,
    pub google_verifier: Option<GoogleVerifier>,
    pub simulator_enabled: bool,
}

impl AppState {
    pub async fn with_mongo_entity_repository(
        mut self,
        repository: Option<Arc<MongoEntityRepository>>,
    ) -> Result<Self, StorageError> {
        self.mongo_entities = repository;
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
            for entity in repository
                .list_entities(EntityKind::SupervisorRun, None, None)
                .await?
            {
                if let StoredEntity::SupervisorRun(item) = entity {
                    self.supervisor_runs.write().await.insert(item.id, item);
                }
            }

            let workspace_ids: Vec<_> = self.workspaces.read().await.keys().copied().collect();
            let mut events = Vec::new();
            for workspace_id in workspace_ids {
                events.extend(repository.list_audit_events(workspace_id, None).await?);
            }
            self.audit.write().await.restore(events);
        }
        Ok(self)
    }

    pub fn with_explore_store(mut self, store: Arc<ExploreStore>) -> Self {
        self.explore = Some(store);
        self
    }

    pub async fn with_storage(storage: Arc<dyn Storage>) -> Result<Self, StorageError> {
        let chat_memory = Some(storage.chat_memory_store());
        let memory_epochs = Some(storage.memory_epoch_coordinator());
        let state = Self {
            storage: Some(storage.clone()),
            chat_memory,
            memory_epochs,
            google_verifier: None,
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

    pub fn with_memory_repository(mut self, repository: Option<Arc<MemoryRepository>>) -> Self {
        self.memory = repository;
        self
    }

    pub fn with_memory_outbox(mut self, outbox: Option<MemoryOutbox>) -> Self {
        self.memory_outbox = outbox;
        self
    }

    pub fn assignment_engine(&self) -> Arc<dyn ModelAssigner> {
        self.assignment_engine
            .clone()
            .unwrap_or_else(|| Arc::new(DeterministicModelAssigner))
    }

    pub async fn daily_model_spend(
        &self,
        user_id: Uuid,
        usage_date: &str,
    ) -> Result<u64, StorageError> {
        match &self.storage {
            Some(storage) => storage.daily_model_spend(user_id, usage_date).await,
            None => Ok(0),
        }
    }

    pub async fn reserve_model_spend(
        &self,
        user_id: Uuid,
        workspace_id: Uuid,
        usage_date: &str,
        amount_micros: u64,
        daily_limit_micros: u64,
    ) -> Result<bool, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .reserve_model_spend(
                        user_id,
                        workspace_id,
                        usage_date,
                        amount_micros,
                        daily_limit_micros,
                    )
                    .await
            }
            None => Ok(false),
        }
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

    pub fn with_qoin_vector_client(mut self, client: Option<QoinVectorClient>) -> Self {
        self.qoin_vectors = client;
        self
    }

    pub fn with_qoin_memory_scoring_config(mut self, config: QoinScoringConfig) -> Self {
        if let Some(coordinator) = self.memory_epochs.take() {
            self.memory_epochs =
                Some(coordinator.with_qoin_scoring_version(config.effective_version()));
        }
        self.qoin_memory_scoring = config;
        self
    }

    pub fn with_memory_vector_provider(
        mut self,
        provider: Option<Arc<dyn MemoryVectorProvider>>,
    ) -> Self {
        self.memory_vector_provider = provider;
        self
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
        match &self.storage {
            Some(storage) => {
                storage
                    .ensure_google_user(subject, email, display_name, avatar_url)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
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
        match &self.storage {
            Some(storage) => storage.is_workspace_member(user_id, workspace_id).await,
            None => Ok(false),
        }
    }

    pub async fn list_user_workspaces(
        &self,
        user_id: uuid::Uuid,
    ) -> Result<Vec<Workspace>, StorageError> {
        match &self.storage {
            Some(storage) => storage.list_user_workspaces(user_id).await,
            None => Ok(Vec::new()),
        }
    }

    pub async fn create_workspace_for_user(
        &self,
        user_id: uuid::Uuid,
        name: String,
        actor: String,
    ) -> Result<Workspace, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .create_workspace_for_user(user_id, name, actor)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn issue_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<IssuedAgentCredential, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .issue_agent_credential(workspace_id, agent_id, owner_user_id)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn rotate_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<Option<IssuedAgentCredential>, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .rotate_agent_credential(workspace_id, agent_id, credential_id, owner_user_id)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn revoke_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .revoke_agent_credential(workspace_id, agent_id, credential_id, owner_user_id)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn authenticate_agent_credential(
        &self,
        token: &str,
    ) -> Result<Option<AgentCredentialIdentity>, StorageError> {
        match &self.storage {
            Some(storage) => storage.authenticate_agent_credential(token).await,
            None => Ok(None),
        }
    }

    pub async fn add_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<WorkspaceMembership, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .add_workspace_member(workspace_id, actor_user_id, target_user_id)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn revoke_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .revoke_workspace_member(workspace_id, actor_user_id, target_user_id)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn create_project_for_user(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
        name: String,
    ) -> Result<Project, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .create_project_for_user(workspace_id, user_id, name)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn list_user_projects(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<Project>, StorageError> {
        match &self.storage {
            Some(storage) => storage.list_user_projects(workspace_id, user_id).await,
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn is_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .is_project_member(workspace_id, project_id, user_id)
                    .await
            }
            None => Ok(false),
        }
    }

    pub async fn set_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
        role: ProjectRole,
    ) -> Result<ProjectMembership, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .set_project_member(
                        workspace_id,
                        project_id,
                        actor_user_id,
                        target_user_id,
                        role,
                    )
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
    }

    pub async fn revoke_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        match &self.storage {
            Some(storage) => {
                storage
                    .revoke_project_member(workspace_id, project_id, actor_user_id, target_user_id)
                    .await
            }
            None => Err(StorageError::IdentityStorageUnavailable),
        }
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
        let legacy_ready = match &self.storage {
            Some(storage) => storage.ping().await.is_ok(),
            None => false,
        };
        mongo_ready && legacy_ready
    }
}
