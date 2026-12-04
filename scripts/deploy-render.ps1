[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$RenderDeployHookUrl = $env:RENDER_DEPLOY_HOOK_URL
$BuildRoot = $null
$WorktreeAdded = $false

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
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
        throw "Git is required but was not found on PATH."
    }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "Rust/Cargo is required but was not found on PATH."
    }

    Write-Step "Fetching the latest master source. Local edits will remain untouched."
    & git fetch origin master
    Assert-NativeSuccess "git fetch origin master"

    $commitSha = (& git rev-parse origin/master).Trim()
    Assert-NativeSuccess "Resolving origin/master"
    if ([string]::IsNullOrWhiteSpace($commitSha)) {
        throw "Could not resolve origin/master."
    }

    $BuildRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("future-render-build-" + [guid]::NewGuid().ToString("N"))
    Write-Step "Creating isolated build worktree for $commitSha."
    & git worktree add --detach $BuildRoot $commitSha
    Assert-NativeSuccess "Creating isolated build worktree"
    $WorktreeAdded = $true

    $TargetDir = Join-Path $BuildRoot "target"
    Write-Step "Building the Future API release target for the local Windows host."
    & cargo build --release --manifest-path (Join-Path $BuildRoot "backend/axum/Cargo.toml") --bin future-api --target-dir $TargetDir
    Assert-NativeSuccess "Local Future API release build"

    # Windows appends .exe to executable targets; Linux (Render's Docker builder) does not.
    $binaryCandidates = @(
        (Join-Path $TargetDir "release/future-api.exe"),
        (Join-Path $TargetDir "release/future-api")
    )
    $binaryPath = $binaryCandidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1

    if ([string]::IsNullOrWhiteSpace($binaryPath)) {
        $releaseDir = Join-Path $TargetDir "release"
        $artifacts = if (Test-Path $releaseDir) {
            (Get-ChildItem -LiteralPath $releaseDir -File | Select-Object -ExpandProperty Name) -join ", "
        } else {
            "<release directory missing>"
        }
        throw "Cargo succeeded but neither future-api.exe nor future-api exists in '$releaseDir'. Files found: $artifacts"
    }

    Write-Host ""
    Write-Host "Local release build verified: $binaryPath" -ForegroundColor Green
    Write-Host "Source commit: $commitSha" -ForegroundColor Green
    Write-Host "Render will independently build the Linux Docker image from this same master commit." -ForegroundColor Green

    if ([string]::IsNullOrWhiteSpace($RenderDeployHookUrl)) {
        $RenderDeployHookUrl = Read-Host "Render future-api deploy hook URL (press Enter to rely on Render auto-deploy)"
    }

    if (-not [string]::IsNullOrWhiteSpace($RenderDeployHookUrl)) {
        if ($RenderDeployHookUrl -notmatch '^https://') {
            throw "The Render deploy hook must be an HTTPS URL."
        }
        Write-Step "Triggering Render to build and deploy the latest master commit."
        $response = Invoke-WebRequest -Uri $RenderDeployHookUrl -Method Post -TimeoutSec 60 -UseBasicParsing
        $statusCode = [int]$response.StatusCode
        if ($statusCode -notin @(200, 201, 202)) {
            throw "Render deploy hook returned HTTP $statusCode."
        }
        Write-Host "Render accepted the deploy trigger (HTTP $statusCode)." -ForegroundColor Green
    }
    else {
        Write-Host "No deploy hook supplied. Render's master-branch auto-deploy will handle commits automatically." -ForegroundColor Yellow
    }
}
finally {
    if ($WorktreeAdded -and $null -ne $BuildRoot) {
        & git worktree remove --force $BuildRoot 2>$null | Out-Null
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "Temporary worktree cleanup failed: $BuildRoot"
        }
    }
    Pop-Location
}
