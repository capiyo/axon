# MongoDB persistence architecture

MongoDB is Future's sole durable persistence backend. SQLite is not a development fallback,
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

## Derived-data caching

Future initializes a disposable two-tier cache before opening the HTTP listener:

- A bounded process-local cache (2,048 entries) serves hot reads without a database round trip.
- The `axon_derived_cache` MongoDB collection backs cached values across process restarts and deployments.
- MongoDB TTL indexes expire persistent entries; each value also carries an explicit expiry checked on reads.
- Values are capped at 1 MiB. Cache writes reach MongoDB before they are published in process memory.
- Chat-detail entries are scoped by workspace and authenticated user, have a short 20-second TTL, and are invalidated after message writes.
- Memory-vector keys are cached for seven days under a provider-version namespace and a content-derived key; cached vectors are revalidated against the provider's model version and normalization contract before reuse.
- Cache contents are derived and disposable. MongoDB domain repositories remain authoritative; authorization is checked before cached chat data is returned.
- Cache failures are logged and fall back to the authoritative repository rather than failing a chat read or write.
