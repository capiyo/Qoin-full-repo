# State-paced engine blockers

## B-001 — Binance Vision dataset license for Qoin use

**Status:** Open — blocks downloading, caching, or using Binance Vision data in any Qoin commercial/production workflow.

**Evidence (provisional):** The prior review recorded Binance Vision Dataset Terms v1.0, last updated 2026-08-26, as granting a CC BY-NC-SA 4.0 non-commercial license and restricting use to non-commercial research/personal non-production use absent separate written authorization. The project owner has not verified or accepted that interpretation; it is not a legal determination. Treat the terms as potentially restrictive until the provider's current terms are independently reviewed and the user decides.

**Impact:** The requested USD-M individual-trade and metrics archive is technically suitable for research, but must not be downloaded, cached, ingested, or used for Qoin commercial/production backtests or signals unless Qoin obtains a written Binance enterprise data license. Phase 6 may continue with the HistoricalWindowSource contract and synthetic/mock fixtures, but the Binance archive adapter must remain disabled and no strategy-performance claim may be made from Vision data until authorization is documented.

**Required resolution:** Obtain and record written authorization covering Qoin's intended use, or confirm that the dataset use is strictly personal, non-commercial, and non-production. Do not infer permission from public download access.

**Primary source:** https://github.com/binance/binance-public-data/blob/master/TERMS_AND_CONDITIONS.md (sections 3–4).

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
