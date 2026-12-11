# Phase 7 — Retire the legacy market-data and replay pipeline

**Status: OPERATIONALLY RETIRED.** Legacy data is preserved; no destructive database work was performed.

## Changes

- Removed Axum routes for the legacy synchronous replay, asynchronous backtest jobs,
  historical backfills/imports, dataset-manifest persistence, set-ledger maintenance,
  V2 relationship-ledger maintenance, legacy market-vector history, and research
  experiment archives.
- Kept only the authenticated internal POST `/internal/events` ingestion route.
  The public Drogon `/api/v1/events` proxy was removed; provider adapters continue
  to use the internal route.
- Removed the matching public Drogon proxy handlers for retired legacy endpoints.
- Stopped starting the historical Binance and MT5 backfill workers.
- Removed startup indexes and the restart-time status mutation for retired
  `backtest_jobs`; no startup indexes are now created for retired market-data,
  ledger, research, or legacy paper-session archive collections.
- Preserved the state-paced synthetic runner and its idempotent `backtest_runs`
  collection, plus the financial/execution records and state-paced decision,
  position, and checkpoint stores.
- Disabled selection and live decision reads for `qoin-measure-ledger-v2` because
  that legacy evaluator depended on append-only raw `market_events`, which Phase 7
  retires. Existing saved selections receive an explicit gone response rather than
  a stale decision from preserved historical rows. Re-enable only after a bounded
  live-memory source is implemented and tested.
- Live provider streams now fail closed at startup unless
  `QOIN_LEDGER_MAINTENANCE_TOKEN` is a non-empty secret of at least 32 characters.
  Axum health exposes `market_event_ingestion.ready`; missing configuration no
  longer opens provider sockets that only emit repeated rejected submissions.
- Did not drop, truncate, or migrate existing legacy MongoDB collections.

The old handler/helper implementations remain in source for now, but the audit
found no registered route or startup worker that can reach their write paths.
The old collection handles are inert; obtaining a Mongo collection handle does
not create the collection. Read-only compatibility paths are not treated as
writers. Physical source deletion is deferred to avoid broad unrelated handler
surgery during this safety-sensitive migration.

## Write-path audit

The integration test exercises the active state-paced path and asserts:

- Legacy Axum routes return HTTP 404.
- Retired public Drogon gateway routes return HTTP 404.
- Public `/api/v1/events` is absent, while authenticated internal
  `POST /internal/events` still accepts events.
- A live event creates checkpoint/decision state without inserting raw records.
- The synthetic runner writes only its run metadata to `backtest_runs`.
- The disposable Mongo historical-replay integration fixture intentionally seeds 390
  `historical_only=true` source rows in `market_events`. Replay must leave that
  count exactly 390 and must not create `market_states`, `market_vectors`,
  `trade_decisions`, `set_relation_ledger`, `relationship_ledger_events`,
  `market_dataset_manifests`, `research_experiments`, `backtest_jobs`,
  `market_backfill_jobs`, or `paper_session_runs`. Separate live-ingestion
  assertions verify that accepted live events are not appended to `market_events`.

## Verification

All results below are for branch commit
`0cb95b30fbdb45a8a3627a804d5cc3899ee3dfd6`:

- Rust workspace run `48618662784`: passed formatting, Clippy, and workspace tests.
- Axum–Drogon MongoDB integration run `48618662718`: passed, including the
  retired-route and empty-legacy-store assertions.
- Drogon gateway run `48618662926`: passed.
- Vector engine quality run `48618662993`: passed; no vector-engine math changes.
- Engine checks run `48618662697`: passed.
- React Native run `48618662971`: passed.
- Container build run `48618662604`: passed Compose validation, Axum and
  Drogon image builds, and the private service-stack smoke test.
- Production live-workspace run `48618662879`: web application returned HTTP 200,
  but the separately deployed Render gateway returned HTTP 404 at
  `https://qoin-gateway.onrender.com/health`. This is an external deployment
  health-route issue, not a branch integration failure.

No production database, live broker credential, or real order was used.
