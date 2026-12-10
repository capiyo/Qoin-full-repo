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

## Binance USD-M historical data source verification

Checked 2026-12-10 against Binance's public documentation and public-data repository:

- **Individual market trades:** Binance Vision publishes USD-M Futures `trades` files in daily/monthly archives. The official repository documents the columns as trade ID, price, quantity, quote quantity, time, and `isBuyerMaker`. This is the preferred trade-level source; preserve each raw trade row and derive taker side as sell when the buyer was maker, buy otherwise. Do not collapse these into candles.
- **Aggregate trades:** Binance Vision also publishes `aggTrades` daily/monthly archives. These group market fills by same price and taking side over 100 ms; retain them only when that aggregation is explicitly acceptable. They are not equivalent to individual fills.
- **REST history limits are not a reliable substitute for the archive:** the current USD-M `/fapi/v1/aggTrades` reference says queryable history is limited to the past 48 hours, while Binance's 2024 API update announcement says the endpoint would support history up to one year. The current docs and historical announcement conflict. The `/fapi/v1/historicalTrades` reference requires an API key, and Binance announced in 2025 that pre-2025-03-01 market history would no longer be available through that endpoint; use the public Vision archive instead.
- **Open interest REST history:** `/futures/data/openInterestHist` supports 5m and larger periods, max 500 rows per request, but only the latest 1 month is available. The API omits periods with no trades rather than backfilling them.
- **Open interest archive:** Binance Vision exposes USD-M daily `metrics/<SYMBOL>/<SYMBOL>-metrics-YYYY-MM-DD.zip` files. The schema includes `create_time`, `sum_open_interest`, and `sum_open_interest_value` at five-minute cadence (288 expected slots/day), plus positioning/flow ratios. This is the viable historical OI path beyond the REST endpoint's one-month window. Coverage is not guaranteed gap-free: Binance's public-data issue tracker contains reports of missing and duplicate metrics timestamps. The official public-data README does not publish a guaranteed first/last date for every symbol, so Phase 6 must inventory each symbol's actual archive objects and checksums before accepting a backtest range; never forward-fill missing OI as if observed.
- **Coverage policy:** do not claim a universal archive history depth. Determine it per symbol by enumerating/probing daily or monthly objects and validating checksums. Require complete trade coverage and explicit OI missingness/gap validation for the selected range. If a required V1 input cannot be supported, the range is not eligible for a trade-level performance run.
- **Licensing:** Binance Vision publishes dataset terms separately; verify permitted use before redistributing or publishing derived datasets/results.

Primary references:
- Binance USD-M REST market-data docs: https://developers.binance.info/en/docs/catalog/core-trading-derivatives-trading-usd-s-m-futures/api/rest-api/market-data
- Binance public-data README and futures trade schemas: https://github.com/binance/binance-public-data/blob/master/README.md
- Binance public-data metrics archive issue/schema discussion: https://github.com/binance/binance-public-data/issues/211
- Binance metrics continuity reports: https://github.com/binance/binance-public-data/issues/484 and https://github.com/binance/binance-public-data/issues/546
- Binance API update notice (aggTrades history): https://www.binance.com/en/support/announcement/detail/95fb333ab1594094b07dbcd88fa7397b
- Binance historical market data API change (historicalTrades): https://www.binance.com/en/support/announcement/detail/f04e986e02464015b3e85d5ef76cbb2a
- Binance Vision dataset terms: https://github.com/binance/binance-public-data/blob/master/TERMS_AND_CONDITIONS.md

## License gate for Binance Vision

Binance Vision Dataset Terms v1.0 (last updated 2026-08-26) grant a CC BY-NC-SA 4.0 non-commercial license. Sections 4.1–4.4 restrict use to personal/non-production or other non-commercial research and prohibit integration into commercial financial products or trading-bot platforms without a separate written enterprise data license. Therefore the Binance USD-M archive adapter must remain disabled for Qoin commercial/production use until written authorization is recorded. Phase 6 can proceed with the generic source contract and synthetic/mock fixtures only. See `docs/state-paced-engine/BLOCKERS.md` (B-001).

## Phase 6 — Real trade-level source alternatives (B-001 remains open)

No Binance Vision archive is to be downloaded, cached, ingested, or used while B-001 is open. The generic source contract and window-at-a-time runner must be developed and tested only with deterministic synthetic fixtures until the user selects and authorizes a real source.

The available real-source alternatives are:

1. **Written provider license:** obtain written authorization from Binance that explicitly covers Qoin's intended commercial/production use of the required USD-M trade-level and open-interest datasets, including derived signals and backtests.
2. **Paid market-data vendor:** select a vendor whose contract explicitly permits Qoin's commercial/production use and whose feed provides individual trade records with aggressor-side information plus the required open-interest series and coverage metadata.
3. **Record our own live feed:** use the existing live-feed recorder to write the required trade-level and open-interest observations to local archive files, with event-time ordering, source metadata, gap reporting, and rolling checksums. This establishes forward coverage only; it does not create missing historical data.

The user will choose among these alternatives. No choice is implied by this record, and no provider-specific adapter may be enabled before the corresponding permission and data-coverage requirements are verified.

## Phase 5 — Weighted entry and position-risk configuration

- The state-paced entry score is `entry_score = w_learned * f(S_learned) + w_live * g(S_live)`, with defaults `w_learned = 0.20` and `w_live = 0.80`. The wrappers consume the existing V1 engine `Signal.score` outputs; they do not alter the seven-force engine math.
- The existing angular trigger and threshold remain unchanged and are evaluated against the learned-state signal (`S_learned`). The live-state signal contributes its existing score to the weighted entry score; it does not replace the learned-state angular gate.
- State-paced V1 weights are independent of the adaptive V2 learner's environment settings. Only `QOIN_STATE_PACED_LEARNED_WEIGHT` and `QOIN_STATE_PACED_LIVE_WEIGHT` may override them.
- No position-risk numeric defaults are inferred. Stop-loss bps, maximum hold milliseconds, daily-loss cap bps, relationship-decay angle, and position size must be supplied together through `QOIN_STATE_PACED_STOP_LOSS_BPS`, `QOIN_STATE_PACED_MAX_HOLD_MS`, `QOIN_STATE_PACED_MAX_DAILY_LOSS_BPS`, `QOIN_STATE_PACED_MAX_RELATIONSHIP_ANGLE_RADIANS`, and `QOIN_STATE_PACED_POSITION_SIZE`. If absent, position management remains disabled.
- The daily realized-loss bps input still requires a user-defined scope, denominator, aggregation/timezone, and source; see B-002. Do not infer it from position PnL.
