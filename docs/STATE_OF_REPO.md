# State of the repository

**Authoritative branch:** `master` (all implementation changes go directly to this branch).

## Persistence decision — MongoDB only

MongoDB is Axon's sole persistence backend. This is a hard architectural requirement, not an optional production profile.

- No SQLite runtime, dependency, adapter, test database, migration, local database file, or fallback is supported.
- `AXON_MONGODB_URI` is required in every environment.
- Users, workspaces, memberships, agents, artifacts, tasks, projects, credentials, audit events, model usage, task leases, chat state, agent memory, capability memory and versioned memory documents are stored through MongoDB-backed repositories.
- In-memory maps are caches only. They are not a durable fallback.
- MongoDB transactions are used for coordinated entity/audit and identity/workspace writes. Use a replica set or sharded cluster that supports transactions.

The active entry point is `backend/axum/src/main.rs`. It creates the MongoDB backend and repositories before starting the HTTP listener. Startup fails if MongoDB is not configured or cannot be reached.

## Implemented foundations

- Rust/Axum backend with authenticated API routes and Firebase ID-token verification.
- MongoDB-backed user provisioning and personal workspaces.
- Workspace-scoped entities, membership and project authorization, agent credentials, audit records, task execution leases and model spend tracking.
- MongoDB-backed Chats and Sessions, including transcript history, last-message previews, per-user unread counts, likes, archive state and approved project memory.
- Chat prompts create owner-scoped, persisted supervisor runs; live stage updates, planner checklists, worker summaries, deterministic checks and independent reviews are visible inside the originating Session. Chat-linked runs remain private to their creator even in shared workspaces.
- QKV multi-head attention is blended into the final Qoin memory rank (20% default, configurable and included in the scoring-policy hash); percentile normalization prevents softmax probability dilution as the candidate set grows.
- Supervisor/task orchestration with persisted checkpoints, automatic bounded repair rounds and startup recovery for assigned runs, alongside manual provider handoff workflows.
- React web, React Native mobile and Tauri desktop foundations.
- Provider-neutral contracts and a Python connector for user-authorized conversation handoff.
- Render blueprint and Docker image for API hosting.

## Authentication

The current backend accepts Firebase ID tokens and validates the Firebase signing key, project-scoped issuer, audience, expiry and UID. Firebase Authentication is configured against the temporary Funspot project. Web and mobile clients use Firebase Auth with Google as the provider; mobile sessions persist through AsyncStorage-backed Firebase Auth. Axon provisions Firebase-scoped user identities and personal workspaces in MongoDB. Existing direct-Google identity records are not automatically linked to Firebase UIDs; any account migration requires an explicit verified linking flow. See [Funspot Firebase reuse](FUNSPOT_FIREBASE_REUSE.md).

## Hosting

See [Render deployment](RENDER_DEPLOYMENT.md) and [MongoDB setup](MONGODB_SETUP.md).

The API exposes:

- `GET /health`: liveness.
- `GET /ready`: readiness; requires both the core MongoDB repository and memory-document repository to respond.

Render's API health check uses `/ready`. The static web application is configured to call the API service URL.

## Remaining production gates

These items are not claimed complete merely because deployment files exist:

- Run Rust, web and mobile dependency/build/test workflows on the current `master` commit. The current implementation changes have not yet been compiled or tested in this environment.
- Validate Render blueprint schema and complete an actual deployment.
- Configure Atlas replica-set deployment, network allowlist, least-privilege credentials, backups and restore test.
- Complete real web and mobile Firebase/Google sign-in tests, including release Android signing fingerprints.
- Exercise MongoDB outage, restart, transaction retry and data-recovery behavior.
- Add a MongoDB-backed distributed run lease before running multiple API instances; current per-run mutexes coordinate concurrent work only inside one process.
- Review workspace isolation, authorization, CORS, rate limits, secrets, logs and abuse controls.
- Verify every user-facing workflow against the hosted API.
- Complete load, latency, error-rate and operational alerting checks.
- Provider labels and manual agent registration do not imply live provider inference. Provider execution requires separate credentials, explicit authorization, rate limits, cost controls and integration tests.
- Memory retrieval currently includes a deterministic lexical QKV fallback; this is not a claim of neural embeddings or a managed vector-search index.

## Development policy

- `master` is the sole authoritative branch.
- Do not create development branches or force-push/reset `master`.
- Port only reviewed, non-duplicate work from historical branches.
- Keep Axon's application and MongoDB data independent; Funspot Firebase is a temporary shared identity/services dependency.
- Never commit secrets, OAuth credentials, MongoDB URIs or user data.
