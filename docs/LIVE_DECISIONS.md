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
