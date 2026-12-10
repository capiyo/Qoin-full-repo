# Phase 2 — Welford/Chan accumulators and decay

## Changes

- Implemented a dimension-generic online moment accumulator with O(D²) update cost (constant for the fixed seven-input V1 instance), centered Welford co-moments, finite-value/dimension/time-window checks, and buy/sell pressure counters.
- Added Chan merging for chronologically adjacent partitions and for consecutive window summaries. Window-summary merges preserve aggregate start/end bounds and include the cross-partition feed gap.
- Added serializable accumulator checkpoint conversion, per-window validity from minimum observation count and maximum feed gap, and exponential half-life weights for the bounded ring.
- Added deterministic randomized partition-split coverage, twelve-window summary merge equivalence, large-offset numerical stability, checkpoint round-trip, feed-gap validity, and decay tests.
- No seven-force engine code or math was changed.

## Verification

- Source-level review confirms updates retain only count, mean, co-moment, pressure counts, and timestamps; no observations are buffered.
- Test cases are present but have not been executed locally. The branch CI workflow was observed queued for an earlier commit; the final Phase 2 commit still requires its own completed CI result.
- cargo fmt, cargo clippy, and cargo test remain unrun in this environment because no Rust shell/runtime is exposed. Phase 2 is not marked build-verified.

## Remaining

- Run the Rust workspace format, clippy, and test gates in CI/local Rust environment and resolve any compiler/test failures before relying on these contracts.
- Phase 3 must persist and recover these checkpoints before Phase 4 removes any existing event writer.
