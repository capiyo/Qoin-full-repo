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

- Added tests for BSON checkpoint round-trip, completed-window retention, mid-window continuation, state validation, and deterministic decision IDs.
- A PR CI attempt reached Clippy after formatting the new module and found two compile errors in the initial accumulator implementation (an incorrect timestamp field reference and a test fixture missing timestamp fields). Both were corrected in subsequent commits.
- The CI attempt did not complete Clippy/tests successfully; the available run is pinned to the earlier commit. No successful build/test result exists for the final Phase 3 head.
- No real MongoDB connection or database operation was performed in this phase. The Mongo persistence helpers and indexes require integration verification in a disposable test database.

## Remaining

- Re-run cargo fmt, cargo clippy, and cargo test against the current branch head; verify the new Mongo helpers against an ephemeral MongoDB instance.
- Phase 4 must route live ingestion through the in-memory accumulator and persist checkpoints/decisions before removing any legacy event-log writer or startup replay.
