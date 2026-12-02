# ADR-0004: Independent deliverable verification and bounded repair

**Status:** Accepted  
**Date:** 2026-12-02

## Context

The legacy supervisor review stage does not guarantee that a checker is independent from the planner and all implementers. A run also needs a fail-closed way to determine whether every per-deliverable acceptance criterion is met.

## Decision

- Select the checker through the existing model registry using the supervisor assignment role and the run's persisted assignment profile.
- Exclude the planner model ID and every worker model ID. Prefer a checker from a provider not used by any participant; allow a same-provider model only when no independent provider is eligible.
- Fail verification if no independent model is eligible. Never silently reuse the planner or a worker.
- Require a structured verdict for every acceptance criterion, with one of `met`, `not_met` or `unverifiable`, and evidence references. Missing or duplicated criteria are invalid.
- Require deterministic checks to pass as well as all criterion verdicts before accepting.
- Target repairs to only the specialist nodes owning failed criteria. Persist a repair-round marker in the task graph so crash recovery is idempotent.
- Cap repairs at two rounds and end unresolved runs as `needs_human`.

## Consequences

Checker identity and verdicts are persisted with the run. The legacy review route remains for runs without structured specialist plans. Provider failures remain structured failures and do not synthesize a verdict. The test suite covers selection and state transitions; the complete provider-driven flow still needs the Phase 6 integration test.
