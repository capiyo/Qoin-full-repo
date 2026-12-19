# Live execution decisions and implementation proof

Updated: 2026-12-19  
Repository: `capiyo/Qoin-full-repo`  
Target branch: `master`

## 1. Scanner worker

The existing worker was moved into `backend/rust-axum/src/scanner_worker.rs`; it is declared once in `main.rs` and spawned by the existing route startup only. The route module calls that worker; no duplicate worker or competing lease was added. The worker reads `AppState.state_paced_decisions`, the same authoritative collection used by dispatch. It retains lease generation checks, bounded task execution, deterministic decision/account client IDs and the durable unknown-outcome no-resubmit rule.

WAIT is ignored. CLOSE and reverse signals inspect owner/account positions and send reduce-only close orders when the adapter supports them. Mixed hedge-side closes are rejected with an audit reason. The worker checks lease and global/owner/environment kill switches immediately before dispatch and records per-opportunity reasons for no account, provider not live-ready, kill switch and lease loss. Account scope admits live accounts, Binance USD-M testnet, Alpaca paper and Exness demo only.

## 2. Kill switches and scanner controls

The existing global `trading_controls` document with `_id=execution` remains authoritative. An owner-scoped `owner_trading_controls` record was added beside it. Read, engage and release routes are exposed through Axum and Drogon. The dispatch core halts when either persisted switch or the environment override is engaged. CI sets `QOIN_LIVE_KILL_SWITCH_ENGAGED=true`, disables live approval and confirmation, and uses paper mode. Start atomically sets running/live/enabled; Stop sets stopped/disabled.

## 3. Provider-neutral credentials

The provider catalogue supplies field descriptors, required/secret flags and environment choices. The authenticated generic connect route validates the descriptor and delegates exact read-only account verification to the provider. The Drogon gateway proxies catalogue, public key, connect, list and disconnect. The web UI renders one generic credential form and seals credentials in-browser with RSA-OAEP/AES-256-GCM. MongoDB stores only the encrypted envelope, fingerprint and owner-scoped account mapping. Decrypted payloads are zeroized. Binance USD-M and Alpaca bind their selected testnet/mainnet or paper/live environment to the owner-linked connection; active owner connections never fall back to deployment-wide secrets.

## 4. Binance USD-M

The descriptor is `live=true/live_ready=true`. The adapter is registered even when a deployment has only owner-linked credentials. The scoped resolver loads the exact owner's encrypted key/secret and account-selected testnet/mainnet environment. The unconfigured default `BrokerRegistry` remains empty. Market orders, reduce-only closes and native STOP_MARKET protection are supported. If an accepted entry's stop is rejected, not found, lookup fails or reconciles to a non-working status, a deterministic reduce-only emergency market close is submitted; the entry is never blindly resubmitted. The scanner's CLOSE/reverse path passes `reduce_only=true`.

## 5. Exness

The owner-scoped Exness adapter is registered and the descriptor is live/live-ready for its supported market-order scope. Each call loads the owner's encrypted Ed25519 credentials for the exact account, verifies account identity and active trading mode, and uses the assigned gateway. It provides account/instrument/quote/margin snapshots, market entries with attached native stop-loss, full/partial position closes, position protection amendments, operation status and deal-history execution reports with fill, fee, timestamp and realized-PnL fields. Pending-order placement and cancellation are explicitly unsupported. Incomplete account/risk snapshots fail closed. Raw Exness transaction stream events are stored separately from the normalized broker execution ledger.

## 6. Alpaca

The owner-scoped Alpaca adapter is registered and the descriptor is live/live-ready for its supported long-only scope. Generic credential verification checks the exact account ID and paper/live environment. The adapter supports market entries with OTO stop-loss, full/partial long closes, stop amendments, cancellation, order lookup, paginated fill activities, account/instrument/margin snapshots and realized PnL from the average cost basis journaled before Qoin-managed closes. Short positions, external sell fills without Qoin cost-basis records, unknown outcomes and incomplete activity pagination fail closed.

## 7. Execution audit trail

Normalized execution reports include execution identity, cumulative and last fill quantity, fill price, fee amount/currency, realized PnL and event time. Durable execution events persist realized PnL and include it in their immutable fingerprint; reconciliation restores the same field and appends it to the account-specific state-paced decision audit. Binance USD-M and Exness use provider-reported realized PnL. Alpaca derives long-close realized PnL from the durable pre-close average-cost record. Audit persistence failures are non-fatal to dispatch, but are surfaced as audit failures.

## 8. Live panel

The Live Trading panel shows provider/account connection state, environment, scanner status, lease health, last cycle, last decision, last order result and skip reason. Owner/global kill switches are available in the panel.

## 9. Manual paper/testnet end-to-end

`scripts/live-e2e-testnet.sh` is manual-only. It refuses CI, production and non-paper/testnet environments, requires explicit confirmation, checks owner/account/environment mapping, starts the scanner, reconciles and closes the resulting position. It was not executed.

## 10. Retired terminal integration

Known references were removed from workflow configuration, UI, credential/OAuth copy, mobile mappings, research docs, broker-neutral docs and this decisions file. The checklist title is neutral so it does not self-match. A dedicated push workflow runs case-insensitive `git grep` over tracked text contents and `git ls-files` over every tracked path. The current run is queued; the ledger leaves this item unchecked until that grep-only workflow reports success. Historical commit messages are outside the current tracked-tree search.

## 11. Tests, configuration and documentation

Written coverage includes worker gate/scope tests, provider credential descriptor and account-snapshot fail-closed tests, default-empty registry test, Binance mock-server protection/reconciliation tests, Exness operation/payload/deal/restart tests, Alpaca authenticated mock-server and order-lookup tests, OTO/position/PnL tests, and durable realized-PnL fingerprint tests. Ignored MongoDB restart tests are written but not executed manually. CI workflows set the environment kill switch, disable live approval/confirmation and force paper mode. The conformance map is `docs/LIVE_EXECUTION_CONFORMANCE.md`; provider-specific runbooks are `backend/rust-axum/EXNESS_EXECUTION.md` and `backend/rust-axum/ALPACA_EXECUTION.md`.

No build, test, lint, format or typecheck command was invoked manually. GitHub Actions may execute configured workflows automatically after pushes. The engine remains unvalidated research; no profitability or production-readiness claim is made.
