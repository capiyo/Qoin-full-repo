# Funspot Broker-Neutral Architecture

Status: governing target architecture and implementation contract. This document does not certify any provider as production-ready. Provider readiness is established only by adapter conformance evidence and deployment release gates.

## 1. Non-negotiable design

Funspot owns the customer relationship, account mappings, authorization, wallet, ledgers, risk policy, canonical orders, execution lifecycle and reconciliation. A broker is an external execution and custody provider. Broker-specific authentication, symbols, precision, payloads, rate limits and API behavior stay inside that provider's adapter.

The core must not branch on provider names. Provider-specific code is permitted only in the provider adapter, provider configuration/descriptor, provider conformance tests and explicitly provider-specific migration code.

MongoDB is authoritative. Rust/Axum owns business rules and financial state transitions. C++/Drogon is a gateway and must not duplicate business logic. Web, desktop and mobile use shared API contracts.

No capability is inferred from a catalogue label. Every capability is account-scoped, instrument-scoped where relevant, environment-scoped and time-bounded. Unsupported operations return a typed unsupported result. Never fake a provider receipt, balance, transfer, fill, position or confirmation.

## 2. Bounded contexts

### Identity and ownership
- Resolve the authenticated Funspot owner on every request.
- Bind every connection, account, credential envelope, intent, ledger entry, order, position and audit event to that owner.
- Reject cross-owner identifiers even if a provider account ID is known.
- Enforce globally unambiguous provider/account ownership where external IDs are not globally unique by including the provider tenant/client identity in the canonical external identity.

### Provider registry and capability catalogue
- Register adapters by canonical provider ID; reject duplicate registrations.
- Expose provider descriptors separately from executable adapters.
- Resolve an adapter only through the registry, then create a short-lived owner/account-scoped adapter from that owner's encrypted credentials or OAuth grant.
- Resolve capability support from the adapter for the exact owner, account, environment and instrument.
- Distinguish provider feature support from current account permission and deployment release readiness.
- Cache capability snapshots only with source timestamp, environment and account identity; invalidate them on connection, permission, environment or adapter changes.

### Connection and credential vault
- Support provider-defined OAuth/PKCE, API-key, signed-key and other official authentication methods through descriptors and provider-specific adapter code.
- Encrypt secrets before persistence; never return secrets to clients or logs.
- Keep access/refresh tokens server-side, rotate/refresh them under owner/provider connection scope, and support revocation.
- Credential validation must verify the exact submitted credentials against the provider and must not create an active account mapping on failed verification.
- Disconnect/revoke disables new operations immediately, retains immutable financial history, and triggers reconciliation for outstanding orders/transfers.

### Broker account lifecycle
Canonical lifecycle:
- connection_pending
- connected
- accounts_discovered
- account_pending_verification
- verified
- enabled

Degraded states include verification_failed, reauthorization_required, disconnected, suspended, disabled and reconciliation_required.

Verification requires provider authorization, exact owner/account identity, fresh account snapshot, valid account currency and health. Verification does not itself grant live-trading consent. Live eligibility additionally requires explicit owner opt-in, account trading permission, instrument support, current risk policy, cleared funding evidence where required, and all deployment release gates.

Account selection is a distinct owner-scoped preference. A selected account is not automatically eligible for funding, withdrawals or trading. Selection must be revalidated at dispatch time; cached frontend state is never authority.

### Wallet, funding and withdrawals
- Keep the Funspot wallet ledger, broker transaction ledger and trading ledger separate.
- Funding and withdrawal are intent-based state machines with immutable idempotency keys.
- Distinguish requested, pending_provider, submitted, settlement_pending, confirmed, failed, manual_required, unsupported, reconciliation_required and cancelled states as applicable.
- A wallet debit occurs only as an atomic, durable reservation/ledger transition tied to a valid funding intent and supported rail. Provider acknowledgement is not settlement.
- Confirm wallet-to-broker transfer only after authoritative provider receipt and independently observed broker-side balance/transaction evidence agree.
- Confirm broker-to-wallet withdrawal only after provider settlement is verified and wallet credit is committed exactly once.
- Provider internal account transfers are not wallet funding. They are a separate operation only when explicitly supported and ownership of both source and destination accounts is verified.
- If a provider has no verified wallet rail, expose manual instructions or unsupported; do not debit, credit or report that money moved.

### Market and instrument normalization
- Strategy and risk layers use canonical instrument IDs and normalized asset/contract definitions.
- Each adapter maps canonical instruments to provider-native symbols, precision, quantity units, contract multipliers, trading sessions, settlement currencies and supported order semantics.
- Derivatives require explicit expiry, strike/right, multiplier, settlement and lifecycle terms; never coerce incomplete derivative metadata into spot.
- Quote, conversion, account, instrument and margin observations carry source timestamps and provider/account identity.

### Trading and execution
Canonical live pipeline:
1. Live scanner discovers candidates.
2. Automatic timing determines when a candidate can be evaluated.
3. State-paced/vector engine evaluates canonical market state.
4. Strategy creates a decision; a signal is not authorization.
5. Resolve the exact owner-selected live account.
6. Resolve the owner/account-scoped adapter and current capabilities.
7. Fetch fresh account, instrument, quote, conversion and broker-margin data.
8. Run shared risk gate, account permissions, funding gate and kill switches.
9. Persist canonical order intent, deterministic client order ID and idempotency reservation before dispatch.
10. Translate and submit through the adapter.
11. Persist broker receipt and execution reports.
12. Reconcile order, fills, fees, positions, balance and ledger.

No order is blindly retried after timeout or an ambiguous response. Query the provider by the original client order ID where authoritative lookup exists; otherwise enter reconciliation_required and stop duplicate submission. Broker status labels alone are not fill evidence. Fills require authoritative execution reports.

Order cancellation, amendment, position protection and close operations use the same owner/account-scoped adapter, idempotency and reconciliation rules. A close must be based on fresh broker position inventory and exact position identity.

### Scanner and account selection
- Scanner is live-only and reads the owner's selected broker/account configuration.
- It may evaluate only accounts that are verified, active, owner-authorized, explicitly enabled for live use and currently healthy.
- It revalidates account and capability state before dispatch.
- Account discovery and market-data refresh are read-only; they cannot place orders.
- One account failure must not silently route an order to another broker/account.
- Multi-account fan-out is a separate explicit portfolio allocation operation. Preflight every child account and persist parent/child intents before any child dispatch. Partial fan-out requires durable per-child state and reconciliation.

### Backtesting
- Backtesting is a separate simulation bounded context and never resolves a live account or live funding.
- The selected instrument and user parameters are explicit input to a backtest job.
- It reuses deterministic strategy, timing, vector and risk calculations where possible, but uses a simulation execution adapter and historical/provider-neutral event stream.
- It cannot call live submit/cancel/close methods, mutate wallet/broker ledgers, or create live execution records.
- Backtest results are simulations, not evidence of future performance or guaranteed live fills.

### Reconciliation and audit
- Reconciliation is a first-class service, not optional cleanup.
- Reconcile provider orders, execution reports, open positions, account snapshots, broker transactions, funding and withdrawals against Funspot records.
- Differences become explicit discrepancy records and block affected new-money operations until resolved.
- Persist source identifiers, source timestamps, idempotency keys, state transitions and operator/user actions.
- Never overwrite immutable ledger facts; use compensating entries for corrections.

## 3. Canonical contracts

The existing BrokerAdapter is the provider boundary. Its current surface covers account authorization/snapshots, instrument specs, quotes, margin, capabilities, order submit/status/cancel, and optional authoritative client-ID lookup, execution reports, position inventory, protection and close operations.

The contract must additionally represent funding and withdrawal as typed provider capabilities and typed provider operations when real provider APIs are implemented. A capability flag alone is insufficient: an operation is not enabled until a provider implementation, settlement evidence, idempotency behavior, sandbox conformance tests and release review all exist.

Every adapter operation receives an authenticated owner and exact account identity, or a scoped adapter already bound to those values. Provider adapters validate returned provider/account/instrument IDs before returning normalized data.

## 4. MongoDB logical persistence model

Use existing collections where they already implement these responsibilities; do not create duplicate stores blindly.

- broker_connections: owner/provider/environment connection state and encrypted credential or OAuth envelope references.
- broker_accounts: owner/provider/external-account mapping, verification state, account permissions and health.
- broker_account_preferences: owner-selected live account and purpose-specific account selections.
- broker_capability_snapshots: scoped capability evidence, source timestamp and expiry.
- broker_account_snapshots: normalized balance/equity/margin and account state observations.
- funding_intents and withdrawal_intents: durable state machines and provider references.
- qoin_wallets, qoin_payment_transactions and wallet_ledger: wallet state, payment evidence and immutable entries.
- broker_transactions: provider-side deposits, withdrawals, fees and adjustments.
- trading_orders, execution_records and positions: canonical order lifecycle, fills and reconciled positions.
- risk_decisions: immutable pre-trade decisions and policy version.
- reconciliation_records: comparisons, discrepancies and resolution.
- audit_events: owner-scoped security and financial audit events.

Required indexes include unique owner+idempotency keys, owner+provider+account identities, provider external identity uniqueness where valid, and query indexes for state/created time. Financial state transitions use conditional updates and MongoDB transactions where supported; otherwise use durable reservation/outbox patterns with explicit recovery.

## 5. API boundaries

Gateway routes under /api/v1 proxy to Axum internal routes. Axum authenticates and authorizes every operation.

Provider/connection APIs:
- list provider descriptors and credential descriptors
- start OAuth or submit encrypted credentials
- list/revoke connections
- discover and verify accounts
- read account snapshots and account-scoped capabilities

Account APIs:
- list owner accounts
- select/clear account for a named purpose
- read health, permissions and current eligibility
- refresh account snapshot and instrument catalogue

Financial APIs:
- create/read funding intent
- create/read withdrawal intent
- read wallet and broker transaction ledgers
- confirm only through provider/payment callbacks plus independent reconciliation

Trading APIs:
- live scanner control and readiness
- canonical order lifecycle, cancel/amend, position inventory/protection/close
- reconciliation status and audit history

Backtest APIs remain separate and cannot accept live account credentials or live execution flags.

## 6. Provider conformance requirements

Every adapter must pass deterministic mock/sandbox tests for:
- connection authorization and exact account identity
- owner isolation and credential isolation
- fresh/stale/future account, quote, conversion and margin snapshots
- account and instrument capability discovery
- every advertised order type and unsupported order type
- minimum quantity, precision, multiplier and currency normalization
- native protective/bracket semantics
- submit accepted, rejected, timeout, duplicate client ID and ambiguous response
- authoritative client-ID lookup and complete order history
- partial fills, multiple fills, fees, execution ordering and duplicate reports
- cancel/amend and race conditions
- position inventory, partial/full close and protection changes
- rate limits, token expiry, provider outage and recovery
- funding/withdrawal settlement and independent balance reconciliation, only if those features are advertised

Tests must never submit real-money orders or move real funds. Sandbox evidence is required before enabling a provider's live capability. A catalogue entry or mock implementation is not production readiness.

## 7. Current repository map and known gaps at this checkpoint

Existing relevant modules include:
- broker_contract.rs: normalized instruments, account/order contracts, capabilities, registry, risk preflight and adapter trait.
- providers/: provider descriptors and provider-specific implementations (including Binance, Alpaca and Exness).
- broker_account_management.rs: owner-scoped account verification.
- broker_credentials.rs and broker_oauth.rs: encrypted credential/OAuth flows.
- broker_funding.rs: records manual-required funding intents; it does not move money.
- broker_withdrawals.rs: records owner-scoped manual-required withdrawal intents; it does not move money or credit the wallet.
- broker_funding.rs and broker_withdrawals.rs: expose owner-scoped, verified-account financial-method discovery through the registered adapter; method metadata is validated for unique IDs, currency and amount bounds. This is discovery only, not settlement.
- Drogon and frontend/packages/core expose matching funding/withdrawal method routes; the connected-account screen can inspect provider-reported rails without assuming wallet settlement.
- payments.rs: Funspot wallet/payment operations and payment reconciliation.
- handlers/mod.rs, scanner_worker.rs and live_execution.rs: account inventory, scanner and execution lifecycle.
- execution_lifecycle.rs and execution_accounting.rs: normalized order lifecycle and execution accounting.
- routes/mod.rs and backend/cpp-drogon/main.cc: Axum routes and gateway proxies.

Known incomplete integration at this checkpoint:
1. Purpose-specific account selections are now persisted independently for live_trading, backtest_data, funding and withdrawal. The Axum API, Drogon proxy, shared API, web account manager and mobile Settings expose these selections. Live scanner startup consumes only live_trading; final order dispatch rechecks it and selection changes fence the scanner. Funding/withdrawal intents and method discovery require their respective selected live account. Account-scoped historical replay requires backtest_data selection and revalidates account health before each replay dispatch. End-to-end production validation remains pending.
2. Generic credential handling still contains legacy Exness-named compatibility paths; provider-specific behavior must be isolated without breaking stored credentials.
3. Funding intents remain manual-required; no provider adapter currently implements verified provider-native funding submission/status and reconciled wallet settlement. Do not mark automatic funding ready until a supported official integration exists.
4. Withdrawal intents remain manual-required; no provider adapter currently implements verified provider-native withdrawal submission/status and exactly-once wallet credit after independent settlement reconciliation.
5. Provider descriptors outnumber executable, live-ready adapters. Descriptor-only providers must remain explicitly unsupported and must not be presented as connected/live-ready.
6. Adapter support remains uneven: IG and cTrader execution methods are fail-closed, Binance Spot is historical-only, and individual live adapters still have unsupported operations (including provider-specific order cancellation/protection constraints). Each advertised capability needs sandbox conformance evidence.
7. Web and mobile account-selection controls are integrated through shared APIs; desktop uses the shared application/gateway path. Full web/mobile/desktop lifecycle, funding and withdrawal end-to-end parity still needs integration and production smoke evidence.
8. The latest account-selection and backtest-purpose changes are committed to master, but CI, MongoDB integration, provider conformance and production smoke runs must complete successfully before treating them as validated.

## 8. Definition of done

The architecture is complete only when:
- provider-neutral workflows contain no provider-name branching;
- adding a provider requires only an adapter, descriptor/configuration and conformance tests;
- account lifecycle and purpose-specific selection work consistently on web, desktop and mobile;
- funding and withdrawal are either truly settled and reconciled through verified rails or explicitly manual/unsupported;
- live dispatch uses only the selected verified and authorized account and passes shared risk/release gates;
- all orders, fills, positions and financial movements are idempotent and reconciled;
- backtesting cannot reach live-money operations;
- every advertised capability is backed by provider-specific sandbox evidence;
- CI, integration tests and production smoke checks pass.

Do not mark this target architecture as implemented until the above evidence exists.
