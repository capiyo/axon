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
| `embedding_stats` | Per-partition counts, dimensions, eligibility, and projection status |
| `chat_centroids` | Normalized chat-level centroid and source digest |
| `chat_edges` | Similarity links between eligible neural-embedding chats |
| `chat_clusters` | Connected components of the similarity graph |
| `chat_coords` | Deterministic 2D PCA coordinates |

Centroids include a drift score (one minus cosine similarity against the previous centroid) when a previous projection exists.

## Neural model-version allowlist

Set `AXON_CHAT_GEOMETRY_NEURAL_MODEL_VERSIONS` to a comma-separated list of exact model-version identifiers, for example:

```env
AXON_CHAT_GEOMETRY_NEURAL_MODEL_VERSIONS=openai-compatible:text-embedding-3-small,openai-compatible:my-approved-model
```

The list is opt-in and defaults to empty. A model version must match exactly. Lexical feature-hashing versions are always excluded, even if accidentally listed. Lexical vectors may produce per-chat centroids, but they never produce cross-chat edges, clusters, or coordinates.

## Geometry

- Cosine similarity and normalized centroids are computed in f64 accumulation.
- Up to 512 chats per partition, PCA uses deterministic dense Jacobi eigendecomposition on the centered Gram matrix.
- Above 512 chats, PCA uses deterministic matrix-free iterative principal components; it does not allocate an n-by-n dense matrix.
- Neural similarity edges use a cosine threshold of 0.72 and retain up to eight nearest qualifying neighbors per chat.
- Graph clustering uses deterministic connected components.
- Graph generation compares chat centroids in the background and keeps up to eight qualifying neighbors per chat. Its pairwise candidate pass is quadratic in chat count; it does not change the 512-chat dense eigendecomposition limit.

## Operations

The worker starts with the Axon API process, creates its compound indexes, then rebuilds geometry every five minutes. It reads source vectors only and upserts derived documents, so interrupted passes are safe to retry. A future administrative rebuild command can reuse the same `process_once` operation.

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
