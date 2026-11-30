#!/usr/bin/env bash
set -Eeuo pipefail

# Qoin production web deploy: build React locally, then upload only the static
# Vite output. React Native is deliberately not built or published here.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WEB_DIR="$ROOT_DIR/frontend/apps/web"
DIST_DIR="$WEB_DIR/dist"
DEFAULT_API_URL="https://qoin-signal-api.onrender.com"

cd "$ROOT_DIR"

for command in node corepack; do
  if ! command -v "$command" >/dev/null 2>&1; then
    echo "ERROR: Required command not found: $command" >&2
    exit 1
  fi
done

corepack enable
corepack prepare pnpm@9.12.0 --activate

export VITE_QOIN_API_URL="${VITE_QOIN_API_URL:-$DEFAULT_API_URL}"

echo "==> Installing Qoin workspace dependencies"
pnpm install --no-frozen-lockfile

echo "==> Building React Web (@qoin/react-web)"
pnpm --filter @qoin/react-web build

if [[ ! -s "$DIST_DIR/index.html" ]]; then
  echo "ERROR: React Web build did not produce $DIST_DIR/index.html" >&2
  exit 1
fi

# Ensure client-side routes fall back to the React application.
printf '/*    /index.html   200\n' > "$DIST_DIR/_redirects"

echo "==> Local production build verified: $DIST_DIR"

if ! command -v netlify >/dev/null 2>&1; then
  echo "==> Netlify CLI not found globally; using pnpm dlx"
  NETLIFY=(pnpm dlx netlify-cli)
else
  NETLIFY=(netlify)
fi

SITE_ARGS=()
if [[ -n "${NETLIFY_SITE_ID:-}" ]]; then
  SITE_ARGS=(--site "$NETLIFY_SITE_ID")
fi

echo "==> Deploying the locally built React Web site to Netlify production"
"${NETLIFY[@]}" deploy --prod --dir "$DIST_DIR" "${SITE_ARGS[@]}"

echo "==> Qoin React Web production deployment command completed."
echo "    React Native was not modified or deployed."
