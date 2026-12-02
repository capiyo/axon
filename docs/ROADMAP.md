# Roadmap

The roadmap is outcome-driven. A phase is complete only when its acceptance criteria are tested and documented.

## Phase 0 — Architecture and repository foundation
- [x] Define product boundary and principles.
- [x] Define domain vocabulary and initial service boundaries.
- [x] Draft exchange protocol and security invariants.
- [x] Add initial service and client skeletons (build verification pending).
- [x] Define CI workflow for Rust formatting, explicit Cargo check, Clippy, Rust tests, web build/typecheck, mobile TypeScript check, Python connector tests, and desktop build. (WRITTEN; current master run result not available in this session.)

## Phase 1 — Two-agent manual collaboration
- [x] Define principal types and workspace-scoped capability grant policy primitives (policy engine only; no authentication).
- [ ] Workspace membership persistence and grant issuance/revocation workflows.
- [ ] Human authentication integration and verified-principal adapter.
- [ ] Enforce capabilities at every workspace/task/artifact route.
- [ ] Manual agent registration (no provider credentials).
- [ ] Artifact import with provenance, preview, classification, and content limits.
- [ ] Context bundle manifest and recipient-specific sharing.
- [x] Initial task/handoff creation and acknowledgement/review state transitions in the API (response artifact capture and UI remain open).
- [ ] Decision proposals and explicit human acceptance.
- [ ] Audit timeline and revocation.
- [ ] Web UI for the complete workflow.

**Acceptance:** A user can move a task between two manually represented assistants without manually reconstructing the entire context, and can inspect exactly what was shared and what changed.

## Phase 2 — Mobile and browser-assisted capture
- [x] React Native workspace creation/listing and basic agent, artifact, and task workflows.
- [ ] Mobile context selection, response submission, and review controls.
- [ ] Browser-assisted capture with user initiation, preview, and explicit submit.
- [ ] Local-first draft capture with safe synchronization.
- [ ] Export formats suitable for providers without APIs.

**Acceptance:** Capture is user-visible, permissioned, reversible before submission, and does not read private provider sessions in the background.

## Phase 3 — Official provider integrations
- [ ] Provider adapter interface.
- [ ] First official API integration after provider capability and policy review.
- [ ] Webhook verification and replay protection.
- [ ] Capability-aware routing and rate-limit handling.

**Acceptance:** Provider integrations are optional adapters; manual workflows continue to work if a provider API is unavailable.

## Phase 4 — Multi-agent collaboration
- [ ] Agent capability registry.
- [ ] Bounded delegation and task graph.
- [ ] Conflict detection and decision comparison.
- [ ] Feedback and evaluation loops.
- [ ] Loop budgets, scheduling, and failure recovery.

**Acceptance:** Multi-agent tasks are bounded, explainable, attributable, and interruptible by the user.

## Phase 5 — Project engineering workspaces
- [ ] Repository-aware context adapters.
- [ ] Read-only codebase analysis and review workflows.
- [ ] Controlled patch proposals and test evidence.
- [ ] Optional GitHub integration with least-privilege scopes.

**Acceptance:** Future can coordinate analysis and review for Funspot and Qoin without silently changing their repositories or deployment settings.

## Robotics foundation — protocol draft

- [x] Define AXP device registration, telemetry, command proposal, and safety-state schemas.
- [x] Add shared TypeScript contract types.
- [x] Add deterministic Rust proposal validation and safety rejection tests.
- [x] Reject stale or future safety-state observations.
- [x] Add simulator-only telemetry ingress with event deduplication, monotonic sequence checks, freshness limits, bounded retention, and shared request contract.
- [x] Document the no-actuator boundary and future gateway requirements.
- [ ] Add cryptographic device enrollment, durable replay/idempotency storage, and append-only robotics audit events.
- [ ] Add simulator and hardware-in-the-loop test harness before any physical integration.
- [ ] Implement a separately secured device gateway only after safety review.

**Acceptance:** AI-generated intent remains non-executable; device identity, authorization, freshness, sequence, interlocks, emergency-stop state, and configured motion bounds are checked before any future dispatch authorization. No hardware dispatch is part of this phase.

## Explicit non-goals for the first release

- A model marketplace or benchmark leaderboard.
- Unrestricted autonomous agents.
- Background scraping of logged-in provider sessions.
- Automatic deployment or production changes.
- A premature microservice fleet.

## Verification levels\n\n- **WRITTEN:** source/configuration and tests exist; execution is not implied.\n- **TESTED:** the named command ran successfully on the exact commit.\n- **VALIDATED:** the end-to-end behavior was exercised against its real dependencies and acceptance criteria.\n\nA checkmark means the item is implemented or configured, not automatically tested or validated.\n\n## Autonomous execution — audited status

The previous phase checkboxes describe broad milestones, not proof that individual foundations are absent. The current master includes:

- [x] Provider-neutral AI request/response contract.
- [x] Server-side HTTP runtime for Anthropic Messages and OpenAI Chat Completions-compatible APIs.
- [x] Provider/model registry with abilities, categories, context limits, privacy terms, health and approval state.
- [x] Configured-provider model catalog discovery; discovered models remain candidates pending review.
- [x] Per-task model discovery from explicitly registered active providers.
- [x] Deterministic model assignment using capability, privacy, budget, category and historical performance filters.
- [x] Persisted supervisor stages, provider execution, artifact creation, independent model review, bounded repair rounds and startup recovery.
- [x] MongoDB task execution lease primitives.
- [ ] One unified provider adapter dispatch boundary for all supervisor roles.
- [ ] General agent/tool capability manifests and governed agent enrollment.
- [ ] Persisted general task DAG with independently scheduled dependency nodes.
- [ ] MongoDB distributed leases and fencing for supervisor runs.
- [ ] Sandboxed repository build/test/repair tool execution with retained evidence.
- [ ] Full current-SHA CI, staging, recovery, security, multi-instance and production verification.

The exact boundaries, safety requirements and acceptance criteria are maintained in [Autonomous execution capability audit](AUTONOMOUS_EXECUTION.md). Do not treat model catalog discovery as arbitrary agent discovery, model HTTP calls as general tool execution, process-local supervisor mutexes as distributed leases, or configured CI as a successful current build.\n\n**Current verification snapshot (2026-12-01):** WRITTEN — the CI workflow includes Rust format/check/Clippy/tests and web/mobile checks; task-graph source and tests are committed. TESTED — no current-master command could be run in this execution environment: GitHub DNS resolution failed during clone and Cargo is not installed. VALIDATED — no end-to-end or production validation is claimed. Web has a build script that runs TypeScript project compilation; mobile has a typecheck script. Neither package currently defines a `lint` script, so a separate frontend lint result cannot be claimed.
