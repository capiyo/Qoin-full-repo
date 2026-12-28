# Acceptance gates

- Python reference tests pass.
- Rust `cargo test` and `cargo clippy --all-targets -- -D warnings` pass on a pinned toolchain.
- Drogon CMake configure/build passes on a supported host.
- MongoDB integration tests cover event idempotency, persistence failures, restart replay, and concurrent events.
- Poke and Live decision parity is tested with identical starting states and recorded inputs; Poke uses simulated execution only and must not share mutable learner state with Live.
- Poke outcomes are scored only after their actual outcomes mature; no future leakage or replay-only edge validation is allowed. Internal deterministic replay retains fees, spread, slippage, funding, +50% cost stress, chronological splits with purge/embargo gaps, bootstrap uncertainty and reproducible event/config fingerprints for debugging and parity only.
- Research experiment persistence is idempotent in MongoDB; conflicting fingerprints return 409, unauthenticated writes return 401, and authenticated Archive reads are owner-scoped with research-global visibility.
- Research Archive displays only persisted results and includes out-of-sample summary, confidence interval and multiple-testing-adjusted significance; it must not label Bonferroni PSR as Deflated Sharpe.
- Paper/testnet and shadow mode pass before any live-capital review.
- Live order submission remains disabled until a human explicitly approves it.
