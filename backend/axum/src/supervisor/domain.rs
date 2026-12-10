pub use crate::model_registry::TaskLevel;
use crate::{
    model_registry::{AssignmentDecision, AssignmentProfile},
    task_graph::{PlannerTaskNode, SpecialistRole, TaskGraph},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;
use uuid::Uuid;

pub const REQUIRED_WORKER_COUNT: usize = 2;
pub const REQUIRED_SUPERVISOR_COUNT: usize = 2;
pub const MAX_REPAIR_ROUNDS: u8 = 2;
pub const MAX_DISCUSSION_ROUNDS: u8 = 2;
pub const MAX_DISCUSSION_CHARS_PER_ROUND: usize = 16_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChecklistItem {
    pub key: String,
    pub summary: String,
    pub acceptance_criteria: Vec<String>,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChecklistProposal {
    pub writer_id: String,
    pub items: Vec<ChecklistItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChecklistPriority {
    Required,
    Optional,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MergedChecklistItem {
    pub key: String,
    pub summary: String,
    pub acceptance_criteria: Vec<String>,
    pub priority: ChecklistPriority,
    pub proposed_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContractEndpoint {
    pub key: String,
    pub method: String,
    pub path: String,
    pub request_schema: serde_json::Value,
    pub response_schema: serde_json::Value,
    pub owner_role: SpecialistRole,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContractDataField {
    pub name: String,
    pub field_type: String,
    pub required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContractDataSchema {
    pub name: String,
    pub fields: Vec<ContractDataField>,
    pub owner_role: SpecialistRole,
}

/// One bounded, structured contribution from one assigned specialist in one
/// discussion round. Model output is data and is validated before merging.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscussionProposal {
    pub round: u8,
    pub node_id: Uuid,
    pub specialist_role: SpecialistRole,
    pub model_id: Uuid,
    pub interfaces_exposed: Vec<String>,
    pub interfaces_needed: Vec<String>,
    pub endpoints: Vec<ContractEndpoint>,
    pub data_schema: Vec<ContractDataSchema>,
    pub auth_model: Option<String>,
    pub naming_conventions: Vec<String>,
    pub assumptions: Vec<String>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContractDraft {
    pub endpoints: Vec<ContractEndpoint>,
    pub data_schema: Vec<ContractDataSchema>,
    pub interfaces_exposed: Vec<String>,
    pub interfaces_needed: Vec<String>,
    pub auth_model: Option<String>,
    pub naming_conventions: Vec<String>,
    pub assumptions: Vec<String>,
    pub open_conflicts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContractResolution {
    pub conflict_key: String,
    pub resolution: String,
    pub decided_by_model_id: Uuid,
    pub rationale: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCallStage {
    Planner,
    Discussion,
    Arbiter,
    Worker,
    Checker,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderFailureKind {
    Timeout,
    RateLimited,
    ServerError,
    Authentication,
    InvalidRequest,
    ProviderError,
    InvalidStructuredOutput,
    RuntimeUnavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderCallFailure {
    pub stage: ProviderCallStage,
    pub model_id: Uuid,
    pub node_id: Option<Uuid>,
    pub attempts: u8,
    pub failure_kind: ProviderFailureKind,
    pub retryable: bool,
    pub failed_at: DateTime<Utc>,
}

pub const MAX_CHANGE_REQUESTS_PER_EDGE: usize = 2;
pub const MAX_CHANGE_REQUESTS_PER_RUN: usize = 6;
pub const MAX_CHANGE_REQUEST_REASON_CHARS: usize = 1_000;

/// A downstream agent's structured request that an upstream deliverable change.
/// It is untrusted text for the independent checker to adjudicate; it never
/// edits the contract or another agent's output directly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChangeRequest {
    pub id: Uuid,
    pub from_node: Uuid,
    pub to_node: Uuid,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}

pub const MAX_RETRIEVAL_TRACES: usize = 300;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetrievalTraceSource {
    /// `accepted_work`, `chat_history` or `linked_chat`.
    pub kind: String,
    pub id: String,
    /// Attention or link weight in thousandths (keeps the type `Eq`).
    pub weight_milli: i64,
}

/// One retrieval performed for one agent call. Stores ids and weights only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetrievalTrace {
    pub node_id: Option<Uuid>,
    pub agent_id: Uuid,
    pub stage: String,
    pub query_hash: String,
    pub sources: Vec<RetrievalTraceSource>,
    pub links_followed: usize,
    pub budget_chars: usize,
    pub used_chars: usize,
    pub created_at: DateTime<Utc>,
}

impl RetrievalTrace {
    /// Short stable fingerprint of the query, so repeated queries can be
    /// recognised without storing the query text.
    pub fn hash_query(query: &str) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(query.as_bytes())
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SpecialistAssignment {
    pub node_id: Uuid,
    pub specialist_role: SpecialistRole,
    pub model_id: Uuid,
    pub provider_id: Uuid,
    /// `planner_recommendation` or `router_selection`; empty on older runs.
    #[serde(default)]
    pub selection: String,
}

/// Versioned contract snapshot. Once installed on a run it is never mutated;
/// later changes require a new run/version rather than rewriting worker context.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Contract {
    pub id: Uuid,
    pub run_id: Uuid,
    pub version: u64,
    pub endpoints: Vec<ContractEndpoint>,
    pub data_schema: Vec<ContractDataSchema>,
    pub interfaces_exposed: Vec<String>,
    pub interfaces_needed: Vec<String>,
    pub auth_model: Option<String>,
    pub naming_conventions: Vec<String>,
    pub assumptions: Vec<String>,
    pub open_conflicts: Vec<String>,
    pub resolutions: Vec<ContractResolution>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerResult {
    pub worker_id: String,
    pub summary: String,
    pub artifact_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeterministicCheck {
    pub id: String,
    pub passed: bool,
    pub evidence_uri: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceReference {
    pub check_id: String,
    pub source: String,
    pub observation: String,
}

/// A criterion verdict is fail-closed: missing or unverifiable evidence cannot
/// be treated as a pass.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CriterionVerdictStatus {
    Met,
    NotMet,
    Unverifiable,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CriterionVerdict {
    pub criterion: String,
    pub status: CriterionVerdictStatus,
    pub evidence: Vec<EvidenceReference>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliverableVerdict {
    pub node_id: Uuid,
    pub deliverable_key: String,
    pub artifact_id: String,
    pub criteria: Vec<CriterionVerdict>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SupervisorVerdict {
    Approve,
    RequestChanges,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupervisorReview {
    pub supervisor_id: String,
    pub verdict: SupervisorVerdict,
    pub evidence: Vec<EvidenceReference>,
}

/// Persisted final synthesis by the planner after specialist and independent
/// supervisor reviews. The planner cannot approve without concrete evidence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlannerFinalApproval {
    pub planner_id: Uuid,
    pub approved: bool,
    pub evidence: String,
    pub reviewed_at: DateTime<Utc>,
}

/// One persisted turn in the two-agent supervisor debate. Round one is the
/// independent assessment; round two responds to the other supervisor's
/// assessment before each agent submits its final evidence-backed verdict.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupervisorDebateTurn {
    pub round: u8,
    pub supervisor_id: String,
    pub model_id: Uuid,
    pub response: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SupervisionOutcome {
    Accepted,
    RepairRequired,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupervisionDecision {
    pub outcome: SupervisionOutcome,
    pub repair_rounds_used: u8,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SupervisorRunStatus {
    CollectingChecklists,
    Discussing,
    ReadyForWorkers,
    WorkersRunning,
    AwaitingChecks,
    AwaitingReviews,
    RepairRequired,
    Accepted,
    Failed,
    NeedsHuman,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SupervisorRun {
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// Human account that initiated the run; used for authorization-safe recovery and chat delivery.
    #[serde(default)]
    pub created_by: Uuid,
    /// When initiated from a Chat, the Session receives the supervised result.
    #[serde(default)]
    pub source_chat_id: Option<Uuid>,
    /// Exact user message that initiated this autonomous run. A deterministic
    /// run id derived from this value makes repeated intake idempotent.
    #[serde(default)]
    pub source_message_id: Option<Uuid>,
    /// True only after the initial Qoin attended retrieval has completed and
    /// its trace has been durably checkpointed.
    #[serde(default)]
    pub geometry_completed: bool,
    /// Recoverable geometry-stage failure; never treated as an empty successful retrieval.
    #[serde(default)]
    pub geometry_failure: Option<String>,
    pub title: String,
    pub objective: String,
    pub status: SupervisorRunStatus,
    pub version: u64,
    pub repair_rounds_used: u8,
    /// Reviewer feedback retained across bounded repair rounds.
    #[serde(default)]
    pub repair_feedback: Vec<String>,
    /// Previous round outputs remain available to the next worker team.
    #[serde(default)]
    pub previous_worker_results: Vec<WorkerResult>,
    #[serde(default)]
    pub previous_deterministic_checks: Vec<DeterministicCheck>,
    pub checklist_proposals: Vec<ChecklistProposal>,
    pub merged_checklist: Vec<MergedChecklistItem>,
    #[serde(default)]
    pub planned_nodes: Vec<PlannerTaskNode>,
    #[serde(default)]
    pub discussion_round: u8,
    #[serde(default = "default_discussion_round_limit")]
    pub max_discussion_rounds: u8,
    #[serde(default)]
    pub discussion_proposals: Vec<DiscussionProposal>,
    #[serde(default)]
    pub contract_draft: Option<ContractDraft>,
    #[serde(default)]
    pub contract: Option<Contract>,
    #[serde(default)]
    pub contract_memory_id: Option<Uuid>,
    #[serde(default)]
    pub assignment_profile: Option<AssignmentProfile>,
    #[serde(default)]
    pub planner_model_id: Option<Uuid>,
    #[serde(default)]
    pub specialist_assignments: Vec<SpecialistAssignment>,
    /// What each agent was shown before a call. Ids and numbers only, never
    /// message text. Capped; the oldest entries are dropped first.
    #[serde(default)]
    pub retrieval_traces: Vec<RetrievalTrace>,
    #[serde(default)]
    pub change_requests: Vec<ChangeRequest>,
    #[serde(default)]
    pub checker_model_id: Option<Uuid>,
    #[serde(default)]
    pub deliverable_verdicts: Vec<DeliverableVerdict>,
    /// Mandatory planner-owned final gate after independent deliverable and
    /// two-supervisor review. Missing means the run is not publishable.
    #[serde(default)]
    pub planner_final_approval: Option<PlannerFinalApproval>,
    #[serde(default)]
    pub repair_target_node_ids: Vec<Uuid>,
    #[serde(default)]
    pub needs_human_report: Option<String>,
    #[serde(default)]
    pub provider_failures: Vec<ProviderCallFailure>,
    pub worker_results: Vec<WorkerResult>,
    pub deterministic_checks: Vec<DeterministicCheck>,
    pub reviews: Vec<SupervisorReview>,
    /// Bounded, persisted debate transcript from the two assigned supervisors.
    #[serde(default)]
    pub supervisor_debate: Vec<SupervisorDebateTurn>,
    /// Persisted pre-execution debate that approves the planner's task graph
    /// before any specialist assignment or execution may begin.
    #[serde(default)]
    pub planning_supervisor_debate: Vec<SupervisorDebateTurn>,
    #[serde(default)]
    pub planning_contract_approved: bool,
    pub decision: Option<SupervisionDecision>,
    #[serde(default, skip_serializing)]
    pub assignment_decisions: Vec<AssignmentDecision>,
    #[serde(default)]
    pub assignment_level: Option<TaskLevel>,
    #[serde(default)]
    pub assignment_category: Option<String>,
    #[serde(default)]
    pub assignment_notice: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SupervisorError {
    #[error("checklist writers must be distinct and have non-empty identifiers")]
    InvalidWriters,
    #[error("checklist item key, summary and acceptance criteria must be non-empty")]
    InvalidChecklistItem,
    #[error("a checklist proposal contains a duplicate item key: {0}")]
    DuplicateChecklistKey(String),
    #[error("the configured number of independent worker results is required")]
    InvalidWorkerCount,
    #[error("worker identifiers must be non-empty and distinct")]
    InvalidWorkerIdentity,
    #[error("each worker result must include a summary and at least one artifact")]
    MissingWorkerEvidence,
    #[error("the configured number of distinct supervisor reviews is required")]
    InvalidSupervisorCount,
    #[error("supervisor identifiers must be non-empty and distinct")]
    InvalidSupervisorIdentity,
    #[error("supervisor {supervisor_id} supplied no evidence")]
    MissingEvidence { supervisor_id: String },
    #[error("supervisor {supervisor_id} referenced unknown check {check_id}")]
    UnknownEvidenceCheck {
        supervisor_id: String,
        check_id: String,
    },
    #[error("deterministic check identifiers must be non-empty and unique")]
    InvalidCheckSet,
    #[error("repair rounds used cannot exceed the configured maximum of two")]
    InvalidRepairRound,
    #[error("supervisor run title and objective must be non-empty")]
    InvalidRunInput,
    #[error("operation is not valid in the current supervisor run state")]
    InvalidRunState,
    #[error("this role has already submitted to the current run stage")]
    DuplicateSubmission,
    #[error("a repair is not available after the configured repair limit")]
    RepairNotAvailable,
    #[error("deliverable verdicts are incomplete, duplicated, or lack evidence")]
    InvalidDeliverableVerdict,
    #[error("specialist discussion requires a valid non-empty planner graph and deliverables")]
    InvalidDiscussionPlan,
    #[error("discussion proposal is invalid or does not match its assigned specialist")]
    InvalidDiscussionProposal,
    #[error("a specialist has already submitted in this discussion round")]
    DuplicateDiscussionProposal,
    #[error("the discussion round exceeds its configured character budget")]
    DiscussionBudgetExceeded,
    #[error("the configured discussion round limit has been reached")]
    DiscussionRoundLimit,
    #[error("a change request must target an upstream dependency of the requesting node and state a reason")]
    InvalidChangeRequest,
    #[error("the change request limit for this edge or run has been reached")]
    ChangeRequestLimit,
    #[error("workers cannot start before a shared contract is installed")]
    MissingContract,
    #[error("the shared contract is immutable once installed or worker execution begins")]
    ContractImmutable,
    #[error(
        "contract conflict resolution requires a different model from all discussion participants"
    )]
    ArbiterMustBeIndependent,
    #[error("the arbiter must resolve every open contract conflict with a rationale")]
    IncompleteConflictResolution,
}

fn default_discussion_round_limit() -> u8 {
    MAX_DISCUSSION_ROUNDS
}

fn required_role_counts(level: Option<&TaskLevel>) -> (usize, usize, usize) {
    match level {
        // The debate pair is a platform invariant, not a task-complexity
        // option. Quick work may use fewer writers/workers, never one reviewer.
        Some(TaskLevel::Quick) => (0, 1, REQUIRED_SUPERVISOR_COUNT),
        Some(TaskLevel::Normal) => (1, 1, REQUIRED_SUPERVISOR_COUNT),
        Some(TaskLevel::Important) | None => (2, 2, REQUIRED_SUPERVISOR_COUNT),
    }
}

impl SupervisorRun {
    pub fn new(
        workspace_id: Uuid,
        title: String,
        objective: String,
    ) -> Result<Self, SupervisorError> {
        let title = title.trim();
        let objective = objective.trim();
        if title.is_empty() || objective.is_empty() {
            return Err(SupervisorError::InvalidRunInput);
        }
        let now = Utc::now();
        Ok(Self {
            id: Uuid::new_v4(),
            workspace_id,
            created_by: Uuid::nil(),
            source_chat_id: None,
            source_message_id: None,
            geometry_completed: false,
            geometry_failure: None,
            title: title.to_owned(),
            objective: objective.to_owned(),
            status: SupervisorRunStatus::CollectingChecklists,
            version: 0,
            repair_rounds_used: 0,
            repair_feedback: Vec::new(),
            previous_worker_results: Vec::new(),
            previous_deterministic_checks: Vec::new(),
            checklist_proposals: Vec::new(),
            merged_checklist: Vec::new(),
            planned_nodes: Vec::new(),
            discussion_round: 0,
            max_discussion_rounds: MAX_DISCUSSION_ROUNDS,
            discussion_proposals: Vec::new(),
            contract_draft: None,
            contract: None,
            contract_memory_id: None,
            assignment_profile: None,
            planner_model_id: None,
            specialist_assignments: Vec::new(),
            retrieval_traces: Vec::new(),
            change_requests: Vec::new(),
            checker_model_id: None,
            deliverable_verdicts: Vec::new(),
            planner_final_approval: None,
            repair_target_node_ids: Vec::new(),
            needs_human_report: None,
            provider_failures: Vec::new(),
            worker_results: Vec::new(),
            deterministic_checks: Vec::new(),
            reviews: Vec::new(),
            supervisor_debate: Vec::new(),
            planning_supervisor_debate: Vec::new(),
            planning_contract_approved: false,
            decision: None,
            assignment_decisions: Vec::new(),
            assignment_level: None,
            assignment_category: None,
            assignment_notice: None,
            created_at: now,
            updated_at: now,
        })
    }

    pub fn submit_checklist(&mut self, proposal: ChecklistProposal) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::CollectingChecklists {
            return Err(SupervisorError::InvalidRunState);
        }
        if proposal.writer_id.trim().is_empty()
            || self
                .checklist_proposals
                .iter()
                .any(|item| item.writer_id.trim() == proposal.writer_id.trim())
        {
            return Err(SupervisorError::DuplicateSubmission);
        }
        index_proposal(&proposal)?;
        let required_writers = required_role_counts(self.assignment_level.as_ref()).0;
        if required_writers == 0 {
            return Err(SupervisorError::InvalidRunState);
        }
        let mut proposals = self.checklist_proposals.clone();
        proposals.push(proposal);
        if proposals.len() > required_writers {
            return Err(SupervisorError::DuplicateSubmission);
        }
        let merged = if proposals.len() == required_writers {
            if required_writers == 1 {
                let indexed = index_proposal(&proposals[0])?;
                Some(
                    indexed
                        .into_iter()
                        .map(|(key, item)| MergedChecklistItem {
                            key,
                            summary: item.summary,
                            acceptance_criteria: item.acceptance_criteria,
                            priority: if item.required {
                                ChecklistPriority::Required
                            } else {
                                ChecklistPriority::Optional
                            },
                            proposed_by: vec![proposals[0].writer_id.clone()],
                        })
                        .collect(),
                )
            } else {
                Some(merge_checklists(&proposals[0], &proposals[1])?)
            }
        } else {
            None
        };
        self.checklist_proposals = proposals;
        if let Some(merged) = merged {
            self.merged_checklist = merged;
            self.discussion_round = 1;
            // Preserve the legacy checklist -> worker transition. Structured
            // planner output explicitly enters Discussing in set_planned_nodes.
            self.status = SupervisorRunStatus::ReadyForWorkers;
        }
        self.touch();
        Ok(())
    }

    pub fn record_provider_failure(&mut self, failure: ProviderCallFailure) {
        self.provider_failures.push(failure);
        if self.provider_failures.len() > 256 {
            self.provider_failures.remove(0);
        }
        self.touch();
    }

    /// Attach the planner's explicit specialist graph before discussion starts.
    /// Every new-flow node must carry a deliverable owned by the same role.
    pub fn set_planned_nodes(
        &mut self,
        nodes: Vec<PlannerTaskNode>,
    ) -> Result<(), SupervisorError> {
        if !matches!(
            self.status,
            SupervisorRunStatus::Discussing | SupervisorRunStatus::ReadyForWorkers
        ) || self.contract.is_some()
            || !self.worker_results.is_empty()
            || nodes.is_empty()
            || nodes.len() > crate::task_graph::DEFAULT_MAX_NODES
            || self.max_discussion_rounds == 0
            || self.max_discussion_rounds > MAX_DISCUSSION_ROUNDS
            || nodes.iter().any(|node| node.deliverable.is_none())
        {
            return Err(SupervisorError::InvalidDiscussionPlan);
        }
        TaskGraph::from_planner(self.id, nodes.clone())
            .map_err(|_| SupervisorError::InvalidDiscussionPlan)?;
        self.planned_nodes = nodes;
        self.status = SupervisorRunStatus::Discussing;
        self.discussion_round = 1;
        self.discussion_proposals.clear();
        self.contract_draft = None;
        self.touch();
        Ok(())
    }

    /// Record one specialist proposal. The proposal is accepted only for the
    /// assigned node/role and current bounded round. A completed round is
    /// merged deterministically into a shared contract draft.
    pub fn submit_discussion_proposal(
        &mut self,
        proposal: DiscussionProposal,
    ) -> Result<Option<ContractDraft>, SupervisorError> {
        if self.status != SupervisorRunStatus::Discussing
            || self.planned_nodes.is_empty()
            || self.contract.is_some()
            || proposal.round != self.discussion_round
            || proposal.round == 0
            || proposal.round > self.max_discussion_rounds
            || proposal.model_id.is_nil()
        {
            return Err(SupervisorError::InvalidDiscussionProposal);
        }

        let Some(node) = self
            .planned_nodes
            .iter()
            .find(|node| node.id == proposal.node_id)
        else {
            return Err(SupervisorError::InvalidDiscussionProposal);
        };
        if node.specialist_role != proposal.specialist_role {
            return Err(SupervisorError::InvalidDiscussionProposal);
        }
        if self.discussion_proposals.iter().any(|existing| {
            existing.round == proposal.round && existing.node_id == proposal.node_id
        }) {
            return Err(SupervisorError::DuplicateDiscussionProposal);
        }
        validate_discussion_proposal(&proposal)?;

        let encoded = serde_json::to_string(&proposal)
            .map_err(|_| SupervisorError::InvalidDiscussionProposal)?;
        let current_round_chars = self
            .discussion_proposals
            .iter()
            .filter(|existing| existing.round == proposal.round)
            .filter_map(|existing| serde_json::to_string(existing).ok())
            .map(|value| value.chars().count())
            .sum::<usize>();
        if current_round_chars.saturating_add(encoded.chars().count())
            > MAX_DISCUSSION_CHARS_PER_ROUND
        {
            return Err(SupervisorError::DiscussionBudgetExceeded);
        }

        self.discussion_proposals.push(proposal);
        let current_round_count = self
            .discussion_proposals
            .iter()
            .filter(|item| item.round == self.discussion_round)
            .count();
        if current_round_count == self.planned_nodes.len() {
            let draft = merge_discussion_round(&self.discussion_proposals, self.discussion_round);
            self.contract_draft = Some(draft.clone());
            if self.discussion_round < self.max_discussion_rounds {
                // Round one collects independent proposals. The next round
                // receives the complete prior-round transcript for reconciliation.
                self.discussion_round += 1;
            } else if draft.open_conflicts.is_empty() {
                self.install_contract(Vec::new())?;
            }
            // At the cap, discussion stops. The only valid next operation when
            // conflicts remain is independent arbiter resolution; round three is rejected.
        }
        self.touch();
        Ok(self.contract_draft.clone())
    }

    /// Resolve every remaining conflict after the discussion cap. The arbiter
    /// must be a different model from every specialist who participated.
    pub fn resolve_contract_conflicts(
        &mut self,
        arbiter_model_id: Uuid,
        resolutions: Vec<ContractResolution>,
    ) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::Discussing
            || self.contract.is_some()
            || self.discussion_round != self.max_discussion_rounds
            || arbiter_model_id.is_nil()
        {
            return Err(SupervisorError::InvalidRunState);
        }
        let draft = self
            .contract_draft
            .clone()
            .ok_or(SupervisorError::InvalidDiscussionProposal)?;
        if draft.open_conflicts.is_empty() {
            return Err(SupervisorError::InvalidDiscussionProposal);
        }
        if self
            .discussion_proposals
            .iter()
            .any(|proposal| proposal.model_id == arbiter_model_id)
        {
            return Err(SupervisorError::ArbiterMustBeIndependent);
        }

        let expected = draft
            .open_conflicts
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut actual = BTreeSet::new();
        if resolutions.iter().any(|resolution| {
            resolution.decided_by_model_id != arbiter_model_id
                || resolution.conflict_key.trim().is_empty()
                || resolution.resolution.trim().is_empty()
                || resolution.rationale.trim().is_empty()
                || !actual.insert(resolution.conflict_key.clone())
        }) || actual != expected
        {
            return Err(SupervisorError::IncompleteConflictResolution);
        }
        self.install_contract(resolutions)?;
        self.touch();
        Ok(())
    }

    fn install_contract(
        &mut self,
        resolutions: Vec<ContractResolution>,
    ) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::Discussing
            || self.contract.is_some()
            || !self.worker_results.is_empty()
        {
            return Err(SupervisorError::ContractImmutable);
        }
        let draft = self
            .contract_draft
            .clone()
            .ok_or(SupervisorError::InvalidDiscussionProposal)?;
        if !draft.open_conflicts.is_empty()
            && (resolutions.len() != draft.open_conflicts.len()
                || resolutions.iter().any(|item| {
                    item.resolution.trim().is_empty() || item.rationale.trim().is_empty()
                }))
        {
            return Err(SupervisorError::IncompleteConflictResolution);
        }
        self.contract = Some(Contract {
            id: Uuid::new_v4(),
            run_id: self.id,
            version: 1,
            endpoints: draft.endpoints,
            data_schema: draft.data_schema,
            interfaces_exposed: draft.interfaces_exposed,
            interfaces_needed: draft.interfaces_needed,
            auth_model: draft.auth_model,
            naming_conventions: draft.naming_conventions,
            assumptions: draft.assumptions,
            open_conflicts: Vec::new(),
            resolutions,
            created_at: Utc::now(),
        });
        self.status = SupervisorRunStatus::ReadyForWorkers;
        Ok(())
    }

    pub fn submit_worker_result(&mut self, result: WorkerResult) -> Result<(), SupervisorError> {
        if !matches!(
            self.status,
            SupervisorRunStatus::ReadyForWorkers | SupervisorRunStatus::WorkersRunning
        ) {
            return Err(SupervisorError::InvalidRunState);
        }
        if self.contract.is_none() && !self.planned_nodes.is_empty() {
            return Err(SupervisorError::MissingContract);
        }
        if result.worker_id.trim().is_empty()
            || self
                .worker_results
                .iter()
                .any(|item| item.worker_id.trim() == result.worker_id.trim())
        {
            return Err(SupervisorError::DuplicateSubmission);
        }
        let required_workers = if self.planned_nodes.is_empty() {
            required_role_counts(self.assignment_level.as_ref()).1
        } else {
            self.planned_nodes.len()
        };
        let mut results = self.worker_results.clone();
        results.push(result);
        if results.len() > required_workers {
            return Err(SupervisorError::InvalidWorkerCount);
        }
        if results.len() == required_workers {
            validate_worker_results_with_count(&results, required_workers)?;
        }
        self.worker_results = results;
        self.status = if self.worker_results.len() == required_workers {
            SupervisorRunStatus::AwaitingChecks
        } else {
            SupervisorRunStatus::WorkersRunning
        };
        self.touch();
        Ok(())
    }

    pub fn record_checks(
        &mut self,
        checks: Vec<DeterministicCheck>,
    ) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::AwaitingChecks || checks.is_empty() {
            return Err(SupervisorError::InvalidRunState);
        }
        let mut check_ids = BTreeSet::new();
        if checks
            .iter()
            .any(|check| check.id.trim().is_empty() || !check_ids.insert(&check.id))
        {
            return Err(SupervisorError::InvalidCheckSet);
        }
        self.deterministic_checks = checks;
        if required_role_counts(self.assignment_level.as_ref()).2 == 0 {
            let failed: Vec<_> = self
                .deterministic_checks
                .iter()
                .filter(|check| !check.passed)
                .map(|check| format!("Deterministic check failed: {}", check.id))
                .collect();
            let outcome = if failed.is_empty() {
                SupervisionOutcome::Accepted
            } else if self.repair_rounds_used < MAX_REPAIR_ROUNDS {
                SupervisionOutcome::RepairRequired
            } else {
                SupervisionOutcome::Failed
            };
            self.status = match outcome {
                SupervisionOutcome::Accepted => SupervisorRunStatus::Accepted,
                SupervisionOutcome::RepairRequired => SupervisorRunStatus::RepairRequired,
                SupervisionOutcome::Failed => SupervisorRunStatus::Failed,
            };
            self.decision = Some(SupervisionDecision {
                outcome,
                repair_rounds_used: self.repair_rounds_used,
                reasons: if failed.is_empty() {
                    vec!["Quick task passed all deterministic checks.".into()]
                } else {
                    failed
                },
            });
        } else {
            self.status = SupervisorRunStatus::AwaitingReviews;
        }
        self.touch();
        Ok(())
    }

    /// Install a complete, independently checked verdict set. A missing
    /// criterion, duplicate, unknown deliverable or verdict without evidence
    /// is rejected before state can advance.
    pub fn record_deliverable_verdicts(
        &mut self,
        verdicts: Vec<DeliverableVerdict>,
        deterministic_checks_passed: bool,
    ) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::AwaitingReviews || verdicts.is_empty() {
            return Err(SupervisorError::InvalidRunState);
        }
        let mut seen_nodes = BTreeSet::new();
        let mut repair_nodes = BTreeSet::new();
        for verdict in &verdicts {
            if !seen_nodes.insert(verdict.node_id) {
                return Err(SupervisorError::InvalidDeliverableVerdict);
            }
            let planned = self
                .planned_nodes
                .iter()
                .find(|node| node.id == verdict.node_id)
                .ok_or(SupervisorError::InvalidDeliverableVerdict)?;
            let deliverable = planned
                .deliverable
                .as_ref()
                .ok_or(SupervisorError::InvalidDeliverableVerdict)?;
            if deliverable.key != verdict.deliverable_key
                || verdict.artifact_id.trim().is_empty()
                || !self.worker_results.iter().any(|result| {
                    result
                        .artifact_ids
                        .iter()
                        .any(|id| id == &verdict.artifact_id)
                })
            {
                return Err(SupervisorError::InvalidDeliverableVerdict);
            }
            let expected = deliverable
                .acceptance_criteria
                .iter()
                .collect::<BTreeSet<_>>();
            let actual = verdict
                .criteria
                .iter()
                .map(|item| &item.criterion)
                .collect::<BTreeSet<_>>();
            if expected.len() != deliverable.acceptance_criteria.len()
                || actual.len() != verdict.criteria.len()
                || expected != actual
                || verdict.criteria.iter().any(|item| {
                    item.criterion.trim().is_empty()
                        || item.evidence.is_empty()
                        || item.evidence.iter().any(|evidence| {
                            evidence.source.trim().is_empty()
                                || evidence.observation.trim().is_empty()
                        })
                })
            {
                return Err(SupervisorError::InvalidDeliverableVerdict);
            }
            for criterion in &verdict.criteria {
                if criterion.status != CriterionVerdictStatus::Met {
                    repair_nodes.insert(verdict.node_id);
                }
            }
        }
        if seen_nodes.len() != self.planned_nodes.len() {
            return Err(SupervisorError::InvalidDeliverableVerdict);
        }
        if !deterministic_checks_passed {
            for node in &self.planned_nodes {
                repair_nodes.insert(node.id);
            }
        }
        self.deliverable_verdicts = verdicts;
        self.repair_target_node_ids = repair_nodes.into_iter().collect();
        // Deliverable verification is a required input to the supervisor
        // debate, not a substitute for it. Keep the run open until both
        // independent supervisors have challenged the evidence and submitted
        // final verdicts.
        self.status = SupervisorRunStatus::AwaitingReviews;
        self.needs_human_report = None;
        self.decision = None;
        self.touch();
        Ok(())
    }

    /// Persist one bounded debate turn from an assigned supervisor.
    /// Record a bounded change request from `from_node` against one of its own
    /// upstream dependencies. Caps: 2 per edge, 6 per run.
    pub fn open_change_request(
        &mut self,
        from_node: Uuid,
        to_node: Uuid,
        reason: &str,
    ) -> Result<(), SupervisorError> {
        let reason: String = reason
            .trim()
            .chars()
            .take(MAX_CHANGE_REQUEST_REASON_CHARS)
            .collect();
        let from = self.planned_nodes.iter().find(|node| node.id == from_node);
        let upstream_ok = from.is_some_and(|node| node.dependencies.contains(&to_node))
            && self.planned_nodes.iter().any(|node| node.id == to_node);
        if reason.is_empty() || !upstream_ok {
            return Err(SupervisorError::InvalidChangeRequest);
        }
        let on_edge = self
            .change_requests
            .iter()
            .filter(|item| item.from_node == from_node && item.to_node == to_node)
            .count();
        if on_edge >= MAX_CHANGE_REQUESTS_PER_EDGE
            || self.change_requests.len() >= MAX_CHANGE_REQUESTS_PER_RUN
        {
            return Err(SupervisorError::ChangeRequestLimit);
        }
        self.change_requests.push(ChangeRequest {
            id: Uuid::new_v4(),
            from_node,
            to_node,
            reason,
            created_at: Utc::now(),
        });
        Ok(())
    }

    pub fn record_retrieval_trace(&mut self, trace: RetrievalTrace) {
        self.retrieval_traces.push(trace);
        if self.retrieval_traces.len() > MAX_RETRIEVAL_TRACES {
            let excess = self.retrieval_traces.len() - MAX_RETRIEVAL_TRACES;
            self.retrieval_traces.drain(..excess);
        }
    }

    /// Record one real provider-backed turn in the pre-execution debate.
    /// This separate transcript keeps planning approval distinct from final
    /// post-deliverable supervisor acceptance.
    pub fn record_planning_supervisor_debate_turn(
        &mut self,
        turn: SupervisorDebateTurn,
    ) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::Discussing
            || self.planned_nodes.is_empty()
            || !(1..=2).contains(&turn.round)
            || turn.supervisor_id.trim().is_empty()
            || turn.response.trim().is_empty()
            || turn.response.chars().count() > 8_000
            || self.planning_supervisor_debate.iter().any(|existing| {
                existing.round == turn.round && existing.supervisor_id == turn.supervisor_id
            })
        {
            return Err(SupervisorError::InvalidRunState);
        }
        self.planning_supervisor_debate.push(turn);
        self.planning_supervisor_debate.sort_by(|left, right| {
            left.round
                .cmp(&right.round)
                .then_with(|| left.supervisor_id.cmp(&right.supervisor_id))
        });
        self.touch();
        Ok(())
    }

    /// Approval is valid only after both supervisors have independently
    /// assessed and challenged the proposal in both debate rounds.
    pub fn approve_planning_contract(&mut self) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::Discussing
            || self.planning_supervisor_debate.len() < REQUIRED_SUPERVISOR_COUNT * 2
        {
            return Err(SupervisorError::InvalidRunState);
        }
        self.planning_contract_approved = true;
        self.touch();
        Ok(())
    }

    pub fn record_supervisor_debate_turn(
        &mut self,
        turn: SupervisorDebateTurn,
    ) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::AwaitingReviews
            || !(1..=2).contains(&turn.round)
            || turn.supervisor_id.trim().is_empty()
            || turn.response.trim().is_empty()
            || turn.response.chars().count() > 8_000
            || self.supervisor_debate.iter().any(|existing| {
                existing.round == turn.round && existing.supervisor_id == turn.supervisor_id
            })
        {
            return Err(SupervisorError::InvalidRunState);
        }
        self.supervisor_debate.push(turn);
        self.supervisor_debate.sort_by(|left, right| {
            left.round
                .cmp(&right.round)
                .then_with(|| left.supervisor_id.cmp(&right.supervisor_id))
        });
        self.touch();
        Ok(())
    }

    pub fn submit_review(
        &mut self,
        review: SupervisorReview,
    ) -> Result<Option<SupervisionDecision>, SupervisorError> {
        if self.status != SupervisorRunStatus::AwaitingReviews {
            return Err(SupervisorError::InvalidRunState);
        }
        if review.supervisor_id.trim().is_empty()
            || self
                .reviews
                .iter()
                .any(|item| item.supervisor_id.trim() == review.supervisor_id.trim())
        {
            return Err(SupervisorError::DuplicateSubmission);
        }
        if review.evidence.is_empty()
            || review.evidence.iter().any(|evidence| {
                evidence.source.trim().is_empty()
                    || evidence.observation.trim().is_empty()
                    || !self
                        .deterministic_checks
                        .iter()
                        .any(|check| check.id == evidence.check_id)
            })
        {
            return Err(SupervisorError::MissingEvidence {
                supervisor_id: review.supervisor_id,
            });
        }

        let required_supervisors = required_role_counts(self.assignment_level.as_ref()).2;
        if required_supervisors == 0 {
            return Err(SupervisorError::InvalidRunState);
        }
        let mut reviews = self.reviews.clone();
        reviews.push(review);
        if reviews.len() < required_supervisors {
            self.reviews = reviews;
            self.touch();
            return Ok(None);
        }
        let mut decision = evaluate_supervision_with_count(
            &self.deterministic_checks,
            &reviews,
            self.repair_rounds_used,
            required_supervisors,
        )?;
        self.reviews = reviews;
        let deliverable_failures = self
            .deliverable_verdicts
            .iter()
            .flat_map(|verdict| {
                verdict.criteria.iter().filter_map(move |criterion| {
                    (criterion.status != CriterionVerdictStatus::Met).then(|| {
                        format!(
                            "{}: {} — {:?}",
                            verdict.deliverable_key, criterion.criterion, criterion.status
                        )
                    })
                })
            })
            .collect::<Vec<_>>();
        if !deliverable_failures.is_empty() {
            for reason in &deliverable_failures {
                if !decision.reasons.contains(reason) {
                    decision.reasons.push(reason.clone());
                }
            }
            if decision.outcome == SupervisionOutcome::Accepted {
                decision.outcome = if self.repair_rounds_used < MAX_REPAIR_ROUNDS {
                    SupervisionOutcome::RepairRequired
                } else {
                    SupervisionOutcome::Failed
                };
            }
        }
        self.needs_human_report = (decision.outcome == SupervisionOutcome::Failed
            && !self.deliverable_verdicts.is_empty())
        .then(|| {
            format!(
                "Human review required after {} repair rounds. {}",
                self.repair_rounds_used,
                decision.reasons.join("; ")
            )
        });
        self.status = match decision.outcome {
            // Keep successful runs non-terminal until the planner has checked
            // the complete integrated result and explicitly approved it.
            SupervisionOutcome::Accepted => SupervisorRunStatus::AwaitingReviews,
            SupervisionOutcome::RepairRequired => SupervisorRunStatus::RepairRequired,
            SupervisionOutcome::Failed if !self.needs_human_report.is_none() => {
                SupervisorRunStatus::NeedsHuman
            }
            SupervisionOutcome::Failed => SupervisorRunStatus::Failed,
        };
        self.decision = Some(decision.clone());
        self.touch();
        Ok(Some(decision))
    }

    /// Record the planner's mandatory final decision. This gate is deliberately
    /// after independent deliverable verification and the supervisor debate.
    /// Rejection reopens all specialist nodes because it may identify an
    /// integration defect spanning multiple deliverables.
    pub fn record_planner_final_approval(
        &mut self,
        planner_id: Uuid,
        approved: bool,
        evidence: &str,
    ) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::AwaitingReviews
            || self.planner_model_id != Some(planner_id)
            || self.planner_final_approval.is_some()
            || self.decision.as_ref().is_none_or(|decision| decision.outcome != SupervisionOutcome::Accepted)
            || evidence.trim().is_empty()
            || evidence.chars().count() > 8_000
        {
            return Err(SupervisorError::InvalidRunState);
        }
        self.planner_final_approval = Some(PlannerFinalApproval {
            planner_id,
            approved,
            evidence: evidence.trim().to_owned(),
            reviewed_at: Utc::now(),
        });
        if approved {
            self.status = SupervisorRunStatus::Accepted;
        } else {
            let reason = format!("Planner final review requested changes: {}", evidence.trim());
            if let Some(decision) = self.decision.as_mut() {
                decision.reasons.push(reason);
                decision.outcome = if self.repair_rounds_used < MAX_REPAIR_ROUNDS {
                    SupervisionOutcome::RepairRequired
                } else {
                    SupervisionOutcome::Failed
                };
            }
            self.repair_target_node_ids = self.planned_nodes.iter().map(|node| node.id).collect();
            if self.repair_rounds_used < MAX_REPAIR_ROUNDS {
                self.status = SupervisorRunStatus::RepairRequired;
            } else {
                self.status = SupervisorRunStatus::NeedsHuman;
                self.needs_human_report = Some(format!(
                    "Human review required after {} repair rounds. {}",
                    self.repair_rounds_used, evidence.trim()
                ));
            }
        }
        self.touch();
        Ok(())
    }

    pub fn start_repair(&mut self) -> Result<(), SupervisorError> {
        if self.status != SupervisorRunStatus::RepairRequired
            || self.repair_rounds_used >= MAX_REPAIR_ROUNDS
        {
            return Err(SupervisorError::RepairNotAvailable);
        }
        self.repair_rounds_used += 1;
        if let Some(decision) = &self.decision {
            for reason in &decision.reasons {
                if !self.repair_feedback.contains(reason) {
                    self.repair_feedback.push(reason.clone());
                }
            }
        }
        self.previous_worker_results = self.worker_results.clone();
        self.previous_deterministic_checks = self.deterministic_checks.clone();
        if self.repair_target_node_ids.is_empty() {
            // Legacy/manual runs do not have node-scoped verdicts.
            self.worker_results.clear();
        } else {
            let targets = self
                .repair_target_node_ids
                .iter()
                .copied()
                .collect::<BTreeSet<_>>();
            self.worker_results.retain(|result| {
                Uuid::parse_str(&result.worker_id)
                    .map_or(true, |node_id| !targets.contains(&node_id))
            });
        }
        self.deterministic_checks.clear();
        self.deliverable_verdicts.clear();
        self.planner_final_approval = None;
        self.needs_human_report = None;
        self.reviews.clear();
        self.supervisor_debate.clear();
        self.decision = None;
        self.status = SupervisorRunStatus::ReadyForWorkers;
        self.touch();
        Ok(())
    }

    fn touch(&mut self) {
        self.version += 1;
        self.updated_at = Utc::now();
    }
}

fn bounded_text(value: &str, maximum: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= maximum
}

fn validate_discussion_proposal(proposal: &DiscussionProposal) -> Result<(), SupervisorError> {
    let valid_list = |values: &[String]| {
        values.len() <= 64 && values.iter().all(|value| bounded_text(value, 512))
    };
    if !valid_list(&proposal.interfaces_exposed)
        || !valid_list(&proposal.interfaces_needed)
        || !valid_list(&proposal.naming_conventions)
        || !valid_list(&proposal.assumptions)
        || !valid_list(&proposal.conflicts)
        || proposal.endpoints.len() > 32
        || proposal.data_schema.len() > 32
        || proposal
            .auth_model
            .as_ref()
            .is_some_and(|value| !bounded_text(value, 512))
    {
        return Err(SupervisorError::InvalidDiscussionProposal);
    }

    for endpoint in &proposal.endpoints {
        let request_size = serde_json::to_string(&endpoint.request_schema)
            .map(|value| value.chars().count())
            .unwrap_or(usize::MAX);
        let response_size = serde_json::to_string(&endpoint.response_schema)
            .map(|value| value.chars().count())
            .unwrap_or(usize::MAX);
        if !bounded_text(&endpoint.key, 100)
            || !bounded_text(&endpoint.method, 12)
            || !endpoint
                .method
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic())
            || !endpoint.path.starts_with('/')
            || endpoint.path.len() > 200
            || endpoint.owner_role != proposal.specialist_role
            || request_size > 8_000
            || response_size > 8_000
        {
            return Err(SupervisorError::InvalidDiscussionProposal);
        }
    }

    for schema in &proposal.data_schema {
        if !bounded_text(&schema.name, 100)
            || schema.owner_role != proposal.specialist_role
            || schema.fields.is_empty()
            || schema.fields.len() > 128
            || schema.fields.iter().any(|field| {
                !bounded_text(&field.name, 100) || !bounded_text(&field.field_type, 80)
            })
        {
            return Err(SupervisorError::InvalidDiscussionProposal);
        }
    }
    Ok(())
}

/// Merge one complete round in stable node/key order. Conflicts are explicit
/// identifiers so a later independent arbiter can resolve every one.
fn merge_discussion_round(proposals: &[DiscussionProposal], round: u8) -> ContractDraft {
    let mut round_proposals = proposals
        .iter()
        .filter(|proposal| proposal.round == round)
        .cloned()
        .collect::<Vec<_>>();
    round_proposals.sort_by_key(|proposal| proposal.node_id);

    let mut endpoints = BTreeMap::<(String, String), ContractEndpoint>::new();
    let mut schemas = BTreeMap::<String, ContractDataSchema>::new();
    let mut exposed = BTreeSet::new();
    let mut needed = BTreeSet::new();
    let mut auth_models = BTreeSet::new();
    let mut naming = BTreeSet::new();
    let mut assumptions = BTreeSet::new();
    let mut conflicts = BTreeSet::new();

    for proposal in round_proposals {
        exposed.extend(proposal.interfaces_exposed);
        needed.extend(proposal.interfaces_needed);
        naming.extend(proposal.naming_conventions);
        assumptions.extend(proposal.assumptions);
        conflicts.extend(
            proposal
                .conflicts
                .into_iter()
                .map(|conflict| format!("proposal:{conflict}")),
        );
        if let Some(auth_model) = proposal.auth_model {
            auth_models.insert(auth_model);
        }

        for mut endpoint in proposal.endpoints {
            endpoint.method = endpoint.method.to_ascii_uppercase();
            let key = (endpoint.method.clone(), endpoint.path.clone());
            if let Some(existing) = endpoints.get(&key) {
                if existing != &endpoint {
                    conflicts.insert(format!("endpoint:{}:{}", key.0, key.1));
                }
            } else {
                endpoints.insert(key, endpoint);
            }
        }

        for mut schema in proposal.data_schema {
            schema
                .fields
                .sort_by(|left, right| left.name.cmp(&right.name));
            if let Some(existing) = schemas.get(&schema.name) {
                if existing != &schema {
                    conflicts.insert(format!("schema:{}", schema.name));
                }
            } else {
                schemas.insert(schema.name.clone(), schema);
            }
        }
    }

    if auth_models.len() > 1 {
        conflicts.insert("auth_model".into());
    }
    if naming.len() > 1 {
        conflicts.insert("naming_conventions".into());
    }

    ContractDraft {
        endpoints: endpoints.into_values().collect(),
        data_schema: schemas.into_values().collect(),
        interfaces_exposed: exposed.into_iter().collect(),
        interfaces_needed: needed.into_iter().collect(),
        auth_model: auth_models.into_iter().next(),
        naming_conventions: naming.into_iter().collect(),
        assumptions: assumptions.into_iter().collect(),
        open_conflicts: conflicts.into_iter().collect(),
    }
}

fn normalized_key(key: &str) -> Result<String, SupervisorError> {
    let normalized = key.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || !normalized
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err(SupervisorError::InvalidChecklistItem);
    }
    Ok(normalized)
}

fn index_proposal(
    proposal: &ChecklistProposal,
) -> Result<BTreeMap<String, ChecklistItem>, SupervisorError> {
    let mut indexed = BTreeMap::new();
    for item in &proposal.items {
        let key = normalized_key(&item.key)?;
        if item.summary.trim().is_empty()
            || item.acceptance_criteria.is_empty()
            || item
                .acceptance_criteria
                .iter()
                .any(|criterion| criterion.trim().is_empty())
        {
            return Err(SupervisorError::InvalidChecklistItem);
        }
        if indexed.insert(key.clone(), item.clone()).is_some() {
            return Err(SupervisorError::DuplicateChecklistKey(key));
        }
    }
    Ok(indexed)
}

/// Merge two independently authored checklists without relying on proposal order.
/// An item is REQUIRED only when both writers independently mark the same key required.
pub fn merge_checklists(
    first: &ChecklistProposal,
    second: &ChecklistProposal,
) -> Result<Vec<MergedChecklistItem>, SupervisorError> {
    if first.writer_id.trim().is_empty()
        || second.writer_id.trim().is_empty()
        || first.writer_id == second.writer_id
    {
        return Err(SupervisorError::InvalidWriters);
    }

    let first_items = index_proposal(first)?;
    let second_items = index_proposal(second)?;
    let keys: BTreeSet<_> = first_items
        .keys()
        .chain(second_items.keys())
        .cloned()
        .collect();

    let mut merged = Vec::with_capacity(keys.len());
    for key in keys {
        let left = first_items.get(&key);
        let right = second_items.get(&key);
        let mut criteria = Vec::new();
        let mut summaries = Vec::new();
        let mut proposed_by = Vec::new();

        if let Some(item) = left {
            summaries.push(item.summary.trim().to_owned());
            criteria.extend(
                item.acceptance_criteria
                    .iter()
                    .map(|value| value.trim().to_owned()),
            );
            proposed_by.push(first.writer_id.clone());
        }
        if let Some(item) = right {
            summaries.push(item.summary.trim().to_owned());
            criteria.extend(
                item.acceptance_criteria
                    .iter()
                    .map(|value| value.trim().to_owned()),
            );
            proposed_by.push(second.writer_id.clone());
        }

        summaries.sort();
        summaries.dedup();
        criteria.sort();
        criteria.dedup();
        proposed_by.sort();

        merged.push(MergedChecklistItem {
            key,
            summary: summaries.join(" / "),
            acceptance_criteria: criteria,
            priority: if left.is_some_and(|item| item.required)
                && right.is_some_and(|item| item.required)
            {
                ChecklistPriority::Required
            } else {
                ChecklistPriority::Optional
            },
            proposed_by,
        });
    }
    Ok(merged)
}

/// Validate the two independent worker outputs before deterministic checks begin.
pub fn validate_worker_results(results: &[WorkerResult]) -> Result<(), SupervisorError> {
    validate_worker_results_with_count(results, REQUIRED_WORKER_COUNT)
}

fn validate_worker_results_with_count(
    results: &[WorkerResult],
    required_count: usize,
) -> Result<(), SupervisorError> {
    if results.len() != required_count {
        return Err(SupervisorError::InvalidWorkerCount);
    }

    let mut worker_ids = BTreeSet::new();
    for result in results {
        if result.worker_id.trim().is_empty() || !worker_ids.insert(result.worker_id.trim()) {
            return Err(SupervisorError::InvalidWorkerIdentity);
        }
        if result.summary.trim().is_empty()
            || result.artifact_ids.is_empty()
            || result.artifact_ids.iter().any(|id| id.trim().is_empty())
        {
            return Err(SupervisorError::MissingWorkerEvidence);
        }
    }
    Ok(())
}

/// Accept only when both independent supervisors approve with traceable evidence
/// and every deterministic check passes. Otherwise request repair, at most twice.
pub fn evaluate_supervision(
    checks: &[DeterministicCheck],
    reviews: &[SupervisorReview],
    repair_rounds_used: u8,
) -> Result<SupervisionDecision, SupervisorError> {
    evaluate_supervision_with_count(
        checks,
        reviews,
        repair_rounds_used,
        REQUIRED_SUPERVISOR_COUNT,
    )
}

fn evaluate_supervision_with_count(
    checks: &[DeterministicCheck],
    reviews: &[SupervisorReview],
    repair_rounds_used: u8,
    required_supervisors: usize,
) -> Result<SupervisionDecision, SupervisorError> {
    if repair_rounds_used > MAX_REPAIR_ROUNDS {
        return Err(SupervisorError::InvalidRepairRound);
    }

    let mut check_ids = BTreeSet::new();
    if checks
        .iter()
        .any(|check| check.id.trim().is_empty() || !check_ids.insert(&check.id))
    {
        return Err(SupervisorError::InvalidCheckSet);
    }
    if reviews.len() != required_supervisors {
        return Err(SupervisorError::InvalidSupervisorCount);
    }

    let mut supervisor_ids = BTreeSet::new();
    for review in reviews {
        if review.supervisor_id.trim().is_empty()
            || !supervisor_ids.insert(review.supervisor_id.clone())
        {
            return Err(SupervisorError::InvalidSupervisorIdentity);
        }
        if review.evidence.is_empty() {
            return Err(SupervisorError::MissingEvidence {
                supervisor_id: review.supervisor_id.clone(),
            });
        }
        for evidence in &review.evidence {
            if evidence.source.trim().is_empty() || evidence.observation.trim().is_empty() {
                return Err(SupervisorError::MissingEvidence {
                    supervisor_id: review.supervisor_id.clone(),
                });
            }
            if !check_ids.contains(&evidence.check_id) {
                return Err(SupervisorError::UnknownEvidenceCheck {
                    supervisor_id: review.supervisor_id.clone(),
                    check_id: evidence.check_id.clone(),
                });
            }
        }
    }

    let failed_checks: Vec<_> = checks.iter().filter(|check| !check.passed).collect();
    let dissenting: Vec<_> = reviews
        .iter()
        .filter(|review| review.verdict != SupervisorVerdict::Approve)
        .map(|review| format!("{} requested changes", review.supervisor_id))
        .collect();

    if failed_checks.is_empty() && dissenting.is_empty() {
        return Ok(SupervisionDecision {
            outcome: SupervisionOutcome::Accepted,
            repair_rounds_used,
            reasons: vec!["Both supervisors approved and all deterministic checks passed.".into()],
        });
    }

    let mut reasons = dissenting;
    reasons.extend(
        failed_checks
            .iter()
            .map(|check| format!("Deterministic check failed: {}", check.id)),
    );
    let outcome = if repair_rounds_used < MAX_REPAIR_ROUNDS {
        SupervisionOutcome::RepairRequired
    } else {
        SupervisionOutcome::Failed
    };
    Ok(SupervisionDecision {
        outcome,
        repair_rounds_used,
        reasons,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: &str, required: bool) -> ChecklistItem {
        ChecklistItem {
            key: key.into(),
            summary: format!("Complete {key}"),
            acceptance_criteria: vec![format!("{key} is verified")],
            required,
        }
    }

    fn review(id: &str, verdict: SupervisorVerdict) -> SupervisorReview {
        SupervisorReview {
            supervisor_id: id.into(),
            verdict,
            evidence: vec![EvidenceReference {
                check_id: "build".into(),
                source: "ci://run/123".into(),
                observation: "The production build completed.".into(),
            }],
        }
    }

    /// Evidence must reference a deterministic check recorded on the run, so
    /// tests that record a differently named check cite that one.
    fn review_for_check(id: &str, verdict: SupervisorVerdict, check_id: &str) -> SupervisorReview {
        let mut item = review(id, verdict);
        item.evidence[0].check_id = check_id.into();
        item
    }

    #[test]
    fn normal_run_serialization_never_exposes_model_assignment_details() {
        let mut run =
            SupervisorRun::new(Uuid::new_v4(), "Task".into(), "Objective".into()).unwrap();
        run.assignment_decisions.push(AssignmentDecision {
            id: Uuid::new_v4(),
            run_id: run.id,
            role: crate::model_registry::AssignmentRole::Worker,
            slot: 0,
            candidates_considered: vec![Uuid::new_v4()],
            filters_applied: vec!["approved_only".into()],
            chosen_model_id: Uuid::new_v4(),
            reason: "internal model choice".into(),
            estimated_cost_micros: 100,
            created_at: Utc::now(),
        });
        let value = serde_json::to_value(run).unwrap();
        assert!(value.get("assignment_decisions").is_none());
        assert!(value.to_string().find("internal model choice").is_none());
    }

    #[test]
    fn normal_level_uses_one_writer_one_worker_and_two_supervisors() {
        let mut run =
            SupervisorRun::new(Uuid::new_v4(), "Normal".into(), "Complete task".into()).unwrap();
        run.assignment_level = Some(TaskLevel::Normal);
        run.submit_checklist(ChecklistProposal {
            writer_id: "writer-a".into(),
            items: vec![item("build", true)],
        })
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::ReadyForWorkers);
        assert_eq!(run.merged_checklist.len(), 1);
        run.submit_worker_result(WorkerResult {
            worker_id: "worker-a".into(),
            summary: "Done".into(),
            artifact_ids: vec!["artifact-1".into()],
        })
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::AwaitingChecks);
        run.record_checks(vec![DeterministicCheck {
            id: "build".into(),
            passed: true,
            evidence_uri: Some("ci://build".into()),
        }])
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        assert!(run
            .submit_review(review("supervisor-a", SupervisorVerdict::Approve))
            .unwrap()
            .is_none());
        let decision = run
            .submit_review(review("supervisor-b", SupervisorVerdict::Approve))
            .unwrap()
            .unwrap();
        assert_eq!(decision.outcome, SupervisionOutcome::Accepted);
        assert_eq!(run.reviews.len(), REQUIRED_SUPERVISOR_COUNT);
    }

    #[test]
    fn quick_level_keeps_one_worker_but_requires_the_two_agent_supervisor_debate() {
        let mut run =
            SupervisorRun::new(Uuid::new_v4(), "Quick".into(), "Simple task".into()).unwrap();
        run.assignment_level = Some(TaskLevel::Quick);
        run.status = SupervisorRunStatus::ReadyForWorkers;
        run.submit_worker_result(WorkerResult {
            worker_id: "worker-a".into(),
            summary: "Done".into(),
            artifact_ids: vec!["artifact-1".into()],
        })
        .unwrap();
        run.record_checks(vec![DeterministicCheck {
            id: "format".into(),
            passed: true,
            evidence_uri: Some("check://format".into()),
        }])
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        assert!(run
            .submit_review(review_for_check(
                "supervisor-a",
                SupervisorVerdict::Approve,
                "format"
            ))
            .unwrap()
            .is_none());
        let decision = run
            .submit_review(review_for_check(
                "supervisor-b",
                SupervisorVerdict::Approve,
                "format",
            ))
            .unwrap()
            .unwrap();
        assert_eq!(decision.outcome, SupervisionOutcome::Accepted);
        assert_eq!(run.reviews.len(), REQUIRED_SUPERVISOR_COUNT);
    }

    #[test]
    fn quick_level_requests_repair_when_deterministic_checks_fail_even_after_debate() {
        let mut run =
            SupervisorRun::new(Uuid::new_v4(), "Quick".into(), "Simple task".into()).unwrap();
        run.assignment_level = Some(TaskLevel::Quick);
        run.status = SupervisorRunStatus::ReadyForWorkers;
        run.submit_worker_result(WorkerResult {
            worker_id: "worker-a".into(),
            summary: "Done".into(),
            artifact_ids: vec!["artifact-1".into()],
        })
        .unwrap();
        run.record_checks(vec![DeterministicCheck {
            id: "format".into(),
            passed: false,
            evidence_uri: None,
        }])
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        run.submit_review(review_for_check(
            "supervisor-a",
            SupervisorVerdict::Approve,
            "format",
        ))
        .unwrap();
        let decision = run
            .submit_review(review_for_check(
                "supervisor-b",
                SupervisorVerdict::Approve,
                "format",
            ))
            .unwrap()
            .unwrap();
        assert_eq!(decision.outcome, SupervisionOutcome::RepairRequired);
    }

    #[test]
    fn two_supervisor_debate_turns_are_checkpointed_once_per_round() {
        let mut run =
            SupervisorRun::new(Uuid::new_v4(), "Debate".into(), "Review the result".into())
                .unwrap();
        run.assignment_level = Some(TaskLevel::Normal);
        run.status = SupervisorRunStatus::AwaitingReviews;
        let make_turn = |round, supervisor_id: &str| SupervisorDebateTurn {
            round,
            supervisor_id: supervisor_id.into(),
            model_id: Uuid::new_v4(),
            response: format!("Round {round} assessment from {supervisor_id}"),
            created_at: Utc::now(),
        };
        run.record_supervisor_debate_turn(make_turn(1, "supervisor-a"))
            .unwrap();
        assert!(run
            .record_supervisor_debate_turn(make_turn(1, "supervisor-a"))
            .is_err());
        run.record_supervisor_debate_turn(make_turn(1, "supervisor-b"))
            .unwrap();
        run.record_supervisor_debate_turn(make_turn(2, "supervisor-a"))
            .unwrap();
        run.record_supervisor_debate_turn(make_turn(2, "supervisor-b"))
            .unwrap();
        assert_eq!(run.supervisor_debate.len(), 4);
        assert_eq!(
            run.supervisor_debate
                .iter()
                .filter(|turn| turn.round == 1)
                .count(),
            2
        );
        assert_eq!(
            run.supervisor_debate
                .iter()
                .filter(|turn| turn.round == 2)
                .count(),
            2
        );
    }

    #[test]
    fn checklist_requires_independent_agreement() {
        let first = ChecklistProposal {
            writer_id: "writer-a".into(),
            items: vec![item("auth", true), item("docs", true)],
        };
        let second = ChecklistProposal {
            writer_id: "writer-b".into(),
            items: vec![item("auth", true), item("docs", false), item("tests", true)],
        };
        let merged = merge_checklists(&first, &second).unwrap();

        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].key, "auth");
        assert_eq!(merged[0].priority, ChecklistPriority::Required);
        assert_eq!(merged[1].key, "docs");
        assert_eq!(merged[1].priority, ChecklistPriority::Optional);
        assert_eq!(merged[2].key, "tests");
        assert_eq!(merged[2].priority, ChecklistPriority::Optional);
    }

    #[test]
    fn checklist_merge_is_independent_of_writer_order() {
        let first = ChecklistProposal {
            writer_id: "writer-a".into(),
            items: vec![item("alpha", true)],
        };
        let second = ChecklistProposal {
            writer_id: "writer-b".into(),
            items: vec![item("beta", true)],
        };
        assert_eq!(
            merge_checklists(&first, &second).unwrap(),
            merge_checklists(&second, &first).unwrap()
        );
    }

    #[test]
    fn duplicate_keys_in_one_proposal_are_rejected() {
        let proposal = ChecklistProposal {
            writer_id: "writer-a".into(),
            items: vec![item("same", true), item("same", false)],
        };
        let other = ChecklistProposal {
            writer_id: "writer-b".into(),
            items: vec![],
        };
        assert_eq!(
            merge_checklists(&proposal, &other),
            Err(SupervisorError::DuplicateChecklistKey("same".into()))
        );
    }

    #[test]
    fn exactly_two_independent_workers_must_return_artifacts() {
        let results = vec![
            WorkerResult {
                worker_id: "worker-a".into(),
                summary: "Backend change.".into(),
                artifact_ids: vec!["artifact-a".into()],
            },
            WorkerResult {
                worker_id: "worker-b".into(),
                summary: "Frontend change.".into(),
                artifact_ids: vec!["artifact-b".into()],
            },
        ];
        assert_eq!(validate_worker_results(&results), Ok(()));
        assert_eq!(
            validate_worker_results(&results[..1]),
            Err(SupervisorError::InvalidWorkerCount)
        );
    }

    #[test]
    fn duplicate_worker_identity_is_rejected() {
        let results = vec![
            WorkerResult {
                worker_id: "worker-a".into(),
                summary: "First.".into(),
                artifact_ids: vec!["artifact-a".into()],
            },
            WorkerResult {
                worker_id: "worker-a".into(),
                summary: "Second.".into(),
                artifact_ids: vec!["artifact-b".into()],
            },
        ];
        assert_eq!(
            validate_worker_results(&results),
            Err(SupervisorError::InvalidWorkerIdentity)
        );
    }

    #[test]
    fn two_approvals_and_passing_checks_accept() {
        let checks = vec![DeterministicCheck {
            id: "build".into(),
            passed: true,
            evidence_uri: Some("ci://run/123".into()),
        }];
        let reviews = vec![
            review("supervisor-a", SupervisorVerdict::Approve),
            review("supervisor-b", SupervisorVerdict::Approve),
        ];
        let decision = evaluate_supervision(&checks, &reviews, 0).unwrap();
        assert_eq!(decision.outcome, SupervisionOutcome::Accepted);
    }

    #[test]
    fn failed_check_requests_two_repairs_then_fails_closed() {
        let checks = vec![DeterministicCheck {
            id: "build".into(),
            passed: false,
            evidence_uri: Some("ci://run/456".into()),
        }];
        let reviews = vec![
            review("supervisor-a", SupervisorVerdict::Approve),
            review("supervisor-b", SupervisorVerdict::Approve),
        ];
        assert_eq!(
            evaluate_supervision(&checks, &reviews, 0).unwrap().outcome,
            SupervisionOutcome::RepairRequired
        );
        assert_eq!(
            evaluate_supervision(&checks, &reviews, 1).unwrap().outcome,
            SupervisionOutcome::RepairRequired
        );
        assert_eq!(
            evaluate_supervision(&checks, &reviews, 2).unwrap().outcome,
            SupervisionOutcome::Failed
        );
    }

    #[test]
    fn review_without_evidence_is_rejected() {
        let checks = vec![DeterministicCheck {
            id: "build".into(),
            passed: true,
            evidence_uri: None,
        }];
        let mut invalid = review("supervisor-a", SupervisorVerdict::Approve);
        invalid.evidence.clear();
        assert_eq!(
            evaluate_supervision(
                &checks,
                &[invalid, review("supervisor-b", SupervisorVerdict::Approve)],
                0
            ),
            Err(SupervisorError::MissingEvidence {
                supervisor_id: "supervisor-a".into()
            })
        );
    }

    fn specialist_verdict_run() -> (SupervisorRun, Uuid, Uuid) {
        let mut run = SupervisorRun::new(
            Uuid::new_v4(),
            "Ecommerce".into(),
            "Build an ecommerce site".into(),
        )
        .unwrap();
        let node_id = Uuid::new_v4();
        let artifact_id = Uuid::new_v4();
        run.status = SupervisorRunStatus::AwaitingReviews;
        run.planned_nodes = vec![crate::task_graph::PlannerTaskNode {
            id: node_id,
            key: "backend".into(),
            objective: "Build API".into(),
            role: crate::task_graph::TaskRole::Coder,
            specialist_role: crate::task_graph::SpecialistRole::Backend,
            deliverable: Some(crate::task_graph::Deliverable {
                key: "api".into(),
                summary: "API".into(),
                acceptance_criteria: vec![
                    "Routes are authenticated".into(),
                    "Errors use the shared shape".into(),
                ],
                owner_role: crate::task_graph::SpecialistRole::Backend,
            }),
            required_skills: vec![],
            min_context_tokens: None,
            privacy: crate::task_graph::TaskPrivacy::Private,
            recommended_model: None,
            dependencies: BTreeSet::new(),
            ordering_only: BTreeSet::new(),
            dependency_edges: Vec::new(),
        }];
        run.worker_results = vec![WorkerResult {
            worker_id: node_id.to_string(),
            summary: "API output".into(),
            artifact_ids: vec![artifact_id.to_string()],
        }];
        run.deterministic_checks = vec![DeterministicCheck {
            id: "artifact-exists".into(),
            passed: true,
            evidence_uri: Some(format!("axon://artifact/{artifact_id}")),
        }];
        (run, node_id, artifact_id)
    }

    fn specialist_supervisor_review(id: &str, verdict: SupervisorVerdict) -> SupervisorReview {
        SupervisorReview {
            supervisor_id: id.into(),
            verdict,
            evidence: vec![EvidenceReference {
                check_id: "artifact-exists".into(),
                source: "axon://artifact-verifier".into(),
                observation:
                    "The independent deliverable and deterministic evidence were reviewed.".into(),
            }],
        }
    }

    fn specialist_verdict(
        node_id: Uuid,
        artifact_id: Uuid,
        status: CriterionVerdictStatus,
    ) -> Vec<DeliverableVerdict> {
        vec![DeliverableVerdict {
            node_id,
            deliverable_key: "api".into(),
            artifact_id: artifact_id.to_string(),
            criteria: vec![
                CriterionVerdict {
                    criterion: "Routes are authenticated".into(),
                    status,
                    evidence: vec![EvidenceReference {
                        check_id: "criterion".into(),
                        source: format!("axon://artifact/{artifact_id}"),
                        observation: "The artifact contains route authentication evidence.".into(),
                    }],
                },
                CriterionVerdict {
                    criterion: "Errors use the shared shape".into(),
                    status: CriterionVerdictStatus::Met,
                    evidence: vec![EvidenceReference {
                        check_id: "criterion".into(),
                        source: format!("axon://artifact/{artifact_id}"),
                        observation: "The artifact documents the shared error shape.".into(),
                    }],
                },
            ],
        }]
    }

    #[test]
    fn a_partial_deliverable_failure_targets_only_that_node_for_repair() {
        let (mut run, node_id, artifact_id) = specialist_verdict_run();
        run.record_deliverable_verdicts(
            specialist_verdict(node_id, artifact_id, CriterionVerdictStatus::NotMet),
            true,
        )
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        assert!(run
            .submit_review(specialist_supervisor_review(
                "supervisor-a",
                SupervisorVerdict::Approve
            ))
            .unwrap()
            .is_none());
        let decision = run
            .submit_review(specialist_supervisor_review(
                "supervisor-b",
                SupervisorVerdict::Approve,
            ))
            .unwrap()
            .unwrap();
        assert_eq!(decision.outcome, SupervisionOutcome::RepairRequired);
        assert_eq!(run.repair_target_node_ids, vec![node_id]);
        assert!(decision
            .reasons
            .iter()
            .any(|reason| reason.contains("Routes are authenticated")));
    }

    #[test]
    fn missing_deliverable_verdict_never_passes() {
        let (mut run, _, _) = specialist_verdict_run();
        assert!(run.record_deliverable_verdicts(Vec::new(), true).is_err());
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        assert!(run.decision.is_none());
    }

    #[test]
    fn unverifiable_criteria_at_repair_cap_require_human_review() {
        let (mut run, node_id, artifact_id) = specialist_verdict_run();
        run.repair_rounds_used = MAX_REPAIR_ROUNDS;
        run.record_deliverable_verdicts(
            specialist_verdict(node_id, artifact_id, CriterionVerdictStatus::Unverifiable),
            true,
        )
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        run.submit_review(specialist_supervisor_review(
            "supervisor-a",
            SupervisorVerdict::Approve,
        ))
        .unwrap();
        let decision = run
            .submit_review(specialist_supervisor_review(
                "supervisor-b",
                SupervisorVerdict::Approve,
            ))
            .unwrap()
            .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::NeedsHuman);
        assert!(run
            .needs_human_report
            .as_deref()
            .is_some_and(|report| report.contains("Human review required")));
        assert_eq!(decision.outcome, SupervisionOutcome::Failed);
    }

    #[test]
    fn every_met_criterion_and_deterministic_check_still_requires_planner_approval() {
        let (mut run, node_id, artifact_id) = specialist_verdict_run();
        let planner_id = Uuid::new_v4();
        run.planner_model_id = Some(planner_id);
        run.record_deliverable_verdicts(
            specialist_verdict(node_id, artifact_id, CriterionVerdictStatus::Met),
            true,
        )
        .unwrap();
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        run.submit_review(specialist_supervisor_review(
            "supervisor-a",
            SupervisorVerdict::Approve,
        ))
        .unwrap();
        let decision = run
            .submit_review(specialist_supervisor_review(
                "supervisor-b",
                SupervisorVerdict::Approve,
            ))
            .unwrap()
            .unwrap();
        assert_eq!(decision.outcome, SupervisionOutcome::Accepted);
        assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
        assert!(run.record_planner_final_approval(planner_id, true, "All deliverables integrate and satisfy the original request.").is_ok());
        assert_eq!(run.status, SupervisorRunStatus::Accepted);
        assert!(run.planner_final_approval.as_ref().is_some_and(|approval| approval.approved));
    }

    #[test]
    fn planner_rejection_reopens_all_nodes_for_bounded_repair() {
        let (mut run, node_id, artifact_id) = specialist_verdict_run();
        let planner_id = Uuid::new_v4();
        run.planner_model_id = Some(planner_id);
        run.record_deliverable_verdicts(
            specialist_verdict(node_id, artifact_id, CriterionVerdictStatus::Met),
            true,
        ).unwrap();
        run.submit_review(specialist_supervisor_review("supervisor-a", SupervisorVerdict::Approve)).unwrap();
        run.submit_review(specialist_supervisor_review("supervisor-b", SupervisorVerdict::Approve)).unwrap();
        run.record_planner_final_approval(planner_id, false, "The API and UI disagree on the response schema.").unwrap();
        assert_eq!(run.status, SupervisorRunStatus::RepairRequired);
        assert_eq!(run.repair_target_node_ids, vec![node_id]);
        assert!(run.decision.as_ref().is_some_and(|decision| decision.outcome == SupervisionOutcome::RepairRequired));
        run.start_repair().unwrap();
        assert!(run.planner_final_approval.is_none());
    }
}

#[cfg(test)]
mod retrieval_trace_tests {
    use super::*;

    fn trace(stage: &str) -> RetrievalTrace {
        RetrievalTrace {
            node_id: None,
            agent_id: Uuid::new_v4(),
            stage: stage.into(),
            query_hash: RetrievalTrace::hash_query("build checkout"),
            sources: vec![RetrievalTraceSource {
                kind: "chat_history".into(),
                id: "c1".into(),
                weight_milli: 500,
            }],
            links_followed: 1,
            budget_chars: 6_000,
            used_chars: 120,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn query_hash_is_stable_short_and_hides_the_text() {
        let first = RetrievalTrace::hash_query("build checkout");
        assert_eq!(first, RetrievalTrace::hash_query("build checkout"));
        assert_ne!(first, RetrievalTrace::hash_query("build login"));
        assert_eq!(first.len(), 16);
        assert!(!first.contains("checkout"));
    }

    #[test]
    fn trace_log_is_capped_and_drops_the_oldest_first() {
        let mut run = SupervisorRun::new(Uuid::new_v4(), "T".into(), "O".into()).unwrap();
        for index in 0..(MAX_RETRIEVAL_TRACES + 5) {
            run.record_retrieval_trace(trace(&format!("stage-{index}")));
        }
        assert_eq!(run.retrieval_traces.len(), MAX_RETRIEVAL_TRACES);
        assert_eq!(run.retrieval_traces[0].stage, "stage-5");
    }
}

#[cfg(test)]
mod change_request_tests {
    use super::*;
    use crate::task_graph::PlannerTaskNode;

    fn run_with_edge() -> (SupervisorRun, Uuid, Uuid) {
        let mut run = SupervisorRun::new(Uuid::new_v4(), "T".into(), "O".into()).unwrap();
        let backend = PlannerTaskNode::new("api", "Build API");
        let mut frontend = PlannerTaskNode::new("web", "Build UI");
        frontend.dependencies.insert(backend.id);
        let (b, f) = (backend.id, frontend.id);
        run.planned_nodes = vec![backend, frontend];
        (run, f, b)
    }

    #[test]
    fn downstream_node_can_only_ask_its_own_upstream_dependency() {
        let (mut run, frontend, backend) = run_with_edge();
        assert!(run
            .open_change_request(frontend, backend, "  orders endpoint lacks sku  ")
            .is_ok());
        assert_eq!(run.change_requests[0].reason, "orders endpoint lacks sku");
        // Reverse direction, unknown nodes and empty reasons are rejected.
        assert_eq!(
            run.open_change_request(backend, frontend, "x"),
            Err(SupervisorError::InvalidChangeRequest)
        );
        assert_eq!(
            run.open_change_request(frontend, Uuid::new_v4(), "x"),
            Err(SupervisorError::InvalidChangeRequest)
        );
        assert_eq!(
            run.open_change_request(frontend, backend, "   "),
            Err(SupervisorError::InvalidChangeRequest)
        );
    }

    #[test]
    fn requests_are_capped_per_edge_and_per_run_and_reasons_are_clipped() {
        let (mut run, frontend, backend) = run_with_edge();
        run.open_change_request(frontend, backend, &"x".repeat(5_000))
            .unwrap();
        assert_eq!(
            run.change_requests[0].reason.chars().count(),
            MAX_CHANGE_REQUEST_REASON_CHARS
        );
        run.open_change_request(frontend, backend, "second")
            .unwrap();
        assert_eq!(
            run.open_change_request(frontend, backend, "third"),
            Err(SupervisorError::ChangeRequestLimit)
        );

        // Run-wide cap across several edges.
        let mut run = SupervisorRun::new(Uuid::new_v4(), "T".into(), "O".into()).unwrap();
        let upstream = PlannerTaskNode::new("base", "Base");
        let mut consumers = Vec::new();
        for index in 0..4 {
            let mut node = PlannerTaskNode::new(format!("c{index}"), "Consumer");
            node.dependencies.insert(upstream.id);
            consumers.push(node);
        }
        let up = upstream.id;
        let ids: Vec<Uuid> = consumers.iter().map(|node| node.id).collect();
        run.planned_nodes = std::iter::once(upstream).chain(consumers).collect();
        for id in ids.iter().take(3) {
            run.open_change_request(*id, up, "a").unwrap();
            run.open_change_request(*id, up, "b").unwrap();
        }
        assert_eq!(run.change_requests.len(), MAX_CHANGE_REQUESTS_PER_RUN);
        assert_eq!(
            run.open_change_request(ids[3], up, "c"),
            Err(SupervisorError::ChangeRequestLimit)
        );
    }
}

#[cfg(test)]
mod planning_supervisor_debate_tests {
    use super::*;

    fn turn(round: u8, supervisor_id: &str, model_id: Uuid) -> SupervisorDebateTurn {
        SupervisorDebateTurn {
            round,
            supervisor_id: supervisor_id.to_owned(),
            model_id,
            response: "VERDICT: APPROVE\\nEvidence-based assessment.".to_owned(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn planning_contract_requires_two_supervisors_in_both_rounds() {
        let mut run = SupervisorRun::new(
            Uuid::new_v4(),
            "Plan".to_owned(),
            "Build a validated task graph".to_owned(),
        ).unwrap();
        run.status = SupervisorRunStatus::Discussing;
        run.planned_nodes.push(crate::task_graph::PlannerTaskNode::new(
            "api",
            "Implement the API",
        ));
        let first_model = Uuid::new_v4();
        let second_model = Uuid::new_v4();

        assert!(run.record_planning_supervisor_debate_turn(turn(1, "supervisor-one", first_model)).is_ok());
        assert!(run.record_planning_supervisor_debate_turn(turn(1, "supervisor-one", first_model)).is_err());
        assert!(run.approve_planning_contract().is_err());
        assert!(run.record_planning_supervisor_debate_turn(turn(1, "supervisor-two", second_model)).is_ok());
        assert!(run.record_planning_supervisor_debate_turn(turn(2, "supervisor-one", first_model)).is_ok());
        assert!(run.record_planning_supervisor_debate_turn(turn(2, "supervisor-two", second_model)).is_ok());
        assert!(run.approve_planning_contract().is_ok());
        assert!(run.planning_contract_approved);
    }

    #[test]
    fn planning_debate_cannot_be_recorded_before_a_valid_plan() {
        let mut run = SupervisorRun::new(
            Uuid::new_v4(),
            "Plan".to_owned(),
            "Build a validated task graph".to_owned(),
        ).unwrap();
        run.status = SupervisorRunStatus::Discussing;
        assert!(run.record_planning_supervisor_debate_turn(
            turn(1, "supervisor-one", Uuid::new_v4())
        ).is_err());
    }
}

