# Risk policy and live-execution requirements

Audit date: 2026-12-13
Authoritative branch: master

## Product direction

Funspot is intended to be a full-money automated trading platform. Live trading is a required product capability, not a permanently prohibited or paper-only product mode. Paper trading and backtesting remain optional research and validation tools; they are not substitutes for the intended live-trading capability.

Product direction does not authorize an unverified broker, account, funding rail, instrument or order path. Real-money dispatch must remain fail-closed until the exact provider/account path has passed the operational gates below. Describe individual live routes accurately as ready, blocked or not implemented; do not describe the entire product as paper-only.

## Current implementation and known readiness gaps

- The private Axum runtime contains authenticated live-order submission and reconciliation paths, an operator kill switch, durable order intent, broker-neutral risk preflight and a live-execution wrapper that binds an order to the latest state-paced vector decision.
- The runtime registers the Exness adapter. Its current implementation supports opening market positions with a native attached stop-loss and provider operation reconciliation. Pending orders, cancellation, partial closes and position-close controls are not supported and must remain unavailable.
- HFM, XM, FXPesa and FXTM can register the shared MT5 bridge adapter when their bridge URL, bearer token and account allowlist are configured. Registration is not proof that a particular account, instrument, jurisdiction or operation is production-ready.
- The default registry may contain no MT5 adapters when bridge configuration is absent. A provider catalogue entry is never proof of connectivity or execution readiness.
- The order handler requires release approval, verified user identity, an active owner-mapped live broker account, configured credentials/allowlisting, the operator execution control, a durable unique client-order intent, shared broker-neutral risk preflight and a reconciled broker-funding confirmation.
- The live order handler requires a broker_funding_transfers record with source qoin_wallet, confirmed status, verified destination broker balance and completed reconciliation. The current M-Pesa wallet deposit/withdrawal integration does not by itself implement a Qoin-wallet-to-broker deposit rail.
- Exness internal transfers move funds between eligible Exness accounts. They are not a Qoin-wallet/M-Pesa-to-broker deposit rail.
- Current MT5 bridge deployments are account-bound terminal instances, not yet a general multi-tenant bridge fleet for arbitrary end-user accounts.
- Provider eligibility, production credentials, source-IP permissions, Kenya contracting entity, market entitlements, minimum deposits, margin, fees and instrument availability must be verified for each selected account.

These are implementation facts and readiness gaps, not a change to the product's full-money objective.

## Required authorization and account controls

The private order handler must require a valid server-side execution token, verified Firebase identity and UID-derived owner scope, an active live broker-account mapping owned by that UID, broker credentials from approved backend storage, enabled release and kill-switch controls, durable unique order intent, fresh broker account/instrument/quote/conversion/margin data, shared order and aggregate portfolio-risk preflight, and provider-confirmed reconciled funding for the exact owner, broker and account.

The user must explicitly connect/authorize the broker account and choose live trading. Never silently switch a paper session into live trading, automatically route to a different broker, or treat a scanner signal as execution authorization. Do not require manual approval for every model decision or order when the user's explicit live authorization and configured policy already permit automated execution.

Keep private Axum order and reconciliation routes behind the authenticated Drogon gateway. Never expose them directly to the public internet.

## Implemented safety foundations

- Firebase identity is verified server-side; client-supplied user IDs are not authoritative.
- Broker credentials are not accepted from frontend clients or returned by status APIs.
- Broker account ownership is checked against authenticated Firebase identity.
- Broker-neutral contracts cover normalized instruments, accounts, quotes, capabilities, margin, orders, receipts, execution reports and adapter operations.
- Shared risk preflight covers account-currency conversion, instrument multiplier and lot step, margin, daily P&L, gross exposure and position limits.
- Durable order intent and client-order-ID deduplication prevent blind duplicate submissions.
- Uncertain adapter outcomes require authoritative reconciliation; never blindly resubmit.
- Execution lifecycle primitives model acknowledgements, partial fills, fills, cancellations, rejections, failures, duplicate execution IDs and overfills.
- MT5 bridge idempotency reserves client order IDs in MongoDB before broker submission.
- MT5 account readiness requires the Mongo idempotency migration marker and a successful MongoDB ping.
- Exness credentials use an owner-scoped encrypted connection flow.

These foundations do not prove that every provider/account route is production-ready.

## Mandatory fail-closed rules

- Never enable a provider/account/instrument solely because it appears in the catalogue or has environment variables configured.
- Never expose private order routes without trusted gateway controls.
- Never accept broker secrets from the browser or store them in frontend state, Firestore profiles, logs or API responses.
- Reject stale, malformed, out-of-order, non-finite or venue-mixed market data and missing/stale FX conversion inputs.
- Reject invalid risk policy, unknown broker capabilities, missing required protective-order support or unavailable risk state.
- Persist order intent before dispatch. On timeout, partial failure, persistence failure or unknown broker outcome, reconcile authoritatively before any retry.
- A kill switch is not proof that existing positions or orders have been cancelled or flattened.
- Keep research signals and V1/V2 algorithm outputs separate from execution authorization.
- Never treat a Qoin wallet debit, M-Pesa acknowledgement, Exness internal transfer or broker API acknowledgement as proof that funds arrived in the selected trading account. Require provider-confirmed destination balance and reconciliation.
- Never enable unsupported order types, closes, cancellations or asset classes by mapping them to a different operation.

## Completion gates for full-money live trading

1. Complete and verify a concrete adapter for every provider/account path being offered. Retrieve authoritative account, instrument, quote, margin and capability data and implement supported submit, lookup, status, cancellation, close and reconciliation semantics. Unsupported operations must remain unavailable in the UI.
2. Implement the Qoin-wallet-to-broker funding workflow for each supported funding rail: idempotent funding intent, atomic wallet reservation/debit, provider payment/deposit, provider status reconciliation, destination broker-balance verification and only then confirmed funds. Unknown outcomes must be reconciled, never blindly retried.
3. Verify provider account ownership, trading permissions, credential lifecycle, source-IP permissions, withdrawal restrictions, legal entity and Kenya account eligibility.
4. Run provider-specific demo/sandbox conformance tests for rejects, timeouts, partial fills, duplicate requests, attached protective orders, cancellation, closing, reconciliation and restart recovery.
5. Wire aggregate portfolio risk reservation across selected accounts before child-order dispatch. Persist parent/child state and handle partial failure explicitly.
6. Independently review risk limits, kill-switch operation, deployment isolation, audit trails, monitoring, incident response and recovery.
7. Enable live dispatch only for exact verified provider/account/instrument capabilities after explicit release authorization. This is a release-readiness control, not a permanent paper-only product restriction.

## Optional research and paper-trading tools

Backtests and paper sessions are simulations. Disclose data coverage, venue, timestamp gaps, fees, slippage, fill assumptions, missing market microstructure, funding treatment, leverage assumptions and limitations. They are not proof of profitability or equivalent to live execution.

Product requirement: full-money live automated trading. Current status: live-capable architecture exists, but provider-specific funding, operation coverage and release gates remain incomplete.
