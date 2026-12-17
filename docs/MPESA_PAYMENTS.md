# Qoin M-Pesa wallet payments

Qoin's wallet is a standalone KES payment feature. It does not depend on Funspot services, identities, databases or application code. It is owned by the authenticated Qoin user. A Qoin wallet deposit does not automatically fund a third-party brokerage account or provide broker margin; broker funding remains subject to that broker's own supported deposit rails and account mapping.

## Flow and ownership

- A cleared Funspot/Qoin wallet balance is not the same as broker margin. The live-order endpoint now requires a matching `broker_funding_transfers` record for the authenticated owner, broker and account with `source: "qoin_wallet"`, `status: "confirmed"`, `broker_balance_verified: true`, and `reconciled: true`. A wallet balance or an existing broker balance alone cannot satisfy this gate.
- No production wallet-to-broker funding adapter is currently registered. Until a broker-supported funding rail and its reconciliation writer create that confirmation record, live order submission remains locked. Do not manually insert confirmation records or bypass this gate.

- The authenticated API now exposes `POST /api/v1/broker-funding/intents` and `GET /api/v1/broker-funding/intents`. Intent creation requires an owner-matched, OAuth-authorized live broker account and an `Idempotency-Key`. It records a durable `manual_required` transfer intent; it does **not** debit the Qoin wallet, call a broker, or claim that money moved.
- The shared frontend client exports `createBrokerFundingIntent` and `getBrokerFundingIntents`. The current result is intentionally explicit that manual broker funding is required.
- No broker adapter currently implements an official wallet-deposit/transfer operation plus provider-side balance reconciliation. Therefore automatic Qoin-wallet-to-broker funding is not enabled for any provider. A future adapter must implement provider submission, idempotent retry semantics, provider receipt verification, account-currency/fee handling, and independent balance reconciliation before any intent may become `confirmed`.
- The intent API never exposes a client confirmation endpoint. A client-uploaded receipt or user assertion cannot set `broker_balance_verified`, `reconciled`, or unlock live trading.

- Web and React Native call the shared `@qoin/core` wallet API.
- Drogon exposes the public `/api/v1/payments/*` gateway and forwards requests to the private Axum service.
- Axum verifies the existing Qoin signed session and active Qoin account before any wallet operation.
- MongoDB stores `qoin_wallets` and `qoin_payment_transactions`.
- Deposits use Daraja STK Push and are credited only after a validated STK callback or a successful Daraja STK status query. An Axum background worker queries pending STK requests so a missed callback does not permanently strand a successful deposit.
- Withdrawals reserve the wallet amount before sending a Daraja B2C request. The payout destination must exactly match the user's server-recorded `verified_mpesa_phone`, which is set only after a successful STK deposit callback or status reconciliation confirms the amount and originating phone. A client cannot choose an arbitrary withdrawal destination. A failed B2C result refunds the reservation once. A missing or ambiguous B2C result leaves funds reserved until the provider transaction status is reconciled; it is never automatically refunded on timeout.
- Transaction requests require an `Idempotency-Key`. The database enforces one transaction per Qoin user and key.
- Safaricom callbacks require the configured random callback token in their URL query string.
- STK confirmation establishes which M-Pesa number completed that payment; it is not an independent Safaricom KYC check that the phone subscriber and Funspot account holder are the same legal person. Users must deposit from their own number, and stronger identity-to-subscriber verification requires an approved provider identity check.

Amounts are integer Kenyan shillings. STK passwords use the Nairobi UTC+3 clock. Configure `QOIN_MPESA_TRANSACTION_TYPE=CustomerPayBillOnline` for a PayBill or `CustomerBuyGoodsOnline` for a Till. The current API accepts KES 10 through KES 150,000 per request. The wallet balance is server-authoritative; the client cannot set or adjust it. A successful STK-confirmed deposit also records the phone as the user's verified M-Pesa payout destination (`verified_mpesa_phone` and `mpesa_phone_verified_at`).

## Configure Daraja

1. Create/enable a Daraja app and obtain its consumer key, consumer secret, shortcode and STK passkey.
2. Configure the Axum service environment using the `QOIN_MPESA_*` variables in `.env.example`. Use the sandbox origin for testing and the production origin only after Safaricom approval.
3. Generate a high-entropy callback token (at least 32 characters). Set `QOIN_MPESA_CALLBACK_TOKEN` and include the exact same token in the query string of all three callback URLs.
4. Set callback URLs to the public Drogon gateway, not the private Axum listener. Register the STK callback URL with Daraja.
5. For withdrawals, obtain Safaricom B2C access, configure the initiator name, and provide the B2C `SecurityCredential` encrypted using Safaricom's current certificate. Configure the result and timeout URLs with the same callback token.
6. For production withdrawals, Safaricom must enable B2C on the shortcode and provision the required bulk-disbursement/one-account capability and API initiator roles.
7. Keep all Daraja secrets on the Axum backend. Never put them in Vite, Expo, browser storage, or source control.

Example public callback paths:

- `/api/v1/payments/callback/stk?token=...`
- `/api/v1/payments/callback/b2c/result?token=...`
- `/api/v1/payments/callback/b2c/timeout?token=...`

## API

Authenticated routes (Bearer Qoin session):

- `GET /api/v1/payments/balance`
- `GET /api/v1/payments/transactions`
- `POST /api/v1/payments/deposit` with `{ "amount_kes": 500, "phone_number": "0712345678" }`
- `POST /api/v1/payments/withdraw` with the same body and a unique `Idempotency-Key` header. The phone must match a number previously confirmed by a successful STK deposit for that user; a new number must first complete an STK deposit.

Provider callback routes are public gateway routes protected by the callback URL token. The callbacks correlate provider IDs to pending transactions; they never accept a user ID or amount from the caller as authority.

## Operational safety

- Do not credit a deposit from the STK initiation response. Wait for the callback.
- Do not treat a B2C request acknowledgement as a completed withdrawal.
- Do not retry a withdrawal whose provider outcome is unknown. Reconcile its Daraja status first.
- Do not manually edit wallet balances to resolve a pending transaction. Reconcile the provider transaction and its ledger state.
- Sandbox and production credentials, callback registrations, B2C permissions and deployment secrets must be configured independently.
- Live payment testing requires Safaricom sandbox credentials and reachable public callback URLs. A successful build alone does not prove that Daraja has been configured or that money movement is operational.

The current wallet implementation uses atomic single-document MongoDB updates to apply deposits and reserve/refund withdrawals. Keep the wallet document authoritative and do not replace it with client-side balance state.
