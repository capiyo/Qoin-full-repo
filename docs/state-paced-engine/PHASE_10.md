# Phase 10 — Multi-hour synthetic integration and final write-path audit

**Status: IMPLEMENTED — final CI verification pending.**

## Multi-hour synthetic integration

- Extended the disposable Axum–MongoDB integration workflow with a three-hour synthetic run: 36 five-minute windows and 30 observations per window (1,080 events).
- The test asserts 35 completed-window boundary decisions, the first 11 learning-only WAIT records, the first eligible evaluation at the 60-minute boundary, and the final eligible decision after the 12-window ring has rolled forward.
- It verifies `data_mode=synthetic` and a SHA-256 dataset hash.
- Before and after the run, the test compares counts in `decisions`, `positions`, `live_orders`, and `market_events`. The synthetic runner must not write to any of them; only `backtest_runs` metadata is persisted and retained under the configured count limit.
- No real historical data, simulated fills, PnL claims, broker credentials, or order submissions are involved.

## Final write-path audit

- Active live ingestion is authenticated `POST /internal/events`; it checkpoints compact in-memory state and writes only allowlisted decisions/positions/checkpoints as required by the decisions-only lifecycle.
- The public Drogon event proxy, legacy replay/backtest APIs, historical import/backfill APIs, legacy market-data/ledger/research routes, and corresponding automatic historical workers remain retired.
- The synthetic runner persists only `backtest_runs` metadata. Raw synthetic events are not persisted.
- The live ingestion handler also preserves the pre-existing compact current-state upserts to `operating_cycles` and `paper_sessions` when those features are active. Detailed per-event paper decisions/trades are not persisted. This is documented in Phase 4; see B-004 because the latest handoff's narrow collection allowlist does not explicitly name these two app-state collections.
- The MT5 bridge's Mongo idempotency journal and migration marker are execution-safety metadata. The read-only SQLite import utility is a one-time cutover tool; SQLite is not used for ongoing bridge persistence.
- Financial/execution records, decisions, positions, checkpoints, and bounded backtest metadata are retained according to their separate lifecycle rules. No cleanup is applied to financial decisions, positions, wallet, M-Pesa, live orders, or broker-fanout records.
- Legacy handler/helper code remains in source but has no registered route or automatic worker path. Phase 7's route and fresh-database assertions remain the evidence for operational retirement.
- No destructive database operation was performed. No production database, broker credential, or real order was accessed.

## External blockers

- B-001: no Binance Vision archives until licensing is independently resolved and the user authorizes a source.
- B-002: no state-paced entries or model-derived exits until daily realized-loss scope, denominator, timezone, and authoritative source are defined.
- B-003: the Windows MT5 bridge must import its existing SQLite journal read-only (or explicitly confirm empty) before Mongo-backed readiness. The actual bridge host is unavailable here, so cutover is not performed.

## Verification

- Awaiting current branch Rust formatting, Clippy, workspace tests, Axum–Drogon Mongo integration, MT5 mock/migration tests, gateway, engine, vector-quality, container, and live-workspace workflows.
- The final report must be updated with exact run IDs and outcomes after CI completes. No CI result is claimed by this draft note.
