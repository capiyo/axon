# Axon deployment on Render

This is the deployment guide for the current `master` runtime. The repository's production entry point is `backend/axum/src/main.rs`.

## Services

The root `render.yaml` provisions:

- `axon-api`: Docker-based Rust/Axum API, built from the repository root.
- `axon`: static React/Vite web application, built from `frontend/apps/web`.

The API listens on Render's injected `PORT` (Render supplies it at runtime), binds to `0.0.0.0`, and exposes `/health` and `/ready`. Render uses `/ready` as its health check. The web app calls the API at `https://axon-api.onrender.com`.

## Required external configuration

Before the first deploy, create/configure:

1. A MongoDB Atlas database and a database user with least-privilege access to the Axon database. Add Render's outbound network access according to the Atlas network-access policy. Do not commit the URI.
2. A Google OAuth 2.0 Web client. Add `https://axon.onrender.com` as an authorized JavaScript origin and configure the OAuth consent screen.
3. Any additional Google OAuth client IDs used by mobile clients.

Set these values when Render prompts for the blueprint's unsupplied environment variables:

| Render variable | Value |
|---|---|
| `AXON_MONGODB_URI` | MongoDB Atlas connection URI (secret) |
| `GOOGLE_OAUTH_CLIENT_IDS` | Comma-separated Google OAuth client IDs accepted by the API (secret/configuration) |
| `VITE_GOOGLE_CLIENT_ID` | Google Web OAuth client ID (public build-time configuration) |

The blueprint sets `AXON_ENV=production`, `AXON_HOST=0.0.0.0`, disables the simulator, and configures the web origin for API CORS. MongoDB database and memory collection names default to `axon` and `memory_documents`.

## Important persistence architecture discrepancy

The current executable `main.rs` connects `MongoBackend`, `MongoEntityRepository`, `MemoryStore`, and MongoDB memory-document repositories. It does not initialize `SqliteStorage`. Some architecture and state-of-repository documentation still describes SQLite as the production authority. That documentation does not match the current executable path.

Therefore this blueprint provisions MongoDB for the current executable; it does not silently claim that SQLite is authoritative. Before treating this as the final production architecture, reconcile the executable and storage adapters with the documented decision that SQLite owns identity/lifecycle/outbox state and MongoDB stores immutable memory documents. Do not migrate or delete existing data as part of that reconciliation without a reviewed migration plan.

## Deployment sequence

1. Connect the GitHub repository `capiyo/axon` to Render.
2. Select the repository's authoritative `master` branch. The GitHub repository default branch is currently documented as `main`; do not deploy that stale branch.
3. Apply the root Render blueprint and enter the required unsupplied environment variables.
4. Confirm the API deploy becomes healthy at `/ready`.
5. Confirm the web static site is published at `https://axon.onrender.com`.
6. Test Google sign-in, workspace provisioning, workspace reload after API restart, chat create/read, memory operations, and cross-workspace isolation.
7. Verify MongoDB backups, restore procedure, alerting, and provider-key handling before inviting real users.

## Verification boundary

A Render blueprint and successful image build do not prove production readiness. The current repository state still requires live MongoDB failure/restart and backup/restore drills, real Google OAuth sign-in tests, security review, and load/performance measurements. Provider execution is not implied by the manual agent handoff UI.
