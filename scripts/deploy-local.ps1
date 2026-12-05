[CmdletBinding()]
param(
    [ValidateSet("Preview", "Dev", "BuildOnly")]
    [string]$Mode = "Preview"
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$WebDir = Join-Path $RepoRoot "frontend/apps/web"
$DistDir = Join-Path $WebDir "dist"
$OriginalApiUrl = $env:VITE_FUTURE_API_URL

function Invoke-Native {
    param([string]$File, [string[]]$Arguments, [string]$Label)
    Write-Host "`n==> $Label" -ForegroundColor Cyan
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Label failed with exit code $LASTEXITCODE."
    }
}

if (-not (Test-Path (Join-Path $WebDir "package.json"))) {
    throw "Future web package was not found at $WebDir"
}
$node = Get-Command node -ErrorAction SilentlyContinue
$npm = Get-Command npm.cmd -ErrorAction SilentlyContinue
if (-not $node -or -not $npm) {
    throw "Node.js 20+ and npm.cmd are required. Install Node.js, reopen PowerShell, and retry."
}
$nodeMajor = [int]((& node -p "process.versions.node.split('.')[0]") -join "")
if ($nodeMajor -lt 20) { throw "Node.js 20 or newer is required. Found $nodeMajor." }

Push-Location $WebDir
try {
    Invoke-Native "npm.cmd" @("install", "--no-package-lock", "--no-audit", "--no-fund") "Install Future web dependencies"
    if ($Mode -eq "Dev") {
        # Empty API base lets Vite proxy /api and /health to the local Rust API.
        $env:VITE_FUTURE_API_URL = ""
        Write-Host "`nStarting Future web development server at http://127.0.0.1:5173" -ForegroundColor Green
        Invoke-Native "npm.cmd" @("run", "dev", "--", "--host", "127.0.0.1") "Start Vite development server"
    } else {
        Remove-Item Env:VITE_FUTURE_API_URL -ErrorAction SilentlyContinue
        Invoke-Native "npm.cmd" @("run", "build") "Type-check and build Future web"
        $index = Join-Path $DistDir "index.html"
        if (-not (Test-Path $index -PathType Leaf)) {
            throw "Build did not produce $index"
        }
        $redirects = Join-Path $DistDir "_redirects"
        [System.IO.File]::WriteAllText($redirects, "/* /index.html 200" + [Environment]::NewLine, [System.Text.UTF8Encoding]::new($false))
        Write-Host "`nProduction build verified: $DistDir" -ForegroundColor Green
        if ($Mode -eq "Preview") {
            Write-Host "Preview URL: http://127.0.0.1:4173" -ForegroundColor Green
            Invoke-Native "npm.cmd" @("run", "preview", "--", "--host", "127.0.0.1") "Serve production build locally"
        }
    }
} finally {
    if ($null -eq $OriginalApiUrl) {
        Remove-Item Env:VITE_FUTURE_API_URL -ErrorAction SilentlyContinue
    } else {
        $env:VITE_FUTURE_API_URL = $OriginalApiUrl
    }
    Pop-Location
}
