# Future — State of Repository

**Repository:** `capiyo/axon`  
**Active branch:** `feature/future-orchestration-flow`  
**Base:** `master`  
**Date:** 2026-12-02

## Phase 0 — reconnaissance and baseline

The requested supervisor, task-graph, model-registry, provider, Qoin, memory, chat-indexing, contract and documentation surfaces were inspected before implementation.

**Baseline limitation:** this editing environment did not expose a Rust toolchain, so `cargo build` and `cargo test` could not be run against the untouched `master` snapshot before code changes. No baseline pass/fail counts are invented. The branch CI runs are post-change validation, not a substitute for that pre-change baseline. This limitation remains recorded rather than mislabelled as a passing baseline.

## Phase 1 — specialist roles

**Implementation:** present.

- Planner nodes carry a required closed-enum `SpecialistRole`: `frontend`, `backend`, `design`, `database_schema`, `security`, or `generic`.
- Planner JSON must supply the role and a deliverable record explicitly. Unknown or missing roles fail deserialization; roles are never inferred from objective text.
- Each role has required capabilities used by the model registry during assignment. Planner-provided skill requirements are retained as additional task metadata.
- Role and deliverable data round-trip through the task-graph store.
- Tests cover unknown/missing roles, store round-trip, role capability assignment and the five ecommerce roles.

## Phase 2 — discussion and shared contract

**Implementation:** present.

- Structured planner output enters the persisted `Discussing` stage after checklist merge. The legacy checklist-to-worker path remains unchanged for runs without a structured plan.
- Discussion is deterministic and bounded by the persisted round cap (default two) and per-round character budget.
- Every specialist receives the merged checklist and other specialists' structured proposals for interfaces exposed/needed, endpoints, schemas, authentication, naming, assumptions and conflicts.
- An arbiter is selected through the registry when conflicts remain and must differ from the conflicting specialist models.
- The merged contract is a versioned immutable artifact. Worker execution rejects runs without a contract, and worker prompts include it as delimited reference data and declare implemented contract items.
- Tests cover round caps, arbiter conflict resolution, immutable contracts and worker gating.

## Phase 3 — independent verification

**Implementation:** present; CI validation pending for the latest commit.

- The checker is selected through the model registry and must differ by model ID from the planner and every reviewed worker. A distinct provider is preferred where available.
- If no eligible checker or checker runtime exists, the run is persisted as `needs_human`; it is not silently assigned a participant model.
- Every deliverable criterion receives exactly one `met`, `not_met` or `unverifiable` verdict with evidence references. Missing/duplicate criteria fail closed.
- Deterministic checks must also pass. Failed criteria target only their owning specialist nodes for repair.
- Repair rounds are capped at two. The task graph persists its repair-round marker and only targeted nodes are reopened. Unresolved runs finish as `needs_human` with a report.
- Legacy manual review remains for runs without structured specialist plans.

## Phase 4 — Qoin memory links

**Implementation:** present; MongoDB-backed integration test added, CI validation pending.

- `memory_links` is created and indexed through the existing MongoDB index-migration path. The unique key is `(from_id, to_id, kind)`; writes are upserts.
- Similar-chat links are generated in the background only for the same workspace, owner and vector model version. Candidate vectors must pass the existing Qoin memory minimum-alignment, maximum-angle and minimum-magnitude policy. Results are top-K bounded.
- The existing backfill/indexing path re-runs relationship generation even when a vector is already current.
- Retrieval uses real linked IDs for dependency connectivity, expands at most one hop from direct hits, obeys memory and reference-character budgets, and records followed edges in the persisted retrieval trace.
- Supervisor events write `derived_from`, `contract_of`, `deliverable_of` and `repair_of` edges.
- The original prompt is stored as task-scoped memory; the approved contract is `task_shared`; accepted deliverables and accepted verdicts are `task_shared`; unresolved verdicts remain private to their creator. Unaccepted worker output is not promoted.
- The MongoDB-backed test covers similar/unrelated vectors, workspace and owner isolation, and idempotent backfill upserts. Pure tests cover one-hop and vector-version isolation.

## Phase 5 — API and clients

**Implementation:** present; CI validation pending for the latest commit.

- Authenticated workspace-member routes expose contract, discussion transcript, deliverable status and source-chat links under the supervisor run routes.
- Run ownership and source-chat ownership are checked. Out-of-scope resources return 404.
- AXP v1 schemas describe contracts, discussion proposals, deliverable verdicts/statuses, memory links and supervisor run statuses.
- Shared TypeScript contracts and existing web/mobile session panels display Planning, Discussing, Working, Checking, Reviewing, Repairing, Complete and NeedsHuman, plus the contract and per-deliverable verdicts.

## Phase 6 — documentation and proof

**Implementation:** present; CI validation pending for the latest commit.

- `docs/ARCHITECTURE.md` describes the executable MongoDB/Firebase/provider-neutral architecture and internal Qoin boundary.
- `docs/decisions/ADR-0004` through `ADR-0007` record checker/repair, memory links, read API and integration-test scope decisions.
- The mock-provider ecommerce flow test exercises five roles, discussion, contract, workers, an independent checker failure, targeted repair, final pass, accepted memory records and structural links.
- That full-flow test uses a deterministic in-memory memory sink. It verifies orchestration state and the accepted-memory/link contract, but does not pretend to exercise the production MongoDB persistence adapter. The MongoDB-backed chat-link integration test separately exercises the real adapter in CI.
- The final `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`, web typecheck/lint and mobile typecheck/lint results must be read from the latest completed CI run. No passing result is claimed before then.

## Known gaps

- Planning/discussion coordination still uses process-local coordination. Specialist task execution uses persisted leases, renewal and fencing tokens; planning/discussion do not yet have an equivalent distributed lease.
- The lexical QKV provider is deterministic lexical hashing, not a semantic embedding. It has weaker paraphrase and multilingual recall. A semantic provider can be configured, but vector model versions are never mixed.
- No successful Render deployment of this branch is claimed.
- The legacy manual task-graph/review path remains for compatibility.
