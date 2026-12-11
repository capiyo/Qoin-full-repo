# Qoin state-paced engine migration — final report

**Report status: IMPLEMENTATION COMPLETE THROUGH PHASE 10; FINAL CI VERIFICATION PENDING.**

Repository: `capiyo/Qoin-full-repo`  
Work branch: `state-paced-engine`  
Pull request: #37 (open, draft, base `master`)  
Latest code revision and current branch head at this report update: `f8709192b5e42d060ad9bb7e9982a943e9783619`.  
Branch comparison: diverged — 401 commits ahead and 11 behind `master` (GitHub PR comparison). Do not merge or rebase automatically. No `crates/qoin-vector-engine` files changed.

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

## CI verification status at report creation

The most recent completed workflow set before the latest ingestion-token, V2-disable, and Mongo-gateway-test changes was for code head `8a5114ea4a54c73f2141566c6de79937493265e4`. Rust workspace, Axum–Mongo integration, MT5, vector quality, engine, gateway, web, React Native and container workflows passed on that earlier head. The live-workspace workflow failed only because the separately deployed Render gateway returned HTTP 404 at `/health`.

The current branch head `7c232eca8038174e1ab2b84902f46b7b2f6dc034` has no associated workflow runs yet. The new Mongo historical replay gateway test, token readiness gate and health response, frontend health type, and V2-disable changes therefore remain unverified by CI.
- Rust workspace: `48624733750`
- Axum–Drogon MongoDB integration: `48624733916`
- MT5 mock/migration tests: `48624733822`
- Vector engine quality: `48624733746`
- Engine checks: `48624733884`
- Live workspace: `48624733735`
- Container build: `48624733911`
- Drogon gateway: `48624733873`
- React Native: `48624733839`
- Seven-force/research ablation: `48624733925`

A prior production live-workspace check failed because the separately deployed Render gateway health URL returned HTTP 404; this is distinct from the passing disposable Axum–Mongo integration runs. The current live-workspace check is still pending.

No `cargo fmt`, Clippy, Rust test, Python test, or integration result is claimed for the latest code until the corresponding current-head CI run completes.

## Open blockers — operator decisions/access required

1. **B-001 — Historical data license.** Do not download or use Binance Vision archives. The user must independently resolve the license or choose a written provider license, paid vendor, or recording the live feed to local archives. Synthetic fixtures only until then.
2. **B-002 — Daily realized-loss definition.** The user must define scope, denominator, aggregation/timezone and authoritative source. New state-paced entries and model-derived exits remain disabled. Independent stop-loss and max-hold exits remain available.
3. **B-003 — MT5 bridge-host cutover.** The actual Windows host and its previous `QOIN_MT5_IDEMPOTENCY_DB` file (default `qoin_mt5_bridge.sqlite3` in the bridge working directory) are unavailable here. Run the read-only importer on that host and verify counts, or explicitly confirm empty with `--confirm-empty`. Until the Mongo migration marker is complete, bridge health/readiness and order submission fail closed.
4. **B-004 — Mongo collection allowlist.** Confirm whether compact `operating_cycles` and `paper_sessions` current-state upserts are permitted operational/financial state or must move out of MongoDB. They were deliberately not removed because Phase 4 preserved user-facing session state.

## Post-Phase-10 follow-up — Mongo state-paced replay endpoint

After the Phase 10 report was drafted, the provider-neutral Mongo source was connected to an authenticated state-paced runner endpoint and exposed in the web/mobile Backtest panels. This endpoint reads only preserved historical-only rows from the retired `market_events` collection and persists compact `backtest_runs` metadata. It does not reactivate the retired historical import routes, create indexes on the retired collection, write raw events, or submit orders. A new integration test now seeds 390 disposable, provider-tagged quote rows and exercises the public gateway route, asserting proxy-mode replay and no additional legacy market writes. The test has not yet run on the current branch head. Dataset availability and source licensing remain unverified; if no preserved authorized dataset exists, a new Mongo historical store/ingestion workflow requires explicit user authorization.

## Safety statement

No production MongoDB database was queried, modified, dropped, truncated or migrated. No real broker credentials were used. No broker order was submitted. No Binance Vision archive was downloaded or used. The branch remains isolated from `master`; PR #37 remains open and draft.


## Fresh integration audit — 2026-12-10

**Audited source head:** `03c1e540dec2ed3618b2461f719acd9419c5443e`  
**Earlier source head:** `778e6057b0c5f95a2fa44390aa0bd02bfece3574`  
**New commits on this branch:** Rust formatting correction in the Mongo state-paced runner; MT5 mock correction so an explicit `None` broker result remains an ambiguous submission rather than being replaced with a fake successful result.

### Code-backed integration matrix

| Connection | Current finding | Status |
|---|---|---|
| Provider-normalized live events → state-paced session | Authenticated internal event handler updates the shared state, checkpoints and decision records. | Implemented; latest Rust and Mongo integration checks passed. |
| Seven-force engine → state-paced decision | Existing seven-force crate remains unchanged; state-paced path calls the shared engine. | Implemented; vector-quality and seven-force research checks passed. |
| Preserved Mongo history → state-paced runner | Read-only Mongo source queries only bounded `historical_only=true` rows with exact provider/venue/symbol and optional dataset identity. | Implemented; real authorized dataset availability remains unverified. |
| State-paced backtest → execution fills/PnL | Current state-paced Mongo endpoint returns decision traces and aggregate event/window metadata; it does not run fills, trade accounting or PnL. | Missing integration. |
| Existing execution-cost / walk-forward backtest → state-paced runner | Existing execution-cost and walk-forward workflows remain separate from the state-paced decision runner. No verified shared runner-to-simulator connection was found in this audit. | Not integrated / not verified. |
| Live event stream → paper session | Active event handler feeds the current signal to each active paper session and upserts compact current session state. | Connected; full parity with historical execution simulator is not established. |
| Paper trades → durable archive/history | Active migration deliberately does not persist detailed per-event paper decisions/trades; history handlers read separate collections, while the current active event path only upserts session state. | Incomplete; archive/history write path needs a deliberate storage design consistent with the no-backend-SQLite policy. |
| Broker-neutral preflight → broker submission | Shared contract validates account, instrument, quote, margin, capabilities and risk before calling adapter submission. | Implemented; live end-to-end execution remains unverified. |
| Exness adapter → complete position lifecycle | Adapter supports opening market positions with attached native stop and operation-status lookup. It explicitly rejects reduce-only closes; pending orders are unsupported; amend/cancel capabilities are false and cancel returns Unsupported. | Incomplete. |
| Broker contract → full position lifecycle | Current trait includes account/spec/quote/margin, submit, client-ID lookup, order status and cancel. It does not define position listing/closing, order amendment or streaming execution-report operations. | Missing contract surface. |
| Frontend → state-paced historical endpoint | Shared API client and web/mobile Backtest panels call the authenticated Mongo state-paced endpoint. | Connected; web and mobile checks passed. |
| Desktop trading UI / cross-platform parity | Desktop build was still running at this audit refresh; end-to-end parity is not established. | Pending verification. |

### Current-head CI results

For source head `03c1e540dec2ed3618b2461f719acd9419c5443e`:

- Rust workspace: **passed** — run `48693133679`.
- MT5 bridge mock/migration tests: **passed** — run `48693133616`.
- Engine checks, including Python reference tests: **passed** — run `48693133760`.
- Seven-force and legacy research ablation: **passed** — run `48693133542`.
- Drogon gateway: **passed** — run `48693133755`.
- Axum–Drogon Mongo integration: **passed** — run `48693133623`.
- Vector engine quality: **passed** — run `48693133821`.
- React web and React Native checks: **passed** as jobs in live-workspace run `48693133615`.
- Production smoke: **failed** — web returned HTTP 200, but configured Render gateway `https://qoin-gateway.onrender.com/health` returned HTTP 404. The deployment URL/path must be confirmed; no unverified host substitution was made.
- Desktop and container builds: **in progress** at report refresh; do not count them as passed.

### Remaining acceptance blockers

1. **B-001:** No confirmed authorized historical dataset. The current runner can only read compatible historical rows already preserved in MongoDB. No real-data performance backtest is established.
2. **Execution parity:** The state-paced backtest remains decision-only and is not yet connected to the execution simulator.
3. **Paper archive:** Detailed paper trade history is not connected to a durable archive writer. Resolve storage design without introducing backend SQLite or reviving retired market-event stores.
4. **Exness lifecycle:** No verified close-position path; pending orders, amendment and cancellation are not available through the current adapter capability contract.
5. **B-002:** Daily realized-loss scope, denominator, day boundary/timezone and authoritative source remain undefined; state-paced entries stay disabled.
6. **B-003:** Actual MT5 bridge-host SQLite journal migration/empty confirmation has not occurred; Mongo migration marker remains mandatory.
7. **B-004:** User confirmation is still required for whether `operating_cycles` and `paper_sessions` are permitted Mongo operational-state collections.
8. **Production gateway:** The configured Render health URL returns 404; correct production gateway URL and health route require operator/deployment verification.

**Readiness conclusion:** the state-paced decision pipeline and read-only Mongo replay plumbing are implemented, but Qoin is not yet production-data backtest ready. Paper processing is connected but its durable trade archive and simulator parity are incomplete. Live trading is not demo-ready: the Exness position lifecycle is incomplete and B-002/B-003 remain open. Real-money execution remains disabled.


## Paper event idempotency hardening — 2026-12-10

**Implementation commit:** `fa38bb6fff828ea40af93776cc5109c3a3744c54`

The paper account now persists its last accepted source event key (`ts_ms`, `event_id`) with the account snapshot. `PaperSession::process_event` rejects empty/invalid event identities and treats duplicate or out-of-order event deliveries as no-ops before they can change counters, pending actions, positions, cash or PnL.

This closes a concrete at-least-once delivery gap: if the live event handler persists a paper snapshot and the upstream feed retries the same event, the restored paper account no longer executes that event a second time. The watermark fields use serde defaults so older serialized paper sessions remain deserializable.

Added regression coverage for:
- Re-delivery of an already-processed buy event.
- An older event arriving after a newer event.
- Preserving the event watermark across serialize/deserialize recovery.

**Verification on implementation commit:** GitHub Actions Rust workspace run `48694125861` — state-paced formatting passed, Clippy passed, and the full Rust test step passed. The job's post-checkout cleanup was still completing at report refresh; no broader CI suite is claimed from this run.

**Scope:** This change only hardens in-memory paper-session event idempotency and its serialized recovery state. It does not resolve B-004, add detailed per-event Mongo paper-trade persistence, or establish backtest/paper execution parity. No broker integration, real order submission, production database access, or live-money activation was performed.
