# State-Paced Engine Decisions

## Phase 0 — Safety baseline

- Work is isolated on `state-paced-engine`, created from `master`. No changes are made to `master`.
- The authoritative seven-force implementation in `backend/rust-axum/crates/qoin-vector-engine` is read-only throughout this migration.
- The legacy Binance and MT5 historical backfill flags are opt-in. Missing or unrecognized values are treated as disabled.
- Explicitly enabling either legacy historical backfill worker is a deliberate exception: startup logs a warning that the worker can write historical market data to MongoDB. Keep both flags unset or false during the migration.
- No MongoDB database, collection, index, or document was accessed or modified by this phase.
- No backend SQLite code was changed in this phase.
- The migration will preserve existing financial, wallet, payment, broker-order, and broker-fanout idempotency behavior.
- Runtime/build verification must be performed in a Rust-capable checkout. GitHub file operations alone cannot establish that `cargo fmt`, `cargo clippy`, or `cargo test` pass.

## Defaults selected where the mission permits a choice

- Decisions are evaluated on a sliding 12-window ring at each five-minute boundary, with exponential decay applied to older summaries.
- The seven V1 coordinates remain distinct from the adaptive learner's 13 V2 coordinates. Any adapter between them must be explicit and must not mutate either feature definition.
- Historical candle-derived proxy data may be used for plumbing tests only and must be labeled `proxy`; it is not strategy-performance evidence.
- Until a historical source proves it supplies all required inputs with adequate history, a backtest is not considered trade-level equivalent to live operation.