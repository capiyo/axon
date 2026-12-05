[CmdletBinding()]
param(
    [string]$SiteId = $env:NETLIFY_SITE_ID,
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

foreach ($tool in @("git", "node", "npm.cmd", "npx.cmd")) {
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

    $dirty = @(& git status --porcelain --untracked-files=all)
    if ($dirty.Count -gt 0) {
        Write-Host "Uncommitted files found:" -ForegroundColor Yellow
        $dirty | ForEach-Object { Write-Host "  $_" }
        throw "Commit or stash source changes before production deployment. Nothing was overwritten."
    }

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
        Invoke-Native "npm.cmd" @("run", "build") "Type-check and build production web application"
    } finally {
        Pop-Location
    }

    $index = Join-Path $DistDir "index.html"
    if (-not (Test-Path $index -PathType Leaf) -or (Get-Item $index).Length -eq 0) {
        throw "Production build is missing or empty: $index"
    }
    $redirects = Join-Path $DistDir "_redirects"
    [System.IO.File]::WriteAllText($redirects, "/* /index.html 200" + [Environment]::NewLine, [System.Text.UTF8Encoding]::new($false))
    Write-Host "Build verified: $DistDir" -ForegroundColor Green

    if ([string]::IsNullOrWhiteSpace($SiteId)) {
        $stateFile = Join-Path $RepoRoot ".netlify/state.json"
        if (Test-Path $stateFile) {
            try {
                $state = Get-Content $stateFile -Raw | ConvertFrom-Json
                $SiteId = [string]$state.siteId
            } catch {
                throw "Could not read Netlify site ID from $stateFile. Pass -SiteId or set NETLIFY_SITE_ID."
            }
        }
    }
    if ([string]::IsNullOrWhiteSpace($SiteId)) {
        $SiteId = Read-Host "Enter the Netlify Site ID (from Site configuration)"
    }
    if ([string]::IsNullOrWhiteSpace($SiteId)) {
        throw "A Netlify Site ID is required. Set NETLIFY_SITE_ID or pass -SiteId."
    }

    # Run the CLI outside the repository so Netlify does not reinterpret this
    # monorepo as a framework workspace during a prebuilt --no-build upload.
    $deployContext = Join-Path ([System.IO.Path]::GetTempPath()) ("future-netlify-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $deployContext | Out-Null
    try {
        Push-Location $deployContext
        try {
            if ([string]::IsNullOrWhiteSpace($env:NETLIFY_AUTH_TOKEN)) {
                Write-Host "`nChecking Netlify CLI authentication..." -ForegroundColor Cyan
                & npx.cmd --yes netlify-cli@latest status
                if ($LASTEXITCODE -ne 0) {
                    Invoke-Native "npx.cmd" @("--yes", "netlify-cli@latest", "login") "Sign in to Netlify"
                    Invoke-Native "npx.cmd" @("--yes", "netlify-cli@latest", "status") "Verify Netlify authentication"
                }
            }
            Invoke-Native "npx.cmd" @("--yes", "netlify-cli@latest", "deploy", "--site", $SiteId, "--dir", $DistDir, "--prod", "--no-build") "Upload verified production build to Netlify"
        } finally {
            Pop-Location
        }
    } finally {
        Remove-Item $deployContext -Recurse -Force -ErrorAction SilentlyContinue
    }

    Write-Host "`nFuture web production deployment command completed." -ForegroundColor Green
    Write-Host "Source: master @ $localSha"
    Write-Host "Site ID: $SiteId"
    Write-Host "Published directory: $DistDir"
    Write-Host "Netlify authentication must be available through 'netlify login' or NETLIFY_AUTH_TOKEN."
} finally {
    Pop-Location
}
