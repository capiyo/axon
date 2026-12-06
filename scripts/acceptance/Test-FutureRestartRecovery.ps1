[CmdletBinding()]
param(
    [int]$TimeoutMinutes = 25,
    [int]$PollSeconds = 5,
    [int]$RestartGraceSeconds = 75,
    [string]$Title = "Future restart-recovery acceptance"
)

$ErrorActionPreference = "Stop"

$required = @(
    "FUTURE_API_BASE_URL",
    "FUTURE_API_TOKEN",
    "FUTURE_WORKSPACE_ID",
    "RENDER_API_KEY",
    "RENDER_SERVICE_ID"
)
foreach ($name in $required) {
    if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($name))) {
        throw "Required environment variable is missing: $name"
    }
}

$baseUrl = $env:FUTURE_API_BASE_URL.TrimEnd("/")
$workspaceId = $env:FUTURE_WORKSPACE_ID
$serviceId = $env:RENDER_SERVICE_ID
$apiHeaders = @{
    Authorization = "Bearer $($env:FUTURE_API_TOKEN)"
    Accept = "application/json"
}
$renderHeaders = @{
    Authorization = "Bearer $($env:RENDER_API_KEY)"
    Accept = "application/json"
}

$prompt = @"
Research the current official documentation for MongoDB replica-set transactions and durable worker recovery. Produce a concise engineering report with source URLs, then design a concrete restart-safe acceptance checklist for an autonomous agent service. Include failure cases, recovery evidence and measurable acceptance criteria. Do not claim a source was searched unless you actually used the web-search tool.
"@

$chatUri = "$baseUrl/api/v1/workspaces/$workspaceId/chats"
$chat = Invoke-RestMethod -Method Post -Uri $chatUri -Headers $apiHeaders -ContentType "application/json" -Body (@{ title = $Title } | ConvertTo-Json -Compress)
$chatId = [string]$chat.id
if ([string]::IsNullOrWhiteSpace($chatId)) { throw "Future did not return a chat ID." }

$messageUri = "$chatUri/$chatId/messages"
$message = Invoke-RestMethod -Method Post -Uri $messageUri -Headers $apiHeaders -ContentType "application/json" -Body (@{
    role = "user"
    content = $prompt
    answered_by = $null
} | ConvertTo-Json -Compress)
$messageId = [string]$message.id
if ([string]::IsNullOrWhiteSpace($messageId)) { throw "Future did not return a persisted user message ID." }

Write-Host "Submitted real prompt. Chat: $chatId  Message: $messageId"
Write-Host "Waiting for the real supervisor run to enter worker execution before restarting Render."

$deadline = [DateTimeOffset]::UtcNow.AddMinutes([Math]::Max(5, $TimeoutMinutes))
$restartRequestedAt = $null
$restartEventObserved = $false
$restartGracePassed = $false
$acceptedRun = $null
$finalMessage = @()

while ([DateTimeOffset]::UtcNow -lt $deadline) {
    $detail = Invoke-RestMethod -Method Get -Uri "$chatUri/$chatId" -Headers $apiHeaders
    $run = @($detail.supervisor_runs | Where-Object {
        [string]$_.source_message_id -eq $messageId
    } | Select-Object -First 1)

    if ($run.Count -gt 0) {
        $current = $run[0]
        $status = [string]$current.status
        Write-Host "Run $($current.id): $status"

        if ($status -in @("failed", "needs_human")) {
            throw "The real run stopped without acceptance (status: $status). Inspect Render logs and the Session."
        }

        if ($null -eq $restartRequestedAt -and $status -eq "workers_running") {
            $restartRequestedAt = [DateTimeOffset]::UtcNow
            Write-Host "Restarting Render service while the run is executing..."
            Invoke-RestMethod -Method Post -Uri "https://api.render.com/v1/services/$serviceId/restart" -Headers $renderHeaders | Out-Null
            Write-Host "Render accepted the restart request at $($restartRequestedAt.ToString('o'))."
        }

        if ($null -ne $restartRequestedAt) {
            try {
                $events = Invoke-RestMethod -Method Get -Uri "https://api.render.com/v1/services/$serviceId/events?limit=50" -Headers $renderHeaders
                $restartEventObserved = @($events | Where-Object {
                    $_.type -eq "server_restarted" -and
                    [DateTimeOffset]::Parse($_.timestamp) -ge $restartRequestedAt.AddSeconds(-10)
                }).Count -gt 0
            } catch {
                Write-Warning "Could not yet read Render service events: $($_.Exception.Message)"
            }

            $detail = Invoke-RestMethod -Method Get -Uri "$chatUri/$chatId" -Headers $apiHeaders
            $run = @($detail.supervisor_runs | Where-Object {
                [string]$_.source_message_id -eq $messageId
            } | Select-Object -First 1)
            if ($run.Count -gt 0) {
                $postRestartStatus = [string]$run[0].status
                if ($restartEventObserved -and
                    [DateTimeOffset]::UtcNow -ge $restartRequestedAt.AddSeconds([Math]::Max(60, $RestartGraceSeconds)) -and
                    $postRestartStatus -notin @("accepted", "failed", "needs_human")) {
                    $restartGracePassed = $true
                    Write-Host "The run remained nonterminal beyond the configured Render restart grace period."
                }
                if ($postRestartStatus -eq "accepted") {
                    if (-not $restartGracePassed) {
                        throw "The run finished before the post-restart grace period proved that the old worker had exited. Repeat with a longer-running acceptance prompt or longer grace period."
                    }
                    $acceptedRun = $run[0]
                    $finalMessage = @($detail.messages | Where-Object {
                        [string]$_.source_run_id -eq [string]$acceptedRun.id -and
                        $_.role -eq "assistant" -and
                        $_.content -match "Full accepted deliverables"
                    } | Select-Object -Last 1)
                    if ($restartEventObserved -and $finalMessage.Count -gt 0) {
                        break
                    }
                }
            }
        }
    }

    Start-Sleep -Seconds ([Math]::Max(2, $PollSeconds))
}

if ($null -eq $restartRequestedAt) {
    throw "The run did not reach workers_running before timeout; no restart was attempted."
}
if (-not $restartEventObserved) {
    throw "The run did not produce a matching Render server_restarted event."
}
if (-not $restartGracePassed) {
    throw "The run did not remain active beyond the Render restart grace period; recovery was not proven."
}
if ($null -eq $acceptedRun) {
    throw "The run did not reach accepted after the service restart."
}
if ($finalMessage.Count -eq 0) {
    throw "The accepted run did not deliver its full accepted deliverables into the originating Session."
}

Write-Host ""
Write-Host "PASS: real prompt persisted, Render restart observed, run recovered to accepted, and full deliverable returned to the same Session."
Write-Host "Chat: $chatId"
Write-Host "Message: $messageId"
Write-Host "Run: $($acceptedRun.id)"
Write-Host "Restart requested: $($restartRequestedAt.ToString('o'))"
