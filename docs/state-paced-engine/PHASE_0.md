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
- Subsequent verification at code commit `91ea059755e40d983569e95fbb31cc3e8b0097bb`: Rust workspace run `48596853299` passed the state-paced module formatter, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`.
- Vector-engine quality run `48596853317` passed formatting, all-feature vector-engine tests, and Clippy with warnings denied. The workflow formats/checks the vector-engine crate, not the entire Rust workspace.
- Axum–Drogon integration run `48596853275` passed with an ephemeral MongoDB container. The integration environment left the historical Binance and MT5 backfill workers disabled by default.
- Full-repository `cargo fmt --all -- --check` was not run. No production MongoDB database, broker account, live credential, or order was accessed.

## Remaining

- Phase 0 is verified. Keep both legacy historical backfill flags disabled throughout the migration; explicit enablement remains a deliberate exception.