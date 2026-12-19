# Qoin backtesting — six-stage engineering audit

Audit date: 2026-12-02  
Repository: capiyo/Qoin-full-repo  
Authoritative branch: master  
Final audit commit before this document: 065509f83ac2dce519f46c0d2df2d5b3caab834b

This audit follows the six work stages previously agreed for backtesting. It does not recreate existing engines or treat code presence as proof of production readiness.

## 1. Historical data infrastructure

Existing implementation found on master:
- Exness CSV/ZIP bid/ask tick-history importer.
- Source-file SHA-256 and row-index provenance.
- Protected, batched historical import and immutable dataset-manifest creation.
- Historical backfill is limited to explicitly implemented provider-native importers; no retired terminal backfill worker is part of the supported architecture.
- Historical-only data separation and dataset coverage diagnostics.

Change made:
- Exness quote parsing now rejects non-finite bid/ask values, including NaN and infinity.
- Added a regression test containing valid and non-finite rows; it asserts that invalid rows are rejected while the valid quote is retained.

Commits:
- 83664e5729e94b3b72b248433f05eab4aaad53d9
- 065509f83ac2dce519f46c0d2df2d5b3caab834b

External verification still required:
- Actual Exness archives and eligible Exness API credentials are environment inputs; source completeness and broker-side row-count reconciliation cannot be asserted without them.
- Exness quote archives do not contain executable trade quantity. The importer correctly marks execution liquidity unavailable for these records.

## 2. Realistic execution simulation

Existing implementation found on master:
- Rust/Axum remains the authoritative replay engine.
- Causal decision/submission/fill timestamps and event IDs.
- Strictly later executable observations; same-event and same-timestamp fills are rejected.
- Side-correct bid/ask execution, bounded latency, partial fills, participation limits and market impact.
- Explicit fees, slippage and cost-stress scenarios, with assumptions returned in replay output.

Existing tests found:
- Latency and bounded-latency rejection.
- Quadratic market impact and participation.
- Cost stress and funding cashflow stress.
- Causal ordering and stale/out-of-order event cases.

No second Python execution engine was introduced.

## 3. Portfolio backtesting

Existing implementation found on master:
- qoin-portfolio-research typed portfolio ledger and evaluation crate.
- Multi-instrument positions, cash by currency, FX conversion, funding, fees and marks.
- Contract multipliers, instrument/asset-class concentration, gross exposure and correlated-cluster limits.
- Equity, drawdown, turnover, holding-time, Sharpe, Sortino, Calmar and regime reporting.
- Deterministic run fingerprint and chronological walk-forward window primitives.
- Authenticated research endpoint integration documented in backend/research/QOIN_RESEARCH_GUIDE.md.

Known model limitations:
- Supplied correlations are pairwise checks, not a full covariance/VaR model.
- The metric implementation documents its sampling/annualization assumptions.
- Missing instrument marks may fall back to average entry price; this is not an executable quote.
- Contract metadata and FX observations must be supplied; they are never inferred.

## 4. Adaptive research and optimization

Existing implementation found on master:
- V2 adaptive relationship shadow model with persisted snapshots and restart recovery.
- Delayed/matured outcome labels based on later observed market events.
- Warm-up/stability controls, drift rollback and configurable influence gates.
- Separate adaptive evaluation harness with purging/embargo, multiple-testing penalties, baseline comparisons and frozen test weights.
- Research-only separation: adaptive shadow learning does not independently authorize V1 decisions or orders.

Operational rule:
- Learned influence remains disabled by default and must not be enabled without the validation and risk gates.

## 5. Automated tests

Existing tests found on master:
- Python research suite: replay, Exness import, experiment runner and Rust API client tests.
- Rust replay tests for causality, latency, partial fills, impact, stress and metrics.
- Portfolio crate tests for multi-asset valuation, FX requirements, risk limits, chronological windows and reproducible fingerprints.
- Research ablation workflow for null-world and positive-control runs.

Change made:
- Added a non-finite Exness quote regression test in commit 065509f83ac2dce519f46c0d2df2d5b3caab834b.

Verification boundary:
- The GitHub Actions research-ablation workflow passed on commit 0de29d0c37f43c1ae57954cfef1228b55acb48fb.
- That historical green run is not evidence that the new regression test or final audit commit has passed.

## 6. CI and release verification

Change made:
- Made the M-Pesa callback extractor type crate-visible so the Axum route registry can legally register its callback handlers.
- Commit: f5b3e3002c81abbcd262dd5e1e2e52d23b9e151f.

Observed CI evidence:
- The latest visible broad workflow runs before this audit were on b0a2f7a5791375a94b8628cda513afee4098463f, not the current master head.
- That run reported a Rust compile error because CallbackAuth was private; the visibility issue is corrected on master.
- The same older run also reported unrelated C++ Drogon and web/mobile TypeScript failures. Those are outside the backtesting code path and were not silently changed here.
- The master head after the code changes is 065509f83ac2dce519f46c0d2df2d5b3caab834b. No successful exact-head CI run is available in the audit evidence.

Execution limitation:
- The repository could not be cloned in this execution environment because outbound DNS/network access to GitHub was unavailable.
- GitHub repository file reads and commits were available, but this connection did not provide a way to dispatch a new workflow against the final commit.
- Therefore no local Rust, C++, or Python test run is claimed for the final commit.

## Final assessment

The six backtesting work areas are represented in the authoritative master source tree. Two concrete hardening changes were committed directly to master: finite-value validation for Exness quotes and the Axum callback visibility compile fix. The Exness regression test was added.

The remaining acceptance gate is exact-head execution of the Rust and Python research suites, followed by current-head CI. Real historical-data completeness additionally requires the actual provider archives/accounts. Backtesting remains research/paper-only and does not establish profitability or authorize live trading.
