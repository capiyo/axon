# Memory and persistence test plan

Future uses MongoDB as its only persistence backend. Tests must not create SQLite databases, run SQL migrations, or use a second persistence implementation as a fallback.

## Unit and contract coverage

- Validate memory document schema, version ordering, content hashes, scope values and lifecycle transitions.
- Validate deterministic lexical QKV behavior, Qoin scoring policy validation, provenance and bounded context serialization.
- Validate that workspace, agent, task and project scopes are enforced for create, approve, retrieve, search and version history.
- Validate that revoked memberships cannot retrieve previously visible resources.
- Validate that health remains live while readiness fails closed when a required MongoDB repository is missing or unreachable.

## MongoDB integration coverage

Run against a disposable MongoDB replica set or sharded test deployment that supports transactions.

- Create users and personal workspaces concurrently; assert one identity/workspace invariant.
- Commit entity changes and audit events together; force a write failure and verify neither side is partially committed.
- Verify unique indexes and idempotent writes under retries.
- Verify task lease ownership, expiry and concurrent claims.
- Verify memory document creation, approval, immutable version history, hash verification, search and session-pinned retrieval.
- Verify process restart restores durable entities and audit history from MongoDB.
- Stop MongoDB during requests and verify errors are surfaced without in-memory fallback.
- Restore a backup into an isolated database and verify workspace, audit, chat and memory document integrity.

## Hosted smoke tests

- Confirm `/health` returns liveness and `/ready` returns HTTP 200 only when both core and memory-document repositories are reachable.
- Verify Google sign-in from web and mobile clients against the hosted API.
- Verify workspace isolation using two independent test accounts.
- Verify CORS allows the deployed web origin and rejects unconfigured origins.
- Confirm logs contain no MongoDB URI, OAuth secrets, bearer tokens or private message content.

A green compile or unit-test run does not replace MongoDB integration tests, backup/restore drills, hosted sign-in tests, security review or load testing.
