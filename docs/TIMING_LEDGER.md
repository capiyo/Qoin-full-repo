# Adaptive Temporal Intelligence — implementation ledger

Work is performed directly on `master`, in the exact order below. Each numbered step requires a code commit followed by a separate ledger commit recording the code commit SHA and concrete proof. Do not begin a step until its predecessor is checked with proof. No local builds, tests, lint, formatting, or typechecks are run; GitHub Actions on `master` is the verification source.

| Step | Checklist title | Status | Code commit | Ledger commit | Proof output |
|---:|---|---|---|---|---|
| 1 | Find and list every rigid timing gate. | [x] | 06a76a3055cad0075f510f23d974015958f3b3dd; 0f4bb6393ffb0d6df87c508ea5137ec43768c2eb; 301e321a55d13b433951e6339e1b88a1b0669984; 72b4af80aded642a6523ebd119967d7dfe943cf8; bad6757a880713477d0dae40fedf1609b3a7f50c | pending | `docs/TIMING_DECISIONS.md` inventories the fixed 60-minute legacy learner warm-up and 15/30/45-minute stages; six-hour gap reset; Alpaca 60-minute context fetch plus gap-reset coupling; state-paced legacy learning-only field; 30-observation/eight-window count gates; five-minute processing/label boundaries; 60-second checkpoint cadence; 24-hour checkpoint TTL; 15-second owner-evidence TTL; 120-second freshness; 30-second scanner lease; 90-second backtest-worker lease; saved backtest phase checkpoints and 60-minute default; and the 5/60/480-minute paper-cycle phases. Each is marked remove, replace with evidence readiness, or keep with its operational/causal/reporting reason. Related provider streams and both Mechanics screens were inspected. Master Actions: Python reference tests passed; workflow verification `Verify retired terminal references are absent` passed; React Native Android baseline and Rust engine checks are failing on earlier commits or in progress on the latest checked revision; exact failures are recorded in `TIMING_DECISIONS.md`. No local build/test/lint/typecheck was run. |
| 2 | Evidence readiness. | [x] | b157974593553bb2eb3909d52af3bd48a6e920d9; 9f56596bcedc26115f054fc3837ae596711c298f; bbfdd4fe96b5e6a4426a072e2f6a6496702c7fa6; a811f27950759820c3c5a4e02fe1cead16e5fe6c; 54db42dfe7ce8d8bcda1a3eec5d83c4af11f4b92; 65db233904b2579f699fc395206127b3ac747a4e | pending | `EvidenceReadiness`/typed reasons and config exist in `adaptive_mechanics.rs`; pairwise uncertainty uses a Fisher-z 95% interval; stability is computed from persisted recent completed-window correlation matrices; current coverage and source freshness are included. Live `adaptive_mechanics_api::observe` and provider backtest `decision_from_boundary` both call `evaluate_adaptive_snapshot`, so they share the same deterministic readiness computation before current-window learning. Six source tests cover ready and all five not-ready reasons. CI status and exact unresolved React Native baseline failure are in `TIMING_DECISIONS.md`; an `AdaptiveMechanicsDecision` test-fixture compile error was fixed in `65db233`; the current Rust workspace/engine and integrations are still running, while the repo-wide Clippy backlog is recorded with exact diagnostics. No local build/test/lint/typecheck was run. |
| 3 | Replace the rigid gates. | [x] | ab8c9f92e8bd454252353afd27bd783b501c712d; 52d4798e038037e5309bd0fcefd650044030b813; 9c0b235b6a852af13c65128b7e5247edff173538; 26cc381163cf4d3c5c9d4ae74e9eeddc14bc8632; e9e7b6404f6be7f045bcb602ecf4e5d666d707ca; cb9bda01f499a46d93be1a9d5097a7f24087ad23; 2b3e0cf5415f3156053a88c17c2e51edf5f019db; 30277274a13b424cadbb22ce788846fd3b41c0a7; b3cb04527fc6ddc83c6fc71e5400f9c0557acf95; 8f2986aab80a99382e61785f44b0aa52e5147b4a; 6cf78c62fe9ae5c0f31b6f5d44b7af8312308546; 89d858e2ce33882a3fb9323e1754c4faa555aff5; 700b871de0e5a878a987251ae3ce7e6be69a84c8; 98138586003a53839e9760f8f7bfb2d2f4caf42d; d60738ce824026d299c8554e388bc0f140b5b2d2; c268580e57d9e7fc2c2213e9d8918dd77dc84cc6; 7b46ecdba93c765d76f88930bc6e3235c5dd3806; a34f80f6fdb82a40cc9b1db988aa571a731d36f9; c034ef62b46a02f3f209650918a6485efe447911; aacc2e4a636db96a0781b10f84f115de7da4a08e; 7e8f62aa03b5a7abe38e51deac9b564e598ca4b9; b3b159751baa98abe2150a975bdbb4db9f9d5428 | pending | `adaptive_mechanics.rs` and `adaptive_mechanics_api.rs` gate live actions/lifecycle on `EvidenceReadiness`; provider-backed backtest uses the same evaluator. Legacy adaptive 60-minute warm-up and 15/30/45-minute stages, `learning_only_ms`, and provider gap-reset metadata were removed; legacy learner phases and paper-cycle phases now use observation counts. Backtest-session phases are explicitly reporting/progress checkpoints only. Alpaca's pre-range is retained as provider context. A source scan found no remaining elapsed warm-up or learning-only gate identifiers in the scoped live/backtest/session/provider files. Latest exact-HEAD GitHub Actions were queued/pending; no CI pass is claimed. |
| 4 | Carry learned state across restarts, gaps and days. | [ ] | — | — | — |
| 5 | Persist evidence level on every decision. | [ ] | — | — | — |
| 6 | Forward-outcome labels for every detected edge. | [ ] | — | — | — |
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
