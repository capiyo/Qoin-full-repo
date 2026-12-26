# Qoin development and operations runbook

Audit date: 2026-11-28  
Authoritative branch: `master`

## Operating boundary

- `master` is the only development, integration, verification, and release branch. Do not create feature or integration branches.
- Rust/Axum is the authoritative vector and research engine. C++/Drogon is the HTTP/WebSocket gateway only. MongoDB is the persistence layer.
- V1 vector decisions are research signals. V2 set/relationship ledgers are evidence and attribution tools; they are not order authority.
- Runtime assembly registers stateless owner-scoped Binance USD-M, Exness and Alpaca adapters; a standalone/default `BrokerRegistry` remains empty until explicit runtime registration. A provider descriptor does not bypass owner-linked encrypted credentials, account verification or risk gates.
- The private Axum order routes are fail-closed. Global and owner-scoped persisted kill switches plus `QOIN_LIVE_KILL_SWITCH_ENGAGED=true` block dispatch. Real-money dispatch remains subject to the operator approval/confirmation release gate, broker funding reconciliation and portfolio risk checks.
- Authenticated per-user operating-cycle and paper-session APIs are integrated in Axum, with owner-scoped MongoDB snapshots, paper-session history/run endpoints, Drogon gateway proxies, and a web control/diagnostics panel. The remaining gaps are mobile-specific cycle controls, fully crash-safe idempotent event replay across partial multi-collection writes, and production recovery drills; do not describe the paper simulator as broker execution.

## Local configuration

1. Work from a clean clone or checkout of `master`.
2. Copy `.env.example` to a private local environment file. Never commit the local file or paste real secrets into issues, logs, frontend variables, or source code.
3. Start a MongoDB server accessible through `QOIN_MONGODB_URI`. Docker is optional; a separately installed local MongoDB service is also supported.
4. Set `QOIN_MONGODB_DATABASE` and `QOIN_MONGODB_URI`. Use a dedicated database user with only the permissions required by Qoin.
5. Configure `QOIN_FIREBASE_PROJECT_ID` for server-side Firebase ID-token verification. Private user-scoped routes must fail closed when identity verification is unavailable.
6. Configure `QOIN_EXECUTION_TOKEN` and `QOIN_LEDGER_MAINTENANCE_TOKEN` as strong backend-only secrets for the restricted operator/maintenance routes. Never put them in Vite or Expo public variables.
7. Link provider credentials through the descriptor-driven encrypted credential form. The browser seals the payload with RSA-OAEP/AES-256-GCM; MongoDB stores only the encrypted envelope and owner/account mapping. Never place per-user secrets in frontend environment variables.
8. Configure optional read-only market feeds with the provider enable flags and symbols. `FINNHUB_API_KEY` is optional and required only for the configured Finnhub market/news services.

## Build and verification

Run the checks from the repository root:

```sh
cargo test --workspace
pnpm install
pnpm --filter @qoin/react-web build
pnpm --filter @qoin/mobile exec tsc --noEmit
```

Run the Rust engine, web, mobile, desktop, Drogon, and integration workflows against the exact `master` commit being considered. A queued, skipped, stale, or failed workflow is not a pass. Do not claim local verification unless the commands were actually run in the target environment.

## Service startup

- Start MongoDB and verify that the configured database user can connect.
- Start Axum on its private loopback address using the workspace manifest for `backend/rust-axum`.
- Build and start Drogon on its configured gateway address. Keep the Axum listener and MongoDB private; expose only the gateway through a TLS-terminating reverse proxy.
- Check `GET /health`. Confirm MongoDB connectivity, market-event recovery status, and the reported execution-adapter registry state.
- Verify that market events are accepted only with canonical venue, symbol, event ID, event type, and positive timestamp values. Confirm duplicate delivery does not create duplicate source events or ledger records.
- Verify the WebSocket gateway forwards the event, state, and research decision for the subscribed symbol.

## Security and execution controls

- Firebase ID tokens are verified server-side. Derive the owner UID from the verified token; never trust a user ID, role, or account owner supplied in a request body.
- User-owned MongoDB reads and writes must include the verified owner UID in their filters.
- Keep broker credentials on the server. Never send them to the web or mobile clients, Firestore profiles, logs, or API responses.
- Keep internal Axum routes private. Do not expose the internal order, trading-control, broker provisioning, or ledger maintenance routes through the public Drogon gateway.
- The global and owner-scoped switches default to the safe engaged state when no enabled control is present. `QOIN_LIVE_KILL_SWITCH_ENGAGED=true` force-engages the global switch; setting it false never overrides a persisted global or owner switch.
- Binance USD-M, Exness and Alpaca adapters are registered, but dispatch still requires an active owner-scoped encrypted credential connection, provider account authorization, a live-ready descriptor, funding confirmation, current market data, broker margin and portfolio risk approval. The default unconfigured registry remains empty.
- A provider appearing in the catalogue or having credentials configured is not proof of account ownership, buying power, funding, profitability or successful reconciliation. Exness pending-order placement/cancellation and Alpaca short-position management are unsupported and fail closed.
- Never interpret a research signal, backtest, allocation plan, or paper-session library result as a real order or a promise of profitability.

## Data integrity and recovery

- Preserve the immutable market-event log. Do not edit or delete source events to repair downstream state.
- If a state, decision, vector, or ledger write fails after event persistence, inspect the durable event and derived collections before retrying. The event pipeline is not a single cross-collection transaction.
- Monitor recovery replayed/skipped event counts, provider freshness, WebSocket disconnects, event gaps, database availability, and disk capacity.
- Back up MongoDB using an authenticated, encrypted process. Test restores periodically; an untested backup is not a verified backup.
- On an incident, stop new ingestion if event ordering or persistence integrity is uncertain, preserve logs and source events, restore only after identifying the failure window, and document the recovery.

## Autonomous backtest recovery

Individual Archive sessions and AppHeader market-wide jobs have separate MongoDB lifecycles. Do not treat a parent job as an individual instrument session.

- Individual sessions are persisted in `backtest_sessions`; recovery is handled by the individual session recovery worker.
- Autonomous parents are persisted in `autonomous_backtest_jobs`, children in `autonomous_backtest_children`, and cross-instance execution coordination in `autonomous_backtest_global_leases` and `autonomous_backtest_provider_leases`.
- Parent and child work is lease-owned and fenced. The supervisor recovery scanner runs every 30 seconds and only attempts work whose lease has expired. Lease duration is 90 seconds; active workers renew their leases.
- A child result is accepted only when the current child lease owner and fencing token still match and the shared backtest result validator confirms simulated-only execution with `orders_submitted=false`.
- Owner cancellation is persisted on the parent. Queued children are cancelled and active replay futures observe cancellation; lease loss returns a still-owned child to the durable queue.
- Global execution concurrency defaults to three and can be reduced with `QOIN_AUTONOMOUS_BACKTEST_CONCURRENCY` (1–3). A provider lease serializes requests across users and instances; its minimum request interval is configured with `QOIN_AUTONOMOUS_BACKTEST_<PROVIDER>_MIN_INTERVAL_MS` (provider ID uppercased; default 1000 ms; accepted range 100–60000 ms).
- Inspect parent status with `GET /api/v1/backtest/autonomous/:job_id`, list the owner's recent jobs with `GET /api/v1/backtest/autonomous`, inspect a child with `GET /api/v1/backtest/autonomous/:job_id/children/:child_id`, and request cancellation with `DELETE /api/v1/backtest/autonomous/:job_id`. These public Drogon routes proxy to the owner-authenticated Axum handlers.
- Discovery errors are persisted in the parent. A provider/account that lacks credentials, native discovery capability, an active verified account, or a `backtest_data` purpose selection is skipped with a reason; never repair missing coverage by inserting guessed symbols.
- A backend restart may leave a parent temporarily in `discovering`, `queued`, `running`, or `cancelling` while the old lease expires. Allow the recovery scanner to reclaim it. Do not manually clear a live lease or reset a fencing token.
- Do not claim provider runtime verification from catalogue source code. Runtime verification requires a real linked owner account and valid provider credentials. Do not use real-money orders to test either backtesting workflow.

## Production release gate

A successful build is not production approval. Before any public production release, independently verify authentication and authorization, network isolation, secret rotation, provider data quality, chronological out-of-sample research, portfolio-level risk, backups and restore drills, monitoring, incident response, and accessibility/security review.

Before paper execution is described as integrated, complete the authenticated per-user operating-cycle and paper-session APIs, durable idempotent session event processing, crash recovery/replay, history endpoints, and client diagnostics.

Real-money execution remains unauthorized. Do not enable it based on a green CI run, a broker catalogue entry, or environment credentials.


## Manual testnet/paper live execution E2E (never run by CI)

This script submits one owner-scoped seeded BUY decision through the scanner, reconciles the broker order, and closes the resulting broker-confirmed position. It refuses CI, requires an explicit manual confirmation, and refuses any environment other than `testnet` or `paper`. It also verifies that the selected owner/account mapping is active, trading-enabled, and tagged with the exact environment before seeding.

Required local tools: `bash`, `curl`, `jq`, `mongosh`, and `uuidgen`. The signed-in owner must already have configured Trading Preferences with the scanner enabled and the chosen provider/instrument selected. The account record must contain its `environment` value.

Example for a Binance USD-M testnet account (replace every example value with the actual test account details):

```bash
export QOIN_E2E_MANUAL_CONFIRM=I_ACCEPT_TESTNET_ONLY
export QOIN_E2E_CREDENTIAL_ENV=testnet
export QOIN_API_BASE_URL=https://your-qoin-api.example
export QOIN_E2E_AUTH_TOKEN='your-signed-in-session-token'
export QOIN_MONGODB_URI='your-mongodb-connection-string'
export QOIN_E2E_OWNER_UID='your-owner-uid'
export QOIN_E2E_PROVIDER=binance_usdm
export QOIN_E2E_ACCOUNT_ID='your-testnet-account-id'
export QOIN_E2E_SYMBOL=BTCUSDT
export QOIN_E2E_VENUE=binance_usdm
export QOIN_E2E_SIZE=0.001
bash scripts/live-e2e-testnet.sh
```

For Alpaca paper accounts, set `QOIN_E2E_CREDENTIAL_ENV=paper`, `QOIN_E2E_PROVIDER=alpaca`, and the paper account's supported stock symbol. Do not set this environment to `live`. Never add this script to a workflow, deployment hook, scheduled task, or automated job. The script was written but not executed during implementation.
