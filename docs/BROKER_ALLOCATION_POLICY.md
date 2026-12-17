# Qoin equal-share broker allocation

## Routing contract

Qoin supports up to 20 selected broker-account targets for one parent order. If one account is selected, that account receives the full parent notional. If N accounts are selected, every selected account receives a target notional of exactly 1/N of the parent portfolio notional.

A multi-account plan is all-or-nothing at the planning boundary. Every selected account must be execution-ready, healthy, authorized for the instrument/order type, above its broker-native quantity and notional minimums, within margin, and approved by the aggregate portfolio risk gate. If any selected account fails, the complete multi-account plan is rejected before any child order is submitted. Qoin does not silently consolidate into one account, omit an unavailable selection, or redistribute another account's share.

A broker being present in the directory or providing market data does not make it execution-ready. Only a real authenticated adapter/account with the required instrument and order-type capability can be considered.

## Sizing and residuals

Each selected target receives an equal **target notional**, not an equal native quantity. The caller converts one native quantity unit into portfolio-currency value using the instrument price, contract multiplier and currency-conversion chain. Qoin rounds each child quantity down to that broker's quantity step and checks its minimum quantity and minimum notional.

The resulting rounding remainder stays unallocated. It is never redistributed, and the parent notional is never exceeded. The planner returns the target share, actual allocated notional, and unallocated remainder so clients and audit records can distinguish the intended equal share from broker-native rounded quantities.

Example: with a parent notional of 100 and 4 selected accounts, each target is 25. If quantity-step rounding allocates 24.80, 24.90, 25.00 and 24.75, the remaining 0.55 stays unallocated. It is not added to another account.

## Readiness, margin and costs

The caller supplies fresh account and market snapshots in the portfolio currency:

- account health, execution-adapter readiness and instrument/order-type permissions;
- native unit value, quantity step, minimum quantity and minimum notional;
- available margin and margin requirement;
- variable commission and per-order minimum commission;
- child-size slippage and currency-conversion cost;
- quote/input age and the operational/reconciliation overhead estimate.

The split slippage estimate must be derived for the child order size from a fresh market-depth/quote snapshot. The policy does not assume that splitting improves slippage. Fees, slippage, conversion cost and operational overhead are reported as cost diagnostics; they do not change the selected recipient set or the 1/N target. A high cost estimate is visible to the caller, but it cannot cause the planner to silently consolidate or reassign a share.

If any selected account is unavailable, unhealthy, stale, under its minimum, or short of margin, the complete multi-account plan fails closed. The caller must obtain a corrected selection or new snapshots and request a new plan. It must not submit a subset.

## Aggregate portfolio risk

A Decimal-based aggregate gate requires a fresh portfolio-currency snapshot and fresh market-data timestamp before a parent plan can be converted into child intents. It checks the full parent notional, projected gross exposure, portfolio leverage, open-position cap and maximum loss at the protective stop. It also reserves that order's maximum stop loss against the remaining daily-loss budget: current daily loss plus the proposed stop loss must remain strictly below the configured daily cap. The approval exposes projected daily loss and the headroom remaining after this reservation. Each adapter must still repeat its own account/instrument/margin/capability checks for every child. Reduce-only requests are conservatively treated as not increasing gross exposure; the broker must independently enforce reduce-only semantics.

## Parent/child lifecycle foundation

The Rust fan-out domain builds deterministic parent and child IDs from a server-verified owner scope plus the caller's idempotency key. Equal-split plans must include every selected account exactly once. The persisted parent records preserve the selected account set, each target share, allocated notional, and unallocated rounding remainder. Child lifecycle states include submitting, accepted, partial fill, filled, cancel pending, cancelled, rejected, failed and unknown. Execution IDs are idempotent; an unknown submission outcome cannot be retried until reconciliation resolves it.

The Mongo persistence helper stores the parent and all child intents in one atomic parent document, creates unique indexes for parent ID, owner/idempotency key and child client-order ID, and distinguishes a newly created order from an existing idempotent request. Only a receipt for a newly inserted document can unlock the in-memory coordinator; an existing order cannot be dispatched again. These are serializable, testable domain foundations only. The persistence helpers are not wired to a public API route or AppState collection.

## Execution safety boundary

A routing plan is **not** a submitted order. The generic broker contract uses Decimal for quantities, prices, currency conversions, account values, fees and risk limits; it validates instrument quantity steps and price ticks using checked arithmetic. A concurrent all-selected-account preflight helper gathers every account, instrument, capability and margin snapshot and applies the account risk gate without submitting anything. A failed child preflight invalidates the entire selected set.

Before dispatch, the execution layer must persist the parent and all child intents with idempotency keys and persist the dispatch-started transition; only then may it dispatch and reconcile each child independently. After any child has been submitted, multi-broker execution is not an atomic transaction. Partial fills, rejects, timeouts and unknown outcomes must remain visible and be reconciled rather than blindly retried.

The current integration directory is not equivalent to live account connectivity. At this revision, **no execution adapter is registered or implemented**: `BrokerRegistry` is created empty, and provider types in `broker_adapter_skeleton.rs` return `Unsupported` for account, pricing, margin and order operations. Binance USD-M is an implemented **market-data** stream only; it is not an execution adapter. Coinbase Advanced Trade, Kraken Spot and Finnhub are also market-data sources, not order destinations. The Decimal equal-share allocator and plan selector are pure planning primitives; they are not wired into the live `/internal/orders` route. Broker API credentials are backend-only deployment environment secrets and are never stored in frontend clients or exposed to users. Account mappings must be unique and scoped to a verified Firebase UID. The multi-account registry, durable parent/child fan-out records and concurrent child dispatch helpers are not wired into AppState or an API route. The readiness API therefore reports zero configured adapters, and dispatch remains disabled. Never infer execution readiness from a catalogue entry, market-data feed, environment secret or adapter scaffold.

## Provider directory and selection limit

Qoin exposes a 20-entry broker/exchange directory through `GET /api/v1/brokers` (Axum `GET /internal/brokers`). Selected IDs from web and mobile are sent to `GET /api/v1/trading/readiness?brokers=...` (Axum `GET /internal/trading/readiness`) to report account count, provider readiness and dispatch blockers. This endpoint is a pre-trade gate only; it never submits an order. Web and React Native load this same API catalogue. Selection preferences are capped at 20 and stored under the signed-in user's own Firebase `users/{uid}.brokerSelections` profile field, protected by the existing owner-only Firestore rules. Guest preferences remain device-local.

The 20 directory entries are intentionally balanced: ten crypto venues (Binance USD-M, Coinbase Advanced Trade, Kraken Spot, Bybit, OKX, Bitget, Gate.io, KuCoin, Deribit and Hyperliquid) and ten forex/CFD brokers (OANDA, IG, FXCM, Capital.com, Deriv, XTB, Pepperstone, IC Markets, FOREX.com and CMC Markets). The API reports `market_balance: { crypto: 10, forex: 10 }`.

Directory selection is not account linking or execution eligibility. The frontend calls the readiness endpoint whenever selection changes; the current response correctly reports zero connected accounts, zero execution-ready providers, and dispatch disabled. The current Binance USD-M executor is not registered as a generic multi-account adapter and has no verified per-user account connection. All entries are returned with `execution_ready=false`; other provider adapters remain pending. No market-data provider or pending provider can receive an order. Qoin remains research-only until each adapter, user authorization, account snapshot, instrument metadata, order lifecycle and reconciliation path is implemented and tested.
