# Qoin supervised execution controls — handoff

## Branch and safety

- Branch: `work/supervised-live-backtest-scanner`
- Base: `master` at `cd517edf2468137d8e1785cb6261fd5a5bbe59b2`
- Work remains isolated on this branch.
- No merge or deployment was performed.
- No Live session was armed from this work and no real broker order was placed.

## Decisions implemented

- Scanner state remains in `scanner_controls`; Live state now has its own `live_controls` collection and owner/lease indexes.
- Scanner owns discovery, validation and quote coverage. Its order-dispatch call was removed.
- Only the separately supervised Live owner task calls the Live dispatcher. It requires a current `live_controls` lease with `desired_state=running`, `execution_enabled=true`, and `execution_mode=live`.
- Live start is an explicit authenticated action and validates selected, active, verified, healthy, trading-enabled broker accounts on the backend.
- Scanner and Live stop fail-closed when selected accounts become unhealthy. Live broker authorization/connection failures stop both Live and Scanner, set an error state, and require an explicit restart.
- Stopping Live disables new dispatch; it does not close existing positions.
- `TaskSupervisor` provides per-key duplicate prevention and cooperative cancellation. Scanner workers, Backtest session workers and Live owner workers use it.
- Backtest session cancellation now signals both its durable MongoDB cancellation flag and its local supervised task.
- Backtest start enforces a 60-minute first learning phase, five-minute windows, simulated-only results, and finite fee/slippage evidence. The existing state-paced replay retains causal event-time checks.

## Header count definitions

- **Live count:** number of connected, active, verified, healthy accounts selected for the `live_trading` purpose.
- **Backtest count:** number of queued/running/recovering Backtest sessions returned by the backend.
- **Scanner count:** backend `instruments_observed`.
- Labels are fixed: Live, Backtest, Scanner. State is conveyed by dot and text color.
- Live requires a 1.5-second hold to start; releasing early cancels. Tapping an active Live control stops it.
- Backtest and Scanner toggle on tap.

## Tests added or extended

- Tokio task supervisor: duplicate start rejected; cancellation delivered.
- Live: broker-account gate, explicit Live lease filters, and broker-disconnect classification.
- Scanner: scanner lease stays in scanner mode with execution disabled; scanner worker has no dispatch invocation.
- Backtest: five-minute window enforcement; rejects non-simulated execution, submitted orders, and missing fee/slippage metrics.
- Web: Live hold duration, early-release cancellation, completed-hold release, and tap-to-stop helper tests; added to the React-web CI test command.

## Unfinished — do not mark DONE

1. **Multi-symbol Backtest is not implemented yet.** The backend still validates a single `symbol` or `instrument`; the header starts a backtest for the selected instrument only. Next implement a bounded `symbols`/`instruments` array (same provider per session), serial symbol replay within each five-minute checkpoint, per-symbol learner continuity, and per-symbol insert-once phase snapshot IDs. Then have the header pass the same-provider instrument universe.
2. **CPU-heavy vector work has not been moved to `spawn_blocking` or a dedicated CPU worker pool.** Identify the actual synchronous vector hot path and move only pure CPU computation, not Mongo/provider I/O.
3. **Backtest/Live mutable-state isolation is not yet proven end to end.** The backtest response gate enforces `simulated_only` and `orders_submitted=false`, but add tests showing backtest replay cannot mutate Live session state or reach any broker adapter.
4. **The long-press tests exercise the extracted gesture rules, not a mounted header pointer interaction.** Add a component-level pointer/fake-timer test if the existing React test harness supports it.
5. **Broker disconnect integration tests with MongoDB/provider mocks are still required** for both Live and Scanner, including the no-auto-resume invariant.
6. **Build/test results are not yet verified for the latest head.** GitHub Actions were queued when this handoff was written. Do not claim build or test success until the latest branch head has completed all relevant jobs. A local clone/build was unavailable in this execution environment, so use the branch's CI jobs.

## Exact next step

1. Poll Actions for the latest branch head: Qoin Rust workspace, Qoin live workspace checks, Qoin React web, Qoin React Native, Desktop, Axum-Drogon MongoDB integration, container build and engine checks.
2. Fix any compile/type/test failures without deleting or weakening tests; commit each coherent fix on this branch.
3. Implement multi-symbol session orchestration and per-symbol snapshots as described above.
4. Move the synchronous vector hot path to a bounded CPU worker pool and add Backtest/Live isolation plus mocked disconnect/no-auto-resume tests.
5. Re-run the complete CI matrix. Only call the work DONE when all requested builds and tests pass.

Do not merge or deploy this branch. Keep all broker-order tests mocked or demo-only.
