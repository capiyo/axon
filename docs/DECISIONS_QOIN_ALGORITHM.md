# Qoin's algorithm — implementation decisions

**Status:** Step 0 source review recorded on `master`. No runtime code changed in this commit.

## Scope and naming

The internal engine remains named **Qoin's algorithm**. The Future type `QoinVector` remains the versioned vector envelope. The memory model version is `qoin-algorithm-memory-v1`; scoring configuration remains `FUTURE_QOIN_MEMORY_SCORING_CONFIG`. The port applies selected vector mechanics to general-purpose memory. It is **not** the Qoin market engine and no claim is made that its outputs behave identically to Qoin trading signals.

The network adapter is the part to remove: `backend/axum/src/vectors/qoin.rs`, `qoin_vectors` state and builder, startup client construction, symbol-based request DTOs, Qoin HTTP error mapping, and every caller/configuration of that service (including the retired environment variable). Do not remove the `QoinVector` name or the existing version checks.

## 1. Existing Future implementation to reuse

- `backend/axum/src/memory_architecture/attention.rs`: `QoinVector { values, model_version }` validates finite nonempty values and a nonempty version. `AttentionMemory` carries the key, source reference, outcome/evidence, event sequence, tags and dependency IDs. `AttentionQuery` carries a versioned query plus tags/dependencies. `qkv_attention` checks both dimension and exact model-version equality, computes multi-head scaled dot-product attention, then mixes attention (0.65), outcome (0.15), evidence (0.10), tag overlap (0.05), and dependency overlap (0.05). The current softmax is across all candidates, so its per-candidate mass shrinks as candidate count grows; relevance must be normalized per query before metadata is mixed. `pareto_select` already implements the progressive initial 20% budget / 80% contribution-coverage heuristic and deferred candidates. Preserve it.
- `backend/axum/src/memory_intelligence/scoring.rs`: deterministic lexical/scoring pipeline, explicit `MemoryVisibility`, status and workspace filters, component explanations, and versioned `QoinScoringConfig`. `backend/axum/src/config/mod.rs` parses `FUTURE_QOIN_MEMORY_SCORING_CONFIG` and validates the config at startup. Reuse config validation/fingerprinting patterns; do not conflate this existing general scorer with the new feature-template policy.
- `backend/axum/src/vectors/decision.rs`: provider-neutral `AgentVector` derives five bounded features from observed completion, review, latency, cost and retry outcomes, with a confidence blend against a prior. Use observed agent performance as the source-reliability input; do not invent performance for agents without observations.
- `backend/axum/src/vectors/qoin.rs`: current network-only market adapter. It constructs an HTTP client from a base URL, requests `/internal/vector` or `/history` by trading symbol, requires six attended market features and a strategy version, and converts them to `QoinVector`. This adapter and its tests are to be deleted, not reused.
- `backend/axum/src/chat_memory.rs`: MongoDB chat/message persistence. `ChatMessage` stores role/content/time/source-run metadata. Store reads are scoped by workspace, chat and owner; `get_chat_for_user` is the safe source for transcript context. The current collection schema has no per-message index-status field yet.
- `backend/axum/src/handlers/memory/indexing.rs`, `chat_index.rs`, `base.rs`, `tests.rs`: existing epoch coordinator indexing APIs, Qoin-symbol handlers, local-vector chat indexing, authorization helpers and test fixtures. Keep the epoch coordinator's immutable/versioned memory behavior; replace only the market-vector dependency.
- `backend/axum/src/handlers/memory_documents/{base,search,session,write,lifecycle,history,tests}.rs` and `backend/axum/src/memory_documents/mod.rs`: document search, scoped access, immutable versions, QKV key metadata/source hashes and exact session-epoch hydration. Preserve scope/status/hash checks and the `agent_private`, `task_shared`, `project_shared`, `workspace_shared` semantics. `memory_documents/mod.rs` validates persisted `QoinVector` key metadata and version consistency.
- `backend/axum/src/handlers/tasks/lifecycle.rs` validates source-chat ownership when a task is created. The actual model call is in `backend/axum/src/handlers/tasks/execution.rs`: it builds a system context, adds bounded chat/history/memory sections explicitly labelled untrusted reference material, then calls `AgentRuntime::execute`. This is the existing agent-prompt injection seam.
- Chat message creation is `handlers::chats::append_message` in `backend/axum/src/handlers/chats.rs`, routed by `backend/axum/src/routes/chats.rs`. The handler persists through `ChatMemoryStore`, then calls chat indexing helpers; the save/index boundary is the message hook seam. Opening a chat also indexes the transcript and summary. Keep persistence authoritative and move indexing off the request's critical path.

### Existing embeddings, freshness and transcript-change behavior

The current chat numerical history path is `backend/axum/src/memory/vector_provider.rs` plus `backend/axum/src/memory/store.rs`; it already has deterministic lexical feature hashing (64 dimensions) and an optional OpenAI-compatible embedding provider. The lexical implementation is a deterministic hashed lexical representation, **not neural**. The provider's model version is attached to `QoinVector`, and the cache/provider abstractions should be reused rather than duplicating an embedding implementation. `memory_architecture/attention.rs` already rejects mismatched query/key versions. The chat-history store maintains versioned source records and detects changed source content before refreshing embeddings; freshness is blended during retrieval. Existing startup backfill in `backend/axum/src/main.rs` and open-chat indexing in `handlers/chats.rs` are the recovery/backfill paths to adapt, not duplicate. Recent visible history on this branch includes `488c01eba76615e4fd85216e2838f173c63e6955` (“Restore MongoDB-backed chat and transcript persistence”, 2026-12-01) and `7ab7435403364d0e82769735b94a9444145f51bb` (“Remove accidental default-branch chat persistence file; implementation belongs on master”, 2026-12-01). The currently visible branch history does not expose a separate commit specifically named for freshness blending or transcript-change detection; those behaviors are present in the current source and will be preserved.

## 2. Read-only reference mechanics from Qoin

Reference files on `capiyo/Qoin-full-repo@master`:
- `backend/rust-axum/crates/qoin-vector-engine/src/lib.rs`
- `backend/rust-axum/crates/qoin-vector-engine/src/features.rs`
- `docs/VECTOR_ENGINE_MATHEMATICS.md`

The reusable mathematical sequence in the reference is:
1. Normalize each source feature causally at the caller, reject non-finite inputs, and clip bounded inputs before interaction.
2. Form a row-wise pairwise product matrix (z_i z_j), then apply stable row softmax.
3. Attend each coordinate with its own clipped value plus the weighted sum of other coordinates.
4. Apply a fixed directional template to the attended features to obtain signed feature contributions and a net directional score. The market implementation also has market-only top-k, OFI/open-interest interaction, pulse decomposition and volatility damping; those market features and trade-specific logic are not copied.
5. Compute cosine alignment between the effective attended vector and the directional template; derive angle with `acos(alignment)` and magnitude from the vector norm / score.
6. Apply explicit minimum-alignment, maximum-angle and minimum-magnitude gates; market spread/freshness gates are not relevant to memory.

For memory, use a separately defined, versioned feature vector: recency decay, evidence, explicit outcome state, dependency connectivity, observed source reliability, importance and message role. Missing data stays absent and is excluded from the per-item score; it is not converted to zero. Clamp normalized inputs to [0,1]. The directional weights are an explicit hand-set memory prior with a documented rationale, frozen before any evaluation. No online learning. No market input names or market-specific interaction terms.

## 3. Chat and model hook points

- **Message saved:** `backend/axum/src/handlers/chats.rs::append_message` -> `ChatMemoryStore` in `backend/axum/src/chat_memory.rs` -> existing `MemoryStore::index_chat_message` and `MemoryVectorProvider`. Persistence must return independently of vector indexing. Add persisted pending/indexed/failed status and durable retry work rather than awaiting embedding in the HTTP response.
- **Prompt sent:** `backend/axum/src/handlers/tasks/execution.rs::execute_task_claimed` assembles the system context immediately before `AgentRuntime::execute`. It already injects bounded, untrusted reference sections for linked chat, personal chat history and agent memory. Add scoped Qoin-memory retrieval there and persist the retrieval trace against the answered task/prompt. The repo currently has no general chat-to-agent prompt endpoint separate from task execution in the inspected route set; chat messages are persisted as supplied by clients and assistant responses are saved as assistant messages.

## 4. Network dependency and caller audit

Backend network implementation and wiring:
- `backend/axum/src/vectors/qoin.rs` (HTTP client, endpoint, symbol DTO contract, six-feature constant).
- `backend/axum/src/lib.rs` exports it as `qoin_vectors`.
- `backend/axum/src/main.rs` reads the retired Qoin service URL variable, creates `QoinVectorClient`, wires `with_qoin_vector_client`, and reports whether it is configured.
- `backend/axum/src/app/state.rs` owns `qoin_vectors` and `with_qoin_vector_client`.
- `backend/axum/src/handlers/memory/base.rs` defines `QoinVectorQuery`, symbol-based request/receipt types and `qoin_error`.
- `backend/axum/src/handlers/memory/indexing.rs` implements `index_chat_message_with_qoin`, `latest_qoin_vector`, and `index_memory_with_qoin`.
- `backend/axum/src/routes/memory.rs` is the memory route composition point; remove the old symbol/with-Qoin routes and retain local indexing routes.

The repository tree also contains `connectors/python/axon_connector/{api,memory}.py` and their tests, `frontend/apps/web`, `frontend/apps/mobile`, `frontend/apps/desktop`, `render.yaml`, and docs. A complete text search for every legacy route and environment-variable reference across these surfaces remains part of the implementation audit; GitHub code-search results are not reliable for this non-default branch, so the recursive `master` tree and direct file reads are the source of truth. No frontend change is planned unless a caller of the retired routes is found.

## 5. Existing design documents reviewed

- `docs/QKV_RETRIEVAL.md`: exact vector version/dimension matching, scope filtering, immutable epochs, progressive retrieval and lexical-vs-neural distinction. It records the existing 64-dimensional deterministic lexical QKV provider and source-hash validation.
- `docs/MEMORY_ARCHITECTURE.md`: MongoDB authority, versioned document lifecycle, workspace/scope authorization, chat message vector collection, startup/open-chat backfill, owner/workspace-scoped retrieval and untrusted reference injection. Its current synchronous-indexing wording must be corrected when asynchronous indexing is implemented.
- `docs/QOIN_MEMORY_INTELLIGENCE.md`: existing deterministic memory scoring and config, current Qoin network adapter separation, current weights and outstanding feature gaps. It must be updated to describe the internal memory port without conflating it with the market engine.
- `docs/CHATS_AND_PROJECT_MEMORY.md`: workspace-owned chats, message routes, task-linked source-chat owner restriction, and bounded untrusted task context. No UI redesign is required.
- `docs/MEMORY_SECURITY.md`: workspace membership, private/task/project/workspace scopes, owner-bound agent-private access, fail-closed retrieval and untrusted-memory handling. Its older SQLite references conflict with current MongoDB runtime docs and are not in scope to rewrite unless a targeted Qoin change requires it.

## Decisions

- Reuse `QoinVector`, `MemoryVectorProvider`, the lexical hash provider, existing external embedding provider, chat source hashes/change detection, freshness blend, chat store, epoch coordinator, document scope filters, and Pareto progressive retrieval.
- Introduce `backend/axum/src/qoin_algorithm/` as a self-contained memory algorithm. The default semantic provider is deterministic lexical hashing. External embeddings remain opt-in and must disclose that text is sent to a third party.
- Use `qoin-algorithm-memory-v1` for the new internal memory vector model; keep any external provider on a distinct model version. Dimensions are resolved by model version, never by a global six-dimensional constant.
- Persist per-message index state and retry work in MongoDB. A failed embedding/index operation must not fail message persistence. Startup and scheduled retry process pending/failed rows; unchanged transcript source hashes do not re-embed.
- Every retrieval query and vector read/write must carry workspace and authenticated membership; private records additionally require the owning user/agent, task-shared records require the matching task, and project/workspace scopes require their existing authorization. Legacy market vectors are retained but excluded from this model version.
- Retrieval text is injected only inside a bounded, clearly delimited `REFERENCE DATA` section. Persist a trace with source IDs, relevance, gate outcomes and feature contributions; expose an authenticated, workspace-scoped read endpoint.
- Remove the Qoin HTTP adapter and all service environment/client/route references. Never import the Qoin repository or call its service at runtime.


## Implementation follow-through (source-only; verification NOT RUN)

- Added `backend/axum/src/qoin_algorithm/mod.rs` and exported it from `backend/axum/src/lib.rs`. The module implements versioned memory features, explicit missing-value handling, pairwise feature attention, the signed directional template, cosine alignment, angle/magnitude and gates. `FUTURE_QOIN_MEMORY_SCORING_CONFIG` now loads this policy alongside the legacy document scorer without conflating their schemas.
- Reused `backend/axum/src/memory/vector_provider.rs` and `backend/axum/src/memory/store.rs` for deterministic lexical hashing, opt-in external embeddings, model-versioned vectors, source-content detection, owner/workspace scoping and freshness-aware retrieval. The lexical provider dimension is selected from the model-version dimension map; its default remains 64.
- `backend/axum/src/handlers/chats.rs` persists the chat message before spawning its index task. Index status is pending/indexed/failed. `backend/axum/src/main.rs` runs a five-minute retry/backfill pass, while the existing content hash and model-version checks avoid redundant embeddings.
- `backend/axum/src/handlers/tasks/execution.rs` builds the task query from its objective and recent linked-chat turns, retrieves owner-scoped chat vectors and visibility-filtered project/workspace documents, applies Qoin's memory gates, injects bounded untrusted REFERENCE DATA, and persists gate/feature/relevance traces. `backend/axum/src/routes/tasks.rs` exposes the authenticated trace read endpoint.
- Removed the market-service adapter and its state/startup wiring, symbol-based memory DTOs/error mapper and network-backed indexing handlers. The local approved-memory indexing handler is exposed at `POST /api/v1/workspaces/{workspace_id}/memory/index`; it is workspace-member scoped and accepts no market symbol. No frontend caller was found in the inspected route/config surfaces, so no frontend source change was made.
- Existing market-version vectors are not deleted. Chat retrieval queries only the active provider model version; startup backfill re-embeds old chat transcripts under the new model. Incompatible memory-document keys are re-embedded from their immutable source content.
- Relevance in `memory_architecture/attention.rs` is normalized by the maximum candidate attention before metadata blending. Tests were added for the 1,000-candidate case, model/version scope, feature math, missing values, gates and lexical determinism/configured dimension. Additional failure-injection and prompt-construction regression tests remain listed in `docs/VERIFY_QOIN_ALGORITHM.md`.

The reference implementation was read-only: `capiyo/Qoin-full-repo` on `master`, specifically `backend/rust-axum/crates/qoin-vector-engine/src/lib.rs`, `features.rs` and `docs/VECTOR_ENGINE_MATHEMATICS.md`. Only the generic normalization/clamping, pairwise product softmax, directional scoring, vector alignment/angle/magnitude and gating sequence was ported. No Qoin repository code is imported at runtime.
