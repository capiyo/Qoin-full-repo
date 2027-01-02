# Qoin Android mobile parity handoff

Repository: capiyo/Qoin-full-repo  
Authoritative branch: `master` (the only branch for active product work).  
Baseline before this update: `74eecf4bbeda7eae67d5ff391ddb07ea262c9ea2`.

## Current work

This handoff is maintained on authoritative `master`. Commit and push active product work directly to `master`; do not create feature/integration branches or PRs for this repository. Adaptive timing was integrated from `work/adaptive-timing` at `74a6df82cc7200284f1e453642951eb67f5da010`; all newer master commits were retained.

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

- Authoritative branch for this work: `master` only. No feature branch, PR, merge or deployment.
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

### Historical checkpoint — superseded by later implementation entries

The bullets below record an earlier activity-bar migration checkpoint. Their "not yet" statements are historical and are superseded by the later worker checkpoint, provider ingestion, timing outbox, confirmed-position association and Live exit-supervisor entries in this handoff. Current acceptance and CI status are recorded in the latest sections below.

- `SPEC.md` was absent from the repository tree at the time of that checkpoint; the available `HANDOFF.md` and relevant source/docs were inspected instead.
- The new timing state machine is not yet wired to the authoritative provider tick/volume aggregation path.
- It is not yet persisted/restored from MongoDB with a broker/account/instrument compound identity.
- Existing five-minute `AdaptiveWindowSnapshot` validation and the adaptive Mechanics API/backtest call sites remain. The runtime has not yet completed migration from clock-window ingestion to activity bars.
- The timing decision is not yet delivered through the engine outbox and child scanner to the one shared Live position manager.
- The Live position manager does not yet consume these hold/exit instructions, opening model snapshots, stop tightening requests or per-open-trade heartbeat contract.
- No fixed 60-minute timing window is added, but the legacy five-minute snapshot boundary remains until the migration is completed.
- The new unit tests are UNTESTED. No exact-head workflow has been observed for this branch.
- Latest inspected master CI run `51977197271` failed at Rust compilation before tests. Its errors included the invalid `while let ... match ... break` account cursor loop and MongoDB `IndexOptions::name` builder type mismatch. The branch contains source fixes, but they remain UNVERIFIED until CI reruns.
- The earlier full Rust run recorded in the existing temporal-intelligence document reported 626 passed, 14 failed and 6 ignored. Do not treat that historical result as current or claim those 14 are fixed.

### Historical next-step plan — superseded

The following plan was written before the later worker/outbox and Live position-association commits. Do not treat it as the current open-task list; use the latest integration blockers and acceptance status below.

Wire `AdaptiveTimingState` into the existing actor supervisor and live Mechanics path without creating another directional engine:

1. Extend `InstrumentWorkerState` in `instrument_workers.rs` with the typed timing checkpoint and initialize its activity unit from the canonical instrument definition (forex = ticks; non-forex = volume). Preserve the full owner/broker/account/instrument worker key; do not share learner state across accounts or instruments.
2. Feed only completed provider-derived activity bars from the existing scanner/provider ingestion path to the owning worker. Do not derive bars from wall-clock minutes, synthetic data or raw-tick retention.
3. Persist each worker snapshot in MongoDB under the exact full key with fencing generation; restore only a matching snapshot on restart. Add restart/replay tests proving deterministic predictions and state.
4. On each completed activity bar, evaluate the existing Mechanics model first, persist the prediction plus model version, and only score/update it after a later observed bar. Reuse the existing delayed directional-outcome learner rather than duplicating directional weights.
5. Publish entry/hold/exit timing through the existing durable instrument event/outbox. The child scanner validates the exact key and forwards position instructions to the single shared Live queue.
6. Connect per-open-trade heartbeat, broker-side stop confirmation and tighten-only stop amendments to Live. Ensure heartbeat loss blocks new entries but never blocks reduce-only exits; retain exits-first queue ordering and all current Live gates.
7. Inspect exact current CI logs, fix safety-related failures first without weakening assertions, then run Rust format/check/clippy/tests and MongoDB restart/idempotency tests. Run deterministic unseen-data comparison against the fixed 60-minute baseline only after integration; report the result even if adaptive timing is worse.

Do not claim DONE until those steps and exact-head CI evidence are complete. Code not run remains UNTESTED.
## Instrument worker checkpoints — UNTESTED

- Added MongoDB collection `instrument_worker_checkpoints`, uniquely keyed by owner, broker, account and canonical instrument.
- The worker actor is started by the existing selected-account scanner path. It revalidates the account-instrument child lease, invokes the existing canonical state-paced ingestion helper, records the scanner child result, and copies the existing adaptive learner's directional weights into the worker's exact-key checkpoint.
- Raw quote/spec payloads are transient actor messages only. Checkpoint documents contain compact model weights and metadata; no quote/tick payload is retained in the worker state.
- The supervisor restores the exact matching checkpoint on worker start. Worker count and CPU concurrency are bounded and configurable through `QOIN_INSTRUMENT_WORKER_MAX_ACTIVE` and `QOIN_INSTRUMENT_WORKER_CPU_CONCURRENCY`.
- This is source-level integration only. No Rust build, formatter, tests, MongoDB integration test, or restart exercise was run. Every commit in this follow-up is **UNTESTED**. No real orders or deployment were performed.
- Remaining verification: validate multi-instance lease/fencing behavior under worker restart, confirm per-account learner isolation where the canonical engine currently shares instrument-level adaptive state, and run the worker isolation/MongoDB recovery tests.

## Adaptive timing worker integration — UNTESTED

- Master merge commit: `c575310a5053d4839c2290a3ccfb53a6b9632fe1` (two-parent merge; retained newer master changes and integrated `work/adaptive-timing@74a6df8`).
- Worker commit: `103c37efe2a59f62dce1d4ca304bddf7fcdfb98a` — `InstrumentWorkerState` now carries an optional typed `AdaptiveTimingState` checkpoint. It is initialized from the validated provider `InstrumentSpec`: forex uses tick units; other asset classes use volume units. Restored scope and activity-unit mismatches reject worker ingestion. The timing state is serialized with the existing compact MongoDB worker checkpoint; no raw quote is retained in that timing state.
- Existing engine remains authoritative: worker still calls `routes::ingest_broker_account_quote_into_engine` and refreshes weights from `AdaptiveRelationshipState`; no second directional engine was added.
- The new timing state is currently initialized only. No completed provider volume/tick activity bars or Mechanics predictions are yet fed into it. Do not describe adaptive timing as operational.
- All code in this section is **UNTESTED**. No builds/tests were run as requested.

### Next exact step

Add a typed `feed_activity_bar` command to `InstrumentWorkerSupervisor`, sourced only from provider-native completed activity bars. Trace the existing provider stream/trade-event path and extend adapters to emit real volume bars for non-forex and tick-count bars for forex; never derive volume from quotes or use clock-minute buckets. In the same actor command, obtain the prediction from the existing Mechanics decision output before recording it, then score only after a later observed bar. Persist each transition through the existing worker checkpoint. Do not authorize entries until restart position reconciliation and the Live heartbeat/stop path are connected.

### Remaining requested steps — UNTESTED

2. **Real activity bars:** still outstanding. The account scanner currently supplies a `BrokerQuote` (bid/ask/time) to the worker, not a completed trade-volume bar. A quote cannot be converted into non-forex volume, and clock buckets or guessed volume are prohibited. Trace and extend the provider-native trade/tick stream so each account/instrument worker receives completed volume bars for non-forex and provider tick-count bars for forex. The existing Mechanics decision must be captured before the prediction is recorded; outcome scoring must wait for a later completed bar.
3. **Durable recovery and reconciliation:** typed timing state now rides inside the existing MongoDB worker checkpoint, but there is no fencing generation, activity-bar catch-up cursor, or mandatory broker open-position reconciliation barrier before entry eligibility. Add a lease/fencing token to checkpoint writes, replay only provider events after the saved activity-bar sequence, reconcile the exact account/instrument position with the broker read-only inventory API, and keep entries disabled until reconciliation succeeds. Do not clear or overwrite existing checkpoints.
4. **Shared Live instructions:** worker signals still set `execution_authorized=false` and are not consumed by a unified shared Live queue. Route validated entry/hold/exit timing through the durable outbox to the existing single Live coordinator. Keep exits first and always available; heartbeat loss blocks only new entries and raises an alert. Confirm a broker-side protective stop before allowing an entry and permit only tighten-only stop changes. Do not bypass current release, funding, ownership, risk, idempotency or reconciliation gates.
5. **Daily realized loss B-002:** `handlers::ingest` still sets `daily_realized_loss_bps: Option<f64> = None`. Do not replace it with zero or infer it from unrealized PnL. The current ingest event has no owner/broker/account identity, while `broker_execution_events` are keyed by owner, broker and account. In addition, `BrokerExecutionReport.realized_pnl` has no explicit currency field and the daily-loss denominator is not attached to this market event. The safe next implementation is to make the account-scoped scanner ingestion carry the exact owner/broker/account risk context, extend provider execution reports with an explicit realized-PnL currency/account-currency guarantee, and calculate the daily loss only from immutable broker-confirmed execution events that have completed reconciliation plus a fresh broker equity denominator in the same account currency. If any fill, currency conversion, reconciliation status or denominator is missing/stale, keep the value unavailable and fail closed; never substitute zero.

No builds or tests were run by this task. The code and documentation commits are **UNTESTED**.

## Instrument worker fencing follow-up — UNTESTED

- Commits on `master`: `6eebe2f1e37b1cebeaf2aea635002c88bcf38805` adds a unique full-key worker lease with a monotonically increasing fencing generation, lease-owner validation, checkpoint revision compare-and-set, and stale-write rejection. Checkpoint writes now require the current, unexpired lease and a strictly newer revision; duplicate-key upsert conflicts are treated as stale writes rather than retried as overwrites.
- Commit `44f48353b16b2baba494af15121d39142db33b47` adds periodic worker-lease heartbeats and revalidates the worker lease before invoking the canonical engine ingestion path.
- Commit `08910b792e6932a6be72612a95595d36335f0953` evicts finished actors on the next start attempt and makes the heartbeat task abort when the actor exits or unwinds. A process crash leaves the lease to expire; the next scanner retry can then acquire a higher fencing generation.
- The scanner child lease and worker lease are separate protections. Both must remain valid; neither is substituted for the other.
- No terminal, formatter, build, tests, MongoDB integration run, or crash/restart exercise was used. These commits are **UNTESTED**. No real orders or deployment occurred.

### Exact next implementation step — learner isolation

1. Extend the authenticated/internal account-scanner ingestion context so the canonical adaptive Mechanics handler receives immutable `owner_uid`, `broker_id`, and `account_id` together with the canonical instrument/venue. Do not infer these from the instrument symbol or accept client-supplied ownership without the existing maintenance/authentication gate.
2. Change the adaptive learner checkpoint identity and unique index from `(instrument_id, venue_id, schema_fingerprint)` to `(owner_uid, broker_id, account_id, instrument_id, venue_id, schema_fingerprint)`. Use exact-scope reads, schema migration, delayed-outcome identity, and revision-guarded writes. Keep legacy unscoped documents read-only; do not migrate them into an arbitrary account or overwrite/delete them.
3. Ensure all adaptive relationship state, pending labels, edge lifecycle and directional outcomes are read and written under that same account scope. Remove the worker's copy-from-global-instrument learner path only after the canonical scoped learner is authoritative. Do not duplicate the Mechanics engine.
4. Add cross-account isolation and legacy-checkpoint preservation tests (source only; leave UNTESTED unless explicitly authorized to run).

After learner isolation, continue with the remaining requested sequence: move provider quote polling and scanner lifecycle into the actor with restart/heartbeat; connect engine decisions through the existing durable `instrument_pipeline` outbox to one shared Live position manager with exits-first/idempotent/reconciled behavior; then implement account-currency daily realized loss from broker-confirmed reconciled fills. Unknown loss blocks entries, never exits, and is never represented as zero.


## Provider activity bars into InstrumentWorker — UNTESTED

- Implemented on authoritative `master`; no branch was created. Code commits:
  - `b3a9f659f6a53d9af5782cd863173099f547147c` — add the worker-local provider activity cursor and provider-event command.
  - `c1991dcf68fe7e493cf190d4d4345051a4e0f564` — add regression tests for Forex tick deduplication/order, native trade-volume activity, and prediction-before-later-outcome scoring.
  - `0b91aaa06609539ae8cdfb655c4e1c5ae0d54e72` — route accepted canonical provider events from `handlers::ingest` into matching active workers after the existing Mechanics/state-paced decision has run.
- Exact worker routing is by provider venue and instrument symbol; the supervisor then preserves the full owner/broker/account/instrument worker identity. Each worker advances only its own `AdaptiveTimingState`.
- Forex `trade`, `book`, and `mark_price` price events produce tick-unit activity of exactly 1. Non-Forex events produce volume-unit activity only for provider `trade` events with a finite positive native `size`; book/mark/quote events are not converted into volume.
- Every accepted provider event advances one completed activity observation with the provider timestamp and price. Duplicate event IDs and timestamps older than the worker watermark are ignored; equal-timestamp events with distinct IDs remain admissible. The bounded cursor retains event IDs and the last timestamp only. Raw provider ticks/events are not placed in worker checkpoints; only compact activity-bar state and dedupe watermark are persisted through the existing fenced MongoDB checkpoint.
- The worker does not create a second directional model. Existing Mechanics remains upstream; timing predictions retain their model version, and the regression test records a prediction on bar 1 and scores it only after a later provider event advances bar 2. Non-Forex volume comes from the provider trade's native size, never quote polling or an invented volume estimate.
- **UNTESTED:** no terminal, formatter, build, Rust tests, MongoDB restart test, or CI verification was run. No real orders or deployment occurred.

### Next exact step

Connect the canonical Mechanics decision payload to `TimingPrediction` creation for each worker so the exact model version, direction, expected move, cost and independent validation-pass identity are recorded automatically before the next activity bar. Keep the current no-lookahead rule: a prediction made on bar N can be scored only after a later provider bar N+1 or beyond. Preserve the provider-event dedupe watermark and worker checkpoint fencing. Do not authorize orders or deploy.

## Account-scoped adaptive learner — UNTESTED

- Commits d8ef0f2bdee93da1a211989f0ed0adbbe2fbb8e1, 332a07b020550de0096f99c3f863b436c32e976b, 8115900cf0df4b2f99ec0e7920e800cb6f2c5f93, 545560adec29a24d7c4f54a59885643cc886e92b, and ff8ca40f8acb8171037e3c1cb461519baefa08b implement the account-scoped adaptive Mechanics API checkpoint path.
- observe now requires broker_id and account_id, authenticates the Qoin owner, and verifies that the exact broker/account is actively linked to that owner before reading or writing the account learner.
- The authoritative account learner is persisted in adaptive_mechanics_account_sessions, uniquely keyed by owner, broker, account, instrument, venue and schema fingerprint. Optimistic checkpoint revisions remain enforced. Provider-schema migration is restricted to the exact same account scope.
- Account temporal labels are written/read in adaptive_account_temporal_events; legacy adaptive_mechanics_sessions and adaptive_temporal_events are left intact and are not copied into an arbitrary account. Account history requires the same active linked account and uses exact-scope filters. Legacy/global runtime calibration is deliberately not exposed to an account-scoped history reader.
- InstrumentWorker now refreshes its learned directional weights only from adaptive_mechanics_account_sessions matching its exact owner/broker/account/instrument/venue. It no longer reads the shared adaptive_mechanics_runtime_states learner. Missing scoped learner data does not become a zero model; the worker retains its prior checkpoint.
- This isolates the adaptive Mechanics API/session learner and worker weight restore path. It does not yet retrofit every older state-paced handler, global edge-observation producer, or legacy signal-history writer with account identity. Those paths must remain non-authoritative for account-level trading until similarly scoped.

### Exact next implementation step — move quote polling into InstrumentWorker

1. Add an actor-owned PollAccountInstrument lifecycle for the exact (owner_uid, broker_id, account_id, instrument_id) key. The actor must resolve the provider adapter from AppState, revalidate the active market_data purpose selection and provider account authorization, fetch the instrument spec and latest quote with bounded timeouts, and validate provider/account/instrument identity and quote freshness.
2. Have the actor claim/heartbeat/release the existing account-instrument child lease using its worker identity. Persist only the compact provider-event/activity cursor and worker checkpoint; keep raw quote payloads transient. Keep bounded per-provider concurrency/rate limits and do not poll an account-wide catalogue once per instrument.
3. Change scanner_worker.rs to reconcile the catalogue and ensure workers are running, not to fetch quotes itself. On actor/provider failure, persist failure/backoff state and let the next lease-expiry/retry recover the same exact instrument. Keep existing provider stream/batch capabilities where useful, but do not let the outer scanner be the quote-ingestion owner.
4. After actor-owned polling is durable, connect canonical Mechanics decisions to the existing instrument_engine_outbox and its lease/ack/retry functions. Dispatch entry/hold/exit to the one existing Live position lifecycle, with exits first, stable deterministic execution identities, broker reconciliation on restart and no duplicate order submission. Heartbeat loss must block only entries, never exits.
5. Implement daily realized loss only after the account identity and broker execution reconciliation path is authoritative. Extend persisted broker execution events with explicit realized-PnL currency and reconciliation evidence; require a fresh same-currency account equity denominator. Missing fills, currency, conversion, reconciliation or denominator means unavailable. Unavailable blocks entries, never exits. Never write a synthetic zero.

All commits above are UNTESTED. No builds, tests, deploys or real orders were run.

- Follow-up commits 9e1d6dc35c53badc4881d759fdc039be5aff60cd and df3f1779d8cac7ae26ec3782eae12f6d1cc646d6 expose and enforce the existing exact market_data-purpose account selection check in both adaptive observe and temporal-history reads. An active linked account alone is not enough to activate this learning path.
- Commit 604341094e45a52b12a239c4a8ce943508e7100d recorded the account-scope work and the next scanner actor extraction. Account-scoped API callers must now include broker_id and account_id; requests for an unlinked or unselected account are denied.
- Verification remains source-only. All these commits are UNTESTED.


## Provider event identity and timing causality follow-up — UNTESTED

- Commit `c9b30dfd4813c3f19a5ccc32fd2e6efa89269f89` permits distinct provider events with the same millisecond timestamp while rejecting timestamp regression. Event-ID deduplication remains worker-local.
- Commit `ab626d91c8e19457d5b5ad5ae999bdbdafaa621b` stores the provider venue and native symbol from the validated `InstrumentSpec` separately from the worker's owner/broker/account/instrument identity. The adaptive timing scope uses the canonical `spec.instrument_id`; provider events are matched against the validated venue/native symbol mapping.
- Commit `c689240573bdcbb8c8a762400635e89dadc00fcc` advances matching workers' provider activity bars after event authentication/validation and before the canonical Mechanics evaluation. This makes a future timing prediction attach to the current observed activity bar rather than an unobserved future event.
- Commit `38c2c8ac71e95d4bd1a48f959574a6791c4acd99` adds a regression test for canonical instrument identity versus provider venue/native-symbol routing.
- Provider-event handling remains research-only. It never authorizes execution. Non-Forex activity is accepted only from finite positive native trade size; Forex activity uses provider price/tick events. Equal-timestamp distinct IDs are accepted; duplicate IDs and older timestamps are ignored.
- No build, formatter, Rust test, MongoDB integration test, terminal command, deploy, or real order was run. All commits remain **UNTESTED**.

### Next exact step — connect Mechanics decisions to timing predictions

1. Extend the existing account-scoped Adaptive Mechanics learner to expose an outcome-calibrated expected directional move and a chronological validation-pass identity. Do not infer expected move from the normalized Mechanics score. If no positive matured directional expectation exists, do not create a timing prediction.
2. Carry the same validated spread-cost estimate and reference price used by the existing directional outcome sample into a typed timing-prediction draft, together with its decision ID, edge relationship fingerprint, model version, and label-due timestamp. Do not treat spread-only cost as a complete broker fee model; keep Live entry authorization disabled until commissions/slippage and the full account risk gates are included.
3. Let the worker assign the prediction to its current observed activity-bar sequence. Score it only after a later provider event at or beyond the label-due timestamp, using that event's observed price. Persist prediction and outcome transitions through the fenced worker checkpoint. Add tests for duplicate decisions, delayed labels, pass separation, and restart replay.
4. After that, move provider quote polling and the account-instrument scanner-child lease lifecycle into the worker actor. The outer scanner should reconcile catalogues and ensure actors exist, not own per-instrument quote polling.
5. Only then connect validated worker instructions to the existing durable `instrument_engine_outbox` and the single Live coordinator. Keep exits first and available, require broker-side protective-stop confirmation, allow tighten-only stop changes, reconcile open positions before entries after restart, and preserve every existing ownership, funding, risk, idempotency, release and reconciliation gate.

Do not mark this workflow complete until the account-scoped Mechanics decision is the only authoritative source for that worker, provider polling is actor-owned, Live consumes the durable outbox safely, and exact-head CI is green. No real orders or deployment are authorized.


## Forex provider activity classification correction — UNTESTED

- Commit `cdcfe9c83d4b2f4c2852cccaf7c3d61a50a84240` changes Forex activity-bar ingestion to accept only provider-confirmed `trade` events. Quote/order-book (`book`) and mark-price (`mark_price`) updates no longer increment Forex timing bars.
- Updated worker regression coverage to assert that book and mark-price events leave the activity sequence unchanged, while unique provider trade events advance it; duplicate IDs and older timestamps remain rejected.
- This is a narrow event-classification safety correction. It does not connect Mechanics predictions to timing, promote edges, or authorize Live entries.
- No formatter, build, Rust test, MongoDB test, deploy or real order was run for this commit. It remains **UNTESTED**.
- Continue the current exact next step above: derive a typed timing prediction from the account-scoped Mechanics decision and matured directional outcome evidence, assign it to the worker's observed activity-bar sequence, and score it only on a later observed provider event. Keep Live entry authorization disabled.


## Worker lease heartbeat compile repair — UNTESTED

- The exact-master Qoin engine run `52160549528` for `2e8d72a427da88f10bdc01a1b6739d027a9762c0` failed while compiling the Rust test target. The downloaded job log reported mismatched closing delimiters in `instrument_workers.rs` around the nested worker lease-heartbeat spawn (lines 791–816 at that commit).
- Commit `eb5bf1632ea5478bc1433c780dbad6a58709518b` rewrites the heartbeat as one task owned by the `AbortOnDrop` guard, clones its worker identity before the async move, and removes the nested detached spawn. This addresses the logged delimiter error and prevents the heartbeat renewal loop from outliving its worker task.
- The correction is **UNTESTED** until the exact-head CI run completes. Latest observed run for this commit: `52166922798` (Qoin engine checks), queued at handoff update time. Do not infer success from queue state.


## Mechanics-to-adaptive-timing integration increment — UNTESTED

Current implementation commits on `master`:

- `66b0e64aa84376db9a668fafab3788b35ceb9b3f` and `1c0b5ee2c7e667320779bdf054d430060461cf53`: the account-scoped Mechanics learner now retains a bounded (800-entry) set of matured, edge-linked directional outcome evidence. It derives expected directional move from the median of prior matured outcomes, not from the normalized Mechanics score, and assigns chronological validation pass IDs in groups of ten matured outcomes. Calibration requires at least three matured outcomes in the requested direction and rejects duplicate, out-of-order, malformed or non-finite evidence.
- `b9b31c04ca8763f11fb9e6ff48d17dfacf2900b4`: the account-scoped Mechanics observe response now includes a timing prediction draft only when the current decision is ready, a causal label was queued, and prior matured directional calibration exists. The draft carries the actual Mechanics action, edge and relationship fingerprint, reference price, transaction cost, decision timestamp, label horizon, independent decision ID and chronological pass.
- `7425655ab99a789dc6c28d3bc69ead170bb4a601`, `8f591f28dfae6188e34dd79d8ce9b1eba7dc9ce2`, `e15daa913ad04624eb7747af6880f86e458deabc`, `203905fe25b7d0a4ad78b59e1433201eee7e8b66`: timing predictions are bound to an exact activity-bar timestamp and retain their Mechanics reference price and label horizon. The owning worker records a draft only for its exact owner/broker/account/instrument key and exact current bar. A later accepted provider trade/tick at or beyond the label horizon computes the observed return and matures the prediction; a same-bar or pre-horizon observation cannot score it.
- `ce45d8093fc5589360d8e60c477f9e99445ce441` and `0eae4b1402676988693b172632dd6ce2f9664b5b`: added tests for label-horizon maturity and the Mechanics-draft → exact worker → later provider trade outcome path. These tests are **UNTESTED** pending CI.
- `60dba0c1216b1bf6abcca54321989ac29631f2fc` and `d802da458d62dbff3f2edca651f381b0b31e7a0c`: Forex timing counts only provider-confirmed `trade` or explicit `tick` events. `book` and `mark_price` events are ignored. Canonical event validation now accepts the explicit `tick` event type. Volume-market activity still accepts only provider `trade` events and uses their actual positive size.

Important remaining boundaries:

- This increment does **not** complete provider volume-bar threshold aggregation; volume events are currently advanced per accepted trade event. A canonical provider-derived activity threshold and bounded accumulator remain to be implemented.
- Scanner consumption of timing hold/exit decisions and the durable outbox → single Live position lifecycle are not yet connected by this increment.
- No entry is authorized by this draft path. Existing risk, ownership, funding, capability, heartbeat, reconciliation and Live safety gates remain in force.
- No local formatter/build/test was run. All commits above remain **UNTESTED** until exact-head CI completes.
- The worker lease heartbeat syntax failure found in run `52160549528` was addressed in `eb5bf1632ea5478bc1433c780dbad6a58709518b`; that repair also remains **UNTESTED** until the current exact-head Rust workflow passes.


## Durable timing handoff, volume bars and Live entry gate — UNTESTED

- The worker now aggregates non-Forex provider `trade` sizes into bounded partial-volume state and closes an activity bar only when the canonical provider `minimum_quantity` threshold is reached. The partial accumulator and threshold are checkpointed; raw trade/quote payloads are not. Forex closes a tick-count bar only for unique provider `trade` or explicit `tick` events. Book and mark-price updates do not count.
- Timing predictions now retain edge ID, relationship fingerprint, Mechanics reference price, decision timestamp and label-due timestamp. Same-instrument prediction horizons cannot overlap, even when the relationship fingerprint changes. Legacy pending predictions without causal anchors are deterministically discarded without scoring.
- `adaptive_mechanics_api::observe` persists the typed Mechanics timing draft to `adaptive_timing_prediction_outbox` before worker delivery. The outbox is keyed by the deterministic decision ID and exact owner/broker/account/instrument scope. The worker drains only when its current activity-bar timestamp exactly equals the draft's decision timestamp; future drafts remain pending, stale drafts are rejected, and checkpoint replay acknowledges already-recorded predictions idempotently. Resolved outbox metadata expires after 30 days; pending records do not expire. `docs/MONGODB_WRITE_ALLOWLIST.md` now authorizes this bounded metadata collection.
- The worker stores expected move and transaction cost with matured timing outcomes and derives an empirical evidence score from independent out-of-sample net-edge improvement over the momentum baseline. `live_execution::dispatch_state_paced_order` now blocks every new non-reduce-only entry unless the exact owner worker has a fresh, validated, persistent timing pattern and the broker guarantees native protective stops with a stop request. Reduce-only exits bypass this entry gate.
- Added tests cover explicit Forex ticks vs quote/book events, partial-volume accumulation and threshold completion, Mechanics timing calibration and chronological passes, delayed outcome maturity, overlapping label rejection, legacy prediction migration, exact worker-bar handoff, and validated/fresh Live entry eligibility.
- These source changes are **UNTESTED**. No local Rust formatting, build, test, MongoDB integration test or broker sandbox test has been run. The latest exact-head workflows must pass before any item is marked verified.
- Timing-driven reduce-only exit generation and its durable instruction consumption through the existing shared Live position manager remain outstanding. The current increment does not create a second Live dispatcher and does not authorize exits from a separate execution path.


## Checkpoint/outbox schema hardening — UNTESTED

- Worker checkpoint schema is now version 2. Version-1 checkpoints are migrated in memory with serde defaults for the new provider activity threshold/partial-volume accumulator and timing anchors; unsupported future versions fail closed. The next worker checkpoint write persists version 2. A migration regression test was added.
- Mechanics timing draft schema is explicitly versioned. The outbox _id is a deterministic, length-prefixed composite of owner, broker, account, canonical instrument and Mechanics decision ID, preventing collisions when separate accounts observe the same instrument at the same timestamp.
- The outbox's resolved-time TTL index now uses a BSON Date field (not an integer timestamp), so the documented 30-day TTL is enforceable by MongoDB. Pending drafts have no resolution date and are not TTL-expired.
- These changes are UNTESTED until the exact-master Rust, MongoDB integration and quality workflows complete.


## Current master status — server-side adaptive timing integration and verified-cost gate (2026-12-27)

This section supersedes earlier HANDOFF notes that describe timing drafts as originating from `adaptive_mechanics_api::observe` or describe worker checkpoint schema 2/4. Those notes are historical.

### Implemented on master — UNTESTED

- **Server-side Mechanics feed:** the authoritative market-event handler now retains the exact active worker keys and receives a `ProviderActivityResult` from each worker. A timing draft is created only for workers whose provider event was accepted and actually closed an activity bar on that exact event. The result carries the completed bar sequence and close timestamp; the draft is rejected if the worker has advanced to a different sequence or timestamp.
- **Existing Mechanics prediction:** the draft is built from the existing server-side Mechanics decision, its actual score/direction, the matured-outcome calibration, and the persisted edge's exact model version, edge ID and relationship fingerprint. It is scoped separately to each owner/broker/account/canonical-instrument worker. The account-scoped observe API no longer writes a competing timing draft; this avoids a race between two directional prediction sources.
- **Edge identity:** edge observations now persist `model_version` and `relationship_fingerprint`. Edge IDs include the Mechanics model version, and old persisted edge states from a different model version are not reused. The account-scoped Mechanics API resolves and checks the exact persisted eligible edge observation before recording directional outcome evidence; it no longer fabricates a fallback edge ID.
- **Durable delivery:** `InstrumentWorkerSupervisor::persist_timing_prediction_draft` writes a schema-versioned MongoDB outbox record keyed by schema, full worker identity, model, edge generation and prediction ID. Indexes are initialized once per supervisor. The worker validates the outbox schema, exact worker scope, activity-bar sequence and timestamp; it persists its checkpoint before the outbox acknowledgement. Pending records remain retryable and duplicate delivery is idempotent.
- **Checkpoint/schema changes:** worker checkpoint schema is now **5**; versions 1–4 reset timing learning state before new evidence is accepted. Timing draft/outbox schema is now **3**. Old outbox drafts without the new verified-cost field are rejected rather than silently interpreted.
- **Edge-specific learning:** timing pattern evidence is isolated by relationship pattern, direction, Mechanics model version and edge generation. CUSUM now measures deterioration in net-edge advantage over the baseline, not raw negative net return. Directional validation and CUSUM are isolated by edge/direction/model.
- **Verified transaction-cost gate:** only samples with verified costs contribute to edge validation, confidence, CUSUM or entry eligibility. Live timing now combines the exact completed bar's spread, a fresh owner/broker/account/instrument provider commission schedule (normalized from two-leg taker-bps or account-currency per-lot-per-side terms), and direction-specific 95th-percentile slippage from at least five broker-reconciled fills. Compact commission and slippage evidence is cached by exact account/instrument/direction scope. Missing or stale components remain `transaction_cost_verified: false` and block new timing-authorized entries. Financing/funding and other holding-horizon costs are not modeled, so this is not a complete cost model for positions that incur them.
- **Live entry gate:** the existing shared Live dispatcher requires an exact persisted adaptive edge/model link, fresh validated timing evidence for that exact edge and direction, verified transaction costs, and the existing broker-confirmed protective-stop requirements. Reduce-only exits continue to bypass entry-only timing gates.
- **Persistence documentation:** `docs/MONGODB_WRITE_ALLOWLIST.md` now covers edge observations, worker timing checkpoints and the server-side timing outbox, including the verified-cost restriction.

### Tests added — UNTESTED

- Exact completed provider activity-bar sequence/timestamp returned by worker ingestion.
- Exact model and edge-generation isolation for timing entry eligibility.
- Baseline-relative CUSUM behavior and directional pattern isolation.
- Spread-only/unverified cost samples cannot validate an edge or authorize a Live entry.
- Provider commission normalization for two-leg basis-point and account-currency per-lot schedules; cached reconciled slippage evidence and exact observed-spread binding.
- Provider quote gate circuit opens after five consecutive failures and uses a 60-second cooldown; unsupported capabilities do not trip the circuit.
- Worker checkpoint migration through schema 5 and timing outbox schema validation; confirmed close clears the worker's open-trade timing link.
- Existing activity-bar, causal maturity, duplicate/out-of-order, checkpoint and Live entry-gate tests remain in place.

### Remaining integration blockers

1. **Complete cost coverage:** financing/funding, horizon-dependent fees and provider-specific non-commission charges still need verified account-scoped evidence where applicable. Current spread/commission/slippage verification must not be treated as a complete cost model for every holding horizon.
2. **Exit settlement edge cases:** multi-replica supervisor races, partial-close/rejected-order reconciliation, account disconnect recovery and notification of terminal close failure require integration tests and provider sandbox evidence. Unknown outcomes remain fail-closed and block new exposure.
3. **Scanner acceptance:** provider-wide quote pacing/circuit behavior needs multi-replica tests; account-scoped Exness/Alpaca catalogues and Binance product scopes need provider contract/sandbox verification and coverage API/UI acceptance.
4. **Full end-to-end proof:** provider catalogue → child worker → completed bar → Mechanics → timing outbox → validated entry/exit → shared Live close → broker reconciliation requires exact-master integration tests, restart recovery and multi-account isolation.

### CI and verification status

- The latest inspected master head for this increment is `76867f63c2c2fe6c0ad1119930202529a2861df1`. The preceding code-change head is `d7577dfc19f17b27d3c958aba333bb32ba4e658f`.
- The code-change head's Rust workspace, engine quality, container, React Native, engine checks, retired-reference, Axum/Drogon/MongoDB integration, broker integration and production smoke workflows were queued; the Live workspace workflow was cancelled when a later commit superseded it. The latest master docs-only head triggered retired-reference, React Native, engine checks and Live workspace workflows, all queued at the latest poll. No successful current-head workflow result was observed.
- The earlier `52160835461` run failed at the state-paced formatting check; its later Rust check, Clippy and test steps were skipped. It remains historical failure evidence, not proof for this increment.
- The repository connector does not provide a local shell/build environment or a way to run the Rust/MongoDB suites here. **No current-head formatting, cargo check, Clippy, workspace tests, MongoDB restart tests, multi-replica Scanner tests or Live safety tests are verified.** Do not label this increment complete until the exact master head's required workflows finish successfully.

## Poke integration execution log — 2026-12-28

Work is being implemented directly on `master`. This section records verified repository changes without treating route aliases or UI labels as acceptance of the complete Poke workflow.

### Changes committed

- `fae4a7f6cc2cf571d435841e41ed46830fd59330` — exposed Poke-named TypeScript aliases for the existing simulated paper ledger.
- `44d39e5f98d7ccadc759148718f2a79118466c71` — added authenticated Axum `/internal/poke` routes that reuse the existing paper-session and operating-cycle handlers.
- `1835437d862ce8496d8189fa55582ed08db079ef` — added Drogon `/api/v1/poke` proxies for session status, config, start, stop, history and runs.
- `53732ff6ef1aa9af96297ec319c3085bb049f6b3` — pointed the Poke TypeScript API functions at the Poke gateway routes and added config/start/stop methods.
- `d1fa6d5f539e3fd5ddec6dce180d88b4ba31d81f` — switched the web paper-session controls to the Poke API and changed the panel's product-facing title and start/stop labels.

### Verified from repository source

- Axum Poke routes reuse the existing owner-authenticated handlers; no new execution engine or broker order path was introduced.
- Drogon exposes matching Poke gateway routes.
- Web Poke controls import and call the Poke client functions.
- Existing paper execution contract continues to report `live_execution_enabled: false`.
- Existing MongoDB persistence remains in the `paper_sessions` and `operating_cycles` collections. No SQLite was introduced.

### Verification status

- GitHub Actions run `52345110553` (Broker integration verification), head `d1fa6d5f539e3fd5ddec6dce180d88b4ba31d81f`, was observed as **queued** at 2026-12-28T17:13:57Z. No pass/fail result is claimed.
- Source-level route/client string checks passed in the repository fetch used during this work. These are not substitutes for compilation or integration tests.
- No deployment or real-money order was performed.

### Remaining implementation work — not accepted as complete

1. Replace/remove historical Backtest user workflows while retaining internal deterministic replay and recovery tools.
2. Replace the bounded operating-cycle UX with durable Poke session lifecycle semantics, including pause/resume and restart recovery.
3. Connect Poke decisions to the existing instrument-worker pipeline and ensure per-user/per-instrument learner isolation.
4. Connect actual live provider events and existing scanner discovery/coverage to simulated execution, without using historical candles as live data.
5. Extend the simulated execution contract for full order lifecycle, partial fills, pending orders, stops, trailing stops, and reconciliation where supported by observed market data.
6. Implement edge outcome/timing evidence and versioned Poke-to-Live promotion eligibility without future leakage or replay-only validation.
7. Complete Poke UI, mobile and Tauri integration, and multi-user monitoring.
8. Add and run Poke/Live parity, recovery, ownership, learner-isolation and no-real-orders tests; record exact GitHub Actions job results here.

The Poke route and UI foundation is partial integration only. Do not describe Poke as fully connected or verified until the remaining work and CI evidence above are complete.

### Additional web integration

- `12d437811d84f439107fe4045e32380f035b026f` — removed the autonomous historical Backtest job state, polling, cancel/details panel and header trigger from the web App; the header action now starts Poke and displays the simulated-session status/stop control.
- A source check against the committed App.tsx found zero remaining references to the removed autonomous Backtest UI state/functions.
- The per-instrument historical Backtest research panel and replay-related modules remain in the app and are still outstanding for product-level removal/retention separation; they were not blindly renamed.

### New CI observations

After commit `12d437811d84f439107fe4045e32380f035b026f`, GitHub Actions created these master-head runs, all still queued/pending when checked:
- `52345237638` — Verify retired terminal references are absent.
- `52345237592` — Qoin production smoke verification.
- `52345237566` — Broker integration verification.
- `52345237542` — Qoin React Native.
- `52345237533` — Qoin engine checks.

No result is yet available for these runs.

### Poke pause/resume lifecycle

- `44d5fc88f475ad13109a0698503c86c904772a9d` — added backward-compatible persisted `paused` state to the simulated paper ledger; event processing is suppressed while paused and resumes against the same account state. Added a unit test for pause/resume behavior.
- `f69af0ca6049bdb87572db0606a9f042ab60a19b` — added persisted pause/resume state and phase semantics to the operating-cycle model. Added a unit test that verifies observations do not advance while paused and are preserved on resume.
- `fc4ba470a3abf1db6ab1568e10f4f412df114451` — added authenticated owner-scoped Axum pause/resume handlers that persist both cycle and simulated ledger.
- `3f9b8236d1cc091fe9227030c9c11a00fe565ab9` — registered Axum Poke pause/resume routes.
- `2d7f1f845cba99b3b64efd95ad6d3e01fc07f1be` — added Drogon pause/resume proxies.
- `69ccca004c7a649e7bd39d4dbd22bbbf0318c7ba` — added pause state to the TypeScript contracts and Poke pause/resume API methods.
- `d34bea40b14ef6ca55c597ddfc105050fe37dfeb` — added pause, resume and stop controls to the web Poke header panel.

Pause preserves the current account ledger and blocks new simulated event processing. Resume only resumes a previously paused cycle; it does not create or reset a session. Stop remains terminal for the current cycle. These operations do not call scanner stop APIs and do not stop shared market-data infrastructure.

### Mobile Poke controls

- `7b4a39869a706dcc5d9469bac46699ff239942c1` — added a Poke status/control panel to the React Native dashboard. It polls the authenticated Poke session and exposes start, pause, resume and stop actions through the shared `@qoin/core` client.
- Tauri desktop uses the shared web application bundle, so the web Poke header and panel are also its current desktop surface; no separate native desktop trading engine was added.

### Poke history durability and continuous sessions

- `f05f701b57d0bd69641f3a585fd82b50aedd97a9` — default Poke session cap is now zero (continuous until explicitly stopped); a positive cap remains optional and is not an edge lifetime. Added a test for a session remaining active after 24 hours.
- `9af8cf00493b1c4c804029e1272bc37d786f19e1` — enabled authenticated, owner-scoped Poke decision/trade history reads.
- `7377a0e813e9bd0de78d5eca84466059456cc137` — persist simulated decision and completed-trade records with insert-once Mongo upserts before advancing the Poke session checkpoint.
- `cc750c85f26e5ec12f51615717e5856a4c01e97b` — added unique owner/cycle/event indexes for decision and trade history.
- `e0ebd599da955384b3dbdde92c457c74aab688f4` — archive final simulated session snapshots to Mongo on session end.
- `da0051e4b6b48895a988a03c1574cd79aa4e97de` — enforce unique owner/cycle session archive records.
- `bbd1c715d61a47b4d078b66baf78ecf944bf09e8` — web Poke control center now displays persisted decisions and completed simulated trades.
- `5688c2fd1482ccf3db94e65b74c693923613f51d`, `c7579222322acfe64bbaf1e7fd501a61c20b54b5`, `706e3c8751cc488c4db9393c294ffa40ddbcc1b5`, `e868b316a64da1ab5651a34009846873e14484b5`, `d0914b017e949ff414a706647247ee41d5c47a55`, `46f092514ce163d47a48f30ed50e3f8f4e10b231`, `5c19212679f40be148b0bdb925dd88a95b66c00c`, `8a847eec5062e27759016e8d67d717736189fb6e`, `c335d583b9cab7dbd2e5a6cdfdb94e25a32c905a`, `cd6745ff5737e9096fe20354ac4e406be950580c` — removed the historical Backtest card action/modal, BacktestPanel web component, Backtest instrument route/mode, autonomous Backtest navigation/status polling, and saved Backtest research archive from the web product. Deterministic replay and the hidden internal Mechanics replay/history code were not deleted.
- `f511ef9148a4e736ee3a676bdceb28f960d7d5b4` and `50425917f510350c4d617ada2136ad491a155fc3` — mounted the Poke control center in the mobile Archive and desktop/Tauri Archive layouts.
- `088c6c23615116f72e2bc104bdcc2f4f5abbc584` — mobile Poke account configuration.
- `b4f180a504cce23073568746c9631cd88f808b81` — mobile Poke account equity/P&L and persisted trade-history summary.

### CI evidence as of this handoff update

- The initial web build exposed an unused Backtest helper import and stale operating-cycle client calls; those were corrected before the later UI refactor.
- Latest React web run observed: `52347508831` (head `bbd1c715`) was queued; no passing result is claimed.
- Latest React Native run observed: `52347653148` (head `b4f180a5`) was queued; no passing result is claimed.
- Latest Rust engine run observed: `52347653133` (head `b4f180a5`) was queued; no passing result is claimed.
- Netlify production deploy workflow is now gated to explicit `workflow_dispatch`; master-push deploy jobs observed on the newer workflow revision were skipped. No deployment was initiated.

### Remaining acceptance blockers

1. Poke still needs its own per-owner/per-instrument adaptive learner and edge lifecycle state, isolated from Live. Current read-only tick evaluation reads the existing adaptive runtime learner; it is not yet a Poke-owned learner.
2. Poke still needs to consume the actual instrument-worker output and the shared provider discovery/coverage lifecycle, rather than only mirroring the existing ingest signal into the simulated ledger.
3. The simulated broker must be expanded and verified for pending orders, partial fills, explicit rejects, latency, stop-loss/take-profit/trailing-stop behavior, and full reconciliation.
4. Poke-specific timing calibration, matured outcome scoring, and versioned Poke-to-Live promotion eligibility remain incomplete.
5. Complete multi-user ownership/fencing/recovery tests, Poke-vs-Live parity tests, frontend-to-Axum/Drogon tests, and explicit no-real-order CI proof remain outstanding.
6. Full repository-wide Android/Tauri/API/docs/config naming cleanup is not complete; the web Backtest product surface is removed, but legacy internal modules and some compatibility identifiers remain intentionally retained.

Do not mark Poke complete until the acceptance blockers above are implemented and the relevant GitHub Actions runs finish successfully.

### Backtest product retirement and Poke execution controls

- Web App no longer contains Backtest mode, card buttons, history modal, historical BacktestPanel, autonomous Backtest header workflow, saved Backtest archive panel or Backtest instrument route. Instrument cards now navigate to Poke controls; Mechanics no longer exposes the Backtest trigger or persistent Backtest pane.
- React Native dashboard now configures simulated account parameters, polls Poke session/history, displays account equity/P&L and protective levels, and supports start/pause/resume/stop.
- Tauri shares the web Poke control center. Poke control center is mounted in both desktop and mobile Archive workspaces.
- Public Drogon `/api/v1/backtest/*` routes have been removed. Axum historical session/autonomous-supervisor routes and module declarations have been retired. Internal deterministic replay routes and backend replay engine files remain for debugging/recovery/parity only.
- Retired frontend historical Backtest components, provider adapters, helper modules, tests and public API client functions have been removed. `QoinReplayFrame` and internal replay data contracts remain where needed by Mechanics/replay tooling.
- Poke simulated execution now accepts optional stop-loss, take-profit and trailing-stop basis-point settings. Stops are evaluated against later observed bid quotes; realized trades record the exact exit reason. Rust tests cover stop-loss, take-profit and trailing-stop exits.
- Mongo decision/trade history indexes are partial and owner/cycle/instrument/event scoped so legacy documents without Poke identity fields do not block startup or collide across instruments.
- `docs/POKE.md`, README, responsibilities, research guide and acceptance docs now describe Poke as the user-facing live-data simulation product and deterministic replay as internal-only.

### Current verification status

- Latest React web workflow observed: `52349513368` (head `88dbaf05`) queued.
- Latest Rust engine workflow observed: `52349513298` (head `88dbaf05`) queued.
- Latest React Native workflow observed: `52349513285` (head `88dbaf05`) queued.
- Latest Desktop workflow observed: `52349513204` (head `88dbaf05`) queued.
- Netlify production deploy workflow for the same head was completed with job conclusion **skipped** due to the explicit manual-dispatch gate. No deployment was initiated.
- No CI pass is claimed yet. The earlier React web run `52347508831` was cancelled before completion; the initial build errors were corrected, but the final refactor still needs a completed run.

### Remaining acceptance blockers

1. Poke still mirrors the existing ingest signal and does not yet own a separate adaptive learner from Live. Implement owner/instrument-scoped Poke relationship weights, edge lifecycle, timing distributions and matured outcomes, then route Poke simulated decisions through that learner.
2. Connect Poke directly to real provider discovery/coverage and instrument-worker lease/fencing/recovery. The existing instrument-worker actor still delegates to the shared state-paced ingestion engine and is documented as mock/demo-only; do not claim it is a completed Poke worker.
3. Add depth-aware partial fills, explicit simulated rejects, configurable execution latency, complete pending-order semantics and position reconciliation. Current Poke supports quote-based market entries/exits, fees/slippage and protective stops, but not all order lifecycle cases.
4. Implement versioned, evidence-backed Poke-to-Live promotion eligibility. Historical replay cannot validate an edge.
5. Add and run Poke/Live decision parity, no-real-order, restart recovery, multi-user isolation, fencing, outcome-maturity and full Axum/Drogon/frontend integration tests.
6. Continue repository-wide cleanup of stale internal docs/config identifiers where they are not needed for deterministic replay or backward-compatible database migration.

The user-facing Backtest product has been removed from the web/mobile/desktop UI and public gateway. Poke is not yet accepted as fully integrated until the adaptive learner/worker/order-lifecycle blockers above and their GitHub Actions evidence are complete.

### Poke-owned adaptive execution integration

- `PaperAccount` now owns a serialized adaptive schema, relationship learner, matured forward-outcome queue, edge lifecycle/history and latest adaptive decision for its exact owner/venue/symbol account.
- The live event ingestion path now supplies each matching Poke account with the same accepted live tick data but calls its own learner independently of the shared Live learner. It advances the Poke edge lifecycle and timing calibration, records causal forward decisions, and matures outcomes only when later prices become available.
- Poke simulated execution now consumes that account's Poke-owned adaptive decision. Missing or invalid Poke adaptive evidence is forced to neutral; the shared Live signal cannot be used as a Poke execution fallback.
- Poke decision history now includes the Poke adaptive decision. Account snapshots expose edge lifecycle status, latest adaptive action and matured outcome count. Web and React Native display this learning status.
- Startup restores active owner-scoped Poke session and operating-cycle documents from MongoDB before scanner startup, so an app/client disconnect or process restart does not require the client to reconnect before the server restores the session state.
- Mechanics no longer exposes historical replay controls, timeline, replay execution outcome or a Backtest chart mode. Deterministic replay remains backend/internal infrastructure.
- Added a Rust unit test for the production Poke fail-closed path when no independent adaptive decision exists. Existing ledger unit tests continue using their direct paper-ledger path.
- Latest implementation commit before this handoff update: `32c0bd15e68a117fa13c9ed480fc1cf3b1d0c3c8` (master).

### Verification at this checkpoint

- Latest GitHub Actions set observed for commit `6d4156f49714513e1462dee668cf1b94e9c5dc79`: web, mobile, desktop, Rust, gateway and integration workflows were queued/pending; Netlify deploy workflow was skipped by its manual-dispatch gate. This commit was followed by additional Poke documentation and HANDOFF updates, so those queued runs are not proof for the current HEAD.
- No local build/test command was run in this work session. No CI pass or deployment is claimed.
- The adaptive learner/event integration and Mongo startup recovery still need a completed Rust workspace and Axum/Drogon/Mongo integration run before acceptance.
- Earlier checkpoint, superseded by the 2026-12-28 Poke worker integration below: Poke then used shared ingestion without direct instrument-worker lease ownership.

### Final incremental checkpoint — compact evidence and current queue

- The per-event Poke decision history stores a compact adaptive evidence summary (instrument/schema identity, action/score, edge ID/status, evidence/warm-up readiness, matured outcome count and temporal eligibility/horizons) rather than serializing the full relationship matrix and attention tensors into every Mongo history row. The active session checkpoint retains the full latest learner state needed for restart recovery.
- Latest master commit: `067a93166b73d55b82886c115725ba8ba98a5e1e`.
- GitHub Actions triggered for this head: Rust workspace `52351637655`, Axum-Drogon-Mongo integration `52351637648`, live workspace `52351637698`, React Native `52351637807`, engine checks `52351637676`, vector quality `52351637656`, container `52351637750`, retired-reference check `52351637743`, and broker integration `52351637790`. All were queued/pending at the last poll; no test pass is asserted.


### Poke instrument-worker lease integration

- Added a dedicated virtual account namespace `poke:<cycle-id>` to the existing instrument-worker identity. It is separate from every funded broker account and scoped by owner, venue and instrument.
- Poke start/resume establishes one durable worker actor per configured venue/instrument. Worker actors use the existing MongoDB lease acquisition, fencing generation, periodic heartbeat renewal and compact checkpoint path.
- Startup recovery now reacquires worker leases for restored active or paused Poke sessions before market scanner startup.
- Accepted provider events route to the matching Poke worker. Only native trade/tick events advance tick-count timing; quotes are not represented as trades.
- Pause fences and releases only that Poke cycle's worker leases; resume reacquires them. Stop and session replacement also release only the matching cycle's worker set.
- Added tests for virtual worker identity isolation, serialization recovery, idempotent actor startup, stop behavior and rejection of real-account identities.
- These changes have not yet been validated by a passing GitHub Actions run. The simulated order engine still needs depth-aware partial fills and a complete persisted order-state ledger; parity/isolation still needs full multi-user Mongo/Axum integration evidence.


### Poke worker lease and simulated execution implementation — 2026-12-28

- Added a dedicated virtual account key `poke:<cycle-id>` to the existing owner/venue/instrument worker supervisor. It cannot alias funded provider accounts.
- Poke start and resume establish worker actors; restored active/unpaused sessions reacquire leases before scanner startup; pause fences/releases the worker set; stop and session replacement release only the matching Poke worker set.
- Existing Mongo worker lease renewal, fencing generations and compact checkpoint persistence are used. Accepted provider event fan-out now refreshes worker watermarks on two-sided book quotes without synthesizing activity bars; only provider trade/tick events advance tick-count bars.
- Added unit tests for worker idempotency/stop, virtual account identity isolation, serialization recovery and quote-heartbeat-versus-trade-bar semantics.
- Added a persisted Poke simulated-order lifecycle to account snapshots and decision history. Orders now record pending-market-data, partial-fill, filled, cancelled and rejected transitions, including order identity, timestamps, requested/filled/remaining quantity, average fill price, fees and reject reason.
- Buy fills are capped by observed ask depth; sells and protective exits are capped by observed bid depth. Remaining quantity stays pending across events. Partial entry fills aggregate into the position at weighted average price; partial exits reduce the position and allocate entry fees proportionally. Invalid depth is treated as zero liquidity.
- Web and mobile Poke panels expose latest order status and fill/remaining quantities. Added tests for pending cancellation, full fills and multi-event partial entry/exit fills.
- These code paths are committed directly to `master`; the current Actions queue has not yet produced a passing result for the final head. No local test/build or deployment is claimed.
- Remaining acceptance work: execute and fix the complete Rust workspace/Axum-Drogon-Mongo integration and React Native/web CI on the final head; verify real multi-user lease fencing/recovery and full Poke-versus-Live decision parity with provider-backed fixtures. Do not mark this complete based on unit-test source alone.


### Poke cross-replica fencing and atomic account checkpoints

- Worker handles retain their lease owner and fencing generation. Every Poke event, learner update and paper fill is gated on that exact lease still being active.
- Poke stop fences the matching owner/cycle lease documents in MongoDB across replicas. Heartbeats include the active-session fence; a fenced heartbeat stops its actor, and stale event commands are rejected.
- Healthy foreign lease ownership is treated as another replica's responsibility; stale lease ownership waits for expiry and reacquires. Resume can replace a stale local actor after its lease is fenced.
- Poke account checkpoints update only the exact `accounts.<venue::symbol>` subdocument, guarded by owner, active cycle ID and active status. Same-cycle pause/resume/stop metadata updates do not replace account state. New cycles replace the account set.
- Archives load the authoritative persisted session before snapshotting, and the Poke status endpoint reads MongoDB directly. This closes the stale-cache / last-writer-wins hole for concurrent instrument workers across replicas.
- These safeguards are code-level changes; multi-replica Mongo integration execution and final-head CI are still required before claiming verified parity/isolation.


### Poke pause semantics correction

- The earlier incremental notes saying that pause retained Poke worker heartbeats are superseded. Pause now persists the paused ledger state and fences/releases only that Poke cycle's instrument-worker leases; shared provider streams remain untouched.
- Resume reacquires the same cycle's owner/venue/virtual-account/instrument worker leases. The background reconciler restarts workers only for active, unpaused sessions. A paused session cannot continue learner observations or simulated fills on another replica.
- Stop remains terminal and fences/releases the same cycle's workers. Account state is retained through pause and archived from the authoritative MongoDB snapshot on stop.


### Poke lifecycle and order-ledger completion correction — 2026-12-28

The earlier statement that the simulated order engine still lacked depth-aware partial fills
and a persisted order-state ledger is superseded by the implementation below:

- Poke ingestion now uses the explicit virtual-account worker event path. Every event is
  accepted only by the local actor holding the current owner/venue/cycle/instrument lease;
  rejected, stale, mismatched or unaccepted events cannot enter Poke learning or execution.
- Worker heartbeat renewal and actor-side event handling both check the current fencing
  generation, active-session flag and paused-session flag. A lost lease stops the actor.
- Order IDs persist across pending quote waits, partial fills, restarts, cancellations and
  protective exits. Repeated partial fills update one order-history entry with cumulative
  fill quantity, weighted average price, fees and remaining quantity; same-timestamp signals
  have distinct IDs. The account exposes the bounded 100-order history to web and mobile.
- Protective exits cancel unfilled entry remainder, partial exits retain sub-step residual
  positions instead of silently dropping them, and engine risk/insufficient-cash rejections
  are recorded explicitly.
- Owner/instrument isolation tests now exercise separate user ledgers and independent
  instrument accounts. Worker tests exercise exact instrument event acceptance and lease
  lifecycle. Lifecycle control requests refresh persisted cycle generations and use a
  MongoDB owner-scoped lifecycle lease to serialize start/configure/pause/resume/stop across
  replicas. Paper metadata updates are conditional on the same cycle ID.
- These are implementation and test-source claims, not passing test claims. Full provider-
  backed Poke/Live parity, multi-replica Mongo/Axum integration, and final-head CI remain
  unverified until the queued workflows complete successfully. No deployment was started.


### Poke acceptance work added to Mongo integration workflow

- `.github/workflows/qoin-integration.yml` now starts two authenticated Poke owners on one MongoDB service with the same venue/instrument.
- It verifies each owner gets an independent `poke:<cycle-id>` instrument-worker lease, one accepted provider event advances both owner-scoped paper ledgers, and each snapshot reports live execution disabled.
- It pauses owner A and verifies only A's worker lease is fenced while B continues; resumes A and verifies a newer fencing generation; then stops both owners and checks both session/lease records are inactive.
- Simulated order lifecycle now includes stable per-order IDs, pending market-data and latency states, depth-capped partial fills, cumulative weighted average fill price/fees, cancellation, risk rejection, insufficient-cash rejection, expiry, and persisted order history. Missing or invalid quote depth is zero available liquidity rather than an assumed full fill.
- Configurable `execution_latency_ms` and `max_order_age_ms` are backward-compatible optional account settings with safe defaults. Tests cover latency, expiry, partial-fill recovery, and engine risk rejection.
- Added direct tests that a Poke order follows its own matching eligible adaptive decision rather than a conflicting shared Live signal, and that cross-instrument/venue decisions are rejected.
- Current final-head GitHub Actions have not yet completed; no CI pass or deployment is claimed.


### Per-instrument Poke activity timing

- Poke account configuration now accepts `activity_unit` (`ticks` or `volume`) per venue/instrument. Legacy configurations default to provider tick events.
- Volume mode requires an explicit finite positive `activity_threshold`; invalid/missing thresholds fail validation before session start. The exact unit and threshold are applied to the instrument actor and persisted in its worker checkpoint.
- Worker configuration is reconciled even when the local actor already exists; healthy foreign lease owners are not waited on synchronously, and the background reconciler retries after lease expiry.
- CI status remains pending/queued; no compile or integration pass is claimed from these source changes alone.


### Cross-replica Poke recovery and lifecycle fencing

- Background reconciliation now reloads authoritative `paper_sessions` and `operating_cycles` documents, not only local map entries. A replica that did not receive the original start request can discover active sessions and claim their instrument-worker leases after the prior lease expires.
- Same-generation reconciliation compares monotonic paper event counts, latest accepted event timestamps, and learner checkpoint timestamps. It preserves a locally newer active learner but adopts a newer persisted checkpoint/ledger on failover.
- Pause/stop lifecycle persistence writes the latest per-instrument learner checkpoints before worker fencing. Resume and pause transitions require the exact current cycle to remain active; a stale replica cannot resurrect a stopped or replaced cycle.
- New-cycle replacement is now a distinct persistence operation that can replace only an inactive generation. Ordinary pause/resume/stop updates cannot replace a different generation.
- The Mongo reconciler follows the lifecycle handlers' lock order to avoid applying a pre-transition query result after a concurrent start/pause/stop.


### Two-replica integration extension

- The Mongo integration workflow now starts two independent Axum processes against the same disposable MongoDB service. Replica B runs its own worker reconciler and has a distinct local actor map.
- One Poke session remains active across the workflow's Axum restarts. The test pauses it through replica A, resumes through replica B, verifies a new worker lease owner/fencing generation, posts a provider book event to B, checks the persisted Poke event count, and stops the session through B.
- The workflow still hard-disables live execution and checks Poke's `live_execution_enabled=false` state. CI must complete this workflow before cross-replica behavior is called verified.


### Poke decision provenance correction

- Production Poke signals are now built from the matching owner's eligible adaptive decision: Poke feature values, schema fingerprint, score, rationale, attended features and directional vector are persisted as Poke evidence.
- The shared Live signal contributes only hard spread-presence/width/freshness gates. Its directional action, low-magnitude/alignment rejection, feature values and vector are not copied into Poke. Missing, stale or too-wide spread still blocks the simulated order.
- Tests assert that a Poke BUY can proceed when the shared Live vector is directionally rejected, while a spread-stale rejection remains fail-closed.

## Poke / Live timing-scope isolation — 2026-12-28

- Commit `95d5c6a8eefabbfadf943d87cf3551a554c5a827` prevents the funded-account Mechanics timing learner from creating timing prediction drafts for virtual `poke:<cycle>` workers.
- Commit `f4128b3e2034abe922da8c30ca19443beb0faee1` makes the timing-outbox drain reject and resolve any pending Live timing drafts found under an exact Poke virtual-account scope. Poke provider activity events therefore cannot replay a funded-account prediction into the Poke worker checkpoint.
- Poke continues to use its own owner/session/instrument adaptive learner and edge lifecycle in `paper_session.rs`; this change is isolation hardening, not a claim that Poke activity-bar timing is promoted to Live.
- `docs/POKE.md` was corrected to describe the implemented depth-aware simulated order lifecycle and to retain only the remaining provider recovery, automatic Poke timing-prediction, end-to-end acceptance, and frontend/backend verification work.
- **UNTESTED:** no local Rust formatter, build, test, MongoDB integration run, or restart exercise was executed in this task. The workflow runs observed for commit `95d5c6a8` were queued; no workflow run was returned for `f4128b3e` when checked. Do not claim final-head CI green.

## Poke-owned activity-bar timing bridge — 2026-12-28

- `d744d93ce3a90337036d4fe5ab4be9ee7d478011` adds a Poke-session draft builder. It requires the Poke account's own validated edge, direction-specific matured calibration, exact pending directional sample, matching schema/instrument/venue, and a causal label horizon.
- `2299e13b9250eec37cced2476c75d33f096b9ebe` attaches that draft only to the matching Poke worker whose provider event completed the exact activity bar at the same timestamp. The draft is checkpointed directly to the virtual worker; it never passes through the funded-account Live timing outbox.
- `7b38d322e3fd80eeef434d9275b83e305e885e68` adds worker regression coverage for Poke-scoped prediction delivery, later-bar outcome scoring, and refusal to promote spread-only unverified transaction costs.
- `c1b44838d52c69a838658a77f3a0d41494d74d77` updates `docs/POKE.md` to reflect this implementation and the remaining acceptance boundary.
- Cost evidence is deliberately marked `transaction_cost_verified=false`. This permits research calibration but cannot authorize a Live entry. Do not change this flag until provider/account commissions, fees, spread and execution costs are sourced and reconciled.
- **UNVERIFIED:** the Rust workspace, formatting, clippy, worker tests, Axum/Drogon/MongoDB integration, multi-replica recovery and final-head Actions have not yet been observed passing for these commits. No deployment or real-money execution is claimed.

## Provider commission and slippage evidence — 2026-12-28

- `50eddb5f6456d64212c036c3136302472ef72592` adds the Binance USD-M account/symbol commission-rate lookup using the signed provider endpoint. The adapter normalizes the provider taker rate to two market-order legs in basis points and advertises this capability only for the adapter that implements it.
- `ec88f6a211a866db0d333e1d1f9c7b87b84c54aa` makes an account/instrument commission schedule a required Live provider-conformance capability. Providers without a verified schedule remain ineligible for Live conformance.
- `3ddf7c07250943f224bde43e78ec604951281bfb` adds a bounded owner/broker/account/instrument MongoDB cache for normalized provider commission schedules, including short-lived negative cache results.
- `a751e4d99d21067c316c6e719625a1bb198cc7c0` adds the provider commission component to Live timing cost estimates when the exact account-scoped adapter returns the supported normalized contract.
- `bb3b2937040a5f6d2fea8ef458bfadc19e2250b7` and `b582c582a91f14fc7c56252c26397a66c9957333` make the scanner risk normalizer accept both exact account-currency per-lot commission and normalized two-leg taker basis points, with regression coverage.
- `c82bb761894a34cb3a6046a71410a559d1ede79a` adds Live timing cost components from fresh spread, the exact account-scoped provider commission schedule, and historical direction-specific slippage derived from broker-reconciled fills.
- `f990148b3ac819c8072c2ea1756e6515d157040f` caches compact slippage evidence per owner/broker/account/instrument/direction. It uses at least five verified fills and a 95th-percentile estimate; missing evidence is negatively cached briefly rather than rescanned on every event.
- The Live timing cost flag is true only when both the provider commission schedule and reconciled slippage estimate are available; the current event supplies the spread component. Financing/funding and other holding-horizon costs are not modeled, so this is not a complete cost model for positions whose horizon incurs them.
- **UNVERIFIED:** Rust formatting/build/clippy/tests, broker sandbox calls and final-head Actions have not yet been observed passing for these changes. No real-money order was submitted.


## Daily-loss fail-closed entry / exit availability — 2026-12-28

- `adf49c5bd76f7eef6e6b43b1a23cde3a411218fc` and `8d5fc5a9109a55ace865e28f9fefbf4835481d9f` change both fixed-dimension and schema-native hard-risk exit evaluators: absent daily realized-loss evidence no longer returns an error after independent stop/time checks. A missing loss value therefore cannot suppress protective exits or the model-exit evaluation that follows a clear hard-risk check.
- `21b2e387cf10a972d05de81d4389257eb64a7140` removes the early return that previously skipped the fixed-dimension model exit when daily-loss evidence was unavailable. The event handler continues to leave daily loss as `None`, so new entries remain blocked by the existing entry gate.
- `6c2a6a6ca379c40dc523e0b226b8145ca248e1ea` updates regression assertions to exercise opposite-trigger and decay exits with missing daily-loss evidence.
- Daily-loss enforcement is still incomplete: a broker-confirmed, account-currency daily realized-loss denominator must be implemented before entries can be enabled. Missing evidence must remain an entry block.
- **UNVERIFIED:** Rust formatting, workspace tests, MongoDB integration and final-head CI have not yet been observed passing for this change.


## Live protective-stop confirmation — 2026-12-28

- `acaffe1db8408e7bfc8a60847a16fdb3d3851006` adds provider-snapshot-confirmed protective-stop modification in `backend/rust-axum/src/live_execution.rs`.
- The endpoint rejects a stop that does not strictly tighten the current broker-confirmed stop. It requires a fresh pre-change provider position snapshot, then performs a fresh post-acknowledgement inventory read and records `protection_confirmed` only when exact requested levels are visible and any prior stop is preserved or tightened.
- Unconfirmed provider acknowledgements remain `accepted_unconfirmed`, including on idempotent replay. They are not exposed as active protection.
- Added regression tests for buy/sell tightening direction, exact provider confirmation, stale snapshots, mismatched broker identity, and loss/widening of an existing stop.
- **NOT COMPLETE:** no confirmed-fill-to-worker association, durable position/edge registry, independent Live position supervisor, or Adaptive Timing-driven broker close dispatch has been implemented in this slice.
- **UNVERIFIED:** no local Rust formatting/build/test was run, and final-head GitHub Actions has not yet been observed passing.

## Timing checkpoint ordering and Live exit dispatch — 2026-12-28

- `52fcda08ad072de155734af13e6d052710e7aecb` persists the owning Poke account/learner checkpoint before delivering its timing prediction to the Poke instrument-worker checkpoint.
- `2bc4b47a250e7779dd0a87085df387f34f22a873` makes the worker's timing-exit decision fail closed when an open trade exists without a complete opening timing link and adaptive timing state.
- `331d7a02e473ebd155bf86dc24640769509b2e09` extracts the owner-scoped close path so the server-side supervisor reuses the manual close route's ownership, fresh-position, idempotency and provider-close checks. `ff37f221bb8c17dc90c7a26f4d14741a078c8818` preserves the existing manual-close idempotency fingerprint while binding internal timing closes to the expected instrument.
- `eba829eea092baffaede8b5f08fad25d2775e4da` adds the durable Live timing-exit instruction processor. It consumes the worker decision, persists the owner/broker/account/position instruction before dispatch, uses a stable idempotency key, and marks completion only after fresh provider inventory confirms the exact position is absent.
- `f92e51b439d1b9eee9e14faeb0263530fea2d137` reconciles accepted close orders and permits bounded retries with a new key only after terminal rejected/cancelled/expired provider status. Pending and unknown outcomes are not blindly resubmitted.
- `bf3e05570415a9721f7472b8d088f9f8ac5285b0` adds the persistent supervisor loop; `4faeb1a7aa89bc9de8a1d94fa62a6318a33e6414` starts it after confirmed Live position associations are restored; `78538d8bd75e3a5dedc65c241d72fe4f6a9c2669` requires a fresh exact position/instrument identity before dispatch and reconciliation.
- **Acceptance still outstanding:** multi-replica supervisor races, asynchronous rejection and partial-close reconciliation tests, MongoDB restart/recovery, exact final-head CI, broker sandbox verification and deployment. The close dispatcher is wired but is not yet fully verified.


## Confirmed-fill Adaptive Timing position association — 2026-12-28

The Live order reconciliation path now links an opening edge to a provider position only after durable broker execution reports have produced a non-zero `OrderLifecycle.filled_quantity` and the provider returns a fresh, account-scoped open-position inventory. Registration verifies report broker/account/order identity, the last cumulative fill quantity, the owner-scoped portfolio-risk approval carrying the Adaptive Mechanics relationship fingerprint, edge ID, model version and direction, and a unique unambiguous provider position matching instrument and side. A new association is withheld unless provider position quantity exactly equals confirmed fill quantity; an existing association can be refreshed from the provider's current quantity for subsequent partial-close observations. A missing protective stop, stale/mismatched inventory, multiple matching positions, missing approval or conflicting immutable edge identity does not create a guessed association.

MongoDB collection `live_position_timing_associations` uses a unique owner + broker + account + provider-position identity. Updates carry an atomic monotonic `association_fencing_generation` compare-and-increment fence and preserve immutable opening pattern/edge/model/order identity. The association stores provider position ID, instrument, side, actual provider quantity, confirmed protective stop, full provider position snapshot, observation timestamp and lifecycle status. The exact `InstrumentWorkerKey` is started through the database-backed supervisor (which restores its persisted worker checkpoint) and `OpenTradeTiming` is installed only from the durable association.

At Axum startup, before scanner startup, Qoin scans active and previously unverified associations, resolves and authorizes the exact owner-scoped account adapter, and requires a fresh provider inventory record matching provider position ID, instrument, side and confirmed stop. Missing or unavailable provider positions are marked `provider_position_unverified` and are not resurrected from MongoDB alone. Provider-unavailable recovery is deferred rather than fabricating a position.

Regression coverage added for exact provider identity, owner/account mismatch, instrument/side mismatch, stale snapshots, missing stops and zero quantity. Existing execution lifecycle tests cover partial fills, duplicate execution-report replay, rejected remainders and filled acknowledgements without reports. MongoDB concurrency/restart and live provider adapter integration tests have not yet been demonstrated passing. This association work does not implement the independent Live exit supervisor or automatic broker close dispatch; do not claim the full Adaptive Timing Live exit lifecycle is complete.


## Provider-native Live position correlation and Adaptive Timing exits — 2026-12-28

### Provider fill identity contract

`BrokerExecutionReport.provider_position_id` is an optional, serde-defaulted field. It is persisted in `broker_execution_events` and included in the immutable execution replay fingerprint. The opening association gate requires every durable execution report for the order to carry the same non-empty native position ID, and requires that exact ID to equal the ID in a fresh provider `open_positions` snapshot for the same owner-authorized broker account, instrument and side. A missing ID, differing IDs, ambiguous position inventory, stale snapshot or mismatch leaves the association unregistered. It does not infer a position from a receipt, order ID, execution/deal ID, client ID, ticker or symbol/side pair.

Provider adapter evidence reviewed:

- Exness copies only the explicit deal `position_id` field. It does not substitute the deal ID or operation ID. Missing `position_id` means no association.
- Alpaca fill activities expose order IDs but no position ID. Its order and position resources expose an asset UUID that is reused for later net-position lifecycles, so it is not a unique position-lifecycle identity. The adapter keeps `provider_position_id=None` and Adaptive Timing association pending.
- Binance USD-M `userTrades` does not expose a documented immutable position resource ID; `positionRisk` exposes symbol/position-side slots. The adapter now emits `None` for every fill rather than trusting an undocumented `positionId` extension or synthesizing the slot key. Adaptive Timing association remains pending for this provider.
- cTrader's native Order Details deals expose `positionId` and the adapter normalizes it, but cTrader Live submission remains disabled. IG's `/confirms/{dealReference}` exposes `dealId` for a single accepted opening deal and the adapter normalizes it, but IG Live submission and full order reconciliation remain disabled. Binance Spot and COIN-M execution capabilities remain disabled. These disabled paths cannot create Live associations.

### Durable worker and exit behavior

The server-side Live timing supervisor is started during Axum initialization, independently of scanner startup and client connectivity. Each pass re-authorizes the exact owner/account adapter, retrieves fresh provider position inventory, validates provider identity/instrument/side and the confirmed stop, and refreshes the durable association using its fencing generation. A fresh inventory proving the provider position absent marks the association closed externally; identity mismatches are quarantined instead of being mapped to another position.

The supervisor installs `OpenTradeTiming` from the durable provider-confirmed association and asks the exact owner/broker/account/instrument worker for the opening-edge exit decision. If the actor cannot be started or is fenced by another worker lease, it evaluates the durable worker checkpoint through `timing_exit_required_from_checkpoint`; missing/corrupt timing state or a stale checkpoint fails closed for risk reduction. This fallback is read-only and does not acquire or bypass a worker lease.

Exit instructions are keyed by owner + broker + account + provider position + opening edge. Their close idempotency key is a deterministic SHA-256 digest of the same identity. The supervisor calls the existing `close_live_position_for_owner` service boundary, which rechecks account ownership and active credentials, obtains fresh provider inventory and accounting inputs, reserves the existing position-operation ledger, and preserves provider close reconciliation. Accepted/uncertain instructions are reconciled from provider inventory and are not blindly resubmitted with a new key. Scanner failure and client disconnection are not prerequisites for this server-side loop; the close service does not apply new-entry kill switches to risk-reducing closes.

### Evidence and remaining verification

Implementation commits on `master` include:

- `cdfe97ff232222d50d0cc1e1587e2bcdf3be6940` — optional provider-native execution position identity, provider extraction and strict association correlation.
- `977d5eba1b8beb87c60dd18bcd36d4cd9db3c3b9` — durable worker-checkpoint exit evaluation when the actor/lease is unavailable.
- `c4c4545ac8aa361fbdcad74f9389bdd63f473c2f` — owner-authorized fresh-position reconciliation, association refresh and deterministic edge-scoped exit instructions.
- `9309290aacbca78fbabf1237dce85a98ff9b40bf` — Exness native-ID extraction tests and an ignored disposable-MongoDB test for unique identity, owner/account separation, fencing conflicts and restart reads.

The unit tests assert that all fills must carry the same explicit native position ID and that missing/mismatched IDs do not authorize association. The MongoDB integration test is ignored unless `QOIN_TEST_MONGODB_URI` points to a disposable MongoDB instance. These tests have not yet been demonstrated passing in CI. Provider-backed live integration, end-to-end partial-close settlement, replica takeover under actual concurrent workers, and provider stop-modification confirmation still require CI/provider integration evidence. Do not claim the complete Live lifecycle is verified until those tests pass. No provider evidence is fabricated.


### Follow-up: partial-position observation and retry fencing

The exit supervisor now records provider-observed quantity changes on the durable association without assigning an unverified cause. For an accepted close whose position remains open, it stores the fresh remaining provider quantity and marks whether a decrease was observed. It does not treat a quantity decrease alone as a settled fill or financial settlement. A new close attempt is created only after the prior close order reports a definitive rejection and the existing close-operation ledger reports `provider_rejected`; cancelled, expired, filled, partial or unresolved outcomes are not overlapped with another close. Retry idempotency keys are deterministic SHA-256 identities scoped by owner, broker, account, provider position, opening edge and retry ordinal. This deliberately favors reconciliation over duplicate or overlapping close requests.

Evidence commit: `43fd207b90c75abd0ae35f1866d236b6ba2f9d92`. The provider quantity-change metadata and retry gating have not yet passed the exact-commit CI run or a live provider partial-fill integration test.


The immutable execution replay fingerprint now also has a regression assertion proving that adding/removing `provider_position_id` changes the fingerprint (`89eb89a75772be0e9fadb02ca2791c0ae3d97d43`). This is code-level test coverage, not a claim that the test has passed CI.

## Scanner account catalogues and provider-wide market-data gates — 2026-12-28

- Account-scoped scanner discovery calls each selected account adapter's native `discover_instruments` method and persists the account catalogue before reconciling instrument children. Exness and Alpaca therefore use their authenticated account adapter catalogues; they are not incorrectly treated as public Binance-style catalogues.
- The account quote worker applies the shared MongoDB provider gate to catalogue discovery, batch quote refresh, stream subscription setup, instrument-spec lookups and per-instrument latest quotes. The public Binance snapshot path records its request outcome against the same shared quote-gate collection.
- Provider pacing defaults are Binance Spot/USD-M/COIN-M 250 ms, Alpaca 600 ms, OANDA 200 ms and Exness 1,100 ms. The gate serializes local requests and atomically schedules requests across API replicas.
- Five consecutive provider request failures open a provider circuit for 60 seconds. Successful provider responses reset the consecutive failure count. Explicitly unsupported adapter capabilities do not count as provider failures and do not open the circuit.
- **Acceptance still outstanding:** MongoDB multi-replica rate/circuit race tests, provider sandbox and real market-data contract tests for Exness/Alpaca/Binance product scopes, full scanner coverage API/UI verification, and exact final-head CI. These changes cover scanner catalogue/market-data calls, not every broker operation in the application.


## Native provider correlation and settled Live exit gate — 2026-12-28

Provider fill association is fail-closed. `BrokerExecutionReport.provider_position_id` is copied only from an explicit provider-native identifier on the execution record; it is never inferred from symbol, order ID, client ID, deal ID, or side. Every relevant fill must carry the same ID and a fresh owner-authorized position inventory row must expose that exact ID.

| Provider | Current evidence and association status |
| --- | --- |
| Exness | Deal execution has explicit `position_id`; association is supported only when all durable fills and fresh inventory agree. Missing IDs remain pending. |
| Binance USD-M | `userTrades` provides order/trade IDs, symbol and `positionSide`, but no documented immutable position resource ID; `positionRisk` is a symbol/position-side slot. Reports emit no provider position ID and association remains pending. |
| Alpaca | Fill activities expose order IDs, while order/position resources expose asset UUIDs and symbol-addressed net positions; they do not expose a unique position-lifecycle ID or a fill-linked position ID. | Unsupported for durable Adaptive Timing association. Adapter keeps `provider_position_id=None`; asset UUID is not promoted because it is reused across position lifecycles. |
| IG | `/confirms/{dealReference}` exposes the accepted opening `dealId`; adapter normalizes only one accepted `OPENED` deal and copies its exact native ID. Confirmation is transient (one-minute window), not durable history. | Native confirmation parsing is implemented, but late/restart recovery, `submit_order` and full order reconciliation remain disabled; no IG Live entry can currently create an association. |
| cTrader | Adapter queries native Order Details (2181/2182); returned deals expose `dealId`, `orderId`, `positionId`, filled volume and execution time. Normalized fills copy the exact `positionId` and validate account/order identity. | Native fill correlation is implemented and tested, but Qoin Live opening association remains unavailable because `submit_order` is explicitly unsupported. |
| Binance Spot | Spot balances are not position resources; no native position identity/inventory contract. Not eligible for Adaptive Timing position association. |
| Binance COIN-M | Account authorization and live trading remain unsupported/research-only. Not eligible for Live association. |

The Live timing supervisor now distinguishes provider inventory absence from financial completion. An absent position does not complete the instruction or close the association until the exact owner-scoped `broker_position_operations` record, reconciliation status, accounting status and embedded execution reconciliation all report `settled`. Otherwise it remains `reconciliation_required`.

Before dispatching another close, the supervisor checks for another close operation on the exact owner/broker/account/provider-position identity. Any prior operation not terminally `settled` or `rejected` blocks dispatch. Initial and retry idempotency keys use deterministic SHA-256 over owner, broker, account, provider position, opening edge and retry ordinal, stable across processes and restart.

The existing close reconciler remains responsible for provider order status, execution reports, provider quantity convergence, fill accounting and settlement ledgers. Position disappearance is not treated as a fill or settlement event. Quantity changes are provider observations until execution and settlement evidence reconcile them.

Unit tests cover the settled-operation gate, provider absence with pending accounting, and deterministic idempotency key stability. The MongoDB identity/fencing/restart test remains ignored unless `QOIN_TEST_MONGODB_URI` points to a disposable database and has not been demonstrated passing. Simultaneous supervisor contention, full MongoDB lifecycle/settlement tests and live provider partial-close tests remain unverified. No full lifecycle completion claim is made until those integration tests pass. Implementation evidence: `755fb46b34acb066a2d75559c5649e5be49690a0`.

## Poke/mobile acceptance wiring and build corrections — 2026-12-28

- Restored `backtest_sessions` and `autonomous_backtest_supervisor` as crate-root modules so their persisted recovery workers compile. Their retired user-facing HTTP routes remain retired; this does not re-enable the old historical Backtest UI.
- Poke signal construction now derives the documented positive/negative pressure vector from `AdaptiveMechanicsDecision.directional_contributions`; it no longer reads a nonexistent `decision_vector` field from that type. The Poke parity fixture includes positive and negative contributions and asserts the resulting pressure vector.
- React Native instrument-card Poke now opens the shared `PokeScreen` live-data workflow. The retired historical session/walk-forward/fee-sweep panel and its orphan replay opener were removed from Archive. The separate AppHeader autonomous-backtest action remains a distinct workflow.
- Fixed React Native Mechanics nullable-number narrowing, animation clock invocation, and nullable replay-decision guard.
- Fixed BSON account-document handling in the adaptive checkpoint field projection.
- **Verification pending:** Rust engine, Rust workspace, MongoDB integration, and React Native workflows were queued on the current master line when checked. No passing result or deployment is claimed until the exact latest master commit completes all required jobs.


### Additional lifecycle hardening — 2026-12-28

- The supervisor's provider-position-absent path now also checks the exact close-operation ledger. If the operation exists but is not fully settled or definitively rejected, the association remains active and the instruction remains `reconciliation_required`; the worker timing link is not cleared. Provider absence plus a settled close is classified `closed_by_timing`; absence without a close operation or after a definitive rejection is classified as an external close.
- A residual position can receive another timing close only when fresh inventory still shows that exact position and the preceding close operation has a settled execution/accounting record. Retry count remains bounded; unresolved or failed settlement does not create a new broker close.
- Position-close reconciliation now revisits incomplete/accounting-pending statuses instead of only dispatching/unknown/accepted states. This allows provider execution and settlement reconciliation to continue after a partial close or accounting failure.
- Added unit assertions for absent-position settlement gating, residual-close gating, deterministic retry identities, and the reconciliation status allowlist. The ignored MongoDB association test also races eight concurrent insertions against the unique owner/broker/account/provider-position index and requires exactly one winner.

Evidence commits: `6d26d0afa48adf0519631cad73d2d86d0088193a` (settlement-aware absent-position lifecycle), `18a5ffd80b54128d5ff9af6575adccbe20ebee68` (absent-position and residual-close assertions), `dfac1ea7caf4929a0693dcf8a842e53bf77b7f49` (revisit incomplete close accounting), `495dfc3d54e6094b399a0d36af533bd4cbb4377c` (concurrent association test). GitHub Actions for the exact latest source SHA are queued; no test pass is claimed. The MongoDB lifecycle test remains ignored unless the disposable integration URI is provided.


This earlier asset-UUID correlation attempt was superseded and reverted. Alpaca `asset_id` identifies the tradable asset/net-position slot and is reused when a later position is opened in the same asset; it is not a unique position-lifecycle ID. Qoin therefore does not copy it into `provider_position_id`. Alpaca fill activity carries `order_id` but no position ID, so Live timing association remains unsupported until the provider exposes a unique lifecycle position identity or equally strong fill-linked native evidence.

Evidence commit: `ea0aa4ba0c0f5d563e32381f7a409ca7c03eaa94`; native asset ID parser and position snapshot assertions: `613c263306cc56cd9af9f756bf8c41e85ad8ffc2`. These code tests remain subject to exact-head CI; no passing run is claimed.


The asset UUID correlation tests belong to the superseded implementation and do not establish Live position identity. Current adapter behavior emits `provider_position_id=None`; the shared association gate rejects that evidence. Exact-fill tests still require every confirmed report to carry the same explicit provider position ID. CI for the final repository head remains pending; no test pass is claimed.


### cTrader native deal correlation — 2026-12-28

The cTrader adapter now calls `ProtoOAOrderDetailsReq/Res` (payloads 2181/2182) for a specific numeric order ID and validates returned account and order identities. It normalizes only positive-volume FILLED/PARTIALLY_FILLED deals, preserving the provider's `dealId`, `orderId`, `positionId`, `filledVolume`, `executionTimestamp` and execution price. Position ID is copied directly from the native deal record. Volume is converted with the selected instrument's verified contract multiplier; cumulative quantities include earlier deals even when a later time window is requested. Missing/mismatched identity, account/order mismatch, invalid status, volume or price fails closed. Tests cover partial fills, cumulative quantity, time-window replay and mismatches.

The cTrader API defines a deal as carrying its unique `dealId` and source `positionId`; order details returns all deals created by the specified order. See [cTrader Open API Model Messages](https://help.ctrader.com/open-api/model-messages/) and [cTrader Open API Messages](https://help.ctrader.com/open-api/messages/). This does not enable cTrader Live entries: `submit_order` remains unsupported until attached protection, durable idempotency and full execution recovery are implemented. Code evidence: `8d1aa1cd0cff3dc0e035606d4795294b2370798d`, `20620cbeae83ed86ded07ddb336a72ac0dde8005`, and `34ddad8c9e7f158143f1d8edb70c4a096cff71ba`.


The cTrader adapter also advertises `execution_history=true` only after implementing the native order-details deal path. Its Live entry capability remains disabled; native fill history does not itself authorize Qoin Live opening associations. Capability evidence: `c6031e0bada99d2402d2a96a6218dfdf1e3f2861`.


### Replica dispatch and worker-loss integration coverage — 2026-12-28

The ignored disposable-MongoDB timing association integration test now also races two supervisor claims against one durable exit instruction and requires exactly one dispatch-lease winner, rejects duplicate instruction identity, simulates lease-expiry takeover by a recovery replica while preserving the original idempotency key, and reads the recovered instruction through a newly constructed MongoDB client. It also calls the durable checkpoint fallback without a worker actor or scanner lease; missing checkpoint timing state returns the fail-closed risk-reduction decision. These assertions are present in code but remain unverified until the MongoDB integration workflow runs with `QOIN_TEST_MONGODB_URI`. Evidence commit: `88d0540c99aad736c9f5b1b0978b7896df2f6ae3`.


### Provider support and lifecycle verification correction — 2026-12-28

The provider matrix is capability-gated, not a claim that every connected market-data adapter is Live execution-ready. Alpaca fill activities lack a unique position-lifecycle identity; its asset UUID is reused for the net-position slot, so the adapter emits `provider_position_id=None`. cTrader exposes a native `positionId` in order-detail deals, but its order submission remains disabled. IG's `/confirms/{dealReference}` exposes a native `dealId` for one accepted `OPENED` deal; Qoin validates the exact reference and single affected deal, but IG Live submission and full order reconciliation remain disabled. Binance Spot and Binance COIN-M explicitly disable execution. Binance USD-M `userTrades` has no documented immutable position resource ID corresponding to `positionRisk`; the adapter deliberately leaves `provider_position_id=None` and will not accept an undocumented field or derive identity from symbol/positionSide. Native report extraction exists for cTrader and IG confirmations, but only an adapter with enabled Live order submission, complete execution history and verified position inventory can create a Live association; currently that applies to none of those three adapters.

The timing close completion gate was strengthened: a close is settled only when the operation and reconciliation/accounting statuses are settled, the provider position quantity converged, at least one execution fill is recorded, and the durable settlement document is present. Partial fills, missing fill evidence, position mismatch and settlement-ledger failure cannot authorize a residual close. Code commits: `00132d1089df2abab3beb181521bf259bfd12ba5` (Binance USD-M identity fail-closed and strict settlement evidence) and `08017f8ee40bfdbd8568a56fcd44b217ff46c801` (MongoDB execution deduplication, concurrent supervisor lease, partial-close and settlement-failure fixtures).

The MongoDB integration test remains explicitly ignored unless `QOIN_TEST_MONGODB_URI` points to a disposable database. Its added scenarios exercise persisted unique execution identity, account isolation, partial-close/settlement-pending states, settled residual eligibility, duplicate exit IDs, two-replica dispatch contention, lease takeover and restart reads. These are MongoDB primitive/invariant tests, not a real broker sandbox lifecycle test. No passing integration or CI result is asserted here.


### IG native deal confirmation correlation — 2026-12-28

IG Labs documents `GET /confirms/{dealReference}` as returning `dealReference`, native `dealId`, `dealStatus`, opening/close status, direction, epic, size, execution level and transaction date. Qoin now requests that exact confirmation using the recorded deal reference and normalizes an execution report only when the response reference matches, the provider confirms `ACCEPTED` + `OPENED`, the date/size/level are valid, and any returned `affectedDeals` list contains exactly that one native deal ID. Missing IDs, rejected/unknown states, multiple affected deals or reference mismatch do not create a position association. IG's Live order submission and full order reconciliation remain disabled, so this is native identity extraction support, not a claim of IG Live readiness. Implementation and tests: `2db95e09f0ea88c4216d4d1d30fb327e3548a558`, hardened path validation: `24ce915dc6fa041d051db1dc63a6af84e5fae4ef`. Provider contract: [IG deal confirmation](https://labs.ig.com/reference/confirms-deal-reference.html).

Binance USD-M's official `userTrades` response fields include `orderId`, trade `id`, `symbol` and `positionSide`, but no immutable position ID. Its position inventory is symbol/position-side based. Qoin therefore deliberately emits no `provider_position_id` for USD-M fills. See [Binance USD-M Account Trade List](https://developers.binance.me/en/docs/catalog/core-trading-derivatives-trading-usd-m-futures/api/rest-api/trade).


### Alpaca position identity limitation — 2026-12-28

The attempted Alpaca `asset_id` correlation was deliberately reverted. Alpaca order and position resources expose an asset UUID, but that UUID identifies the tradable asset/net-position slot and is reused when a later position is opened in the same asset; it is not a unique position-lifecycle ID. Fill activities carry order IDs but no position ID. Using `asset_id` as the durable provider position ID would conflate separate position lifecycles and violate the association identity requirement. The adapter therefore retains the symbol-addressed position locator for ordinary inventory/close operations and sets normalized fill `provider_position_id=None`. Alpaca Adaptive Timing association remains pending/unsupported until the provider exposes a unique lifecycle position identity or an equally strong provider-native correlation contract. No ID is inferred from the ticker or order ID. Reversion evidence: `ca1768052dbd1872aa5ce37e675bcd4be620b4c7`.


### Replica and association fencing — 2026-12-28

The Live timing supervisor now uses a monotonic `dispatch_generation` in addition to the bounded dispatch lease. Every post-claim instruction write is filtered by the generation claimed by that replica; a late response from a previous replica cannot overwrite a successor's state after lease takeover. Association refresh, identity quarantine, absent-position closure and post-dispatch lifecycle transitions also compare-and-set the observed `association_fencing_generation` and increment it on successful transition. The MongoDB integration fixture races two replicas, expires and takes over the lease, verifies the stable idempotency key survives restart, and asserts an old generation cannot update the instruction. Evidence: `1f221fde5667d867584e36906abeba723740638f` (dispatch fencing), `16bb97457d8835088b4f8375be2cb56674b513bf` (stale replica integration assertion), and `68ef477a29343a1a790743b54e9d6e824aa695c8` (association lifecycle compare-and-set fencing).


IG confirmation is not durable history: the official `/confirms/{dealReference}` endpoint is intended for confirmations not received through streaming and is only available for a short window (IG documents a one-minute confirmation availability window). Therefore the adapter's one-deal parser can copy an explicit native `dealId` when the confirmation is still available, but it cannot independently recover a lost/late confirmation. The adapter does not advertise durable execution-history capability, and IG Live entry/order reconciliation remains disabled. See [IG confirms endpoint](https://labs.ig.com/reference/confirms-deal-reference.html) and [IG trade confirmation guide](https://labs.ig.com/trading-basics.html).

### Poke simulated execution completion coverage — 2026-12-29

- Added `complete_simulated_order_lifecycle_survives_restart_and_closes_position` in `paper_session.rs`. It drives a depth-limited partial entry, serializes/restores the authoritative session, completes the same entry order, drives a partial exit, serializes/restores again, completes the same exit order, and checks the final closed position, bounded unique order ledger, fees, realized P&L and paper-only execution flag.
- Added `poke_execution_uses_only_its_own_adaptive_decision`. A conflicting baseline BUY cannot override the Poke-owned SELL; a Poke-owned BUY executes even when the baseline says WAIT; and a missing Poke decision cannot fall back to a baseline SELL. The test asserts the simulated position and latest order remain unchanged when independent Poke evidence is absent.
- The existing `poke_matures_directional_outcomes_from_the_newest_book_midpoint` test covers causal outcome maturation from the newest observed midpoint and verifies the matured evidence reaches the Poke learner's directional-weight observation count.
- The React web and React Native Poke panels already call the authenticated shared Poke config/session/start/pause/resume/stop/history APIs, poll session snapshots, and render adaptive state and simulated order history. Tauri uses the shared web workspace.
- Commits: `edf6d5635dd9e37650daca32827dfa2b7b553354`, `02c194d34975802f3eda463b80f2e9d20528b791`, `c86677b23525d90288afc13c033ba5aa5cbc256e`, `9d7be9c4847315180ef0c42f31102cb0ad9ae6c6`, `cf7047e7fed96684aad411cd37e6819dd2fb1c0e`, `0de97c8c73f9ffc4e7ca16126871ff133c7b0127`, and `2f4da13c1dd797d31469b7977fd7468af1370618`.
- These are source-level test additions, not a passing verification claim. Per the instruction for this work, tests and CI were not run. Final acceptance still requires running the Rust Poke tests and Axum–Drogon–MongoDB integration workflow, plus web/mobile typecheck and integration jobs, against the final master head and recording their exact results.


## Engine-variable determinism baseline — 2026-12-30

- Commit `57a80ae8a42061fc686a0f18dd82af21e081fc4c` adds a deterministic hierarchical replay regression test. It replays the same twelve-event feeder sequence twice and once with a serialized learner checkpoint/restore halfway through; it compares every normalized feeder/mainstream/market snapshot, decisions, final learned weights, relationship accumulators and checkpoint bytes.
- The fixture matures feeder outcomes only on a strictly later event and retains missing observations as unavailable rather than neutral zero.
- **UNTESTED:** no terminal is available in this session and no workflow run was returned for this commit when checked. This is test source, not test output; it does not establish replay parity.
- Next exact step: make hierarchical feeder weights permit intentional zero values without epsilon substitution, validate per-mainstream weight distributions on restore, and add regression coverage. Then add the explicit previous-bar cross-variable dependency registry to the existing hierarchy (one pass, signed influence in [-1,1], bounded strength/weight in [0,1], no same-bar feedback), without creating another decision engine.


### Zero-weight semantics follow-up — UNTESTED

- Commit `4c9b20f7d305aed1a22306471ee0cb912950d141` removes epsilon substitution from hierarchical feeder-weight initialization and outcome updates. A declared zero prior remains zero; a mainstream with all-zero feeder weights remains explicitly unweighted instead of receiving invented influence.
- Checkpoint restore now validates each mainstream's feeder weights as either a normalized distribution (sum 1 within tolerance) or an intentional all-zero distribution. It rejects malformed partial distributions.
- Added `zero_prior_and_learned_weights_are_valid_and_remain_zero` regression coverage.
- **UNTESTED:** GitHub combined status returned no checks for the replay-test, handoff, or zero-weight commits. No Rust/web/mobile test output is available. Do not treat the source changes as passing.
- Exact next implementation step: extend the existing authoritative Adaptive Mechanics variable schema/state with a complete per-variable registry (provider feeder/source, normalized scale, update path, signed influence and independent [0,1] weight); then add causal previous-bar dependency candidates that become active only after strict held-out prediction-error improvement. Preserve the existing Adaptive Mechanics decision path—no parallel engine. Add deterministic replay/restart coverage for the newly persisted registry and dependency state.


## Adaptive Mechanics authoritative variable registry — 2026-12-30 — UNTESTED

- `b0a3c38c281c479cd50579501fe41251498b9ff5` adds persisted `AdaptiveVariableRegistryEntry` and `AdaptiveFeederRegistryEntry` state to the existing `AdaptiveRelationshipState`. Each discovered capability now has a stable key/source, a source-backed feeder entry, declared signed-unit measurement scale and normalization, explicit missing/invalid policies, update path, causal availability timestamp, optional (unset) staleness limit, cross-variable dependency list, signed influence, normalized variable weight and learning observation count.
- `3d254b0a7ecd1eca7e6520802856cf3b086c2e5d` separates equal-prior normalized variable weights from signed directional influence. The variable-weight group sums to one (or remains all-zero only when the schema has no coordinates); signed influence remains in [-1,1]. The decision path consumes the independent variable weight rather than conflating it with signed influence. Zero weights are preserved.
- `4dd6594b6b1fc86a8b3b32f7e14fd8538a3acc49` fixes registry migration ordering and validates that persisted per-variable observation counts cannot exceed the learner's completed observations.
- `e05726fadf007f5ae4e4330b93753afb42c6f1c4` adds Adaptive Mechanics replay tests: normal replay, identical replay and a midpoint checkpoint/restart compare complete window/decision traces and checkpoint bytes. Added explicit duplicate, out-of-order and non-finite feeder rejection assertions. Existing missing values remain `None`; stale observations remain quality/timestamp evidence and do not get rewritten as zero.
- Schema migration is deterministic and reconstructs legacy registry metadata from the canonical existing schema. Checkpoint restore rejects registry/schema mismatch, invalid normalized distributions, invalid signed influence and malformed feeder metadata.
- **Important current boundary:** the provider capability contract currently exposes one source per variable, not a complete provider-native list of all contributing feeders. The registry records exactly that verified source as one feeder; it does not invent additional feeders. Cross-variable dependency lists are currently empty. Per-variable weights currently use an explicit equal-weight prior; learned variable-weight adaptation and held-out cross-variable dependency promotion/deactivation are not yet implemented. The engine's existing pairwise correlation/attention matrix is not treated as proof that a predictive dependency has passed held-out validation.
- **UNTESTED:** no terminal/build/test runner was available. No Rust tests, formatting, clippy, web/mobile checks, MongoDB integration tests or GitHub Actions evidence have been observed for these commits. Do not infer success from source changes. No deployment or broker orders were performed.

### Exact next implementation step

Extend the existing provider capability discovery boundary to carry only provider-confirmed multiple feeder definitions per variable (stable feeder key, source, measurement scale, normalization and aggregation rule), then wire the actual provider extractors into those declared feeder slots. Preserve missing/stale/invalid provenance and normalize feeder weights within each variable's explicit aggregation group, including all-zero groups. Persist the complete registry under a compound `(owner, broker, account, instrument)` identity in the existing MongoDB learner-checkpoint path and add deterministic tenant-isolation/schema-migration tests. After the feeder registry is genuinely populated from provider-native evidence, implement previous-completed-bar dependency candidates with fixed chronological held-out folds, strict error improvement over the no-link baseline, deterministic tie-breaking and a documented deactivation threshold. Extend the Adaptive Mechanics replay fixture to compare candidate/active links, dependency weights and all variable/feeder outputs across normal, duplicate and midpoint-restart runs. Do not claim registry completeness until provider feeder inventory is exhaustive and verified.


### Registry versioning and learner-path enforcement — UNTESTED

- `f28d794475f5c19b74a2df3494e3a6345f3a3613` adds explicit registry checkpoint version 1. Checkpoints with no registry/version use a deterministic legacy v0-to-v1 reconstruction from the canonical discovered schema; non-empty registries with an unknown version are rejected.
- `9e2d7121e111372aa346bcd14bf00701d01918fa` validates the explicit migration version and adds legacy-checkpoint migration plus unknown-version/corrupt-weight assertions.
- `f7febc50983e9fd75d5535522d265e0991d66b14` enforces registry identity on tick, completed-window, decision-recording and outcome-maturation paths; a state cannot continue learning with a missing/mismatched registry.
- `23f5d06478a11716ad4bf462dff90dd09c327e00` rejects persisted signed-influence values that disagree with the directional learner coefficient vector.
- Existing `adaptive_mechanics_account_sessions` persistence in `adaptive_mechanics_api.rs` already scopes its unique checkpoint key by owner UID, broker ID, account ID, instrument ID, venue ID and schema fingerprint. Keep that exact tenant/account/instrument boundary; do not move these checkpoints to the instrument-only hierarchy collection.
- Exact latest code SHA at this handoff update: `23f5d06478a11716ad4bf462dff90dd09c327e00`. GitHub combined status and push workflow lookup returned no checks/runs for this SHA. All registry and replay changes remain **UNTESTED**.


## Provider-backed Adaptive Mechanics registry and causal dependency integration — 2026-12-30 — UNTESTED

- `26ffe20a8b91179dfb84162e6bf5ef579da02997` extends the persisted variable registry to multiple real feeder definitions per mainstream, with raw scale, affine normalization center/scale/polarity, per-variable weighted aggregation, per-feeder weights, source and update path. Unsupported `unavailable:` placeholder feeders are excluded from the authoritative registry.
- `652bb4fea868ba6746083b0c39c23f5490600372` removes epsilon priors from the provider feeder adapter. Zero prior influence remains zero.
- `1912009c2b0c5ef2d8cd6876ab2daeea1e392439` binds the account-scoped API registry to the server-derived canonical provider feeder schema and rejects client-supplied hierarchy definitions that differ. `abd1c744cd4f613d5481fbd0f47d7c435a0f8450` binds the state-paced path to the same feeder inventory.
- `ddea973d3883e1e4d17d6f2e0b46c7da0e12f439`, `68ae0a519b5ba9e6ad22c286a4feea72fb34aa62` and `d44b0ba6e51cce63f8cd5027e6471f87e9e60730` persist actual feeder observation counts and provenance from the same hierarchy snapshots used by the Adaptive Mechanics decision path.
- `97171619372b8183423041f5c05612282da84691`, `5257371b6ec09abbec5cb2f6e835bef489260145` and `403fefaf8b5b01da019a37bfab36ee008d84dfc5` add and enforce source-specific stale-age contracts. Missing, stale, invalid and unsupported statuses remain distinct; missing values are not converted to zero.
- `e6b831115a639b1c2eb74f019344f5f655d2a673`, `25685a5ed44f556362cc3c43fb6645db9b0dd981` and `5a4382b0d6fc4c5783ea7dedfe60ef555a22ca40` mirror outcome-trained hierarchy feeder weights and matured outcome counts into the Adaptive Mechanics registry in the account API and state-paced backtest paths. Feeder observation counts and matured outcome counts remain separate.
- `f5b480dafa9d8b69efd3bc262fa1e7950cc9861a` ensures a missing feeder aggregate stays missing instead of falling back to an unverified caller-supplied mainstream value. `c196baa307c2cbf0f02e1ae1c5c5aefdd9da42f1` filters variables without any verified provider feeder from the authoritative schema; `fa65b3c70709a26566e1f9f0ac3d0ab9877c324b` asserts that the public provider schemas contain no placeholder or disconnected variables.
- `daa57b99a85e354e6ad30f26919a5dc64d42646c`, `6164a7b50d59b80cfe8f08750b5932a3dbaab373`, `007d70cd86435a6b8a0ccf71d1abd2482ca61b43`, `9a63f36d028ada40887e53e00688a63b30121fc6` and `b816129f8312080a220d79b0150f8f8cb43207d0` add persisted ordered dependency candidates, previous-completed-bar-only samples, fixed chronological 75/25 train/held-out evaluation, a strict held-out MSE improvement requirement, normalized incoming dependency weights, signed fitted slope/intercept and deactivation after three consecutive failed validation passes. Active links contribute only to a present target and use the previous completed source/target values; same-bar and future values are not used.
- `6d3c04ca0d1353e7342e5a53ae7e17000bcb6484` extends deterministic replay to 64 completed windows with a midpoint checkpoint/restart and adds held-out dependency promotion coverage. `44bf411493507ba7edc10199415a5493c5b2beaf` adds deactivation coverage. `63613b01046776667f46101556c877cee00ec139` adds full provider-feeder replay including missing, stale and invalid inputs, hierarchy contributions/weights and midpoint restart. `507e8457432e73c4724bef9160c1011dd4b5c109` verifies that an all-missing completed bar advances chronology without creating zero-valued predictors.
- `dcb534cfea37da8544ce96e3be210ffe35ac17a0`, `6eab8c10c53f6ef812673e5479c6870c3229d409` and `e4daad4a20157110ad8bb81a8af31bf6287bc5c5` advance Adaptive Mechanics chronology on every completed bar, including all-missing bars; missing coordinates remain absent and cannot train a link.
- `42f4eae9fac22a43dd8062dd1cf5b56d4bd47b06` bumps the account-scoped Adaptive Mechanics persistence document schema to version 4 for the registry/dependency state. Legacy account checkpoint loading normalizes the previous schema before deterministic migration.
- Exact latest `master` SHA: `42f4eae9fac22a43dd8062dd1cf5b56d4bd47b06`.
- **UNTESTED:** no terminal was available. No local Rust formatting/build/test, MongoDB integration, web/mobile checks or current-head GitHub Actions result has been observed. Earlier workflow runs for `f5b480dafa9d8b69efd3bc262fa1e7950cc9861a` remained queued or were cancelled after subsequent pushes; those are not evidence for the current head. No deployment or broker orders were performed.

### Exact next unfinished task

Inspect the current-head GitHub Actions runs and logs when they start; fix any compiler, test, formatting, Rust workspace, Axum/Drogon/MongoDB integration or frontend/mobile failures without weakening tests or risk controls. Then add a MongoDB integration test proving registry, feeder weights, dependency candidates, active links, prior-bar values and migration isolation across two owners, two brokers, two accounts and two instruments using the existing `adaptive_mechanics_account_sessions` compound identity. Add an end-to-end scanner/live lifecycle test proving each completed provider bar is evaluated once, entry/hold/exit/heartbeat semantics remain intact, and exit decisions bypass entry-only readiness/cost gates. Verify the new provider feeder inventory against each supported provider adapter and reject any variable/feeder whose source mapping is not actually extracted. Do not mark complete until current-head CI is green and replay/persistence/lifecycle evidence is present.


### Live scanner integration continuation — 2026-12-30 — UNTESTED

- `6771e948fe878e580c592961b7af05a390d175a4`, `a0de2bfd152fec0ac65065b41d0f1a1a65f1b853`, `d094a08d453c6e991dfacdeae281bf7a7a5205c1` and `6dea5fd93daa2e512654ad8f9527c46d4194eeb8` bind the existing live `handlers::ingest` Adaptive Mechanics tick/window path to the canonical provider feeder registry, synchronize learned feeder weights from the exact hierarchy snapshot, record feeder provenance once at the completed-bar boundary, and fail closed on registry/weight/snapshot mismatch. Completed all-missing bars now advance causal chronology in API, replay, backtest and live handler paths.
- The live handler still persists its shared market-level `adaptive_mechanics_runtime_states` / `adaptive_tick_cache` by instrument+venue+schema, while the account API uses `adaptive_mechanics_account_sessions` keyed by owner+broker+account+instrument+venue+schema. This is **not yet compliant** with the requested per-owner/per-broker/per-account live learner isolation. Do not claim tenant isolation complete. Refactor the live handler to use the existing account-scoped session identity for each `InstrumentWorkerKey` and route each account's decision to its own scanner/execution opportunity; do not simply copy the shared learner checkpoint across owners.
- Latest exact `master` SHA at this handoff: `6dea5fd93daa2e512654ad8f9527c46d4194eeb8`.
- **UNTESTED:** no local terminal/build/test evidence; current-head GitHub Actions has not reported a completed run. No deployment or real broker order was performed.


### Checkpoint migration and live feeder state follow-through — 2026-12-30 — UNTESTED

- `ADAPTIVE_VARIABLE_REGISTRY_VERSION` is now **2**. `1fc6c3d5c62f4723dcd886c072d73149f33a0dbb` and `3ff3836dc80c52398051e8acf8ae634a73451de9` add backward-compatible defaults and a v1-to-v2 migration test for dependency intercepts and newly persisted feeder outcome/provenance fields. `35b6fc819f95fd45388e9a9873c4d1495b3885df` and `ff2898b8d1bd78165ad0f94e1a7207e53e3ee4cf` harden out-of-order and completed-bar timestamp invariants.
- `800e90633695e79f094a2b5a69ff8847f61b8d96` exposes matured outcome counts in provider hierarchy snapshots; `2d581bf40b36572b1a037537783b55fd1470f8d8` copies those counts and learned feeder weights into the Adaptive Mechanics registry used by live tick evaluation.
- `6771e948fe878e580c592961b7af05a390d175a4`, `a0de2bfd152fec0ac65065b41d0f1a1a65f1b853`, `d094a08d453c6e991dfacdeae281bf7a7a5205c1` and `6dea5fd93daa2e512654ad8f9527c46d4194eeb8` integrate the canonical feeder registry and learned weights into `handlers::ingest`, count provider feeder observations at completed-bar boundaries, and fail closed on mismatches. `09875a0e2646c441f66bf6c757b77c212d3585f8` centralizes the account-session Mongo filter and adds owner/broker/account/instrument/venue isolation coverage.
- Latest exact `master` SHA at this handoff: `2d581bf40b36572b1a037537783b55fd1470f8d8`.
- **UNTESTED:** no terminal, local compiler, formatter, Rust tests, MongoDB integration, web/mobile checks or completed current-head CI evidence. No deployment or broker orders.

### Exact next unfinished task

Refactor the live `handlers::ingest` shared `adaptive_mechanics_runtime_states` and `adaptive_tick_cache` path so the actual live learner checkpoint is keyed by `(owner_uid, broker_id, account_id, instrument_id, venue_id, schema_fingerprint)` for each active `InstrumentWorkerKey`, using the existing account-session persistence contract. Do not duplicate a shared learner checkpoint across owners. Produce per-account Adaptive Mechanics decisions and attach the matching account decision to that account's scanner opportunity/execution lifecycle while retaining shared provider market data only as immutable input. Add MongoDB multi-tenant integration tests and scanner/live lifecycle tests for exactly-once completed-bar evaluation, restart recovery, entry/hold/exit/heartbeat and exit bypass of entry-only gates. Then inspect current-head GitHub Actions logs, fix failures, and do not claim completion until green evidence exists.


## Adaptive Mechanics continuation — 2026-12-30 session reconciliation — UNTESTED

- Re-read this handoff and inspected the current `master` source at `backend/rust-axum/src/adaptive_mechanics.rs`, `backend/rust-axum/src/adaptive_mechanics_api.rs`, `backend/rust-axum/src/instrument_workers.rs` and `backend/rust-axum/src/handlers/mod.rs` before considering further edits.
- The latest observed `master` head is `945f275dd369765a2ff12084c2461403cb03f913`. The prior handoff's latest-code SHA `2d581bf40b36572b1a037537783b55fd1470f8d8` is stale. The latest commit only removes an unintended documentation file; it does not alter the Adaptive Mechanics engine source.
- The current engine source already contains registry schema version 2, provider-backed feeder definitions and provenance, separate normalized feeder/variable weights and signed influence, previous-completed-bar dependency candidates, chronological 75/25 held-out validation, strict improvement checks, three-failure deactivation, and deterministic normal/identical/midpoint-restart replay fixtures including missing, stale and invalid feeder cases. These are source-level observations, not test results.
- The current live `handlers::ingest` path still reads/writes the shared `adaptive_mechanics_runtime_states` and `adaptive_tick_cache` using instrument/venue/schema identity. It is not yet isolated by owner, broker, account and instrument. The account-scoped API and worker checkpoint structures do not by themselves make this shared live ingestion path tenant-isolated.
- GitHub Actions returned workflow run `50526126851` for head `945f275dd369765a2ff12084c2461403cb03f913`, completed successfully. That commit only removes `docs/ADAPTIVE_TEMPORAL_INTELLIGENCE.md`; this workflow result is not evidence that Rust engine, MongoDB, web or mobile tests passed for the current source.
- No terminal or local test runner was available in this session. No Rust formatting/build/test, MongoDB integration, web/mobile check, or runtime replay was performed. No source implementation commit was made in this session. Do not claim the requested work is complete.

### Exact next implementation task

Refactor the existing live `handlers::ingest` path so each active `InstrumentWorkerKey` loads, advances and persists the existing Adaptive Mechanics learner using the account-session identity `(owner_uid, broker_id, account_id, instrument_id, venue_id, schema_fingerprint)`. Keep shared provider market data immutable and shared only as input; never share mutable learner/cache state or copy a checkpoint between tenants. Ensure one deterministic completed-bar evaluation per account/instrument, exact-key decision routing to the matching scanner/execution lifecycle, and preserve entry/hold/exit/heartbeat semantics with exits never gated by entry-only readiness or cost checks. Add MongoDB two-owner/two-broker/two-account/two-instrument isolation and restart tests, plus scanner/live lifecycle tests. Extend deterministic replay comparisons to include full account-scoped registry, feeder provenance/weights, candidate/active dependencies and decisions. Run and inspect exact-head Rust, MongoDB, web and mobile CI evidence when terminal/CI execution is available; all unrun work remains **UNTESTED**.


## Adaptive Mechanics account-worker tick integration — 2026-12-30 — UNTESTED

- Verified master at baseline 2ffeb26dcce8fa343ee8ab00d9a1bb3f0ac23df5 and reread this handoff before editing.
- 01a31bd9df6aeac35765abc6d26ef1af8d808625 and 68d2fd56eb6d085a23f4cf43e0b98d5b594435c6 update AdaptiveMechanicsWorkerCheckpoint validation so a persisted decision timestamp can be validated against completed-window or point-in-time tick chronology.
- ff575d21d16d4da415b3f7004b1fbaaf1791f5f6 adds a live account-worker tick evaluation path in handlers::ingest. For every accepted live account worker, it requires the exact active worker lease, checks account worker / instrument / venue / hierarchy event identity, derives mainstream observations from that worker's account-scoped provider hierarchy snapshot, evaluates the existing Adaptive Mechanics tick evaluator before observing the tick, and persists the learner plus decision in that exact worker checkpoint. The event response and stream now include account_adaptive_decisions keyed by the exact live-account workflow ID.
- The existing engine is reused; no second engine was created. No broker order or deployment was performed.
- GitHub Actions runs were created for exact head ff575d21d16d4da415b3f7004b1fbaaf1791f5f6: Rust workspace run 52802356476, Axum-Drogon MongoDB integration 52802356472, React Native 52802356303, container build 52802356256, engine checks 52802356328, live workspace checks 52802356296, vector engine quality 52802356225, broker integration 52802356270, retired-reference check 52802356316, and production smoke workflow 52802356308. At inspection these were queued/pending; no job logs or passing results were available.
- UNTESTED: no terminal, formatter, compiler, Rust tests, MongoDB integration tests, web tests or mobile tests were executed in this session. Queued CI is not passing evidence.
- Important remaining gap: the older shared live path still uses adaptive_mechanics_runtime_states and adaptive_tick_cache keyed by instrument/venue/schema, and it still mutates shared instrument-level learner/edge state. The new per-account worker decision is persisted independently, but the shared mutable path has not yet been removed or fully converted to account-keyed state. Do not claim account-isolated ingestion complete.
- Exact next task: finish replacing the shared mutable live learner/cache path with per-worker account state while retaining immutable shared provider input; add account-keyed cache/checkpoint identity including venue and schema fingerprint, unique MongoDB indexes, optimistic concurrency/idempotent completed-bar processing and deterministic migration of legacy shared checkpoints without copying one tenant's learned state into another. Then connect each worker decision to the matching existing scanner/live lifecycle and prove entry/hold/exit/heartbeat plus exit bypass of entry-only gates. Add multi-owner/broker/account/instrument replay and MongoDB restart/concurrency tests; inspect the exact-head CI logs and fix failures without weakening safety checks.


### Account worker checkpoint regression coverage — UNTESTED

- ef010b7a254dd4497b8bd36e6bdfde68b8454d96 adds a Rust unit test that constructs a provider-derived Adaptive Mechanics schema, evaluates and observes one tick, validates the resulting account worker checkpoint, and verifies that changing owner, broker, account or instrument causes identity validation to fail.
- The test was added but not executed. A push-triggered workflow lookup for this commit returned no runs at the time of inspection; do not infer a pass.
- Next: eliminate the legacy shared live learner/cache mutation path and add MongoDB account-keyed checkpoint migration, concurrency, duplicate/out-of-order and restart tests before claiming isolation complete.


### Account decision delivery through the worker bus — UNTESTED

- e37ead248138219fd2365d8532c0d969dda20046 publishes each persisted account-scoped Adaptive Mechanics checkpoint decision as a WorkerSignal carrying the exact owner/broker/account/instrument key, workflow ID, schema fingerprint, decision timestamp and worker revision. The signal explicitly sets execution_authorized=false; it is a decision handoff, not order authorization.
- 8744f90ee9dd959d65e326958dada6f426631bb1 extends the account-checkpoint regression test to start an isolated worker, persist its checkpoint and assert that the worker bus emits the matching account identity and non-authorized decision.
- The Rust test remains UNTESTED. Workflow runs for the previous source commit were still queued or cancelled when inspected; no passing job logs are available. Re-run/inspect exact-head CI after the next source push.
- Remaining work is unchanged: remove or safely quarantine the shared mutable live learner/cache path, make checkpoint migration and completed-bar concurrency account-specific, and integrate worker decisions into the matching scanner/Live entry-hold-exit-heartbeat lifecycle without allowing entry-only gates to block exits.


### Worker checkpoint persistence schema correction — UNTESTED

- Source inspection found that worker-state migration and InstrumentWorkerState::default use schema version 6, while persist_worker_state still rejected every state except version 5. That would prevent the new account Adaptive Mechanics checkpoint from being durably saved.
- cda1468f629520e8ab34163e1489ff0078e06473 corrects the persistence guard to accept schema version 6.
- cebea03cabdbc3ed020cb77f9d7f2abae894dd98 updates the legacy migration regression assertion from version 5 to version 6.
- Exact-head CI runs for cebe a03cabdbc3ed020cb77f9d7f2abae894dd98 were queued/pending at inspection: Rust workspace 52803046857, Axum-Drogon MongoDB integration 52803047116, engine checks 52803047611, live workspace 52803046882, React Native 52803046927, container build 52803047002, broker integration 52803046995 and production smoke 52803046860. No passing logs available; all code and tests remain UNTESTED.
- Continue with account-keyed live cache/checkpoint migration and integration. Do not infer that the schema guard correction has passed CI.


### Account worker concurrency and schema identity hardening — UNTESTED

- b08212ae56117cced811a00b23803bc63fbeda7b requires the checkpoint's embedded schema instrument ID to match the worker instrument. The worker actor now rejects older decision timestamps, treats an identical same-timestamp checkpoint as an idempotent retry, and rejects conflicting writes for an already processed timestamp. This closes the stale-snapshot overwrite race at the actor boundary; Mongo persistence continues to use the worker's revision and fencing lease.
- 47b6782cd6f3234832a62516c3dc87443eb672c3 extends the worker regression test for embedded schema identity, exact duplicate retry, conflicting same-timestamp rewrite rejection and account-scoped worker-bus delivery.
- Exact-head push workflow lookup for 47b6782cd6f3234832a62516c3dc87443eb672c3 returned no runs at inspection. No test, build, formatter or integration evidence exists; all changes remain UNTESTED.
- Next unfinished task: account-isolate and migrate the remaining shared live adaptive runtime/cache and edge lifecycle, then connect per-account decisions to scanner/Live lifecycle. Multi-tenant MongoDB replay/restart/concurrency tests and full exact-head CI are still required.


### Missing-feeder decision checkpoint handling — UNTESTED

- 842ceb0f7bada0bd22290c5023e29884896f6cc8 removes an invalid assumption that every decision timestamp must be at or before the last learner observation. A valid WAIT/degraded decision can be produced for an all-missing or rate-limited tick even when no learner observation is accepted; its positive decision timestamp is still retained. Monotonicity and same-timestamp conflict protection remain enforced by the worker actor.
- 97e92e6bf7fc1fbe25c167b6affd974677e9a50e adds regression coverage for an all-missing tick decision checkpoint.
- No push workflow run was returned for exact source head 97e92e6bf7fc1fbe25c167b6affd974677e9a50e. The new tests remain UNTESTED.
- Remaining work: finish removal/quarantine of shared mutable instrument-level live learner/cache state, add deterministic MongoDB migration/replay and concurrency integration, and connect account decisions through the existing scanner/Live lifecycle.


## Direct mainstream nodes in the hierarchy — 2026-12-30 — UNTESTED

- Commit 77e003f5a86a60ffbe42e885a8f16506e27f4452 allows a mainstream schema node to have zero feeders while retaining the dynamic mainstream relationship dimensions.
- Commit a23d4f8ba8d0577391afa0f090c2baf5d9e4c1f1 routes canonical direct mainstream observations from the existing Adaptive Mechanics snapshot into the hierarchy. Feeder-backed mainstreams continue to be derived only from their actual feeder observations; direct-only mainstreams are no longer overwritten with missing values merely because they have no feeder family.
- DirectMainstreamMeasurement retains normalized value, quality, source, event time and availability time. Direct values are represented in [0,1]; their directional projection is kept separately in [-1,1]. Missing direct observations remain unavailable rather than becoming zero.
- Added a regression test for direct-only nodes, cross-mainstream pair participation, missing direct data and checkpoint restore. Test source is UNTESTED.
- No build, formatter, compiler, test suite or CI was run. No deployment or broker order was performed.
- This is one integration step, not completion of the requested network. Remaining implementation includes causal learned feeder-to-feeder interactions that affect feeder aggregation; outcome-trained mainstream-to-mainstream signed influence and independent normalized relationship weights that affect mainstream values (not merely descriptive same-bar correlation matrices); causal lagged relationship updates with held-out validation; direct observation schema/provenance coverage in every provider adapter; removal of synthetic unavailable feeder placeholders where the variable is genuinely direct-only; full account-scoped persistence and replay wiring; and complete Mechanics/scanner/Poke consumption.
- Exact next action: inspect the latest master versions of adaptive_vector_hierarchy.rs, provider_feeder_adapter.rs, adaptive_mechanics_api.rs and their callers. Implement a causal, previous-completed-bar feeder interaction learner within each mainstream, with separate signed influence and normalized learned weight; apply only previously learned interactions to the next eligible feeder aggregation, persist sufficient statistics/checkpoints, migrate deterministically and add regression tests. Then proceed to the mainstream relationship network using the same causal, outcome-validated principles. Do not run builds or tests.


### Direct-only variables and placeholder feeder removal — 2026-12-30 — UNTESTED

- Commit dc244521bac946fc8af8cb5b9537d3ec0dd88976 removes the provider adapter's synthetic unavailable-feeder fallback. A mainstream with no real provider feeder mapping now has an empty feeder family and is represented as a direct mainstream node. Actual missing observations for declared feeders remain represented by their real feeder identity and Missing/Stale/Invalid status.
- Updated the adapter regression assertion so an unsupported/direct-only mainstream is required to have no fabricated feeder.
- This depends on the direct-mainstream support recorded above: direct canonical Adaptive Mechanics observations now enter the hierarchy network with normalized value, quality, source and causal timestamps.
- All source and test changes in this section are UNTESTED. No local builds, tests, formatters or CI were run.
- The feeder interaction network and learned mainstream influence network are still not complete. Correlation matrices currently provide descriptive pair statistics; they must become causally trained, separately weighted and signed relationships that affect subsequent aggregation only after sufficient historical evidence and validation.
- Exact next implementation action: inspect all current callers and persisted checkpoint compatibility for HierarchicalVectorLearner. Add account-scoped, checkpointed causal feeder-to-feeder interaction state, trained only from prior completed observations and matured outcomes, with signed influence separated from normalized relationship weight. Use deterministic held-out validation and reject unsupported links. Apply validated prior-state interactions to the current feeder aggregation without same-bar feedback. Add deterministic replay, migration and missing/stale/invalid regression tests. Do not run builds or tests. Afterward implement the equivalent mainstream-to-mainstream network, including direct-only variables.


## Causal feeder and mainstream relationship networks — 2026-12-30 — UNTESTED

- 575078a143a32edddf85799b70b9f4b090b27ed8 adds directed feeder-to-feeder relationship candidates for every pair within each mainstream. Each relationship persists independent training statistics, held-out baseline/model SSE, signed influence, confidence, normalized incoming weight, lifecycle status and source/normalization provenance.
- 67a07154e9214478e62f8e08d53791329053abfb adds feeder relationship learning from matched matured edge outcomes. Deterministic edge-ID/time holdout keeps validation samples out of coefficient fitting. Links activate only after at least 16 training samples, 8 held-out samples and strict held-out MSE improvement over the no-link training-mean baseline. Active links are applied from the previous persisted state to a later bar, using an immutable same-bar feeder vector to prevent recursive feedback.
- 761a2691fd50cfe0f3e20c846042665ffabc560a adds the equivalent directed mainstream-to-mainstream relationship learner across every mainstream node, including direct-only variables. It uses separate signed influence, confidence, normalized incoming weights, held-out validation and candidate/active/rejected lifecycle.
- 6a2f3238db887e2bf290ed4dd93799ec08ff124a captures mainstream coordinates with the exact feeder vector attached to each edge decision and supplies both feature families to the matching matured outcome.
- 3a84f1aa3aa83aacea7637a37ae10154e9f175fb exposes persisted relationship states in hierarchy snapshots and validates relationship dimensions/weight normalization.
- 522ec5ae1cca7bb74a2072ee536e05a6f45e621e routes the interconnected direct-only and feeder-backed mainstream values into the existing Adaptive Mechanics observation pipeline.
- e33c2791e3eaf1c1860abfc4509144ed8a7fa0fe uses a stable edge-key/time holdout partition rather than timestamp modulo, avoiding time-boundary partition bias.
- 649b020cac04dfe661b008b614a0584361aaa5dd persists source provenance and normalization fingerprints with relationship states; schema migration preserves feeder links only when their source definitions and normalization fingerprints match.
- cecd5c3313ad7e5240e626077d57d16f04055aeb excludes held-out samples until the training minimum is reached and validates relationship provenance.
- 7432ff778d67791171ca3966bd6d67ee7ca672a3 refreshes response relationship lifecycle/evidence after outcome maturation while retaining the pre-maturity values for current-bar causality.
- 4ee99cb979ffcdbdf7cd08cafb7104ce97a49839 validates incoming relationship weight sums and resets legacy relationship maps lacking provenance to safe candidates.
- 6a8893541dcc74d8eb1e47ee141a9d12033fdbb feeds interconnected feeder coordinates into the unified cross-layer vector.
- 02481ac6243f03e0966f0590fb05e7a1e69f7a01 adds source tests for stale/invalid/missing feeder exclusion and duplicate completed-bar rejection.
- 1b1ad16a39bffa061f1c227eda47d0739a101b2f adds source tests for outcome-trained mainstream links, direct-only variable participation and relationship migration.

All source changes and test additions above are **UNTESTED**. No local build, formatter, compiler, test suite or CI was run. No deployment or real broker order was performed.

Next work: inspect the web and mobile Mechanics consumers and wire the persisted feeder/mainstream relationship state into the existing Mechanics visualizations without frontend-side recomputation or fabricated data. Then inspect the full scanner/Poke consumer path to confirm the same account-scoped, post-interconnection Adaptive Mechanics values are what each workflow actually consumes. Continue hardening migration, deterministic replay and account ownership; do not run builds or tests.


## Mechanics UI, account/Poke integration, outcome maturity and validation hardening — 2026-12-30 — UNTESTED

Current implementation head before this handoff update: 3503eab91ff1ece2e84f3457d7aa69fc11f54acf.

### Outcome-trained network hardening
- 4c3701190a32f4ecf2c8daa4a5c8f9f224891547 changes held-out prediction to use the fitted regression intercept. Relationship coefficients are now updated for application only when a held-out sample validates the candidate; training-only observations cannot silently change an active coefficient.
- d28c2f91395dbe5c996413d0bbc87b85c8b19266 moves candidate/active/rejected lifecycle decisions into prequential held-out scoring.
- 285835f0afc9fb9301d64e75fbc1afa274d34e7c applies relationship confidence independently to the signed influence and normalized relationship weight.
- ce31fdc26b17eba838bf634fdd3ca5d583af7f78 and 84c585d7b67482ff94cd6c508b74493ed2bca361 normalize relationship weights independently of confidence.
- 082528a9ba67909c2d169279cbf25ebc58184f65 hardens persisted relationship lifecycle, provenance, sample-count and incoming-weight validation.
- 820110ff0dc6bd6c4db00fc09e27a190c28aacba resets feeder weights, pending feeder features and relationships when a feeder normalization or source definition changes.
- 12a45f829e1376d4e8591928fa9ad13869bada9e makes pending hierarchical outcome retries idempotent across the feeder-only to feeder-plus-mainstream schema transition. 463346294ce631aed7fa1d14bad5e3acf5f3cd49 adds regression coverage.
- 3503eab91ff1ece2e84f3457d7aa69fc11f54acf strengthens tests to require actual validated directed relationship activation. Additional regression coverage includes replay across checkpoint restart, next-bar activation boundary, missing/stale/invalid feeder exclusion, direct-only mainstream nodes, migration and duplicate completed-bar rejection.

### Existing Adaptive Mechanics, account workers and Poke
- 5a13046a493d60e7f3082c303c5a38fe317638a8 routes connected mainstream values into account-scoped worker ticks; 4f519d5b774bd706b643b99fab41a557f7d65f35 does the same for completed windows.
- 3a27643c09a0e87491266f4926995c519c120f98 adds causal hierarchy-to-tick validation adapters; 2b2211349f76d7225fb440dc9d8ded1e4ae5e4b4 and f72baa9097c26068643432d502d21d273adbb8fd route the worker tick/window callers through them.
- 4a0750d2a73cbd27a20486de51c1f1df3e554707 and 73069aec2cf8fb4532dc57f8c3f13a6bdfab5840 attach account-scoped hierarchy snapshots and schema metadata to worker decision payloads.
- ce3a38dbce7252ac13a0142533f929da9266a081 queues both feeder and pre-cross-link mainstream features in each workflow checkpoint. 1f8239b7ddae038141c99adda7736f3ce5b1aca0 queues eligible account-worker decisions and matures their exact outcomes inside the corresponding account workflow. 7a4c0910e88b674dd634115c6bec38edceb49322 corrects the queue branch placement.
- 651707da38ccfdd3d29d56a9d4bdc69ed3b8199b retains per-workflow hierarchy snapshots. 3a27643c09a0e87491266f4926995c519c120f98 validates instrument, venue, event time and mainstream schema identity before conversion to Mechanics ticks.
- c8643c59ba2e5893fc7111fdad861c82a9692ae1 routes connected account-scoped values into AppHeader Poke; 79ee0bc51299101b10680d39da2d3d1830f04481 does so for instrument-card Poke; 13204de41f7fd35f6ac267b1c636d6f52cfc7f55 does so for scanner paper Poke.
- 4a4f094c4b1d5de16f6ed6a515864321eb7ea31f retains conservative aggregate event/availability provenance. 373527e80588b9c9126aee22d6174159e31e08ff and 10b3574ac1652bc27f0cd59e82e402a4fac50002 preserve direct-mainstream source and timestamps in decision observations. d5469d120a407e80241944472ebc3b647558b280 applies the same provenance to the global Mechanics snapshot path.
- ce3a38dbce7252ac13a0142533f929da9266a081 captures mainstream base values before cross-mainstream links for outcome training. The main network therefore does not train on its own already-adjusted output. Feeder links likewise train from base normalized feeder observations.

### Mechanics web/mobile consumers
- b7f6ffc0109d0e18ade59fabfae91d0d307d3594 renders learned feeder and mainstream relationships in web Mechanics, including signed influence, weight, confidence, sample counts and lifecycle status.
- b5582bf6359a9ba54cb1442959f4f3a935f13be0 displays the interconnected feeder value separately from its base normalized value and feeder weight.
- e7a8db89253d815759f9c009b28debba935e3333 connects mobile Mechanics graph edges to active learned relationship states; 1210f97adf886c955ec806addcc3a659d65c4c2d shows relationship evidence and feeder weights; 4f1f89aa803b808c34db2e9ac4d90ba2a13aed44 keeps the detail evidence inside the scrollable sheet.
- ac472e5ba65a281cab4102f29ba45387b71472e9 adds the persisted hierarchy to the shared Qoin decision type. 3b7ed2997f30d7ba0c1b704ef05dd211306d4e2c makes the type accept account-worker hierarchy envelopes. 895cf627fe8dc0f40849957df48106c2cf9fcf26 and 152e31f0818a5b1c421f98c07036eebdc8ea64c4 type the directed relationship indexes; 1fe54ac4f99ee0a360b38a7c5711613357da40cb and 41cfc6fc7cc292949b31c74c50da98e1cb47077 index the relationship maps by directed pair.

All changes and regression tests in this section are UNTESTED. No local build, compiler, formatter, test suite or CI was run. No deployment or real broker order was performed.

### Exact next implementation action
Inspect the latest master versions of handlers/mod.rs, provider_feeder_adapter.rs, the Poke session outcome sync functions, and adaptive_vector_hierarchy.rs. Verify every AppHeader Poke, instrument-card Poke, scanner-paper Poke, and live account worker decision consumes its own workflow's hierarchy snapshot and that every matured label is queued/matured exactly once under that workflow identity. Remove any remaining path that feeds a raw pre-hierarchy tick into a Poke/worker decision. Then inspect the legacy shared adaptive_mechanics_runtime_states / adaptive_tick_cache path and ensure it cannot overwrite or leak mutable account-specific learning into account workers. Preserve shared provider observations as immutable inputs only. Do not run builds or tests; mark all changes UNTESTED.


## Workflow-consumer inspection — 2026-12-30 — UNTESTED

- Static inspection of the latest handlers confirms the AppHeader Poke, instrument-card Poke and scanner-paper Poke call sites now pass their own workflow snapshot through adaptive_tick_with_hierarchy before PaperSession.observe_adaptive_tick. The adapter rejects mismatched instrument, venue, event timestamp or mainstream schema and rejects non-causal source timestamps.
- Account worker tick and completed-window decision functions also use the hierarchy adapters. Account hierarchy snapshots are attached to the corresponding account_adaptive_decisions payload.
- The provider workflow outcome queue now captures both available normalized feeder coordinates and pre-cross-link mainstream directional coordinates. It does not discard direct-only mainstream outcomes when the feeder map is empty. Account-worker edge labels are queued and matured under the matching account workflow identity; Poke workflows continue through their own session-specific outcome synchronization.
- Static inspection also confirms the legacy adaptive_mechanics_runtime_states collection and adaptive_tick_cache remain instrument/venue/schema scoped. They still feed the shared live state-paced decision/entry path. They are separate from the account worker and Poke hierarchy checkpoints, but the shared live execution session itself remains instrument-scoped rather than account-scoped. Do not describe account isolation of that legacy live execution path as complete.
- No builds, tests, compiler, formatter or CI were run. These are source inspections only; all code remains UNTESTED.

Exact next action: inspect how the shared live state-paced session selects its owner/broker/account and how the resulting market_mechanics_decision authorizes entries/exits. Replace any account execution use of the shared instrument-level adaptive learner with the exact authorized account worker decision and its account-scoped hierarchy checkpoint. Preserve shared provider observations as immutable input only. Ensure session ownership, account identity, risk, idempotency, exits and reconciliation remain fail-closed. Keep the generic shared market diagnostic non-authoritative if it cannot be made account-scoped. Continue directly on master and do not run builds or tests.


## Account-scoped live Mechanics decision records — 2026-12-30 — UNTESTED

- Commit `e3f4b8dff9f8ae867509a637aa0c116f366b8ad0` persists each accepted account worker's Adaptive Mechanics decision into `account_live_mechanics_decisions` using a deterministic identity composed of owner UID, broker ID, account ID, instrument ID and event timestamp.
- Each immutable decision record carries the exact venue, schema fingerprint and account hierarchy workflow ID, plus an explicit `execution_authorized=false` and `orders_authorized=false`. The existing worker checkpoint remains the mutable learning authority; the new collection is an immutable decision/outbox record and cannot be used to train another account.
- Duplicate event retries use the same record identity and `$setOnInsert`, so they do not rewrite an already persisted decision.
- No build, compiler, formatter, script, test or CI was run. This code is UNTESTED. No deployment or broker order was performed.

### Exact next implementation action

Trace the live execution coordinator and all consumers of `state_paced_decisions`, `account_live_mechanics_decisions`, and the Live session APIs. Add an owner-authenticated account execution decision resolver that requires the exact owner/broker/account/instrument tuple, active worker lease/fencing generation, matching schema fingerprint and event sequence, durable session ownership, and a persisted account decision with entry/exit lifecycle and risk/reconciliation gates. Replace the generic `live:{venue}:{symbol}` execution session with account-scoped sessions keyed by the full tuple, restoring only exact matching Mongo checkpoints. Shared `adaptive_mechanics_runtime_states` and `adaptive_tick_cache` must be diagnostic-only and must not authorize, veto, or mutate account execution. Preserve reduce-only exits and hard-risk handling on heartbeat loss, idempotent decision/order IDs, provider reconciliation and phone-disconnect continuity. Add multi-account/same-instrument regression coverage and wire the API/scanner/Poke/frontend consumers. Do not run builds, tests, compilers, scripts or CI.


## Live dispatch now resolves account-specific Mechanics — 2026-12-30 — UNTESTED

- `13d4177fd556a3f8aa83fc6fe2cb47974dbd3741` changes the live order boundary: new exposure now requires a fresh persisted `account_live_mechanics_decisions` record for the exact authenticated owner, broker, account, instrument and venue, with a matching account hierarchy workflow ID, schema fingerprint, BUY/SELL direction and ready evidence. The exact instrument-worker lease must still be owned at dispatch.
- The previous shared `market_signal_snapshots` Adaptive Mechanics edge lookup was removed from live entry authorization. A shared instrument-level adaptive signal can no longer supply the account's edge link, direction, relationship fingerprint or lifecycle evidence.
- The generic `state_paced_decisions` record remains required as fresh market-window provenance and is still checked for identity, instrument, venue and timestamp, but its shared directional action and size no longer decide the account order side or account risk size. Existing broker preflight, protective-stop, account authorization, aggregate portfolio risk, idempotency, reconciliation and account-specific timing gates remain in the dispatch path.
- Reduce-only orders retain the CLOSE validation path and bypass the account-entry Mechanics gate, preserving the independent exit route.
- `4a8baaa18a886dac0a48844e99a2ae8ef9d355f7` adds same-instrument, same-owner, different-account isolation regression coverage and verifies that a shared WAIT diagnostic cannot veto an independently validated account decision.
- `d4a8a81e651d2acca673343f3eb873dbb21f1711` strengthens the same-owner/multiple-account regression cases.
- All source and test changes remain UNTESTED. No build, compiler, formatter, script, test or CI was run. No deployment or real broker order was performed.

### Exact next implementation action

Complete the account-scoped entry lifecycle end-to-end. Trace how account-specific edge lifecycle and Adaptive Timing predictions are generated and checkpointed: the new dispatch link currently uses the immutable account decision record ID and schema fingerprint, so the owning worker must publish a matching account-local edge/timing pattern before entry can pass its timing gate. Replace any remaining generic state-paced session position ownership with full owner/broker/account/instrument session keys and account-scoped durable checkpoints. Ensure every Live start/resume/stop, scanner worker, Poke workflow and web/mobile decision consumer uses the same exact account identity and decision record; shared adaptive learner/cache state must remain diagnostic-only. Add multi-account Mongo restart/replay/lease-loss tests, preserve reduce-only exits and phone-disconnect continuity, and keep all changes UNTESTED without running builds/tests/scripts/CI.


## Account-scoped decision outbox wired to tick and completed-window workers — 2026-12-30 — UNTESTED

- `f30fbd460cca2e5bfc2626383116aed84b3f6ca3` wires immutable account decision persistence into both account worker Adaptive Mechanics entry points: per-event tick decisions and completed-window decisions. Each record uses the exact worker identity, canonical workflow ID, schema fingerprint and decision timestamp; retries remain insert-only.
- `9a7c1146f052d53153258692215d4ffb9badc9f3` aligns the multi-account regression fixtures with the canonical length-prefixed workflow identity generated by `adaptive_mechanics_workflow_id`.
- No tests or builds were run. These changes are UNTESTED.

### Exact next implementation action

Make the account worker own the full adaptive edge lifecycle and temporal learner, rather than passing a synthetic account decision ID into the existing timing eligibility gate. Reuse the existing `EdgeLifecycleState` transition function with the exact account worker's completed-window Adaptive Mechanics decision, relationship state, schema fingerprint and account-local outcome queue. Persist edge lifecycle and timing prediction/outcome state in the worker's existing fenced Mongo checkpoint. Route only the owning account's validated edge ID/fingerprint/direction into `timing_entry_eligible_for_pattern`; do not borrow the global `market_signal_snapshots` edge. Add restart/replay and two-account same-instrument tests. Then continue account-keying the state-paced session/position lifecycle and update scanner, Poke and web/mobile decision consumers. No builds, tests, compilers, scripts or CI.


## Worker lease fencing for account decision persistence — 2026-12-30 — UNTESTED

- `4ece7fe65ac0705db42e7bd0bec46c105db24a31` adds an explicit exact-key worker lease check to the completed-window Adaptive Mechanics decision helper, matching the per-tick helper. An expired or unowned worker cannot publish an account decision.
- No tests/builds/compilers/formatters/scripts/CI were run. The change is UNTESTED.

### Exact next action

Continue with per-account completed-window edge lifecycle. Add an optional `EdgeLifecycleState` to `AdaptiveMechanicsWorkerCheckpoint`, migrate and validate it against the exact worker key/schema, advance it only from a completed account-specific Adaptive Mechanics window and persist its real edge ID, relationship fingerprint, generation, direction and eligibility in the immutable account decision record. Then make live dispatch consume those real account-local lifecycle fields and match account-local Adaptive Timing patterns. Do not synthesize edge identity from an arbitrary decision timestamp. Keep generic shared learner/cache diagnostic-only, preserve reduce-only exits and exact leases, and add multi-account replay/restart tests without running any build/test/script/CI.


## Account-local completed-window edge lifecycle and timing isolation — 2026-12-30 — UNTESTED

- `a4e3fb2a8c0b6a1479de2fa9d4a4ddac573a5ff4` extends `AdaptiveMechanicsWorkerCheckpoint` with a serde-compatible optional `EdgeLifecycleState`; restore validation checks exact worker instrument, venue and schema identity.
- `e78dd7971fcf026c8c74292a1772889763f6ddeb` advances the existing edge lifecycle transition function from account-scoped completed-window Mechanics decisions and persists the real edge state/eligibility with the account decision. Tick records and completed-window records use separate deterministic IDs and source labels.
- `1baf3fe29469c9fa9bd2603a21778146ee56a19a` routes completed provider windows through each active funded-account worker's own hierarchy snapshot and Adaptive Mechanics checkpoint; it replaces the earlier tick-only account decision in the per-window decision map.
- `22def29e05819014cbd43fd8491c7588c66ecb13` corrects the completed-window decision record's timestamp to use the completed snapshot cutoff.
- `cd0bad2c06b3c018f2edd6ad5768cb9ab96da046` changes Live dispatch to require a real persisted account-local edge lifecycle in `DECISION_ELIGIBLE` state, matching the exact account decision, schema, instrument, venue, direction, generation and freshness. The shared market signal snapshot is not consulted for account edge authorization.
- `687839ae79b30d09bc5a59606c9606b52dee3716` removes the remaining path that attached the shared instrument learner's timing prediction to funded-account worker timing state. Account workers now fail closed until their own outcome-trained timing prediction exists.
- No builds, tests, compilers, formatters, scripts or CI were run. Every change above is UNTESTED.

### Exact next implementation action

Complete account-local outcome supervision and timing predictions. For each completed account Mechanics window, persist the account's own prequential directional prediction with exact edge ID, decision time, reference price and label horizon in the worker checkpoint. Mature it only from a later provider observation/bar for that exact owner/broker/account/instrument; update that worker's `AdaptiveRelationshipState.temporal_calibration` and `AdaptiveTimingState`, then persist account-local `TimingPredictionDraft`/outcome evidence using the real account edge ID and relationship fingerprint. Ensure no shared learner samples or edge outcomes enter that path. After account-local timing passes, finish account-keying the state-paced position/session lifecycle and wire account-specific decision/position state to scanner, Live API, Poke and web/mobile consumers. Add same-instrument multi-account restart/replay, label maturity, lease-loss and reduce-only-exit tests. Do not run builds/tests/scripts/CI.


## Account-local directional outcomes and timing draft path — 2026-12-30 — UNTESTED

- `7e68be004cbf55bde22181510d1d367fff11f968` extends the completed-window account worker to mature only its own pending directional labels from a later observed provider price and stage new forward-only directional predictions against the account-local edge ID. Edge terminal outcomes update that account's temporal calibration before checkpoint persistence.
- `7accd184fb8be25328130b8a30040704691cd318` retains the account decision value while constructing the decision payload and timing draft.
- `1a5613db51f1fce6e483d043f267ee214fff128f` updates the two-account regression fixtures to use the real length-prefixed workflow identity and persisted eligible edge lifecycle fields.
- The completed-window path now stages a timing draft only from the same account checkpoint's edge, directional outcome sample, calibration, provider activity-bar sequence, spread, commission and historical slippage evidence. It no longer uses the shared instrument learner to create account timing drafts.
- `369f0ae784b2a450d9a4455ea6f32a283bab3bb5` makes reduce-only order validation independent of the shared directional decision action; the generic state-paced record remains only fresh market-window provenance. Existing reduce-only timing bypass remains.
- All source and test changes remain UNTESTED. No builds, tests, compilers, formatters, scripts or CI were run.

### Exact next implementation action

Finish durable account-local timing outcome maturity and position/session identity. Trace the worker timing prediction outbox through its later-bar outcome maturation and ensure the exact account timing checkpoint receives only its own fills/price labels. Confirm the timing learner can validate a prediction whose edge ID came from that account's EdgeLifecycleState, and persist/restore that association under the full worker key. Then replace remaining generic `live:{venue}:{symbol}` state-paced session/position ownership with durable full-key account sessions (owner/broker/account/instrument), with lease fencing and recovery, and ensure account entry/exit decisions use the account session while generic market state is diagnostic only. Preserve independent reduce-only exits, hard-risk exits, risk checks, idempotency, reconciliation and phone-disconnect continuity. Wire scanner/Poke/API/frontend consumers and add same-instrument multi-account restart/replay tests. No builds/tests/scripts/CI.


## Account-scoped timing outbox and order idempotency — 2026-12-30 — UNTESTED

- `63fd1458a6f47a55c9044760029e1578107dd3ce` creates timing drafts from the exact account checkpoint's persisted edge, directional sample, calibration, completed activity-bar sequence, spread, provider commission and historical slippage. The shared instrument timing learner no longer supplies funded-account timing drafts.
- `fe52cd675ad07a421055ec87957fe51ab2f1bef1` requires fresh spread age and finite spread evidence before account directional labels or timing drafts are staged.
- `2665f508a04fc013fa95a5e40f4e089cadc32a47` adds a backend-owned account Mechanics decision ID to the live submission record; API clients cannot supply it.
- `321a7792d06e8ad27fd52071188702205ea89025` binds each new live order's client-order ID and idempotency lookup to the exact account Mechanics decision, allowing one owner to act on the same market decision independently through separate broker accounts without colliding on the shared market decision ID.
- These changes are UNTESTED. No builds/tests/compilers/formatters/scripts/CI were run.

### Exact next implementation action

Trace the actual order persistence and reconciliation consumers of `BrokerOrderSubmission` and verify the new `account_mechanics_decision_id` is stored and propagated through order intents, provider client IDs, fills, close/reduce-only operations, reconciliation and audit. Ensure unique indexes and all retries use the account-scoped decision identity while preserving the generic market decision as provenance. Then inspect the global `state_paced_sessions` and `state_paced_decisions` consumers: remove shared mutable session/position ownership from account execution by adding durable full-key owner/broker/account/instrument live session checkpoints, lease/fencing checks, account-specific entry/exit lifecycle and reconnect recovery. Keep generic market diagnostics non-authoritative. Finish scanner, Live API, Poke and web/mobile consumer wiring; add multi-account same-instrument idempotency/restart/reconciliation tests. Do not run builds/tests/scripts/CI.


## Account decision identity through durable order ledger — 2026-12-30 — UNTESTED

- `0a11d69ad27e2d3593ce596a003f3e77f06d969c` keeps the backend-resolved account Mechanics decision ID in the serialized order request so order recovery and reconciliation can restore it from MongoDB. The field is reset at the live dispatch boundary and resolved only from the authenticated owner/broker/account/instrument record.
- `72450a50ff91427b527da0586cdffb0593e8fd0e` ensures the account decision identity is server-derived, not client-trusted.
- Static inspection of `handlers::submit_live_order_for_owner` shows the complete `BrokerOrderSubmission` is BSON-serialized into the durable `orders.request`, and both order recovery and reconciliation deserialize that same request. The account decision identity therefore travels with the durable order intent without changing provider adapter payloads.
- The new client-order ID and idempotency lookup use the account decision ID for opening orders, while reduce-only orders retain their existing generic provenance/idempotency path.
- No builds, tests, compilers, formatters, scripts or CI were run. All changes are UNTESTED.

### Exact next implementation action

Inspect and update the order ledger's unique-index creation and every decision/audit/reconciliation query so opening-order idempotency is keyed by owner + broker + account + instrument + account Mechanics decision ID, not merely the account decision ID or shared market decision. Ensure audit records retain both generic market-window provenance and account decision/edge identity. Then implement full-key account live session/position checkpoints and eliminate shared `state_paced_sessions` ownership from execution, with durable recovery after phone disconnect and worker lease loss. Add regression coverage for two accounts on one instrument, concurrent retries, restart reconciliation and reduce-only exits. No builds/tests/scripts/CI.


## Shared state-paced decision removed from scanner and dispatch authority — 2026-12-30 — UNTESTED

- `ce94f32afaed1cba9eda6e9c3f0d20d30e643923` removes the scanner's global `state_paced_decisions` query. It now enumerates only completed-window, edge-eligible decisions from `account_live_mechanics_decisions` for the exact owner/broker/account and derives direction from that account's nested Adaptive Mechanics decision.
- `57822063c134de5f0a4146d901729b1c005b14cd` removes the shared state-paced decision lookup and latest-decision supersession check from `dispatch_state_paced_order`. Opening-order authorization is now based on the exact account decision record and its account-local eligible edge lifecycle, plus the exact worker lease and the existing provider/risk/timing gates. Reduce-only orders no longer require a shared learner decision record.
- `d924e7e0df4e16d0ac7b6cf007a02cec100b6b22` uses the Adaptive Mechanics window freshness horizon rather than the shared state-paced config for account decision freshness.
- `e5ecb76c6584452b235c14a6f075d7c114b31ae2` changes scanner entry sizing to the provider's exact minimum quantity until a persisted account-owned sizing policy is available, and removes the shared learner's protective stop from the account path. With no account-local protective stop plan, automated opening dispatch remains fail-closed; no shared stop is borrowed.
- `26a6eba3a650c82416cb8cfe086a5a98450671f1` carries account decision and edge identity into the durable portfolio-risk approval and execution audit payload.
- No builds, tests, compilers, formatters, scripts or CI were run. All changes are UNTESTED.

### Exact next implementation action

Add an account-owned risk plan to each account decision/worker checkpoint: derive quantity, protective stop and risk budget from that exact broker account's fresh balance/equity, instrument contract, quote, configured risk policy and account-local timing calibration. Keep the provider-guaranteed protective-stop gate and aggregate portfolio risk checks; do not borrow shared state-paced size/stop. Ensure scanner decisions use the exact account ID, edge ID and risk plan through dispatch. Then update API and web/mobile consumers to surface account decisions and edge/timing state, and audit every remaining reference to shared state-paced sessions/positions so none can authorize or veto account execution. Add same-owner multi-account order/idempotency/reconciliation tests and restart/lease-loss tests. Do not run builds/tests/scripts/CI.


## Scanner and dispatch no longer require shared market decisions — 2026-12-30 — UNTESTED

- `ce94f32afaed1cba9eda6e9c3f0d20d30e643923` changes the scanner to use the account decision record ID as the execution identity and removes the shared state-paced decision lookup. It no longer borrows shared decision direction, size or stop. Until account-owned risk sizing/stop inputs are available, it uses the provider minimum quantity and leaves the stop absent, so the existing provider-protection gate safely blocks new exposure.
- `57822063c134de5f0a4146d901729b1c005b14cd` plus `d924e7e0df4e16d0ac7b6cf007a02cec100b6b22` remove shared state-paced decision lookup, directional validation, supersession and freshness config from the live dispatch boundary. Entry authorization now requires the exact account decision record ID and edge lifecycle. Reduce-only exits do not need a shared decision record.
- `43bb39123f2f16536cb8d4ba0f39729fd255f70a` adds typed account decision envelopes to the shared frontend API.
- `6ab9a372af8a0f05480c5053c892a8b0e2400093` and `58570828731895a8842ad078c0aecba00f162e18` render account-specific Mechanics decisions and eligibility separately in web and mobile Mechanics.
- `7fa2ac1e4fb5fe02317c0c9b7b460ed22929dd23` attaches the account decision map directly to the streamed Mechanics decision payload so existing clients receive it with the decision snapshot.
- These changes are UNTESTED; no builds, tests, compilers, formatters, scripts or CI were run.

### Exact next implementation action

Finish account-owned risk planning so scanner entries can pass protective-stop and quantity gates without using shared state-paced size/stop. Build the risk plan from the exact broker account's verified equity/balance, fresh quote, instrument contract, owner/account policy and account-local temporal calibration, persist it with the account decision, and validate it again at dispatch. Then inspect all remaining account execution consumers, especially Live session start/resume, scanner lease lifecycle, account Poke/paper separation, order audit and reconciliation. Add durable account live session checkpoints keyed by owner/broker/account/instrument and ensure phone disconnect/restart continues only those authorized sessions. Add same-owner same-instrument multi-account, idempotency, risk and reconciliation tests. Do not run builds/tests/scripts/CI.


## Account-only scanner and Mechanics consumer wiring — 2026-12-30 — UNTESTED

- `7dbb31b8d6f216d72968169c78f92e030c68830b` renames the scanner coordinator to `dispatch_account_mechanics_decisions_for_owner`, reflecting its new account-decision-only input.
- `da1cc5fa77f11c45ee0e2ab820beac2a1be81133` adds explicit owner/broker/account/instrument identity to the account decision objects in the streamed Mechanics map.
- `43bb39123f2f16536cb8d4ba0f39729fd255f70a` types account-scoped decision envelopes in the shared frontend API.
- `6ab9a372af8a0f05480c5053c892a8b0e2400093` and `58570828731895a8842ad078c0aecba00f162e18` render account-specific action, score, edge lifecycle and eligibility in web/mobile Mechanics.
- `7fa2ac1e4fb5fe02317c0c9b7b460ed22929dd23` attaches the map to the decision object consumed by both clients.
- No builds, tests, compilers, formatters, scripts or CI were run. Changes remain UNTESTED.

### Exact next implementation action

Resolve the account-owned protective-stop and sizing policy, then continue the full account session/position lifecycle. The current scanner intentionally refuses to submit new exposure without an account-local protective stop; do not reintroduce a shared state-paced stop or size to bypass this. Build and persist a validated risk plan from account equity/balance, quote, instrument contract, account policy and account timing calibration, and revalidate it at dispatch. Then remove any remaining global state-paced session/position ownership from the Live coordinator and route all live entry/exit/worker/lease recovery through full owner/broker/account/instrument state. Keep shared provider observations immutable and generic market diagnostics non-authoritative. Add same-owner same-instrument multi-account order/risk/restart/reconciliation tests. No builds/tests/scripts/CI.


## Account execution audit and REST decision lookup — 2026-12-30 — UNTESTED

- c1ab1221de3761c7296a1934365c5134bdb0c92e writes execution attempts to the exact account_live_mechanics_decisions record when no legacy shared market-decision record exists, retaining broker/account, fills, fees, status and account edge metadata.
- 6e7abcd84f5f9cba1f9715f42b8b4e16e4dc5a2b exposes the immutable account decision record ID in the streamed account decision map.
- 672b2e54585cbc7f3c2b62f200e14cb4fd82655e lets the owner-scoped execution-attempt API read either legacy market diagnostic records or exact account Mechanics decision records.
- 6557473f03b0fbde69956fc6f0a0f913a8d427fe adds a REST lookup of the owner's latest account decisions per instrument/venue and marks the shared state-paced response as shared_market_diagnostic with live_decision_authority=false.
- 47ad59f90bdfa0858fcbcf1fe8e801c2b915d5e2 retains the venue before consuming the shared diagnostic document; 39bf139f108d532f40514a286a5d2754f88146cd marks the streamed global diagnostic similarly non-authoritative.
- No builds/tests/compilers/formatters/scripts/CI were run. All changes remain UNTESTED.

### Exact next implementation action

Review the account decision ID and execution-attempt API contract end-to-end: ensure scanner dispatch passes the exact record ID, BrokerOrderSubmission serializes it, the order ledger preserves it, reconciliation deserializes it, the account decision record receives the execution attempt, and the Mechanics UI fetches that account record's attempts. Add owner/broker/account/instrument identity to every execution attempt and audit record. Then implement account-owned risk plans and complete durable account live session/position recovery, including phone disconnect and lease fencing. Keep the shared market decision/position/session data diagnostic-only. Do not run builds/tests/scripts/CI.


## Execution-attempt persistence and Mechanics visibility — 2026-12-30 — UNTESTED

- `c1ab1221de3761c7296a1934365c5134bdb0c92e` routes attempts to account decision records when no shared market decision exists; `9ca0cebaeb2649c50e2b81442deeea438058a423` and `9869f446c3d29723dd2d8ea35c27c9538269a0d9` add instrument/account-decision identity to every attempt, resolving instrument from the exact account decision or legacy market record.
- `672b2e54585cbc7f3c2b62f200e14cb4fd82655e` adds owner-scoped retrieval from account decision records.
- `c9a065db1df0edb3082abb3c7a86f17236b16835` returns owner, broker, account, instrument, account decision ID and edge identity in execution-attempt API responses.
- `872c0061e5851fcb014cd07e6c03a17e7a8a2ca3` types those account and edge identity fields in the shared frontend API.
- The web Mechanics component now polls account-specific execution-attempt IDs and displays the matching attempt status. No builds/tests/compilers/formatters/scripts/CI were run; changes remain UNTESTED.

### Exact next implementation action

Complete the durable account risk plan and full session/position ownership. Ensure every new opening order is paired with account-specific fresh quote, account snapshot, equity-based risk budget, native protective stop, instrument contract sizing and account-local timing evidence, and that the dispatch boundary recomputes/validates this plan rather than trusting client data. Then audit Live session APIs, worker lease recovery, scanner Poke, AppHeader Poke, paper session and order reconciliation to ensure no shared state-paced session/position can authorize or veto an account. Add multi-account same-instrument risk, order idempotency, execution-attempt replay, restart and phone-disconnect regression tests. No builds/tests/scripts/CI.


## Account decision execution attempts surfaced in both clients — 2026-12-30 — UNTESTED

- `c9a065db1df0edb3082abb3c7a86f17236b16835` and `872c0061e5851fcb014cd07e6c03a17e7a8a2ca3` expose and type owner/broker/account/instrument plus account edge identity in execution-attempt responses.
- `a7d16ab0c62aa9a8eb8d742823e7dc9ebe4ce5b3` polls account decision IDs and shows their execution outcomes in web Mechanics.
- `5b99ff95a296c98c1c8818f1858377de37cdd5d8` adds the same account-attempt polling and display to mobile Mechanics.
- These changes are UNTESTED. No builds, tests, compilers, formatters, scripts or CI were run.

### Exact next implementation action

Finish account risk planning and durable account execution lifecycle. Scanner currently refuses opening orders without an account-local protective stop; create a persisted risk plan from exact account equity/balance, fresh quote, instrument contract, account policy and account-local temporal calibration, then revalidate it at dispatch. Trace and update the order ledger/reconciliation path so every attempt and fill is keyed by owner/broker/account/instrument and account decision ID, including unique indexes and retry races. Then ensure Live session start/resume/stop, scanner worker leases, Poke workflows and app disconnect recovery use only durable full-key account sessions; shared state-paced sessions, decisions and adaptive caches must remain diagnostic-only. Add same-owner same-instrument multi-account concurrency, restart, lease-loss, idempotency, risk and reconciliation regression tests. Do not run builds/tests/scripts/CI.


## Shared decision authority flags normalized to diagnostic-only — 2026-12-30 — UNTESTED

- `cf6b2556c0e817742c78878c872ba8a9071c4348` marks the shared state-paced live payload and no-decision fallback as non-authoritative diagnostic data and updates the existing regression assertions accordingly.
- `2bdca3dd7f0c2ee422bd6cc439beb71770f865cf` marks the health endpoint's state-paced model as diagnostic-only.
- No builds/tests/compilers/formatters/scripts/CI were run. These changes are UNTESTED.

### Exact next implementation action

Finish account-owned risk plan, and verify all live API consumers now pass the account decision record ID rather than the shared diagnostic ID. Ensure every order and execution attempt preserves owner/broker/account/instrument and account edge identity, including reconciliation and audit. Then implement/verify durable full-key account live session state and recovery after phone disconnect, with scanner lease fencing and no shared state-paced position/session authority. Keep provider observations immutable and generic state-paced data diagnostic-only. Add multi-account same-instrument and restart/replay tests. Do not run builds/tests/scripts/CI.


## Account-owned risk plan and protective stop — 2026-12-30 — UNTESTED

- `6d9d94bc6fe8966629ebacf8dde38b22f795daed` adds an account-local protective stop planner based on the exact order quantity, account equity, policy risk fraction, provider instrument contract/conversion, fresh quote and that account's matured temporal expected-move calibration.
- `924700cdaf788693d7d2bba1bc631396fa6926a2` binds risk planning to the exact persisted account edge generation and schema in the owning worker checkpoint.
- `1896fbb840728ec525e87535700c1f729d69be56` persists the account risk plan under the account decision ID and attaches it to the durable portfolio-risk approval.
- `b20d10165e1e256ed69839a7549ecc7647b02213` and `9d080d0fe6fa20e67c3f6e3872d5fef390efbf83` attach the account risk plan ID to execution attempts and API responses; `18cedc500c689ad3f9740991a629d94fee7f5866` types the field in the shared API.
- `a6b18266a03f6921ff41edbd518b751418650aa9` adds BUY/SELL stop-risk regression coverage checking the stop remains on the protective side of the quote and loss does not exceed the account risk budget.
- The scanner's minimum quantity is still subject to the exact account risk preflight and aggregate portfolio controls. No builds/tests/compilers/formatters/scripts/CI were run. All changes are UNTESTED.

### Exact next implementation action

Finish the account session/position lifecycle and reconcile the new risk plan end-to-end. Confirm the plan is recomputed from fresh owner/account data at dispatch, linked to the persisted order and fill, and invalidated on quote/account/edge generation changes. Ensure reduce-only exits and hard-risk exits do not depend on an entry risk plan. Audit every remaining shared state-paced session/decision/cache consumer and keep it diagnostic-only. Then make Live start/resume/stop and scanner workers use durable full-key owner/broker/account/instrument sessions with fencing, heartbeat recovery and phone-disconnect continuity. Add same-owner same-instrument multi-account concurrency, risk, idempotency, restart, lease-loss and reconciliation tests. Do not run builds/tests/scripts/CI.


## Account decision REST and authority contract — 2026-12-30 — UNTESTED

- `9be2de3ceef7102e7b7224719967bc1f2c52cd92` adds a reusable account decision payload decoder, supports direct lookup by account decision record ID, and returns owner-scoped account decisions even when no shared market diagnostic exists. The shared GET decision endpoint no longer uses owner execution attempts to choose the shared diagnostic.
- `1224ef909c6531fb8ee541e7901d5eabba8a0d45` keeps account edge eligibility separate from full execution/order authorization in REST responses.
- `935d3181631ff3e46b1d020cdcc60a1f0279364b` applies the same account decision authority contract to streamed Mechanics payloads.
- No builds/tests/compilers/formatters/scripts/CI were run. Changes are UNTESTED.

### Exact next implementation action

Review the complete Live session and execution attempt lifecycle after the decision-authority split. Verify account decision IDs are accepted by the live order API, persisted with the order, reflected in the risk approval, attached to execution attempts and returned by the owner-scoped attempts API. Confirm scanner account decisions can start and resume durable sessions independently of the shared market diagnostic, and that phone disconnect, app close, worker restart and lease fencing do not stop or duplicate an authorized account session. Ensure reduce-only/hard-risk exits remain independently available. Add same-owner multi-account, same-instrument, restart/replay, concurrent retry and reconciliation tests. No builds/tests/scripts/CI.


## Account risk budget hard cap — 2026-12-30 — UNTESTED

- `5bae774176514104e9e185dd1f40990c8c8ec09c` caps the account-local protective-stop loss budget at the lower of configured account policy and 0.25% of that exact account's equity. This prevents permissive legacy environment defaults from widening the account-specific stop budget.
- The risk plan remains tied to the exact account worker checkpoint schema, edge ID/generation, timing calibration pass, instrument contract, quote and account snapshot. It is persisted before the aggregate risk gate and linked to the portfolio-risk approval and execution attempt.
- No builds/tests/compilers/formatters/scripts/CI were run. This change is UNTESTED.

### Exact next implementation action

Complete the account session/position lifecycle and remaining order reconciliation. Ensure account risk plan records are invalidated or recomputed on edge generation, timing pass, quote, equity, contract or account changes. Ensure account decision ID, risk plan ID, edge ID and full owner/broker/account/instrument identity survive every provider acknowledgement, fill, partial fill, cancel, reduce-only exit and reconciliation replay. Then audit all remaining state-paced session/position references to prove they cannot authorize or veto account execution, and finish durable account live session recovery after phone disconnect and worker restart. Add same-instrument multi-account, risk-plan invalidation, idempotency and reconciliation tests. No builds/tests/scripts/CI.


## Account hierarchy, tick and completed-window learning decoupled from shared caches — 2026-12-30 — UNTESTED

- Direct commits on master now build each live account's hierarchy schema from canonical instrument metadata and observe provider events into its own full-key hierarchy checkpoint independently of adaptive_tick_cache.
- Account Mechanics windows are built only from account hierarchy snapshots and immutable provider spread observations; completed-window decisions no longer reuse the shared adaptive_mechanics_runtime_states snapshot.
- Each account's tick learner advances from its own hierarchy tick, not the shared adaptive_tick_cache. The legacy shared-cache account tick loop was removed.
- Account windows use the account checkpoint's own last_window_end_ms and do not require shared state-paced boundary closure/configuration. Duplicate completed-window detection is separate from per-tick last_decision_at_ms.
- `1b5a402886bced42cef5089b2e5dbeb159c1e5c2` queues hierarchy outcome labels against each account's own eligible edge ID and removes the old account outcome queue that was gated by the shared global edge/action.
- Account decision maps retain the latest persisted account decision between new windows, so web/mobile consumers do not clear account state on non-decision ticks.
- No builds/tests/compilers/formatters/scripts/CI were run. These changes remain UNTESTED.

### Exact next implementation action

Static-inspect the new independent account hierarchy/tick/window path for type and schema correctness, then complete account live session/position ownership and recovery. Ensure every account workflow has its own schema fingerprint, event/availability times, feeder/mainstream hierarchy, tick learner, completed-window learner, edge lifecycle, outcome queue, risk plan and execution attempt. Ensure global adaptive_mechanics_runtime_states, adaptive_tick_cache, state_paced_sessions and state_paced_decisions cannot gate or mutate those account paths. Verify all live entry/exit dispatches use exact account decision IDs and full owner/broker/account/instrument leases. Add multi-account same-instrument, cold-cache, missing-global-session, app-disconnect, restart, duplicate-event and reconciliation tests. Do not run builds/tests/scripts/CI.


## Account-specific tick learning and hierarchy isolation regression — 2026-12-30 — UNTESTED

- Account tick snapshots are now built from the same account hierarchy source as completed windows and are fed into that exact worker checkpoint before window evaluation. The legacy account tick loop inside the shared adaptive_tick_cache block was removed.
- Account hierarchy feeder outcomes are queued using the account checkpoint's own eligible edge ID; the shared global edge no longer gates account outcome training.
- A new same-instrument/two-account regression test builds distinct account hierarchy snapshots for EURUSD/Exness and asserts their Mechanics window and tick inputs remain distinct despite identical instrument, venue, schema and timestamp.
- Existing execution-link regression coverage also verifies two accounts trading the same instrument have different edge IDs/relationship fingerprints and rejects cross-account ownership/direction mismatches.
- No builds/tests/compilers/formatters/scripts/CI were run. The new regression tests are UNTESTED.

### Exact next implementation action

Continue static integration of the full account live lifecycle. Verify the independent account hierarchy update is idempotent under duplicate provider events, account window cadence is independent of shared cache/session state, and account outcome queues remain idempotent. Then ensure every account live session/position is durable under owner/broker/account/instrument identity and survives phone disconnect, app close, backend restart and lease fencing. Inspect all remaining state-paced session/decision/cache references and prove they are diagnostic-only. Add same-owner multi-account concurrency, cold-cache, no-global-session, restart, duplicate-event, risk-plan invalidation, idempotency and reconciliation tests. Do not run builds/tests/scripts/CI.


## Account outcome queue/maturity retry ordering — 2026-12-30 — UNTESTED

- 830c262f755bf809e9590a1930f7cee81c845783 matures account hierarchy edge outcomes from that account worker's own pending directional samples and current account provider price before persisting the completed-window worker checkpoint.
- 702da5ce5ac1a1159b5c596c8d97c898cf802b14 queues a new account hierarchy edge outcome inside the account worker decision lifecycle, only when the exact account edge is eligible and its directional sample was staged, before checkpoint persistence.
- 9643185102f42676d9d8a9239b99255c3ad7a558 removes the duplicate post-persistence account outcome queue.
- This ordering keeps account hierarchy outcome labels independent of the global edge and makes a failed queue write fail the account decision checkpoint closed. No tests or CI were run.


## Account isolation follow-through — 2026-12-30 — UNTESTED

- 830c262f755bf809e9590a1930f7cee81c845783 moves account hierarchy outcome maturity ahead of the account worker checkpoint write, using only the account's pending directional samples and account provider price.
- 702da5ce5ac1a1159b5c596c8d97c898cf802b14 queues each new account hierarchy outcome inside the account decision lifecycle before the worker checkpoint is persisted; 9643185102f42676d9d8a9239b99255c3ad7a558 removes the duplicate later queue.
- b91d702870cd34d73c673de50d47f307a842126e prevents the shared-cache Poke/global workflow loop from overwriting account hierarchy snapshots.
- 755b9409b81b879c0353e7a93f8affb1c038c3b9 updates adaptive-edge schema fixtures for strict schema-bound execution links.
- d8088c11d9aa916efddd2078bd6d1c313689af52 types account-specific authority metadata; 559fb576046cdc9c9fdc9e22cde4e2133ad19e65 scopes direct account decision lookup by venue when supplied.
- No builds/tests/compilers/formatters/scripts/CI were run. All changes remain UNTESTED.


## Account decision and outcome persistence recovery — 2026-12-30 — UNTESTED

- 47694ad140b8cfa47b11332f095983f2c3f368c4 reconstructs a missing account_live_mechanics_decisions record from the exact durable account worker checkpoint when a completed-window checkpoint committed but its decision-record write was interrupted.
- 975a12a2cc2591b1deb1af8aea9c52c6acec2d9d handles BSON serialization failures as explicit service errors during that recovery path.
- Account edge outcome queueing now occurs inside the account decision helper before the worker checkpoint is committed. Account hierarchy outcome maturity is calculated from the account's own pending directional samples and account provider price before the checkpoint update.
- No builds/tests/compilers/formatters/scripts/CI were run. Changes are UNTESTED.


## Account protective-stop loss verification — 2026-12-30 — UNTESTED

- 0787cbe9e6d19ae9cf18f9ecc77822a242307efc computes the actual stop distance after tick rounding/client-tightening, converts it through the exact instrument contract and account-currency rate, and rejects the entry if estimated stop loss exceeds the account risk budget. The persisted risk plan now records estimated stop loss in account currency.
- No builds/tests/compilers/formatters/scripts/CI were run.


## Account decision dispatch and client isolation follow-through — 2026-12-30 — UNTESTED

- `e3f4b8dff9f8ae867509a637aa0c116f366b8ad0` persists immutable account-scoped Mechanics decision records keyed by owner, broker, account, instrument and event time, with workflow/schema identity and execution/orders authorization explicitly false.
- `13d4177fd556a3f8aa83fc6fe2cb47974dbd3741` changes new live-entry authorization to resolve the exact persisted account Mechanics decision and require the exact account worker lease; the shared instrument-level state-paced decision is no longer used in the live dispatch function.
- `40a0bd8bc7da9cefaf95886630f845dc72ee9633` removes the incorrect assumption that provider ID equals venue ID. The account record's venue is validated against the provider's exact instrument contract before account entry risk planning.
- `6501961116da54fb0ddaab6d523ce7ae7182d35c` adds a regression test for two accounts trading the same instrument with distinct edge IDs and relationship fingerprints, rejecting cross-account decision/workflow use.
- `e8b455c22df8313b5fb3bce7cf2034c8034ae195` updates the web Live Trading panel to select only the authenticated account's Mechanics decision from the account decision map. It no longer requires a shared state-paced decision to be authoritative or to authorize the order.
- `d490a79ed48fdc7cb221cf4c2621947efe9f913f` prevents the shared diagnostic venue from filtering the owner's account decision map. `769b304f4f71be9348dae78220c9b0db46442fff` matches records by canonical instrument identity, and `095ac70f8bb65e30310a33d2c89620f92a60a08a` applies the same canonical instrument matching in the web panel.
- `11129652c3f7d594a59e2bddeda603680840b46f` and `729db2f63e5cbabc7ac582fcd117109ebbb1e1b5` keep account decision execution-attempt writes and instrument lookup inside the account decision collection. Account decision IDs no longer fall through to or mutate the shared market diagnostic record.
- Shared provider quotes remain market inputs. Shared state-paced sessions, decisions and diagnostics may still run for research/market context, but live order dispatch resolves the account decision ID, edge lifecycle, schema, workflow identity, worker lease and account-local risk/timing checkpoint independently.
- No build, test, compiler, formatter, script or CI was run. These changes are **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Continue tracing durable Live session and position lifecycle. Confirm that each running execution session is persisted under the full owner/broker/account/instrument identity and that scanner parent controls cannot substitute another account's session/lease. Ensure worker lease fencing generation is carried into the account decision and order/risk approval, checked immediately before broker dispatch, and recoverable after backend restart without relying on phone polling. Ensure account-local open positions and reduce-only/hard-risk exits recover and reconcile from the exact broker account after restart; no global `live:{venue}:{symbol}` state-paced position may be loaded, mutated or used to authorize/veto an account session. Update scanner/Poke/API consumers and web/mobile UI status to use account session identities. Add same-owner same-instrument multi-account restart, lease-loss, disconnect, idempotency and reconciliation tests. Do not run builds, tests, compilers, formatters, scripts or CI.


## Durable per-account Live session fencing and exit continuity — 2026-12-30 — UNTESTED

- `01c8817600846c65d9f51ffd73089ca628da93c8` removes the web Live panel's dependency on the shared `state_paced_ingested` quote flag. A fresh provider quote is a market input; account Mechanics is the only directional execution authority.
- `b755c2f0a4000910e608f4811430b6029355f36b` and `1c432dbdf580124fd337b93ae580f674f0c331cc` keep the account decision API available when the shared diagnostic record is missing, unavailable or cannot be decoded. The shared diagnostic cannot suppress otherwise available account decisions.
- `beec5d210f9914eac5638d5b4ba27588456a06ae`, `fee098a0ca863b3fbdfa42b3f176e08eab4aa957`, `59b93d8d99b9ae6f519f4a24861515954a3d5f19` and `83a546b38af2c1f007abaf70f7cfe74984b1b6fc` create a durable `live_account_execution_sessions` record per full owner/broker/account/instrument key. Each record is bound to the account Mechanics decision, edge ID/generation, schema fingerprint, parent Live session generation, scanner lease and exact instrument-worker fencing owner/generation.
- `fc61ceddc8ae38d44f599a9682451b22690ce29d` updates per-account session lifecycle on Live start/pause/resume/stop/emergency-stop. `f78b8e927aaa137c26bb274d4f45676fea13e732` also marks account sessions stopped when the scanner stop endpoint is used. `69a1e1fb6b98ef91eae580ba208033de9a009112` removes internal lease generation details from the owner-facing session API.
- `62087b2a813e711eb33e4075d6ab47514c2c568a` tests stable full-key session identity. `b834a015c6c1952107e93d69498dc5d27349270d` carries backend-only session proof into the order ledger and rechecks session generation, exact worker fencing lease and scanner lease immediately before the broker dispatch marker.
- `cb4fdaa74550a1f14909f6fbed6b5120e0a6e776`, `7f3aac8cb5322ff44cd2f542b0e1cb044da8c434`, `11596261acf99142b8fd41bed99843c08d4ac938`, `b834a015c6c1952107e93d69498dc5d27349270d` carry the server-resolved session proof through the internal order submission; client input cannot supply it.
- `f22868b68f736d1928719bd9df1cd1c3045b4a6c`, `9a7dd1570b48e8d77d729adcabfa743b6c72dbee`, `4ed7b49dc6a081b24e46c107ea714ab048230808` and `5d32a4e5ec8117098870cd54997094644ae0d14d` separate entry-session gates from reduce-only exits. Reduce-only orders do not require an active entry scanner lease, active entry session or new-entry kill/wallet/release gates; exact authenticated broker-account ownership, provider checks and existing reconciliation still apply.
- `0f9281985cd212144b776a8ed5666300107e98ae`, `52f6462cbd264c5f62d554cedb7f0078b71de03d`, and `b1898eaa1c542e62a4fd7103767ac32856384ff0` type and display durable account/instrument session state in the mobile Settings screen, including broker, account, instrument, status, session generation and last server activity.
- All work remains **UNTESTED**. No build, test, compiler, formatter, script or CI was run. No deployment or real broker order was performed. Phone-disconnect continuity is supported by the detached server-owned scanner/session architecture and durable MongoDB records, but has not been runtime-verified.

### Exact next implementation action

Complete the account-owned open-position lifecycle. Trace every account entry, provider acknowledgement, fill, partial fill, protective-stop confirmation, timing association, reduce-only close, hard-risk exit, reconciliation retry and restart restore. Require every position/operation/association to carry owner, broker, account, instrument, account Mechanics decision ID, account risk-plan ID, edge/schema identity and exact worker/session fencing where relevant. Restore and reconcile each position only through the exact authorized provider account; prevent shared `state_paced_positions`, global `live:{venue}:{symbol}` sessions or diagnostic decisions from creating, closing, vetoing or mutating account positions. Keep reduce-only/hard-risk exits available during phone disconnect, session pause/stop, worker heartbeat loss and scanner lease loss while blocking new entries. Add multi-account/same-instrument partial-fill, duplicate retry, stale lease, session generation change, backend restart, stop-loss and provider reconciliation regression tests. Do not run builds, tests, compilers, formatters, scripts or CI.


## Account-bound position recovery and immediate dispatch fencing — 2026-12-30 — UNTESTED

- `cb4fdaa74550a1f14909f6fbed6b5120e0a6e776`, `d71779c74e9c76104af6cd692750f9b8a3802202`, `7f3aac8cb5322ff44cd2f542b0e1cb044da8c434`, `11596261acf99142b8fd41bed99843c08d4ac938` and `b834a015c6c1952107e93d69498dc5d27349270d` now carry backend-derived session generation, worker lease owner/fencing generation, schema fingerprint and exact edge identity through the order ledger. Dispatch clears any client-supplied proof and re-resolves it.
- `b834a015c6c1952107e93d69498dc5d27349270d` also rechecks the exact scanner lease and per-account session/worker fencing after broker preflight and immediately before reserving the broker dispatch marker, closing the longer preflight race window.
- `8e1c8f51693c00377fd35322952a70731afb629e` makes confirmed provider-position timing associations persist the exact account Mechanics decision ID, account risk-plan ID, schema fingerprint, edge generation, Live session generation and worker fencing identity. Existing associations cannot be rebound to a different account decision or risk plan.
- `f3d2d012c3bcd948def57f25ef1fb6216d128ac5` requires newly enriched associations to resolve their exact persisted account decision and risk plan before restoring timing state after restart. Legacy associations retain the existing exact owner/broker/account/provider-position and fresh provider inventory checks.
- `4b81fc475a19da03ec7beb706b5414885e597442` validates every account risk-plan field against the owner, broker, account, instrument, decision, schema, edge and edge generation before a position association is created.
- `f280a7535b5011500b2c0a50acaee6ad5b298118` persists backend session proof into the durable order request for later reconciliation; `d71779c74e9c76104af6cd692750f9b8a3802202` clears untrusted proof at the API dispatch boundary.
- `9a7dd1570b48e8d77d729adcabfa743b6c72dbee`, `4ed7b49dc6a081b24e46c107ea714ab048230808`, `5d32a4e5ec8117098870cd54997094644ae0d14d` and `3124a24e53dfaa4466bfa6347f30dd768d5c83aa` centralize entry-only session, scanner lease, kill-switch, live-release and wallet gates. Reduce-only exits retain authenticated provider-account checks and durable settlement/reconciliation without depending on a live entry lease or entry release gates.
- `0f9281985cd212144b776a8ed5666300107e98ae`, `52f6462cbd264c5f62d554cedb7f0078b71de03d`, `b1898eaa1c542e62a4fd7103767ac32856384ff0` and `69a1e1fb6b98ef91eae580ba208033de9a009112` expose and refresh the full-key account execution session status in mobile Settings.
- All work is **UNTESTED**. No build, compiler, formatter, test, script or CI was run. No deployment or real broker order was performed.

### Exact next implementation action

Continue the same account-owned position lifecycle through the final close and reconciliation path. Extend `broker_position_operations` and `live_timing_exit_instructions` to preserve the opening account Mechanics decision, risk-plan, schema, edge and session references when present; reject any association whose owner/broker/account/instrument/provider-position tuple differs from the fresh provider inventory. Verify partial-close retries, remaining quantity, fees, realized P&L and final absence settlement all update only the exact association under its fencing generation. Keep manual and automatic reduce-only closes available after scanner/session stop and worker lease loss. Add account-A/account-B same-symbol/same-provider-position-ID tests that prove closing, restoring, or settling A never changes B. Do not run builds, tests, compilers, formatters, scripts or CI.


## Exact account position/exit association continuity — 2026-12-30 — UNTESTED

- `ac6d248dd0cad590a1d38bdfc0fc1cdcc1130fbb` corrects causal event-time validation: the learned edge's last observation may precede the completed account window cutoff, but cannot be after it or stale relative to the decision.
- `b438619d979ba99bea29ef1aaed6ace621cae729` adds regression coverage for a valid edge observation occurring before the completed-window cutoff.
- `49bc7637a9317a56045761dfc46d8cb483f39684` raises the composite account decision ID bound to support the full owner/broker/account/instrument key without rejecting valid long account identities.
- `3bb375e02185e6765f7e39d87c6a3920180a1b38` carries opening account Mechanics decision, risk plan, schema, edge generation, session generation and worker fencing references into the durable broker position-close operation when an exact association is available.
- `8db28ef2eabda5822fdd45844d028c57657d5dc4` and `d8b4f272794fa9696c11c02a3d2d2a2da7081588` persist and validate those same account references on automatic timing-exit instructions. An instruction whose account decision, risk plan, schema, edge generation, session generation, worker fencing or association fencing differs is quarantined for reconciliation rather than dispatched.
- `c665299b1b3a18bfa139168e6cb2e095324e52dd` and `18730216dfeac8b34c12879f9769af987d9b81cb` add a direct same-instrument/two-account exit-association isolation regression.
- `3dbb228de95cc0034c2c89772550f26f6a7e4249` ensures optional timing-association storage failure or mismatch does not block a manual reduce-only close when the exact authenticated provider position has already been verified.
- All work remains **UNTESTED**. No build, compiler, formatter, test, script or CI was run. No deployment or real broker order was performed.

### Exact next implementation action

Continue through provider execution reports and settlement reconciliation. Verify that partial close fills, remaining position quantity, commissions/fees, realized P&L, provider position absence and timing association closure all carry and compare the same owner/broker/account/instrument/provider-position identity plus opening decision/risk-plan/schema/edge references. Reconcile operation IDs and idempotency keys across retries and backend restarts; never mark a close settled from position absence alone. Add ignored Mongo integration tests for two accounts holding the same symbol and even the same provider position ID, partial-close/remaining-quantity transitions, fee/P&L accounting, restart recovery, stale association fencing, and automatic/manual close concurrency. Do not run builds, tests, compilers, formatters, scripts or CI.


## Provider close-report identity and settlement hardening — 2026-12-30 — UNTESTED

- `3bb375e02185e6765f7e39d87c6a3920180a1b38` adds opening account decision/risk-plan/edge/session references to the durable close operation when the exact timing association exists; `3dbb228de95cc0034c2c89772550f26f6a7e4249` keeps provider-verified reduce-only close available if optional timing metadata cannot be read.
- `f2b3a412f31e02da65c77cdbb5fa3ea62a8ab8bf` and `0b23b37122b043cf3b135fd77699fcd9217b2e5c` make close-fill reconciliation require each provider execution report to match the exact broker, account, broker order and provider-native position ID. Missing or different provider position IDs cannot be treated as settled fills.
- `897db0fe869be0c3c4d8bafcc17afc21ff72eb8c` and `50fe4a5db0ea65964f6ebc99058db7268276418c` update the regression fixtures and add missing/wrong provider-position identity cases.
- `27f1855dd0cf918c6fe2c51f8822609c9d9e5588` requires fresh, identity-valid provider position inventory before close/protection settlement convergence is assessed. `f232132fe3585eb7de55f108a9901da343b681e1` preserves instrument identity recovery from legacy pre-close snapshots.
- No builds, tests, compilers, formatters, scripts or CI were run. These changes remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Finish the position settlement path by carrying the account association identity into close-operation reconciliation and settlement ledger writes. Before settling, verify the durable pre-close position snapshot, provider receipt, execution reports, current inventory, instrument contract and opening association all agree on owner/broker/account/provider-position identity; validate exact remaining quantity for partial closes. Persist the account decision/risk-plan/schema/edge references into settlement records and verify they are immutable across idempotent retries. Add same-position-ID across two accounts, partial close, fees/realized-P&L, stale inventory, report-ID mismatch and restart recovery regression cases. Do not run builds, tests, compilers, formatters, scripts or CI.


## Settlement ledger now carries opening account authority — 2026-12-30 — UNTESTED

- `478ffc5fccd9a04f230548866d36d71629eda246`, `92451dbe029155189396b3a0887b09dd0ee51cfa`, `cd71f86d38ff45cdffc360a3dc90a55c756fb4ed`, `657752a398ed947713634c3d81fe246b18b980c5` and `613fe4b91aca4a23abf39921143baa0c6f12c2af` add a typed close-settlement identity. Every durable close fill and settlement summary now records the owner and opening account decision/risk-plan/schema/edge/session/worker/association fencing references, and validates that broker/account/instrument/provider-position match the settlement.
- `a980be05974262acffd3d45b47c27ec225bc31c4` and `23500bfe00c3fec445e2666b197c118bc28135df` add unit coverage for account, provider-position, risk-plan and fencing mismatches.
- `83a107ac7f90577315f55282787198f762605dfa` adds an ignored Mongo integration test proving the same owner/broker/instrument/provider-position/execution IDs can be independently settled for two different accounts, while a reused idempotency key with different account identity is rejected.
- `f2b3a412f31e02da65c77cdbb5fa3ea62a8ab8bf`, `0b23b37122b043cf3b135fd77699fcd9217b2e5c` and `50fe4a5db0ea65964f6ebc99058db7268276418c` align close-report verification with the provider contract: each fill must carry the exact provider-native position ID, broker, account, order ID, ordered cumulative quantity and valid timestamp. Reports that omit or mismatch the provider position ID remain unsettled.
- `27f1855dd0cf918c6fe2c51f8822609c9d9e5588` requires fresh, validated provider inventory before quantity convergence; `f232132fe3585eb7de55f108a9901da343b681e1` retains exact instrument recovery for older operation snapshots.
- `97e7231dcabebf840df94ed0f42d5a2cd14e685a` and `2602392bc48c915f18f44eed54d4a10367c976fb` query account decisions by canonical provider symbol aliases before applying the result limit, preventing a large multi-instrument account universe from hiding the selected account's decision.
- `59d63a0d9d7536c7cde617e91da4a09d014d69f3` removes stale state-paced wording from the Live panel fallback.
- These changes are **UNTESTED**. No build, compiler, formatter, test, script or CI was run. No deployment or real broker order was performed.

### Exact next implementation action

Finish account-scoped position settlement and reconciliation integration. Ensure all settlement and fill-ledger records are read back and compared using owner/broker/account/instrument/provider-position and opening decision/risk-plan/schema/edge references; verify replay idempotency when the first attempt wrote some fills but not the summary. Check partial close remaining quantity against a fresh exact-account provider snapshot, and persist partial settlement state without closing the timing association prematurely. Verify automatic timing exits update the correct account's association only under the captured association fencing generation. Add tests for partial fills, mixed fee currencies, realized P&L, replay after partial ledger append, stale association generation, and same provider position/execution IDs across accounts. Do not run builds, tests, compilers, formatters, scripts or CI.


## Account-scoped settlement persistence and retry identity — 2026-12-30 — UNTESTED

- 478ffc5fccd9a04f230548866d36d71629eda246, 92451dbe029155189396b3a0887b09dd0ee51cfa, cd71f86d38ff45cdffc360a3dc90a55c756fb4ed, 657752a398ed947713634c3d81fe246b18b980c5, 613fe4b91aca4a23abf39921143baa0c6f12c2af and 23500bfe00c3fec445e2666b197c118bc28135df introduce and validate a full PositionCloseIdentity, including owner, broker, account, instrument, provider position, opening Mechanics decision, account risk plan, schema, edge, session generation, worker fencing and association fencing.
- 3aeaf42c5226db416874b117d86eba35d9c6246f passes the exact durable close-operation references into settlement. Fill rows and aggregate settlement summaries now persist the same opening account identity; a replay with changed account or edge metadata conflicts instead of silently reusing the prior settlement.
- a980be05974262acffd3d45b47c27ec225bc31c4 tests exact settlement identity validation. 83a107ac7f90577315f55282787198f762605dfa adds an ignored Mongo test for the same provider position and execution IDs in two different accounts.
- f2b3a412f31e02da65c77cdbb5fa3ea62a8ab8bf, 0b23b37122b043cf3b135fd77699fcd9217b2e5c, 897db0fe869be0c3c4d8bafcc17afc21ff72eb8c and 50fe4a5db0ea65964f6ebc99058db7268276418c require provider close reports to carry the exact provider position ID and match broker/account/order identity; missing provider position IDs cannot settle.
- 27f1855dd0cf918c6fe2c51f8822609c9d9e5588 validates fresh provider inventory before quantity convergence; f232132fe3585eb7de55f108a9901da343b681e1 recovers instrument identity from legacy pre-close snapshots.
- 97e7231dcabebf840df94ed0f42d5a2cd14e685a and 2602392bc48c915f18f44eed54d4a10367c976fb make account decision lookup filter by canonical provider-symbol aliases before the result limit. 59d63a0d9d7536c7cde617e91da4a09d014d69f3 updates the Live panel's fallback wording to identify account Mechanics rather than shared state-paced authority.
- No builds, tests, compilers, formatters, scripts or CI were run. These changes remain UNTESTED. No deployment or real broker order was performed.

### Exact next implementation action

Review the latest code and continue by binding all close-operation reads to the exact durable operation's owner/broker/account/instrument/provider-position and opening account identity. Confirm the broker_position_operations reconciliation path validates pre-close snapshot identity, provider receipt identity, provider report position IDs, report order/cumulative quantities, and fresh inventory before settlement; then ensure the settlement summary and every fill row are idempotent on retry and never overwrite another account's rows. Add regression cases for partial-fill retries, fee conversion requirements, realized P&L, same execution ID across accounts, same position ID across accounts, and stale/mismatched opening association. Do not run builds, tests, compilers, formatters, scripts or CI.


## Close reconciliation now binds association and converted accounting identity — 2026-12-30 — UNTESTED

- `6c008ffb33a97e489e28ecd0286163ae4e7a72cd` validates the durable provider close receipt's broker, account, client idempotency key and broker order ID before querying provider status.
- `933cddbc587982f91acb7170ec62ce53770e4038` validates the pre-close provider position snapshot, broker instrument contract and receipt before accepting execution reports for settlement.
- `9dbbce10ec4d5e732a92e6ed67ddb09fa545151f` requires a new account-scoped close operation to match its opening timing association, decision, risk plan, schema, edge, session, worker and association fencing identities before settlement recovery. `8c7fe8b410dfdc4cb9e28e8190592c818d805901` tests same-instrument cross-account association rejection. `ee2562fe9ff11f2503fa48c35ac43c9a23c680a8` and `173c40ea9901898a9e536079773e855c2e0c05b1` also bind opening pattern/model identity into close and timing-exit instruction recovery.
- `2b9e665489a7dcbafc6f26269f5764384fc7c68d` requires a verified live account mapping during close reconciliation.
- `46121dab3cff4de91cf2bd9a6e8c75197b33055f` converts opening and closing prices into account currency before realized P&L calculation. `ca6f9294c850da65ae069c52a6ec1778c495b9c0` adds quote-currency fee conversion coverage; `1521f813cf5aa2290554dbb66d1e29e2159308b0` passes the instrument's persisted quote-to-account conversion into reconciliation. `b8a5a245e81b4beff849a9f6606ece7dcf28eabd` tests invalid conversion-rate rejection. Third-currency fees without an explicit conversion remain unsettled rather than guessed.
- All changes remain **UNTESTED**. No build, compiler, formatter, test, script or CI was run. No deployment or real broker order was performed.

### Exact next implementation action

Complete the final reconciliation pass. Confirm settlement replay after partial fill-ledger append and before summary append remains exact and idempotent; compare every existing fill row's account/position/opening identity before accepting replay. Ensure partial close quantity, remaining provider inventory and settlement remaining_quantity agree, and update only the matching association under its fencing generation. Verify automatic timing-exit instructions preserve the same association identity through accepted, uncertain, partially filled, settled and closed states. Add explicit test coverage for two accounts with the same instrument, provider position ID and execution ID, plus partial close and delayed fee/FX settlement. Do not run builds, tests, compilers, formatters, scripts or CI.


## Final close reconciliation identity and account-currency accounting — 2026-12-30 — UNTESTED

- `6c008ffb33a97e489e28ecd0286163ae4e7a72cd` validates the stored close receipt's broker/account/client-idempotency/broker-order identity before provider status lookup.
- `933cddbc587982f91acb7170ec62ce53770e4038` validates the pre-close provider position, instrument contract and receipt identity before using close execution reports.
- `9dbbce10ec4d5e732a92e6ed67ddb09fa545151f` and `8c7fe8b410dfdc4cb9e28e8190592c818d805901` bind close-operation recovery to the exact opening timing association and test same-symbol cross-account rejection. `ee2562fe9ff11f2503fa48c35ac43c9a23c680a8` and `173c40ea9901898a9e536079773e855c2e0c05b1` also bind opening pattern/model identity to close and automatic timing-exit instructions.
- `2b9e665489a7dcbafc6f26269f5764384fc7c68d` requires a verified live account mapping during close reconciliation.
- `46121dab3cff4de91cf2bd9a6e8c75197b33055f` converts opening and closing prices to account currency before realized P&L calculation; `ca6f9294c850da65ae069c52a6ec1778c495b9c0` covers quote-currency fee conversion; `1521f813cf5aa2290554dbb66d1e29e2159308b0` passes the stored quote-to-account conversion into settlement; `b8a5a245e81b4beff849a9f6606ece7dcf28eabd` covers invalid-rate rejection.
- No builds, tests, compilers, formatters, scripts or CI were run. All work is **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Finish partial-close terminal accounting. Determine the normalized provider terminal-state contract for accepted, pending, partially filled, cancelled, expired, rejected and fully filled close orders; only settle a partial fill after the provider confirms no further fills can arrive and the fresh exact-account inventory quantity equals pre-close quantity minus verified fills. Persist each partial fill/fee/P&L idempotently without marking the position association closed; keep remaining quantity under the same opening decision and association fencing. Reconcile late fills and retries without changing previously journaled execution economics. Add tests for partial fill followed by cancellation, delayed terminal confirmation, late fill after retry, same execution ID across accounts, mixed fee currencies, and same provider position ID across accounts. Do not run builds, tests, compilers, formatters, scripts or CI.

## Provider-confirmed partial close accounting — 2026-12-30 — UNTESTED

- `d98f9850de901fcb6968a8573cf97662d8d06e27` adds a normalized provider order-state contract for accepted, pending, partially filled, cancelled, expired, rejected, filled and unknown states. Cancellation requests remain pending; missing and unfamiliar states remain unknown and cannot authorize settlement. Only the adapter's canonical status field is authoritative; raw provider status is diagnostic only and cannot promote an unknown canonical status to terminal.
- `aaf393d95cb55db72b80c5f5f140bdc262fc8d4d` changes close reconciliation to require an explicit terminal provider state. A terminal cancelled, expired or rejected order can settle verified partial fills only after fresh exact-account provider inventory equals the pre-close quantity less the verified fill total. A partial fill with accepted, pending, partially-filled, unknown or unavailable provider status remains accounting-pending.
- Partial close convergence now applies to both requested-volume and close-all operations: a nonzero remaining quantity must still exist under the exact provider position ID with exactly the calculated quantity; a zero remainder requires exact position absence. A terminal partial settlement is recorded as `partial_close_settled`, keeps the operation incomplete/reconcilable, and does not mark the remaining position's opening association closed.
- `175c283154399572a67197fea81fdb7b4489e9f5` adds tests for terminal-only partial settlement and exact remaining inventory convergence. `b900ed0908b9bf126e5b0469c67b2680f9a8d55b` adds normalized provider state, unknown-state, cancellation-request and raw-status non-authority tests.
- `8f8337f2c7bc6d793c64b5adc00dc5c338cf3190` makes settlement summary advancement monotonic. Immutable account-scoped fill rows are appended first; an existing summary can advance only when the new settlement is a strict superset of the exact prior fill journals, with unchanged account/position/currency/contract identity and unchanged opening authority metadata. Summary replacement uses a compare-and-swap on the prior cumulative quantity. Replays with changed prior fill economics or changed opening/account identity remain rejected.
- `f94aa2e9e675b05b5240f5b34e2d4cf9ad54ab12` removes an unused intermediate quantity value after centralizing inventory convergence.
- `078c2cdc8f4e88b52dc342321dd0fd09ea6ed90d` makes missing provider fee fields fail closed rather than assuming a zero fee; a provider must explicitly report an amount and currency (including an explicit zero) before the fill can settle.
- `3eae9391873272124abc6664d507d0b12916a2d6` extends the ignored MongoDB integration scenario to cover a partial settlement followed by a late fill, monotonic summary advancement, recovery after summary loss with immutable fill rows already persisted, and the same provider execution IDs independently journaled in a second account.
- `3b4211f3d6724a45d4945fb67efe5ba9b37660eb` normalizes status separators explicitly; `914a3e52a50c44a81979b3841174e95da03761e5` keeps settlement replay equality comparison by reference. `661b40aa30a86056c06ea624e9f283d84a56342a` removes raw-status fallback from terminal classification: only the canonical adapter status can be terminal, and an unknown canonical status remains non-terminal even when raw status resembles a terminal state.
- Existing account-scoped fill uniqueness, exact provider position/order report identity, cumulative report ordering, explicit fee and quote-currency conversion, and third-currency fail-closed behavior remain in force.
- Added a pure regression for monotonic partial-summary extension and rejection of changed earlier fill economics. Existing partial-fill accounting, fee conversion, account isolation and opening-identity tests remain in the source.
- No build, compiler, formatter, test, script or CI was run. All changes are **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Inspect every active provider adapter's `order_status` implementation and map its documented native states into the normalized contract without guessing terminality. Add adapter-specific conformance fixtures for accepted, pending, partial, cancelled, expired, rejected and fully filled responses, including ambiguous/missing statuses. Verify that delayed fee data cannot mutate an already journaled fill and that an unresolved fee remains accounting-pending until provider economics and explicit conversion are available. Reconcile the remaining position against its original association and prove only full verified closure can close that association. Do not run builds, tests, compilers, formatters, scripts or CI.


## Provider partial-close reconciliation follow-up — 2026-12-30

- `backend/rust-axum/src/providers/alpaca/broker_adapter.rs`: Alpaca receipt parsing no longer fabricates the canonical `accepted` state when the provider response omits `status`. Missing status is persisted as `unknown`, so the shared terminality gate cannot mistake an incomplete response for a confirmed order state. Provider order ID and client order ID remain sourced from the native response; raw status remains diagnostic.
- Commit: `c893af57f35ede7e16459afd4e3ff99339002a3a` — `Keep missing Alpaca order status unknown`.
- Current provider capability boundaries inspected: Binance COIN-M order status is explicitly disabled; Binance Spot status reconciliation is explicitly disabled; neither adapter claims terminal states. Binance USD-M reads native `status` from the signed order response and uses `UNKNOWN` when absent. Exness reads native operation status and retains unknown when absent; its asynchronous acknowledgement wait does not promote a timeout to a terminal status.
- UNTESTED: no build, test, compiler, formatter, script or CI was run, as required. No broker order was submitted.
- Remaining work: add adapter-local native response parsing and contradictory fill/status evidence validation for active Alpaca, Exness and Binance USD-M paths; do not enable the currently fail-closed Binance Spot or COIN-M order-status paths without authenticated native order-history evidence. Then complete delayed fee reconciliation and remaining-position association lifecycle in the existing accounting and Live recovery paths.


- Follow-up regression: `AlpacaBrokerAdapter::receipt` now has an isolated fixture proving that a response with provider order/client IDs and fill quantity but no native status remains canonical `unknown` and nonterminal. This deliberately does not infer `partially_filled` from quantity alone; status/fill contradictions require a separate authoritative conformance check.
- Test commit: `3eafdf920e44d89f451962afe78dbc5719793735`. The fixture is source-added but UNTESTED.


## Native provider evidence hardening — 2026-12-30 — UNTESTED

- `backend/rust-axum/src/providers/exness/broker_adapter.rs`
  - Added adapter-local normalization for the native Exness operation states already recognized by `ExnessApiClient::wait_for_operation`: accepted, pending/processing/in_progress, confirmed/completed/executed/filled, rejected/failed and cancelled/canceled.
  - Unrecognized, missing and undocumented values (including `expired`) remain `unknown`; no shared alias broadening.
  - Both order lookup and order-status receipts use this adapter-local mapping.
  - Exness order lookup now rejects a missing/invalid durable operation creation timestamp rather than substituting local wall-clock time.
  - Added a focused native-state fixture.
- `backend/rust-axum/src/providers/binance_usdm/broker_adapter.rs`
  - Added adapter-local normalization for the native USD-M order status enum: NEW, PARTIALLY_FILLED, FILLED, CANCELED, REJECTED, EXPIRED and EXPIRED_IN_MATCH.
  - `PENDING_CANCEL` is deliberately not accepted as a terminal order status; unknown values remain unknown.
  - Order receipts now reject missing/invalid native update/order timestamps instead of fabricating local time.
  - Added a focused fixture for every mapped state and unknown values.
- `backend/rust-axum/src/providers/alpaca/broker_adapter.rs`
  - Missing/invalid provider submission timestamps now fail closed rather than being replaced by local time.
  - Fill activity fee currency is no longer defaulted to USD. A fee amount without explicit currency remains an incomplete fee report and blocks settlement rather than creating fabricated currency economics.
  - Updated the missing-status fixture with an explicit provider submission timestamp and added a missing-timestamp rejection fixture.
- Commits:
  - `69c889e8024e9217e7281f54eed2caa05eb9786e` — require native Alpaca order timestamp.
  - `eacd88f0d3c460f1f47927db51d3fe46aaea86bb` — require native Binance USD-M order timestamp.
  - `683c5a13001a2f743e6582535cf4eeea5071e8f1` — normalize documented Exness operation states locally.
  - `4eac32cf50b7b71f5f91ff9adaaab9da3395ce2a` — reject Exness receipts without durable operation timestamps.
  - `47febdc1d9ca3a26914509a4049da8182b991c10` — normalize Binance USD-M native order states.
  - `5f0009b24a2806d44b2d4b07a566f76c060b3cae` — test Alpaca receipt timestamp evidence requirements.
  - `964465bfb706cad2b9418f0db732cea97b4d262e` — stop assuming Alpaca fill fee currency.
- No builds, tests, compilers, formatters, scripts or CI were run. All changes and fixtures are **UNTESTED**. No deployment or real broker order was performed.

### Next unfinished implementation task

Continue with Alpaca native status parsing and adapter fixtures using only its documented order-status values; add strict validation that status, filled quantity and activity reports do not contradict each other. Then implement append-only delayed fee-evidence and explicit FX-conversion reconciliation in the existing `execution_accounting.rs` journal, followed by exact remaining-position association quantity updates under existing fencing. Do not enable Binance Spot or COIN-M status reconciliation while their authenticated native order-history implementations remain unavailable. Do not run builds, tests, compilers, formatters, scripts or CI.


- Additional Alpaca adapter hardening:
  - Added adapter-local mapping for documented statuses: `new`, `accepted`, `accepted_for_bidding`, `pending_new`, `pending_cancel`, `pending_replace`, `done_for_day`, `partially_filled`, `filled`, `canceled`, `expired`, and `rejected`.
  - Unknown states including `replaced`, `stopped`, `suspended` and `calculated` remain unknown/nonterminal.
  - Receipt parsing rejects contradictory native status and filled quantity: an unfilled native state cannot carry positive fill quantity; partially-filled requires (0 < filled\_qty < qty); filled requires (filled\_qty = qty). Pending cancellation/replacement and done-for-day may retain already executed quantity.
  - Added native status and contradictory quantity fixtures.
  - Commits: `db45f381c347e3f03e27162d462febec3af0d003` (native status mapping), `a25f02917a1d0c54ffb5d9022fc7e4c5ef37418f` (contradictory evidence validation), `dd8607d455e39f4f2c1a9d36a4f00a0e550b53c7` (allow existing fills while cancellation/replacement is pending).


### Current next unfinished implementation task

1. Add Alpaca and Binance USD-M conformance for contradictory status versus native cumulative fill quantities and execution-history totals, including duplicate/out-of-order activity reports. Ensure the parser's native status and execution evidence are validated together without losing partial executions on cancel/expiry.
2. Replace Alpaca's current incomplete-fee rejection with an append-only delayed fee-evidence workflow in the existing `execution_accounting.rs` persistence path. Preserve immutable fill economics, accept explicit later fee evidence idempotently, and require timestamped explicit FX conversion for non-account-currency fees.
3. Extend the existing close reconciliation to update the exact original timing association's remaining quantity under its association fencing generation after each converged partial close. Preserve association identity across subsequent reduce-only exits; only mark it closed after full provider inventory convergence.
4. Add the same adapter-local conformance fixtures for Exness deal/status conflicts. Keep Binance Spot and Binance COIN-M order status unsupported and fail-closed until their native authenticated status/history paths exist.
5. No builds, tests, compilers, formatters, scripts or CI. All new changes remain **UNTESTED**; no deployment or real broker order.

- Latest HANDOFF update commit for Alpaca native status conformance: `71fba040b9443b47d5d9619868302345508e4e67`.


## Immutable execution fee and FX evidence — 2026-12-30 — PARTIAL / UNTESTED

Implemented directly in the existing close-accounting path:

- `backend/rust-axum/src/execution_accounting.rs`
  - Extended `FillJournal` to preserve the original provider fee amount, fee currency, fee evidence timestamp, conversion rate and conversion observation timestamp separately from account-currency fee totals. Older serialized journals deserialize with the new evidence fields absent.
  - Extended `FillFee` with a required positive conversion observation timestamp. A missing fee remains `None`; explicit zero is retained as `Some(0)` and is distinguishable from missing evidence.
  - Added immutable `ExecutionFeeEvidence` and `ExecutionFeeConversionEvidence` records and append-only MongoDB persistence functions. They are scoped by owner, broker, account, instrument, provider position and execution ID. Exact replays are idempotent; conflicting amount/currency/timestamp or conversion evidence is rejected instead of overwritten.
  - Integrated fee and FX evidence appends into `persist_position_close_settlement` before the immutable fill row and aggregate summary writes. Fee and conversion evidence use separate collections to avoid overlapping uniqueness constraints.
  - The close settlement calculation now requires an explicit positive timestamp for its conversion evidence. The Live close path passes the instrument specification's conversion observation timestamp and persists evidence to `broker_execution_fee_evidence` and `broker_execution_fee_conversion_evidence`.
  - Added unit coverage for explicit zero fee versus missing fee and invalid conversion timestamps. Extended the ignored MongoDB integration scenario with fee evidence account isolation, conflicting fee rejection, idempotent FX replay and conflicting FX rejection.
- `backend/rust-axum/src/live_execution.rs`
  - Connected the existing Live close reconciliation to the existing accounting implementation and its two append-only evidence collections; no parallel accounting workflow was introduced.
- Commits:
  - `335a1fda04b18fb2311f83a4af0d14602c19c053` — immutable fee and FX evidence record types and append operations.
  - `ebda1fda04b18fb2311f83a4af0d14602c19c053` — preserve original fee evidence in fill journals and connect persistence.
  - `45aded37e186f610cba92d33df137b5e3798d200` — separate fee and FX evidence journals.
  - `151cbab79c0581acf1463906d30a8c14e48eb6e9` — connect Live close settlement to immutable evidence collections.
  - `e9df28f4c0495a8091c4de700a9344bdc6bd689b` — validate explicit zero fee and timestamped conversion evidence.
  - `d5ce3947e3820e0988e4b32be54585c190243cda` — add idempotent/conflicting FX evidence integration fixtures.
- No builds, tests, compilers, formatters, scripts or CI were run. Changes and fixtures are **UNTESTED**. No deployment or broker order was performed.

### Remaining work — do not mark the overall task complete

1. The current close calculator still returns `InvalidFee` when a provider execution report omits fee data. It therefore does not yet persist the immutable price/quantity/P&L fill journal while fee accounting remains pending, nor does it yet append a later-arriving fee to an already persisted fill without rewriting that fill. Implement that late-fee path and monotonic fee-summary advancement before calling delayed fee reconciliation complete.
2. Confirm the fee conversion timestamp and rate are the exact conversion evidence used for the particular fee currency. The Live caller currently supplies the instrument quote-currency conversion observation time/rate; do not reuse it for a different fee currency. Add an explicit currency-keyed conversion evidence source if the fee currency differs.
3. Complete remaining-position association quantity updates after each terminal partial close, using exact owner/broker/account/provider-position identity and the existing association fencing mechanism. Preserve the original opening decision/risk/edge/schema/session/worker metadata and keep the association active until exact fresh inventory confirms zero remaining quantity.
4. Complete late-fill/restart recovery, pending-close idempotency review, and provider report consistency fixtures. Keep Binance Spot and COIN-M order status fail-closed.
5. Update this HANDOFF after each completed stage. Do not run builds, tests, compilers, formatters, scripts or CI.


## Delayed fee-pending close persistence — 2026-12-30 — PARTIAL / UNTESTED

- `d22c6b62abf254b26ab2af9b55d70a352603e886` changes the existing `settle_position_close` calculation so a verified execution with both fee fields absent remains a valid immutable fill with `fee=None`. It no longer rejects otherwise valid fill economics merely because provider fee evidence has not arrived.
- The existing `FillJournal` retains `fee_amount=None`, `fee_currency=None`, and zero currently recognized fee contribution. The new `PositionCloseSettlement.fee_reconciliation_pending` flag explicitly distinguishes unresolved fees from a genuinely fee-free/explicit-zero execution. The flag is persisted in the existing settlement summary.
- `21d3eb24f61ba99a3fe6514ebb577c1c971139c1` updates the fee-complete persistence fixture to set the new pending flag explicitly.
- `feabec97e406402e4bb7d933c2be325e1ecb8790` changes the existing Live close reconciliation result to remain `fee_reconciliation_pending` or `partial_close_fee_pending` while any fill lacks fee evidence. It no longer labels such a settlement fully settled.
- The conversion timestamp is no longer globally required when the close contains no foreign-currency fee; foreign-currency fee conversion still requires explicit rate/timestamp evidence when such fee evidence is present.
- No build, test, compiler, formatter, script or CI was run. These changes are **UNTESTED**. No deployment or broker order was performed.

### Still required before delayed-fee reconciliation is complete

1. Implement an authenticated provider execution-history refresh for supported providers and retrieve delayed fee evidence for already persisted executions. Current code does not yet discover or append fees that arrive after the original close reconciliation.
2. Add a dedicated append-only delayed-fee ingestion operation that validates the original fill's owner/broker/account/instrument/provider-position/execution identity, appends exact evidence idempotently, and rejects conflicting evidence.
3. Implement currency-pair-specific fee FX lookup and immutable conversion evidence. The current Live close path still derives its available conversion map from instrument quote-currency metadata; this must not be reused for a different fee currency.
4. Recompute and advance the existing settlement summary monotonically when delayed fee evidence arrives, without changing original fill rows or double-counting fees. Keep fee-pending status until every fill has authoritative fee evidence and required FX evidence.
5. Complete association remaining-quantity updates under the original association fencing generation, late-fill recovery, close idempotency and timing-exit recovery.
6. Add the requested regression fixtures. No tests have been run; do not claim verification.

Latest verified branch head after this handoff update is recorded by the commit returned for this HANDOFF change. Continue on `master` only; do not run builds, tests, compilers, formatters, scripts or CI.


## Authenticated delayed-fee replay and monotonic summary advancement — 2026-12-30 — PARTIAL / UNTESTED

- `695d0727560782f63678702baa16992372fe39fe` permits replay of the same immutable execution economics when provider fee fields arrive later. The original `broker_execution_ledger` fill row is not rewritten; fee-specific fields are excluded from the duplicate economics comparison because fee evidence is stored separately. Settlement summaries now permit a fee-only compare-and-swap advancement when the exact execution set and filled/remaining quantities are unchanged, the prior summary was fee-pending, the new summary has complete fee evidence, and aggregate fees do not decrease. Existing monotonic late-fill advancement remains in place.
- `81bba892ead957396ea7bb1cbf12838eb78175ed` adds `fee_reconciliation_pending` and `partial_close_fee_pending` to the existing durable operation reconciliation retry states. Repeated owner-authenticated operation reconciliation therefore re-queries the provider's authenticated execution history instead of leaving a fee-pending operation permanently idle.
- `19c796c9d689a19bd61cf5b32f3c42306ff02b86` adds `append_delayed_execution_fee_evidence`. It requires the exact persisted fill row and validates owner, broker, account, instrument, internal provider-position association and execution ID before appending immutable fee evidence. The existing settlement persistence path now appends evidence only after the fill row is durably present.
- `53a8244e3cc1dbc5db6549d3e2ab2512515b8201` replaces the old missing-fee rejection fixture with coverage asserting that verified fill quantity/economics are retained and the settlement remains explicitly fee-pending with fee amount/currency unresolved.
- Existing authenticated native execution-history adapters were inspected: Alpaca reads order-linked account activities; Exness reads authenticated deal history; Binance USD-M reads the signed order and paginated signed `/fapi/v1/userTrades` history. The existing Live close reconciliation already calls these adapter methods. This stage connects retries to that existing retrieval path; it does not invent an alternate provider API.
- Binance Spot and Binance COIN-M were not enabled or modified. Alpaca's adapter does not expose a native immutable provider position ID on its fill activity; the delayed fee append is bound to Qoin's exact persisted opening-position association, not a fabricated provider ID.
- No builds, tests, compilers, formatters, scripts or CI were run. All changes are **UNTESTED**.

### Still unfinished

1. Complete fee-currency-specific FX evidence with a trustworthy source identifier, currency pair, positive rate and observation timestamp. The Live conversion map still only has the instrument quote currency; it must not be treated as valid for a different fee currency. Missing FX must keep the fee unresolved rather than reject otherwise verified fill economics.
2. Extend the existing fee evidence record flow so fee amount/currency can be durably appended while its required FX conversion is pending, then append conversion evidence and advance settlement only after both are present.
3. Ensure the settlement summary is reconstructed from immutable fill plus fee and conversion journals after a restart, including the case where the fee journal append succeeded but summary advancement was interrupted.
4. Verify and extend regression coverage for duplicate/conflicting delayed fee reports, delayed FX, restart recovery, out-of-order reports and cross-account isolation. Tests have not been run.
5. Continue exact remaining-position quantity association lifecycle, close dispatch idempotency and worker fencing through timing-exit recovery. Do not mark associations closed until fresh exact-account provider inventory confirms zero.

Latest branch head after this HANDOFF update is the commit returned by the HANDOFF update. Continue on `master` only; do not run builds, tests, compilers, formatters, scripts or CI.


## Fee evidence retained while currency conversion is pending — 2026-12-30 — PARTIAL / UNTESTED

- `318ebc5a22e33f23b2afd0244e66250ce28d1c84` changes close accounting so an authenticated fee amount/currency pair is retained even when no trustworthy fee-currency-to-account-currency conversion is available. The fill journal records the exact fee amount, currency and provider execution observation time, while conversion fields remain absent and the aggregate stays fee-pending. No quote-currency rate is silently substituted for a different fee currency.
- The same change allows immutable fee evidence to be appended before FX evidence exists. Conversion evidence is appended only when both an explicit positive rate and valid observation timestamp are available.
- `e6a243dbfadbd19ad8a7c4e190edce1c73961ca8` updates the foreign-fee regression fixture to assert that fee evidence is retained and the settlement remains pending when FX evidence is missing.
- These changes are **UNTESTED**. No prohibited build/test/format/script/CI commands were run.

### Remaining implementation gaps

1. Provide a trustworthy fee-currency FX evidence source with an explicit source identifier, currency pair, positive rate and observation timestamp. Do not infer this from the instrument quote conversion unless the fee currency equals the quote currency and the source is valid for that exact pair.
2. Connect a real account-scoped FX resolver to delayed-fee recovery; persist conversion evidence after fee evidence and monotonically advance the existing settlement summary.
3. Ensure restart recovery reconstructs pending fee/FX status from immutable journals and does not require a new close request to trigger retry. Existing owner-authenticated operation retrieval retries native execution history; a dedicated durable recovery worker remains unconnected.
4. Complete late-fill, association remaining-quantity lifecycle, close idempotency/fencing and timing-exit recovery.


## Adaptive Mechanics prior-bar relationship application — 2026-12-30 — UNTESTED

- Commit: `d1e26ea94da440d39c7cc38ba277b347c102cfaf` — `Enforce previous-completed-bar hierarchy relationship inputs`.
- `backend/rust-axum/src/adaptive_vector_hierarchy.rs` now persists a compact `previous_layer_values` directional vector in the existing hierarchy learner checkpoint.
- Feeder-to-feeder and mainstream-to-mainstream learned relationship application now reads source coordinates from the previous completed observation, while target coordinates come from the current observation. The source vector is advanced only after current targets and the current market aggregate are calculated, preventing same-pass order-dependent propagation.
- Missing prior source coordinates remain absent and contribute no influence. The prior vector is schema-validated during checkpoint restoration and retained selectively during schema migration.
- This is a causal-ordering correction for the currently implemented feeder and mainstream relationship categories. It does **not** complete the remaining cross-layer relationship categories or provider/consumer integration.
- No build, compiler, formatter, test, script or CI was run. The change is **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Extend the existing persisted relationship state so source-backed feeder, mainstream and market-aggregate nodes can form validated cross-layer relationships, while preserving legacy checkpoint migration. Train candidates only from matured edge samples containing both endpoints, apply signed influence from the prior completed layer vector to the current target, normalize active incoming weights per target, and keep unsupported/missing endpoints unavailable. Then integrate and persist the resulting links through account/workflow-scoped live, paper and backtest hierarchy checkpoints. Do not run builds, tests, compilers, formatters, scripts or CI.


## Exact fee-to-FX journal identity binding — 2026-12-30 — PARTIAL / UNTESTED

- `597063b324e91d14a6b89b318a84325f2da1d2d0` initially introduced a fee-to-FX identity check but used an invalid attempt to derive the fee collection from the FX collection. This intermediate commit was immediately superseded; do not treat it as a valid implementation.
- `6802f37555a50a5f0c02759ee4cd443f47994325` corrects the API to receive the existing immutable fee-evidence collection explicitly. Before appending FX evidence, it now requires a fee record matching the exact owner, broker, account, instrument, provider-position association, execution ID and fee currency. It normalizes the fee/account currency pair before writing the immutable FX row and retains exact-replay/conflict rejection.
- The MongoDB integration fixture now uses a separately persisted EUR fee record for the FX idempotency/conflict case, rather than attaching EUR conversion evidence to an unrelated USD fee record.
- No builds, tests, compilers, formatters, scripts or CI were run. This code and fixture are **UNTESTED**. No deployment or broker order was performed.

### Remaining work — overall task is not complete

1. Add a trustworthy source identifier to immutable FX evidence and implement the actual account-scoped resolver for the exact fee-currency/account-currency pair. Current instrument-spec quote conversion is not sufficient provenance and must not be substituted for an unrelated fee currency.
2. Connect delayed FX retrieval and immutable conversion append to summary recomputation/monotonic CAS. Recover fee append, FX append and summary advancement independently after interruption.
3. Connect pending fee/FX records to an existing autonomous durable worker with restart discovery, bounded backoff, owner/account checks and lease/fencing checks before every mutation.
4. Complete provider-specific late fee retrieval, exact remaining-position association quantity lifecycle, partial-close/timing-exit recovery, close dispatch idempotency and late-fill extension.
5. Add the remaining isolated fixtures for stale/source-mismatched FX, interrupted summary advancement, restart recovery, multiple partial closes, late fills, stale fencing and cross-account isolation.

Continue on `master` only. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics unified cross-layer relationship expansion — 2026-12-30 — UNTESTED

- `2b595bd79b9ddd62001320ebaf097c3c0408efdc` expands the existing feeder-target relationship collection from same-parent feeder pairs to feeder pairs across all mainstream families.
- `b60eb4af4412de5053e37f6f442e39fba645bcf0` expands legacy feeder-only checkpoints in place, preserving compatible learned coefficients and validation evidence while initializing new candidates.
- `75228f910173aadac7f90194b130fde777f4c8e3` extends the existing two relationship collections to represent the single directed feeder/mainstream/market node network, partitioned by target layer. Feeder targets can receive feeder, mainstream and market sources; mainstream and market targets can receive feeder, mainstream and market sources. Self-links are excluded. Relationship candidates are trained from the exact endpoint values captured with the matured edge sample.
- `96b2e0a4a447c28d311138173b5a3b785f35aa53` adds cross-layer identity validation, incoming-weight validation for the market target, and legacy checkpoint expansion.
- `8cee9d2736a11b4a5a864852d938e60ae11b7452` adds a cross-layer candidate/training regression fixture.
- `7b2485cb2ec413a92e0f80c38f3c7684f3947065` adds a prior-bar cross-layer application regression fixture and schema-migration fingerprint safeguards.
- `fd42f6c082e21979d53e923d612eca43491bee93` adds an optional exact market aggregate coordinate to pending edge outcomes. The previous approximation from an unweighted mainstream mean was removed: market-target relationships are trained only when the exact market coordinate is supplied. Existing queue APIs remain backward-compatible and do not fabricate this value.
- The unified candidate graph is represented by the existing persisted `feeder_relationships` and `mainstream_relationships` collections, not a parallel relationship graph. Active incoming weights are normalized independently for each target. The current source vector is advanced only after all current targets are calculated; all learned link application reads the previous completed observation.
- Remaining integration: update the real account/workflow outcome-queue call sites to supply the exact `market_directional_value` through `queue_edge_outcome_with_market`, and verify every live, paper, Poke and backtest checkpoint uses the same isolated learner instance. Inspect provider source coverage and outcome attribution before claiming end-to-end completion.
- No build, compiler, formatter, test, script or CI was run. All code and added regression fixtures remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Trace every actual pending-edge queue call site and pass the exact decision snapshot's feeder values, mainstream directional values and `market_directional_value` into the same workflow/account-scoped hierarchy checkpoint. Ensure the outcome is matured only against that exact captured decision, then verify the resulting cross-layer weights are restored and consumed by the matching live, paper, Poke or backtest worker. Continue provider feeder source inventory and real consumer integration. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics exact market outcomes and relationship lifecycle — 2026-12-30 — UNTESTED

- `83f1df3a81c1828a532888abd615743f385b31cb` updates `provider_feeder_adapter.rs` so account/workflow outcome queueing captures the exact `market_directional_value` from the stored decision snapshot and persists it through `queue_edge_outcome_with_market`. Existing pending samples without a market coordinate remain immutable and idempotent; they are not retroactively rewritten.
- `a3c1859b2b811c6ab8b82055cdc0a2dfc1957fa8` aligns prior-bar feeder and mainstream source coordinates with the raw normalized/directional features captured for the decision. Learned influence is applied to the current target, but adjusted target values are not recursively fed back as source features. The exact quality-weighted market aggregate remains its own captured coordinate.
- `d06a125b1c8bd91241046863056d4015d4260be8` updates relationship partition documentation and base-source regression assertions.
- `7247a435666d84e96dc9aa3b119ceb681f9b8c91` corrects expanded graph checkpoint validation and accepts market-only pending evidence.
- `05308b4e4140f9bcb2ddb4f7099babfb1c42b261` adds distinct matured-outcome counts, last-evaluated timestamps, missing-endpoint counters and relationship lifecycle reasons.
- `ba290e325fa77d584297cf9f076a74965952bfb2` transitions active/candidate relationships to `stale` after three consecutive completed observations without both required endpoints; recovered data returns the link to candidate with zero weight until it is revalidated.
- `8a8797b6660f399016685191cfcbc5a32ac65217` validates stale/deactivated lifecycle metadata in persisted checkpoints.
- `0179b77e746d1acb47749cc2e84a9c034555550f` and `1195bb0d967d567119df9130fc1be65213afa62e` add and correct the stale-link recovery regression fixture.
- `d86e2c2b7b5a5cb83995717fcc2a36ba39620235` preserves relationships whose endpoints or normalization contract are removed/changed as `deactivated` entries inside the existing relationship collections; they have zero weight and cannot influence current targets.
- `a068eb291a028f0c4be41da258a752e54af693c1` bounds retained deactivated history and adds a schema-retirement checkpoint regression fixture.
- The existing collections now hold one directed network partitioned by target layer: feeder targets accept feeder/mainstream/market sources; mainstream and market targets accept feeder/mainstream/market sources. Candidate fitting and held-out validation remain tied to exact matured endpoint samples. All active incoming weights are normalized per target. Relationship application reads prior completed source coordinates only.
- No build, compiler, formatter, test, script or CI was run. All code and regression fixtures remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Finish full account/workflow consumer integration and evidence. Confirm every live-account, AppHeader Poke, instrument-card Poke, scanner-paper and backtest hierarchy path captures the same exact snapshot features, queues and matures only its own edge outcome, restores the same account/workflow checkpoint after restart, and consumes the learned cross-layer outputs in its next decision. Then inspect every provider adapter's real reducer fields against the canonical feeder source inventory and fail closed for unsupported mappings. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics workflow outcome integration — 2026-12-30 — UNTESTED

- `4bfe2e78ecb7e9d17d1c85ceabbd1c60f11ad18c` updates state-paced backtests to queue the exact hierarchy feeder values, base mainstream directional values and market aggregate with `queue_edge_outcome_with_market`. It no longer queues feeder-only labels. The feeder eligibility predicate is source-available and positive-quality, matching the provider workflow path.
- `adcf8dbef16af85556774805fdedb1659a90df32` removes the now-unused hierarchy-schema binding in that backtest queue path.
- `256af859e1769a3335c2321a4882a54f505a35ea` fixes account-live outcome scaling: raw net directional basis points are converted to the learner's bounded signed reward `tanh(net_bps / 20)` before maturity. The separate live event path already used this bounded reward; Poke outcomes also emit the bounded reward.
- `924d01b12a8a1b26e05d804cfc4ef5b4e6abef89` aligns backtest feeder-quality eligibility with live hierarchy outcome capture.
- Confirmed current consumer paths: account live uses owner/broker/account/instrument-derived workflow IDs; AppHeader Poke, instrument-card Poke and scanner-paper use their own workflow IDs through `sync_poke_workflow_outcomes`; provider queueing captures exact feeder/mainstream/market features from each workflow's persisted hierarchy snapshot; state-paced backtest owns an isolated in-memory learner and now captures the same feature layers. Live account, Poke and scanner workflows persist separate MongoDB hierarchy checkpoints.
- The hierarchy's feeder and mainstream relationship maps now apply learned cross-layer influence to the actual hierarchy snapshot consumed by Adaptive Mechanics. Prior sources use the captured base feeder/mainstream coordinates; market source uses the exact quality-weighted aggregate. Missing endpoints suppress influence and transition active/candidate links to stale after three completed observations. Compatible schema migrations preserve weights; removed/incompatible links remain as zero-weight deactivated history within the same collections.
- No build, compiler, formatter, test, script or CI was run. All code and regression fixtures remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Inspect the complete provider adapter/reducer inventory and all remaining backtest/report persistence consumers. Confirm the canonical feeder source mappings are actually populated by each supported provider reducer and that schema migrations, stale/deactivated relationship history, and workflow checkpoints survive MongoDB restart/restore without cross-account or cross-workflow leakage. Do not run builds, tests, compilers, formatters, scripts or CI.


## Provider feeder source inventory and capability correction — 2026-12-30 — UNTESTED

- `7ef2ab77c801be7bcd5a03f56376e6730718cf82` removes built-in OANDA Adaptive feature claims. The inspected OANDA broker adapter exposes quote snapshots but no path that converts them into accepted canonical `MarketEvent` values consumed by the `SymbolState` reducer. OANDA remains a broker adapter; its Adaptive features fail closed until that ingestion path exists.
- An initial module-only inspection incorrectly treated Binance Options depth parsing as scanner-only. Inspection of `scanner_hierarchy.rs` confirmed that the public scanner parses options trades and depth snapshots and publishes both trade and book events through the canonical event reducer. `584dfff21d6e47f2417de70a2610a515a74f52b2` temporarily removed options spread; `a900af00254dd296597858c0122f3c0b5be82cab` restores it based on the actual scanner ingestion path. The options feature contract is derivative order flow, liquidity spread and realized volatility; implied volatility and put/call pressure remain unsupported.
- Source-backed provider inventory from the actual adapter/event reducer paths:
  - Binance Spot: aggregate trade events feed signed order-flow imbalance, signed quote flow, EWMA return and event intensity; supports order-flow imbalance and realized volatility.
  - Binance USD-M and COIN-M: trade events feed derivative order flow and realized volatility; funding/mark-price events feed funding rate; open-interest events feed relative open-interest change. No liquidation feature is advertised without a corresponding provider event source.
  - Binance Options: scanner-ingested signed trades and validated top-of-book events feed derivative order flow, spread and realized volatility. No chain-derived implied-volatility or put/call feature is advertised.
  - Alpaca: completed bar events feed return/volatility observations; only realized volatility is advertised.
  - Exness: accepted quote/book events feed spread and price-return observations; the rolling return history feeds session momentum. Only liquidity spread, realized volatility and session momentum are advertised.
  - OANDA: no Adaptive feature is advertised until its broker quote snapshots are wired into the canonical MarketEvent reducer.
  - IG/cTrader and other descriptors without a registered source-backed Adaptive contract do not receive invented feeder mappings.
- Canonical source extraction and freshness contracts remain in `provider_feeder_adapter.rs`: EWMA/order-flow/signed-quote-flow/event-intensity/liquidation sources 60 seconds; session momentum 60 minutes; spread/liquidity/basis 30 seconds; funding 15 minutes; open-interest change 5 minutes. Measurement normalization preserves each feeder's declared centre, scale and polarity; signed quote flow, funding, open interest and liquidation inputs are finite-checked, while source-specific range checks apply to volatility, event intensity, spread, liquidity imbalance and order-flow imbalance.
- Current provider capability registration is fail-closed: unsupported source mappings remain unavailable and do not become zero or neutral observations. `futures_basis_carry` remains unfeedered because mark/last premium is not a validated spot-versus-futures basis contract.
- `d8b7bdad4047e937eac4b1c0d10bf9a79c837b4a` prevents delayed matured labels from reactivating stale/deactivated relationships. `43622774ef59f9befbd4c0134073cdde1ab105dc` completes lifecycle checkpoint validation for both relationship target partitions. `f6f2712d769f544ef757ae8788bb47ac1202ac02` binds market relationship compatibility to the schema fingerprint and clarifies prior-bar source semantics.
- No build, compiler, formatter, test, script or CI was run. All code and regression fixtures remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Complete the remaining integration proof by tracing each supported provider's actual live and historical event publisher into the canonical reducer, then verify all live, paper, Poke and backtest consumers use the same source-backed hierarchy schema and account/workflow-isolated checkpoint. Correct any capability that has no publisher path; do not add a source or claim coverage based only on a parser or advertised feature list. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics cross-layer propagation — 2026-12-30 — PARTIAL / UNTESTED

- `backend/rust-axum/src/adaptive_vector_hierarchy.rs`: corrected the completed-bar source checkpoint so it stores each feeder's interconnected directional output and each mainstream's post-relationship directional output, rather than storing the pre-link base values.
- This closes a propagation gap in the existing unified directed hierarchy: an active feeder-to-feeder or feeder-to-mainstream influence can now become a source for other eligible relationships on the following completed bar; mainstream relationship influence can likewise propagate downstream on a later completed bar.
- The market aggregate remains derived from the current adjusted mainstream values and is captured for the next completed bar.
- Causality is preserved: the prior source vector is captured before the current calculation, all current targets are calculated from that immutable prior vector, and only then is the fully interconnected current output checkpointed. No same-bar recursive propagation is introduced.
- Existing relationship state, held-out validation, normalized incoming weights, signed influence, account-scoped hierarchy checkpoint architecture, and MongoDB persistence were not replaced.
- Commit: `424d600d233b82eb7e0379140614b91eea14d7ad` — `Propagate learned hierarchy influence across completed bars`.
- No build, compiler, formatter, test, script or CI was run. This change is **UNTESTED**. No deployment or real broker order was performed.

### Next implementation action

Continue the full Adaptive Mechanics completion scope. Add regression coverage proving feeder and mainstream learned influence propagates to downstream targets exactly one completed bar later, never in the same calculation pass; then trace and close outcome attribution, account/workflow isolation, provider feeder extraction coverage and all live/paper/backtest consumers. Preserve the no-build/no-test/no-formatter/no-script/no-CI restriction.


- Regression source update: `adaptive_vector_hierarchy.rs::cross_layer_links_apply_previous_bar_sources_to_current_targets` now asserts that the next-bar source checkpoint contains the interconnected feeder output (`-0.5`) and adjusted mainstream output (`0.5`), rather than their pre-link base values. This is source coverage only and remains **UNTESTED**.
- Commit: `edb6882ea832056b7a88766a8a253cb47052061d` — `Assert one-bar cross-layer influence propagation`.


## Fee FX provenance and quote-rate isolation — 2026-12-30 — PARTIAL / UNTESTED

- `5b1f401c31c27e0f5c320f50590f546a5f23a9bb` adds a required `source_id` to immutable `ExecutionFeeConversionEvidence`. Persistence rejects missing provenance, non-positive rates, invalid timestamps, and any same-currency evidence that does not use exactly one with the explicit `same_currency_identity` source. The existing integration fixture identifies its EUR/USD test source explicitly.
- `04f86da2f45a4ffceaafd22f1952341c533e00d0` removes the Live close path's implicit insertion of instrument quote-currency conversion into the fee conversion map. Instrument quote conversion remains used for execution price/PnL economics, but is no longer silently treated as fee-currency conversion. Foreign-currency provider commissions therefore remain fee-pending until exact source-backed fee FX is available.
- These changes intentionally fail closed; they do **not** implement a market FX resolver or delayed FX recovery. No trustworthy live FX source identifier/pair/rate/timestamp is yet wired to fee recovery.
- No build, test, compiler, formatter, script or CI was run. Code and fixtures are **UNTESTED**. No deployment or real broker order was performed.

### Remaining work — overall fee recovery task remains incomplete

1. Discover and integrate an actual account-scoped FX source capable of returning the exact fee-currency/account-currency pair with provider/source ID, positive rate and observation timestamp; enforce freshness and future-time rejection.
2. Connect this resolver to delayed authenticated fee recovery, append source-backed conversion evidence idempotently, reconstruct fee totals from immutable journals and advance summaries monotonically with CAS.
3. Connect pending fee/FX settlements to a restart-discoverable existing durable worker with bounded retry/backoff and owner/account/lease/fencing validation before every mutation.
4. Complete provider-native late fee history recovery, remaining-position association lifecycle, repeated partial closes, cancellation confirmation, close dispatch idempotency and late-fill recovery.
5. Add remaining regression fixtures for stale/source-mismatched FX, restart and interrupted-summary recovery, repeated partial closes, late fills, stale fencing and cross-account isolation.

Continue on `master` only. Do not run builds, tests, compilers, formatters, scripts or CI.


## Fee FX identity conversion guard — 2026-12-30 — PARTIAL / UNTESTED

- `42f5b5696cf9e030e076366f3f921379eebd03e3` corrects the settlement journal path so it attempts to append `same_currency_identity` evidence only when the immutable provider fee currency exactly matches the settlement account currency. The identity rate must be exactly one. Foreign-currency fees are no longer routed through an identity-source append attempt; they remain unresolved until a real exact-pair FX source is integrated.
- This corrects a source-level inverted currency condition in the fee-evidence append path. It does not implement a foreign-currency resolver, source freshness policy, autonomous restart worker, summary reconstruction/CAS, or the remaining provider/position lifecycle work.
- Repository interfaces inspected include `InstrumentSpec.price_currency_to_account_rate` and its observation timestamp, account snapshots, provider execution reports, and commission-schedule capability. The instrument conversion is scoped to instrument quote currency and is not a valid general fee-currency source. No authenticated exact fee-currency/account-currency FX quote interface was established in the inspected paths; no provider/source ID was fabricated.
- No build, test, compiler, formatter, script or CI was run. This change is **UNTESTED**. No deployment or real broker order was performed.

### Remaining work — overall fee recovery task remains incomplete

1. Locate or implement a genuinely authenticated provider/account-scoped exact currency-pair quote source, with trustworthy source identity, observation timestamp and freshness/future-time checks.
2. Connect delayed Alpaca, Exness and Binance USD-M fee reports to that resolver without assuming Alpaca fee currency is USD.
3. Append FX evidence only for exact fee identity/pair; reconstruct settlement fees and net realized P&L from immutable journals; advance summaries through guarded monotonic CAS.
4. Add restart discovery and bounded retry/backoff in an existing durable worker, with owner/account/broker/lease/fencing validation before each mutation.
5. Complete repeated partial-close association/inventory convergence, late-fill and cancellation-confirmation recovery, dispatch idempotency, and the requested isolated fixtures.

Continue on `master` only. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics matured-outcome atomicity — 2026-12-30 — PARTIAL / UNTESTED

- `8972cc7c87087202666ff20ce5b0c85111a632cf` changes `HierarchicalVectorLearner::mature_edge_outcome` to apply a matured label against a cloned candidate learner and publish the candidate only after feeder influence, feeder-target relationships and mainstream/market-target relationships all update successfully.
- This prevents a corrupt/missing relationship state or another learner invariant error from removing the only pending causal sample or partially incrementing feeder counters/relationship evidence. The pending sample remains available for repair and retry; a successfully applied sample is removed exactly once, so replay returns `false` and cannot train twice.
- `29b0098deab7c128e48c570a53c4e69ccc1a9fde` adds source-level regression coverage for a missing feeder relationship: the failed maturity leaves pending evidence and all existing weights/counters unchanged; restoring the schema-derived relationship permits the same pending label to mature once.
- This is an in-memory learner transaction boundary. The owning workflow still must persist the resulting checkpoint and outcome-consumption state atomically/durably at its MongoDB boundary; this commit does not establish cross-document MongoDB transaction semantics.
- No build, compiler, formatter, test, script or CI was run. The implementation and regression fixture remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Trace every production call to `mature_edge_outcome` and the MongoDB checkpoint/outcome queue writer. Make matured-label consumption and the updated account/workflow hierarchy checkpoint durable as one idempotent operation (transaction where supported, otherwise a fenced single-document aggregate/CAS outbox protocol). Verify restart/replay cannot lose a pending outcome or apply it twice. Then add outcome-trained per-mainstream variable influence only if the current authoritative decision aggregation lacks it; preserve the existing directed relationship graph and do not create a second learner. Keep live, paper, Poke and backtest workflow identities isolated. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics mainstream variable outcome weights — 2026-12-30 — PARTIAL / UNTESTED

- `ac41aa56b62b83abc2ac88f52ddde8fce36e0dca` connects matured per-variable directional outcomes to the existing normalized mainstream-variable importance weights in `AdaptiveRelationshipState.variable_registry`.
- After a matured label updates signed per-variable coefficients, each variable's non-negative importance score blends its prior normalized share with the absolute learned coefficient. The blend confidence is derived only from that variable's own matured observation count (`count / (count + 8)`); unavailable/unobserved variables retain their prior share.
- Scores are normalized across the complete variable universe, remain in `[0,1]`, and sum to one when the existing registry has nonzero total weight. Signed direction remains exclusively in `directional_weights` / `signed_influence`; normalized importance is a separate non-negative coordinate consumed by the existing Mechanics score.
- The directional training regression now checks that a matured outcome changes normalized mainstream-variable importance while preserving range and sum invariants. This fixture is **UNTESTED**.
- No build, compiler, formatter, test, script or CI was run. No deployment or real broker order was performed.


## Adaptive Mechanics MongoDB observation checkpoint fencing — 2026-12-30 — PARTIAL / UNTESTED

- `8965d7be010e30f1a93bdecb22147ddaf90f41aa` adds an optimistic compare-and-set fence to `provider_feeder_adapter::observe_and_persist`.
- Existing checkpoint updates now match the exact prior schema fingerprint, completed-event timestamp and event ID. A concurrent worker that advanced the checkpoint causes the stale writer to fail and retry rather than overwrite a newer hierarchy learner, queued outcome or matured relationship state.
- Initial checkpoint creation is accepted only when MongoDB reports an upserted record. Existing-checkpoint writes require exactly one matched document.
- This complements the existing single-document matured-outcome update, whose filter requires the exact pending edge/decision sample and whose replacement atomically stores the updated learner plus maturity metadata.
- No build, compiler, formatter, test, script or CI was run. Source remains **UNTESTED**; no deployment or real broker order was performed.


## Exact account-scoped fee FX quote validation — 2026-12-30 — PARTIAL / UNTESTED

- `c92b261a8bcf906175fa2accc8f4df06de71bc5b` adds `AuthenticatedAccountFxQuote` and `resolve_account_scoped_fee_fx_rate` to the existing `execution_accounting.rs` module; no parallel accounting engine was introduced.
- The resolver validates owner, broker, account, exact fee-currency base and account-currency quote pair, non-empty source identity, positive rate, positive observation time, future-time rejection and a 30-second maximum quote age. Same-currency conversion returns exactly one with `same_currency_identity`.
- Source-level regression coverage was added for exact pair acceptance, same-currency identity, wrong pair, wrong account, stale quote, future timestamp, invalid rate and cross-owner rejection. This fixture is **UNTESTED** because the requested no-test restriction was respected.
- Provider adapter inspection confirmed the current fee-history mappings: Alpaca accepts only explicit `fee_currency` alongside its fee/commission amount and rejects incomplete pairs; Exness preserves explicit commission/fee currency and rejects incomplete pairs; Binance USD-M preserves the native `commissionAsset`. No Alpaca USD fee-currency fallback was introduced. Binance USD-M and Exness still have provider-native account/instrument conversion fields, but those fields are not proof of an arbitrary fee-currency/account-currency FX pair.
- Important limitation: the new resolver is a strict validation boundary, not yet a connected authenticated FX retrieval implementation. No existing provider method was found that returns a source-backed exact fee-currency/account-currency quote for these three adapters. It would be unsafe to label an instrument quote conversion or an unrelated market price as that source. Foreign-currency fees therefore remain pending until a real source adapter is integrated.
- No build, test, compiler, formatter, script or CI was run. No deployment or real broker order was performed.

### Remaining work — overall fee recovery task remains incomplete

1. Implement a real authenticated exact-pair FX retrieval path, using a documented provider endpoint or an already-connected market-data source that proves the exact pair, source identity and observation time. Connect it to the resolver; do not manufacture source IDs.
2. Append its returned evidence to the existing immutable FX collection after verifying the exact persisted fee identity and pair. Enforce idempotency/conflict rejection and freshness at persistence time.
3. Reconstruct fees and net realized P&L from immutable fill/fee/FX records; advance settlement summaries through guarded monotonic CAS and independently recover interrupted append/advance stages.
4. Add restart discovery and bounded retry/backoff to an existing durable worker, verifying owner, broker, account, lease and fencing generation before every mutation.
5. Complete repeated partial-close association/inventory convergence, late-fill and confirmed-cancellation recovery, close dispatch idempotency, and remaining isolated fixtures.

Continue on `master` only. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics outcome/checkpoint lost-update fencing — 2026-12-30 — PARTIAL / UNTESTED

- `e285353f94d60d52c7ea906863815a656feb0f55` extends hierarchy checkpoint compare-and-set to include the exact pre-update BSON learner document for observation, outcome-queue and outcome-maturity writes.
- This closes the race left by event-cursor-only fencing: queue/maturity operations can mutate the learner without advancing the provider event cursor, so a concurrently prepared observation could otherwise overwrite and erase those changes. Queue and maturity writes now also reject stale learner snapshots; maturity retains its exact pending edge/decision predicate.
- The hierarchy schema, latest snapshot, learner state and provider event cursor remain in the same MongoDB checkpoint document. Each successful write replaces the learner only if the exact prior learner and expected event identity still match.
- Conflicts fail closed and require the caller to retry from the latest checkpoint. No cross-document transaction is needed for these learner mutations because the causal sample and all hierarchy learner state share one document.
- No build, compiler, formatter, test, script or CI was run. Source remains **UNTESTED**. No deployment or real broker order was performed.


## Immutable fee FX persistence freshness enforcement — 2026-12-30 — PARTIAL / UNTESTED

- `5922d5e3f427089ed297dbfe8e36561c3e705edc` adds `persist_execution_fee_conversion_evidence_at` to the existing immutable fee-conversion persistence path. The existing public persistence function now delegates with the current UTC timestamp.
- Foreign-currency FX evidence is rejected at the persistence boundary when its observation is in the future or older than `MAX_ACCOUNT_FEE_FX_AGE_MS` (30 seconds). Same-currency identity evidence remains rate-one and does not depend on a market quote freshness window.
- The persistence fixture now exercises accepted fresh evidence, exact replay, conflicting rate evidence, stale evidence and future evidence through the deterministic timestamped entry point. These fixtures are **UNTESTED**; no test command was run.
- The exact fee record is still verified by owner, broker, account, instrument, provider position, execution ID and fee currency before append. Unique identity and exact-document replay comparison remain in place.
- No actual authenticated FX retrieval source was found in the inspected provider adapter interfaces. The Alpaca data API requests are credential-authenticated but its existing adapter does not expose a verified FX-pair quote endpoint. Exness exposes authenticated instrument quotes, but no verified generic currency-pair lookup/catalogue contract has been established. Binance USD-M's public ticker is not an authenticated account-scoped FX source. None is relabelled as arbitrary fee FX.
- Consequently, this stage strengthens immutable persistence but does **not** connect foreign fee recovery to a real FX source. Foreign-currency commissions remain pending; no guessed rates or fabricated source identifiers are introduced.
- No build, test, compiler, formatter, script or CI was run. No deployment or real broker order was performed.

### Remaining work — overall fee recovery task remains incomplete

1. Establish a documented authenticated exact-pair FX source for each supported provider/account, or integrate a separately credentialed FX data provider only after its real account ownership, source identity, exact pair and observation metadata are represented in Qoin's account model.
2. Connect provider FX retrieval to the resolver and delayed commission reconciliation without substituting instrument conversion.
3. Reconstruct fee totals and net realized P&L from immutable journals; advance settlement summaries with guarded monotonic CAS and recover each append/advance interruption independently.
4. Add restart-discoverable bounded retry/backoff in an existing durable worker, with owner/broker/account/lease/fencing validation before every mutation.
5. Complete partial-close association, inventory convergence, late-fill/cancellation recovery, close idempotency and the remaining isolated fixtures.

Continue on `master` only. Do not run builds, tests, compilers, formatters, scripts or CI.


## Adaptive Mechanics exact decision-vector attribution correction — 2026-12-30 — PARTIAL / UNTESTED

- `0d1fffe14189c06a2695cd597c2b1988dec7ce8e` corrects the provider-fed hierarchy queue to capture `MainstreamVectorValue.directional_value`, the post-relationship output actually passed into the decision. It no longer prefers `base_directional_value`, which would train downstream relationships from a different pre-network value than the decision consumed.
- `d60bfbb42ed94d4f2c709049f5afa5e4ba411cf8` applies the same correction to the authenticated account-session adaptive window path. It now captures only available, positive-quality, finite feeder measurements; post-relationship mainstream outputs; the market aggregate; the exact captured source-layer vector; and its source event timestamp. It uses the existing `queue_edge_outcome_with_source_snapshot` path rather than the reduced feeder/mainstream-only overload.
- `94f2b57a05c27861367193a1600e6c69214c41b7` adds regression coverage for exact adjusted mainstream/source-layer/market coordinates surviving checkpoint restore, identical duplicate queue delivery, and rejection of a duplicate whose mainstream vector conflicts with the original decision-time vector.
- `5cb73a00c4590085a68ca0849db049b9ab712b3d` adjusts the regression fixture to clone the restored pending sample before exercising the mutable duplicate-queue operation.
- Account worker workflow identity remains encoded from owner UID, broker ID, account ID and instrument ID by `adaptive_mechanics_workflow_id`; hierarchy checkpoints additionally partition by workflow, instrument, venue and schema fingerprint. The live worker's account-scoped decision/outcome path and the separate Poke/backtest paths still require a complete consumer-by-consumer lifecycle proof.
- This stage corrects an actual causal-attribution mismatch but does not prove every provider publisher, fill/exit edge case, scanner-paper workflow, Poke workflow, backtest checkpoint, or Mechanics/Archive display is fully integrated.
- No build, compiler, formatter, test, script or CI was run. Source changes and regression fixtures remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Continue the live account worker's full decision-to-fill-to-net-outcome path and reconcile the directional learner checkpoint with the hierarchy checkpoint. Confirm the same immutable decision identity and maturity boundary feed both; ensure partial fills/closes, cancellation and delayed settlement do not mature from provisional or un-attributable evidence. Then independently trace AppHeader Poke, instrument-card Poke, scanner-paper and backtest checkpoint persistence/replay, verifying that each uses its own workflow key and never shares live learner state. Keep provider capability claims tied to actual publishers. Do not run builds, tests, compilers, formatters, scripts or CI.


## Authenticated broker FX contract and Alpaca exact-pair source — 2026-12-30 — PARTIAL / UNTESTED

- `3828716eb1ce4ad9e325bfabcd7000e91019aa8b` adds the broker-neutral `BrokerFxQuote` data contract and `BrokerAdapter::authenticated_fx_quote`. The trait default is fail-closed; adapters cannot silently reuse instrument quotes or claim FX capability without an explicit implementation.
- `12f6c0da38c20cf983b4e0617e349abcba423bd7` implements the exact-pair path for Alpaca using its authenticated market-data request path and the documented `GET /v1beta1/forex/latest/quotes` endpoint with `currency_pairs=BASE/QUOTE`. It loads the linked owner's encrypted Alpaca credentials for the requested account, verifies the active connection/environment and provider account ID, requires the exact requested pair in the response, validates positive non-crossed bid/ask, derives the midpoint, and preserves the provider observation timestamp. The source identifier names the actual Alpaca endpoint.
- `5f3efff17f8535a79dee1ff9c4736712af1bf9ed` adds `resolve_broker_fee_fx_quote`, adapting the broker contract result into the existing strict account-scoped accounting resolver without dropping owner, broker, account, pair, source, rate or timestamp.
- Exness and Binance USD-M intentionally inherit the fail-closed default. Their currently inspected quote surfaces are instrument-oriented or derivatives market endpoints and have not been proven to supply an arbitrary exact fee-currency/account-currency pair. No source ID or FX rate was fabricated for them.
- This stage establishes a real authenticated exact-pair quote source and the shared resolver bridge, but it does **not yet connect FX retrieval into the live close settlement flow**. Foreign Alpaca fees can still remain pending until the close flow calls this method, validates the returned quote, and appends source-backed conversion evidence after the exact immutable fee record exists.
- Durable pending-fee restart worker, immutable summary reconstruction/CAS, independent recovery of append/advance interruptions, and full position association/late-fill/cancellation lifecycle remain outstanding.
- No build, test, compiler, formatter, script or CI was run. The code and any source-level fixtures remain **UNTESTED**. No deployment or real broker order was performed.

### Next implementation actions

1. Connect `BrokerAdapter::authenticated_fx_quote` to the existing `live_execution.rs` close reconciliation. For every foreign fee currency, request the exact account-scoped pair, call `resolve_broker_fee_fx_quote`, and preserve the returned rate and observation timestamp.
2. After `persist_position_close_settlement` appends the immutable fee evidence, append the corresponding `ExecutionFeeConversionEvidence` with the real source ID and exact quote timestamp. Keep fee evidence pending when the adapter returns Unsupported or any validation fails. Never promote a settlement summary before its FX evidence is durable.
3. Add isolated adapter fixtures for Alpaca exact-pair response parsing, owner/account mismatch, missing pair, crossed/invalid prices, stale/future timestamps and source identity.
4. Implement provider-native exact-pair support for Exness or Binance USD-M only after confirming official authenticated endpoint semantics; otherwise retain fail-closed behavior.
5. Reconstruct fee totals/net realized P&L from immutable fill/fee/FX journals, with monotonic CAS summary advancement and independent restart recovery.
6. Integrate pending FX/fee records into an existing durable worker with bounded backoff and owner/account/broker/lease/fencing checks before every mutation.
7. Complete repeated partial-close association, inventory convergence, late-fill/cancellation recovery, close-dispatch idempotency and remaining isolated fixtures.

Continue on `master` only. Do not run builds, tests, compilers, formatters, scripts or CI.


## Live execution-to-Adaptive-Mechanics reconciliation trace — 2026-12-30 — BLOCKED / UNTESTED

- Inspected current `master` at `ad0ca372562cedce0982b311fe05245e2aae89b7`, including `live_execution.rs`, `execution_accounting.rs`, `provider_feeder_adapter.rs`, `adaptive_vector_hierarchy.rs`, and `instrument_workers.rs`.
- Confirmed the authenticated live close path validates the exact opening account association and provider position, reconciles provider execution reports against the pre-close quantity, and persists immutable execution rows plus a close settlement. Incomplete fills, unconfirmed provider states, and position quantity mismatches remain pending rather than being represented as final settlement.
- Confirmed `PositionCloseIdentity` preserves the opening Mechanics decision, risk-plan, schema, edge, session generation, worker fencing generation and association fencing generation. The persisted settlement and fill rows retain this attribution.
- Confirmed hierarchy maturity is implemented in `provider_feeder_adapter::mature_edge_outcome_for_workflows` with an exact edge/decision predicate and a MongoDB compare-and-set over the original learner document and event cursor. However, the inspected `live_execution.rs` contains no call to this maturity function and no live close-to-hierarchy outcome bridge. Therefore live close evidence is not yet proven to train the opening account's hierarchy learner.
- Confirmed the live close path currently passes an empty fee-conversion map to `settle_position_close`. This intentionally leaves foreign-currency commissions pending. Alpaca has an authenticated exact-pair FX quote adapter and resolver contract, but the close path does not yet call it or append the resulting immutable FX evidence. Exness and Binance USD-M remain fail-closed for arbitrary fee-currency pairs.
- A partial close summary is scoped to its close operation and its own execution reports. It must not be treated as the complete opening-edge outcome: multiple close operations need a durable position-level aggregation of all attributable executions and all fee/FX evidence before the hierarchy label is matured.
- No code path was found in the inspected live execution module that matures the directional learner and hierarchy learner together from one immutable final position outcome. Do not claim they share a maturity boundary until this bridge is implemented.
- Poke hierarchy maturity is implemented through `sync_poke_workflow_outcomes`; scanner-paper and backtest paths have separate workflow handling documented above. The live account path remains the missing integration boundary.
- No builds, tests, compilers, formatters, scripts or CI were run. This trace is source inspection only; all related implementation remains UNTESTED. No deployment or real broker order was performed.

### Exact next implementation action

Implement the missing live close-to-learning bridge using the existing hierarchy checkpoint and outcome architecture. First add restart-safe, owner/broker/account/instrument/venue/workflow-scoped position-level outcome aggregation across all partial-close operations, using immutable execution, fee and exact-pair FX evidence. Connect the authenticated Alpaca FX quote to the close fee-evidence append path; keep unsupported Exness/Binance USD-M fee conversions pending. Only after the full position is closed, every execution is reconciled, all fee currencies are resolved, and the aggregate is durably finalized may the bridge mature the exact opening edge/decision in the matching account workflow checkpoint. Use the same immutable aggregate identity and maturity boundary for the directional learner. Make outbox/summary advancement idempotent and restart-discoverable; preserve fencing and CAS. Add regression coverage for repeated partial closes, late fills, delayed fees/FX, duplicate close events, restart between each append/advance, and cross-account/workflow isolation. Continue on master only; do not run builds, tests, compilers, formatters, scripts or CI.


## Authenticated per-execution FX connected to live close settlement — 2026-12-30 — PARTIAL / UNTESTED

- `b128b2aa89e802f186d858c8e63538d839d03dc2` extends the existing immutable `FillJournal` with the authenticated FX source identifier and changes the existing close-settlement conversion input to carry a separate `(rate, source_id, observed_at_ms)` tuple per fee currency. Each execution journal retains its own currency-specific conversion provenance. The immutable fill-row replay comparison excludes the independently append-only fee/conversion fields so delayed evidence can be reconciled without rewriting execution economics.
- `f8da883cb10b2527b7945bff4f8ffa09423522bf` connects the live close reconciliation path to `BrokerAdapter::authenticated_fx_quote`. It requests the exact fee-currency/account-currency pair for each distinct foreign fee currency, validates owner/broker/account/pair/source/rate/timestamp through `resolve_broker_fee_fx_quote`, and leaves unsupported or invalid currencies unresolved rather than substituting instrument-price conversion.
- `894b56eaaa547c28d3d97ea80a99c3e90f0fdded` adds a deterministic multi-currency settlement fixture proving distinct rates, source IDs and observation timestamps survive on their respective execution rows.
- `979a6c86cfb4eaeb3ebc6ea359ee545ae2567244` removes the former shared fee-FX observation timestamp from the settlement API. Fee quote freshness now comes from each exact currency quote and the strict resolver, not the instrument-spec quote timestamp.
- `e009bcef654f6bd6711282fcb48c79c84490b753` removes the instrument conversion timestamp from the live settlement call and corrects the stale comment describing all foreign commissions as unconditionally pending.
- `46809dac6cf590d4e7a5966ded38413b3e8ce2f1` aligns existing settlement fixtures with the per-currency evidence API.
- `persist_position_close_settlement` now appends the immutable provider fee evidence first, then appends the matching FX evidence with the actual source ID and provider observation time through `persist_execution_fee_conversion_evidence_at`. The FX persistence boundary rechecks freshness and the exact fee identity before append. The settlement summary is advanced only after the per-fill evidence writes succeed.
- Same-currency fees continue to use rate-one identity evidence. Foreign fees from Exness and Binance USD-M remain pending because those adapters still use the fail-closed FX contract. Alpaca is the only provider with the exact authenticated forex quote implementation currently added.
- Existing settlement persistence already contains a monotonic fee-only/late-fill extension check and compare-and-swap replacement guarded by prior filled quantity and fee total. This stage does not yet add independent restart recovery for each interrupted append/summary stage.
- Durable restart discovery/backoff worker integration, late-fee reconciliation from existing fee records, comprehensive Alpaca response fixtures, and remaining partial-close/cancellation lifecycle work are still outstanding. The live close route is request/reconciliation-driven; this update does not claim a background recovery worker.
- No build, test, compiler, formatter, script or CI was run. All source and regression fixtures remain **UNTESTED**. No deployment or real broker order was performed.

### Next implementation actions

1. Add a restart-discoverable fee/FX recovery loop using the repository's existing durable worker/lease conventions. It must query pending settlement/fee records from MongoDB after process restart, use bounded retry/backoff, and verify owner, broker, account, lease owner, fencing generation and exact position association before each mutation.
2. Recover fee append, FX append and summary advancement independently. A persisted fee must not be duplicated; a persisted FX row must be replay-verified; summary advancement must use the existing monotonic CAS and reconstruct totals from immutable fill/fee/FX evidence.
3. Add delayed fee retrieval/reconciliation for Alpaca, Exness and Binance USD-M while preserving provider-native fee currency and execution identity. Never infer missing fee currency or attach a fee to an execution without exact provider evidence.
4. Add Alpaca FX response fixtures for exact-pair extraction, missing pair, invalid/crossed bid/ask, wrong account, stale/future timestamps and source identity. Add immutable persistence/restart recovery and cross-account isolation fixtures.
5. Complete repeated partial-close association, provider inventory convergence, late fills, confirmed cancellation recovery and close-dispatch idempotency.
6. Continue to retain fail-closed FX defaults for Exness/Binance USD-M until authenticated arbitrary exact-pair semantics are verified.

Continue directly on `master` only. No builds, tests, compilers, formatters, scripts or CI.


## Authenticated live-close fee FX integration — 2026-12-30 — PARTIAL / UNTESTED

- This entry supersedes the earlier live-close trace's statement that the close path passes an empty fee-conversion map. The current source now requests each distinct foreign commission currency through `BrokerAdapter::authenticated_fx_quote`, validates the exact owner/broker/account/base/quote pair with `resolve_broker_fee_fx_quote`, and passes the validated rate, source ID and observation timestamp into `settle_position_close`.
- Unsupported providers, absent fee currencies, invalid/stale/future quotes and mismatched exact pairs remain unresolved; the settlement stays fee-pending. Instrument quote conversion is not used as commission FX.
- The settlement journal persists each execution's FX source and timestamp in immutable `ExecutionFeeConversionEvidence`. The source path uses the existing evidence collection and strict freshness/idempotency validation.
- `f8da883cb10b2527b7945bff4f8ffa09423522bf` — `Resolve authenticated per-currency FX during live close settlement` (`live_execution.rs`).
- `894b56eaaa547c28d3d97ea80a99c3e90f0fdded` — `Add per-currency FX provenance regression fixture` (`execution_accounting.rs`).
- This does not close the live execution-to-learning loop. Current `live_execution.rs` still has no call to `mature_edge_outcome_for_workflows`; no complete position-level aggregate across repeated partial-close operations is matured into the exact opening account workflow. The earlier trace's finding on missing live learning integration remains valid.
- Exness and Binance USD-M remain fail-closed for arbitrary fee-currency/account-currency FX until documented authenticated exact-pair implementations exist.
- No build, compiler, formatter, test, script or CI was run. The code and regression fixture remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

Implement the restart-safe position-level live execution outcome aggregator and connect its finalized, fee-resolved net result to both directional and hierarchy learning under the exact opening account workflow. Prevent the existing forward-market label path from consuming an executed edge before the actual execution outcome is finalized; preserve a distinct research-only path for unexecuted decisions. Reconcile all partial-close summaries and immutable execution/fee/FX evidence, require confirmed zero remaining provider position and no unresolved execution/fee records, and mature the original edge/decision exactly once using its captured decision-time vector. Persist a durable outcome outbox/consumption marker with CAS and worker fencing so restart or duplicate close events cannot lose or double-apply the label. Add tests for multiple partial closes, delayed fills/fees/FX, cancelled zero-fill orders, restart at every persistence boundary and cross-account/workflow isolation. Continue on master only; do not run builds, tests, compilers, formatters, scripts or CI.


## Restart-safe close-settlement recovery envelope — 2026-12-30 — PARTIAL / UNTESTED

- `257c2b2174c6ff8f5949de805466f18edd0a494f` changes the existing `persist_position_close_settlement` boundary to persist a durable `position_close_settlement_recovery` envelope in `broker_position_settlements` before the first immutable execution, fee or FX append. The envelope retains the full settlement candidate, owner/broker/account/position/instrument identity, opening Mechanics/risk/edge/session/worker/association attribution, deterministic idempotency key, retry-attempt counter and initial retry timestamp.
- The existing deterministic `_id` and owner/idempotency identity make exact retries discoverable and prevent a second intent from being created for the same close key. The existing fee and FX append helpers remain independently idempotent and reject conflicting evidence.
- `11cef47a827169d71ae06469c0f5c196a02017cc` hardens recovery-intent finalization: a pending intent is promoted to the final settlement summary only when the replayed settlement exactly matches the immutable persisted candidate; a different candidate is rejected as a conflicting execution.
- This establishes a durable intent-before-append boundary, but it does **not** yet implement the background worker that discovers and claims these intents after restart. Nor does it yet independently rebuild totals from the full immutable journal or revalidate the live opening association and worker fencing lease before every internal append. Those remain required before this recovery envelope can be considered operationally restart-safe.
- No build, test, compiler, formatter, script or CI was run. Changes remain **UNTESTED**. No deployment or real broker order was performed.

### Exact next implementation action

1. Integrate recovery into the existing instrument-worker supervisor/startup lifecycle. Do not introduce a parallel worker framework.
2. Add a bounded, restart-discoverable claim loop for `position_close_settlement_recovery` records using durable `next_retry_at_ms`, attempt counters, capped exponential backoff, terminal classification and an explicit recovery lease owner/fencing generation.
3. Before each append, conversion append, retry-state update and summary CAS, revalidate the current instrument-worker lease (owner, broker, account, instrument, lease owner, fencing generation, heartbeat and expiry) and the exact opening position association (all persisted opening decision/risk/edge/session/worker/association generations). A stale worker must perform no mutation.
4. Recover each stage independently: exact immutable fill replay, fee append, FX append, then final summary advancement. A failure after one stage must resume from persisted evidence without duplicating it.
5. Reconstruct fees and net realized P&L from the immutable fill ledger, fee evidence and conversion evidence; verify each journal row's exact owner/broker/account/position/instrument/execution/currency identity and reject conflicting/missing evidence.
6. Add delayed provider-native commission retrieval for Alpaca, Exness and Binance USD-M using their existing authenticated execution history. Never infer fee currency, timestamps or execution association. Keep FX fail-closed for unsupported pairs.
7. Add fixtures for restart after every append boundary, lease expiry/fencing races, opening association mismatch, duplicate and conflicting fees, late fills, multiple partial closes and monotonic summary CAS.
8. Continue partial-close/inventory/cancellation reconciliation and idempotent close dispatch.

Continue directly on `master` only. No builds, tests, compilers, formatters, scripts or CI.


## Durable live position outcome aggregation and outbox — 2026-12-31 — PARTIAL / UNTESTED

- Current work began from the actual latest branch HEAD `b5b8c700452ea86b4e9102e2af8869a58851fdac`, not the older supplied `5435d6285f67286e192c313c83fdabff696367e1`. The branch already contained subsequent accounting and FX work; it was preserved.
- `105027d29bfbdccd5bbbaf8f63042d7e65174e76` adds `execution_accounting::persist_finalized_position_outcome_outbox` to the existing execution-accounting module. It reconstructs all persisted partial-close summaries for the exact owner/broker/account/instrument/position, rejects unresolved recovery intents, requires a terminal zero-remaining-quantity settlement, checks consistent opening Mechanics decision/edge/schema/generation/fencing metadata across summaries, rejects duplicate execution IDs, and refuses to emit an outcome while any fee or required foreign-currency conversion remains unresolved.
- The outbox record stores the aggregate gross P&L, fees and net P&L in account currency, exact execution and settlement identities, opening Mechanics decision/edge identity, account workflow identity and a pending consumption state. A unique compound index and deterministic position outcome ID make replay idempotent; a conflicting replay is rejected.
- `8e6960a353a5c79c81193cafb45b0c2196284674` connects the live close-settlement success path to the aggregator after the immutable settlement append. Partial closes do not emit a finalized outbox record; the final fully reconciled position can be queued. Outbox reconstruction errors leave the durable settlement intact and surface a retryable `learning_outbox_pending` reconciliation status.
- This stage deliberately does **not** claim that the outbox has been consumed by the directional learner or `mature_edge_outcome_for_workflows`. The live outbox consumer, exact checkpoint fencing/acknowledgement, shared maturity boundary for both learners, and suppression of the premature forward-market label for executed edges are still outstanding. Until that consumer is implemented, this work queues attributable outcomes but does not yet train live Adaptive Mechanics from them.
- The aggregator relies on the existing immutable execution rows, fee evidence, conversion evidence and close summaries. It does not invent missing fills, fees or FX rates. Providers without authenticated exact-pair FX continue to leave foreign fees pending and therefore cannot emit a final outcome.
- Regression coverage for multi-partial-close aggregation, delayed fee/FX recovery, duplicate outbox replay, worker restart and cross-account isolation remains to be added. No build, compiler, formatter, test, script or CI was run. These changes are **UNTESTED**. No deployment or real broker order was performed.

### Next implementation action

Implement a restart-discoverable consumer for `adaptive_live_position_outcomes` using the existing live account worker/lease architecture. For each pending record, revalidate owner, broker, account, instrument, venue, workflow ID, opening decision, schema fingerprint, edge ID/generation, session generation, worker fencing generation and association fencing generation against the original account decision and current worker lease. Derive the bounded signed net outcome from the persisted account-currency net P&L using the original decision's risk-normalization basis; do not use a guessed fixed scale. Apply the same immutable `outcome_id` and maturity boundary to the directional learner and `provider_feeder_adapter::mature_edge_outcome_for_workflows`. Add a durable per-consumer CAS acknowledgement only after both learner writes are confirmed; if one learner advances and the other fails, replay must recognize the first learner's exact outcome identity and finish the second without double training. Prevent the forward-market research label path from maturing executed live edges before this outbox is consumed; retain a separate research-only path for decisions proven never executed. Add tests for multiple partial closes, duplicate delivery, delayed fee/FX, crash between learner writes, lease/fence changes, and cross-account/workflow rejection. Continue on master only and do not run builds, tests, compilers, formatters, scripts or CI.


## Position outcome outbox identity hardening — 2026-12-31 — PARTIAL / UNTESTED

- `13d859feb587c690f751874c0b1a44e984a833c1` hardens the newly introduced finalized live-position outbox: its deterministic MongoDB `_id` now includes owner, broker, account, instrument and provider position, avoiding cross-account collisions where providers reuse position IDs. Settlement identity lists are sorted before persistence so cursor iteration order cannot make an exact replay appear different. Duplicate outbox delivery now compares gross P&L, fees, net P&L, execution/settlement identities and every opening decision/edge/schema/session/worker/association generation field.
- The live-close path and outbox reconstruction are now connected, but the outbox still has no durable consumer that applies the same outcome to the directional and hierarchy learners. The premature forward-price path for executed live edges has not yet been gated on execution status. Do not describe this as a completed decision-to-learning loop.
- No tests/builds/compilers/formatters/scripts/CI were run. Source and regression coverage remain unverified. No deployment or real broker order was performed.


## Executed-edge forward-label isolation — 2026-12-31 — PARTIAL / UNTESTED

- `6e975dfa3de351161ad3caf72a74068c90c3dcf0` adds an account-scoped lookup against `live_position_timing_associations` before the adaptive window endpoint matures forward-price labels. Edges already associated with a live provider position are held in the directional pending queue rather than trained from forward market prices; their captured samples remain available for the eventual immutable execution outcome.
- The same executed-edge exclusion is applied before newly matured directional evidence is passed into the hierarchy learner, preventing the hierarchy from receiving a forward-price label for an edge identified as executed.
- Association lookup errors fail the request closed rather than allowing a forward label to mature without knowing whether the edge was executed. The query is constrained by owner, broker, account, instrument and exact opening edge IDs.
- Never-executed edges retain the existing forward-market research maturity path. This does not yet implement the live outcome consumer or transfer finalized settlement outcomes into both learners. A crash-safe dual-learner consumer, exact decision/vector validation, and shared outcome identity/acknowledgement remain outstanding.
- `d71355d544143d0fd6346c9d4b968d275522facd` removes a MongoDB null-literal predicate from the association query; malformed association rows are rejected during result validation.
- No tests, builds, compilers, formatters, scripts or CI were run. This source change is **UNTESTED**. No deployment or real broker order was performed.


## Exact live-edge research-label fence — 2026-12-31 — PARTIAL / UNTESTED

- `cc729c4c32778d7d6682591497efb031ec188cf3` strengthens the executed-edge guard: an association now suppresses forward-price maturity only after its opening `account_mechanics_decision_id` resolves to the exact owner/broker/account/instrument/venue decision record, with matching schema fingerprint, edge ID, edge generation and decision event timestamp. Missing or conflicting association/decision evidence returns a conflict or service-unavailable response rather than silently training from market prices.
- `4ad3deb321e5eb0a336fd09747c202d605a8f710` supports repeated pending observations of the same edge by retaining all candidate decision timestamps and handles BSON int32/int64 edge generations.
- The earlier `6e975dfa3de351161ad3caf72a74068c90c3dcf0` change retains executed samples in the directional pending queue and excludes executed-edge forward evidence from hierarchy maturity. Never-executed edges continue through the existing research label path.
- This closes the premature-forward-label guard only. The durable finalized-position outbox still needs its restart-safe consumer, account-currency return normalization grounded in opening risk/notional, directional learner update, hierarchy learner update, dual-write replay identity and fenced acknowledgement. Do not claim live outcome learning is complete.
- No tests/builds/compilers/formatters/scripts/CI were run. Changes remain **UNTESTED**; no deployment or real broker order was performed.


- `af1ebd22f64c4f9a084d86e1f409efb7432b34a9` narrows the holdback from edge-wide to the exact `(edge_id, decision_ts_ms)` pair. Other never-executed decisions associated with the same evolving edge can still mature through the research path.

## 2026-12-31 — Finalized Live outcome learning bridge

- Added an exact executed-position maturity method to the existing AdaptiveRelationshipState. It consumes only the held-back (edge_id, decision_ts_ms) directional sample and updates directional coefficients, normalized importance weights, signed influence, observation counts and maturity counters.
- Added a durable finalized-position consumer in provider_feeder_adapter.rs. It validates the immutable opening association fence, account Mechanics decision, schema, edge generation and opening risk plan. The learner target is tanh(net_realized_pnl_account_currency / opening_risk_budget_account_currency); missing or invalid risk basis fails closed.
- The same consumer matures the exact pending hierarchical feeder/mainstream/market sample with the identical normalized outcome. Directional and hierarchy checkpoints plus outcome/decision idempotency markers are persisted together through one revision-fenced MongoDB update.
- Added a continuously running, Mongo-lease-fenced outbox worker. It acknowledges adaptive_live_position_outcomes only after both learner checkpoints have advanced. A crash after checkpoint persistence but before outbox acknowledgement is recovered through the persisted idempotency markers.
- Corrected account-session hierarchy checkpoint serialization to consistently persist BSON documents and restore through the typed learner; the prior JSON/BSON byte conversion was incompatible with the learner's JSON checkpoint format.
- No tests, formatter, build or CI were run in this change. Runtime behavior and compilation remain unverified until an authorized validation run.


## Poke lifecycle and card timing integration — 2026-12-31 — PARTIAL / UNTESTED

- `58f395ef99636ac25f4a31a090e92d4596bafebf` changes AppHeader Poke startup ordering: persist/start the owner-scoped simulated Poke session before starting Scanner. If Scanner startup fails, the newly started Poke session is stopped and both authoritative states are refreshed. This prevents a failed Poke start from leaving Scanner running without its Poke authority.
- `f80b6256ec906e042ca89c4404da343b78a2001a` connects instrument-card Poke timing prediction creation to the exact completed provider activity bar, using only that card's own adaptive decision and virtual worker. The card ledger is persisted before the timing draft is attached; later activity bars score the worker prediction. It does not use the funded-account Live timing outbox.
- The timing draft still carries `transaction_cost_verified=false`; this is intentional. Spread-only costs remain research calibration evidence and cannot authorize Live entries or be promoted as verified Live timing evidence.
- No build, formatter, Rust test, frontend typecheck, MongoDB integration test, Android build, or CI run was performed. These source changes remain **UNTESTED**. No deployment or real broker order was performed.
- Remaining acceptance: run exact-head Rust/frontend/Axum-Drogon-MongoDB and Android workflows when authorized; verify provider event recovery and multi-replica lease fencing; verify card and AppHeader Poke decision → simulated order → persisted fill/fee/P&L → matured directional and hierarchy outcome → next decision/visible weight update after restart. Do not claim Poke fully verified until those exact-head checks pass.


- `2d3e61fa9c005576efd7437933c2ec3c83d04468` connects the React Native Poke screen's start/resume/stop controls to the authenticated Scanner lifecycle. A failed Scanner start/resume rolls back the corresponding Poke start/resume; stopping Poke leaves Scanner running because Scanner is independently controlled.
- `e238c8ffa0d8ac206adcdeae23561c6b61ff2611` applies the same lifecycle contract to the legacy React Native Dashboard Poke controls, so neither mobile surface can start a Poke session while silently omitting Scanner startup.
- These are source-level changes only. No frontend typecheck, React Native bundle, Android build, Rust tests, MongoDB integration test, or CI run was performed.

- `7c5d42e8838d4ad2bd2ba37abdcd7c37b30cbe3b` makes web AppHeader Poke resume re-establish Scanner before reporting success; if Scanner cannot resume, it pauses the Poke session again and refreshes both authorities.
- `cfa0a7905c17558eee37de64cb6af121191a76d8` makes the card Poke timing-draft worker identity an owned value before attaching it to the exact virtual worker checkpoint.

- `ff541cd04e4dd946ee73322f3fd5f9a7ee73016f` keeps the web AppHeader Poke popover synchronized with Scanner status, instrument coverage, active opportunities and lease-expiry state on the same five-second refresh cadence as Poke status.

- `db5a202056a846585aec8c67e8ee507616f929da`, `1d468e115b9cf987a165bd08fc44097977a46717`, `5f69b210744063a89ed7dc65bc2f90bd11944619` and `42607ab5ebba038b2afba4c2ca05c8eb9a2d1375` preserve Scanner as an independently controlled service when Poke stops. Web/mobile Poke start and resume ensure Scanner is running; stopping Poke only stops its own paper lifecycle.

- `653fcad89702ac9fb7cdfcdeae5c53d6d5d7dc89` and `7513db4771a4f5f2717aca64f6ef028518de3085` remove the mobile stop-to-Scanner coupling. Poke stop now stops only the simulated Poke session; Scanner remains available for its separate scanner workflow.

## Poke execution-outcome retry durability — 2026-12-31 — PARTIAL / UNTESTED

- `1f4ee4ed8028c4bbd9ca6a65e801a9a84ff63b01` persists a compact pending adaptive execution-outcome record inside the existing per-instrument paper account whenever an attributed position fully closes. It retains the exact Mechanics decision ID, entry/availability timestamps, opening notional risk basis and cumulative fee-inclusive realized net P&L.
- `3e61b57cde6365af2ac9081dba2bbec28e668173` adds restart serialization coverage: when the learner is temporarily unavailable at close, the completed outcome remains in the paper account and is applied after the exact learner checkpoint is restored.
- `4f9e3ae977916b32549109107ec31d917046282b` retries retained outcomes on subsequent valid Mechanics ticks. Missing exact decision samples are retained rather than guessed as consumed; successful learner maturity removes the pending outcome from the same paper-session checkpoint.
- `5e8a76b97a2139c1d910e25b82caa3cf05a058dd` aligns the regression fixture with the retained-missing-sample contract.
- These changes close a failure mode where a transient learner error at final paper close could discard the only realized execution label. They do not certify the full Step 2 acceptance.
- No Rust build, formatter, tests, MongoDB integration test, frontend checks, Android build or CI result has been observed for these exact commits. All changes remain **UNTESTED**. No deployment or real broker order was performed.


## Poke execution-outcome replay idempotency — 2026-12-31 — PARTIAL / UNTESTED

- `36b4791007725d799d79030e3bf81d73262d02ff` adds persisted exact decision IDs to the existing adaptive learner checkpoint after a live-position outcome is applied. Replaying the same decision after a crash returns already-applied without updating directional coefficients or observation counters a second time.
- `7808bd99f6f0da13f8abe6a5591dbb2952a62b93` makes Poke's durable pending-outcome retry path clear an outcome only when the learner's exact maturity marker proves it was already applied; genuinely missing decision samples remain pending for exact checkpoint recovery.
- `579e3eefd5709355e7e84dca83323c802cdb3993` adds a checkpoint-restore regression test for replaying the same executed decision with a conflicting second result and asserting no second learner update.
- The marker history is bounded at 4,096 identities and fails closed at capacity. This does not complete the broader Step 2 Poke/Mechanics/paper-execution acceptance.
- No Rust build, formatter, tests, MongoDB integration test, frontend check, Android build or CI result has been observed for these exact commits. Changes remain **UNTESTED**. No deployment or real broker order was performed.

- `e8b41aca16ba05a1922ca398f1c3d2b2e1652014` extends the Poke session regression test to replay a stale paper checkpoint after learner maturity and verify the pending outcome is acknowledged without a second weight update.

- `c72bb50d3acdbd02977c721a6ae933deb5ce28ef` strengthens the learner idempotency marker to retain the exact normalized execution result; identical replays are acknowledged, while a conflicting result for the same decision is rejected.
- `5a6645fa1c86631db7c54c02a0f4adbd7d756e4a` updates Poke retry acknowledgement to use the persisted exact-decision marker.

- `7cdc405e7f72fce2e39baccbd86e2c0af82f914d` requires the retry's normalized realized result to match the learner's persisted outcome marker before clearing a missing-sample pending record; conflicting economics remain pending.
- `cfd307d0fa7b6d4943a9a0cc2520970ac4a1c41c` adds a regression case proving a conflicting stale paper outcome is retained and does not retrain the learner.


## Provider-neutral historical replay cost schedules — 2026-12-31 — PARTIAL / UNTESTED

- Added the shared providers::cost_schedule model with normalized units, Published/Assumed provenance, availability states, source references, override-level metadata, validation, deterministic run-over-account-over-provider resolution, and finite/non-negative input checks.
- Added provider-owned default schedule modules for the five currently registered historical replay handlers: Alpaca, Exness, Binance USD-M, Binance Spot and Binance COIN-M. These conservative baseline values are explicitly Assumed; no account-tier fee values are represented as provider-published facts.
- Added cost_overrides to all five historical replay request contracts. Legacy fee_bps and slippage_bps inputs are folded into the per-run override precedence.
- Integrated the resolved commission, spread, slippage and leverage/margin assumptions into the existing Decimal replay execution path where the current execution model supports them. Exness spread uses the median observed bid/ask quote spread when present, falling back to the conservative assumed schedule when no quote spread is available.
- Persisted the resolved schedule snapshot in each historical run's existing config.provider_cost_schedule record and exposed it from the existing owner-scoped replay summary response.
- Added unit coverage for all five provider modules, assumed provenance, run/account/default precedence, invalid/non-finite overrides and non-applicable funding on cash/spot models.
- This is not complete Step 3 acceptance. Account-level overrides are supported by the resolver but are not yet loaded from a durable account settings record or wired into provider handlers. The frontend web and React Native replay surfaces have not yet been updated to render source labels, source references, override levels and unavailable/inapplicable fields. Funding schedule fallback and exact provider-specific funding persistence still require integration; derivative execution continues to consume provider timestamped funding events where supplied. Published provider/account-tier rates have not been verified, so defaults remain Assumed.
- No Rust formatting, compilation, unit/integration tests, MongoDB tests, frontend type checks, React Native checks, Android build, or CI run was performed. These commits remain UNTESTED. No deployment or real broker order was performed.


## Scanner → Live engine entry/exit instruction routing — 2026-12-31 — PARTIAL / UNTESTED

- `a69df95ed4137c75b807106280087f7f68bc21e7` corrects the owner-scoped Scanner decision dispatcher: it now recognizes engine `CLOSE` and `EXIT` actions (normalizing both to a reduce-only close), and its query includes those exit actions even when `edge_execution_eligible` is false. BUY/SELL entries still require the explicit active Live session. Engine exits are not suppressed merely because the entry session is inactive.
- Scanner continues to pass the scoped instruction to `live_execution::dispatch_state_paced_order`; Live's broker-neutral execution path remains responsible for dispatch. The scanner worker lease is checked before forwarding. BUY/SELL reverse-signal reductions remain reduce-only; explicit CLOSE/EXIT closes all same-instrument positions only when authoritative inventory is available and unambiguous.
- `bebc8d2dd04f3a62047be6565378207e02d58480` adds a separate Live exit adapter conformance contract. Exits require authoritative inventory, close capability, execution/position reconciliation, account snapshots, instrument specifications and idempotency, but do not require entry-only native protective-order or commission-schedule capabilities.
- `4730ca55cc075485310f04d019058203acc59ac1` selects exit conformance for explicit CLOSE instructions and retains the stricter entry conformance contract for BUY/SELL.
- `bfd0811b51388dc1cfaaff7e8cdbf3ffd8926f91` makes Live revalidate every reduce-only instruction against a fresh account Mechanics decision scoped to the exact owner, broker, account and instrument. Explicit CLOSE/EXIT does not require a still-valid entry edge; a reverse-signal reduction requires an eligible BUY/SELL edge.
- `f28f1e5a551c90296dde7d7e8384d4c88cf3c623` adds regression coverage for the separate exit conformance contract. `e372049f048b61110719627e6d8d86126fd44b74` accepts lowercase CLOSE/EXIT actions in the Scanner decision query.
- This corrects the previously unreachable CLOSE branch and the entry-only gating that could suppress exits. It does not prove the complete runtime loop: Rust formatting/compilation/tests, MongoDB integration, multi-replica lease behavior, provider close/reconciliation behavior and end-to-end engine → Scanner → Live → broker → finalized outcome learning still need validation. No deployment or real broker order was performed.


## Step 3 provider-neutral trading cost schedules — continuation — 2026-12-31 — IMPLEMENTED / CI PENDING

This section supersedes the earlier Step 3 note above for the items explicitly completed here.

- Durable account override integration:
  - Added `cost_schedule_api::load_account_cost_overrides`. It loads only the selected owner + provider + linked account from the existing MongoDB `broker_accounts` document, rejects unlinked/inactive accounts, and fails closed on MongoDB or BSON errors.
  - Wired all five historical replay handlers (Alpaca, Exness, Binance USD-M, Binance Spot and Binance COIN-M) to resolve provider defaults → persisted account overrides → per-run overrides. Caller-supplied `account_cost_overrides` is no longer trusted as account authority.
  - Existing GET/PUT routes persist overrides in the linked account's MongoDB record. The Drogon `/api/v1/brokers/{broker}/accounts/{account}/cost-overrides` proxy forwards to the owner-authenticated Axum route.
  - UI account override editors on web and React Native load/save the same durable API settings. A saved run remains immutable; account changes apply to future runs.
- Funding:
  - Provider historical funding rates attached to Binance `mark_price` events are now treated as funding observations by the shared Decimal execution path, not ignored because the event's primary type is `mark_price`.
  - USD-M and COIN-M schedule provenance now summarizes every observed funding rate (using the official provider history endpoint reference), while execution still applies each original timestamped rate and mark independently.
  - When no provider funding observations exist, the shared Decimal path can apply the explicitly Assumed schedule rate at the instrument's configured funding interval, only when an eligible pre-settlement mark and open position exist. The run records inferred assumed settlement counts and the no-settlement reason.
  - Spot/cash models remain NotApplicable; Exness rollover financing remains explicitly Unavailable until an instrument/account/date-specific provider schedule can be verified. No Exness financing value is fabricated.
- Frontend:
  - Web Archive and React Native Archive expose the persisted run cost schedule, value/unit, Published or Assumed provenance, source reference, override level, and Unavailable/Not applicable state.
  - Both clients expose the linked account's durable override editor and identify that updates affect future runs only. UI prevents stale values for fields that the selected instrument marks unavailable from being resubmitted.
- Regression coverage:
  - Added a Decimal replay regression test proving a Binance-style funding rate attached to a `mark_price` event is charged to the open position and retained in replay metrics.
  - Existing cost schedule unit tests cover the five provider defaults, provenance, normalized units, run/account/default precedence, invalid values, signed funding, account isolation, and BSON-compatible serialized schedule data.
- Commits in this continuation include:
  - `a77fac231d1875d14e5f84c5937660979cfb24e0` — durable owner-scoped account override loader.
  - `95d3441d9b5562ce39fcf947108134efc7942481`, `554266a5b98749e912e5a13a29e614a4d9dc33f8`, `66fc30490400e5dbecf6c6e4317c9966edf0bb4e`, `265654680faeaa34b21b7c1f823c746ae35456bc`, `9b11406b8151693ea3185a1748bd3296f0c64553` — account override loading in all five provider handlers.
  - `65fc101d325639defcce8feab84a2493cfc08152`, `bdd8094d5acdab44e790761c77d164114833e7b1`, `7c63ee0694c989ee36acabdedd088c0d1e7526e4` — funding event classification and provider schedule provenance.
  - `03841c378be16f6ac22989a304bd81263646486c` — mark-price funding replay regression test.
  - `85331ef465931c39bc08da29bff9712420423bbd`, `5ede707a86e8f79df8c82b75481e7d87076ac84d` — web/mobile override editor safety and negative funding input.
- Verification status at this handoff update:
  - No local Rust formatter, Cargo compilation/tests, MongoDB integration tests, web typecheck, React Native typecheck, or Android build was executed in this environment.
  - GitHub Actions push workflows for the exact source head `5ede707a86e8f79df8c82b75481e7d87076ac84d` were observed queued: Rust workspace, engine checks, React Native, broker integration verification, and retired-terminal reference verification. They have not yet reported results.
  - Therefore the code path and UI wiring are implemented at source level, but Step 3 is **not marked fully verified or complete** until those exact-head workflows finish successfully and Mongo-backed account override persistence is exercised by the integration workflow.


### Step 3 shared frontend provenance model and CI coverage — 2026-12-31

- Added `frontend/packages/core/src/costSchedulePresentation.ts` as the single presentation model used by both web and React Native. It normalizes all seven schedule rows and consistently renders Published/Assumed labels, units, source references, override level, and unavailable/not-applicable states.
- Updated both Archive replay cost panels to consume that shared presentation model rather than maintaining separate formatting logic.
- Added `frontend/packages/core/tests/costSchedulePresentation.test.ts` covering Published versus Assumed labels, run/account/default override provenance, source references, Unavailable and Not applicable rendering.
- Added the shared presentation test to the web `test:backtest-ui` command and the React web workflow. The exact source test has been committed; it has not yet been observed passing.
- The latest observed master commit at this update is `665b6921c29582ba4d6f7478cbe5a22191039236`. GitHub Actions runs for that head were queued (React web, React Native, engine checks, retired-terminal verification). Rust workspace and Axum-Drogon-MongoDB workflows were also queued for the earlier backend source commits `7c63ee0694c989ee36acabdedd088c0d1e7526e4` and `03841c378be16f6ac22989a304bd81263646486c`.
- No local formatter, compiler, test runner, MongoDB service, or Android build was available through the repository connector. Keep Step 3 unverified until the exact-head CI and MongoDB persistence coverage report success.


### Step 3 MongoDB persistence integration coverage — 2026-12-31

- Extracted the production MongoDB account override load and persist operations into shared collection-scoped helpers used by the authenticated GET/PUT API and provider replay handlers.
- Added an ignored MongoDB integration test, `mongodb_account_cost_overrides_persist_and_isolate_owner_provider_and_account`, which seeds a disposable database, writes through the production persistence helper, reads through the production load helper, round-trips signed funding overrides, verifies no leakage across owner/provider/account boundaries, and confirms disabled accounts cannot be updated.
- Updated `.github/workflows/broker-integration-verification.yml` to run this test against its disposable MongoDB 7 service in addition to the existing scanner account-isolation test.
- Added BSON round-trip unit tests for immutable schedule snapshots and account override documents.
- Latest observed backend test commit: `e98aa42a0424922c7280c9531d63613d1ceec325`. No CI result has yet been returned for this commit; the MongoDB integration test is added but not yet observed passing.


### Step 3 exact-head verification workflow — 2026-12-31

- The MongoDB persistence integration test now calls the same collection-scoped load/persist helpers used by the API and replay handlers. It is registered in `broker-integration-verification.yml` and uses the workflow's disposable MongoDB service.
- Updated that workflow's concurrency key to include the commit SHA and disabled cancellation, so a later master push cannot cancel the exact-head MongoDB verification run before it starts.
- Latest source/workflow head at this note: `862064089acb9e43c721a51865463b401a026993`. The workflow-run lookup has not yet returned a run for this exact SHA; no test/build result is claimed. The earlier Rust workspace, Axum-Drogon-MongoDB and engine runs for backend commits were observed queued, while some older concurrency-controlled broker runs were cancelled before completion.
- Step 3 implementation coverage is now in place for account persistence/isolation, Binance mark-price funding ingestion and assumed fallback, immutable schedule snapshots, and shared web/mobile provenance presentation. Acceptance remains pending exact-head Rust/Clippy, MongoDB, web, React Native and Android verification; do not mark complete until those checks pass.


### Step 3 provider cost schedule completion pass — 2026-12-31 — IMPLEMENTED / VERIFICATION PENDING

- Added the shared provider-neutral `ProviderCostSchedule` with normalized unit validation, finite/range checks, signed funding-rate validation, margin/leverage consistency checks, source provenance, and per-field override-level metadata.
- Registered provider-owned historical defaults for all five historical handlers: Alpaca, Exness, Binance USD-M, Binance Spot and Binance COIN-M. Provider fee/spread/slippage/margin defaults remain explicitly `Assumed` where account-tier/instrument values were not verified; Binance funding-rate observations use `Published` provenance with the official USD-M/COIN-M history endpoint references. Alpaca and Spot funding is `NotApplicable`; Exness rollover/financing remains explicitly `Unavailable` rather than fabricating a provider rate.
- Added durable account overrides to the existing Mongo `broker_accounts` record under `cost_overrides`, scoped by owner UID + provider ID + account ID. Axum GET/PUT endpoints are proxied through Drogon. Historical provider handlers load the persisted account override from Mongo; per-run overrides take precedence, then account overrides, then provider/instrument defaults. Caller-supplied account override payloads are not trusted.
- Integrated commission, spread, slippage, leverage, initial/maintenance margin and applicable funding into the shared Decimal replay execution path. Binance USD-M funding rates carried on `mark_price` events are treated as funding settlements; provider funding observations take precedence over the conservative assumed schedule, so the fallback cannot double-charge a run.
- Effective schedule snapshots are inserted into the run config before deterministic run-ID generation, persisted with the run, and returned from the existing replay summary endpoint. Replay result UI reads the saved snapshot rather than recalculating changed provider defaults.
- Added web and React Native replay cost panels for all seven fields, source labels, source references, override levels, and unavailable/not-applicable states. Both clients use the shared `costSchedulePresentation` model. Both clients expose account-level override editing for linked accounts; blank fields inherit provider defaults and changes affect future runs only. Older runs without a saved schedule explicitly show that their historical cost schedule cannot be safely reconstructed.
- Added Rust cost schedule tests for all five providers, source classification, override precedence/isolation, validation, funding observations, and immutable schedule round-trip. Added a Mongo-backed account override persistence/isolation test and wired it into the Axum-Drogon MongoDB integration workflow. Added web mounted-card/shared-presentation tests and a mobile UI wiring test; the web and mobile workflows execute those tests/typechecks, and the mobile workflow also runs the Android build.
- Verification for the current code: no local formatter, compiler, test runner, MongoDB service or Android build was available through the repository connector. GitHub Actions for the current source head `4debd332265b6c4d063f86667e04ff0d221ea674` were observed queued (Rust workspace, engine checks, Axum-Drogon MongoDB integration, React web, React Native/Android, container build, broker integration, vector quality and retired-terminal verification). No passing result has been observed yet.
- Therefore the implementation is integrated at source level, but Step 3 remains **not verified / not complete** until the exact-head workflows finish successfully and the Mongo-backed account override test passes. No deployment or real broker order was performed.


## Poke ownership and scanner authorization correction — implementation committed, verification pending

- Removed the scanner event-dispatch path that could execute a scanner-born paper ledger independently of an authenticated owner's configured Poke session.
- Replaced automatic scanner-born account creation with a retirement supervisor for legacy `scanner:` sessions. It stops active/paused legacy sessions, persists an explicit retirement reason, fences their exact virtual worker leases and clears the local scanner-paper cache.
- Market-wide Scanner discovery remains separate from paper-account authorization. Global Poke execution continues through the authenticated owner's active `paper_sessions` and exact configured provider/instrument workers. Unconfigured discovered instruments are not paper-executable.
- Removed hard-coded scanner-born starting capital, trade notional, fee, slippage, quote-currency and tick-unit defaults by removing scanner-born account creation entirely.
- Added a disposable-MongoDB integration assertion that no active `scanner:` paper sessions or synthetic `qoin-scanner-` owners exist after two owners start their own configured Poke sessions.
- Source changes have not yet been compiled or tested in this environment. The integration workflow must pass on the exact resulting master commit before any Poke completion claim. This correction intentionally fails closed for unconfigured instruments; it does not claim automatic paper-account provisioning for newly discovered instruments.


## Owner paper-account metadata and card Poke correction — implementation committed, verification pending

- Added fail-closed resolution of every owner-configured paper account against the canonical `market_instrument_definitions` registry. The provider and native symbol must match exactly, the catalogue entry must be TRADING and canonical-definition validated, and the serialized `InstrumentDefinition` must pass its contract validator.
- Quote currency, contract multiplier, quantity step, activity unit and per-instrument activity threshold are now resolved from validated provider metadata before global Poke configuration is persisted and before a global Poke session starts.
- Forex uses tick activity; equities, ETFs, indices, commodities, fixed income, crypto spot and supported linear derivatives use their own instrument-specific volume threshold from the provider-published `activity_threshold` field. Quantity step remains a separate order-sizing increment and is never substituted for activity volume. Inverse/face-value contracts fail closed because the Poke ledger does not yet model their accounting convention.
- Worker lease creation revalidates the saved paper account against current provider metadata. If contract metadata has changed, the session cannot start/resume workers until the owner reconfigures the paper account.
- Instrument-card Poke no longer fabricates a $10,000 account, $500 notional, 10 bps fee, 5 bps slippage, guessed quote currency or tick timing. It reuses only the authenticated owner's saved configuration for the exact provider/instrument while retaining an independent card session ID, persistence key and lifecycle.
- Unconfigured instruments and missing/invalid provider definitions return explicit execution-blocked responses.
- Rust formatting, compilation, Clippy, tests, MongoDB integration, web/mobile/desktop builds and Android verification remain pending for this commit; no completion claim is made.


## Poke activity-bar metadata correction

- Added an explicit optional provider `activity_threshold` to the canonical instrument definition. Forex uses provider ticks; non-Forex Poke requires a positive provider-published volume threshold. The threshold is validated and persisted with the canonical instrument definition.
- Removed the incorrect use of `quantity_step` as a volume activity threshold. Quantity step controls order increments and is dimensionally unrelated to completed-bar volume.
- Non-Forex instruments without provider activity-threshold metadata remain discoverable but Poke execution is blocked with an explicit reason. No guessed or hard-coded threshold is substituted.
- Added unit coverage for Forex tick mode, missing volume threshold, valid provider volume threshold and invalid zero threshold. Verification is pending the exact-head CI run.


- Removed the residual provider-event path that could read legacy scanner-born sessions, produce scanner-owned adaptive decisions, and write `scanner:` learner checkpoints. The scanner namespace now exists only in the legacy retirement/fencing supervisor; it cannot consume provider events or act as a Poke learning/execution authority.
- Added this final event-path isolation change to `docs/POKE.md`. Verification is pending in CI; do not treat this commit as fully verified until its Rust and MongoDB integration workflows complete.


## Poke owner-configuration and UI hardening — implementation committed, CI pending

- The backend resolves every configured instrument from the canonical validated provider instrument registry before persisting configuration, starting a session, or acquiring worker leases. It uses `InstrumentDefinition::activity_config()`: Forex is tick-clocked; other supported classes require their provider-published positive volume threshold. Quantity step is never substituted for an activity threshold.
- Worker lease acquisition now preflights metadata for every instrument before acquiring any lease, preventing partial worker activation when a later instrument has missing or stale metadata.
- Web and React Native no longer prefill simulated capital, trade notional, fee or slippage assumptions. All four must be explicitly entered, including an explicit zero when a cost is known to be zero. Quote currency, multiplier, quantity step and activity timing are backend-derived.
- Web and React Native lifecycle controls, including the AppHeader controls, re-read authoritative owner-scoped snapshots before showing success. The obsolete scanner-born paper-instance panel was removed because scanner discovery cannot create Poke accounts.
- These changes are committed to `master`; the corresponding React web, React Native, desktop, Rust, engine, broker-integration and Axum/MongoDB CI workflows are queued or pending for the current HEAD. Do not treat a queued/cancelled run as verification. Full 28-case acceptance and production-readiness criteria are not yet declared complete.


- Poke paper-account configurations now persist a SHA-256 fingerprint of the full canonical provider instrument definition. Worker lease acquisition rejects any changed definition rather than comparing only selected numeric fields. The resolver also calls the time-aware tradability validator, so expired derivatives cannot start or resume workers. Added in commit pending verification.


## Poke financing/funding cost accounting — implementation committed, verification pending

- Added persisted per-account funding-cost totals and event-keyed funding records, including funding rate, interval count, observed position notional, signed amount, source and provenance reference.
- Poke applies actual provider funding rates from funding events (including historical Binance settlement observations identified as `funding:` events), uses an observed settlement/quote mark, and applies signed funding payments/credits to cash and realized P&L. Assumed provider schedules accrue by validated interval and remain explicitly marked Assumed.
- Partial exits allocate accrued funding proportionally into the closed trade's net P&L. Funding cost history and the cost schedule are exposed in authoritative paper-account snapshots.
- Poke blocks provider schedules with unavailable financing/funding and requires a validated positive funding interval when applicable. Exness rollover remains blocked while no verifiable instrument/account/direction/date-specific schedule exists; this is not represented as zero.
- Added unit tests for assumed accrual, published rate events, mark-price usage, invalid event fail-closed behavior and persistence/recovery. These tests are added but not yet verified as passing.
- Web and React Native Poke ledgers display funding paid/received and funding-cost source/availability. Exact-HEAD Rust, Clippy, MongoDB integration, frontend, desktop and Android workflows remain pending.


## Instrument-card status discovery and event-delivery acceptance additions — implementation committed, verification pending

- Added an authenticated owner-scoped list endpoint for active/paused card sessions: `GET /api/v1/poke/instruments`. Axum reads MongoDB's authoritative `paper_sessions`; Drogon proxies the endpoint. React Native polls the list to restore card status after reload/restart and re-reads the exact card snapshot after start/pause/resume/stop before showing success.
- Added MongoDB integration assertions for the internal and public card-session list routes, cross-owner isolation, stop cleanup and global/card lifecycle independence.
- Added card-session event-path checks for accepted events, duplicate delivery, stale/out-of-order delivery and concurrent duplicate delivery. The test asserts only one concurrent event is accepted and the Poke ledger advances once.
- Added a Rust regression test that an Adaptive Mechanics decision with stale provider evidence cannot authorize a Poke entry.
- These are source/test additions only. The exact current master workflows are still queued; no test pass, Android build or production deployment is claimed.


## Scanner-to-Poke causal decision boundary — implementation committed, verification pending

- Added a typed `ScannerPokeDecision` envelope bound to the authenticated owner, exact global/card cycle, provider venue/instrument, source event ID/time, expiry and Adaptive Mechanics result.
- Global and card Poke production paths now materialize and consume that envelope instead of passing a bare Adaptive Mechanics decision directly into paper execution. Direct adaptive-decision injection is restricted to unit tests.
- Invalid, absent, cross-owner, cross-session, wrong-instrument, wrong-event, expired or wrong-source decisions are neutralized before paper entry. Protective exits remain active because the paper account still processes the event with a neutral directional instruction.
- Paper decision history persists Scanner authority and the exact Scanner decision/event identifiers and timestamp.
- Added unit tests for the accepted path and owner/session/event/source/expiry rejection. Rust formatting, compilation, unit tests, MongoDB integration, frontend builds and exact-HEAD CI are pending; do not mark this work verified until they pass.


## Instrument-card Adaptive Mechanics staging correction — implementation committed, verification pending

- Fixed the card Poke event path so staged Adaptive Mechanics decisions and exact provider-event identity are published into the matching owner/card session cache before Scanner decision materialization and simulated execution. This closes a path where the fresh decision map and old card cache disagreed, causing card decisions to fail the exact-event guard.
- Card learner checkpoints due on the current event are now persisted to the exact owner and `card:<venue>:<symbol>` MongoDB session before cache publication. Lifecycle fencing remains enforced by the active/unpaused session predicate.
- Exact-HEAD Rust, MongoDB integration and full 28-case acceptance verification remain pending.


## Poke forward-outcome maturation persistence — implementation committed, verification pending

- Global and card Poke now stage Adaptive Mechanics state on accepted ticks that mature prior forward outcomes even when no new directional decision is emitted. Due checkpoints are persisted before cache publication; non-due staged updates remain available to the same event's paper-account persistence.
- This keeps causal outcome maturation, calibration and edge lifecycle updates from being dropped on neutral Scanner ticks. Exact-HEAD tests and MongoDB integration remain pending.


## Poke independent of Live signal generation — implementation committed, verification pending

- Decoupled global and instrument-card Poke processing from `actual_signal` and the Live risk path. Accepted provider events now reach configured Poke workers even when Live emits no signal, holds WAIT, or closes a Live position.
- Removed Live signal and Live strategy-version inputs from the production paper-session decision API. Poke builds its own execution signal from the provider quote and exact Scanner envelope; no Scanner envelope means neutral entry direction while paper protective exits remain active.
- Operating-cycle signal observations remain Live-owned and continue to run only when a Live signal exists. Exact-HEAD Rust and integration verification remains pending.


## Poke decision observability — implementation committed, verification pending

- Added backward-compatible owner/account snapshot fields for latest Scanner authority, decision ID, source event and timestamp, action, reason (including protective-exit reasons), and last provider event identity/time.
- Connected the shared Poke API type and both React web/Tauri and React Native Poke surfaces to display those fields and decision-history provenance. Frontend typecheck/build remains pending on exact HEAD.


## Poke entry-edge invalidation exits — implementation committed, verification pending

- Code commit: `c9cb1974ed61ef5e301176a31a41d041017d3bbb`. Paper positions now retain their entry edge ID. A superseded, non-VALIDATED or no-longer-eligible edge records a durable `adaptive_edge_invalidated` exit intent. The paper account converts that intent into an exit-only SELL instruction, preserves it through missing quotes/insufficient liquidity and clears it only after full simulated closure.
- Snapshot/UI commit: `80cff1b2ca51483c935a13ba034e96eace0cf113` exposes pending exit reason and entry edge identity; React web/Tauri and React Native render them.
- Regression source covers edge identity/status/eligibility, insufficient depth and later fill. Tests and frontend builds have not yet been observed passing. Current implementation snapshot before this handoff update: `17fc85a9acf14794f44cb7d979519c5ca9140d39`.


## Configured Poke account drawdown limit — implementation committed, verification pending

- Code commits: `65c0be343732eb8ca468a6f771f06e0c2e8d9265` adds optional `max_drawdown_pct_limit` validation and durable exit intent; `6d96492c4aa6843b85d9081987caca64a5bb7d61` adds entry blocking after the limit is breached; `04764bc9c23c00ab27bfb7daea1c16f7deaed45c` adds invalid-percentage tests; `50bb8624ecbcd140a183f2ac61b4e1d6ea49b3c0` verifies snapshot exposure.
- UI/type commit: `786e65d06740defdda887aa714f5c118c67b950f` adds an explicit optional drawdown limit field to React web and React Native, with no default assumption.
- The exit intent is preserved until the next executable provider quote, including when liquidity is insufficient. It does not synthesize a price or fill.
- Exact-HEAD CI/build results remain pending. Latest source snapshot before this handoff update: `50bb8624ecbcd140a183f2ac61b4e1d6ea49b3c0`.


## Poke session-stop and risk-halt continuation

- Commit `aacaf98364a49e707a68211a36bbcc694c3fbc75` adds explicit stop handling: pending BUY entries are cancelled with a durable order record; open positions remain archived with a pending `session_stopped` exit intent (or their existing more-specific risk/edge reason). No close is invented without a provider quote/depth observation. Scanner/shared provider infrastructure is not stopped.
- The configured drawdown limit is optional and owner supplied. It creates a durable exit intent at the limit, blocks new entries once flat, and is exposed in web/mobile snapshots together with `risk_halt_active`.
- Current code HEAD before this documentation update: `aacaf98364a49e707a68211a36bbcc694c3fbc75`.
- Exact-HEAD GitHub Actions were queued at the preceding code commits; no Rust, MongoDB, frontend, desktop, or Android check has yet been observed passing. Run IDs for the immediately preceding full workflow set include `53178844533` (Axum-Drogon-MongoDB), `53178844541` (Rust workspace), `53178844544` (provider/broker/frontend integration), `53178844551` (React Native/Android), `53178844528` (Desktop), and `53178844611` (React web). All were queued at the time checked.


## Exact verification record for the current Poke implementation

- Code HEAD: `aacaf98364a49e707a68211a36bbcc694c3fbc75`.
- Documentation HEAD before this verification note: `380f57fdd7e0540ff575d642c968bbc3d2a8fa67`.
- New regression tests cover: event processing without Live decisions; same-timestamp sibling decision isolation; quote-less events and pending-order preservation; edge invalidation/supersession exits with insufficient-depth retry; edge-exit intent restart persistence; configured drawdown exit, post-drawdown entry blocking and invalid-limit validation; authoritative snapshot exposure; and stop-time cancellation/archival without fabricated fills.
- GitHub Actions triggered for the code HEAD are not complete: `53178987991` Axum-Drogon-MongoDB (queued), `53178988011` Rust workspace (queued), `53178988012` React Native (queued), `53178988027` broker integration (queued), `53178988083` engine checks (queued), `53178987990` container build (queued), `53178988017` vector quality (queued), `53178988015` production smoke (pending), and `53178988147` live workspace checks (cancelled).
- No local Rust build, Rust tests, Clippy, frontend build, Android build or emulator run was executed in this environment. No CI success is claimed. Do not mark the implementation DONE until these checks complete on the final code SHA and all failures are fixed.


## Live/Scanner integration continuation — 2027-01-01 — UNTESTED

- Current code change: commit `0dffe150b4b607091d6f8f928307cedb0e0cf4b5` fixes the invalid refutable `let Err(error) = result;` pattern in the Exness account-stream task join loop in `backend/rust-axum/src/handlers/mod.rs`. It now handles the error branch with `if let Err(error) = result` and preserves successful task results.
- Exact resulting master HEAD: `0dffe150b4b607091d6f8f928307cedb0e0cf4b5`. This is a source-level compiler repair only. No local terminal/compiler is available in this execution environment; Rust formatting, compilation, Clippy, tests, MongoDB integration, frontend/Android builds and exact-HEAD CI are **UNTESTED**. Do not infer that this was the only compile error.
- The preceding exact source HEAD `5e33493b8836131a149ed00b21660f8f96fd7d1e` had GitHub Actions queued at run IDs `53191500781` (container build) and `53191500791` (vector quality) when inspected. Those runs target the parent SHA, not the resulting fix SHA; inspect the newly triggered runs for `0dffe150b4b607091d6f8f928307cedb0e0cf4b5` before treating any check as evidence.
- Official Exness Trader API documentation was checked at `exness-api.com`: Ed25519 signs the decoded base64url `EXN-DATA` JSON bytes; signed metadata includes uppercase method, exact path/query, timestamp in milliseconds, sign version 1, idempotency key and SHA-256 body hash; GET requires an explicitly empty idempotency header. Open position is `POST /v1/trading/accounts/{account_id}/positions`; full/partial close is `DELETE /v1/trading/accounts/{account_id}/positions/{position_id}` with optional positive `volume`. The inspected `exness_api.rs` signing/header and open/close route structure matches those documented shapes. This was documentation/source inspection only; no credentials, live endpoint calls or broker orders were used. Preserve mock-only verification and reconcile every asynchronous ACK through provider events/status.
- Confirmed remaining integration gaps from source inspection: `scanner_worker.rs` still owns `dispatch_account_mechanics_decisions_for_owner` and calls `live_execution::dispatch_state_paced_order`; Archive promotion currently upserts `instrument_opportunities` and writes an `archive_event_outbox` event inline, while expiry cleanup bulk-updates opportunities without a per-record Archive lifecycle event. The requested single Live queue and complete Archive add/state-change/removal persistence are therefore **not complete**.
- The authenticated Archive read endpoint currently filters to active, validated, fresh, cost-verified, risk-approved records and returns the saved source signal. The Live long-press path still needs to start Scanner when stopped, re-read that Archive endpoint/server query, revalidate each candidate at dispatch time, and expose a waiting state when none qualify.
- Next implementation step (continue directly on `master`, no branches/PRs): introduce/reuse one durable Live-owned order-intent queue and move the scanner dispatch loop out of `scanner_worker.rs` so Scanner can only publish START/STOP and opportunity state; process reduce-only exits before entries, deduplicate by owner/account/instrument/edge/event, enforce shared limits and kill switch, and keep open-position exits alive after Live/Scanner stop. In the same step add a single `persist_archive_opportunity` lifecycle helper called for promotion, validation/state transitions and removal/expiry, with reason/metrics and idempotent event identity. Add mock-only queue and Archive lifecycle tests before extending the Live long-press flow.
- After that, implement and test heartbeat-loss entry blocking/alerts, broker-native protective-stop confirmation, broker-confirmed-fill daily-loss accounting (unknown must remain unknown and block entries), restart position reconciliation before any new START, and Archive read-only history cards. Add the requested deterministic mock entry → fill → STOP → close → learner-update/restart replay test and explicit Poke-to-broker isolation assertion. No real orders or deployment.


## Live/Scanner/Archive continuation — 2027-01-01 — INCOMPLETE / UNTESTED

- Current master code HEAD: `19e79d84c5454f06bad7b59add7190c1b579c329`. All changes were committed directly to `master`; no branches or PRs were created.
- Fixed the invalid refutable let pattern in the Exness account stream join-result handler (`0dffe150b4b607091d6f8f928307cedb0e0cf4b5`).
- Archive lifecycle persistence now uses one idempotent outbox helper. Scanner promotion records validation/add events with reason and metrics; execution-state updates record state-change events; expiry and engine CLOSE/EXIT record removal/STOP events. Event identity includes owner, instrument, strategy, signal time, event type, validation state and execution state. Archive opportunities retain their source decision ID. Added unit coverage for event idempotency, state-transition identity and preservation of null metrics.
- Added a durable MongoDB `live_order_intent_queue`. Scanner now enqueues intents rather than calling broker dispatch. The single Live queue consumer is started by the server, claims intents with a Mongo lease, sorts reduce-only exits ahead of entries, delegates to the existing broker-neutral `dispatch_state_paced_order` gates, and retries failed reduce-only exits with backoff. Entry intents are not automatically retried. The authenticated internal Live submit endpoint also enqueues instead of dispatching directly. Deterministic decision/account client-order identity is retained.
- Live session start now starts/keeps Scanner discovery running independently and returns `waiting` without activating Live unless the owner's Archive contains a fresh, validated, cost/risk-approved opportunity with positive net edge, current timing eligibility and explicit `engine_action=START`. The chosen archived instrument and signal time are saved in Live controls. Every queued entry is rechecked against the same current Archive START criteria immediately before broker dispatch.
- Scanner derives Archive `START` only from a BUY/SELL decision with adaptive edge eligibility and a currently eligible exact instrument-worker timing contract. An account Mechanics CLOSE/EXIT transitions matching active Archive opportunities to `edge_faded` / `STOP`, persists the removal reason and metrics, and the existing reduce-only exit path enqueues the close. Existing Live risk, session, lease, kill-switch, account and broker adapter checks remain in the dispatch path.
- Remaining implementation is not complete: add the read-only Archive history/card UI; ensure engine START/STOP lifecycle is sourced from the exact account/instrument worker rather than inferred from shared candidate snapshots; bind the Live session to only the selected archived START instrument at dispatch; finish heartbeat-loss alerting and broker-side protective-stop confirmation; verify daily loss comes only from broker-confirmed fills and remains unknown (entry-blocking) when evidence is absent; ensure startup reconciliation precedes all queue entry processing; and add disposable-MongoDB end-to-end tests for entry → fill → STOP → close → learning update, restart replay determinism, and Poke-to-broker isolation.
- Exness Ed25519 signing and the documented POST position / DELETE close routes were source-checked against `exness-api.com` in the preceding handoff. No credentials or real provider calls were used.
- **UNTESTED:** no local terminal/compiler is available in this execution context. Rust formatting, compilation, Clippy, unit/integration tests, disposable MongoDB tests, frontend/mobile/Android builds and exact-HEAD GitHub Actions have not been observed passing. No real broker orders were submitted and no deployment was performed. Do not mark DONE until every exact-HEAD check is green and all listed gaps are closed.
- Next coding step: inspect the exact worker's persisted edge lifecycle and completed-window START/STOP records; make Archive promotion and invalidation consume those account/instrument-scoped events (not shared market snapshot guesses), then add the Archive history API and read-only mobile/web cards before proceeding to heartbeat, protective-stop and fill-confirmed daily-loss tests.


## Live-to-Archive session binding — UNTESTED

- Live entry dispatch now re-reads the owner-scoped `scanner_controls` record after validating the fresh Archive START.
- Dispatch requires the saved Live session to be active, execution-enabled and in live mode; its exact `live_start_instrument_id` and `live_start_archive_signal_ts_ms` must match the Archive START being dispatched.
- The selected broker/account key must also be present in the session's saved `selected_account_ids`.
- Added regression tests for wrong instrument, wrong account, mismatched Archive signal timestamp, inactive session and disabled execution.
- Commit: `af1b93aeb66431c881cf91859d23413cbc51071b`.
- This source change is UNTESTED: no Rust formatter, compiler, unit test, MongoDB integration test or CI run was executed in this environment. No broker order or deployment was performed.

### Next implementation blockers

1. Make the Live queue lease fenced and heartbeat-renewed; on lease loss, prevent an entry from being marked completed by a stale consumer. Keep exit intents durable and exits-first.
2. Add durable Live worker heartbeat expiry alerts and expose them through the authenticated session status contract.
3. Complete restart recovery ordering so provider positions/orders, ambiguous queue intents, protective-stop state and daily-loss accounting reconcile before new entries can be claimed. Exits must remain eligible during recovery.
4. Verify daily loss is unknown—not zero—when broker-confirmed fill data is unavailable; test partial fills, fees and reconnect recovery.
5. Complete true per-worker engine START/WAIT/STOP persistence and Archive history/UI in web and mobile. Do not infer START from shared snapshots.
6. Add disposable-MongoDB lifecycle, restart, isolation and Poke-to-broker-isolation integration tests; run all backend/frontend/Android checks and exact-HEAD CI.


## Live queue fencing and ambiguous-dispatch safety — UNTESTED

- Commit `db281a335aee1db78f41561dc7467b74bd1d3d09` adds monotonically increasing per-intent `lease_generation` fencing to every Mongo queue claim.
- The queue consumer renews its claim every 20 seconds against the exact intent, worker ID, generation and still-unexpired lease. Finalization requires the same worker ID and generation and an unexpired lease, so a stale consumer cannot overwrite a newer claim.
- An expired `processing` intent is atomically moved to `reconciliation_required`; it is never blindly reclaimed and resubmitted after a process crash. Any non-successful dispatch response is also left in `reconciliation_required`, including reduce-only exits, because a timeout or provider error may be ambiguous and automatic replay could duplicate an already accepted close.
- New queued exits remain sorted ahead of entries. Reconciliation-required exits are durable but are not automatically resubmitted until broker position/order reconciliation is implemented. This is deliberately fail-safe, but it means restart-safe exit completion is not yet complete.
- Added regression tests for expired-processing reconciliation and success-vs-ambiguous completion status.
- **UNTESTED:** no Rust format/check/test/Clippy, MongoDB integration, frontend/mobile/Android build or exact-HEAD CI result has been observed. No real order or deployment.
- Next: implement broker-backed reconciliation for `reconciliation_required` intents (query by deterministic client order ID and current broker position/order state, resolve confirmed accepted/rejected/absent outcomes, and only then safely requeue exits); persist Live worker heartbeat/expiry alerts; run all checks and fix every failure.


## Live queue process heartbeat — UNTESTED

- Commit `9ae960f96e939040d0f3ece66c5fb5678970de1d` persists a process-level heartbeat in `live_order_queue_workers` every 20 seconds, with an expiry timestamp and worker/process identity. Per-intent heartbeat and fencing remain separate and authoritative for dispatch ownership.
- This heartbeat record is observability evidence only; it does not authorize dispatch and does not yet provide an authenticated owner-facing alert feed. A stale process record must be treated as worker unavailable, never as evidence that an order was submitted.
- The prior commit's GitHub Actions runs were still in progress when checked: `53250038903` retired-terminal-reference verification, `53250038767` engine checks, `53250038777` live workspace checks (no jobs returned yet), and `53250038851` React Native. These runs target `fd60cbe3850711b34f7a329d7019e3ab828c0f40`, not this later heartbeat commit. Inspect new exact-HEAD runs for `9ae960f96e939040d0f3ece66c5fb5678970de1d`.
- **Not complete:** broker-backed resolution of `reconciliation_required` intents and safe exit retry; owner-facing heartbeat expiry alerts; full startup reconciliation ordering; MongoDB end-to-end tests; full web/mobile Archive UI; per-worker lifecycle provenance; and all exact-HEAD verification.
- **UNTESTED:** no local Rust compiler or test runner was available in this execution context. No real broker order or deployment.


## Live queue provider reconciliation — source implementation, UNTESTED

- Commits: `02227c1b94025681b418372bfc8e9b6a1e6fcb1b` and `192c0645ce0b830fb75ba87482dc224a714dfd52`.
- The durable Live queue now scans due `reconciliation_required` intents before dispatching new queued work. It resolves the provider adapter, authorizes the exact owner/account, obtains the owner-scoped adapter where supported, and looks up the persisted deterministic client-order ID.
- Provider receipts are identity-validated by the shared broker contract and persisted with normalized accepted, pending, partially-filled, filled, rejected, cancelled, expired or unknown state. Provider lookup errors and unsupported lookup remain unresolved and are rescheduled; they are never interpreted as absence.
- An authoritative absent-order result is followed by a fresh, validated account position inventory. The result and whether a matching instrument position remains open are persisted. No automatic retry is performed yet.
- **Not complete:** safe exit retry with a new deterministic identity, full execution-report and position convergence/accounting, queue lease fencing at the exact provider submission boundary, restart recovery barriers, owner-scoped heartbeat-loss alerts and authenticated heartbeat/reconciliation APIs/UI, disposable-MongoDB lifecycle tests, and the requested full Rust/web/mobile/Android/CI verification remain outstanding.
- These source changes have not been compiled or tested. Do not treat provider lookup support as universal: adapters returning Unsupported remain safely unresolved. No real orders or deployment were performed.


## Live reconciliation evidence and authenticated status — UNTESTED

- Commit `571177e80308c737e73e3209260db94d137583ec` extends provider reconciliation to request authoritative execution history for the exact provider order and account, validate broker/account/order identity, reject duplicate or malformed execution IDs and timestamps, and persist normalized fill reports, cumulative fill quantity and a fresh provider position inventory snapshot. Missing/unsupported execution history keeps the intent unresolved; it is not treated as zero fills.
- Commit `fba56d3b45895ee6f4498e4bb2a5a64821901815` extends the authenticated trading-session list response with owner-filtered Live queue items, active alerts, sanitized process heartbeat timestamps and a conservative recovery readiness indicator. Internal queue lease IDs, raw submissions and provider execution payloads are excluded.
- Commit `1ca6dd8864be2227e9203e10a7d5e4f46e1d53eb` persists an owner-scoped critical alert for each unresolved reconciliation intent, without replaying it.
- **Still incomplete:** safe exit retry is intentionally not implemented; accepted/partial/filled receipts are persisted but not yet settled into complete position-close and realized-P&L accounting; exact queue fencing is not carried to the final broker adapter call; startup recovery is not a complete entry barrier; process heartbeat-loss alerts and web/mobile rendering are not complete; disposable-MongoDB tests and all requested build/CI checks remain unverified.
- No formatter, compiler, Clippy, test, web/mobile build, Android build or exact-HEAD CI result has been observed for these changes. No real order or deployment was performed.


## Latest Live queue stage — UNTESTED

- Commits on `master`: `571177e80308c737e73e3209260db94d137583ec` (provider execution and position evidence), `fba56d3b45895ee6f4498e4bb2a5a64821901815` (authenticated session status response), `1ca6dd8864be2227e9203e10a7d5e4f46e1d53eb` (owner-scoped unresolved-reconciliation alerts), and `2574c9423ae0da45432db341436b69b583f26639` (frontend response types).
- Provider reconciliation now persists validated execution reports and fresh account position inventory alongside normalized order receipts. Any unsupported or failed order-history, execution-history or position-inventory operation leaves the intent unresolved.
- The authenticated `GET /internal/trading/sessions` response now exposes owner-filtered queue records, active owner alerts, sanitized live worker heartbeat timestamps and a conservative recovery readiness flag. The frontend core API types describe these fields.
- A critical owner-scoped alert is upserted when an intent cannot be authoritatively reconciled. It explicitly states that no automatic replay was attempted.
- **Not complete:** these changes do not yet implement safe deterministic exit retry, provider fill-to-position settlement and daily-loss accounting, a queue-fence proof at the final broker adapter call, complete startup recovery gating, heartbeat-loss alert creation, rendered web/mobile status UI, or disposable MongoDB integration coverage.
- **Verification:** no local build/test toolchain was available in this session. No Rust formatting/check/Clippy/unit/integration tests, frontend/mobile typecheck/build, Android build, or exact-HEAD GitHub Actions result has been verified. Do not treat the feature as complete. No real broker orders or deployment.


## Live queue fencing at the provider boundary — source change, UNTESTED

- Starting HEAD for this stage was `a509a7f7d0ae504d8c29a2ffb7e923ff1c11bf02`, confirmed as current `master` before editing.
- Commits directly on `master`:
  - `13884e15f968dd91097f6bbda6f7051e99de0416` adds runtime-only queue intent ID, worker ID and lease generation fields to `BrokerOrderSubmission`. These fields are skipped by serde and are not accepted from clients or persisted as part of the public request.
  - `fe718cc6bf8b6a05c74f75289e9a50e8e0495671` injects the exact claimed queue intent, worker and generation into the in-memory submission passed by the durable queue consumer. It adds `authorize_live_queue_submission`, which uses one atomic MongoDB `find_one_and_update` matching owner, intent, `processing` status, worker ID, fencing generation and unexpired lease.
  - `8201c87293500272d74af90c85504ca1654b534f` calls that atomic fence immediately before `broker_contract::submit_prepared_order`; a missing, expired or replaced queue claim returns LOCKED without crossing the provider boundary.
  - `807d83db48bb5dde25d1050349da430109b2551b` corrects the preflight ledger rollback filter so a queue-fence rejection resets the submitting ledger record to `rejected_preflight` with `dispatch_started=false`.
- This closes the source-level gap where the queue lease was only checked before expensive risk/preflight work and the broker boundary received no queue claim identity. The atomic marker is the final MongoDB ownership check; MongoDB cannot hold a transaction across an external provider call, so provider-side idempotency and subsequent reconciliation remain mandatory.
- **Not complete:** no disposable-MongoDB race test proves stale worker rejection under concurrent takeover; safe deterministic exit retry remains intentionally disabled; complete realized-P&L/fee settlement and daily-loss reconstruction, startup recovery barrier, heartbeat-loss alerts, web/mobile Live status rendering and the remaining integration tests are still outstanding.
- **UNTESTED:** no local Rust formatter/compiler/Clippy/test runner, disposable MongoDB, frontend/mobile/Android build or exact-HEAD GitHub Actions success has been observed. No real broker order or deployment was performed.

- Follow-up source consistency fix: `c5c3eafc69c20e6a341f42503bcdeb679db82e4b` initializes the new runtime-only queue proof fields in the Scanner-created submission constructor; scanner-originated submissions leave these fields empty until the Live queue consumer claims the durable intent.


## Live recovery continuation — heartbeat alerts, status UI and MongoDB lease test (UNTESTED)

- Starting HEAD for this continuation was `0150c84cbaf68ed78fbd1fc7d4aa5fc3de79f783`, fetched and confirmed before edits.
- Direct-to-`master` commits in this stage:
  - `df0a0c525e54b516c37c85090967f89705739d69`: the durable Live queue worker now scans expired `processing` claims and upserts a critical owner-scoped `live_worker_heartbeat_lost` alert keyed to the exact queue intent before converting expired claims to reconciliation-required. It explicitly records that provider acceptance is ambiguous and no replay was attempted.
  - `74646aa52507e95a9b6dafb8c5a97788640b9d7d`: web Live panel polls authenticated trading-session status and renders recovery readiness, queue count, unresolved intent count, worker heartbeat and owner alerts.
  - `ddf923c11d75f43baa436020815e4fd25c9860c2`: mobile Positions screen now renders the same server-provided recovery, queue, heartbeat and alert status.
  - `fbcf6599f258d93bb23e92466d6112413a95c642`: authenticated session API now includes expired worker heartbeat records and reports heartbeat activity. Recovery readiness is conservative: queue must have no unresolved processing/reconciliation/unknown intents, there must be no active owner alerts, and a live queue worker heartbeat must be active.
  - `8c5e68d557da44fb27ea30f92fd3c2e32c0ec903`: adds the heartbeat health field to the shared frontend API response type.
  - `d961fef6daebae0dc94c40adeeaea513a4338b62`: adds an opt-in disposable MongoDB integration test for atomic concurrent queue claim, stale-worker fence rejection, owner mismatch, lease expiry during preflight and heartbeat-expiry rejection. Set `QOIN_TEST_MONGODB_URI` to a dedicated disposable MongoDB deployment to execute it; the test creates and drops a uniquely named database.
- The existing provider reconciliation behavior remains conservative. An absent order result is not automatically retried. **Safe deterministic exit retry is still not implemented** because the queue submission model does not yet persist an exact broker position ID and the code does not yet have an end-to-end proof combining terminal complete order history, no executions, and an exact remaining position before creating a replacement close intent.
- **Still incomplete:** production execution-report settlement into immutable account/instrument position books, realized P&L/fees and daily-loss reconstruction; full startup recovery barrier for positions, pending orders and protective stops; safe deterministic exit retry; integration tests for accepted/partial/filled/rejected orders, restart, protective stops, settlement and Poke isolation; broader web/mobile status detail and all requested build/CI checks.
- **UNTESTED:** no Rust formatter/compiler/Clippy/test runner, MongoDB URI, frontend/mobile typecheck/build, Android build or exact-HEAD GitHub Actions success was available/observed for this stage. The Mongo integration test was added but not run. No real broker orders or deployment were performed.


## Safe reduce-only retry and account recovery barrier — source implementation, UNTESTED

- Continuation began by fetching `origin/master`. The requested expected SHA was `3e0bc04e215388e4681369c0041c9a505da5428e`, but the actual remote master had advanced to `43e61f797dea396a09f2243fbb9a5f0702c28842`. Work continued on that fetched current `master`, preserving the newer remote commits.
- Direct-to-`master` commits:
  - `2ff9b3969ec13ed917d92a79b6b8ba09e02b08f7`: a close adapter error no longer authorizes replay by itself. The close path now attempts one deterministic retry only for an explicit provider rejection and only after the adapter's complete client-order-ID lookup returns a matching rejected receipt, authoritative execution history for that broker order is empty, and a fresh provider inventory snapshot confirms the exact same position ID, instrument, side and unchanged quantity within five seconds. A unique retry identity is derived from owner/broker/account/position/original idempotency key. The retry decision, original broker order ID, zero execution count and inventory evidence are durably reserved before the second provider call. A retry error/ambiguous receipt remains unresolved and no further retry is attempted.
  - `62caa477f8954792d1162dddf9fd5daafb35d84e`: handles receipt serialization/persistence failure without escaping the HTTP response handler; unresolved retry outcomes remain explicitly marked for reconciliation.
  - `ced6544267c8c0b1add9f47f732bf463fe764174`: preserves the `reconciliation_required` state when retry proof fails rather than overwriting it with a generic rejection.
  - `23cb770104cbee0e0e47908f71b6c4e63d21a903`: adds an account-scoped entry recovery barrier that checks unresolved queue intents, active owner/account alerts, unresolved position close/protection operations and ambiguous/pending order-ledger records.
  - `15c7488d71774ccb218e2c242154be81868f6af6`: invokes that barrier before new Live entries. Reduce-only orders are exempt, preserving exits while entries are blocked.
- Existing close settlement code already fetches provider execution reports, resolves fee currency only through authenticated account-scoped FX evidence, persists immutable close fills/fee evidence/settlement records, and keeps fee reconciliation pending when conversion evidence is missing. This stage did not claim to complete a broader daily-loss reconstruction from every open and closed execution.
- **Still incomplete:** full startup reconstruction of all broker positions, pending orders and native protective stops; authoritative account-wide daily-loss reconstruction and integration into all entry-risk paths; retry proof tests exercising the actual production handler/adapter path; comprehensive disposable-MongoDB lifecycle tests for timeouts, accepted/partial/filled/rejected orders, restart, protective stops, settlement and Poke isolation; heartbeat-alert resolution/clearing lifecycle; and complete UI detail.
- **UNTESTED:** no Rust fmt/check/Clippy/unit/integration tests, MongoDB test run, frontend/mobile typecheck/build, Android build or exact-HEAD GitHub Actions success has been observed. No real broker orders or deployment were performed.

- Follow-up compile-safety source correction: `e68e03e87145d337a81f3212d2ed7b85dc468af3` classifies broker errors by reference so the original error remains available for durable reporting after retry eligibility evaluation.


## Live account inventory recovery gate — 2027-01-01

- Commit `6d096380015d1d4686a2b6d0b17892cbbe3e8268` adds a provider-backed pre-entry recovery snapshot in `live_execution.rs`.
- Before a non-reduce-only Live entry can pass the existing recovery barrier, the backend now requires a fresh, identity-matching account snapshot and complete open-position inventory from the broker-neutral adapter.
- The account-reported open-position count must equal the returned inventory count; pending-order count must be zero because order-level reconciliation is not available in this gate.
- Every returned position must validate for the exact broker/account, be fresh, and have a provider-confirmed protective stop on the safe side of its entry price. Missing, stale, inconsistent or unsupported inventory blocks entries.
- A compact owner/broker/account-scoped checkpoint is persisted in `live_account_recovery_checkpoints`, including position snapshots, timestamps and a SHA-256 fingerprint. Persistence failure blocks entry.
- Reduce-only exits do not call this entry barrier.
- This is a conservative entry gate and inventory checkpoint, not complete startup reconciliation: it does not yet reconstruct pending orders, partial executions, ambiguous closes, or native stop identities/quantities. A nonzero pending-order count remains blocked pending a dedicated order-history reconciliation path.
- No daily-loss reconstruction from immutable executions was implemented in this stage. The existing `execution_accounting.rs` Mongo persistence/rebuild helpers are still `cfg(test)`-only and are not production settlement.
- Verification not run: Rust fmt/check/Clippy/tests, disposable MongoDB integration tests, frontend/mobile checks, Android build, and exact-HEAD Actions. Treat this commit as source-level and UNTESTED. No broker orders or deployment.

- Follow-up commit `3463f8c542786c8088db628bf9d902959a5a4e1a` fixes ownership of the serialized checkpoint position vector so the fingerprint document and durable upsert can both use the complete snapshot.
- Exact current master HEAD at handoff: `3463f8c542786c8088db628bf9d902959a5a4e1a`. The exact-HEAD push workflow lookup returned no runs; this is not a passing CI result.


## Pending-order inventory contract and entry barrier — 2027-01-01

- Commit `300b16290165f46b544e6aa100e599133ef84b60` adds `BrokerPendingOrderSnapshot` and the broker-neutral `pending_order_inventory(owner, account)` adapter method. The default is explicitly Unsupported; absence of provider evidence is never interpreted as an empty order book.
- Pending-order snapshots validate exact broker/account identity, broker/client order IDs, instrument, positive requested quantity, bounded filled quantity, current working/partially-filled state and observation timestamp.
- Commit `bb5260f41f775645fdffe1b078622c1b381166c1` wires the method into the Live entry recovery gate. It requires the provider inventory count to equal the account snapshot's pending-order count, validates freshness and identity, persists the returned order evidence in the account checkpoint, and blocks entries whenever working or partially-filled orders exist until execution reconciliation is implemented.
- This is deliberately fail-closed. No provider-specific adapter has been certified as returning a complete account-wide pending-order inventory in this stage; providers using the default method will block new Live entries. This contract does not claim that accepted/rejected/cancelled orders have been reconciled from complete historical order data.
- Production execution accounting remains incomplete. `persist_verified_fill` and `rebuild_position_from_journal` remain test-only and the current journal key is account/execution scoped rather than owner/broker/account scoped. Fee conversion source provenance is not yet fully bound to immutable provider FX evidence. No daily-loss reconstruction is connected to Live entry authorization.
- No new MongoDB lifecycle tests were run or added in this stage. Exact-HEAD Actions, Rust fmt/check/Clippy/tests, frontend/mobile checks/builds and Android build have not been run. Treat all changes as UNTESTED source changes; no real broker orders or deployment.


## Production execution journal and conservative daily P&L reconstruction — 2027-01-01

- Commit `abbab206b276732cc62295dcfc49e907235af580` removes test-only gating from the Mongo execution journal append and FIFO rebuild functions. It adds `persist_scoped_verified_fill`, which validates the fill and writes an immutable journal record keyed by owner, broker, account and execution ID, with a unique compound index and exact-document replay comparison. Changed economics under an existing execution ID are rejected.
- Commit `4642fd86119ba51a83e026033be6929d4b9c71f3` adds tenant/broker/account/instrument-scoped FIFO reconstruction from the immutable journal partition.
- Commit `993cdd97422cf3b92ce6445f1b4573b84b16413f` adds account-wide daily realized-P&L reconstruction. It replays the full execution history to rebuild FIFO state and only counts events in the requested day. Missing fee evidence or a foreign-currency fee without authenticated conversion provenance marks the result incomplete and records unresolved execution IDs; callers must treat incomplete as unknown.
- These are production-callable accounting primitives, not yet wired into the Live fill-ingestion path or entry authorization. The legacy unscoped append/rebuild functions remain available for compatibility; new production callers must use the scoped APIs. The daily result is not yet a complete total account loss calculation because unrealized loss, financing, funding, non-trading cash flows and fully authenticated FX provenance are not included.
- No provider adapter is yet proven to return complete pending-order history. The Live entry gate intentionally blocks when that inventory is unsupported or contains working/partially-filled orders.
- No real broker orders or deployment. This stage is source implementation only; compile/runtime verification has not been performed.


## Live recovery execution evidence and alert lifecycle — 2027-01-01

- Commit `61eb63cff869cd76803582e08a8ea5b8c99f0376` changes the recovery worker so a heartbeat-loss/reconciliation alert is resolved only after an authoritative provider terminal state (rejected, cancelled or expired) and a successfully retrieved, empty execution history have both been persisted. The queue intent transitions from `reconciliation_required` to `reconciled_no_fill`; alert resolution is owner- and intent-scoped. Filled, partially filled, accepted, pending, unknown, missing-history and provider-error states remain unresolved and continue to block replay.
- Commit `4ef7e10701b8272e7d1bee94769e5e3c16afcc44` exposes the existing immutable broker execution-event append function to the Live recovery worker.
- Commit `0dd7f4978c3dd20533ea706d0b9200bd073d9ee9` makes recovery persist execution history to the same immutable `broker_execution_events` ledger used by synchronous reconciliation.
- Commit `e36fe50362fdadeea47990208775b9075e359213` validates recovery fills as strictly positive, unique, chronological events whose cumulative quantity equals the exact running sum; arithmetic overflow and mismatched history fail closed.
- Commit `5ad017f32274808b7374cf5720d0c8d1abb39829` moves immutable event persistence after full-list validation so an invalid provider history is not partially appended before the response is rejected.
- Recovery intentionally does not mark filled/partial orders resolved merely because reports exist. Those require the full position/settlement/accounting convergence path; they remain in reconciliation until that path can prove the outcome.
- No real broker orders or deployment. Source changes only; no test or build claim is made.


## Provider pending-order inventory implementations — 2027-01-01

- Commit `aabd9d5b3805520a69d214754330e33a7cc1b874` implements Alpaca's account-wide pending-order inventory from its native `/v2/orders` endpoint. Pagination continues through 500-order pages using the final provider order ID; repeated IDs, missing identity/quantity/status fields, and unrecognized active statuses fail closed. The account snapshot and recovery inventory use the same paginated open-order source, so their counts agree. Known active statuses including pending cancel/replace, done-for-day, stopped and suspended remain classified as working.
- Commit `bce94c68bab0360db1df539706fb42bae54d9062` implements Binance USD-M pending-order inventory from signed `/fapi/v1/openOrders`. It requests the maximum 1000 rows and returns Unsupported at the cap because the endpoint response has no cursor and completeness cannot be established. Account snapshot uses the same bounded inventory and also fails closed at the cap. Unknown order states or malformed provider identity/quantity data fail closed.
- These implementations do not claim support for Exness, IG or cTrader pending-order inventory. Those adapters remain Unsupported until their provider APIs expose an authoritative complete current-order inventory. A provider without that capability continues to block new Live entries through the recovery barrier.
- Commits `803bd74bbb9f442950812174142003f11b14b65e` adds conservative handling for Alpaca's known active/suspended order states.


- Commit `8f2f99f8dcf217c0d62248ceb9cc8247f2641a0d` implements Binance Spot pending-order inventory using its signed account-scoped `/api/v3/openOrders` response. Account snapshot and Live recovery share the same source. It requires provider order ID, client ID, symbol, recognized active status, and valid original/executed quantities; protective order types are explicitly marked. Unknown active states fail closed.


## 2027-01-01 — Provider pending-order inventory and Live recovery boundary

Direct commits on `master` after the previously observed `5917259b853881b381f65e2a2262b834c5feaa8a`:

- `1c8866f9ed71f9a7faa0e4202565584f9b4082c5`: Exness pending-order inventory now parses the actual account snapshot order array, validates stable native order IDs, client request identities, instrument, state and quantities, rejects duplicates and unknown/terminal states, and requires the same array when constructing the account risk snapshot. Count-only snapshots no longer qualify as complete inventory.
- `3e00607179ea0ced9d113abc5f4271a22e2ec219`: cTrader pending-order inventory uses the authenticated account-scoped `ProtoOAReconcileReq` / `ProtoOAReconcileRes` response (payload 2124/2125), validates account identity and every native order, normalizes volume using the selected symbol contract, and distinguishes partially executed accepted orders. It requests protection orders and classifies native `STOP_LOSS_TAKE_PROFIT` order type 4 separately. Optional native client IDs are retained; otherwise a namespaced provider-native identity is recorded, never used as a Qoin idempotency key.
- `8de94d377d422687be1dd6dd8347931f0a70cddb`: IG pending-order inventory uses the documented account-scoped `GET /workingorders` v2 endpoint, validates the complete `workingOrders` response and stable deal IDs, epic, type and quantity, and records a deterministic provider-native correlation identity rather than claiming IG supplies a Qoin client ID.

Provider documentation used for endpoint/field contracts:
- IG Labs `GET /workingorders`: https://labs.ig.com/reference/working-orders.html
- cTrader Open API `ProtoOAReconcileReq/Res` and `ProtoOAOrder`: https://help.ctrader.com/open-api/messages/ and https://help.ctrader.com/open-api/model-messages/

**Still not complete:** this does not complete filled/partially-filled Live recovery accounting or position-delta convergence. The Live queue recovery worker still persists immutable provider execution reports and fresh position inventory but intentionally leaves filled/partial intents in `reconciliation_required`. Do not resolve their alerts until a durable pre-dispatch position baseline, complete terminal order state, exact provider-position delta, complete fee evidence/conversion, and immutable scoped accounting journal all converge. IG account valuation remains unsupported and cTrader account snapshots/live entry remain disabled; neither should be treated as Live-entry ready. Exness pending-order inventory also remains dependent on the provider snapshot actually returning a complete `pending_orders` or `orders` array; a count-only or absent array fails closed.

No build or test execution is claimed for these commits.


- `0d69d990486941a115f17dd6a7da8cffce94c702`: Live intent recovery now requires fresh, validated provider pending-order inventory alongside position inventory. A terminal no-fill intent cannot resolve if its native order is still present; a client-order lookup returning absent is rejected if the same client identity remains in the working-order inventory.
- `bfa70ad757f7bc500845d0de917dc97fda5e9a4b`: The durable Live queue worker captures and persists a fresh account snapshot, instrument contract, complete pre-dispatch position inventory and pending-order inventory under the active lease/fencing generation before dispatch. If that baseline cannot be captured and durably fenced, no broker request is sent. Reduce-only dispatch may proceed without an account valuation snapshot when the provider does not expose one, but still requires the provider position and pending-order baselines.
- `d5d9bf50d96a7ed00c2f968d0d4e2d45d2462a80`: Preserves the reduce-only exception so an unavailable account valuation snapshot does not by itself block risk-reducing dispatch.
- `e6d93792a7174661d5e00a3499cfd5f67767eb18`: Live entry recovery now compares the exact native position identity and post-dispatch quantity against the persisted pre-dispatch position baseline plus the immutable provider fill sum. Missing baseline, missing/ambiguous position identity, side mismatch, reversal or quantity mismatch keeps the intent unresolved.

**Accounting remains deliberately unresolved:** position-delta proof is now persisted, but the recovery worker does not yet create and verify complete `VerifiedFill` / FIFO journal entries, account-currency fee conversions and daily-loss reconstruction for recovered fills. Filled/partially-filled alerts therefore remain active and those queue intents remain `reconciliation_required`. No alert resolution is authorized by position convergence alone. No build or test execution is claimed.
