# Phase 5 — Position lifecycle and weighted decision handoff

**Status: IN PROGRESS — B-002 blocks enabling the position lifecycle.**

## Implemented in this phase so far

- Added a state-paced entry wrapper around the existing V1 engine outputs:
  `entry_score = w_learned * learned_signal.score + w_live * live_signal.score`.
- The default weights remain 0.20 learned / 0.80 live. The wrapper preserves the existing angular threshold and evaluates its direction against `S_learned`; the seven-force engine crate and its math were not changed.
- The decision JSON and persisted `DecisionRecord` now carry the component scores, weights, entry score, and angular-trigger trace.
- State-paced V1 weights are isolated from the adaptive V2 learner's environment variables.
- Removed inferred numeric risk defaults. Position-risk configuration is optional and all-or-none through the five documented `QOIN_STATE_PACED_*` variables. If absent, position management remains disabled.
- Existing position schema, deterministic IDs, unique-index requirements, persistence helpers, recovery marker, PnL helper, and hard-risk helper remain available. Hard-risk helper tests use explicit test-only values.

## Not implemented / not verified

- Per-tick open-position loading and hard-risk-first lifecycle are not yet wired into `/internal/events`.
- Position opening/closing, `S_entry` capture at entry, exit snapshots, and model-derived opposite-trigger/relationship-decay exits are not yet connected to ingestion.
- No state-paced position documents were written by this phase's tests.
- The daily realized-loss bps input has no defined scope, denominator, aggregation/timezone, or authoritative source. Do not infer it from session PnL or broker account equity. B-002 remains open; do not enable new positions until resolved.
- No broker order, live credential, or production database was used. Decisions remain `execution_authorized=false`; no execution handoff was added.

## Verification

- Rust workspace run `48599044853` at code commit `9201380ff48080da291d792cd05a0c845cd03cf9` passed state-paced formatting, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`.
- This verifies the weighted-entry wrapper, explicit risk-config validation, and helper tests. It does **not** verify the missing per-tick position lifecycle or a production daily-loss source.
- Axum–Drogon integration for this code commit is still pending at the time of this note.

## Remaining

1. Resolve B-002 without inventing a daily-loss formula or denominator.
2. Wire the position lifecycle with hard-risk checks before model exits, then opposite-trigger and relationship-decay exits at window boundaries.
3. Persist `S_entry`, exit reason, exit snapshot, and realized PnL using the pending-position checkpoint/recovery protocol.
4. Keep the decisions-only handoff and kill switch off by default; add no broker order path.
5. Run Rust workspace and ephemeral MongoDB integration CI before marking Phase 5 complete.
