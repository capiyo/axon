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

## Non-goals

- Unrestricted autonomous internet crawling or hidden access to private provider sessions.
- Arbitrary code execution on the API host.
- Automatic production deployments, payments, destructive database actions or robotics actuation.
- Treating a model catalog entry, provider name or self-reported skill as proof of identity, capability or authorization.
