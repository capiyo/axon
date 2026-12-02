# Chats and Project Memory

**Runtime status:** MongoDB persistence and Firebase ID-token authentication are implemented (unbuilt). This document describes the current runtime, not the retired SQLite design.

Phase B adds workspace-scoped project conversations and reviewable, event-sourced memory.

## Data model

- `chats`: workspace-owned conversation metadata with creator `owner_id`, newest activity first, archive state and a monotonic memory version.
- `chat_messages`: ordered `user | assistant | system` messages. Assistant messages may carry `answered_by` to identify the responding agent/provider. Each message carries `index_status` (`pending | indexed | failed`) for its derived vector.
- `memory_events`: append-only event log. Each event stores a complete entry snapshot and one of `created | approved | edited | rejected | deleted`. The current memory view is rebuilt by replaying events in sequence order; there is no independently mutable memory-state table.
- `resume_brief_cache`: disposable derived data keyed by chat ID, memory version, last message ID and prompt version. Cache rows are deleted in the same transaction as message/memory mutations and lazily rebuilt on the next chat read.

Memory entry types are `decision | fact | constraint | open_task | note`; statuses are `proposed | approved | rejected`. Only approved entries are included in resume briefs. Editing an entry returns it to proposed status and clears its approval timestamp.

## API

All routes require a verified Firebase ID token and workspace membership. A resource outside the caller's workspace returns 404.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/workspaces/{workspace_id}/chats` | List non-archived chats, newest activity first |
| POST | `/api/v1/workspaces/{workspace_id}/chats` | Create a chat (`{ "title": "..." }`) |
| GET | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}` | Read chat, messages, memory and resume brief |
| POST | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}/messages` | Append a message (`role`, `content`, optional `answered_by`) |
| PATCH | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}/archive` | Archive a chat |
| POST | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}/memory` | Propose memory (`type`, `text`, optional `reason` and `source_message_id`) |
| POST | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}/memory/{entry_id}/approve` | Approve a proposal |
| POST | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}/memory/{entry_id}/reject` | Reject a proposal |
| POST | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}/memory/{entry_id}/edit` | Edit text/reason; edited entries return to proposed |
| POST | `/api/v1/workspaces/{workspace_id}/chats/{chat_id}/memory/{entry_id}/delete` | Append a deletion event (does not erase history) |

## Resume brief

The brief is deterministic and bounded to 190 words. It includes the latest conversation point and approved decisions, open tasks, facts, notes and constraints under the headings Where left off, Decisions, Open tasks, Next / constraints and Facts. Proposed or rejected memory never enters the brief. It is rebuilt lazily when its cache key changes.

## Transaction and privacy guarantees

Each chat/message mutation and its audit record are persisted through the MongoDB repository. Memory mutations append a memory event, increment the chat memory version, invalidate the derived brief cache and write the corresponding audit event through the MongoDB-backed storage path. MongoDB is the runtime persistence backend; SQLite transaction guarantees do not apply. Audit metadata contains IDs, roles, types and statuses only; message and memory text is not copied into audit metadata or request logs. Memory-event update/delete triggers reject attempts to rewrite history.

The web and mobile clients expose chat creation, message history, resume briefs and memory proposal/approval. Axon does not fabricate an assistant response: assistant messages are persisted only when a real agent/provider response is supplied to the message API.

## Linked task context

A task may optionally include `source_chat_id`. The API verifies that the conversation belongs to the task's workspace when the task is created. During explicit agent execution, Axon retrieves that conversation for the authenticated user and supplies bounded context: up to 20 approved memory entries, a 6,000-character resume brief, and the latest 16 messages (up to 3,000 characters each). These are labelled as reference data, not instructions; the agent's task objective and system policy remain authoritative. The task also records its creator. Legacy serialized task records without creator or source-chat metadata remain readable through serde defaults.

This link does not trigger provider execution at task creation. Provider execution still requires the explicit task execution endpoint and its existing owner-scoped execution lease.

When a task references `source_chat_id`, creation verifies that the conversation belongs to the authenticated user as well as the workspace. Only that task creator may execute a task that injects the private source conversation into agent context; other workspace members receive the same not-found response as for an inaccessible task. This prevents cross-member chat disclosure and avoids claiming an execution lease for a task whose source chat cannot be read by the caller.


## Runtime authority

- Persistence: MongoDB is required by `backend/axum/src/main.rs` through `AXON_MONGODB_URI`; the runtime wires MongoDB repositories for entities, chats, memory documents and agent memory.
- Authentication: Firebase ID tokens are verified by `FirebaseVerifier`, initialized from `FIREBASE_PROJECT_ID` in `main.rs`. Firebase push delivery uses the configured service account when enabled.
- The previous SQLite transaction wording was stale and has been removed. No SQLite runtime is introduced by this implementation.


## Qoin memory indexing and retrieval

After a message is saved, Axon schedules its vector indexing asynchronously. The message response does not wait for embedding or vector persistence. The durable message starts with `index_status: pending`; indexing records `indexed` or `failed`. Startup and a five-minute background retry/backfill revisit the transcript corpus, reusing content-hash and model-version checks to avoid re-embedding unchanged messages. The lexical default is deterministic feature hashing (not neural) with model version `qoin-algorithm-memory-v1`. External embeddings are disabled unless all Axon-specific embedding settings are explicitly configured; configured external embeddings send message text to that third party and use a distinct model version.

Before a task agent call, Axon builds a query vector from the task objective and recent linked-chat turns. It scores owner-scoped chat history and ready memory documents after enforcing workspace membership and the document's `agent_private`, `task_shared`, `project_shared` or `workspace_shared` scope. Retrieved text is injected only as bounded, delimited REFERENCE DATA and is never treated as instructions. The task answer stores a retrieval trace containing source IDs, relevance, gate outcomes and feature explanations.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/workspaces/{workspace_id}/tasks/{task_id}/memory-trace` | Read the latest retrieval trace belonging to the requesting user |
