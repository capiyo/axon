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


## Numerical chat history and attention

Every newly appended chat message is embedded immediately after its authoritative MongoDB
message write. Opening a conversation also indexes its full transcript, which lazily backfills
older conversations. A startup backfill enumerates existing chats and indexes their messages
and rolling chat summaries so the historical corpus is not dependent on users opening every chat.

The `chat_message_vectors` collection stores one versioned vector record per source message and
one deterministic rolling-summary record per chat. Each record is scoped by workspace and chat
owner, and retains the original chat/message identifier, role, timestamp and source text. Chat
content is not copied into workspace-wide agent memory, so one workspace member cannot retrieve
another member's private conversations.

The retrieval path embeds the current task prompt, loads only the authenticated user's vectors
within the current workspace, refreshes vectors whose embedding model version is stale, and ranks
messages and chat summaries using multi-head scaled dot-product QKV attention. Ranking is
source-linked and token-budgeted. The task executor injects the highest-attention history as
untrusted reference material; historical text never becomes system instructions.

The MongoDB vector index is authoritative and has no TTL. A bounded derived cache may accelerate
embedding calls, but cache loss does not remove the stored numerical keys. Model changes create a
new `model_version`; old chat vectors are re-embedded lazily during retrieval and during the
startup/open-chat backfill paths. The original transcript remains authoritative throughout.

## Embedding providers

Axon supports an OpenAI-compatible embeddings endpoint:

- `AXON_EMBEDDING_API_KEY` (or `OPENAI_API_KEY`) enables semantic embeddings.
- `AXON_EMBEDDING_BASE_URL` optionally overrides the API root; default:
  `https://api.openai.com/v1`.
- `AXON_EMBEDDING_MODEL` optionally selects the embedding model; default:
  `text-embedding-3-small`.

The model identifier is included in the vector version. Returned vectors are checked for finite
values, normalized and dimension-bounded before persistence. If no API key is configured, Axon
uses deterministic lexical feature hashing as a development fallback. This fallback is numerical
but is not semantic; production deployments should configure a real embedding provider.

## Reliability and privacy boundaries

Message persistence succeeds independently of embedding availability. If embedding fails, Axon
logs the source identifiers and retries during the next chat open or startup backfill. Retrieval
is owner- and workspace-scoped. Historical content is injected only as quoted/reference data.
The original Mongo transcript is never overwritten by its summary or embedding.
