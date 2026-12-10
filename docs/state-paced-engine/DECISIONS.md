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

## Phase 1 — Storage contracts

- The service-owned contract module uses dimension-parameterized summaries and records; V1 is a seven-coordinate alias. The schema carries explicit dimensions so deserialization cannot silently reinterpret a differently dimensioned summary.
- Adaptive V2 remains a separate 13-coordinate learner. Similar feature names do not authorize implicit mapping where definitions or units differ; no V1/V2 coordinate merge or learned-influence enablement is made here.
- set_relation_ledger is retained only as bounded correction/audit data, not as a market replay source. Detailed paper-session runs/decisions/trades and market dataset manifests move to local research archives; Mongo retains only current paper session state and bounded aggregate summaries.
- Proposed indexes are additive unique/query/TTL indexes on the new compact collections. They are not created until their startup path and query patterns are implemented; no index operation has been run against a database.
- notifications and set_relation_ledger are bounded by explicit retention policy; email_verification_codes retains its existing TTL semantics.


## Phase 2 — Accumulator semantics

- Welford co-moments are stored as a row-major centered D×D matrix; sample covariance is derived only when needed by dividing by n−1. Raw observations are never retained.
- Chan merging is allowed only for chronologically adjacent partitions/windows with matching dimensions. Cross-boundary feed gaps are included in the merged validity statistics.
- Exponential decay is represented as relative weights with newest window weight 1.0 and older weights halved per configured half-life; this does not mutate the underlying sufficient statistics.


## Phase 3 — Recovery and idempotency

- A checkpoint is replaced atomically with one upsert keyed by session_id; TTL is a crash-safety fallback, while normal session completion explicitly deletes the checkpoint.
- Active checkpoints are validated and loaded before the server begins accepting new events. A malformed checkpoint fails startup closed rather than silently restarting a session from empty state.
- Decision IDs are deterministic over session ID, symbol, window boundary, and model version; persistence uses a unique key and insert-only upsert semantics to tolerate retries.
- The legacy event-log startup replay remains active until Phase 4 has moved ingestion to checkpoint-backed state. This avoids creating a recovery gap during the transition.

- Checkpoints may carry one pending compact decision. Recovery uses insert-once persistence and clears the marker only after the decision write succeeds, closing the crash interval between checkpoint and decision persistence.


## Phase 4 — Live state ownership

- A live session is keyed by venue and symbol and has one checkpoint document. The checkpoint is refreshed per accepted event so an in-progress five-minute window survives process restart; raw event payloads are not retained.
- The checkpoint includes compact SymbolState fields needed to resume feature calculation, but the recent-return sample deque remains excluded. The adaptive 13D state is a separate typed field and is never merged into the seven V1 coordinates.
- The active session cache is capped at 256 by default. Expired entries are pruned from process memory and Mongo TTL removes stale checkpoint documents.
- The live handler persists a boundary decision with a pending marker before the insert-once decision write, then clears the marker. This is the chosen crash protocol in lieu of a cross-collection transaction.
- The 5-minute engine evaluation uses only completed summaries; the event that crosses a boundary is accumulated into the next window and cannot leak into the previous window's decision.
- Paper session detailed outputs are no longer stored by live ingestion. Current paper session state remains upserted; local research archive implementation is deferred to Phase 6.
