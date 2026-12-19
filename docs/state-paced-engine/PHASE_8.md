
**Status: IMPLEMENTED — mock CI and bridge-host cutover remain separate gates (B-003 open).**

## Changes

- The bridge configures a majority+journaled MongoDB write concern and unique indexes for `client_order_id`, broker/account/comment, and broker/account/ticket.
- A durable reservation is inserted before `order_check` and `order_send`. If MongoDB is unavailable or the reservation cannot be confirmed, the bridge fails closed before broker interaction.
- The request fingerprint prevents reuse of a client ID with a different order payload. Duplicate requests return a saved receipt or reconcile by deterministic comment.
- Unknown submission outcomes remain reserved and are never automatically resubmitted.
- The bridge README and environment example document MongoDB configuration. A separate one-time utility imports an existing SQLite journal through a read-only connection; it never changes or deletes the source file.
- The bridge requires a completed Mongo migration marker before reporting ready or accepting an order. The marker is written only after source row-count verification. A missing/unavailable source requires explicit `--confirm-empty` after operator verification; the bridge cannot bypass this gate.
- B-003 remains open because the actual Windows bridge host and its legacy journal are not available in this repository session. No real bridge cutover or order routing is authorized.

## Mock verification

The dedicated Python unittest workflow covers:
- Reservation exists before the mock terminal receives `order_send`.
- A duplicate client ID returns the original receipt without a second broker send.
- Reuse of a client ID with a changed request is rejected.
- A lost response is reconciled by deterministic comment without resubmission.
- An unknown outcome is not automatically retried.
- Mongo reservation failure prevents any broker send.
- The Mongo store configures a unique client ID index and majority+journaled write concern.


## Safety scope


## Verification

- Existing Rust, Axum–Drogon, gateway, container, and live-workspace workflows remain separate verification gates. No results are inferred from this phase.
- No production database, live credential, or real order was used.
