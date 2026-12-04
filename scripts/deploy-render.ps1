[CmdletBinding()]
param(
    [switch]$SkipRenderTrigger
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ImageName = "ghcr.io/capiyo/future-api"
$GhcrUsername = if ([string]::IsNullOrWhiteSpace($env:GHCR_USERNAME)) { "capiyo" } else { $env:GHCR_USERNAME.Trim() }
$GhcrToken = $env:GHCR_TOKEN
$RenderDeployHookUrl = $env:RENDER_DEPLOY_HOOK_URL
$BuildRoot = $null
$WorktreeAdded = $false
$DockerLoggedIn = $false

function Write-Step([string]$Message) {
    Write-Host ("[{0}] {1}" -f (Get-Date -Format "HH:mm:ss"), $Message) -ForegroundColor Cyan
}

function Assert-NativeSuccess([string]$Operation) {
    if ($LASTEXITCODE -ne 0) {
        throw "$Operation failed with exit code $LASTEXITCODE."
    }
}

Push-Location $RepoRoot
try {
    # Fetch the integration branch without touching the user's working tree.
    Write-Step "Fetching origin/master. Existing local edits will be left untouched."
    & git fetch origin master
    Assert-NativeSuccess "git fetch origin master"

    $commitSha = (& git rev-parse origin/master).Trim()
    Assert-NativeSuccess "Resolving origin/master"
    if ([string]::IsNullOrWhiteSpace($commitSha)) {
        throw "Could not resolve origin/master."
    }

    # Build from an isolated, clean worktree so modified/untracked local files
    # cannot accidentally enter the production image.
    $BuildRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("future-render-build-" + [guid]::NewGuid().ToString("N"))
    Write-Step "Preparing clean build worktree at $commitSha."
    & git worktree add --detach $BuildRoot $commitSha
    Assert-NativeSuccess "Creating isolated build worktree"
    $WorktreeAdded = $true

    if ([string]::IsNullOrWhiteSpace($GhcrToken)) {
        $secureToken = Read-Host "GitHub token (requires write:packages)" -AsSecureString
        $GhcrToken = [System.Net.NetworkCredential]::new("", $secureToken).Password
    }
    if ([string]::IsNullOrWhiteSpace($GhcrToken)) {
        throw "A GitHub token with write:packages permission is required."
    }

    if (-not $SkipRenderTrigger -and [string]::IsNullOrWhiteSpace($RenderDeployHookUrl)) {
        $RenderDeployHookUrl = Read-Host "Render future-api deploy hook URL (press Enter to deploy manually)"
    }

    Write-Step "Checking Docker Engine and Buildx."
    & docker version --format "{{.Server.Version}}" | Out-Host
    Assert-NativeSuccess "Checking Docker Engine"
    & docker buildx inspect --bootstrap | Out-Host
    Assert-NativeSuccess "Initializing Docker Buildx"

    Write-Step "Authenticating to GitHub Container Registry."
    $GhcrToken | & docker login ghcr.io --username $GhcrUsername --password-stdin | Out-Host
    Assert-NativeSuccess "Logging in to GHCR"
    $DockerLoggedIn = $true

    $imageRef = "$($ImageName):$commitSha"
    Write-Step "Building and pushing linux/amd64 image from clean master source."
    $buildArgs = @(
        "buildx", "build",
        "--platform", "linux/amd64",
        "--file", (Join-Path $BuildRoot "Dockerfile"),
        "--tag", $imageRef,
        "--tag", "$($ImageName):latest",
        "--push",
        $BuildRoot
    )
    & docker @buildArgs
    Assert-NativeSuccess "Building and pushing the Future API image"

    Write-Host ""
    Write-Host "Published image: $imageRef" -ForegroundColor Green
    Write-Host "Source commit:   $commitSha" -ForegroundColor Green

    if (-not [string]::IsNullOrWhiteSpace($RenderDeployHookUrl)) {
        Write-Step "Calling the Render deploy hook."
        $response = Invoke-WebRequest -Uri $RenderDeployHookUrl -Method Post -TimeoutSec 60 -UseBasicParsing
        $statusCode = [int]$response.StatusCode
        if ($statusCode -notin @(200, 201, 202)) {
            throw "Render deploy hook returned HTTP $statusCode."
        }
        Write-Host "Render accepted the deploy trigger (HTTP $statusCode)." -ForegroundColor Green
    }
    else {
        Write-Host "Image push complete. In Render, deploy the latest image for future-api." -ForegroundColor Yellow
    }
}
finally {
    if ($DockerLoggedIn) {
        & docker logout ghcr.io 2>$null | Out-Null
    }
    $GhcrToken = $null
    Remove-Item Env:GHCR_TOKEN -ErrorAction SilentlyContinue

    if ($WorktreeAdded -and $null -ne $BuildRoot) {
        & git worktree remove --force $BuildRoot 2>$null | Out-Null
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "Could not remove temporary worktree automatically: $BuildRoot"
        }
    }

    Pop-Location
}
