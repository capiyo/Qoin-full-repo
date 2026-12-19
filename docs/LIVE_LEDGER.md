# LIVE_LEDGER

Work is performed directly on `master`, one commit per numbered item. No builds, tests, lint, formatting, or typechecks are run.

| Item | Checklist title | Status | Commit | Proof result |
|---:|---|---|---|---|
| 1 | Scanner worker. | [x] | a5ecdb8c6db34ccc98de4ea1c785acba9d69a239; 2cc5416fe22d10f3aa05b1bea3021fdb535a2846; 244690643b3d943b60a41b2f9c5f54a4c31d74cb; ed7b279ca1cc9481cf2ca49a4b306149fc8d89a9 | Extracted worker/helpers/tests to scanner_worker.rs; main.rs declaration and single route startup spawn; authoritative decision collection aligned; CLOSE/reverse uses reduce-only dispatch when supported; WAIT excluded; per-submit switch/lease checks; no-account, provider-not-ready, kill-switch and lease-loss statuses; deterministic IDs/idempotency retained; provider-name grep over scanner_worker.rs has no matches. |
| 2 | Kill switch and Start/Stop semantics. | [x] | 7b4dfa77c4706bdae21de8c680bab8cb183ba328; 1011586c648fb5b6e8b6fc712e833a8d2ff3ffb3 | Global and owner-scoped read/engage/release handlers and gateway proxies; env override; dispatch checks both switches; scanner state exposes kill-switch state, lease, last cycle, last decision and last order result; Start atomically sets running/live/enabled and Stop sets stopped/disabled. |
| 3 | Provider-neutral credential flow. | [ ] | — | Not implemented: existing credential connect paths remain provider-specific; no descriptor-driven generic component/endpoint or adapter credential-verification method. Existing encrypted envelope and zeroizing payload are reusable, but runtime adapters still rely on deployment credentials. |
| 4 | Make Binance USD-M live-capable. | [ ] | 6d92a32a5d1687d287a7f699737ebc911b660a69; 58d1791f808b0ff724e431d6043d4c0fff6b9735; 68de01032b56be27cad3bb1fabeadefde302fdea | Partial adapter work: reduce-only capability and STOP_MARKET placement/recording added, with stop-price validation before entry. Still unchecked: per-credential testnet/mainnet selection and user-scoped credential loading are absent; adapter is only registered from deployment BrokerEnvironment credentials; descriptor remains live=false/live_ready=false; mock-server conformance is not complete. |
| 5 | Exness live adapter. | [ ] | — | No providers/exness/broker_adapter.rs implementation or live registry entry; current generic skeleton remains. |
| 6 | Alpaca live adapter. | [ ] | — | No providers/alpaca/broker_adapter.rs implementation or live registry entry. |
| 7 | Execution audit trail. | [ ] | — | Existing decision status records do not yet capture the complete per-account fills, fee, timestamps and realized-PnL reconciliation fields required. |
| 8 | Live panel status UI. | [ ] | — | Kill-switch API client methods exist, but LiveTradingPanel does not yet render the complete provider-driven account, lease, kill-switch, decision and per-account order status view. |
| 9 | Testnet and paper end-to-end scripts (written, never executed by you or CI). | [ ] | — | No manual-only testnet/paper end-to-end script or runbook command has been added. |
| 10 | Remove MT5 completely. | [ ] | — | MT5 references remain in the listed workflow, frontend, mobile and research documentation paths. |
| 11 | Test code, config and docs (written, not run). | [ ] | — | Required worker, credential, adapter conformance tests and broker-neutral runbook/state-of-repo docs are not complete. |

A checkbox is checked only after its stated proof has been inspected in the repository. Items that cannot be completed remain unchecked with the exact reason recorded here and in `docs/LIVE_DECISIONS.md`.
