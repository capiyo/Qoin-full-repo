# Funspot broker provider scope and implementation status

Updated: 2026-12-17

## Current implementation status (authoritative after MT5 removal)

The Windows MT5 terminal bridge has been removed from the active codebase, runtime, routes, worker startup, and backtest-session dispatch. No broker requires a Windows VPS as part of Funspot's normal runtime. Historical MT5 sections below are archival notes and do not describe current code.

- **Exness:** native signed Trader API client and account-scoped encrypted credential flow exist. Native order-open, close, and active-order amendment HTTP methods exist, and transaction events are persisted. However, there is no registered generic BrokerAdapter for Exness yet; the account diagnostics endpoint correctly reports execution_adapter_available=false. Do not enable live execution through the generic order gateway.
- **IG:** native OAuth/session, account authorization, instrument discovery, quote snapshots and Lightstreamer quote streaming exist. Account valuation, margin, submit, order status, cancellation, position inventory and protection methods are not complete; the adapter returns Unsupported for execution.
- **cTrader:** OAuth/token and account/instrument/quote adapter foundation exists. Generic order submission and cancellation currently return Unsupported; it is not a live execution connection.
- **Binance Spot:** native market-data adapter only; generic live execution is not complete.
- **OANDA and other listed brokers:** catalogue/scaffold entries only unless explicitly confirmed by a concrete registered adapter and implemented capability methods. No direct execution API should be advertised as connected merely because a broker is listed.
- **Backtesting:** replay and state-paced engines consume normalized historical event datasets and do not call the broker execution registry. The retired MT5 session provider has been removed. Broker execution connections are not a prerequisite for backtesting.

Live order dispatch remains fail-closed. Tests and verification must use mocks or provider demo/sandbox environments only; never submit real-money orders during tests.

Source of truth: `backend/rust-axum/src/broker_catalogue.rs`, `broker_adapter_skeleton.rs`, `broker_contract.rs`, `broker_env.rs`, and `backend/config/brokers.json` (selection-policy reference).

## Selected provider scope

The public execution catalogue currently contains 32 exchange and FX/CFD provider IDs. The separate Kenya-first broker configuration contains 18 legal-entity/provider entries; these lists are not interchangeable. Runtime execution adapters currently cover Exness plus eleven MT5 bridge IDs: HFM, XM, FXPesa, FXTM, Pepperstone, IC Markets, Windsor, INGOT Kenya, Admirals, FP Markets and AvaTrade Kenya, subject to account-specific conformance and configuration. The runtime registers the native Exness execution adapter and can register shared MT5 bridge adapters for the eleven supported MT5 providers when configured. Registration alone does not establish production readiness for a specific account or instrument.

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
| 23 | Exness | FX/CFD | Native signed account/data integration and limited market-open execution adapter; close/cancel unsupported |
| 24 | FXPesa | FX/CFD | Shared MT5 bridge adapter; account setup required |
| 25 | FXTM | FX/CFD | Shared MT5 bridge adapter; account setup required |

The directory is a provider-selection catalogue, not proof that an account is eligible, connected, or executable. Kenya eligibility and the actual contracting legal entity must be checked for each user and provider.

## What is implemented

- A broker-neutral Rust contract covers normalized instruments, account details, capabilities, quotes, margin preflight, normalized orders, protective-stop requirements, client-order lookup, status, cancellation, execution reports, position inventory, position closes and protective amendments.
- A runtime broker registry exists. HFM, XM, FXPesa, FXTM, Pepperstone, IC Markets, Windsor, INGOT Kenya, Admirals, FP Markets and AvaTrade Kenya register their shared MT5 bridge adapter only when a valid bridge URL, bearer token and account allowlist are configured. The registry remains without those MT5 adapters when bridge configuration is absent.
- The runtime registers `ExnessBrokerAdapter` against owner-scoped encrypted Exness credentials. The adapter supports opening market positions with native attached stop-loss and provider-operation reconciliation; pending orders, cancellation and position closes remain unsupported.
- Thirty-two provider IDs are represented by the public catalogue/scaffold directory. The eleven MT5 providers use `broker_mt5_bridge.rs`; remaining providers are fail-closed scaffolds unless a concrete adapter is separately implemented and registered.
- `broker_catalogue.rs` exposes provider discovery metadata. Its `execution_ready=false` value is a conservative catalogue default, not a statement that the runtime has no execution adapters; actual readiness must be evaluated per provider, owner, account and instrument.
- `broker_env.rs` reads deployment-level bridge credentials only from backend environment secrets, zeroizes secret buffers on drop and validates HTTPS base URLs. Exness connection credentials use an owner-scoped encrypted credential flow.
- The MT5 bridge still relies on operator-provisioned bridge endpoints/tokens and account allowlists. The current deployment topology is one terminal/bridge instance per broker account, not a general multi-tenant bridge fleet.

## Explicitly not implemented or not verified

- The eleven MT5 adapters register only when their bridge URL, bearer token and account allowlist are configured; the default registry can therefore lack those providers in an unconfigured deployment.
- The Exness adapter is registered, but its current order-operation scope is limited to opening market positions with attached native stop-loss and reconciling provider operations. Pending orders, cancellation, partial closes and position-close controls are not implemented.
- The MT5 bridge supports its declared account, instrument, quote, margin, submit, lookup, status, cancellation, execution-report, position-inventory, position-close and protective-amendment operations. Account-specific sandbox/live conformance and exact broker terminal configuration still require verification. Pending-order entry-price amendments and protective-level amendments are supported; quantity amendments and stop-limit orders remain unsupported.
- A general multi-tenant MT5 bridge fleet, per-user MT5 credential onboarding and automated account discovery across arbitrary end-user terminals are not implemented.
- The Qoin M-Pesa deposit/withdrawal integration is not a broker deposit rail. The live order handler requires a confirmed `broker_funding_transfers` record, but the Qoin-wallet-to-broker deposit workflow that creates and reconciles that record is not complete. Exness internal transfers are Exness-account-to-Exness-account only.
- Remaining provider IDs are fail-closed scaffolds, not working execution adapters.
- Sandbox/production entitlements, fees, minimum sizes, margin rules, legal entity and Kenya account eligibility have not been verified for every provider/account.
- Full-money automated trading is the product requirement; current live availability is provider/account/funding-gate dependent and must not be represented as universally ready.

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
| `exness` | Exness | Native signed REST + WebSocket Trader API | Registered execution adapter; market opens with attached stop-loss and operation reconciliation; close/cancel scope incomplete |
| `fxpesa` | FXPesa / EGM Securities | Shared authenticated MT5 terminal bridge | Adapter implemented; account setup required |
| `fxtm` | FXTM | Shared authenticated MT5 terminal bridge | Adapter implemented; account setup and entity entitlement verification required |

Official integration references: Exness Trader API [getting started](https://www.exness-api.com/trading/get-started), [authentication and host setup](https://www.exness-api.com/authentication/api-key-and-host-setup), FXPesa [platforms](https://www.fxpesa.com/ke-en/platforms/), HFM [platform comparison](https://www.hfm.com/int/en/platforms/trading-platforms-comparison), and XM [platforms](https://www.xm.com/platforms).

**Neutral adapter policy:** HFM, XM, FXPesa and FXTM share one Qoin `BrokerAdapter` implementation backed by an authenticated MT5 terminal bridge. Exness is a separate native market-data client, not an execution adapter. Provider-specific signing, terminal transport, symbol mapping, lot sizing, margin, attached stop semantics and idempotency remain behind the shared boundary. MT5 use requires an eligible account and broker permission; a platform login or affiliate API must never be mistaken for a public trading API.

The eleven MT5 adapters register only when their bridge secrets and account allowlists are configured. Exness is registered as an execution adapter with limited supported order semantics. Catalogue `execution_ready=false` remains a conservative static default; runtime readiness must be evaluated against actual account, instrument, credentials, funding confirmation, release control and adapter capabilities.


## Implemented connector foundation (2026-12-01)

### Exness native Trader API

Qoin now contains a native Exness API client implementing the documented Ed25519 signed GET protocol, DNS-widget Gateway → account Access Point discovery, account details, instrument discovery/conditions, trading-state snapshot, candle history, and the dedicated ticks WebSocket. The API is exposed to authenticated, account-owner-scoped Qoin sessions:

- `GET /internal/brokers/exness/connection?account_id=...`
- `GET /internal/brokers/exness/instrument?account_id=...&instrument=EURUSD`
- `GET /internal/brokers/exness/candles?account_id=...&instrument=...&timeframe=M15&from=...&to=...&price_type=both`

The Exness stream worker is opt-in via `QOIN_EXNESS_STREAM_ENABLED=true`. It discovers the account's instruments and ingests bid/ask book events with venue `exness` and Qoin symbol suffix `_EXNESS`. It reconnects with bounded exponential backoff. Candle history is returned separately as historical-only data; it does not rewrite live state.

Required server-side settings: `QOIN_BROKER_EXNESS_API_KEY`, `QOIN_BROKER_EXNESS_API_SECRET` (Exness-generated 128-character hex private key or unencrypted PKCS#8 PEM for a self-generated Ed25519 key), `QOIN_BROKER_EXNESS_ACCOUNT_IDS`, and `QOIN_BROKER_EXNESS_BASE_URL` (Gateway host copied from the Exness Key Management DNS widget, not a guessed static host). The live execution adapter requires API key scopes that permit account reads and trading operations; a read-only key cannot be used for live order submission. Keys can be restricted by source IP, so allowlist the deployed backend's stable egress IP if IP restrictions are enabled. Exness API access is limited to eligible Exness Terminal accounts; standard MT4/MT5 accounts are not interchangeable with API accounts. The current Exness API does not support stock or index instruments, and standard MT4/MT5 accounts cannot connect to this API. The implemented adapter currently opens market positions with an attached native stop-loss and reconciles provider operations; pending orders, cancellation, partial closes and position closes remain unsupported.

### MT5 bridge adapters

HFM, XM, FXPesa and FXTM now share a Rust `Mt5BridgeAdapter` implementing the common account, instrument, quote, margin, order, order lookup, status and cancellation contract. The companion `backend/mt5-bridge` Python service uses the official MetaTrader5 terminal integration on a Windows host. It is localhost-only by default, requires a 32+ character bearer token, requires TLS for non-loopback binding, verifies the active terminal login against a broker/account allowlist, and stores a SQLite idempotency journal. Unknown submission outcomes are reconciled and never blindly resubmitted.

Configure each provider's `QOIN_BROKER_{HFM|XM|FXPESA|FXTM}_API_TOKEN`, `_ACCOUNT_IDS`, and `_BASE_URL` secrets on Render. Adapters register only when token, account allowlist and bridge URL are present. Use one MT5 terminal/bridge instance per active broker account; MT5's Python integration controls the terminal's currently logged-in account and must not be treated as multi-account multiplexing. The current Qoin environment registry exposes one bridge URL/token pair per provider, so this is an integration/test-account deployment, not yet a multi-tenant bridge fleet for many separate users at the same broker. Each account must be explicitly allowlisted and operator-provisioned. A per-user bridge fleet/router is a separate scale-out task. The authenticated account diagnostics, instrument discovery and historical candles are available at `/internal/brokers/mt5/connection`, `/internal/brokers/mt5/instruments`, and `/internal/brokers/mt5/candles`.

Live order dispatch remains gated by release approval, account ownership, confirmed broker funding, current provider data, risk preflight and the operator kill switch. The four bridge adapters are technical execution routes, not confirmation of each broker's retail API entitlement, contract terms, Kenyan account eligibility, or KSh 200 funding/minimum-order suitability. Those are checked account by account. The bridge supports position-ticket-based full/partial closes and authoritative order execution reports for fill reconciliation. Stop-limit orders, general pending-order price/quantity amendments, broker funding transfers and a multi-tenant bridge fleet remain unsupported; unsupported operations fail closed.


## KSh 200 onboarding target

The broker directory now exposes `published_minimum_deposit` and `kes_200_funding_status` metadata for the five Kenya-first providers. These are indicative published account minima, not verified M-Pesa deposit minima or minimum executable order sizes. HFM remains payment-rail-unconfirmed; XM, Exness, FXPesa and FXTM are currently above the KSh 200 target based on the indicative USD minima. Qoin must keep KSh 200 as its own onboarding target but must not claim that a broker accepts a KSh 200 deposit until the exact Kenya entity, payment method, deposit minimum, symbol lot minimum, margin, spread and fees have been verified.


## Historical data boundary

Exness and MT5 expose account-scoped historical OHLC candle endpoints through the new connector routes. These routes return provider data; they do not yet import candle bars into Qoin's immutable dataset manifests or the event collection consumed by `run_backtest`. The existing replay path consumes normalized event records. A separate candle importer and candle-aware execution model are still required before these provider histories can be called backtest-ready. In particular, MT5 `tick_volume` and OTC candle volume are not order-book depth; they must not be silently treated as executable liquidity. Live ticks/quotes are ingested independently into the normalized live event path.


## Full-money product requirement and funding gap

Funspot's intended product is automated real-money trading. Paper sessions are optional research tools, not the product's permanent operating mode.

The current live-order handler checks for a MongoDB `broker_funding_transfers` record scoped to the authenticated owner, broker and account, with `source: "qoin_wallet"`, `status: "confirmed"`, `broker_balance_verified: true` and `reconciled: true`. The M-Pesa wallet deposit and withdrawal routes do not constitute this broker-funding workflow. The Exness internal-transfer API moves money between eligible Exness accounts and cannot be represented as a Qoin-wallet deposit.

The remaining funding implementation must provide a real provider-supported deposit/payout rail, durable idempotent transfer intent, wallet reservation/debit, provider status callbacks or polling, destination broker-balance verification and reconciliation. Do not manufacture confirmation records. Until this is implemented for a provider/account, the live order path correctly rejects trading for lack of confirmed broker funds.

The product must not be described as "paper-only". Report readiness at the actual level: provider adapter, account, instrument, funding rail and supported order operation.
