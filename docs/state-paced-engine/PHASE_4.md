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

- GitHub PR CI at commit e33e68e6b282e365aa2bf0bc09dd25794cb812b6 completed the state-paced module formatter, workspace Clippy, and workspace tests successfully.
- The preceding integration build at commit d08ad9d04e155c8633c62386ae1810c2614e7536 failed on two compile issues (missing strategy_key in DecisionRecord and an invalid PartialEq derive through SymbolState). Both were fixed in e33e68e6b282e365aa2bf0bc09dd25794cb812b6.
- Additional Phase 4 hardening commits after that successful run (shared adaptive weights, active-session cap/pruning, and expired-checkpoint filtering) still need a fresh CI run.
- The formatter currently formats the new state-paced module in CI; the repository-wide cargo fmt --all -- --check baseline still reports unrelated existing formatting differences. The full workspace formatting state is not certified clean.
- No real MongoDB database, broker account, credential, or order was touched.

## Remaining

- Re-run CI against the current branch head, including the Axum/Mongo integration workflow, and update its event-flow assertions for checkpoint-only persistence.
- Add the hard-risk and position lifecycle in Phase 5. Until then this path is decisions-only and cannot authorize execution.
- Retire remaining backfill and research writers in Phase 7.
