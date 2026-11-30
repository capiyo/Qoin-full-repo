#!/usr/bin/env bash
set -Eeuo pipefail

# Build and publish the master-branch React web application to Netlify.
# The API URL must point to the public Drogon gateway for the same master deployment.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WEB_DIR="$ROOT_DIR/frontend/apps/web"
DIST_DIR="$WEB_DIR/dist"

cd "$ROOT_DIR"

if [[ -z "${VITE_QOIN_API_URL:-}" ]]; then
  echo "ERROR: Set VITE_QOIN_API_URL to the public Qoin Drogon gateway URL before deploying." >&2
  echo "Example: VITE_QOIN_API_URL=https://<your-qoin-gateway>.onrender.com" >&2
  exit 1
fi
export VITE_QOIN_API_URL="${VITE_QOIN_API_URL%/}"

if ! command -v node >/dev/null 2>&1; then
  echo "ERROR: Node.js is required but was not found in PATH." >&2
  exit 1
fi

if command -v pnpm >/dev/null 2>&1; then
  PNPM=(pnpm)
elif command -v corepack >/dev/null 2>&1; then
  echo "==> pnpm not found; activating pnpm 9.12.0 through Corepack"
  corepack enable
  corepack prepare pnpm@9.12.0 --activate
  PNPM=(pnpm)
else
  echo "ERROR: pnpm was not found and Corepack is unavailable." >&2
  echo "Install pnpm 9.12.0, then rerun this script." >&2
  exit 1
fi

echo "==> Using pnpm $("${PNPM[@]}" --version)"
echo "==> Installing Qoin workspace dependencies"
"${PNPM[@]}" install --no-frozen-lockfile

echo "==> Building the master React web application"
"${PNPM[@]}" --filter @qoin/react-web build

if [[ ! -s "$DIST_DIR/index.html" ]]; then
  echo "ERROR: React Web build did not produce $DIST_DIR/index.html" >&2
  exit 1
fi

printf '/*    /index.html   200\n' > "$DIST_DIR/_redirects"
echo "==> Production build verified: $DIST_DIR"

if command -v netlify >/dev/null 2>&1; then
  NETLIFY=(netlify)
else
  echo "==> Netlify CLI not found globally; using pnpm dlx"
  NETLIFY=("${PNPM[@]}" --package=netlify-cli dlx netlify)
fi

SITE_ARGS=()
if [[ -n "${NETLIFY_SITE_ID:-}" ]]; then
  SITE_ARGS=(--site "$NETLIFY_SITE_ID")
fi

echo "==> Deploying master web build to Netlify production"
"${NETLIFY[@]}" deploy --prod --dir "$DIST_DIR" "${SITE_ARGS[@]}"

echo "==> Netlify production deployment command completed."
