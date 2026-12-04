# MongoDB runtime configuration

MongoDB is Future's **only** persistence backend in development, tests that exercise durable behavior, and production. SQLite is not a fallback, test adapter, secondary source of truth, or supported deployment option.

## Runtime initialization

`backend/axum/src/main.rs` requires `FUTURE_MONGODB_URI`, connects one shared MongoDB backend, verifies connectivity, and initializes:

- `MongoEntityRepository`: users, workspaces, agents, artifacts, tasks, projects, memberships, credentials, audit events, model usage, and task execution leases.
- `MemoryStore`: agent memory and grants.
- `MemoryRepository`: imported conversation and capability memory.
- `MongoMemoryDocumentRepository`: immutable versioned memory documents.
- Chat memory, epoch coordination, and outbox-backed memory lifecycle records.

The current production runtime does not create SQLite files, read SQL connection variables, run SQL migrations, or fall back to process-local persistence when MongoDB is unavailable. In-memory maps are caches; MongoDB remains authoritative.

## Environment

| Variable | Purpose | Default |
|---|---|---|
| `FUTURE_MONGODB_URI` | MongoDB connection URI; required | none |
| `FUTURE_MONGODB_DATABASE` | Database name | `future` |
| `FUTURE_MONGODB_COLLECTION` | Immutable memory-document collection | `memory_documents` |
| `FUTURE_MONGODB_CONNECT_TIMEOUT_MS` | Connection timeout | `10000` |
| `FUTURE_MONGODB_SERVER_SELECTION_TIMEOUT_MS` | Server selection timeout | `5000` |
| `FUTURE_MONGODB_MAX_POOL_SIZE` | Maximum pool size | `20` |
| `FIREBASE_PROJECT_ID` | Firebase project used for ID-token verification | required |
| `FUTURE_QOIN_MEMORY_SCORING_CONFIG` | Optional validated versioned Qoin scoring policy JSON | built-in default |
| `(removed network Qoin API setting)` | Optional Qoin vector API endpoint | disabled |
| `FUTURE_ENABLE_SIMULATOR` | Enable simulator ingress | `false` |
| `FUTURE_ALLOWED_ORIGINS` | Comma-separated browser origins allowed by CORS | unset |

The MongoDB URI is redacted from settings Debug output. Store it in the hosting provider's secret manager, never in Git or frontend variables.

## MongoDB deployment requirements

Future uses multi-document transactions for coordinated writes, including entity/audit changes and identity/workspace provisioning. Use MongoDB Atlas or a replica-set/sharded deployment that supports transactions. A standalone `mongod` without replica-set configuration is not sufficient.

1. Create a dedicated production database and least-privilege database user.
2. Require TLS and use the Atlas-generated SRV URI.
3. Configure network access for the hosting provider's outbound IP addresses or static egress range.
4. Enable automated backups and test restores into a separate database.
5. Set `FUTURE_MONGODB_URI` as a secret environment variable.
6. Confirm indexes are created and the `/ready` endpoint returns HTTP 200.

## Health and readiness

- `GET /health` reports process liveness and whether MongoDB-backed persistence is configured.
- `GET /ready` checks both the core entity repository and memory-document repository. It returns HTTP 503 unless both are reachable.
- Startup fails when MongoDB configuration, connection, or required index initialization fails.

## Operational gates

Before onboarding real users, complete live Google sign-in verification, MongoDB outage/restart tests, backup/restore drills, index migration review, tenant-isolation/security review, alerting and load testing. A green health check alone is not proof of production readiness.


## Live MongoDB test requirements

The Rust live MongoDB tests use the same transaction-capable topology required by the application. Use a replica set, not a standalone server.

- `FUTURE_TEST_MONGODB_URI` selects the disposable test database server. A local single-node replica-set URI can be `mongodb://127.0.0.1:27017/?replicaSet=rs0`.
- `FUTURE_REQUIRE_LIVE_MONGODB=1` makes a missing `FUTURE_TEST_MONGODB_URI` a hard test failure. CI sets both variables, so a passing live test cannot be an early-return skip.
- Without the require flag, a local test with no URI emits an explicit `SKIPPED live MongoDB test ...` message. Such a run is not evidence that the live test executed.
- The shared guard is `backend/axum/tests/support/live_mongo.rs`. New live Mongo tests, including integration tests under `backend/axum/tests`, must use it.
- CI starts `mongo:7` with `--replSet rs0 --bind_ip_all`, initiates the single member as `127.0.0.1:27017`, and waits for `db.hello().isWritablePrimary` before running Cargo tests. The test URI uses `replicaSet=rs0`; it does not set `directConnection=true`.

The existing live chat-link test additionally asserts `MongoBackend::transactions_supported()` before exercising its MongoDB operations. This proves the test server advertises replica-set transaction support, not merely that a TCP connection is available.
