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

Historical replay now emits a timestamped mark-to-market equity series (downsampled to at most 2,000 points in the result) and calculates completed-exit win rate, profit factor, expectancy, turnover, average exposure, Sharpe, Sortino and Calmar alongside drawdown. Risk-adjusted ratios use observed event-time intervals rather than assuming every tick is equally spaced; Sharpe uses a zero risk-free-rate assumption and Sortino uses a zero minimum acceptable return. Ratios remain null when the data does not support a stable estimate. Sparse events and stale marks still limit the interpretation of these statistics.

Every backtest response also returns a reproducibility object containing a stable fingerprint of the exact replay event sequence and request scope, algorithm ID/version, signal strategy version, historical-only flag, range, event count and execution assumptions. Store this object with any experiment result.

## MT5 historical backfill

The scheduled MT5 worker imports completed UTC days from FXPesa, HFM, XM and FXTM using the configured bridge accounts and stores normalized observations in the historical-only event collection. It writes an immutable dataset manifest after each import. The worker is opt-in and must be configured with QOIN_MT5_HISTORICAL_BACKFILL_ENABLED=true and QOIN_MT5_BACKFILL_TARGETS=broker:account_id:symbol;... . The worker recursively splits any overfull time range at millisecond boundaries and creates a daily manifest only after all sub-ranges succeed. The manifest describes observed stored rows; it does not independently reconcile against a broker-side authoritative history count.
## Automated experiment orchestration

Use backend/research/experiment_runner.py to run a deterministic Cartesian matrix of registered algorithm versions and execution-cost scenarios against the same persisted historical dataset. The runner delegates every replay and walk-forward fold to the Rust Axum service; Python only expands the experiment matrix and records responses. Each run ID is derived from canonical JSON of the dataset, algorithm, execution scenario and walk-forward settings. The recorded backtest response includes the Rust replay fingerprint and exact execution assumptions.

Example:

    cd backend
    python -m research.experiment_runner --config research/experiments.example.json --output research/experiment-results.jsonl

Set QOIN_AXUM_INTERNAL_URL to the reachable Axum internal service URL when it is not localhost. Set QOIN_LEDGER_MAINTENANCE_TOKEN to the same protected maintenance token configured on Axum; completed runs are not marked successful unless the Rust service acknowledges MongoDB persistence. Failed experiments are recorded with status=failed and do not hide later matrix runs. Do not commit experiment output files containing account-specific or licensed source data.

Every walk-forward matrix should specify positive purge_ms and embargo_ms durations in its walk_forward object. The example uses one day for each as a conservative starting point; choose gaps that cover the strategy's actual label/holding horizon rather than treating one day as universally sufficient. Step days must be at least test days so OOS folds do not reuse the same boundary events; train and test interval ends are exclusive. The runner sends the total number of matrix configurations to Rust so its fold-level probabilistic Sharpe significance is Bonferroni-adjusted across the tested family.

Each OOS fold is also replayed at 1.5x and 2.0x fee, slippage and market-impact assumptions; observed bid/ask spreads are widened around their midpoint and positive funding-rate outflows are scaled by the same multiplier. These stress runs recompute the execution path and fills; the older per-replay stress summary remains a cost-only estimate and must not be confused with the new execution_stress_replays results.

## Immutable MongoDB research Archive

The Rust service stores completed experiment snapshots in the research_experiments MongoDB collection. Each record contains the experiment ID, immutable SHA-256 fingerprint, owner UID, schema version, full manifest and full result. A unique experiment_id index makes retries idempotent; reusing an ID with a different fingerprint returns HTTP 409 rather than overwriting the historical record. The write route is protected by x-qoin-ledger-maintenance-token. Read access is available through GET /api/v1/research/experiments and requires a valid Qoin sign-in; a user sees their own experiments plus records owned by research-global.

The Qoin Archive renders persisted research records with out-of-sample return, maximum drawdown, fold count, moving-block bootstrap interval, Bonferroni-adjusted probabilistic Sharpe and recomputed 1.5x execution stress. The interactive Backtest panel saves completed walk-forward results to the signed-in user's private Archive; the batch runner can save to a configured owner UID or research-global. The interval and significance score are diagnostics, not a profitability guarantee. The multiple-testing result is explicitly Bonferroni-adjusted PSR, not a Deflated Sharpe Ratio; do not label it DSR.

## Multi-asset portfolio research endpoint

POST /internal/research/portfolio (gateway: POST /api/v1/research/portfolio) accepts the typed PortfolioInput contract from qoin-portfolio-research. Supply instrument contract multipliers, quote currencies, timestamped FX rates, ledger events, marks, equity observations, correlations and explicit risk limits. It returns deterministic ledger valuation, exposures, concentration/correlation risk violations, turnover, holding time, regime metrics, Sharpe, Sortino, Calmar and a run fingerprint. Missing FX conversion, invalid contract metadata or invalid timestamps fail validation rather than being guessed. This endpoint is a portfolio accounting/evaluation service; it does not place orders or infer broker contract specifications.
## Exness public tick-history ingestion

Exness publishes downloadable historical bid/ask tick archives. Import a downloaded CSV or ZIP with:

    cd backend
    python -m research.import_exness_tick_history --input path/to/exness-ticks.zip

For a deployed service reachable through the Drogon gateway, add --gateway-url https://your-qoin-api-host. For direct local Axum access, set QOIN_AXUM_INTERNAL_URL. If the CSV does not contain an instrument column, pass --symbol EURUSD (or the exact Exness instrument name). The importer hashes the source file, preserves source row indices, parses UTC timestamps and bid/ask quotes, submits idempotent batches to the protected Rust import endpoint, and creates an immutable historical-only dataset manifest for each instrument. Configure QOIN_AXUM_INTERNAL_URL and QOIN_LEDGER_MAINTENANCE_TOKEN in the environment.

Exness public tick history is quote data (bid/ask), not a record of actual trade executions or executable quantity. Qoin stores it as historical book/quote observations with no invented size. These records are useful for spread and price-path research, but by themselves they cannot support realistic fill simulation; the result explicitly reports execution_liquidity_available=false. Combine them with actual execution/liquidity observations where available before interpreting P&L.

The Mechanics backtest panel also lists recent immutable dataset manifests for the selected instrument and venue, including observed event counts, invalid rows, largest observed gaps and the explicit source-completeness limitation.

The Mechanics page can also submit the selected replay's fills, marks and equity series to the portfolio research endpoint. Its single-instrument display uses unit-notional accounting (contract multiplier 1.0) to match the current replay engine and uses the instrument's quote currency as base; it does not infer broker contract sizes or FX conversion. The API remains multi-asset and accepts explicit instrument contract multipliers, FX rates, correlations and ledger events for portfolio-wide analysis.

## Live seven-force Rust-engine parity, null and ablation

The authoritative live decision function is `qoin-vector-engine::decide` (seven forces). The older `backend/research/vector_model.py` is a separate six-feature legacy model and must not be used as a live-engine parity reference.

Run the cross-language parity suite first. It compares the Python seven-force reference against the Rust engine on 672 deterministic observations, including BUY, SELL, CLOSE and WAIT cases:

```bash
PYTHONPATH=backend python -m unittest discover -s backend/tests -p "test_live_rust_parity.py" -v
```

Then run the Rust-parity-backed synthetic null and ablation harness. For speed, repeated sweeps use the Python mirror after the Rust parity suite passes; this is not a separate Rust process for every ablation row:

```bash
PYTHONPATH=backend python -m research.live_engine_ablation --seeds 12 --steps 8000 --output backend/research/live_engine_ablation_report.json
```

The report compares full attention, the same seven-force model without attention, OFI-only, seven leave-one-feature-out variants and a random-entry control. It evaluates a null world where returns are independent of the inputs and a positive-control world with a planted linear directional edge. Every strategy is evaluated at 1.0x, 1.5x and 2.0x round-trip costs. The default cost is 14 bps.

These runs validate the research machinery and expose whether attention or individual features help under the stated synthetic assumptions. They are not recorded-market evidence, do not establish a tradable edge, and do not authorize live execution. Real-data replay must still use the causal event pipeline, a frozen configuration and an untouched out-of-sample window.
