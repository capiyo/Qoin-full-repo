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
- For each instrument, Scanner chooses a learning window from that instrument's own observed data/evidence. Do not impose a universal 60-minute warm-up.
- Persist the decision by owner, provider, instrument ID/native symbol and scanner generation, together with the evidence and timestamp used to choose it.
- Re-evaluate the choice when fresh evidence changes; stale or missing decisions must fail closed rather than silently use a fixed duration.
- Scanner remains execution-disabled.

## Step 3 — Live qualification and execution boundary

- Scanner signals must have independently persisted, out-of-sample, after-cost qualification evidence.
- Live consumes only fresh, eligible Scanner signals and revalidates account, risk, price, expiry and provider capability before dispatch.
- Backtest code and types must have no path to the Live dispatcher.

## Step 4 — Automatic autonomous Backtest universe

- Starting a Backtest automatically discovers the provider's eligible historical instruments from its canonical broker catalogue.
- If the user started from a selected instrument, retain it first, then append other discovered instruments deterministically; de-duplicate and enforce the 50-instrument cap.
- Persist the exact universe at session creation. Recovery must reject a changed, invalid or cross-provider universe.
- Preserve compatibility for existing single-symbol requests while expanding them to the discovered catalogue.

## Step 5 — Per-instrument learning and replay

- Resolve the Scanner-selected learning window separately for every discovered instrument.
- Pass the exact instrument-specific window into that instrument's historical replay; never substitute a global 60-minute default.
- Keep five-minute decision windows, causal event-time ordering, no lookahead, and fees/spread/slippage in simulated execution.
- Each instrument has an independent learner state and snapshot identity.

## Step 6 — Durable per-symbol results and recovery

- Persist each symbol's compact result, provider run identity, learner snapshot, status and schema/version identity under a unique owner/session/checkpoint/symbol key.
- Verify the durable write before advancing the lease-guarded symbol cursor.
- On recovery, validate each completed record and skip only fully persisted symbols. Resume at the first unfinished symbol.
- Retry transient provider/transport failures without recording a terminal symbol failure. Persist non-retryable symbol failures so they do not block later instruments.
- Aggregate results in the original selected-symbol order only after every symbol is terminal; advance the enclosing checkpoint atomically.

## Step 7 — Progress and results

- Expose current symbol, symbol index/count, checkpoint, and per-symbol status/result.
- Keep result retention bounded while preserving enough trade/fill and learner evidence for review.
- Keep aggregate metrics distinct from per-symbol metrics.

## Step 8 — Regression coverage

- Cover automatic catalogue discovery, provider scoping, selected-symbol-first ordering, deduplication and universe bounds.
- Cover different Scanner learning windows for different symbols and missing/stale-window fail-closed behavior.
- Cover interruption after symbol N, durable-write-before-cursor ordering, duplicate retries, stale-lease fencing, changed schema fingerprints and deterministic aggregation.
- Prove Backtest cannot mutate Live controls or reach a broker order adapter.
- Keep all order-related tests mocked; no real orders.

## Step 9 — Verification and release controls

- Add tests even when builds/tests are intentionally skipped.
- When verification is prohibited, mark every affected commit **UNTESTED** and state that no build/test was run.
- No merge, deployment, or real broker orders without separate explicit authorization.
