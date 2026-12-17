#!/usr/bin/env bash
set -Eeuo pipefail

# Backwards-compatible Bash entry point. Deployment logic lives in the
# cross-platform Node.js runner so Windows does not need WSL.
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if ! command -v node >/dev/null 2>&1; then
  echo "ERROR: Node.js is required but was not found in PATH." >&2
  exit 1
fi

exec node "$ROOT_DIR/scripts/deploy-qoin-netlify.mjs"
