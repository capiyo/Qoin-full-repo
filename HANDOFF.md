# Qoin supervised execution — UNTESTED handoff

## Branch and safety

- Repository: `capiyo/Qoin-full-repo`
- Branch: `work/supervised-live-backtest-scanner`
- User-supplied base: `bd061359a2906689c729fb19a38b80813d32b3ae`
- Latest branch head at this handoff: `dc55e0e7946d420cd2e74f32691ef017f4fa002e`
- All changes remain on this work branch. No merge or deployment.
- User explicitly prohibited builds and test execution; none were run.
- No real broker orders were placed and no Live session was armed.
- Every code/test/handoff commit in this continuation is marked `UNTESTED`.

## Implemented in this continuation

### Live / Scanner supervision

- Live start now ensures the separate owner-scoped Scanner control is running before arming Live.
- The Scanner control remains explicitly execution-disabled: `execution_enabled=false`, `execution_mode=disabled`, `live_trading_enabled=false`.
- Scanner remains independently startable/stoppable; stopping Live does not stop Scanner.
- Added a regression test for the distinct execution-disabled Scanner control document.
- Existing Live start continues to validate saved provider/instrument scope and selected active, verified, healthy, trading-enabled live accounts on the backend.

### Scanner edge qualification

- Adaptive-mechanics signals now fail closed unless their edge lifecycle contains an explicit `outcome_validation` record with:
  - `status=qualified`
  - `out_of_sample=true`
  - `costs_included=true`
  - positive finite `net_expectancy_after_costs_bps`
  - at least 30 `simulated_trade_count`
  - at least 3 `consecutive_passing_checks`
- Thresholds are configurable with `QOIN_EDGE_MIN_SIMULATED_TRADES` and `QOIN_EDGE_MIN_CONSECUTIVE_PASSES`; defaults are 30 and 3, and values are bounded.
- Added regression tests for missing/negative expectancy, missing after-cost evidence, insufficient trade samples and insufficient consecutive passes.
- **Important limitation:** the scanner now requires this evidence, but this continuation has not completed the producer/replay pipeline that writes and maintains `outcome_validation`. Until that producer exists, adaptive-mechanics edges without an independently persisted qualification record are correctly blocked. Do not weaken this gate to make signals appear.

### Autonomous multi-symbol Backtest

- Header starts a bounded, same-provider/same-asset-class universe with the selected instrument first; universe selection is normalized, deduplicated and capped at 50.
- Backend retains legacy single-symbol compatibility and validates explicit lists or provider-discovered symbols.
- Provider discovery is opt-in and restricted to validated canonical instruments whose venue namespace belongs to the requested provider.
- Each symbol is replayed sequentially with its own learner state. Five-minute decision windows and the 60-minute first learning phase remain enforced.
- Per-symbol results and learner snapshots are persisted separately; phase snapshot IDs include owner, session, phase, instrument and provider run identity.
- Recovery validates the stored universe and reuses durable per-symbol checkpoint records rather than recomputing already completed symbols.
- Added a lease-guarded symbol cursor and per-symbol checkpoint records. The cursor advances only after a symbol result/failure record is durable; the checkpoint advances after the complete universe.
- Per-symbol records include provider/run identity, compact result and learner snapshot; stored results are validated before recovery reuse.
- Failed non-retryable instruments are retained as per-instrument failures without hiding successful symbols; transient provider failures return to retry/backoff.
- UI progress exposes current instrument/checkpoint progress and per-instrument result cards.
- Added unit tests for bounded/unique normalization, legacy single-symbol compatibility, provider scoping, phase/symbol/run identity, per-symbol learner comparison and compact result bounds. These tests were written but not run.

## Steps 1–9 status

This status maps the nine work areas in the user's request and does not claim build or runtime verification.

| Step | Status | Current state / remaining |
|---|---|---|
| 1. Inspect/build backend and frontend; fix failures | PARTIAL / UNTESTED | Source inspection and code edits only. Builds intentionally skipped. Existing 60-minute learning and five-minute window design preserved. |
| 2. Separate supervised Scanner, Live and Backtest tasks | PARTIAL | Existing `TaskSupervisor`, durable owner controls and cooperative cancellation retained. Needs full race/integration coverage. |
| 3. Scanner edge qualification and active watchlist | PARTIAL / FAIL-CLOSED | Outcome gate added. Qualification evidence producer, max-five active instrument cap, queueing, periodic recheck and edge-loss removal are not complete. |
| 4. Live starts Scanner and consumes eligible signals | PARTIAL | Live start ensures Scanner is on; Scanner remains non-executing and Live remains the sole broker dispatcher. Fresh-entry/expiry/price-movement and watchlist transition behavior still needs end-to-end proof. |
| 5. Stop/disconnect/position lifecycle | PARTIAL | Existing controls stop new entries and preserve open-position management; disconnect is fail-closed and requires explicit restart. Partial-fill and broker-side protective-stop behavior still needs mocked integration evidence. |
| 6. Execution feedback and confidence updates | MISSING / PARTIAL | Failure/cost feedback and batched outcome-trained confidence updates (batch 20, capped adjustment) are not fully integrated. |
| 7. Autonomous multi-symbol Backtest | IMPLEMENTED IN SOURCE / UNTESTED | Serial same-provider symbol replay, per-symbol learner snapshots, progress, bounded results and durable per-symbol checkpoint recovery written. Needs review/verification. |
| 8. Header controls and Archive results | PARTIAL / UNTESTED | Live 1.5-second hold, tap-to-stop, Backtest/Scanner controls, Backtest long-press details and instrument progress/result cards exist. Mounted pointer/fake-timer coverage remains. |
| 9. Regression and integration tests | PARTIAL / UNTESTED | Unit tests written for task/gesture/edge/backtest behavior. Broker-disconnect Mongo/provider integration and structural Backtest/Live isolation tests remain. No tests were run. |

## Still unfinished — do not mark DONE

1. **Outcome qualification producer:** persist edge-specific out-of-sample simulated trade count, after-cost expectancy and consecutive passing checks; replay must reconstruct the same qualification evidence. Scanner currently blocks adaptive edges without this record.
2. **Watchlist cap and lifecycle:** implement configurable maximum five active instruments, deterministic queueing, recheck before activation, automatic add/remove logging, and edge-loss removal that blocks new entries while leaving existing positions managed.
3. **Execution feedback:** update per-instrument cost estimates/pause on execution failures; apply closed-trade outcomes in batches of 20 with a bounded confidence adjustment; score signals Live did not take.
4. **CPU isolation:** identify the synchronous pure vector/relationship hot path and move only that work to bounded `spawn_blocking`/worker capacity. Keep MongoDB and provider I/O async and cancellation-aware.
5. **Live entry freshness and exits:** add explicit tests for fresh-entry-only behavior, expired/price-moved rejection, no late joins, partial fills, reduce-only exits after stop, and protective stops where provider-supported.
6. **Structural Backtest/Live isolation:** prove Backtest cannot mutate `live_controls`, invoke broker adapters, reach Live dispatch or submit orders. Keep simulated execution on a separate type/path.
7. **Mounted header gesture test:** use the existing React test harness to test pointer-down/up/cancel with fake timers, including release before 1.5 seconds and tap-to-stop.
8. **Disconnect integration tests:** with Mongo/provider mocks, prove Scanner and Live stop on disconnect, entries remain disabled after reconnect until explicit restart, existing positions are still managed, and startup/disconnect races cannot duplicate workers.
9. **Verification:** builds and tests remain unverified by explicit user instruction. Never claim success. A later authorized verification pass is required.

## Exact next implementation step

Implement the outcome-validation producer and persistence path for each edge. Use genuinely out-of-sample simulated trade outcomes with fees/slippage included; calculate expectancy after costs, enforce the configured minimum sample size, and persist consecutive passing checks per edge identity. Replays must be deterministic and must not count the same trade twice. Add tests for duplicate outcome ingestion, edge identity isolation, fee/slippage deductions, pass reset on a failed check, and the 30-trade/3-pass defaults. Then implement the configurable five-instrument active cap, queue and recheck lifecycle.

Do not merge or deploy. Keep all broker-order tests mocked or demo-only. No real orders.
