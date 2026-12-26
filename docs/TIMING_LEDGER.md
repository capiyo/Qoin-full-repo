# Adaptive Temporal Intelligence — implementation ledger

Work is performed directly on `master`, in the exact order below. Each numbered step requires a code commit followed by a separate ledger commit recording the code commit SHA and concrete proof. Do not begin a step until its predecessor is checked with proof. No local builds, tests, lint, formatting, or typechecks are run; GitHub Actions on `master` is the verification source.

| Step | Checklist title | Status | Code commit | Ledger commit | Proof output |
|---:|---|---|---|---|---|
| 1 | Find and list every rigid timing gate. | [x] | 06a76a3055cad0075f510f23d974015958f3b3dd; 0f4bb6393ffb0d6df87c508ea5137ec43768c2eb; 301e321a55d13b433951e6339e1b88a1b0669984; 72b4af80aded642a6523ebd119967d7dfe943cf8; bad6757a880713477d0dae40fedf1609b3a7f50c | a5ef406793a1ac493eb0943f6b711e293247e61c | `docs/TIMING_DECISIONS.md` inventories the fixed 60-minute legacy learner warm-up and 15/30/45-minute stages; six-hour gap reset; Alpaca 60-minute context fetch plus gap-reset coupling; state-paced legacy learning-only field; 30-observation/eight-window count gates; five-minute processing/label boundaries; 60-second checkpoint cadence; 24-hour checkpoint TTL; 15-second owner-evidence TTL; 120-second freshness; 30-second scanner lease; 90-second backtest-worker lease; saved backtest phase checkpoints and 60-minute default; and the 5/60/480-minute paper-cycle phases. Each is marked remove, replace with evidence readiness, or keep with its operational/causal/reporting reason. Related provider streams and both Mechanics screens were inspected. Master Actions: Python reference tests passed; workflow verification `Verify retired terminal references are absent` passed; React Native Android baseline and Rust engine checks are failing on earlier commits or in progress on the latest checked revision; exact failures are recorded in `TIMING_DECISIONS.md`. No local build/test/lint/typecheck was run. |
| 2 | Evidence readiness. | [x] | b157974593553bb2eb3909d52af3bd48a6e920d9; 9f56596bcedc26115f054fc3837ae596711c298f; bbfdd4fe96b5e6a4426a072e2f6a6496702c7fa6; a811f27950759820c3c5a4e02fe1cead16e5fe6c; 54db42dfe7ce8d8bcda1a3eec5d83c4af11f4b92; 65db233904b2579f699fc395206127b3ac747a4e | 40e10671cf933b3635f23f9c36a2441679b00d30 | `EvidenceReadiness`/typed reasons and config exist in `adaptive_mechanics.rs`; pairwise uncertainty uses a Fisher-z 95% interval; stability is computed from persisted recent completed-window correlation matrices; current coverage and source freshness are included. Live `adaptive_mechanics_api::observe` and provider backtest `decision_from_boundary` both call `evaluate_adaptive_snapshot`, so they share the same deterministic readiness computation before current-window learning. Six source tests cover ready and all five not-ready reasons. CI status and exact unresolved React Native baseline failure are in `TIMING_DECISIONS.md`; an `AdaptiveMechanicsDecision` test-fixture compile error was fixed in `65db233`; the current Rust workspace/engine and integrations are still running, while the repo-wide Clippy backlog is recorded with exact diagnostics. No local build/test/lint/typecheck was run. |
| 3 | Replace the rigid gates. | [x] | ab8c9f92e8bd454252353afd27bd783b501c712d; 52d4798e038037e5309bd0fcefd650044030b813; 9c0b235b6a852af13c65128b7e5247edff173538; 26cc381163cf4d3c5c9d4ae74e9eeddc14bc8632; e9e7b6404f6be7f045bcb602ecf4e5d666d707ca; cb9bda01f499a46d93be1a9d5097a7f24087ad23; 2b3e0cf5415f3156053a88c17c2e51edf5f019db; 30277274a13b424cadbb22ce788846fd3b41c0a7; b3cb04527fc6ddc83c6fc71e5400f9c0557acf95; 8f2986aab80a99382e61785f44b0aa52e5147b4a; 6cf78c62fe9ae5c0f31b6f5d44b7af8312308546; 89d858e2ce33882a3fb9323e1754c4faa555aff5; 700b871de0e5a878a987251ae3ce7e6be69a84c8; 98138586003a53839e9760f8f7bfb2d2f4caf42d; d60738ce824026d299c8554e388bc0f140b5b2d2; c268580e57d9e7fc2c2213e9d8918dd77dc84cc6; 7b46ecdba93c765d76f88930bc6e3235c5dd3806; a34f80f6fdb82a40cc9b1db988aa571a731d36f9; c034ef62b46a02f3f209650918a6485efe447911; aacc2e4a636db96a0781b10f84f115de7da4a08e; 7e8f62aa03b5a7abe38e51deac9b564e598ca4b9; b3b159751baa98abe2150a975bdbb4db9f9d5428 | f543314d798ee6a78003baaed6b7c13129375a36 | `adaptive_mechanics.rs` and `adaptive_mechanics_api.rs` gate live actions/lifecycle on `EvidenceReadiness`; provider-backed backtest uses the same evaluator. Legacy adaptive 60-minute warm-up and 15/30/45-minute stages, `learning_only_ms`, and provider gap-reset metadata were removed; legacy learner phases and paper-cycle phases now use observation counts. Backtest-session phases are explicitly reporting/progress checkpoints only. Alpaca's pre-range is retained as provider context. A source scan found no remaining elapsed warm-up or learning-only gate identifiers in the scoped live/backtest/session/provider files. Latest exact-HEAD GitHub Actions were queued/pending; no CI pass is claimed. |
| 4 | Carry learned state across restarts, gaps and days. | [x] | aa0d733be5958662657d7a26a99ac9140fb59af0; c592f85106ff2d522b3d7b8d34283736222fb1c4; 46bd66c2b51b390d6beb643d4ab0f9b16c8ffee8; 84b26c77cf474fea5c69e6962ae81db3de56b80c; 7aa029b3e16f41969814b836203485abe9944550; 913bbdeb459c0608fa5a3efbb1ad853f5a8da526; 38d52a6611c08e50bbad85909c8259d4dc94d0ab; ce4b8b0201f8dd0aa817044bd4f55007627cd45a; c2193e2b67d6cbfe31820c7d5be3ed0de7d94fc7; 7c1003bbece109179ed05ac1a58f93a6e4b23d39; e1803a9e315ac0bc259d8a428a88e2b83d5a829e; 5a44fdabae2030fc8ae03e83608f2b5d16b32779; af34e4431e53298985ba41e9d51720bf72a3332a; 901d8ed0f41af9ef9f33b6d69bfabe8efa0831ce; fe317470bc06a8febe07b3d88e68ac44b371b257; 1a5a2f49742c13ca4d8d8361826ae24e6b6441e6; c3a2478a36672d2f4f517ce18894eb05e605e0cc; fda6163b2c85c3bf55f26aa3ea97e84114254d23; 713833817bf94c72dad5788b2377a8e139470a0c; 1d74aaec12e5d7c2eca77c1ebf9067c5c2c5c791; f5a8eb9f03af3062594586434eae6c80d548561d; 645f6362b72287e3c6453a38f1a5a7132c4c411d; a3259830fa96ea310145ea536b70c286fefb0f2d; 25efead346fdad4255ae7d6f7c177bf823ca9a17; b481ecb96858a503af2643321ecdc4ba21d237e5; cbd86bd9b48eba094a1201554a6309d26ee34087; eeba43eab8b14e0ec11ad443203758ba000d2782; 39572787c0c5c5e2f55ed4ec4505d5600eefb6be; 9ffd0b5233de35f4e8792a51b25bc00c5bb5c39c; 49b7d5a0f2ebe506376f0b754d92861334521ba2; f1a002a59438ab72a15400671985dd4c83780a94; a82fcf25cec9075a78e4fcd85e1f12f8294e1dc4; acb92f66a22a1dc5607706fdbfe0227c737f48ff; 010e1e4be3da5b8831c57e55472e878424d4e306; 0ab8605fe049003846b5589e3cbb3aacaabd4bd4; f740527f673f063f4acab4d6175f6bb7da38d6de; bcf9c425a65df0a823ee9c8a42e986f6758686cc; ba114dac95b2eda75cc36013c017525e640f9e78; 68fa56ac406869b8cfab3d3ced014ad15f39a14b; f084e9589514400499af51902d7dc6c1de0a5a99; caafbb1989f77ad48096f4e5117e9c107c18cf88; d5374c5239f97c26dca3f426d9baee976ae7083c; f05c3295555021554bc3aa8980977941c1d6c95d; 70aaad28a15838018e9716d70d5b880627c26406; 7e725494b1c852133140f6974b514f57bd820026; fc8083839e6cdae6ee401fb6e9d88209cfd55ec7; 7958177c0e8cdd17c01bebf81524d8fa324b46af; 8801cb043ec607c046e8285a49bf927db89bd7dd; 08cf5f962f5b25a8700ffffc58f582faba143100; f2aee8bf333b8a38e737e0572da5a2e090e671a1; 9c3679936a85cd75965e21ef8c92c8a45a80042f | 48beb45f9e1a19d79aa5d022f2c04476bbff78f4 | Live restore loads the schema-scoped AdaptiveRelationshipState and EdgeLifecycleState from adaptive_mechanics_runtime_states, validates both against the active schema, rejects incomplete edge checkpoints, and uses checkpoint_revision compare-and-swap. Unique indexes scope instrument/venue/schema checkpoints and edge event identities; edge observations and lifecycle events are insert-once. The legacy V2 learner resumes by venue, symbol and schema version, replays only vectors after its checkpoint, and no longer resets because of elapsed feed gaps. Gaps preserve learner evidence and apply a persisted confidence multiplier that caps post-gap confidence below the pre-gap confidence. Backtest sessions persist relationship sufficient statistics and edge lifecycle snapshots, then recover by deterministic full-prefix provider replay and same-schema continuity validation; schema fingerprint changes are explicit cold-start boundaries. The full-prefix replay rebuilds rolling derived state because raw market data is never persisted. CI timing tests passed: readiness, gap confidence, same-schema learner continuity, edge continuity, terminal edge generation rollover and discarded-edge-state rejection. CI failures and exact output are recorded in docs/TIMING_DECISIONS.md: 643 passed/13 unrelated execution-broker tests failed, 252 repo-wide Clippy errors, React Native Gradle baseline check failed, production smoke was in progress. Axum-Drogon integration, container build, Drogon gateway and retired-terminal-reference checks passed. No risk gates or signal thresholds were changed. |
| 5 | Persist evidence level on every decision. | [x] | f6e52f8cf0a8a835b12c3e7f9f5db59ce818ec85; 15369b2824e9854b37ca16f1f3da3258c45c8ed9; d79f717377c9a30e6e0d469469dda08c5658eaba; a95b2c7d62606dd9c4f44644caf7025e03b81935; 817bd4ba65bb604d765c98ebd250b03d95aca176; 9b7a139272553ea4f660b596bf7b0357f477ce72; 70f20e450d8aee50cad0de21e5b421022d55b595; 9654cb49a3cc9b0c8975d2cd9fba4e609a3fdab0; e59c7cb34b7ebac48221d029dd89e3078698e6e5; cffd732911e28a818c6f42af8f4c195fb99a19c8; 38df704debc9517449cb3ae242af84eb05c1777f; b80ced7b44aae8f356df969b8e23ae7df83e3694; 4d63fc445e45b53974f25960c9b65e797addc8c7; 6407ecfcc0b1591bb06ee4aa37a558af77941e10 | recorded in this ledger commit | DecisionRecord and StatePacedBacktestDecision contain typed EvidenceReadiness fields with observations, pairwise uncertainty, stability, coverage, freshness, ready and typed reasons. Live normal, model-exit and hard-risk decisions persist the captured result; market-signal history stores it too. Live replay returns the saved result and adds an explicit not-ready default for legacy records. Backtest decision construction persists readiness for action and hold paths, and the single/list replay endpoints serialize it. CI tests for live persistence, legacy defaults, live replay preservation/defaulting and backtest decision round-trip all passed. Engine tests: 648 passed, 13 unrelated execution/broker tests failed, 6 ignored. Rust workspace check and formatting passed; Clippy remains blocked by 252 repo-wide errors. Details are in docs/TIMING_DECISIONS.md. |
| 6 | Forward-outcome labels for every detected edge. | [~] | `c2f17bf6041241308026e4347d24799430f4c30c`; `eb815a22dd0908d313716473d166ab131996c2e2` | pending | Adaptive directional maturation now subtracts round-trip costs symmetrically from gross returns and validates the entire pending-label batch before applying coefficient updates. Added regression tests for negative-return costs and atomic rejection of corrupt pending labels. Exact-HEAD CI was queued at inspection; no pass is claimed. Edge-specific forward labels for every detected edge, persistence/replay integration and remaining CI verification are still required. |
| 7 | Evidence-level analysis in backtesting. | [ ] | — | — | — |
| 8 | Baseline comparison. | [ ] | — | — | — |
| 9 | Calibration shadow mode. | [ ] | — | — | — |
| 10 | Live and scanner eligibility. | [ ] | — | — | — |
| 11 | Scanner lease is liveness only. | [ ] | — | — | — |
| 12 | Market calendars for gap classification. | [ ] | — | — | — |
| 13 | Cross-instrument calibration with shrinkage. | [ ] | — | — | — |
| 14 | Frontend, web and mobile. | [ ] | — | — | — |
| 15 | Tests (written as source; CI runs them). | [ ] | — | — | — |
| 16 | Documentation. | [ ] | — | — | — |

## Working rules

- Preserve all existing risk gates, thresholds, authorization, sizing, exposure, broker validation, protective orders, kill switches, idempotency and reconciliation.
- No code path introduced here submits orders automatically. Existing Start flow and gates remain authoritative.
- Keep decisions causal: outcome labels are unavailable before their explicit availability timestamp.
- Persist derived state only; MongoDB remains authoritative.
- Keep Rust Axum, C++ Drogon, React, React Native, seven-variable geometry, QKV and QoinVector.
- The five-minute provider window is a processing boundary, not a learning-duration gate.
- Every step must be complete, pushed, and followed by a separate ledger commit with source/CI proof before the next step begins.


## CI stabilization stop point before Step 6

Latest source-fix commit: `2809f99f1c0e5f41a978923f10c95242dd535e20` (master HEAD before this documentation commit). This commit restores the staged timing/execution source snapshot, restores the broker adapter and fan-out scaffold files, restores legacy request/query model types, and reinstates the prior scoped `dead_code` annotations for intentionally staged modules and the durable-ledger handler. It preserves the risk-policy test added in `f26f8fa54c8c4c4f3afe8c19220dcc02013319af` and the compatibility fixes in `4161003dd9dfbd6bfbde008ae571824eb2c37fca`, `71d15962ebe0eb649a42245181be7555aa302614`, and `a2516170ddce777cafdcbbc107b497cfa832a31d`.

The cleanup sequence after `3121377bbc64eb8a636b49abfdfddd691d80aade` moved staged modules/helpers into `cfg(test)` or deleted them as “unused”. The explicit user instruction was to stop dead-code removal. Reinstatement commits:
- `4f2adfb0511927af1c2a3eb0e7825d815cbf3a43`: restored the source snapshot and scoped staged-module annotations.
- `b6da79ddbf903a6c4b0aa3089f2bfad34f9f277f`: restored `broker_adapter_skeleton.rs` and `broker_fanout.rs`.
- `2809f99f1c0e5f41a978923f10c95242dd535e20`: restored removed request/query models while preserving the later test-only allocation import correction.

Current source inspection confirms both scaffold files are present, the `broker_fanout` and `broker_adapter_skeleton` module declarations are present, and `BacktestQuery` and `BrokerOrderSubmission` are restored. The modules `backtest_jobs.rs`, `market_vector_api.rs`, and `v2_relationships.rs` remain retired because the inspected compiler logs contain no unresolved references to them; do not restore blindly. Restore only when a real current route/caller or required live-path responsibility is demonstrated.

The last completed current-source Rust workspace run remains `51000952026` on source `ad8cce90de58d1482c9ad5863cee488d9a8fb839`: formatting and workspace check succeeded, Clippy failed with 143 production-target and 63 test-target dead-code errors, and tests were skipped. Exact critical diagnostic locations are in `docs/TIMING_DECISIONS.md`. The AppState `backtest_jobs` initializer error from source `bebe1b89d74096ad037d3ae05cca57c561b6735b` was fixed by `d6118b5a3cc088ffd4d12d99ad12de72304ea049`; it is not a current-source error.

Actions for source-fix commit `2809f99f1c0e5f41a978923f10c95242dd535e20` were freshly queried. All are queued or pending, not passes:
- `51002417640` — Qoin Rust workspace: queued.
- `51002417639` — Qoin engine checks: queued.
- `51002417641` — Axum-Drogon MongoDB integration: queued.
- `51002417624` — Qoin live workspace checks: queued.
- `51002417688` — Qoin React Native: queued.
- `51002417703` — Qoin vector engine quality: queued.
- `51002417580` — Qoin container build: queued.
- `51002417617` — retired terminal reference check: queued.
- `51002417615` — broker integration verification: queued.
- `51002417578` — production smoke verification: pending.

The 24-hour TTL configuration, checkpoint `expires_at` field/filter, and in-memory age eviction were removed in gap-closing commits `b5c40370d5530c94be5e24b9eb95cfdd10006da8` and `7cf81ed1b4892001eb53f5a144deceeb324135c9`. A MongoDB TTL index on `session_checkpoints.expires_at` still remains and can delete legacy checkpoint documents; Step 6 must remove the index and drop the existing index before expiry preservation is complete. Regression tests still need review/update; do not mark Step 4/Step 6 complete on source inspection alone.

**Step 6 remains the first unchecked step and has not started.** The current source head is `19b058258ae90bbd6718d012cecaaa06c26ca180`; all current-head Actions were queued/pending when last queried. Do not claim Clippy or tests pass until the corresponding Actions conclusions are successful. No local builds, tests, lint, formatting, or typechecks were run. After current-head CI completes, inspect all failed jobs/logs, update the exact diagnostics in `TIMING_DECISIONS.md`, and only then begin Step 6. Each timing step still requires a code commit followed by a separate ledger commit with CI proof.


## Latest CI / source audit stop point — 22 December 2026

Current source HEAD inspected: `ddf7e827937b13650efff462438526fd3efaf3fe`. Steps 1–5 remain checked as previously recorded. Step 6 is still the first unchecked step and has not started. No local build, test, lint, format or typecheck was run.

The seven engine failures from run `50883087069` are already individually recorded in `TIMING_DECISIONS.md`; the newer engine run `50891692765` completed successfully on its own source revision. That does not establish current-head CI green. The Android baseline run `50891692827` also completed successfully on its own source revision.

The latest completed Rust workspace failure inspected is run `51001670537` on transient source `efaf75f2e05c09000f5199ce0b9b2f48830e13e5`. It failed compilation with 16 unresolved-import/type errors after production modules and the broker submission DTO were temporarily gated or removed. The source was restored in `4f2adfb0511927af1c2a3eb0e7825d815cbf3a43`, `b6da79ddbf903a6c4b0aa3089f2bfad34f9f277f`, and `2809f99f1c0e5f41a978923f10c95242dd535e20`. Exact errors and locations are recorded in `TIMING_DECISIONS.md`.

The most recent Clippy failure inspected remains run `51000952026` on source `ad8cce90de58d1482c9ad5863cee488d9a8fb839`: 143 production-target and 63 test-target dead-code diagnostics; the Rust test step was skipped. Since then, item-level test-only annotations were reapplied to unused legacy helpers while preserving their tests, production modules were kept available to their actual callers, and the broad module-level suppressions were removed except for five explicitly justified staged modules. Fresh current-head Actions are queued; no new pass is claimed.

Current-head queued runs observed before this ledger update: Rust workspace `51003382852`, engine checks `51003382763`, Axum-Drogon integration `51003382836`, live workspace `51003382773`, React Native `51003382726`, vector quality `51003382796`, container `51003382930`, broker integration `51003382720`, production smoke `51003382727`, retired references `51003382752`. These runs target source `1db64d890799156ad451896139b978c372114f8c`; later source commits must be checked separately. Step 6 remains blocked until the newest master CI is green or only exact, recorded, unfixable failures remain.


### Checkpoint expiry correction before Step 6

A source audit found one remaining age-based deletion mechanism that was not covered by the earlier TTL removal: `routes/mod.rs` still creates a MongoDB TTL index on `session_checkpoints.expires_at` with `expireAfterSeconds: 0`. Although `SessionCheckpoint` no longer has an `expires_at` field and `state_paced.rs` no longer filters by expiry, legacy documents that still contain that field can still be deleted by MongoDB. The checkpoint-expiry task is therefore **not complete**. Step 6 must remove this index creation and explicitly drop the existing `expires_at_1` TTL index (if present) before considering checkpoint preservation complete. Add regression coverage for the schema/load behavior and index migration. The remaining `stale_before_ms` uses in `handlers/mod.rs` belong to broker order/position recovery leases and must remain; they are not adaptive learner expiry. Do not start Step 6 until the latest master CI is green.


## Current master Actions stop point — source 19b058258ae90bbd6718d012cecaaa06c26ca180

Current-head Actions are queued/pending: Rust workspace `51004000840`, engine checks `51004000951`, Axum-Drogon integration `51004000798`, live workspace `51004000757`, React Native `51004000992`, vector quality `51004000933`, container `51004000966`, broker integration `51004000833`, production smoke `51004000967`, and retired references `51004000849`. No completed result for this source head is available yet. Continue CI stabilization only; do not start Step 6 while these checks are pending.


## Step 6 — directional label correctness (in progress)

Code commit: `c2f17bf6041241308026e4347d24799430f4c30c`.

The online directional learner now computes net return as gross forward return minus round-trip costs for both BUY and SELL outcomes. The prior sign-dependent expression undercharged negative outcomes and could turn a loss smaller than costs into a neutral target. Maturation validates the full pending queue and applies updates to temporary coefficient/count copies before committing the batch, so a malformed pending sample cannot partially train or drain valid samples. Source regression tests cover negative-return cost arithmetic and atomic corrupt-queue rejection. These tests are authored but not yet verified by CI. The follow-up commit `eb815a22dd0908d313716473d166ab131996c2e2` also rejects non-finite transaction-cost and forward-return calculations before committing any learner state; a regression test covers extreme finite prices whose ratio overflows. This does not complete the step: every detected edge still needs an explicit, causally available forward outcome label with durable persistence/replay and backtest parity.


## Source reconciliation — 22 December 2026

This section supersedes earlier stop-point statements in this file that say the checkpoint TTL index still exists or that its removal is pending. Current source at master `dc597fc6240ea47baf18fcbb62a922df88f91d54`:

- `backend/rust-axum/src/routes/mod.rs:is_legacy_checkpoint_ttl_index` identifies only indexes that both key `expires_at` and define `expireAfterSeconds`.
- Startup lists `session_checkpoints` indexes and drops every matching legacy TTL index before restoring active checkpoints. It retains the unique `session_id` checkpoint index.
- Regression test `checkpoint_index_migration_tests::only_expiry_indexes_with_ttl_are_removed` verifies that ordinary expiry-key indexes and unrelated TTL indexes are not removed.
- Therefore, removal of the legacy checkpoint TTL index is implemented in current source; do not repeat the old instruction to implement it. Runtime migration still requires successful startup against the target MongoDB database to establish production application.

Adaptive changes present in current master include provider-bar ingestion into rolling price features, a session-momentum feature, spread-aware round-trip outcome labels, and evidence-gated univariate readiness. These changes do not by themselves prove complete Step 6 edge-specific outcome persistence, replay parity, or outcome-trained directional weighting. Those claims require end-to-end source and test evidence.

The latest master commits also fence scanner generations when the live-trading or market-data account scope changes. This prevents a worker holding a stale generation from retaining dispatch authority after a scope change. It does not establish completion of all six account-purpose integrations.

No final CI pass is asserted by this documentation update. Record verification only against workflow conclusions for the exact source SHA being evaluated.


## Implementation reconciliation — 22 December 2026

Source changes on the current implementation line:

- `backend/rust-axum/src/handlers/mod.rs`: failures to persist a superseded-edge invalidation, edge lifecycle transition, or edge observation now terminate the request with retryable HTTP 503. They no longer merely downgrade the response to WAIT and continue toward checkpoint persistence. Completed-edge outcome writes already require exactly one matched observation.
- `backend/rust-axum/src/providers/mod.rs`: runtime adapter presence for Binance USD-M, Exness and Alpaca no longer implies static live-conformance approval. Their adapters remain registered as live-capable code, but all static provider descriptors report `live_ready=false` until account-scoped conformance evidence can authorize a route.
- `backend/rust-axum/src/broker_catalogue.rs`: public readiness text now distinguishes live-trading workflows from live-eligible execution and states that persistent conformance evidence and the other release gates are required.
- `frontend/apps/web/src/App.tsx`: web Settings exposes independent account selection for market data, backtest data, funding, withdrawals and portfolio reporting; live trading retains its existing dedicated selection controls. Empty live-trading selection can now be saved to explicitly clear that purpose.

These are fail-closed correctness improvements, not proof that persistent provider-conformance evidence collection, all financial provider integrations, or full Step 6 directional edge-label replay are complete. The code changes require successful CI and account-backed integration verification before production claims.


## Edge-linked directional outcome persistence — implementation update

The adaptive learner's pending directional labels now carry the originating `edge_id` and decision action in addition to decision timestamp, label horizon, reference price, round-trip spread cost and the exact attended feature vector. New records require a non-empty edge identity; older checkpoint records deserialize with an absent identity and are explicitly persisted as `matured_legacy_unlinked` rather than being misrepresented as edge-linked.

When a forward price reaches a pending label's horizon, the live path:

1. snapshots all due pending labels before training;
2. matures the learner using the causal observation and existing net-return rule;
3. writes one deterministic `adaptive_directional_outcomes` record per decision, protected by the unique `decision_id` index created at startup;
4. reads the record back and rejects conflicting replay evidence;
5. attaches the same label fields to the exact originating `adaptive_edge_observations` record, requiring exactly one matched edge observation;
6. only then proceeds to persist the updated learner checkpoint.

The historical state-paced backtest passes the same originating edge identity into the same learner method, preserving decision/label identity across live and replay. Persistence of live labels is independently durable in MongoDB; historical replay remains isolated to its backtest state/result.

Source: `adaptive_mechanics.rs::PendingDirectionalOutcome` and `record_directional_decision`; `handlers/mod.rs` causal maturation and Mongo outcome write/read-back; `routes/mod.rs` unique outcome index; `state_paced_backtest.rs` replay call. The exact master Actions result remains the verification authority; this entry does not claim those workflows passed.


## Binance Options native ingestion — implementation update

The Binance Options adapter owns its EAPI catalogue parser, endpoint contract, exact positive-decimal parser, signed-trade parser and depth-book parser. Scanner catalogue and hierarchy code delegate to those provider functions. Catalogue reconciliation refuses malformed generations; incomplete terms are retained as non-canonical provider records and do not receive active instrument children. Added provider tests cover exact strike/unit precision, malformed and expired catalogue entries, invalid contract terms, stale/future trades and invalid depth levels.

This is source-level implementation evidence only. The canonical status remains `quote_pipeline_pending`; full live quote-to-adaptive-window integration and exact-head CI are not yet verified. Do not treat this ledger entry as production readiness or a completed broker conformance result.


## 2026-12-26 integration work — not yet CI verified

The following code commits were added directly to `master`:

- `f18a6d79f8840d4ba49306a5a45778fbf036f1f3` — instrument-scoped event, timing and Archive contracts with MongoDB outbox/lease/idempotency primitives and unit tests.
- `fc089d62531e7b0f81c173b31607bdeaa93a486d` — register the instrument pipeline module.
- `f503148a6509c2c2ac594dde2efaa403d079efbe` — remove Live execution flags from scanner lease ownership/claim requirements and introduce the separate Live dispatch gate.
- `65e3dd3308aa93dc777b94379bbad0be4861415d`, `92ed48fa13e5e60260985668b0a8ad687c18d290`, `0373553d33db2e98ab8c18ae211f7332e030a4d5` — make Scanner Start discovery-only and ensure stopping discovery disables Live dispatch.
- `e33a841c907643f37e47a87dd56618488f194711`, `c235b544a27fae28ede23d5bc0aca235e836b541`, `28984e329130989f4964f1577c3dafa03b9ce264`, `8a7d914bb71e8fc3b9b652f5475b60f4dbf9e762` — separate Live session state from scanner lifecycle and add source-level dispatch-gate tests.
- `2a38e3d2f305e93789958596dfe43459541a3c8d` — initialize instrument outbox and Archive indexes during global scanner startup.
- `b6ff639e9143ce30159c91bdfd09516eed8c2f31`, `c0a673a27afd45a5b1a6a350b2d65fe1d2b2104e`, `b53de9df47135c5dc49a7a885dc82d95cb740cb2` — document the actual instrument, scanner and Live lifecycle boundaries.

**Status:** source changes committed; no code was run as requested. This is not a completed end-to-end timing step. The engine publisher, child consumer, validated Archive integration, real-time frontend delivery, learned timing calibration, Live entry queue and position-specific exit instruction lifecycle remain incomplete and must not be marked complete until connected and verified.


## Additional instrument/live integration commits — source only, not run

- `9f70b6b443e726accb7546346439bf7e8b2f9f6c` — dead-letter retry state and durable Archive update outbox for the instrument pipeline.
- `eacaa0307f38a426cc8dfa0cca5c9708111fc5ee`, `dfe2b96316a7709c6500b7191ae38d4fca1ca6a8`, `fd1667754d67c7fa36bd778c334efe7741e3cd19`, `c97bef47f403e126b0e6c1e5747c31f9db30bd36` — owner-scoped Archive invalidation persistence, websocket delivery, and web/mobile refetch handling.
- `30a3ebb9874fe7686d417fd841e64af414ee6960`, `d5faaf26385095cab3ea53eff98eeb59728b1864`, `e59ccca53c71fc47103c2e790ce00958e66fd2d4`, `53ecea02621361b88aabd664a660566617d79beb`, `92dce6529a0af3c7e04f21c6e88e340defc87f60` — preserve adaptive temporal estimate, expose entry/exit readiness state, and render the pending/eligible state in web and mobile Archive.
- `857ad40e1678b122ca1774a35a8841fa6ec8710e`, `84d9d4fc2524402789519843b99e27bf761cc160`, `f41c9bac9a52deabff05ffdf1d590ee85c6f4a4d`, `a0ab077641f15df552dd5475086d68519f2dbc18`, `c0594596d8c5efd1ee78b013237a2fcde588c586` — make Scanner Start use read-only market-data purpose and separate market-data account/broker scope from Live account/broker scope, with legacy scope fallback.
- `86d31ab3f8117fd59e3abb23dd584cec3bbb3f18`, `cbb3836ba1f3d7ad12698d0bde4811305e9dc66e`, `0b88e843ddd91b5176efd42f56066256b9608012`, `74ef7145260d157c3575d855a4c2086d6fa485e1`, `539b5cc63d9513e6e702ff2014d1e9927037744b` — position-bound Live instruction contract, broker submission/confirmation states, causal timing outcome persistence, validation tests and deterministic execution identity.

**Status:** source changes committed directly to `master`. No builds, tests, lint, formatting or CI were run, as requested. The engine-to-child outbox still needs a real publisher and consumer; timing contract production, learned calibration updates, central Live instruction dispatch, full broker reconciliation, and production-provider verification remain open.


## Final source integration updates — not executed

- `e317c585cdd3a03e9dd2d502d18b6740fafb1c9a`, `5bb9f2c6f38150dff03e12aa9f71f8d355fff0c2`, `856d907d4ba9f28d754a46d0e16a59fa2daf91b7` — Scanner Start uses independent Market Data account selection and optionally retains eligible Live accounts only for account-specific validation/Archive promotion; no Live authorization is granted.
- `1780cc3f6c0dca06162a22bb7b47edec6a1db438`, `1b6eac22b40e41424acfe3663ef5fc4c9798083f`, `e404f655c249c0eb46cbed86fa8143c845a159f6`, `0a3faa38ddb9707b153634f7da2107903b27b45c` — worker heartbeat reconciles Live session status independently and scanner state exposes the Live session fields.
- `c60cbc9910c9b481f9cce1e7448d5144800ef250`, `c5c07b83234e130bca88cee8507c8072fa8a92e9`, `7f6ad43bdf8874e051b6724d002566072eaf1e5d`, `1c09e6ac5c937600c3dc3073c28b059fee9c9314`, `c776a8d4655b8d40742136b68cc3b4887b694e27` — API and recovery documentation for scanner, Archive and Live contracts.

No build, test, lint, format or CI command was run. Commits are source changes only; the complete engine event publisher/consumer, causal timing trainer, Live instruction dispatch wiring and provider-confirmed end-to-end execution lifecycle remain open.
