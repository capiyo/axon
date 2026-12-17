[CmdletBinding()]
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

function Stop-Build([string]$Message) {
    Write-Host "`nERROR: $Message" -ForegroundColor Red
    exit 1
}

$RepoRoot = $PSScriptRoot
$FrontendRoot = Join-Path $RepoRoot "frontend"
$DesktopDir = Join-Path $FrontendRoot "apps\desktop"
$InstallerDir = Join-Path $DesktopDir "src-tauri\target\release\bundle\nsis"
$LockFile = Join-Path $FrontendRoot "package-lock.json"
$BuildStorageRoot = "D:\Future-build-cache"
$NpmCacheDir = Join-Path $BuildStorageRoot "npm"
$NpmTempDir = Join-Path $BuildStorageRoot "npm-temp"
$CargoHomeDir = Join-Path $BuildStorageRoot "cargo"
$BuildTempDir = Join-Path $BuildStorageRoot "temp"

Write-Host "========================================" -ForegroundColor Cyan
Write-Host "          FUTURE WINDOWS INSTALLER" -ForegroundColor Cyan
Write-Host "========================================" -ForegroundColor Cyan
Write-Host "Repository: $RepoRoot"
Write-Host "Downloads/cache: $BuildStorageRoot"

if (-not (Test-Path "D:\\")) {
    Stop-Build "Drive D: is required. No build downloads will be redirected to C:."
}
foreach ($Directory in @($BuildStorageRoot, $NpmCacheDir, $NpmTempDir, $CargoHomeDir, $BuildTempDir)) {
    New-Item -ItemType Directory -Force -Path $Directory | Out-Null
}

# Keep package downloads, Cargo registry/git downloads, and temporary build files on D:.
$env:npm_config_cache = $NpmCacheDir
$env:npm_config_tmp = $NpmTempDir
$env:CARGO_HOME = $CargoHomeDir
$env:TEMP = $BuildTempDir
$env:TMP = $BuildTempDir

if (-not (Test-Path (Join-Path $FrontendRoot "package.json"))) {
    Stop-Build "Future frontend workspace was not found at $FrontendRoot"
}
if (-not (Test-Path $LockFile)) {
    Stop-Build "The committed frontend/package-lock.json was not found."
}
if (-not (Test-Path $DesktopDir)) {
    Stop-Build "Tauri desktop project was not found at $DesktopDir"
}
if (-not (Test-Path (Join-Path $DesktopDir "assets\future-mark.svg"))) {
    Stop-Build "The Future desktop source icon was not found."
}

$Branch = (& git -C $RepoRoot branch --show-current 2>$null)
if ($LASTEXITCODE -ne 0) {
    Stop-Build "Git is required, and this folder must be a Git checkout."
}
if ($Branch.Trim() -ne "master") {
    Stop-Build "This build script only builds master. Current branch: $Branch"
}

$GitChanges = (& git -C $RepoRoot status --porcelain)
if ($LASTEXITCODE -ne 0) {
    Stop-Build "Could not inspect the Git working tree."
}
if ($GitChanges) {
    Stop-Build "Your working tree has local changes. Commit or stash them first; this script will not overwrite local work."
}

Write-Host "`nPulling the latest master with fast-forward only..." -ForegroundColor Yellow
& git -C $RepoRoot pull --ff-only origin master
if ($LASTEXITCODE -ne 0) {
    Stop-Build "Could not fast-forward master. Check your network and Git state, then rerun this script."
}

foreach ($Command in @("node", "npm.cmd", "cargo", "rustc")) {
    if (-not (Get-Command $Command -ErrorAction SilentlyContinue)) {
        Stop-Build "$Command is not installed or is not available on PATH."
    }
}

Write-Host "`nChecking toolchain..." -ForegroundColor Yellow
node --version
& npm.cmd --version
rustc --version
cargo --version

# Keep Rust compilation memory predictable on Windows build machines.
$env:CARGO_BUILD_JOBS = "1"
$env:CARGO_INCREMENTAL = "0"

Write-Host "`nInstalling exact locked frontend dependencies (npm cache on D:)..." -ForegroundColor Yellow
Push-Location $FrontendRoot
try {
    & npm.cmd ci
    if ($LASTEXITCODE -ne 0) {
        Stop-Build "npm ci failed. The committed package-lock.json was not changed."
    }

    Write-Host "`nGenerating Future desktop installer icons..." -ForegroundColor Yellow
    & npm.cmd --prefix $DesktopDir run icons
    if ($LASTEXITCODE -ne 0) {
        Stop-Build "Tauri icon generation failed."
    }

    Write-Host "`nBuilding the Windows NSIS installer (Cargo downloads/cache on D:)..." -ForegroundColor Yellow
    & npm.cmd --prefix $DesktopDir exec -- tauri build --bundles nsis
    if ($LASTEXITCODE -ne 0) {
        Stop-Build "Tauri build failed. Review the build output above."
    }
}
finally {
    Pop-Location
}

$Installer = Get-ChildItem -Path $InstallerDir -Filter "*.exe" -File -ErrorAction SilentlyContinue |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1

if (-not $Installer) {
    Stop-Build "Build command completed, but no installer .exe was found in $InstallerDir"
}

Write-Host "`nSUCCESS: Future installer created." -ForegroundColor Green
Write-Host $Installer.FullName -ForegroundColor Green
Write-Host ("Size: {0:N1} MB" -f ($Installer.Length / 1MB))
Write-Host "`nAll npm/Cargo dependency caches and temporary build files were directed to D:."
Write-Host "Opening the installer folder..."
Start-Process explorer.exe -ArgumentList "`"$InstallerDir`""
