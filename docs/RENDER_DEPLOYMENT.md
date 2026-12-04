# Future deployment on Render

This guide deploys the current `master` runtime.

## Services

The root `render.yaml` provisions:

- `future-api`: Docker-based Rust/Axum API, built from the repository root.
- `future`: static React/Vite web application, built from `frontend/apps/web`.

The API binds to `0.0.0.0`, listens on Render's injected `PORT`, and exposes `/health` and `/ready`. Render uses `/ready` as the health check. The web application calls `https://future-api.onrender.com`.

## Persistence: MongoDB only

MongoDB is the sole persistence backend. There is no SQLite service, volume, local database file, SQL migration, fallback or secondary source of truth.

The API requires `FUTURE_MONGODB_URI` and initializes its MongoDB repositories before opening the listener. Entity/audit and identity/workspace operations use multi-document transactions, so use MongoDB Atlas or another replica-set/sharded deployment that supports transactions. A standalone MongoDB server is not sufficient.

Create a dedicated Atlas database user with least-privilege permissions, enable TLS, configure the Render service's outbound network access, enable automated backups and test a restore before onboarding users.

## Required environment

Set these values through Render's environment configuration; never commit credentials:

| Variable | Value |
|---|---|
| `FUTURE_MONGODB_URI` | Atlas SRV connection URI (secret) |
| `FUTURE_MONGODB_DATABASE` | `future` |
| `FUTURE_MONGODB_COLLECTION` | `memory_documents` |
| `FIREBASE_PROJECT_ID` | Firebase project ID used to verify Firebase ID tokens (`funzy-d56d7` temporarily) |
| `FUTURE_ALLOWED_ORIGINS` | `https://future.onrender.com` |
| `VITE_FIREBASE_*` | Public Firebase web app configuration from the Funspot registration |
| `VITE_FIREBASE_VAPID_KEY` | Public Web Push certificate key from Firebase Console (optional until web push is enabled) |
| `VITE_FUTURE_API_URL` | `https://future-api.onrender.com` |

The blueprint declares MongoDB and the Web Push VAPID key as unsupplied values. Enable Google as a sign-in provider in Firebase Authentication and add the deployed Future domain to Firebase Authentication's authorized domains. Firebase client keys/app IDs are public configuration; never add service-account JSON or signing keys to client environment variables.

## Deployment sequence

1. Connect `capiyo/axon` to Render.
2. Select the authoritative `master` branch. Do not deploy the stale repository default branch `main`.
3. Apply the root Render blueprint and provide the required MongoDB URI and Web Push VAPID key if browser notifications are enabled.
4. Confirm the API deploy becomes healthy at `/ready`.
5. Confirm the static site is published and the browser can reach the API.
6. Test Firebase/Google sign-in, Firebase UID workspace provisioning, reload after API restart, chat create/read, memory operations and cross-workspace isolation.
7. Verify Atlas backups and restore procedure.

## Verification boundary

A blueprint and Dockerfile do not prove production readiness. Run Rust/web/mobile builds and tests, validate the live Render deploy, perform real Firebase/Google sign-in, MongoDB failure/restart and backup/restore drills, review security and tenant isolation, and measure performance before inviting real users.

Provider labels and manual agent registration do not imply live provider execution. Provider API credentials and execution require separate explicit configuration and authorization.


Firebase is currently shared from Funspot as a temporary application-services
dependency. Future's MongoDB URI, database, workspace data, and API remain
independent. See [Funspot Firebase reuse](FUNSPOT_FIREBASE_REUSE.md) for the
current Android/web app registrations, mobile environment values, push-token
registration, and remaining FCM/APNs delivery requirements.
