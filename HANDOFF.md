# Qoin Android mobile parity handoff

Repository: capiyo/Qoin-full-repo  
Task branch: `work/adaptive-timing`  
Base master commit: `51d031e91bf85286ad9c3b687f19e0987d21ff82`.

## Current work

This handoff is task-scoped to `work/adaptive-timing`, created from the latest master head observed during this task. Keep adaptive-timing work on this branch. Do not merge, deploy or create a PR. The repository's normal master-only policy remains unchanged outside this explicit task.

## Live trading lifecycle

- Mobile Settings exposes authenticated backend live-session start and resume controls.
- Starting requires explicitly selected instruments and explicitly selected live-trading accounts that are active, provider-verified, healthy and trading-enabled.
- The session is server-owned and persists independently of the phone/app connection.
- Pause, resume, stop and emergency-stop commands remain owner-authenticated backend operations.
- Backend execution must fail closed for missing funding confirmation, provider capability, risk checks, protective orders, idempotency, reconciliation, kill-switch and release authorization.
- This does not certify mobile broker order-entry parity. Native Mechanics order entry remains a research-only placeholder. Mobile order submission, quote/readiness preflight and order/position reconciliation must be ported from the web LiveTradingPanel before claiming complete mobile live-trading parity.
- A session request being accepted is not evidence that any order is authorized or dispatched. Do not weaken deployment safeguards.

## Wallet

Wallet remains read-only on mobile and displays authenticated backend balance and transaction history. M-Pesa STK Push deposits and Daraja B2C withdrawals must not be represented as available until the native UI is connected to provider-backed endpoints and callback/reconciliation states are verified. No fabricated payment confirmations.

## Verification state

- Run mobile typecheck, node safety tests, Expo Android bundle, generated native Android build, emulator install/launch and screenshots.
- All parity rows remain UNTESTED until evidence exists for the exact commit.
- The mobile workflow runs on pushes to master; this trigger change is not a passing-build claim.
- Do not infer successful builds from source inspection or queued CI.

## Existing mobile parity constraints

- Mechanics uses a native SVG perspective renderer; it approximates desktop WebGL rendering and needs device visual comparison.
- Continuous historical Mechanics frame playback remains blocked until a persisted frame-stream API exists. Do not synthesize frames.
- Scanner controls remain scanner-only; no order submission path is permitted from Scanner.
- Provider rate-limit/circuit-breaker telemetry remains unavailable in the current mobile health contract.
- Profile/avatar update and social like/comment/reply APIs remain blocked where backend contracts are absent.
- Desktop and web must remain unchanged for mobile-only work.
- Qoin branding remains canonical; Android/Firebase identity remains `com.tech.funzy`.
- MT5 remains completely absent.

## Safety and scope

- No real broker orders, M-Pesa deposits or withdrawals in tests or CI.
- No deployment or release authorization is implied by this commit.
- Never bypass owner/account checks, broker capability checks, funding confirmation, risk limits, protective-order requirements, idempotency, reconciliation or kill switches.
- Code written but not run is UNTESTED. Record exact CI run IDs and passing job evidence when available.


## Backtesting workflows

- Archive instrument-card Backtest remains the individual workflow: exactly one selected instrument, persisted in `backtest_sessions`.
- AppHeader Backtest is the separate autonomous market-wide workflow: a MongoDB parent job with provider/account/instrument child jobs. It does not navigate to Archive or select an instrument.
- The autonomous API exposes start, owner-scoped history, status with child outcomes, child-detail lookup, and durable cancellation at `/api/v1/backtest/autonomous`. Start returns the parent ID immediately; provider discovery runs detached with a renewable lease and is recovered after restarts. Child identity upserts make interrupted discovery idempotent. Every replay revalidates the active owner-linked account, its `backtest_data` selection and provider market-data authorization immediately before dispatch. Child replay futures observe durable cancellation and lease loss; parent aggregate writes are fenced by the active parent lease and fencing token. Provider leases enforce a shared configurable minimum request interval (`QOIN_AUTONOMOUS_BACKTEST_<PROVIDER>_MIN_INTERVAL_MS`, default 1000 ms).
- Discovery now reads real linked accounts and provider-native `discover_instruments` adapters, gated by historical provider descriptors and the `backtest_data` account-purpose selection. Discovery failures are recorded rather than replaced with fabricated instruments. The current broker account registry has native discovery adapters for Alpaca, Exness, Binance USD-M, Binance Spot and Binance COIN-M. Discovery only enumerates records with `status=active` and read-only market-data verification or full verified/healthy account state; it rechecks this eligibility before every child replay. The COIN-M adapter is research-only: it verifies linked owner/account settlement currency and native contract metadata, while all live order/account operations fail closed.
- Child execution uses a three-slot distributed MongoDB execution pool, provider-wide MongoDB leases, per-child fencing tokens and heartbeats, bounded retries and distributed provider circuit breakers for transient HTTP failures, persisted result payloads, and aggregate counters recalculated from child records.
- Web/Tauri and mobile headers call the same autonomous API, restore job state from server history, poll progress, show child outcomes and expose cancellation.
- Architecture details: `docs/AUTONOMOUS_MARKET_BACKTESTING.md`.
- Verification remains pending for the exact commits until Rust tests, frontend checks, Android build and GitHub CI evidence are available. Do not describe this as production-verified based on source changes alone.

## Per-instrument worker isolation — UNTESTED

- The per-instrument worker actor foundation was added to master in commit `51d031e91bf85286ad9c3b687f19e0987d21ff82` and is retained unchanged as the base for this task branch. No merge to master or deployment is authorized.
- Added `backend/rust-axum/src/instrument_workers.rs` and registered it from `main.rs`.
- Introduced `InstrumentWorkerKey` keyed by owner, broker, account and canonical instrument; every actor owns a distinct scanner payload, engine state, learned weights, half-life, patterns, thresholds, learning state, open-trade slot, heartbeat and revision.
- Added an async actor per key, idempotent duplicate-start protection, configurable active-worker cap (default 5), and a shared FIFO-fair Tokio semaphore for bounded CPU work (default 2 permits). Market data state changes are actor-local.
- Added a research-only signal broadcast carrying the full owner/broker/account/instrument key and explicitly setting `execution_authorized=false`. This is not yet connected to the production Live coordinator and cannot dispatch orders.
- Added exact-key fill routing into the owning actor and snapshot export/import validation. Snapshot export/import is currently in-memory/API-level only; durable MongoDB checkpoint write/read and open-position reconciliation are not yet connected.
- Added regression tests for A/B state isolation, duplicate starts/cap enforcement, per-key snapshot restoration, and fill ownership.
- No build, formatter, or tests were run. All changes are **UNTESTED**. No real orders were placed.

### Exact next implementation step

Connect the new supervisor to the existing authenticated Scanner start/stop path and persist each worker snapshot in MongoDB under a unique owner/broker/account/instrument key with fencing generation. On restart, restore only the exact matching snapshot and reconcile the open position through the existing read-only/mock provider contract before allowing the worker to publish entry-eligible signals. Then route Live fills to the same full key and add supervisor crash-isolation/recovery tests. Keep all execution mocked/demo-only; do not run tests unless separately authorized.

## Adaptive timing work — 2026-12-27

### Branch commits

- `7ef943433b03324a64d98c4e428e5a233a85c672` — fix MongoDB index builder option names in the durable instrument pipeline.
- `96f22210859e83966155a0f75bbf1bf0ae300a68` — repair autonomous backtest account discovery loop and serde_json string extraction.
- `5a8c6154c2f574bdf9858c7935f86a9738c46467` — add the activity-bar adaptive timing state machine.
- `2aeca2a7783ad55dc40a7120a62aafa4d8b10595` — register the adaptive timing module in the Axum engine.
- `50098ec2b1e9d52ebd3c6245e29caf1aca322899` — require outcomes to come from an already observed later bar and bound rolling pattern evidence.
- `be91b40be879cc9565a20dcee287ace6e36f369a` — require consecutive-bar persistence and keep rolling expectancy sums consistent.
- `960fd50f3c0c1c01f20c62bc32c6f78be33a5353` — document the timing core and its integration boundary.
- `6fef8a60fde3d0dd95c3e00f6d15c8af93e75a50` — test timing checkpoint recovery and validated entry gates.
- `e46f0113108b7de1a98caf9d30dc04e4d93d6ff9` — merge the latest master worker-isolation foundation into this task branch while retaining adaptive timing changes.
- `6ef5d71940e06d33225a9982bfe199708e7701e1` — align the next integration step with the master worker supervisor and record the missing SPEC.md.
- `60f09f64e19b10a266c87023818821cab0180bf0` — add CUSUM fade regression coverage.
- `864510068784643fd4ea1bcd4c1e68481ac8e7cb` — identify the worker actor as the timing integration boundary.

### Implemented foundation

- `backend/rust-axum/src/adaptive_timing.rs` defines activity bars, instrument scope (broker/account/instrument), prediction-before-outcome scoring, 50/200/800-bar memory candidates selected by out-of-sample error, CUSUM fade, 30-sample/3-pass promotion, overlap deduplication, entry/exit hysteresis, opening-model retention, stop-tightening-only behavior and heartbeat-loss entry blocking with exits allowed.
- Forex timing bars use tick counts; other instrument timing bars use volume units.
- Predictions and outcomes are compact records; raw ticks are not accepted or stored.
- Unit tests cover activity units, no-lookahead, overlap dedupe, 30 samples/3 passes, half-life selection, per-instrument isolation, exit availability after heartbeat loss and stop non-widening.

### Explicitly not complete / not verified

- `SPEC.md` is absent from the repository tree and root path; the available `HANDOFF.md` and relevant source/docs were inspected instead.
- The new timing state machine is not yet wired to the authoritative provider tick/volume aggregation path.
- It is not yet persisted/restored from MongoDB with a broker/account/instrument compound identity.
- Existing five-minute `AdaptiveWindowSnapshot` validation and the adaptive Mechanics API/backtest call sites remain. The runtime has not yet completed migration from clock-window ingestion to activity bars.
- The timing decision is not yet delivered through the engine outbox and child scanner to the one shared Live position manager.
- The Live position manager does not yet consume these hold/exit instructions, opening model snapshots, stop tightening requests or per-open-trade heartbeat contract.
- No fixed 60-minute timing window is added, but the legacy five-minute snapshot boundary remains until the migration is completed.
- The new unit tests are UNTESTED. No exact-head workflow has been observed for this branch.
- Latest inspected master CI run `51977197271` failed at Rust compilation before tests. Its errors included the invalid `while let ... match ... break` account cursor loop and MongoDB `IndexOptions::name` builder type mismatch. The branch contains source fixes, but they remain UNVERIFIED until CI reruns.
- The earlier full Rust run recorded in the existing temporal-intelligence document reported 626 passed, 14 failed and 6 ignored. Do not treat that historical result as current or claim those 14 are fixed.

### Next exact step

Wire `AdaptiveTimingState` into the existing actor supervisor and live Mechanics path without creating another directional engine:

1. Extend `InstrumentWorkerState` in `instrument_workers.rs` with the typed timing checkpoint and initialize its activity unit from the canonical instrument definition (forex = ticks; non-forex = volume). Preserve the full owner/broker/account/instrument worker key; do not share learner state across accounts or instruments.
2. Feed only completed provider-derived activity bars from the existing scanner/provider ingestion path to the owning worker. Do not derive bars from wall-clock minutes, synthetic data or raw-tick retention.
3. Persist each worker snapshot in MongoDB under the exact full key with fencing generation; restore only a matching snapshot on restart. Add restart/replay tests proving deterministic predictions and state.
4. On each completed activity bar, evaluate the existing Mechanics model first, persist the prediction plus model version, and only score/update it after a later observed bar. Reuse the existing delayed directional-outcome learner rather than duplicating directional weights.
5. Publish entry/hold/exit timing through the existing durable instrument event/outbox. The child scanner validates the exact key and forwards position instructions to the single shared Live queue.
6. Connect per-open-trade heartbeat, broker-side stop confirmation and tighten-only stop amendments to Live. Ensure heartbeat loss blocks new entries but never blocks reduce-only exits; retain exits-first queue ordering and all current Live gates.
7. Inspect exact current CI logs, fix safety-related failures first without weakening assertions, then run Rust format/check/clippy/tests and MongoDB restart/idempotency tests. Run deterministic unseen-data comparison against the fixed 60-minute baseline only after integration; report the result even if adaptive timing is worse.

Do not claim DONE until those steps and exact-head CI evidence are complete. Code not run remains UNTESTED.

## Adaptive timing autonomous task — resumable checklist (2026-12-27)

Task branch: `work/adaptive-timing`. Do not push to or merge into `master`.

### Specification availability
- [ ] Read `SPEC.md`: **BLOCKED / NOT FOUND**. Checked the repository root on this branch and the tracked `docs/` index; neither contains `SPEC.md`. Use this HANDOFF plus the user's 12-item adaptive-timing design as the interim requirements. Do not invent missing specification details.

### Required work checklist
1. [ ] **Baseline build and tests** — UNTESTED. No local Cargo execution was available in this session. Enabled the Rust workspace workflow for pushes to `work/adaptive-timing`; verification run `52160835461` at commit `cbf81b31b2587f94c6e6a7a497c42b8cb9d65416` was observed queued, with no job steps or results yet. Exact next action: poll that run, inspect its job/logs, fix compile and test failures (safety tests first), then rerun on each fix. The historical 14 failures are not proven fixed.
2. [ ] **Provider-derived activity bars** — NOT CONNECTED. Implement completed volume bars for volume markets and tick-count bars for Forex from real provider events; no clock-minute aggregation, fabricated events or raw-tick retention.
3. [ ] **Worker-owned timing state** — NOT CONNECTED. Add typed `AdaptiveTimingState` to each `InstrumentWorkerState`, keyed by owner/broker/account/instrument. Integrate with the existing Mechanics learner and prediction path; do not create another directional engine.
4. [ ] **Causal prediction lifecycle** — UNIT FOUNDATION ONLY / INTEGRATION UNTESTED. Persist each Mechanics prediction with its actual model version and decision-bar watermark; score only after a later observed activity bar, then update. Preserve no-lookahead behavior in live and replay.
5. [ ] **Adaptive memory and change detection** — UNIT FOUNDATION ONLY / INTEGRATION UNTESTED. Retain the 50/200/800-bar candidates, choose using recent out-of-sample error, use CUSUM for fade, and retain compact predictions/outcomes rather than raw ticks.
6. [ ] **Learning lifecycle validation** — UNIT FOUNDATION ONLY / INTEGRATION UNTESTED. Enforce 30 independent samples, overlap deduplication, all three passes, positive net expectancy after verified costs, and superiority to the momentum baseline. Recheck rolling-window semantics so old samples cannot inflate the retained independent count.
7. [ ] **MongoDB worker persistence/recovery** — NOT CONNECTED. Persist one checkpoint per full worker identity with schema and fencing generation; restore only exact identity and reconcile provider state before entry eligibility.
8. [ ] **Entry integration** — NOT CONNECTED. Require a validated pattern, score/persistence thresholds, calibrated expected move greater than fully evidenced costs, fresh signal, and confirmed broker-side protective price stop. Missing economics must fail closed.
9. [ ] **Position lifecycle and heartbeat** — NOT CONNECTED. Remove fixed-duration exits; route engine hold/exit from Engine through Scanner to Live. Preserve opening model identity, tighten stops only, require broker-side stop confirmation, and block new entries (not exits) on heartbeat loss while alerting.
10. [ ] **Single Live queue and recovery** — NOT CONNECTED. One shared queue, exits first, shared exposure/daily-loss controls, durable idempotency, and broker-authoritative position reconciliation on restart. Keep all broker mutations mocked/demo-only.
11. [ ] **Regression and end-to-end tests** — PARTIAL UNIT COVERAGE / UNTESTED. Add no-lookahead, deterministic replay, full-key isolation, lost heartbeat, restart, exits-never-blocked and one mock tick-to-exit test. Do not remove or weaken existing tests or Live gates.
12. [ ] **Unseen-data comparison** — NOT RUN. Compare activity-bar adaptive timing with a fixed 60-minute baseline on an explicitly held-out dataset. Record dataset identity, methodology, metrics and result honestly, including a negative result.

### Integration boundary verified from source
- `adaptive_timing.rs` has a standalone activity-bar state machine and unit tests, but it is not embedded in `InstrumentWorkerState`.
- `instrument_workers.rs` currently stores generic JSON engine/scanner/learning payloads; actor market-data messages do not create/observe activity bars or invoke Mechanics.
- `models::AppState` and startup currently do not own/initialize the worker supervisor.
- Existing `instrument_pipeline.rs` contains durable outbox and Live instruction primitives, but `docs/INSTRUMENT_ENGINE_LIFECYCLE.md`, `docs/SCANNER_ARCHITECTURE.md` and `docs/SCANNER_RECOVERY.md` explicitly say the provider publisher/child consumer and central Live instruction dispatch are not yet connected.
- Existing Mechanics uses provider-completed snapshots and causal delayed labels; do not equate its normalized score with a calibrated expected move or assume unknown costs are zero.

### Exact next action for the next run
1. Poll GitHub Actions run `52160835461` and obtain its completed Rust workspace logs for commit `cbf81b31b2587f94c6e6a7a497c42b8cb9d65416`.
2. Fix every baseline compile/test failure on `work/adaptive-timing`, safety-related failures first, without reducing assertions or removing tests; commit and push each repair.
3. After baseline is green, implement step 2 by extending the existing provider event aggregation path to emit completed typed activity bars and feed the exact owner/broker/account/instrument worker. Then proceed sequentially through steps 3–12.
4. Keep this checklist current after every commit. Do not mark an item DONE without exact verification evidence. No real orders, merge or deploy.


## Adaptive timing resume — continued work (2026-12-27)

### Specification
- Added root `SPEC.md` on `work/adaptive-timing` at commit `36cb2a618c3e284d22917627bc43c64f837e3be3`. It records the DESIGN and WORK requirements: worker isolation, activity-based timing, causal learning, lifecycle validation, persistence/recovery, safe entry/exit, shared Live queue, tests and held-out comparison.
- The missing original prompt text was not present as a file in the repository; the SPEC was reconstructed from the complete task requirements recorded in this handoff and the supplied 12-step work list. Treat it as the branch's authoritative task spec, and preserve any later explicit user corrections.

### New worker integration change
- Commit `34aa0eaa581e9b53d938f2f75a6197d6e0c60e86` adds a typed optional `AdaptiveTimingState` to `InstrumentWorkerState`.
- Added `start_worker_with_activity_unit`; the caller must supply the activity unit from canonical provider/instrument metadata. The implementation deliberately does not guess Forex from a symbol string.
- Added `feed_activity_bar` for already completed provider-derived bars. The exact worker actor validates its configured unit and sequence before advancing its timing watermark. A mismatched unit does not advance state.
- Added unit tests for per-worker activity-bar isolation and unit mismatch. These tests are written but **UNTESTED** pending CI.
- This is only the typed worker boundary. It does **not** yet connect the real provider aggregation path, Mechanics prediction lifecycle, MongoDB checkpointing, Scanner supervisor, or Live queue. Do not mark steps 2–10 complete.

### Verification and queue status
- Original run `52160835461` remains queued on commit `cbf81b31b2587f94c6e6a7a497c42b8cb9d65416`; its single `test` job is queued and no logs/runner assignment are available.
- New run `52161268413` was created for worker integration commit `34aa0eaa581e9b53d938f2f75a6197d6e0c60e86`; it was also queued at last poll.
- Local attempts: `cargo --version`, `cargo build --workspace`, and `cargo test --workspace` all fail immediately because `cargo` is not installed in the execution environment. The current container is not a repository checkout (no `.git` or workspace `Cargo.toml`), so local compilation/testing cannot be performed here.
- At the last poll, the original workflow had been queued for approximately four minutes, below the user's 15-minute escalation threshold. No evidence yet identifies runner labels, Actions limits, or workflow configuration as the cause. Recheck and investigate those if it remains queued past 15 minutes.

### Current checklist status
1. [ ] Baseline build/tests — **UNTESTED**; local Cargo unavailable; run `52160835461` queued.
2. [ ] Provider-derived activity bars — **NOT CONNECTED**; only typed worker ingress boundary added.
3. [~] Worker-owned timing state — **PARTIAL / UNTESTED**; typed state and exact-key activity-bar ingress added; no production caller yet.
4. [ ] Causal prediction lifecycle — unit foundation only; not connected to worker Mechanics.
5. [ ] Adaptive memory/CUSUM — unit foundation only; not connected to provider/worker runtime.
6. [ ] Learning lifecycle validation — unit foundation only; runtime economics and evidence provenance not connected.
7. [ ] MongoDB worker persistence/recovery — not connected.
8. [ ] Entry integration — not connected.
9. [ ] Position lifecycle/heartbeat — not connected to Live.
10. [ ] Single Live queue/recovery — not connected to timing instructions.
11. [ ] Regression/E2E — partial unit coverage; newly added tests untested; no end-to-end path.
12. [ ] Held-out comparison — not run.

### Exact next action
Poll both runs `52160835461` and `52161268413`; obtain runner/job logs as soon as assigned. If the original run is still queued beyond 15 minutes, inspect workflow job labels/configuration and available Actions runner/usage evidence, and document the exact cause if accessible. Meanwhile continue step 2 by tracing the provider trade-event aggregation and canonical instrument-definition path; emit completed volume/tick activity bars only from provider-confirmed trade events, then route them through the full owner/broker/account/instrument worker key. Do not treat quote/book updates as Forex ticks or traded volume. Keep all new code untested until CI provides exact-head evidence.


### Activity-bar aggregation foundation (latest)
- Commit `d210cf4fd68292046734e192f5fbfb91f798638f` adds a bounded `ActivityBarBuilder` to `adaptive_timing.rs`. It accepts provider-confirmed trade events only, counts one tick per unique Forex trade, sums positive provider size for volume markets, closes bars at explicit activity thresholds, rejects out-of-order events, ignores recent duplicates and retains no raw trade payloads.
- Commit `8a646645189800636028df74f4fdf0070a9b4427` adds the builder to worker state and an exact-key `feed_provider_trade` actor message. Provider trades can complete bars inside the correct actor and advance only that actor's timing watermark. The caller must explicitly configure unit and threshold from canonical instrument/provider metadata.
- Added tests for tick-count bars across widely separated timestamps (demonstrating no clock-minute dependency), volume threshold/size validation, duplicate IDs, out-of-order events, and independent worker aggregation. These are **UNTESTED**.
- Critical integration boundary remains: the production provider ingestion path has not yet been connected to `feed_provider_trade`. Existing scanner market-data refresh currently obtains broker quotes/book updates, which are not trades and must not be counted as activity. Existing global event ingestion lacks the complete owner/broker/account identity. Do not forward quote/book events to the builder or invent account ownership.
- Step 2 is **PARTIAL FOUNDATION / NOT CONNECTED**. Step 3 is **PARTIAL / NOT CONNECTED TO MECHANICS**.

### Current verification poll
- Runs `52160835461`, `52161268413`, `52161366470`, and latest run `52161406619` were queued at the last poll; each exposes a single queued `test` job with no logs or runner assignment. The original run was still under the 15-minute threshold at the last check.
- The workflow file is active and uses `runs-on: ubuntu-latest`; the Rust workspace job includes rustfmt check, `cargo check --workspace`, Clippy with warnings denied, and `cargo test --workspace`. The GitHub connector does not expose runner inventory, Actions usage/limits, or account-level concurrency settings; direct attempts to read the runners/usage/permissions endpoints were rejected as unsupported. No specific queue cause is confirmed.


### Activity aggregation and checkpoint hardening (latest)
- Commit `0dac1b1832e232a5e6cd75af94c7bec6796dc3d2` adds serialization/recovery and invalid-threshold regression tests for the bounded activity builder.
- Commit `a0ff27beef4c42c3f3ef4d90b68fcbd050107bd8` restores the next activity-bar sequence from the timing watermark when a legacy checkpoint lacks builder state, and validates restored builder unit/threshold compatibility.
- Commit `116d9aed992cea1a1ecd5a92346327a4d7c0f9e8` adds a worker-level restart test proving a partial tick-count bar and its sequence survive snapshot export/import.
- Commit `f87eced30df7a936f11a1633d51b7f40ed53cc02` adds builder checkpoint integrity validation (threshold, partial accumulation, sequence, bounded unique IDs, and partial-bar metadata); worker startup rejects corrupt restored builder state.
- Commit `3fd5b67808a520ffd039e4fe0faf86c9097d2388` wires that checkpoint validation into worker startup.
- All tests above are **UNTESTED**. No compile or test result is available yet.

### CI runner investigation
- The original run's detailed job record confirms `labels: [ubuntu-latest]`, `runner_id: 0`, empty `runner_name` and empty `runner_group_name`; it is queued before runner assignment. The workflow itself is active.
- GitHub connector access permits run/job inspection but rejects runner inventory, Actions usage and permissions endpoints; it therefore cannot identify hosted-runner capacity, organization concurrency caps or account billing limits from this session.
- The original run was still below 15 minutes at the last timestamp check (`2026-12-27T19:43:31Z` versus creation `19:37:04Z`). Continue polling; if it passes 15 minutes queued, check public GitHub Actions service status and available workflow/job evidence, then document any remaining inaccessible account-level cause.


### Latest activity-checkpoint validation commits
- `0dac1b1832e232a5e6cd75af94c7bec6796dc3d2`: builder checkpoint round-trip and invalid threshold tests.
- `a0ff27beef4c42c3f3ef4d90b68fcbd050107bd8`: restore builder sequence from timing watermark for legacy snapshots; reject unit mismatch.
- `116d9aed992cea1a1ecd5a92346327a4d7c0f9e8`: worker-level partial-bar snapshot/restart test.
- `f87eced30df7a936f11a1633d51b7f40ed53cc02`: add activity builder checkpoint integrity validation.
- `3fd5b67808a520ffd039e4fe0faf86c9097d2388`: enforce builder checkpoint validation during worker startup.
- All remain **UNTESTED**.

### Queue capacity evidence
- Repository-wide Actions API snapshot showed **102 queued workflow runs and 535 in-progress workflow runs**. The first ten queued runs included this branch's Rust workspace checks; additional queued work included numerous master workflows.
- The detailed Rust job has the expected `ubuntu-latest` label but `runner_id=0` and no runner name/group, confirming it has not been assigned a runner.
- Public GitHub Status currently reports Actions operational and no incidents for Dec 27, 2026. This rules out a publicly reported general Actions incident, but does not expose repository/account concurrency limits or hosted-runner capacity allocation.
- Best-supported diagnosis is repository/account runner-capacity or scheduling backlog under unusually high concurrent workflow volume; this is **not confirmed** as the exact root cause. No runner-label mismatch exists in the Rust job because the configured label is `ubuntu-latest`.


### Causal timing worker path (latest)
- Commit `275cb2153ef682cc8ee8dd4f70181d8b49cc140e` adds serialized worker commands for recording a typed Mechanics prediction and scoring its outcome. The actor delegates to the existing `AdaptiveTimingState`, rejects same-bar lookahead through the existing causal guard, and returns the matured `TimingOutcome` with the recorded model version.
- Added an actor-level regression test for predict → reject same-bar score → observe later activity bar → score later outcome. It is **UNTESTED**.
- Step 4 is now **PARTIAL WORKER CONTRACT / NOT CONNECTED TO THE MECHANICS EVALUATION CALL SITE**. The current Mechanics decision does not itself expose a calibrated expected move or explicit model version; the integration caller must provide those as verified inputs rather than treating `decision.score` as a price forecast.


### CI queue fan-out mitigation
- Commit `33079de8b6b75f47f181a7e8c0643a42de4e01a2` adds a branch-scoped concurrency group to the Rust workspace workflow with `cancel-in-progress: true`. It keeps the full format/check/Clippy/test suite intact while ensuring subsequent pushes on a branch retain only the newest verification. The group includes `github.ref`, so master and `work/adaptive-timing` are isolated.
- This does not retroactively cancel runs created before the concurrency rule existed. Existing queued runs remain pending; the new workflow run `52162118527` for commit `33079de8b6b75f47f181a7e8c0643a42de4e01a2` was also queued at last poll.
- Do not claim this has resolved runner capacity or that CI passed.


### Worker restore identity hardening
- Commit `f38b63babcf7438fe9f73057bb4a8bed4ecdb619` validates any restored timing scope against the complete worker broker/account/instrument key, even when a caller does not override the activity unit. It also validates builder/timing unit agreement and rejects a builder checkpoint without its matching timing state.
- Commit `5ca02edf2122a19aa1367f0a8c47025cd64264eb` adds a regression test for cross-broker timing checkpoint rejection. Test is **UNTESTED**.


## Hard stop — execution unavailable after CI queue investigation (2026-12-27 19:52 UTC)

### Exact blocker
- The original verification run `52160835461` has remained `queued` from `2026-12-27T19:37:04Z` through at least `19:52:07Z` (more than 15 minutes). Its only job has `labels: [ubuntu-latest]`, `runner_id: 0`, empty runner name/group and no steps/logs. This is a valid GitHub-hosted runner label; it is not a self-hosted-label mismatch.
- The latest full-workspace run for the current code, `52162193116` (commit `5ca02edf2122a19aa1367f0a8c47025cd64264eb`), is still `pending`; its job is queued with `runner_id: 0` and no assigned runner.
- The repository-wide Actions snapshot at `19:52:07Z` showed 59 queued workflow runs and 452 in-progress workflow runs. Earlier it showed 102 queued and 535 in-progress. Multiple master workflows and this branch's Rust checks are in the same backlog.
- The Rust workflow is active, uses `runs-on: ubuntu-latest`, and runs rustfmt, `cargo check --workspace`, Clippy with `-D warnings`, and `cargo test --workspace`. It has no runner-label mismatch. A branch-scoped concurrency group was added in commit `33079de8b6b75f47f181a7e8c0643a42de4e01a2`; it preserves the full test suite and cancels superseded runs created after that rule, but it cannot cancel older queued runs or provision a runner.
- GitHub Status reports Actions operational and no Dec 27 incident. This does not expose this repository/account's hosted-runner allocation or concurrency limits.
- The GitHub connector rejects runner inventory, Actions usage/permissions and account billing/concurrency endpoints. No exact account-level limit or internal runner-scheduler cause can be confirmed from this session.
- Local `cargo --version`, `cargo build --workspace` and `cargo test --workspace` fail because Cargo is not installed. The container has no repository checkout or `.git`; a direct `git clone` attempt failed because this environment cannot resolve `github.com`. No local Rust compiler, rustfmt, Docker or alternative execution environment is available.

### Final checklist at this stop
1. [ ] Baseline build/tests — **BLOCKED / UNTESTED**. Original run queued >15 minutes; latest run pending; no local Cargo.
2. [ ] Provider-derived activity bars — **PARTIAL FOUNDATION / NOT CONNECTED TO REAL PROVIDER INGESTION**. Added trade-only tick/volume aggregation and worker ingress, but no production provider caller or canonical per-instrument threshold wiring.
3. [ ] Worker-owned timing state — **PARTIAL / UNTESTED**. Typed timing state and activity builder are in each worker snapshot; worker supervisor is not yet initialized/wired into authenticated Scanner lifecycle or MongoDB persistence.
4. [ ] Causal prediction lifecycle — **PARTIAL WORKER CONTRACT / UNTESTED**. Worker accepts typed predictions and scores only later observed bars, but the existing Mechanics evaluation call site/model-version/economics path is not connected.
5. [ ] Adaptive memory/CUSUM — **UNIT FOUNDATION ONLY / UNTESTED**. Not connected end-to-end to provider events and worker Mechanics.
6. [ ] Learning lifecycle validation — **UNIT FOUNDATION ONLY / UNTESTED**. Not connected to verified runtime costs and the existing Mechanics model.
7. [ ] MongoDB worker persistence/recovery — **NOT IMPLEMENTED**. Worker snapshot export/import remains in-memory; no full-key Mongo checkpoint, fencing or restart reconciliation.
8. [ ] Entry integration — **NOT CONNECTED**.
9. [ ] Position lifecycle/heartbeat — **NOT CONNECTED TO LIVE**.
10. [ ] Single Live queue/recovery — **NOT CONNECTED TO TIMING INSTRUCTIONS**.
11. [ ] Regression/end-to-end — **PARTIAL UNIT TESTS WRITTEN / ALL UNTESTED**. No end-to-end mock provider event → Live exit test.
12. [ ] Held-out comparison — **NOT RUN**.

### What the repository owner must do to unblock
1. In GitHub repository/organization Settings → Actions, inspect hosted-runner concurrency/usage and available runner capacity. The public status page is green, so the unresolved issue is specific to the repository/account queue or hosted-runner scheduling; the connected API cannot read those account-level settings. Resolve the queue or provide an available runner before relying on CI.
2. Alternatively, provide an accessible repository checkout in an environment with the supported Rust toolchain (`cargo`, `rustc`, `rustfmt`) and network/dependency access, then run `cargo check --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` there and share the exact logs. This chat container cannot clone the repository or install a toolchain.
3. Resume from branch `work/adaptive-timing`, current code commit `5ca02edf2122a19aa1367f0a8c47025cd64264eb` (the later branch-head commit only updates this handoff). First obtain exact-head test evidence and fix any compile/test failures before proceeding with provider-to-worker and Mechanics integration.

No claim of DONE is made. No real orders, merge, deployment or pushes to `master` occurred.

## Actions backlog investigation and revised promotion policy — 2026-12-27

### User instruction superseding earlier branch policy
- The user explicitly replaced the earlier no-master rule: once all work is finished and exact-head build, formatting, Clippy and all tests pass, merge the completed work into `master` using a non-force merge, push, and rerun the full tests on `master`.
- Until those gates pass, continue only on `work/adaptive-timing`. Never force-push. No deployment or real broker orders; mocks/demo only. Do not weaken tests or Live gates.
- This supersedes the earlier task-scoped text above that forbids merge/master promotion. The original `SPEC.md` also contains an earlier no-master clause; this newer explicit user instruction takes precedence for execution policy.

### Workflow/backlog findings
- The known queued verification runs `52160835461`, `52161268413`, `52161366470`, `52161406619`, `52162118527` and `52162193116` are all Rust workspace verification attempts or branch-head retries. The inspected workflow is `.github/workflows/rust-workspace.yml`, named **Qoin Rust workspace**, with a single `test` job on `ubuntu-latest`; it runs rustfmt, `cargo check --workspace`, Clippy with `-D warnings`, and `cargo test --workspace`.
- Its trigger is push on `master` and `work/adaptive-timing`, restricted to Rust workspace paths and the workflow file, plus pull requests targeting `master`. There is no schedule, workflow_dispatch, self-triggering API action, scraper trigger, or deploy job in this workflow. A normal push to a changed Rust path creates one run; no recursive trigger loop is evident from this workflow definition.
- Earlier repository-wide Actions snapshots recorded 59 queued / 452 in-progress, and earlier 102 queued / 535 in-progress. These counts include multiple workflows and branches, not only Qoin Rust workspace. The available connector in this session does not expose repository-wide workflow-run listing, workflow metadata for arbitrary run IDs, cancel-run, runner inventory, or account usage/concurrency endpoints. Public Actions status was operational. The known Rust job uses a valid hosted label and remains unassigned (`runner_id=0`).
- Therefore the exact workflow responsible for the *bulk* of the repository-wide queued/in-progress population cannot be identified with the available authenticated API surface. The only specifically attributable workflow is **Qoin Rust workspace** for the run IDs listed above; it is not proven to be the dominant source of the repository-wide backlog. Do not state a definitive root cause without the full run list.
- No redundant runs were cancelled. This session has no exposed cancel-workflow-run action, and cancelling by guess would violate the instruction not to cancel trading, scraper or deploy work. The existing Rust workflow concurrency group `qoin-rust-workspace-${{ github.ref }}` with `cancel-in-progress: true` only coalesces future superseded Rust runs per branch; it does not clean up old pending runs or other workflows.

### Exact owner action needed for complete queue attribution/cleanup
- In GitHub, open **Actions → All workflows → Filter: queued/in progress**, export or share the run list including workflow name, run ID, event, branch, created time and status. This is needed to identify the dominant workflow and distinguish CI from trading/scraper/deploy jobs.
- A repository administrator with Actions write access must cancel only duplicate/superseded **CI-only** runs after matching their workflow names and commit ancestry. Do not cancel any trading, scraper or deployment run. Check repository/organization Actions runner usage, concurrency limits and hosted runner allocation for the unassigned Rust job.
- If GitHub queue state remains stuck despite available capacity, use GitHub Support with the exact run IDs; public status alone cannot diagnose account-specific scheduling.

### Execution environment check
- The active container is Debian 13 and has `git`, but no `cargo` or `rustc` binaries. `git ls-remote https://github.com/capiyo/Qoin-full-repo.git refs/heads/work/adaptive-timing` fails because this environment cannot resolve `github.com`. The container does not contain a repository checkout. Apt package metadata did not provide an immediately installable Rust toolchain. Consequently local build/test and local installation are blocked in this environment.
- No new source changes or test results are claimed in this update. Existing code/tests remain **UNTESTED** until CI or a working checkout/toolchain supplies exact-head evidence.

### Resume checklist (do not mark DONE prematurely)
1. [ ] Identify dominant queued/in-progress workflow from full Actions run list; cancel only confirmed redundant CI runs. No cancellations made.
2. [ ] Obtain working execution (CI runner or checkout with Cargo/Rust). Current blockers: no run-list/cancel API in connected GitHub actions and no local Rust toolchain/network checkout.
3. [ ] Continue implementation and tests through WORK steps 2–12; retain mocks only and preserve all safety gates.
4. [ ] Exact-head format/check/Clippy/test suite passes on `work/adaptive-timing`.
5. [ ] Create PR/merge path only after all checks pass; merge into `master` without force-push, push the merge, and rerun the full tests on the exact master merge commit.
6. [ ] No deploy, no real orders. If still blocked, keep all code on `work/adaptive-timing` and request the specific owner actions above.


### Rust CI log result and formatting repair — 2026-12-27
- Rechecked jobs for runs `52160835461`, `52161268413`, `52161366470` and `52161406619`: all four are **completed / failure**, not queued. Each ran the single `test` job and failed at step 5, **Check state-paced formatting**. Steps `cargo check --workspace`, Clippy and `cargo test --workspace` were skipped. This is the concrete failure blocking baseline verification so far.
- All four job logs identify only `backend/rust-axum/src/state_paced_backtest.rs`, at lines 3623, 3667 and 3738. The diffs are rustfmt-only formatting changes in the `provider_adaptive_schema_tests` module; no test assertion or behavior was changed.
- Commit `72bc6745464705d4a823224c333a19b514160e8b` applies those rustfmt-equivalent changes to that test module on `work/adaptive-timing`. It is **NOT YET VERIFIED**. `fetch_commit_workflow_runs` returned no run for that SHA at the time of this update; commit status was empty. The older run `52162193116` remains queued with no assigned runner at the last poll.
- Run `52162118527` completed as cancelled; it is a Rust workspace job, not a trading/scraper/deploy job. No cancellation was issued in this session.
- The latest inspected logs do not show a recursive workflow trigger loop. They show a push-triggered Rust workspace formatting failure repeated across commits/runs. The broader repository queue's dominant workflow remains unidentifiable without repository-wide run listing; no trading, scraper or deploy job has been cancelled.
- Updated `SPEC.md` in commit `df8ea1c9679bbda7a5568e88fa198a9823f21afd` to reflect the user's newer promotion rule: finish and verify on `work/adaptive-timing`, then merge/push to `master` without force-push and rerun tests on the exact master merge commit. This replaces the earlier no-master rule.
- Local verification remains blocked: Debian container has `git` but no `cargo` or `rustc`; GitHub DNS/network access is unavailable, so no repository clone or Rust toolchain installation could be completed.

### Immediate next action
1. Obtain the workflow run created for commit `72bc6745464705d4a823224c333a19b514160e8b` (or trigger a new Rust workflow push from the branch if the API run list remains empty). Confirm the formatting step passes.
2. Continue with `cargo check`, Clippy and tests; repair every failure without weakening tests.
3. Continue the remaining integration steps 2–12. Do not merge to master until the complete checklist is tested and green.


## Latest CI repair loop — 2026-12-27

### Exact run outcomes
- `52163207253` (source commit `72bc6745464705d4a823224c333a19b514160e8b`): formatting **PASS**; `cargo check --workspace` **FAIL** with E0631 in `autonomous_backtest_supervisor.rs:385` because `Option<&str>::map(Bson::String)` expected an owned `String`. Fixed by mapping to `Bson::String(value.to_owned())` in commit `2d632ef1ffa67ea8116da97c23173600d3233c1c`.
- `52163519094` (commit `cff1d4788fbf9249bc71691da898a216c3a56373`): formatting **PASS**; `cargo check --workspace` **FAIL** with E0505 in `autonomous_backtest_supervisor.rs:349`: account id was borrowed from `replay_request` while the request moved into an async dispatch future. Fixed by owning the account id and cloning task scope before the `async move` block in commit `8e24b16e46da8393b5b63d08b00fcc946377a510`.
- `52163810445` (commit `8e24b16e46da8393b5b63d08b00fcc946377a510`): formatting **PASS**; `cargo check --workspace` **PASS**; Clippy **FAIL** with 82 errors under `-D warnings`. This is the first CI run to pass workspace type-checking.
- `52164296772` (commit `b75c5f6182a9d847cd1046401baa3886cab8e18b`): formatting **PASS**; `cargo check --workspace` **FAIL** due to a derive-placement mistake introduced while grouping adaptive entry evidence. Fixed in commit `d7d0c3c8337247bb46d76c091ab5949b351860d9` by restoring derives to `AdaptiveTimingState` and keeping one derive set on `EntryEligibilityEvidence`.
- `52164500939` (commit `d7d0c3c8337247bb46d76c091ab5949b351860d9`): formatting **PASS**; `cargo check --workspace` **PASS**; Clippy **FAIL** with 74 errors under `-D warnings`. The 74 include extensive real dead-code diagnostics showing that several modules are still not connected to runtime call paths, including `instrument_workers`, `instrument_pipeline`, `scanner_catalogue::persist_provider_instrument`, algorithm entitlements, order safety and broker mock/contract helpers. Do not silence these with blanket `allow(dead_code)`; wire the required modules or document truly retained legacy-only items with narrowly justified annotations.

### Clippy repairs already made (not yet reverified on latest head)
- `77201b35d24a109e0925d253cf08890cb56ae163`: make autonomous parent terminal/cancelling branches explicit.
- `bde02e20197245c7c82f4a7487a03a2f064548b9`: remove an empty line separating a doc comment from its item.
- `f2f72bbf3aae63643e258cce61e8ad4f8e8620fa`: restrict the Binance Options trade parser visibility and box its large catalogue enum payload.
- `52246ec148d17674e32f1783eabd7605077d1616`: unbox the options definition at the canonical persistence boundary.
- `5818e57d4f6e727a5227c04530d680d86c4c7c25`: group entry economics/evidence into `EntryEligibilityEvidence` and normalize the baseline direction range.
- `ceb98f28480de29f7cccee48fd6e5911c4f62e7b`: group autonomous child-stop lease context, simplify cursor fallback and remove Copy clones.
- `2547fdd3c3b98c10b81d13f067c5d39b355b1e06`: initialize the worker test state in one expression.
- `b75c5f6182a9d847cd1046401baa3886cab8e18b`: move the OANDA account validator before its test module.
- `d7d0c3c8337247bb46d76c091ab5949b351860d9`: repair adaptive timing derives.
- `52a721092633da18d9436cc1da21797a91332b0a`: remove duplicate parent-status branches and remaining ObjectId clones.
- These source changes are **UNTESTED** at the latest branch head until a workflow run for commit `52a721092633da18d9436cc1da21797a91332b0a` completes.

### Current status and exact next actions
1. [ ] Queue attribution: specifically identified **Qoin Rust workspace** as the workflow for the known run IDs above. No recursive trigger loop is visible in its YAML. The repository-wide dominant workflow remains unknown because the connected GitHub API lacks repository-wide run listing and cancel-run access. No trading, scraper or deploy jobs were cancelled.
2. [ ] Verification: CI is now capable of assigning an `ubuntu-latest` runner; runs 52163207253, 52163810445 and 52164500939 executed. Local Cargo installation remains unavailable because this container cannot resolve GitHub or package mirrors. Continue using branch CI.
3. [ ] Fix remaining Clippy errors without hiding real integration gaps. The largest remaining group is dead code in the instrument worker, pipeline, scanner catalogue, order safety and broker/entitlement modules.
4. [ ] Wire the worker supervisor into `AppState` and authenticated Scanner lifecycle; create exact-key workers from selected owner/broker/account/canonical instrument metadata, not from symbols alone.
5. [ ] Connect provider-confirmed trade events to worker activity aggregation, then the existing Mechanics prediction/model-version path. Do not count quotes/books as trades or fabricate tick/volume evidence.
6. [ ] Persist worker checkpoints in MongoDB with schema/fencing identity; restore exact keys and reconcile provider positions/protective stops before entry eligibility.
7. [ ] Connect durable engine events and timing instructions through child scanner to the single Live queue. Preserve exits-first, idempotency, shared risk/exposure, broker-confirmed stops, and heartbeat-loss exit availability.
8. [ ] Run Clippy and all tests; then add/execute full mock provider-event-to-Live-exit coverage and deterministic replay/restart tests.
9. [ ] Run the held-out comparison against fixed 60-minute baseline and document dataset, split, costs and results honestly.
10. [ ] Only after all twelve WORK items and exact-head checks pass, merge to `master` without force-push and rerun the full tests on the exact master merge commit. No deploy or real orders.

Latest code commit at this handoff update: `52a721092633da18d9436cc1da21797a91332b0a`. This is not DONE; tests have not yet run because Clippy still fails on the preceding verification commit, and the new head has not yet been verified.


### Follow-up verification after Clippy cleanup — 2026-12-27
- Commit `52a721092633da18d9436cc1da21797a91332b0a` was checked by run `52165058763`: formatting **PASS**, `cargo check --workspace` **PASS**, Clippy **FAIL**. The remaining failures are overwhelmingly dead-code diagnostics, with the worker supervisor, engine outbox/Live instruction pipeline, scanner catalogue persistence and existing safety/entitlement/contract helpers not connected to runtime call paths. No tests ran because Clippy is a required earlier gate.
- Commit `539e796d4dcaba16799933754c530a76c2d8bbfc` was checked by run `52165386301`: formatting **PASS**, `cargo check --workspace` **PASS**, Clippy **FAIL** (72 diagnostics in the main binary plus 18 in the test target; mostly the same dead-code group). Tests were skipped. This latest source commit is not verified green.
- The branch now has a working CI runner for these runs; queueing is intermittent but not a hard stop. Local Cargo/rustc installation is still unavailable. Keep using branch CI and do not call queued/running runs a pass.
- Latest source commit: `539e796d4dcaba16799933754c530a76c2d8bbfc`. The next required work is real integration, not more blanket lint suppression: attach the worker supervisor to AppState and scanner start/stop; create isolated workers from verified owner/broker/account/canonical-instrument scopes; feed only provider-confirmed trades into activity bars; connect Mechanics predictions and delayed outcomes; persist/restore worker snapshots; and deliver durable timing instructions through the single Live queue with exits always available. Also wire existing safety/entitlement/provider contract modules where their runtime contracts require them.
- No workflow was manually cancelled. No trading, scraper or deployment run was touched. The dominant repository-wide queue workflow remains unknown without a full Actions run export; the only workflow conclusively tied to the inspected failures is **Qoin Rust workspace**.
- No merge to master or deployment occurred. All changes remain on `work/adaptive-timing` pending exact-head Clippy and tests.


### Master promotion attempt — 2026-12-27
- User explicitly requested promotion to `master` before further fixes.
- Compared `master` to `work/adaptive-timing`: refs are **diverged**, with the feature branch 45 commits ahead and 48 commits behind. Merge base is `74a6df82cc7200284f1e453642951eb67f5da010`; current master base SHA is `2e8d72a427da88f10bdc01a1b6739d027a9762c0`.
- Opened PR #42: https://github.com/capiyo/Qoin-full-repo/pull/42 . GitHub reports `mergeable=false`.
- Attempted a normal non-force merge using GitHub's merge API with expected head `c8c864f5fa7f6fc302b7387c3a9d4afad681865b`; GitHub rejected it with HTTP 405: **Pull Request has merge conflicts**. No force push or direct ref update was attempted.
- Conflicting/diverged changed paths reported by compare include `.github/workflows/rust-workspace.yml`, `HANDOFF.md`, `SPEC.md`, `adaptive_timing.rs`, `autonomous_backtest_supervisor.rs`, `handlers/mod.rs`, `instrument_workers.rs`, Binance Options, OANDA, scanner catalogue/hierarchy and state-paced backtest.
- Do not synthesize a merge tree by blindly choosing all feature-branch versions: master has 48 commits not present on the feature branch, so that could erase newer master changes in overlapping files. Safe promotion requires a true three-way conflict resolution against current master. The available GitHub file APIs do not perform local three-way merges, and the local environment previously lacked Cargo/Rust and repository network access.
- PR #42 remains open and unmerged. No master ref was changed. Latest feature branch head remains `c8c864f5fa7f6fc302b7387c3a9d4afad681865b`.

### Exact blocker / next action
Resolve PR #42's merge conflicts by merging current `master` into `work/adaptive-timing` (or by rebasing the work onto current master) with a real Git three-way merge, preserving newer master changes in all overlapping files. Then rerun formatting, workspace check, Clippy and tests on the rebased head. Once clean, merge PR #42 normally and rerun the full suite on the exact master merge commit. Do not force-push or overwrite master files wholesale.
