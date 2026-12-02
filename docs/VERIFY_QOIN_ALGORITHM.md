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

All listed implementation commits after the Step 0 baseline are on `master`; no `main` commits are included. Every row below is **NOT RUN**.

| Commit | Scope | Required verification | Status |
| --- | --- | --- | --- |
| `3000c18330c44bcc63f8b25d6250da68cc59d7da` | docs: add Qoin algorithm verification checklist | The three Rust commands above; no frontend check | **NOT RUN** |
| `7e2bd80ab28131cac3c10fd770b7d596a772d4f7` | feat(memory): add internal Qoin vector mechanics | The three Rust commands above; no frontend check | **NOT RUN** |
| `b2d0301814e6767ddd402acf4aa9de7644f5bc18` | test(memory): correct Qoin vector math expectations | The three Rust commands above; no frontend check | **NOT RUN** |
| `d33d1aaf066c83a7aca13f3a86bedc8c707c939c` | feat(memory): register internal Qoin algorithm module | The three Rust commands above; no frontend check | **NOT RUN** |
| `2adad18eb7be1cf04919d29164fe04d086355106` | test(memory): cover QKV scale at 1000 candidates | The three Rust commands above; no frontend check | **NOT RUN** |
| `b14f0ece6dcee96a362ee40e1802967f2ccb1d76` | refactor(memory): remove Qoin HTTP client from app state | The three Rust commands above; no frontend check | **NOT RUN** |
| `326a59dc7a29fb15cf7b36e6815bc61c65c984de` | refactor(memory): remove Qoin service startup wiring | The three Rust commands above; no frontend check | **NOT RUN** |
| `011d7fd7d5817f57f20643005dc67b34090eb0c0` | refactor(memory): remove symbol-based Qoin request contracts | The three Rust commands above; no frontend check | **NOT RUN** |
| `a5530b06c4df8f457c8f806a4c11100ba4260557` | refactor(memory): remove market-vector indexing handlers | The three Rust commands above; no frontend check | **NOT RUN** |
| `3e7cb7b73b4818deaad74915f1aaaa4697f2385d` | refactor(memory): stop exporting Qoin network adapter | The three Rust commands above; no frontend check | **NOT RUN** |
| `33b2417b86c933e909fbb798a61dfbfbe0c1ac4a` | refactor(memory): delete Qoin HTTP vector adapter | The three Rust commands above; no frontend check | **NOT RUN** |
| `ed7871044261c42ec20d16dbe69bf9699c0fdd5f` | chore(config): remove Qoin service environment variable | The three Rust commands above; no frontend check | **NOT RUN** |
| `30e47fa3bcccb2e590294bda216302e0de3f2269` | docs(memory): describe internal Qoin algorithm port | The three Rust commands above; no frontend check | **NOT RUN** |
| `4655f85d3539be619d2894b971404a12496c1269` | feat(memory): version lexical vectors for Qoin memory algorithm | The three Rust commands above; no frontend check | **NOT RUN** |
| `c6601d193a4c885cfc35e118ac2c80ccd0f49879` | docs: remove retired service variable reference | The three Rust commands above; no frontend check | **NOT RUN** |
| `8635aa9cec5e94ad76a3bb6d7da141621bcc7531` | feat(config): configure Qoin memory algorithm policy | The three Rust commands above; no frontend check | **NOT RUN** |
| `e5f220d00cc4b748daa17b31c445ad3ae63f18d5` | feat(memory): store Qoin algorithm policy in app state | The three Rust commands above; no frontend check | **NOT RUN** |
| `60bba651d3d17c4239e2fb4502eea67973562255` | feat(memory): wire Qoin algorithm config at startup | The three Rust commands above; no frontend check | **NOT RUN** |
| `ac8ea0563ef7fac597073b5446c12abc29c4cde1` | fix(memory): normalize QKV relevance per query | The three Rust commands above; no frontend check | **NOT RUN** |
| `2bf0036f8e3b45c62fbe1a348a3ff0fdc51982fd` | feat(memory): configure Qoin reference injection budget | The three Rust commands above; no frontend check | **NOT RUN** |
| `abf6e5bc5a28bf19483a4fb5981685e2ff7271fd` | feat(memory): persist scoped task retrieval traces | The three Rust commands above; no frontend check | **NOT RUN** |
| `2e8ce6398f3c548360f2bdbfb82cabb2e613410a` | feat(memory): inject Qoin-ranked chat references into agent tasks | The three Rust commands above; no frontend check | **NOT RUN** |
| `55b400a33477ca228de1dec995f8a5977bacabc9` | feat(memory): expose owner-scoped task retrieval traces | The three Rust commands above; no frontend check | **NOT RUN** |
| `9936cb7732f0416de6bf114916909d1878587f44` | feat(memory): add scoped retrieval trace read route | The three Rust commands above; no frontend check | **NOT RUN** |
| `28d1afbb2c56ad0f96879461e829c05284cd4a8e` | feat(memory): track per-message vector indexing status | The three Rust commands above; no frontend check | **NOT RUN** |
| `4b7fe38769eaf803de9c1f471ded9428b5e30dd0` | feat(chats): index saved messages asynchronously | The three Rust commands above; no frontend check | **NOT RUN** |
| `a607195f5dd3472c9b06de9ecb05e6f87cc26360` | fix(chats): requeue edited supervisor responses for indexing | The three Rust commands above; no frontend check | **NOT RUN** |
| `1e5619f7d7f833e3ee9ce44d27609c052d61fdad` | feat(memory): retry pending chat vector indexing on schedule | The three Rust commands above; no frontend check | **NOT RUN** |
| `8662318a54e23e4e746833519ed877b35947355f` | fix(memory): persist retrieval trace identifiers consistently | The three Rust commands above; no frontend check | **NOT RUN** |
| `fb2331bb99c5e0ff0acef54cfc7679725739d958` | fix(memory): reject malformed persisted trace identifiers | The three Rust commands above; no frontend check | **NOT RUN** |
| `44f9ddd60f91232274d7719e9634f960adf02340` | feat(memory): support document sources in retrieval traces | The three Rust commands above; no frontend check | **NOT RUN** |
| `f1f057e5e2208b371549481cd4030b8d8fe3b3a7` | feat(memory): retrieve scoped project and workspace documents | The three Rust commands above; no frontend check | **NOT RUN** |
| `b790a82a233eb23499507a0c2c0f168cd9e57b98` | fix(memory): report both Qoin vector magnitudes | The three Rust commands above; no frontend check | **NOT RUN** |
| `fbf19b6c2a40340f26db8d51062147c7a641bbad` | fix(memory): keep external embeddings explicitly opt-in | The three Rust commands above; no frontend check | **NOT RUN** |
| `cd880d8c26d6099a2e0463fb5fe81fe9a406b564` | docs(memory): update QKV retrieval for internal Qoin vectors | The three Rust commands above; no frontend check | **NOT RUN** |
| `dd78db7a9adaa0f381cb6271650cc5226ff31edf` | docs(memory): document async indexing and Qoin retrieval | The three Rust commands above; no frontend check | **NOT RUN** |
| `953f618a5fb07caa95ed90213df20f8813ab0d86` | test(memory): cover retrieval trace tenant isolation | The three Rust commands above; no frontend check | **NOT RUN** |
| `72cbc9224f1927ba9cc8b1bf0c0c675dfe491846` | test(memory): assert workspace and owner vector isolation | The three Rust commands above; no frontend check | **NOT RUN** |
| `13f8ef339420aed3f8b014cd5c423e82fc794b48` | fix(memory): preserve historical vector model versions | The three Rust commands above; no frontend check | **NOT RUN** |
| `5969741b400fb4ea783e5c1e3a33c8339d23cda8` | feat(memory): apply configured Qoin lexical model dimension | The three Rust commands above; no frontend check | **NOT RUN** |
| `24b8b1c383cd29d67612aeafb1ecbdbdacfe2840` | feat(memory): configure lexical vector dimensions by model | The three Rust commands above; no frontend check | **NOT RUN** |
| `edbf909392011ceac8084fa4c6a2869a9e49d6e7` | test(memory): update lexical provider fixtures | The three Rust commands above; no frontend check | **NOT RUN** |
| `d5a504f5ca75c17beeb19a48f6882a50bc6537c6` | docs(memory): record Qoin algorithm verification ledger | The three Rust commands above; no frontend check | **NOT RUN** |
| `b70af285bdb9fed5df09645493dd503cba45388f` | test(memory): use configured lexical provider fixtures | The three Rust commands above; no frontend check | **NOT RUN** |
| `3cdabf6d1d32d72a208942f863ee53213896b12f` | docs(memory): distinguish covered and pending Qoin regressions | The three Rust commands above; no frontend check | **NOT RUN** |
| `5a2d1ea80b2623c62c2e105cbd4b5d5486b9ced8` | docs(memory): clarify internal vector ownership | The three Rust commands above; no frontend check | **NOT RUN** |
| `f154d0b86d6c630932ece361d685d19ac14f3d47` | docs(memory): record Qoin ownership and coverage updates | The three Rust commands above; no frontend check | **NOT RUN** |
| `f297630d6ef94c1ec56493012344e9677e4c2ab9` | docs(memory): record internal Qoin implementation decisions | The three Rust commands above; no frontend check | **NOT RUN** |
| `f8f6d4fb38570e13994121e1b029be1ba65081a2` | docs(memory): record implementation decision ledger | The three Rust commands above; no frontend check | **NOT RUN** |
| `e90b312f6f9a860a67a5cdbdac26e20f981ab0fd` | feat(memory): add bounded Qoin reference-data formatter | The three Rust commands above; no frontend check | **NOT RUN** |
| `a38c3c0f9da4dafa590c24ca27c54f2c80d19484` | fix(memory): enforce full Qoin reference block size limit | The three Rust commands above; no frontend check | **NOT RUN** |
| `a408e48395c7e7d53f4f0978b0db6e871d37c621` | fix(memory): preserve newlines in reference data formatting | The three Rust commands above; no frontend check | **NOT RUN** |
| `14bf8fd22422aedb6c786a37bc2b626db7342831` | fix(memory): preserve newlines in reference data formatting | The three Rust commands above; no frontend check | **NOT RUN** |
| `f7105fa7761ceeee8372aaeccd265960ce6dce1e` | docs(memory): update Qoin prompt regression ledger | The three Rust commands above; no frontend check | **NOT RUN** |
| `2d3bf4af0a8f689f09701ed67c7e446a2f70a272` | Trace only reference items actually injected into the prompt | The three Rust commands above; no frontend check | **NOT RUN** |
| `bf60f2cad2c1e3d3f2afd9710373dece12d8601d` | Expose local approved-memory indexing route without market symbol | The three Rust commands above; no frontend check | **NOT RUN** |
| `321e88babfb1a9b1d234d1c975a0222a1ea316d4` | Document local memory indexing endpoint | The three Rust commands above; no frontend check | **NOT RUN** |
| `276345c1a384517c5c2fdde5f428c4a9034c2eaf` | List the initial 54 implementation commits | The three Rust commands above; no frontend check | **NOT RUN** |
| `dd89bee128a4420323506be5883667075da5a4ad` | Record retrieval trace consistency fix | The three Rust commands above; no frontend check | **NOT RUN** |
| `be5fd63f66973b995a9d220835e1fdb1af34a2d9` | Record local indexing route changes | The three Rust commands above; no frontend check | **NOT RUN** |
| `2f6c8568e40dc3fffa4bee8c1e29ebed481319d0` | Record the local approved-memory indexing route in decisions | The three Rust commands above; no frontend check | **NOT RUN** |
| `86563d7fbf9d9d1a39a92a4478e248595a409b73` | Complete the implementation commit ledger | The three Rust commands above; no frontend check | **NOT RUN** |
| `f01f081b27bc975c841239657cc57362898985d7` | Clarify master-only verification ledger scope | The three Rust commands above; no frontend check | **NOT RUN** |
| `376aa41b02e93788cf161d715b570e066d4de4fa` | Record the final local indexing route documentation | The three Rust commands above; no frontend check | **NOT RUN** |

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
