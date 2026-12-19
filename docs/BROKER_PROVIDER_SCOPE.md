# Qoin broker provider scope and implementation status

Updated: 2026-12-19

## Supported execution paths

The execution catalogue is a discovery and product-scope index. A catalogue entry is not an execution adapter, account connection, entitlement, or authorization to submit orders.

The currently implemented provider execution paths are limited to:

- **Exness:** native signed Trader API integration with owner-scoped encrypted credentials. The registered adapter supports the explicitly implemented market-entry and protective/reconciliation operations documented in the Exness adapter source. Unsupported operations fail closed.
- **Binance USD-M:** native exchange API adapter with owner-scoped credential resolution and account-environment selection. Supported execution scope is constrained by the adapter's declared capabilities and shared risk controls.
- **Alpaca:** native broker API adapter for its verified long-only equity scope, including paper/live account separation and native protective-order handling.

These paths are not interchangeable. Each provider has its own account model, instrument metadata, fees, precision, margin, order semantics, and reconciliation behavior. The common broker contract normalizes those differences without claiming unsupported provider features.

## Unsupported catalogue entries

All other provider IDs are unsupported catalogue entries unless and until a provider-native adapter is implemented, registered, and proven against its official API. In particular, HFM, XM, FXPesa, FXTM, Pepperstone, IC Markets, Windsor, INGOT Kenya, Admirals, FP Markets, AvaTrade Kenya, OANDA, IG, FXCM, Capital.com, Deriv, XTB, FOREX.com, CMC Markets, Coinbase Advanced Trade, Kraken Spot, Bybit, OKX, Bitget, Gate.io, KuCoin, Deribit, and Hyperliquid have no execution path under this scope statement.

Unsupported entries do not have a runtime execution adapter, provider transport, worker, credential bridge, or fallback route. They must remain unregistered and fail closed. A provider's inclusion in a directory, legal-entity list, market-data catalogue, OAuth metadata, or UI selector must never imply that order submission is available.

## Market data is separate from execution

Public or authenticated market-data ingestion does not grant account access or order-submission capability. Binance USD-M market data and Exness/Alpaca provider data must be assessed independently from the matching execution adapter. Other feeds, including Finnhub, Coinbase Advanced Trade, and Kraken Spot, do not become broker execution routes by appearing in market-data configuration.

Historical replay likewise does not require a broker execution connection. It consumes normalized historical events and uses the backtest execution model; it must not call a live broker registry or submit provider orders.

## Credential handling

Provider credentials are owner-scoped and encrypted at rest. The browser seals credential fields before submission; backend handlers validate the provider descriptor and persist only encrypted envelopes. Provider-specific authentication remains inside the native adapter. No shared external credential, generic transport, or unsupported-provider fallback may be used to dispatch an order.

Set `QOIN_CREDENTIAL_ENCRYPTION_KEY` to a base64-encoded 32-byte random key in the deployment secret manager and set `QOIN_CREDENTIAL_ENCRYPTION_KEY_ID` to a stable identifier. Never commit the key or put it in frontend/mobile configuration.

During rotation:
1. Deploy the new active key and include old keys in `QOIN_CREDENTIAL_ENCRYPTION_PREVIOUS_KEYS` as a JSON object mapping key IDs to base64 keys.
2. Re-encrypt stored envelopes using the active key.
3. Verify no stored envelope references the old key.
4. Remove the old key only after backup/restore and rollback windows have expired.

If the active key is absent, credential-connection writes fail closed. If a previous key is unavailable, decryption of an envelope using that key fails closed.

## Completion gate for additional providers

An additional provider may move from catalogue-only to registered only after all of the following are implemented and proven:

1. Official API documentation and correct legal entity/region are recorded.
2. Authentication and credential lifecycle are implemented without logging secrets.
3. Account discovery and explicit account selection are ownership-scoped.
4. Instrument specifications, precision, minimums, fees, margin and supported order types are retrieved from the provider.
5. Quotes and historical market data have source timestamps, freshness checks and provenance.
6. Submit, idempotent client-order lookup, status, cancellation and execution retrieval are implemented for the declared scope.
7. Protective exits and required order semantics are proven by provider sandbox contract tests.
8. Reconciliation and restart recovery are tested against recorded/sandbox fixtures.
9. Rate limits, retry/backoff and unknown-submit-outcome behavior are verified.
10. The adapter is registered only after its capability report is truthful and all safety tests pass.

Until that gate passes, the provider remains catalogue-only and all order paths reject it.

## Funding and live-risk boundary

Qoin's M-Pesa wallet is not itself a broker deposit rail. Live order handlers require an owner-, broker-, and account-scoped confirmed funding record with independently verified broker balance and reconciliation. Do not manufacture confirmation records or treat an internal transfer between broker accounts as a Qoin-wallet deposit.

Live order dispatch remains fail-closed unless the user has explicitly enabled live automation for the exact account and instrument, funding is confirmed, provider data is fresh, shared risk checks pass, protective orders are verified, reconciliation is available, and the operator release/kill-switch controls permit dispatch. Never send real-money orders during tests or sandbox verification.

## Market and regional coverage

Forex, equities/ETFs, derivatives, and digital assets are separate market classes. Provider availability depends on the exact legal entity, account, instrument, region, market-data entitlement, and execution capability. Kenya eligibility, fees, minimum sizes, margin rules, and funding rails must be verified account by account; catalogue metadata is not evidence of those conditions.
