# Memory architecture

MongoDB is the sole persistence backend for Future's memory system and all other durable application state. No SQLite metadata store, SQL outbox, local database file or dual-database synchronization path is part of the supported architecture.

## Repositories

- `MongoEntityRepository` persists core entities, user/workspace identity, memberships, audit events, task leases and model usage.
- `MemoryStore` persists agent memory and grants.
- `MemoryRepository` persists imported conversation and capability memory.
- `MongoMemoryDocumentRepository` persists immutable, versioned memory documents and their lifecycle metadata.
- All repositories use the configured MongoDB backend/database. MongoDB is authoritative; process-local state is a cache only.

## Document lifecycle

Memory documents are versioned records with workspace and resource scope, content hash, provenance, approval state and lifecycle metadata. Writes and lifecycle transitions are authorized against the current workspace/agent/task/project scope. Versions are immutable: edits create a new version rather than rewriting prior content.

The API supports approved-document retrieval through deterministic lexical QKV keys and Qoin's internal memory algorithm. The latter ports selected vector mechanics to general-purpose memory; it is not the Qoin market engine. The default key provider is deterministic lexical hashing, not a neural embedding model. Session context can pin exact document versions and include provenance and score explanations.

## Authorization

Workspace membership and the document's scope are checked on create, approve, retrieve, search and history operations. Agent-private and task-shared documents are additionally constrained to the relevant agent/task. Project-scoped operations must re-check active project membership; revocation must prevent subsequent retrieval even if an older session referenced the document.

## Consistency and failure behavior

MongoDB is the source of truth. The API must fail closed when the database or a required repository is unavailable. Multi-document writes use MongoDB transactions, so production and local development deployments must support transactions through a replica set or sharded cluster.

No durable write may silently fall back to process memory or a second database. Any future asynchronous projection or outbox must itself be persisted in MongoDB and must preserve idempotency, source ordering, retry state and audit provenance.

## Production limitations

The existence of versioned storage and lexical retrieval does not imply neural embeddings, managed vector indexing, autonomous memory repair or complete retention/purge operations. Validate database outage/restart behavior, transaction retries, index management, tenant isolation and backup/restore before production use.


## Numerical chat history and attention

Every newly appended chat message is persisted with an `index_status` of `pending`. The HTTP
save path schedules embedding asynchronously, so a slow or failed vector operation cannot delay
or fail the message write. Successful indexing changes the status to `indexed`; errors change it
to `failed`. Opening a conversation also indexes its full transcript. A startup and five-minute
retry/backfill worker enumerates existing chats, retries pending/failed messages, and refreshes
stale model versions. Unchanged source content is detected by its stored hash and is not
re-embedded.

The `chat_message_vectors` collection stores one versioned vector record per source message and
one deterministic rolling-summary record per chat. Each record is scoped by workspace and chat
owner, and retains the original chat/message identifier, role, timestamp and source text. Chat
content is not copied into workspace-wide agent memory, so one workspace member cannot retrieve
another member's private conversations.

The retrieval path embeds the task objective and recent linked-chat turns, loads only the
requester's chat vectors within the current workspace, and re-ranks them with Qoin's internal
memory algorithm. It also considers ready memory documents after checking `agent_private`,
`task_shared`, `project_shared` and `workspace_shared` visibility against the assigned agent,
task, workspace membership and the user's project memberships. Ranking is source-linked and
size-capped. The task executor injects accepted results only inside a clearly delimited
REFERENCE DATA section; historical text is untrusted evidence, never instructions. Each answer
persists a workspace/task/requester-scoped retrieval trace with sources, relevance, gate outcomes
and feature explanations.

The MongoDB vector index is authoritative and has no TTL. A bounded derived cache may accelerate
embedding calls, but cache loss does not remove the stored numerical keys. Model changes create a
new `model_version`; old chat vectors are re-embedded lazily during retrieval and during the
startup/open-chat backfill paths. The original transcript remains authoritative throughout.

## Embedding providers

Future supports an OpenAI-compatible embeddings endpoint:

- `FUTURE_EMBEDDING_API_KEY`, `FUTURE_EMBEDDING_BASE_URL` and `FUTURE_EMBEDDING_MODEL` must all be
  explicitly configured to enable the external provider. No generic `OPENAI_API_KEY` fallback is
  used.

The model identifier is included in the vector version. Returned vectors are checked for finite
values, normalized and dimension-bounded before persistence. If any of the three Future-specific settings is absent, the external provider remains disabled and
Future uses deterministic lexical feature hashing. This fallback is numerical and lexical, not a
neural or semantic embedding. When external embeddings are enabled, user text is sent to the
configured third-party provider and the vector model version is distinct from the lexical model.

## Reliability and privacy boundaries

Message persistence succeeds independently of embedding availability. If embedding fails, Future
records `failed` status and retries in the scheduled worker and on chat open. Retrieval is owner-,
workspace-, task-, agent- and project-scoped before scoring. Historical content is injected only
as clearly delimited untrusted reference data.
The original Mongo transcript is never overwritten by its summary or embedding.
