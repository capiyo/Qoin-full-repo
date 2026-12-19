#!/usr/bin/env bash
set -euo pipefail

fail() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }
[[ -z "${CI:-}" ]] || fail "This script is manual-only and refuses CI execution."
[[ "${QOIN_E2E_MANUAL_CONFIRM:-}" == "I_ACCEPT_TESTNET_ONLY" ]] || fail "Set QOIN_E2E_MANUAL_CONFIRM=I_ACCEPT_TESTNET_ONLY to confirm a manual testnet/paper run."
[[ "${QOIN_E2E_CREDENTIAL_ENV:-}" == "testnet" || "${QOIN_E2E_CREDENTIAL_ENV:-}" == "paper" ]] || fail "Only QOIN_E2E_CREDENTIAL_ENV=testnet or paper is accepted; live/production credentials are refused."

: "${QOIN_API_BASE_URL:?Set QOIN_API_BASE_URL}"
: "${QOIN_E2E_AUTH_TOKEN:?Set QOIN_E2E_AUTH_TOKEN to a signed-in owner's session token}"
: "${QOIN_MONGODB_URI:?Set QOIN_MONGODB_URI}"
: "${QOIN_E2E_OWNER_UID:?Set QOIN_E2E_OWNER_UID}"
: "${QOIN_E2E_PROVIDER:?Set QOIN_E2E_PROVIDER}"
: "${QOIN_E2E_ACCOUNT_ID:?Set QOIN_E2E_ACCOUNT_ID}"
: "${QOIN_E2E_SYMBOL:?Set QOIN_E2E_SYMBOL to a canonical broker instrument}"
: "${QOIN_E2E_VENUE:?Set QOIN_E2E_VENUE}"
: "${QOIN_E2E_SIZE:?Set QOIN_E2E_SIZE to a positive decision size}"
command -v curl >/dev/null || fail "curl is required."
command -v jq >/dev/null || fail "jq is required."
command -v mongosh >/dev/null || fail "mongosh is required."
command -v uuidgen >/dev/null || fail "uuidgen is required."

API="${QOIN_API_BASE_URL%/}/api/v1"
AUTH="Authorization: Bearer $QOIN_E2E_AUTH_TOKEN"
DECISION_ID="qoin-e2e-$(date +%s)-$$"
STARTED=0
cleanup() {
  if [[ "$STARTED" == "1" ]]; then
    curl -fsS -X POST "$API/scanner/stop" -H "$AUTH" -H "content-type: application/json" -d '{}' >/dev/null || true
  fi
}
trap cleanup EXIT

# Fail closed unless the exact owner/account mapping is already linked, enabled,
# and tagged with the explicitly selected non-live credential environment.
QOIN_E2E_DECISION_ID="$DECISION_ID" mongosh "$QOIN_MONGODB_URI" --quiet --eval '
const owner = process.env.QOIN_E2E_OWNER_UID;
const broker = process.env.QOIN_E2E_PROVIDER;
const account = process.env.QOIN_E2E_ACCOUNT_ID;
const environment = process.env.QOIN_E2E_CREDENTIAL_ENV;
const mapping = db.getCollection("broker_accounts").findOne({
  owner_uid: owner, broker_id: broker, account_id: account,
  account_type: "live", status: "active", trading_enabled: true,
  environment: environment
});
if (!mapping) {
  print("No active owner-mapped broker account with the exact testnet/paper environment was found.");
  quit(12);
}
const prefs = db.getCollection("trading_preferences").findOne({owner_uid: owner});
if (!prefs || prefs.scanner_enabled !== true ||
    !(prefs.selected_broker_ids || []).includes(broker) ||
    !(prefs.selected_instruments || []).some(value => String(value).toUpperCase() === process.env.QOIN_E2E_SYMBOL.toUpperCase())) {
  print("Trading preferences must already enable the scanner and select this provider/instrument.");
  quit(13);
}
' || fail "MongoDB account/environment/preferences preflight failed."

# The worker is owner-scoped; this synthetic decision cannot be dispatched for another user.
mongosh "$QOIN_MONGODB_URI" --quiet --eval '
const owner = process.env.QOIN_E2E_OWNER_UID;
const now = Date.now();
const decisionId = process.env.QOIN_E2E_DECISION_ID;
const size = Number(process.env.QOIN_E2E_SIZE);
if (!Number.isFinite(size) || size <= 0) { print("QOIN_E2E_SIZE must be positive."); quit(14); }
db.getCollection("state_paced_decisions").insertOne({
  owner_uid: owner,
  decision_id: decisionId,
  session_id: "manual-testnet-paper-e2e",
  venue: process.env.QOIN_E2E_VENUE,
  symbol: process.env.QOIN_E2E_SYMBOL,
  instrument_id: process.env.QOIN_E2E_SYMBOL,
  window_start_ms: now - 1000,
  window_end_ms: now,
  model_version: "qoin-state-paced-v1",
  strategy_key: "qoin-vector-baseline",
  windows_used: [],
  combined_state: [0,0,0,0,0,0,0],
  decision: "BUY",
  size,
  trigger_angle: null,
  vector_trace: null,
  risk_results: { source: "manual-testnet-paper-e2e" },
  order_id: null,
  position_id: null,
  created_at_ms: now
});
' || fail "Could not seed the owner-scoped BUY decision."

curl -fsS -X POST "$API/scanner/start" -H "$AUTH" -H "content-type: application/json" -d '{}' >/dev/null
STARTED=1

ORDER_JSON=""
for attempt in $(seq 1 90); do
  ORDER_JSON=$(curl -fsS "$API/orders" -H "$AUTH")
  MATCH=$(printf '%s' "$ORDER_JSON" | jq -c --arg decision "$DECISION_ID" '.items[]? | select(.request.decision_id == $decision) | select(.client_order_id != null)' | head -n 1 || true)
  if [[ -n "$MATCH" ]]; then break; fi
  sleep 2
done
[[ -n "${MATCH:-}" ]] || fail "No order appeared for the seeded decision within 180 seconds; scanner stopped by cleanup."
CLIENT_ORDER_ID=$(printf '%s' "$MATCH" | jq -r '.client_order_id')
printf 'Order observed: %s\n' "$CLIENT_ORDER_ID"

RECONCILED=$(curl -fsS "$API/orders/$(printf '%s' "$CLIENT_ORDER_ID" | jq -sRr @uri)/reconcile" -H "$AUTH")
printf 'Reconciliation: %s\n' "$(printf '%s' "$RECONCILED" | jq -c '.')"

POSITION_JSON=""
POSITION=""
for attempt in $(seq 1 30); do
  POSITION_JSON=$(curl -fsS "$API/positions?broker_id=$(printf '%s' "$QOIN_E2E_PROVIDER" | jq -sRr @uri)&account_id=$(printf '%s' "$QOIN_E2E_ACCOUNT_ID" | jq -sRr @uri)" -H "$AUTH")
  POSITION=$(printf '%s' "$POSITION_JSON" | jq -c --arg symbol "$QOIN_E2E_SYMBOL" '.items[]? | select(.instrument_id == $symbol)' | head -n 1 || true)
  if [[ -n "$POSITION" ]]; then break; fi
  sleep 2
done
[[ -n "${POSITION:-}" ]] || fail "Reconciled order has no broker-confirmed open position to close; no replacement order will be submitted."
POSITION_ID=$(printf '%s' "$POSITION" | jq -r '.position_id')
CLOSE_KEY=$(uuidgen | tr '[:upper:]' '[:lower:]')
CLOSE_BODY=$(jq -nc --arg broker "$QOIN_E2E_PROVIDER" --arg account "$QOIN_E2E_ACCOUNT_ID" '{broker_id:$broker,account_id:$account}')
CLOSED=$(curl -fsS -X POST "$API/positions/$(printf '%s' "$POSITION_ID" | jq -sRr @uri)/close" \
  -H "$AUTH" -H "content-type: application/json" -H "Idempotency-Key: $CLOSE_KEY" -d "$CLOSE_BODY")
printf 'Close result: %s\n' "$(printf '%s' "$CLOSED" | jq -c '.')"
curl -fsS -X POST "$API/scanner/stop" -H "$AUTH" -H "content-type: application/json" -d '{}' >/dev/null
STARTED=0
printf 'Manual testnet/paper E2E complete. Decision=%s Order=%s\n' "$DECISION_ID" "$CLIENT_ORDER_ID"
