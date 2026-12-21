# Adaptive Temporal Intelligence — implementation ledger

Work is performed directly on `master`, in the exact order below. Each numbered step requires a code commit followed by a separate ledger commit recording the code commit SHA and concrete proof. Do not begin a step until its predecessor is checked with proof. No local builds, tests, lint, formatting, or typechecks are run; GitHub Actions on `master` is the verification source.

| Step | Checklist title | Status | Code commit | Ledger commit | Proof output |
|---:|---|---|---|---|---|
| 1 | Find and list every rigid timing gate. | [x] | 06a76a3055cad0075f510f23d974015958f3b3dd; 0f4bb6393ffb0d6df87c508ea5137ec43768c2eb; 301e321a55d13b433951e6339e1b88a1b0669984; 72b4af80aded642a6523ebd119967d7dfe943cf8 | pending | `docs/TIMING_DECISIONS.md` inventories the fixed 60-minute legacy learner warm-up and 15/30/45-minute stages; six-hour gap reset; Alpaca 60-minute context fetch plus gap-reset coupling; state-paced legacy learning-only field; 30-observation/eight-window count gates; five-minute processing/label boundaries; 60-second checkpoint cadence; 24-hour checkpoint TTL; 15-second owner-evidence TTL; 120-second freshness; 30-second scanner lease; 90-second backtest-worker lease; saved backtest phase checkpoints and 60-minute default; and the 5/60/480-minute paper-cycle phases. Each is marked remove, replace with evidence readiness, or keep with its operational/causal/reporting reason. Related provider streams and both Mechanics screens were inspected. Master Actions: Python reference tests passed; workflow verification `Verify retired terminal references are absent` passed; React Native Android baseline and Rust engine checks are failing on earlier commits or in progress on the latest checked revision; exact failures are recorded in `TIMING_DECISIONS.md`. No local build/test/lint/typecheck was run. |
| 2 | Evidence readiness. | [ ] | — | — | — |
| 3 | Replace the rigid gates. | [ ] | — | — | — |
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
