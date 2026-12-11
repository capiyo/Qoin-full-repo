# Funspot — Domain-Extensible Intelligence Platform

> **Product name:** Funspot  
> **Primary domain:** [funspot.co.ke](https://www.funspot.co.ke)  
> **Core engine:** Qoin (the underlying vector, attention and decision technology)  
> **Development branch policy:** `master` is the only authoritative branch. Do not create feature or integration branches. See [docs/BRANCH_POLICY.md](docs/BRANCH_POLICY.md).

Funspot is a multi-client, domain-extensible intelligence and decision platform powered by the Qoin vector engine. Finance is its first application vertical, not the definition of the core. A domain-neutral Rust crate defines entities, source-attributed observations, feature vectors and algorithm decisions. The current complete application remains finance-focused research and paper trading; the baseline is not a validated or proven profitable edge.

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
2. Rust/Axum owns event ingestion, state estimation, vector decisions, strategy state, the shared `POST /v1/signal` research endpoint and the domain-neutral core contracts.
3. C++/Drogon is the public HTTP/WebSocket gateway. It forwards approved authenticated Archive, Explore, operating-cycle and paper-session API operations; provider ingestion and strategy mutation remain internal.
4. MongoDB stores raw observations, state snapshots, decisions, strategy configuration, and account-scoped operating-cycle and paper-session ledgers.
5. Provider adapters normalize source observations into venue-scoped events. Current feeds include Binance USD-M, Coinbase Advanced Trade, Kraken Spot and optional Finnhub. See [docs/MARKET_DATA_PROVIDERS.md](docs/MARKET_DATA_PROVIDERS.md) for coverage and limitations.
6. Domain-specific algorithms and safety policies sit above the domain-neutral contracts. The core does not assume financial instruments, trades, portfolios or orders.
7. Version 2 set-theoretic attention and its relationship/evidence ledger are implemented as an independent research track; Version 1 remains the sole authoritative vector decision engine.

The Qoin engine remains the reusable algorithmic core beneath the Funspot product. The separate `backend/rust-axum-api` remains a compatibility/research reference; the deployed Compose stack uses the primary Axum service for both event-flow APIs and the shared vector-engine signal endpoint.

## Financial-market coverage

Qoin's finance application is multi-asset, not crypto-centered. Its instrument model and research direction cover:

- **Foreign exchange:** currency pairs and broker-quoted FX.
- **Equities and ETFs:** listed shares and exchange-traded funds, subject to provider and exchange entitlements.
- **Indices:** cash-index and index-CFD observations where a provider supplies them.
- **Commodities:** precious metals, energy and other commodity instruments.
- **Fixed income and rates:** government and corporate debt, yield curves and interest-rate products.
- **Derivatives:** futures, forwards, options and swaps, with instrument-specific contract and settlement metadata.
- **Digital assets:** crypto spot and derivatives as one supported market category, not the platform's defining market.

Coverage is deliberately reported by instrument, venue, data type and entitlement. A theoretical pricing model is not a live market feed; an indicative quote is not an execution price; and a broker catalogue entry is not proof that an account can trade the instrument. Current provider coverage, missing history and execution limitations are documented in [docs/MARKET_DATA_PROVIDERS.md](docs/MARKET_DATA_PROVIDERS.md). Live order submission remains disabled.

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

## Funspot wallet (M-Pesa)

Funspot supports KES wallet deposits through Safaricom STK Push and withdrawals through Daraja B2C. Axum owns payment state and wallet balances; MongoDB persists the transaction ledger; Drogon exposes the public gateway; web and mobile share the `@qoin/core` client. Configure the server-side Daraja credentials and callback URLs using [the M-Pesa payments guide](docs/MPESA_PAYMENTS.md). Payment processing remains disabled until the provider credentials, public callbacks and B2C permissions are configured.

## Funspot account authentication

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

Funspot is currently research/paper-only. Live order submission is not wired into the API and must remain disabled until the controls in [docs/RISK_POLICY.md](docs/RISK_POLICY.md) are implemented and independently verified.
