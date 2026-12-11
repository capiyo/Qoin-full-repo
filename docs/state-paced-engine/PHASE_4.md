# Phase 4 — Memory-first live ingestion

## Changes

- Replaced the live POST /internal/events implementation. It now updates the bounded SymbolState and seven-coordinate Welford accumulator in memory, closes 5-minute windows, maintains the 12-window ring, and evaluates only at window boundaries.
- The live accumulator receives the canonical seven values from the existing ForceObservation conversion. The authoritative qoin-vector-engine implementation is unchanged; no input order, attention math, weights, angular trigger, or thresholds were edited.
- Added exponential-decay weighted aggregation over valid windows. Trading decisions remain WAIT during the first 60 minutes and while fewer than the configured eight of twelve windows are valid; the hold reason is insufficient_state when state coverage is inadequate.
- Added a maximum active-session cap (default 256), a configured checkpoint TTL, and stale in-memory session pruning. Each active venue/symbol session has one checkpoint document, upserted on every accepted event; no tick or event documents are inserted.
- Checkpoints include the compact rolling feature state required to rebuild runtime memory, the seven-input ring and in-progress accumulator, and the existing 13-coordinate adaptive learner state as a separate field. Raw recent-return samples remain serde-skipped and are not persisted.
- Converted the live adaptive update to reuse AdaptiveModelState in memory and checkpoint it. The live path no longer appends adaptive_model_snapshot records to set_relation_ledger. V1 and V2 coordinate spaces remain separate; adaptive learned influence remains disabled unless the existing validation gates enable it.
- Added a pending-decision checkpoint protocol: checkpoint the pending decision, insert it once into decisions, then clear the marker. Startup recovery retries pending decisions before serving traffic.
- Replaced startup reconstruction from market_events with checkpoint recovery. The old event-log replay is no longer used to rebuild live runtime memory.
- Live ingestion no longer writes market_events, market_states, market_vectors, trade_decisions, set_relation_ledger, paper_session_decisions, or paper_session_trades. Operating cycles and paper_sessions remain state upserts; detailed per-event paper outputs are not persisted.
- Updated latest-vector and vector-history reads to use compact decisions records rather than the legacy trade_decisions collection.
- No order is placed or modified. Decision records have size zero and execution_authorized=false pending Phase 5 risk/position work.

## API compatibility and breaking changes

- POST /internal/events retains the accepted/status/state/decision response envelope, but event_persisted is now false, state_persisted is true (the checkpoint is durable), and market_vector_persisted is false.
- Decision generation is now once per completed 5-minute window, not once per incoming event. Between boundaries, the response returns WAIT with reason window_not_complete.
- Learning-only and insufficient coverage return WAIT with reasons learning_only and insufficient_state.
- The market_vector response is an ephemeral shadow result at window boundaries only; it is not stored in MongoDB.
- GET vector/history responses now read compact decision records and use window_end_ms/created_at_ms. They no longer expose the legacy full per-event vector/attention payload or input-event document.
- Paper session detailed trade/decision history is no longer appended by the live event path; only current paper session state is upserted. Local archive support is scheduled for Phase 6.
- Historical backfill endpoints and old research payload paths are not yet retired; Phase 7 handles those remaining legacy writers.

## Verification

- **Verified at code commit `91ea059755e40d983569e95fbb31cc3e8b0097bb`** (the later branch commits only update migration documentation):
  - Rust workspace run `48596853299`: state-paced module formatting, `cargo clippy --workspace --all-targets`, and `cargo test --workspace` all passed.
  - Axum–Drogon MongoDB integration run `48596853275`: Axum build, Drogon build, and the complete integration script all passed.
  - Vector-engine quality run `48596853317` and React Native run `48596853247` passed.
- The integration test verifies that live ingestion writes checkpoints while leaving `market_events`, `market_states`, `market_vectors`, `trade_decisions`, and `set_relation_ledger` unchanged. It also verifies that the legacy replay reader returns 200 and that its original result assertions pass.
- The legacy set-ledger reader test now seeds its deterministic audit fixtures through the authenticated set-ledger backfill endpoint in the disposable CI database. The original count, relation, source-price, and backfill assertions were preserved; no assertion was weakened or removed.
- The replay fixture timestamps are BSON Int64 values, matching the Rust `i64` schema. This is a fixture correction, not a production schema relaxation.
- The state-paced module formatter is green. The repository-wide `cargo fmt --all -- --check` baseline still has unrelated existing formatting differences; full-workspace formatting is not certified clean.
- The separate `Qoin live workspace checks` run `48596853243` passed its web, Rust-engine, Drogon-build, and React Native jobs but failed its production gateway probe because `https://qoin-gateway.onrender.com/health` returned HTTP 404. This is separate from the passing Axum–Mongo integration workflow.
- CI used an ephemeral MongoDB container only. No production database, broker account, live credential, or order was touched.

## Remaining

- Phase 4 is complete: live `/internal/events` uses checkpoint-backed in-memory state and the legacy event-log startup replay no longer rebuilds runtime memory.
- The position and hard-risk contracts/helpers exist, but the per-tick position lifecycle and weighted decision wrapper are not yet connected to live ingestion. Phase 5 must complete that work without changing `crates/qoin-vector-engine`.
- Explicit historical backfill and old research-payload writers remain for their legacy workflows; their retirement is Phase 7 work. The live ingestion path itself no longer calls those writers.


## Post-verification legacy write-path containment

- The manual Binance derivatives importer and its shared event upsert helper now require `QOIN_BINANCE_HISTORICAL_BACKFILL_ENABLED=true`. This closes the separate funding/open-interest import path that was not covered by the original Binance aggregate-trade gate.
- Legacy Exness imports, MT5 imports, Binance imports, set-ledger writers, V2 relationship-ledger writers, adaptive snapshot persistence, research-experiment payload persistence, and dataset-manifest persistence are default-disabled behind explicit opt-in flags.
- The legacy asynchronous `backtest_jobs` API, startup recovery update, and index creation require `QOIN_LEGACY_BACKTEST_JOBS_ENABLED=true`. The synchronous legacy replay remains temporarily available for its integration contract and is scheduled for Phase 7 retirement.
- Paper-session run snapshots no longer write to `paper_session_runs`; the current session remains in bounded `paper_sessions`. Detailed archive indexes are opt-in under `QOIN_LEGACY_PAPER_SESSION_ARCHIVE_READS_ENABLED=true`, and the compatibility routes are read-only.
- Legacy `market_vectors`, `market_events`, and `market_states` indexes are now opt-in. Normal startup creates the state-paced decision, checkpoint, position, backtest-run, and financial/execution indexes without creating legacy market-data indexes. The disposable integration workflow explicitly opts into only the legacy stores needed by its maintenance/replay fixtures.
- The integration workflow explicitly enables legacy research-experiment persistence only against its disposable MongoDB container to retain the existing compatibility assertions. Production defaults remain disabled.

## Current branch revalidation

- The original Phase 4 implementation was verified at code commit `91ea059755e40d983569e95fbb31cc3e8b0097bb` as recorded above.
- The expanded branch, including the synthetic runner and legacy writer/index gates, was reverified at code commit `5087a70677e2b2f1129d9aee1d7a190114b50288` (PR head `b7dbf0a5064bd083a0cb57adfbade369abd0f220`, documentation-only follow-ups included).
- Axum–Drogon integration run `48607229678` passed, including the memory-first zero-write assertions, the legacy replay result assertion, the synthetic state-paced runner, 12 boundary decisions with 11 learning-only WAITs, idempotent `backtest_runs` persistence, and no synthetic writes to `market_events`.
- Rust workspace run `48607229931` passed state-paced formatting, Clippy, and all workspace tests. Vector-engine quality run `48607229960` passed. The seven-force crate remains unchanged.
- The write-path audit found no enabled normal-path writer to raw market events, market states/vectors, per-event trade decisions, dataset manifests, research payloads, paper-session run archives, or legacy backtest jobs. Those compatibility writers/indexes are disabled by default or explicitly gated; remaining compatibility routes are read-only. Financial/execution records, compact decisions, bounded current session state, checkpoints, and backtest-run metadata remain within the storage contract.
- No assertions were weakened or deleted. The only assertion correction was to the newly added synthetic test: it now verifies all 12 five-minute boundary records and the 60-minute first eligible evaluation, as explained in `DECISIONS.md`.
- The production live-workspace check separately returned HTTP 404 from the already-deployed external Render gateway health URL. That is not the Axum–Drogon integration workflow and does not invalidate the passing branch integration test; it remains an external deployment issue.

## Subsequent Phase 5 integration

- The former Phase 4 note that the position lifecycle was not yet connected is superseded by `PHASE_5.md`: per-tick hard-risk evaluation, decision-only position closes, entry snapshots, and learned-state model exits are now wired into the live handler.
- B-002 remains open, so new entries and model-derived exits remain disabled until the daily realized-loss source is defined. Stop-loss and maximum-hold hard-risk exits are still enforced per tick.
- Latest Rust workspace and Axum–Drogon integration verification is recorded in `PHASE_5.md` and `PHASE_6.md`.
