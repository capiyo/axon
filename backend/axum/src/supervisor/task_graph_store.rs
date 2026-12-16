//! MongoDB persistence and bounded concurrent dispatch for supervisor task DAGs.
use crate::{
    mongo_backend::MongoBackend,
    task_graph::{
        NodeState, TaskGraph, TaskGraphError, TaskNode, TaskNodeExecutor, TaskPrivacy, TaskRole,
    },
};
use futures_util::StreamExt;
use mongodb::{
    bson::doc,
    options::{FindOneAndUpdateOptions, IndexOptions, ReplaceOptions, ReturnDocument},
    IndexModel,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc, time::Duration};
use thiserror::Error;
use uuid::Uuid;

const COLLECTION: &str = "supervisor_task_graphs";

#[derive(Debug, Error)]
pub enum TaskGraphStoreError {
    #[error("MongoDB task graph operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("task graph is invalid: {0}")]
    Graph(#[from] TaskGraphError),
    #[error("task graph document is invalid")]
    InvalidDocument,
    #[error("task graph executor failed: {0}")]
    Executor(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProvisionalMemoryEvidence {
    pub source_id: String,
    pub source_kind: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskGraphDocument {
    graph_id: String,
    run_id: String,
    version: i64,
    max_nodes: i64,
    #[serde(default)]
    repair_round: i64,
    nodes: Vec<TaskNode>,
    updated_at: String,
    #[serde(default)]
    fencing_token: i64,
    #[serde(default)]
    artifact_write_sequence: i64,
    #[serde(default)]
    lease_owner_id: Option<String>,
    #[serde(default)]
    provisional_memory: Vec<ProvisionalMemoryEvidence>,
    #[serde(default = "expired_lease_timestamp")]
    lease_expires_at: String,
}

fn expired_lease_timestamp() -> String {
    "1970-01-01T00:00:00+00:00".into()
}

impl TryFrom<TaskGraphDocument> for TaskGraph {
    type Error = TaskGraphStoreError;

    fn try_from(document: TaskGraphDocument) -> Result<Self, Self::Error> {
        let graph = Self {
            id: Uuid::parse_str(&document.graph_id)
                .map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            run_id: Uuid::parse_str(&document.run_id)
                .map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            version: u64::try_from(document.version)
                .map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            max_nodes: usize::try_from(document.max_nodes)
                .map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            repair_round: u8::try_from(document.repair_round)
                .map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            nodes: document
                .nodes
                .into_iter()
                .map(|node| (node.id, node))
                .collect(),
        };
        if graph.nodes.is_empty() || graph.nodes.len() > graph.max_nodes {
            return Err(TaskGraphStoreError::InvalidDocument);
        }
        graph.validate()?;
        Ok(graph)
    }
}

impl From<&TaskGraph> for TaskGraphDocument {
    fn from(graph: &TaskGraph) -> Self {
        Self {
            graph_id: graph.id.to_string(),
            run_id: graph.run_id.to_string(),
            version: graph.version.min(i64::MAX as u64) as i64,
            max_nodes: graph.max_nodes.min(i64::MAX as usize) as i64,
            repair_round: i64::from(graph.repair_round),
            nodes: graph.nodes.values().cloned().collect(),
            updated_at: chrono::Utc::now().to_rfc3339(),
            fencing_token: 0,
            artifact_write_sequence: 0,
            lease_owner_id: None,
            provisional_memory: Vec::new(),
            lease_expires_at: expired_lease_timestamp(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BlockedTaskNodeSummary {
    pub run_id: Uuid,
    pub node_id: Uuid,
    pub key: String,
    pub reason: String,
    pub role: TaskRole,
    pub privacy: TaskPrivacy,
}

#[derive(Clone)]
pub struct MongoTaskGraphStore {
    backend: MongoBackend,
}

impl MongoTaskGraphStore {
    pub async fn new(backend: MongoBackend) -> Result<Self, TaskGraphStoreError> {
        let collection = backend
            .database()
            .collection::<mongodb::bson::Document>(COLLECTION);
        collection
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "run_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        collection
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "updated_at": -1 })
                    .build(),
                None,
            )
            .await?;
        Ok(Self { backend })
    }

    pub async fn list_blocked_nodes(
        &self,
    ) -> Result<Vec<BlockedTaskNodeSummary>, TaskGraphStoreError> {
        let collection = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION);
        let mut cursor = collection
            .find(doc! { "nodes.state": "blocked_no_eligible_agent" }, None)
            .await?;
        let mut blocked = Vec::new();
        while let Some(raw) = cursor.next().await {
            let document = raw?;
            let run_id = Uuid::parse_str(&document.run_id)
                .map_err(|_| TaskGraphStoreError::InvalidDocument)?;
            for node in document
                .nodes
                .into_iter()
                .filter(|node| node.state == NodeState::BlockedNoEligibleAgent)
            {
                blocked.push(BlockedTaskNodeSummary {
                    run_id,
                    node_id: node.id,
                    key: node.key,
                    reason: node
                        .blocked_reason
                        .unwrap_or_else(|| "blocked_no_eligible_agent".into()),
                    role: node.role,
                    privacy: node.privacy,
                });
            }
        }
        Ok(blocked)
    }

    pub async fn save(&self, graph: &TaskGraph) -> Result<(), TaskGraphStoreError> {
        graph.validate()?;
        let collection = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION);
        let existing = collection
            .find_one(doc! { "run_id": graph.run_id.to_string() }, None)
            .await?;
        let mut document = TaskGraphDocument::from(graph);
        if let Some(existing) = existing {
            document.fencing_token = existing.fencing_token;
            document.artifact_write_sequence = existing.artifact_write_sequence;
            document.lease_owner_id = existing.lease_owner_id;
            document.provisional_memory = existing.provisional_memory;
            document.lease_expires_at = existing.lease_expires_at;
        }
        collection
            .replace_one(
                doc! { "run_id": graph.run_id.to_string() },
                document,
                ReplaceOptions::builder().upsert(true).build(),
            )
            .await?;
        Ok(())
    }

    pub async fn load(&self, run_id: Uuid) -> Result<Option<TaskGraph>, TaskGraphStoreError> {
        let collection = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION);
        collection
            .find_one(doc! { "run_id": run_id.to_string() }, None)
            .await?
            .map(TaskGraph::try_from)
            .transpose()
    }

    pub async fn load_incomplete(&self, limit: i64) -> Result<Vec<TaskGraph>, TaskGraphStoreError> {
        let collection = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION);
        let mut cursor = collection
            .find(
                doc! { "lease_expires_at": { "$lte": chrono::Utc::now().to_rfc3339() } },
                None,
            )
            .await?;
        let mut graphs = Vec::new();
        while let Some(document) = cursor.next().await {
            let graph = TaskGraph::try_from(document?)?;
            if !graph.is_complete() && graphs.len() < limit.clamp(1, 10_000) as usize {
                graphs.push(graph);
            }
        }
        Ok(graphs)
    }

    pub async fn recover_interrupted(&self) -> Result<usize, TaskGraphStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        let collection = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION);
        let mut cursor = collection
            .find(doc! { "lease_expires_at": { "$lte": &now } }, None)
            .await?;
        let mut total = 0;
        while let Some(raw) = cursor.next().await {
            let document = raw?;
            let mut graph = TaskGraph::try_from(document.clone())?;
            let recovered = graph.recover_interrupted_nodes();
            if recovered == 0 {
                continue;
            }
            let mut replacement = TaskGraphDocument::from(&graph);
            replacement.fencing_token = document.fencing_token;
            replacement.artifact_write_sequence = document.artifact_write_sequence;
            replacement.lease_owner_id = None;
            replacement.provisional_memory = document.provisional_memory.clone();
            replacement.lease_expires_at = now.clone();
            let result = collection
                .replace_one(
                    doc! {
                        "run_id": graph.run_id.to_string(),
                        "fencing_token": document.fencing_token,
                        "lease_expires_at": { "$lte": &now }
                    },
                    replacement,
                    ReplaceOptions::builder().upsert(false).build(),
                )
                .await?;
            total += recovered * result.modified_count as usize;
        }
        Ok(total)
    }

    /// Claim the run with a monotonically increasing fencing token. The claim is
    /// atomic with graph storage, so every subsequent graph checkpoint can reject
    /// stale workers using the same document and token.
    pub async fn claim_run_lease(
        &self,
        run_id: Uuid,
        owner_id: Uuid,
        lease_duration: Duration,
    ) -> Result<Option<u64>, TaskGraphStoreError> {
        let now = chrono::Utc::now();
        let expires = (now
            + chrono::Duration::from_std(lease_duration)
                .unwrap_or_else(|_| chrono::Duration::seconds(1)))
        .to_rfc3339();
        let collection = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION);
        let options = FindOneAndUpdateOptions::builder()
            .return_document(ReturnDocument::After)
            .build();
        let claimed = collection
            .find_one_and_update(
                doc! {
                    "run_id": run_id.to_string(),
                    "lease_expires_at": { "$lte": now.to_rfc3339() }
                },
                doc! {
                    "$inc": { "fencing_token": 1_i64 },
                    "$set": {
                        "lease_owner_id": owner_id.to_string(),
                        "lease_expires_at": expires
                    }
                },
                options,
            )
            .await?;
        Ok(claimed.and_then(|document| u64::try_from(document.fencing_token).ok()))
    }

    pub async fn renew_run_lease(
        &self,
        run_id: Uuid,
        owner_id: Uuid,
        fencing_token: u64,
        lease_duration: Duration,
    ) -> Result<bool, TaskGraphStoreError> {
        let now = chrono::Utc::now();
        let expires = (now
            + chrono::Duration::from_std(lease_duration)
                .unwrap_or_else(|_| chrono::Duration::seconds(1)))
        .to_rfc3339();
        let result = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION)
            .update_one(
                doc! {
                    "run_id": run_id.to_string(),
                    "lease_owner_id": owner_id.to_string(),
                    "fencing_token": fencing_token as i64,
                    "lease_expires_at": { "$gt": now.to_rfc3339() }
                },
                doc! { "$set": { "lease_expires_at": expires } },
                None,
            )
            .await?;
        Ok(result.modified_count == 1)
    }

    pub async fn release_run_lease(
        &self,
        run_id: Uuid,
        owner_id: Uuid,
        fencing_token: u64,
    ) -> Result<bool, TaskGraphStoreError> {
        let now = chrono::Utc::now().to_rfc3339();
        let result = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION)
            .update_one(
                doc! {
                    "run_id": run_id.to_string(),
                    "lease_owner_id": owner_id.to_string(),
                    "fencing_token": fencing_token as i64
                },
                doc! {
                    "$set": {
                        "lease_owner_id": mongodb::bson::Bson::Null,
                        "lease_expires_at": now
                    }
                },
                None,
            )
            .await?;
        Ok(result.modified_count == 1)
    }

    /// Persist run-local unverified evidence only while the caller still owns
    /// the current, unexpired run lease. The lease predicate and append are one
    /// MongoDB update, so a stale worker cannot publish new provisional memory.
    /// The graph document also acts as a recovery source if vector indexing is
    /// interrupted after this durable append.
    pub async fn append_provisional_memory_fenced(
        &self,
        run_id: Uuid,
        owner_id: Uuid,
        fencing_token: u64,
        source_id: Uuid,
        source_kind: &str,
        content: &str,
    ) -> Result<bool, TaskGraphStoreError> {
        if source_kind != "supervisor_provisional"
            || content.trim().is_empty()
            || content.len() > 128_000
        {
            return Err(TaskGraphStoreError::InvalidDocument);
        }
        let now = chrono::Utc::now().to_rfc3339();
        let evidence = ProvisionalMemoryEvidence {
            source_id: source_id.to_string(),
            source_kind: source_kind.to_owned(),
            content: content.to_owned(),
        };
        let result = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION)
            .update_one(
                doc! {
                    "run_id": run_id.to_string(),
                    "lease_owner_id": owner_id.to_string(),
                    "fencing_token": fencing_token as i64,
                    "lease_expires_at": { "$gt": now }
                },
                doc! { "$addToSet": { "provisional_memory": mongodb::bson::to_bson(&evidence)
                    .map_err(|_| TaskGraphStoreError::InvalidDocument)? } },
                None,
            )
            .await?;
        Ok(result.matched_count == 1)
    }

    /// Read the durable run-local evidence outbox so a replacement worker can
    /// finish vector indexing after a crash between the fenced append and index.
    pub async fn provisional_memory_for_run(
        &self,
        run_id: Uuid,
    ) -> Result<Vec<ProvisionalMemoryEvidence>, TaskGraphStoreError> {
        let document = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION)
            .find_one(doc! { "run_id": run_id.to_string() }, None)
            .await?
            .ok_or(TaskGraphStoreError::InvalidDocument)?;
        Ok(document.provisional_memory)
    }

    /// A worker checkpoint is accepted only while its owner and fencing token
    /// still match the unexpired lease. A takeover makes every old write fail.
    pub async fn save_fenced(
        &self,
        graph: &TaskGraph,
        owner_id: Uuid,
        fencing_token: u64,
    ) -> Result<bool, TaskGraphStoreError> {
        graph.validate()?;
        let now = chrono::Utc::now().to_rfc3339();
        let collection = self
            .backend
            .database()
            .collection::<TaskGraphDocument>(COLLECTION);
        let mut document = collection
            .find_one(
                doc! {
                    "run_id": graph.run_id.to_string(),
                    "lease_owner_id": owner_id.to_string(),
                    "fencing_token": fencing_token as i64,
                    "lease_expires_at": { "$gt": &now }
                },
                None,
            )
            .await?;
        let Some(mut document) = document.take() else {
            return Ok(false);
        };
        let lease_owner_id = document.lease_owner_id.take();
        let lease_expires_at = document.lease_expires_at.clone();
        let mut replacement = TaskGraphDocument::from(graph);
        replacement.fencing_token = fencing_token as i64;
        replacement.artifact_write_sequence = document.artifact_write_sequence;
        replacement.lease_owner_id = lease_owner_id;
        replacement.provisional_memory = document.provisional_memory.clone();
        replacement.lease_expires_at = lease_expires_at;
        // Compare the outbox snapshot as part of the replacement predicate.
        // Otherwise a concurrent fenced append between find_one and replace_one
        // could be silently erased by this graph checkpoint.
        let evidence_snapshot = mongodb::bson::to_bson(&document.provisional_memory)
            .map_err(|_| TaskGraphStoreError::InvalidDocument)?;
        let result = collection
            .replace_one(
                doc! {
                    "run_id": graph.run_id.to_string(),
                    "lease_owner_id": owner_id.to_string(),
                    "fencing_token": fencing_token as i64,
                    "lease_expires_at": { "$gt": now },
                    "$or": [
                        { "provisional_memory": evidence_snapshot },
                        { "provisional_memory": { "$exists": false } }
                    ]
                },
                replacement,
                ReplaceOptions::builder().upsert(false).build(),
            )
            .await?;
        Ok(result.modified_count == 1)
    }

    /// Dispatch dependency-ready batches concurrently, checkpointing before dispatch
    /// and after each completion so process restart can resume from durable state.
    pub async fn execute_ready(
        &self,
        run_id: Uuid,
        owner_id: Uuid,
        lease_duration: Duration,
        concurrency_limit: usize,
        executor: Arc<dyn TaskNodeExecutor>,
    ) -> Result<TaskGraph, TaskGraphStoreError> {
        let duration = lease_duration.max(Duration::from_secs(3));
        let fencing_token = self
            .claim_run_lease(run_id, owner_id, duration)
            .await?
            .ok_or_else(|| {
                TaskGraphStoreError::Executor("supervisor run is leased by another worker".into())
            })?;
        let heartbeat_store = self.clone();
        // JoinSet aborts its children when this future is cancelled, so a
        // dropped request cannot leave a detached lease-renewal task behind.
        let mut heartbeat_tasks = tokio::task::JoinSet::new();
        heartbeat_tasks.spawn(async move {
            loop {
                tokio::time::sleep((duration / 3).max(Duration::from_secs(1))).await;
                match heartbeat_store
                    .renew_run_lease(run_id, owner_id, fencing_token, duration)
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(error) => {
                        tracing::error!(%error, %run_id, "supervisor run lease heartbeat failed");
                        break;
                    }
                }
            }
        });
        let result = self
            .execute_ready_fenced(run_id, owner_id, fencing_token, concurrency_limit, executor)
            .await;
        heartbeat_tasks.abort_all();
        while heartbeat_tasks.join_next().await.is_some() {}
        if let Err(error) = self
            .release_run_lease(run_id, owner_id, fencing_token)
            .await
        {
            tracing::error!(%error, %run_id, "supervisor run lease release failed");
        }
        result
    }

    /// Execute under a lease already claimed by a caller that must first
    /// enrich or recover the persisted graph. The caller owns heartbeat and release.
    pub async fn execute_ready_with_lease(
        &self,
        run_id: Uuid,
        owner_id: Uuid,
        fencing_token: u64,
        concurrency_limit: usize,
        executor: Arc<dyn TaskNodeExecutor>,
    ) -> Result<TaskGraph, TaskGraphStoreError> {
        self.execute_ready_fenced(run_id, owner_id, fencing_token, concurrency_limit, executor).await
    }

    async fn execute_ready_fenced(
        &self,
        run_id: Uuid,
        owner_id: Uuid,
        fencing_token: u64,
        concurrency_limit: usize,
        executor: Arc<dyn TaskNodeExecutor>,
    ) -> Result<TaskGraph, TaskGraphStoreError> {
        let mut graph = self
            .load(run_id)
            .await?
            .ok_or(TaskGraphStoreError::InvalidDocument)?;
        let blocked_ids = graph.blocked_node_ids();
        let mut unblocked = false;
        let mut preselected_agents = HashMap::new();
        for node_id in blocked_ids {
            let node = graph
                .nodes
                .get(&node_id)
                .ok_or(TaskGraphStoreError::InvalidDocument)?;
            if let Ok(agent_id) = executor.select_agent(node).await {
                graph.unblock_agent_eligible_node(node_id)?;
                preselected_agents.insert(node_id, agent_id);
                unblocked = true;
            }
        }
        if unblocked && !self.save_fenced(&graph, owner_id, fencing_token).await? {
            return Err(TaskGraphStoreError::Executor(
                "run lease lost while unblocking an eligible node".into(),
            ));
        }
        let limit = concurrency_limit.clamp(1, 64);
        loop {
            let batch = graph.ready_nodes_with_limit(limit);
            if batch.is_empty() {
                break;
            }
            let mut dispatch = Vec::with_capacity(batch.len());
            for node_id in batch {
                let candidate = graph
                    .nodes
                    .get(&node_id)
                    .ok_or(TaskGraphStoreError::InvalidDocument)?;
                let agent_id = if let Some(preselected) = preselected_agents.remove(&node_id) {
                    preselected
                } else {
                    match executor.select_agent(candidate).await {
                        Ok(agent_id) => agent_id,
                        Err(reason) if reason.starts_with("blocked_no_eligible_agent") => {
                            graph.mark_blocked_no_eligible_agent(node_id, reason)?;
                            if !self.save_fenced(&graph, owner_id, fencing_token).await? {
                                return Err(TaskGraphStoreError::Executor(
                                    "run lease lost while recording blocked node".into(),
                                ));
                            }
                            continue;
                        }
                        Err(reason) => return Err(TaskGraphStoreError::Executor(reason)),
                    }
                };
                graph.mark_running(node_id)?;
                let node = graph
                    .nodes
                    .get_mut(&node_id)
                    .ok_or(TaskGraphStoreError::InvalidDocument)?;
                node.assigned_agent_id = Some(agent_id);
                dispatch.push(node.clone());
            }
            if !self.save_fenced(&graph, owner_id, fencing_token).await? {
                return Err(TaskGraphStoreError::Executor(
                    "run lease lost before dispatch".into(),
                ));
            }
            let mut pending = futures_util::stream::FuturesUnordered::new();
            for node in dispatch {
                let executor = executor.clone();
                pending.push(async move {
                    let id = node.id;
                    (id, executor.execute(run_id, fencing_token, node).await)
                });
            }
            while let Some((node_id, result)) = pending.next().await {
                match result {
                    Ok(artifact_id) => graph.mark_succeeded(node_id, vec![artifact_id])?,
                    Err(error) if error.starts_with("blocked_no_eligible_agent") => {
                        graph.mark_blocked_no_eligible_agent(node_id, error)?;
                    }
                    Err(error) => graph.mark_failed(node_id, error)?,
                }
                if !self.save_fenced(&graph, owner_id, fencing_token).await? {
                    return Err(TaskGraphStoreError::Executor(
                        "stale supervisor worker checkpoint rejected".into(),
                    ));
                }
            }
        }
        Ok(graph)
    }
}

#[cfg(test)]
mod specialist_store_roundtrip_tests {
    use super::*;
    use crate::task_graph::{Deliverable, PlannerTaskNode, SpecialistRole};

    #[test]
    fn provisional_memory_outbox_round_trips_with_task_graph_document() {
        let planned = PlannerTaskNode::new("worker", "Produce a bounded deliverable");
        let graph = TaskGraph::from_planner(Uuid::new_v4(), vec![planned]).unwrap();
        let mut stored = TaskGraphDocument::from(&graph);
        let evidence = ProvisionalMemoryEvidence {
            source_id: Uuid::new_v4().to_string(),
            source_kind: "supervisor_provisional".into(),
            content: "Unverified specialist evidence".into(),
        };
        stored.provisional_memory.push(evidence.clone());

        let bson = mongodb::bson::to_document(&stored).unwrap();
        let restored: TaskGraphDocument = mongodb::bson::from_document(bson).unwrap();

        assert_eq!(restored.provisional_memory, vec![evidence]);
    }

    #[test]
    fn specialist_role_and_deliverable_round_trip_through_store_document() {
        let mut planned = PlannerTaskNode::new("schema", "Design the application schema");
        planned.specialist_role = SpecialistRole::DatabaseSchema;
        planned.deliverable = Some(Deliverable {
            key: "schema-v1".into(),
            summary: "Versioned database schema".into(),
            acceptance_criteria: vec!["Relationships and indexes are specified".into()],
            owner_role: SpecialistRole::DatabaseSchema,
        });
        let graph = TaskGraph::from_planner(Uuid::new_v4(), vec![planned]).unwrap();

        // Exercise the same typed document conversion used by MongoTaskGraphStore.
        let stored = TaskGraphDocument::from(&graph);
        let restored = TaskGraph::try_from(stored).unwrap();
        let node = restored.nodes.values().next().unwrap();

        assert_eq!(node.specialist_role, SpecialistRole::DatabaseSchema);
        assert_eq!(node.deliverable.as_ref().unwrap().key, "schema-v1");
        assert_eq!(
            node.deliverable.as_ref().unwrap().owner_role,
            SpecialistRole::DatabaseSchema
        );
    }
}
