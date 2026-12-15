use future_api::{
    chat_memory::{ChatMemoryStore, CreateMessage},
    mongo_backend::MongoBackend,
};
use mongodb::bson::doc;
use std::time::Duration;
use uuid::Uuid;

#[path = "support/live_mongo.rs"]
mod live_mongo_test_support;

#[tokio::test]
async fn retrying_a_client_message_id_returns_one_persisted_message() {
    let Some(uri) = live_mongo_test_support::mongo_uri(
        "retrying_a_client_message_id_returns_one_persisted_message",
    ) else {
        return;
    };

    let database = format!("future_chat_idempotency_{}", Uuid::new_v4().simple());
    let backend = MongoBackend::connect(
        &uri,
        &database,
        Duration::from_secs(10),
        Duration::from_secs(5),
        10,
    )
    .await
    .expect("test MongoDB must connect");
    let store = ChatMemoryStore::new(backend.clone());
    let workspace_id = Uuid::new_v4();
    let owner_id = Uuid::new_v4();
    let actor = format!("human:{owner_id}");
    let chat = store
        .create_chat(workspace_id, owner_id, &actor, "Idempotency test".to_owned())
        .await
        .expect("test chat must be created");
    let client_message_id = Uuid::new_v4();
    let input = || CreateMessage {
        role: "user".to_owned(),
        content: "A message that may be retried".to_owned(),
        answered_by: None,
        client_message_id: Some(client_message_id),
    };

    let (first, first_created) = store
        .append_message_with_status(workspace_id, chat.id, &actor, input())
        .await
        .expect("first message write must succeed")
        .expect("first message must be returned");
    // Simulate a process crash after the message insert but before the
    // denormalized chat counter update. A retry must reconcile that summary.
    backend
        .collection::<mongodb::bson::Document>("chats")
        .update_one(
            doc! { "id": chat.id.to_string(), "workspace_id": workspace_id.to_string() },
            doc! { "$set": { "message_count": 0_i64 } },
            None,
        )
        .await
        .expect("test counter must be reset");

    let (retry, retry_created) = store
        .append_message_with_status(workspace_id, chat.id, &actor, input())
        .await
        .expect("message retry must be idempotent")
        .expect("retry must return the original message");

    assert!(first_created);
    assert!(!retry_created);
    assert_eq!(first.id, client_message_id);
    assert_eq!(retry.id, first.id);
    assert_eq!(retry.content, first.content);

    let count = backend
        .collection::<mongodb::bson::Document>("chat_messages")
        .count_documents(doc! { "chat_id": chat.id.to_string() }, None)
        .await
        .expect("message count must be readable");
    assert_eq!(count, 1, "a retried send must create only one transcript row");

    let chat_document = backend
        .collection::<mongodb::bson::Document>("chats")
        .find_one(doc! { "id": chat.id.to_string() }, None)
        .await
        .expect("chat summary must be readable")
        .expect("chat must still exist");
    assert_eq!(
        chat_document.get_i64("message_count").unwrap(),
        1,
        "retry must reconcile the denormalized chat message count"
    );

    let other_chat = store
        .create_chat(workspace_id, owner_id, &actor, "Collision test".to_owned())
        .await
        .expect("second test chat must be created");
    assert!(
        store
            .append_message(workspace_id, other_chat.id, &actor, input())
            .await
            .is_err(),
        "a client message ID already used in another chat must not leak or overwrite that message"
    );

    let _ = backend.database().drop(None).await;
}
