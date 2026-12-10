# Phase 6 — Window sources and window-at-a-time backtesting

**Status: IMPLEMENTED — synthetic-only pending B-001 source authorization.**

## Implemented

- Added the sequential `WindowSource` contract and the `LiveStream` adapter
  boundary.
- Added `HistoricalWindowSource` for ordered historical/synthetic events and
  `LiveWindowSource` for a strictly ordered live stream.
- Added `MongoHistoricalWindowSource`, a read-only provider-neutral adapter
  over the canonical MongoDB event collection. Callers supply provider,
  optional dataset identity, venue, symbol, data mode and a bounded time range.
  It reads only exact-provider `historical_only=true` events in
  `(ts_ms,event_id)` order, enforces a bounded result count, and rejects
  mismatched provenance, range violations and non-monotonic events.
- Source validation rejects mixed symbol/venue data, invalid timestamps,
  duplicate/out-of-order event keys, non-finite values, and invalid price/book
  observations.
- The state-paced runner consumes one event at a time. It uses the same
  `MomentAccumulator<7>` and `WindowRing<7>` as live state-paced ingestion;
  it does not maintain a second `ReplayState` accumulator.
- Each completed five-minute window is evaluated before the boundary event is
  added to the next window's accumulator. The boundary event may supply the
  live observation for the decision, while the learned state comes only from
  completed windows. This preserves the no-lookahead contract.
- The first 60 minutes are learning-only. Entry eligibility requires at least
  30 observations in each valid window and at least 8 valid windows in the
  12-window ring.
- A rolling SHA-256 dataset digest includes the run scope and each consumed
  event. Run metadata includes the hash, provider and optional dataset identity,
  source range, model/config identity, and `data_mode`.
- `backtest_runs` persistence is insert-once under a unique `run_id` index.
  Retries do not create duplicate run metadata.
- An authenticated synthetic-only runner endpoint creates deterministic
  fixtures for integration testing. It does not persist raw fixture events,
  simulate broker fills, claim PnL, or submit orders.

## Provider selection

Exness is the only selected provider profile for the initial forex pass. Other
providers remain documented as commented/inactive choices; their existing
adapters are not disabled globally. The generic Mongo source contains no
Exness-specific API or parser logic. Exness historical quote data must be
labeled `proxy`, not `trade_level`. The Mongo adapter is committed but the
real-source runner endpoint and integration tests remain outstanding.

## B-001 source constraint

No Binance Vision archives have been downloaded, cached, ingested, or used.
The real-source adapter remains disabled until the user chooses and authorizes
one of the recorded alternatives:

1. Written provider license for Qoin's intended commercial use.
2. A paid vendor with the required individual trades/aggressor-side and
   open-interest coverage.
3. Recording Qoin's own live feed to local archive files with the existing
   recorder; this provides forward coverage only.

See `docs/state-paced-engine/BLOCKERS.md` — B-001 and the alternatives in
`DECISIONS.md`.

## Verification

- Rust workspace run `48614634386` at branch head
  `74713d96fc9fd75dc77de340548515111379b8db` passed state-paced formatting,
  Clippy, and workspace tests.
- Axum–Drogon MongoDB integration run `48614634226` passed against disposable
  MongoDB. It verified 390 synthetic events across 13 five-minute windows,
  12 boundary decisions, 11 learning-only WAIT decisions, the first eligible
  decision at the 60-minute boundary, synthetic data-mode metadata, a SHA-256
  dataset hash, idempotent `backtest_runs` persistence, and no corresponding
  writes to `market_events`.
- Source tests cover chronological ordering, live stream adaptation, source
  validation, shared window accumulation, learning-only behavior, and
  deterministic dataset/run identity.
- No real historical source, production database, broker credential, or order
  was used.

## Remaining

1. Keep the Exness importer opt-in and do not run real history until B-001 data-rights approval is resolved; the source adapter itself is read-only.
2. Do not treat synthetic output as trading-performance evidence.
3. Phase 7 must retire the legacy replay/backfill pipeline without deleting
   existing database records.
