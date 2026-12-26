# Qoin supervised execution — UNTESTED handoff

## Branch and safety

- Repository: `capiyo/Qoin-full-repo`
- Branch: `work/supervised-live-backtest-scanner`
- User-supplied base: `bd061359a2906689c729fb19a38b80813d32b3ae`
- Branch head observed before this handoff refresh: `52efacd18179bb4f04d777c42ae28fbdd7888d9e`
- All changes remain on this work branch. No merge or deployment.
- User explicitly prohibited builds and test execution; none were run.
- No real broker orders were placed and no Live session was armed.
- Every code/test/handoff commit in this continuation is marked `UNTESTED`.
- Replay-local warm-up implementation commits: `e84691b`, `74b7440`, `f2f31bf`, `2e06f12`; handoff refresh commit follows this list.

## Implemented in this continuation

### Specification
- Added root `SPEC.md` with the nine-step supervised Scanner/Live/Backtest contract, safety boundaries, automatic catalogue discovery, per-instrument learning windows, durable symbol checkpoints, recovery, tests and release controls.

### Automatic catalogue-driven Backtest
- Every autonomous Backtest start now discovers the provider-scoped canonical broker catalogue; discovery is no longer an opt-in request flag.
- A selected scalar or explicit symbol list is retained first, then the remaining provider catalogue is appended in deterministic order, de-duplicated and capped at 50.
- The exact normalized universe is persisted and checked during recovery.
- Legacy single-symbol requests remain accepted, but now expand to the eligible provider catalogue.

### Replay-local causal learning-window selector and warm-up gate
- Removed the Backtest start path's read from `scanner_instrument_learning_windows`; Backtest no longer requires Scanner to be running or its records to exist.
- In each instrument replay, the selector reads only the learner's completed prior windows before evaluating the current event/window. The current window is observed only after its decision is evaluated.
- Uses the same selector thresholds as Scanner: 15 minutes at >=120 prior observations and >=0.95 data quality; 30 minutes at >=60 and >=0.90; otherwise 60 minutes.
- Prior data quality is computed from prior learner diagonal observation counts divided by the prior completed-window count. No current/future event is used to choose the window.
- The selected duration is wired into the actual provider-backed replay decision gate. Until both the selected elapsed duration and adaptive evidence-readiness are satisfied, the action is forced neutral and `edge_execution_eligible` is false.
- Decision output records selected minutes, prior observation count, prior quality and warm-up completion.
- Added unit tests for selector thresholds and elapsed-time gate, and strengthened provider replay regression assertions for pre-warm-up neutral behavior and post-warm-up completion.
- **Limitation:** this remains cumulative full-prefix replay. The selector re-evaluates from the prior learner state at each decision window; deterministic disjoint multi-period test partitions are still not implemented.

### Durable per-symbol recovery retained
- Per-symbol result/failure records are stored under owner/session/checkpoint/symbol identity.
- Successful symbol records are validated and reused on recovery; completed symbols are skipped and the worker continues to the first missing symbol.
- The lease-guarded cursor advances only after a result/failure record is durable.
- Aggregate results retain original universe order and the enclosing checkpoint advances only after the full symbol list is terminal.

### Safety and verification
- No builds or tests were run.
- All commits in this continuation are marked `UNTESTED`.
- No merge, deployment, Live arming or real broker orders.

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
| 7. Autonomous multi-symbol Backtest | IMPLEMENTED IN SOURCE / UNTESTED | Serial same-provider symbol replay, per-symbol learner snapshots, progress, bounded results, durable per-symbol checkpoint recovery, and replay-local causal learning-window selection/gating written. Needs review/verification. |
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

## Follow-up audit — per-instrument windows, edge evidence, and multi-period evaluation (UNTESTED)

- Audited from the then-current branch head `4e77449a09a8ade343cc3bff09be3d2fdea9a7e8`; the branch had advanced beyond the earlier `d4331bef` handoff while this work was being resumed.
- The prior Backtest implementation depended on fresh Scanner records. That dependency has now been removed. Backtest selects the learning window within the replay from prior completed windows and enforces it in the replay gate; Scanner is not required.
- Scanner may continue to publish its own estimate for display/monitoring, but it is not authoritative for Backtest warm-up selection.
- The Scanner's `outcome_validation` gate still has no producer that writes the required edge-level evidence. There is an existing delayed directional-outcome learner: decisions are queued with edge IDs and round-trip cost estimates, then matured only after the label horizon using a later observed price. That trains directional weights, but it does not persist edge-level sample records, after-cost expectancy, or consecutive qualification checks. Do not treat it as a complete Scanner qualification producer.
- The existing historical strategy evidence loader also calculates conservative forward-return evidence from signal history and later market events, but it is used for risk preflight and does not populate the adaptive edge's `outcome_validation` record. Its output must not be mistaken for the missing producer.
- Backtest's old Scanner-record lookup and first-phase maximum-window override have been removed. Existing request duration bounds and saved phase scheduling remain separate from the replay-local warm-up gate; the five-minute decision-window invariant remains.
- Multi-period evaluation is not yet implemented. Current replay still advances cumulative full-prefix checkpoints; it does not run deterministic disjoint historical periods with independent warm-up per period and durable `(owner, session, instrument, period)` results.

### Required next implementation order

1. Implement and integrate the edge-outcome evidence producer first. Consume only matured forward outcomes, preserve edge/decision identity, apply recorded round-trip costs, deduplicate by decision ID, persist bounded samples, calculate net expectancy, and maintain consecutive passing checks. Wire its persisted output into the exact edge lifecycle record read by Scanner. Add tests for future-label rejection, duplicate ingestion, edge isolation, cost deductions, failed-check reset, and promotion thresholds.
2. Add deterministic disjoint multi-period replay for each instrument, ensuring each test period selects its learning window only from observations strictly before that period and stores independent period checkpoints/results. Current replay remains cumulative-prefix.
3. Implement deterministic disjoint multi-period replay for every instrument, using each instrument's selected learning window, no lookahead across boundaries, independent learner warm-up per period, and durable period checkpoints/recovery. Include losing periods; never select periods based on their outcomes.
4. Add source-level regression tests for all three areas. Do not run builds or tests unless separately authorized. Keep all commits marked `UNTESTED`; no merge, deployment, or real orders.

This audit-only handoff update does not claim that the requested producer, Scanner window selector, or multi-period evaluator has been implemented.
