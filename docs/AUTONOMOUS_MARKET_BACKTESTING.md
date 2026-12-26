# Qoin autonomous market-wide backtesting

## Two separate workflows

Qoin has two independent research workflows.

1. **Individual Archive backtest** — the Archive card action starts or resumes a session for exactly one selected instrument. The existing `backtest_sessions` lifecycle, owner checks, selected `backtest_data` account checks, checkpoints, result persistence and cancellation remain authoritative.
2. **Autonomous AppHeader backtest** — the AppHeader action starts a parent job through `POST /api/v1/backtest/autonomous`. The supervisor discovers eligible instruments and persists one child per provider/account/instrument. It does not navigate to Archive and does not use an arbitrary selected card.

Neither workflow is a live-trading or scanner action.

## Autonomous API

- `POST /api/v1/backtest/autonomous` — create and discover a parent job.
- `GET /api/v1/backtest/autonomous` — list the authenticated owner's recent parent jobs.
- `GET /api/v1/backtest/autonomous/:job_id` — read the parent and child records.
- `GET /api/v1/backtest/autonomous/:job_id/children/:child_id` — read one owner-scoped child result.
- `DELETE /api/v1/backtest/autonomous/:job_id` — persist a cancellation request.

The C++ Drogon gateway explicitly proxies the collection GET/POST, parent GET/DELETE, and child-detail GET routes to the corresponding Axum `/internal/backtest/autonomous` handlers. The gateway forwards the caller's bearer token and does not inject live-execution credentials.

All reads and mutations are owner-scoped. The active-parent partial unique index prevents multiple active autonomous jobs for one owner.

## Discovery and eligibility

Discovery reads the authenticated owner's linked broker accounts from MongoDB and requires `status=active`, either independent read-only market-data verification or full account verification plus provider health, and a durable `backtest_data` purpose selection. The same owner/account/purpose/capability/provider authorization is revalidated immediately before each child replay; revocation turns that child into a permanent authorization failure rather than dispatching historical work with stale authority. Provider eligibility comes from `providers::descriptor`; actual instrument names come from the provider's registered `BrokerAdapter::discover_instruments` implementation. Every candidate is then checked against the same account-scoped adapter's provider-native `instrument_spec` and contract validator before it is queued. The supervisor does not use a guessed catalogue collection or a hard-coded symbol universe.

The provider replay dispatch registry currently advertises the five historical replay adapters: Alpaca, Exness, Binance USD-M, Binance Spot and Binance COIN-M. The linked-account broker registry registers native discovery adapters for Alpaca, Exness, Binance USD-M, Binance Spot and Binance COIN-M. The COIN-M adapter is intentionally read-only for this workflow: it verifies the linked owner/account and settlement currency, discovers perpetual contracts from the native COIN-M exchange catalogue, validates contract terms and settlement conversion, and explicitly rejects live order/account operations. A provider/account that cannot authorize or enumerate its native instruments is recorded in `discovery_errors`; it is not silently populated with invented symbols.

## Parent and child persistence

Collections:

- `autonomous_backtest_jobs` — owner, requested time range, lifecycle, cancellation, aggregate counters, discovery errors and provider breakdown.
- `autonomous_backtest_children` — provider/account/instrument identity, replay request, lifecycle, attempt, lease, fencing token, HTTP outcome, result and error.
- `autonomous_backtest_provider_leases` — distributed provider execution slots shared by backend instances.

The child identity index prevents duplicate provider/account/instrument records within a parent. Aggregate counters are recalculated from persisted child states rather than blindly incremented, so retries do not double-count completion.

## Execution and recovery

The start endpoint persists the parent and immediately returns a job ID; provider discovery then runs in a detached background task with its own MongoDB lease and heartbeat. Interrupted discovery is retried by the startup recovery loop, and child insertion uses identity-based upserts so a restart after partial discovery does not duplicate children. The supervisor uses a bounded global pool of up to three MongoDB-backed execution slots, configurable downward with `QOIN_AUTONOMOUS_BACKTEST_CONCURRENCY` (1–3), plus one shared MongoDB lease per provider. Each provider lease enforces a shared minimum request interval configured with `QOIN_AUTONOMOUS_BACKTEST_<PROVIDER>_MIN_INTERVAL_MS` (provider ID uppercased, default 1000 ms, clamped to 100–60000 ms); the provider lease also serializes requests across users and backend instances. These distributed slots and provider leases constrain independent parent jobs and backend instances, not just tasks within one process. Each parent has a distributed lease and heartbeat. Each child is claimed atomically with an incremented fencing token. Child and parent leases are renewed while work is active. Parent aggregate updates require the current parent lease owner and parent fencing token; child result writes require the current child lease owner and child fencing token. A stale worker's result write is rejected. Child replay tasks poll durable parent cancellation and child lease ownership; cancellation or lease loss drops the replay future and only the currently fenced worker may persist the cancellation state.

Transient HTTP failures (timeouts, rate limits and server errors) are retried at most twice after the initial attempt. Repeated transient failures open a shared provider circuit breaker for a cooldown period; successful dispatch resets the failure counter. Permanent authorization and request-validation failures are not retried indefinitely. A process restart is recovered by the startup recovery loop, which scans queued, running and cancelling parent jobs and attempts an atomic parent lease claim.

Cancellation is durable. Queued children are marked cancelled. In-flight replay futures poll the parent cancellation flag and all parent/child/provider/global lease ownership; an owner cancellation drops the replay future and persists the child as cancelled under its fencing token. Lease loss drops the stale future and returns a still-owned child to the durable queue. The app is not required to remain connected for backend execution to continue.

## Research-only boundary

The supervisor dispatches only through the historical provider replay registry. It does not call live order-entry, funding, withdrawal, position mutation, scanner or live-session commands. Parent and child documents record `live_orders_submitted=false` and `real_account_mutations=false` for audit visibility. Those markers are not a substitute for regression tests.

## Client integration

The web/Tauri header starts the parent workflow, restores the latest owner-scoped job from server history after authentication restoration, and polls the status API. It displays aggregate counters, child outcomes and cancellation. Mobile uses the same API contract, restores the latest job from server history, and polls status while the app is open. Client state is cleared when the authenticated owner changes. Closing the app does not cancel the server-owned job.

## Verification

Source-level implementation and unit tests are committed with the supervisor. Do not mark this workflow production-verified until Rust tests, frontend typechecks, the Android bundle/build, and GitHub CI have passed for the exact commit. Provider discovery coverage must be verified against real linked accounts for each provider; a descriptor or registered adapter alone is not evidence that every provider/account has a usable catalogue.


## Verification boundaries

The repository includes unit tests for the exact-one-instrument individual request validator, autonomous active-account eligibility filter, provider asset-class capability matching, normalized provider/account/instrument deduplication, parent terminal-state derivation, bounded retry policy, provider capability registry, provider request-interval bounds, and the shared simulated-only result validator (including rejection when `orders_submitted=true`). The MongoDB-backed Axum/Drogon integration workflow now also exercises authenticated parent creation through the public gateway, no-eligible-account discovery failure persistence, owner isolation, and parent readability after process restarts. These tests are committed but are not considered passed until their GitHub Actions run completes successfully. They do not by themselves prove multi-instance child-claim races or live provider availability. GitHub Actions is the authoritative build/test evidence. At the time of this documentation update, the current `master` workflows had been created but were still queued; no green CI result is claimed here.

Provider adapters contain native catalogue implementations and account-specific authorization:

- **Alpaca:** authenticated owner-scoped API session; `GET /v2/assets?status=active&asset_class=us_equity`; account identity and paper/live environment are checked against the linked connection.
- **Exness:** owner/account-scoped Trader API client; native `get_instruments()` catalogue plus per-instrument contract conditions; provider account identity and active status are rechecked.
- **Binance USD-M:** owner-scoped signed API credentials authorize market-data access; public `GET /fapi/v1/exchangeInfo` discovers trading perpetual contracts, and the linked settlement currency is validated.
- **Binance Spot:** owner-scoped API credentials authorize read-only account access; public `GET /api/v3/exchangeInfo` is filtered against the linked account's quote currency and eligible symbols.
- **Binance COIN-M:** public `GET /dapi/v1/exchangeInfo` is filtered using the linked account's settlement currency; contract multiplier, tick, quantity and funding terms are checked through native metadata. This adapter is research-only and has no live order support.

These are code-level endpoint/authentication paths, not provider runtime verification. Runtime verification still requires real owner-linked provider accounts and valid credentials in the deployment environment. A public catalogue response alone does not verify account authorization or historical replay availability.
