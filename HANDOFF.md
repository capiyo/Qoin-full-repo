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

## Additional continuation changes after the multi-symbol discovery commits

All commits below are **UNTESTED**. No build or test command was run.

- `882e7940` — Backtest long-press gesture rules and unit tests.
- `b0eef9e6` — running Backtest long-press opens a read-only details modal; normal tap still cancels.
- `0825f879` — repair multi-symbol learner snapshot persistence control flow.
- `645c2dbc` — keep per-symbol learner comparisons separate and recursively compact results.
- `8e4fa938` — require a connected, verified broker and source the selected universe from its owner-scoped instrument catalogue.
- `05ddc25a` — render Backtest progress, per-instrument cards, failed reasons and retained simulated fills.
- `120fc03f` — correct modal conditional JSX closure found during source review.
- `2d07a066` — persist current instrument and per-instrument progress under the active worker lease.
- `395d40b8` — record failed instruments individually and continue evaluating later symbols.
- `50465e7a` — retain bounded per-instrument decisions and simulated fills in the result archive.
- `1033367e` — bind legacy single-symbol learner snapshots to their requested instrument.
- `7be39cbb` — add regression coverage for retained per-instrument trade history.

### Additional implemented behavior

- Header Backtest requires a healthy connected account for the selected provider; account-backed historical providers additionally require the explicit `backtest_data` account-purpose selection.
- Backtest catalogue discovery uses the connected account's native instrument endpoint; the selected symbol is first and the universe is bounded to 50.
- A running Backtest supports a 1.5-second hold to open details without cancellation; a short tap retains the stop action.
- The modal reports session status, current instrument, checkpoint progress, elapsed time, tested/passed/failed counts and per-symbol simulated results/trade fills when returned by the backend.
- Per-instrument replay failures are retained with reasons and do not prevent later symbols from being attempted.
- Current instrument progress writes are fenced by session owner, worker lease token, active status and cancellation flag.
- Multi-symbol archive results retain a bounded tail of decisions and up to 500 simulated fills per instrument.

### Tests added in this continuation (not run)

- Backtest hold threshold and long-press-open versus tap-stop behavior.
- Long-press synthetic click suppression and keyboard activation behavior.
- Per-symbol learner comparison isolation.
- Bounded per-instrument trade-list retention.


### Latest follow-up commits (all UNTESTED)

- `7cf959a5` — persist per-symbol checkpoint results/failures and a lease-fenced symbol cursor; recovery skips durable completed symbols.
- `69dcf92d` — require positive after-costs out-of-sample edge qualification, minimum simulated trades and consecutive passing checks before Scanner promotion.
- `aec3675e` — retry transient historical-provider rate limits, timeouts and server failures through the existing exponential-backoff loop; do not permanently mark these as failed instruments.
- `9b4c1912` — add the HTTP status type import for the retry-policy test.

The modal now receives per-symbol result status and retained fills; the worker records the current symbol under its lease. The historical test periods remain one continuous range and are not yet split into multiple independent evaluation periods.

## Still unfinished

1. **Audit per-symbol checkpoint recovery:** `backtest_symbol_checkpoints` now stores insert-once per-symbol result/failure records, and `symbol_cursor` advances under the active worker lease after persistence. Review every crash boundary and stale-worker race, verify identity fields on stored failure records, and add recovery tests for interruption after symbol N, duplicate retries, and stale lease fencing. This is code-only and remains UNTESTED.
2. **Catalogue provider matching:** confirm each provider's canonical `venue_id` convention and add fixtures for all supported historical providers; discovery currently accepts exact provider ID or `provider:` prefix.
3. **CPU work isolation:** move actual pure CPU-heavy vector/relationship calculations to bounded `spawn_blocking`/worker pool; keep DB/provider I/O async.
4. **Structural Backtest/Live isolation tests:** prove Backtest cannot mutate `live_controls`, invoke broker adapters, or reach Live dispatch.
5. **Mounted header gesture test:** add mounted React pointer/fake-timer test if supported by the current test harness.
6. **Broker disconnect integration tests:** prove Scanner and Live stop on disconnect, existing positions remain open, no auto-resume occurs, and startup/disconnect races cannot duplicate tasks.
7. **Full verification:** builds and tests remain unverified by explicit user instruction. Do not claim success. A separately authorized verification pass is required.
8. **Separate historical evaluation periods:** current replay evaluates the selected historical range as a full-prefix replay. It does not yet partition each instrument into several disjoint periods, enforce a fresh 60-minute learning segment per period, and report period-level results. Add deterministic period generation that is independent of observed performance, then replay every symbol across every period without selecting only favorable ranges. Persist period identity in each per-symbol checkpoint key and expose period-level results in the modal.
9. **Failed-instrument result coverage:** failure records are returned and retained for the latest checkpoint, but verify they remain visible across restart and all completed periods once per-symbol durable checkpoint storage is implemented.

## Exact next implementation step

Implement deterministic multi-period evaluation for every selected instrument. Split the historical range into several disjoint periods without inspecting performance, replay every symbol in every period using the same state-paced engine, enforce a fresh 60-minute learning warm-up before that period's scored windows, and persist each (owner, session, symbol, period, checkpoint) result under the worker lease. Recovery must skip only fully persisted period-symbol records and preserve the original selected-symbol/period order. Expose period-level metrics and failures in the modal. Add tests for period boundaries, warm-up exclusion, no-lookahead across period boundaries, all-period coverage (including losing periods), restart recovery, and fixed sample output.

Then finish the remaining code-only gaps: audit stale-worker checkpoint races; add mounted Backtest pointer/fake-timer tests, structural Backtest/Live isolation tests, and mocked broker-disconnect/no-auto-resume integration tests; identify and move only the pure CPU-heavy vector path into a bounded blocking pool while keeping provider/Mongo I/O async. Keep every commit marked `UNTESTED`; do not build or run tests under the current instruction.

No merge, deployment or real broker orders.
