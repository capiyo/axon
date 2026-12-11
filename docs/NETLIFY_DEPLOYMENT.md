# Future web deployment

Future's browser application is the existing React + TypeScript + Vite app at
`frontend/apps/web`. The API remains hosted by Render. The production web
build is generated locally on Windows and uploaded to Netlify as a prebuilt
static site.

## Requirements

- Windows PowerShell
- Git
- Node.js 20 or newer (npm and npx included)
- A Netlify site connected to the `capiyo/axon` repository, or its Site ID
- Netlify CLI authentication (the production script checks and can start login)

## Local production preview

From the repository root:

```powershell
Set-ExecutionPolicy -Scope Process Bypass
.\scripts\deploy-local.ps1 -Mode Preview
```

This installs the web dependencies, runs the TypeScript/Vite production build,
checks `dist/index.html`, writes the SPA fallback file, and serves the built
site at `http://127.0.0.1:4173`.

Other local modes:

```powershell
.\scripts\deploy-local.ps1 -Mode BuildOnly
.\scripts\deploy-local.ps1 -Mode Dev
```

- `BuildOnly`: build and verify without starting a server.
- `Dev`: start Vite at `http://127.0.0.1:5173`; its `/api` and `/health`
  proxy targets the local Rust API at `127.0.0.1:8080`.

## Production Netlify deployment

The production script is intentionally restricted to `master`. It refuses
uncommitted changes, fetches and fast-forwards `origin/master`, verifies the
local commit matches the remote, installs dependencies, runs the TypeScript
and Vite production build, verifies the output, and uploads that exact local
build to the selected Netlify site with `--prod --no-build`.

Run:

```powershell
.\scripts\deploy-netlify.ps1 -SiteId "YOUR_NETLIFY_SITE_ID"
```

Alternatively, set `NETLIFY_SITE_ID` in the environment and run:

```powershell
$env:NETLIFY_SITE_ID = "YOUR_NETLIFY_SITE_ID"
.\scripts\deploy-netlify.ps1
```

The script checks the Netlify CLI login and starts the browser login flow if
needed. For non-interactive use, provide `NETLIFY_AUTH_TOKEN` securely through
the environment; never commit it.

## Production connections

- Canonical Render API base: `https://future-api.onrender.com`
- Browser health endpoint: `https://future-api.onrender.com/health`
- Render readiness endpoint: `https://future-api.onrender.com/ready`
- Netlify build configuration: root `netlify.toml`
- Vite production environment: `frontend/apps/web/.env.production`
- Netlify publishes: `frontend/apps/web/dist`

Keep the API hostname in `netlify.toml` and `frontend/apps/web/.env.production`
identical. The Vite value is embedded into the static build, so changing it
requires a new frontend build and deployment.

After the first Netlify deployment, add the exact Netlify site hostname to
Render's `FUTURE_ALLOWED_ORIGINS` value (comma-separated with any existing
origins preserved). Add the same hostname to Firebase Authentication's
authorized domains. Do not put MongoDB URIs, provider API keys, Firebase
service-account credentials, or other server secrets in Vite `VITE_*`
variables.
