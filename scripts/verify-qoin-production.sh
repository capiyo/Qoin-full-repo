#!/usr/bin/env bash
# Production smoke checks only: never submit, cancel or reconcile a live order.
set -Eeuo pipefail

WEB_URL="${QOIN_WEB_URL:-https://qoiny.netlify.app}"
API_URL="${QOIN_API_URL:-https://qoin-full-repo.onrender.com}"
WEB_URL="${WEB_URL%/}"
API_URL="${API_URL%/}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

expect_status() {
  local name="$1" url="$2" method="${3:-GET}" body="${4:-}"
  local expected="$5" retry_404="${6:-false}" actual
  local args=(--silent --show-error --location --connect-timeout 5 --max-time 10 --output "$TMP_DIR/body" --write-out "%{http_code}" --request "$method")
  if [[ -n "$body" ]]; then
    args+=(--header "content-type: application/json" --data "$body")
  fi
  actual=""
  for attempt in $(seq 1 30); do
    actual="$(curl "${args[@]}" "$url" || true)"
    if [[ "$name" == "gateway health" && "$attempt" == "1" && "$actual" != "$expected" && -n "${QOIN_DIAGNOSTIC_API_URL:-}" ]]; then
      local diagnostic_url="${QOIN_DIAGNOSTIC_API_URL%/}/health" diagnostic_status
      diagnostic_status="$(curl --silent --show-error --location --connect-timeout 5 --max-time 10 --output "$TMP_DIR/diagnostic-body" --write-out "%{http_code}" "$diagnostic_url" || true)"
      echo "DIAGNOSTIC ONLY: Render blueprint service hostname ${QOIN_DIAGNOSTIC_API_URL} returned ${diagnostic_status:-no response}; configured production URL remains $API_URL"
      if [[ "$diagnostic_status" == "$expected" ]]; then
        echo "FAIL configured production API hostname is unreachable while the Render blueprint hostname responds; no automatic hostname substitution was made"
        return 1
      fi
    fi
    if [[ "$actual" == "$expected" ]]; then
      echo "PASS $name (HTTP $actual)"
      return 0
    fi
    # A 404 from the gateway health route can be the previous Render revision
    # answering while the master-branch auto-deploy is still rolling out.
    # Retry that one deployment-transition case, but still fail after the
    # bounded 10-minute window. All other unexpected 4xx responses fail fast.
    if [[ "$actual" =~ ^4[0-9]{2}$ && "$actual" != "429" ]]; then
      if [[ "$actual" == "404" && "$retry_404" == "true" ]]; then
        echo "Waiting for $name: HTTP 404 may be the previous Render revision (attempt $attempt/30)"
      else
        echo "FAIL $name: gateway/web returned HTTP $actual from $url"
        head -c 500 "$TMP_DIR/body" || true
        echo
        return 1
      fi
    fi
    if [[ "$attempt" -lt 30 ]]; then
      echo "Waiting for $name: expected HTTP $expected, got ${actual:-no response} (attempt $attempt/30)"
      sleep 10
    fi
  done
  echo "FAIL $name: expected HTTP $expected, got ${actual:-no response}"
  head -c 500 "$TMP_DIR/body" || true
  echo
  return 1
}

verify_deployed_sha() {
  local url="$1" expected="${QOIN_EXPECTED_DEPLOY_SHA:-${GITHUB_SHA:-}}" actual latest_master
  if command -v git >/dev/null 2>&1 && git remote get-url origin >/dev/null 2>&1; then
    latest_master="$(git ls-remote origin refs/heads/master 2>/dev/null | awk 'NR == 1 { print $1 }' || true)"
    if [[ "$latest_master" =~ ^[0-9a-f]{40}$ ]]; then
      expected="$latest_master"
    fi
  fi
  if [[ -z "$expected" ]]; then
    echo "SKIP deployed SHA verification: GITHUB_SHA is not set"
    return 0
  fi
  for attempt in $(seq 1 30); do
    if curl --silent --show-error --location --connect-timeout 5 --max-time 10 --output "$TMP_DIR/health.json" "$url"; then
      if grep -Fq "\"git_commit\":\"$expected\"" "$TMP_DIR/health.json" &&
         grep -Fq "\"git_branch\":\"master\"" "$TMP_DIR/health.json"; then
        if ! grep -Fq '"live_execution_approved":false' "$TMP_DIR/health.json" ||
           ! grep -Fq '"live_order_submission":"disabled_by_release_gate"' "$TMP_DIR/health.json"; then
          echo "FAIL production live-execution release gate is not disabled"
          cat "$TMP_DIR/health.json"
          return 1
        fi
        if ! jq -e '.market_event_ingestion.ready == true and .market_event_ingestion.minimum_length == 32' "$TMP_DIR/health.json" >/dev/null; then
          echo "FAIL production market-event ingestion is not ready; verify QOIN_LEDGER_MAINTENANCE_TOKEN configuration"
          cat "$TMP_DIR/health.json"
          return 1
        fi
        echo "PASS Render deployed master SHA $expected; ingestion token is ready and live-money execution remains release-gated"
        return 0
      fi
      actual="$(sed -n 's/.*"git_commit":"\([^"]*\)".*/\1/p' "$TMP_DIR/health.json" | head -n 1)"
      echo "Waiting for Render master SHA: expected $expected, got ${actual:-missing} (attempt $attempt/30)"
    else
      echo "Waiting for Render master SHA: health endpoint not reachable (attempt $attempt/30)"
    fi
    if [[ "$attempt" -lt 30 ]]; then sleep 10; fi
  done
  echo "FAIL Render deployment did not reach master SHA $expected"
  cat "$TMP_DIR/health.json" 2>/dev/null || true
  return 1
}

echo "==> Checking Qoin production web: $WEB_URL"
expect_status "web application" "$WEB_URL/" GET "" 200
if ! grep -Eqi 'id="root"|Qoin' "$TMP_DIR/body"; then
  echo "FAIL web application: response did not look like the Qoin SPA entry point"
  exit 1
fi

# Verify the deployed SPA bundle was built with the same gateway URL that the
# smoke test is checking. Netlify auto-deploy is asynchronous, so allow the
# previous immutable bundle to remain visible during the bounded rollout.
verify_web_api_base() {
  local attempt web_status asset asset_url hosts observed_hosts=""
  local -a js_assets=()
  for attempt in $(seq 1 30); do
    web_status="$(curl --silent --show-error --location --connect-timeout 5 --max-time 10 \
      --header "Cache-Control: no-cache" --output "$TMP_DIR/body" \
      --write-out "%{http_code}" "$WEB_URL/?_qoin_smoke=$attempt" || true)"
    if [[ "$web_status" == "200" ]]; then
      mapfile -t js_assets < <(grep -oE '(src|href)="[^"]+\.js[^"]*"' "$TMP_DIR/body" \
        | sed -E 's/^[^"]*"([^"]+)".*/\1/' | sort -u)
      for asset in "${js_assets[@]}"; do
        if [[ "$asset" =~ ^https?:// ]]; then
          asset_url="$asset"
        elif [[ "$asset" == /* ]]; then
          asset_url="$WEB_URL$asset"
        else
          asset_url="$WEB_URL/$asset"
        fi
        if curl --silent --show-error --location --connect-timeout 5 --max-time 10 \
          --header "Cache-Control: no-cache" --output "$TMP_DIR/asset.js" "$asset_url"; then
          if grep -Fq "$API_URL" "$TMP_DIR/asset.js"; then
            echo "PASS web API base points to $API_URL"
            return 0
          fi
          hosts="$(grep -oE 'https?://[A-Za-z0-9.-]+\.onrender\.com' "$TMP_DIR/asset.js" | sort -u | tr '\n' ' ' || true)"
          observed_hosts="$observed_hosts $hosts"
        fi
      done
    fi
    if [[ "$attempt" -lt 30 ]]; then
      echo "Waiting for Netlify bundle to reference $API_URL (HTTP ${web_status:-no response}, attempt $attempt/30)"
      sleep 10
    fi
  done
  echo "FAIL web application: compiled JavaScript did not reference $API_URL"
  echo "Observed API hosts: ${observed_hosts:-none}"
  return 1
}
echo "==> Checking Qoin production gateway: $API_URL"
expect_status "gateway health" "$API_URL/health" GET "" 200 true
verify_deployed_sha "$API_URL/health"

echo "==> Checking protected research routes without credentials"
expect_status "derivatives route authentication" "$API_URL/api/v1/derivatives/price" POST '{"instrument_type":"forward","spot":100,"risk_free_rate":0.05,"dividend_yield":0,"time_years":1}' 401
expect_status "forex route authentication" "$API_URL/api/v1/forex/route-preview?symbol=EURUSD" GET "" 401
expect_status "3D mechanics route authentication" "$API_URL/api/v1/mechanics/3d/simulate" POST '{"particles":[{"id":1,"x":0,"y":0,"z":0}]}' 401

echo "==> Checking CORS preflight from the production web origin"
origin="$(printf '%s' "$WEB_URL" | sed -E 's#(https?://[^/]+).*#\1#')"
preflight_status="$(curl --silent --show-error --location --connect-timeout 5 --max-time 10 --output "$TMP_DIR/preflight" --dump-header "$TMP_DIR/headers" --write-out '%{http_code}' \
  --request OPTIONS "$API_URL/api/v1/derivatives/price" \
  --header "Origin: $origin" \
  --header "Access-Control-Request-Method: POST" \
  --header "Access-Control-Request-Headers: authorization,content-type")"
if [[ "$preflight_status" != "200" && "$preflight_status" != "204" ]]; then
  echo "FAIL CORS preflight: expected HTTP 200/204, got $preflight_status"
  cat "$TMP_DIR/preflight"
  exit 1
fi
if ! grep -Eiq "^access-control-allow-origin: (\*|$origin)\\r?$" "$TMP_DIR/headers"; then
  echo "FAIL CORS preflight: no matching Access-Control-Allow-Origin for $origin"
  cat "$TMP_DIR/headers"
  exit 1
fi
echo "PASS CORS preflight ($origin)"

verify_web_api_base

echo "Qoin production smoke verification passed. No live order or broker execution was attempted."
