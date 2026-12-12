# Unified on-the-fly state-paced backtesting

## Product rule

Forex, derivatives and stocks use one authoritative state-paced decision engine for historical backtests. Asset-class-specific adapters normalize provider history into the canonical `MarketEvent` contract; they do not contain strategy decisions. Backtest runs must not call the legacy replay decision engines as an alternate authority.

Historical market events are streamed in bounded pages and processed incrementally. Raw historical ticks, quotes, candles, order-book updates and provider payloads are transient inputs and are not written to MongoDB by the backtest path. MongoDB remains the durable store for users, financial records, execution records, compact backtest run metadata, result summaries and auditable provenance.

## Runtime contract

1. The frontend submits asset class, canonical instrument, provider, venue, date range, resolution/data mode and simulation assumptions.
2. The backend authenticates the owner and resolves the requested instrument against the canonical instrument catalogue.
3. A provider adapter fetches historical data using bounded pagination/streaming. It enforces provider credentials, rate limits, retention, licensing, retries and cursor continuity.
4. The adapter maps provider records into canonical `MarketEvent` values. It must preserve source timestamps, sequence/event IDs, bid/ask, observed trade size and aggressor side only when actually supplied, and instrument-specific fields.
5. `StreamingHistoricalWindowSource` validates event identity, instrument/venue scope, finite numeric values, range bounds, event-time ordering, data mode and a hard event ceiling.
6. `run_state_paced_backtest()` is the only strategy decision authority. It uses the same configured state-paced windowing, warm-up, rolling accumulators, seven-force vector evaluation and learned/live weighting as the live state-paced engine.
7. A state-paced decision is handed to the shared deterministic simulated execution/portfolio layer. The simulator must consume only later executable observations; apply spread/side, latency, liquidity/participation, partial fills, fees, slippage, impact, funding/dividends/corporate actions where applicable, contract multipliers, margin and FX conversion; and maintain positions, cash, equity and risk.
8. At completion, raw stream buffers are dropped. The backend persists a compact result, configuration, provider/dataset identity, source digest, assumptions, and reproducibility metadata.

## Asset-class normalization requirements

### Forex
- Normalize base/quote currencies, broker symbol aliases, venue/session and pip/tick/lot specifications.
- Quote-only sources (including Exness quote history) are proxy mode. Do not fabricate traded volume, aggressor side or order-book depth.
- Model bid/ask execution, spread, lot sizing, leverage/margin, swap/rollover and account-currency conversion.

### Derivatives
- Normalize underlying, contract type, expiry, strike, multiplier, tick/lot size, settlement and margin model.
- Preserve trades, bid/ask/depth, mark/index prices, funding, open interest and liquidation events only when supplied by the source.
- Model contract multipliers, expiry/settlement, funding, margin and liquidation constraints. Missing fields must be explicitly marked unavailable, never synthesized as observed data.

### Stocks
- Normalize exchange, ticker, quote currency, tick/lot size, trading calendar, session, auction/halts and instrument status.
- Preserve trades and quotes with their source timestamps and available sizes.
- Apply point-in-time split/dividend/corporate-action adjustments without look-ahead; model commissions, exchange fees, borrow/short availability and FX conversion where relevant.

## Cross-asset portfolio rules

- A run may contain one instrument or a synchronized multi-instrument portfolio.
- All instruments feed the same state-paced decision engine configuration, with instrument-aware normalization and risk constraints.
- Portfolio simulation maintains cash by currency, marks, exposure, contract/share/lot quantities, margin and FX conversion.
- Do not compare raw quantities across asset classes. Use normalized notional, risk and instrument specifications.
- Missing or stale marks, FX rates, contract metadata, corporate actions or execution liquidity must be reported and must block unsupported calculations rather than silently defaulting.

## Storage and reproducibility

Persist only compact run-level information and bounded result summaries in MongoDB: owner, run ID, asset class/instrument scope, provider and dataset provenance, requested and actual time range, resolution/data mode, event/window/decision counts, dataset digest, state-paced configuration/version, simulator/risk assumptions, metrics and completion/error state. Detailed per-event payloads and unbounded equity/frame/fill arrays must not be persisted without an explicit bounded retention policy.

## Implementation status on master

- Added the provider-neutral `HistoricalStream` contract and `StreamingHistoricalWindowSource` adapter in `backend/rust-axum/src/state_paced_backtest.rs`. It validates ordered canonical events, bounded range and event count, and proxy/trade-level data semantics before passing events to the existing state-paced runner.
- Added a bounded-stream adapter regression test.
- The existing production historical endpoint still constructs `MongoHistoricalWindowSource`; no production Forex/derivatives/stocks provider adapter is yet wired to `StreamingHistoricalWindowSource`.
- The existing state-paced runner emits decisions but does not yet drive the full simulated execution/portfolio lifecycle. The legacy replay simulator has execution mechanics, but its decision path is separate; it must be refactored to consume state-paced decisions, not used as a second strategy engine.
- Therefore the architecture is not yet complete or production-ready. Do not describe on-the-fly provider history, unified execution simulation, or all-asset-class integration as finished until the acceptance gates below pass.

## Acceptance gates

- [ ] Provider adapters for supported Forex, derivatives and stock data sources, with explicit capability/licensing metadata.
- [ ] Public gateway and Axum routes stream directly from provider adapters; no raw historical-event MongoDB writes on the backtest path.
- [ ] Frontend asset-class/instrument/provider/range/resolution controls call the unified endpoint.
- [ ] State-paced decisions are the sole decision source for every asset class.
- [ ] Shared simulator consumes state-paced decisions with causal fills and instrument-aware costs, margin, funding/dividends and FX conversion.
- [ ] Single-instrument and synchronized multi-asset portfolio tests pass.
- [ ] Tests cover pagination gaps, duplicate/out-of-order events, rate limits, provider disconnect/resume, missing fields, stale quotes, no-look-ahead, bounded memory and event ceilings.
- [ ] Raw stream data is not persisted; compact run records are owner-scoped, deterministic and retention-bounded.
- [ ] Exact-master Rust, frontend, gateway and provider-adapter CI passes before deployment.
- [ ] Backtesting never submits live broker orders. Live-money execution remains a separate explicitly authorized capability with its own gates.
