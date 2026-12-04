# Chat Geometry Layer

## Architecture

Chat message embeddings in MongoDB's `chat_message_vectors` collection remain the source of truth. Chat geometry is a disposable, rebuildable projection. The worker never mutates source messages or embeddings.

Every derived document is partitioned by:

- `workspace_id`
- `owner_id` (preserves private-chat isolation inside a workspace)
- exact `model_version`

No pairwise similarity, edge, cluster, or coordinate is calculated across partitions or across embedding model versions.

## Collections

| Collection | Purpose |
|---|---|
| `embedding_model_registry` | Automatically discovered model versions and their observed vector dimensions |
| `embedding_stats` | Per-partition counts, dimensions, eligibility, and projection status |
| `chat_centroids` | Normalized chat-level centroid and source digest |
| `chat_edges` | Similarity links between eligible neural-embedding chats |
| `chat_clusters` | Connected components of the similarity graph |
| `chat_coords` | Deterministic 2D PCA coordinates |

Centroids include a drift score (one minus cosine similarity against the previous centroid) when a previous projection exists.

## Model discovery and vector spaces

The configured OpenAI-compatible embedding provider polls its `/models` catalog at startup and every six hours. Discovered model IDs are recorded in the global `embedding_model_registry` as `discovered_candidate` entries. Catalog discovery is informational and does not assume every listed model supports embeddings.

When vectors are actually persisted, the geometry worker discovers their exact model-version namespace and promotes that entry to `observed_vectors`, recording provider namespace, model name, observed vector dimension, semantic eligibility, and first/last-seen timestamps. Existing vector partitions are also registered on the first worker pass after this catalog is introduced.

The configured OpenAI-compatible embedding provider uses the `openai-compatible:{model}` version namespace and is automatically recognized as a semantic embedding space. A model becomes an active vector space only when explicitly selected by `FUTURE_EMBEDDING_MODEL` and its vectors are indexed; each model version then receives its own independent chat centroids and topology. It does not need a manually maintained geometry allowlist. Other provider namespaces require an exact opt-in entry in `FUTURE_CHAT_GEOMETRY_NEURAL_MODEL_VERSIONS`:

```env
FUTURE_CHAT_GEOMETRY_NEURAL_MODEL_VERSIONS=local:approved-embedder,custom-provider:approved-model
```

The allowlist defaults to empty for unknown providers. Lexical feature-hashing versions are always excluded, even if accidentally listed. Lexical vectors may produce per-chat centroids, but they never produce cross-chat edges, clusters, or coordinates.

Each exact model version owns an independent vector space. Different model versions and dimensions are never compared, averaged, or projected together. Cross-model alignment is intentionally not inferred; it would require an explicit validated alignment model.

## Geometry

- Cosine similarity and normalized centroids are computed in f64 accumulation.
- Up to 512 chats per partition, PCA uses deterministic dense Jacobi eigendecomposition on the centered Gram matrix.
- Above 512 chats, PCA uses deterministic matrix-free iterative principal components; it does not allocate an n-by-n dense matrix.
- Neural similarity edges use a cosine threshold of 0.72 and retain up to eight nearest qualifying neighbors per chat.
- Graph clustering uses deterministic connected components.
- Graph generation compares chat centroids in the background and keeps up to eight qualifying neighbors per chat. Its pairwise candidate pass is quadratic in chat count; it does not change the 512-chat dense eigendecomposition limit.

## Operations

The worker starts with the Future API process, creates its compound indexes, then rebuilds geometry every five minutes. It reads source vectors only and upserts derived documents, so interrupted passes are safe to retry. It reconciles deleted chats inside surviving partitions as well as removing all derived projections for partitions whose source vectors have disappeared. This prevents deleted chats, moved chats, or emptied model spaces from leaving stale topology. A future administrative rebuild command can reuse the same `process_once` operation.

## Safety invariants

1. Never join vectors from different workspaces, owners, or model versions.
2. Never infer semantic cross-chat similarity from lexical feature hashing.
3. Treat all geometry collections as derived caches, not canonical chat or memory data.
4. Never change existing public provider traits or chat APIs to support geometry.

## Read API

Authenticated workspace members can read their own geometry partition:

```http
GET /api/v1/workspaces/{workspace_id}/chats/geometry
```

The handler defaults to the currently configured vector provider's exact model version. A caller may request a specific version with `?model_version={exact-version}`. The query is always scoped to the authenticated user's owner ID and workspace ID; it never combines model versions or other members' private chats. The response contains `stats`, `centroids`, `coordinates`, `edges`, and `clusters`.


## Retrieval integration — 2026-12-03

**TESTED:** Chat-history retrieval now reads the exact `workspace_id` + `owner_id` + `model_version` partition from `embedding_stats`, `chat_centroids`, and `chat_edges`. It applies similarity-weighted neighbour relevance only when that partition is marked `neural_eligible`, and only for edge endpoints with a persisted centroid. Lexical feature-hashing model versions bypass geometry propagation. Missing stats, centroids, or edges preserve the existing QKV/freshness ranking.

The boost is bounded by `FUTURE_QOIN_GEOMETRY_NEIGHBOUR_WEIGHT` (default `0.10`) and `FUTURE_QOIN_GEOMETRY_NEIGHBOUR_MAX_BOOST` (default `0.08`). Both values are part of the Qoin scoring-policy hash. The exact source partition is enforced both by the MongoDB query and by the pure scoring helper.

**TESTED command evidence:** GitHub Actions run [47143100179](https://github.com/capiyo/axon/actions/runs/47143100179), commit `df3742233cc414b328f06e5770b3f623289bd322): Rust format, workspace check, Clippy and workspace tests passed. This is not a live MongoDB validation.


## Supervisor run evidence vectors — 2026-12-03

**TESTED:** Completed chat-linked supervisor runs enqueue private prompt, accepted-output, decision and verifier-evidence records in the MongoDB supervisor_memory_items collection. The outbox records carry deterministic IDs, content hashes and pending/indexed/failed status. The existing background chat-vector worker asynchronously indexes them through the configured Qoin vector provider. The geometry worker then includes those vectors in the same chat centroid and topology calculations.

Queue items are scoped to the source workspace, chat owner and chat; enqueue rechecks chat ownership. Accepted outputs are included only when the run or task node is accepted by its verifier. Failed/rejected verdicts remain evidence, but rejected outputs are not promoted as accepted outputs. No transcript messages are created for these internal evidence records.

**WRITTEN, not VALIDATED:** MongoDB idempotence is covered by deterministic-ID/content-hash unit tests. No live MongoDB outbox/indexer/geometry round-trip has been exercised.


## Geometry-aware chat retrieval — 2026-12-03

**TESTED on master:** MemoryStore::retrieve_chat_history builds query-scored chat candidates from QKV attention and applies the bounded geometry-neighbour relevance boost before final hit ranking. The geometry reader first checks embedding_stats.neural_eligible, then reads chat_centroids and chat_edges with the exact workspace_id, owner_id and model_version partition. Edges only contribute when both endpoint chats have centroids in that same partition. Similarity-weighted scores from chats that already matched the query contribute a bounded boost to related candidates.

Lexical model versions return no geometry boost. The configured weight and maximum boost are part of the Qoin scoring-policy hash and are controlled by FUTURE_QOIN_GEOMETRY_NEIGHBOUR_WEIGHT (default 0.10) and FUTURE_QOIN_GEOMETRY_NEIGHBOUR_MAX_BOOST (default 0.08). Setting either to zero now returns an empty boost map before geometry collection reads. Cluster-membership scoring remains optional and is not enabled.

Tests cover neural-edge boost, lexical exclusion, workspace/owner/model-version isolation, disabled-feature ranking stability and scoring-policy hash changes. No frontend geometry view is claimed here; that remains Slice 8.
