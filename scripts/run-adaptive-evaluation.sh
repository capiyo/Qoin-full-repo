#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <dataset.json> [report.json]" >&2
  exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
DATASET="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
REPORT="${2:-adaptive-readiness-output.json}"
if [[ "$REPORT" != /* ]]; then REPORT="$PWD/$REPORT"; fi

[[ -f "$DATASET" ]] || { echo "Dataset not found: $DATASET" >&2; exit 2; }

export QOIN_ADAPTIVE_DATASET_JSON="$DATASET"
export QOIN_ADAPTIVE_REPORT_PATH="$REPORT"
export QOIN_REPLAY_FEE_BPS="${QOIN_REPLAY_FEE_BPS:-6}"
export QOIN_REPLAY_SLIPPAGE_BPS="${QOIN_REPLAY_SLIPPAGE_BPS:-4}"
export QOIN_REPLAY_LATENCY_MS="${QOIN_REPLAY_LATENCY_MS:-250}"
export QOIN_REPLAY_MAX_PARTICIPATION="${QOIN_REPLAY_MAX_PARTICIPATION:-0.10}"
export QOIN_REPLAY_MARKET_IMPACT_BPS="${QOIN_REPLAY_MARKET_IMPACT_BPS:-5}"

cd "$REPO_ROOT"
cargo test --manifest-path backend/rust-axum/Cargo.toml adaptive_walk_forward_harness_from_dataset -- --ignored --nocapture
