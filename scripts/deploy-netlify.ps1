[CmdletBinding()]
param(
    [string]$SiteId = "ff381d23-1b83-41da-adb2-2adf13c41c67",
    [switch]$SkipGitSync
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$WebDir = Join-Path $RepoRoot "frontend/apps/web"
$DistDir = Join-Path $WebDir "dist"

function Invoke-Native {
    param([string]$File, [string[]]$Arguments, [string]$Label)
    Write-Host "`n==> $Label" -ForegroundColor Cyan
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Label failed with exit code $LASTEXITCODE."
    }
}

foreach ($tool in @("git", "node", "npm.cmd")) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "Required command '$tool' was not found in PATH."
    }
}
$nodeMajor = [int]((& node -p "process.versions.node.split('.')[0]") -join "")
if ($nodeMajor -lt 20) { throw "Node.js 20 or newer is required. Found $nodeMajor." }

Push-Location $RepoRoot
try {
    $branch = (& git branch --show-current).Trim()
    if ($LASTEXITCODE -ne 0) { throw "Could not determine the current Git branch." }
    if ($branch -ne "master") {
        throw "Deployments are restricted to master. Current branch: '$branch'. Switch to master and rerun."
    }

    # Only the web application is deployed. Unrelated local backend, mobile,
    # Android, and root files are preserved and do not block this deployment.
    $webDirty = @(
        & git status --porcelain --untracked-files=all -- "frontend/apps/web"
    )
    if ($LASTEXITCODE -ne 0) {
        throw "Could not inspect the Future web working tree."
    }

    # Ignore generated TypeScript incremental metadata, not application source.
    $webDirty = @($webDirty | Where-Object { -not $_.TrimEnd().EndsWith(".tsbuildinfo") })

    if ($webDirty.Count -gt 0) {
        Write-Host "Uncommitted Future web files found:" -ForegroundColor Yellow
        $webDirty | ForEach-Object { Write-Host "  $_" }
        throw "Commit or preserve web source changes before production deployment. No files were overwritten."
    }
    Write-Host "Future web source is clean. Unrelated local files will be preserved." -ForegroundColor Green

    if (-not $SkipGitSync) {
        Invoke-Native "git" @("fetch", "origin", "master") "Fetch latest origin/master"
        Invoke-Native "git" @("pull", "--ff-only", "origin", "master") "Fast-forward local master"
    }

    $localSha = (& git rev-parse HEAD).Trim()
    $remoteSha = (& git rev-parse origin/master).Trim()
    if ($LASTEXITCODE -ne 0 -or $localSha -ne $remoteSha) {
        throw "Local master is not exactly at origin/master. Local=$localSha Remote=$remoteSha"
    }
    Write-Host "Verified source commit: $localSha" -ForegroundColor Green

    Push-Location $WebDir
    try {
        Invoke-Native "npm.cmd" @("install", "--no-package-lock", "--no-audit", "--no-fund") "Install Future web dependencies"
        Invoke-Native "npm.cmd" @("run", "build") "Build production React web application"
    } finally {
        Pop-Location
    }

    $index = Join-Path $DistDir "index.html"
    if (-not (Test-Path $index -PathType Leaf) -or (Get-Item $index).Length -eq 0) {
        throw "Production build is missing or empty: $index"
    }
    $redirects = Join-Path $DistDir "_redirects"
    [System.IO.File]::WriteAllText($redirects, "/*    /index.html   200" + [Environment]::NewLine, [System.Text.UTF8Encoding]::new($false))
    Write-Host "Production build verified: $DistDir" -ForegroundColor Green

    if ([string]::IsNullOrWhiteSpace($SiteId)) {
        throw "A Netlify Site ID is required. Pass -SiteId with the site's UUID."
    }

    # Match Qoin's deployment flow: use the installed Netlify CLI when present;
    # otherwise run it through npx. Deploy from the repository context without
    # a temporary directory or a separate netlify link operation.
    $env:NETLIFY_SITE_ID = $SiteId
    if (Get-Command netlify -ErrorAction SilentlyContinue) {
        $NetlifyCommand = "netlify"
        $NetlifyPrefix = @()
    } else {
        $NetlifyCommand = "npx.cmd"
        $NetlifyPrefix = @("--yes", "netlify-cli@latest")
    }

    $SiteArgs = @()
    if (-not [string]::IsNullOrWhiteSpace($env:NETLIFY_SITE_ID)) {
        $SiteArgs = @("--site", $env:NETLIFY_SITE_ID)
    }

    $deployArgs = @()
    $deployArgs += $NetlifyPrefix
    $deployArgs += @("deploy", "--prod", "--dir", $DistDir)
    $deployArgs += $SiteArgs
    Invoke-Native $NetlifyCommand $deployArgs "Deploy Future master web build to Netlify production"

    Write-Host "`nFuture web production deployment command completed." -ForegroundColor Green
    Write-Host "Source: master @ $localSha"
    Write-Host "Site ID: $SiteId"
    Write-Host "Published directory: $DistDir"
    Write-Host "Netlify authentication must be available through netlify login or NETLIFY_AUTH_TOKEN."
} finally {
    Pop-Location
}
