# ADR-0007: Deterministic mock-provider flow proof

**Status:** Accepted  
**Date:** 2026-12-02

## Context

The complete supervisor flow needs a repeatable integration-level proof without depending on external model vendors, credentials, rate limits or non-deterministic model output.

## Decision

- Exercise the supervisor domain state machine and task-graph repair lifecycle with a queue-backed mock implementation of the provider-neutral `AiProvider` interface.
- The fixture covers an ecommerce prompt, five explicit specialist roles, two discussion rounds, a shared contract, five worker results, an independent checker returning one failed criterion, a targeted repair, a passing final checker verdict, and the expected accepted-memory/structural-link records.
- Use an in-memory sink in this end-to-end state-flow test so it remains deterministic and does not depend on a live database.
- Separately run a MongoDB-backed integration test for actual chat-vector persistence, similarity-link upserts, owner/workspace isolation and idempotent backfill. CI provides a disposable MongoDB service.

## Consequences

The mock-provider test proves the complete orchestration state transition and memory/link acceptance contract, not the MongoDB persistence adapter. The separate MongoDB test proves the link adapter behavior. A future full service-level test may combine the HTTP handler, mock provider registry and MongoDB repositories in one test fixture.
