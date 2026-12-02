# Qoin quantitative research guide

## Research objective
Study whether short-horizon market-force vectors provide incremental predictive value after realistic trading costs. Current coefficients are hypotheses, not learned truths. Current market state should dominate the signal; past observations are used only for causal normalization, smoothing, and context.

## Candidate forces
- Order-flow imbalance (OFI) and trade aggressor flow.
- Bid/ask depth and spread/liquidity stress.
- Volatility and filtered return changes.
- Funding pressure and open-interest changes.
- Liquidation pressure and event intensity.
- Basis and cross-venue divergence when reliable synchronized feeds exist.

## Geometric baseline
Represent each normalized force as a point/vector. Use angular alignment, magnitude, and stability gates; abstain when data quality or spread fails. Derivatives must be computed only after causal smoothing and robust filtering. Curvature/acceleration remains disabled until it demonstrates out-of-sample value. Use regularized pairwise interactions and a top-k/Pareto view for interpretation rather than allowing all noisy features to dominate.

## Learning protocol
Start a fresh adaptive episode at each new position. Partial fills belong to the same episode; closing completes it; a reversal must be a separate close and open lifecycle. Persist all feature observations, configuration versions, weights, decisions, fills, and outcomes. Completed-trade outcomes are offline calibration data only; do not let one trade update production weights immediately.

## Evaluation protocol
Use the same signal code in paper, backtest, and any future live path. Replay events chronologically; split by time with purge and embargo; include realistic fees, spread, slippage, funding, market impact, and +50% cost stress. Compare against no-trade, simple linear/logistic, and buy-and-hold baselines. Report expectancy, profit factor, Sharpe/Sortino, drawdown, time under water, trade counts, regime splits, and bootstrap confidence intervals. Track every tried configuration and apply multiple-testing/deflated-Sharpe corrections.

No profitability claim is valid until this protocol has been executed on unseen chronological data.
## Production walk-forward endpoint

The Axum research API exposes GET /internal/backtest/walk-forward (proxied as GET /api/v1/backtest/walk-forward). It requires a symbol, venue, UTC millisecond range and positive train/test/step day counts. It reads historical_only=true events, sorts them by event timestamp and event ID, and evaluates the selected active algorithm version in chronological train/test windows. The fixed algorithm is not tuned by this endpoint; the training replay is a comparison baseline and does not fit parameters. Each out-of-sample fold starts with a fresh simulator and no inherited position. This limitation is returned in the API response.

Use this endpoint for repeatable fixed-version rolling out-of-sample diagnostics. For adaptive parameter selection, use the separate adaptive evaluation harness, which applies purging/embargo, multiple-testing penalties, baseline comparisons and frozen test weights. Do not confuse the two evaluation modes.

## Replay equity and performance metrics

Historical replay now emits a timestamped mark-to-market equity series (downsampled to at most 2,000 points in the result) and calculates completed-exit win rate, profit factor, expectancy, turnover, average exposure, Sharpe, Sortino and Calmar alongside drawdown. Risk-adjusted ratios use observed event-time intervals rather than assuming every tick is equally spaced; they remain null when the data does not support a stable estimate. Sparse events and stale marks still limit the interpretation of these statistics.

Every backtest response also returns a reproducibility object containing a stable fingerprint of the exact replay event sequence and request scope, algorithm ID/version, signal strategy version, historical-only flag, range, event count and execution assumptions. Store this object with any experiment result.

## MT5 historical backfill

The scheduled MT5 worker imports completed UTC days from FXPesa, HFM, XM and FXTM using the configured bridge accounts and stores normalized observations in the historical-only event collection. It writes an immutable dataset manifest after each import. The worker is opt-in and must be configured with QOIN_MT5_HISTORICAL_BACKFILL_ENABLED=true and QOIN_MT5_BACKFILL_TARGETS=broker:account_id:symbol;... . A provider response reaching the configured tick limit is flagged as potentially truncated; the importer does not claim completeness until provider-side pagination and reconciliation are available.