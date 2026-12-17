# Engine verification checklist

All commands below are **NOT RUN** by the implementation agent. Run them locally after pulling the corresponding commits on \`master\`. Record actual output and environment before treating any item as complete.

## Rust formatting, lint, build, and tests

Run from the repository root. These exact commands cover the adaptive crate and the Axum integration package.

\`\`\`sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check

cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings

cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets

cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
\`\`\`

Pass criteria: every command exits 0; formatting reports no diff; Clippy emits no warning promoted to error; both packages compile; all existing and new tests pass. The test set includes missing/not-applicable handling, observed-zero handling, timestamp order and future-time rejection, future-label maturity, unique-outcome batching, online shadow non-influence, offline-only fitting, warm-up gating, snapshot serialization/resume, drift rollback, composition scale, determinism, informed-prior state, 7/13-variable behavior, provider availability, and V1 regression.

## Per-commit command map

The implementation report groups commits by changed package/file. Apply the exact command set below to **each commit** in the corresponding group before considering that commit verified:

| Changed file/package | Commands required for every commit in this group |
|---|---|
| \`backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs\`, crate \`lib.rs\`, crate \`Cargo.toml\` | Run both crate and Axum fmt/clippy/build/test command sets above. |
| \`backend/rust-axum/src/market_vector.rs\`, \`backtest.rs\`, \`adaptive_learning.rs\`, \`handlers/mod.rs\`, \`models/mod.rs\`, \`routes/mod.rs\`, \`v2_relationships.rs\` | Run both crate and Axum fmt/clippy/build/test command sets above. |
| \`docs/DECISIONS.md\`, \`docs/ENGINE_PAYLOAD.md\`, \`docs/VERIFY_ENGINE.md\`, \`docs/READINESS.md\` | \`git diff --check\`; then run both crate and Axum fmt/clippy/build/test command sets above because these docs describe the same code change set. |
| \`scripts/run-adaptive-evaluation.sh\` | \`bash -n scripts/run-adaptive-evaluation.sh\`, then run both crate and Axum fmt/clippy/build/test command sets above. |
| \`scripts/run-adaptive-evaluation.ps1\` | Parse/run the script in the supported PowerShell version, then run both crate and Axum fmt/clippy/build/test command sets above. |

The same command set is intentionally repeated for each commit in a group: changes were committed in small units, but the Rust packages are the compilation boundary. Do not mark an individual commit green based only on a later aggregate build.

## Commit-specific verification record

### `fix(attention): make offline fitting an explicit opt-in mode`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: both Rust packages format, lint, build, and test successfully; the default remains shadow-only, older serialized configs deserialize with offline fitting disabled, offline batch tests explicitly opt in, and the warm-up field-name regression is corrected.

Status: **NOT RUN — user will execute locally.**

### `feat(attention): enforce staged relationship warm-up`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: the first 15 minutes produce no relationship cells; minutes 15–30 establish contemporaneous relationships only; lag/lead and volatility/volume context statistics begin after minute 30. Existing chronology and warm-up gate tests remain intact.

Status: **NOT RUN — user will execute locally.**

### `feat(attention): learn directed relationship coefficients`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/DECISIONS.md`
- `docs/ENGINE_PAYLOAD.md`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: outcome batches update both variable and directed-pair coefficients; decision-time pair snapshots prevent future-feature leakage; pair coefficients contribute to the shadow learned score; drift rollback restores both coefficient sets; legacy snapshots with no pair coefficients remain readable; the no-interactions ablation has no pair coefficients.

Status: **NOT RUN — user will execute locally.**

### `fix(attention): prevent warm-up shorter than staged lifecycle`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: configurations below 60 minutes are rejected; the default 60-minute lifecycle and longer warm-ups are accepted.

Status: **NOT RUN — user will execute locally.**

### `test(attention): cover pair-weight persistence and informed-prior carryover`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: a fitted directed-pair coefficient survives state/snapshot serialization with checksum validation and is retained by an informed-prior episode while the new episode's relationship history and warm-up clock reset.

Status: **NOT RUN — user will execute locally.**

### `fix(attention): exclude stale and missing coordinates from scoring`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: newly observed variables do not mutate the prior snapshot's learned coefficient map; absent/not-applicable values are removed from current decision state; neither feature nor pairwise terms reuse stale values; decision-time pending snapshots contain only currently observed features and pairs.

Status: **NOT RUN — user will execute locally.**

### `fix(attention): discard corrupt snapshots during rollback`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: rollback truncates corrupt/newer snapshots, restores the last checksum-valid coefficient state and persisted version, and leaves a state that passes its own structural validation; non-positive snapshot intervals are rejected.

Status: **NOT RUN — user will execute locally.**

### `fix(recovery): replay adaptive vectors in deterministic event-time order`

Files:
- `backend/rust-axum/src/adaptive_learning.rs`
- `backend/rust-axum/src/routes/mod.rs`
- `docs/DECISIONS.md`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: recovery replays vectors in the stable tuple order `(event_time_cutoff_ms, available_at_ms, vector_id)`; the matching compound MongoDB index supports the venue/symbol/time filter and sort; the recovery integration test reconstructs the same state from the same recorded stream regardless of insertion order.

Status: **NOT RUN — user will execute locally.**

### `test(recovery): lock the adaptive replay ordering contract`

Files:
- `backend/rust-axum/src/adaptive_learning.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/Cargo.toml adaptive_replay_sort_has_stable_event_time_tie_breakers
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: the production Mongo query and the unit test share one sort-document helper with event-time, availability-time, and vector-ID ascending keys.

Status: **NOT RUN — user will execute locally.**

### `fix(attention): deduplicate outcome events across fitted batches`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/DECISIONS.md`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: one future trade ID cannot contribute to two fitted batches, including after the first batch is cleared; the consumed-ID ledger survives serialization/restart and is bounded to the most recent 100,000 IDs.

Status: **NOT RUN — user will execute locally.**

### `test(attention): cover persisted outcome deduplication`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml one_future_trade_cannot_update_multiple_batches
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
```
Expected evidence: consumed future trade IDs survive serialization and restored adaptive state validation, in addition to being rejected across batch boundaries.

Status: **NOT RUN — user will execute locally.**

### `feat(research): correct validation selection for multiple testing`

Files:
- `backend/rust-axum/src/backtest.rs`
- `docs/DECISIONS.md`
- `docs/READINESS.md`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/Cargo.toml multiple_testing_penalty_increases_with_configuration_count
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: candidate validation selection uses the same one-sided union-bound penalty for all candidates in a fold, counts cumulative candidate configurations, rejects candidates with fewer than two completed exit orders, and reports the method distinctly from Deflated Sharpe. Fresh-reset and informed-prior OOS variants are included in the total configuration count.

Status: **NOT RUN — user will execute locally.**

### `fix(research): report insufficient validation trades without panicking`

Files:
- `backend/rust-axum/src/backtest.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/Cargo.toml multiple_testing_penalty_increases_with_configuration_count
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: a fold without any candidate having at least two completed exit orders returns a descriptive evaluation error instead of panicking.

Status: **NOT RUN — user will execute locally.**

### `test(attention): assert minimum distinct outcome batch size`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/DECISIONS.md`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml single_trade_learning_batches_are_rejected
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
```
Expected evidence: configuration rejects one-outcome fitting, accepts two distinct outcomes, and keeps the default batch size at 16.

Status: **NOT RUN — user will execute locally.**

### `fix(recovery): persist restored state after snapshot rollback`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml rollback_discards_a_corrupt_latest_snapshot_and_restores_valid_state
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
```
Expected evidence: rollback marks the restored state for immediate Mongo persistence, so restart cannot select the same corrupt latest ledger record again.

Status: **NOT RUN — user will execute locally.**

### `feat(recovery): add deterministic adaptive snapshot revisions`

Files:
- `backend/rust-axum/crates/qoin-set-theoretic-attention/src/adaptive.rs`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml snapshot_revision_defaults_for_legacy_state_documents
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
```
Expected evidence: old Mongo state documents deserialize with revision zero; the revision field is persisted with each adaptive state.

Status: **NOT RUN — user will execute locally.**

### `fix(recovery): revision adaptive snapshot ledger event IDs`

Files:
- `backend/rust-axum/src/adaptive_learning.rs`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/Cargo.toml adaptive_snapshot_event_ids_are_revisioned_and_deterministic
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: each persisted snapshot gets a deterministic event ID containing its per-instrument revision; a rollback can append a restored state without colliding with the corrupt record's unique event ID.

Status: **NOT RUN — user will execute locally.**

### `docs(decisions): record revisioned adaptive snapshot persistence`

Files:
- `docs/DECISIONS.md`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
git diff --check
cargo fmt --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml -- --check
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo test --manifest-path backend/rust-axum/crates/qoin-set-theoretic-attention/Cargo.toml
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: documentation describes append-only revisioned IDs and the rollback re-persistence behavior.

Status: **NOT RUN — user will execute locally.**

### `fix(research): include funding outflows in cost stress`

Files:
- `backend/rust-axum/src/backtest.rs`
- `docs/DECISIONS.md`
- `docs/READINESS.md`
- `docs/VERIFY_ENGINE.md`

Exact commands (all **NOT RUN**):
```sh
cargo fmt --manifest-path backend/rust-axum/Cargo.toml -- --check
cargo clippy --manifest-path backend/rust-axum/Cargo.toml --all-targets -- -D warnings
cargo build --manifest-path backend/rust-axum/Cargo.toml --all-targets
cargo test --manifest-path backend/rust-axum/Cargo.toml cost_stress_scales_funding_outflows_but_not_funding_credits
cargo test --manifest-path backend/rust-axum/Cargo.toml
```
Expected evidence: the 1.5x and 2.0x cost scenarios scale negative funding outflows, do not inflate positive funding credits, and continue to report that fills are not recomputed.

Status: **NOT RUN — user will execute locally.**

## MongoDB persistence and recovery

Use a disposable MongoDB database and keep real-money execution disabled.

1. Ingest one instrument's chronological market events until a market vector is emitted.
2. Confirm an \`adaptive_model_snapshot\` record is appended to \`relationship_ledger_events\` with venue, symbol, event-time boundary, availability timestamp, schema version 3, and serialized state.
3. Confirm ordinary frames update the in-process per-instrument cache without writing a Mongo snapshot each frame. Confirm a snapshot is written at \`QOIN_ADAPTIVE_SNAPSHOT_INTERVAL_MS\` and immediately on warm-up phase or learned-state version changes.
4. Restart Axum and continue the same event stream. Confirm the latest valid snapshot resumes rather than starting a second warm-up. Confirm vectors after the snapshot are replayed in ascending `(event_time_cutoff_ms, available_at_ms, vector_id)` order, including source trade IDs/prices needed to reconstruct pending labels.
5. Corrupt a disposable latest snapshot and confirm recovery chooses an earlier valid snapshot; if none is resumable, confirm a fresh 60-minute warm-up starts.
6. Advance event time beyond \`QOIN_ADAPTIVE_RESUME_GAP_MS\` and confirm re-warm.
7. Confirm online mode records matured labels in the bounded shadow-evidence buffer while weights and learned-state version remain unchanged.
8. Run the offline replay harness and confirm only a batch of at least 16 distinct future trade-event IDs can update weights.
9. Confirm learned influence remains disabled by default even after warm-up.

Pass criteria: every assertion is evidenced by Mongo documents and service logs. Never use production data for corruption tests.

## Configuration defaults

- \`QOIN_ADAPTIVE_WARMUP_MS=3600000\`
- \`QOIN_ADAPTIVE_RESUME_GAP_MS=21600000\`
- \`QOIN_ADAPTIVE_WARMUP_ONCE_PER_INSTRUMENT=true\`
- \`QOIN_ADAPTIVE_SNAPSHOT_INTERVAL_MS=60000\`
- \`QOIN_ADAPTIVE_MIN_STABLE_OBSERVATIONS=30\`
- \`QOIN_ADAPTIVE_STABILITY_TOLERANCE=0.05\`
- \`QOIN_ADAPTIVE_LABEL_HORIZON_MS=300000\`
- \`QOIN_ADAPTIVE_LIVE_WEIGHT=0.80\`
- \`QOIN_ADAPTIVE_LEARNED_WEIGHT=0.20\`
- \`QOIN_ADAPTIVE_ENABLE_LEARNED_INFLUENCE=false\`
- \`QOIN_ADAPTIVE_VALIDATION_PASSED=false\`
- \`QOIN_ADAPTIVE_RISK_CHECKS_PASSED=false\`
- \`offline_training_mode=false\` in the live service; this is not exposed as an environment override.

Composition weights must sum to 1.0. Do not set learned-influence, validation, or risk flags true merely to make a test pass. Learned influence requires a completed offline walk-forward review and explicit approval. Outcome labels may mature online, but online Axum mode does not fit weights; fitting is restricted to the offline replay harness.

## Walk-forward evaluation harness

The harness uses the existing replay execution simulator, including fees, slippage, funding settlements, latency, participation caps, partial fills, and market impact. Its 1.5x and 2.0x cost scenarios are cost-only estimates; fills are not recomputed under stressed liquidity.

PowerShell:

\`\`\`powershell
.\\scripts\\run-adaptive-evaluation.ps1 -DatasetPath .\\data\\immutable-events.json -ReportPath .\\reports\\adaptive-readiness.json
\`\`\`

Bash:

\`\`\`sh
bash scripts/run-adaptive-evaluation.sh data/immutable-events.json reports/adaptive-readiness.json
\`\`\`

Input must be an immutable JSON array of persisted \`ReplayEvent\` objects for one venue and one canonical symbol, with chronological timestamps. The ignored harness performs three expanding-prefix walk-forward folds across five chronological blocks, with a 15-minute purge/embargo at training/validation and validation/test boundaries. Embargo events mature prior labels but are excluded from scored blocks. Validation selects parameters; learned weights are frozen before each test window. It compares carry-over, fresh-reset, and informed-prior episodes; V1, buy-and-hold, one-variable order-flow, no-trade, and fixed missing-aware linear OFI/liquidity baselines; 0%/20% learned-weight, no-interaction, and remove-each-qualified-variable ablations. It reports unique configuration trials separately from replay runs.

The harness is run once per venue/symbol. Sharpe and Sortino remain null because the current replay result does not expose a mark-to-market equity time series. Cost stress is not a re-simulation of stressed fills. No probability is exposed, so calibration is not applicable.

Run only on immutable research data. The report is evidence for filling \`docs/READINESS.md\`; it does not automatically approve learned influence. All result fields in that template remain empty until the user runs the harness.

## Verification record

| Commit | Commands run by user | Result | Evidence |
|---|---|---|---|
| All implementation commits | NOT RUN | NOT RUN | Awaiting user execution |
