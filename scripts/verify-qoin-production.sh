#!/usr/bin/env bash
# Production smoke checks only: never submit, cancel or reconcile a live order.
set -Eeuo pipefail

WEB_URL="${QOIN_WEB_URL:-https://funspot.co.ke}"
API_URL="${QOIN_API_URL:-https://qoin-gateway.onrender.com}"
WEB_URL="${WEB_URL%/}"
API_URL="${API_URL%/}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

expect_status() {
  local name="$1" url="$2" method="${3:-GET}" body="${4:-}"
  local expected="$5" actual
  local args=(--silent --show-error --location --max-time 25 --output "$TMP_DIR/body" --write-out "%{http_code}" --request "$method")
  if [[ -n "$body" ]]; then
    args+=(--header "content-type: application/json" --data "$body")
  fi
  actual=""
  for attempt in $(seq 1 60); do
    actual="$(curl "${args[@]}" "$url" || true)"
    if [[ "$actual" == "$expected" ]]; then
      echo "PASS $name (HTTP $actual)"
      return 0
    fi
    # A 4xx is a deterministic routing/configuration failure, not a cold-start
    # condition. Fail immediately so CI exposes the actual URL and response.
    if [[ "$actual" =~ ^4[0-9]{2}$ && "$actual" != "429" ]]; then
      echo "FAIL $name: gateway/web returned HTTP $actual from $url"
      head -c 500 "$TMP_DIR/body" || true
      echo
      return 1
    fi
    if [[ "$attempt" -lt 60 ]]; then
      echo "Waiting for $name: expected HTTP $expected, got ${actual:-no response} (attempt $attempt/60)"
      sleep 10
    fi
  done
  echo "FAIL $name: expected HTTP $expected, got ${actual:-no response}"
  head -c 500 "$TMP_DIR/body" || true
  echo
  return 1
}

echo "==> Checking Qoin production web: $WEB_URL"
expect_status "web application" "$WEB_URL/" GET "" 200
if ! grep -Eqi 'id="root"|Qoin' "$TMP_DIR/body"; then
  echo "FAIL web application: response did not look like the Qoin SPA entry point"
  exit 1
fi

echo "==> Checking Qoin production gateway: $API_URL"
expect_status "gateway health" "$API_URL/health" GET "" 200

echo "==> Checking protected research routes without credentials"
expect_status "derivatives route authentication" "$API_URL/api/v1/derivatives/price" POST '{"instrument_type":"forward","spot":100,"risk_free_rate":0.05,"dividend_yield":0,"time_years":1}' 401
expect_status "forex route authentication" "$API_URL/api/v1/forex/route-preview?symbol=EURUSD" GET "" 401
expect_status "3D mechanics route authentication" "$API_URL/api/v1/mechanics/3d/simulate" POST '{"particles":[{"id":1,"x":0,"y":0,"z":0}]}' 401

echo "==> Checking CORS preflight from the production web origin"
origin="$(printf '%s' "$WEB_URL" | sed -E 's#(https?://[^/]+).*#\1#')"
preflight_status="$(curl --silent --show-error --location --max-time 25 --output "$TMP_DIR/preflight" --dump-header "$TMP_DIR/headers" --write-out '%{http_code}' \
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

echo "Qoin production smoke verification passed. No live order or broker execution was attempted."
