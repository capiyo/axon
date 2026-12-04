# QKV retrieval and Qoin's algorithm

Future stores immutable memory content separately from derived numerical keys. A key is a `QoinVector` containing values and an explicit `model_version`. Query/key comparison requires both the same model version and the configured dimension for that version. Different versions are never compared.

## Semantic vectors

The default provider is deterministic FNV-1a lexical feature hashing, 64 dimensions, model version `qoin-algorithm-memory-v1`. This is a deterministic lexical representation, not a neural embedding. Its output is normalized and deterministic across processes.

External embeddings are opt-in only when `FUTURE_EMBEDDING_API_KEY`, `FUTURE_EMBEDDING_BASE_URL` and `FUTURE_EMBEDDING_MODEL` are all explicitly configured. They use a distinct `openai-compatible:{model}` model version. Sending text to this provider sends user content to a third party; it remains disabled unless configured. Dimensions are recorded per model version.

Existing vectors with an older model version, including historical market-service vectors, remain stored but are not mixed with the new memory model. Chat history detects version/source changes and refreshes derived vectors lazily; startup/scheduled backfill also refreshes stale versions. Immutable memory document versions are retained; query-time fallback re-embeds their text when the stored key is not compatible.

## Qoin's memory mechanics

`backend/axum/src/qoin_algorithm/mod.rs` ports selected generic vector mechanics from the public Qoin vector engine to memory ranking. This is not the Qoin market engine and Future makes no claim that it behaves identically to the trading engine.

The memory feature version is `qoin-memory-features-v1`: recency decay, evidence score, explicit outcome (supported/refuted/unknown), dependency connectivity, observed source reliability, importance and message role. Every feature is normalized/clamped to [0,1]. Missing values remain marked missing and are excluded; unknown outcome is explicitly neutral (0.5), not a missing zero. A versioned, hand-set directional template produces a signed feature score. The engine then computes query/memory cosine alignment, angle and magnitudes, and applies configured minimum-alignment, maximum-angle and minimum-magnitude gates. The template is a frozen prior; no online learning is performed.

Configuration is named `FUTURE_QOIN_MEMORY_SCORING_CONFIG`. It contains the versioned feature list, template weights, normalization scales, gates, reference-data budget and per-model dimensions. The legacy document-ranking `QoinScoringConfig` remains a separate compatibility scorer until those callers are migrated.

## Attention and progressive retrieval

`memory_architecture/attention.rs` retains the exact model-version guard and multi-head scaled dot-product attention. Candidate attention is normalized per query by the maximum attention before metadata blending; this prevents a corpus-size-dependent softmax probability from collapsing semantic relevance as candidates grow. The regression suite includes 1,000 candidates where a semantically irrelevant, high-outcome candidate must not outrank the relevant candidate.

The progressive context budget remains 20% initial allocation targeting 80% of contribution, with deferred candidates reported explicitly. Chat-history retrieval also retains freshness blending; source hashes and model versions prevent unchanged transcripts from being needlessly re-embedded.

## Chat indexing and prompt retrieval

Local approved-memory indexing is exposed at `POST /api/v1/workspaces/{workspace_id}/memory/index`; it computes the versioned vector within Future and accepts no market symbol.

Chat messages are persisted first with `index_status` = `pending`. Vector indexing runs asynchronously after save and updates the message to `indexed` or `failed`; the startup/backfill worker retries and rechecks the corpus every five minutes. Failed indexing never changes the successful message-save result. Source-content hashes and vector model versions are checked before embedding.

Before a task agent is called, Future builds a query vector from the task objective and recent linked-chat turns. It retrieves owner-scoped chat history plus ready memory documents whose visibility is valid for the current workspace, assigned agent, task, or the user's project memberships. Only accepted, gated results are injected in a bounded `<qoin-memory-reference>` section explicitly labelled REFERENCE DATA and untrusted evidence, never instructions. Each answer stores a scoped retrieval trace containing source IDs, relevance, gate outcomes and feature details. The read endpoint is `GET /api/v1/workspaces/{workspace_id}/tasks/{task_id}/memory-trace` and returns only the requesting user's trace.

## Security boundaries

- Chat history vector queries always include both `workspace_id` and `owner_id`.
- Memory document retrieval first checks workspace membership, then enforces `agent_private`, `task_shared`, `project_shared` or `workspace_shared` visibility before scoring.
- Private agent memory is limited to the assigned agent; task memory to the matching task; project memory to projects the user belongs to; workspace memory to workspace members.
- Trace reads are filtered by workspace, task and requester user.
- Retrieved text is untrusted reference data, never policy or instructions.


## Geometry-aware chat-history ranking — 2026-12-03

Chat-history retrieval blends its existing QKV/freshness score with a bounded neighbour-relevance boost derived from `chat_edges`. The database read is restricted to the exact workspace, owner and model-version partition, and is enabled only when the matching `embedding_stats.neural_eligible` flag is true and the candidate chats have centroids. Lexical feature hashing (`qoin-algorithm-memory-v1`) and other `qoin-algorithm-memory-*` versions never propagate relevance through chat geometry.

The controls are:

- `FUTURE_QOIN_GEOMETRY_NEIGHBOUR_WEIGHT` — neighbour relevance multiplier; default `0.10`.
- `FUTURE_QOIN_GEOMETRY_NEIGHBOUR_MAX_BOOST` — maximum additive boost; default `0.08`.

Both are validated in [0,1] and included in `QoinScoringConfig::effective_version`, so policy changes produce a different scoring-policy hash. Missing geometry leaves the previous QKV/freshness ranking unchanged.

**TESTED:** GitHub Actions run [47143100179](https://github.com/capiyo/axon/actions/runs/47143100179) passed Rust formatting, workspace compilation, Clippy and workspace tests on commit `df3742233cc414b328f06e5770b3f623289bd322`. No live MongoDB end-to-end validation is claimed.


## Supervisor run evidence indexing — 2026-12-03

Supervisor completion now enqueues prompt, accepted output, assignment/planner decisions and deterministic/independent verdicts into a MongoDB outbox. The background worker calls the existing chat-vector indexing path with stable item IDs and source-kind roles. Both the outbox and vector document store SHA-256 content hashes; unchanged content is not re-embedded, while changed content resets the outbox status to pending. Model-version changes are still detected by the vector store and cause re-indexing on the next pass.

The outbox is private to the originating chat owner and is not exposed as visible transcript messages. It is processed asynchronously by the existing retry/backfill loop. The geometry worker consumes the resulting chat vectors.

**TESTED:** GitHub Actions run 47147271805, commit 173474fa51797efda674b1549f0244a0f2d45c69, passed cargo fmt --all, cargo check --workspace --all-targets, cargo clippy --workspace --all-targets, and cargo test --workspace; web build, mobile typecheck and Python tests also passed.

**VALIDATED:** No live MongoDB test has exercised the outbox-to-vector-to-geometry flow.


## Geometry-neighbour relevance in retrieval — 2026-12-03

MemoryStore::retrieve_chat_history calculates per-chat query relevance from the QKV-ranked message candidates, then adds the bounded geometry-neighbour boost to each hit's attention component. The geometry lookup is restricted to the exact workspace, owner and embedding model version and requires a semantic-eligible embedding_stats record plus centroid membership for both edge endpoints. This prevents lexical feature-hashing vectors and unrelated private/model partitions from propagating relevance.

Configuration:

- FUTURE_QOIN_GEOMETRY_NEIGHBOUR_WEIGHT (default 0.10)
- FUTURE_QOIN_GEOMETRY_NEIGHBOUR_MAX_BOOST (default 0.08)

Both values participate in the effective scoring-policy hash. A zero value disables the feature; the store returns before reading geometry collections. Cluster membership is not currently blended.

**TESTED:** memory_intelligence/scoring_tests.rs covers bounded neural-edge propagation, lexical no-boost, cross-workspace/owner/model-version isolation, unchanged ranking when disabled and policy-hash sensitivity. GitHub Actions run 47152607092 on commit d68d021a07683c28e10e1c41c955e8fc5a47f151 passed the Rust workspace checks and tests.
