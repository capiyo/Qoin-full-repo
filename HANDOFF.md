# Qoin supervised execution — UNTESTED handoff

## Branch and safety

- Repository: `capiyo/Qoin-full-repo`
- Branch: `work/supervised-live-backtest-scanner`
- Starting point supplied by user: `bd061359a2906689c729fb19a38b80813d32b3ae`
- Branch head before this continuation: `50b6e51c8a055099e84ad56487c1c0b700d6844c` (three commits ahead of bd061359).
- This continuation commits on the existing work branch only.
- No builds, test commands, local execution, merge, or deployment were performed.
- No real broker orders were placed and no Live session was armed.

## Commits in this continuation

- `5dba4784399beb007c21fa466545e82a954483ec` — **UNTESTED**: reject backtest result evidence that reports live-session mutation, real-account mutation, broker dispatch attempts, or submitted orders.
- Added regression test `backtest_rejects_any_live_or_real_account_side_effect_evidence` for root-level and execution-level side-effect flags.
- The test is written but was not run, as explicitly instructed.

## Existing implementation carried forward

- Scanner, Live and Backtest have supervised task lifecycle and cooperative cancellation.
- Scanner has no broker-order dispatch call; Live worker is the only authorized broker dispatch owner.
- Live start validates selected, active, verified, healthy, trading-enabled accounts.
- Live/Scanner stop on unhealthy/disconnected broker state and do not auto-resume.
- Backtest response validation requires simulated-only execution, `orders_submitted=false`, finite fee/slippage metrics and a valid adaptive-learning snapshot.
- Autonomous session enforces a 60-minute first learning phase and exactly five-minute decision windows.
- Header has fixed Live / Backtest / Scanner labels, status colors/dots, backend counts, and 1.5-second Live hold gesture.

## Remaining work — not complete

1. **Multi-symbol autonomous Backtest:** current API still accepts exactly one `symbol` or `instrument`. Implement a bounded same-provider symbol universe, sequential symbol replay within each checkpoint, per-symbol learner continuity, and unique per-symbol phase snapshot IDs. Update recovery to restore the symbol cursor and per-symbol snapshots. Update the header/modal to submit the selected provider's eligible instrument universe.
2. **CPU work isolation:** move the actual pure CPU-heavy vector/relationship calculation path to `spawn_blocking` or a bounded worker pool. Keep MongoDB and provider I/O async and outside blocking closures. Preserve cancellation and bounded concurrency.
3. **Backtest/Live isolation:** the new response validator rejects reported side effects, but add stronger structural isolation tests proving Backtest cannot mutate `live_controls`, invoke any broker adapter, or reach the Live dispatcher. Keep the simulated executor a separate type/path with no broker adapter dependency.
4. **Mounted header gesture test:** current gesture tests cover extracted hold/release rules; add a mounted component test with pointer events and fake timers if supported by the existing React test setup.
5. **Disconnect integration tests:** add Mongo/provider-mocked tests proving a broker disconnect stops both Scanner and Live, disables new Live dispatch, preserves existing positions, and requires explicit Live restart. Cover disconnect racing with task startup and ensure no duplicate task.
6. **Full step 1–9 reconciliation:** inspect the user's original nine-step specification before claiming all nine are implemented. The branch handoff and seven-step order do not contain a complete numbered nine-step checklist.
7. **No verification:** do not run builds or tests in this task. All new commits must contain `UNTESTED` in the commit message. Never claim test/build success. A later explicitly authorized verification pass is required.

## Exact next implementation step

Start with item 1: add a validated bounded `symbols` request field while retaining backward compatibility for a single `symbol`/`instrument`; persist normalized symbols and a per-symbol cursor; implement sequential, cancellation-aware per-symbol replay at each five-minute checkpoint; persist each symbol's learner snapshot under a unique (session, checkpoint, symbol, run) key; update recovery to resume without replaying or skipping a symbol. Add unit tests for bounds, duplicate symbols, provider consistency, sequential cursor progression, cancellation between symbols, and idempotent snapshot persistence. Commit that coherent step with `UNTESTED` in the message, then continue with item 2.

Do not merge or deploy. Keep all broker execution mocked; never submit real orders.
