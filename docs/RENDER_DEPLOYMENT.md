# Future deployment on Render

Future's Rust/Axum API is built locally and deployed to Render as a prebuilt Linux AMD64 container image. This avoids consuming Render build-pipeline minutes for Rust compilation.

## Services

The root render.yaml provisions:

- future-api: image-backed Rust/Axum API pulled from ghcr.io/capiyo/future-api:latest.
- future: static React/Vite web application built by Render.

The existing root Dockerfile is a multi-stage build. Its runtime image contains the compiled future-api binary and CA certificates only. Docker build context excludes Git history, environment files, frontend dependencies, and local build outputs.

The local deployment script builds only the Rust API image. The static React site remains a Render static-site build and can still consume Render build-pipeline minutes when its source changes. If the frontend is already deployed separately (for example, on Netlify), do not trigger unnecessary Render static-site builds.

## One-time Render migration

Render treats a service's runtime as immutable. An existing future-api created with runtime: docker cannot be changed in place to runtime: image.

Before migrating:

1. Open the existing future-api service in Render and copy its secret environment values somewhere secure. Do not put them in Git.
2. Create a GitHub Personal Access Token with write:packages permission and set GHCR_USERNAME and GHCR_TOKEN in PowerShell as shown below.
3. Run the script once with -SkipDeploy. This builds and pushes the first image without requiring a Render Deploy Hook.
4. In GitHub, open the new future-api package under the capiyo account and set its visibility to Public, so Render can pull it without a registry credential. Alternatively, configure a GHCR read credential in Render and reference it in the image service configuration.
5. Recreate the Render API service from this Blueprint as an image-backed service, retaining the service name future-api, region, plan, health check, and environment values. The old Docker-runtime service must be removed before the same service name can be reused. This one-time replacement can cause API downtime; do it deliberately.
6. Confirm the new service URL remains https://future-api.onrender.com, restore all secret environment values, and copy its Deploy Hook URL for the script.
7. Leave the future static site service in place.

Do not delete the existing service until its environment values have been safely copied and the first image is available in GHCR.

## Local build, push, and deploy (Windows PowerShell)

Prerequisites:

- Docker Desktop running with Buildx available.
- Git configured with access to capiyo/axon.
- A GitHub Personal Access Token with write:packages permission.
- The Render Deploy Hook URL for the image-backed future-api service (after the one-time migration).

Set these values in the current PowerShell session (do not commit them):

```powershell
$env:GHCR_USERNAME = "capiyo"
$env:GHCR_TOKEN = "<GitHub token with write:packages>"
```

Bootstrap the first image before the Render image-backed service exists:

```powershell
.\scripts\deploy-render.ps1 -SkipDeploy
```

After creating the image-backed Render service, set its Deploy Hook URL:

```powershell
$env:RENDER_DEPLOY_HOOK_URL = "<future-api Deploy Hook URL>"
```

From the repository root, run:

```powershell
.\scripts\deploy-render.ps1
```

The script:

1. Requires the current branch to be master and the working tree to be clean.
2. Runs git pull --ff-only origin master (unless -SkipPull is passed).
3. Builds the existing root Dockerfile for linux/amd64.
4. Pushes both an immutable commit-SHA tag and the latest tag to GHCR.
5. Calls the Render Deploy Hook with the immutable image tag, so Render deploys the exact image built from that commit.

To build the already-pulled clean master checkout without pulling again, add -SkipPull. To publish an image without triggering a deployment, add -SkipDeploy.

The GHCR package must be public unless a matching private-registry credential has been configured in Render. The script never reads or writes application provider, Firebase, or MongoDB secrets. Keep those in the Render service environment.

A successful script run means the image was pushed and Render accepted the deploy request; it does not prove the service became healthy. Check the Render deploy logs and verify https://future-api.onrender.com/ready after deployment.

## Persistence: MongoDB only

MongoDB is the sole persistence backend. There is no SQLite service, volume, local database file, SQL migration, fallback or secondary source of truth.

The API requires FUTURE_MONGODB_URI and initializes its MongoDB repositories before opening the listener. Entity/audit and identity/workspace operations use multi-document transactions, so use MongoDB Atlas or another replica-set/sharded deployment that supports transactions.

## Required environment

Set application secrets through Render's environment configuration; never commit credentials:

| Variable | Value |
|---|---|
| FUTURE_MONGODB_URI | Atlas SRV connection URI (secret) |
| FUTURE_MONGODB_DATABASE | future |
| FUTURE_MONGODB_COLLECTION | memory_documents |
| FIREBASE_PROJECT_ID | funzy-d56d7 temporarily |
| FUTURE_ALLOWED_ORIGINS | https://future.onrender.com |

The Blueprint declares the MongoDB URI as an unsupplied secret. Keep Firebase service-account material and provider credentials server-side; never put them in VITE_* or EXPO_PUBLIC_* variables.

## Verification boundary

A successful image push or accepted deploy hook is not proof of production readiness. Verify Render startup logs, /ready, MongoDB connectivity, Firebase token verification, provider calls, and end-to-end workflows after each deployment.
