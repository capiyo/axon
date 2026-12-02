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
            }).unwrap();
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

#[test]
fn supervisor_run_advances_only_after_each_independent_stage() {
    let mut run = SupervisorRun::new(
        Uuid::new_v4(),
        "Implement supervisor".into(),
        "Complete the requested implementation with evidence.".into(),
    )
    .unwrap();

    run.submit_checklist(proposal("writer-a")).unwrap();
    assert_eq!(run.status, SupervisorRunStatus::CollectingChecklists);
    run.submit_checklist(proposal("writer-b")).unwrap();
    assert_eq!(run.status, SupervisorRunStatus::Discussing);
    finish_discussion(&mut run);
    assert_eq!(run.status, SupervisorRunStatus::ReadyForWorkers);

    run.submit_worker_result(worker("worker-a", "artifact-a"))
        .unwrap();
    assert_eq!(run.status, SupervisorRunStatus::WorkersRunning);
    run.submit_worker_result(worker("worker-b", "artifact-b"))
        .unwrap();
    assert_eq!(run.status, SupervisorRunStatus::AwaitingChecks);

    run.record_checks(checks(true)).unwrap();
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
    ).unwrap();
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
        1, frontend_id, SpecialistRole::Frontend, frontend_model, "cookie"
    )).unwrap();
    run.submit_discussion_proposal(proposal_for(
        1, backend_id, SpecialistRole::Backend, backend_model, "bearer"
    )).unwrap();
    assert_eq!(run.discussion_round, 2);
    assert!(run.contract.is_none());
    assert!(run.contract_draft.as_ref().unwrap().open_conflicts.contains(&"auth_model".into()));

    run.submit_discussion_proposal(proposal_for(
        2, frontend_id, SpecialistRole::Frontend, frontend_model, "cookie"
    )).unwrap();
    run.submit_discussion_proposal(proposal_for(
        2, backend_id, SpecialistRole::Backend, backend_model, "bearer"
    )).unwrap();
    assert_eq!(run.discussion_round, 2);
    assert!(run.contract.is_none());

    let third_round = proposal_for(
        3, frontend_id, SpecialistRole::Frontend, frontend_model, "cookie"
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
            round, frontend_id, SpecialistRole::Frontend, frontend_model, "cookie"
        )).unwrap();
        run.submit_discussion_proposal(proposal_for(
            round, backend_id, SpecialistRole::Backend, backend_model, "bearer"
        )).unwrap();
    }
    let resolution = |arbiter| ContractResolution {
        conflict_key: "auth_model".into(),
        resolution: "Use bearer tokens for the API and secure session cookies for browser refresh.".into(),
        decided_by_model_id: arbiter,
        rationale: "This preserves API interoperability while keeping browser refresh credentials out of JavaScript.".into(),
    };
    assert_eq!(
        run.resolve_contract_conflicts(frontend_model, vec![resolution(frontend_model)]).unwrap_err(),
        crate::supervisor::SupervisorError::ArbiterMustBeIndependent
    );

    let arbiter = Uuid::new_v4();
    run.resolve_contract_conflicts(arbiter, vec![resolution(arbiter)]).unwrap();
    let contract = run.contract.as_ref().unwrap();
    assert_eq!(contract.version, 1);
    assert!(contract.open_conflicts.is_empty());
    assert_eq!(contract.resolutions[0].decided_by_model_id, arbiter);
    assert!(contract.resolutions[0].rationale.contains("interoperability"));
    assert_eq!(run.status, SupervisorRunStatus::ReadyForWorkers);
}

#[test]
fn workers_cannot_start_without_a_contract() {
    let mut run = run_to_discussing();
    run.set_planned_nodes(vec![planned_node("backend", SpecialistRole::Backend)]).unwrap();
    run.status = SupervisorRunStatus::ReadyForWorkers;
    assert_eq!(
        run.submit_worker_result(worker("worker-a", "artifact-a")).unwrap_err(),
        crate::supervisor::SupervisorError::MissingContract
    );
}

#[test]
fn installed_contract_cannot_be_replaced_after_workers_start() {
    let mut run = run_to_discussing();
    finish_discussion(&mut run);
    let original = run.contract.clone().unwrap();
    run.submit_worker_result(worker("worker-a", "artifact-a")).unwrap();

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

