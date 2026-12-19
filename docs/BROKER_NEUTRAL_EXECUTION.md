# Broker-neutral execution architecture

## Current direct-API migration status (2026-12-17)

The MT5 terminal/Windows bridge implementation has been removed from the active runtime and repository. This supersedes historical MT5 implementation notes later in this document.

| Provider | Native API code present | Generic live execution status |
|---|---|---|
| Exness | Signed Trader API client, account credential vault, native order/close/amend operations and transaction-event ingestion | Not registered as BrokerAdapter; not execution-ready |
| IG | OAuth/session, account authorization, instrument discovery, quotes and Lightstreamer stream | Submit, margin, status, cancel and position lifecycle return Unsupported |
| cTrader | OAuth and account/instrument/quote foundation | Submit and cancel return Unsupported |
| Binance Spot | Native market data | Execution incomplete |
| OANDA | Provider catalogue/mock contract only | No production direct execution adapter |
| Other providers | Catalogue/scaffold entries unless separately verified | Not connected |

Do not infer live execution readiness from a broker appearing in the catalogue or from OAuth/account connectivity. A provider is executable only when its adapter implements account authorization, instrument and quantity rules, fresh quotes, margin, native protection, idempotent submission, authoritative lookup, status, cancellation, position inventory/close, fill reconciliation and restart recovery.

Backtesting is deliberately separate from broker execution. The replay and state-paced engines consume normalized historical events/datasets; they do not resolve BrokerAdapter instances or submit broker orders. The MT5 backtest-session provider has been removed. Keep this boundary covered by tests whenever execution adapters change.

All implementation and verification must use mocked or provider demo/sandbox accounts. Never send a real-money order as a test.


## Mandatory real-money product rule

Full-money live automated trading is required product scope. It must be implemented as an enableable production capability and must never be permanently disabled or paper-only. This is not permission to bypass safety gates: dispatch remains fail-closed by default and may be enabled only for an explicitly authorized user and verified broker account/instrument after funding, adapter conformance, risk, native protection, idempotency, position-management and reconciliation checks pass. Tests must never submit real-money orders. Do not require manual approval for each model decision/order once the user has explicitly authorized live automation under a configured policy.

## Decision

Qoin's order boundary is broker- and asset-class-neutral. Vector V1 and Set + Ledger V2 must never call a provider SDK or construct provider-specific order payloads. Both engines produce an intent that is normalized into the shared execution contract in `backend/rust-axum/src/broker_contract.rs`.

Binance is not the execution core. The old Binance-only order handler and executor have been removed from the active Axum runtime. Provider-specific behavior belongs only in separately registered implementations of `BrokerAdapter`.

## Runtime path

1. A strategy emits a proposed order intent. It does not choose API endpoints or hold credentials.
2. The intent is normalized to `NormalizedOrder` with a stable Qoin instrument ID, account ID, side, order type, native quantity, prices, time-in-force and reduce-only semantics.
3. The caller selects a `broker_id`; Axum resolves that ID through `BrokerRegistry`.
4. The adapter supplies the authenticated account snapshot, broker instrument specification, capabilities and broker-calculated margin.
5. Shared validation checks account health/trading permission, instrument tick and quantity steps, quote and conversion freshness, account-currency notional, stop distance, margin, leverage, daily loss and position limits.
6. Qoin persists the idempotent order intent before invoking `submit_order`.
7. The adapter receives the protective stop separately from the order-type trigger and must submit the entry plus native attached protection atomically. Providers that cannot guarantee native protection are rejected for opening orders.
8. The broker acknowledgement is persisted. Timeouts, mismatches or failed persistence require client-order-ID reconciliation; they must never trigger blind resubmission.

The public gateway exposes only the authenticated order submission and owner-scoped reconciliation paths. Drogon forwards the Qoin session and injects `QOIN_EXECUTION_TOKEN` from its server environment; that operator secret is never accepted from or returned to browser/mobile clients. Axum still enforces the operator token, verified Qoin identity, account ownership, active account mapping, environment allowlist, kill switch, durable idempotency ledger and broker-side risk checks.

## Contract coverage

- Asset classes: Forex, crypto, equity, ETF, commodity, index, fixed income, derivatives and other.
- Quantity units: base units, standard lots, shares, contracts and generic units.
- Order types: market, limit, stop and stop-limit.
- Instrument-specific contract multipliers, tick sizes, quantity steps, minimum quantities/notionals, quote/settlement currencies and timestamped FX conversion into account currency.
- Account snapshots, margin requirements, capabilities, receipts, order status, cancellation and authoritative client-order-ID reconciliation.
- Shared risk validation has no USD or USDT assumption.

## API shape

`POST /api/v1/orders` is the authenticated public-gateway route for the normalized order request. Drogon proxies it to private Axum `POST /internal/orders` and injects the server-side operator token. Its request shape is:

```json
{
  "broker_id": "provider_stable_id",
  "order": {
    "client_order_id": "qoin-unique-order-id",
    "account_id": "provider-account-reference",
    "instrument_id": "qoin-canonical-instrument-id",
    "side": "buy",
    "order_type": "market",
    "quantity": "0.01",
    "limit_price": null,
    "stop_price": null,
    "time_in_force": "GTC",
    "reduce_only": false
  },
  "preflight": {
    "protective_stop_price": "1.0800"
  }
}
```

Decimal fields are serialized as decimal strings by the Rust decimal serializer. The client supplies no reference quote or timestamp: the selected provider adapter returns fresh bid/ask and the Axum server supplies the current time. The protective stop is passed to the provider as an attached bracket instruction, not confused with a stop-entry trigger. The execution token is required at the internal service boundary.

`GET /api/v1/orders/{client_order_id}/reconcile` is the authenticated public-gateway route. Drogon proxies it to private Axum `GET /internal/orders/{client_order_id}/reconcile` with the server-side operator token; Axum resolves the adapter from the persisted broker ID for authoritative lookup.

## Current honest capability state

The generic contract, owner-scoped adapter interface, runtime registry, server-sourced quote preflight, native protective-stop submission contract, shared risk-checked submission sequence, durable intent-before-submit path, Qoin identity verification, owner-scoped reconciliation, server-side broker environment loader, and account mapping are implemented. The runtime registry dynamically iterates the 32-ID provider catalogue and filters bridge registration through the catalogue-verified MT5 provider allowlist (11 MT5 bridge providers); the native Exness and Binance Spot adapters are registered separately. This removes the hardcoded startup registration loop without routing unrelated REST exchanges or API families through MT5, and it does not turn a shared bridge transport into 27 native provider integrations. The public order/reconciliation gateway routes are connected, and live dispatch is designed to be enableable after provider/account readiness gates pass. The deployment default remains fail-closed; this is a safety default, not a permanent product restriction. HFM, XM, FXPesa and FXTM can register the shared MT5 bridge adapter when provider-specific bridge URL, bearer token and account allowlist are configured. Exness is registered as a limited-scope execution adapter using owner-scoped encrypted credentials; it supports market opens with native attached stop-loss, owner-scoped open-position inventory, full and partial position closes, native position-protection updates and provider-operation reconciliation. Pending-order placement, cancellation and amendment remain unsupported. The previous Binance-only order implementation has been removed rather than silently retained as the universal path.

The broker catalogue is a discovery/selection directory, not a claim that all listed APIs are implemented. A provider becomes executable only after its adapter implements every required contract method, passes provider-specific conformance and sandbox tests, proves account ownership and trading permissions, and is registered by the backend using deployment environment secrets. Broker accounts are mapped to Qoin email-authenticated user IDs only by an operator-authorized private provisioning route after the account ID passes the server-side allowlist. Users never submit broker credentials, and the public gateway does not expose credential connection or kill-switch administration routes. Authenticated order submission and reconciliation are exposed through the narrow gateway routes only.

## Release gates

- Verify the Qoin email-authenticated session server-side and derive owner scope from the verified identity; never trust a client-supplied user ID.
- Implement a separately tested adapter per provider/API family, including credential rotation and deployment-secret rotation; adapter code must retrieve secrets only through BrokerEnvironment accessors.
- Verify account identity, permissions, instrument mapping, leverage/margin, lot/contract sizing, tick/step rules, fees, funding, protective orders, cancel/status and complete idempotency lookup.
- Run sandbox conformance tests, partial-fill/rejection/timeout/restart tests, duplicate-submit tests, ledger reconciliation and kill-switch tests.
- Live-money trading MUST be implemented as an enableable production capability, not left permanently disabled or paper-only. Keep dispatch fail-closed by default, then allow an authorized operator to enable the release only after all listed gates pass. The user-facing activation flow must require explicit authenticated user consent, a verified and cleared Qoin wallet balance meeting the configured minimum, and an authorized broker account. No client-side flag may bypass server-side wallet, ownership, risk, kill-switch, or idempotency checks.

A generic route or provider catalogue alone does not establish live-money readiness. Completion requires an end-to-end verified path from cleared Qoin wallet funding (M-Pesa or another approved method), through explicit user authorization, broker account eligibility, shared-engine decision and independent risk preflight, to broker submission, acknowledgement, position management and reconciliation. Paper trading and backtesting must continue to use the same authoritative state-paced decision engine. The live capability must be capable of being enabled once all release gates pass; a permanent live-disable state is a product defect.


## Provider adapter skeletons (2026-11-19)

- The initial 20-provider directory used named Rust fail-closed skeleton types. The 2026-12-01 extension expands the directory to 25 providers; HFM, XM, FXPesa and FXTM now use a shared MT5 `BrokerAdapter`, while Exness has a native read-only market-data client.
- The remaining placeholder types still return `Unsupported` and are not registered. The four MT5 providers are implemented separately in `broker_mt5_bridge.rs`; Exness data access is implemented in `exness_api.rs` but does not submit orders.
- Catalogue status is discovery metadata only. Runtime registration is dynamic, but registration does not prove provider-specific execution readiness. A placeholder scaffold is not a provider integration and cannot submit, cancel or reconcile orders.
- Provider credentials are supplied only through deployment secret management. No credential entry, browser encryption, credential upload, or user-managed broker connection exists in the frontend. Operator account provisioning is separate from Qoin email authentication.
- Provider activation remains per-provider and fail-closed until API authentication, account ownership, instrument/precision mapping, fresh pricing, margin, native attached protection, cancellation, authoritative idempotency lookup and sandbox conformance are all verified.

## Four-provider neutral-contract mock (2026-12-01)

`backend/rust-axum/src/broker_mock.rs` provides an isolated deterministic mock registry for:
- Interactive Brokers (equity shares and whole-share sizing).
- Alpaca (equity shares and fractional sizing).
- Pepperstone (FX lots and contract multiplier).
- OANDA (FX base units and unit sizing).

Each mock implements the same `BrokerAdapter` contract for account snapshots, instrument metadata, bid/ask quotes, margin estimates, simulated submission, authoritative client-order-ID lookup, status and cancellation. The mock registry is separate from the production registry and is never auto-registered for live execution. Mock receipts are explicitly marked `SIMULATED_*`; they are not provider acknowledgements.

This validates the shared contract across different quantity conventions and market types. It does not complete any real provider adapter. Real integrations still need their own authenticated API translation, account ownership checks, metadata/quote/margin retrieval, native protective-order semantics, idempotency lookup and sandbox conformance before registration.

## Kenya-first adapter directory extension (2026-12-01)

The broker catalogue and fail-closed adapter directory now include HFM (`hfm`), XM (`xm`), Exness (`exness`), FXPesa / EGM Securities (`fxpesa`), and FXTM (`fxtm`). All five implement the same declared adapter boundary through named scaffolds, but none is registered or execution-ready.

Integration distinction:
- Exness publishes a native Trader API using REST, WebSockets, Ed25519 request signing, account-specific access-point discovery, asynchronous operation acknowledgements and server events. A dedicated signer/client is required; generic API key/secret handling is not a complete implementation.
- HFM, XM, FXPesa and FXTM are represented as MT4/MT5 bridge candidates until public retail trading API access is confirmed for the exact Kenya contracting entity and account. The neutral route would be a Qoin-controlled authenticated Expert Advisor bridge, not an invented REST endpoint. XM's partner API is not an execution API.

The provider selection layer may expose these as connection preferences, but execution readiness remains false until the exact API/bridge, account ownership, symbol specifications, lot minimums, margin, quote freshness, native protective orders, idempotency/reconciliation and sandbox conformance are proven. This historical catalogue extension did not, by itself, enable live execution. The mandatory product rule remains that live trading must be implemented and enableable after all release gates pass.


## Native Exness data and MT5 bridge implementation

The native Exness client and opt-in tick worker are documented in `BROKER_PROVIDER_SCOPE.md`. Its request signer follows Exness' published Ed25519 EXN-* header protocol and verifies the 128-hex-character generated key's embedded public half before use. It disables HTTP redirects so signed headers cannot be forwarded to a redirected host. Account Access Points are discovered per account and cached in-process. Exness order submission is deliberately unsupported until asynchronous ACK/transaction-event reconciliation and operation recovery are implemented.

HFM, XM, FXPesa and FXTM use a shared authenticated MT5 bridge transport (not an MT4 bridge). The Windows bridge owns the MT5 terminal connection and a durable SQLite client-order journal. Rust adapters call a provider-neutral JSON contract. A bridge adapter is registered only when its server-side bearer token, account allowlist and HTTPS base URL are configured. No credentials are stored in the client app. Historical note: the deployment default was fail-closed. This is not a permanent product disablement; the required live-money capability must remain enableable after the release gates pass.


## 2026-12-01 connector implementation update

Historical implementation note: four MT5 bridge adapters (HFM, XM, FXPesa, FXTM) were initially registered through explicit startup configuration. The registry has since been changed to discover bridge-backed providers dynamically from the full provider catalogue when their per-provider bridge URL, bearer token and allowlisted account IDs are configured. They share one implementation and one Windows terminal bridge. The bridge uses an SQLite idempotency journal and fails closed on ambiguous submission outcomes.

Exness now has a native signed read-only API client and an opt-in tick ingestion worker. It is not a BrokerAdapter execution route yet. Exness uses a 128-character hex Ed25519 private key, API key identifier, Key Management DNS Gateway host, and account ID. It discovers each account's Access Point before signed requests. Historical candles are exposed separately and never rewrite the live event log.

The catalogue's static `execution_ready=false` values are conservative defaults and do not describe the runtime registry. A registered adapter still does not prove that a specific broker account, instrument, funding rail or order operation is production-ready. The live-order handler additionally requires a reconciled broker_funding_transfers record for the exact owner, broker and account. The M-Pesa wallet deposit/withdrawal routes do not implement Qoin-wallet-to-broker funding, and Exness internal transfers are only between eligible Exness accounts. This funding workflow remains an explicit implementation gap; never fabricate its confirmation record.


### Authenticated order cancellation

The public gateway exposes `POST /api/v1/orders/{broker_order_id}/cancel`. The request body identifies the selected broker and account, and the caller must supply an owner-scoped `Idempotency-Key` header. Axum checks account ownership and credential authorization, permits cancellation on an active mapped account even when new trading is disabled, reserves the operation in MongoDB before adapter dispatch, validates the broker cancellation receipt, and persists the result. Duplicate requests with the same key return the stored receipt; unresolved outcomes are not resubmitted. Provider adapters that do not support cancellation remain explicitly unsupported. Cancellation acknowledgement is not equivalent to a confirmed final order state; reconcile the broker order before treating it as terminal. The owner-scoped operation journal is available at `GET /api/v1/order-operations/{idempotency_key}` and exposes stored acknowledgement or unresolved status without claiming broker finality.

### Authenticated open-position inventory

The public gateway exposes `GET /api/v1/positions?broker_id=...&account_id=...`. Axum scopes the request to the signed-in owner and an active mapped live account, verifies the connected credentials, and asks the selected adapter for its complete open-position inventory. The shared `BrokerPositionSnapshot` normalizes broker/account identity, position ticket, instrument, side, quantity, entry/mark prices, unrealized P&L, broker-confirmed optional stop-loss/take-profit levels and observation time. The MT5 adapter currently implements this inventory for its configured accounts; other adapters remain explicitly unsupported until they can provide authoritative complete inventory. Responses with mismatched or stale rows are rejected.

### Authenticated close endpoint

The public Drogon gateway exposes `POST /api/v1/positions/{position_id}/close` and forwards the authenticated request to Axum. The caller supplies `broker_id` and `account_id`, may supply a decimal-string `volume` for a partial close, and must send a unique `Idempotency-Key` header. Axum verifies the signed-in owner, active live-account mapping and account credential authorization, persists a unique owner-scoped operation reservation in MongoDB before adapter dispatch, and validates the returned receipt against the requested broker/account/key before marking the operation accepted. Reusing the same key with different parameters conflicts; an unresolved operation is not automatically resubmitted.

The close endpoint is a risk-reducing action and remains available for an active mapped account even when new trading is disabled by the account trading gate or kill switch; it does not bypass account ownership or provider capability checks. Providers without a close implementation return an explicit unsupported response. The owner-scoped status resource is `GET /api/v1/position-operations/{idempotency_key}`. For adapters with authoritative complete position inventory, it reconciles a full close by confirming that the position is absent. For MT5-backed accounts, partial closes are reconciled against authoritative broker execution reports: broker/account/order identity, unique execution IDs, event-time ordering, positive fill values and cumulative quantities are validated, and the confirmed filled quantity is stored in the MongoDB operation record. A fully filled requested partial close is marked `reconciled_partial_close`; incomplete fills, overfills and adapters without authoritative reports remain flagged for reconciliation. No ambiguous operation is automatically resubmitted.

## Provider-neutral position-close lifecycle extension

The shared `BrokerAdapter::close_position` contract is the only engine-facing close boundary. The authenticated MT5 bridge implementation routes that operation for HFM, XM, FXPesa and FXTM through one normalized position-ticket/optional-volume request. The bridge verifies the allowlisted broker account and open position, validates the requested volume against the broker's live volume minimum/step and remaining position size, reserves the close idempotency key in the MongoDB journal before sending, and persists the broker receipt. Repeated completed requests return the stored receipt; ambiguous outcomes are held for reconciliation and are never blindly resubmitted.

This does not imply that every provider supports position close. Adapters that have not implemented and tested the contract continue to return `Unsupported`. Exness remains explicitly unsupported for close through its adapter; no Exness-specific method is used by the shared execution engine. The MT5 bridge also exposes complete open-position inventory and order execution reports. Rust now uses those reports to reconcile partial-close fill quantities. Exness remains unsupported for close, and other providers remain unsupported until they implement equivalent position ownership, execution history and reconciliation semantics.

## Full-money product direction

Qoin's required product capability is automated real-money trading. Paper sessions and backtests are optional research tools, not the product's permanent mode. Live execution must be enabled per verified provider/account/instrument after explicit user authorization and release-readiness checks. Do not require manual approval for every signal or order where the user has already authorized automated live trading under the configured risk policy. Keep server-side ownership, funding, risk, idempotency and kill-switch enforcement mandatory.


## Open-position protection

The shared `BrokerAdapter::modify_position_protection` contract changes native
stop-loss and take-profit levels on an existing position. The authenticated
Axum route is `POST /internal/positions/{position_id}/protection`; the Drogon
gateway exposes `POST /api/v1/positions/{position_id}/protection`. It uses the
owner-scoped position-operation journal and the existing
`GET /api/v1/position-operations/{idempotency_key}` status resource. For
adapters with authoritative inventory, that status resource compares the
requested protective levels with the latest broker-confirmed position snapshot
and only marks the operation reconciled when the observed levels match.

The MT5 bridge verifies the active position and account, reserves the
idempotency key in the majority-write modification journal, validates the
levels against current market price and broker stop distance, and refuses to
loosen an existing stop-loss. Ambiguous provider outcomes are not retried
automatically. This is an acknowledgement, not final-state proof; reconcile
the open-position snapshot before treating the amendment as complete. Other
adapters remain unsupported until they provide equivalent authoritative
position ownership and protection semantics.

## Pending-order modification

The shared `BrokerAdapter::modify_order` contract amends a pending order's
entry price and/or protective stop-loss/take-profit levels without changing
unspecified order fields. The
authenticated Axum route is
`POST /internal/orders/{broker_order_id}/modify`; the Drogon gateway exposes
`POST /api/v1/orders/{broker_order_id}/modify`. Requests require an owner-
scoped `Idempotency-Key`, the mapped active live broker account, and at least
one finite positive entry or protective price. The MongoDB operation journal reserves
the request before adapter dispatch and stores the acknowledgement; ambiguous
outcomes are not automatically retried.

The shared MT5 bridge implements this operation for bridge-owned active
pending limit/stop orders. It verifies the ticket against the bridge's
owner/account order journal, preserves the existing entry price unless a new tick-aligned price is
explicitly supplied, preserves unspecified protective levels, validates the
new entry price against the live market and broker stop distance, and validates
protective level direction, and refuses to loosen an existing stop-loss. It uses a separate
majority-write MongoDB idempotency journal. A repeated identical key returns
the stored acknowledgement; reuse with changed parameters is rejected. This
is an adapter acknowledgement, not proof that the broker's final order state
has converged; callers must reconcile order status after an uncertain outcome.
Other adapters remain unsupported until they implement equivalent ownership,
idempotency, and provider-side checks.

## Partial position-close reconciliation

The owner-scoped position-operation status route reconciles MT5 partial closes
against the broker's execution-deal history, not just the remaining position
snapshot. It validates broker/account/order identity, event-time ordering,
unique execution IDs, positive fill quantities and prices, and each
provider-reported cumulative quantity against the ordered fill sequence.
The durable operation record stores the confirmed filled quantity and
execution IDs. A fully filled requested partial close becomes
`reconciled_partial_close`; incomplete fills and overfills remain flagged for
further reconciliation and are never resubmitted automatically. Adapters
without complete authoritative execution reports (including the current
Exness adapter) remain explicitly unresolved rather than inferring fills from
a position that is still open.

## Historical simulation assumptions and limitations
- The current shared replay applies configured fees, latency, slippage, participation caps, partial fills, and market-impact assumptions. Provider handlers pass the next observed source event for execution; the decision event itself is not reused as the fill observation.
- COIN-M uses verified contract face value, base-coin settlement, and native contract quantity step. Spot uses fully funded long-only cash accounting. USD-M and Exness currently use cash-equivalent 1x assumptions rather than broker margin replication.
- Not modeled consistently across providers: dividends, trading halts, opening/closing auctions, queue position, hidden liquidity, adverse selection, exchange maintenance-margin tiers, broker stop-out, and liquidation fees. Equity whole-share/fractional-share and market-session fill rules are not yet universal.
- Every result is a research simulation; backtest results are not proof of live profitability.
