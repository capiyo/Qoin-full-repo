# Qoin supervised Scanner, Live and autonomous Backtest specification

**Status:** implementation target; source changes are UNTESTED until an authorized verification pass.

## Safety and architecture

- Keep Scanner, Live and Backtest as independently supervised, cancellable tasks with owner-scoped leases and duplicate-start protection.
- Scanner is read-only: it discovers broker catalogue instruments, refreshes quotes, validates edges and chooses a learning window per instrument. Scanner never submits or authorizes orders.
- Live is the only task allowed to dispatch broker orders. Live requires an explicitly selected, active, verified and healthy account and instrument scope.
- Backtest is historical and simulated-only. It must not mutate Live controls, invoke a live broker dispatcher, submit real orders, or arm Live.
- Broker/provider identity is explicit and neutral. Never silently route through a default broker.
- MongoDB is authoritative for session state, checkpoints, per-symbol results and learner snapshots.

## Step 1 — Independent task supervision

- Supervise Scanner, Live and Backtest separately.
- Persist desired state, generation, owner, lease token and expiry.
- Fence stale workers; renew leases; recover expired workers without duplicate execution.
- Make cancellation cooperative and idempotent.

## Step 2 — Scanner catalogue discovery and learning-window selection

- Discover instruments from each selected broker's canonical catalogue, scoped to the provider/venue and selected account permissions.
- Keep instrument IDs and native broker symbols distinct; reject invalid or cross-provider definitions.
- Scanner may display its own per-instrument learning-window estimate, but Backtest must not require a running Scanner or consume Scanner state.
- Backtest independently selects each instrument's learning window from completed historical observations strictly earlier than the decision/test window.
- Use the shared selector thresholds: 15 minutes at >=120 prior observations and >=0.95 data quality; 30 minutes at >=60 and >=0.90; otherwise 60 minutes.
- Persist the selected duration and prior-evidence count/quality in replay decision output. Do not use the current decision window or future events to select its own warm-up.

## Step 3 — Live qualification and execution boundary

- Scanner signals must have independently persisted, out-of-sample, after-cost qualification evidence.
- Live consumes only fresh, eligible Scanner signals and revalidates account, risk, price, expiry and provider capability before dispatch.
- Backtest code and types must have no path to the Live dispatcher.

### Scanner edge outcome qualification contract

- Persist immutable samples under owner, provider, canonical instrument, edge ID, generation, learning-window duration and decision-event identity.
- Sample only an actual canonical entry trade contemporaneous with the causal decision; reject missing identity, invalid prices, stale evidence, and incomplete verified cost inputs.
- Do not label before the selected forward learning horizon. The exit label must come from a later canonical trade at/after the due boundary and within the bounded forward gap.
- Compute directional gross return using entry notional as the denominator for both long and short outcomes, then deduct verified spread, round-trip commission and authoritative fill-slippage costs.
- Persist completed labels idempotently. Calculate net expectancy with a conservative lower confidence bound over a bounded completed sample set.
- Qualification requires at least 30 completed out-of-sample simulated trades and at least three consecutive passing checks with positive after-cost lower-bound expectancy. Configuration may raise, never lower, these floors. A new failed check resets the streak; reprocessing the same latest sample does not advance it.
- Qualification state is owner/provider/instrument/edge/generation/window scoped and is the only evidence allowed to promote an adaptive edge into the Scanner watchlist.
- The Scanner watchlist has at most five active instruments. Overflow candidates remain queued and are revalidated against current edge identity, lifecycle, freshness, expiry and current qualification before promotion. Edge loss removes new-entry eligibility while leaving existing-position management to Live.

## Step 4 — Automatic autonomous Backtest universe

- Starting a Backtest automatically discovers the provider's eligible historical instruments from its canonical broker catalogue.
- If the user started from a selected instrument, retain it first, then append other discovered instruments deterministically; de-duplicate and enforce the 50-instrument cap.
- Persist the exact universe at session creation. Recovery must reject a changed, invalid or cross-provider universe.
- Preserve compatibility for existing single-symbol requests while expanding them to the discovered catalogue.

## Step 5 — Per-instrument learning and replay

- Resolve the learning window separately inside each instrument's historical replay from prior completed windows; no Scanner DB lookup or active Scanner dependency.
- Apply the selected duration to the actual replay warm-up gate. Until both the selected duration and adaptive evidence-readiness gate pass, decisions remain neutral and execution-ineligible.
- Keep five-minute decision windows, causal event-time ordering, no lookahead, and fees/spread/slippage in simulated execution.
- Each instrument has an independent learner state and snapshot identity.

## Step 6 — Durable per-symbol results and recovery

- Persist each symbol's compact result, provider run identity, learner snapshot, status and schema/version identity under a unique owner/session/checkpoint/symbol key.
- Verify the durable write, then atomically advance the lease-guarded symbol cursor and append a session-side commit marker containing the checkpoint identity and result's writer lease token. A result is reusable on recovery only when that exact marker exists. If a result exists without its marker, treat it as an interrupted/uncommitted write, remove it by its stored lease token and replay the symbol; never trust the record alone.
- On recovery, validate each completed record and skip only fully persisted symbols. Resume at the first unfinished symbol.
- A reusable symbol record must match owner, session, period/checkpoint, provider, symbol and a non-empty worker fencing token. Evaluated records must pass the full simulated-only result validator and match the persisted provider run ID. Failed records must carry a non-empty terminal reason. Unknown/pending statuses are corruption and must fail closed, never be silently treated as terminal failures.
- Retry transient provider/transport failures without recording a terminal symbol failure. Persist non-retryable symbol failures so they do not block later instruments.
- Aggregate results in the original selected-symbol order only after every symbol is terminal; advance the enclosing checkpoint atomically.

## Step 7 — Progress and results

- Expose current symbol, symbol index/count, checkpoint, and per-symbol status/result.
- Keep result retention bounded while preserving enough trade/fill and learner evidence for review.
- Keep aggregate metrics distinct from per-symbol metrics.

## Step 8 — Regression coverage

- Cover automatic catalogue discovery, provider scoping, selected-symbol-first ordering, deduplication and universe bounds.
- Cover per-instrument Backtest selection thresholds, prior-only evidence, selected-duration warm-up gating and no Scanner dependency.
- Cover interruption after symbol N, durable-write-before-cursor ordering, duplicate retries, stale-lease fencing, changed schema fingerprints and deterministic aggregation.
- Prove Backtest cannot mutate Live controls or reach a broker order adapter.
- Keep all order-related tests mocked; no real orders.

## Step 9 — Verification and release controls

- Add tests even when builds/tests are intentionally skipped.
- When verification is prohibited, mark every affected commit **UNTESTED** and state that no build/test was run.
- No merge, deployment, or real broker orders without separate explicit authorization.
