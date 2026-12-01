# Memory architecture

MongoDB is the sole persistence backend for Axon's memory system and all other durable application state. No SQLite metadata store, SQL outbox, local database file or dual-database synchronization path is part of the supported architecture.

## Repositories

- `MongoEntityRepository` persists core entities, user/workspace identity, memberships, audit events, task leases and model usage.
- `MemoryStore` persists agent memory and grants.
- `MemoryRepository` persists imported conversation and capability memory.
- `MongoMemoryDocumentRepository` persists immutable, versioned memory documents and their lifecycle metadata.
- All repositories use the configured MongoDB backend/database. MongoDB is authoritative; process-local state is a cache only.

## Document lifecycle

Memory documents are versioned records with workspace and resource scope, content hash, provenance, approval state and lifecycle metadata. Writes and lifecycle transitions are authorized against the current workspace/agent/task/project scope. Versions are immutable: edits create a new version rather than rewriting prior content.

The API supports approved-document retrieval and search through deterministic lexical QKV attention and the Qoin memory-intelligence scorer. The current key provider is deterministic lexical hashing, not a neural embedding model. Session context can pin exact document versions and include provenance and score explanations.

## Authorization

Workspace membership and the document's scope are checked on create, approve, retrieve, search and history operations. Agent-private and task-shared documents are additionally constrained to the relevant agent/task. Project-scoped operations must re-check active project membership; revocation must prevent subsequent retrieval even if an older session referenced the document.

## Consistency and failure behavior

MongoDB is the source of truth. The API must fail closed when the database or a required repository is unavailable. Multi-document writes use MongoDB transactions, so production and local development deployments must support transactions through a replica set or sharded cluster.

No durable write may silently fall back to process memory or a second database. Any future asynchronous projection or outbox must itself be persisted in MongoDB and must preserve idempotency, source ordering, retry state and audit provenance.

## Production limitations

The existence of versioned storage and lexical retrieval does not imply neural embeddings, managed vector indexing, autonomous memory repair or complete retention/purge operations. Validate database outage/restart behavior, transaction retries, index management, tenant isolation and backup/restore before production use.
