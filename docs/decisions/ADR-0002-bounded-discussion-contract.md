# ADR-0002: Bounded specialist discussion and shared contract gate

- **Status:** Accepted
- **Date:** 2026-12-02
- **Scope:** Supervisor run lifecycle and contract persistence

## Context

The previous supervisor state machine moved directly from merged checklists to worker execution. Specialists could therefore implement incompatible API shapes, schemas, authentication assumptions, or naming conventions. The new workflow requires an explicit agreement before any worker begins.

## Decision

1. Add a persisted `Discussing` stage between checklist merge and worker execution. The supervisor run remains the authoritative lifecycle aggregate.
2. Require a structured planner graph with a deliverable for every specialist before discussion begins.
3. Require one structured proposal per planned specialist per round. Proposals include exposed/needed interfaces, endpoint request/response shapes, data schemas, authentication model, naming conventions, assumptions and conflicts.
4. Bound discussion to two rounds by default and 16,000 serialized characters per round. The merge is deterministic and sorts by node identity and stable contract keys.
5. Merge compatible proposals into a `ContractDraft`. Endpoint/schema/auth/naming disagreements become explicit conflict keys rather than being silently overwritten.
6. If conflicts remain after the final round, an arbiter must be assigned to a model ID not used by any discussion participant. Every resolution records the arbiter model ID, chosen resolution and rationale.
7. Install a versioned contract before transitioning to `ReadyForWorkers`. Worker result submission is rejected without an installed contract. The installed contract is immutable through the run's worker/repair lifecycle.
8. Persist the contract as an immutable `MemoryDocument` version with `task_shared` scope, keyed to the supervisor run. It is visible to this run's specialists but is not promoted to general workspace context.

## Consequences

- Legacy run documents deserialize with empty discussion fields and a two-round default.
- Existing checklist/worker flows must pass through the contract gate before worker results can be accepted.
- A run with unresolved conflicts cannot start workers. If no independent arbiter is available, the run must eventually surface as `NeedsHuman` rather than silently choosing a party's proposal.
- Contract memory uses the active QKV vector model version; it must never be compared with vectors from another model version.
