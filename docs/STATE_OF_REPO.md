# State of the repository

**Authoritative branch:** `master` (all implementation changes go directly to this branch).

## Persistence decision — MongoDB only

MongoDB is Future's sole persistence backend. This is a hard architectural requirement, not an optional production profile.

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
- Server-side `AgentRuntime` supports Anthropic Messages and OpenAI Chat Completions-compatible HTTP inference. Provider credentials are read from server environment and are not stored in registry records.
- A provider-neutral `AiProvider` request/response contract exists, but supervisor execution still calls `AgentRuntime` directly; the interface is not yet the single dispatch boundary for every adapter.
- Model registry records include abilities, categories, context limits, privacy terms, health and approval status. Discovery is limited to explicitly registered active providers and configured catalog endpoints; discovered models are candidates, not trusted or approved agents.
- Per-task model discovery and deterministic model assignment are present.
- Bounded supervisor task-graph primitives and unit tests have been added in `backend/axum/src/supervisor/task_graph.rs`. They validate DAG dependencies and retry state, but are not yet persisted or wired into supervisor scheduling.
- React web, React Native mobile and Tauri desktop foundations.
- Provider-neutral contracts and a Python connector for user-authorized conversation handoff.
- Render blueprint and Docker image for API hosting.

## Authentication

The current backend entry point requires `FIREBASE_PROJECT_ID` and initializes Firebase ID-token verification. Firebase Authentication is configured against the temporary Funspot project. Web and mobile clients use Firebase Auth with Google as the provider; mobile sessions persist through AsyncStorage-backed Firebase Auth. Future provisions Firebase-scoped user identities and personal workspaces in MongoDB. Existing direct-Google identity records are not automatically linked to Firebase UIDs; any account migration requires an explicit verified linking flow. See [Funspot Firebase reuse](FUNSPOT_FIREBASE_REUSE.md) and [the Axum runtime guide](../backend/axum/README.md).

## Hosting

See [Render deployment](RENDER_DEPLOYMENT.md) and [MongoDB setup](MONGODB_SETUP.md).

The API exposes:

- `GET /health`: liveness.
- `GET /ready`: readiness; requires both the core MongoDB repository and memory-document repository to respond.

Render's API health check uses `/ready`. The static web application is configured to call the API service URL.

## Remaining production and execution gates

These items are not claimed complete merely because implementation files or deployment definitions exist:

- Compile and run Rust format, Clippy and tests on the current `master` SHA; run web, mobile, desktop and Python connector CI on the same SHA. The GitHub connector did not expose a successful workflow run for the commits created during this session.
- Validate Render blueprint schema and complete an actual deployment.
- Configure Atlas replica-set deployment, network allowlist, least-privilege credentials, backups and restore test.
- Complete real web and mobile Firebase/Google sign-in tests, including release Android signing fingerprints.
- Exercise MongoDB outage, restart, transaction retry and data-recovery behavior.
- Add a MongoDB-backed distributed lease with ownership/fencing for supervisor runs before running multiple API instances; current supervisor per-run mutexes coordinate work only inside one process. Existing task leases do not establish distributed supervisor-run coordination.
- Persist and schedule general task DAG nodes with dependency-aware concurrency, idempotency, cancellation, retry budgets and crash recovery.
- Unify provider execution behind the `AiProvider` adapter registry; add provider contract tests, rate-limit handling, usage/cost capture and budget enforcement.
- Add governed external agent enrollment and evidence-backed capability manifests. Do not treat provider model catalog discovery as arbitrary agent discovery.
- Add sandboxed, permissioned repository/build/test tools with retained command evidence and bounded repair integration.
- Review workspace isolation, authorization, CORS, SSRF, rate limits, secrets, logs and abuse controls.
- Verify every user-facing workflow against the hosted API.
- Complete load, latency, error-rate and operational alerting checks.
- Memory retrieval currently includes a deterministic lexical QKV fallback when semantic embeddings are not configured; this is not a claim of managed vector search.

The detailed capability matrix, safety model and acceptance criteria are in [Autonomous execution capability audit](AUTONOMOUS_EXECUTION.md).


## Verification snapshot — 2026-12-01

- **WRITTEN:** Rust CI commands are configured on `master`, including `cargo check --workspace --all-targets`; web build/typecheck and mobile typecheck jobs are configured. The bounded task-graph module and unit tests are written.
- **TESTED:** No current-master backend or frontend commands were run in this session. The environment has Node.js v22.16.0 and npm 10.9.2, but no `cargo` or `rustc`. The local clone attempt failed with `Could not resolve host: github.com`; therefore the project dependencies and source tree were not available locally.
- **VALIDATED:** No end-to-end prompt → graph → parallel workers → repair → independent verification → persisted outcome flow has been validated. No production deployment or multi-instance lease test is claimed.
- **Frontend lint:** `frontend/apps/web/package.json` defines `build` (which runs TypeScript project compilation and Vite); `frontend/apps/mobile/package.json` defines `typecheck`. Neither currently defines a `lint` script.
- **Branch policy:** repository metadata still reports `main` as the default branch. `master` is the requested working branch. The default-branch setting has not been changed.

The exact failed local baseline attempt was:
```text
git clone --branch master --single-branch https://github.com/capiyo/axon.git /tmp/axon
fatal: unable to access 'https://github.com/capiyo/axon.git/': Could not resolve host: github.com
```

Do not promote WRITTEN items to TESTED or VALIDATED until the exact commit's commands and acceptance tests have actually completed successfully.

## Development policy

- `master` is the sole authoritative branch.
- Do not create development branches or force-push/reset `master`.
- Port only reviewed, non-duplicate work from historical branches.
- Keep Future's application and MongoDB data independent; Funspot Firebase is a temporary shared identity/services dependency.
- Never commit secrets, OAuth credentials, MongoDB URIs or user data.
