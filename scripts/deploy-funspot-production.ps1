# Native Windows production deployment for the Qoin/Funspot React web app.
# Run from the repository root with: powershell -ExecutionPolicy Bypass -File .\scripts\deploy-funspot-production.ps1

$ErrorActionPreference = "Stop"
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$webDist = Join-Path $repoRoot "frontend/apps/web/dist"

Push-Location $repoRoot
try {
    if (-not (Get-Command pnpm.cmd -ErrorAction SilentlyContinue)) {
        throw "pnpm.cmd was not found. Install/enable pnpm 9.12.0, then rerun this script."
    }

    if (-not $env:VITE_QOIN_API_URL) {
        $env:VITE_QOIN_API_URL = "https://qoin-signal-api3.onrender.com"
    }
    $env:VITE_QOIN_API_URL = $env:VITE_QOIN_API_URL.TrimEnd("/")
    Write-Host "==> Using Qoin API: $env:VITE_QOIN_API_URL"

    Write-Host "==> Installing workspace dependencies"
    & pnpm.cmd install --no-frozen-lockfile
    if ($LASTEXITCODE -ne 0) { throw "pnpm install failed with exit code $LASTEXITCODE" }

    Write-Host "==> Building React web application"
    & pnpm.cmd --filter @qoin/react-web build
    if ($LASTEXITCODE -ne 0) { throw "React web build failed with exit code $LASTEXITCODE" }

    $indexPath = Join-Path $webDist "index.html"
    if (-not (Test-Path $indexPath -PathType Leaf)) {
        throw "Build output is missing: $indexPath"
    }

    Set-Content -Path (Join-Path $webDist "_redirects") -Value "/*    /index.html   200" -Encoding Ascii
    Write-Host "==> Production build verified"

    $deployArgs = @("deploy", "--prod", "--dir", $webDist)
    if ($env:NETLIFY_SITE_ID) {
        $deployArgs += @("--site", $env:NETLIFY_SITE_ID)
    }

    Write-Host "==> Deploying production site through Netlify CLI"
    & pnpm.cmd --package=netlify-cli dlx netlify @deployArgs
    if ($LASTEXITCODE -ne 0) { throw "Netlify deployment failed with exit code $LASTEXITCODE" }

    Write-Host "==> Netlify production deployment completed"
}
finally {
    Pop-Location
}
