use crate::supervisor::{
    ChecklistItem, ChecklistProposal, ContractResolution, DeterministicCheck, DiscussionProposal,
    EvidenceReference, ProviderCallFailure, ProviderCallStage, ProviderFailureKind,
    SupervisionOutcome, SupervisorReview, SupervisorRun, SupervisorRunStatus, SupervisorVerdict,
    WorkerResult,
};
use crate::task_graph::{Deliverable, PlannerTaskNode, SpecialistRole};
use uuid::Uuid;

fn proposal(writer_id: &str) -> ChecklistProposal {
    ChecklistProposal {
        writer_id: writer_id.into(),
        items: vec![ChecklistItem {
            key: "build".into(),
            summary: "Build the application".into(),
            acceptance_criteria: vec!["The production build passes".into()],
            required: true,
        }],
    }
}

fn finish_discussion(run: &mut SupervisorRun) {
    let mut nodes = Vec::new();
    for key in ["build-a", "build-b"] {
        let mut node = PlannerTaskNode::new(key, format!("Build {key}"));
        node.specialist_role = SpecialistRole::Generic;
        node.deliverable = Some(Deliverable {
            key: key.into(),
            summary: format!("Working {key} deliverable"),
            acceptance_criteria: vec![format!("{key} builds and starts")],
            owner_role: SpecialistRole::Generic,
        });
        nodes.push(node);
    }
    let node_ids = nodes.iter().map(|node| node.id).collect::<Vec<_>>();
    run.set_planned_nodes(nodes).unwrap();
    assert_eq!(run.status, SupervisorRunStatus::Discussing);
    let model_ids = [Uuid::new_v4(), Uuid::new_v4()];
    for round in 1..=2 {
        for (index, node_id) in node_ids.iter().enumerate() {
            run.submit_discussion_proposal(DiscussionProposal {
                round,
                node_id: *node_id,
                specialist_role: SpecialistRole::Generic,
                model_id: model_ids[index],
                interfaces_exposed: vec![format!("interface-{index}")],
                interfaces_needed: Vec::new(),
                endpoints: Vec::new(),
                data_schema: Vec::new(),
                auth_model: Some("bearer".into()),
                naming_conventions: vec!["snake_case".into()],
                assumptions: vec!["The API is versioned".into()],
                conflicts: Vec::new(),
            })
            .unwrap();
        }
    }
    assert!(run.contract.is_some());
}

fn worker(worker_id: &str, artifact_id: &str) -> WorkerResult {
    WorkerResult {
        worker_id: worker_id.into(),
        summary: format!("{worker_id} completed its assigned work."),
        artifact_ids: vec![artifact_id.into()],
    }
}

fn review(supervisor_id: &str, verdict: SupervisorVerdict) -> SupervisorReview {
    SupervisorReview {
        supervisor_id: supervisor_id.into(),
        verdict,
        evidence: vec![EvidenceReference {
            check_id: "build".into(),
            source: "ci://run/1".into(),
            observation: "The CI build completed and its result is attached.".into(),
        }],
    }
}

fn checks(passed: bool) -> Vec<DeterministicCheck> {
    vec![DeterministicCheck {
        id: "build".into(),
        passed,
        evidence_uri: Some("ci://run/1".into()),
    }]
}

fn verified_deliverables(run: &SupervisorRun) -> Vec<crate::supervisor::DeliverableVerdict> {
    run.planned_nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let deliverable = node.deliverable.as_ref().expect("planned node has a deliverable");
            let artifact_id = run.worker_results[index].artifact_ids[0].clone();
            crate::supervisor::DeliverableVerdict {
                node_id: node.id,
                deliverable_key: deliverable.key.clone(),
                artifact_id,
                criteria: deliverable
                    .acceptance_criteria
                    .iter()
                    .map(|criterion| crate::supervisor::CriterionVerdict {
                        criterion: criterion.clone(),
                        status: crate::supervisor::CriterionVerdictStatus::Met,
                        evidence: vec![EvidenceReference {
                            check_id: "build".into(),
                            source: "ci://run/1".into(),
                            observation: "The deliverable passed independent verification.".into(),
                        }],
                    })
                    .collect(),
            }
        })
        .collect()
}

#[test]
fn supervisor_run_advances_only_after_each_independent_stage() {
    let mut run = SupervisorRun::new(
        Uuid::new_v4(),
        "Implement supervisor".into(),
        "Complete the requested implementation with evidence.".into(),
    )
    .unwrap();
    run.planner_model_id = Some(Uuid::new_v4());

    run.submit_checklist(proposal("writer-a")).unwrap();
    assert_eq!(run.status, SupervisorRunStatus::CollectingChecklists);
    run.submit_checklist(proposal("writer-b")).unwrap();
    assert_eq!(run.status, SupervisorRunStatus::ReadyForWorkers);
    finish_discussion(&mut run);
    assert_eq!(run.status, SupervisorRunStatus::ReadyForWorkers);

    run.submit_worker_result(worker("worker-a", "artifact-a"))
        .unwrap();
    assert_eq!(run.status, SupervisorRunStatus::WorkersRunning);
    run.submit_worker_result(worker("worker-b", "artifact-b"))
        .unwrap();
    assert_eq!(run.status, SupervisorRunStatus::AwaitingChecks);

    run.record_checks(checks(true)).unwrap();
    run.record_deliverable_verdicts(verified_deliverables(&run), true)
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
    assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
    run.record_planner_final_approval(
        run.planner_model_id.expect("the planner is assigned"),
        true,
        "The integrated deliverables satisfy the approved task contract.",
    )
    .unwrap();
    assert_eq!(run.status, SupervisorRunStatus::Accepted);
}

#[test]
fn repair_rounds_are_bounded_and_terminal_failure_cannot_restart() {
    let mut run = SupervisorRun::new(
        Uuid::new_v4(),
        "Repair test".into(),
        "Exercise the two repair limit.".into(),
    )
    .unwrap();
    run.submit_checklist(proposal("writer-a")).unwrap();
    run.submit_checklist(proposal("writer-b")).unwrap();
    finish_discussion(&mut run);

    for round in 0..=2 {
        run.submit_worker_result(worker("worker-a", "artifact-a"))
            .unwrap();
        run.submit_worker_result(worker("worker-b", "artifact-b"))
            .unwrap();
        run.record_checks(checks(false)).unwrap();
        run.submit_review(review("supervisor-a", SupervisorVerdict::Approve))
            .unwrap();
        let decision = run
            .submit_review(review("supervisor-b", SupervisorVerdict::Approve))
            .unwrap()
            .unwrap();

        if round < 2 {
            assert_eq!(decision.outcome, SupervisionOutcome::RepairRequired);
            let previous_workers = run.worker_results.clone();
            let previous_checks = run.deterministic_checks.clone();
            run.start_repair().unwrap();
            assert_eq!(run.repair_rounds_used, round + 1);
            assert!(decision
                .reasons
                .iter()
                .all(|reason| run.repair_feedback.contains(reason)));
            assert_eq!(run.previous_worker_results, previous_workers);
            assert_eq!(run.previous_deterministic_checks, previous_checks);
            assert!(run.worker_results.is_empty());
            assert!(run.deterministic_checks.is_empty());
        } else {
            assert_eq!(decision.outcome, SupervisionOutcome::Failed);
            assert_eq!(run.status, SupervisorRunStatus::Failed);
            assert!(run.start_repair().is_err());
        }
    }
}

#[test]
fn supervisor_run_chat_origin_round_trips_and_legacy_documents_remain_readable() {
    let workspace_id = Uuid::new_v4();
    let owner_id = Uuid::new_v4();
    let chat_id = Uuid::new_v4();
    let mut run = SupervisorRun::new(
        workspace_id,
        "Session task".into(),
        "Complete the requested work from this Chat.".into(),
    )
    .unwrap();
    run.created_by = owner_id;
    run.source_chat_id = Some(chat_id);

    let encoded = serde_json::to_value(&run).unwrap();
    let restored: SupervisorRun = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(restored.created_by, owner_id);
    assert_eq!(restored.source_chat_id, Some(chat_id));

    let mut legacy = encoded;
    let object = legacy.as_object_mut().unwrap();
    object.remove("created_by");
    object.remove("source_chat_id");
    object.remove("planned_nodes");
    object.remove("discussion_round");
    object.remove("max_discussion_rounds");
    object.remove("discussion_proposals");
    object.remove("contract_draft");
    object.remove("contract");
    object.remove("contract_memory_id");
    object.remove("assignment_profile");
    object.remove("planner_model_id");
    object.remove("specialist_assignments");
    object.remove("provider_failures");
    object.remove("repair_feedback");
    object.remove("previous_worker_results");
    object.remove("previous_deterministic_checks");
    let restored_legacy: SupervisorRun = serde_json::from_value(legacy).unwrap();
    assert_eq!(restored_legacy.created_by, Uuid::nil());
    assert_eq!(restored_legacy.source_chat_id, None);
    assert!(restored_legacy.planned_nodes.is_empty());
    assert_eq!(restored_legacy.discussion_round, 0);
    assert_eq!(restored_legacy.max_discussion_rounds, 2);
    assert!(restored_legacy.discussion_proposals.is_empty());
    assert_eq!(restored_legacy.contract, None);
    assert_eq!(restored_legacy.assignment_profile, None);
    assert_eq!(restored_legacy.planner_model_id, None);
    assert!(restored_legacy.specialist_assignments.is_empty());
    assert!(restored_legacy.provider_failures.is_empty());
    assert!(restored_legacy.repair_feedback.is_empty());
    assert!(restored_legacy.previous_worker_results.is_empty());
    assert!(restored_legacy.previous_deterministic_checks.is_empty());
}

fn planned_node(key: &str, role: SpecialistRole) -> PlannerTaskNode {
    let mut node = PlannerTaskNode::new(key, format!("Implement {key}"));
    node.specialist_role = role;
    node.deliverable = Some(Deliverable {
        key: key.into(),
        summary: format!("Deliver {key}"),
        acceptance_criteria: vec![format!("{key} matches the shared contract")],
        owner_role: role,
    });
    node
}

fn proposal_for(
    round: u8,
    node_id: Uuid,
    role: SpecialistRole,
    model_id: Uuid,
    auth_model: &str,
) -> DiscussionProposal {
    DiscussionProposal {
        round,
        node_id,
        specialist_role: role,
        model_id,
        interfaces_exposed: vec![format!("{}-interface", role_name(role))],
        interfaces_needed: Vec::new(),
        endpoints: Vec::new(),
        data_schema: Vec::new(),
        auth_model: Some(auth_model.into()),
        naming_conventions: vec!["snake_case".into()],
        assumptions: Vec::new(),
        conflicts: Vec::new(),
    }
}

fn role_name(role: SpecialistRole) -> &'static str {
    match role {
        SpecialistRole::Frontend => "frontend",
        SpecialistRole::Backend => "backend",
        SpecialistRole::Design => "design",
        SpecialistRole::DatabaseSchema => "database_schema",
        SpecialistRole::Security => "security",
        SpecialistRole::Generic => "generic",
    }
}

fn run_to_discussing() -> SupervisorRun {
    let mut run = SupervisorRun::new(
        Uuid::new_v4(),
        "Contract discussion".into(),
        "Build a coordinated application.".into(),
    )
    .unwrap();
    run.submit_checklist(proposal("writer-a")).unwrap();
    run.submit_checklist(proposal("writer-b")).unwrap();
    run
}

#[test]
fn discussion_stops_at_round_cap_and_rejects_a_third_round() {
    let mut run = run_to_discussing();
    let frontend = planned_node("frontend", SpecialistRole::Frontend);
    let backend = planned_node("backend", SpecialistRole::Backend);
    let frontend_id = frontend.id;
    let backend_id = backend.id;
    run.set_planned_nodes(vec![frontend, backend]).unwrap();
    let frontend_model = Uuid::new_v4();
    let backend_model = Uuid::new_v4();

    run.submit_discussion_proposal(proposal_for(
        1,
        frontend_id,
        SpecialistRole::Frontend,
        frontend_model,
        "cookie",
    ))
    .unwrap();
    run.submit_discussion_proposal(proposal_for(
        1,
        backend_id,
        SpecialistRole::Backend,
        backend_model,
        "bearer",
    ))
    .unwrap();
    assert_eq!(run.discussion_round, 2);
    assert!(run.contract.is_none());
    assert!(run
        .contract_draft
        .as_ref()
        .unwrap()
        .open_conflicts
        .contains(&"auth_model".into()));

    run.submit_discussion_proposal(proposal_for(
        2,
        frontend_id,
        SpecialistRole::Frontend,
        frontend_model,
        "cookie",
    ))
    .unwrap();
    run.submit_discussion_proposal(proposal_for(
        2,
        backend_id,
        SpecialistRole::Backend,
        backend_model,
        "bearer",
    ))
    .unwrap();
    assert_eq!(run.discussion_round, 2);
    assert!(run.contract.is_none());

    let third_round = proposal_for(
        3,
        frontend_id,
        SpecialistRole::Frontend,
        frontend_model,
        "cookie",
    );
    assert_eq!(
        run.submit_discussion_proposal(third_round).unwrap_err(),
        crate::supervisor::SupervisorError::InvalidDiscussionProposal
    );
}

#[test]
fn remaining_contract_conflict_requires_a_distinct_arbiter_and_records_why() {
    let mut run = run_to_discussing();
    let frontend = planned_node("frontend", SpecialistRole::Frontend);
    let backend = planned_node("backend", SpecialistRole::Backend);
    let frontend_id = frontend.id;
    let backend_id = backend.id;
    run.set_planned_nodes(vec![frontend, backend]).unwrap();
    let frontend_model = Uuid::new_v4();
    let backend_model = Uuid::new_v4();

    for round in 1..=2 {
        run.submit_discussion_proposal(proposal_for(
            round,
            frontend_id,
            SpecialistRole::Frontend,
            frontend_model,
            "cookie",
        ))
        .unwrap();
        run.submit_discussion_proposal(proposal_for(
            round,
            backend_id,
            SpecialistRole::Backend,
            backend_model,
            "bearer",
        ))
        .unwrap();
    }
    let resolution = |arbiter| {
        ContractResolution {
        conflict_key: "auth_model".into(),
        resolution: "Use bearer tokens for the API and secure session cookies for browser refresh.".into(),
        decided_by_model_id: arbiter,
        rationale: "This preserves API interoperability while keeping browser refresh credentials out of JavaScript.".into(),
    }
    };
    assert_eq!(
        run.resolve_contract_conflicts(frontend_model, vec![resolution(frontend_model)])
            .unwrap_err(),
        crate::supervisor::SupervisorError::ArbiterMustBeIndependent
    );

    let arbiter = Uuid::new_v4();
    run.resolve_contract_conflicts(arbiter, vec![resolution(arbiter)])
        .unwrap();
    let contract = run.contract.as_ref().unwrap();
    assert_eq!(contract.version, 1);
    assert!(contract.open_conflicts.is_empty());
    assert_eq!(contract.resolutions[0].decided_by_model_id, arbiter);
    assert!(contract.resolutions[0]
        .rationale
        .contains("interoperability"));
    assert_eq!(run.status, SupervisorRunStatus::ReadyForWorkers);
}

#[test]
fn workers_cannot_start_without_a_contract() {
    let mut run = run_to_discussing();
    run.set_planned_nodes(vec![planned_node("backend", SpecialistRole::Backend)])
        .unwrap();
    run.status = SupervisorRunStatus::ReadyForWorkers;
    assert_eq!(
        run.submit_worker_result(worker("worker-a", "artifact-a"))
            .unwrap_err(),
        crate::supervisor::SupervisorError::MissingContract
    );
}

#[test]
fn installed_contract_cannot_be_replaced_after_workers_start() {
    let mut run = run_to_discussing();
    finish_discussion(&mut run);
    let original = run.contract.clone().unwrap();
    run.submit_worker_result(worker("worker-a", "artifact-a"))
        .unwrap();

    let mut replacement = planned_node("replacement", SpecialistRole::Generic);
    replacement.id = Uuid::new_v4();
    assert_eq!(
        run.set_planned_nodes(vec![replacement]).unwrap_err(),
        crate::supervisor::SupervisorError::InvalidDiscussionPlan
    );
    assert_eq!(run.contract.as_ref().unwrap(), &original);
}

#[test]
fn provider_failures_are_structured_and_do_not_store_prompt_text() {
    let mut run = run_to_discussing();
    run.record_provider_failure(ProviderCallFailure {
        stage: ProviderCallStage::Discussion,
        model_id: Uuid::new_v4(),
        node_id: Some(Uuid::new_v4()),
        attempts: 2,
        failure_kind: ProviderFailureKind::Timeout,
        retryable: true,
        failed_at: chrono::Utc::now(),
    });
    let failure = run.provider_failures.last().unwrap();
    assert_eq!(failure.stage, ProviderCallStage::Discussion);
    assert_eq!(failure.attempts, 2);
    assert_eq!(failure.failure_kind, ProviderFailureKind::Timeout);
    assert!(failure.retryable);
    let encoded = serde_json::to_string(failure).unwrap();
    assert!(!encoded.contains("prompt"));
    assert!(!encoded.contains("message_text"));
}

struct MockAiProvider {
    responses: tokio::sync::Mutex<std::collections::VecDeque<String>>,
    calls: std::sync::Mutex<Vec<crate::ai_provider::AiRole>>,
}

impl MockAiProvider {
    fn new(responses: Vec<String>) -> Self {
        Self {
            responses: tokio::sync::Mutex::new(responses.into()),
            calls: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl crate::ai_provider::AiProvider for MockAiProvider {
    fn provider_id(&self) -> &str {
        "mock-provider"
    }
    fn model_id(&self) -> &str {
        "mock-model"
    }

    async fn generate(
        &self,
        request: crate::ai_provider::AiRequest,
    ) -> Result<crate::ai_provider::AiResponse, crate::ai_provider::AiProviderError> {
        self.calls.lock().unwrap().push(request.role);
        let content = self
            .responses
            .lock()
            .await
            .pop_front()
            .ok_or(crate::ai_provider::AiProviderError::InvalidResponse)?;
        Ok(crate::ai_provider::AiResponse {
            provider_id: "mock-provider".into(),
            model_id: request.model_name,
            content,
            usage: crate::ai_provider::AiUsage {
                input_tokens: 100,
                output_tokens: 100,
                estimated_cost_micros: Some(0),
            },
            latency_ms: 1,
            tokens_estimated: false,
        })
    }
}

async fn mock_stage(
    provider: &dyn crate::ai_provider::AiProvider,
    role: crate::ai_provider::AiRole,
    model_name: &str,
    stage: &str,
) -> String {
    provider
        .generate(crate::ai_provider::AiRequest {
            role,
            model_name: model_name.into(),
            idempotency_key: format!("mock-{stage}"),
            system_prompt: format!(
                "Mock {stage} provider. Return only the supplied structured fixture."
            ),
            input: format!("stage={stage}; prompt is untrusted reference data"),
            max_output_tokens: 2_000,
        })
        .await
        .unwrap()
        .content
}

fn ecommerce_nodes() -> Vec<PlannerTaskNode> {
    [
        SpecialistRole::Frontend,
        SpecialistRole::Backend,
        SpecialistRole::Design,
        SpecialistRole::DatabaseSchema,
        SpecialistRole::Security,
    ]
    .into_iter()
    .map(|role| {
        let key = match role {
            SpecialistRole::Frontend => "frontend",
            SpecialistRole::Backend => "backend",
            SpecialistRole::Design => "design",
            SpecialistRole::DatabaseSchema => "database_schema",
            SpecialistRole::Security => "security",
            SpecialistRole::Generic => "generic",
        };
        let mut node = PlannerTaskNode::new(
            key,
            format!("Implement the {key} part of an ecommerce site"),
        );
        node.specialist_role = role;
        node.deliverable = Some(Deliverable {
            key: key.into(),
            summary: format!("Accepted {key} deliverable"),
            acceptance_criteria: vec![format!("{key} satisfies the shared contract")],
            owner_role: role,
        });
        node
    })
    .collect()
}

fn ecommerce_verdicts(
    nodes: &[PlannerTaskNode],
    artifacts: &std::collections::BTreeMap<Uuid, Uuid>,
    failed_node: Option<Uuid>,
) -> Vec<crate::supervisor::DeliverableVerdict> {
    nodes
        .iter()
        .map(|node| {
            let deliverable = node.deliverable.as_ref().unwrap();
            let artifact_id = artifacts[&node.id];
            crate::supervisor::DeliverableVerdict {
                node_id: node.id,
                deliverable_key: deliverable.key.clone(),
                artifact_id: artifact_id.to_string(),
                criteria: deliverable
                    .acceptance_criteria
                    .iter()
                    .map(|criterion| crate::supervisor::CriterionVerdict {
                        criterion: criterion.clone(),
                        status: if Some(node.id) == failed_node {
                            crate::supervisor::CriterionVerdictStatus::NotMet
                        } else {
                            crate::supervisor::CriterionVerdictStatus::Met
                        },
                        evidence: vec![EvidenceReference {
                            check_id: "artifact".into(),
                            source: format!("mock-artifact://{artifact_id}"),
                            observation: "The mock checker cites the exact artifact under review."
                                .into(),
                        }],
                    })
                    .collect(),
            }
        })
        .collect()
}

fn submit_mock_supervisor_debate(
    run: &mut SupervisorRun,
    first_verdict: crate::supervisor::SupervisorVerdict,
    second_verdict: crate::supervisor::SupervisorVerdict,
) {
    use crate::supervisor::{EvidenceReference, SupervisorDebateTurn, SupervisorReview};
    let supervisors = [
        ("supervisor-a", Uuid::new_v4()),
        ("supervisor-b", Uuid::new_v4()),
    ];
    for round in 1..=2 {
        for (supervisor_id, model_id) in supervisors {
            let response = if round == 1 {
                format!("{supervisor_id} independently reviewed the artifact and checks.")
            } else {
                format!(
                    "{supervisor_id} challenged the peer's assessment and reconciled the evidence."
                )
            };
            run.record_supervisor_debate_turn(SupervisorDebateTurn {
                round,
                supervisor_id: supervisor_id.into(),
                model_id,
                response,
                created_at: chrono::Utc::now(),
            })
            .unwrap();
        }
    }
    let check_id = run.deterministic_checks.first().unwrap().id.clone();
    let mut final_decision = None;
    for ((supervisor_id, _), verdict) in
        supervisors.into_iter().zip([first_verdict, second_verdict])
    {
        final_decision = run.submit_review(SupervisorReview {
            supervisor_id: supervisor_id.into(),
            verdict,
            evidence: vec![EvidenceReference {
                check_id: check_id.clone(),
                source: format!("mock-supervisor://{supervisor_id}"),
                observation:
                    "Reviewed the peer challenge, deliverable verifier and deterministic evidence."
                        .into(),
            }],
        })
        .unwrap()
        .or(final_decision);
    }
    if final_decision.is_some_and(|decision| decision.outcome == SupervisionOutcome::Accepted) {
        run.record_planner_final_approval(
            run.planner_model_id.expect("the planner is assigned"),
            true,
            "The planner approved the integrated deliverables after supervisor review.",
        )
        .unwrap();
    }
}

#[tokio::test]
async fn ecommerce_flow_mock_providers_discuss_repair_and_store_linked_memory() {
    use crate::ai_provider::AiRole;
    use crate::memory_store::MemoryLinkKind;
    use crate::supervisor::{CriterionVerdictStatus, DeliverableVerdict};

    let mut run = SupervisorRun::new(
        Uuid::new_v4(),
        "Ecommerce website".into(),
        "I need an ecommerce site".into(),
    )
    .unwrap();
    let source_chat_id = Uuid::new_v4();
    run.source_chat_id = Some(source_chat_id);
    run.planner_model_id = Some(Uuid::new_v4());
    let nodes = ecommerce_nodes();
    let node_ids = nodes.iter().map(|node| node.id).collect::<Vec<_>>();
    let worker_models = node_ids.iter().map(|_| Uuid::new_v4()).collect::<Vec<_>>();
    let checker_model_id = Uuid::new_v4();
    run.checker_model_id = Some(checker_model_id);
    run.specialist_assignments = nodes
        .iter()
        .zip(worker_models.iter())
        .map(|(node, model_id)| crate::supervisor::SpecialistAssignment {
            node_id: node.id,
            specialist_role: node.specialist_role,
            model_id: *model_id,
            provider_id: Uuid::new_v4(),
            selection: String::new(),
        })
        .collect();

    let mut responses = Vec::new();
    responses.push(serde_json::to_string(&nodes).unwrap());
    for round in 1..=2 {
        for (index, node) in nodes.iter().enumerate() {
            responses.push(
                serde_json::to_string(&proposal_for(
                    round,
                    node.id,
                    node.specialist_role,
                    worker_models[index],
                    "bearer",
                ))
                .unwrap(),
            );
        }
    }
    let first_artifacts = nodes
        .iter()
        .map(|node| (node.id, Uuid::new_v4()))
        .collect::<std::collections::BTreeMap<_, _>>();
    for node in &nodes {
        responses.push(
            serde_json::to_string(&worker(
                &node.id.to_string(),
                &first_artifacts[&node.id].to_string(),
            ))
            .unwrap(),
        );
    }
    let failed_node = nodes
        .iter()
        .find(|node| node.specialist_role == SpecialistRole::Backend)
        .unwrap()
        .id;
    responses.push(
        serde_json::to_string(&ecommerce_verdicts(
            &nodes,
            &first_artifacts,
            Some(failed_node),
        ))
        .unwrap(),
    );

    let repaired_artifact = Uuid::new_v4();
    responses.push(
        serde_json::to_string(&worker(
            &failed_node.to_string(),
            &repaired_artifact.to_string(),
        ))
        .unwrap(),
    );
    let mut final_artifacts = first_artifacts.clone();
    final_artifacts.insert(failed_node, repaired_artifact);
    responses
        .push(serde_json::to_string(&ecommerce_verdicts(&nodes, &final_artifacts, None)).unwrap());

    let provider = MockAiProvider::new(responses);
    let planner_json = mock_stage(
        &provider,
        AiRole::ChecklistWriter,
        "planner-model",
        "planner",
    )
    .await;
    let planned_nodes: Vec<PlannerTaskNode> = serde_json::from_str(&planner_json).unwrap();
    assert_eq!(planned_nodes.len(), 5);
    assert_eq!(
        planned_nodes
            .iter()
            .map(|node| node.specialist_role)
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from([
            SpecialistRole::Frontend,
            SpecialistRole::Backend,
            SpecialistRole::Design,
            SpecialistRole::DatabaseSchema,
            SpecialistRole::Security,
        ])
    );

    run.submit_checklist(proposal("planner-checklist-a"))
        .unwrap();
    run.submit_checklist(proposal("planner-checklist-b"))
        .unwrap();
    run.set_planned_nodes(planned_nodes.clone()).unwrap();
    for _round in 1..=2 {
        for (index, _node) in planned_nodes.iter().enumerate() {
            let raw = mock_stage(
                &provider,
                AiRole::Worker,
                &format!("worker-{index}"),
                "discussion",
            )
            .await;
            let discussion: DiscussionProposal = serde_json::from_str(&raw).unwrap();
            run.submit_discussion_proposal(discussion).unwrap();
        }
    }
    assert!(
        run.contract.is_some(),
        "workers must not begin until the shared contract is installed"
    );
    assert_eq!(run.discussion_round, 2);

    let mut graph =
        crate::task_graph::TaskGraph::from_planner(run.id, planned_nodes.clone()).unwrap();
    let mut worker_artifacts = std::collections::BTreeMap::new();
    for (index, node) in planned_nodes.iter().enumerate() {
        let raw = mock_stage(
            &provider,
            AiRole::Worker,
            &format!("worker-{index}"),
            "worker",
        )
        .await;
        let result: WorkerResult = serde_json::from_str(&raw).unwrap();
        let artifact_id = Uuid::parse_str(&result.artifact_ids[0]).unwrap();
        worker_artifacts.insert(node.id, artifact_id);
        run.submit_worker_result(result).unwrap();
        graph.mark_running(node.id).unwrap();
        graph.mark_succeeded(node.id, vec![artifact_id]).unwrap();
    }
    run.record_checks(checks(true)).unwrap();
    let checker_json = mock_stage(
        &provider,
        AiRole::Supervisor,
        "independent-checker",
        "checker-first-pass",
    )
    .await;
    let first_verdicts: Vec<DeliverableVerdict> = serde_json::from_str(&checker_json).unwrap();
    run.record_deliverable_verdicts(first_verdicts, true)
        .unwrap();
    assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
    submit_mock_supervisor_debate(
        &mut run,
        crate::supervisor::SupervisorVerdict::Approve,
        crate::supervisor::SupervisorVerdict::RequestChanges,
    );
    assert_eq!(run.status, SupervisorRunStatus::RepairRequired);
    assert_eq!(run.repair_target_node_ids, vec![failed_node]);
    assert_eq!(run.supervisor_debate.len(), 4);

    let previous_artifact = worker_artifacts[&failed_node];
    run.start_repair().unwrap();
    graph
        .begin_repair(1, &std::collections::BTreeSet::from([failed_node]))
        .unwrap();
    assert_eq!(
        graph.nodes[&failed_node].state,
        crate::task_graph::NodeState::Pending
    );
    assert!(graph
        .nodes
        .values()
        .filter(|node| node.id != failed_node)
        .all(|node| node.state == crate::task_graph::NodeState::Succeeded));

    let repair_json = mock_stage(&provider, AiRole::Worker, "backend-worker", "repair").await;
    let repaired_result: WorkerResult = serde_json::from_str(&repair_json).unwrap();
    let repaired_id = Uuid::parse_str(&repaired_result.artifact_ids[0]).unwrap();
    run.submit_worker_result(repaired_result).unwrap();
    graph.mark_running(failed_node).unwrap();
    graph
        .mark_succeeded(failed_node, vec![repaired_id])
        .unwrap();
    run.record_checks(checks(true)).unwrap();
    let final_json = mock_stage(
        &provider,
        AiRole::Supervisor,
        "independent-checker",
        "checker-final-pass",
    )
    .await;
    let final_verdicts: Vec<DeliverableVerdict> = serde_json::from_str(&final_json).unwrap();
    assert!(final_verdicts
        .iter()
        .flat_map(|item| &item.criteria)
        .all(|criterion| criterion.status == CriterionVerdictStatus::Met));
    run.record_deliverable_verdicts(final_verdicts.clone(), true)
        .unwrap();
    assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
    submit_mock_supervisor_debate(
        &mut run,
        crate::supervisor::SupervisorVerdict::Approve,
        crate::supervisor::SupervisorVerdict::Approve,
    );
    assert_eq!(run.status, SupervisorRunStatus::Accepted);
    assert_eq!(run.supervisor_debate.len(), 4);
    assert!(graph.is_complete());

    // A deterministic in-memory sink mirrors the production immutable memory
    // documents and unique relationship key. Only accepted worker artifacts
    // are shared; the failed pre-repair artifact remains outside shared memory.
    let mut memory_documents = std::collections::BTreeMap::<Uuid, String>::new();
    memory_documents.insert(run.id, run.objective.clone());
    memory_documents.insert(
        run.contract.as_ref().unwrap().id,
        serde_json::to_string(run.contract.as_ref().unwrap()).unwrap(),
    );
    for result in &run.worker_results {
        for artifact_id in &result.artifact_ids {
            let id = Uuid::parse_str(artifact_id).unwrap();
            memory_documents.insert(id, result.summary.clone());
        }
    }
    let verdict_memory_id = Uuid::new_v4();
    memory_documents.insert(
        verdict_memory_id,
        serde_json::to_string(&final_verdicts).unwrap(),
    );
    assert_eq!(memory_documents.len(), 8);
    assert!(!memory_documents.contains_key(&previous_artifact));

    let contract_id = run.contract.as_ref().unwrap().id;
    let mut links = std::collections::BTreeSet::<(Uuid, Uuid, String)>::new();
    let mut upsert = |from: Uuid, to: Uuid, kind: MemoryLinkKind| {
        links.insert((from, to, format!("{kind:?}")));
    };
    upsert(run.id, source_chat_id, MemoryLinkKind::DerivedFrom);
    upsert(contract_id, run.id, MemoryLinkKind::ContractOf);
    for result in &run.worker_results {
        for artifact_id in &result.artifact_ids {
            upsert(
                Uuid::parse_str(artifact_id).unwrap(),
                contract_id,
                MemoryLinkKind::DeliverableOf,
            );
        }
    }
    upsert(repaired_id, previous_artifact, MemoryLinkKind::RepairOf);
    assert_eq!(links.len(), 8);
    assert!(links.contains(&(repaired_id, previous_artifact, "RepairOf".into())));
    let roles = provider.calls.lock().unwrap();
    assert_eq!(
        roles
            .iter()
            .filter(|role| **role == AiRole::Supervisor)
            .count(),
        2
    );
}
