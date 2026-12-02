# ADR-0003: Bounded provider calls and fenced specialist execution

- **Status:** Accepted
- **Date:** 2026-12-02
- **Scope:** Planner, discussion, arbitration and specialist worker execution

## Context

Model providers can time out, rate-limit, return malformed output, or become unavailable. Render can run multiple API instances, so a process-local supervisor mutex is not sufficient to protect persisted task-graph checkpoints. The new flow must resume safely without replaying accepted artifacts or allowing the legacy provider-pool executor to bypass the shared contract.

## Decision

1. Resolve planner, specialist, arbiter and checker model IDs through the existing model registry and AssignmentRole / TaskLevel policy. The orchestration flow contains no vendor-specific model selection.
2. Give every new-flow model call a 90-second timeout and at most one retry. Retry only bounded transient failures; do not synthesize a response after failure.
3. Persist typed provider failure metadata: stage, model ID, optional node ID, attempts, failure kind, retryability and timestamp. Never put prompts, chat text, provider response bodies or secrets in failure/audit metadata.
4. Treat malformed structured output as a failed provider result. Reject it and leave the run resumable; never convert it into an empty or fabricated deliverable.
5. Use the MongoDB task-graph lease and fencing token for specialist execution. Renew the lease while a provider call is running and write checkpoints only through save_fenced.
6. Route graphs belonging to a supervisor run with planned specialist nodes through the contract-gated supervisor resumer. The legacy task-graph resumer must skip those graphs so it cannot start workers without the contract.
7. Preserve the legacy execution path for previously stored runs that have no planned specialist nodes.

## Consequences

- A provider failure leaves a typed, resumable state and does not mark a run complete.
- A stale worker cannot overwrite a newer task-graph checkpoint after losing its fencing token.
- Task-graph artifact checkpoints can be reconciled with supervisor worker results after a process restart.
- Discussion/planning still use the supervisor's process-local run lock; a dedicated distributed supervisor-run lease remains a production hardening item.