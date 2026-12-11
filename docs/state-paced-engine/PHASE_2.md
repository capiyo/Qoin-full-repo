# Phase 2 — Welford/Chan accumulators and decay

## Changes

- Implemented a dimension-generic online moment accumulator with O(D²) update cost (constant for the fixed seven-input V1 instance), centered Welford co-moments, finite-value/dimension/time-window checks, and buy/sell pressure counters.
- Added Chan merging for chronologically adjacent partitions and for consecutive window summaries. Window-summary merges preserve aggregate start/end bounds and include the cross-partition feed gap.
- Added serializable accumulator checkpoint conversion, per-window validity from minimum observation count and maximum feed gap, and exponential half-life weights for the bounded ring.
- Added deterministic randomized partition-split coverage, twelve-window summary merge equivalence, large-offset numerical stability, checkpoint round-trip, feed-gap validity, and decay tests.
- No seven-force engine code or math was changed.

## Verification

- Source review confirms updates retain only count, mean, co-moment, pressure counts, and timestamps; no observations are buffered.
- Subsequent verification at code commit `91ea059755e40d983569e95fbb31cc3e8b0097bb`: Rust workspace run `48596853299` passed the state-paced module formatter, `cargo clippy --workspace --all-targets`, and `cargo test --workspace`.
- The test suite includes randomized partition-split coverage, merge equivalence, large-offset stability, checkpoint round-trip, feed-gap validity, and decay behavior; the workspace test run passed.
- Full-repository `cargo fmt --all -- --check` was not run. The vector-engine-only formatter/test workflow passed separately as run `48596853317`.

## Remaining

- Phase 2 is implemented and build/test verified. Phase 3 checkpoint persistence/recovery and Phase 4 live integration are also complete; no Phase 2-specific implementation remains outstanding.
