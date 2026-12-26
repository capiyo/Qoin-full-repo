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
