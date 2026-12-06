# Live restart-recovery acceptance

This is the production acceptance test for the requirement that a real Future prompt survives an API process replacement and returns its complete accepted deliverable to the originating Session.

The script is intentionally separate from fixture/unit tests. It sends a real authenticated user message to the configured Future API, waits until the actual run reaches `workers_running`, asks Render to restart the API service, observes the Render `server_restarted` event, verifies that the run remains nonterminal beyond the configured old-instance shutdown grace, and then requires the same run to reach `accepted` with a `Full accepted deliverables` assistant message in the same Session.

## Prerequisites

- The latest Future API commit is deployed on Render.
- The API is connected to a MongoDB replica set and all supervisor task-graph collections/indexes are available.
- At least two independently qualified supervisor models and the required specialist/verifier providers are configured and healthy.
- If the run is expected to perform web research, `FUTURE_TOOL_WEB_SEARCH_API_KEY` is configured in the Render API environment.
- A Firebase/Google bearer token for a user who belongs to the target workspace.
- A Render API key with permission to restart the API service and read its events.
- The correct Render service ID for the Future API.

## Run from PowerShell

Set these values in the current PowerShell session. Do not commit or paste the secrets into source control.

```powershell
$env:FUTURE_API_BASE_URL = "https://YOUR-FUTURE-API.onrender.com"
$env:FUTURE_API_TOKEN = "YOUR_USER_BEARER_TOKEN"
$env:FUTURE_WORKSPACE_ID = "YOUR_WORKSPACE_UUID"
$env:RENDER_API_KEY = "YOUR_RENDER_API_KEY"
$env:RENDER_SERVICE_ID = "srv-YOUR_FUTURE_API_SERVICE"

pwsh -NoProfile -File .\scripts\acceptance\Test-FutureRestartRecovery.ps1
```

The script creates a new conversation and submits one meaningful research prompt. It restarts the specified Render service only after the run is observed in `workers_running`. The default post-restart grace is 75 seconds; set `-RestartGraceSeconds` higher if the Render service has a longer `maxShutdownDelaySeconds`. A fast run that finishes before the grace has elapsed is not counted as proof of process-restart recovery.

## Pass criteria

All of these must be true:

1. Future accepted and persisted the user message and created a supervisor run tied to that message.
2. The run entered `workers_running` before the Render restart request.
3. Render recorded a `server_restarted` event for the selected API service.
4. The same run remained nonterminal beyond the configured restart grace, demonstrating that completion did not merely occur on the old process before it exited.
5. The same run eventually reached `accepted`.
6. The originating Session contains the assistant terminal message for that run, including the full accepted deliverables.

Any timeout, `failed` or `needs_human` state, missing restart event, missing post-restart execution window, or missing final Session deliverable is a failure. Preserve the chat ID, message ID, run ID and Render logs for diagnosis.

This test intentionally restarts the specified service. Confirm the service ID before running it against production. Render's restart endpoint is `POST /v1/services/{serviceId}/restart`; the script does not deploy a new commit or modify environment variables.
