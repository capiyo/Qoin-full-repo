# Live execution implementation and conformance map

Updated: 2026-12-19  
Branch: `master`

This document records source-level and written-test coverage. No build, test, lint, format or typecheck command was invoked manually. GitHub Actions may run configured workflows automatically after pushes. Test source is evidence of coverage intent, not evidence that the tests pass.

## Safety invariants

- CI workflows set `QOIN_LIVE_KILL_SWITCH_ENGAGED=true`, `QOIN_LIVE_EXECUTION_APPROVED=false`, `QOIN_LIVE_TRADING_CONFIRM=false`, and `QOIN_TRADING_MODE=paper`.
- The testnet/paper end-to-end script refuses CI, production hosts and any environment other than an explicitly confirmed paper/testnet account. It was not executed.
- No unit test, CI workflow, scheduled job or research workflow submits real-money orders.
- Global, owner-scoped and environment kill switches are checked by dispatch; the scanner also checks the lease immediately before every dispatch.
- Deterministic client order IDs and durable broker operation journals prevent automatic resubmission after an unknown result.
- A default `BrokerRegistry` remains empty even though the provider catalogue advertises live-ready adapters. Runtime startup registers only the intended stateless owner-credential resolvers.

## Worker and dispatch

| Area | Source and written coverage |
|---|---|
| Single scanner worker | `scanner_worker.rs` owns the worker, lease, bounded task helpers and tests; `main.rs` declares it; existing route startup spawns it once. |
| Decision source | Worker reads `AppState.state_paced_decisions`, the same authoritative collection as dispatch. |
| Signal handling | WAIT is ignored; CLOSE and reverse signals use authoritative open-position inventory and dispatch with `reduce_only=true`. Mixed hedge-side close aggregation is rejected. |
| Opportunity skip records | Per-account records include no account, provider not live-ready, kill switch and lease lost. |
| Idempotency | Deterministic decision/account client IDs and the durable order ledger remain in the dispatch core; unknown submit outcomes are reconciled and never blindly resubmitted. |
| Written tests | Worker tests cover kill-switch combinations, WAIT/CLOSE decisions, provider readiness and live/testnet/paper account scope. |

## Kill switches and scanner controls

- Global switch: `trading_controls/_id=execution`.
- Owner switch: `owner_trading_controls/owner_uid`.
- Environment override: `QOIN_LIVE_KILL_SWITCH_ENGAGED`.
- Axum read/engage/release routes and Drogon gateway proxies are present for global and owner scope.
- Start writes `desired_state=running`, `execution_enabled=true`, and `execution_mode=live` atomically. Stop writes stopped/disabled state.
- CI hard-disables the environment switch and deployment release flags in all test workflows.

## Credential and provider coverage

| Provider | Runtime adapter | Credential verification | Supported execution scope | Live descriptor |
|---|---|---|---|---|
| Binance USD-M | Owner-scoped adapter registered unconditionally | Generic descriptor route verifies Futures account permissions and stores per-account testnet/mainnet selection | Market orders, reduce-only closes, STOP_MARKET protection, order lookup and execution-history reconciliation | `live=true/live_ready=true` |
| Exness | Owner-scoped adapter registered unconditionally | Generic descriptor route verifies the exact account, status, trading mode and instrument access | Market entries with attached native stop-loss, full/partial closes, protection amendments, operation status and deal-history reconciliation; pending-order placement/cancellation unsupported | `live=true/live_ready=true` |
| Alpaca | Owner-scoped adapter registered unconditionally | Generic descriptor route verifies exact account identity, active status and paper/live permissions | Long-only market entries with OTO stop-loss, full/partial long closes, stop amendments, cancellation, order/fill lookup and paginated activity reconciliation; short positions unsupported | `live=true/live_ready=true` |

The generic web credential component renders the provider catalogue fields and environments. It seals the submitted payload in-browser with RSA-OAEP/AES-256-GCM; the server stores only the encrypted envelope, owner-scoped mapping and fingerprint. Decrypted credential payloads are zeroized. Alpaca's optional trading scope is intentionally long-only; an external sell fill without a Qoin cost-basis journal causes the risk snapshot to fail closed.

## Provider mock and unit coverage

| Provider | Written tests |
|---|---|
| Binance USD-M | Existing local mock-server tests cover signed account/order paths, idempotent order lookup, rejected protective STOP_MARKET after accepted entry, a reconciled REJECTED protective order, deterministic reduce-only emergency close and no entry resubmission. |
| Exness | Written tests cover native-stop market payload, provider operation ID validation, negative realized-PnL parsing, partial fills/cumulative quantity, fees/currency, realized PnL, provider event times and unknown-operation recovery after adapter restart. |
| Alpaca | Mock-server tests cover account authentication headers and order lookup by deterministic client ID. Written tests cover OTO stop payload, long-only position validation, fresh quote/quantity/stop preflight, signed realized cost-basis arithmetic and unknown close recovery after adapter restart. |
| Generic credentials | Tests cover missing required secrets, invalid environments, unknown providers, exact-account isolation and rejected/blocked provider account snapshots. |
| Registry | Test asserts the default unconfigured registry remains empty even while Binance USD-M, Exness and Alpaca descriptors are live-ready. |
| Audit | Test proves realized PnL participates in immutable broker execution event identity. Durable execution events persist/reload realized PnL and reconciliation appends per-account decision audit records. |

## Audit data

Normalized execution reports carry execution ID, cumulative and last fill quantity, last fill price, fee amount/currency, realized PnL and event time. Durable fill events include the realized-PnL value in their fingerprint; reconciliation reloads the same values and appends them to the state-paced decision's account-specific audit trail. Binance USD-M and Exness use provider-reported realized PnL. Alpaca calculates long-close realized PnL from the average entry cost basis persisted before the close request. Missing provider economics, mismatched fee pairs, incomplete identity or unknown order outcomes fail closed.

## Manual end-to-end

`scripts/live-e2e-testnet.sh` is manual-only. It requires explicit confirmation, an owner-scoped paper/testnet account, verifies the environment, exercises scanner dispatch/reconciliation and closes the resulting position. It was not executed. Never run this script against a live-money account.

## Remaining provider limitations

- Exness does not advertise pending-order placement or cancellation.
- Alpaca does not support short entries/positions in this adapter; external sell fills without Qoin's cost-basis journal are rejected by risk snapshot validation.
- Alpaca activity pagination has a finite safety bound; exceeding it blocks risk snapshots and reconciliation.
- A live-ready descriptor is a supported adapter capability flag, not a profitability claim or an override of funding, risk, operator approval or kill switches.
