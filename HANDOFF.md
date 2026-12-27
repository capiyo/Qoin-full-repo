# Qoin Android mobile parity handoff

Repository: capiyo/Qoin-full-repo  
Authoritative branch: `master` (the only branch for active product work).  
Baseline before this update: `74eecf4bbeda7eae67d5ff391ddb07ea262c9ea2`.

## Current work

This handoff is maintained on authoritative `master`. Commit and push active product work directly to `master`; do not create feature/integration branches or PRs for this repository.

## Live trading lifecycle

- Mobile Settings exposes authenticated backend live-session start and resume controls.
- Starting requires explicitly selected instruments and explicitly selected live-trading accounts that are active, provider-verified, healthy and trading-enabled.
- The session is server-owned and persists independently of the phone/app connection.
- Pause, resume, stop and emergency-stop commands remain owner-authenticated backend operations.
- Backend execution must fail closed for missing funding confirmation, provider capability, risk checks, protective orders, idempotency, reconciliation, kill-switch and release authorization.
- This does not certify mobile broker order-entry parity. Native Mechanics order entry remains a research-only placeholder. Mobile order submission, quote/readiness preflight and order/position reconciliation must be ported from the web LiveTradingPanel before claiming complete mobile live-trading parity.
- A session request being accepted is not evidence that any order is authorized or dispatched. Do not weaken deployment safeguards.

## Wallet

Wallet remains read-only on mobile and displays authenticated backend balance and transaction history. M-Pesa STK Push deposits and Daraja B2C withdrawals must not be represented as available until the native UI is connected to provider-backed endpoints and callback/reconciliation states are verified. No fabricated payment confirmations.

## Verification state

- Run mobile typecheck, node safety tests, Expo Android bundle, generated native Android build, emulator install/launch and screenshots.
- All parity rows remain UNTESTED until evidence exists for the exact commit.
- The mobile workflow runs on pushes to master; this trigger change is not a passing-build claim.
- Do not infer successful builds from source inspection or queued CI.

## Existing mobile parity constraints

- Mechanics uses a native SVG perspective renderer; it approximates desktop WebGL rendering and needs device visual comparison.
- Continuous historical Mechanics frame playback remains blocked until a persisted frame-stream API exists. Do not synthesize frames.
- Scanner controls remain scanner-only; no order submission path is permitted from Scanner.
- Provider rate-limit/circuit-breaker telemetry remains unavailable in the current mobile health contract.
- Profile/avatar update and social like/comment/reply APIs remain blocked where backend contracts are absent.
- Desktop and web must remain unchanged for mobile-only work.
- Qoin branding remains canonical; Android/Firebase identity remains `com.tech.funzy`.
- MT5 remains completely absent.

## Safety and scope

- No real broker orders, M-Pesa deposits or withdrawals in tests or CI.
- No deployment or release authorization is implied by this commit.
- Never bypass owner/account checks, broker capability checks, funding confirmation, risk limits, protective-order requirements, idempotency, reconciliation or kill switches.
- Code written but not run is UNTESTED. Record exact CI run IDs and passing job evidence when available.


## Backtesting workflows

- Archive instrument-card Backtest remains the individual workflow: exactly one selected instrument, persisted in `backtest_sessions`.
- AppHeader Backtest is the separate autonomous market-wide workflow: a MongoDB parent job with provider/account/instrument child jobs. It does not navigate to Archive or select an instrument.
- The autonomous API exposes start, owner-scoped history, status with child outcomes, child-detail lookup, and durable cancellation at `/api/v1/backtest/autonomous`. Start returns the parent ID immediately; provider discovery runs detached with a renewable lease and is recovered after restarts. Child identity upserts make interrupted discovery idempotent. Every replay revalidates the active owner-linked account, its `backtest_data` selection and provider market-data authorization immediately before dispatch. Child replay futures observe durable cancellation and lease loss; parent aggregate writes are fenced by the active parent lease and fencing token. Provider leases enforce a shared configurable minimum request interval (`QOIN_AUTONOMOUS_BACKTEST_<PROVIDER>_MIN_INTERVAL_MS`, default 1000 ms).
- Discovery now reads real linked accounts and provider-native `discover_instruments` adapters, gated by historical provider descriptors and the `backtest_data` account-purpose selection. Discovery failures are recorded rather than replaced with fabricated instruments. The current broker account registry has native discovery adapters for Alpaca, Exness, Binance USD-M, Binance Spot and Binance COIN-M. Discovery only enumerates records with `status=active` and read-only market-data verification or full verified/healthy account state; it rechecks this eligibility before every child replay. The COIN-M adapter is research-only: it verifies linked owner/account settlement currency and native contract metadata, while all live order/account operations fail closed.
- Child execution uses a three-slot distributed MongoDB execution pool, provider-wide MongoDB leases, per-child fencing tokens and heartbeats, bounded retries and distributed provider circuit breakers for transient HTTP failures, persisted result payloads, and aggregate counters recalculated from child records.
- Web/Tauri and mobile headers call the same autonomous API, restore job state from server history, poll progress, show child outcomes and expose cancellation.
- Architecture details: `docs/AUTONOMOUS_MARKET_BACKTESTING.md`.
- Verification remains pending for the exact commits until Rust tests, frontend checks, Android build and GitHub CI evidence are available. Do not describe this as production-verified based on source changes alone.

## Per-instrument worker isolation — UNTESTED

- Authoritative branch for this work: `master` only. No feature branch, PR, merge or deployment.
- Added `backend/rust-axum/src/instrument_workers.rs` and registered it from `main.rs`.
- Introduced `InstrumentWorkerKey` keyed by owner, broker, account and canonical instrument; every actor owns a distinct scanner payload, engine state, learned weights, half-life, patterns, thresholds, learning state, open-trade slot, heartbeat and revision.
- Added an async actor per key, idempotent duplicate-start protection, configurable active-worker cap (default 5), and a shared FIFO-fair Tokio semaphore for bounded CPU work (default 2 permits). Market data state changes are actor-local.
- Added a research-only signal broadcast carrying the full owner/broker/account/instrument key and explicitly setting `execution_authorized=false`. This is not yet connected to the production Live coordinator and cannot dispatch orders.
- Added exact-key fill routing into the owning actor and snapshot export/import validation. Snapshot export/import is currently in-memory/API-level only; durable MongoDB checkpoint write/read and open-position reconciliation are not yet connected.
- Added regression tests for A/B state isolation, duplicate starts/cap enforcement, per-key snapshot restoration, and fill ownership.
- No build, formatter, or tests were run. All changes are **UNTESTED**. No real orders were placed.

### Exact next implementation step

Connect the new supervisor to the existing authenticated Scanner start/stop path and persist each worker snapshot in MongoDB under a unique owner/broker/account/instrument key with fencing generation. On restart, restore only the exact matching snapshot and reconcile the open position through the existing read-only/mock provider contract before allowing the worker to publish entry-eligible signals. Then route Live fills to the same full key and add supervisor crash-isolation/recovery tests. Keep all execution mocked/demo-only; do not run tests unless separately authorized.
