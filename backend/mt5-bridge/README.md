# Qoin MetaTrader 5 bridge

This bridge is a provider-neutral execution/data agent for HFM, XM, FXPesa and FXTM.
It runs on a Windows host with the MetaTrader 5 desktop terminal installed, logged
in to exactly one configured broker account at a time. The Rust Qoin backend calls
its HTTPS JSON contract; no broker password is stored in Qoin.

## Security and deployment

- Default bind is `127.0.0.1:8765`; do not expose it directly to the public internet.
- Remote binding requires a TLS certificate and private key.
- Set `QOIN_MT5_BRIDGE_TOKEN` to a random secret of at least 32 characters.
- Set `QOIN_MT5_ACCOUNT_MAP` to a JSON mapping of broker IDs to explicitly allowed
  MT5 login IDs, e.g. `{"hfm":["123456"],"xm":["234567"]}`.
- The active terminal login must match the requested account ID on every request.
- Run one bridge process/terminal per account. Set `QOIN_MT5_TERMINAL_PATH` when more than one terminal is installed. MT5's Python API uses the active terminal session; it cannot safely multiplex unrelated terminal logins.
- Keep the SQLite idempotency database on persistent local storage; losing it destroys the bridge's client-order reconciliation journal.
- The bridge stores an idempotency journal in SQLite. If a process crashes after
  order submission but before recording the broker response, it reconciles by a
  deterministic broker comment and refuses to submit the same client ID again.
- Keep the bridge token, terminal credentials, TLS private key and SQLite database
  private. Never commit them.

## Install (Windows)

Use the same Python architecture as the installed MT5 terminal:

```powershell
py -m pip install --upgrade pip
py -m pip install -r requirements.txt
$env:QOIN_MT5_BRIDGE_TOKEN = "<random-32+-character-secret>"
$env:QOIN_MT5_ACCOUNT_MAP = '{"hfm":["123456"]}'
$env:QOIN_MT5_TERMINAL_PATH = "C:\Program Files\MetaTrader 5\terminal64.exe"
py mt5_bridge.py
```

The MT5 terminal must already be installed, open, logged in, and connected.
The bridge does not log in to the terminal or receive broker passwords.

## Qoin backend configuration

For each provider, configure server-side Render secrets:

- `QOIN_BROKER_HFM_API_TOKEN`, `QOIN_BROKER_HFM_ACCOUNT_IDS`, `QOIN_BROKER_HFM_BASE_URL`
- `QOIN_BROKER_XM_API_TOKEN`, `QOIN_BROKER_XM_ACCOUNT_IDS`, `QOIN_BROKER_XM_BASE_URL`
- `QOIN_BROKER_FXPESA_API_TOKEN`, `QOIN_BROKER_FXPESA_ACCOUNT_IDS`, `QOIN_BROKER_FXPESA_BASE_URL`
- `QOIN_BROKER_FXTM_API_TOKEN`, `QOIN_BROKER_FXTM_ACCOUNT_IDS`, `QOIN_BROKER_FXTM_BASE_URL`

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
- `DELETE /v1/accounts/{account_id}/orders/{broker_order_id}`

Live order routing remains globally disabled in Qoin. The bridge's presence is not
proof of broker API approval, Kenyan regulatory eligibility, or a KSh 200 minimum.
Instrument volume, margin, fees and stop distances are checked per account.


## Connect the bridge to Qoin

For an HFM test account, the bridge host must have `QOIN_MT5_ACCOUNT_MAP={"hfm":["123456789"]}` and a random `QOIN_MT5_BRIDGE_TOKEN`. In the Qoin Render `qoin-axum` service, set:

- `QOIN_BROKER_HFM_API_TOKEN`: the exact same bridge token
- `QOIN_BROKER_HFM_ACCOUNT_IDS`: `123456789`
- `QOIN_BROKER_HFM_BASE_URL`: the bridge's public HTTPS origin

Repeat with `XM`, `FXPESA`, or `FXTM` and their corresponding `QOIN_BROKER_<ID>_...` settings. The MT5 terminal must be logged into that exact broker account. The current Qoin environment supports one bridge URL/token per provider, so run one isolated bridge service per provider/account. Do not expose the bridge over plain HTTP to the public internet.


## Market data and backtesting

The bridge exposes top-20 market depth when the connected broker/instrument supports MT5 MarketBook. A broker may return `supported=false`; Qoin then keeps the actual bid/ask quote and leaves depth metrics unavailable. Historical tick reads are bounded to seven days and 5,000 rows per call. Use the Qoin operator endpoint `POST /api/v1/market-data/backfill/mt5-ticks` with the Qoin ledger maintenance token to import the selected broker/account/symbol range into the isolated historical event collection. Larger ranges must be split. The returned provider volume is not guaranteed to be centralized traded volume.
