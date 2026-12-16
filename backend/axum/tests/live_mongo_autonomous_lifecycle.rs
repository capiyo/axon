use chrono::Utc;
use future_api::{
    audit::AuditEvent,
    chat_memory::{ChatMemoryStore, CreateMessage},
    AppState,
    memory_documents::{MemoryDocument, MemoryDocumentRepository, MongoMemoryDocumentRepository},
    mongo_backend::MongoBackend,
    models::{Artifact, ArtifactKind},
    storage::{
        mongo_entities::MongoEntityRepository, EntityKind, StorageMutation, StoredEntity,
    },
    supervisor::{
        ChecklistItem, ChecklistProposal, CriterionVerdict, CriterionVerdictStatus,
        DeliverableVerdict, DiscussionProposal, EvidenceReference, SupervisorDebateTurn,
        SupervisorReview, SupervisorRun, SupervisorRunStatus, SupervisorVerdict, WorkerResult,
    },
    task_graph::{Deliverable, PlannerTaskNode, SpecialistRole},
    task_graph_store::MongoTaskGraphStore,
};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[path = "support/live_mongo.rs"]
mod live_mongo_test_support;

async fn checkpoint(
    repository: &MongoEntityRepository,
    run: &SupervisorRun,
    related_entities: Vec<StoredEntity>,
) {
    repository.apply(StorageMutation {
        entity: StoredEntity::SupervisorRun(run.clone()),
        related_entities,
        audit: AuditEvent::attributed(
            "deterministic-lifecycle-test-provider",
            Some(run.workspace_id),
            "supervisor_run.test_checkpoint",
            "supervisor_run",
            run.id.to_string(),
            json!({
                "status": run.status,
                "version": run.version,
                "geometry_completed": run.geometry_completed,
                "repair_rounds_used": run.repair_rounds_used
            }),
        ),
    }).await.expect("MongoDB lifecycle checkpoint must persist");
}

fn artifact(
    workspace_id: Uuid,
    run_id: Uuid,
    node_id: Uuid,
    attempt_number: u8,
    content: &str,
) -> Artifact {
    Artifact {
        id: Uuid::new_v4(),
        workspace_id,
        title: format!("Deterministic specialist output — attempt {attempt_number}"),
        content: content.to_owned(),
        source_agent_id: Some(Uuid::new_v4()),
        captured_at: Utc::now(),
        run_id,
        node_id,
        provider_id: "deterministic-test-provider".into(),
        model_id: "deterministic-test-model-v1".into(),
        attempt_number,
        input_tokens: 120,
        output_tokens: 80,
        kind: ArtifactKind::Output,
        verdict_passed: None,
    }
}

fn deliverable_verdict(node: &PlannerTaskNode, artifact_id: Uuid, met: bool) -> DeliverableVerdict {
    let deliverable = node.deliverable.as_ref().expect("test node has deliverable");
    DeliverableVerdict {
        node_id: node.id,
        deliverable_key: deliverable.key.clone(),
        artifact_id: artifact_id.to_string(),
        criteria: deliverable.acceptance_criteria.iter().map(|criterion| CriterionVerdict {
            criterion: criterion.clone(),
            status: if met { CriterionVerdictStatus::Met } else { CriterionVerdictStatus::NotMet },
            evidence: vec![EvidenceReference {
                check_id: "deterministic-checks".into(),
                source: format!("mongo-test-artifact://{artifact_id}"),
                observation: if met {
                    "The independent fixture verifier inspected the persisted corrected artifact.".into()
                } else {
                    "The independent fixture verifier found the acceptance criterion unsatisfied.".into()
                },
            }],
        }).collect(),
    }
}

fn planning_debate(run: &mut SupervisorRun, supervisors: &[(String, Uuid)]) {
    for round in 1..=2 {
        for (supervisor_id, model_id) in supervisors {
            run.record_planning_supervisor_debate_turn(SupervisorDebateTurn {
                round,
                supervisor_id: supervisor_id.clone(),
                model_id: *model_id,
                response: format!(
                    "{supervisor_id} independently reviewed the geometry, plan, dependencies and privacy constraints in round {round}."
                ),
                created_at: Utc::now(),
            }).unwrap();
        }
    }
}

fn final_debate(run: &mut SupervisorRun, supervisors: &[(String, Uuid)]) {
    for round in 1..=2 {
        for (supervisor_id, model_id) in supervisors {
            run.record_supervisor_debate_turn(SupervisorDebateTurn {
                round,
                supervisor_id: supervisor_id.clone(),
                model_id: *model_id,
                response: format!(
                    "{supervisor_id} challenged and independently reviewed the artifact evidence in round {round}."
                ),
                created_at: Utc::now(),
            }).unwrap();
        }
    }
}

fn review(
    supervisor_id: &str,
    verdict: SupervisorVerdict,
) -> SupervisorReview {
    SupervisorReview {
        supervisor_id: supervisor_id.to_owned(),
        verdict,
        evidence: vec![EvidenceReference {
            check_id: "deterministic-checks".into(),
            source: format!("mongo-test-review://{supervisor_id}"),
            observation: "Review references the persisted deterministic test evidence.".into(),
        }],
    }
}

#[tokio::test]
async fn live_mongo_autonomous_lifecycle_survives_restart_and_repairs_to_acceptance() {
    let Some(uri) = live_mongo_test_support::mongo_uri(
        "live_mongo_autonomous_lifecycle_survives_restart_and_repairs_to_acceptance",
    ) else {
        return;
    };

    let database = format!("future_lifecycle_{}", Uuid::new_v4().simple());
    let backend = MongoBackend::connect(
        &uri,
        &database,
        Duration::from_secs(10),
        Duration::from_secs(5),
        20,
    ).await.expect("live MongoDB must connect");
    let repository = MongoEntityRepository::new(backend.clone());
    let graph_store = MongoTaskGraphStore::new(backend.clone())
        .await.expect("MongoDB task graph store must initialize");

    let workspace_id = Uuid::new_v4();
    let owner_id = Uuid::new_v4();
    let chat_id = Uuid::new_v4();
    let message_id = Uuid::new_v4();
    let supervisors = vec![
        ("supervisor-alpha".to_owned(), Uuid::new_v4()),
        ("supervisor-beta".to_owned(), Uuid::new_v4()),
    ];
    assert_ne!(supervisors[0].1, supervisors[1].1);

    // Artifact writes must share the task-graph fence, not merely be followed
    // by a fenced graph checkpoint. A worker whose lease was taken over must
    // be unable to persist a late deliverable or its audit event.
    let fence_run_id = Uuid::new_v4();
    let fence_node = PlannerTaskNode::new("fence-test", "Persist a fenced test artifact");
    let fence_graph = future_api::task_graph::TaskGraph::from_planner(
        fence_run_id, vec![fence_node.clone()],
    ).expect("fence test graph must validate");
    graph_store.save(&fence_graph).await.expect("fence test graph must persist");
    let first_owner = Uuid::new_v4();
    let first_token = graph_store.claim_run_lease(
        fence_run_id, first_owner, Duration::from_secs(30),
    ).await.expect("first artifact lease must be claimable")
        .expect("first artifact lease must be acquired");
    let first_output = artifact(
        workspace_id, fence_run_id, fence_node.id, 1, "first fenced output",
    );
    let first_event = AuditEvent::attributed(
        "deterministic-fenced-provider",
        Some(workspace_id),
        "supervisor.specialist_deliverable_saved",
        "artifact",
        first_output.id.to_string(),
        json!({"run_id": fence_run_id, "node_id": fence_node.id}),
    );
    let (first_id, first_audit) = repository.persist_supervisor_artifact_fenced(
        first_output.clone(), first_token, first_event,
    ).await.expect("current lease must be allowed to persist an artifact");
    assert_eq!(first_id, first_output.id);
    assert!(first_audit.is_some(), "artifact audit must commit with its output");

    assert!(graph_store.release_run_lease(fence_run_id, first_owner, first_token)
        .await.expect("first lease release must succeed"));
    let second_owner = Uuid::new_v4();
    let second_token = graph_store.claim_run_lease(
        fence_run_id, second_owner, Duration::from_secs(30),
    ).await.expect("replacement artifact lease must be claimable")
        .expect("replacement artifact lease must be acquired");
    assert!(second_token > first_token, "fencing token must increase on takeover");
    let stale_output = artifact(
        workspace_id, fence_run_id, fence_node.id, 2, "stale output must never persist",
    );
    let stale_event = AuditEvent::attributed(
        "stale-deterministic-provider",
        Some(workspace_id),
        "supervisor.specialist_deliverable_saved",
        "artifact",
        stale_output.id.to_string(),
        json!({"run_id": fence_run_id, "node_id": fence_node.id}),
    );
    let stale_result = repository.persist_supervisor_artifact_fenced(
        stale_output.clone(), first_token, stale_event,
    ).await;
    assert!(matches!(
        stale_result,
        Err(future_api::storage::mongo_entities::MongoEntityError::StaleFencingToken)
    ), "a previous lease holder must not persist output after takeover");
    let fenced_history = repository.list_entities(EntityKind::Artifact, Some(workspace_id), Some(20))
        .await.expect("fenced artifact history must be readable");
    assert!(fenced_history.iter().any(|entity| matches!(
        entity, StoredEntity::Artifact(item) if item.id == first_output.id
    )));
    assert!(!fenced_history.iter().any(|entity| matches!(
        entity, StoredEntity::Artifact(item) if item.id == stale_output.id
    )), "stale artifact must not appear in MongoDB");
    // Accepted deliverable memory copies in base.rs must use the same
    // transaction-level fence as their source artifact. A stale lease cannot
    // append a late accepted-memory version either.
    let memory_repository = MongoMemoryDocumentRepository::from_backend(
        backend.clone(), "fenced_memory_documents",
    ).await.expect("fenced memory document repository must initialize");
    let now = Utc::now();
    let mut accepted_memory = MemoryDocument {
        memory_id: Uuid::new_v4(),
        workspace_id,
        project_id: None,
        task_id: Some(fence_run_id),
        owner_id: None,
        scope: "task_shared".into(),
        document_type: "supervisor_accepted_deliverable".into(),
        version: 1,
        title: "Fenced accepted deliverable".into(),
        content: "Persisted only under the current run lease.".into(),
        content_format: "text/plain".into(),
        tags: vec!["supervisor".into(), "accepted_deliverable".into()],
        source: fence_run_id.to_string(),
        source_kind: "supervisor_accepted_deliverable".into(),
        source_event_sequence: 1,
        created_at: now,
        updated_at: now,
        content_hash: String::new(),
        key_metadata: json!({}),
        value_payload: json!({}),
        qkv_version: "qoin-test-v1".into(),
        qoin_vector_version: Some("qoin-test-v1".into()),
        status: "ready".into(),
        retention_policy: Some("task_lifecycle".into()),
    };
    accepted_memory.content_hash = accepted_memory.calculate_content_hash();
    memory_repository.put_version_fenced(
        accepted_memory.clone(), fence_run_id, second_token,
    ).await.expect("current lease must persist accepted deliverable memory");
    let mut stale_memory = accepted_memory.clone();
    stale_memory.memory_id = Uuid::new_v4();
    stale_memory.title = "Stale accepted deliverable".into();
    stale_memory.content = "This must be rejected after lease takeover.".into();
    stale_memory.content_hash = stale_memory.calculate_content_hash();
    let stale_memory_result = memory_repository.put_version_fenced(
        stale_memory.clone(), fence_run_id, first_token,
    ).await;
    assert!(matches!(
        stale_memory_result,
        Err(future_api::memory_documents::MemoryDocumentError::StaleFencingToken)
    ), "accepted deliverable memory writes must reject stale fencing tokens");
    assert!(memory_repository.get_version(stale_memory.memory_id, 1).await
        .expect("stale memory lookup must succeed").is_none());

    assert!(graph_store.release_run_lease(fence_run_id, second_owner, second_token)
        .await.expect("replacement lease release must succeed"));

    // Expiry, not only explicit release, must make an interrupted MongoDB
    // graph recoverable after process loss. Recovery requeues running nodes,
    // preserves the fencing sequence, and rejects the expired owner.
    let expired_run_id = Uuid::new_v4();
    let expired_node = PlannerTaskNode::new("expired-lease", "Recover an expired worker lease");
    let mut expired_graph = future_api::task_graph::TaskGraph::from_planner(
        expired_run_id, vec![expired_node.clone()],
    ).expect("expired lease graph must validate");
    expired_graph.mark_running(expired_node.id)
        .expect("test worker node must enter the running state");
    graph_store.save(&expired_graph).await
        .expect("running graph must persist before simulated process loss");
    let first_expired_owner = Uuid::new_v4();
    let second_expired_owner = Uuid::new_v4();
    let (first_claim, second_claim) = tokio::join!(
        graph_store.claim_run_lease(
            expired_run_id, first_expired_owner, Duration::from_millis(250),
        ),
        graph_store.claim_run_lease(
            expired_run_id, second_expired_owner, Duration::from_millis(250),
        ),
    );
    let (expired_owner, expired_token) = match (
        first_claim.expect("first concurrent lease claim must complete"),
        second_claim.expect("second concurrent lease claim must complete"),
    ) {
        (Some(token), None) => (first_expired_owner, token),
        (None, Some(token)) => (second_expired_owner, token),
        (first, second) => panic!(
            "exactly one concurrent worker may claim a run lease; got {first:?} and {second:?}"
        ),
    };
    assert_eq!(expired_token, 1, "only one fencing-token increment may win the concurrent claim");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!graph_store.renew_run_lease(
        expired_run_id, expired_owner, expired_token, Duration::from_secs(30),
    ).await.expect("expired lease renewal must be evaluated"),
        "an expired owner must not renew its lease");
    assert_eq!(
        graph_store.recover_interrupted().await
            .expect("expired graph recovery must complete"),
        1,
        "recovery must requeue the interrupted running node"
    );
    let recovered_graph = graph_store.load(expired_run_id).await
        .expect("recovered graph must be readable")
        .expect("recovered graph must remain durable");
    assert_eq!(
        recovered_graph.nodes.get(&expired_node.id).expect("recovered node must exist").state,
        future_api::task_graph::NodeState::Pending,
        "expired running work must be requeued without losing the graph"
    );
    let recovered_owner = Uuid::new_v4();
    let recovered_token = graph_store.claim_run_lease(
        expired_run_id, recovered_owner, Duration::from_secs(30),
    ).await.expect("replacement owner must claim the recovered graph")
        .expect("expired graph must be claimable by a replacement owner");
    assert!(recovered_token > expired_token,
        "lease expiry and recovery must preserve monotonically increasing fencing tokens");
    assert!(!graph_store.save_fenced(&expired_graph, expired_owner, expired_token).await
        .expect("stale graph checkpoint must be evaluated"),
        "the expired process must not overwrite the recovered graph after takeover");
    assert!(graph_store.release_run_lease(expired_run_id, recovered_owner, recovered_token).await
        .expect("replacement recovery lease must release"));

    let mut run = SupervisorRun::new(
        workspace_id,
        "Mongo-backed lifecycle".into(),
        "Build, independently verify and repair a deterministic deliverable".into(),
    ).unwrap();
    run.created_by = owner_id;
    run.source_chat_id = Some(chat_id);
    run.planner_model_id = Some(Uuid::new_v4());
    run.source_message_id = Some(message_id);
    run.assignment_level = Some(future_api::model_registry::TaskLevel::Normal);
    checkpoint(&repository, &run, vec![]).await;

    // Geometry is recorded before planner activity.
    run.geometry_completed = true;
    run.record_retrieval_trace(future_api::supervisor::RetrievalTrace {
        node_id: None,
        agent_id: supervisors[0].1,
        stage: "initial_geometry".into(),
        query_hash: future_api::supervisor::RetrievalTrace::hash_query("lifecycle objective"),
        sources: vec![],
        links_followed: 0,
        budget_chars: 6_000,
        used_chars: 0,
        created_at: Utc::now(),
    });
    run.submit_checklist(ChecklistProposal {
        writer_id: "deterministic-planner".into(),
        items: vec![ChecklistItem {
            key: "deliverable".into(),
            summary: "Produce one testable deliverable".into(),
            acceptance_criteria: vec!["output meets the acceptance criterion".into()],
            required: true,
        }],
    }).unwrap();

    let mut node = PlannerTaskNode::new("deliverable", "Produce a deterministic deliverable");
    node.specialist_role = SpecialistRole::Generic;
    node.deliverable = Some(Deliverable {
        key: "deliverable".into(),
        summary: "Verified deterministic output".into(),
        acceptance_criteria: vec!["output meets the acceptance criterion".into()],
        owner_role: SpecialistRole::Generic,
    });
    run.set_planned_nodes(vec![node.clone()]).unwrap();
    planning_debate(&mut run, &supervisors);
    run.approve_planning_contract().unwrap();
    assert_eq!(
        run.planning_supervisor_debate.iter().map(|turn| turn.supervisor_id.as_str()).collect::<std::collections::BTreeSet<_>>().len(),
        2,
        "the planning debate must use exactly two distinct supervisor identities"
    );
    checkpoint(&repository, &run, vec![]).await;

    // Deterministic specialist discussion completes both rounds and installs
    // the immutable contract before any worker result is accepted.
    for round in 1..=2 {
        run.submit_discussion_proposal(DiscussionProposal {
            round,
            node_id: node.id,
            specialist_role: SpecialistRole::Generic,
            model_id: Uuid::new_v4(),
            interfaces_exposed: vec![],
            interfaces_needed: vec![],
            endpoints: vec![],
            data_schema: vec![],
            auth_model: None,
            naming_conventions: vec![],
            assumptions: vec![],
            conflicts: vec![],
        }).unwrap();
    }
    assert!(run.contract.is_some());
    assert_eq!(run.status, SupervisorRunStatus::ReadyForWorkers);
    checkpoint(&repository, &run, vec![]).await;

    // First attempt persists a real Artifact entity and is independently
    // rejected by criterion-level evidence.
    let first_artifact = artifact(
        workspace_id, run.id, node.id, 1,
        "The first output intentionally omits the required behavior.",
    );
    run.submit_worker_result(WorkerResult {
        worker_id: node.id.to_string(),
        summary: "First specialist attempt".into(),
        artifact_ids: vec![first_artifact.id.to_string()],
    }).unwrap();
    checkpoint(&repository, &run, vec![StoredEntity::Artifact(first_artifact.clone())]).await;
    run.record_checks(vec![future_api::supervisor::DeterministicCheck {
        id: "deterministic-checks".into(),
        passed: true,
        evidence_uri: Some(format!("mongo-test-check://{}", first_artifact.id)),
    }]).unwrap();
    run.record_deliverable_verdicts(
        vec![deliverable_verdict(&node, first_artifact.id, false)],
        true,
    ).unwrap();
    checkpoint(&repository, &run, vec![]).await;

    // Simulate process death: discard all in-memory run state and reload the
    // last checkpoint and its persisted artifact from MongoDB.
    drop(repository);
    let repository = Arc::new(MongoEntityRepository::new(backend.clone()));
    let recovery_state = AppState::default()
        .with_mongo_entity_repository(Some(repository.clone()))
        .await
        .expect("API state must hydrate nonterminal runs from MongoDB after restart");
    let restored = recovery_state.supervisor_runs.read().await.get(&run.id)
        .cloned().expect("nonterminal run must be restored into the startup state");
    run = restored;
    assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
    assert_eq!(run.repair_target_node_ids, vec![node.id]);
    let persisted_artifacts = repository.list_entities(EntityKind::Artifact, Some(workspace_id), Some(20))
        .await.expect("artifact history must survive restart");
    assert!(persisted_artifacts.iter().any(|entity| matches!(
        entity,
        StoredEntity::Artifact(saved) if saved.id == first_artifact.id && saved.run_id == run.id
    )));

    final_debate(&mut run, &supervisors);
    run.submit_review(review("supervisor-alpha", SupervisorVerdict::Approve)).unwrap();
    let decision = run.submit_review(review("supervisor-beta", SupervisorVerdict::RequestChanges))
        .unwrap().expect("both supervisors must submit before a verdict");
    assert_eq!(decision.outcome, future_api::supervisor::SupervisionOutcome::RepairRequired);
    checkpoint(&repository, &run, vec![]).await;

    // Repair only the failed node, retain the previous attempt and verify again.
    run.start_repair().unwrap();
    let repaired_artifact = artifact(
        workspace_id, run.id, node.id, 2,
        "The corrected output now satisfies the required behavior.",
    );
    run.submit_worker_result(WorkerResult {
        worker_id: node.id.to_string(),
        summary: "Corrected specialist output".into(),
        artifact_ids: vec![repaired_artifact.id.to_string()],
    }).unwrap();
    checkpoint(&repository, &run, vec![StoredEntity::Artifact(repaired_artifact.clone())]).await;
    run.record_checks(vec![future_api::supervisor::DeterministicCheck {
        id: "deterministic-checks".into(),
        passed: true,
        evidence_uri: Some(format!("mongo-test-check://{}", repaired_artifact.id)),
    }]).unwrap();
    run.record_deliverable_verdicts(
        vec![deliverable_verdict(&node, repaired_artifact.id, true)],
        true,
    ).unwrap();
    final_debate(&mut run, &supervisors);
    run.submit_review(review("supervisor-alpha", SupervisorVerdict::Approve)).unwrap();
    let decision = run.submit_review(review("supervisor-beta", SupervisorVerdict::Approve))
        .unwrap().expect("final supervisor acceptance requires both independent reviews");
    assert_eq!(decision.outcome, future_api::supervisor::SupervisionOutcome::Accepted);
    assert_eq!(run.status, SupervisorRunStatus::AwaitingReviews);
    run.record_planner_final_approval(
        run.planner_model_id.expect("the planner is assigned"),
        true,
        "The planner approved the repaired deliverable after independent verification and debate.",
    ).unwrap();
    assert_eq!(run.status, SupervisorRunStatus::Accepted);
    checkpoint(&repository, &run, vec![]).await;

    let restored_final = repository.list_entities(EntityKind::SupervisorRun, Some(workspace_id), Some(20))
        .await.expect("accepted run must be persisted")
        .into_iter()
        .find_map(|entity| match entity {
            StoredEntity::SupervisorRun(saved) if saved.id == run.id => Some(saved),
            _ => None,
        }).expect("accepted run must reload");
    assert_eq!(restored_final.status, SupervisorRunStatus::Accepted);
    assert_eq!(restored_final.repair_rounds_used, 1);
    assert_eq!(restored_final.previous_worker_results.len(), 1);
    assert!(restored_final.geometry_completed);
    assert!(restored_final.contract.is_some());
    assert_eq!(restored_final.planning_supervisor_debate.len(), 4);
    assert_eq!(restored_final.supervisor_debate.len(), 4);
    assert!(restored_final.planner_final_approval.as_ref().is_some_and(|approval| approval.approved));
    assert_eq!(restored_final.worker_results.len(), 1);
    assert_eq!(restored_final.worker_results[0].artifact_ids, vec![repaired_artifact.id.to_string()]);

    // Exercise the same Mongo-backed state hydration used by API startup,
    // not just a raw collection read.
    let startup_state = AppState::default()
        .with_mongo_entity_repository(Some(repository.clone()))
        .await
        .expect("API state must hydrate its durable supervisor runs");
    let startup_run = startup_state.supervisor_runs.read().await.get(&run.id)
        .cloned().expect("startup recovery must restore the persisted run into AppState");
    assert_eq!(startup_run.status, SupervisorRunStatus::Accepted);

    // The originating message is also the durable autonomous-intake outbox.
    // Simulate a transient failure, make the retry due, and verify recovery
    // re-discovers the same message without creating a second outbox record.
    let chat_store = ChatMemoryStore::new(backend.clone());
    chat_store.ensure_supervisor_memory_indexes().await
        .expect("chat memory indexes must be available");
    let intake_owner = Uuid::new_v4();
    let intake_chat = chat_store.create_chat(
        workspace_id, intake_owner, &format!("human:{intake_owner}"), "Intake recovery test".into(),
    ).await.expect("intake test Session must be persisted");
    let intake_message = chat_store.append_message(
        workspace_id,
        intake_chat.id,
        &format!("human:{intake_owner}"),
        CreateMessage {
            role: "user".into(),
            content: "Build a deterministic recovery test for this Session".into(),
            answered_by: None,
            client_message_id: None,
        },
    ).await.expect("user message must persist").expect("owner must access the Session");
    let pending = chat_store.list_pending_supervisor_intakes(10).await
        .expect("pending intake scan must succeed");
    assert!(pending.iter().any(|item| item.message_id == intake_message.id));
    chat_store.record_supervisor_intake_result(
        intake_message.id, false, true, Some("503"), 1,
    ).await.expect("transient failure must schedule a retry");
    backend.update_one(
        "chat_messages",
        mongodb::bson::doc! { "id": intake_message.id.to_string() },
        mongodb::bson::doc! { "$set": {
            "supervisor_intake_next_attempt_at": (Utc::now() - chrono::Duration::seconds(1)).to_rfc3339()
        }},
        false,
    ).await.expect("test retry deadline must be advanced");
    let retried = chat_store.list_pending_supervisor_intakes(10).await
        .expect("due retry must be recoverable");
    assert!(retried.iter().any(|item| item.message_id == intake_message.id && item.attempts == 1));
    chat_store.record_supervisor_intake_result(
        intake_message.id, true, false, None, 2,
    ).await.expect("successful run creation must acknowledge the intake");
    let remaining = chat_store.list_pending_supervisor_intakes(10).await
        .expect("completed intake scan must succeed");
    assert!(!remaining.iter().any(|item| item.message_id == intake_message.id));

    let blocked_message = chat_store.append_message(
        workspace_id,
        intake_chat.id,
        &format!("human:{intake_owner}"),
        CreateMessage {
            role: "user".into(),
            content: "A request requiring a revoked workspace permission".into(),
            answered_by: None,
            client_message_id: None,
        },
    ).await.expect("second user message must persist").expect("owner must access the Session");
    backend.update_one(
        "chat_messages",
        mongodb::bson::doc! { "id": blocked_message.id.to_string() },
        mongodb::bson::doc! { "$unset": { "supervisor_intake_status": "", "supervisor_intake_next_attempt_at": "" } },
        false,
    ).await.expect("legacy message outbox fields must be removed");
    let legacy_pending = chat_store.list_pending_supervisor_intakes(10).await
        .expect("recent legacy message must be discovered by intake backfill");
    assert!(legacy_pending.iter().any(|item| item.message_id == blocked_message.id));
    chat_store.record_supervisor_intake_result(
        blocked_message.id, false, false, Some("403"), 1,
    ).await.expect("permanent authorization failure must be quarantined");
    let pending_after_block = chat_store.list_pending_supervisor_intakes(10).await
        .expect("blocked intake scan must succeed");
    assert!(!pending_after_block.iter().any(|item| item.message_id == blocked_message.id));

    backend.database().drop(None).await.expect("test database cleanup must succeed");
}
