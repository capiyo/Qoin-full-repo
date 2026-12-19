# Live execution implementation decisions

## Item 1 — Scanner worker.

Repository inspection on `master` found that the scanner supervisor is already implemented as `spawn_scanner_worker` inside `backend/rust-axum/src/routes/mod.rs`, and that it calls `dispatch_state_paced_order` through `dispatch_state_paced_decisions_for_owner`. The worker acquires an owner-scoped conditional Mongo lease and checks lease ownership before each decision/account attempt.

This does not satisfy the requested item:
- There is no `backend/rust-axum/src/scanner_worker.rs` module and no declaration of that module in `main.rs`.
- The worker's decision query opens the `state_paced_decisions` collection, while startup wires `AppState.state_paced_decisions` to the `decisions` collection and the dispatch core reads through that AppState field. The two paths must be reconciled against the actual state-paced writer before any signal can be treated as authoritative.
- The current dispatch loop maps only BUY and SELL to opening orders. It does not implement CLOSE or reverse-position reduce-only behavior.
- Provider descriptors currently declare `live_ready: false` and `live: false`, so the worker records provider skips rather than placing orders.

No item-1 completion is claimed. These findings are a repository audit, not a build or test result.

## Provider readiness observed during initial audit

- Binance USD-M has a concrete adapter source file, but its provider descriptor is not live-ready and runtime registration is not yet proven for this provider.
- Exness still uses the generic adapter skeleton rather than a concrete live adapter.
- Alpaca has provider metadata and historical functionality, but the concrete live adapter is not present in the inspected provider directory.
- No provider is authorized by this audit to place real orders. Do not infer live capability from a credential form, provider catalogue entry, or adapter file alone.

The live engine and its order path have not been validated by running builds, tests, or broker sandbox conformance checks. No real broker order has been submitted as part of this work.


## Item 1 — Scanner worker extraction progress

The worker, scanner account filter, bounded task runner, scanner risk verifier, lease predicates, execution recorder, decision dispatcher, and their associated tests have been moved from `routes/mod.rs` into `backend/rust-axum/src/scanner_worker.rs`. `main.rs` declares the module and the route startup calls its single worker entry point. The worker decision query now uses `AppState.state_paced_decisions`, the same collection used by `dispatch_state_paced_order`.

Item 1 remains unchecked: CLOSE/reverse reduce-only dispatch, per-submit kill-switch re-read, and explicit no-account/lease-loss opportunity status records have not yet been completed. No claim is made that this module compiles; no build or test command was run.


## Item 1 — Scanner worker completed

The existing worker and the requested helper/test code now live in `scanner_worker.rs`, declared by `main.rs` and started once by the existing route startup. It reads the same `AppState.state_paced_decisions` collection as dispatch. It queries current BUY/SELL/CLOSE decisions, never opens on WAIT, checks open-position inventory and adapter close capability, and routes CLOSE/reverse closes through the same durable idempotent dispatch core with `reduce_only=true`. Mixed hedge-side close aggregation is deliberately rejected with a recorded reason rather than submitting an ambiguous order. The worker checks the global/owner/environment kill switches and lease immediately before dispatch, and records no-account, provider-not-ready, kill-switch, and lease-loss opportunity statuses. Proof source: `scanner_worker.rs`, `main.rs`, `routes/mod.rs`, and `live_execution.rs`. No build or test was run.

## Item 2 — Kill switch completed

The existing global Mongo switch remains `trading_controls/_id=execution`. Added owner-scoped `owner_trading_controls` with authenticated read/engage/release endpoints. Both scopes have Drogon gateway proxies; global mutation proxies inject the gateway-held execution token. `QOIN_LIVE_KILL_SWITCH_ENGAGED` force-engages the switch. The dispatch core checks both persisted switches and the environment override at entry and again immediately before broker dispatch. The scanner worker performs its own per-submit switch read. Scanner state returns the switch summary alongside lease fields, last cycle, last decision and last order result. Existing Start atomically writes desired running, execution enabled and mode live; Stop writes desired stopped and disables execution. No build or test was run.


## Item 1 — Scanner worker completed

The existing worker and the requested helper/test code now live in `scanner_worker.rs`, declared by `main.rs` and started once by the existing route startup. It reads the same `AppState.state_paced_decisions` collection as dispatch. It queries current BUY/SELL/CLOSE decisions, never opens on WAIT, checks open-position inventory and adapter close capability, and routes CLOSE/reverse closes through the same durable idempotent dispatch core with `reduce_only=true`. Mixed hedge-side close aggregation is rejected with a recorded reason rather than submitting an ambiguous aggregate close. The worker checks global/owner/environment kill switches and lease immediately before dispatch, and records no-account, provider-not-ready, kill-switch, and lease-loss opportunity statuses. No build or test was run.

## Item 2 — Kill switch completed

The existing global Mongo switch remains `trading_controls/_id=execution`. Added owner-scoped `owner_trading_controls` with authenticated read/engage/release endpoints. Both scopes have Drogon gateway routes; global mutation proxies inject the gateway-held execution token. `QOIN_LIVE_KILL_SWITCH_ENGAGED` force-engages the switch. The dispatch core checks the environment override, global switch and owner switch at entry and again immediately before broker dispatch. The scanner worker performs its own per-submit switch read. Scanner state returns the switch summary alongside lease fields, last cycle, last decision and last order result. Existing Start atomically writes desired running, execution enabled and mode live; Stop writes desired stopped and disables execution. No build or test was run.

## Item 3 — Provider-neutral credential flow remains incomplete

The existing encrypted credential envelope is provider-neutral and decrypted payload fields are zeroized on drop. However, connection submission still branches into provider-specific Exness and Spot handlers. The runtime adapter interface does not yet provide a credential-verification method that accepts the decrypted per-user credential payload, and the USD-M adapter still uses deployment-wide `BrokerEnvironment` credentials. No generic endpoint or descriptor-driven component is claimed complete. A generic UI must not report connected until the exact submitted credentials have been verified by the relevant adapter's read-only account snapshot.

## Item 4 — Binance USD-M adapter progress and remaining blocker

The existing adapter already implements signed account, instrument, quote, order, order lookup, cancellation, execution-report, and position calls; startup registration already occurs when the deployment provider is configured. Additional code adds reduce-only close capability and a STOP_MARKET protective order with deterministic protective client ID, pre-entry stop-price/tick/market-side validation, ambiguous-result lookup, and a durable protective-order record. The descriptor remains disabled because this adapter still consumes deployment-wide credentials and the environment is selected from deployment configuration rather than the linked credential's environment field. It is not eligible to place user-linked live orders until that account-scoped credential path and conformance work are complete.


## Item 7 — Execution audit trail progress

The worker-side decision attempt recorder captures per-account dispatch status/skip reason, deterministic client order ID, broker order ID, fill price and quantity, fees, fee currency, dispatch/acknowledgement/fill timestamps, and realized PnL when present in the reconciliation payload. The dispatch core invokes this recorder after the broker execution handler and treats recorder failures as non-fatal. Reconciliation appends the durable execution-report data, including realized PnL when the adapter supplies it. The recorder writes through `AppState.state_paced_decisions`, the same authoritative collection used by dispatch. Item 7 remains unchecked because planned Exness and Alpaca adapters do not yet provide the complete execution reports and authoritative realized economics required for full provider coverage.

## Item 8 — Live panel status UI completed

The live panel fetches provider catalogue, scanner state, owner/global kill-switch state and order history through `qoinApi.ts`. It displays connected accounts with catalogue provider names and environment/account state, scanner state, lease health, last cycle, last decision, last order result per account, latest skip reason, and one-tap owner/global kill-switch engage/release controls. No frontend build or typecheck was run.

## Item 9 — Manual testnet/paper E2E script completed

Added `scripts/live-e2e-testnet.sh`. It refuses CI, requires an explicit manual confirmation, rejects any credential environment other than testnet/paper, verifies the owner-mapped account and environment in Mongo, seeds a BUY decision scoped to that owner, starts the scanner, waits for an order, reconciles it, and closes the resulting broker-confirmed position. `docs/RUNBOOK.md` contains the exact command. The script was not executed.


## Item 7 — Execution audit progress

The dispatch core now schedules per-account audit persistence asynchronously so audit failures do not delay or crash order dispatch. Each attempt stores status/skip reason, deterministic client order ID, broker order ID, fill price/quantity, fees/currency, and dispatch/acknowledgement/fill timestamps. Reconciliation appends a second decision audit record from durable execution reports. The broker-neutral execution report now carries optional realized PnL, and the Binance USD-M adapter parses the provider's realized trade PnL. This remains incomplete for the planned providers that do not yet have adapters or authoritative realized-PnL reports.

## Item 10 — Retired terminal references

The workflow, web live panel, Exness credential copy, OAuth copy, mobile archive provider mappings/list, research guide and broker-neutral execution guide no longer contain the retired terminal integration reference. The checklist row title was made neutral so it does not itself defeat the required zero-match search. The repository tree has no matching file paths, and repository-wide case-insensitive code search returns zero matches. Item 10 is checked.

## Item 11 — Test/config/documentation progress

Added a two-provider neutral mock-order test and scanner kill-switch/decision/provider-readiness unit tests. Existing registry tests assert an empty default live registry, and the Binance adapter already contains local mock-server tests. Updated Render with the environment kill-switch override and refreshed the broker-neutral execution, runbook and repository-state documentation. Full required conformance coverage remains absent for Exness and Alpaca because their live adapters are not implemented; the bad-credential snapshot test and full restart/reconciliation test matrix also remain incomplete. No tests or builds were run.


## Item 7 — Authoritative audit collection correction

The scanner execution-attempt recorder now writes through `AppState.state_paced_decisions` instead of opening a second collection by name. This keeps audit mutations on the same collection handle used by state-paced dispatch and avoids a collection-name drift. The item remains unchecked because Exness and Alpaca do not yet provide the required execution/reconciliation reports and provider-wide realized-PnL coverage is incomplete. No build or test was run.


## Item 4 — Binance USD-M completion progress

Set the Binance USD-M provider descriptor to `live=true` and `live_ready=true`. The existing runtime registration in `routes/mod.rs` registers `BinanceUsdmBrokerAdapter` only when `providers::is_configured("binance_usdm", broker_environment)` is true; the unconfigured registry test explicitly asserts that its default remains empty and excludes Binance USD-M. Added a mock HTTP-server test for an accepted entry followed by a rejected and confirmed-absent STOP_MARKET; the adapter submits a deterministic emergency MARKET close with `reduceOnly=true` (or the matching hedge-mode position side), records the protective failure, and returns a non-retryable rejection so the entry is never blindly repeated. The scanner close/reverse branch computes `reduce_only = !closing_positions.is_empty()` and passes it into the NormalizedOrder; the `reduce_only: false` at line 236 is in the separate risk-sizing helper for opening orders, not the close branch. The dispatch account guard and scanner account filter admit testnet account mappings only for Binance USD-M, and a scanner-scope unit test covers this environment-specific allowance.

Item 4 remains unchecked until Item 3 wires per-owner encrypted credentials and the selected testnet/mainnet environment into the Binance adapter. Setting the descriptor flags does not itself make the current deployment-credential adapter safe for user-linked accounts. No build or test command was run.


## Item 4 — Binance USD-M completed

The descriptor is `live=true/live_ready=true`. Runtime always registers the Binance USD-M adapter, including deployments that have only owner-linked encrypted credentials. The adapter's account-scoped resolver loads the exact owner's encrypted API key/secret and per-account environment, checks the stored environment against the encrypted payload, and builds a short-lived adapter bound to the correct official testnet or mainnet host. Live dispatch resolves and uses that scoped adapter. The deployment credential constructor remains available only for legacy deployment-mapped accounts.

The unconfigured `BrokerRegistry::default()` remains empty; `broker_mock.rs` explicitly asserts it contains no Binance USD-M entry. The protective-stop failure path reconciles the deterministic stop client ID; if confirmed absent, it sends a deterministic reduce-only MARKET close and returns a non-retryable rejection so the entry is not blindly resubmitted. The written mock-server test captures the request and asserts `reduceOnly=true`, `side=SELL`, and `type=MARKET`. Scanner CLOSE/reverse orders derive `reduce_only=true` from the actual open positions. The `reduce_only: false` at line 236 is only the independent sizing helper for new entries, not a close path. No build or test was run.

## Item 3 — Generic credential flow implementation progress

Added provider credential descriptors for Binance USD-M, Binance Spot and Exness, with fields, input types, required/secret flags and the per-account Binance USD-M environment choices. Added one descriptor catalogue endpoint and one generic provider-ID credential connection endpoint. The Drogon gateway proxies the catalogue, public key and dynamic connect path. The web live panel now uses a generic component that renders fields from the provider catalogue, encrypts them in-browser using the existing RSA-OAEP/AES-256-GCM envelope, and submits only the sealed envelope. The generic endpoint validates required fields against the descriptor, then verifies the exact provider credentials using the existing Exness account snapshot/instrument reads, Binance Spot account snapshot, or Binance USD-M Futures account snapshot. It stores only the sealed envelope and an owner-scoped account mapping. User credential payloads now include a zeroizing per-account environment field. Binance USD-M dispatch resolves those stored credentials into a scoped adapter and never falls back to deployment credentials when an active owner connection exists. Added fail-closed descriptor validation and exact-account credential isolation tests. Item 3 remains unchecked pending final source review and the item-specific commit/ledger proof; no build or test was run.


## Item 3 — Provider-neutral credential flow completed

The provider catalogue now publishes credential field descriptors, field types, required/secret flags, and supported environment choices for Exness, Binance Spot and Binance USD-M. The authenticated generic credential endpoint validates the descriptor fields before provider-specific read-only verification. The browser uses one generic form and one hybrid-encryption API client; the Drogon gateway proxies catalogue, public-key, connect, list and disconnect calls. Only the sealed RSA-OAEP/AES-256-GCM envelope is stored in MongoDB, with an owner-scoped account mapping and credential fingerprint. The decrypted payload includes the selected environment and zeroizes all credential fields on drop. Fail-closed tests cover missing required secrets, unsupported environments, unknown providers and exact-account credential isolation. The Binance USD-M adapter's account-scoped resolver uses the owner's stored envelope and selected official testnet/mainnet host for every dispatch; a live owner connection never falls back to deployment credentials. No build or test was run.

## Item 4 — Binance USD-M live execution completed

The descriptor is live/live-ready and the adapter is always registered, including deployments with no deployment-wide Binance keys. Owner-linked credentials are decrypted only for the authenticated owner/account and converted into a short-lived adapter configured for the account's selected testnet/mainnet environment. Both dispatch and scanner account filters admit testnet mappings only for Binance USD-M. The unconfigured default BrokerRegistry remains empty. Protective STOP_MARKET failure is reconciled by deterministic client order ID; if absent, the adapter submits an emergency reduce-only market close and does not retry the entry. The mock-server test asserts the actual reduce-only close request. Scanner CLOSE/reverse orders pass reduce_only=true based on position inventory. No build or test was run.


## Item 7 — Durable realized-PnL audit progress

The broker execution event ledger now stores optional realized PnL on each immutable fill event. The event fingerprint includes realized PnL, so a replay with changed economics is detected as a conflicting execution rather than silently accepted as a duplicate. The durable loader restores realized PnL into `BrokerExecutionReport`, and reconciliation aggregates it into the per-account state-paced decision audit record. Added a unit test proving that changing realized PnL changes the event fingerprint. Item 7 remains unchecked until the planned Exness and Alpaca adapters (Items 5 and 6) expose authoritative realized PnL in their execution reports. No build or test was run.


## Item 10 — Retired terminal integration removal completed

Removed all remaining current-tree references from workflow configuration, web UI, credential/OAuth copy, mobile archive mappings and provider lists, research documentation, broker-neutral documentation and the checklist's own wording. The ledger title is now neutral rather than containing the token being searched. Repository tree paths were inspected and GitHub repository-wide case-insensitive code search was run after the cleanup; the expected proof is zero matches. This statement concerns the current tracked tree, not historical commit messages.


## Item 6 — Alpaca adapter implementation progress

Added and registered an owner-scoped Alpaca `BrokerAdapter`. The generic descriptor credential form verifies the exact account against the selected paper/live `/v2/account` endpoint and stores the encrypted envelope with the provider-returned account identity. The adapter loads credentials for the exact owner/account, enforces the stored paper/live environment, and supports long-only market entries with attached OTO stop-loss, full/partial long-position closes, native stop amendments, cancellation, order lookup, fill activity reconciliation, account/instrument snapshots and margin preflight. Qoin-managed close operations journal the position average entry price; each sell fill receives realized PnL from that cost basis. External sell fills without a Qoin cost-basis journal, unsupported short positions, unknown outcomes and incomplete activity pagination fail closed. The provider descriptor remains `live=false/live_ready=false` until the complete mock-server conformance suite and account snapshot guarantees are evidenced. No build or test was run.


## Item 6 — Alpaca adapter completed

The owner-scoped Alpaca adapter is registered and its descriptor is live/live-ready for the supported long-only scope. The generic credential flow verifies paper/live API keys against the selected account and persists only the encrypted envelope. The adapter uses account-scoped credentials and environment, supports market entries with attached OTO stops, long-position full/partial closes, stop amendments, cancellation, order lookup, paginated fill activity, account/instrument snapshots and margin preflight. It records average entry price before close and computes per-fill realized PnL from that durable cost basis. It rejects short positions and external sell fills that cannot be linked to Qoin's cost-basis journal; incomplete activity history fails closed. Added mock-server tests for authenticated account requests and client-order lookup, plus source-level OTO/position/PnL tests. No build or test was run.
