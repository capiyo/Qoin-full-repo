# Broker-neutral execution

Updated: 2026-12-19  
Authoritative branch: `master`

## Canonical derivative contract execution

Derivative identity is now carried by `InstrumentSpec.derivative_definition` and must match the canonical `InstrumentDefinition` before risk sizing, routing or backtesting. A generic derivative ticker without these terms fails closed.

The canonical definition records the derivative class (future, option, forward or perpetual swap), underlying identity, expiry/last-trade/delivery times, strike and call/put right, option exercise style, settlement type/currency, margin currency, multiplier, tick and quantity increments, inverse face value and perpetual funding cadence. Options require expiry, strike, right, exercise style and settlement. Futures/forwards require an underlying and expiry. Perpetuals require an underlying and provider funding interval and must not have expiry terms. Inverse contracts require a positive face value.

Linear contracts use quantity × multiplier × price for exposure. Inverse contracts use quantity × face value ÷ price in settlement currency. Backtest execution models must agree with the canonical linear/inverse contract semantics. Perpetual funding events are applied to open positions at the event mark; missing marks are counted and never guessed. Positive funding rates debit longs and credit shorts.

Binance USD-M adapter normalizes perpetual contracts as derivatives, and resolves adjusted funding intervals from the provider's funding metadata. The public registry resolves USD-M and COIN-M funding cadence from the corresponding provider endpoints; it does not list perpetuals as execution-ready when that metadata is unavailable. COIN-M canonical contracts carry inverse face value. Binance Options catalogue entries use provider-reported contract unit, price tick and quantity step; incomplete symbol metadata is omitted rather than assigned fabricated increments. Options are represented canonically, but this does not claim a live Binance Options order adapter exists. The generic futures simulator explicitly rejects options until provider-native option-premium, underlying-price and expiry/settlement event streams are available; it also rejects dated-futures replay that crosses expiry without authoritative settlement events. Spot crypto cannot be relabelled as a linear or inverse derivative merely by choosing a simulator model.

## Explicit execution coverage

| Instrument path | Canonical metadata | Backtest execution | Live broker execution |
|---|---|---|---|
| Exness spot FX | Provider instrument specification | Shared FX simulator | Owner-scoped adapter for documented supported order/position operations |
| Alpaca equities | Provider tradable-asset specification | Shared equity simulator | Owner-scoped adapter for documented supported long-only equity operations |
| Binance USD-M perpetuals | Canonical linear perpetual terms and provider funding cadence | Linear contract simulator with provider funding events and marks | Registered adapter, but live dispatch remains gated: the adapter does not currently claim durable idempotency-key support; do not enable live routing until that guarantee is implemented and conformance-tested |
| Binance COIN-M inverse perpetuals | Canonical inverse terms and provider face value/funding cadence | Inverse notional, P&L, margin and funding in settlement coin | No registered live COIN-M broker adapter is claimed |
| Dated futures/forwards | Canonical expiry and settlement terms where provider metadata is available | Replay is rejected if the data crosses expiry without provider-native settlement events | No general dated-derivative live adapter is claimed |
| Options | Canonical strike/right/exercise/expiry/settlement terms where provider metadata is available | Rejected until option-premium, underlying and expiry-payoff streams are supplied | No live options order adapter is claimed |
| Spot crypto | Spot instrument metadata | Shared spot simulator only | No general spot live-execution coverage is implied by derivative adapters |

Funding and withdrawals remain manual-required until a provider-specific rail has documented API semantics, owner-scoped authorization, idempotent submission, authoritative status and settlement reconciliation. An intent record is not a transfer, a pending receipt is not settlement, and neither can post a wallet debit or credit.

## Execution boundary

Trading decisions are produced by the state-paced engine and normalized through `backend/rust-axum/src/broker_contract.rs`. Provider-specific HTTP signing, instrument metadata, order submission, order lookup, cancellation, position inventory and reconciliation belong inside a provider adapter registered by the backend. The C++/Drogon service is only the authenticated public gateway. MongoDB is authoritative for owner mappings, credential envelopes, scanner controls, order intents and execution audit records.

The live engine is unvalidated research. It has not been shown profitable, and no profitability or production-readiness claim is made here.

## Planned provider ownership

| Provider | Product scope | Current adapter status | Can place Qoin live orders now? |
|---|---|---|---|
| Binance USD-M | Derivatives | Signed REST adapter implements owner-scoped credential loading through `load_user_credentials`, checks the linked account environment, and creates a short-lived adapter bound to that owner's encrypted API key/secret. Deployment credentials remain a legacy fallback when no owner connection exists. Account-scoped behavior still needs conformance coverage across every operation. | No |
| Exness | Forex | Owner-scoped `BrokerAdapter` is registered. It loads each owner's encrypted Ed25519 credentials, verifies account access, provides live quote streams, account/instrument snapshots, market entries with attached native stop-loss, full/partial closes, position protection amendments, operation reconciliation and deal-history execution reports. Pending-order placement/cancellation are explicitly unsupported. | No |
| Alpaca | US equities | Owner-scoped live `BrokerAdapter` exists for its supported long-only equity path, including account snapshots, tradable asset discovery, normalized order/position operations and reconciliation. It inventories and re-verifies already-linked owner accounts using each account's encrypted credentials and paper/live environment. | No |

Other adapters or catalogue entries are not part of this provider plan. Exness, Binance USD-M and Alpaca have registered adapters for their documented supported paths; this does not imply automatic funding, universal order-type support, or universal instrument coverage. Exness, Binance USD-M and Alpaca enumerate already-linked accounts owned by the authenticated user and re-check each provider snapshot. This is not native discovery of arbitrary accounts outside the credential vault. Binance USD-M prefers owner-encrypted credentials and the linked account's environment through its scoped adapter; its deployment credential fallback must not be mistaken for the user credential path. Provider-wide conformance coverage and release gates remain outstanding.

## Broker-neutral account management

The authenticated account inventory is exposed at `GET /internal/broker-accounts`. The owner-scoped linked-account inventory refresh is exposed at `GET /internal/broker-accounts/discover` (gateway: `GET /api/v1/broker-accounts/discover`). It enumerates only active connections already linked to the authenticated owner, discards provider results that do not match those linked account IDs, and reports unsupported or failed providers separately. It does not create mappings, activate accounts, or mark accounts verified. The web and mobile account managers expose this refresh and require the existing explicit verification action afterward. Mobile scanner selection now includes only accounts with active status, broker trading enabled, and explicit provider verification. It returns only the signed-in owner's mapped accounts and reports provider-verification state, trading eligibility, and whether each exact `broker_id:account_id` pair is selected for scanner use.

After OAuth or encrypted-credential account discovery, verify an account with:

`POST /internal/broker-accounts/{broker_id}/{account_id}/verify`

The verification handler resolves the registered provider adapter, calls its owner/account authorization boundary, obtains an owner-scoped adapter when the provider requires one, and requests a live account snapshot. It marks the mapping verified only when the returned broker/account identity matches, the snapshot is no more than five seconds old, and the provider reports a healthy account with valid financial values. The provider's own `trading_enabled` value is persisted; verification never forces trading on. Providers without a registered adapter, authorization path, or valid fresh snapshot remain unverified.

Scanner account selection through `PUT /internal/trading/preferences` now accepts only mappings marked `account_verified=true` and `status=active` with trading enabled. Discovery is not verification, and verification is not funding confirmation or live-execution approval. Live readiness continues to re-check the provider snapshot and funding/release gates.

## Current credential and activation flow

The existing encrypted broker credential envelope and zeroizing credential payload are retained. The provider-neutral credential flow is descriptor-driven. The backend publishes provider field and environment descriptors; the web form renders them, seals credential values in-browser with RSA-OAEP/AES-256-GCM, and posts only the encrypted envelope through the Drogon gateway. The generic authenticated endpoint validates required descriptor fields, verifies the submitted credentials through a provider read-only account snapshot, and stores the sealed envelope plus an owner-scoped account mapping. Binance USD-M dispatch loads the exact owner's encrypted credentials and account-selected testnet/mainnet environment for every scoped adapter. Exness and Binance Spot retain provider-native validation behind the generic route. Never report an account connected until verification succeeds.

The Live Trading panel can display connected accounts and scanner state. The scanner Start action atomically sets `desired_state=running`, `execution_enabled=true`, and `execution_mode=live`; Stop requests `desired_state=stopped` and disables execution. Starting the scanner does not override a provider descriptor's `live_ready=false` state. Binance USD-M and Exness expose live-ready adapter descriptors, but real-money release remains subject to the deployment approval gate, cleared broker funding, owner/global kill switches and verified sandbox conformance. Alpaca is not live-ready.

## Kill switches

Both persisted kill switches and the environment override block dispatch:

- Global switch: Mongo collection `trading_controls`, document `_id=execution`. `enabled=false` means engaged.
- Owner switch: Mongo collection `owner_trading_controls`, keyed by `owner_uid`. `enabled=false` means engaged.
- Environment override: set `QOIN_LIVE_KILL_SWITCH_ENGAGED=true` to force all live dispatch to stop.

Authenticated gateway routes:

- `GET /api/v1/trading/kill-switch`
- `POST /api/v1/trading/kill-switch/engage`
- `POST /api/v1/trading/kill-switch/release`
- `GET /api/v1/trading/global-kill-switch`
- `POST /api/v1/trading/global-kill-switch/engage`
- `POST /api/v1/trading/global-kill-switch/release`

Global mutations require the gateway-held operator execution token. The browser must never receive that token. The dispatch core checks the environment override, global switch and owner switch before entering dispatch and again immediately before the broker execution handler. The worker also checks the switches and scanner lease immediately before every dispatch.

## Idempotency and ownership invariants

- `client_order_id` is deterministic from `decision_id + account_id`.
- The durable order ledger is checked before dispatch.
- A timeout or unknown submit result is reconciled by the original client order ID; it is never blindly resubmitted.
- Orders are restricted to active broker-account mappings belonging to the authenticated owner.
- Tests, CI workflows and automated jobs must never submit real-money orders.
- Credentials are encrypted at rest, are not logged, and decrypted secret material is zeroized when its owner payload is dropped.
- The scanner worker is single-instance per owner lease generation. Lease loss or generation change stops further dispatch.

## Configurable deployment limits

The current Render blueprint exposes the following controls. Values shown in `render.yaml` are deployment defaults, not recommendations or claims that the engine is validated.

| Variable | Meaning |
|---|---|
| `QOIN_LIVE_EXECUTION_APPROVED` | Operator release gate for live execution |
| `QOIN_TRADING_MODE` | Deployment trading mode |
| `QOIN_LIVE_TRADING_CONFIRM` | Explicit deployment confirmation |
| `QOIN_LIVE_MIN_WALLET_KES` | Minimum cleared Qoin wallet balance in KES |
| `QOIN_REQUIRE_BROKER_FUNDING_CONFIRMATION` | Require broker-funding confirmation |
| `QOIN_OWNER_PORTFOLIO_RISK_LOCK_ENABLED` | Enable owner portfolio lock |
| `QOIN_RISK_ENFORCE_LOCAL_MARGIN_PREFLIGHT` | Enforce local margin preflight in addition to broker checks |
| `QOIN_RISK_MAX_RISK_FRACTION` | Maximum risk fraction |
| `QOIN_RISK_MAX_ORDER_NOTIONAL_FRACTION` | Maximum order notional fraction |
| `QOIN_RISK_MAX_GROSS_LEVERAGE` | Maximum gross leverage |
| `QOIN_RISK_MAX_DAILY_LOSS_FRACTION` | Maximum daily loss fraction |
| `QOIN_RISK_MAX_OPEN_POSITIONS` | Maximum open positions |
| `QOIN_RISK_MAX_MARKET_DATA_AGE_MS` | Maximum accepted market-data age |
| `QOIN_RISK_MAX_SPREAD_BPS` | Maximum accepted spread in basis points |
| `QOIN_LIVE_KILL_SWITCH_ENGAGED` | Force-engage the global live kill switch |

Provider-specific environment selection must be stored on the linked account and consumed by that provider adapter. A single deployment-wide environment variable is not a substitute for per-account environment selection.

## Adding a provider

1. Create one provider folder under `backend/rust-axum/src/providers/<provider_id>/`; use role-based filenames such as `broker_adapter.rs` and `config.rs`.
2. Implement the complete `BrokerAdapter` contract using that provider's official API. Include account snapshot, instrument specification, fresh quote, margin, market order, deterministic client ID, lookup, cancel, position inventory/close, native protection where supported, execution reports and reconciliation. Return typed `Unsupported` errors where the provider genuinely cannot support a method; never fake success.
3. Add one provider registration to the runtime registry and one descriptor entry. Keep `live` and `live_ready` false until the required methods and sandbox conformance evidence are complete.
4. Add credential fields to the provider descriptor and implement the adapter's read-only credential verification. The generic credential flow must encrypt the submitted values, verify the exact credentials with an account snapshot, create the owner-scoped account mapping only after verification, and zeroize secrets.
5. Add one provider-driven frontend descriptor entry. Do not add provider-specific branches to generic credential, account, scanner or order UI.
6. Add mock-server conformance tests for submit, timeout/idempotent lookup, cancel, rejection, rate limits, fills, fees and reconciliation. Never call a real broker from tests.
7. Document the provider's supported order types, protection behavior, environment selection, rate limits and unsupported operations.

## Research limitations

The seven-variable engine, Qoin geometry, QKV relationships and state-paced decisions are research machinery, not evidence of a profitable strategy. Backtests are simulations and do not prove live fill quality, slippage, liquidity, survivorship robustness or future performance. Treat all outputs as unvalidated research until independent out-of-sample and broker-sandbox evidence supports a stronger conclusion.
