# Exness execution and replay integration

Qoin keeps the broker-neutral order, instrument, quote, risk and execution contracts. Exness is the first live provider adapter; provider-specific request signing and payload mapping stay inside `exness_api.rs` and `exness_broker_adapter.rs`.

## Per-user connection and server configuration

Exness is registered as a provider-neutral execution adapter. Each signed-in Qoin user connects one or more Exness platform accounts through the encrypted connection flow documented in `docs/BROKER_CREDENTIAL_ENCRYPTION.md`. Each account must pass live Exness API authentication and instrument discovery before its encrypted envelope is marked active. The adapter loads credentials only for the authenticated owner and selected account; it does not use a shared Exness account allowlist for these connections.

Configure `QOIN_CREDENTIAL_SEAL_PRIVATE_KEY_PEM` on the Axum service. The RSA private key is used only to decrypt browser-encrypted credential envelopes. Do not commit it or expose it to the frontend.

The user supplies their own API key identifier, Ed25519 private signing key, platform account number, assigned Trader API Gateway origin and Payments API origin. The API key must include the Exness scopes needed for account access and, for internal transfers, `Internal transfers`.

Set `QOIN_EXNESS_STREAM_ENABLED=true` only if the optional operator-managed account stream is required. Normal per-user quote retrieval uses the authenticated account adapter and its own provider connection. The live order preflight requires a fresh cached quote; missing or stale quotes fail closed.

## Exness internal transfers

The authenticated endpoint `POST /internal/brokers/exness/transfers` creates an Exness `own_account` transfer. It requires the signed-in owner, both source and destination account IDs mapped to that same owner, both IDs on the server-side allowlist, an explicit `confirm_transfer: true`, a positive amount, and a UUID idempotency key. `GET /internal/brokers/exness/transfers?account_id=<source>&transfer_id=<id>` reads the provider status. The transfer intent is persisted before calling Exness; uncertain outcomes must be retried only with the same key and identical payload.

Exness reports `processing`, `done`, or `rejected`. A 201 response only means the transfer was created; it is not proof that funds arrived. Qoin records a destination balance check only after Exness reports `done`. Exness internal transfers are irreversible through the API and the API supports only Exness-platform accounts. external terminal accounts source or destination accounts are not supported.

This is an Exness-to-Exness wallet/account transfer. It does **not** withdraw from the Qoin M-Pesa wallet or deposit money into Exness from M-Pesa. The user must fund the Exness wallet through an Exness-approved payment method in the Exness Personal Area first. The Exness Payments API host and an API key with the `Internal transfers` scope are required. The current connector still reads operator-provisioned server environment credentials; it does not yet provide per-user credential entry or email-based broker authentication.

**This internal-transfer route is not a Qoin-wallet funding rail.** It must not create or imply a `broker_funding_transfers` record with `source: "qoin_wallet"`. The live-order handler independently requires a broker funding record for the exact owner, broker and account, with confirmed status, verified broker balance and completed reconciliation. Until a supported broker deposit rail can prove the Qoin-wallet debit, exact provider deposit, destination account and resulting balance, that gate remains closed. Do not manually set the reconciliation flags or treat an Exness internal transfer as a Qoin-wallet deposit.

## Live order scope

The current adapter supports **opening market positions with an attached native stop-loss, complete owner-scoped open-position inventory, full and volume-limited partial position closes, and native stop-loss/take-profit modification**. It uses Exness's signed Trader API and provider idempotency keys. Close operations are correlated to durable owner/account-scoped operation records and are not treated as completed until finalized transaction events and deal fills reconcile. Pending-order placement, pending-order cancellation and pending-order amendment remain unsupported and must not be advertised as available capabilities.

An Exness REST acknowledgement is an asynchronous operation acknowledgement, not a fill. Qoin persists the operation ID and polls Exness operation status during reconciliation. Exness retains operation status for 24 hours. If the original acknowledgement was not durably stored, Qoin does not automatically resend the order; inspect the Exness account/provider transaction state before any further action.

Live dispatch remains independently gated by:

1. Qoin owner authentication and server-side account mapping
2. Cleared Qoin wallet funds above the operator-configured `QOIN_LIVE_MIN_WALLET_KES` threshold. The balance is the cleared KES wallet balance after completed payment credits and withdrawal reservations; no default or hard-coded minimum is assumed.
3. Fresh account, instrument, conversion and quote data
4. Portfolio risk and margin checks, including current daily realized loss
5. `QOIN_LIVE_EXECUTION_APPROVED`
6. The operator execution kill switch and gateway `QOIN_EXECUTION_TOKEN`

Do not enable the release approval or kill switch until the Exness account, source-IP permissions, order scope, quote stream and rejection/reconciliation paths have been tested against an Exness demo account. Configure a positive `QOIN_LIVE_MIN_WALLET_KES` only after the product owner has approved the funding threshold; if it is absent or invalid, live readiness remains locked.

## Exness backtesting

The web app discovers the authenticated account's Exness instruments and registers them in the shared instrument list as:

- Venue: `exness`
- Engine symbol: `<EXNESS_SYMBOL>_EXNESS`

The existing MongoDB-backed backtest jobs (start, pause, resume, stop, progress and persisted result) run unchanged against that venue and symbol. Historical replay requires persisted historical Exness tick/quote events for the selected range; live quotes are never substituted for missing historical data.

The Exness live stream currently provides bid/ask quotes without executable bid/ask size. The replay engine therefore does not invent fill liquidity for quote-only records. Such data can replay decisions and market state, but it will not claim synthetic execution fills. Use a verified historical dataset containing usable liquidity sizes for execution-quality backtests.

## Provider-neutral extension

Other brokers implement the same `BrokerAdapter` contract. The signal engine, normalized order schema, risk gate, job system and frontend do not import Exness-specific types or API payloads.
