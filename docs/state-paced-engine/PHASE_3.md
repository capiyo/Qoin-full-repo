# Phase 3 — Checkpoint persistence and recovery

## Changes

- Added a dedicated MongoDB decisions collection (separate from the legacy trade_decisions collection) and session_checkpoints collection to AppState.
- Added unique decision_id and session_id indexes, a session/window decision query index, and a TTL safety-net index on checkpoint expires_at. These are additive indexes on new collections; no existing index was dropped or changed.
- Added atomic one-document-per-session checkpoint upsert, checkpoint read, and explicit session-end deletion helpers.
- Added insert-once decision persistence using deterministic SHA-256 identity derived from session, symbol, window end, and model version. The unique index plus $setOnInsert protects retries after a lost response.
- Added startup recovery that loads and validates all checkpoint documents into an in-memory session map before the HTTP server accepts events. Invalid or duplicate checkpoint identities fail startup rather than silently discarding resumable state.
- Checkpoints include an optional pending decision. Startup recovery inserts that decision idempotently before clearing the pending marker, covering crashes between checkpoint commit and decision commit without duplicating a decision.
- Checkpoints now retain exact in-progress window bounds, count, means, co-moments, pressure counters, and first/last observation times. The BSON round-trip test simulates a crash after a completed window and during the next window, then resumes accumulation without losing the partial count or prior ring.
- The old market_events replay remains in place for now. Phase 3 does not remove or disable any existing writer; checkpoint recovery is established before Phase 4 changes ingestion.

## Verification

- The initial implementation exposed two CI compile errors (timestamp field reference and incomplete test fixture); both were corrected in subsequent commits.
- Subsequent verification at code commit `91ea059755e40d983569e95fbb31cc3e8b0097bb`: Rust workspace run `48596853299` passed the state-paced module formatter, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`.
- Axum–Drogon integration run `48596853275` passed using an ephemeral MongoDB container. It exercised live checkpoint persistence, compact decision reads, and the zero-write assertions for the legacy live collections.
- Checkpoint recovery validates identity/state and retries pending position/decision records before serving events. No production MongoDB database or real broker was accessed.

## Remaining

- Phase 3 checkpoint persistence/recovery is implemented and build/integration verified. Phase 4 has since replaced live event-log reconstruction with checkpoint-backed state; no Phase 3-specific implementation remains outstanding.
