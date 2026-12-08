# Autonomous execution capability audit

## Verification levels and current snapshot (2026-12-01)

- **WRITTEN:** implementation or test source exists; it has not necessarily been executed.
- **TESTED:** the relevant command ran and passed on the exact commit.
- **VALIDATED:** the capability worked end to end against its real dependencies and acceptance criteria.

Current state after the 2026-12-04 master integration: WRITTEN — provider/model registry, HTTP inference, two-round specialist discussion, immutable contract installation, specialist-specific persisted DAG, parallel dependency-ready execution, MongoDB lease fencing for worker checkpoints/artifacts, independent criterion-level checking, targeted bounded repair, fail-closed human-review state, Qoin memory relationship links, and web/mobile deliverable-status views are implemented. TESTED — the integrated master CI run is pending; the new code is not labelled tested until the exact SHA passes. VALIDATED — no production end-to-end workflow is claimed until Atlas, provider credentials, Firebase sign-in and the hosted Render revision are exercised.

This document distinguishes implemented foundations from capabilities that are safe to claim as complete. It is intentionally conservative: a persisted record or configured endpoint is not proof of successful live execution.

## Current implementation on master

| Capability | Current state | Boundary / remaining work |
|---|---|---|
| External agent discovery | WRITTEN (partial) | Registry-scoped model discovery exists | Future discovers models only from explicitly registered active providers and configured JSON catalog URLs. It does not discover arbitrary internet agents or private accounts. |
| Live provider execution | WRITTEN (partial) | Real HTTP inference exists | `AgentRuntime` invokes Anthropic Messages and OpenAI Chat Completions-compatible endpoints using server-side credentials. Provider reachability, billing, usage accounting, retries and all vendor-specific semantics still require integration tests. |
| Provider adapter system | WRITTEN (partial) | There is a provider-neutral `AiProvider` contract and an `AgentRuntime` implementation. The supervisor execution path currently invokes `AgentRuntime` directly; the contract is not yet the single runtime dispatch boundary for all adapters. |
| Dynamic capability registry | WRITTEN (partial) | Model records carry abilities, categories, context, region and health metadata. Catalog refresh is provider-configured; no general agent skill manifest, signed capability attestation or runtime skill lifecycle exists. |
| Task graph delegation | WRITTEN (implemented; CI pending) | Specialist plans become persisted MongoDB DAGs with explicit roles, skills, privacy, deliverables and dependencies. Ready nodes execute with bounded concurrency, retry limits and per-node artifact evidence. |
| Distributed execution leases | WRITTEN (partial; CI pending) | Specialist worker DAGs claim renewable MongoDB leases and fence checkpoints/artifact writes. Planning and discussion stages still use a process-local run mutex, so whole-run multi-instance safety remains incomplete. |
| Build/test/repair integration | WRITTEN (partial) | Specialist deliverables are checked independently against each declared acceptance criterion; failed criteria target bounded repair rounds and missing evidence fails closed. A permissioned sandboxed repository build/test toolchain is still absent. |
| Full production verification | BLOCKED / not validated | CI definitions exist, but this audit has not run the current full CI matrix, deployed the current commit, or completed production security, recovery, load and device checks. |

## 2026-12-04 integration details

The current master implementation adds a specialist workflow to the existing chat-linked supervisor pipeline:

1. The original prompt is persisted as private run memory.
2. A planner emits a bounded dependency graph with explicit specialist role and deliverable ownership.
3. Specialists exchange up to two bounded structured proposals about interfaces, schemas, authentication and assumptions.
4. An independent arbiter resolves remaining contract conflicts and installs an immutable shared contract.
5. Specialist workers execute dependency-ready nodes in parallel under a MongoDB fencing lease. Worker output is persisted as an artifact and may reference only declared contract items.
6. A separate checker verifies every acceptance criterion with evidence. Missing or unverifiable evidence cannot pass.
7. Failed criteria are sent only to the affected specialist for bounded repair. Exhausted or unavailable independent verification ends in `NeedsHuman`, not automatic acceptance.
8. Accepted deliverables, contract snapshots, verdicts and workspace-scoped relationship links are persisted for later Qoin retrieval.

The worker DAG lease does not yet fence every planning/discussion checkpoint across API instances. Provider execution also still uses the concrete `AgentRuntime` in supervisor code; the provider-neutral `AiProvider` trait is not yet the sole dispatch boundary. Production validation remains separate from code/CI verification.

## Required safety model

1. **Discovery is opt-in and attributable.** Only an owner/admin-authorized provider registration may supply catalog endpoints. Catalog data is untrusted input. Never scrape logged-in sessions or infer permission from discoverability.
2. **Registration is not approval.** New models/agents enter Candidate state. Validate schemas and endpoint policy; require explicit approval and privacy/data-terms review before assignment.
3. **Capabilities are evidence-backed.** Store issuer, source, version, observed time, verification status, supported operations, limits and expiry. A claimed skill must not silently grant a permission.
4. **Execution is least-privilege.** Provider credentials remain server-side. Tools require per-workspace grants, scoped inputs/outputs, explicit human approval for consequential actions, timeouts, output limits, rate limits and budget reservations.
5. **Task graphs are bounded.** Enforce maximum nodes/depth/fan-out, cycle rejection, deadlines, retry budgets, cancellation propagation and idempotency keys. A child task receives only its declared context bundle.
6. **Distributed workers use leases with fencing.** A lease must be atomically claimed in MongoDB, expire, renew, and be released only by its owner token. Every checkpoint/result write must reject stale fencing tokens. Process-local mutexes are only an optimization.
7. **Verification is independent.** A worker cannot self-approve. Deterministic checks must execute against real artifacts/commands and retain exit status, bounded logs, tool version and evidence digest. Independent review must cite that evidence.
8. **Repair is bounded and observable.** Retry only eligible failed nodes; cap attempts, elapsed time and spend. Preserve all attempts and never overwrite prior evidence.
9. **Production means measured.** Require successful CI, staging deployment, database restore/recovery drill, multi-instance contention test, authorization/security review, provider contract tests, and user-facing workflow verification.

## Implementation sequence and acceptance criteria

### A. Unified provider adapter boundary
- Route all supervisor roles through one adapter registry keyed by provider protocol.
- Add explicit capability negotiation, request/response normalization, timeout and retry classification, usage extraction and provider-specific idempotency behavior.
- Add contract tests using local mock HTTP servers for OpenAI-compatible and Anthropic protocols, including malformed responses, 429, 5xx, timeouts and empty content.
- Acceptance: all supervisor roles use the same interface; credentials never enter persisted records, prompts, client responses or logs.

### B. Governed discovery and capability lifecycle
- Keep provider registration owner/admin controlled; validate HTTPS endpoints and reject private/link-local/loopback targets in production to prevent SSRF.
- Add catalog source provenance, observed timestamp, catalog version, capability expiry and explicit review state.
- Distinguish model capability from agent/tool capability. Add signed/verified manifests for executable agents; do not auto-onboard arbitrary endpoints.
- Acceptance: discovery can only add quarantined candidates; approval, disablement and revocation are audited and immediately affect routing.

### C. Persisted task DAG
- Introduce versioned graph/node/edge contracts with topological validation, deterministic IDs, dependency states, bounded fan-out and context manifests.
- Persist graph and node attempts in MongoDB; schedule ready nodes concurrently within workspace/user budgets.
- Add cancellation, deadline, retry, idempotency and compensation semantics.
- Acceptance: a task with independent subtasks executes concurrently, dependent tasks wait, restart resumes only incomplete nodes, and every result is attributable to a node/agent/model.

### D. Distributed supervisor coordination
- Add a dedicated MongoDB supervisor-run lease with atomic claim, expiry, renewal, owner token and monotonically increasing fencing generation.
- Fence every checkpoint write and release; stale workers must be unable to persist results after lease loss.
- Keep per-process mutex only as a local optimization.
- Acceptance: two API instances racing on one run produce exactly one active owner; expired owners cannot commit; process crash resumes safely.

### E. Permissioned build/test/repair tools
- Define a tool registry and invocation contract. Start with isolated, read-only inspection and test commands; add patch application only through explicit workspace grants and review.
- Execute commands in a sandbox with no ambient secrets, bounded CPU/memory/time/output, restricted network and path confinement.
- Persist command, tool version, exit code, stdout/stderr digests, artifact IDs and timestamps.
- Feed structured failures to bounded repair nodes; rerun only affected tests.
- Acceptance: a sample repository task produces a patch proposal, test evidence and independent review without silently modifying production or deploying.

### F. Production verification
- Run Rust format/Clippy/tests, web build, mobile typecheck, desktop build and Python connector tests on the exact master SHA.
- Run MongoDB transaction, lease contention, expiry/fencing, restart and restore tests against a replica set.
- Run provider contract tests with mock servers and authorized staging credentials.
- Complete auth/workspace isolation, SSRF, secret-handling, rate-limit, budget and audit review.
- Deploy to staging, exercise the full user workflow, then separately approve production rollout.
- Acceptance: publish exact commit SHA, CI run links, test matrix, deployment revision and unresolved risks. Do not mark complete without these artifacts.

## Autonomy loop closure (model qualification, retry driver, delivery)

Three gaps kept a prompt from reaching a delivered answer without a person:

1. **No model could ever be approved.** Admin approval requires a passing `ModelEvaluation` for every claimed category, but no production code recorded evaluations (`record_evaluation` was only called from tests). `model_qualification.rs` now runs a deterministic, machine-graded baseline suite (`future-baseline-v1`, 8 probes, no user data, no model-graded scoring) against `Candidate` models of providers whose data terms a human has already reviewed, and records the result. A model clears the gate at 7/8.
   - `FUTURE_AUTO_APPROVE_QUALIFIED_MODELS=true` additionally promotes qualified models with the same gates as the admin path (terms reviewed, linked agents canary-passed, every category at or above 0.80, no open flag). The audit actor is `system:model-qualification`. It is **off by default**; provider terms review is always a human decision.
   - `FUTURE_QUALIFICATION_INTERVAL_SECS` (default 300, `0` disables), `FUTURE_QUALIFY_MAX_MODELS_PER_PASS` (3), `FUTURE_QUALIFY_COOLDOWN_SECS` (86400).
2. **Execution made one attempt.** `drive_run_autonomously` retries with exponential backoff (5s to 5min, `FUTURE_SUPERVISOR_MAX_ATTEMPTS`, default 6), waits out a previous worker's 120s lease on conflict instead of pausing (`FUTURE_SUPERVISOR_CONFLICT_WAITS`, default 12 x 15s), and posts at most two chat notices per streak. Restart recovery uses the same driver. A watchdog (`FUTURE_SUPERVISOR_WATCHDOG_SECS`, default 30, `0` disables) re-drives stalled runs after `FUTURE_SUPERVISOR_COOLDOWN_SECS` (900) up to `FUTURE_SUPERVISOR_MAX_REVIVALS` (4), and assigns an agent team to chat runs saved while no approved model existed (`FUTURE_SUPERVISOR_ASSIGN_WINDOW_SECS`, default 24h).
3. **Delivery clipped the answer.** The chat now receives the full accepted artifact text (bounded to 24,000 characters per deliverable with an explicit note), not the 4,000-character worker summary.

Verified: `cargo check`, and `cargo test -p future-api --lib` (218 passed) including new tests for probe grading, approval gating, backoff, single-driver ownership, revival caps and delivery bounding.
Not verified: behavior against a live MongoDB replica set, real provider credentials, a deployed Render service, or the web/mobile clients. Artifact writes are still not fenced by the lease token (`handlers/supervisor/base.rs`), and agents still have no tool layer.

## Provider circuit breaker

Broadcast execution sends each task to every connected runtime, so a provider that is down would otherwise cost a full timeout for each of its models at every node and stage. `provider_health.rs` counts consecutive infrastructure failures (timeouts, server errors, network failures) per provider across the planner, producer and verifier paths. After `FUTURE_PROVIDER_BREAKER_THRESHOLD` failures (default 3, `0` disables) the provider enters the existing cooldown for 30s doubling to a 600s cap (`FUTURE_PROVIDER_BREAKER_BASE_SECS`, `FUTURE_PROVIDER_BREAKER_MAX_SECS`); agent selection already skips cooled-down providers. When the cooldown ends the next call is a trial: success clears the streak, failure lengthens the cooldown. Rate limits, credential failures and malformed output do not count, and an existing longer cooldown is never shortened.

Verified by unit tests and `cargo check`; not exercised against real providers.

## Non-goals

- Unrestricted autonomous internet crawling or hidden access to private provider sessions.
- Arbitrary code execution on the API host.
- Automatic production deployments, payments, destructive database actions or robotics actuation.
- Treating a model catalog entry, provider name or self-reported skill as proof of identity, capability or authorization.

## Economic-feasibility and operational-proof work (2026-12-06)

This section tracks the requested routing, cost, evaluation, deletion and interaction improvements separately from the existing supervisor foundations. A feature is not marked tested merely because its source exists.

### Verified baseline

- CI run **47710613068** passed on commit `c68460b112f884b6a0304c2dd5796ad603793ac1`. The run executed `cargo fmt --all -- --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`, the live Mongo retrieval test, web cache tests/build, mobile TypeScript check, Python connector checks and Tauri desktop build.
- The Mongo integration-test trait import was added in that commit. This confirms the all-targets compile failure described in the preceding audit was fixed on that SHA.
- Later UI commits on this branch have not yet been covered by a CI run at the time of this update.

### Requested improvements and current status

| Improvement | Status on current master | Evidence / boundary |
|---|---|---|
| Complexity routing (chat, quick answer, research, build) | NOT IMPLEMENTED | Intake still excludes only trivial acknowledgements; other user messages start a supervisor run. |
| Provisional immediate answer upgraded in place | NOT IMPLEMENTED | No provisional/final message replacement contract is present. |
| Accepted-run cosine reuse | NOT IMPLEMENTED | Geometry retrieval exists, but no accepted-run cosine threshold reuse path or hit/miss receipt is verified. |
| Cheapest-approved cascade with bounded escalation | NOT IMPLEMENTED | Existing role assignment considers eligibility, cost and latency; a checker-failure escalation cascade with a per-run cap is not verified. |
| Debate early-stop by centroid movement | NOT IMPLEMENTED | Debate rounds remain bounded/fixed; no measured centroid convergence stop is verified. |
| Durable stage/run cost and latency receipts, budgets and admin kill switch | PARTIAL / NOT VERIFIED | Existing run data contains retrieval traces and repair counts, and provider usage/budget primitives exist. Complete per-stage receipts, hard per-user/per-run stops, alarm evidence and an admin kill switch are not verified as an integrated path. |
| Three-arm 30+ prompt evaluation harness and report | NOT IMPLEMENTED | No executed comparative evaluation or measured report is available. No performance/quality claims are made. |
| Chat/memory deletion with vector/link/geometry cleanup | PARTIAL | Memory-document lifecycle deletion exists; complete chat deletion and proof that all vector, link and geometry retrieval paths stop returning deleted content are not verified. |
| Web/mobile immediate state, active-stage indicator and agent avatars | PARTIAL / NOT VERIFIED | Existing realtime event streams and chat UI exist. Full immediate provisional answer and active-stage UX are not implemented. |
| Work activity collapsed by default | IMPLEMENTED, CI PENDING | Web Session Work activity uses a native collapsed-by-default disclosure. |
| Immediate chat received state and active-stage typing indicator | IMPLEMENTED, CI PENDING | Web and React Native optimistically show the user's prompt, replace it with the server response, show an animated sending state and active supervisor stage, and display involved-agent avatars. Failed sends remove the optimistic prompt. No dedicated component-level interaction test exists yet; CI typecheck/build is pending. |
| Debounced realtime refetch | IMPLEMENTED, CI PENDING | Web and React Native workspace event invalidation is coalesced over 180 ms; timers are cleared on unmount. |
| Dogfood code-review, web-research and restart-mid-run tests | PARTIAL | A Mongo lifecycle/restart integration test exists. Separate code-review and web-search dogfood scenarios are not verified. |

### Measurement policy

The evaluation report must include all three arms for the same fixed prompt set: full pipeline with retrieval, one strong model with retrieval, and full pipeline with retrieval disabled. Report acceptance rate, quality score, measured cost and latency for every arm, including cases where the pipeline loses. Do not publish synthetic or estimated measurements as observed results. If provider credentials, reviewed provider terms, or a live MongoDB replica set are unavailable, mark the corresponding evaluation as blocked rather than substituting fabricated data.

### Safety constraints retained

- Provider terms remain subject to explicit human review. Candidate discovery or auto-qualification must not bypass that gate.
- Model assignment remains restricted to approved, healthy and privacy-eligible providers.
- Missing independent verification, budget exhaustion, unavailable dependencies or uncertain deletion state must fail closed.
- MongoDB remains the authoritative backend persistence layer; do not reintroduce backend SQLite.

