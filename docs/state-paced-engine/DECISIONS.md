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

The prior review interpreted Binance Vision Dataset Terms v1.0 (last updated 2026-08-26) as granting a CC BY-NC-SA 4.0 non-commercial license, with sections 4.1–4.4 restricting commercial financial-product/trading-bot use absent a separate written enterprise data license. This interpretation is provisional: the project owner has not independently verified or accepted it, and it is not a legal determination. Therefore B-001 remains open and the Binance USD-M archive adapter must remain disabled; do not download, cache, ingest, or use these archives until the user decides after independent review. Phase 6 can proceed with the generic source contract and synthetic/mock fixtures only. See `docs/state-paced-engine/BLOCKERS.md` (B-001).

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

## Phase 4 — Legacy write-path containment

- The live `/internal/events` path remains memory-first and writes only the compact session checkpoint and allowlisted decision records; it does not append raw market events, legacy market states/vectors, legacy trade decisions, or set-relation ledger records.
- The two automatic historical workers remain explicitly opt-in through `QOIN_BINANCE_HISTORICAL_BACKFILL_ENABLED` and `QOIN_MT5_HISTORICAL_BACKFILL_ENABLED`; missing or unrecognized values are disabled.
- Manual MT5 and Binance historical imports now use the same respective opt-in flags as their workers. The Exness historical tick importer requires `QOIN_EXNESS_HISTORICAL_TICK_IMPORT_ENABLED=true`.
- The Binance derivatives history endpoint (funding/open-interest event upserts) is also guarded by `QOIN_BINANCE_HISTORICAL_BACKFILL_ENABLED`, both at the endpoint and in its shared event-persistence helper.
- MongoDB dataset-manifest and research-experiment payload persistence is disabled by default through `QOIN_DATASET_MANIFEST_WRITES_ENABLED` and `QOIN_RESEARCH_EXPERIMENT_PERSISTENCE_ENABLED`; these artifacts belong in the local research archive. Explicit opt-in is retained only as a migration escape hatch. The disposable Axum–Drogon integration workflow sets the research flag only to retain coverage of the legacy endpoint against its ephemeral MongoDB; it is not a production default. Dataset-manifest indexes and writes remain disabled unless their own flag is set.

- Legacy `set_relation_ledger` and V2 `relationship_ledger_events` writes require `QOIN_SET_RELATION_LEDGER_WRITES_ENABLED=true` and `QOIN_V2_RELATIONSHIP_LEDGER_WRITES_ENABLED=true`, respectively. Their indexes are not created on startup unless the matching flag is explicitly enabled. The old adaptive snapshot persistence helper is covered by the same set-ledger gate; the live memory-first handler uses the separate in-memory update helper and does not invoke the legacy persistence helper.
- The disposable integration workflow explicitly sets `QOIN_SET_RELATION_LEDGER_WRITES_ENABLED=true` only to exercise the legacy maintenance backfill/correction contract. It verifies the live event path has written zero set-ledger records before invoking those maintenance endpoints. Production and ordinary test environments leave the flag unset.
- The legacy asynchronous `backtest_jobs` API, its indexes, and restart recovery are gated by `QOIN_LEGACY_BACKTEST_JOBS_ENABLED=true`; default is disabled. The synchronous legacy replay endpoint remains temporarily for the Phase 4 fixture and is scheduled for retirement in Phase 7. Neither path is used by memory-first live ingestion.
- Detailed paper-session run snapshots are no longer upserted into `paper_session_runs`; the active session remains bounded in `paper_sessions`, while detailed run/decision/trade archives remain local. Legacy paper-session archive indexes are created only when `QOIN_LEGACY_PAPER_SESSION_ARCHIVE_READS_ENABLED=true`; read-only compatibility endpoints may still inspect pre-existing documents without creating collections at startup.
- The legacy `market_vectors` store has no active write callsites in the Rust backend; its indexes are now created only when `QOIN_LEGACY_MARKET_VECTOR_STORE_ENABLED=true`. The old store is not used by the state-paced runner and is scheduled for Phase 7 retirement.
- Legacy `market_events` indexes are created only when a legacy backfill, legacy backtest job, set-ledger maintenance, or explicit legacy market-data read flag is enabled. Legacy `market_states` indexes require `QOIN_LEGACY_MARKET_STATE_STORE_ENABLED=true`. These gates avoid creating old market-data collections through startup index creation in the normal state-paced configuration.

## Phase 5 — Position lifecycle verification

- The hard-risk-first contract is integrated into the live `/internal/events` handler and is evaluated on every accepted market event, not only five-minute boundaries.
- Stop-loss and maximum-hold exits remain available without the unresolved daily-loss source. If those do not trigger and daily realized-loss bps is absent, the handler fails closed for model exits and new entries. B-002 remains open.
- At completed-window boundaries, learned-state opposite-trigger and relationship-decay exits use the stored `S_entry` snapshot. Entry snapshots capture the full eligible window ring and the learned state.
- Position and decision transitions are checkpointed and persisted insert-once/conditional-open-to-closed. The path is decisions-only and does not submit broker orders.
- Rust workspace run `48614634386` and Axum–Drogon integration run `48614634226` passed at the branch head recorded in Phase 5. The integration used disposable MongoDB and verified a per-tick stop-loss close, persisted exit evidence, no live order, and zero writes to the legacy live market-data stores.

## Phase 6 — Window-source runner and warm-up records

- `WindowSource` yields events sequentially; `HistoricalWindowSource` supplies ordered synthetic/history events, while `LiveStream` and `LiveWindowSource` provide the live adapter boundary.
- The runner closes each completed five-minute window with the shared `MomentAccumulator` and `WindowRing`; it does not create a second `ReplayState` accumulator. The boundary event is the decision-time live observation and is added to the new window only after the completed-window decision is recorded.
- The first 60 minutes remain learning-only. A WAIT decision with reason `learning_only` is recorded at each five-minute boundary during warm-up; the first eligible learned/live evaluation occurs at the first event at or after the 60-minute boundary, once the ring has sufficient valid windows.
- **Test assertion clarification:** the synthetic integration fixture contains 13 five-minute windows. It therefore produces 12 boundary decisions: the first 11 are learning-only WAIT records and the twelfth is the first eligible evaluation. The runner test and integration assertion were changed from expecting one total decision to asserting all 12 boundary records and the first eligible trace. This preserves the every-five-minute decision audit trail; it does not relax a production assertion.
- The runner updates the rolling dataset digest as each event is consumed and persists insert-once run metadata in `backtest_runs`, including `dataset_hash` and `data_mode=synthetic`. It does not persist raw fixture events or send broker orders.
- Current Phase 6 output is decisions and aggregate decision counts only; simulated fills/PnL are not claimed by this runner. No real source is enabled while B-001 remains open.
- Rust workspace run `48614634386` and Axum–Drogon integration run `48614634226` passed at branch head `74713d96fc9fd75dc77de340548515111379b8db`. The integration verifies the 390-event synthetic fixture, 12 boundary decisions (11 learning-only and one first eligible evaluation), dataset hash/data mode, idempotent `backtest_runs` persistence, and no raw-event writes.
- The integration assertion for hard-risk persistence was corrected to query the canonical `decisions` and `live_orders` collections. The nested API response assertion was also corrected. These were fixture/schema-path corrections; no behavioral assertion was relaxed.

## Phase 7 — Retire legacy market-data and replay entry points

- The active persistence allowlist is the financial/execution record plus state-paced `decisions`, `positions`, `session_checkpoints`, and `backtest_runs`. Legacy `market_events`, `market_states`, `market_vectors`, `trade_decisions`, `set_relation_ledger`, `relationship_ledger_events`, `market_dataset_manifests`, `research_experiments`, and `backtest_jobs` are retired as active stores.
- Retire the old synchronous replay and asynchronous replay-job APIs, historical backfill/import APIs, dataset-manifest persistence, set-ledger maintenance APIs, V2 relationship-ledger APIs, legacy market-vector reads, and research experiment archive APIs. The state-paced synthetic runner and its `backtest_runs` metadata remain.
- Remove the public Drogon `/api/v1/events` proxy as well; event ingestion remains on the authenticated internal `/internal/events` path used by provider adapters. Its CI contract changes from method-not-allowed to not-found because the public route itself no longer exists.
- Stop automatically starting legacy Binance/MT5 historical backfill workers. Public/live market streams may continue feeding the memory-first `/internal/events` path; they must not persist raw market events.
- Remove startup indexes and recovery mutations for retired collections. Merely holding a Mongo collection handle is not considered collection creation; no retired collection should be created or indexed during normal startup.
- Do not drop, truncate, or migrate existing legacy collections. Retirement is an application/write-path change only; existing records remain untouched.
- Integration coverage for retired endpoints must assert they are unavailable and that the retired collections remain empty in a fresh disposable database. This replaces tests that previously opted into legacy writes solely to exercise those retired APIs. The reason is architectural retirement, not a CI workaround. Preserve all state-paced, financial, execution, wallet, M-Pesa, live-order, and broker-fanout tests and idempotency behavior.
- The Phase 4 write-path audit confirmed the old raw-event, market-state/vector, trade-decision, set-ledger, relationship-ledger, dataset-manifest, research-experiment, and asynchronous backtest-job writers were either default-disabled or behind explicit flags. Phase 7 removes their reachable routes and automatic workers rather than relying on operators to remember those flags.
- Phase 7 implementation is recorded in `PHASE_7.md`. The Rust workspace, Axum–Drogon integration, Drogon gateway, vector-engine quality, engine checks, and React Native workflows passed at commit `0cb95b30fbdb45a8a3627a804d5cc3899ee3dfd6`. The production live-workspace workflow still reports HTTP 404 from the external Render gateway health route; the web check returns HTTP 200.


## Phase 8 — MT5 MongoDB idempotency journal

- The MT5 bridge uses MongoDB, not SQLite, for the execution idempotency journal.
- A majority-acknowledged unique insert on `client_order_id` is the reservation and must complete before `order_check`/`order_send`.
- Broker/account/comment and broker/account/ticket unique indexes prevent identity collisions. The request fingerprint prevents reusing a client ID for a different payload.
- The deterministic broker comment and magic value carry the client-order identity into MT5. Duplicate requests return the stored receipt or reconcile by comment; unknown outcomes remain reserved and are never automatically resent.
- If MongoDB is unavailable, the reservation cannot be inserted, or the submission outcome is ambiguous, the bridge fails closed and retains the reservation for reconciliation.
- This migration changes only the MT5 bridge's idempotency journal. Wallet, M-Pesa, `live_orders`, and `broker_fanout` idempotency implementations are not changed.
- Mock-bridge tests verify reservation-before-send, duplicate request no-resend, changed-payload conflict, reconciliation after a lost response, failure before broker send, and Mongo unique-index/majority-write configuration. They use fake dependencies and do not place real orders.

## Phase 8 — MT5 bridge idempotency moves to MongoDB

- The bridge runtime no longer imports or uses SQLite. It reserves a globally unique `client_order_id` in the MongoDB `mt5_order_idempotency` collection before calling `order_send`, using majority+journaled write concern.
- MongoDB enforces a unique index on `client_order_id`, a per-broker/account unique broker-comment index, and a per-broker/account ticket index. The client ID deterministically derives the broker comment and MT5 magic value.
- Duplicate requests with the same ID and same request fingerprint return the stored receipt or reconcile by broker comment. Reuse with a different request/account is a conflict. An unknown send outcome is never automatically resubmitted.
- The bridge health check includes Mongo idempotency readiness. If MongoDB or the migration marker is unavailable, the bridge is unready and order submission fails closed.
- The one-time `migrate_sqlite_idempotency.py` utility opens the old SQLite journal read-only, imports its existing reservation records, verifies the row count, and writes the Mongo migration marker. It never modifies or deletes the SQLite file. A missing/empty journal requires explicit `--confirm-empty`.
- B-003 is open because this session cannot inspect the actual Windows bridge host's SQLite file or Mongo secret. The bridge must not be activated for real orders until that file is migrated or its emptiness is explicitly verified. Conflicting client IDs across accounts must be resolved; the marker must not be bypassed.
- Existing Rust `live_orders`, wallet, M-Pesa, and broker-fanout idempotency implementations are not changed. Tests use a fake Mongo collection and mock MT5 terminal; no broker account or order is used.


## Phase 9 — Growth guards and retention

- Active-session admission must be atomic under the shared session registry write lock; a read-count check alone is insufficient because different symbol lock stripes can race. A new session key reserves one slot before processing, while retries reuse the existing key.
- The state-paced in-memory session cap defaults to 256 and is bounded to 10,000. Startup recovery reads at most cap+1 unexpired checkpoints and rejects over-cap state before replay writes. Checkpoints expire through their TTL index and are explicitly removed on normal session completion.
- Backtest run metadata is retained by count, default 100, bounded to 10,000. Cleanup preserves the newest records by `created_at_ms` descending and `run_id` ascending.
- Retention applies only to compact `backtest_runs` metadata. Decisions, positions, and financial/execution records are not automatically pruned.
- CI uses a disposable MongoDB database and a retention limit of two to verify that three distinct synthetic runs leave exactly two metadata records.


## Phase 10 — Multi-hour synthetic verification and final audit

- A three-hour deterministic fixture uses 36 five-minute windows with 30 observations each. It must produce 1,080 consumed events, 35 completed-window decisions, 11 learning-only decisions, and eligible learned-state evaluations after the 60-minute warm-up.
- Synthetic runner verification compares pre/post Mongo counts for decisions, positions, live orders, and raw market events; none may change. Only bounded `backtest_runs` metadata is persisted.
- The final audit must distinguish retired-but-present source helpers from reachable registered routes/workers. Existing financial/execution idempotency paths are preserved.
- No destructive database operation or real broker order is permitted. B-001, B-002, and B-003 remain external authorization/operator gates until independently resolved.


## Multi-asset platform scope — user confirmed 2026-12-10

- Qoin supports crypto, forex, equities, futures, indices, and commodities from the outset. Provider adapters and data coverage may be delivered incrementally; the platform contract must not be designed around one exchange or asset class.
- Binance is an optional crypto venue adapter only. It is not the canonical source, the platform identity, or a required dependency.
- Market-data source selection is per asset class, venue, instrument, and observation type. A single vendor's coverage claim does not imply entitlement or suitability for every dataset.
- Normalize observations through a versioned provider-neutral contract, retaining provider/venue provenance, native symbol and normalized instrument identity, event and receive timestamps, units, event identifiers, and quality/gap metadata.
- Keep provider/venue series isolated by default. Cross-source consolidation requires explicit semantic compatibility and tests; indicative quotes, executable quotes, broker tick volume, centralized trades, futures contracts, and index values are not interchangeable.
- Historical and live acquisition are independent capabilities. Every research run must pin its source and immutable dataset identity. Missing fields remain missing; no synthetic market observations may be used as real performance evidence.
- B-001 remains open only for provider selection, data coverage, and commercial-use authorization. No historical source is authorized merely by confirming the multi-asset scope.


## Initial forex source decision — user confirmed 2026-12-10

- Start Qoin's forex data work with Exness. Reuse the existing native signed Exness Trader API integration and the existing Exness historical bid/ask tick archive importer. Do not build duplicate Exness provider adapters.
- Evaluate an independent free forex data source after Exness is verified. "Free to download" is not sufficient permission for Qoin to store, build a database, use commercially, redistribute, or operate production research on the data.
- The Exness public tick-history page describes downloadable historical bid/ask ticks as indicative reference/informational data, not trade executions or guaranteed execution prices. Preserve this distinction: quote ticks support price-path/spread research but do not supply centralized trade prints, aggressor side, executed size, or fill liquidity.
- The Exness live API adapter is account-scoped and credential/allowlist gated. Its quote stream is a live feed, not an unrestricted public consolidated FX feed.
- The Exness historical importer writes historical-only quote observations. Phase 6 state-paced backtesting currently uses the in-memory HistoricalWindowSource with synthetic fixtures; the production Exness/Mongo historical-event-to-WindowSource bridge remains to be implemented and tested before any real Exness dataset is replayed by the state-paced engine.
- Independent free-source candidates to evaluate: Dukascopy historical export (its website terms appear to limit downloads to personal/non-commercial use and prohibit database construction; unsuitable for Qoin commercial use unless written permission is obtained), TrueFX (the download page's rights terms are unclear), and HistData (free files but no clear data license found). Do not ingest any of these for Qoin commercial/production use until rights are explicit.


## Provider-neutral historical source decision — user confirmed 2026-12-10

- The state-paced engine must not be tied to Exness, Binance, or any single vendor. Its stable boundary is the provider-neutral `WindowSource` contract and the read-only `MongoHistoricalWindowSource` adapter.
- Each run must supply and pin provider identity, optional immutable dataset/manifest identity, venue, symbol, data mode, and bounded event-time range. Mongo reads are filtered by exact provider/venue/symbol and `historical_only=true`, ordered by event timestamp and event ID; the adapter rejects mismatched provenance, non-historical rows, out-of-range rows, and non-monotonic events.
- Provider parsing and API clients stay in their own ingestion adapters. The state-paced runner consumes only canonical `MarketEvent` records and does not call provider APIs or write raw events.
- Initial forex selection is Exness historical quote data only. Other providers remain documented as commented/inactive selection options; do not disable or delete their existing live adapters globally. Only the selected source profile is Exness. This selection does not bypass the existing import opt-in or data-rights gate.
- Exness quote archives must use `Proxy` data mode, not `TradeLevel`: bid/ask observations do not provide centralized executions, aggressor side, traded size, or fill liquidity. Future trade-level providers must explicitly supply those fields before they can be labeled trade-level.
- The authenticated POST /api/v1/backtest/state-paced endpoint now connects MongoHistoricalWindowSource to the shared runner. It is a read-only compatibility path over preserved historical_only records in the retired market_events collection; it does not restore Phase 7 imports or writes. Existing Exness records may be selected by source_file_sha256. No real dataset availability or license is implied. Verify exact schema and CI before treating the endpoint as accepted; if the preserved collection is empty, a new historical dataset store requires explicit user authorization.

## Adding a historical provider
1. Add `providers/<provider>/mod.rs`, `config.rs`, and `historical_stream.rs`; keep provider endpoints, credentials, symbols, pagination and source-specific limits inside that folder.
2. Declare the module in `providers/mod.rs`; register the capability descriptor and handler in the provider handler registry. Do not add provider-specific branches to the central dispatcher.
3. Declare the exact asset classes, linked-account requirement, source mode and maximum event count in the descriptor. Reject unsupported classes explicitly.
4. Convert source observations into the existing causal event/window contract. Never invent aggressor side, depth, quotes, funding, or volume; label proxy fields and data limitations.
5. Keep raw market history memory-only. Persist derived run state and owner-scoped simulated fills/decisions only.
6. Use the shared execution simulator, enforce instrument tick/lot/session rules, and keep all live-order gates disabled.
7. Add deterministic no-network tests for pagination, time ordering, gaps, boundaries and execution assumptions; document what the provider cannot model.
Backtest results are research evidence only and are not proof of live profitability.
