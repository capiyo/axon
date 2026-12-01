use crate::supervisor::{
    ChecklistItem, ChecklistProposal, DeterministicCheck, EvidenceReference, SupervisionOutcome,
    SupervisorReview, SupervisorRun, SupervisorRunStatus, SupervisorVerdict, WorkerResult,
};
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
    object.remove("repair_feedback");
    object.remove("previous_worker_results");
    object.remove("previous_deterministic_checks");
    let restored_legacy: SupervisorRun = serde_json::from_value(legacy).unwrap();
    assert_eq!(restored_legacy.created_by, Uuid::nil());
    assert_eq!(restored_legacy.source_chat_id, None);
    assert!(restored_legacy.repair_feedback.is_empty());
    assert!(restored_legacy.previous_worker_results.is_empty());
    assert!(restored_legacy.previous_deterministic_checks.is_empty());
}
