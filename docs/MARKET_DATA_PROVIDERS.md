# Market-data providers and adapter contract

Qoin's decision engine consumes normalized observations. It must not depend on an exchange-specific SDK, symbol format, authentication scheme, or transport. Each provider adapter owns its connection lifecycle and translates observations into the shared `MarketEvent` shape before submitting them to the internal Axum ingestion route.


## Qoin market taxonomy and instrument identity

Qoin's instrument model is multi-market. Forex, equities, ETFs, indices, commodities, fixed income, futures, options, forwards, perpetual swaps and crypto spot are explicit market classes. These classes are not provider labels: a provider can cover multiple classes, and multiple providers can cover the same class.

The Axum service now contains a provider-neutral instrument-definition contract in `src/market_instrument.rs`. It separates Qoin's stable instrument identity from the venue's native symbol and preserves venue, currencies, contract multiplier, tick size, quantity step, underlying instrument, expiry, option strike/right and settlement type. Validation is market-aware:
- Forex and equity instruments do not acquire derivative expiry or option terms.
- Futures and forwards require an underlying, expiry and settlement semantics.
- Options require an underlying, expiry, strike, call/put right and settlement type.
- Perpetual swaps require an underlying and settlement semantics and must not be assigned a fabricated expiry.

This is the typed contract foundation. It does not yet mean that every instrument is registered in a persistent master, that every market has a live feed, or that any broker can execute it.

### Live multi-market stream semantics

The live provider stream path is already shared by the engine and the mobile/web read-only stream:
- **Equities:** Finnhub WebSocket trade prints for configured symbols such as AAPL, MSFT, NVDA and AMZN. These remain `trade` events; size is retained only when the provider supplies it.
- **Forex, index and commodity references:** Finnhub's configured `OANDA:` namespace is treated as a price observation (`mark_price`), not as an exchange execution. These updates may move price candles but never manufacture traded volume.
- **Broker FX/CFD quotes:** Exness and MT5 bridge streams preserve bid/ask as `book` observations. Exness is account-scoped; MT5 requires the explicitly configured bridge symbols and account allowlists.
- **Crypto spot and derivatives:** Coinbase and Kraken provide spot trade streams; Binance USD-M provides crypto derivatives trade/mark/funding/open-interest/liquidation observations.

The shared stream startup gate requires `QOIN_LEDGER_MAINTENANCE_TOKEN` (a secret string of at least 32 characters). Finnhub additionally requires `FINNHUB_API_KEY`; its subscription list is configurable through `QOIN_FINNHUB_STREAM_SYMBOLS`. MT5 and Exness streams are opt-in through their respective `QOIN_*_STREAM_ENABLED` flags and require their broker credentials/bridge configuration. Provider subscriptions are not proof that the provider account has entitlement to every requested symbol; rejected or unavailable subscriptions remain visible in backend logs and must not be interpreted as live coverage.

The mobile dashboard now subscribes to a cross-market watchlist (FX pairs, equities, index/commodity references and crypto instruments) from this same normalized stream. It shows no seeded/random prices. Live order entry remains exposed only for FX pairs with a broker route preview; equities, indices, commodities and derivatives remain market-data/research views until a matching, qualified execution adapter and instrument contract are available.

### Actual market-data coverage

| Market | Implemented data path | Not yet established |
|---|---|---|
| Forex | Exness native account-scoped bid/ask; HFM, XM, FXPesa and FXTM through MT5; Finnhub supplemental | Unified global FX consolidated tape; entitlement-independent access |
| Equities | Finnhub authenticated feed where plan and symbol permit | Direct exchange feeds, complete exchange coverage, full corporate-action-adjusted history |
| Indices and commodities | Finnhub where entitled; broker index/CFD quotes remain source-specific | Universal index-owner or exchange-authorized coverage |
| Futures | Binance USD-M crypto futures feed | Equity-index, rates and commodity futures feeds |
| Options | Black-Scholes valuation research primitive | Live option chains, exchange Greeks, implied-volatility surfaces and historical option trades/quotes |
| Crypto spot | Coinbase Advanced Trade and Kraken Spot trade feeds | Complete historical order books and consolidated cross-venue tape |
| Crypto derivatives | Binance USD-M trade/book ticker/depth/mark/funding/liquidation/open-interest observations | Historical liquidation and full historical L2 book series |

A research pricing model is not a market-data adapter. For example, Qoin's Black-Scholes, futures/forward fair-value and interest-rate-swap NPV primitives do not establish live options-chain, listed-futures or swap-market coverage. Likewise, a broker CFD quote must not be presented as the underlying exchange-traded share, index or futures contract.

## State-paced historical source selection (provider-neutral)

The state-paced runner consumes the common `WindowSource` contract. Its MongoDB implementation is `MongoHistoricalWindowSource`; it does not contain Exness API calls, provider-specific parsing, or write operations. A caller supplies the provider identity, venue, symbol, immutable dataset/manifest identity, bounded time range, and data mode. The query is restricted to matching `historical_only=true` events and ordered by `ts_ms,event_id`. Provider and dataset identity are included in the run scope and reproducibility configuration. Provider-specific ingestion remains outside the runner.

### Provider catalogue for the common source contract

The entries below are selectable only when the relevant adapter, historical importer, event schema, dataset coverage and license are actually available. The catalogue is not an entitlement list.

| Asset class | Existing Qoin adapters / feeds | Additional provider candidates |
|---|---|---|
| Crypto spot | Coinbase Advanced Trade, Kraken Spot, Binance (optional) | OKX, Bybit, Bitstamp, Coinbase Exchange, licensed consolidated feeds such as CoinAPI, Kaiko, Coin Metrics, CoinDesk Data, Tardis.dev |
| Crypto derivatives | Binance USD-M live trades/book ticker/depth/mark/funding/liquidation/open-interest | OKX, Bybit, Deribit, Hyperliquid; licensed derivatives datasets from Databento, Kaiko, CoinAPI, Amberdata |
| Forex | Exness, HFM, XM, FXPesa/EGM Securities, FXTM through MT5; Finnhub supplemental | OANDA, Twelve Data, Massive, institutional FX feeds, Dukascopy, TrueFX, HistData (rights/coverage must be verified) |
| Equities | Finnhub | Massive/Polygon, Alpaca, Databento, exchange-authorized direct feeds, Twelve Data |
| Futures | Current MT5 broker feeds where the terminal exposes the contract; Binance USD-M crypto futures | Databento, Massive futures, CME/ICE/Cboe-authorized distributors and direct exchange feeds |
| Indices | Finnhub where entitled; broker index/CFD quotes remain broker-specific | Index owners and licensed distributors, Databento, Massive, Twelve Data |
| Commodities | Finnhub where entitled; MT5 broker quotes remain broker-specific | Databento, Massive, Twelve Data spot/reference feeds, CME/ICE-authorized futures feeds |
| Rates / macro | No state-paced trade-feed adapter is implied | FRED, central banks, Treasury, IMF, World Bank and licensed macro vendors |
| News / events | Finnhub news/economic calendar | GDELT for open event discovery; licensed news providers for commercial redistribution/use |

### Initial selection profile — Exness only

For the first forex source profile, Exness is the only selected provider. Other providers stay listed above as inactive options; they are not deleted, their existing adapters are not disabled globally, and they are not silently blended into the Exness series. In provider-selection/configuration examples, keep every alternative commented out and leave only the Exness historical source selected:

```text
# provider = binance_usdm
# provider = mt5_hfm
# provider = mt5_xm
# provider = mt5_fxpesa
# provider = mt5_fxtm
# provider = coinbase_advanced_trade
# provider = kraken_spot
# provider = finnhub
# provider = oanda
# provider = twelve_data
# provider = databento
# provider = massive
# provider = alpaca
# provider = dukascopy
# provider = truefx
# provider = histdata
provider = exness_public_tick_history
```

This is a documented selection profile, not a new runtime environment variable. The existing Exness historical importer still has its explicit opt-in guard, and the provider's applicable terms must be verified before real data is imported or replayed. The neutral Mongo source can be reused for any future provider that writes the same canonical historical event contract.

## Implemented adapters on this branch

| Provider | Feed | Data | Configuration | Status |
|---|---|---|---|---|
| Binance USD-M | Combined public WebSocket + REST polling | Trades, best bid/ask, top-20 depth snapshots, mark/funding updates, liquidation events, open interest | `QOIN_BINANCE_STREAM_ENABLED`, `QOIN_BINANCE_STREAM_SYMBOLS` | Implemented |
| Exness | Account-scoped Trader API REST + WebSocket | Bid/ask ticks; no centralized L2 depth or aggressor trade volume in this adapter | `QOIN_EXNESS_STREAM_ENABLED`, Exness account/API secrets | Implemented; requires verified account/API access |
| HFM | MT5 bridge | Bid/ask, top-20 MarketBook depth when supported, latest provider ticks and historical tick reads | `QOIN_MT5_STREAM_ENABLED`, `QOIN_MT5_STREAM_SYMBOLS`, HFM bridge secrets | Implemented; terminal/account required |
| XM | MT5 bridge | Bid/ask, top-20 MarketBook depth when supported, latest provider ticks and historical tick reads | `QOIN_MT5_STREAM_ENABLED`, `QOIN_MT5_STREAM_SYMBOLS`, XM bridge secrets | Implemented; terminal/account required |
| FXPesa / EGM Securities | MT5 bridge | Bid/ask, top-20 MarketBook depth when supported, latest provider ticks and historical tick reads | `QOIN_MT5_STREAM_ENABLED`, `QOIN_MT5_STREAM_SYMBOLS`, FXPesa bridge secrets | Implemented; terminal/account required |
| FXTM | MT5 bridge | Bid/ask, top-20 MarketBook depth when supported, latest provider ticks and historical tick reads | `QOIN_MT5_STREAM_ENABLED`, `QOIN_MT5_STREAM_SYMBOLS`, FXTM bridge secrets | Implemented; terminal/account required |
| Coinbase Advanced Trade | Public WebSocket `market_trades` | Spot trades | `QOIN_COINBASE_STREAM_ENABLED`, `QOIN_COINBASE_STREAM_PRODUCTS` | Implemented |
| Kraken Spot | Public WebSocket v2 `trade` | Spot trades | `QOIN_KRAKEN_STREAM_ENABLED`, `QOIN_KRAKEN_STREAM_SYMBOLS` | Implemented |
| Finnhub | Authenticated WebSocket + HTTP | Equity/FX/index/commodity trades, news and economic calendar | `FINNHUB_API_KEY`, `QOIN_FINNHUB_STREAM_SYMBOLS` | Implemented; requires valid subscription and symbol entitlements |

Each source has a distinct canonical `venue_id`. Spot instruments use venue-qualified engine symbols (for example, `BTCUSD_COINBASE` and `BTCUSD_KRAKEN`) so their rolling state and vector decisions cannot be accidentally blended. Observations from different venues are not merged into one replay: callers must select a venue when histories contain more than one source. Provider source and event identifiers remain attached to stored observations.

## Shared execution instrument contract

The Rust execution domain now has a broker-neutral contract in `backend/rust-axum/src/broker_contract.rs`. It models asset class, native quantity unit, contract multiplier, tick/lot constraints, quote and settlement currencies, broker/account identity, account-currency conversion, normalized orders, broker capabilities and execution reports. The conversion rate and market quote have separate freshness checks; the broker adapter must supply the account-currency margin requirement. The contract does not imply that a broker is connected or that its instruments are currently entitled.

## Normalization requirements

Every new adapter must:

1. Preserve the provider's event time; reject observations whose timestamps cannot be parsed rather than replacing them with receive time.
2. Normalize symbol, side, price and quantity without losing the original venue identity.
3. Generate stable provider-scoped event IDs so retries are idempotent.
4. Validate finite numeric values, non-negative prices and sizes, and valid book relationships before ingestion.
5. Reconnect with bounded exponential backoff and report connection/subscription errors.
6. Never block another provider's task or the vector engine when the source is unavailable.
7. Respect documented rate limits, exchange terms, data licensing and the account's actual entitlements.

## Important coverage limitations

- Binance top-20 depth is a partial snapshot stream, not a reconstructed sequence-checked full L2 order book. Historical L2 depth and historical force-order/liquidation series are not supplied by the current public backfill path.
- HFM, XM, FXPesa and FXTM use MT5 MarketBook only when the broker terminal exposes it for the selected symbol. A `supported=false` response leaves depth unavailable; no synthetic depth is generated. MT5 tick volume is broker-reported and may be tick volume rather than centralized traded quantity.
- Exness supplies account-scoped bid/ask ticks through its native Trader API; the adapter does not claim depth or aggressor trade volume from those quotes.
- The Coinbase and Kraken adapters currently ingest trades only; they do not yet maintain complete level-2 books.
- Binance is the only current source for funding, liquidation and open-interest observations in the live engine. Historical funding and open-interest backfill is available; historical liquidation is not.
- Finnhub's availability depends on a real key, plan, exchange coverage and symbol entitlement. A registry row is not proof that a quote is available.
- The current instrument registry is curated, not a full instrument master. Symbol aliases, currency conversion and contract metadata still need a versioned reference-data service.
- A bounded, resumable Binance USD-M aggregate-trade backfill is available, plus a separate bounded historical funding/open-interest importer. A protected MT5 tick-history importer is available for HFM, XM, FXPesa and FXTM. Coinbase, Kraken, Finnhub and Exness historical imports are not yet implemented. These importers do not provide historical order books or liquidation events.
- Live ingestion stores a server receipt timestamp. An operator-protected per-venue/per-symbol endpoint reports measured ingestion age and source-event lag; historical-only rows are excluded. This is observation telemetry, not an exchange heartbeat or completeness guarantee.
- There is no automatic best-source arbitration or quote failover. Venue histories remain isolated intentionally to prevent invalid mixed-feed backtests.
- Provider health currently reports configured/enabled state, not a complete measured SLO, last-message freshness, sequence-gap rate or entitlement validation.

## Next provider integrations

The adapter interface should expand by market and data entitlement rather than by arbitrary provider count:

- Crypto spot and derivatives: additional exchange spot/derivatives feeds such as OKX, Bybit, Bitstamp and Coinbase Exchange.
- Equities: Polygon, Alpaca and exchange-authorized feeds.
- FX: OANDA and Twelve Data, with clear distinction between indicative and executable quotes.
- Commodities and indices: licensed CME/ICE/Cboe/index-owner data or broker-provided reference feeds.
- Rates and macro: FRED, central-bank, Treasury, IMF and World Bank datasets.
- News: licensed providers plus GDELT for open event discovery.

These are candidates, not active integrations or guaranteed entitlements. Qoin must verify provider contracts, regional availability, redistribution rights, symbol coverage and historical depth before enabling a feed in a paid product.

## Production gates before market-data claims

Do not describe the data layer as institution-grade or complete until it has measured freshness/uptime, gap and sequence monitoring, durable resumable backfill, immutable dataset versions, provider failover tests, clock-skew handling, symbol-master validation, licensed entitlements, and replay coverage reports.


## Immutable research dataset manifests

The Axum research API now exposes an operator-protected dataset snapshot endpoint:

- `POST /internal/datasets` requires the existing `x-qoin-ledger-maintenance-token` header.
- Request fields: `symbol`, `venue`, `from_ts_ms`, `to_ts_ms`, and optional `max_gap_ms`.
- The endpoint scans the canonical immutable event log in deterministic event-time order, validates stored events, computes per-event-type counts and a SHA-256 content identity, and persists an immutable manifest in `market_dataset_manifests`.
- Identical snapshots are idempotent through the unique dataset-version index.
- `GET /internal/datasets` lists manifests and supports optional `symbol`, `venue`, and bounded `limit` filters.

A manifest reports observed event counts, first/last timestamps, invalid stored rows, maximum observed inter-event gap and optional threshold breaches. Gap detection is opt-in because irregular trade events do not have a fixed expected cadence. The status `observed_clean` means only that the scanned stored events passed validation and the requested gap threshold; it does not prove the provider delivered every source event. These manifests version research inputs; they do not download missing history or establish exchange-side completeness.


## Bounded Binance USD-M historical aggregate-trade backfill

The internal Axum operator API provides a resumable, public-market-data import for Binance USD-M aggregate trades:

- POST /internal/market-data/backfill/binance-usdm requires the x-qoin-ledger-maintenance-token header.
- GET /internal/market-data/backfill/{job_id} returns the persisted progress record with the same operator token.
- The request accepts symbol, from_ts_ms, to_ts_ms, optional job_id, page_limit (1–1000, default 1000), and max_pages (1–10 per call, default 5).
- to_ts_ms must be at least five minutes behind server time. This avoids intentionally overlapping the live WebSocket window.
- Jobs are immutable by ID and request parameters. Repeating the same job_id resumes from the persisted aggregate-trade ID. Each page is upserted by provider-scoped event identity before its checkpoint is advanced, so retrying a page after a crash is idempotent.
- Each job is capped at 1,000 pages and 1,000,000 in-range observations. A call is bounded to at most 10 pages and uses request pacing plus bounded retries for rate limits and transient server errors.
- Imported rows are marked historical_only. They are available to dataset manifests, raw history and historical replay, but are excluded from the live V1 rolling-state rebuild. This prevents a late historical import from silently changing the live signal state.
- Run the existing operator-protected V2 set-ledger backfill after importing raw events; this market-data endpoint does not claim that V2 relation records have already been rebuilt.

This is a first historical source, not a complete market-data backfill system. It does not establish Binance source completeness, does not download historical order books/funding/liquidations/open interest, and does not provide Coinbase/Kraken/Finnhub history or automatic provider failover. Dataset coverage remains limited to observed source records.


## Measured live-ingestion freshness

The operator-protected `GET /internal/market-data/providers/health?venue=binance_usdm&symbol=BTCUSDT` endpoint reports the count of stored live observations, the latest event and server receipt timestamps, ingestion age, source-event lag, and a conservative freshness status. `max_age_ms` may be supplied from 100 to 600000 (default 5000). It uses server receipt time, not an exchange heartbeat, and excludes rows tagged `historical_only`.

Older live rows written before receipt timestamps were added are reported as unmeasured rather than being assumed fresh. Statuses such as `fresh` and `stale` describe only the latest server-observed ingestion for the requested venue and symbol. They do not prove provider uptime, exchange-side sequence continuity, source completeness, subscription entitlement or executable broker capability. This endpoint is diagnostic only: it does not arbitrate quotes, switch sources or trigger failover.


## Live depth, volume and vector integration (2026-12-01)

The Binance USD-M public WebSocket subscribes to five streams per configured symbol: `@trade`, `@bookTicker`, `@depth20@100ms`, `@markPrice@1s`, and `@forceOrder`. The depth-20 snapshot parser extracts best bid/ask and sums displayed quantity across the provider's top 20 bid and ask levels. Those sums enter the canonical `book` event's bid_size/ask_size fields, so authoritative state updates spread and depth imbalance from the same normalized event. This is aggregated depth, not a reconstructed full exchange order-book sequence; it must not be represented as a complete L2 book.

Trade events now accumulate rolling base volume, quote notional volume, signed quote flow and a lifetime-in-process trade counter in symbol state. The vector builder publishes quote-volume delta as `volume_delta` and normalized aggregate depth as `order_book_depth`; V1's existing liquidity and OFI forces continue to consume canonical depth imbalance and signed base-volume flow. Rolling flow/volume fields decay with the existing 60-second half-life.

The web Mechanics screen receives the authoritative state already maintained by the application and displays spread, best bid/ask, top-20 aggregate depth, depth imbalance, rolling base/quote volume, signed quote flow, trade count, funding, open interest and liquidation pressure. Values remain unavailable until observed; no mock values are substituted.

Historical replay remains an independent immutable dataset path. Binance aggregate-trade backfill writes `historical_only=true` rows for backtests without rewriting live rolling state. Historical order-book L2 snapshots are not provided by the current free exchange endpoint/backfill path; live top-20 depth is not silently reused as historical depth. Funding/open-interest historical backfill remains a separate extension and must be labelled unavailable until its own source is ingested.

Other broker market data remains conditional on actual entitlement and connection: Exness is account-scoped tick data; HFM, XM, FXPesa and FXTM use the configured MT5 bridge quote surface. The current bridge quote endpoint supplies bid/ask, not native full depth or trade volume, so those fields remain unavailable for these venues until the bridge contract and broker terminal expose them. No broker API is inferred from a catalogue entry.


## Broker historical tick backfill

HFM, XM, FXPesa and FXTM use the provider-neutral Windows MT5 bridge. The bridge now exposes native market depth where the broker symbol supports MarketBook and historical ticks from MT5 `copy_ticks_range`. Live MT5 polling adds the sum of the top 20 bid/ask book levels to the same normalized book event as the quote. A broker that does not expose MarketBook remains quote-only; the adapter does not synthesize depth.

Historical ticks can be imported through the operator-only gateway endpoint:

```http
POST /api/v1/market-data/backfill/mt5-ticks
X-Qoin-Ledger-Maintenance-Token: <configured maintenance token>
Content-Type: application/json

{"broker_id":"hfm","account_id":"123456789","symbol":"EURUSD","from_ts_ms":1764547200000,"to_ts_ms":1764633600000,"limit":5000}
```

The request is limited to one configured account, one symbol, seven days and 5,000 rows per call. It writes immutable `historical_only=true` events, idempotently keyed by provider tick attributes. Split larger periods into smaller requests. MT5 tick `volume_real` / `volume` is broker-reported and may be tick volume rather than centralized traded quantity. Historical tick quotes do not recreate historical L2 depth.

Backtests default to `historical_only=true`, so live streaming observations are not mixed into historical backtests. Set `historical_only=false` only when deliberately testing the captured live event log. The same option is exposed through the shared API client.


## Binance historical derivatives backfill

Use the operator-only route `POST /api/v1/market-data/backfill/binance-derivatives` with the `X-Qoin-Ledger-Maintenance-Token` header and JSON body:

```json
{"symbol":"BTCUSDT","from_ts_ms":1764547200000,"to_ts_ms":1764633600000,"oi_period":"1h"}
```

This imports historical funding settlements from `/fapi/v1/fundingRate` and open-interest observations from `/futures/data/openInterestHist` as immutable `historical_only=true` engine events. The time range is at most seven days and is further bounded so the selected open-interest period fits within Binance's 500-row response cap. Supported periods are 5m, 15m, 30m, 1h, 2h, 4h and 1d. Repeat bounded requests to cover longer periods. Historical forced-liquidation events and historical L2 depth are not supplied by these public endpoints; do not backfill them from current live streams.


## Historical chart and backtest frontend

The web backtest chart now queries `GET /api/v1/market-data/candles` and renders OHLCV bars from the exact `historical_only=true` event store used by replay. It is no longer a TradingView live-reference iframe in backtest mode. The live mode chart remains an external TradingView reference, while the Mechanics data panel displays Qoin's own live stream values.

The backtest panel calls `GET /api/v1/market-data/coverage?symbol=...&venue=...` to show the imported historical event count, event types and time range before replay. The historical chart endpoint supports 1m, 5m, 15m, 1h, 4h and 1d aggregation; it derives OHLC from trade prices or book midpoints and sums provider size only for trade events. This makes the data-source boundary explicit: MT5 tick volume may not be exchange-traded volume, and historical book midpoint observations do not represent historical depth.


## Activating account-scoped broker feeds

The public Binance, Kraken and Coinbase market streams are configured separately from broker-account feeds. Account feeds remain opt-in because they require an eligible, connected account and a live bridge/API entitlement.

- For HFM, XM, FXPesa and FXTM, run one secured Windows MT5 bridge per connected terminal/account, configure the matching `QOIN_BROKER_<BROKER>_API_TOKEN`, `QOIN_BROKER_<BROKER>_ACCOUNT_IDS` and `QOIN_BROKER_<BROKER>_BASE_URL` secrets on `qoin-axum`, then set `QOIN_MT5_STREAM_ENABLED=true` and `QOIN_MT5_STREAM_SYMBOLS` to the exact broker symbols (for example `EURUSD,XAUUSD`). The bridge is still fail-closed when the terminal/account is not allowlisted.
- For Exness, configure `QOIN_BROKER_EXNESS_API_KEY`, `QOIN_BROKER_EXNESS_API_SECRET`, `QOIN_BROKER_EXNESS_ACCOUNT_IDS` and `QOIN_BROKER_EXNESS_BASE_URL`, then set `QOIN_EXNESS_STREAM_ENABLED=true`. The native stream is account-scoped bid/ask ticks; it does not provide centralized L2 depth or aggressor trade volume through this adapter.
- Do not enable either feed until the exact Kenyan contracting entity, account ownership, bridge HTTPS endpoint, and credentials have been verified. The Render blueprint leaves both flags false by default.

The web Mechanics and mobile Mechanics screens consume the same Qoin event stream state. The mobile dashboard additionally builds minute candles from actual trade events; it no longer advances random-walk candles. The web backtest chart and replay panel consume the isolated historical-only event store.
## Scheduled MT5 historical tick ingestion

The Axum service now has an opt-in worker for the four MT5 bridge providers (FXPesa, HFM, XM and FXTM). It imports completed UTC days into the same historical-only MarketEvent collection used by replay, then creates an immutable dataset manifest for each broker-qualified symbol/day.

Configuration:

- QOIN_MT5_HISTORICAL_BACKFILL_ENABLED=true enables the worker; it defaults to false.
- QOIN_MT5_BACKFILL_TARGETS is a semicolon-separated list of broker:account_id:broker_symbol entries, for example fxpesa:YOUR_ACCOUNT_ID:EURUSD;hfm:YOUR_ACCOUNT_ID:XAUUSD.
- QOIN_MT5_BACKFILL_DAYS selects 1–7 completed UTC days (default 1).
- QOIN_MT5_BACKFILL_TICK_LIMIT selects a per-day request limit up to 5,000 (default 5,000).
- QOIN_MT5_BACKFILL_MAX_GAP_MS controls manifest gap reporting (default 60,000 ms).

The worker uses the existing server-side MT5 bridge credentials and account allowlists; it does not accept credentials in target strings. Configure the matching QOIN_BROKER_<PROVIDER>_API_TOKEN, BASE_URL, and ACCOUNT_IDS values first. The dedicated maintenance token is used only for the internal operator endpoints.

**Coverage limitation:** the MT5 bridge returns at most 5,000 ticks per range and reports an explicit error when a range exceeds that bound. The worker now recursively bisects an overfull time range at millisecond boundaries and retries both halves; only after every sub-range succeeds does it create the daily manifest. If the range cannot be split further or the provider is unavailable, the worker records an error and does not create a manifest for that day. The manifest still describes observed stored rows only; it does not independently reconcile against a broker-side authoritative history count or prove source completeness.

All imported MT5 rows carry historical_only=true; they are not fed into live rolling state, live decisions or order execution. This worker does not change the live-order kill switch.
## Exness public historical tick archive

Exness public tick-history CSV/ZIP files can be imported with backend/research/import_exness_tick_history.py. The importer writes quote-only bid/ask observations as historical book events under the Exness venue and creates immutable manifests. It preserves the archive SHA-256 and source row index for reproducibility. Use --gateway-url with the public Drogon gateway, or QOIN_AXUM_INTERNAL_URL for direct Axum access.

These archive records are indicative bid/ask quotes, not trade executions and not executable size. They support spread/price-path research but do not create synthetic trade volume or fill liquidity. Qoin returns execution_liquidity_available=false for this import.

## Confirmed platform-wide multi-asset requirement

Qoin's market-data architecture is multi-asset from the outset: **crypto, forex, equities, futures, indices, and commodities**. This is a platform-level contract, not a promise that every provider or every market has already been integrated. Adapters and entitlements can be added incrementally without changing the engine's provider-neutral ingestion contract.

Provider selection is per dataset and asset class. A provider must be evaluated for the exact required fields, historical depth, live delivery, timestamp semantics, instrument definitions, regional availability, commercial-use rights, redistribution rights, rate limits, and cost. A provider catalogue entry is not proof of entitlement.

The normalized event contract must preserve provenance and native semantics. In particular:
- Do not equate indicative FX quotes with executable quotes.
- Do not equate broker tick volume with centralized traded volume or aggressor-side trade data.
- Do not equate an index value with a tradable futures/CFD instrument.
- Do not mix futures contracts without expiry, multiplier, tick-size, and roll metadata.
- Do not infer missing depth, open interest, aggressor side, corporate actions, or observations.

Historical datasets and live feeds are separately entitled and separately verified. Research runs must pin source identity, schema/version, instrument metadata, time range, content hash, and quality/gap report. Commercial/production use and redistribution require explicit provider permission. Binance remains one optional crypto adapter; its archives stay disabled until their terms and Qoin's intended use are independently cleared.


## Registry-driven live subscription configuration

The Axum startup now derives Binance USD-M, Binance COIN-M, Binance Options, and Finnhub subscription candidates from the same startup instrument catalogue used by the canonical instrument registry. Explicit symbol environment variables remain supported as operator overrides; an empty or unset override uses the discovered registry rather than a short hardcoded watchlist.

| Variable | Default | Purpose |
|---|---:|---|
| `QOIN_FINNHUB_MAX_SUBSCRIPTIONS` | `50` | Maximum Finnhub symbols submitted to one configured stream worker. Set this only within the account's actual Finnhub entitlement. |
| `QOIN_FINNHUB_STREAM_SYMBOLS` | unset | Optional explicit comma-separated Finnhub symbol override. When unset, eligible equities, FX, index and commodity reference symbols are taken from the startup registry. |
| `QOIN_BINANCE_STREAM_SYMBOLS` | unset | Optional explicit USD-M contract override. When unset, active USD-M contracts are taken from the startup registry. |
| `QOIN_MT5_MAX_SYMBOLS` | `100` | Maximum account-discovered MT5 instruments polled per configured broker account when no explicit symbol list is supplied. |
| `QOIN_MT5_STREAM_SYMBOLS` | unset | Optional comma-separated MT5 symbol allowlist. When unset, the bridge's account instrument catalogue is used, subject to the maximum above. |

The limits are intentional safeguards, not claims that every provider account permits the full discovered universe. Finnhub plan limits and MT5 broker/account permissions remain authoritative. The worker logs when the configured cap truncates an account's discovered universe. A successful catalogue lookup is not evidence that a live quote subscription succeeded; provider connection and observed-event health must be checked separately.

MT5 automatic discovery is account-scoped: each configured HFM, XM, FXPesa or FXTM bridge account discovers its own available symbols. The worker does not merge broker quotes or account data across venues.


### Runtime catalogue refresh and bounded futures connections

The Finnhub and Binance USD-M, COIN-M and Options stream workers now re-read the canonical registry on a one-minute supervisor cadence. The registry catalogue cache refreshes provider discovery on its existing five-minute TTL. When the eligible symbol set changes, the supervisor cancels the previous child stream and starts a new subscription set. Child tasks are owned by the leased supervisor, so loss of the MongoDB worker lease cancels their connections as well.

USD-M and COIN-M futures are deduplicated and partitioned into at most 100 contracts per combined-stream connection. Each contract uses multiple event streams, so this conservative chunk size stays below Binance's combined-stream count limit. Options subscriptions remain partitioned into 100-contract chunks. Open-interest stream subscriptions are refreshed together with their corresponding futures market subscriptions.

Finnhub's default WebSocket subscription candidates are restricted to catalogue entries classified as common equities or FX. Index and commodity CFD references are not sent to Finnhub's trade stream by default; they require an adapter that actually lists and supports those instruments. The Finnhub worker remains idle and retryable while `FINNHUB_API_KEY` is absent.


### Live and historical mechanics parity

The provider-stream historical runner now carries an explicit market profile in its source metadata. Exness historical candles are evaluated as Forex, MT5 historical ticks derive Forex/Stocks/Derivatives from the broker's instrument specification, and Binance USD-M history is evaluated as Derivatives. At each historical decision boundary, the runner applies the same seven-variable profile mapping, timestamp checks, spread gate, coverage requirement and BUY/SELL agreement gate used by live ingestion. Missing profile variables remain unavailable and force WAIT; generic vector output cannot override a missing or disagreeing market-specific gate. The selected profile is included in the dataset digest so differently classified runs cannot share an identity.


### Broker-account instrument registration

MT5 account discovery now requests each selected instrument's broker specification and upserts a venue-specific canonical definition for verified Forex and Equity instruments. The event's provider-native symbol (for example, `EURUSD_HFM`) and venue identity are retained, while the instrument ID is stable within that broker venue. MT5 CFDs and other broker asset classes are not mislabeled as listed futures/options when expiry, underlying and settlement metadata are absent.

Exness account discovery now checks Forex-pair candidates against a supported fiat-currency code set and retrieves contract conditions before registration. A pair is registered only when the API supplies positive contract multiplier, tick size and quantity step. Metals, crypto symbols and non-FX instruments are not classified as Forex. Missing or incomplete conditions result in an explicit skipped registration rather than guessed increments.

The MT5 and Exness worker supervisors now retain ownership of their account and connection tasks for the full provider lease lifetime. Lease diagnostics therefore reflect an active supervisor rather than a short-lived task that detached its actual quote connections.
