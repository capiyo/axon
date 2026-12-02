# ADR-0005: Workspace-scoped Qoin memory relationship graph

**Status:** Accepted  
**Date:** 2026-12-02

## Context

Similarity-only chat retrieval cannot explain or traverse explicit relationships between conversations, supervisor runs, contracts, deliverables and repairs.

## Decision

- Store directed links in MongoDB `memory_links` with workspace, optional owner, endpoints, kind, score, vector model version and creation time.
- Enforce a unique natural key `(from_id, to_id, kind)` and use upserts for idempotent indexing and supervisor retries.
- Generate `similar` links only within the same workspace, chat owner and vector model version. Apply the existing Qoin memory minimum alignment, maximum angle and minimum magnitude settings; retain only top-K passing links.
- Re-run link generation when backfilling a vector that is already current.
- Use one-hop retrieval expansion from direct hits only. Never recursively follow a newly expanded node. Apply the existing result-count and token budgets and record followed edges in the retrieval trace.
- Use real neighbor IDs in QKV dependency connectivity and the Qoin feature's dependency-link count.
- Write structural `derived_from`, `contract_of`, `deliverable_of` and `repair_of` edges from supervisor lifecycle events.
- Keep private chat edges owner-scoped. Shared accepted deliverables remain `task_shared`; original prompts remain `task_shared` within their run scope; unresolved verdicts remain private to their creator.

## Consequences

The lexical provider remains the default. It is deterministic lexical hashing, not semantic embedding; it has weaker paraphrase and multilingual recall. Model versions are never compared together. MongoDB index migration handles the unique edge key. Similarity indexing runs in the existing background indexing path, so it does not block message persistence.
