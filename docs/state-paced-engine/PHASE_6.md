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
- The authenticated synthetic-only runner endpoint remains for deterministic
  integration testing. A separate authenticated Mongo state-paced endpoint now
  reads preserved historical-only records through the provider-neutral source;
  it does not restore retired import routes, write raw events, simulate broker
  fills, claim PnL, or submit orders.

## Provider selection

Exness is the only selected provider profile for the initial forex pass. Other
providers remain documented as commented/inactive choices; their existing
adapters are not disabled globally. The generic Mongo source contains no
Exness-specific API or parser logic. Exness historical quote data must be
labeled `proxy`, not `trade_level`. The authenticated runner endpoint is now
connected to the read-only Mongo adapter. It can replay only historical records
already preserved in the retired `market_events` collection; Phase 7's
historical import routes and raw-event write paths remain retired. Actual data
availability, schema compatibility, licensing and current-head CI remain
acceptance gates.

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
- No production database, broker credential, or order was used. The endpoint
  was not exercised against a production dataset.

## Remaining
- Verify a preserved, authorized historical-only Mongo dataset exists and its
  top-level provider/venue/symbol/event fields match the source contract.
- Do not restore retired market-data import routes or create startup indexes
  on the legacy `market_events` collection as part of this read-only endpoint.

1. Keep the Exness importer opt-in and do not run real history until B-001 data-rights approval is resolved; the source adapter itself is read-only.
2. Do not treat synthetic output as trading-performance evidence.
3. Phase 7 must retire the legacy replay/backfill pipeline without deleting
   existing database records.

## Live and historical 3D visualization integration (2026-12-10)

- The existing live `/internal/events` handler applies accepted provider-normalized events to the state-paced session and publishes `market.update` through the shared WebSocket broadcast. The web and mobile app shells already consume that stream and update the selected instrument's `QoinMarketState` and current decision.
- Web `MechanicsScreen` and mobile `MobileMechanicsScreen` now feed those changing live market-state values (order-flow imbalance, liquidity imbalance, EWMA volatility, funding, open-interest change, liquidation pressure, and basis) into the authenticated, visualization-only 3D simulation endpoint. This updates geometry between five-minute decision boundaries while leaving seven-force decision math unchanged.
- Both clients use a trailing throttle with one pending timer and latest-snapshot semantics, preventing continuous market ticks from starving simulation or creating one request per tick. Out-of-order simulation responses are ignored; last valid geometry is retained on request failure.
- Historical replay continues to use recorded per-event mechanics positions when present; it does not run the live-state simulation over replay frames.
- The renderer is provider-neutral: it consumes canonical market state and decisions, not vendor-specific payloads. The upstream event's venue/provider remains provenance.
- This is live market-state/decision visualization, **not live broker execution**. The state-paced live handler still persists `execution_mode=decision_only` and `broker_order_submitted=false`; unresolved B-002 and execution readiness controls remain authoritative. Do not route real orders from the visualization endpoint.
- Commits: `5c778ff`, `b9e2b12`, `5921d83`, `e530cf1`, `fda4bc6`, `eddf1bd`. GitHub Actions runs for the current head are queued at the time of this note; web/mobile/Rust/integration success is not yet established.
