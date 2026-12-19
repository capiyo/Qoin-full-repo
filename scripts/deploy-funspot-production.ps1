# Backward-compatible entry point. The canonical production deployment script is deploy-qoin-production.ps1.
& (Join-Path $PSScriptRoot "deploy-qoin-production.ps1") @args
exit $LASTEXITCODE
