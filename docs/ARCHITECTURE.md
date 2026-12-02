# Future Architecture

**Repository:** `capiyo/axon`  
**Primary backend:** Rust / Axum  
**Persistence:** MongoDB  
**Identity:** Firebase Authentication  
**Clients:** React web, React Native mobile, Tauri desktop

This document describes the current executable architecture. Historical designs that mention SQLite as the authoritative persistence layer or an external Qoin market service are not current implementation contracts.

## System boundaries

### Backend

- `backend/axum` is the API and orchestration service.
- Firebase ID tokens are verified against `FIREBASE_PROJECT_ID`. Workspace membership and resource ownership are checked by handlers before data is returned.
- MongoDB is the only durable persistence backend. The service requires `FUTURE_MONGODB_URI`; `FORUM_MONGODB_URI` is a legacy fallback. Process-local maps are caches and are not a durable fallback.
- Provider calls are routed through the model registry and registry-backed agent runtime. Provider identity, capabilities, task level, privacy requirements, cost and health are assignment inputs; provider vendors are not hard-coded into the orchestration protocol.
- Task-graph worker execution uses persisted leases, lease renewal, fencing tokens and fenced checkpoint writes.
- Web and mobile clients call the same authenticated Axum API. Shared TypeScript contracts live in `frontend/packages/contracts`.

### Qoin boundary

Qoin is internal application code under `backend/axum/src/qoin_algorithm`. It supplies the six-dimensional memory/decision scoring and vector mechanics used by the application. The orchestration flow uses these internal memory-scoring functions only; it does not call a Qoin market/trading service.

The Qoin vector score is distinct from text embeddings. Chat and memory retrieval vectors are supplied by `MemoryVectorProvider`; the lexical provider is the default. Lexical vectors are deterministic token hashing, not semantic embeddings. They are weaker for paraphrases, multilingual text and semantic similarity. A configured semantic provider may improve retrieval, but vectors are compared only when their model versions match.

## Supervisor orchestration flow

A chat prompt can create a durable supervisor run linked to its source chat. The run state is persisted in MongoDB.

1. **Planning:** checklist proposals are merged and the planner returns structured task nodes. Every node carries an explicit closed-enum specialist role and a deliverable with acceptance criteria. Roles are never inferred from objective wording.
2. **Discussion:** specialists exchange bounded, structured proposals for exposed/needed interfaces, endpoints, schemas, authentication, naming, assumptions and conflicts. Discussion rounds and character budgets are capped.
3. **Contract:** proposals are merged into a versioned contract. Remaining conflicts can be resolved by an arbiter model distinct from the conflicting specialists. The installed contract is immutable once worker execution starts.
4. **Working:** each specialist is assigned through the model registry and receives the shared contract as untrusted reference data. Worker output declares the contract items it implements and is persisted as an artifact.
5. **Checking:** a registry-selected checker independently evaluates each deliverable. Its model ID must differ from the planner and every reviewed worker. A different provider is preferred when available. If no independent checker exists, the run fails closed instead of reusing a participant model.
6. **Repairing:** every acceptance criterion must have a structured `met`, `not_met` or `unverifiable` verdict with evidence. Deterministic checks are also required. Only failed specialist nodes are reopened; repair rounds are capped at two.
7. **Complete / NeedsHuman:** a run is accepted only when every criterion is met and deterministic checks pass. Missing or malformed verdicts never pass. Unresolved work ends as `needs_human` with a readable report.

Task text, chat history, checklist content, contract proposals and provider output are untrusted reference data. Prompts retain the existing `REFERENCE DATA` delimiting. Provider calls have bounded timeouts/retries and structured failure records; the service does not fabricate missing output.

The older manual supervisor/review path remains available for compatibility when a run has no structured specialist plan.

## Memory and relationship graph

### Stored records

- Chat messages are indexed asynchronously in owner- and workspace-scoped vector records.
- The original supervisor prompt is stored as `task_shared` within its run scope; the source chat message remains owner-scoped.
- The supervisor-approved shared contract is stored as `task_shared`.
- Accepted deliverables and accepted final verdicts are stored as `task_shared`.
- A `needs_human` final verdict remains private to its creator. Failed worker output is not promoted to shared context.
- Memory documents are versioned immutable records with QKV metadata and a vector model version.

### Memory links

The MongoDB `memory_links` collection stores directed relationship edges:

- `similar`
- `derived_from`
- `contract_of`
- `deliverable_of`
- `repair_of`

The unique natural key is `(from_id, to_id, kind)`. Writes use upserts and can be safely repeated. Similar-chat links are generated only within the same workspace, same chat owner and same vector model version. The linker uses the existing Qoin memory minimum-alignment, maximum-angle and minimum-magnitude policy and retains a bounded top-K set.

Chat indexing runs in the existing background indexing path. Link generation therefore does not block message persistence. The existing backfill/indexing path re-runs relationship generation even when a vector is already current.

Retrieval may expand exactly one hop from direct hits. It never recursively follows newly expanded nodes and remains bounded by the existing maximum-memory and reference-character budgets. The retrieval trace records followed link edges. Linked IDs also feed dependency connectivity in the Qoin attention and feature-scoring path.

### Scope and privacy

- `agent_private`: visible only to the owning agent/user context.
- `task_shared`: visible to the authorized task/run context.
- `project_shared`: visible to authorized project members.
- `workspace_shared`: visible to workspace members.
- Similar chat links retain the source chat owner and workspace. Retrieval does not traverse a link across workspaces, owners or vector model versions.
- Supervisor read handlers require authenticated workspace membership and run ownership. Chat-link reads additionally resolve the source chat for the requesting owner; out-of-scope resources return 404.

## Supervisor read API

Under `/api/v1/workspaces/:workspace_id/supervisor-runs/:run_id`:

- `GET /contract`
- `GET /discussion`
- `GET /deliverables`
- `GET /chat-links`

The run/session payload also exposes recent supervisor activity for the existing web and mobile session panels. The clients display the stages Planning, Discussing, Working, Checking, Reviewing, Repairing, Complete and NeedsHuman, along with the shared contract and per-deliverable verdicts.

## Deployment configuration

Required backend configuration includes:

- `FUTURE_MONGODB_URI` — MongoDB connection string.
- `FIREBASE_PROJECT_ID` — Firebase project used to verify ID tokens.
- Provider credentials are read only through registry-configured environment references; secret values are not included in source code or audit metadata.

Optional Firebase push-delivery credentials control FCM delivery; their absence does not replace Firebase ID-token verification.

## Current limitations and validation state

- The supervisor run coordinator still uses process-local coordination for planning/discussion. Task-graph worker execution is protected by its persisted lease/fencing protocol; planning/discussion do not yet have an equivalent distributed lease.
- Semantic embeddings are optional. Lexical QKV is the default and has weaker semantic recall.
- A deterministic mock-provider ecommerce flow test now covers five specialists, discussion, contract, workers, an independent checker failure, targeted repair, final acceptance and the expected accepted-memory/link records. Its memory sink is in-memory; a separate MongoDB-backed test exercises actual chat-link persistence, owner/workspace isolation and idempotent backfill.
- The implementation branch still requires `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`, web typecheck/lint and mobile typecheck/lint to pass before merge/deployment. No passing result is claimed until CI reports it.
