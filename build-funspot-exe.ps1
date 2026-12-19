[CmdletBinding()]
param([switch]$PullLatest)
# Backward-compatible entry point for the renamed Qoin Windows installer script.
& (Join-Path $PSScriptRoot "build-qoin-exe.ps1") @PSBoundParameters
exit $LASTEXITCODE
