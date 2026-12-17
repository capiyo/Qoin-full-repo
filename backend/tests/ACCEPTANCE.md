# Acceptance gates

- Python reference tests pass.
- Rust `cargo test` and `cargo clippy --all-targets -- -D warnings` pass on a pinned toolchain.
- Drogon CMake configure/build passes on a supported host.
- MongoDB integration tests cover event idempotency, persistence failures, restart replay, and concurrent events.
- The same signal implementation is used in live/paper/backtest modes.
- Backtest includes fees, spread, slippage, funding, +50% cost stress, chronological walk-forward splits with explicit purge/embargo gaps, moving-block bootstrap confidence intervals, probabilistic Sharpe with multiple-testing correction, no-trade/buy-and-hold/linear-momentum baselines and reproducible dataset/config fingerprints.
- Research experiment persistence is idempotent in MongoDB; conflicting fingerprints return 409, unauthenticated writes return 401, and authenticated Archive reads are owner-scoped with research-global visibility.
- Research Archive displays only persisted results and includes out-of-sample summary, confidence interval and multiple-testing-adjusted significance; it must not label Bonferroni PSR as Deflated Sharpe.
- Paper/testnet and shadow mode pass before any live-capital review.
- Live order submission remains disabled until a human explicitly approves it.
