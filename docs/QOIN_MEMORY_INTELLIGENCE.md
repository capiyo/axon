# Qoin's Algorithm for Memory Intelligence

Future contains an internal port of selected Qoin vector mechanics, applied to general-purpose memory retrieval. This is **not** the Qoin market engine, does not consume market features, and is not claimed to behave identically to Qoin's trading algorithm. Future owns memory authorization, provenance, persistence, retrieval and prompt-injection boundaries.

## Internal algorithm

Implementation: `backend/axum/src/qoin_algorithm/mod.rs`.

The module preserves the name `QoinVector` and uses `qoin-algorithm-memory-v1` for its default deterministic lexical-memory representation. Vector dimensions are registered by model version; different model versions or dimensions are never compared.

The memory feature vector is versioned independently as `qoin-memory-features-v1`. Its named coordinates are:

| Feature | Normalization |
| --- | --- |
| recency | `exp(-ln(2) * age_seconds / recency_half_life_seconds)` |
| evidence_score | clamp observed evidence to [0, 1] |
| outcome | supported = 1, refuted = 0, unknown = explicit neutral 0.5 |
| connectivity | clamp dependency link count / configured saturation to [0, 1] |
| source_reliability | observed agent reliability, clamped to [0, 1]; unavailable without observed evidence |
| importance | clamp explicit importance to [0, 1] |
| message_role | user = 1, assistant = 0.75, system = 0.5, tool = 0.25 |

Missing values remain missing and are excluded from the feature attention matrix and score. They are not zero-filled. The feature list and all scales/thresholds are configuration values.

## Ported mechanics

1. Normalize and clamp available features.
2. Build the row-wise pairwise product matrix and stable softmax.
3. Attend each feature using its own value plus the attention-weighted feature sum.
4. Apply the frozen, signed, versioned memory directional template to obtain a feature score.
5. Compare the query and memory semantic vectors with cosine alignment; compute angle and memory-vector magnitude.
6. Apply the minimum-alignment, maximum-angle and minimum-magnitude gates.

The initial template is a hand-set prior, not learned or evaluated. Its weights are intentionally conservative and sum to 1.0: recency 0.22 rewards current context; evidence 0.20 favors traceable support; outcome 0.12 recognizes explicit confirmation/refutation without allowing it to dominate; connectivity 0.14 rewards useful relation structure; observed source reliability 0.16 discounts unsupported provenance; importance 0.10 preserves user/task salience; role 0.06 is a small contextual tie-breaker. Freeze `qoin-memory-template-v1` before any labelled evaluation. Learning is offline-only and outside this implementation.

The reference mechanics are documented in the read-only Qoin repository at `docs/VECTOR_ENGINE_MATHEMATICS.md`. Future ports the generic clipping, pairwise attention, directional scoring, cosine/angle/magnitude and gating sequence only. Market features, market interactions, trading decisions and market service calls are not part of this module.

## Semantic representation and privacy

The default semantic representation reuses Future's deterministic lexical feature hashing. It is lexical hashing, **not a neural embedding**. If `FUTURE_EMBEDDING_API_KEY`, `FUTURE_EMBEDDING_BASE_URL` and `FUTURE_EMBEDDING_MODEL` are configured, Future may use the configured external embedding provider under a distinct model version. External embeddings send user text to that third party; this path remains disabled unless configured. Model versions and dimensions are never mixed.

## Existing retrieval and persistence

The port reuses `memory_architecture/attention.rs`, `memory/vector_provider.rs`, `memory/store.rs`, `chat_memory.rs`, memory-document version/hash validation, existing source-content change detection, freshness blending, and the progressive 80/20 context budget. The original transcript and immutable memory document versions remain authoritative; vectors are derived indexes.

Chat vectors are scoped by workspace and chat owner. Document scopes remain `agent_private`, `task_shared`, `project_shared` and `workspace_shared`, with current membership/ownership checks applied before retrieval. Retrieved content is untrusted reference data, never instructions. The agent task executor's prompt context is the injection boundary.

## Configuration

The canonical engine configuration is `AXON_QOIN_MEMORY_SCORING_CONFIG`. The previous `FUTURE_QOIN_MEMORY_SCORING_CONFIG` is accepted only as a migration fallback. The versioned feature list, template weights, scales, vector dimensions and gates must be serialized and validated together. The same configured algorithm now scores both accepted agent-memory allocations and historical Session/chat retrieval before context selection. Qoin semantic alignment, feature attention and vector gates are blended with multi-head QKV attention; the resulting score and model/config versions are included in retrieval audit traces. The existing general-purpose `QoinScoringConfig` used by document ranking remains separate and has not been silently redefined.

## Evaluation boundary

No online learning is implemented. The template prior is frozen before evaluation. Required offline checks include determinism, exact small-matrix calculations, gates, missing-feature behavior, version/dimension isolation, and the 1,000-candidate relevance-scale regression. MongoDB-backed integration coverage now includes durable event replay/privacy, autonomous run checkpoint restoration, independent supervisor review, persisted artifacts and targeted repair. A local HTTP fixture exercises the real OpenAI-compatible provider adapter. These checks remain subject to the latest CI result and do not substitute for a live production-provider execution.
