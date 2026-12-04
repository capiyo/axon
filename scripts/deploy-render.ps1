[CmdletBinding()]
param(
    [switch]$SkipPull,
    [switch]$SkipDeploy
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ImageName = "ghcr.io/capiyo/future-api"
$GhcrUsername = if ([string]::IsNullOrWhiteSpace($env:GHCR_USERNAME)) { "capiyo" } else { $env:GHCR_USERNAME.Trim() }
$GhcrToken = $env:GHCR_TOKEN
$RenderDeployHookUrl = $env:RENDER_DEPLOY_HOOK_URL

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
    $branch = (& git branch --show-current).Trim()
    Assert-NativeSuccess "Reading the current Git branch"
    if ($branch -ne "master") {
        throw "Deploys are restricted to master. Current branch: '$branch'. Switch to master first."
    }

    $workingTree = @(& git status --porcelain)
    Assert-NativeSuccess "Checking the Git working tree"
    if ($workingTree.Count -gt 0) {
        throw "The working tree is not clean. Commit or stash local changes before deploying."
    }

    if (-not $SkipPull) {
        Write-Step "Pulling the latest master commit."
        & git pull --ff-only origin master
        Assert-NativeSuccess "git pull --ff-only origin master"
    }

    $workingTree = @(& git status --porcelain)
    Assert-NativeSuccess "Verifying the pulled working tree"
    if ($workingTree.Count -gt 0) {
        throw "The working tree changed during pull. Review it before deploying."
    }

    $commitSha = (& git rev-parse HEAD).Trim()
    Assert-NativeSuccess "Reading the master commit SHA"
    if ([string]::IsNullOrWhiteSpace($commitSha)) {
        throw "Could not resolve the current master commit."
    }

    if ([string]::IsNullOrWhiteSpace($GhcrToken)) {
        $secureToken = Read-Host "GitHub token (requires write:packages)" -AsSecureString
        $GhcrToken = [System.Net.NetworkCredential]::new("", $secureToken).Password
    }
    if ([string]::IsNullOrWhiteSpace($GhcrToken)) {
        throw "A GitHub token with write:packages permission is required."
    }

    if (-not $SkipDeploy -and [string]::IsNullOrWhiteSpace($RenderDeployHookUrl)) {
        $RenderDeployHookUrl = Read-Host "Render future-api deploy hook URL"
    }
    if (-not $SkipDeploy -and [string]::IsNullOrWhiteSpace($RenderDeployHookUrl)) {
        throw "Render deploy hook URL is required. Create it in the future-api service settings."
    }

    Write-Step "Checking Docker Engine and Buildx."
    & docker version --format "{{.Server.Version}}" | Out-Host
    Assert-NativeSuccess "Checking Docker Engine"
    & docker buildx inspect --bootstrap | Out-Host
    Assert-NativeSuccess "Initializing Docker Buildx"

    Write-Step "Authenticating to GitHub Container Registry."
    $GhcrToken | & docker login ghcr.io --username $GhcrUsername --password-stdin | Out-Host
    Assert-NativeSuccess "Logging in to GHCR"

    $imageRef = "$($ImageName):$commitSha"
    Write-Step "Building Future API for linux/amd64 and pushing $imageRef."
    $buildArgs = @(
        "buildx", "build",
        "--platform", "linux/amd64",
        "--file", "Dockerfile",
        "--tag", $imageRef,
        "--tag", "$($ImageName):latest",
        "--push", "."
    )
    & docker @buildArgs
    Assert-NativeSuccess "Building and pushing the Future API image"

    Write-Host ""
    Write-Host "Future image published: $imageRef" -ForegroundColor Green

    if ($SkipDeploy) {
        Write-Host "Image push complete. Deploy it from the Render dashboard." -ForegroundColor Yellow
        return
    }

    Write-Step "Triggering Render deployment with the immutable commit image."
    $separator = if ($RenderDeployHookUrl.Contains("?")) { "&" } else { "?" }
    $encodedImage = [uri]::EscapeDataString($imageRef)
    $deployUri = "$RenderDeployHookUrl$separator" + "imgURL=$encodedImage"
    $response = Invoke-WebRequest -Uri $deployUri -Method Post -TimeoutSec 60 -UseBasicParsing
    $statusCode = [int]$response.StatusCode
    if ($statusCode -notin @(200, 202)) {
        throw "Render deploy hook returned HTTP $statusCode."
    }

    Write-Host "Render accepted the deployment request (HTTP $statusCode)." -ForegroundColor Green
    Write-Host "Track startup and /ready health in the Render dashboard." -ForegroundColor Yellow
}
finally {
    & docker logout ghcr.io 2>$null | Out-Null
    $GhcrToken = $null
    Remove-Item Env:GHCR_TOKEN -ErrorAction SilentlyContinue
    Pop-Location
}
