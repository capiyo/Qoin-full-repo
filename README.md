# Qoin — Domain-Extensible Intelligence Platform

> **Product name:** Qoin  
> **Primary domain:** [qoin.co.ke](https://qoin.co.ke)  
> **Core engine:** Qoin (the underlying vector, attention and decision technology)  
> **Development branch policy:** `master` is the only authoritative branch. Do not create feature or integration branches. See [docs/BRANCH_POLICY.md](docs/BRANCH_POLICY.md).

Qoin is a multi-client, domain-extensible intelligence and decision platform powered by the Qoin vector engine. Finance is its first application vertical. The user-facing simulated research product is Poke: a server-side, live-market-data simulation mode. Real-money Live remains a separate explicitly authorized workflow. Deterministic event replay is internal debugging, recovery and parity infrastructure, not a user-facing Backtest product. A domain-neutral Rust crate defines entities, source-attributed observations, feature vectors and algorithm decisions.

## Mandatory product rule: real-money live trading

**Real-money live trading is a required, enableable production capability. Qoin must not be permanently disabled, paper-only, or architecturally limited to simulation.** All implementation, API, UI, deployment and provider work must preserve a real-money execution path.

This requirement does not mean bypassing readiness controls or submitting real orders during development and tests. Production dispatch is fail-closed by default and can be enabled for a specific user, broker account, instrument and operation only after:
- the user explicitly authenticates, connects the broker account and opts into live trading;
- the exact provider adapter and requested operation are implemented, configured and verified;
- Qoin wallet funding has cleared and the destination broker balance is independently confirmed and reconciled;
- fresh broker account, instrument, quote, margin and capability data pass shared risk checks;
- protective orders, durable idempotency, position management, reconciliation, audit logging and kill-switch controls are operational; and
- the required operator release authorization is present.

No catalogue entry, environment variable, mock adapter, generic bridge registration or scanner signal alone authorizes real-money dispatch. Never silently convert a paper session to live, route to a different broker, bypass account ownership or risk controls, or blindly retry an uncertain order. Tests and sandbox verification must never submit real-money orders. Do not require manual approval for every model decision/order after the user has explicitly authorized live automation under a configured policy.

See [docs/RISK_POLICY.md](docs/RISK_POLICY.md) and [docs/BROKER_NEUTRAL_EXECUTION.md](docs/BROKER_NEUTRAL_EXECUTION.md). Poke behavior and its current integration boundaries are documented in [docs/POKE.md](docs/POKE.md). These controls govern how live trading is enabled; they do not repeal the requirement to implement it.

## Financial-market scope: Qoin is not crypto-centered

**Qoin is a multi-market trading and decision platform. It is not a cryptocurrency platform, a crypto trading bot, or an architecture centered on Binance.** Forex, stocks/equities, derivatives and cryptocurrencies are all intended market classes within the same provider-independent engine. No single exchange, asset class or broker defines Qoin.

The market scope includes:

- **Forex:** major, minor and exotic currency pairs, including broker-quoted spot FX. The implemented provider path is Exness; Binance USD-M is a separate derivatives venue, and Alpaca supplies supported equity coverage. Other brokers remain catalogue-only until a native, verified adapter exists. Finnhub can provide supplemental coverage where the account has the required entitlement.
- **Stocks and equities:** individual listed shares and exchange-traded equity instruments. Finnhub is an existing adapter; broader exchange coverage requires appropriately licensed feeds and verified symbol entitlements.
- **Derivatives:** exchange-traded futures, options and other derivatives, as well as perpetual swaps. Contract identity, expiry, multiplier, tick size, settlement, margin, funding and other instrument-specific properties must be preserved. Binance USD-M is one existing crypto-derivatives feed; it does not define the derivatives scope.
- **Cryptocurrencies:** spot and derivatives markets from providers such as Binance, Coinbase and Kraken. These are provider integrations within the wider market system, not the platform's center.

The same Qoin decision engine can process instruments across these markets through normalized, source-attributed observations, while each instrument retains its own venue, asset class, contract metadata, data semantics and state. Market-specific validation, features, risk controls and backtesting rules must respect the differences between FX quotes, equity trades, futures contracts, options and crypto instruments. Data from different venues must not be blended as though it were interchangeable.

**Architecture-wide requirement:** adding or changing a market-data provider must not require making the core engine crypto-specific or exchange-specific. Provider adapters are replaceable; the market and instrument model remains multi-asset.

This scope statement describes the platform's intended architecture, not a claim that every market, instrument, provider, historical dataset or execution route is already connected or production-ready. Actual coverage is documented in [docs/MARKET_DATA_PROVIDERS.md](docs/MARKET_DATA_PROVIDERS.md), including implemented adapters, limitations, entitlements and integrations still to be built. A listed provider or asset class does not imply live access, licensed historical data, options-chain coverage or enabled order execution.

## Deployment

The platform is hosting-vendor-neutral. Docker Compose is the reproducible local deployment; `render.yaml` and [the optional Render guide](docs/RENDER_DEPLOYMENT.md) are one hosted example, not an architectural dependency.

## Repository structure

```text
Qoin-full-repo/
├── frontend/
│   ├── apps/
│   │   ├── web/                  # React + TypeScript + Vite
│   │   ├── mobile/               # Expo / React Native
│   │   └── desktop/              # Tauri 2 native shell
│   ├── packages/core/            # Shared TypeScript contracts and API client
│   └── archive/next-web/         # Preserved legacy app; not active
├── backend/
│   ├── rust-axum/
│   │   ├── src/                  # Finance application and provider adapters
│   │   └── crates/
│   │       ├── qoin-vector-engine/
│   │       ├── qoin-vector-motion/
│   │       └── qoin-domain-core/ # Domain-neutral contracts
│   ├── rust-axum-api/            # Separate compatibility/research API
│   ├── cpp-drogon/               # HTTP/WebSocket gateway
│   ├── config/
│   ├── research/
│   └── tests/
├── docker/                       # MongoDB initialization
├── shared/contracts/             # OpenAPI and event schemas
├── docs/
├── scripts/
├── .github/workflows/
├── Cargo.toml
├── package.json
└── docker-compose.yml             # MongoDB + private Axum + Drogon gateway
```

## Service boundaries

1. Web, mobile and desktop use shared TypeScript contracts and never implement authoritative trading decisions.
2. Rust/Axum owns the sole state-paced live-event pipeline, bounded rolling state, window decisions, risk gating and checkpoint recovery. The shared `POST /v1/signal` remains a research-only endpoint; the seven-force vector engine is the state-paced signal primitive.
3. C++/Drogon is the public HTTP/WebSocket gateway. It forwards approved authenticated application, Poke and internal deterministic replay operations; provider ingestion remains internal.
4. The state-paced engine is the only active live-event decision pipeline. It maintains bounded in-memory rolling state, 5-minute summaries and a 12-window ring, then checkpoints compact resumable state. The seven-force vector engine is its signal primitive, not a parallel live ingestion path.
5. MongoDB stores durable application/financial records and compact engine state, including owner-scoped Poke session checkpoints, simulated decisions/trades and final session snapshots. Live market events are not appended to MongoDB; legacy market-state, market-vector, trade-decision and set-relation-ledger writes remain retired.
6. Historical datasets and detailed deterministic replay artifacts belong in bounded internal research archives, not the Poke session ledger. The state-paced historical replay adapter is read-only against already-preserved, explicitly historical records; it never ingests or duplicates raw history. Replay is for debugging, recovery and parity only; it cannot validate a Poke edge.
7. Adaptive set-theoretic learning is an optional checkpointed shadow state. It does not write a separate relationship/evidence ledger or override the state-paced decision and risk boundary.

The Qoin vector engine is the reusable algorithmic core beneath the Qoin trading product. The separate `backend/rust-axum-api` remains a compatibility/research reference; the deployed Compose stack uses the primary Axum service for both event-flow APIs and the shared vector-engine signal endpoint.

## Financial-market coverage

Qoin's finance application is multi-asset, not crypto-centered. Its instrument model and research direction cover:

- **Foreign exchange:** currency pairs and broker-quoted FX.
- **Equities and ETFs:** listed shares and exchange-traded funds, subject to provider and exchange entitlements.
- **Indices:** cash-index and index-CFD observations where a provider supplies them.
- **Commodities:** precious metals, energy and other commodity instruments.
- **Fixed income and rates:** government and corporate debt, yield curves and interest-rate products.
- **Derivatives:** futures, forwards, options and swaps, with instrument-specific contract and settlement metadata.
- **Digital assets:** crypto spot and derivatives as one supported market category, not the platform's defining market.

Coverage is deliberately reported by instrument, venue, data type and entitlement. A theoretical pricing model is not a live market feed; an indicative quote is not an execution price; and a broker catalogue entry is not proof that an account can trade the instrument. Current provider coverage, missing history and execution limitations are documented in [docs/MARKET_DATA_PROVIDERS.md](docs/MARKET_DATA_PROVIDERS.md). **Live-money trading is mandatory product scope and must be implemented as an enableable production capability, not left permanently disabled or paper-only.** Production order dispatch remains fail-closed until the exact account/provider path passes the authorization, funding, adapter, risk, protection, reconciliation and release gates in [docs/BROKER_NEUTRAL_EXECUTION.md](docs/BROKER_NEUTRAL_EXECUTION.md).

## Domain expansion

The generic contracts can support finance, agriculture, logistics, energy, manufacturing, healthcare operations, cybersecurity and robotics. Those are architectural target verticals, not claims that complete products already exist. Each requires its own licensed data adapters, algorithms, evaluation and safety policies. See [docs/DOMAIN_NEUTRAL_CORE.md](docs/DOMAIN_NEUTRAL_CORE.md).

## Requirements

Docker Engine and Docker Compose; Node.js and pnpm 9; Rust stable/Cargo; C++17, CMake and Drogon development libraries; Python 3 for research/reference tests.

## Start locally with Docker Compose

1. Copy the example environment file:
   ```bash
   cp .env.example .env
   ```
2. Generate two different 64-character hexadecimal passwords:
   ```bash
   openssl rand -hex 32
   ```
   Put one in `MONGO_INITDB_ROOT_PASSWORD` and the other in `QOIN_MONGODB_APP_PASSWORD`. Replace the example placeholders before starting.
3. Build and start the full stack:
   ```bash
   docker compose build
   docker compose up -d --wait
   docker compose ps
   ```
4. The gateway is available at `http://127.0.0.1:8080`. Axum and MongoDB are private to the Compose network. Follow logs with `docker compose logs -f axum gateway`.

MongoDB authentication and a least-privilege application account are configured by the Compose stack. The initialization script runs only when the MongoDB data volume is first created. See [docs/DEPLOYMENT_DOCKER.md](docs/DEPLOYMENT_DOCKER.md) before deploying to a hosted environment.

For manual development outside Compose, provide a reachable MongoDB URI and set `QOIN_AXUM_ADDR`, `QOIN_AXUM_INTERNAL_ADDR`, `QOIN_AXUM_URL`, `QOIN_AXUM_WS_URL` and `QOIN_DROGON_HOST` consistently. The default non-container Axum and Drogon listeners bind to loopback. Never expose Axum directly to the public internet.

## Qoin wallet (M-Pesa)

Qoin supports KES wallet deposits through Safaricom STK Push and withdrawals through Daraja B2C. Axum owns payment state and wallet balances; MongoDB persists the transaction ledger; Drogon exposes the public gateway; web and mobile share the `@qoin/core` client. Configure the server-side Daraja credentials and callback URLs using [the M-Pesa payments guide](docs/MPESA_PAYMENTS.md). Payment processing remains disabled until the provider credentials, public callbacks and B2C permissions are configured.

## Qoin account authentication

Web and mobile use email verification and signed sessions. Configure `QOIN_AUTH_SECRET`, `QOIN_RESEND_API_KEY` and `QOIN_AUTH_EMAIL_FROM` on the Axum service. See [docs/QOIN_EMAIL_AUTH.md](docs/QOIN_EMAIL_AUTH.md) for setup, session behavior and current limitations.

## Frontend commands

```bash
pnpm install
pnpm dev:web
pnpm dev:mobile
pnpm dev:desktop
pnpm --filter @qoin/react-web build
pnpm build:desktop
```

## Validation

```bash
cargo test --workspace
python3 -m unittest discover -s backend/tests -v
bash scripts/smoke.sh
```

The Compose build, Rust, Drogon, web, mobile, desktop and Axum–Drogon–MongoDB integration checks must all pass on the exact release commit.

**Release truth:** live-money trading is a required product capability. Do not describe Qoin as paper-only or permanently live-disabled. Do not claim a provider/account route is live-ready until its exact funding, authentication, execution, protection, risk and reconciliation gates have been independently verified. Never send real-money orders from tests or sandbox verification.
