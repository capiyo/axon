# State of the repository

**Authoritative branch:** `master` (all implementation changes go directly to this branch).

## Persistence decision — MongoDB only

MongoDB is Future's sole persistence backend. This is a hard architectural requirement, not an optional production profile.

- No SQLite runtime, dependency, adapter, test database, migration, local database file, or fallback is supported.
- `FUTURE_MONGODB_URI` is required in every environment.
- Users, workspaces, memberships, agents, artifacts, tasks, projects, credentials, audit events, model usage, task leases, chat state, agent memory, capability memory and versioned memory documents are stored through MongoDB-backed repositories.
- In-memory maps are caches only. They are not a durable fallback.
- MongoDB transactions are used for coordinated entity/audit and identity/workspace writes. Use a replica set or sharded cluster that supports transactions.

The active entry point is `backend/axum/src/main.rs`. It creates the MongoDB backend and repositories before starting the HTTP listener. Startup fails if MongoDB is not configured or cannot be reached.

## Implemented foundations

- Rust/Axum backend with authenticated API routes and Firebase ID-token verification.
- MongoDB-backed user provisioning and personal workspaces.
- Workspace-scoped entities, membership and project authorization, agent credentials, audit records, task execution leases and model spend tracking.
- MongoDB-backed Chats and Sessions, including transcript history, last-message previews, per-user unread counts, likes, archive state and approved project memory.
- Chat prompts create owner-scoped, persisted supervisor runs; live stage updates, planner checklists, worker summaries, deterministic checks and independent reviews are visible inside the originating Session. Chat-linked runs remain private to their creator even in shared workspaces.
- QKV multi-head attention is blended into the final Qoin memory rank (20% default, configurable and included in the scoring-policy hash); percentile normalization prevents softmax probability dilution as the candidate set grows.
- Supervisor orchestration now includes a bounded two-round specialist discussion, immutable shared contract, specialist-specific dependency DAG, parallel dependency-ready execution, independent per-criterion checking, targeted repair, fail-closed human-review state, MongoDB checkpoints and startup recovery.
- Supervisor run prompts, shared contracts, accepted deliverables and verdicts are persisted as versioned MongoDB memory documents and linked with workspace-scoped Qoin memory relationships; chat retrieval traces can record followed links.
- Server-side `AgentRuntime` supports Anthropic Messages and OpenAI Chat Completions-compatible HTTP inference. Provider credentials are read from server environment and are not stored in registry records.
- A provider-neutral `AiProvider` request/response contract exists, but supervisor execution still calls `AgentRuntime` directly; the interface is not yet the single dispatch boundary for every adapter.
- Model registry records include abilities, categories, context limits, privacy terms, health and approval status. Discovery is limited to explicitly registered active providers and configured catalog endpoints; discovered models are candidates, not trusted or approved agents.
- Per-task model discovery and deterministic model assignment are present.
- Specialist task graphs are persisted in MongoDB, validated for typed `after`/`consumes`/`review_by` dependency edges and cycles, scheduled with bounded concurrency and retry budgets, and checkpointed under a renewable fencing lease. The chat-linked supervisor flow uses the contract-gated specialist executor rather than the legacy provider-pool recovery path.
- React web, React Native mobile and Tauri desktop foundations.
- Provider-neutral contracts and a Python connector for user-authorized conversation handoff.
- Render blueprint and Docker image for API hosting.

## Authentication

The current backend entry point requires `FIREBASE_PROJECT_ID` and initializes Firebase ID-token verification. Firebase Authentication is configured against the temporary Funspot project. Web and mobile clients use Firebase Auth with Google as the provider; mobile sessions persist through AsyncStorage-backed Firebase Auth. Future provisions Firebase-scoped user identities and personal workspaces in MongoDB. Existing direct-Google identity records are not automatically linked to Firebase UIDs; any account migration requires an explicit verified linking flow. See [Funspot Firebase reuse](FUNSPOT_FIREBASE_REUSE.md) and [the Axum runtime guide](../backend/axum/README.md).

## Hosting

See [Render deployment](RENDER_DEPLOYMENT.md) and [MongoDB setup](MONGODB_SETUP.md).

The API exposes:

- `GET /health`: liveness.
- `GET /ready`: readiness; requires both the core MongoDB repository and memory-document repository to respond.

Render's API health check uses `/ready`. The static web application is configured to call the API service URL.

## Remaining production and execution gates

These items are not claimed complete merely because implementation files or deployment definitions exist:

- Complete the current master CI run on the exact integrated SHA; the new specialist-flow code is committed, but it is not TESTED until that run passes.
- Validate Render blueprint schema and complete an actual deployment.
- Configure Atlas replica-set deployment, network allowlist, least-privilege credentials, backups and restore test.
- Complete real web and mobile Firebase/Google sign-in tests, including release Android signing fingerprints.
- Exercise MongoDB outage, restart, transaction retry and data-recovery behavior.
- Specialist worker DAG execution now uses MongoDB owner leases, renewal and fencing for worker checkpoints/artifacts. The earlier planning/discussion stage still uses a process-local run mutex; fence the entire run lifecycle before enabling multi-instance supervisor execution.
- Extend the persisted DAG with explicit cancellation, deadlines, compensation and end-to-end idempotency semantics; current dependency scheduling, bounded retries, recovery and fenced writes are implemented.
- Unify provider execution behind the `AiProvider` adapter registry; add provider contract tests, rate-limit handling, usage/cost capture and budget enforcement.
- Add governed external agent enrollment and evidence-backed capability manifests. Do not treat provider model catalog discovery as arbitrary agent discovery.
- Add sandboxed, permissioned repository/build/test tools with retained command evidence and bounded repair integration.
- Complete the production security review for workspace isolation, authorization, CORS, SSRF, rate limits, secrets, logs and abuse controls.
- Verify every user-facing workflow against the hosted API.
- Complete load, latency, error-rate and operational alerting checks.
- Memory retrieval currently includes a deterministic lexical QKV fallback when semantic embeddings are not configured; this is not a claim of managed vector search.

The detailed capability matrix, safety model and acceptance criteria are in [Autonomous execution capability audit](AUTONOMOUS_EXECUTION.md).


## Verification snapshot — 2026-12-01

- **WRITTEN:** Rust CI commands are configured on `master`, including `cargo check --workspace --all-targets`; web build/typecheck and mobile typecheck jobs are configured. The bounded task-graph module and unit tests are written.
- **TESTED:** No current-master backend or frontend commands were run in this session. The environment has Node.js v22.16.0 and npm 10.9.2, but no `cargo` or `rustc`. The local clone attempt failed with `Could not resolve host: github.com`; therefore the project dependencies and source tree were not available locally.
- **VALIDATED:** No end-to-end prompt → graph → parallel workers → repair → independent verification → persisted outcome flow has been validated. No production deployment or multi-instance lease test is claimed.
- **Frontend lint:** `frontend/apps/web/package.json` defines `build` (which runs TypeScript project compilation and Vite); `frontend/apps/mobile/package.json` defines `typecheck`. Neither currently defines a `lint` script.
- **Branch policy:** repository metadata still reports `main` as the default branch. `master` is the requested working branch. The default-branch setting has not been changed.

The exact failed local baseline attempt was:
```text
git clone --branch master --single-branch https://github.com/capiyo/axon.git /tmp/axon
fatal: unable to access 'https://github.com/capiyo/axon.git/': Could not resolve host: github.com
```

Do not promote WRITTEN items to TESTED or VALIDATED until the exact commit's commands and acceptance tests have actually completed successfully.

## Development policy

- `master` is the sole authoritative branch.
- Do not create development branches or force-push/reset `master`.
- Port only reviewed, non-duplicate work from historical branches.
- Keep Future's application and MongoDB data independent; Funspot Firebase is a temporary shared identity/services dependency.
- Never commit secrets, OAuth credentials, MongoDB URIs or user data.


## Verification snapshot — 2026-12-03

The earlier 2026-12-01 snapshot above is historical and is superseded for the baseline by this current-master CI evidence.

- **TESTED — Slice 0 baseline:** commit `7d177dd7319a87f586ab752b912ab975610a221d`, GitHub Actions run [47085144024](https://github.com/capiyo/axon/actions/runs/47085144024), all jobs succeeded. The Rust job ran `cargo fmt --all`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`; web build, mobile typecheck, Python tests and Tauri desktop build also succeeded.
- **TESTED — Slice 1 geometry-to-chat-retrieval:** commit `df3742233cc414b328f06e5770b3f623289bd322`, GitHub Actions run [47143100179](https://github.com/capiyo/axon/actions/runs/47143100179). Rust formatting, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, `cargo test --workspace`, web build, mobile typecheck and Python tests succeeded. The Tauri desktop build was still running at the time of this record.
- **WRITTEN:** Geometry neighbour relevance is integrated into chat-history retrieval with exact workspace/owner/model-version partition filters, lexical exclusion, centroid validation, bounded configurable boost, and scoring-policy hash coverage.
- **VALIDATED:** No live MongoDB geometry-retrieval exercise has been run. The end-to-end prompt/run/second-prompt retrieval flow remains unvalidated.
- **Local execution limitation:** this environment cannot resolve `github.com` and has no local `cargo`/ `rustc`; the TESTED labels above refer to the named GitHub Actions runs, not local shell commands.
- **Formatting limitation:** a repository-wide `cargo fmt --all -- --check` attempt on commit `09ab5880682a3be1d49f218ae4dc8f1eddde322` failed before compile/lint/test steps. The existing CI comment records pre-existing rustfmt drift, so CI retains `cargo fmt --all` rather than reformat unrelated files.
- **Strict Clippy limitation:** `cargo clippy --workspace --all-targets -- -D warnings` was attempted on commit `1207949b1daa5482af377c84cea0a57cbbcc26e9` (run `47144167447`) and failed with 64 library / 68 test lint errors across unrelated existing files, including argument-count, derivable-default, DateTime clone, and MSRV lints. This slice also introduced two test-only field-reassignment lints, corrected in the following commit. CI retains the repository's existing non-strict Clippy command; the strict command is not labelled TESTED.


- **TESTED — Slice 2 supervisor-run memory indexing:** commit 173474fa51797efda674b1549f0244a0f2d45c69, GitHub Actions run 47147271805. cargo fmt --all, cargo check --workspace --all-targets, cargo clippy --workspace --all-targets, cargo test --workspace, web build, mobile typecheck and Python tests succeeded. Tauri desktop build was still running at the time of this record.
- **WRITTEN — Slice 2:** MongoDB supervisor evidence outbox, stable IDs/content hashes, async vector indexing, legacy supervisor completion/manual review hooks, task-graph completion and restart-recovery hooks.
- **VALIDATED:** No real MongoDB outbox → Qoin vector → geometry round-trip has been exercised; this remains unvalidated.


## Verification snapshot — 2026-12-03 (current master)

- **TESTED — Slice 0 baseline:** commit 7d177dd7319a87f586ab752b912ab975610a221d, GitHub Actions run 47085144024. Verified all jobs completed successfully: cargo fmt --all, cargo check --workspace --all-targets, cargo clippy --workspace --all-targets, cargo test --workspace, web build, mobile typecheck, Python tests and Tauri desktop build.
- **TESTED — Slices 1–3 source:** commit ecf131900c824b404a29be359bf8070cdaba5bfd, GitHub Actions run 47154521840. Passed cargo fmt --all, cargo fmt --all -- --check, cargo check --workspace --all-targets, cargo clippy --workspace --all-targets, cargo test --workspace (173 passed, 0 failed), web build, mobile typecheck and Python tests. The Tauri desktop build was still in progress at the last poll; it is not claimed passed on this commit.
- **TESTED — Slice 1:** QKV-ranked chat-history retrieval reads geometry only from the exact workspace/owner/model-version partition, requires semantic-eligible stats and centroid membership, excludes lexical vectors, and applies a bounded configurable neighbour boost. Zero weight/max boost short-circuits before geometry reads. Tests cover neural-edge boost, lexical exclusion, scope isolation, disabled ranking stability and policy-hash sensitivity.
- **TESTED — Slice 2:** Supervisor prompts, decisions, accepted outputs and verdicts are queued for asynchronous Qoin vector indexing with deterministic IDs, content hashes and idempotent status transitions.
- **TESTED — Slice 3:** Discovered Agent candidates are linked to registered model records, gated by persisted canary and explicit approval, and learn role/skill capabilities only from passed public task-graph outcomes. Private task outcomes do not update global Agent capabilities.
- **STRICT CLIPPY ATTEMPT:** cargo clippy --workspace --all-targets -- -D warnings on commit 10fecca93af26c6af3d07b710558b0c9b4f64029, run 47153624560, failed with 63 existing lint diagnostics across unrelated modules and pre-existing functions. Findings included MSRV, argument-count, DateTime clone, map-entry, derivable-default and other lints. The provider_pool MSRV/clone findings were corrected afterward, but strict Clippy was not rerun. The main CI retains the repository's standard Clippy command; no lint was silenced with #[allow].
- **Formatting:** CI runs cargo fmt --all to normalize documented pre-existing rustfmt drift, then cargo fmt --all -- --check; both passed on run 47154521840.
- **VALIDATED:** No live MongoDB outbox-to-vector-to-geometry round-trip, real provider canary/inference call, or end-to-end second-prompt retrieval test has been performed.
- **Not yet implemented:** bounded pre-split discussion, deliverables completion gate, full QKV+Qoin+geometry context injection and retrieval trace, MongoDB end-to-end test, and web/mobile geometry view.
- **Provider spend gate:** No provider canary or additional inference calls were executed during this coding session. Slice 4 requires explicit authorization for the additional bounded agent-proposal calls before implementation.

## Verification snapshot — 2026-12-04 specialist orchestration integration

- **WRITTEN — master:** bounded specialist discussion, contract arbitration, specialist DAG, fenced worker execution, independent criterion checking, targeted repair, terminal human-review state, Qoin memory links and web/mobile deliverable status UI have been integrated from the reviewed orchestration implementation.
- **WRITTEN — CI configuration:** Rust CI now starts a MongoDB service and exposes `FUTURE_TEST_MONGODB_URI` for Mongo-backed integration tests. The current standard Clippy command remains non-strict; historical strict-Clippy failures are not hidden or reclassified.
- **TESTED:** pending the GitHub Actions run for the integrated master SHA. Do not claim the integration compiles or passes until all CI jobs finish successfully.
- **VALIDATED:** not yet. No live Render revision, Atlas production data, real provider billing/inference, multi-instance lease contention, or complete mobile/web sign-in and prompt-to-accepted-deliverable journey has been exercised in production.
- **Execution boundary:** the specialist DAG is provider-executed and independently checked; it does not grant arbitrary shell access, repository writes, production deployment, payments or destructive actions.


## Verification snapshot — 2026-12-04 memory-indexing extraction

- **WRITTEN:** commit `5078d107339a8b4cc7eba5c43396a0e344a63747` extracted the existing chat and supervisor-memory vector backfill pass into `backend/axum/src/memory_indexing.rs`, exported it from `lib.rs`, and kept the 300-second retry loop in `main.rs`. The extracted loop body was compared with the original after normalizing the borrowed provider argument: 6,207 characters matched exactly.
- **TESTED:** follow-up commit `a786b6d473251c7838257e8825518e314235a50e`, GitHub Actions run [47326179018](https://github.com/capiyo/axon/actions/runs/47326179018), passed `cargo fmt --all`, `cargo fmt --all -- --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`. The Rust test log reports 205 passed, 0 failed. Web build, mobile typecheck and Python connector tests also passed on this run; Tauri desktop build was still in progress at the last check.
- **NOT VALIDATED:** this extraction does not prove the live chat → centroid → edge → retrieval chain; no replica-set end-to-end chain test has run.
- **Local command limitation:** the execution environment cannot resolve `github.com`, so the repository could not be cloned for local Cargo commands. The TESTED labels above refer to the exact GitHub Actions run, not local execution.
- **Cargo.lock:** no `Cargo.lock` exists in the repository tree at this commit; the CI runner's generated lockfile was not committed.


## Verification snapshot — 2026-12-04 live MongoDB test infrastructure

- **TESTED — Item 5:** commit `6f7a47981324a5a0e3d97f4bc4ebd552664b1afd`, GitHub Actions run [47327576771](https://github.com/capiyo/axon/actions/runs/47327576771). The Rust job started a single-node `mongo:7` replica set, initialized `rs0`, and passed the primary readiness check. It then passed `cargo fmt --all`, `cargo fmt --all -- --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`.
- **TESTED:** the live test `memory_store::memory_link_tests::mongodb_chat_links_are_workspace_owner_and_version_scoped_and_idempotent` completed `ok`; the workspace test result was 205 passed, 0 failed. The test asserts `MongoBackend::transactions_supported()`.
- **TESTED:** web build, mobile typecheck and Python connector tests passed on the same run. The Tauri desktop build was still running at the last status check; it is not included in this slice's required acceptance commands.
- **WRITTEN:** `backend/axum/tests/support/live_mongo.rs` is the shared live-test guard. When the URI is absent it prints an explicit skip; when `FUTURE_REQUIRE_LIVE_MONGODB=1` it fails instead. CI sets that flag and uses `mongodb://127.0.0.1:27017/?replicaSet=rs0`.
- **NOT VALIDATED:** this proves the existing live chat-link test runs against a transaction-capable replica set. It does not validate the complete chat → backfill → centroid → edges/clusters → retrieval chain; that is Item 1.
- **Local command limitation:** no local checkout was available because this execution environment cannot resolve `github.com`; the TESTED labels refer to the exact GitHub Actions run.


## Verification snapshot — 2026-12-06 local compile and test run

- **TESTED (local, cargo 1.100.1, no Cargo.lock committed):** `cargo check -p future-api --lib --tests` compiles on `ef94a84d`. `cargo test -p future-api --lib`: the new tests below pass.
- **FAILING BEFORE THIS CHANGE (unchanged on clean master):** `supervisor::tests::quick_level_keeps_one_worker_but_requires_the_two_agent_supervisor_debate` and `supervisor::tests::quick_level_requests_repair_when_deterministic_checks_fail_even_after_debate` fail with `MissingEvidence { supervisor_id: "supervisor-a" }` because the test `review()` fixture carries no evidence.
- **WRITTEN + TESTED:** specialist workers now receive the real output of the nodes they depend on, labelled provisional and untrusted (`upstream_deliverables_reference`); greetings and acknowledgements no longer start a supervisor run (`is_trivial_message`); supervisor chat messages are authored "Future".
- **NOT IMPLEMENTED:** planner-recommended agents, typed dependency edges, mid-run planner routing and change requests, per-agent retrieval and provisional vector tier, retrieval trace, per-agent session messages with avatars, removal of the web geometry panel.
- **NOT VALIDATED:** no live MongoDB or provider run.


## Slice 2 — 2026-12-06 (planner recommendations, agent identity in sessions)

- **TESTED:** `cargo test -p future-api --lib`: 215 passed, 2 failed (the same two pre-existing `quick_level_*` failures). Web `tsc -b` and `vite build` pass; mobile `tsc --noEmit` passes.
- **WRITTEN + TESTED (unit):** planner may set `recommended_model` per node and `ordering_only` dependencies; the router honors a recommendation only when the model passes the registry eligibility checks (`assign_recommended_specialist_model`), otherwise falls back, and the assignment records `selection`. Planner prompt lists approved model names.
- **WRITTEN + TESTED (pure logic only):** `MessageAuthor` (idempotency key, https-only avatar, length bounds).
- **WRITTEN, NOT RUN AGAINST MONGODB:** `append_agent_message` and its three call sites (specialist deliverable, discussion proposal, supervisor debate turn). Web and mobile render the author name, role and avatar when present; the web geometry panel is removed.
- **NOT IMPLEMENTED:** agent avatar upload and default avatars (fields exist, no source yet), `review_by` peer feedback, planner routing and change requests mid-run, per-agent retrieval with a provisional vector tier, retrieval trace, checker/verdict session messages.

## Slice 3 — 2026-12-06 (per-agent retrieval and trace)

- **TESTED:** `cargo test -p future-api --lib`: 217 passed, 2 failed (same two pre-existing `quick_level_*` failures).
- **WRITTEN + TESTED (unit):** `RetrievalTrace` (ids and weights in thousandths, query fingerprint, never text), capped to 300 per run.
- **WRITTEN, NOT RUN AGAINST MONGODB OR A LIVE PROVIDER:** `retrieve_for_agent`. Each discussion proposal and each specialist worker now retrieves with its own query (objective, role, deliverable) and its own model id, over accepted work plus centroid-connected chat history, within a 6,000-character budget. It falls back to the run-wide context when the per-agent result is empty. Traces are stored on the run (`retrieval_traces`) and readable only through the existing owner-authenticated run endpoint; there is no UI.
- **STILL NOT IMPLEMENTED:** provisional in-run vector tier (a downstream agent gets upstream output via consumed dependencies, not via vector search), per-agent retrieval for planner, checker and supervisors, `review_by` peer feedback, planner routing and change requests, agent avatar upload, verdict session messages.


## Slice 5 — 2026-12-06 (live Qoin memory and typed orchestration)

- **WRITTEN — master:** agent-authored Session messages are now indexed immediately into the private chat vector partition using the configured Qoin embedding provider; the durable message index status is updated, and the periodic backfill remains the retry path.
- **WRITTEN — master:** specialist discussion proposals and worker deliverables are persisted as owner/workspace/chat/run-scoped `supervisor_provisional` outbox items and immediately indexed into the same source Session vector space. They remain provisional and are not promoted into accepted workspace memory. Subsequent agents can retrieve them through their own Qoin query and attention pass.
- **WRITTEN — master:** planner, discussion specialists, workers, checker and both supervisors now retrieve per-agent Qoin context and checkpoint their id/weight-only retrieval trace before inference. The generic task-graph executor also injects typed `consumes` and `review_by` prerequisite artifacts while `after` remains ordering-only.
- **WRITTEN — master:** task plans accept typed dependency edges: `after` (ordering only), `consumes` (wait and inject prerequisite output), and `review_by` (reviewer-only wait and inject). The edge kind is persisted in the Mongo-backed task graph, while legacy `dependencies` and `ordering_only` remain backward compatible.
- **TESTED:** pending GitHub Actions CI for the current master SHA. No compile, unit-test, or MongoDB integration pass is claimed until the run finishes.
- **NOT VALIDATED:** no live provider prompt-to-second-agent retrieval round-trip has been run against Atlas/Render. Immediate indexing and retrieval are connected in source, but production behavior remains unproven.
- **STILL NOT IMPLEMENTED:** mid-run planner replanning/rerouting after a change request; agent avatar upload and trusted default profile imagery; sandboxed repository/build/test execution with retained command evidence; explicit peer-review execution workflow for `review_by` beyond its typed scheduling/dependency contract; end-to-end live MongoDB/provider tests.

## Slice 4 — 2026-12-06 (closing the agent loop)

- **TESTED:** `cargo test -p future-api --lib`: 223 passed, 0 failed.
- **FIXED:** the two `quick_level_*` failures were a test-fixture error (the shared `review()` helper cited a deterministic check named `build`, but those tests record `format`). The evidence rule was correct and is unchanged.
- **WRITTEN + TESTED (unit):** bounded peer change requests (`open_change_request`: only from a node to its own upstream dependency, 2 per edge, 6 per run, reasons clipped to 1,000 characters); `verdict_summary`; backward-compatible worker output parsing.
- **WRITTEN, NOT RUN AGAINST MONGODB OR A LIVE PROVIDER:** workers may return `change_requests`; accepted requests are recorded on the run and posted into the session as that agent; the independent checker receives them as untrusted claims and adjudicates through the existing targeted-repair path; the checker now retrieves context for its own agent id (traced) and posts one verdict message per deliverable as itself.
- **DESIGN NOTE:** a change request never edits another agent's output or the contract. It only informs the independent checker, which marks the upstream deliverable failed (and so triggers the existing bounded repair) when the concern is genuine.
- **STILL NOT IMPLEMENTED:** automatic re-run of an already-accepted upstream node outside the repair path, `review_by` blocking edges, a provisional in-run vector tier, per-agent retrieval for the planner and the two supervisors, agent avatar upload and defaults, a live end-to-end run.

## Slice 6 — 2026-12-06 (blocker 2: specialist abilities)

- **FOUND:** abilities could only be set when a model was created by hand; discovered models carry none, and approval grants none, so specialist roles could not be staffed.
- **TESTED (unit):** ability normalization and bounds; coverage counts only approved, healthy, unflagged models with the capability. `cargo test --lib`: 227 passed, 0 failed.
- **WRITTEN, NOT RUN AGAINST MONGODB:** `PUT /api/v1/admin/models/:model_id/abilities` (audited with previous and new lists and a required note) and `GET /api/v1/admin/specialist-coverage`. See `docs/SPECIALIST_ABILITIES.md`.
- **STILL BLOCKING:** abilities are an operator attestation, not a measured result; no specialist-specific evaluation exists.

## Slice 7 — 2026-12-06 (blocker 6: cost guard on autonomous intake)

- **TESTED (unit):** `intake_guard` decisions and environment fallback. `cargo test --lib`: 231 passed, 0 failed.
- **WRITTEN, NOT RUN AGAINST MONGODB:** chat intake now checks per-account limits before starting a run: at most 2 active runs, 12 runs per hour and 60 per day by default, from persisted run records. Override with `FUTURE_INTAKE_MAX_ACTIVE_RUNS`, `FUTURE_INTAKE_MAX_RUNS_PER_HOUR`, `FUTURE_INTAKE_MAX_RUNS_PER_DAY` (1 to 10000; invalid values keep the defaults). A held-back message is still saved, and Future posts a plain notice in the session.
- **LIMIT:** counts are per process memory of loaded runs; with more than one backend instance each instance would count only runs it loaded.
