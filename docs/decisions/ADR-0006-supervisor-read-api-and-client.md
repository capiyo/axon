# ADR-0006: Authenticated supervisor read surface

**Status:** Accepted  
**Date:** 2026-12-02

## Context

The orchestration lifecycle needs to be visible to a workspace member without exposing another member's private chat-linked run or memory relationships.

## Decision

- Expose separate read endpoints for the immutable contract, discussion transcript, deliverable status and source-chat links under the existing workspace supervisor routes.
- Require authenticated workspace membership and run ownership. For chat links, also resolve the source chat through the requesting owner. Return 404 for out-of-scope resources.
- Keep the current web/mobile session panels and add the status labels, contract and per-deliverable verdict details there. Do not redesign the clients.

## Consequences

The read API is additive. The current ChatDetail payload continues to carry recent supervisor run summaries for the session panel. The UI remains a read-only view of the server-owned contract and verdicts.
