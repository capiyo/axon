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

## Future orchestration flow — Phase 0 reconnaissance (2026-12-02)

**Working ref:** `feature/future-orchestration-flow`, created from `master` at `a363fc8ec6268cd6931678d9f41c8451b8dff486`. The branch and master were identical at reconnaissance start. While this work was in progress, master advanced to `a8e4b365ab08aaf610f0eb9330546e36fffba2ae`; the feature branch was synchronized to include that master commit without discarding the Phase 0 documentation.

### Baseline execution

The requested baseline commands are **NOT RUN** in the available execution environment:

- `cargo build -p future-api`: not run; `cargo` and `rustc` are not installed.
- `cargo test -p future-api`: not run; `cargo` and `rustc` are not installed.
- A fresh clone was attempted and failed because this environment could not resolve `github.com`.
- The master CI definition contains `cargo fmt --all`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`; it does not run the requested `cargo build` command.
- GitHub exposed no workflow run for the original base commit at reconnaissance time.

**Baseline pass/fail counts: unavailable, not zero.** No compilation or test result is claimed. Run the exact baseline commands in a Rust-enabled environment or use a CI run on the base SHA before treating baseline health as established.

### Existing orchestration boundaries

- The persisted `SupervisorRun` state machine currently covers checklist collection, ready/running workers, deterministic checks, supervisor reviews, bounded repairs, accepted and failed outcomes. It has no discussion, contract, checking, reviewing or needs-human stage distinction.
- The automatic supervisor path in `handlers/supervisor/execution.rs` assigns `ChecklistWriter`, `Worker` and `Supervisor` through `model_registry`, and creates provider runtimes with `AgentRuntime::from_registry`.
- The separate task-graph API in `handlers/supervisor/task_graph.rs` asks for structured `PlannerTaskNode` JSON, but its current planner and `ProviderTaskNodeExecutor` select configured Agents through `provider_pool`, not `model_registry`. The task graph has its own MongoDB persistence, run lease and fencing checkpoints; it is not the automatic supervisor run's shared contract/discussion lifecycle.
- `PlannerTaskNode.role` currently uses the legacy `TaskRole` enum (`planner`, `coder`, `reviewer`, `tester`, `researcher`, `general`). The role is structured, not inferred from objective text.
- `AssignmentRole` currently contains `checklist_writer`, `worker`, and `supervisor`; `TaskLevel` contains `quick`, `normal`, and `important`. Model records expose approved status, abilities, categories, context length, regions, health and privacy-related provider terms.
- The provider-neutral `AiProvider` trait exists, but the current supervisor execution path uses `AgentRuntime` directly. `AgentRuntime` has a 120-second default request timeout; retry/failover behavior differs between the supervisor and task-graph paths.

### Existing memory and trust boundaries

- Chat message indexing is scheduled with `tokio::spawn` after the authoritative message save. The indexed vectors are scoped by workspace, chat owner and model version. Index failure does not roll back or block the message save.
- The chat-history retrieval path uses QKV ranking over indexed vectors. The internal `qoin_algorithm::map_session` builds a per-session relationship matrix, but there is no persisted `memory_links` collection or one-hop link traversal in retrieval.
- Dependency identifiers exist in memory index records and QKV scoring, but the requested explicit link lifecycle is not implemented.
- The memory-document visibility values are `agent_private`, `task_shared`, `project_shared`, and `workspace_shared`; visibility is checked against requester/owner and task/project scope. The separate agent-memory subsystem has its own workspace/task/agent/execution scope policy.
- The internal Qoin implementation lives under `backend/axum/src/qoin_algorithm`. This flow must use that internal implementation only and must not call a market service.
- `build_reference_data_section` already wraps retrieved history as explicitly untrusted REFERENCE DATA. Planner, discussion, worker, repair and checker prompts must preserve that separation. Existing audit records contain structured metadata; new audit metadata must not contain prompt/message bodies.

### Contract and documentation findings

- The requested `contracts/axp/v1/*` path could not be read: the candidate README/OpenAPI/schema paths returned 404 on the original base branch. The repository has shared TypeScript contracts under `frontend/packages/contracts`, but the language-neutral AXP v1 schema location needs to be verified before adding or moving public protocol files.
- `docs/DECISIONS.md` retains a historical SQLite-first decision that conflicts with the current MongoDB-only runtime and state documentation. Preserve the historical entry; add an explicit superseding ADR rather than silently rewriting history.
- `AGENTS.md` and `CONTRIBUTING.md` still prescribe master-only work. This task explicitly authorizes the named feature branch; that conflict is task-specific and must not be silently used to redirect this work.

### Known baseline risks and subsequent master fix

- At the original base SHA, `MongoBackend::ensure_index` called `create_index` directly and did not reconcile an existing same-key index whose uniqueness options differed. This matched the observed Atlas `IndexKeySpecsConflict` startup failure.
- Master commit `a8e4b365ab08aaf610f0eb9330546e36fffba2ae` now adds a duplicate-key preflight and safe replacement for this index migration. The feature branch includes that commit; do not reimplement or regress it.
- The automatic supervisor flow still has no discussion/contract stage and its checklist/worker/review outputs are not per-deliverable structured criterion verdicts.
- The existing independent task-graph verifier prefers a different configured provider but is not assigned through the model registry and does not enforce the requested planner/checker model-ID exclusion rule.
- No end-to-end ecommerce orchestration integration test or persisted cross-chat link workflow exists on the current base.

This section is a reconnaissance record only. It does not claim that any new orchestration behavior has been implemented or tested.

## Future orchestration flow — Phase 1 implementation status (2026-12-02)

**Status: WRITTEN; execution checks not yet run.**

- Added a closed `SpecialistRole` enum with `frontend`, `backend`, `design`, `database_schema`, `security`, and `generic`.
- Kept legacy `TaskRole` unchanged for existing provider-pool routing and stored graphs. Specialist ownership is a separate structured planner field; no objective-text inference was added.
- Added an optional, typed per-node deliverable (`key`, `summary`, `acceptance_criteria`, `owner_role`) with owner-role validation. Optional deserialization preserves legacy graph compatibility; the new planner prompt requests it explicitly.
- Added a model-registry assignment helper that adds the role's canonical capability requirement to the existing run requirements and preserves category, approval, health, context, privacy, and provider exclusions.
- Added unit tests for unknown specialist roles, five-role ecommerce planner output, role/deliverable graph round-trip, store-document round-trip, deliverable owner validation, and capability-constrained model assignment.
- Added ADR-0001 documenting the separation between specialist ownership and legacy execution roles.

The tests are written but have not been executed. No Phase 1 behavior is marked TESTED or VALIDATED until Rust formatting, compilation, Clippy and tests run successfully on the exact phase commit.

## Future orchestration flow — Phase 2 implementation status (2026-12-02)

**Status: WRITTEN; execution checks not yet run.**

- Added the persisted `Discussing` run status between checklist merge and worker execution. Quick, Normal and Important assignment levels now all include planner, worker and supervisor/checker slots.
- The supervisor run stores its effective assignment profile, planner model ID, specialist assignments, planned nodes, discussion round/transcript, contract draft, immutable installed contract reference and structured provider failures. New fields default safely when reading legacy run documents.
- The automatic run path now selects the planner from the existing model registry, asks for structured planner nodes, assigns each explicit specialist role through registry capabilities, and stores the task graph.
- Discussion is bounded to two rounds by default and 16,000 serialized proposal characters per round. Round one gathers proposals; round two receives the other specialists' first-round proposals. Endpoint, schema, auth and naming disagreements are merged deterministically into stable conflict keys.
- Remaining conflicts invoke a model-registry arbiter whose model ID is excluded from the planner and all discussion participants. Provider diversity is preferred when another provider is eligible. Each resolution stores the arbiter model ID and rationale.
- The contract is installed before worker execution, versioned, persisted through the immutable `MemoryDocumentRepository` as `task_shared`, and indexed with the configured QKV provider or the lexical default. Worker submission is rejected without the contract.
- Specialist workers execute dependency-ready task-graph nodes, receive the shared contract as untrusted REFERENCE DATA, and must return a structured deliverable declaring the exact contract item identifiers they implemented. Artifacts and graph checkpoints are persisted for recovery.
- Planner, discussion, arbiter and worker provider calls use a 90-second timeout and at most one retry. Provider failures and invalid structured outputs are recorded as typed metadata without prompt or message text.
- Added tests for the discussion round cap, arbiter independence/resolution, contract gating/immutability, provider failure metadata, and the two-round fixture used by existing supervisor run tests. Phase 1 tests remain in place.

The Phase 2 code and tests are written but have not been executed. The existing supervisor review stage is still the legacy review path; per-deliverable independent checking, targeted repair, persisted chat links, new read routes, client status/contract UI, and the full mock-provider integration test remain for later phases.

