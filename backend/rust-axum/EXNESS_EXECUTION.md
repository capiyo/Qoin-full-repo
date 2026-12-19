# Exness execution adapter

Updated: 2026-12-19  
Provider ID: `exness`  
Asset scope: Forex

## Runtime and credentials

The Exness `BrokerAdapter` is registered as a stateless owner-scoped resolver. It does not hold a shared API key. Each operation loads the active owner's encrypted credential envelope for the exact Exness account, creates an Exness API client, and attaches owner-scoped MongoDB persistence for quote ticks and operation idempotency. Decrypted API key and private signing-key buffers are zeroized after client construction; the client never returns credentials to the frontend.

The generic provider credential catalogue supplies the Exness API key identifier, Ed25519 private signing key, platform account number, assigned Trader API Gateway origin and Payments API origin. The generic authenticated credential route verifies the exact key by reading account details and the account's instrument catalogue before storing the encrypted envelope and owner-scoped mapping. The API key must have the documented Trader API scopes. The assigned Gateway and Payments API origins must be HTTPS public origins.

## Supported live order scope

- Market entry only.
- Every opening order requires an attached native stop-loss in the same provider request.
- Full and volume-limited partial position closes.
- Native stop-loss/take-profit amendments on an existing position.
- Account-scoped open-position inventory.
- Live bid/ask stream subscriptions, with stale/missing quote rejection.
- Provider operation idempotency reservation, asynchronous operation status reconciliation and deal-history execution reports including fill, fee and realized-PnL fields when supplied by Exness.

Pending-order placement and pending-order cancellation are explicitly unsupported. The adapter does not advertise limit/stop entry or cancellation capabilities. It never treats an HTTP acknowledgement as a fill. A missing operation ID, unknown operation state, timeout or conflicting replay is an ambiguous outcome; reconcile the original operation and never resubmit automatically.

The account snapshot requires authoritative balance, equity, free margin, gross exposure, pending-order inventory, position inventory and the complete UTC-day deal history. If any required risk/accounting field is missing, the adapter fails closed instead of inventing zero values. Instrument specifications require provider contract size, price precision, volume step, minimum volume, quote currency and account-currency conversion. Margin preflight requires a provider-published margin rate.

## Live release gates

The descriptor marks the adapter live-capable for the supported scope. This does not itself authorize real-money trading. Dispatch remains blocked by the operator release gate, global and owner kill switches, owner account mapping, cleared broker funding, fresh market data, account snapshot validation, portfolio risk and margin checks. Demo accounts may be used for manually controlled paper/test workflows; real accounts require the explicit deployment release approval.

## Reconciliation

The adapter uses deterministic Qoin client order IDs as Exness idempotency keys and persists the operation reservation before the network request. A repeated key is never submitted again. The provider transaction stream is persisted separately from normalized `broker_execution_events`; reconciliation obtains the provider's deal history, validates account/order identity, deduplicates each fill by execution ID, and returns cumulative fill quantity, last fill price, fees/currency, event time and realized PnL to the broker-neutral audit ledger.

## Funding boundary

Exness internal transfers are Exness-to-Exness account transfers only. They are not Qoin wallet deposits or withdrawals. Qoin live dispatch independently requires a completed, owner/account-scoped broker-funding reconciliation record. Do not mark a broker account funded from an Exness internal transfer or from a balance screenshot.

## Research and profitability

The strategy and engine remain unvalidated research. The existence of an execution adapter, a successful demo order, or a backtest does not establish profitability or production readiness. Use Exness demo accounts for manual provider conformance and never submit real-money orders from CI, tests or scheduled jobs.
