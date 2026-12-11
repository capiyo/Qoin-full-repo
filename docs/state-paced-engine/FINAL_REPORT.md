# Qoin state-paced engine migration — final report

**Report status: State-paced implementation and application wiring have been integrated directly into `master`; final CI verification is running.**

Repository: `capiyo/Qoin-full-repo`  
Canonical development and deployment branch: `master`  
Historical source branch: `state-paced-engine` (reference only; not an active development or deployment branch)  
Historical PR: #37 (closed unmerged after direct integration; the branches diverged and GitHub reported it as not mergeable).  
Master integration commits include the state-paced contracts, memory-first event handler, bounded MongoDB checkpoint/decision/position writes, retired legacy routes, web/mobile API wiring, and CI coverage.  
No `crates/qoin-vector-engine` files were changed; it remains the seven-force signal primitive called by the state-paced orchestrator.

## Executive result

The state-paced migration is implemented through the multi-hour synthetic integration phase. The active state-paced path uses bounded in-memory windows/checkpoints, a 12-window ring, five-minute decisions, a 60-minute learning-only period, 30-observation minimums, eight-valid-of-twelve eligibility, exponential decay, learned/live score wrappers, hard-risk-first decision-only position management, and synthetic window-at-a-time backtesting.

Legacy market-data/replay routes and automatic historical backfill workers are retired from the active route/startup surface. The synthetic runner persists compact `backtest_runs` metadata only. The MT5 bridge now uses MongoDB reservations and a read-only legacy SQLite import utility, but the actual bridge-host cutover is blocked until the operator can verify/import the existing local journal.

**Do not treat this report as a claim that all current-head CI is green or that production trading is enabled.**

## Phase results

| Phase | Result | Evidence / outstanding |
|---|---|---|
| 0 — Safety baseline | Implemented | Historical backfill workers default disabled; opt-in parsing and warning tests. |
| 1 — Typed contracts | Implemented | Dimension-checked 7D contracts, 12-window ring, checkpoints, positions and run metadata. |
| 2 — Accumulators | Implemented | Welford/Chan, decay, validity and numerical-stability tests. |
| 3 — Recovery | Implemented | Insert-once decisions, checkpoint recovery and pending-write protocol. |
| 4 — Memory-first ingestion | Implemented | Historical verification includes Rust workspace run `48607229931` and Axum–Mongo integration run `48607229678`; live-path zero-write assertions passed. |
| 5 — Position lifecycle | Implemented, activation constrained | Rust run `48614634386`; integration run `48614634226`; hard-risk-first close, snapshots, decision-only output. B-002 remains open. |
| 6 — Window source/backtest | Implemented, synthetic only | Same Rust/integration runs `48614634386` / `48614634226`; no-lookahead, rolling hash, 12 boundary decisions and idempotent `backtest_runs`. B-001 remains open. |
| 7 — Legacy pipeline retirement | Operationally retired | Rust `48618662784`; integration `48618662718`; gateway `48618662926`; vector quality `48618662993`; engine `48618662697`; React Native `48618662971`; container build `48618662604`. Legacy data was not dropped or truncated. |
| 8 — MT5 MongoDB idempotency | Implemented; cutover blocked | Unique client ID reservation before send, majority+journal writes, deterministic comment/magic, duplicate/reconciliation handling, read-only SQLite import. Mock/migration CI pending; B-003 remains open. |
| 9 — Growth guards/retention | Implemented; CI pending | Atomic session admission, capped startup checkpoint recovery, checkpoint TTL, bounded `backtest_runs` retention (default 100; max 10,000). Integration fixture sets retention to two. |
| 10 — Multi-hour synthetic audit | Implemented; CI pending | Three-hour fixture: 1,080 events, 36 windows, 35 boundary decisions, 11 learning-only decisions; asserts no writes to decisions, positions, live orders, checkpoints, raw events, or retired stores. |

## Multi-market integration follow-on

The Qoin market scope is explicitly multi-market, not crypto-centered. Follow-on work on this branch connects the typed market model to visible web/mobile coverage and broadens the mobile live watchlist across FX, equities, index/commodity references and crypto:
- The web and mobile broker workspaces display the backend's per-market coverage and limitations.
- The mobile dashboard subscribes to Finnhub equity trades and OANDA-namespaced FX/CFD price observations alongside existing crypto feeds. FX/CFD price-only observations are normalized as `mark_price`; they do not contribute fabricated trade volume.
- Exness account instruments are classified by explicit symbol families and known currency codes. Unrecognized symbols are omitted rather than silently mislabeled as FX.
- Broker instrument validation now checks canonical market identity and exact venue/symbol/currency/multiplier/tick/quantity mapping for supported non-derivative classes. Generic derivative execution is fail-closed until the broker execution contract carries expiry, strike/right and settlement terms.
- The broker catalogue distinguishes implemented data from research-only derivative models. Futures coverage currently means crypto USD-M only; listed equity-index/rates/commodity futures and live options chains remain unconnected. The README states the same scope and limitations.

This work does not claim that every market has a live feed or that derivative execution is enabled. No broker order was sent.

## Storage and write-path audit

### Active state-paced writes

- Live `POST /internal/events` uses checkpoint-backed in-memory state.
- State-paced decisions are written insert-once to `decisions`.
- Position records use insert-once/conditional-open-to-closed persistence.
- Active session checkpoints are upserted and protected by TTL plus explicit session-end cleanup.
- The synthetic runner persists compact `backtest_runs` metadata only.
- The MT5 bridge stores execution idempotency reservations and its migration marker in MongoDB.
- Provider streams start only when `QOIN_LEDGER_MAINTENANCE_TOKEN` is a non-empty secret of at least 32 characters. Health exposes `market_event_ingestion.ready`; missing configuration prevents provider sockets from starting.
- `qoin-measure-ledger-v2` is disabled because its evaluator still depended on the retired raw-event stream. Existing saved selections receive an explicit HTTP 410 response instead of a stale historical decision.

### Retired paths

- Public Drogon `/api/v1/events` proxy removed.
- Legacy synchronous replay and asynchronous backtest-job routes removed.
- Historical backfill/import routes removed.
- Legacy market-data, ledger-maintenance, dataset-manifest, research-archive and legacy market-vector routes removed.
- Automatic historical Binance and MT5 workers no longer start.
- Startup indexes/recovery mutations for retired stores removed.
- Old helper implementations remain in source, but Phase 7 route and fresh-database integration assertions verify that retired paths are not reachable. Existing collections were left untouched.

### Preserved current-state behavior requiring scope confirmation

The live event handler still performs compact current-state upserts to `operating_cycles` and `paper_sessions` when those features are active. Detailed per-event paper decisions/trades and raw market events are not written. Phase 4 explicitly preserved these app-state records; B-004 records that the latest narrow collection allowlist does not name them explicitly.

### Idempotency and seven-force protection

- `crates/qoin-vector-engine` is unchanged; compare against `master` reports zero changed files in that crate.
- Wallet, M-Pesa, `live_orders`, and `broker_fanout` idempotency implementations were not modified.
- MT5 bridge reservations are inserted before `order_check`/`order_send`; unknown outcomes are never automatically resent.
- Legacy SQLite is read only by the one-time migration utility. No ongoing SQLite persistence remains in the bridge. The source file is never modified or deleted by the utility.

## CI verification status on master

- The Axum–Drogon–MongoDB integration workflow passed on integration commit `5a45384999b5e4290214e11e62ced39c323e6e0a`, including assertions that live ingestion writes zero documents to `market_events`, `market_states`, `market_vectors`, `trade_decisions`, and the legacy relationship ledger.
- The Rust engine workflow on that earlier integration commit exposed one invalid BSON regression-test fixture: it created an adaptive model with no observed feature. The fixture was corrected on master by adding a valid OrderFlowImbalance observation before serialization.
- The subsequent master integration commit `32c8e77203486f54c2fa284279ccaafdcf2effd4` triggered the Rust workspace, engine, vector-quality, container, mobile, live-workspace, and Axum–Drogon–MongoDB integration workflows. At the time of this report update those runs were queued; no green result is claimed for that commit yet.
- Live trading remains disabled. B-002 (daily realized-loss definition) and B-003 (MT5 idempotency journal cutover on the actual bridge host) remain open. Historical data licensing/coverage is still governed by B-001.
