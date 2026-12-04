# Future Rust/Axum API

The Axum service is Future's authoritative backend. MongoDB is the sole persistence backend.

## Configuration

Required environment variables:

```dotenv
FUTURE_MONGODB_URI=mongodb+srv://...
FUTURE_MONGODB_DATABASE=future
FUTURE_MONGODB_COLLECTION=memory_documents
FIREBASE_PROJECT_ID=your-firebase-project-id
FUTURE_ENABLE_SIMULATOR=false
```

Provider credentials use `FUTURE_AGENT_<PROVIDER>_BASE_URL`, `FUTURE_AGENT_<PROVIDER>_API_KEY`, and `FUTURE_AGENT_<PROVIDER>_MODEL`. The provider manifest path is selected with `FUTURE_PROVIDERS_FILE`.

Optional variables include `FUTURE_MONGODB_MAX_POOL_SIZE`, `FUTURE_MONGODB_CONNECT_TIMEOUT_MS`, `FUTURE_MONGODB_SERVER_SELECTION_TIMEOUT_MS`, `FUTURE_ALLOWED_ORIGINS`, `FUTURE_PLATFORM_ADMIN_EMAILS`, `FUTURE_QOIN_MEMORY_SCORING_CONFIG`, `FUTURE_EMBEDDING_API_KEY`, `FUTURE_EMBEDDING_BASE_URL`, `FUTURE_EMBEDDING_MODEL`, `FUTURE_CHAT_GEOMETRY_NEURAL_MODEL_VERSIONS`, `FUTURE_QOIN_GEOMETRY_NEIGHBOUR_WEIGHT`, `FUTURE_QOIN_GEOMETRY_NEIGHBOUR_MAX_BOOST`, `FUTURE_DAILY_BUDGET_MICROS`, `FUTURE_TASK_BUDGET_MICROS`, `FUTURE_EXPLORATION_PERCENT`, `FUTURE_MIN_MODEL_HISTORY_RUNS`, and `FUTURE_CURATED_MODELS_<CATEGORY>`, and server-side provider variables described below.

Run from the repository root:

```sh
cargo run -p future-api
```

The server requires MongoDB at startup. Use Atlas or a replica-set/sharded MongoDB deployment because core entity/audit and identity/workspace writes use multi-document transactions.

## Authentication and Firebase services

The current Axum entry point requires `FIREBASE_PROJECT_ID` and initializes the Firebase ID-token verifier. Web and mobile clients must send Firebase ID tokens as bearer tokens for this runtime. Push delivery is optional; configure `FIREBASE_SERVICE_ACCOUNT_JSON` to enable it. If push delivery is not configured, the API starts with push delivery disabled.

The temporary shared Firebase project is an integration dependency, not Future's persistence layer. MongoDB remains authoritative for Future users, workspaces, tasks, agents, registry records, audit events and memory. Keep Firebase service-account material server-side; never place it in `VITE_*` or `EXPO_PUBLIC_*` variables.

Do not infer the active authentication contract from historical Google OAuth documentation. The entry point and authentication middleware are authoritative; any future move to standalone Google OAuth must be implemented and tested as an explicit migration.

## Provider execution

Provider credentials are server-side only. The existing `AgentRuntime` supports Anthropic Messages and OpenAI Chat Completions-compatible HTTP endpoints. Configure a provider using:

```dotenv
FUTURE_AGENT_<PROVIDER_SLUG>_API_KEY=...
FUTURE_AGENT_<PROVIDER_SLUG>_MODEL=...
FUTURE_AGENT_<PROVIDER_SLUG>_BASE_URL=...
```

The model registry may instead provide a provider's `api_key_env`; configure that value with a `FUTURE_`-prefixed environment variable. The built-in provider aliases use `FUTURE_AGENT_OPENROUTER_API_KEY`, `FUTURE_AGENT_GROQ_API_KEY`, `FUTURE_AGENT_GEMINI_API_KEY`, `FUTURE_AGENT_NVIDIA_API_KEY`, `FUTURE_AGENT_MISTRAL_API_KEY`, or `FUTURE_AGENT_CEREBRAS_API_KEY`. Provider/model records do not contain secrets.

Model discovery is deliberately restricted to explicitly registered, active providers with `discovery_enabled` and configured JSON catalog endpoints. It does not crawl arbitrary websites, enumerate private accounts, scrape logged-in sessions, or automatically trust discovered models. Discovered models enter the Candidate state and require evaluation/explicit approval before assignment. A catalog endpoint is an integration contract, not proof that the provider's inference API is configured or reachable.

## Persistence and execution

MongoDB stores users, workspaces, memberships, agents, artifacts, tasks, projects, credentials, audit events, model usage, task leases, chat state, agent memory, capability memory and immutable memory documents. MongoDB is authoritative. In-memory collections are caches only and are never a durable fallback.

Supervisor runs persist stage checkpoints and can resume after API process restart. Their current per-run mutex is process-local; it is not a distributed lock. Do not run multiple API instances for supervisor execution until a MongoDB-backed supervisor-run lease with expiry, renewal, fencing/ownership checks and crash-recovery tests is in place. Existing task execution lease support must not be mistaken for supervisor-run distributed coordination.

## MongoDB memory architecture

Memory indexing, lifecycle, snapshots and retrieval are MongoDB-native:

- `chat_memory_entries` and `chat_messages` retain the original source records.
- `memory_vector_index` stores versioned QKV/Qoin index records, source provenance, visibility scope, tags, dependencies and evidence/outcome scores.
- `memory_event_sequences` allocates monotonic per-workspace source sequences.
- `memory_epoch_sequences` allocates per-workspace epoch numbers; `memory_epochs` stores immutable snapshots of the indexed records.
- `agent_memory_sessions` pins the selected epoch and records initial, deferred and progressively retrieved memory IDs.
- `memory_session_epochs` pins exact immutable long-form document versions for the document retrieval path; `memory_events` and `memory_feedback` retain lifecycle and retrieval feedback history.

The API starts a supervised minute-polling publisher that publishes at most one new epoch per workspace per hour when approved indexed records exist. Agent handover applies QKV attention and the configured Pareto budget to a pinned snapshot; progressive retrieval can only read deferred records from that same snapshot. Long-form memory documents are stored as immutable versions in the configured MongoDB memory collection.

Indexing and retrieval enforce workspace membership, chat ownership, agent ownership, task assignment and project membership. Session owner and scope bindings are revalidated for progressive retrieval. MongoDB is the only durable source for these operations; process memory is not used as a fallback.

## Health

- `GET /health`: liveness.
- `GET /ready`: readiness; requires both core MongoDB and memory-document repositories.

## Operational notes

- Configure TLS, least-privilege database access, network restrictions, backups and restore tests.
- Enforce provider-specific rate limits, timeouts, retry policy, budget reservations and data/privacy terms before enabling a provider.
- Provider execution is limited to the supported adapter protocols; it is not arbitrary tool execution.
- Build/test, hosted deployment, real-device sign-in, security review, multi-instance lease validation, and end-to-end workflow checks are separate production gates.
