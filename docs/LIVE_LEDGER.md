# LIVE_LEDGER

Work is performed directly on `master`, one commit per numbered item. No builds, tests, lint, formatting, or typechecks are run.

| Item | Checklist title | Status | Commit | Proof result |
|---:|---|---|---|---|
| 1 | Scanner worker. | [ ] | 4df76709f619aaf4a04932fba127f70a0b0c7c14 (superseded extraction commit); correction commit pending | Worker and listed helpers extracted to scanner_worker.rs; module declared and spawned; decision query now uses AppState.state_paced_decisions. CLOSE/reverse reduce-only, pre-submit owner/global kill-switch read, and no-account/lease-loss opportunity statuses remain incomplete; item deliberately unchecked. |
| 2 | Kill switch and Start/Stop semantics. | [ ] | — | Not yet verified |
| 3 | Provider-neutral credential flow. | [ ] | — | Not yet verified |
| 4 | Make Binance USD-M live-capable. | [ ] | — | Not yet verified |
| 5 | Exness live adapter. | [ ] | — | Not yet verified |
| 6 | Alpaca live adapter. | [ ] | — | Not yet verified |
| 7 | Execution audit trail. | [ ] | — | Not yet verified |
| 8 | Live panel status UI. | [ ] | — | Not yet verified |
| 9 | Testnet and paper end-to-end scripts (written, never executed by you or CI). | [ ] | — | Not yet verified |
| 10 | Remove MT5 completely. | [ ] | — | Not yet verified |
| 11 | Test code, config and docs (written, not run). | [ ] | — | Not yet verified |

A checkbox is checked only after its stated proof has been inspected in the repository. Items that cannot be completed remain unchecked with the exact reason recorded here and in `docs/LIVE_DECISIONS.md`.
