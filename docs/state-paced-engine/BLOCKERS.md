# State-paced engine blockers

## B-001 — Multi-asset historical data sources and commercial-use authorization

**Status:** Partially resolved — the user has confirmed the six-asset-class scope and selected Exness as the only initial forex source profile. Existing adapters must be reused rather than recreated. A provider-neutral Mongo historical source adapter and authenticated state-paced runner endpoint are now committed; CI verification, dataset authorization and coverage checks remain open.

**Architecture decision:** Qoin is a multi-asset platform, not a Binance platform and not an exchange-specific trading system. Binance is an optional provider adapter only. The state-paced engine and its source contract must remain provider-neutral and support incremental adapters across all six asset classes. A provider's presence in a catalogue or a successful public connection does not establish historical coverage, entitlement, or permission for Qoin's commercial/production use.

**Required data-source behavior:**
- Normalize all providers through a shared, versioned market-event and instrument contract while preserving original provider, venue, instrument, event ID, event timestamp, receive timestamp, units, and source-specific provenance.
- Keep venue/provider histories isolated unless an explicit, tested consolidation policy proves that instruments, timestamps, units, sessions, and market semantics are comparable. Never silently blend indicative FX quotes with executable prices, broker tick volume with centralized trade volume, or different contract specifications.
- Support historical and live acquisition independently. Historical backtests must pin the provider, dataset identity/hash, coverage interval, schema version, and entitlement/provenance metadata.
- Represent unavailable fields and coverage gaps as unavailable; never synthesize aggressor side, open interest, depth, or missing observations to make a dataset appear complete.
- Select data providers per asset class and required observation type. No single provider is assumed to cover every market or every required field.

**Candidate provider groups (not approvals or active entitlements):**
- Crypto spot/derivatives: exchange feeds and licensed consolidated vendors.
- FX: OANDA, Twelve Data, institutional FX feeds, and broker feeds, with indicative versus executable quote semantics explicitly separated.
- Equities: Massive/Polygon, Alpaca, Finnhub, exchange-authorized feeds, and licensed consolidated vendors.
- Futures: Databento, CME/ICE/Cboe-authorized distributors, and other vendors with contract-level trade/open-interest history.
- Indices: index owners and licensed distributors; distinguish index values from tradable index futures/CFDs.
- Commodities: exchange-authorized futures data, licensed spot/reference feeds, and broker feeds with explicit instrument semantics.
A vendor may serve multiple groups, but each dataset and exchange entitlement must be verified independently.

**Licensing and safety gate:** No provider's historical archives may be downloaded, cached, ingested, redistributed, or used in Qoin commercial/production research until its current contract/terms explicitly permit the intended use. Public accessibility is not permission. Binance Vision remains disabled unless its terms are independently reviewed and the required authorization is documented. Synthetic fixtures remain plumbing/test data only and are not strategy-performance evidence.

**Provider research:** `docs/state-paced-engine/MULTI_ASSET_DATA_SOURCE_MATRIX.md` records the initial candidate portfolio, documented capabilities, limitations, and the acceptance checklist. It is research only; no provider or dataset is approved by that matrix.

**Initial provider selection (user confirmed 2026-12-10):** Exness is the only selected source profile for the first forex pass. Keep every alternative provider commented/inactive in the state-paced selection profile; leave Exness selected. This does not mean disabling existing adapters globally. Reuse the native Exness Trader API adapter. The old historical tick importer is retired under Phase 7 and must not be reactivated as part of this read-only runner. Future providers must plug into the same canonical source contract without changes to state-paced maths.

**Runner integration:** The Exness live stream continues through the shared /internal/events path. The provider-neutral MongoHistoricalWindowSource is now invoked by authenticated POST /api/v1/backtest/state-paced through the Drogon gateway. It is strictly read-only and queries only preserved historical_only=true records in the legacy market_events collection by exact provider/venue/symbol, bounded timestamps and optional dataset/source-file identity; it sorts by timestamp/event ID and fails on invalid provenance, missing trade-level aggressor/size evidence, empty usable data, or a truncated max_events limit. It calls the shared run_state_paced_backtest runner and persists compact backtest_runs metadata only. It does not restore Phase 7 retired import routes, create indexes on the retired store, or write raw events. The web and mobile Backtest panels expose this route separately from the legacy fill/PnL replay and synthetic fixture route. Existing records must already exist and be authorized; if the retired collection is empty, this endpoint cannot make a dataset available. See PHASE_8_MONGO_BACKTEST_ENDPOINT.md.

**Next required resolution:** Verify whether an authorized historical dataset already exists in the preserved legacy collection and confirm its exact document schema, then run Rust, Drogon, web, mobile and integration CI on the latest branch head. The old import routes remain retired. If no preserved dataset exists, the user must explicitly decide whether to authorize a new Mongo historical-dataset store and ingestion workflow; do not silently re-enable raw market-event persistence. Independently verify Exness archive/API terms, instrument/time coverage and account entitlements before using Exness data in production research. Do not use free/public access as a proxy for permission.

**B-001 repository audit (2026-12-11):** The existing `backend/research/import_exness_tick_history.py` is a legacy importer, not a runnable path on the current branch: it still posts to `/api/v1/market-data/import/exness-ticks` and `/api/v1/datasets` (or the corresponding `/internal/...` routes), which Phase 7 retired. Do not run it and do not restore those routes. The current `MongoHistoricalWindowSource` is a separate read-only replay adapter and expects already-preserved documents with exact `provider`, `venue`, `symbol`, `historical_only`, `ts_ms`, `event_id`, and normalized quote fields. The retired importer normalized symbols to `<INSTRUMENT>_EXNESS`, venue `exness`, provider `exness_public_tick_history`, and used the source-file SHA-256 as the dataset identity; this is a candidate legacy shape only, not proof that any documents exist or that every stored document matches it. Repository inspection cannot establish live MongoDB collection contents. A read-only inventory against the configured database is still required before any replay attempt.

**Exness source semantics and rights check (2026-12-11):** Exness's public Tick History page describes the archive as historical bid/ask quotes and explicitly calls it indicative and for informational purposes. These observations are appropriate only for `data_mode=proxy`; they are not trade prints, aggressor-side volume, executable liquidity or fills. The public page does not grant an explicit Qoin commercial algorithmic-storage/backtesting license. Obtain written confirmation from the relevant Exness contracting entity for Qoin's intended retention and commercial research use before importing or using the archive in production research. The instrument suffixes (`m`, `c`, etc.) identify account types, so do not collapse symbol variants during inventory or normalization.

## B-002 — Daily realized-loss source and denominator for state-paced positions

**Status:** Open — blocks enabling the state-paced position lifecycle.

**Missing definition:** The original design requires a model-independent daily-loss hard stop, but does not specify its scope (session or account), denominator (for example, equity or notional), aggregation formula, day boundary/timezone, or authoritative source. The state-paced position schema is session-scoped and does not identify a broker account or capital base. Existing broker-account risk snapshots are account-scoped currency PnL and are not mapped to these sessions.

**Impact:** Do not infer a daily realized-loss bps formula or compare unlike units. The hard-risk helper can accept an explicit daily-loss bps input, but the live handler must not fabricate one. Keep new state-paced position entries disabled until this input is defined and supplied. Existing broker risk checks and idempotency remain unchanged; no order submission is introduced.

**Required resolution:** The user must specify the loss scope, denominator, aggregation/timezone, and authoritative source (or an existing risk snapshot that already supplies the required bps value). Stop-loss bps, maximum hold duration, relationship-decay threshold, and position size also have no inferred defaults; the code accepts them only as an explicit complete configuration.

## B-003 — MT5 SQLite idempotency journal cutover

**Status:** Open — blocks enabling MT5 bridge order submission against the new MongoDB journal.

**Missing evidence:** The previous bridge stored `broker_order_keys` in a local SQLite file on the Windows MT5 host. Its path was `QOIN_MT5_IDEMPOTENCY_DB`, defaulting to `qoin_mt5_bridge.sqlite3` in the bridge process working directory. That actual host file is not available in this repository session, and its contents have not been inspected or migrated. Switching directly to an empty MongoDB collection could forget previously accepted client order IDs and permit a duplicate broker submission if an old request is retried.

**Safety behavior:** The new bridge requires a MongoDB migration marker before it reports ready or sends any order. Without the marker, health is not ready and order submission fails closed. No SQLite file is deleted or modified. No broker order is sent during migration or tests.

**Required resolution:** On the actual bridge host, run the read-only SQLite-to-Mongo migration utility against the existing journal and verify the imported row count and conflicts. If there was never a SQLite journal or it is confirmed empty, the operator must explicitly run the utility with `--confirm-empty`. The utility writes a completion marker only after the import/count verification succeeds. Any duplicate client IDs across broker accounts or mismatched records must be resolved before cutover; do not bypass the marker.

**Impact:** Phase 8 code and mock tests can be completed without broker credentials, but real bridge readiness and order routing remain blocked until B-003 is resolved on the bridge host.


## B-004 — Clarify current application-state collection allowlist

**Status:** Open — scope clarification required before claiming the strict MongoDB allowlist is fully enforced.

**Observed behavior:** The active authenticated `POST /internal/events` handler persists compact current-state upserts to `operating_cycles` and `paper_sessions` when those features are active. It does not persist per-event paper decisions/trades or raw market events. Phase 4 explicitly retained these current-state documents, but the latest migration handoff describes the MongoDB allowlist more narrowly as financial/execution records plus `decisions`, `positions`, `session_checkpoints`, and `backtest_runs`.

**Safety decision:** Do not silently remove these user-facing current-state records during a migration focused on market-data/replay retirement. They are bounded upserts, not append-only market history. The user must confirm whether `operating_cycles` and `paper_sessions` count as permitted operational/financial execution state or must be moved out of MongoDB.

**Impact:** The legacy market-data write-path retirement is verified, but strict compliance with the narrowest reading of the collection allowlist remains unconfirmed until this scope is resolved.
