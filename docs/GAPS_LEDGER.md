# Backtesting, scanner and live-trading gaps ledger

Repository: `capiyo/Qoin-full-repo`
Working branch: `master`
Baseline HEAD inspected: `6c2ca1766d93330e401570df75450f0d3e35860a`

Each step is completed only after its implementation commit is pushed, its proof is recorded in a separate ledger commit, and the latest master GitHub Actions results have been inspected. No local builds or tests are run.

| Step | Exact step | Status | Code commit | Ledger commit | Proof / remaining gap |
|---|---|---|---|---|---|
| 1 | CI baseline. | [x] | `07f359fa2a0b0221d34051b2db39d15f8f56d292` (CI failure decision record) | Pending | Master baseline HEAD `6c2ca1766d93330e401570df75450f0d3e35860a`: run `50878776402` success; `50878776377` failure; `50878776367` failure; `50878776376` failure. Exact failed-job output and test names are in `docs/GAPS_DECISIONS.md`. Step is checked as inspected with failures explicitly recorded, not as green.
| 2 | Remaining one-hour constants. | [ ] | — | — | — |
| 3 | Provider fee and margin schedules for backtests (ledger Backtest item 4). | [ ] | — | — | — |
| 4 | Handler-path regression tests per provider. | [ ] | — | — | — |
| 5 | Scanner eligibility and rejection counters. | [ ] | — | — | — |
| 6 | Defense in depth in the dispatch core. | [ ] | — | — | — |
| 7 | Scanner lease is liveness only. | [ ] | — | — | — |
| 8 | Account pre-flight diagnostics (read-only, no orders). | [ ] | — | — | — |
| 9 | Testnet end-to-end script hardening. | [ ] | — | — | — |
| 10 | Deploy defaults and runbook. | [ ] | — | — | — |
| 11 | Tests and documentation. | [ ] | — | — | — |

## Validation policy

- No local build, test, lint, format, or typecheck commands.
- GitHub Actions is read-only evidence. Record exact run IDs, conclusions, and failing log lines; never infer a pass from source inspection.
- Preserve all existing risk, authorization, broker, protective-order, kill-switch, idempotency and reconciliation controls.
- No implementation may submit an order outside the existing Start flow.
- MongoDB remains authoritative; persist derived state only; never store credentials.
- Provider cost values require official provider documentation to be labeled Published. Otherwise mark them Assumed, use conservative existing defaults, and expose them as configurable.
- Keep provider-neutral names outside provider folders, the registry, provider-specific frontend files, and documentation.
