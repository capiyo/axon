# Local Quickstart

This guide starts the current MongoDB-only Axon backend and the web/mobile clients.

## 1. Start MongoDB

Use MongoDB Atlas or a local MongoDB replica set. Axon uses MongoDB transactions for coordinated entity and audit writes; a standalone MongoDB server without replica-set support is not sufficient.

For local development, start a single-node replica set and initialize it once:

```sh
mongod --replSet rs0 --bind_ip 127.0.0.1 --port 27017
```

In another terminal, run `mongosh` and initialize the replica set if it has not already been initialized:

```javascript
rs.initiate()
```

## 2. Configure and start the API

Copy `backend/axum/.env.example` to `backend/axum/.env` or export the variables in your shell. Never commit the real file.

Required values:

```dotenv
AXON_ENV=development
AXON_MONGODB_URI=mongodb://127.0.0.1:27017/?replicaSet=rs0
AXON_MONGODB_DATABASE=axon
AXON_MONGODB_COLLECTION=memory_documents
GOOGLE_OAUTH_CLIENT_IDS=your-web-client-id.apps.googleusercontent.com,your-android-client-id.apps.googleusercontent.com,your-ios-client-id.apps.googleusercontent.com
AXON_ENABLE_SIMULATOR=false
```

Then run from the repository root:

```sh
cargo run -p axon-api
```

The API listens on `http://127.0.0.1:8080` by default (or the hosting platform's `PORT`). `GET /health` is liveness; `GET /ready` checks both the core MongoDB repository and the memory-document repository. Readiness fails closed if either is unavailable. There is no SQLite configuration, local database file, SQL adapter, or SQLite fallback.

## 3. Start the web client

```sh
cd frontend/apps/web
npm install
npm run dev
```

Set `VITE_GOOGLE_CLIENT_ID` to the Google Web OAuth client ID and `VITE_AXON_API_URL` to the Axon API URL in the app's local environment. Open the Vite URL printed in the terminal.

## 4. Start the mobile client

```sh
cd frontend/apps/mobile
npm install
npx expo start
```

Set `EXPO_PUBLIC_AXON_API_URL` and the platform-specific Google OAuth client IDs in `frontend/apps/mobile/.env`. For an Android emulator, use `http://10.0.2.2:8080`; for a physical device, use the computer's LAN address or `adb reverse tcp:8080 tcp:8080`.

## 5. Sign in and use Axon

Axon uses Google Identity Services. The web and mobile clients obtain a Google ID token and send it to the API as a bearer token. The API validates the token's signature, issuer, audience, expiry and verified-email claim, then provisions the Axon user and personal workspace in MongoDB on first authenticated use.

Configure the OAuth consent screen and authorized origins/package IDs in Google Cloud. Add all accepted client IDs to `GOOGLE_OAUTH_CLIENT_IDS`. Do not configure Firebase as an intermediate identity/token database for this current implementation.

## 6. Persistence and production

MongoDB is the only durable store for users, workspaces, memberships, agents, artifacts, tasks, audit events, credentials, projects, model usage, chat state, agent memory and immutable memory documents. The process-local maps are runtime caches only; MongoDB remains authoritative.

Use MongoDB Atlas or another replica-set/sharded deployment that supports transactions. Configure TLS, least-privilege database credentials, network allowlists, automated backups and a tested restore procedure. Set `AXON_MONGODB_URI` only in the hosting provider's secret manager.

See [MongoDB setup](MONGODB_SETUP.md), [MongoDB architecture](MONGODB_ARCHITECTURE.md), and [Render deployment](RENDER_DEPLOYMENT.md).

## Current limitations

- Provider labels and agent registration do not themselves connect to provider APIs; the user-mediated handoff remains the default.
- The current memory retrieval fallback is deterministic lexical QKV, not a neural embedding model.
- A successful API health check does not establish production readiness. Run builds, tests, real Google sign-in checks, MongoDB failure/restart tests, backup/restore drills, security review and load tests before onboarding users.
