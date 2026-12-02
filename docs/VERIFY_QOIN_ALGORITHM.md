# Qoin's algorithm verification checklist

**Execution policy:** All verification is **NOT RUN** during implementation. The repository changes are source-only; the maintainer runs the commands below. No build, test, install, deployment or external service call is performed by this work.

## Commands

Run from the repository root after each listed commit, or after a dependent series when noted.

```bash
cargo fmt --manifest-path backend/axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/axum/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --manifest-path backend/axum/Cargo.toml
```

If a commit changes frontend source, also run the package's existing typecheck command from that app directory (confirm the script in its `package.json`; expected command is `npm run typecheck`). No frontend typecheck is required for backend/docs-only commits.

A pass means formatting exits 0, clippy exits 0 with no warnings promoted to errors, all Rust tests exit 0, and (only for frontend-source commits) the relevant frontend typecheck exits 0. These outcomes have not been observed here.

## Commit-by-commit record

| Commit | Scope | Required verification | Status |
| --- | --- | --- | --- |
| `9829263af3b4681bd16de515e9636edb39b024f0` | Step 0 decisions/source audit documentation | The three Rust commands above; no frontend check | **NOT RUN** |
| `66c72fc3dc3790cd9807f181f58802752f2652c5` | Normalize QKV attention relevance per query | The three Rust commands above; no frontend check | **NOT RUN** |
| `731c815bab431d2fa9b44080fc05cab7835f7d36` | Clarify local chat-vector validation wording | The three Rust commands above; no frontend check | **NOT RUN** |
| `24b8b1c383cd29d67612aeafb1ecbdbdacfe2840` | Configure lexical vector dimensions by model version | The three Rust commands above; no frontend check | **NOT RUN** |
| `edbf909392011ceac8084fa4c6a2869a9e49d6e7` | Update lexical provider tests for configured dimensions | The three Rust commands above; no frontend check | **NOT RUN** |
| `5969741b400fb4ea783e5c1e3a33c8339d23cda8` | Wire configured lexical dimension at startup | The three Rust commands above; no frontend check | **NOT RUN** |
| `bffed2dea720585e817cad9b0a8f2a192e2d5bf7` | Document chat indexing and retrieval trace | The three Rust commands above; no frontend check | **NOT RUN** |

## Required test coverage to add (not run)

- Qoin algorithm deterministic output for identical input; model-version/dimension isolation.
- Pairwise attention matrix and directional-template math against hand-computed small examples.
- Alignment, angle and magnitude gates; missing feature exclusion; explicit supported/refuted/unknown outcomes.
- 1,000-candidate relevance-scale regression: an irrelevant memory with high outcome metadata cannot outrank a semantically relevant candidate solely because the softmax mass is diluted.
- Message save remains successful when indexing fails or stalls; pending/failed retry on startup and scheduled retry.
- Changed source hash triggers re-embedding; unchanged content does not.
- Prompt retrieval is injected as delimited untrusted REFERENCE DATA and respects a hard size cap; retrieval trace persists and can be read only within its workspace.
- Cross-workspace and cross-user private-memory isolation for every vector read/write.
- Old market-vector model versions remain stored but are excluded from new scoring.
- No outbound Qoin-service request or legacy Qoin API configuration/route remains.

## Source-only implementation ledger

Append each implementation commit, touched paths, exact command set and **NOT RUN** status to this file. Do not mark a command as passing unless the maintainer supplies its output.
