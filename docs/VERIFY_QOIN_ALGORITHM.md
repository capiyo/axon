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
| `b70af285bdb9fed5df09645493dd503cba45388f` | Complete lexical provider fixture migration to configurable dimensions | The three Rust commands above; no frontend check | **NOT RUN** |
| `5a2d1ea80b2623c62c2e105cbd4b5d5486b9ced8` | Clarify that Axon owns local Qoin vector generation | The three Rust commands above; no frontend check | **NOT RUN** |
| `3cdabf6d1d32d72a208942f863ee53213896b12f` | Record covered and outstanding Qoin regression tests | The three Rust commands above; no frontend check | **NOT RUN** |
| `f297630d6ef94c1ec56493012344e9677e4c2ab9` | Record implementation follow-through and reference mechanics | The three Rust commands above; no frontend check | **NOT RUN** |
| `e90b312f6f9a860a67a5cdbdac26e20f981ab0fd` | Add bounded, delimited reference-data formatter and regression test | The three Rust commands above; no frontend check | **NOT RUN** |
| `a38c3c0f9da4dafa590c24ca27c54f2c80d19484` | Use the tested formatter in task prompt construction | The three Rust commands above; no frontend check | **NOT RUN** |
| `a408e48395c7e7d53f4f0978b0db6e871d37c621` | Preserve line breaks in prompt reference formatting | The three Rust commands above; no frontend check | **NOT RUN** |
| `14bf8fd22422aedb6c786a37bc2b626db7342831` | Correct formatter test fixture line breaks | The three Rust commands above; no frontend check | **NOT RUN** |
| `5969741b400fb4ea783e5c1e3a33c8339d23cda8` | Wire configured lexical dimension at startup | The three Rust commands above; no frontend check | **NOT RUN** |
| `bffed2dea720585e817cad9b0a8f2a192e2d5bf7` | Document chat indexing and retrieval trace | The three Rust commands above; no frontend check | **NOT RUN** |

## Test coverage ledger (all tests NOT RUN)

Source tests now cover lexical-vector determinism and normalization, configurable lexical dimensions, vector model-version isolation, feature normalization/missing inputs, explicit unknown outcomes, a hand-computed pairwise attention/template case, alignment/angle/magnitude gates, the 1,000-candidate attention regression, and workspace/owner/model-version filtering for chat vectors. Task retrieval persists gate/feature details in its trace; chat message indexing is detached from the successful message-save response and the startup worker retries/backfills on a five-minute schedule while source hashes prevent redundant embeddings.

Still requiring explicit automated regression coverage:
- A failure-injection test proving a failed/stalled asynchronous index cannot change the message-save response.
- A retry-worker test proving pending/failed rows are revisited and unchanged hashes do not re-embed, while changed content does.
- A trace-read authorization test proving that another workspace member/requester cannot read the saved trace (the handler currently scopes the query by workspace, task and requester).
- Cross-workspace and cross-user negative retrieval tests at the repository boundary (current tests assert the Mongo filter's workspace/owner predicates).
- A legacy model-version fixture proving old market vectors remain stored and are not scored by the new model.
- A source/config/docs scan test proving no outbound Qoin service request or retired service configuration/route remains.

These gaps are engineering work, not blocked.

## Source-only implementation ledger

Append each implementation commit, touched paths, exact command set and **NOT RUN** status to this file. Do not mark a command as passing unless the maintainer supplies its output.
