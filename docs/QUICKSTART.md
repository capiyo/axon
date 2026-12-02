# Local Quickstart

This guide starts the current MongoDB-only Future backend and the web/mobile clients.

## 1. Start MongoDB

Use MongoDB Atlas or a local MongoDB replica set. Future uses MongoDB transactions for coordinated entity and audit writes; a standalone MongoDB server without replica-set support is not sufficient.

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
FUTURE_ENV=development
FUTURE_MONGODB_URI=mongodb://127.0.0.1:27017/?replicaSet=rs0
FUTURE_MONGODB_DATABASE=future
FUTURE_MONGODB_COLLECTION=memory_documents
FIREBASE_PROJECT_ID=funzy-d56d7
PORT=8080
RUST_LOG=future_api=info,tower_http=info
```

Then run from the repository root:

```sh
cargo run -p future-api --bin future-api
```

The API listens on `http://127.0.0.1:8080` by default (or the hosting platform's `PORT`). `GET /health` is liveness; `GET /ready` checks both the core MongoDB repository and the memory-document repository. Readiness fails closed if either is unavailable. There is no SQLite configuration, local database file, SQL adapter, or SQLite fallback.

## 3. Start the web client

```sh
cd frontend/apps/web
npm install
npm run dev
```

Copy the web values from `frontend/.env.example` into `frontend/apps/web/.env`. Set `VITE_FUTURE_API_URL=http://127.0.0.1:8080` and the Firebase web public configuration values there. Open the Vite URL printed in the terminal.

## 4. Start the mobile client

```sh
cd frontend/apps/mobile
npm install
npx expo start --dev-client
```

Copy the mobile values from `frontend/.env.example` into `frontend/apps/mobile/.env`. Set `EXPO_PUBLIC_FUTURE_API_URL` to the API URL reachable from the device, then configure the Firebase public values and platform-specific Google OAuth client IDs. For an Android emulator, use `http://10.0.2.2:8080`; for a physical device, use the computer's LAN address or `adb reverse tcp:8080 tcp:8080`.

## 5. Sign in and use Future

Future uses Firebase Authentication with Google as the sign-in provider. The clients exchange the Google sign-in result with Firebase and send only a Firebase ID token to the API. The API validates its signature, issuer, audience, expiry and UID, then provisions the Future user and personal workspace in MongoDB on first authenticated use. See [Funspot Firebase reuse](FUNSPOT_FIREBASE_REUSE.md).

Enable Google in Firebase Authentication. Ensure the Android package and signing certificate fingerprints match the existing Firebase registration. Firebase project identity is configured through `FIREBASE_PROJECT_ID`; MongoDB remains Future's independent persistence backend.

## 6. Persistence and production

MongoDB is the only durable store for users, workspaces, memberships, agents, artifacts, tasks, audit events, credentials, projects, model usage, chat state, agent memory and immutable memory documents. The process-local maps are runtime caches only; MongoDB remains authoritative.

Use MongoDB Atlas or another replica-set/sharded deployment that supports transactions. Configure TLS, least-privilege database credentials, network allowlists, automated backups and a tested restore procedure. Set `AXON_MONGODB_URI` only in the hosting provider's secret manager.

See [MongoDB setup](MONGODB_SETUP.md), [MongoDB architecture](MONGODB_ARCHITECTURE.md), and [Render deployment](RENDER_DEPLOYMENT.md).

## Current limitations

- Provider labels and agent registration do not themselves connect to provider APIs; the user-mediated handoff remains the default.
- The current memory retrieval fallback is deterministic lexical QKV, not a neural embedding model.
- A successful API health check does not establish production readiness. Run builds, tests, real Google sign-in checks, MongoDB failure/restart tests, backup/restore drills, security review and load tests before onboarding users.

## 7. Validate the orchestration flow

The API must be running with MongoDB and Firebase Authentication configured. Sign in to a workspace, open or create a chat/session, and start a supervisor run from the session workflow. The run uses active model-registry assignments; register and approve eligible planner, specialist, arbiter and independent checker models before expecting automated execution. Provider credentials belong in the backend secret environment and must never be placed in frontend `.env` files.

Run the repository checks from the repository root:

```sh
cargo fmt --all
cargo build --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Run the client checks:

```sh
cd frontend/apps/web
npm install
npm run build

cd ../mobile
npm install
npm run typecheck
```

The deterministic end-to-end orchestration test uses mock providers and can run without external model credentials. The MongoDB chat-link integration test additionally requires `FUTURE_TEST_MONGODB_URI`; CI supplies a disposable MongoDB service. Production provider execution requires registry entries and backend-only provider credentials.
