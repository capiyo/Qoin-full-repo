# Phase 8 — Replace MT5 SQLite idempotency with MongoDB reservations

**Status: IMPLEMENTED — verification pending the dedicated mock-bridge workflow.**

## Changes

- MongoDB is authoritative for MT5 bridge order idempotency; SQLite is no longer used by the bridge execution path.
- The bridge configures a majority+journaled MongoDB write concern and unique indexes for `client_order_id`, broker/account/comment, and broker/account/ticket.
- A durable reservation is inserted before `order_check` and `order_send`. If MongoDB is unavailable or the reservation cannot be confirmed, the bridge fails closed before broker interaction.
- A deterministic broker comment and magic value are derived from the client order ID and included in the MT5 order request.
- The request fingerprint prevents reuse of a client ID with a different order payload. Duplicate requests return a saved receipt or reconcile by deterministic comment.
- Unknown submission outcomes remain reserved and are never automatically resubmitted.
- The bridge README and environment example now document MongoDB configuration. Existing local SQLite files, if any, are left untouched; no migration or deletion is attempted.

## Mock verification

The dedicated Python unittest workflow covers:
- Reservation exists before the mock terminal receives `order_send`.
- A duplicate client ID returns the original receipt without a second broker send.
- Reuse of a client ID with a changed request is rejected.
- A lost response is reconciled by deterministic comment without resubmission.
- An unknown outcome is not automatically retried.
- Mongo reservation failure prevents any broker send.
- The Mongo store configures a unique client ID index and majority+journaled write concern.

Tests use an in-memory fake collection and mock terminal. They do not connect to MongoDB, initialize a real MT5 terminal, access broker credentials, or place orders.

## Safety scope

This phase changes only `backend/mt5-bridge` idempotency. Wallet, M-Pesa, `live_orders`, and `broker_fanout` idempotency are unchanged. No production database operation or broker order was performed.

## Verification

- Awaiting the dedicated `Qoin MT5 bridge tests` workflow at the next branch head.
- Existing Rust, Axum–Drogon, gateway, container, and live-workspace workflows remain separate verification gates. No results are inferred from this phase.
- No production database, live credential, or real order was used.
