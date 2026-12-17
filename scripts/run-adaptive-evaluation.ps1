[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$DatasetPath,
    [string]$ReportPath = "adaptive-readiness-output.json"
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
$dataset = (Resolve-Path -LiteralPath $DatasetPath).Path
$report = [System.IO.Path]::GetFullPath((Join-Path (Get-Location).Path $ReportPath))

Push-Location $repoRoot
try {
    $env:QOIN_ADAPTIVE_DATASET_JSON = $dataset
    $env:QOIN_ADAPTIVE_REPORT_PATH = $report
    if (-not $env:QOIN_REPLAY_FEE_BPS) { $env:QOIN_REPLAY_FEE_BPS = "6" }
    if (-not $env:QOIN_REPLAY_SLIPPAGE_BPS) { $env:QOIN_REPLAY_SLIPPAGE_BPS = "4" }
    if (-not $env:QOIN_REPLAY_LATENCY_MS) { $env:QOIN_REPLAY_LATENCY_MS = "250" }
    if (-not $env:QOIN_REPLAY_MAX_PARTICIPATION) { $env:QOIN_REPLAY_MAX_PARTICIPATION = "0.10" }
    if (-not $env:QOIN_REPLAY_MARKET_IMPACT_BPS) { $env:QOIN_REPLAY_MARKET_IMPACT_BPS = "5" }

    cargo test --manifest-path backend/rust-axum/Cargo.toml adaptive_walk_forward_harness_from_dataset -- --ignored --nocapture
    if ($LASTEXITCODE -ne 0) {
        throw "Adaptive walk-forward evaluation failed with exit code $LASTEXITCODE"
    }
    Write-Host "Report written to $report"
}
finally {
    Pop-Location
}
