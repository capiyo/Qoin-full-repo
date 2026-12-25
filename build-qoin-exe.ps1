[CmdletBinding()]
param(
    [switch]$SkipPullLatest
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

function Stop-Build([string]$Message) {
    Write-Host "`nERROR: $Message" -ForegroundColor Red
    exit 1
}

$RepoRoot = $PSScriptRoot
$DesktopDir = Join-Path $RepoRoot "frontend\apps\desktop"
$InstallerDir = Join-Path $DesktopDir "src-tauri\target\release\bundle\nsis"

Write-Host "========================================" -ForegroundColor Cyan
Write-Host "       QOIN WINDOWS INSTALLER" -ForegroundColor Cyan
Write-Host "========================================" -ForegroundColor Cyan
Write-Host "Repository: $RepoRoot"

if (-not (Test-Path (Join-Path $RepoRoot "package.json"))) {
    Stop-Build "Run this script from its saved location inside the Qoin repository."
}
if (-not (Test-Path $DesktopDir)) {
    Stop-Build "Tauri desktop project was not found at $DesktopDir"
}

$Branch = (& git -C $RepoRoot branch --show-current 2>$null)
if ($LASTEXITCODE -ne 0) {
    Stop-Build "Git is required, and this folder must be a Git checkout."
}
if ($Branch.Trim() -ne "master") {
    Stop-Build "This build script only builds master. Current branch: $Branch"
}

if (-not $SkipPullLatest) {
    Write-Host "`nUpdating master before building..." -ForegroundColor Yellow
    & git -C $RepoRoot pull --ff-only origin master
    if ($LASTEXITCODE -ne 0) {
        Stop-Build "Could not fast-forward master. Preserve or resolve local changes, then run the script again."
    }
}

$RetiredIconName = "icon" + "ia.webp"
$RetiredIconPath = Join-Path $RepoRoot ("frontend\assets\" + $RetiredIconName)
if (Test-Path $RetiredIconPath) {
    Stop-Build "Retired icon source still exists: $RetiredIconPath. Remove it and pull master again."
}
$RetiredReferences = @(& git -C $RepoRoot grep -n -i -e $RetiredIconName -- . 2>$null)
if ($LASTEXITCODE -eq 0 -and $RetiredReferences.Count -gt 0) {
    Stop-Build ("Retired icon source is still referenced in tracked files: " + ($RetiredReferences -join [Environment]::NewLine))
}
if ($LASTEXITCODE -gt 1) {
    Stop-Build "Could not verify that the retired icon source is absent from the repository."
}
$DesktopPackage = Get-Content (Join-Path $DesktopDir "package.json") -Raw | ConvertFrom-Json
if ($DesktopPackage.scripts.'tauri:icons' -notmatch 'tauri icon ../../assets/qoin\.png') {
    Stop-Build "Desktop icon generation is not configured to use the canonical frontend/assets/qoin.png."
}

$AppIcon = Join-Path $RepoRoot "frontend\assets\qoin.png"
if (-not (Test-Path $AppIcon)) {
    Stop-Build "The canonical Qoin PNG was not found at $AppIcon after updating master."
}

foreach ($Command in @("node", "pnpm", "cargo", "rustc")) {
    if (-not (Get-Command $Command -ErrorAction SilentlyContinue)) {
        Stop-Build "$Command is not installed or is not available on PATH."
    }
}

Write-Host "`nChecking toolchain..." -ForegroundColor Yellow
node --version
pnpm --version
rustc --version
cargo --version

Write-Host "`nInstalling repository dependencies..." -ForegroundColor Yellow
Push-Location $RepoRoot
try {
    & pnpm install --frozen-lockfile
    if ($LASTEXITCODE -ne 0) {
        Stop-Build "pnpm install failed."
    }

    Write-Host "`nSynchronizing Qoin web/mobile assets and generating installer icons from frontend\assets\qoin.png..." -ForegroundColor Yellow
    & pnpm --filter @qoin/desktop tauri:icons
    if ($LASTEXITCODE -ne 0) {
        Stop-Build "Tauri icon generation failed."
    }

    Write-Host "`nBuilding the Windows NSIS installer..." -ForegroundColor Yellow
    & pnpm --filter @qoin/desktop exec tauri build --bundles nsis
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

Write-Host "`nSUCCESS: Qoin installer created." -ForegroundColor Green
Write-Host $Installer.FullName -ForegroundColor Green
Write-Host ("Size: {0:N1} MB" -f ($Installer.Length / 1MB))
Write-Host "`nOpening the installer folder..."
Start-Process explorer.exe -ArgumentList "`"$InstallerDir`""
