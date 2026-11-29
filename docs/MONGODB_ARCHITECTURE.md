# MongoDB persistence architecture

MongoDB is Axon's sole durable persistence backend. SQLite is not a development fallback,
a test fallback, or a secondary source of truth.

## Connection lifecycle

The Axum process creates one shared `MongoBackend` at startup. The backend configures
connection and server-selection timeouts, pool size, performs a ping, and ensures indexes
before the HTTP listener is opened. Startup fails closed when MongoDB is unavailable.

## Repository boundaries

- `MongoEntityRepository`: users, workspaces, agents, artifacts, tasks, projects,
  memberships, credentials, audit events, model spend, and task execution leases.
- `MongoMemoryDocumentRepository`: versioned long-form memory documents and lifecycle data.
- `MemoryStore`: agent memory records and grants using the shared backend.
- `MemoryRepository`: imported conversation and capability memory, connected to the
  same MongoDB database.
- `MongoBackend`: connection ownership, typed collection access, common indexes,
  health checks, and bounded document operations.

## Runtime rules

1. MongoDB connection and index initialization happen before HTTP traffic is accepted.
2. No SQLite URL is read and no SQLite connection or migration is created.
3. Repository operations are tenant/workspace scoped and use stable natural keys for
   idempotency where applicable.
4. MongoDB is the source of truth; no silent fallback to process-local or SQL storage
   is permitted for durable records.
5. A repository not yet migrated to MongoDB must fail closed rather than write to a
   second persistence system.

## Configuration

Required: `AXON_MONGODB_URI`, `AXON_MONGODB_DATABASE`.
Optional: `AXON_MONGODB_COLLECTION`, `AXON_MONGODB_CONNECT_TIMEOUT_MS`,
`AXON_MONGODB_SERVER_SELECTION_TIMEOUT_MS`, and `AXON_MONGODB_MAX_POOL_SIZE`.
