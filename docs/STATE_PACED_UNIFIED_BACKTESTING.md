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

### Implemented in the current integration

- The provider-neutral HistoricalStream contract and StreamingHistoricalWindowSource validate bounded time range, event ceiling, canonical symbol/venue, finite prices, strict (timestamp,event_id) ordering and proxy/trade-level evidence.
- Exness Forex uses /internal/backtest/state-paced/exness-stream. It fetches bounded M1/M5/M15/M30/H1/H4/D1 candle pages using the linked Exness account, timestamps each observation at the completed candle close to avoid lookahead, verifies account currency against instrument profit currency, and reads the provider's verified base/quote currency, contract size, point precision, minimum volume and volume step from instrument conditions. Contract size is applied to simulated notional/PnL and output prices are normalized back to quote units; simulator quantities are broker lots. It also reads account candle-page and REST rate limits, paces requests across both passes, converts observed bid/ask candles to proxy events, and does not invent volume, aggressor side or depth.
- MT5 brokers (HFM, XM, FXPesa and FXTM) use /internal/backtest/state-paced/mt5-stream. The adapter fetches historical ticks in bounded time slices, bisects a slice only when the bridge reports its 5,000-tick limit was exceeded, and preserves provider quote/last/real-volume/side fields only when actually present. It verifies the broker-reported instrument classification, requires the instrument quote currency to match the account currency, and applies the broker contract multiplier to simulated notional/PnL. Backtesting currently accepts Forex and Equity/ETF instruments only. Generic derivatives, derivative CFDs, indices, commodities, crypto, fixed income and other MT5 classifications are rejected because the current simulator lacks their required contract, settlement and margin metadata.
- Binance USD-M derivatives use /internal/backtest/state-paced/binance-usdm-stream. The adapter pages aggregate trades by provider ID, validates page continuity and preserves actual trade size and taker side. It also merges 1-hour mark-price closes, historical funding-rate observations and 1-hour open-interest observations where Binance retains them (open-interest history is limited to the recent 30-day window). Liquidation events and index-price history are not yet supplied.
- The public C++ gateway proxies Exness, MT5, Binance USD-M and a Binance Spot route. The Spot handler deliberately returns HTTP 422 because live ingestion has no CryptoSpot seven-variable decision profile; the frontend disables Spot backtesting. The Axum COIN-M ingestion adapter exists, but its handler deliberately returns HTTP 501 and there is no public Drogon COIN-M route until inverse-contract accounting is implemented. The web BacktestPanel calls only enabled provider routes, requires a linked broker account for Exness/MT5, and does not fall back to Mongo history for an unsupported provider. The decision-window duration is selectable in minutes; Exness candle interval is selectable from M1 through D1, and its default decision window scales to at least 30 candles (30 minutes for M1). Provider-specific feed-gap tolerance is adjusted to the selected candle cadence and broker session closures.
- replay_with_state_paced_decisions() now sends only committed state-paced boundary decisions into the existing causal fill/portfolio simulator. It maps each decision to the exact source event ID. The legacy event-by-event decision engines are not called by this path. The simulator supports fees, slippage, latency, participation, partial fills, cash/equity and quote-based fills; quote-only fills explicitly assume sufficient top-of-book size when a provider omits displayed depth.
- Provider-backed backtests now resolve the same validated canonical instrument definition by exact venue/native symbol that live ingestion uses. The canonical market class selects the profile and canonical instrument ID; missing definitions, mismatched MT5 contract class/currency/multiplier, and classes without a live profile fail closed. The state-paced runner also rejects provider streams without both a market profile and canonical instrument ID. Synthetic fixtures remain isolated from this provider gate.
- Live and backtest market mechanics both require complete 7/7 observed profile coverage plus valid spread evidence. Forex lacks `order_flow_imbalance` when the provider supplies only candles/quotes, `liquidity_spread` without observed depth, `rate_differential`, `macro_divergence`, `session_momentum` and `currency_risk_pressure`; quote/candle price returns can supply `realized_volatility` when at least two causal returns exist. Stocks lacks `equity_order_flow` when the feed omits aggressor-side classification (the current Finnhub trade stream does), `market_depth_liquidity`, `earnings_revisions`, `valuation_pressure`, `sector_relative_strength` and `institutional_short_flow`; price returns can supply `realized_volatility`. Unsigned trade prints are excluded from directional order-flow calculations. USD-M historical replay can observe `open_interest_change`, `funding_pressure` and `derivative_order_flow`, but lacks historical liquidation events, `options_implied_volatility`, `put_call_pressure` and true spot-versus-futures `futures_basis_carry`. Mark-price-versus-last-trade premium is not mislabeled as futures basis. Feature observations now retain their own source timestamps and freshness limits; unrelated newer events cannot refresh stale funding, OI, liquidation, flow, book or volatility observations. These profiles remain WAIT until every required source is present. The backtest does not synthesize missing variables or bypass the live gate.
- Provider routes make one on-demand provider pass. A bounded in-memory event tape is captured while the state-paced runner constructs decisions; the simulated executor consumes that exact tape, so no second network read or raw-history Mongo write is needed. The event count is capped by max_events. They persist only owner-scoped compact run metadata/metrics in backtest_runs.
- Legacy Mongo replay, Mongo state-paced replay, synthetic backtests, Mongo walk-forward replay and historical Exness/MT5/Binance import/backfill routes now return HTTP 410. Existing Mongo history is not deleted by this change; it is simply no longer an eligible backtest source.

### Remaining limitations — not production-complete yet

- The execution pass currently materializes a bounded ReplayEvent vector (maximum is configurable up to 1,000,000 events) before calling the simulator. Provider fetch is paged and bounded, but the execution simulator itself is not yet a constant-memory streaming consumer.
- Exness currently supports Forex candle proxy history, not trade-level tick history.
- Binance Spot aggregate-trade ingestion exists, but its backtest handler returns HTTP 422 until live CryptoSpot mechanics are implemented. Binance USD-M backtesting is limited to unit-multiplier, quote-settled perpetual swaps; dated quarterly futures are rejected until expiry/settlement execution is modeled. It supplies aggregate trades and historical funding, plus 1-hour open-interest history only within the provider's recent 30-day retention. COIN-M has partial Axum ingestion code for aggregate trades, funding, mark prices and recent open interest, but execution is explicitly disabled with HTTP 501 and no public gateway/frontend route is enabled until inverse-contract P&L, fees, funding and base-asset settlement are modeled. Liquidation events and index-price history are not yet supplied. Binance Options historical backtesting is not yet implemented.
- MT5 coverage is broker-instrument dependent. It is not a universal exchange-equities feed; stock support means the broker's own Equity/ETF instruments, including broker-listed stock CFDs only when the provider classifies them as Equity/ETF. Instrument-class verification is performed against the broker specification. Corporate actions, dividends, exchange calendars and borrow/short availability are not yet integrated.
- Cross-currency portfolio conversion, multi-instrument synchronized portfolios, leverage/margin, Exness/MT5 lot minimum and step enforcement, Binance USD-M exchange minQty/step enforcement, broker-specific commission schedules, tick-size rounding of simulated fills, swap/borrow settlement, derivatives expiry/settlement and equity corporate-action accounting remain incomplete. Exness quantities are simulated in broker lots with verified contract-size scaling, but its minimum volume and volume step are reported rather than enforced; MT5 likewise reports minimum quantity and quantity step without enforcing them. Exness Forex and MT5 Forex use signed long/short positions; MT5 Equity/ETF backtests are long-only because broker borrow/short availability is not verified. Binance USD-M supports signed long/short positions under a 1x cash-equivalent model with funding cashflows, not leverage, maintenance margin or liquidation. Binance Spot is fully funded and long-only. COIN-M remains disabled. Quote-only providers use a bounded per-quote fill cadence when depth is absent; Binance aggregate volume is a participation proxy, not order-book depth. Missing source fields are not fabricated.
- The older Mongo-backed route remains in Axum for compatibility, but the updated web BacktestPanel no longer uses it as a fallback.
- Rust/frontend/gateway CI and provider-backed end-to-end tests must pass on the final master head. No deployment or production readiness is claimed until that evidence exists.

The implementation has moved beyond the original Mongo-only/decision-only design, but the complete cross-asset execution and accounting acceptance criteria below are still open.

## Acceptance gates

- [ ] Provider adapters for supported Forex, derivatives and stock data sources, with explicit capability/licensing metadata. Binance USD-M is enabled through the frontend, Drogon gateway and Axum. Binance Spot is disabled for backtesting (422) until its live CryptoSpot profile exists. COIN-M ingestion code is partial and intentionally unavailable (501, no public gateway route) pending inverse-contract accounting. Binance Options and broader independent stock feeds remain open.
- [ ] Public gateway and Axum routes stream directly from provider adapters; no raw historical-event MongoDB writes on the backtest path.
- [ ] Frontend asset-class/instrument/provider/range/resolution controls call the unified endpoint.
- [ ] State-paced decisions are the sole decision source for every asset class.
- [ ] Shared simulator consumes state-paced decisions with causal fills and instrument-aware costs, margin, funding/dividends and FX conversion.
- [ ] Single-instrument and synchronized multi-asset portfolio tests pass.
- [ ] Tests cover pagination gaps, duplicate/out-of-order events, rate limits, provider disconnect/resume, missing fields, stale quotes, no-look-ahead, bounded memory and event ceilings.
- [ ] Raw stream data is not persisted; compact run records are owner-scoped, deterministic and retention-bounded.
- [ ] Exact-master Rust, frontend, gateway and provider-adapter CI passes before deployment.
- [ ] Backtesting never submits live broker orders. Live-money execution remains a separate explicitly authorized capability with its own gates.

## Provider-stream backtest usage
Use the provider catalogue first: `GET /api/v1/backtest/providers`. Submit a supported provider request through `POST /api/v1/backtest/run` with `provider` and the provider's request fields. The web picker derives asset class, account requirement, event cap and data mode from this catalogue.
- Alpaca: `provider=alpaca`, `symbol`, `from_ms`, `to_ms`, optional `max_events`; five-minute split-adjusted OHLCV proxy observations.
- Exness: `provider=exness`, linked `account_id`, `instrument`, `asset_class`, `timeframe`, range and optional execution assumptions.
- Binance USD-M: `provider=binance_usdm`, `symbol`, range, optional event/window limits and execution assumptions.
- Binance Spot: ingestion code exists, but the web provider selector remains blocked with an explicit CryptoSpot decision-profile message.
- Binance COIN-M: `provider=binance_coinm`, `symbol`, range and optional execution assumptions; UI selection remains blocked pending the inverse execution profile.
Autonomous checkpoint sessions use `POST /api/v1/backtest/sessions` with the same provider/request pair and a bounded duration. Backtests never submit live orders.
Walk-forward, parameter sweep, and decision-level replay endpoints are not yet registered; the current validation module provides only leakage-safe fold planning and in-sample sweep primitives.
