#!/usr/bin/env bash
set -Eeuo pipefail

# Qoin production web deploy: build React locally, then upload only the static
# Vite output. React Native is deliberately not built or published here.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WEB_DIR="$ROOT_DIR/frontend/apps/web"
DIST_DIR="$WEB_DIR/dist"
DEFAULT_API_URL="https://qoin-signal-api.onrender.com"

cd "$ROOT_DIR"

if ! command -v node >/dev/null 2>&1; then
  echo "ERROR: Node.js is required but was not found in PATH." >&2
  exit 1
fi

# Prefer the pnpm installation already available on the developer's machine.
# Corepack is optional; some Windows Node distributions do not include it.
if command -v pnpm >/dev/null 2>&1; then
  PNPM=(pnpm)
elif command -v corepack >/dev/null 2>&1; then
  echo "==> pnpm not found; activating pnpm 9.12.0 through Corepack"
  corepack enable
  corepack prepare pnpm@9.12.0 --activate
  PNPM=(pnpm)
else
  echo "ERROR: pnpm was not found and Corepack is unavailable." >&2
  echo "Install pnpm 9.12.0 (npm install --global pnpm@9.12.0), then rerun this script." >&2
  exit 1
fi

PNPM_VERSION="$("${PNPM[@]}" --version)"
echo "==> Using pnpm $PNPM_VERSION"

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
  NETLIFY=(pnpm --package=netlify-cli dlx netlify)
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
