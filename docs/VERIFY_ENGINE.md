# Engine verification checklist

All commands below are **NOT RUN** by the implementation agent. Run them locally after pulling the corresponding commits on \`master\`. Record the actual output and environment before treating any item as complete.

## Rust formatting and static analysis

From the repository root:

\`\`\`sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
\`\`\`

Pass criteria: every command exits 0; no formatting diff; no Clippy warning promoted to error.

## Unit tests

\`\`\`sh
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
\`\`\`

Pass criteria: all existing and new tests pass. In particular inspect adaptive tests for missing/not-applicable handling, timestamp ordering, future-label maturity, minimum batch size, shadow non-influence, warm-up gating, resume gap, drift rollback, deterministic replay, and variable qualification.

## Build

\`\`\`sh
cargo build --manifest-path backend/rust-axum/Cargo.toml
\`\`\`

Pass criteria: the Axum service and all path dependencies compile without warnings/errors.

## MongoDB persistence/recovery

With a disposable MongoDB database and the service configured in research/paper mode:

1. Ingest a single instrument's chronological market events until a market vector is emitted.
2. Confirm an \`adaptive_model_snapshot\` record is appended to \`relationship_ledger_events\` with venue, symbol, event-time boundary, availability timestamp, schema version, and serialized state.
3. Confirm ordinary frames update the in-process cache without writing a Mongo snapshot each time; confirm a snapshot is written at the configured interval and immediately on warm-up phase or learned-state version changes.
4. Restart Axum and continue the same event stream. Confirm the latest valid snapshot is resumed rather than starting a second warm-up. If events arrived after the last snapshot, confirm persisted market vectors are replayed in Mongo insertion order, including source trade IDs/prices needed to reconstruct pending labels.
4. Corrupt a disposable latest snapshot and confirm recovery chooses an earlier valid snapshot; if none is resumable, confirm a fresh 60-minute warm-up starts.
6. Advance event time beyond \`QOIN_ADAPTIVE_RESUME_GAP_MS\` and confirm re-warm.
6. Mature at least \`min_outcome_batch\` forward labels. Confirm shadow version increments only after the full batch and that no single label changes weights.
7. Confirm learned influence remains disabled by default even after warm-up.

Pass criteria: all assertions above are evidenced by MongoDB documents and service logs. Do not use production data for corruption tests.

## Configuration

Defaults:
- \`QOIN_ADAPTIVE_WARMUP_MS=3600000\`
- \`QOIN_ADAPTIVE_RESUME_GAP_MS=21600000\`
- \`QOIN_ADAPTIVE_WARMUP_ONCE_PER_INSTRUMENT=true\`
- \`QOIN_ADAPTIVE_LABEL_HORIZON_MS=300000\`
- \`QOIN_ADAPTIVE_LIVE_WEIGHT=0.80\`
- \`QOIN_ADAPTIVE_LEARNED_WEIGHT=0.20\`
- \`QOIN_ADAPTIVE_ENABLE_LEARNED_INFLUENCE=false\`
- \`QOIN_ADAPTIVE_VALIDATION_PASSED=false\`
- \`QOIN_ADAPTIVE_RISK_CHECKS_PASSED=false\`

The weight values must sum to 1.0. Do not set the influence, validation, or risk flags true merely to make a test pass. Learned influence requires a completed offline walk-forward review and an explicit approval.

## Walk-forward evaluation harness

The harness uses the existing replay execution simulator, including fees, slippage, funding settlements, latency, participation caps, partial fills, and market impact. Its 1.5x cost scenario is a cost-only estimate and does not recompute fills.

PowerShell:

```powershell
.\scripts\run-adaptive-evaluation.ps1 -DatasetPath .\data\immutable-events.json -ReportPath .\reports\adaptive-readiness.json
```

Bash:

```sh
bash scripts/run-adaptive-evaluation.sh data/immutable-events.json reports/adaptive-readiness.json
```

Input must be a JSON array of persisted `ReplayEvent` objects for one venue and one canonical symbol, with chronological timestamps. The ignored harness evaluates an expanding-prefix training/validation split, freezes each selected configuration before its next held-out block, compares V1, buy-and-hold, one-variable order-flow, no-trade, and a fixed missing-aware linear OFI/liquidity baseline, and runs 0%/20% learned-weight, no-interaction, and remove-each-qualified-variable ablations. It counts every replay configuration. The harness uses fresh-reset episodes in each held-out fold; carry-over/informed-prior comparisons remain a separate experiment. Sharpe/Sortino remain null because the current replay result does not expose an equity time series.

Run the harness only on immutable research data. Its result JSON is evidence for filling `docs/READINESS.md`; it does not automatically approve learned influence.

## Verification record

| Commit | Commands run by user | Result | Evidence |
|---|---|---|---|
| Pending | NOT RUN | NOT RUN | Fill after local execution |
