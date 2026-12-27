# Qoin Adaptive Instrument Timing — Specification

Repository: `capiyo/Qoin-full-repo`  
Task branch: `work/adaptive-timing`  
Execution mode: research/paper/mock only. No real broker orders or deployment. Work on `work/adaptive-timing` until all verification gates pass; then merge to `master` without force-pushing and rerun the full tests on the exact master merge commit.

This file records the DESIGN and WORK requirements supplied for the adaptive-timing task. It is the working specification for this branch.

## DESIGN

### Instrument ownership and isolation
- Each instrument worker is scoped by the complete identity tuple: owner, broker, account, and canonical instrument.
- Every tuple owns independent scanner state, engine/Mechanics state, learned evidence, adaptive timing state, thresholds, open-trade timing state, heartbeat, revision, and durable checkpoint.
- Workers reuse the existing engine, Mechanics learner, scanner and Live infrastructure. Do not build a second directional engine or duplicate learning weights.
- All users/instruments share one Live position manager and one ordered execution queue; learner state is never shared across worker identities.

### Activity-based time
- Replace fixed clock-minute timing assumptions with completed activity bars.
- Forex bars are based on provider-observed tick counts; non-Forex bars are based on provider-observed traded volume.
- Bars must be formed from real provider events using the existing ingestion/aggregation path. No synthetic events, wall-clock minute bars, or retained raw-tick history.
- Each bar has a monotonic sequence/watermark and validated unit. Incomplete bars cannot drive predictions or execution decisions.

### Causal adaptive learning
- Use the existing Mechanics prediction and delayed-outcome learner.
- Record each prediction before its outcome, including exact model version, pattern identity, validation pass, independence key, decision-bar watermark, direction, calibrated expected move and evidenced transaction costs.
- Score only after a strictly later completed activity bar has been observed. Reject lookahead, duplicate outcomes, stale or mismatched worker scope, and invalid economics.
- Keep 50-, 200-, and 800-activity-bar memory candidates; select using recent out-of-sample prediction error.
- Use CUSUM/change detection to fade deteriorating edges. Retain compact predictions/outcomes and expire raw tick data.
- Lifecycle states: Learning, Candidate, Validated, Faded. Validation requires at least 30 independent (overlap-deduplicated) samples, evidence across all three validation passes, positive expectancy net of verified costs, and performance better than the momentum baseline. Rolling-window eviction must not inflate independent sample counts.
- Timing is learned from edge quality and subsequent outcomes, not a fixed one-hour or other elapsed-time assumption.

### Entry, hold, exit and protection
- Entry requires a validated pattern, sufficient score and consecutive-bar persistence, fresh evidence, calibrated expected move greater than fully evidenced transaction costs, and confirmed broker-side protective price stop.
- Unknown expected move, spread, fees, slippage or other required costs fail closed; normalized Mechanics scores are not price forecasts.
- The engine owns hold/exit timing. Route decisions through the existing Engine → Scanner → single Live position manager path.
- No fixed-duration exit. An open trade retains its opening model identity/version.
- Protective stops may only tighten, never widen. Broker-side stop confirmation is required.
- Per-open-trade heartbeat loss blocks new entries and raises an alert, but must never block reduce-only/risk-reducing exits.

### Durability, recovery and shared Live
- Persist one worker checkpoint per exact owner/broker/account/instrument key in MongoDB, with schema/version and fencing generation.
- Restore only the exact matching checkpoint after restart, then reconcile broker-authoritative open positions and protective orders before allowing new entries.
- Use one durable, idempotent Live queue for all workers, with exits prioritized ahead of entries.
- Enforce shared exposure and daily-loss limits, duplicate-order protection, ownership/authentication, kill switches, provider capability/funding checks, risk checks, reconciliation and all existing Live gates.
- On worker, scanner, provider or heartbeat failure, fail closed for new exposure while keeping exits available.
- Tests and CI must use mocks/demo contracts only; never dispatch real orders.

## WORK

Complete the following in order, without pausing between steps. While CI is running, continue implementation work that does not depend on its result.

1. **Baseline verification and repair**
   - Inspect the designated Rust workspace CI run and exact job logs.
   - Attempt local `cargo check --workspace` and `cargo test --workspace` where a usable Rust toolchain and checkout exist.
   - Fix all compile, formatting, Clippy and test failures, prioritizing safety-related failures.
   - Do not delete, skip, ignore or weaken tests or Live safety gates. Commit and push each coherent fix to this branch, then rerun verification.

2. **Provider-derived activity bars**
   - Connect real provider event aggregation to completed typed activity bars (Forex tick-count, other markets volume).
   - Preserve event ordering, deduplication, unit correctness, freshness and instrument scope.
   - Add tests for aggregation boundaries, duplicates, out-of-order events, incomplete bars and provider/unit mismatches.

3. **Worker-owned adaptive timing**
   - Embed typed `AdaptiveTimingState` in `InstrumentWorkerState`.
   - Initialize its activity unit from canonical instrument/provider metadata.
   - Feed completed bars to the exact owner/broker/account/instrument worker.
   - Integrate with existing Mechanics; do not duplicate the engine.

4. **Causal prediction lifecycle**
   - Evaluate Mechanics on a completed bar, record prediction plus exact model version and bar watermark, and score only after a later observed bar.
   - Preserve causal behavior in live execution, replay and restart.
   - Test lookahead rejection, duplicate/stale outcomes and deterministic replay.

5. **Adaptive memory and change detection**
   - Implement/verify 50/200/800-bar candidate memory selected by out-of-sample error.
   - Apply CUSUM fade behavior without blocking exits.
   - Retain bounded compact prediction/outcome evidence; do not retain raw ticks.

6. **Learning lifecycle validation**
   - Enforce Learning → Candidate → Validated → Faded transitions.
   - Require 30 independent samples, overlap deduplication, three passes, positive net expectancy after verified costs, and superiority to momentum baseline.
   - Ensure rolling retention and restart do not inflate counts or corrupt sums.

7. **MongoDB persistence and recovery**
   - Persist each worker checkpoint separately under the full identity tuple, including schema and fencing generation.
   - Restore only exact-key snapshots; reject stale generations and cross-account/instrument restores.
   - Reconcile provider-authoritative open positions and protective orders before re-enabling entry signals.
   - Add restart, fencing, isolation and idempotency tests.

8. **Entry integration**
   - Require validated edge, score threshold, consecutive-bar persistence, fresh signal, calibrated expected move greater than evidenced costs, and confirmed broker-side price stop.
   - Missing or stale economic/provider evidence must fail closed.
   - Preserve authorization, account ownership, capability, funding, risk and idempotency gates.

9. **Position lifecycle and heartbeat**
   - Remove fixed-duration exits from the adaptive path.
   - Route Engine hold/exit decisions through Scanner to Live.
   - Retain opening model version; allow stop tightening only; require broker-side confirmation.
   - Heartbeat loss blocks entries and alerts, never blocks exits.

10. **Single Live queue and recovery**
    - Route all worker instructions into one shared durable Live queue.
    - Process exits before entries; enforce shared exposure/daily loss and per-account risk.
    - Preserve durable idempotency and reconcile broker-authoritative positions after restart.
    - Keep provider mutations mocked/demo-only.

11. **Regression and end-to-end verification**
    - Add/retain tests for no lookahead, deterministic replay, full-key isolation, heartbeat loss, restart, exits never blocked, stop non-widening, duplicate instructions and one mock provider event → activity bar → Mechanics prediction → delayed outcome → scanner instruction → Live exit.
    - Do not remove or weaken existing tests.

12. **Held-out comparison**
    - Compare activity-bar adaptive timing against a fixed 60-minute baseline on a clearly identified unseen/held-out dataset.
    - Document dataset identity, split boundaries, methodology, costs, metrics, sample counts and reproducibility.
    - Report results honestly even if adaptive timing is worse; do not claim superiority without evidence.

## Completion criteria

The task is DONE only when all twelve work items are connected end-to-end, exact-head Rust build/format/Clippy/tests and required integration tests pass, the held-out comparison is documented, and all finished work is merged and pushed to `master` without force-pushing; the full test suite must then pass again on the exact master merge commit.

Any code not executed against the relevant verification is UNTESTED. A queued/running workflow is not a pass and is not, by itself, a reason to stop. If genuinely blocked, record the exact unavailable capability, affected checklist items, evidence gathered, and the next actionable step in `HANDOFF.md`.

## Non-negotiable constraints
- Work on `work/adaptive-timing` during implementation and verification. Only after all checks pass, merge into `master` and push without force-pushing.
- No deployment.
- No real broker orders, payments, or other live money movement.
- Do not invent provider data, costs, PnL, test results, dataset results or verification.
- Preserve existing architecture and modules; no SQLite, no Next.js, and no MT5.
