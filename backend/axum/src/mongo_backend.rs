//! Shared MongoDB connection and collection bootstrap for Axon's backend persistence.
//!
//! Backend subsystems use this database as their durable store. Collection names
//! are centralized here so the storage adapters cannot silently create divergent
//! collections or depend on SQLite-specific connection state.

use mongodb::{
    bson::doc,
    options::{ClientOptions, IndexOptions},
    Client, Collection, Database, IndexModel,
};
use serde::{de::DeserializeOwned, Serialize};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MongoBackendError {
    #[error("MongoDB configuration is invalid")]
    InvalidConfiguration,
    #[error("MongoDB operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
}

#[derive(Clone)]
pub struct MongoBackend {
    client: Client,
    database: Database,
}

impl MongoBackend {
    /// Connect and verify MongoDB before the HTTP server starts accepting traffic.
    pub async fn connect(
        uri: &str,
        database_name: &str,
        connect_timeout: Duration,
        server_selection_timeout: Duration,
        max_pool_size: u32,
    ) -> Result<Self, MongoBackendError> {
        if uri.trim().is_empty()
            || database_name.trim().is_empty()
            || connect_timeout.is_zero()
            || server_selection_timeout.is_zero()
            || max_pool_size == 0
        {
            return Err(MongoBackendError::InvalidConfiguration);
        }

        let mut options = ClientOptions::parse(uri).await?;
        options.connect_timeout = Some(connect_timeout);
        options.server_selection_timeout = Some(server_selection_timeout);
        options.max_pool_size = Some(max_pool_size);
        let client = Client::with_options(options)?;
        let database = client.database(database_name);
        database.run_command(doc! { "ping": 1 }, None).await?;

        let backend = Self { client, database };
        backend.ensure_indexes().await?;
        Ok(backend)
    }

    pub fn collection<T>(&self, name: &'static str) -> Collection<T>
    where
        T: Serialize + DeserializeOwned + Unpin + Send + Sync,
    {
        self.database.collection(name)
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    pub async fn ping(&self) -> Result<(), MongoBackendError> {
        self.database.run_command(doc! { "ping": 1 }, None).await?;
        Ok(())
    }

    async fn ensure_indexes(&self) -> Result<(), MongoBackendError> {
        // Stable IDs make writes idempotent across retries and process restarts.
        let entities = self.database.collection::<mongodb::bson::Document>("entities");
        entities
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "kind": 1, "id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        entities
            .create_index(IndexModel::builder().keys(doc! { "workspace_id": 1, "kind": 1, "created_at": 1 }).build(), None)
            .await?;

        let users = self.database.collection::<mongodb::bson::Document>("users");
        users
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "provider": 1, "subject": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;

        let audit = self.database.collection::<mongodb::bson::Document>("audit_events");
        audit
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "event_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        audit
            .create_index(IndexModel::builder().keys(doc! { "workspace_id": 1, "occurred_at": 1 }).build(), None)
            .await?;

        let leases = self.database.collection::<mongodb::bson::Document>("task_execution_leases");
        leases
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "task_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        leases
            .create_index(IndexModel::builder().keys(doc! { "expires_at": 1 }).build(), None)
            .await?;

        let memberships = self.database.collection::<mongodb::bson::Document>("workspace_memberships");
        memberships
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "workspace_id": 1, "user_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;

        let projects = self.database.collection::<mongodb::bson::Document>("projects");
        projects
            .create_index(IndexModel::builder().keys(doc! { "workspace_id": 1, "created_at": 1 }).build(), None)
            .await?;

        let project_memberships = self.database.collection::<mongodb::bson::Document>("project_memberships");
        project_memberships
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "project_id": 1, "user_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;

        let credentials = self.database.collection::<mongodb::bson::Document>("agent_credentials");
        credentials
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "credential_id": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;

        let spend = self.database.collection::<mongodb::bson::Document>("model_spend");
        spend
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "user_id": 1, "usage_date": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;

        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn client(&self) -> &Client {
        &self.client
    }
}
