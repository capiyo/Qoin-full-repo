# Qoin MetaTrader 5 bridge

This bridge is the shared provider-neutral MT5 execution/data agent for Exness, HFM, XM, FXPesa, FXTM, Pepperstone, IC Markets, Windsor, INGOT, Admirals, FP Markets and AvaTrade MT5 accounts. A provider is usable only when its exact MT5 account is configured and verified.
It runs on a Windows host with the MetaTrader 5 desktop terminal installed, logged
in to exactly one configured broker account at a time. The Rust Qoin backend calls
its HTTPS JSON contract; no broker password is stored in Qoin.

## Security and deployment

- Default bind is `127.0.0.1:8765`; do not expose it directly to the public internet.
- Remote binding requires a TLS certificate and private key.
- Set `QOIN_MT5_BRIDGE_TOKEN` to a random secret of at least 32 characters.
- Set `QOIN_MT5_ACCOUNT_MAP` to a JSON mapping of broker IDs to explicitly allowed
  MT5 login IDs, e.g. `{"exness":["123456"]}`.
- Set `QOIN_MT5_SERVER_MAP` to a JSON mapping of broker IDs to the exact MT5 trade-server
  names shown in the terminal account details, e.g. `{"exness":["REPLACE_WITH_EXACT_MT5_SERVER_NAME"]}`.
  Never guess a server name. A provider without both an account and exact server allowlist is rejected.
- Every request verifies the active terminal login and exact trade-server name against the
  requested broker ID, preventing a matching account number on another broker from being accepted.
- Run one bridge process/terminal per account. Set `QOIN_MT5_TERMINAL_PATH` when more than one terminal is installed. MT5's Python API uses the active terminal session; it cannot safely multiplex unrelated terminal logins.
- Configure `QOIN_MONGODB_URI` and `QOIN_MONGODB_DATABASE` on the bridge host.
  Use a restricted MongoDB user for the Qoin execution journal collection.
- The bridge reserves each `client_order_id` in MongoDB with a unique index and
  majority write concern before calling MT5 `order_send`. A deterministic
  comment and magic value derived from that ID are attached to the broker order.
- If a process crashes after the broker accepts an order but before the receipt
  is stored, the bridge searches active and historical MT5 orders by the
  deterministic comment. An unknown outcome is never automatically resubmitted.
- Keep the bridge token, MongoDB URI, terminal credentials and TLS private key
  on the bridge host only. SQLite is not used for ongoing bridge persistence.
  The one-time cutover utility opens the legacy journal read-only, imports its
  idempotency rows into MongoDB, and never modifies or deletes the source file.

## Install (Windows)

Use the same Python architecture as the installed MT5 terminal:

```powershell
py -m pip install --upgrade pip
py -m pip install -r requirements.txt
$env:QOIN_MONGODB_URI = "<restricted-MongoDB-connection-URI>"
$env:QOIN_MONGODB_DATABASE = "qoin"
$env:QOIN_MT5_IDEMPOTENCY_COLLECTION = "mt5_order_idempotency"
$env:QOIN_MT5_BRIDGE_TOKEN = "<random-32+-character-secret>"
$env:QOIN_MT5_ACCOUNT_MAP = '{"exness":["123456"]}'
$env:QOIN_MT5_SERVER_MAP = '{"exness":["REPLACE_WITH_EXACT_MT5_SERVER_NAME"]}'
$env:QOIN_MT5_TERMINAL_PATH = "C:\Program Files\MetaTrader 5\terminal64.exe"

# Locate the old bridge journal first. The previous bridge used
# QOIN_MT5_IDEMPOTENCY_DB, defaulting to qoin_mt5_bridge.sqlite3 in its
# working directory. Pass the actual existing file path; the importer is read-only.
$env:QOIN_MT5_IDEMPOTENCY_DB = "C:\actual\path\qoin_mt5_bridge.sqlite3"
py migrate_sqlite_idempotency.py --sqlite-path $env:QOIN_MT5_IDEMPOTENCY_DB

py mt5_bridge.py
```

The MT5 terminal must already be installed, open, logged in, and connected.
The bridge does not log in to the terminal or receive broker passwords.

The bridge requires a completed Mongo migration marker before reporting ready or accepting an order. If the legacy SQLite file cannot be inspected or migrated, the bridge stays unready and will not submit orders. Do not bypass this requirement.

## Qoin backend configuration

For each provider, configure server-side Render secrets:

- `QOIN_BROKER_EXNESS_API_TOKEN`, `QOIN_BROKER_EXNESS_ACCOUNT_IDS`, `QOIN_BROKER_EXNESS_BASE_URL`
- `QOIN_BROKER_HFM_API_TOKEN`, `QOIN_BROKER_HFM_ACCOUNT_IDS`, `QOIN_BROKER_HFM_BASE_URL`
- `QOIN_BROKER_XM_API_TOKEN`, `QOIN_BROKER_XM_ACCOUNT_IDS`, `QOIN_BROKER_XM_BASE_URL`
- `QOIN_BROKER_FXPESA_API_TOKEN`, `QOIN_BROKER_FXPESA_ACCOUNT_IDS`, `QOIN_BROKER_FXPESA_BASE_URL`
- `QOIN_BROKER_FXTM_API_TOKEN`, `QOIN_BROKER_FXTM_ACCOUNT_IDS`, `QOIN_BROKER_FXTM_BASE_URL`
- `QOIN_BROKER_PEPPERSTONE_API_TOKEN`, `QOIN_BROKER_PEPPERSTONE_ACCOUNT_IDS`, `QOIN_BROKER_PEPPERSTONE_BASE_URL`
- `QOIN_BROKER_IC_MARKETS_API_TOKEN`, `QOIN_BROKER_IC_MARKETS_ACCOUNT_IDS`, `QOIN_BROKER_IC_MARKETS_BASE_URL`
- `QOIN_BROKER_WINDSOR_API_TOKEN`, `QOIN_BROKER_WINDSOR_ACCOUNT_IDS`, `QOIN_BROKER_WINDSOR_BASE_URL`
- `QOIN_BROKER_INGOT_KE_API_TOKEN`, `QOIN_BROKER_INGOT_KE_ACCOUNT_IDS`, `QOIN_BROKER_INGOT_KE_BASE_URL`
- `QOIN_BROKER_ADMIRALS_API_TOKEN`, `QOIN_BROKER_ADMIRALS_ACCOUNT_IDS`, `QOIN_BROKER_ADMIRALS_BASE_URL`
- `QOIN_BROKER_FP_MARKETS_API_TOKEN`, `QOIN_BROKER_FP_MARKETS_ACCOUNT_IDS`, `QOIN_BROKER_FP_MARKETS_BASE_URL`
- `QOIN_BROKER_AVA_TRADE_KENYA_API_TOKEN`, `QOIN_BROKER_AVA_TRADE_KENYA_ACCOUNT_IDS`, `QOIN_BROKER_AVA_TRADE_KENYA_BASE_URL`

The base URL must be the bridge HTTPS origin. The API token is the same random
bridge token. Configure only account IDs that have been explicitly approved and
mapped to that provider on the bridge host.

## API contract

Every request uses `Authorization: Bearer <token>` and `X-Qoin-Broker-ID`.
Account and symbol paths are scoped and validated.

- `GET /health` (authenticated; reports terminal connection and active account ID)
- `GET /v1/accounts/{account_id}/snapshot`
- `GET /v1/accounts/{account_id}/symbols`
- `GET /v1/accounts/{account_id}/instruments/{symbol}/spec`
- `GET /v1/accounts/{account_id}/instruments/{symbol}/quote`
- `GET /v1/accounts/{account_id}/instruments/{symbol}/tick` (latest provider tick; trade events are emitted only when last price and volume are genuinely supplied)
- `GET /v1/accounts/{account_id}/instruments/{symbol}/depth` (native MT5 MarketBook top 20; may be unsupported per broker/instrument)
- `GET /v1/accounts/{account_id}/instruments/{symbol}/ticks?from_ms=...&to_ms=...&limit=5000` (historical ticks; maximum seven-day range and 5,000 rows per request)
- `GET /v1/accounts/{account_id}/instruments/{symbol}/candles?timeframe=M1&from_ms=...&to_ms=...`
- `POST /v1/accounts/{account_id}/margin`
- `POST /v1/accounts/{account_id}/orders`
- `GET /v1/accounts/{account_id}/orders/by-client-id/{client_order_id}`
- `GET /v1/accounts/{account_id}/orders/{broker_order_id}`
- `GET /v1/accounts/{account_id}/orders/{broker_order_id}/executions?from_ms={from_ms}&to_ms={to_ms}` (bounded 90-day deal history)
- `DELETE /v1/accounts/{account_id}/orders/{broker_order_id}`

Live order routing remains globally disabled in Qoin. The bridge's presence is not
proof of broker API approval, Kenyan regulatory eligibility, or a KSh 200 minimum.
Instrument volume, margin, fees and stop distances are checked per account.


## Connect the bridge to Qoin

For an Exness MT5 test account, the bridge host must have `QOIN_MT5_ACCOUNT_MAP={"exness":["123456789"]}` and a random `QOIN_MT5_BRIDGE_TOKEN`. In the Qoin Render `qoin-axum` service, set:

- `QOIN_BROKER_EXNESS_API_TOKEN`: the exact same bridge token
- `QOIN_BROKER_EXNESS_ACCOUNT_IDS`: `123456789`
- `QOIN_BROKER_EXNESS_BASE_URL`: the bridge's public HTTPS origin

Repeat with `Exness`, `HFM`, `XM`, `FXPESA`, `FXTM`, `Pepperstone`, `IC Markets`, `Windsor`, `INGOT`, `Admirals`, `FP Markets` or `AvaTrade` and their corresponding `QOIN_BROKER_<ID>_...` settings. The MT5 terminal must be logged into that exact broker account. The current Qoin environment supports one bridge URL/token per provider, so run one isolated bridge service per provider/account. Do not expose the bridge over plain HTTP to the public internet.


## Market data and backtesting

The bridge exposes top-20 market depth when the connected broker/instrument supports MT5 MarketBook. A broker may return `supported=false`; Qoin then keeps the actual bid/ask quote and leaves depth metrics unavailable. Historical tick reads are bounded to seven days and 5,000 rows per call. The legacy Qoin `/api/v1/market-data/backfill/mt5-ticks` import route has been retired; tick history is not automatically imported into the old raw-event store or used by state-paced backtests. Do not enable a real historical source until B-001 is resolved. The returned provider volume is not guaranteed to be centralized traded volume.
