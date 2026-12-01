# Axon Rust/Axum API

The Axum service is Axon's authoritative backend. MongoDB is the only persistence backend; SQLite and Firebase token bridging are not used by the current runtime.

## Configuration

Required environment variables:

```dotenv
AXON_MONGODB_URI=mongodb+srv://...
AXON_MONGODB_DATABASE=axon
AXON_MONGODB_COLLECTION=memory_documents
GOOGLE_OAUTH_CLIENT_IDS=web-client-id.apps.googleusercontent.com,android-client-id.apps.googleusercontent.com,ios-client-id.apps.googleusercontent.com
AXON_ENABLE_SIMULATOR=false
```

Optional variables include `AXON_MONGODB_MAX_POOL_SIZE`, `AXON_MONGODB_CONNECT_TIMEOUT_MS`, `AXON_MONGODB_SERVER_SELECTION_TIMEOUT_MS`, `AXON_ALLOWED_ORIGINS`, `AXON_PLATFORM_ADMIN_EMAILS`, `QOIN_API_URL`, and `AXON_QOIN_MEMORY_SCORING_CONFIG`.

Run from the repository root:

```sh
cargo run -p axon-api
```

The server requires MongoDB at startup. Use Atlas or a replica-set/sharded MongoDB deployment because core entity/audit and identity/workspace writes use multi-document transactions.

## Authentication

Web and mobile clients obtain Google ID tokens through Google Identity Services and send them as bearer tokens. The API validates the RS256 signature using Google's JWKS, issuer, audience, expiry and verified-email claim. The stable Google `sub` is used as the external identity key.

Configure every accepted OAuth client ID in `GOOGLE_OAUTH_CLIENT_IDS`. The web build also requires `VITE_GOOGLE_CLIENT_ID`. Configure authorized web origins, Android package/signing fingerprints and iOS bundle identifiers in Google Cloud.

This service does not accept Firebase ID tokens and does not require `FIREBASE_PROJECT_ID`.

## Persistence

MongoDB stores users, workspaces, memberships, agents, artifacts, tasks, projects, credentials, audit events, task leases, model usage, chat state, agent memory, capability memory and immutable memory documents. MongoDB is authoritative. In-memory collections are caches only and are never a durable fallback.

## Health

- `GET /health`: liveness.
- `GET /ready`: readiness; requires both core MongoDB and memory-document repositories.

## Operational notes

- Keep MongoDB and OAuth credentials in server-side secret storage. Never place them in `VITE_*` or `EXPO_PUBLIC_*` variables.
- Configure TLS, least-privilege database access, network restrictions, backups and restore tests.
- Provider names on agents do not establish provider API connections. External provider execution requires separate credentials, authorization and integration work.
