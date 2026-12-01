//! MongoDB persistence and bounded concurrent dispatch for supervisor task DAGs.
use crate::{mongo_backend::MongoBackend, task_graph::{TaskGraph, TaskGraphError, TaskNode, TaskNodeExecutor}};
use futures_util::StreamExt;
use mongodb::{bson::doc, options::{IndexOptions, ReplaceOptions}, IndexModel};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskGraphDocument {
    graph_id: String,
    run_id: String,
    version: i64,
    max_nodes: i64,
    nodes: Vec<TaskNode>,
    updated_at: String,
}

impl TryFrom<TaskGraphDocument> for TaskGraph {
    type Error = TaskGraphStoreError;
    fn try_from(document: TaskGraphDocument) -> Result<Self, Self::Error> {
        let graph = Self {
            id: Uuid::parse_str(&document.graph_id).map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            run_id: Uuid::parse_str(&document.run_id).map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            version: u64::try_from(document.version).map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            max_nodes: usize::try_from(document.max_nodes).map_err(|_| TaskGraphStoreError::InvalidDocument)?,
            nodes: document.nodes.into_iter().map(|node| (node.id, node)).collect(),
        };
        if graph.nodes.is_empty() || graph.nodes.len() > graph.max_nodes { return Err(TaskGraphStoreError::InvalidDocument); }
        graph.validate()?;
        Ok(graph)
    }
}

impl From<&TaskGraph> for TaskGraphDocument {
    fn from(graph: &TaskGraph) -> Self {
        Self {
            graph_id: graph.id.to_string(), run_id: graph.run_id.to_string(),
            version: graph.version.min(i64::MAX as u64) as i64,
            max_nodes: graph.max_nodes.min(i64::MAX as usize) as i64,
            nodes: graph.nodes.values().cloned().collect(), updated_at: chrono::Utc::now().to_rfc3339(),
        }
    }
}

#[derive(Clone)]
pub struct MongoTaskGraphStore { backend: MongoBackend }

impl MongoTaskGraphStore {
    pub async fn new(backend: MongoBackend) -> Result<Self, TaskGraphStoreError> {
        let collection = backend.database().collection::<mongodb::bson::Document>(COLLECTION);
        collection.create_index(IndexModel::builder().keys(doc! { "run_id": 1 }).options(IndexOptions::builder().unique(true).build()).build(), None).await?;
        collection.create_index(IndexModel::builder().keys(doc! { "updated_at": -1 }).build(), None).await?;
        Ok(Self { backend })
    }

    pub async fn save(&self, graph: &TaskGraph) -> Result<(), TaskGraphStoreError> {
        graph.validate()?;
        let collection = self.backend.database().collection::<TaskGraphDocument>(COLLECTION);
        collection.replace_one(doc! { "run_id": graph.run_id.to_string() }, TaskGraphDocument::from(graph), ReplaceOptions::builder().upsert(true).build()).await?;
        Ok(())
    }

    pub async fn load(&self, run_id: Uuid) -> Result<Option<TaskGraph>, TaskGraphStoreError> {
        let collection = self.backend.database().collection::<TaskGraphDocument>(COLLECTION);
        collection.find_one(doc! { "run_id": run_id.to_string() }, None).await?.map(TaskGraph::try_from).transpose()
    }

    pub async fn load_incomplete(&self, limit: i64) -> Result<Vec<TaskGraph>, TaskGraphStoreError> {
        let collection = self.backend.database().collection::<TaskGraphDocument>(COLLECTION);
        let mut cursor = collection.find(doc! {}, None).await?;
        let mut graphs = Vec::new();
        while let Some(document) = cursor.next().await {
            let graph = TaskGraph::try_from(document?)?;
            if !graph.is_complete() && graphs.len() < limit.clamp(1, 10_000) as usize { graphs.push(graph); }
        }
        Ok(graphs)
    }

    pub async fn recover_interrupted(&self) -> Result<usize, TaskGraphStoreError> {
        let mut total = 0;
        for mut graph in self.load_incomplete(10_000).await? {
            let recovered = graph.recover_interrupted_nodes();
            if recovered > 0 { total += recovered; self.save(&graph).await?; }
        }
        Ok(total)
    }

    /// Dispatch dependency-ready batches concurrently, checkpointing before dispatch
    /// and after each completion so process restart can resume from durable state.
    pub async fn execute_ready(&self, run_id: Uuid, concurrency_limit: usize, executor: Arc<dyn TaskNodeExecutor>) -> Result<TaskGraph, TaskGraphStoreError> {
        let mut graph = self.load(run_id).await?.ok_or(TaskGraphStoreError::InvalidDocument)?;
        let limit = concurrency_limit.clamp(1, 64);
        loop {
            let batch = graph.ready_nodes_with_limit(limit);
            if batch.is_empty() { break; }
            let mut dispatch = Vec::with_capacity(batch.len());
            for node_id in batch {
                let agent_id = executor.select_agent(graph.nodes.get(&node_id).ok_or(TaskGraphStoreError::InvalidDocument)?).await.map_err(TaskGraphStoreError::Executor)?;
                graph.mark_running(node_id)?;
                let node = graph.nodes.get_mut(&node_id).ok_or(TaskGraphStoreError::InvalidDocument)?;
                node.assigned_agent_id = Some(agent_id);
                dispatch.push(node.clone());
            }
            self.save(&graph).await?;
            let mut pending = futures_util::stream::FuturesUnordered::new();
            for node in dispatch {
                let executor = executor.clone();
                pending.push(async move { let id = node.id; (id, executor.execute(run_id, node).await) });
            }
            while let Some((node_id, result)) = pending.next().await {
                match result { Ok(artifact_id) => graph.mark_succeeded(node_id, vec![artifact_id])?, Err(error) => graph.mark_failed(node_id, error)? }
                self.save(&graph).await?;
            }
        }
        Ok(graph)
    }
}
