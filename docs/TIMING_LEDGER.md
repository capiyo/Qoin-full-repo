# Adaptive Temporal Intelligence — implementation ledger

Work is performed directly on `master`, in the exact order below. Each numbered step requires a code commit followed by a separate ledger commit recording the code commit SHA and concrete proof. Do not begin a step until its predecessor is checked with proof. No local builds, tests, lint, formatting, or typechecks are run; GitHub Actions on `master` is the verification source.

| Step | Checklist title | Status | Code commit | Ledger commit | Proof output |
|---:|---|---|---|---|---|
| 1 | Find and list every rigid timing gate. | [ ] | — | — | — |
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
