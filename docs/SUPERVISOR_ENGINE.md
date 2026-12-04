# Future Supervisor Engine

**Current change status:** Persistent DAG checkpointing and restart recovery are implemented (unbuilt). No build or tests have been run for this change.

## Purpose

Future treats completion as a claim that must be independently checked, not as a statement made by the worker that performed the task. The supervisor engine is deterministic policy code in the Rust/Axum authority. Model providers may propose checklists and reviews, but they cannot change the merge, retry limit, evidence requirements, or final state rules.

## Execution contract

A supervisor run is designed around this sequence:

1. Two independent checklist writers produce separate acceptance checklists.
2. Future merges the proposals deterministically. An item is `REQUIRED` only when both writers independently include the same normalized key and mark it required. Every other proposed item is `OPTIONAL`.
3. Two workers receive the merged checklist and bounded task context. They execute independently and return artifacts/evidence.
4. Future runs deterministic checks against the resulting artifacts (tests, builds, formatting, schema and policy checks). Model assertions are not deterministic checks.
5. Two independent supervisors review the worker outputs and check evidence.
6. Future accepts only when both supervisors approve with evidence and every deterministic check passes.
7. A failed check or a request for changes causes a repair round. At most two repair rounds are allowed. A run that still fails after the second repair is marked failed; there is no unbounded retry loop.

The Rust implementation in `backend/axum/src/supervisor/domain.rs` provides the deterministic checklist merge, two-worker evidence validation, final review decision functions, and a guarded run state machine. Workspace-scoped Axum routes persist run snapshots through the MongoDB entity store and write corresponding audit events. The core is intentionally provider-neutral and has no direct model API dependency.

## Deterministic checklist merge

Checklist keys are trimmed and normalized to lowercase ASCII. Valid keys contain only letters, digits, dots, underscores and hyphens. Duplicate keys from one writer are rejected rather than silently collapsed. Acceptance criteria are unioned, sorted and deduplicated. Output ordering is lexical, so swapping writer order does not change the merged result.

The merge rule is:

| Writer A | Writer B | Merged priority |
| --- | --- | --- |
| required | required | REQUIRED |
| required | optional | OPTIONAL |
| required | absent | OPTIONAL |
| optional | required | OPTIONAL |
| optional | optional | OPTIONAL |
| absent | required | OPTIONAL |

## Evidence and final decision

Each supervisor review must come from a distinct, non-empty supervisor identity and cite at least one known deterministic check with a non-empty source and observation. Unknown check references and evidence-free reviews are rejected.

The decision function returns:

- `accepted`: both reviews approve and all deterministic checks pass.
- `repair_required`: a check fails or either supervisor requests changes, while fewer than two repair rounds have been used.
- `failed`: the same conditions remain after two repair rounds.

A review cannot turn a failed deterministic check into a pass. An empty review set, a single review, duplicate supervisor identities, invalid check identifiers, or a repair count above two is rejected.

## Security boundaries

- Checklist proposals, worker outputs and supervisor reviews are untrusted model/provider input.
- Future owns run identity, workspace authorization, state transitions, retry count and final decision.
- Provider credentials are never placed in task context or returned to the browser.
- Evidence records must point to artifacts or deterministic check results that Future can resolve; a free-form model assertion is not proof.
- Worker and supervisor roles must use independent provider calls or independently configured agents. Reusing one response under two labels does not satisfy independence.
- No worker or supervisor receives broad workspace access by default. Context is scoped to the task and explicitly selected artifacts.

## API surface

All endpoints require a Firebase ID token and workspace membership. The API derives the human actor from the verified token; caller-supplied writer, worker and supervisor identifiers are workflow provenance labels, not authentication credentials.

- `POST /api/v1/workspaces/{workspace_id}/supervisor-runs` — create a run with a title and objective.
- `GET /api/v1/workspaces/{workspace_id}/supervisor-runs` — list runs in the workspace.
- `GET /api/v1/workspaces/{workspace_id}/supervisor-runs/{run_id}` — retrieve a run.
- `POST .../{run_id}/checklists` — submit one writer's checklist proposal.
- `POST .../{run_id}/workers` — submit one worker's result and artifact references.
- `POST .../{run_id}/checks` — record deterministic check outcomes and evidence URIs.
- `POST .../{run_id}/reviews` — submit an evidence-bearing supervisor review.
- `POST .../{run_id}/repair` — begin a bounded repair round after a repair-required decision.

Run state is stored as a typed entity in MongoDB and each state transition is accompanied by an audit event. In-process transitions are serialized to prevent concurrent requests from overwriting one another. The current deployment remains single-instance; multi-instance optimistic concurrency is a production gate.

## Current implementation boundary

The deterministic core, guarded state machine, workspace-scoped API, MongoDB persistence and unit tests are present. Provider calls, automatic parallel worker dispatch, registered-agent credential binding, CI/build/test runner integration, repair-task generation, and the web/mobile supervisor dashboard are not yet complete. The API currently accepts role-labelled submissions from an authenticated workspace user; distinct labels alone do not prove that separate model instances performed the work. Do not claim full autonomous supervision until those execution and independence controls are wired and tested.


## Persistent task DAG (implemented, unbuilt)

Supervisor task graphs are stored in MongoDB `supervisor_task_graphs`, keyed by `run_id`. Each checkpoint contains graph version and node records (dependencies, state, attempt budget, assigned agent, output artifact references and last error). Startup recovery requeues interrupted running nodes without resetting attempt counts. The bounded DAG dispatcher checkpoints running state before concurrent execution and each node result before unblocking dependents. Wiring a concrete authorized agent/tool executor and distributed run fencing remains separate work.


## Supervisor-run fencing (implemented, unbuilt)

The task-graph document owns the run lease. Atomic `find_one_and_update` claims increment a monotonic fencing token only after expiry. Heartbeats renew only the current owner/token pair. Releases preserve the token, and graph checkpoints match run ID, owner, token and unexpired lease in the same MongoDB document. A takeover therefore invalidates stale graph writers. Worker executors receive the fencing token and must apply it to any additional side-effecting repository writes.


## Supervisor-run fencing (implemented, unbuilt)

The task-graph document owns the run lease. Atomic `find_one_and_update` claims increment a monotonic fencing token only after expiry. Heartbeats renew only the current owner/token pair. Releases preserve the token, and graph checkpoints match run ID, owner, token and unexpired lease in the same MongoDB document. A takeover invalidates stale graph writers. Worker executors receive the fencing token and must apply it to any additional side-effecting repository writes.


## Provider configuration and stable identities (implemented, unbuilt)

The provider loader reads `config/providers.json`, overridden by `FUTURE_PROVIDERS_FILE`. A missing file is an empty cloud-provider pool with a warning. API keys may be supplied in the local file or through the documented provider-specific environment variables; placeholder keys are skipped. Local loopback providers may omit keys. The loader never serializes or logs credentials.

Each configured provider/model pair receives a deterministic UUIDv5 agent identity derived from `<provider-id>:<model-id>` under the fixed Future provider-agent namespace. The external provider id remains a string and is distinct from the agent UUID. `free_only` filters explicit models to those marked `free: true`.

A non-replica-set MongoDB deployment disables task-graph autonomous execution and fenced artifact writes while leaving the ordinary API online. `GET /api/v1/admin/providers` reports `execution_enabled` and the reason. The current implementation uses transactions for fenced artifacts only when replica-set support is present.

**Documented alternative (not implemented):** store each task node's output/verdict subdocument inside its task-graph document and use one conditional atomic document update that matches the current fencing token. This avoids multi-document transactions but changes the artifact storage/query contract.


## Provider/model Agent synchronization and runtime reload (implemented, unbuilt)

At startup and through platform-admin `POST /api/v1/admin/providers/reload`, Future reads the configured provider file, upserts each provider/model pair as an Agent using its stable UUIDv5 identity, and constructs an in-memory `AgentRuntime` for each usable model. Existing Agent success statistics, creation metadata and status are preserved on reload. Provider/model pairs that disappear from the configuration are retained and marked disabled. Provider credentials remain encapsulated by process-local runtime objects and are not written to Agent documents or audit metadata.

`GET /api/v1/admin/providers` includes configured Agent count, active runtime count and sanitized configuration warnings in addition to the existing provider registry and execution status. The reload endpoint and status endpoint require platform-admin authorization. The configured provider `kind` selects the runtime wire protocol, including explicit Anthropic-compatible configuration.

This stage does not yet implement model discovery, canary probing, quota counters, task routing, concrete task execution or independent verification. All changes in this section are **implemented (unbuilt)**; no build or tests have been run.


## Provider model discovery and canary (implemented, unbuilt)

Providers with `discover_models: true` are queried through their configured `/models` endpoint during startup/reload. OpenAI-compatible `data` and `models` response collections are accepted. Newly discovered IDs are merged with explicit model configuration and receive deterministic Agent identities. Discovery failures are isolated to that provider and reported as sanitized admin warnings. Providers marked `free_only` do not accept discovered models because the discovery response does not establish free-tier eligibility; they remain restricted to explicitly configured models marked `free: true`.

Each runtime candidate must pass a bounded canary call before it is placed in the live runtime map. Canary retries use short exponential backoff and report only a generic failure reason; request content and credentials are not included in warnings. This check performs a real provider request on startup/reload and may incur provider usage charges. These changes are **implemented (unbuilt)**.


## Explicit planner policy on DAG nodes (implemented, unbuilt)

Every `TaskNode` now carries typed `role` (`planner`, `coder`, `reviewer`, `tester`, `researcher`, or `general`), `required_skills`, optional `min_context_tokens`, and `privacy` (`private` or `public`). These are structured planner fields and are never inferred from the node objective. Missing fields in legacy stored graphs default to `general`, no required skills, no minimum context, and **private** privacy. Unknown role/privacy values fail deserialization; graph creation rejects empty objectives and malformed skill entries.

Nodes with no eligible provider can be checkpointed as `blocked_no_eligible_agent` without consuming a task attempt. The reason, role and privacy are included in the platform-admin provider status response. Blocked nodes are re-evaluated when their graph is resumed; the admin provider reload endpoint also schedules incomplete graphs so a newly eligible provider can make them runnable. This policy schema and blocked-state handling are **implemented (unbuilt)**.

The authenticated task-graph creation endpoint accepts planner-produced node JSON directly, or invokes a private-safe Planner Agent when the request omits `nodes` (an empty JSON object is sufficient to request model planning). A successfully persisted graph starts automatically under its fenced lease. The model is prompted to emit a structured node array with explicit policy fields and UUID dependencies; Future validates the response through `TaskGraph::from_planner` before persistence. The older checklist planner remains a separate workflow for the legacy supervisor pipeline.


## Persistent provider quota counters (implemented, unbuilt)

MongoDB collection `provider_daily_usage` stores request and token counters keyed by stable Agent UUID and UTC usage date, with a unique compound index. Daily quota reservation atomically checks configured request/token ceilings and increments both counters only when the reservation is eligible. After a provider response, token usage can be reconciled against the estimate. Counters are independent of provider configuration reload, so Agent upserts do not erase daily quota history.

The MongoDB repository and AppState expose read, reserve and reconcile operations. The unique index is created during API startup. Routing has not yet been connected to these operations in this stage; that occurs in the router/executor work. This change is **implemented (unbuilt)**.


## Policy-aware provider router (implemented, unbuilt)

The provider router evaluates configured live Agent records against explicit TaskNode policy: exact role (empty role metadata permits General only), every required skill, minimum context, active status, and private/public data terms. Private nodes are eligible only for local agents or providers explicitly configured with `data_may_be_trained_on: false`; cloud agents with unknown/default training terms are rejected. No cloud fallback is permitted.

The router also filters provider cooldowns, process-local per-minute request/token windows and persisted daily request/token counters. Runtime calls are additionally gated by per-provider semaphores configured through `max_parallel_per_provider`, including planner and verifier requests. Eligible candidates are scored using verified success history, latency, context headroom and provider-spreading pressure, with stable UUID tie-breaking. Minute admission is reserved under a shared lock. When no candidate qualifies, it returns the explicit `blocked_no_eligible_agent` reason consumed by the DAG scheduler.

Unit tests as code cover private-data exclusion, role and required-skill filtering, and minimum-context filtering. The router policy is **implemented (unbuilt)**; its invocation by the concrete TaskNodeExecutor is part of the next execution stage.


## Structured provider execution and fenced DAG executor (implemented, unbuilt)

The existing `AgentRuntime` now exposes `execute_detailed`, returning content, input/output token counts, whether token counts were estimated, latency and available rate-limit headers. The existing public `execute` method remains source-compatible and delegates to the detailed method. Structured `ProviderError` variants classify rate limits (including numeric Retry-After), timeouts, unauthorized responses, context overflow, server failures, malformed responses and sanitized other failures. No error variant contains credentials or request bodies. Missing usage fields fall back to a character-based token estimate.

`ProviderTaskNodeExecutor` implements the existing `TaskNodeExecutor` interface. It uses the policy router, reserves persisted daily quota, records each provider attempt without prompt or credential data, fails over across eligible agents on rate limits/timeouts/server failures, applies provider-wide cooldowns, reconciles token usage and writes the final Output artifact through the existing fenced MongoDB transaction. A provider rate limit that exhausts the eligible pool returns the blocked state and restores the node attempt counter, so throttling does not consume the bounded task retry budget.

Authenticated workspace endpoints now accept structured planner node output at `POST /api/v1/workspaces/{workspace_id}/supervisor-runs/{run_id}/task-graph` and execute the persisted graph at `POST .../{run_id}/task-graph/execute`. Startup recovery resumes incomplete graphs with the concrete executor. The planner node JSON contract includes role, required skills, minimum context and privacy; no policy is derived from task prose.

Unit tests as code cover HTTP status mapping, Retry-After extraction and rate-limit blocking without consuming a task retry. These changes are **implemented (unbuilt)**.


## Independent verification and verified-only capability statistics (implemented, unbuilt)

Every provider-produced Output artifact is passed to a separate Reviewer Agent before the DAG node can succeed. The verifier is a different Agent and Future first excludes every Agent belonging to the producer's provider; only when no eligible cross-provider reviewer exists does it permit a distinct Agent on the same provider. The verifier receives the node objective and persisted output, returns a structured first-line PASS/FAIL verdict, and writes a fenced `ArtifactKind::Verdict` artifact with `verdict_passed`.

A failed verdict is retained with the output and fed into the next bounded node attempt as repair context. A missing eligible verifier or exhausted verifier quota/rate limit blocks the node without consuming a retry. Existing Output/Verdict artifacts are reused on resume, avoiding duplicate work after a blocked verification stage.

Producer success rate, verified-run count and average latency are updated only after an independent verdict is recorded. The durable provider-attempt record stores the verified outcome, and the Agent statistics are updated from that verified result; unverified model claims do not affect capability scores. These changes are **implemented (unbuilt)**.


The admin status response also includes a redacted per-model Agent inventory (provider/model IDs, role and skill capabilities, context limit, privacy flags, quotas, runtime availability and verified capability metrics). API keys and request content are not included. This is **implemented (unbuilt)**.


## Run evidence indexing — 2026-12-03

**TESTED:** Terminal supervisor runs now enqueue their prompt, assignment decisions, deterministic checks, review verdicts and accepted worker outputs as private memory-index items. Task-graph execution and restart recovery also enqueue graph decisions, verifier verdicts and only those outputs whose matching attempt has a passed verdict. The index items are not visible transcript messages.

The MongoDB outbox uses deterministic UUIDv5 identifiers, SHA-256 content hashes and explicit pending/indexed/failed states. The existing asynchronous chat-vector worker indexes each item through MemoryStore::index_chat_message; the chat geometry worker can then include those vectors in the originating chat's centroid and graph.

**WRITTEN:** Unit tests cover stable IDs, unchanged-content idempotence, changed-content reindexing and owner-scope isolation.

**VALIDATED:** No MongoDB replica-set integration or live supervisor run has exercised the full persistence and geometry path. No provider canary or real inference request was executed during this implementation.


## Governed discovery and evidence-backed Agent routing — 2026-12-03

**WRITTEN:** Provider-catalog models are represented as discovered Agent candidates and linked to the model registry by the exact registered provider endpoint and model name. A registry ModelProvider must be active and discovery-enabled. Missing model records are created as Candidate records with no claimed abilities and a general evaluation category. Provider terms must be reviewed before a discovered candidate can enter the existing bounded canary path.

Canary outcomes are persisted on Agent records. A discovered Agent is not selectable until its linked ModelRecord is approved, healthy and unflagged, the provider remains active with reviewed terms, the Agent canary passed, and a runtime is available. The model review handler rejects approval when any linked discovered Agent has not passed canary and updates the model and linked Agent statuses together. The router rechecks registry eligibility and fails closed if the registry cannot be read.

Discovered Agents start with no claimed roles or skills. A passed task-graph verdict can add the node role and required skills only when the task node is Public; the Agent stores the corresponding output/verdict artifact IDs as capability evidence. Private task outputs do not update global Agent capabilities. Existing private-data routing checks remain in place: private nodes require local execution or data_may_be_trained_on=false. Credentials are not copied into Agent evidence or audit metadata.

**TESTED:** GitHub Actions run 47152607092 on commit d68d021a07683c28e10e1c41c955e8fc5a47f151 passed Rust format, check, standard Clippy and workspace tests. Unit tests cover candidate canary/approval gating and idempotent verified-capability updates.

**VALIDATED:** No provider canary, live inference call, MongoDB-backed registry approval or multi-workspace routing test was executed during this work.
