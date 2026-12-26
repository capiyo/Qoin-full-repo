# Qoin supervised execution — UNTESTED handoff

## Branch and safety

- Repository: `capiyo/Qoin-full-repo`
- Branch: `work/supervised-live-backtest-scanner`
- User-supplied base: `bd061359`
- All changes remain on the work branch. No merge or deployment.
- This task explicitly prohibited builds and test execution; none were run.
- No real broker orders were placed and no Live session was armed.
- Every commit made in this continuation is marked `UNTESTED`.

## Steps 1–9 status at this handoff

The original nine-step numbered source specification was not present in this branch handoff. The status below maps the nine implementation areas evidenced in the repository; it does not assert that these are verbatim copies of the original numbered list.

| Step | Status | Evidence |
|---|---|---|
| 1. Backend/frontend build and fixes | MISSING (not verified) | `backend/rust-axum/`, `frontend/apps/web/`; builds intentionally not run |
| 2. Independent supervised tasks and cancellation | PARTIAL | `backend/rust-axum/src/supervised_tasks.rs`, `backtest_sessions.rs`, `live_execution_worker.rs` |
| 3. Backend broker gating and disconnect shutdown | PARTIAL | `backend/rust-axum/src/live_execution.rs`, `scanner_worker.rs`, `handlers/mod.rs` |
| 4. Scanner cannot order; Live-only dispatch | PARTIAL | `backend/rust-axum/src/scanner_worker.rs`, `live_execution_worker.rs` |
| 5. Autonomous Backtest and simulated-only execution | PARTIAL | `backend/rust-axum/src/backtest_sessions.rs`, `state_paced_backtest.rs` |
| 6. Live/Backtest/Scanner header controls | PARTIAL | `frontend/apps/web/src/App.tsx`, `frontend/apps/web/src/liveControlGesture.ts` |
| 7. Broker-gating and disconnect tests | MISSING | No complete integration-test evidence identified |
| 8. Long-press, duplicate-start and cancellation tests | PARTIAL | `frontend/apps/web/src/liveControlGesture.test.ts`, `backend/rust-axum/src/supervised_tasks.rs` |
| 9. Backtest isolation and multi-symbol recovery | PARTIAL | `backend/rust-axum/src/backtest_sessions.rs`; simulated-only result validation and multi-symbol replay exist, but per-symbol mid-checkpoint recovery remains incomplete |

## Multi-symbol autonomous Backtest changes in this continuation

Commits (all UNTESTED):

- `cf86e79d205ea78c0f3589e65cecccf17e4c70e6` — provider-scoped catalogue discovery, explicit discovery opt-in, persisted selected universe and per-symbol checkpoint metadata.
- `a79bd8067eee4062cf68370e385db88e6c5237f5` — validate persisted symbol universe on recovery and reject corrupt/mismatched session requests.
- `373beff47488a4ed30664bcc70ec3d6a4accc7c7` — provider venue namespace matching and unique per-symbol/phase/run snapshot identities.

File changed:
- `backend/rust-axum/src/backtest_sessions.rs`

### Implemented in code

- A request can explicitly set `discover_symbols: true`. Discovery is not implicit and cannot be combined with explicit `symbol`, `instrument`, `symbols` or `instruments`.
- Discovery queries canonical `market_instrument_definitions` by provider venue namespace, validates each stored `InstrumentDefinition`, sorts/deduplicates native symbols and rejects universes larger than 50.
- Existing explicit single-symbol requests remain backward compatible; explicit lists remain bounded and reject duplicate/invalid symbols.
- Provider replay remains sequential, one symbol at a time, with a separate provider request and independent adaptive learner snapshot for each symbol.
- Per-symbol phase learner snapshots use an idempotency identity containing owner, session, phase/checkpoint, symbol and provider run ID. Repeated writes for the same identity are verified; distinct run IDs no longer collide.
- Recovery validates the stored request's normalized symbol universe against the persisted `selected_instruments` list before claiming/restarting the session.
- Checkpoint persistence remains atomic after the entire selected universe finishes. Recovery replays an interrupted checkpoint from its historical prefix, avoiding a skipped symbol; it may repeat provider computation for symbols in an interrupted checkpoint.

### Tests written, not run

- Discovery provider namespace matching.
- Bounded multi-symbol normalization and duplicate rejection.
- Explicit discovery cannot be combined with user-supplied symbols.
- Unique snapshot identity across symbol, phase and run ID.
- Legacy single-symbol request compatibility.
- Existing multi-symbol compact-result and learner-comparison tests remain in place.

## Still unfinished

1. **True per-symbol checkpoint cursor/recovery:** the current checkpoint is committed atomically after all symbols complete. It does not yet durably store each symbol's full result and learner snapshot before advancing a per-symbol cursor. Recovery therefore safely replays the entire interrupted checkpoint rather than resuming at the next unfinished symbol. Implement a durable per-symbol checkpoint subdocument/collection with lease-guarded insert-once results, then advance the cursor only after that symbol's result and learner snapshot are durable.
2. **Catalogue provider matching:** confirm each provider's canonical `venue_id` convention and add fixtures for all supported historical providers; discovery currently accepts exact provider ID or `provider:` prefix.
3. **CPU work isolation:** move actual pure CPU-heavy vector/relationship calculations to bounded `spawn_blocking`/worker pool; keep DB/provider I/O async.
4. **Structural Backtest/Live isolation tests:** prove Backtest cannot mutate `live_controls`, invoke broker adapters, or reach Live dispatch.
5. **Mounted header gesture test:** add mounted React pointer/fake-timer test if supported by the current test harness.
6. **Broker disconnect integration tests:** prove Scanner and Live stop on disconnect, existing positions remain open, no auto-resume occurs, and startup/disconnect races cannot duplicate tasks.
7. **Full verification:** builds and tests remain unverified by explicit user instruction. Do not claim success. A separately authorized verification pass is required.

## Exact next implementation step

Implement durable per-symbol checkpoint storage for the current checkpoint. Use a unique key over (owner, session, checkpoint, symbol); store provider run ID, compact result, learner snapshot, and completion state with lease ownership. After each symbol, persist and verify the record before advancing a lease-guarded `symbol_cursor`. On recovery, load and validate completed symbol records, skip only fully persisted symbols, and replay the first missing symbol. At checkpoint completion, aggregate the persisted per-symbol records in the original selected-symbol order and atomically advance `checkpoint_index`. Add tests for interruption after symbol N, duplicate retries, stale lease fencing, changed schema fingerprints, and ordered aggregation. Commit the code and handoff with `UNTESTED` in each commit message.

No merge, deployment or real broker orders.
