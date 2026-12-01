# MongoDB runtime configuration

> This guide documents the executable currently deployed from `master`. It supersedes older descriptions that say SQLite is the active production authority.

## Current runtime

`backend/axum/src/main.rs` requires `AXON_MONGODB_URI`, connects one shared MongoDB client, verifies the connection with a ping, and initializes:

- `MongoEntityRepository` for workspace, user, agent, artifact, task, project, audit, chat, notification, and model-registry records.
- `MemoryStore` for agent memory and vector-related collections.
- `MemoryRepository` for capability memory.
- `MongoMemoryDocumentRepository` for immutable versioned memory documents.

The executable does **not** initialize `SqliteStorage`. `AXON_DATABASE_URL` is therefore not a production persistence setting for this entry point. SQLite code remains in the repository as an adapter/test path, but the current runtime uses MongoDB for the repositories above.

This is a documented architecture discrepancy: the intended design in some architecture notes says SQLite owns identity, authorization, lifecycle, audit and outbox state while MongoDB stores immutable memory documents. That split is not what the current `main.rs` does. Reconcile the code and architecture decision before claiming the intended split is implemented.

## Required environment

| Variable | Purpose | Default |
|---|---|---|
| `AXON_MONGODB_URI` | MongoDB connection URI; required at startup | none |
| `AXON_MONGODB_DATABASE` | MongoDB database | `axon` |
| `AXON_MONGODB_COLLECTION` | Immutable memory-document collection | `memory_documents` |
| `AXON_MONGODB_CONNECT_TIMEOUT_MS` | Driver connect timeout | `10000` |
| `AXON_MONGODB_SERVER_SELECTION_TIMEOUT_MS` | Server selection timeout | `5000` |
| `AXON_MONGODB_MAX_POOL_SIZE` | Maximum connection pool | `20` |
| `GOOGLE_OAUTH_CLIENT_IDS` | Comma-separated accepted Google OAuth client IDs | required by API startup |
| `AXON_QOIN_MEMORY_SCORING_CONFIG` | Optional validated versioned Qoin scoring policy JSON | built-in default |
| `QOIN_API_URL` | Optional Qoin vector API endpoint | disabled |
| `AXON_ENABLE_SIMULATOR` | Enable simulator ingress | `false` |
| `AXON_ALLOWED_ORIGINS` | Comma-separated browser origins allowed by CORS | unset |

The MongoDB URI is redacted from the settings Debug representation. Store it in the hosting provider's secret manager, never in Git.

## Atlas setup

1. Create a dedicated production database and least-privilege database user.
2. Require TLS and use the Atlas-generated SRV connection URI.
3. Configure Atlas network access for the Render service's outbound IP addresses or static egress range. Avoid broad public access where possible.
4. Enable automated backups and test restoring into a separate database.
5. Set `AXON_MONGODB_URI` in Render's secret environment variables.

## Readiness and operations

- `GET /health` is the liveness endpoint.
- `GET /ready` checks the entity repository and memory-document repository connections and is used by Render's health check.
- The API creates indexes during MongoDB initialization. Startup fails if the required MongoDB connection or index initialization fails.
- Back up the database and verify restore procedures before real user data is stored.

## Known production gaps

The existence of a MongoDB connection and readiness response does not prove recovery readiness. Live outage/restart tests, backup/restore drills, index migration review, load testing, alerting, and an architecture reconciliation for SQLite versus MongoDB remain required. Neural memory embeddings and fully provider-backed agent execution are also not implied by the MongoDB setup.
