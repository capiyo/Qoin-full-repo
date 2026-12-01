# Qoin broker provider scope and implementation status

Updated: 2026-12-01  
Source of truth: `backend/rust-axum/src/broker_catalogue.rs`, `broker_adapter_skeleton.rs`, `broker_contract.rs`, `broker_env.rs`, and `backend/config/brokers.json` (selection-policy reference).

## Selected provider scope

The original integration scope comprised ten crypto venues and ten FX/CFD brokers. The 2026-12-01 Kenya-first extension adds HFM, XM, Exness, FXPesa and FXTM (25 total). Four now have a shared MT5 bridge adapter; Exness has a native read-only account/market-data connector. No provider is live-execution-ready.

| # | Provider | Market group | Current adapter status |
|---:|---|---|---|
| 1 | Binance USD-M | Crypto | Scaffold only |
| 2 | Coinbase Advanced Trade | Crypto | Scaffold only |
| 3 | Kraken Spot | Crypto | Scaffold only |
| 4 | Bybit | Crypto | Scaffold only |
| 5 | OKX | Crypto | Scaffold only |
| 6 | Bitget | Crypto | Scaffold only |
| 7 | Gate.io | Crypto | Scaffold only |
| 8 | KuCoin | Crypto | Scaffold only |
| 9 | Deribit | Crypto derivatives | Scaffold only |
| 10 | Hyperliquid | Crypto perpetuals | Scaffold only |
| 11 | OANDA | FX/CFD | Scaffold only |
| 12 | IG | FX/CFD | Scaffold only |
| 13 | FXCM | FX/CFD | Scaffold only |
| 14 | Capital.com | FX/CFD | Scaffold only |
| 15 | Deriv | FX/CFD | Scaffold only |
| 16 | XTB | FX/CFD | Scaffold only |
| 17 | Pepperstone | FX/CFD | Scaffold only |
| 18 | IC Markets | FX/CFD | Scaffold only |
| 19 | FOREX.com | FX/CFD | Scaffold only |
| 20 | CMC Markets | FX/CFD | Scaffold only |
| 21 | HFM | FX/CFD | Shared MT5 bridge adapter; account setup required |
| 22 | XM | FX/CFD | Shared MT5 bridge adapter; account setup required |
| 23 | Exness | FX/CFD | Native signed account, historical candle and live tick data; execution disabled |
| 24 | FXPesa | FX/CFD | Shared MT5 bridge adapter; account setup required |
| 25 | FXTM | FX/CFD | Shared MT5 bridge adapter; account setup required |

The directory is a provider-selection catalogue, not proof that an account is eligible, connected, or executable. Kenya eligibility and the actual contracting legal entity must be checked for each user and provider.

## What is implemented

- A broker-neutral Rust contract covers normalized instruments, account details, capabilities, quotes, margin preflight, normalized orders, protective-stop requirements, client-order lookup, status and cancellation.
- A runtime broker registry exists. HFM, XM, FXPesa and FXTM register their shared MT5 bridge adapter only when a valid bridge URL, bearer token and account allowlist are configured. The default registry remains empty when no bridge is configured.
- Twenty-five provider IDs are represented by the catalogue/scaffold directory. The four MT5 providers use `broker_mt5_bridge.rs` rather than the fail-closed per-provider skeletons. Exness market data uses `exness_api.rs`; it is intentionally not registered as an execution adapter.
- `broker_catalogue.rs` lists all twenty-five providers and official documentation links, marks them selectable for connection preference only, and hard-codes `execution_ready=false`.
- `broker_env.rs` reads optional provider credentials only from deployment environment secrets, zeroizes secret buffers on drop, validates optional HTTPS base URLs, and never returns credentials or account identifiers from public status.
- No per-user broker credential vault or user credential-entry flow is currently implemented. The MT5 bridge and Exness client use operator-provisioned deployment secrets plus an explicit broker-account allowlist. `broker_accounts` records map a Qoin owner to an account reference; they do not contain broker passwords or API secrets.

## Explicitly not implemented or not verified

- The runtime registry is empty by default. Four MT5 adapters register only when their provider bridge URL, bearer token and account allowlist are configured. Exness remains a read-only market-data connector.
- The remaining provider IDs are fail-closed scaffolds, not working HTTP/WebSocket adapters. HFM, XM, FXPesa and FXTM use the shared MT5 adapter; Exness uses its native data client.
- Per-user encrypted credential onboarding, rotation and revocation are not implemented. The current connector deployment is operator-configured and supports one bridge URL/token per provider.
- Account discovery, account selection, instrument discovery, provider capability negotiation, live quote retrieval, real order submission, cancellation, status polling, execution retrieval and reconciliation are not complete for the remaining scaffolded providers.
- `broker_env.rs` deployment credentials are not a substitute for per-user credential onboarding.
- The separate operator-provisioned `broker_accounts` collection remains an allowlist for deployment-configured accounts; it is not automatic broker account discovery.
- Sandbox credentials, production credentials, rate-limit entitlements, fees, minimum sizes, margin rules, legal entity and Kenya account eligibility have not been verified for every provider.
- No provider is execution-ready. Live-money execution remains disabled by code policy.

## Market data is a separate integration surface

The market-data ingestion adapters are separate from broker account/execution adapters. The current code documents:
- Binance USD-M public market stream and REST polling.
- Coinbase Advanced Trade public trade stream.
- Kraken Spot public trade stream.
- Finnhub authenticated feed for entitled equity/FX/index/commodity data.

A working public market-data feed does not imply that Qoin can authenticate a user's broker account or submit orders through that provider.

## Credential key configuration and rotation

Set `QOIN_CREDENTIAL_ENCRYPTION_KEY` to a base64-encoded 32-byte random key in the deployment secret manager and set `QOIN_CREDENTIAL_ENCRYPTION_KEY_ID` to a stable identifier. Never commit the key or put it in frontend/mobile configuration.

During rotation:
1. Deploy the new active key and include old keys in `QOIN_CREDENTIAL_ENCRYPTION_PREVIOUS_KEYS` as a JSON object mapping key IDs to base64 keys.
2. Re-encrypt stored envelopes using the active key.
3. Verify no stored envelope references the old key.
4. Remove the old key only after backup/restore and rollback windows have expired.

If the active key is absent, credential-connection writes fail closed. If a previous key is unavailable, decryption of an envelope using that key fails closed.

## Completion gate for each provider

A provider may only move from scaffold to registered after all of the following exist and pass tests:

1. Official API documentation and correct legal entity/region are recorded.
2. Authentication and credential lifecycle are implemented without logging secrets.
3. Account discovery and explicit account selection are ownership-scoped.
4. Instrument specifications, precision, minimums, fees, margin and supported order types are retrieved from the provider.
5. Quotes and historical market data have source timestamps, freshness checks and provenance.
6. Submit, idempotent client-order lookup, status, cancellation and execution retrieval are implemented.
7. Protective exits and required order semantics are proven by sandbox contract tests.
8. Reconciliation and restart recovery are tested against recorded/sandbox fixtures.
9. Rate limits, retry/backoff and unknown-submit-outcome behavior are verified.
10. The adapter is registered only after its capability report is truthful and all safety tests pass.

Until that gate passes, the adapter must remain unregistered and all order paths must reject it.


## Kenya-first broker integrations (2026-12-01)

The following providers are included in the neutral Qoin provider architecture:

| Provider ID | Provider | Integration route | Current state |
|---|---|---|---|
| `hfm` | HFM | Shared authenticated MT5 terminal bridge | Adapter implemented; account setup required |
| `xm` | XM | Shared authenticated MT5 terminal bridge; XM partner API is not order execution | Adapter implemented; account setup required |
| `exness` | Exness | Native signed REST + WebSocket Trader API | Read-only account, instrument, candle and tick data implemented; orders disabled |
| `fxpesa` | FXPesa / EGM Securities | Shared authenticated MT5 terminal bridge | Adapter implemented; account setup required |
| `fxtm` | FXTM | MT4/MT5 integration route; direct API availability must be confirmed for the contracting entity | Scaffold only |

Official integration references: Exness Trader API [getting started](https://www.exness-api.com/trading/get-started), [authentication and host setup](https://www.exness-api.com/authentication/api-key-and-host-setup), FXPesa [platforms](https://www.fxpesa.com/ke-en/platforms/), HFM [platform comparison](https://www.hfm.com/int/en/platforms/trading-platforms-comparison), and XM [platforms](https://www.xm.com/platforms).

**Neutral adapter policy:** HFM, XM, FXPesa and FXTM share one Qoin `BrokerAdapter` implementation backed by an authenticated MT5 terminal bridge. Exness is a separate native market-data client, not an execution adapter. Provider-specific signing, terminal transport, symbol mapping, lot sizing, margin, attached stop semantics and idempotency remain behind the shared boundary. MT5 use requires an eligible account and broker permission; a platform login or affiliate API must never be mistaken for a public trading API.

The four MT5 adapters register only when their bridge secrets and account allowlists are configured. Exness is a data connector only. Every catalogue item remains `execution_ready=false`; no live orders are enabled.


## Implemented connector foundation (2026-12-01)

### Exness native Trader API

Qoin now contains a native Exness API client implementing the documented Ed25519 signed GET protocol, DNS-widget Gateway → account Access Point discovery, account details, instrument discovery/conditions, trading-state snapshot, candle history, and the dedicated ticks WebSocket. The API is exposed to authenticated, account-owner-scoped Qoin sessions:

- `GET /internal/brokers/exness/connection?account_id=...`
- `GET /internal/brokers/exness/instrument?account_id=...&instrument=EURUSD`
- `GET /internal/brokers/exness/candles?account_id=...&instrument=...&timeframe=M15&from=...&to=...&price_type=both`

The Exness stream worker is opt-in via `QOIN_EXNESS_STREAM_ENABLED=true`. It discovers the account's instruments and ingests bid/ask book events with venue `exness` and Qoin symbol suffix `_EXNESS`. It reconnects with bounded exponential backoff. Candle history is returned separately as historical-only data; it does not rewrite live state.

Required server-side settings: `QOIN_BROKER_EXNESS_API_KEY`, `QOIN_BROKER_EXNESS_API_SECRET` (Exness-generated 128-character hex private key or unencrypted PKCS#8 PEM for a self-generated Ed25519 key), `QOIN_BROKER_EXNESS_ACCOUNT_IDS`, and `QOIN_BROKER_EXNESS_BASE_URL` (Gateway host copied from the Exness Key Management DNS widget, not a guessed static host). Use the API key's **Read-only** scope for this data connector; Exness documents this scope for up to ten accounts, while Full Access is limited to one account. Keys can be restricted by source IP, so allowlist the deployed backend's stable egress IP if IP restrictions are enabled. Exness API access is limited to eligible Exness Terminal accounts; standard MT4/MT5 accounts are not interchangeable with API accounts. The current Exness API does not support stock or index instruments, and standard MT4/MT5 accounts cannot connect to this API. Qoin does not place Exness orders yet.

### MT5 bridge adapters

HFM, XM, FXPesa and FXTM now share a Rust `Mt5BridgeAdapter` implementing the common account, instrument, quote, margin, order, order lookup, status and cancellation contract. The companion `backend/mt5-bridge` Python service uses the official MetaTrader5 terminal integration on a Windows host. It is localhost-only by default, requires a 32+ character bearer token, requires TLS for non-loopback binding, verifies the active terminal login against a broker/account allowlist, and stores a SQLite idempotency journal. Unknown submission outcomes are reconciled and never blindly resubmitted.

Configure each provider's `QOIN_BROKER_{HFM|XM|FXPESA|FXTM}_API_TOKEN`, `_ACCOUNT_IDS`, and `_BASE_URL` secrets on Render. Adapters register only when token, account allowlist and bridge URL are present. Use one MT5 terminal/bridge instance per active broker account; MT5's Python integration controls the terminal's currently logged-in account and must not be treated as multi-account multiplexing. The current Qoin environment registry exposes one bridge URL/token pair per provider, so this is an integration/test-account deployment, not yet a multi-tenant bridge fleet for many separate users at the same broker. Each account must be explicitly allowlisted and operator-provisioned. A per-user bridge fleet/router is a separate scale-out task. The authenticated account diagnostics, instrument discovery and historical candles are available at `/internal/brokers/mt5/connection`, `/internal/brokers/mt5/instruments`, and `/internal/brokers/mt5/candles`.

Live order dispatch remains globally disabled. The four bridge adapters are a technical execution route, not confirmation of each broker's retail API entitlement, contract terms, Kenyan account eligibility, or KSh 200 funding/minimum-order suitability. Those are checked account by account. The bridge does not yet implement stop-limit orders, reduce-only closes requiring a position ticket, or streaming execution reports; unsupported operations fail closed.


## KSh 200 onboarding target

The broker directory now exposes `published_minimum_deposit` and `kes_200_funding_status` metadata for the five Kenya-first providers. These are indicative published account minima, not verified M-Pesa deposit minima or minimum executable order sizes. HFM remains payment-rail-unconfirmed; XM, Exness, FXPesa and FXTM are currently above the KSh 200 target based on the indicative USD minima. Qoin must keep KSh 200 as its own onboarding target but must not claim that a broker accepts a KSh 200 deposit until the exact Kenya entity, payment method, deposit minimum, symbol lot minimum, margin, spread and fees have been verified.


## Historical data boundary

Exness and MT5 expose account-scoped historical OHLC candle endpoints through the new connector routes. These routes return provider data; they do not yet import candle bars into Qoin's immutable dataset manifests or the event collection consumed by `run_backtest`. The existing replay path consumes normalized event records. A separate candle importer and candle-aware execution model are still required before these provider histories can be called backtest-ready. In particular, MT5 `tick_volume` and OTC candle volume are not order-book depth; they must not be silently treated as executable liquidity. Live ticks/quotes are ingested independently into the normalized live event path.
