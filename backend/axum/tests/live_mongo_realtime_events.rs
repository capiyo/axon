use future_api::{
    mongo_backend::MongoBackend,
    realtime::RealtimeEvent,
    realtime_store::MongoRealtimeEventStore,
};
use futures_util::future::join_all;
use serde_json::json;
use std::collections::BTreeSet;
use std::time::Duration;
use uuid::Uuid;

#[path = "support/live_mongo.rs"]
mod live_mongo_test_support;

#[tokio::test]
async fn live_mongo_session_event_replay_is_idempotent_ordered_and_private() {
    let Some(uri) = live_mongo_test_support::mongo_uri(
        "live_mongo_session_event_replay_is_idempotent_ordered_and_private",
    ) else {
        return;
    };

    let database = format!("future_realtime_{}", Uuid::new_v4().simple());
    let backend = MongoBackend::connect(
        &uri,
        &database,
        Duration::from_secs(10),
        Duration::from_secs(5),
        20,
    ).await.expect("MongoDB must connect");
    let store = MongoRealtimeEventStore::new(backend.clone());
    store.ensure_indexes().await.expect("durable event indexes must be created");

    let workspace_id = Uuid::new_v4();
    let foreign_workspace_id = Uuid::new_v4();
    let user_a = Uuid::new_v4();
    let user_b = Uuid::new_v4();
    let session_a = Uuid::new_v4();
    let session_b = Uuid::new_v4();

    let private_a = RealtimeEvent::new_for_user(
        workspace_id,
        Some(session_a),
        user_a,
        "supervisor.run.updated",
        json!({"status":"workers_running"}),
    );
    let first_sequence = store.append(&private_a).await.unwrap();
    let replayed_sequence = store.append(&private_a).await.unwrap();
    assert_eq!(first_sequence, replayed_sequence, "event retry must be idempotent");

    let private_b = RealtimeEvent::new_for_user(
        workspace_id,
        Some(session_b),
        user_b,
        "supervisor.run.updated",
        json!({"status":"accepted"}),
    );
    let second_sequence = store.append(&private_b).await.unwrap();

    let workspace_event = RealtimeEvent::new(
        workspace_id,
        None,
        "workspace.activity",
        json!({"kind":"member_activity"}),
    );
    let third_sequence = store.append(&workspace_event).await.unwrap();

    let concurrent_events = (0..24).map(|index| RealtimeEvent::new_for_user(
        workspace_id,
        Some(session_b),
        user_b,
        "supervisor.run.updated",
        json!({"concurrent_index":index}),
    )).collect::<Vec<_>>();
    let concurrent_sequences = join_all(
        concurrent_events.iter().map(|event| store.append(event))
    ).await.into_iter().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(
        concurrent_sequences.iter().copied().collect::<BTreeSet<_>>().len(),
        concurrent_events.len(),
        "concurrent Session publishers must receive unique workspace sequence numbers"
    );

    let foreign_event = RealtimeEvent::new_for_user(
        foreign_workspace_id,
        Some(session_a),
        user_a,
        "supervisor.run.updated",
        json!({"status":"accepted"}),
    );
    store.append(&foreign_event).await.unwrap();

    assert!(first_sequence < second_sequence && second_sequence < third_sequence);

    // Simulate an API process restart: a fresh store instance must replay the
    // same durable cursor and preserve duplicate-event idempotency.
    drop(store);
    let store = MongoRealtimeEventStore::new(backend.clone());
    store.ensure_indexes().await.unwrap();
    assert_eq!(store.append(&private_a).await.unwrap(), first_sequence);

    let user_a_workspace_events = store.list(
        workspace_id, None, user_a, 0, 100,
    ).await.unwrap();
    let user_a_ids = user_a_workspace_events.iter().map(|event| event.id.as_str()).collect::<Vec<_>>();
    assert_eq!(user_a_ids, vec![private_a.id.as_str(), workspace_event.id.as_str()]);
    assert!(user_a_workspace_events.windows(2).all(|pair| {
        pair[0].sequence.unwrap() < pair[1].sequence.unwrap()
    }));
    let events_after_first = store.list(
        workspace_id, None, user_a, first_sequence, 100,
    ).await.unwrap();
    assert_eq!(events_after_first.iter().map(|event| event.id.as_str()).collect::<Vec<_>>(), vec![workspace_event.id.as_str()]);

    let session_a_events = store.list(
        workspace_id, Some(session_a), user_a, 0, 100,
    ).await.unwrap();
    assert_eq!(session_a_events.len(), 1);
    assert_eq!(session_a_events[0].id, private_a.id);
    assert_eq!(session_a_events[0].sequence, Some(first_sequence));

    let user_b_session_a_events = store.list(
        workspace_id, Some(session_a), user_b, 0, 100,
    ).await.unwrap();
    assert!(user_b_session_a_events.is_empty(), "private Session events must not cross users");

    let user_a_session_b_events = store.list(
        workspace_id, Some(session_b), user_a, 0, 100,
    ).await.unwrap();
    assert!(user_a_session_b_events.is_empty(), "private Session events must not cross Sessions");

    backend.database().drop(None).await.expect("test database cleanup must succeed");
}
