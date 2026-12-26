# Qoin supervised execution — UNTESTED handoff

## Branch and safety

- Repository: `capiyo/Qoin-full-repo`
- Branch: `work/supervised-live-backtest-scanner`
- User-supplied base: `bd061359a2906689c729fb19a38b80813d32b3ae`
- Branch head observed before this handoff refresh: `76f1a2c652bd56a9f1ae585a4a9c207f8e1f66e7`
- All changes remain on this work branch. No merge or deployment.
- User explicitly prohibited builds and test execution; none were run.
- No real broker orders were placed and no Live session was armed.
- Every code/test/handoff commit in this continuation is marked `UNTESTED`.
- Replay-local warm-up implementation commits: `e84691b`, `74b7440`, `f2f31bf`, `2e06f12`.
- Scanner qualification hardening commits: `cdb0d68` (symmetric short-return denominator and streak helper/tests), `2d7ec42` (advance checks by outcome completion order), `913cd61` (handoff refresh), `e460816` (qualification/watchlist specification). The branch then received `76f1a2c` for MongoDB indexes.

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

### Scanner outcome qualification audit and hardening

- Confirmed that later branch commits had already implemented the edge-specific outcome producer and five-slot watchlist, although the earlier handoff still described them as missing.
- The producer is wired into the Scanner supervisor: it stores pending owner/provider/instrument/edge/generation/window-scoped samples, waits for the forward label horizon, uses a later canonical trade, deducts verified spread/commission/fill-slippage, and persists qualification state consumed by the watchlist.
- Five-slot active/queued lifecycle and fresh-engine revalidation are present. Branch commit `76f1a2c` adds indexes for the outcome, validation, watchlist and transition collections.
- Corrected short-side gross return to use entry notional as the denominator, matching long-side percentage-return semantics. Added a negative short-return assertion.
- Extracted the consecutive-check transition into a pure helper so duplicate refreshes do not advance the pass count and a newly failed check resets the streak. Added regression coverage for the 30-trade/3-pass progression.
- Completed outcome scans now sort by label completion time rather than decision time, preventing a late-maturing earlier decision from being skipped by the latest-sample idempotency cursor.
- These source changes and tests are **UNTESTED**. MongoDB integration, concurrent worker behavior, and runtime qualification have not been verified.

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
| 3. Scanner edge qualification and active watchlist | IMPLEMENTED IN SOURCE / UNTESTED | Owner/provider/edge-scoped pending samples, matured forward labels, verified spread/commission/slippage deductions, conservative after-cost lower-bound expectancy, 30-trade/3-pass floor, five active slots, queued revalidation, edge-loss removal and audit events are present. Needs integration verification. |
| 4. Live starts Scanner and consumes eligible signals | PARTIAL | Live start ensures Scanner is on; Scanner remains non-executing and Live remains the sole broker dispatcher. Fresh-entry/expiry/price-movement and watchlist transition behavior still needs end-to-end proof. |
| 5. Stop/disconnect/position lifecycle | PARTIAL | Existing controls stop new entries and preserve open-position management; disconnect is fail-closed and requires explicit restart. Partial-fill and broker-side protective-stop behavior still needs mocked integration evidence. |
| 6. Execution feedback and confidence updates | MISSING / PARTIAL | Failure/cost feedback and batched outcome-trained confidence updates (batch 20, capped adjustment) are not fully integrated. |
| 7. Autonomous multi-symbol Backtest | IMPLEMENTED IN SOURCE / UNTESTED | Serial same-provider symbol replay, per-symbol learner snapshots, progress, bounded results, durable per-symbol checkpoint recovery, and replay-local causal learning-window selection/gating written. Needs review/verification. |
| 8. Header controls and Archive results | PARTIAL / UNTESTED | Live 1.5-second hold, tap-to-stop, Backtest/Scanner controls, Backtest long-press details and instrument progress/result cards exist. Mounted pointer/fake-timer coverage remains. |
| 9. Regression and integration tests | PARTIAL / UNTESTED | Unit tests written for task/gesture/edge/backtest behavior. Broker-disconnect Mongo/provider integration and structural Backtest/Live isolation tests remain. No tests were run. |

## Still unfinished — do not mark DONE

1. **Deterministic disjoint multi-period replay:** replace cumulative full-prefix checkpoint evaluation with independent historical test periods for every instrument. Each period must choose its learning window from strictly earlier data, warm up only from its own pre-period prefix, persist `(owner, session, instrument, period)` results and snapshots, and recover without cross-period learner leakage.
2. **Execution feedback:** update per-instrument cost estimates/pause on execution failures; apply closed-trade outcomes in batches of 20 with a bounded confidence adjustment; score signals Live did not take.
3. **CPU isolation:** identify synchronous vector/relationship hot paths and move only CPU work to bounded blocking capacity; retain async Mongo/provider I/O and cancellation.
4. **Live entry freshness and exits:** add explicit tests for fresh-entry-only behavior, expired/price-moved rejection, no late joins, partial fills, reduce-only exits after stop, and protective stops where provider-supported.
5. **Structural Backtest/Live isolation:** prove Backtest cannot mutate `live_controls`, invoke broker adapters, reach Live dispatch or submit orders. Keep simulated execution on a separate type/path.
6. **Mounted header gesture test:** use the existing React test harness to test pointer-down/up/cancel with fake timers, including release before 1.5 seconds and tap-to-stop.
7. **Disconnect integration tests:** with Mongo/provider mocks, prove Scanner and Live stop on disconnect, entries remain disabled after reconnect until explicit restart, existing positions are still managed, and startup/disconnect races cannot duplicate workers.
8. **Verification:** builds and tests remain unverified by explicit user instruction. Never claim success. A later authorized verification pass is required.

## Exact next implementation step

Implement deterministic disjoint multi-period replay for each discovered instrument. Each period must use a strictly earlier warm-up prefix to select and freeze its per-instrument learning window, exclude warm-up decisions/fills from period performance, isolate learner state between periods, and persist/recover durable period checkpoints without leaking observations across boundaries.

Do not merge or deploy. Keep all broker-order tests mocked or demo-only. No real orders.

## Follow-up audit — per-instrument windows, edge evidence, and multi-period evaluation (UNTESTED)

- Audited from the then-current branch head `4e77449a09a8ade343cc3bff09be3d2fdea9a7e8`; the branch had advanced beyond the earlier `d4331bef` handoff while this work was being resumed.
- The prior Backtest implementation depended on fresh Scanner records. That dependency has now been removed. Backtest selects the learning window within the replay from prior completed windows and enforces it in the replay gate; Scanner is not required.
- Scanner may continue to publish its own estimate for display/monitoring, but it is not authoritative for Backtest warm-up selection.
- The current Scanner source contains a separate owner/provider/instrument/edge/generation/learning-window scoped qualification producer. It persists immutable decision samples, waits until the selected forward horizon has matured, labels against a later canonical trade, deducts verified spread/commission/slippage, computes a conservative net-expectancy lower bound, and persists the qualification state read by the owner-scoped watchlist path. This is separate from the directional-weight learner.
- Qualification uses insert-once sample identity, bounded completed samples, and a 30-trade / three-consecutive-check minimum that configuration cannot weaken. A new failed check resets the streak; duplicate latest-sample refreshes do not advance it. Completed outcomes are ordered by completion time so late-maturing earlier decisions are not skipped.
- Scanner source also contains a five-active-slot watchlist, deterministic queued entries, revalidation against the latest engine edge identity/freshness and persisted qualification, transition audit events, and removal of invalid/expired/edge-lost entries. This is source-level status only; Mongo/provider integration behavior remains UNTESTED.
- The existing historical strategy evidence loader also calculates conservative forward-return evidence from signal history and later market events, but it is used for risk preflight and does not populate the adaptive edge's `outcome_validation` record. Its output must not be mistaken for the missing producer.
- Backtest's old Scanner-record lookup and first-phase maximum-window override have been removed. Existing request duration bounds and saved phase scheduling remain separate from the replay-local warm-up gate; the five-minute decision-window invariant remains.
- Multi-period evaluation is not yet implemented. Current replay still advances cumulative full-prefix checkpoints; it does not run deterministic disjoint historical periods with independent warm-up per period and durable `(owner, session, instrument, period)` results.

### Required next implementation order

1. Implement deterministic disjoint multi-period replay for every instrument, with pre-period-only selector evidence, frozen per-period window choice, independent warm-up state, no cross-boundary labels, and durable per-period checkpoints/results/recovery.
2. Implement execution feedback and confidence updates: batch 20 matured closed-trade outcomes, cap adjustments, deduplicate executions, and include signals not taken by Live.
3. Move synchronous vector/relationship CPU work to a bounded worker pool without moving MongoDB/provider I/O off async paths.

This handoff reflects source inspection and UNTESTED code edits only. No build or test was run.

## Latest continuation — Scanner edge evidence, five-slot queue, and Live gate (UNTESTED)

- Starting from the then-current branch head bd061359a2906689c729fb19a38b80813d32b3ae; all work remains on work/supervised-live-backtest-scanner.
- Latest code head before this handoff refresh: b664d9d20124f543ad07d02a2f3d704fa8db05a7.
- Edge evidence is now produced from Scanner candidate decisions using the selected per-instrument learning window. Samples are idempotently keyed by owner, provider, instrument, edge generation, window and decision event; the sample is persisted once and matured only after the forward horizon from its simulated entry event.
- Matured labels use a later canonical trade event, reject future observations, deduct verified spread, round-trip commission and broker-reconciled slippage, and store gross/net return plus label provenance. Completed samples are bounded and edge-scoped; qualification uses a conservative lower confidence bound, with the existing 30-trade and three-consecutive-passing-check minimums. Configuration is clamped so it cannot lower either threshold.
- Negative and neutral outcomes are eligible for sampling whenever cost inputs are verified. The separate Live preflight still retains its positive expected-edge requirement; this avoids selecting only already-positive predictions for Scanner learning evidence.
- The selected learning window is loaded from Scanner's persisted per-instrument learning-window policy and carried into sample and qualification identity. The forward label horizon starts at the simulated entry event rather than signal time, and the label lookup upper bound is capped at the current time.
- A five-active-instrument owner watchlist is persisted separately from the opportunity archive. Additional qualified edges enter a deterministic expectancy-ranked queue. Queue promotion rechecks current edge identity/freshness, validity, owner/provider-scoped validation and unchanged thresholds. Edge loss or expiry removes new-entry permission and records transition events. Scanner stop revokes active/queued new-entry permission and persisted adaptive opportunities.
- Live's broker dispatcher now fails closed for BUY/SELL unless the owner/provider/instrument has an active, unexpired watchlist record whose persisted validation still meets the minimum sample, consecutive-pass and positive after-cost expectancy conditions. CLOSE is intentionally exempt so an existing position can still be exited after Scanner stops or an edge is removed.
- Added source tests for directional returns, cost deductions, sample identity/deduplication, failed-check streak reset, configured threshold floors, five-slot decisions, watchlist filters, learning-window policy and entry-relative outcome horizon.
- The previous handoff's items “outcome qualification producer” and “five-active-slot cap/queue” are no longer missing at source level. They remain UNTESTED and require integration/runtime verification.

### Remaining work

1. Deterministic disjoint multi-period Backtest replay with period-isolated warm-up, labels, checkpoints and recovery.
2. Execution feedback: update/pause per-instrument cost estimates on failures; apply closed-trade outcomes in batches of 20 with capped confidence changes; score signals Live did not take.
3. Move synchronous vector/relationship CPU work to bounded blocking capacity while keeping Mongo/provider I/O async and cancellation-aware.
4. Complete explicit Live tests for fresh-entry-only behavior, expiry/price movement, no late joins, partial fills, reduce-only exits after stop, and provider-supported protective stops.
5. Complete structural Backtest/Live isolation tests, mounted header gesture tests, and Mongo/provider disconnect/restart integration tests.

### Verification and safety

- ALL commits remain marked UNTESTED. No build, test command, formatter, clippy, or runtime was run, per instruction.
- No merge, deployment, Live arming or real broker orders.
- Latest branch head is the code head above until this handoff commit is created. Re-fetch the branch head before further edits because this work branch has received concurrent commits during the continuation.


## Superseding branch checkpoint — 2026-12-26 (UNTESTED)

- Current code head before this handoff update: fc2dd109dca73cd75d51047fa7a5f9d2012ca37c. This supersedes the older b664d9d reference above.
- Live BUY/SELL dispatch now checks the active owner/provider watchlist and revalidates the persisted edge record before reaching broker execution. Matching supports both canonical instrument ID and provider-native symbol; CLOSE bypasses the entry gate to preserve exit capability.
- Cost evidence is bound to the candidate decision timestamp: quote and commission observations must be no later than the decision plus the small synchronization allowance, and realized-slippage evidence must predate the decision. Historical strategy and slippage evidence lookups use the decision timestamp rather than wall-clock now.
- Scanner's persisted learning-window selection is bound to the exact decision event ID and event-time cutoff; a stale or mismatched selection cannot qualify another candidate.
- Backtest source now partitions the requested historical interval into at least three deterministic, non-overlapping evaluation periods, stores period-indexed learner snapshots/results, and requires the period count on recovery. This is source-level work only; review that each period has a strictly prior warm-up prefix and no cross-period label/learner leakage before treating it as complete.
- Added tests for three-period range coverage, period minimums, decision-time cost provenance, and Live native-symbol/canonical-ID watchlist matching. Tests remain unexecuted.

### Current state

- Scanner edge producer, five-active-slot queue/recheck, stop revocation, and Live entry gating are implemented in source; do not describe them as runtime-verified.
- Autonomous Backtest multi-period partitioning is implemented in source but still requires a focused causality/recovery review and tests.
- Remaining: execution feedback and batch-20 confidence learning; CPU isolation; explicit stale/late-entry, partial-fill, reduce-only exit and protective-stop tests; Backtest/Live structural isolation; mounted gesture and disconnect integration tests; eventual authorized builds/tests.
- No builds or tests were run. Every commit is marked UNTESTED. No merge, deployment, Live arming, or real broker orders.


## Final continuation notes — latest code review (UNTESTED)

- The branch now includes the follow-up causality hardening: historical strategy and slippage evidence are queried as of the candidate decision timestamp; quote/commission timestamps are bounded relative to that decision; slippage evidence must predate it. Persisted learning-window selection is tied to the exact decision event ID and exclusive evidence cutoff.
- Forward labels are bounded to the current time. A sample with no canonical trade inside the five-minute label tolerance is retired as unlabelled rather than remaining pending forever.
- Scanner status now suppresses active watchlist entries when the owner worker lease expires, so stale workers do not appear to authorize new entries.
- Autonomous Backtest requires at least three independent evaluation periods and rejects historical ranges too short to provide the configured maximum learning-window warm-up plus a five-minute decision window in each period. Period durations are normalized to three equal slices while preserving total requested duration.
- Latest code head at this review: 4f67d3d5033aab78e8d38b61b14fc6f8778ced7f. All commits are marked UNTESTED; no build, formatter, clippy, test, or runtime was executed.


## Latest follow-up commits (UNTESTED)

- Current code head before this note: ae2efbad44f7472d130d26c47b0002703e0f0378.
- Scanner opportunities API now returns no active items unless the owner's Scanner control is running with an unexpired lease; database lookup errors fail closed.
- Independent Backtest period checkpoints now retain per-instrument result summaries alongside learner snapshots. A source test covers fresh learner observations with matching schema and rejects schema drift as carryover.
- The Backtest implementation is therefore further along at source level, but its per-period warm-up/data boundaries, result aggregation and recovery still need an authorized verification pass. Do not treat source tests as executed.
