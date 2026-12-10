# Phase 0 — Safety baseline

## Changes

- Added a pure explicit-opt-in parser for the legacy historical backfill flags in `backend/rust-axum/src/routes/mod.rs`.
- Both Binance and MT5 backfill workers now use the same parser. Missing, empty, false, off, zero, or unrecognized values refuse to start the workers.
- Added startup policy logs for both flags. Explicit enablement emits a warning that the legacy workers can write historical market data to MongoDB; the default path logs that the workers are refused.
- Added unit tests for the opt-in parser.
- Added the migration decision record in `docs/state-paced-engine/DECISIONS.md`.

## Verification

- The legacy Binance and MT5 backfill workers both remain disabled unless their explicit opt-in environment flags are set. No such flags were enabled as part of this migration.
- The branch's authoritative seven-force engine files remain unchanged.
- No production MongoDB database, collection, index, or document was accessed or modified; no broker account, live credential, or order was used.
- On branch head `9bf93824000585364eb3b11100d3bc4e4d437bf5`, GitHub Actions passed the state-paced formatter, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`. The vector-engine quality workflow also passed workspace formatting and vector-engine checks.
- The integration workflow is tracked separately; its result does not replace the Rust workspace verification above.

## Remaining

- Run formatting, clippy, and the Rust test suite against this branch before treating Phase 0 as verified.
- Keep both legacy historical backfill flags disabled throughout the migration.