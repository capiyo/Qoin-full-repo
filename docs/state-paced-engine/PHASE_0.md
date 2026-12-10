# Phase 0 — Safety baseline

## Changes

- Added a pure explicit-opt-in parser for the legacy historical backfill flags in `backend/rust-axum/src/routes/mod.rs`.
- Both Binance and MT5 backfill workers now use the same parser. Missing, empty, false, off, zero, or unrecognized values refuse to start the workers.
- Added startup policy logs for both flags. Explicit enablement emits a warning that the legacy workers can write historical market data to MongoDB; the default path logs that the workers are refused.
- Added unit tests for the opt-in parser.
- Added the migration decision record in `docs/state-paced-engine/DECISIONS.md`.

## Verification

- Source inspection confirms both worker flags default to disabled (`env::var(...).ok()` produces `None`, and `None` is false).
- The gate is checked inside each worker as well as logged at service startup.
- The seven-force engine files were not changed.
- No database, collection, index, document, credential, or broker order was accessed or modified.
- `cargo fmt`, `cargo clippy`, and `cargo test` have **not** been run in this environment. The GitHub repository connector can read and commit source files but does not provide a Rust shell/runtime. This phase is not marked build-verified until those commands run in CI or a local checkout.

## Remaining

- Run formatting, clippy, and the Rust test suite against this branch before treating Phase 0 as verified.
- Keep both legacy historical backfill flags disabled throughout the migration.