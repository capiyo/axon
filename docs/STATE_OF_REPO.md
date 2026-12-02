# State of the Future repository

**Working branch:** `feature/future-orchestration-flow` (created from `master` as requested).  
**Source repository:** `capiyo/axon`.  
**Verification status:** source changes are written; Rust/frontend checks have not been executed in this environment.

## Phase 0 — reconnaissance and baseline

The requested supervisor, model-registry, task-graph, provider, Qoin, memory, chat-indexing, documentation and AXP v1 contract sources were inspected before continuing implementation. Existing documentation contains conflicting historical descriptions: some memory design documents describe SQLite as authoritative, while the current Axum source, MongoDB repositories and current architecture describe MongoDB as the only persistence backend. This state file follows the executable source and current repository configuration; the stale documents still need reconciliation.

### Baseline commands

The requested commands could not be run because this execution environment has neither `cargo` nor `rustc` installed:

- `cd backend/axum && cargo build` — **NOT RUN: cargo unavailable**.
- `cd backend/axum && cargo test` — **NOT RUN: cargo unavailable**.
- Baseline pass/fail counts: **not available**. No test result is inferred from source inspection.

A previous Render deployment log for commit `a363fc8ec6268cd6931678d9f41c8451b8dff486` showed a successful release build followed by MongoDB startup failure on a conflicting non-unique/unique index definition. The current repository's MongoDB index initializer contains a migration path that checks duplicate keys before replacing a conflicting non-unique index; a live deployment against Atlas is still required to validate that path.

Known non-fatal compiler warnings from the supplied Render logs:
- `backend/axum/src/main.rs` is registered as both `axon-api` and `future-api`.
- `ExecuteTaskRequest.heads` and `progressive_limit` are not read.
These pre-existing warnings were not changed as part of the orchestration work.

## Verified repository foundations

- Rust/Axum is the API entry point. Firebase ID-token verification requires `FIREBASE_PROJECT_ID`.
- MongoDB is the durable backend. Current configuration reads `FUTURE_MONGODB_URI`, with `FORUM_MONGODB_URI` as a legacy fallback. `AXON_MONGODB_URI` is not the current configuration key.
- MongoDB-backed repositories persist users, workspaces, memberships, agents, artifacts, tasks, audit events, model registry data, supervisor runs, task graphs, chat state and memory documents. In-memory maps are caches, not durable fallback stores.
- The task-graph store persists DAG state and supports run leases, lease renewal, fencing tokens and fenced checkpoint writes.
- The supervisor already has persisted checklist, worker, deterministic-check, review and repair stages. The new flow extends this state machine rather than replacing its legacy path.
- Model selection is governed by the existing model registry, assignment roles and TaskLevel policy. Provider execution is routed through the existing registry-backed AgentRuntime.
- Qoin vector/scoring code is internal under `backend/axum/src/qoin_algorithm`; the orchestration flow does not call a market/trading service.
- Chat messages are indexed asynchronously into owner- and workspace-scoped vector records. The current implementation ranks chat history by vector similarity; a persistent `memory_links` graph is not yet implemented.
- The lexical memory-vector provider is the fallback when no semantic provider is configured. Vector comparisons must remain within a single model version.
- Web, React Native and Tauri client foundations and the AXP v1 JSON schemas are present.

## Phase 1 — specialist roles

**Implementation status: WRITTEN; tests not executed.**

- Added the closed specialist-role enum: Frontend, Backend, Design, DatabaseSchema, Security and Generic.
- Kept the legacy TaskRole separate for compatibility.
- Added explicit per-role model capability requirements and model-registry assignment.
- Added per-node deliverable records with key, summary, acceptance criteria and owner role.
- New orchestration planner parsing requires an explicit known specialist role and a deliverable; it does not infer roles from objective text.
- Added tests for role serialization/store round-trips, capability-aware assignment, unknown/missing role rejection and an ecommerce plan containing all five explicit specialist roles.

## Phase 2 — discussion and shared contract

**Implementation status: WRITTEN; tests not executed.**

- Added the persisted `Discussing` state between checklist merge and worker execution.
- Persisted the effective assignment profile, planner model ID, specialist assignments, planned nodes, discussion transcript, contract draft, installed contract and structured provider failure metadata on the supervisor run.
- The planner and specialists are selected through the model registry. Specialists are assigned by explicit role capability; distinct models are preferred, with reuse allowed only when no separate capable model is available.
- Discussion defaults to two bounded rounds and a 16,000-character proposal budget per round. Later-round specialists receive the other specialists' prior-round proposals as untrusted reference data.
- Compatible proposals merge deterministically. Remaining conflicts are sent to an arbiter model ID distinct from the planner and discussion participants, preferring a different provider when available. Resolutions retain the arbiter ID and rationale.
- A versioned immutable contract is persisted as a `task_shared` MemoryDocument using the active vector provider/version (lexical by default). Planned specialist workers cannot start without the contract.
- Specialist workers execute dependency-ready task-graph nodes, receive the contract as untrusted REFERENCE DATA, declare implemented contract item identifiers, and persist deliverable artifacts plus task-graph checkpoints.
- Planner, discussion, arbiter, checklist, worker and review provider calls use a 90-second timeout and at most one retry. Typed failures store stage/model/node/attempt/error-kind metadata only; prompts and message text are not stored in audit metadata.
- Specialist task execution uses MongoDB task-graph leases and fenced writes. Startup recovery routes graphs with planned specialist nodes through the contract-gated supervisor path, not the legacy provider-pool graph executor.
- Added tests for discussion caps, arbiter resolution/independence, contract gating/immutability, structured provider failures and legacy-run deserialization.

## Remaining phases

These are not claimed complete:

- **Phase 3:** independent checker assignment distinct from planner and every reviewed worker; per-deliverable criterion verdicts; targeted repair rounds; `NeedsHuman` terminal status.
- **Phase 4:** persistent `memory_links`, automatic similarity linking, structural links, one-hop retrieval expansion, connectivity scoring and backfill idempotency.
- **Phase 5:** authenticated contract/transcript/deliverable/chat-link read routes, API schema updates and minimal web/mobile status and contract UI.
- **Phase 6:** full mock-provider integration test, final documentation reconciliation, formatting, Clippy, Rust tests and frontend typecheck/lint.

## Known gaps and operational notes

- The process-local supervisor-run mutex does not yet provide a distributed lease for planning/discussion. Specialist task execution itself is protected by the task-graph lease and fencing token.
- The new orchestration code and tests have not been compiled or run in this environment. GitHub Actions or a Rust toolchain-equipped environment must validate them before merge/deploy.
- No successful Render deployment of the new orchestration branch is claimed.
- The legacy manual task-graph route remains for compatibility; new supervisor-owned graphs are excluded from its automatic resumer.
- Semantic embeddings are optional. Lexical QKV is the default and is weaker than semantic retrieval; it must not be represented as semantic embedding quality.
CI note (2026-12-02): the first all-target compile exposed test-only imports that had been removed from the production module; those imports now live inside the relevant test module. The corrected commit is awaiting a fresh CI run.
