//! Bounded dependency-graph primitives for supervisor delegation.
//!
//! This module deliberately contains no scheduler or side-effecting executor.
//! The persisted supervisor workflow can use these types to validate a plan
//! before scheduling nodes through authorized providers/tools.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use thiserror::Error;
use uuid::Uuid;

#[async_trait]
pub trait TaskNodeExecutor: Send + Sync {
    async fn select_agent(&self, node: &TaskNode) -> Result<Uuid, String>;
    /// Must persist the returned artifact before returning its identifier.
    async fn execute(
        &self,
        run_id: Uuid,
        fencing_token: u64,
        node: TaskNode,
    ) -> Result<Uuid, String>;
}

pub const DEFAULT_MAX_NODES: usize = 64;
pub const DEFAULT_MAX_ATTEMPTS: u8 = 3;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    BlockedNoEligibleAgent,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskRole {
    Planner,
    Coder,
    Reviewer,
    Tester,
    Researcher,
    General,
}
impl Default for TaskRole {
    fn default() -> Self {
        Self::General
    }
}

/// Product-specialist ownership is explicit planner data. It is deliberately
/// separate from the legacy execution role used by configured Agent routing.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SpecialistRole {
    Frontend,
    Backend,
    Design,
    DatabaseSchema,
    Security,
    Generic,
}

impl Default for SpecialistRole {
    fn default() -> Self {
        Self::Generic
    }
}

/// Meaning of a planner-declared dependency edge.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    /// Wait for the prerequisite, but do not inject its output.
    After,
    /// Wait for and consume the prerequisite deliverable.
    Consumes,
    /// This node is a reviewer and must inspect the prerequisite deliverable.
    ReviewBy,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DependencyEdge {
    pub node_id: Uuid,
    pub kind: DependencyKind,
}

impl SpecialistRole {
    /// Canonical model-registry abilities required for each specialist role.
    /// These are policy fields, never inferred from a node's objective text.
    pub fn required_capabilities(self) -> BTreeSet<String> {
        let required: &[&str] = match self {
            Self::Frontend => &["frontend"],
            Self::Backend => &["backend"],
            Self::Design => &["design"],
            Self::DatabaseSchema => &["database_schema"],
            Self::Security => &["security"],
            Self::Generic => &[],
        };
        required.iter().map(|value| (*value).to_owned()).collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Deliverable {
    pub key: String,
    pub summary: String,
    pub acceptance_criteria: Vec<String>,
    pub owner_role: SpecialistRole,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskPrivacy {
    Private,
    Public,
}
impl Default for TaskPrivacy {
    fn default() -> Self {
        Self::Private
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskNode {
    pub id: Uuid,
    pub key: String,
    pub objective: String,
    /// Planner-assigned execution role; never inferred from objective text.
    #[serde(default)]
    pub role: TaskRole,
    /// Structured specialist assignment, independent of objective wording.
    #[serde(default)]
    pub specialist_role: SpecialistRole,
    /// Deliverable owned by this specialist. Optional only for legacy graphs.
    #[serde(default)]
    pub deliverable: Option<Deliverable>,
    /// Explicit planner capabilities required for this node.
    #[serde(default)]
    pub required_skills: Vec<String>,
    #[serde(default)]
    pub min_context_tokens: Option<u32>,
    /// Old persisted nodes deserialize as Private by default.
    #[serde(default)]
    pub privacy: TaskPrivacy,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    pub dependencies: BTreeSet<Uuid>,
    /// Preserve planner edge semantics in the durable graph, not just the
    /// scheduler's flattened prerequisite set.
    #[serde(default)]
    pub dependency_edges: Vec<DependencyEdge>,
    pub state: NodeState,
    pub attempts: u8,
    pub max_attempts: u8,
    pub assigned_agent_id: Option<Uuid>,
    #[serde(default)]
    pub assigned_model_id: Option<Uuid>,
    #[serde(default)]
    pub implemented_contract_items: Vec<String>,
    #[serde(default)]
    pub completed_summary: Option<String>,
    pub output_artifact_ids: Vec<Uuid>,
    pub last_error: Option<String>,
}

impl TaskNode {
    pub fn new(key: impl Into<String>, objective: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            key: key.into(),
            objective: objective.into(),
            role: TaskRole::General,
            specialist_role: SpecialistRole::Generic,
            deliverable: None,
            required_skills: Vec::new(),
            min_context_tokens: None,
            privacy: TaskPrivacy::Private,
            blocked_reason: None,
            dependencies: BTreeSet::new(),
            dependency_edges: Vec::new(),
            state: NodeState::Pending,
            attempts: 0,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            assigned_agent_id: None,
            assigned_model_id: None,
            implemented_contract_items: Vec::new(),
            completed_summary: None,
            output_artifact_ids: Vec::new(),
            last_error: None,
        }
    }
}

/// Structured output contract for the task planner. Policy fields are explicit;
/// omitted values retain the safe defaults and are never inferred from objective text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlannerTaskNode {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    pub key: String,
    pub objective: String,
    #[serde(default)]
    pub role: TaskRole,
    #[serde(default)]
    pub specialist_role: SpecialistRole,
    #[serde(default)]
    pub deliverable: Option<Deliverable>,
    #[serde(default)]
    pub required_skills: Vec<String>,
    #[serde(default)]
    pub min_context_tokens: Option<u32>,
    #[serde(default)]
    pub privacy: TaskPrivacy,
    /// Optional planner recommendation (registry model name). The router
    /// honors it only when the model passes every eligibility check.
    #[serde(default)]
    pub recommended_model: Option<String>,
    #[serde(default)]
    pub dependencies: BTreeSet<Uuid>,
    /// Dependencies that only order execution. Every other dependency is
    /// consumed: the upstream deliverable is injected into this node's prompt.
    #[serde(default)]
    pub ordering_only: BTreeSet<Uuid>,
    /// Typed edges are authoritative when supplied. Legacy dependency sets
    /// remain supported for already persisted plans and older clients.
    #[serde(default)]
    pub dependency_edges: Vec<DependencyEdge>,
}

impl PlannerTaskNode {
    pub fn new(key: impl Into<String>, objective: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            key: key.into(),
            objective: objective.into(),
            role: TaskRole::General,
            specialist_role: SpecialistRole::Generic,
            deliverable: None,
            required_skills: Vec::new(),
            min_context_tokens: None,
            privacy: TaskPrivacy::Private,
            recommended_model: None,
            dependencies: BTreeSet::new(),
            ordering_only: BTreeSet::new(),
            dependency_edges: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskGraph {
    pub id: Uuid,
    pub run_id: Uuid,
    pub version: u64,
    pub max_nodes: usize,
    #[serde(default)]
    pub repair_round: u8,
    pub nodes: BTreeMap<Uuid, TaskNode>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum TaskGraphError {
    #[error("task graph exceeds its configured node limit")]
    TooManyNodes,
    #[error("task node key and objective must be non-empty and bounded")]
    InvalidNode,
    #[error("task node identifiers and keys must be unique")]
    DuplicateNode,
    #[error("task node references a missing or self dependency")]
    InvalidDependency,
    #[error("task graph contains a dependency cycle")]
    Cycle,
    #[error("task node is not ready to run")]
    NotReady,
    #[error("task node is not currently running")]
    NotRunning,
    #[error("task node has exhausted its retry budget")]
    RetryExhausted,
    #[error("successful task nodes must reference at least one persisted artifact")]
    MissingOutput,
}

impl TaskGraph {
    pub fn from_planner(
        run_id: Uuid,
        planned_nodes: Vec<PlannerTaskNode>,
    ) -> Result<Self, TaskGraphError> {
        let mut nodes = Vec::with_capacity(planned_nodes.len());
        for planned in planned_nodes {
            let mut dependencies = planned.dependencies.clone();
            let mut edge_ids = BTreeSet::new();
            for edge in &planned.dependency_edges {
                if !edge_ids.insert(edge.node_id)
                    || (edge.kind == DependencyKind::ReviewBy && planned.role != TaskRole::Reviewer)
                {
                    return Err(TaskGraphError::InvalidDependency);
                }
                dependencies.insert(edge.node_id);
            }
            nodes.push(TaskNode {
                id: planned.id,
                key: planned.key,
                objective: planned.objective,
                role: planned.role,
                specialist_role: planned.specialist_role,
                deliverable: planned.deliverable,
                required_skills: planned.required_skills,
                min_context_tokens: planned.min_context_tokens,
                privacy: planned.privacy,
                blocked_reason: None,
                dependencies,
                dependency_edges: planned.dependency_edges,
                state: NodeState::Pending,
                attempts: 0,
                max_attempts: DEFAULT_MAX_ATTEMPTS,
                assigned_agent_id: None,
                assigned_model_id: None,
                implemented_contract_items: Vec::new(),
                completed_summary: None,
                output_artifact_ids: Vec::new(),
                last_error: None,
            });
        }
        Self::new(run_id, nodes)
    }

    pub fn new(run_id: Uuid, nodes: Vec<TaskNode>) -> Result<Self, TaskGraphError> {
        let mut graph = Self {
            id: Uuid::new_v4(),
            run_id,
            version: 1,
            max_nodes: DEFAULT_MAX_NODES,
            repair_round: 0,
            nodes: BTreeMap::new(),
        };
        for node in nodes {
            if node.key.trim().is_empty()
                || node.key.len() > 100
                || node.objective.trim().is_empty()
                || node.objective.len() > 20_000
                || node.max_attempts == 0
                || node.max_attempts > DEFAULT_MAX_ATTEMPTS
                || node
                    .required_skills
                    .iter()
                    .any(|skill| skill.trim().is_empty() || skill.len() > 100)
                || node
                    .implemented_contract_items
                    .iter()
                    .any(|item| item.trim().is_empty() || item.len() > 200)
                || node
                    .completed_summary
                    .as_ref()
                    .is_some_and(|summary| summary.trim().is_empty() || summary.len() > 2_000)
                || node.deliverable.as_ref().is_some_and(|deliverable| {
                    deliverable.key.trim().is_empty()
                        || deliverable.key.len() > 100
                        || deliverable.summary.trim().is_empty()
                        || deliverable.summary.len() > 2_000
                        || deliverable.acceptance_criteria.is_empty()
                        || deliverable
                            .acceptance_criteria
                            .iter()
                            .any(|criterion| criterion.trim().is_empty() || criterion.len() > 2_000)
                        || deliverable.owner_role != node.specialist_role
                })
            {
                return Err(TaskGraphError::InvalidNode);
            }
            if graph.nodes.contains_key(&node.id)
                || graph
                    .nodes
                    .values()
                    .any(|existing| existing.key == node.key)
            {
                return Err(TaskGraphError::DuplicateNode);
            }
            graph.nodes.insert(node.id, node);
        }
        graph.validate()?;
        Ok(graph)
    }

    pub fn validate(&self) -> Result<(), TaskGraphError> {
        if self.nodes.is_empty() || self.nodes.len() > self.max_nodes {
            return Err(TaskGraphError::TooManyNodes);
        }
        for node in self.nodes.values() {
            if node.key.trim().is_empty()
                || node.objective.trim().is_empty()
                || node.dependencies.contains(&node.id)
                || node
                    .dependencies
                    .iter()
                    .any(|id| !self.nodes.contains_key(id))
                || {
                    let mut edge_ids = BTreeSet::new();
                    node.dependency_edges.iter().any(|edge| {
                        !edge_ids.insert(edge.node_id)
                            || !node.dependencies.contains(&edge.node_id)
                            || !self.nodes.contains_key(&edge.node_id)
                            || edge.node_id == node.id
                            || (edge.kind == DependencyKind::ReviewBy
                                && node.role != TaskRole::Reviewer)
                    })
                }
            {
                return Err(TaskGraphError::InvalidDependency);
            }
        }
        let mut indegree: BTreeMap<Uuid, usize> = self
            .nodes
            .iter()
            .map(|(id, node)| (*id, node.dependencies.len()))
            .collect();
        let mut dependents: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
        for node in self.nodes.values() {
            for dependency in &node.dependencies {
                dependents.entry(*dependency).or_default().push(node.id);
            }
        }
        let mut ready: VecDeque<Uuid> = indegree
            .iter()
            .filter_map(|(id, count)| (*count == 0).then_some(*id))
            .collect();
        let mut visited = 0usize;
        while let Some(id) = ready.pop_front() {
            visited += 1;
            if let Some(children) = dependents.get(&id) {
                for child in children {
                    if let Some(count) = indegree.get_mut(child) {
                        *count -= 1;
                        if *count == 0 {
                            ready.push_back(*child);
                        }
                    }
                }
            }
        }
        if visited != self.nodes.len() {
            return Err(TaskGraphError::Cycle);
        }
        Ok(())
    }

    /// Return nodes whose dependencies have all succeeded. The caller still
    /// needs to atomically claim a node before executing it on a worker.
    pub fn ready_nodes(&self) -> Vec<Uuid> {
        self.nodes
            .values()
            .filter(|node| {
                node.state == NodeState::Pending
                    && node.attempts < node.max_attempts
                    && node.dependencies.iter().all(|dependency| {
                        self.nodes
                            .get(dependency)
                            .is_some_and(|parent| parent.state == NodeState::Succeeded)
                    })
            })
            .map(|node| node.id)
            .collect()
    }

    pub fn blocked_node_ids(&self) -> Vec<Uuid> {
        self.nodes
            .values()
            .filter(|node| {
                node.state == NodeState::BlockedNoEligibleAgent
                    && node.dependencies.iter().all(|dependency| {
                        self.nodes
                            .get(dependency)
                            .is_some_and(|parent| parent.state == NodeState::Succeeded)
                    })
            })
            .map(|node| node.id)
            .collect()
    }

    /// Return at most `concurrency_limit` ready nodes in deterministic order.
    /// This bounds a scheduler's dispatch batch; durable node claims and
    /// distributed run leases must still be performed by the persistence layer.
    pub fn ready_nodes_with_limit(&self, concurrency_limit: usize) -> Vec<Uuid> {
        if concurrency_limit == 0 {
            return Vec::new();
        }
        self.ready_nodes()
            .into_iter()
            .take(concurrency_limit)
            .collect()
    }

    pub fn mark_running(&mut self, node_id: Uuid) -> Result<(), TaskGraphError> {
        if !self.ready_nodes().contains(&node_id) {
            return Err(TaskGraphError::NotReady);
        }
        let node = self
            .nodes
            .get_mut(&node_id)
            .ok_or(TaskGraphError::NotReady)?;
        node.attempts = node.attempts.saturating_add(1);
        node.state = NodeState::Running;
        node.last_error = None;
        node.blocked_reason = None;
        self.version = self.version.saturating_add(1);
        Ok(())
    }

    pub fn mark_blocked_no_eligible_agent(
        &mut self,
        node_id: Uuid,
        reason: impl Into<String>,
    ) -> Result<(), TaskGraphError> {
        let node = self
            .nodes
            .get_mut(&node_id)
            .ok_or(TaskGraphError::NotReady)?;
        match node.state {
            NodeState::Pending => {}
            NodeState::Running => {
                // Provider throttling/cooldown is an admission delay, not a task retry.
                node.attempts = node.attempts.saturating_sub(1);
            }
            _ => return Err(TaskGraphError::NotReady),
        }
        node.state = NodeState::BlockedNoEligibleAgent;
        node.assigned_agent_id = None;
        node.blocked_reason = Some(reason.into().chars().take(500).collect());
        self.version = self.version.saturating_add(1);
        Ok(())
    }

    /// Requeue a blocked node after a provider reload or policy change.
    pub fn unblock_agent_eligible_node(&mut self, node_id: Uuid) -> Result<(), TaskGraphError> {
        let node = self
            .nodes
            .get_mut(&node_id)
            .ok_or(TaskGraphError::NotReady)?;
        if node.state != NodeState::BlockedNoEligibleAgent {
            return Err(TaskGraphError::NotReady);
        }
        node.state = NodeState::Pending;
        node.blocked_reason = None;
        self.version = self.version.saturating_add(1);
        Ok(())
    }

    pub fn mark_succeeded(
        &mut self,
        node_id: Uuid,
        artifact_ids: Vec<Uuid>,
    ) -> Result<(), TaskGraphError> {
        if artifact_ids.is_empty() {
            return Err(TaskGraphError::MissingOutput);
        }
        let node = self
            .nodes
            .get_mut(&node_id)
            .ok_or(TaskGraphError::NotRunning)?;
        if node.state != NodeState::Running {
            return Err(TaskGraphError::NotRunning);
        }
        node.output_artifact_ids = artifact_ids;
        node.state = NodeState::Succeeded;
        self.version = self.version.saturating_add(1);
        Ok(())
    }

    pub fn mark_failed(
        &mut self,
        node_id: Uuid,
        error: impl Into<String>,
    ) -> Result<(), TaskGraphError> {
        let node = self
            .nodes
            .get_mut(&node_id)
            .ok_or(TaskGraphError::NotRunning)?;
        if node.state != NodeState::Running {
            return Err(TaskGraphError::NotRunning);
        }
        node.last_error = Some(error.into().chars().take(2_000).collect());
        node.assigned_agent_id = None;
        node.assigned_model_id = None;
        node.state = if node.attempts < node.max_attempts {
            NodeState::Pending
        } else {
            NodeState::Failed
        };
        self.version = self.version.saturating_add(1);
        Ok(())
    }

    /// Requeue interrupted nodes without resetting their bounded attempt counters.
    pub fn recover_interrupted_nodes(&mut self) -> usize {
        let mut recovered = 0;
        for node in self.nodes.values_mut() {
            if node.state == NodeState::Running {
                node.state = if node.attempts >= node.max_attempts {
                    NodeState::Failed
                } else {
                    NodeState::Pending
                };
                node.last_error = Some("worker interrupted by process restart".into());
                node.assigned_agent_id = None;
                recovered += 1;
            }
        }
        if recovered > 0 {
            self.version = self.version.saturating_add(1);
        }
        recovered
    }

    /// Start a fresh bounded provider-attempt cycle after the run-level
    /// autonomous retry/backoff has elapsed. The supervisor driver itself has
    /// bounded attempts and cooldown revivals, so this cannot create an
    /// unbounded inner retry loop.
    pub fn retry_failed_nodes(&mut self) -> usize {
        let mut retried = 0;
        for node in self.nodes.values_mut() {
            if node.state == NodeState::Failed {
                node.state = NodeState::Pending;
                node.attempts = 0;
                node.assigned_agent_id = None;
                node.assigned_model_id = None;
                node.last_error = Some("requeued after run-level autonomous backoff".into());
                retried += 1;
            }
        }
        if retried > 0 {
            self.version = self.version.saturating_add(1);
        }
        retried
    }

    /// Reopen only the failed specialist nodes once per repair round. The
    /// round marker makes this safe to repeat after a process restart.
    pub fn begin_repair(
        &mut self,
        repair_round: u8,
        target_node_ids: &BTreeSet<Uuid>,
    ) -> Result<bool, TaskGraphError> {
        if repair_round == 0
            || target_node_ids.is_empty()
            || target_node_ids
                .iter()
                .any(|id| !self.nodes.contains_key(id))
        {
            return Err(TaskGraphError::InvalidNode);
        }
        if repair_round <= self.repair_round {
            return Ok(false);
        }
        for node_id in target_node_ids {
            let node = self
                .nodes
                .get_mut(node_id)
                .ok_or(TaskGraphError::InvalidNode)?;
            node.state = NodeState::Pending;
            node.attempts = 0;
            node.assigned_agent_id = None;
            node.assigned_model_id = None;
            node.blocked_reason = None;
            node.implemented_contract_items.clear();
            node.completed_summary = None;
            node.output_artifact_ids.clear();
            node.last_error = None;
        }
        self.repair_round = repair_round;
        self.version = self.version.saturating_add(1);
        Ok(true)
    }

    pub fn is_complete(&self) -> bool {
        self.nodes
            .values()
            .all(|node| matches!(node.state, NodeState::Succeeded | NodeState::Cancelled))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_schedules_only_nodes_with_successful_dependencies() {
        let first = TaskNode::new("research", "Collect source evidence");
        let first_id = first.id;
        let mut second = TaskNode::new("implement", "Implement the change");
        second.dependencies.insert(first_id);
        let second_id = second.id;
        let mut graph = TaskGraph::new(Uuid::new_v4(), vec![first, second]).unwrap();

        assert_eq!(graph.ready_nodes(), vec![first_id]);
        graph.mark_running(first_id).unwrap();
        graph
            .mark_succeeded(first_id, vec![Uuid::new_v4()])
            .unwrap();
        assert_eq!(graph.ready_nodes(), vec![second_id]);
    }

    #[test]
    fn exhausted_nodes_reenter_only_after_run_level_backoff() {
        let mut node = TaskNode::new("bounded", "Retry after autonomous backoff");
        node.max_attempts = 1;
        let id = node.id;
        let mut graph = TaskGraph::new(Uuid::new_v4(), vec![node]).unwrap();
        graph.mark_running(id).unwrap();
        graph.mark_failed(id, "provider unavailable").unwrap();
        assert_eq!(graph.nodes[&id].state, NodeState::Failed);
        assert_eq!(graph.retry_failed_nodes(), 1);
        assert_eq!(graph.nodes[&id].state, NodeState::Pending);
        assert_eq!(graph.nodes[&id].attempts, 0);
    }

    #[test]
    fn graph_rejects_cycles() {
        let mut first = TaskNode::new("first", "First step");
        let mut second = TaskNode::new("second", "Second step");
        first.dependencies.insert(second.id);
        second.dependencies.insert(first.id);
        assert_eq!(
            TaskGraph::new(Uuid::new_v4(), vec![first, second]).unwrap_err(),
            TaskGraphError::Cycle
        );
    }

    #[test]
    fn failed_nodes_retry_only_within_their_budget() {
        let mut node = TaskNode::new("bounded", "Retry a bounded operation");
        node.max_attempts = 2;
        let id = node.id;
        let mut graph = TaskGraph::new(Uuid::new_v4(), vec![node]).unwrap();

        graph.mark_running(id).unwrap();
        graph.mark_failed(id, "first failure").unwrap();
        assert_eq!(graph.ready_nodes(), vec![id]);
        graph.mark_running(id).unwrap();
        graph.mark_failed(id, "second failure").unwrap();
        assert!(graph.ready_nodes().is_empty());
        assert_eq!(graph.nodes[&id].state, NodeState::Failed);
    }

    #[test]
    fn independent_nodes_are_ready_in_parallel() {
        let first = TaskNode::new("one", "Independent work one");
        let second = TaskNode::new("two", "Independent work two");
        let graph = TaskGraph::new(Uuid::new_v4(), vec![first.clone(), second.clone()]).unwrap();
        let mut ready = graph.ready_nodes();
        ready.sort();
        let mut expected = vec![first.id, second.id];
        expected.sort();
        assert_eq!(ready, expected);
    }

    #[test]
    fn serialized_graph_resumes_with_attempts_and_dependencies_intact() {
        let first = TaskNode::new("prepare", "Prepare the work");
        let first_id = first.id;
        let mut second = TaskNode::new("finish", "Finish after preparation");
        second.dependencies.insert(first_id);
        let second_id = second.id;
        let mut graph = TaskGraph::new(Uuid::new_v4(), vec![first, second]).unwrap();

        graph.mark_running(first_id).unwrap();
        graph.mark_failed(first_id, "worker interrupted").unwrap();

        // A future MongoDB graph repository will persist this serde representation.
        // The round trip models recovery by a fresh API process after a crash.
        let stored = serde_json::to_vec(&graph).unwrap();
        let mut resumed: TaskGraph = serde_json::from_slice(&stored).unwrap();
        assert_eq!(resumed.nodes[&first_id].attempts, 1);
        assert_eq!(resumed.nodes[&first_id].state, NodeState::Pending);
        assert!(resumed.ready_nodes().contains(&first_id));
        assert!(!resumed.ready_nodes().contains(&second_id));

        resumed.mark_running(first_id).unwrap();
        resumed
            .mark_succeeded(first_id, vec![Uuid::new_v4()])
            .unwrap();
        assert!(resumed.ready_nodes().contains(&second_id));
    }

    #[test]
    fn graph_rejects_missing_dependencies_and_empty_objectives() {
        let mut node = TaskNode::new("orphan", "An orphan task");
        node.dependencies.insert(Uuid::new_v4());
        assert_eq!(
            TaskGraph::new(Uuid::new_v4(), vec![node]).unwrap_err(),
            TaskGraphError::InvalidDependency
        );

        let invalid = TaskNode::new("empty", "   ");
        assert_eq!(
            TaskGraph::new(Uuid::new_v4(), vec![invalid]).unwrap_err(),
            TaskGraphError::InvalidNode
        );
    }

    #[test]
    fn legacy_nodes_default_to_private_general_and_empty_requirements() {
        let node = TaskNode::new("legacy", "Continue a stored task");
        let mut value = serde_json::to_value(node).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("role");
        object.remove("specialist_role");
        object.remove("deliverable");
        object.remove("required_skills");
        object.remove("min_context_tokens");
        object.remove("privacy");
        object.remove("blocked_reason");
        object.remove("assigned_model_id");
        object.remove("implemented_contract_items");
        object.remove("completed_summary");
        object.remove("dependency_edges");
        let decoded: TaskNode = serde_json::from_value(value).unwrap();
        assert_eq!(decoded.role, TaskRole::General);
        assert_eq!(decoded.specialist_role, SpecialistRole::Generic);
        assert_eq!(decoded.deliverable, None);
        assert!(decoded.required_skills.is_empty());
        assert_eq!(decoded.min_context_tokens, None);
        assert_eq!(decoded.privacy, TaskPrivacy::Private);
        assert_eq!(decoded.assigned_model_id, None);
        assert!(decoded.implemented_contract_items.is_empty());
        assert_eq!(decoded.completed_summary, None);
        assert!(decoded.dependency_edges.is_empty());
    }

    #[test]
    fn provider_cooldown_blocking_does_not_consume_bounded_task_retries() {
        let node = TaskNode::new("rate-limited", "Wait for another provider");
        let id = node.id;
        let mut graph = TaskGraph::new(Uuid::new_v4(), vec![node]).unwrap();
        graph.mark_running(id).unwrap();
        assert_eq!(graph.nodes[&id].attempts, 1);
        graph
            .mark_blocked_no_eligible_agent(id, "blocked_no_eligible_agent: cooling down")
            .unwrap();
        assert_eq!(graph.nodes[&id].attempts, 0);
        assert_eq!(graph.nodes[&id].state, NodeState::BlockedNoEligibleAgent);
        graph.unblock_agent_eligible_node(id).unwrap();
        assert_eq!(graph.nodes[&id].attempts, 0);
        assert!(graph.ready_nodes().contains(&id));
    }

    #[test]
    fn planner_policy_fields_round_trip_without_text_inference() {
        let mut node = TaskNode::new("review", "Review the implementation");
        node.role = TaskRole::Reviewer;
        node.specialist_role = SpecialistRole::Security;
        node.deliverable = Some(Deliverable {
            key: "security-review".into(),
            summary: "Review the implementation for security defects".into(),
            acceptance_criteria: vec!["Threats and mitigations are documented".into()],
            owner_role: SpecialistRole::Security,
        });
        node.required_skills = vec!["rust".into(), "security-review".into()];
        node.min_context_tokens = Some(32_000);
        node.privacy = TaskPrivacy::Public;
        let graph = TaskGraph::new(Uuid::new_v4(), vec![node.clone()]).unwrap();
        let serialized = serde_json::to_vec(&graph).unwrap();
        let decoded: TaskGraph = serde_json::from_slice(&serialized).unwrap();
        let restored = decoded.nodes.values().next().unwrap();
        assert_eq!(restored.role, TaskRole::Reviewer);
        assert_eq!(restored.specialist_role, SpecialistRole::Security);
        assert_eq!(
            restored.deliverable.as_ref().unwrap().owner_role,
            SpecialistRole::Security
        );
        assert_eq!(restored.required_skills, vec!["rust", "security-review"]);
        assert_eq!(restored.min_context_tokens, Some(32_000));
        assert_eq!(restored.privacy, TaskPrivacy::Public);
    }

    #[test]
    fn planner_graph_builder_applies_explicit_fields_and_safe_defaults() {
        let mut planned = PlannerTaskNode::new("research", "Collect source material");
        planned.role = TaskRole::Researcher;
        planned.specialist_role = SpecialistRole::DatabaseSchema;
        planned.deliverable = Some(Deliverable {
            key: "schema".into(),
            summary: "Produce the relational and document data model".into(),
            acceptance_criteria: vec!["Entities and constraints are specified".into()],
            owner_role: SpecialistRole::DatabaseSchema,
        });
        planned.required_skills = vec!["web-research".into()];
        planned.min_context_tokens = Some(16_000);
        let graph = TaskGraph::from_planner(Uuid::new_v4(), vec![planned]).unwrap();
        let node = graph.nodes.values().next().unwrap();
        assert_eq!(node.role, TaskRole::Researcher);
        assert_eq!(node.specialist_role, SpecialistRole::DatabaseSchema);
        assert_eq!(node.deliverable.as_ref().unwrap().key, "schema");
        assert_eq!(node.required_skills, vec!["web-research"]);
        assert_eq!(node.min_context_tokens, Some(16_000));
        assert_eq!(node.privacy, TaskPrivacy::Private);
        assert_eq!(node.attempts, 0);
        assert_eq!(node.state, NodeState::Pending);
    }

    #[test]
    fn typed_dependency_edges_are_validated_and_enforced_by_the_graph() {
        let upstream = PlannerTaskNode::new("api", "Build the API");
        let upstream_id = upstream.id;
        let mut reviewer = PlannerTaskNode::new("review", "Review the API deliverable");
        reviewer.role = TaskRole::Reviewer;
        reviewer.dependency_edges.push(DependencyEdge {
            node_id: upstream_id,
            kind: DependencyKind::ReviewBy,
        });
        let graph = TaskGraph::from_planner(Uuid::new_v4(), vec![upstream, reviewer]).unwrap();
        let review_node = graph
            .nodes
            .values()
            .find(|node| node.role == TaskRole::Reviewer)
            .unwrap();
        assert!(review_node.dependencies.contains(&upstream_id));
        assert_eq!(
            review_node.dependency_edges[0].kind,
            DependencyKind::ReviewBy
        );
        assert_eq!(graph.ready_nodes().len(), 1);

        let mut invalid = PlannerTaskNode::new("not-reviewer", "Do unrelated work");
        invalid.dependency_edges.push(DependencyEdge {
            node_id: upstream_id,
            kind: DependencyKind::ReviewBy,
        });
        let prerequisite = PlannerTaskNode::new("prerequisite", "Prerequisite");
        invalid.dependency_edges[0].node_id = prerequisite.id;
        assert_eq!(
            TaskGraph::from_planner(Uuid::new_v4(), vec![prerequisite, invalid]).unwrap_err(),
            TaskGraphError::InvalidDependency,
        );
    }

    #[test]
    fn planner_rejects_unknown_role_and_empty_objective() {
        let invalid_role = serde_json::json!({
            "id": Uuid::new_v4(),
            "key": "bad-role",
            "objective": "Do work",
            "role": "administrator",
            "dependencies": [],
            "state": "pending",
            "attempts": 0,
            "max_attempts": 3,
            "assigned_agent_id": null,
            "output_artifact_ids": [],
            "last_error": null
        });
        assert!(serde_json::from_value::<TaskNode>(invalid_role).is_err());
        let invalid_specialist_role = serde_json::json!({
            "key": "bad-specialist",
            "objective": "Do work",
            "specialist_role": "administrator"
        });
        assert!(serde_json::from_value::<PlannerTaskNode>(invalid_specialist_role).is_err());
        assert!(TaskGraph::new(Uuid::new_v4(), vec![TaskNode::new("empty", " ")]).is_err());
    }

    #[test]
    fn ecommerce_plan_preserves_all_five_explicit_specialist_roles() {
        let roles = [
            SpecialistRole::Frontend,
            SpecialistRole::Backend,
            SpecialistRole::Design,
            SpecialistRole::DatabaseSchema,
            SpecialistRole::Security,
        ];
        let planned = roles
            .into_iter()
            .enumerate()
            .map(|(index, role)| {
                let key = format!("specialist-{index}");
                let mut node =
                    PlannerTaskNode::new(key.clone(), format!("Build the ecommerce site: {key}"));
                node.specialist_role = role;
                node.deliverable = Some(Deliverable {
                    key: key.clone(),
                    summary: format!("Accepted {key} output"),
                    acceptance_criteria: vec![format!("{key} meets its contract")],
                    owner_role: role,
                });
                node
            })
            .collect();
        let graph = TaskGraph::from_planner(Uuid::new_v4(), planned).unwrap();
        let actual = graph
            .nodes
            .values()
            .map(|node| node.specialist_role)
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, roles.iter().copied().collect::<BTreeSet<_>>());
        assert!(graph.nodes.values().all(|node| node.deliverable.is_some()));
    }

    #[test]
    fn deliverable_owner_must_match_the_explicit_specialist_role() {
        let mut node = TaskNode::new("backend", "Implement the API");
        node.specialist_role = SpecialistRole::Backend;
        node.deliverable = Some(Deliverable {
            key: "api".into(),
            summary: "API implementation".into(),
            acceptance_criteria: vec!["Routes are defined".into()],
            owner_role: SpecialistRole::Frontend,
        });
        assert_eq!(
            TaskGraph::new(Uuid::new_v4(), vec![node]).unwrap_err(),
            TaskGraphError::InvalidNode
        );
    }

    #[test]
    fn repair_reopens_only_failed_nodes_once_per_round() {
        let first = TaskNode::new("accepted", "Keep accepted work");
        let first_id = first.id;
        let second = TaskNode::new("failed", "Repair failed work");
        let second_id = second.id;
        let mut graph = TaskGraph::new(Uuid::new_v4(), vec![first, second]).unwrap();
        for id in [first_id, second_id] {
            graph.mark_running(id).unwrap();
            graph.mark_succeeded(id, vec![Uuid::new_v4()]).unwrap();
        }
        assert!(graph.begin_repair(1, &BTreeSet::from([second_id])).unwrap());
        assert_eq!(graph.nodes[&first_id].state, NodeState::Succeeded);
        assert_eq!(graph.nodes[&second_id].state, NodeState::Pending);
        assert!(!graph.begin_repair(1, &BTreeSet::from([second_id])).unwrap());
        assert_eq!(graph.nodes[&second_id].state, NodeState::Pending);
    }

    #[test]
    fn ready_node_batch_respects_concurrency_limit() {
        let nodes = vec![
            TaskNode::new("one", "Independent one"),
            TaskNode::new("two", "Independent two"),
            TaskNode::new("three", "Independent three"),
        ];
        let graph = TaskGraph::new(Uuid::new_v4(), nodes).unwrap();
        assert_eq!(graph.ready_nodes_with_limit(0).len(), 0);
        assert_eq!(graph.ready_nodes_with_limit(2).len(), 2);
        assert_eq!(graph.ready_nodes_with_limit(10).len(), 3);
    }
}
