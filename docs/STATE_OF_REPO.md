# State of repository

Audit date: 2026-11-28  
Authoritative branch: `master`

## Architecture

Qoin is a multi-client, multi-asset research and decision platform. Finance is the first implemented vertical. The current architecture is:

- Rust/Axum owns market-event validation, state reconstruction, vector decisions, set-ledger operations, research APIs, identity enforcement for personalized/private routes, and broker execution contracts.
- C++/Drogon is the public HTTP/WebSocket gateway. It proxies approved public-facing API operations; it is not a second decision engine.
- MongoDB persists raw observations, derived state, decisions, ledgers, user-scoped records, order intents, and operator controls.
- React web, Expo/React Native mobile, and Tauri desktop clients share TypeScript contracts through `@qoin/core`.
- Python contains reference/research tooling and tests; it is not an authoritative runtime decision service.

## Implemented source areas on master

- Deterministic Version 1 vector engine with causal event processing, feature calculations, decision diagnostics, and research signal output.
- Version 2 set-theoretic attention and relationship-ledger implementation, including set/measure and temporal relation operations.
- Shared market-vector-space contracts and attribution primitives used to express vector effects and set-measure contributions without presenting them as causal probabilities.
- Multi-horizon research evaluation with independent horizon inputs and explicit separation from order authority.
- Historical event replay/backtesting with venue isolation, deterministic event ordering, execution-cost assumptions, and documented simulation limitations.
- Market data ingestion and provider status for the configured public feeds. Provider coverage, credentials, entitlement and freshness remain provider-specific.
- Firebase Authentication integration, server-side Firebase ID-token verification, UID-scoped profile and broker-account operations, and Firestore/Storage rules for client-owned data.
- Server-side broker environment loading. Broker secrets are deployment environment values and are not accepted from the browser or serialized into API responses.
- Broker-neutral order, account, instrument, capability, risk-preflight, receipt, execution-lifecycle, allocation and reconciliation contracts.
- Broker catalogue and adapter scaffolding. The catalogue is not proof that a provider is executable.
- Web, mobile and desktop application shells, Archive/Explore, instrument mechanics, vector inspection, market notifications, and shared API contracts.
- Authenticated user-authored investment intentions (goal, base currency, monthly contribution, optional target and horizon), persisted under Firebase UID ownership and explicitly isolated from allocation, advice and transaction execution.
- CI workflows for Rust, gateway, web, mobile, desktop, and Axum–Drogon–MongoDB integration.


## Historical backtesting provider status (2026-12-19)

The historical provider catalogue is authoritative for advertised replay capability. The provider-neutral public request is `POST /api/v1/backtest/run`; the C++/Drogon gateway forwards it to the private Axum route, which validates the provider before dispatch. Synchronous requests and autonomous backtest sessions share the same provider dispatcher.

| Provider | Historical source | Replay classification | Live execution |
|---|---|---|---|
| Exness | Provider candle history | Proxy observations | Not implied by history support |
| Binance USD-M | Aggregate trades plus auxiliary derivatives observations | Trade-level stream | Separate execution readiness gate |
| Binance Spot | Aggregate trades | Trade-level stream | Separate execution readiness gate |
| Binance COIN-M | Inverse-contract aggregate trades | Trade-level stream | Separate execution readiness gate |
| Alpaca | Paginated five-minute stock OHLCV bars | Proxy observations | Not enabled by historical support |

Alpaca history uses server-side `ALPACA_API_KEY_ID` / `ALPACA_API_SECRET_KEY` credentials (legacy aliases are accepted), a configurable supported data feed, bounded pagination and response sizes, and a one-hour pre-range warmup. Bar observations are timestamped at bar close, not bar open. The replay does not infer aggressor side, bid/ask, order-book depth or intrabar price paths from OHLCV. Its five-minute volume is only a participation-cap proxy for simulated execution.

Raw provider history is streamed for the replay and is not written to MongoDB as a tick/bar warehouse. Compact run metadata and simulated fills use the existing bounded/idempotent backtest persistence path when persistence is enabled. All historical replay and autonomous sessions are research/simulation only: `orders_submitted=false`; no provider live-order adapter is resolved by backtesting.

The web client has a Stocks-only Alpaca adapter and sends provider-neutral requests through the shared API transport. The provider catalogue continues to report live readiness separately from historical support. No build, test, lint or typecheck result is implied by this source update.

## Execution boundary and current safety state

The private Axum order and reconciliation routes exist in the source tree. They are not public Drogon routes. The order handler requires the execution token, a verified Firebase identity, an active UID-owned broker-account mapping, backend authorization for the selected account, a healthy operator trading control, durable order-intent persistence, and the shared risk-checked broker contract.

The runtime initializes the broker registry empty. The named provider adapter scaffolds deliberately return unsupported results and are not registered as executable adapters. Therefore the presence of an order route or broker catalogue must not be represented as a working broker integration. No provider is currently verified as execution-ready, and order dispatch must remain unavailable/fail-closed until a real adapter is implemented, registered through an approved operator path, and passes provider-specific conformance and sandbox tests.

Qoin is a research platform. The operating-cycle and paper-session cores are now wired into the master runtime through authenticated Axum routes, Drogon gateway forwarding, shared TypeScript API contracts, and web/mobile controls. Cycle configuration, per-user paper-session state, Mirror decisions, trade records, and archived runs persist in MongoDB under Firebase UID ownership; state is restored lazily after restart. Accepted market events feed the user's configured paper ledger during the paper-session phase using the authoritative V1 vector signal and observed bid/ask plus configured fees/slippage. This is simulation only: no broker orders are sent and live execution remains disabled. Exact-head compilation, UI checks, duplicate-delivery recovery across partial writes, and full restart/replay acceptance still require verification; do not describe Qoin as production-ready.

## Retired components

JEPA is retired. The active master tree does not contain the former Axum JEPA module or Python JEPA sidecar. Do not restore JEPA from historical branches. Version 2 means set-theoretic attention and the relationship/evidence ledger.

## Verification and operational limitations

The repository contains CI workflows and historical green CI records, but those records do not prove that the current `master` head is green. Verify every required workflow against the exact commit being released. No local build or runtime test is claimed by this document update.

Remaining release gates include:

- Real provider-specific market-data coverage, history/backfill quality, symbol/venue mapping, freshness monitoring, and provider failover.
- Independent chronological and out-of-sample research evaluation, robust portfolio accounting, cross-asset exposure controls, and reproducible datasets.
- Concrete broker adapters, account permission validation, provider conformance/sandbox testing, credential rotation, and operator provisioning.
- Idempotent paper-session processing across duplicate delivery and partial-write/crash windows, replay reconciliation, and exact-head web/mobile/backend acceptance before paper execution can be considered release-ready.
- Durable reconciliation automation, partial-failure recovery, cancellation/amendment handling, and independently reviewed portfolio-level execution risk.
- Firebase revocation/authorization operations, payment and entitlement reconciliation where applicable, and security review of public ingress.
- Production hosting, secret management, TLS/DNS, monitoring, backups, disaster recovery, and desktop release verification.

## Branch policy

`master` is the sole authoritative development, integration, verification and release branch. Historical branches are read-only reference material. See [BRANCH_POLICY.md](BRANCH_POLICY.md).


## Terminal bridge removal

The shared terminal bridge integration has been removed. It required a separately hosted Windows terminal environment and is not part of the supported execution architecture. Provider integrations must use their own direct API implementation and pass adapter conformance tests. Current provider capabilities must be read from the Rust provider registry; catalogue presence does not imply historical or live readiness.

## Historical backtesting status (checklist implementation)
- Alpaca: Alpaca Market Data stock-bars REST source, five-minute split-adjusted OHLCV, IEX default feed, NYSE regular-session calendar (2015–2035) with DST and early closes. This is proxy observation data: no aggressor side, bid/ask, depth, queue position, or intrabar path.
- Exness: Exness candle-history endpoint, descriptor currently exposes Forex only. Candle-derived quote proxy; it does not provide trade-level aggressor flow, and broker rollover/session details are not fully modeled.
- Binance USD-M: Binance USD-M aggregate trades plus funding, mark-price and bounded recent open-interest history. Current simulator is cash-equivalent 1x; exchange leverage tiers, maintenance margin and liquidation are not modeled.
- Binance Spot: Binance Spot aggregate trades only; no perpetual funding, mark-price index, open interest or liquidation stream. The web provider status explicitly blocks selection pending the CryptoSpot decision profile.
- Binance COIN-M: Binance COIN-M inverse aggregate trades, funding, mark price, open interest and exchange contract metadata. Simulation uses verified quote face value and native lot step, settles in base margin coin, but does not reproduce exchange margin tiers or liquidation.
- Provider execution remains simulated only. Backtest output is not evidence or a guarantee of live profitability.


## Live execution implementation status (2026-12-19)

The existing owner-leased scanner worker has been extracted to `backend/rust-axum/src/scanner_worker.rs`. It is declared once in `main.rs`, started from the existing route startup, and reads the same owner-scoped state-paced decision collection as the dispatch core. It supports BUY/SELL opens and reduce-only CLOSE/reverse closes when the adapter advertises the required position capabilities. WAIT is never dispatched. The worker checks the scanner lease and both persisted kill switches plus the environment override immediately before dispatch. Unknown order outcomes remain reconciliation-only; the durable order ledger and deterministic decision/account client ID remain authoritative.

Global and owner-scoped kill switches are persisted in MongoDB and exposed through authenticated Axum routes and Drogon gateway proxies. `QOIN_LIVE_KILL_SWITCH_ENGAGED=true` forces the global switch engaged. Scanner state includes kill-switch state, lease health, last cycle, last decision and last order result. The Live Trading panel displays these states and account-level order history. The manual-only testnet/paper script is `scripts/live-e2e-testnet.sh`; it refuses CI and production environments and was not executed during this implementation.

### Planned live provider status

- **Binance USD-M (derivatives):** signed REST adapter is registered even when only owner-linked credentials are configured. Descriptor is live/live-ready. Dispatch resolves the linked account's encrypted API key/secret and testnet/mainnet selection into a scoped adapter; the stored environment is checked against the encrypted payload. Reduce-only closes and STOP_MARKET protection are implemented. If a stop is rejected and reconciled absent after an accepted entry, a deterministic reduce-only market close is sent and the entry is not retried.
- **Exness (forex):** owner-scoped signed API `BrokerAdapter` is registered. It loads encrypted per-user Ed25519 credentials, provides account/instrument snapshots and live quotes, opens market positions only with attached native stop-loss, closes full/partial positions, amends position protection, and reconciles operation/deal history. Pending-order placement/cancellation remain unsupported; incomplete provider snapshots fail closed.
- **Alpaca (stocks):** owner-scoped live adapter is registered for paper/live credentials. It supports long-only market entries with attached OTO stop-loss, full/partial long closes, stop amendments, cancellation, order/fill reconciliation and cost-basis realized PnL for Qoin-managed closes. Descriptor is live/live-ready for the supported long-only scope; external sell fills without a Qoin cost-basis journal, unsupported short positions and incomplete activity history fail closed.

Binance USD-M and Exness descriptors are live-ready, but real-money release remains gated by operator approval, confirmed broker funding, risk controls and kill switches. Alpaca has no live adapter. The provider-neutral descriptor-driven credential flow is implemented for Exness, Binance Spot and Binance USD-M; no credential form alone authorizes live execution.

### Remaining release work

The execution audit now records per-account status, skip reason, client/broker order IDs, fills, fees, timestamps and realized PnL when the provider's execution reports supply it. The later reconciliation path appends the reconciled fill/fee/PnL record without blocking dispatch. Full provider-wide realized-PnL coverage still depends on each adapter exposing authoritative realized economics.

The generic provider credential flow, complete Exness and Alpaca adapters, Binance USD-M account-scoped credentials/environment selection, provider-wide conformance suites, complete live-panel descriptor-driven credential UI, and repository-wide proof that all retired terminal references are absent are not complete. See `docs/LIVE_LEDGER.md` and `docs/LIVE_DECISIONS.md` for the item-by-item status.

The engine is unvalidated research and is not proven profitable. No build, test, lint, formatting or typecheck command was run for this work.
