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
- Uses the same shared continuous evidence-strength selector as Scanner. Defaults are 5–15 minutes, configurable through `QOIN_LEARNING_WINDOW_MIN_MINUTES` and `QOIN_LEARNING_WINDOW_MAX_MINUTES`; the duration moves within those bounds based only on prior observation count and data quality.
- Prior data quality is computed from prior learner diagonal observation counts divided by the prior completed-window count. No current/future event is used to choose the window.
- The selected duration is wired into the actual provider-backed replay decision gate. Until both the selected elapsed duration and adaptive evidence-readiness are satisfied, the action is forced neutral and `edge_execution_eligible` is false.
- Decision output records selected minutes, prior observation count, prior quality and warm-up completion.
- Added unit tests for selector thresholds and elapsed-time gate, and strengthened provider replay regression assertions for pre-warm-up neutral behavior and post-warm-up completion.
- The selector re-evaluates from the learner state accumulated strictly before each decision window. Autonomous sessions now partition the requested range into exactly three deterministic, half-open, non-overlapping periods; each period invokes a fresh replay and independent learner warm-up.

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
| 1. Inspect/build backend and frontend; fix failures | PARTIAL / UNTESTED | Source inspection and code edits only. Builds intentionally skipped. Adaptive per-instrument learning windows use configurable minimum/maximum bounds; five-minute decision windows remain fixed. |
| 2. Separate supervised Scanner, Live and Backtest tasks | PARTIAL | Existing `TaskSupervisor`, durable owner controls and cooperative cancellation retained. Needs full race/integration coverage. |
| 3. Scanner edge qualification and active watchlist | IMPLEMENTED IN SOURCE / UNTESTED | Owner/provider/edge-scoped pending samples, matured forward labels, verified spread/commission/slippage deductions, conservative after-cost lower-bound expectancy, 30-trade/3-pass floor, five active slots, queued revalidation, edge-loss removal and audit events are present. Needs integration verification. |
| 4. Live starts Scanner and consumes eligible signals | PARTIAL | Live start ensures Scanner is on; Scanner remains non-executing and Live remains the sole broker dispatcher. Fresh-entry/expiry/price-movement and watchlist transition behavior still needs end-to-end proof. |
| 5. Stop/disconnect/position lifecycle | PARTIAL | Existing controls stop new entries and preserve open-position management; disconnect is fail-closed and requires explicit restart. Partial-fill and broker-side protective-stop behavior still needs mocked integration evidence. |
| 6. Execution feedback and confidence updates | MISSING / PARTIAL | Failure/cost feedback and batched outcome-trained confidence updates (batch 20, capped adjustment) are not fully integrated. |
| 7. Autonomous multi-symbol Backtest | IMPLEMENTED IN SOURCE / UNTESTED | Serial same-provider symbol replay across three disjoint periods, fresh per-period learner warm-up, per-symbol/per-period durable checkpoints and recovery, and period-level instrument outcomes written. Needs focused causality/recovery review and verification. |
| 8. Header controls and Archive results | PARTIAL / UNTESTED | Live 1.5-second hold, tap-to-stop, Backtest/Scanner controls, Backtest long-press details and instrument progress/result cards exist. Mounted pointer/fake-timer coverage remains. |
| 9. Regression and integration tests | PARTIAL / UNTESTED | Unit tests written for task/gesture/edge/backtest behavior. Broker-disconnect Mongo/provider integration and structural Backtest/Live isolation tests remain. No tests were run. |

## Still unfinished — do not mark DONE

1. **Multi-period recovery audit:** verify interrupted period replay, lease-fenced recovery, per-symbol failures, and no cross-period learner/outcome leakage. The three-period partition and period-indexed result persistence are implemented in source; integration evidence is still absent.
2. **Execution feedback:** update per-instrument cost estimates/pause on execution failures; apply closed-trade outcomes in batches of 20 with a bounded confidence adjustment; score signals Live did not take.
3. **CPU isolation:** identify synchronous vector/relationship hot paths and move only CPU work to bounded blocking capacity; retain async Mongo/provider I/O and cancellation.
4. **Live entry freshness and exits:** add explicit tests for fresh-entry-only behavior, expired/price-moved rejection, no late joins, partial fills, reduce-only exits after stop, and protective stops where provider-supported.
5. **Structural Backtest/Live isolation:** prove Backtest cannot mutate `live_controls`, invoke broker adapters, reach Live dispatch or submit orders. Keep simulated execution on a separate type/path.
6. **Mounted header gesture test:** use the existing React test harness to test pointer-down/up/cancel with fake timers, including release before 1.5 seconds and tap-to-stop.
7. **Disconnect integration tests:** with Mongo/provider mocks, prove Scanner and Live stop on disconnect, entries remain disabled after reconnect until explicit restart, existing positions are still managed, and startup/disconnect races cannot duplicate workers.
8. **Verification:** builds and tests remain unverified by explicit user instruction. Never claim success. A later authorized verification pass is required.

## Exact next implementation step

Audit and harden recovery for the three independent periods, then implement the remaining execution-feedback path. Keep every edit and test UNTESTED; do not run builds/tests without authorization.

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
- Multi-period evaluation is now implemented in source: exactly three deterministic disjoint periods, fresh learner replay per period, period-scoped checkpoints, period-level instrument outcomes, and independent-schema validation. No runtime/recovery verification has been run.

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

## Superseding continuation — bounded learning windows and disjoint periods (UNTESTED)

- Current branch head before this handoff update: `61c282990bfe34dfeaede7d19eda20fe09c06f28`.
- Added shared `learning_window` policy used by Scanner and provider-backed Backtest replay. Defaults: minimum 5 minutes, maximum 15 minutes. Deployments may set `QOIN_LEARNING_WINDOW_MIN_MINUTES` and `QOIN_LEARNING_WINDOW_MAX_MINUTES`; malformed bounds are normalized and the maximum can never fall below the minimum.
- The selected duration is continuous within the configured bounds: prior evidence strength is based on completed observation count and data quality. Stronger prior evidence shortens the warm-up; sparse or invalid evidence uses the configured maximum. There is no fixed 60-minute learning fallback and no 15/30/60 lookup table.
- Scanner persists the per-instrument duration, configured bounds, evidence observation count/quality, exclusive event-time cutoff and exact selection event ID. The consumer verifies the record belongs to that candidate and that its duration remains within configured bounds. Scanner cards can surface the stored `learning_window_minutes` and evidence fields; do not substitute a global duration.
- Verified the edge evidence producer is present and wired: owner/provider/instrument/edge/generation/window-scoped samples are insert-once; outcomes mature only after the selected forward horizon against a later canonical trade; verified spread, commission and broker-reconciled slippage are deducted; conservative after-cost expectancy and consecutive checks are persisted and consumed by Scanner qualification. Missing costs remain unqualified. The existing 30-trade / three-consecutive-check floor remains fail-closed.
- Autonomous Backtest now runs exactly three deterministic, disjoint, half-open historical periods for every selected instrument. The period schedule preserves total session duration; each period receives its own from/to range and starts a fresh replay learner. Period results include instrument outcomes, learner snapshots and period boundaries. Schema identity is compared across periods, but learned weights/observation counts are not carried forward. Durable symbol checkpoints are scoped by period index and existing worker lease.
- Start rejects historical ranges that cannot provide each period with the configured maximum warm-up plus at least one five-minute decision window. Warm-up decisions remain non-executable until the replay gate and evidence readiness both pass.
- Added pure tests for bounded evidence-strength selection, invalid bounds, three-period exact coverage, no overlap, minimum period count, fresh learner schema checks, and per-period instrument result persistence. All tests are written but NOT executed.
- The one-hour rolling session-momentum feature and other source-freshness horizons are feature-specific inputs, not the learning-window/warm-up policy. The fixed 60-minute warm-up has been removed; the five-minute decision window remains intentionally fixed.

### Still required

1. Audit interruption/recovery at each period and symbol boundary, including stale lease fencing and durable failed-instrument records.
2. Verify that provider range filters are inclusive/exclusive exactly as assumed and that no event at a period boundary is counted twice.
3. Add mocked integration tests proving every instrument is replayed in all three periods, losing periods are retained, warm-up fills are excluded, and restart resumes the first incomplete period without cross-period learner leakage.
4. Complete execution feedback (deduplicated matured closed-trade outcomes in batches of 20, capped confidence updates, and scoring of signals Live did not take), bounded CPU worker isolation, structural Backtest/Live isolation, mounted header gesture tests, and broker disconnect integration tests.

No build, formatter, clippy, test command or runtime was run. No merge, deployment, Live arming or real broker orders. All commits remain UNTESTED.

## User continuation — edge evidence producer and five-slot watchlist (UNTESTED)

- Current code head before this handoff update: `d1eea29b` (test-module imports for independent-period helpers). This supersedes earlier branch-head references above.
- Source changes in this continuation touched:
  - `backend/rust-axum/src/scanner_worker.rs`
  - `backend/rust-axum/src/handlers/mod.rs`
  - `backend/rust-axum/src/routes/mod.rs`
  - `frontend/packages/core/src/qoinApi.ts`
  - `frontend/apps/web/src/components/LiveTradingPanel.tsx`
  - `frontend/apps/web/src/components/LiveTradingPanel.css`
- Edge samples are per owner/provider/canonical instrument/edge ID/generation/decision event/selected learning window. The exact source trade event supplies entry price/time. The chosen Scanner learning window is loaded from the persisted per-instrument record and is checked against the same event ID, exclusive event-time cutoff, observation count, quality and configured bounds.
- Samples are idempotent. They remain pending until the selected window has elapsed from the simulated entry event. The label is the first later canonical trade within the five-minute tolerance and no later than the current observation time. Missing forward prices expire as unlabelled rather than being counted as zero or left pending forever.
- Cost inputs are separately checked from the Live positive-edge preflight so losing/flat outcomes can still be learned. Each counted sample requires verified spread, commission and broker-reconciled fill-slippage evidence. Cost timestamps are decision-time causal: quote/commission observations are limited to the small decision synchronization allowance and slippage evidence must predate the decision. Historical strategy/slippage lookups use the candidate decision timestamp, not wall-clock time.
- The edge gate reads the persisted owner/provider-scoped validation record for the same edge generation and selected learning window. Expectancy is the conservative lower confidence bound of net returns after costs. The 30-trade and three-consecutive-distinct-check minimums remain unchanged; environment configuration is clamped so it cannot lower either minimum. Duplicate refreshes do not advance the streak; a newly failed check resets it.
- Every due sample group is refreshed independently of whether another fresh signal arrives. This allows matured labels to complete after the chosen window without requiring a new decision event.
- The owner watchlist has at most five active canonical instruments. Additional qualified edges are queued by net expectancy. Queue promotion rechecks the latest fresh engine lifecycle, expiry, exact owner/provider/edge validation and the same qualification floors. Active slots are rechecked and overflow is demoted; removals revoke new-entry permission and update persisted opportunity rows. Watchlist transitions are durably audited.
- Scanner stop pauses active/queued watchlist entries and revokes adaptive opportunities. A stale Scanner lease reports zero active slots and stale entries. The opportunities API requires a live Scanner lease and fails closed on state lookup errors.
- Live BUY/SELL dispatch is gated by an active, unexpired, owner/provider-scoped qualified watchlist record. Matching accepts canonical instrument ID or exact provider-native symbol. CLOSE is intentionally exempt so exits remain possible after Scanner stop or edge loss.
- MongoDB indexes were added for edge outcome maturity, validation lookup, watchlist/queue ordering, transition history and persisted learning-window lookup. The Live panel now displays active slots, queued count, and per-edge expectancy/trades/checks/window.
- Added source tests for directional return calculations, cost deductions and causality, sample identity, cost completeness independent of expected-edge sign, qualification streak reset/deduplication, immutable 30/3 floors, configured learning-window policy, five-slot decisions and current-engine revalidation.
- Autonomous Backtest has also advanced in this branch: three deterministic non-overlapping evaluation periods, per-period fresh learner state, period-scoped instrument results/checkpoints, schema continuity checks and range validation are present in source. Recovery and boundary behavior still need mocked integration verification.

### Remaining implementation and verification

1. Audit Backtest interruption/recovery at every period and symbol boundary, provider range inclusivity, duplicate boundary events, losing-period retention, warm-up fill exclusion and per-period learner isolation.
2. Complete execution feedback: update/pause per-instrument cost estimates on failures; deduplicate matured closed-trade outcomes in batches of 20; cap confidence adjustments; score signals Live did not take.
3. Move synchronous vector/relationship CPU work to bounded blocking capacity without moving MongoDB/provider I/O off async paths.
4. Complete explicit Live tests for stale/late entries, price movement, partial fills, reduce-only exits after stop, protective stops, and scanner-disconnect/reconnect races.
5. Complete structural Backtest/Live isolation tests, mounted header gesture tests and Mongo/provider mocked integration tests.

All code and test commits remain marked `UNTESTED`. No build, formatter, clippy, test command or runtime was run. No merge, deployment, Live arming or real broker orders.

## Boundary and evidence-provenance hardening — latest continuation (UNTESTED)

- Code head before this handoff update: `01c8465425d867c6fb0b67ac91191abdae620217`.
- Scanner's persisted window consumer now verifies not only the selected duration but also the stored minimum/maximum policy, observation count, data-quality value, exclusive event-time cutoff and exact decision event ID against the candidate being processed. BSON numeric values are normalized before persistence so integer/double encodings cannot silently change the evidence.
- Provider range audit confirmed the historical adapters and replay API use inclusive upper bounds. The three-period planner remains half-open internally, but each provider request now receives `period_to_ms - 1` so adjacent periods cannot double-count a boundary event. Period reports retain the exclusive period end and the final context reports the complete requested historical range.
- Corrected the deterministic remainder assertion for three-way schedule normalization and imported the period helper functions explicitly in their regression test module. All source tests remain unexecuted.
- Scanner and replay both use the shared bounded selector. Default bounds are 5–15 minutes; there is no fixed 60-minute warm-up fallback. The one-hour session-momentum feature remains a separate feature lookback, not a learner warm-up duration.

### Immediate next code-only work

1. Add mocked integration coverage for period restart after a partially completed instrument list, period-boundary inclusivity, and stale worker lease rejection.
2. Verify each instrument appears in all three periods, failed instruments are retained in every applicable period, and period metrics exclude all pre-readiness warm-up activity.
3. Continue the remaining execution-feedback, bounded CPU worker-pool, Live disconnect and structural Backtest/Live isolation work.

No build, formatter, clippy, test command or runtime was run. No merge, deployment, Live arming or real broker orders. Every commit remains marked UNTESTED.

## Strict prior-event selection correction — latest continuation (UNTESTED)

- Code head before this handoff update: `2fe63a92fc416258482d3f4c6d7d0f35a8e15eb1`.
- Found and fixed a causality leak in the Scanner's evidence producer: the previous implementation read `weight_observations` and quality after applying the current event. The Scanner now calls `ConcurrentWeightBook::update_with_prior`, which captures the prior instrument state atomically under the same lock before applying the current event.
- Signal snapshots now persist prior observation count and prior evidence quality separately from current-event data quality, plus an explicit exclusive event-time cutoff. Duplicate/out-of-order events receive no prior snapshot rather than borrowing a weight state that may include later events.
- Scanner candidate discovery requires the prior evidence-quality field and the minimum prior observation count. Window selection uses only those prior fields. The persisted per-instrument window is verified against the exact event ID, event timestamp, prior count/quality and current min/max configuration before it is used for forward outcome labels.
- Added an `asset_universe` regression test proving the current event is excluded from its own prior count and out-of-order events cannot use newer observations. Tests remain unexecuted.

No build, formatter, clippy, test command or runtime was run. No merge, deployment, Live arming or real broker orders. All commits remain UNTESTED.


## Strict symbol-checkpoint recovery validation — 2026-12-26 (UNTESTED)

- Starting branch head for this continuation: `dee088ffbe0f98aba5d1080fbce858a24b25f74e`. The branch also received concurrent Scanner provider-scoped watchlist identity work at that head.
- `backtest_sessions.rs` now decodes persisted per-symbol checkpoint records through one strict validator before recovery can skip them.
- Reusable records must match owner, session, checkpoint/period index, symbol, provider and a non-empty worker fencing token.
- Evaluated records must deserialize, pass the full simulated-only Backtest result validator, match the expected symbol, and have a persisted provider run ID equal to the result's run ID.
- Failed records are terminal only when they contain a non-empty reason. Unknown or pending statuses now fail closed rather than being silently treated as failed terminal work.
- Added source tests for valid evaluated/failed records, unknown status rejection, missing fencing token, provider mismatch and provider-run mismatch.
- Updated `SPEC.md` Step 6 with the strict recovery contract.
- Commits in this continuation:
  - `cc52a12` — strict symbol checkpoint decoder and recovery integration.
  - `90f37e2` — strict terminal checkpoint recovery tests.
  - `1062ca3` — Step 6 specification update.
- Current source and tests are **UNTESTED**. No build, test, formatter, clippy or runtime was run. No merge, deployment or real broker orders.
- This hardens persisted-record validation but does not eliminate the cross-collection race between a worker lease transfer and a symbol-checkpoint insert. A transactional or same-document commit protocol is still needed to make stale-worker writes impossible under every interleaving.

### Next code-only implementation order

1. Replace the cross-collection symbol-result/cursor write sequence with a lease-fenced durable commit protocol; add recovery tests for lease transfer at every persistence boundary.
2. Add period/symbol restart integration coverage with Mongo/provider mocks, including failed symbols retained in all periods and provider boundary inclusivity.
3. Implement execution feedback from deduplicated, reconciled closed-trade outcomes (20-outcome batches, bounded confidence updates, and non-taken signal scoring).
4. Move synchronous vector/relationship CPU work to bounded blocking capacity while keeping MongoDB/provider I/O async.
5. Complete Live disconnect, partial-fill/protective-exit, structural Backtest/Live isolation and mounted header gesture tests.

## Provider-isolated Scanner slots and evidence provenance — continuation (UNTESTED)

- Branch head at this handoff refresh: `f70b9f82bc1f69f31470f50ee89eceeaffdbb8f2`. This includes the source changes made in this continuation.
- Watchlist identity is now `owner_uid|provider|instrument_id`, so identical canonical instrument IDs on different brokers cannot overwrite each other's slot or validation linkage. The owner-wide five-active-slot cap remains shared across providers.
- Transition event IDs and opportunity revocation updates are provider-scoped too. This prevents an edge transition on one broker from revoking a same-ID opportunity belonging to another broker.
- Persisted edge cost evidence retains per-account snapshots with spread, commission, fill-slippage, source timestamps and exact slippage evidence IDs, in addition to conservative aggregate costs. Source-level assertions cover provider-isolated watchlist identity and cost provenance.
- Added a completed-outcome MongoDB index matching the owner/provider/instrument/edge/window qualification query and changed the watchlist transition index to include provider.
- Corrected MongoDB watchlist upserts so immutable `_id` is supplied only through `$setOnInsert`, never included in the update's `$set` document.

- Adaptive Archive opportunity rows now persist their provider and use provider-scoped idempotency. Startup explicitly finds and drops the prior provider-blind unique index, then creates the provider-aware unique index.
- Startup also revokes legacy provider-blind active/queued watchlist rows and adaptive opportunity rows lacking provider identity. This prevents old records from occupying slots or remaining eligible after the identity migration.
- The provider-aware index migration is source-only and untested; production MongoDB index migration and legacy data behavior still require a controlled paper/mock verification before deployment.
- Scanner qualification floors remain at least 30 completed out-of-sample trades and three consecutive distinct passing checks; no threshold was reduced. The five-slot active/queue lifecycle and fresh edge revalidation remain in place.

### Verification and remaining caution

- No build, formatter, clippy, test command or runtime was run, as requested. All new code and tests are marked `UNTESTED`.
- Source inspection only; MongoDB update semantics, index creation, provider cost evidence quality, concurrent scanner-worker behavior and Live dispatch still require mocked/integration verification before any real-money use.
- No merge, deployment, Live arming or real broker orders.


## Lease-fenced symbol checkpoint commit protocol — 2026-12-26 (UNTESTED)

- Continued from the strict checkpoint decoder work above.
- A symbol result/failure record is no longer trusted merely because it exists in `backtest_symbol_checkpoints`.
- After the result record is written and verified, the worker atomically updates the session document under the active lease-token/expiry/cancellation filter. That same update advances the symbol cursor and appends a `symbol_checkpoint_commits` marker containing the checkpoint ID and the record's writer lease token.
- Recovery only reuses a symbol record when the session-side marker matches both its checkpoint ID and its stored lease token. A record written by a stale worker after lease transfer cannot acquire the marker; it is treated as uncommitted, deleted by its exact stored token, and replayed.
- Existing committed records from an earlier worker lease remain reusable because the marker preserves the original writer token while the cursor update is fenced by the current worker's lease.
- Added a pure regression test for exact checkpoint/token marker matching and rejection of stale-token, wrong-period and missing markers.
- Updated `SPEC.md` Step 6 to require this two-stage durable-write/session-commit protocol.
- Additional commits:
  - `33ea9d9` — lease-fenced session commit marker and recovery check.
  - `88287f4` — ensure all evaluated/failed symbol paths commit their cursor with the marker.
  - `f738cc5` — marker identity regression test.
  - `5b2c5f4` — Step 6 protocol specification.
- All changes are **UNTESTED**. No build, test, formatter, clippy or runtime was run. No merge, deployment, Live arming or real broker orders.
- If a stale record wins the unique insert race after an uncommitted record is cleared, the current attempt fails verification and the retry/recovery path must clear it again; it is never accepted without the session commit marker.



## Adaptive learning window and independent-period follow-through — UNTESTED

- Resumed from branch head `08d41bc8e8675e9ce282705056f9e738707d9af6`; the branch had already advanced beyond the previous handoff. The current source confirms the edge-evidence producer is implemented and wired into Scanner qualification, and the Live watchlist card displays each edge's selected learning-window duration.
- Confirmed Scanner selects each instrument's window from prior-event learner observations and quality only. The prior snapshot is captured before the current event is applied; persisted decisions retain the exclusive event-time cutoff, exact event ID, evidence count/quality, configured bounds and selected duration. Backtest independently selects from only prior replay observations within each disjoint period.
- Confirmed autonomous Backtest partitions the requested historical range into three deterministic half-open periods, runs each instrument separately with a fresh learner, stores period-scoped instrument results, and retains failed symbols per period. Historical requests are rejected unless each period can contain the configured maximum warm-up plus a five-minute decision interval.
- Removed the remaining fixed 60-minute Backtest session default/minimum. Session checkpoint scheduling now derives its default and minimum from the configured maximum/minimum adaptive learning-window bounds; this schedule does not set a learner warm-up. The old regression assertion expecting a 60-minute learning window was replaced with per-decision checks that the recorded window is within configured bounds and that readiness follows that exact selected duration.
- The one-hour rolling session-momentum variable remains a feature-specific lookback, not a learner warm-up. The five-minute market decision window remains a separate explicit invariant.
- Added a regression test for adaptive session-schedule bounds. Tests were written but not run.

### Remaining caution

- Period recovery, provider boundary inclusivity, period-by-period failed-symbol retention, warm-up fill exclusion, and Scanner evidence maturation still need mocked integration verification.
- Do not treat source presence as runtime proof. No build, formatter, clippy, test command or runtime was run. All commits remain UNTESTED. No merge, deployment or real broker orders.

## Live dispatch freshness fence — continuation (UNTESTED)

- Branch head before this handoff update: `9661490cc9d350ae9a3375ce77f892b795159ed0`.
- Live BUY/SELL authorization now independently fetches the latest adaptive engine signal for the exact provider-scoped watchlist instrument and venue. It rejects the entry unless edge ID, generation, decision-eligible lifecycle, expiry/invalidation state and the 120-second signal freshness window still match the active slot.
- This closes the gap where a previously active slot could remain in MongoDB between Scanner reconciliation cycles after the underlying engine edge had already changed. CLOSE remains exempt from the watchlist gate so exits are not blocked.
- Existing unit coverage for latest edge identity/freshness is present; the new async database dispatch branch remains untested and requires a mocked MongoDB/Live integration test.
- No build, test command, formatter, clippy or runtime was run. No merge, deploy, Live arming or real orders. All commits remain UNTESTED.

## Watchlist transition audit fail-closed behavior — continuation (UNTESTED)

- Branch head before this handoff update: `51189f88fb09681ff360980fd51f44f228f21d45`.
- If a watchlist activation/addition cannot persist its transition audit and opportunity revocation, the affected entry is moved to `paused` with new entries disabled. It is not left Live-eligible because an audit write failed.
- Queue promotion now rolls an activated slot back to `queued` if its transition audit cannot be persisted. Removal/demotion states remain non-entry-eligible even if audit persistence fails.
- The next Scanner cycle may revalidate and retry after persistence recovers. This preserves the five-slot cap and fail-closed Live gate; the MongoDB failure interleavings remain untested.
- No build, test command, formatter, clippy or runtime was run. No merge, deploy, Live arming or real broker orders. All commits remain UNTESTED.

## Cost-producer self-validation — continuation (UNTESTED)

- Branch head before this handoff update: `e1e847801c71ada01806bf8db6fc919e37b8cd6f`.
- The persisted sample producer now re-runs the shared causal-cost validator itself, rather than relying only on its caller. It rejects missing account identity, missing spread/commission/slippage evidence, quote or commission timestamps beyond the decision synchronization allowance, and slippage evidence later than the decision.
- This keeps the producer fail-closed if another call site is added or a caller accidentally bypasses the earlier Scanner preflight. Existing unit assertions cover the causal timestamp boundaries and incomplete-source cases.
- No build, test command, formatter, clippy or runtime was run. No merge, deployment, Live arming or real broker orders. All commits remain UNTESTED.


## Per-provider edge evidence and five-slot queue hardening — continuation (UNTESTED)

- Branch head before this handoff update: `b10cd62129f925bc13a42fd5dc4e96296da69d04`.
- Audited the existing Scanner outcome producer end-to-end: it takes only the Scanner engine's fresh, directional edge candidates; reads the exact owner/provider/instrument/generation-bound persisted Scanner learning-window choice; records an immutable entry sample from the canonical source trade; and waits for the selected forward horizon before labeling against a later canonical trade.
- The forward label uses signed BUY/SELL return and subtracts verified spread, round-trip commission and broker-reconciled slippage. Missing, stale, future-dated or unverified cost provenance fails closed; costs are never silently treated as zero.
- Completed samples and validation are scoped by owner, provider, canonical instrument, edge ID, generation and chosen learning window. The validation gate remains unchanged: positive conservative after-cost expectancy, at least 30 simulated trades and at least 3 consecutive passing checks. Environment settings may make these thresholds stricter, never weaker.
- Fixed a multi-provider qualification flaw: Scanner previously used `find_one` across all selected providers and could attach one arbitrary provider's validation/window to an instrument. It now reads the persisted learning window and qualification separately for each selected provider, validates the full identity and thresholds again, and upserts only that provider's watchlist entry.
- Fixed the validation streak idempotency cursor: it now advances on growth in the count of completed, eligible outcome samples rather than relying solely on a timestamp/`_id` ordering that could miss a sample when multiple labels complete in the same millisecond. A refresh without new completed samples cannot increment the streak; a failed check resets it.
- The owner-scoped watchlist remains capped at five active slots. Qualified candidates beyond the cap are queued, ordered by after-cost expectancy and creation time. Queue promotion rechecks the current engine edge, unexpired validity and persisted qualification before atomically changing the queued row to active. Edge loss removes entry permission; the separate position manager continues managing already-open positions.
- Removed the active-watchlist reconciliation cursor's arbitrary 25-row limit so any pre-existing over-cap active rows are considered for demotion, not left behind beyond the first page.
- Added source tests for provider/instrument/edge/window qualification isolation, strict threshold enforcement, count-driven consecutive-check behavior and five-slot active-versus-queued decisions.
- All edits and tests are **UNTESTED**. No build, formatter, clippy, test command or runtime was run. No merge, deployment, Live arming or real broker orders.
- Next: continue with execution feedback and batch-20 confidence updates, then bounded CPU worker isolation and remaining Live/Backtest integration tests. Do not relax the qualification thresholds.


### Follow-up streak correctness — UNTESTED

- Code head before this note: `229d6f47c5001db821d19886bfb122c9812fe97b`.
- Consecutive qualification passes now reset immediately whenever the current aggregate fails either the configured minimum sample count or positive conservative after-cost expectancy, even if no new sample arrived in that refresh. This prevents a previously accumulated streak from surviving a stricter threshold change or a now-invalid aggregate.
- Added assertions for both failure-reset paths. The count-based completed-sample cursor prevents duplicate refreshes from incrementing a streak.
- Qualification floors remain **30 completed out-of-sample trades** and **3 consecutive passing checks**; configuration can only increase them.
- The 5-slot queue remains owner-scoped and provider-isolated. Active-edge reconciliation now scans all active rows rather than stopping after 25, ensuring pre-existing overflow rows are also demoted.
- No builds, formatters, clippy, tests or runtime were run. Changes and tests remain UNTESTED.


## Simulated Scanner slippage bootstrap — UNTESTED

- Added configurable conservative simulated-sample slippage: `QOIN_SCANNER_ESTIMATED_SLIPPAGE_BPS` (default 10 bps; accepted range 0.1–500 bps; invalid values fall back to default).
- When no authoritative fills exist, simulated outcome samples use that estimate and persist `slippage_source=estimated`, `slippage_label=estimated`, and `slippage_estimated=true`. Estimated costs are marked complete for simulated qualification but are not marked measured/verified.
- When authoritative fill evidence exists, subsequent samples use measured slippage and persist `slippage_source=measured`. Existing sample provenance is immutable and is not relabelled.
- Simulated outcome qualification retains the 30 completed out-of-sample trade and three consecutive passing-check minimums. Five-slot watchlist admission remains downstream of qualified status.
- Live expected-edge and order preflight continue to require measured historical fill slippage; the estimated value is only supplied to the simulated outcome sample path. No Live risk or order gate code was intentionally changed.
- Added a zero-fill-to-qualified-edge/watchlist mock unit test.
- **UNTESTED:** No build or test execution has been performed. No merge or deployment.


# Notes from work/fix-and-parity

# Qoin fix-and-parity handoff

Branch: `work/fix-and-parity`
Base: latest `master` at branch creation
Validation PR: #40 (draft, validation only; never merge to master)
Supervised-branch merge PR: #41 (draft, currently blocked by GitHub mergeability state `dirty`)
Trading mode for all checks: mock/paper only. No real orders, broker keys, merge to master, or deployment.

## Step status

| Step | Status | Evidence / blocker | Next exact action |
|---|---|---|---|
| 1. Web build and backtest UI test | PENDING CI | Removed the sole unused `isQoinBacktestSessionActive` import from `frontend/apps/web/src/App.tsx`. Added `pnpm --filter @qoin/react-web test:backtest-ui` to `.github/workflows/react-web.yml`. Latest validation commit: `708c4f8fb0c641e7e090bb672b427ec9151444a4`; later gateway commit: `b029c887b905207a58236536b4713df6b5285baf`. Previous run was cancelled by a newer push; latest PR checks were queued at last inspection. | Fetch the latest run/check output for the current branch HEAD; only mark DONE after both web build and backtest UI tests conclude success. |
| 2. Gateway/backend route parity | BLOCKED / PARTIAL | Added gateway `GET /api/v1/scanner/global` -> Axum `GET /internal/scanner/global`; Axum target already exists. Client calls `/api/v1/market-data/candles` and `/api/v1/backtest/walk-forward` (POST start and GET status) exist in `frontend/packages/core/src/qoinApi.ts`, but the provider-neutral Axum candles endpoint and simulated-only walk-forward start/status handlers are absent. Therefore adding gateway-only proxies would expose dead routes, not working provider data/jobs. | Implement and test provider-backed candles and durable simulated-only walk-forward start/status in Axum, then add matching Drogon forwards; enumerate all client API calls against both route tables. |
| 3. MongoDB-backed Rust tests | BLOCKED | No local repository checkout/runtime or MongoDB service is available in this execution environment. Container Git clone failed because it cannot resolve `github.com`; no MongoDB process can be started or test output honestly produced here. No tests were deleted or weakened. | Run a disposable MongoDB service in a repository-capable runner, set the test URI, execute `cargo test --workspace`, and fix every failure without weakening tests. |
| 4. Merge supervised Scanner/Backtest branch | BLOCKED | Created PR #41 from `work/supervised-live-backtest-scanner` into this work branch. GitHub compare reports the branches diverged (236 commits ahead, 20 behind); PR #41 reports `mergeable=false`, `mergeable_state=dirty`. No merge was forced. | Resolve the actual conflicting files against the 20 target-only commits, then merge PR #41 into this branch and run the full Step 4 checks. |
| 5. Trading hooks | PARTIAL / BLOCKED | The supervised branch contains estimated simulated slippage provenance and a zero-fill-to-watchlist mock test; its handoff explicitly lists batch-20 confidence learning and bounded CPU worker isolation as remaining. Step 4 is not yet merged, so these changes are not integrated into this branch. | After Step 4, integrate the simulated-only estimate path, implement deduplicated 20-outcome confidence batches with capped updates, move CPU-heavy vector/relationship work to bounded workers, and run the zero-fill mock lifecycle test. Preserve 30 trades, 3 passes, and the Live verified-fill gate. |
| 6. Mobile parity | BLOCKED / NOT VERIFIED | No Android emulator/ADB device is exposed to this environment, so the requested 320px emulator exercise cannot be run. Mobile typecheck/APK CI checks are available on PR #40 but were queued at last inspection. | Complete parity in the specified order (kill switches; close positions; cancel/modify orders; history; broker connect; backtest sessions; remaining features), then require mobile typecheck, APK build, and a 320px emulator run. |
| 7. Desktop and local-stack integration | PARTIAL / BLOCKED | Desktop CI builds were queued on PR #40; there is no local repo checkout, running MongoDB/API/gateway stack, or mock-broker process in this execution environment. | Verify desktop bundle build, then start the local stack with mock providers and exercise web, mobile, and desktop end-to-end without real broker credentials or order dispatch. |

## Live first-order gate

Do not change the Live gate. The existing expected-edge preflight requires five broker-reconciled verified fill/slippage observations. In the supervised branch handoff, the Live evidence floor is recorded at `backend/rust-axum/src/routes/mod.rs:1016` (`MINIMUM_ORDERS: usize = 5`), with verified realized-slippage provenance enforced immediately below. Estimated slippage is only for simulated Scanner samples.

## Safety and scope

- No real broker orders, no broker keys, no Live arming.
- No merge into `master`; PR #40 is validation-only and must remain unmerged.
- PR #41 targets only `work/fix-and-parity`; do not merge it until conflicts are resolved.
- No deployment.
- Mark a step DONE only after its requested check has passed. Source edits alone are not test evidence.


## User continuation — Steps 8–10 (2026-12-26)

Execution order is mandatory: **finish Step 4, then Step 9 immediately, then Step 8 and Step 10**. Do not start Step 5/new trading work before Step 9 has passed.

### Step 4 remains blocked
- PR #41 (work/supervised-live-backtest-scanner -> work/fix-and-parity) remains open and draft.
- GitHub reported mergeable=false, mergeable_state=dirty; branches were 236 commits ahead / 20 behind at last compare.
- Do not bypass conflicts or force-merge. Resolve conflicts on the work branch only, then run Step 4's Rust, web, and mobile checks.

### Step 9 preliminary safety audit — NOT IMPLEMENTED / NOT TESTED
Inspected the supervised branch:
- Scanner start handler in backend/rust-axum/src/handlers/mod.rs writes execution_enabled:false and execution_mode:scanner; the independent Live session start in backend/rust-axum/src/trading_sessions.rs is the path that writes execution_enabled:true and execution_mode:live. Preserve this separation and add a regression test proving Scanner start never arms Live.
- Web Live control in frontend/apps/web/src/App.tsx uses a 1.5-second pointer hold and checks explicitly selected, active, verified, healthy, trading-enabled Live accounts before calling startQoinTradingSession. Verify the actual hold behavior and add/retain tests for cancellation, pointer leave/cancel, and no-broker cases.
- Live worker in backend/rust-axum/src/live_execution_worker.rs stops the durable session when selected broker accounts become unhealthy/disconnected; verify it cannot auto-resume and requires a fresh explicit start.
- CRITICAL likely defect: backend/rust-axum/src/live_execution.rs calls live_dispatch_kill_switch_clear at the start of dispatch_state_paced_order before it branches on submission.order.reduce_only. This appears to block reduce-only exits when a kill switch is engaged, contrary to the requested block-new-entries / allow-exits behavior. The Scanner worker also checks scanner_kill_switch_is_clear before dispatch without an apparent reduce-only exemption. Rework both boundaries narrowly so kill switches reject new exposure but still allow validated reduce-only exits; retain account connectivity, ownership, idempotency, provider, and risk checks. Add mock tests proving entry blocked and exit allowed under both owner/global switches.
- Step 9 must have separate mock tests for: Scanner start never arms execution; Live cannot start without a healthy connected selected broker; long-press is required (ordinary click/short hold cannot arm); owner/global kill switch blocks new entries; reduce-only exits remain possible; disconnect stops Live and never auto-resumes without another explicit long-press start.
- No real orders or broker keys. Step 9 is not complete until targeted tests and required CI checks pass.

### Step 8 — queued after Step 9
- One shared vector/decision engine must serve Scanner, Live, and Backtest.
- Choose each instrument's learning window from historical data strictly earlier than the decision timestamp. Add no-lookahead tests and deterministic replay tests (same input/config/version -> identical decision).
- Audit every market-vector client call against gateway and Axum. Hook missing routes or remove genuinely unused client calls; do not leave dead requests.
- Preserve identical feature normalization, vector construction, model/version selection, and replay provenance across all three execution contexts.

### Step 10 — queued after Step 9
- Audit existing web funding and withdrawal journeys end-to-end: UI -> gateway -> Axum -> provider -> webhook/status reconciliation -> UI. Verify idempotency and provider-confirmed final states.
- Add corresponding mobile journeys using the broker/provider's official flow only.
- Never display funds as received/sent until authenticated provider confirmation/reconciliation establishes the final state. Repeated taps/retries must not create duplicate intents or transfers.
- Mocks only; no real money or credentials. Test pending, confirmed, rejected, timeout, duplicate, and late webhook cases.
