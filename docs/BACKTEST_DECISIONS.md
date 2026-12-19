# Backtest decision, replay, and validation records

## Persisted decision records

Historical provider runs persist bounded decision chunks in the backtest_fills collection, partitioned by owner_uid, run_id, and negative chunk_index values with record_type: decision_chunk. Fill chunks use non-negative indexes. Chunk writes are insert-once and verify that retries contain identical payloads.

A decision record stores the exact engine-emitted variable set in vector_state. The record contains variable_count and a variables array pairing each engine feature name with its emitted value, availability, attended value, and directional contribution when those arrays are present; the original engine payload is retained alongside the normalized list. The count is the actual schema length, not a padded target. The provider/instrument adaptive schema is dynamic and can contain fewer than 20 variables; no synthetic variables are added. The baseline six-feature vector names are order_flow_imbalance, funding_pressure, liquidity_stress, volatility_shock, event_intensity, and liquidation_pressure. Provider-adaptive feature names are persisted verbatim from the adaptive engine output. interaction_state retains attention/relationship/attended feature output. learned_live_contribution retains the weighted learned and live feature inputs emitted by the adaptive evaluator. The original adaptive score and action thresholds are unchanged.

The state-paced rolling window ring emits unsigned buy_pressure and sell_pressure counts. Each decision record persists those raw counts (aggregated over valid retained windows) and fills the legacy buy_probability/sell_probability fields with the normalized pressure shares: buy_pressure / (buy_pressure + sell_pressure) and its complement. When both counts are zero, both shares are 0.5. These values are explicitly **uncalibrated pressure-share scores, not probabilities**; the field names are retained for replay schema compatibility only. They must not be interpreted as calibrated confidence, and no engine score or feature value is converted into a probability. Position size remains absent unless emitted by the execution target.

## Realized next-window labels

After the state-paced decision pass, each of the five historical provider handlers annotates decisions from the immediately following half-open window [window_end_ms, window_end_ms + window_ms). The label uses the first and last valid positive-size trade prices in that window and is up, down, or flat; no label is emitted if there are fewer than two distinct trade timestamps. It is added after the decision and never changes engine state, score, action, or threshold. Raw market events remain in memory only and are not persisted.

## Diagnostics

Calibration reliability bins and the two-class Brier score consume the stored uncalibrated pressure-share score paired with the realized next-window direction. They measure empirical reliability of this score, not calibrated model probability. Flat labels and invalid/missing pressure-share pairs are excluded. Results must retain the uncalibrated-score label in API and UI.

Sortino uses zero-target annualized arithmetic excess drift divided by annualized downside deviation. Calmar uses geometric annualized return divided by maximum peak-to-trough drawdown. Both return unavailable when their denominators are zero. FIFO holding time uses matched entry/exit quantities and excludes unmatched open lots. Volatility regimes are in-run feature-value terciles, not external labels.

## Replay API

The Axum API and Drogon gateway expose owner-scoped run summary, equity, trades, decision-range, and single-decision reads. Each endpoint first binds the run to the authenticated owner. Replay reads return derived run metrics, simulated fills, or persisted decisions; they do not return raw market events or future windows. Equity uses a timestamp/index cursor; trades and decisions use timestamp/record-ID cursors.

## Execution and walk-forward implementation boundary

The Decimal execution simulator contains explicit fee, spread, slippage, latency, participation, tick/lot, minimum-notional, leverage, maintenance-margin, stop-out, calendar/session and account-currency assumptions. It has source tests for margin rejection, stop-out, latency and lot constraints. It is still not called by all five provider replay handlers; Exness, Binance USD-M, Binance Spot and Alpaca still call legacy replay wrappers, while COIN-M has no integrated Decimal execution path. Provider-specific terms are not yet mapped into the shared Decimal simulator. This is the remaining Item 4 blocker; no integration is claimed.

## Walk-forward, hold-out, and sweep

The owner-authenticated POST /internal/backtest/walk-forward route builds chronological training/evaluation folds from the requested provider range. Fresh-state mode calls the provider replay over each fold's train-start through evaluation-end range and derives metrics only from the fold's evaluation interval. Carry-state mode uses one continuous provider replay and slices evaluation metrics by fold to preserve chronological learner state. A separate out-of-sample hold-out replay is run after the in-sample folds. Fold and hold-out metrics, progress, and serialized adaptive checkpoints are persisted in owner-scoped MongoDB job records. The Drogon gateway exposes POST/GET proxies for walk-forward and progress.

The parameter-sweep endpoint executes bounded provider-backed fee-sensitivity trials over the in-sample range, persists the full trial result and progress in owner-scoped MongoDB, and labels the result in-sample-only. It does not read hold-out data. It is a fee-sensitivity sweep, not a full strategy-threshold/engine-parameter sweep.

## Replay API and results UI

Owner-scoped run summary, equity, trade, decision-range, and single-decision endpoints are registered in Axum. Equity uses a timestamp/index cursor; trades and decisions use timestamp/record-ID cursors. Drogon proxies the routes and forwards cursor/limit query parameters. Reads return derived run metrics, fills, or persisted decisions only, never raw market events or future windows.

The results panel renders the pressure-share reliability chart and Brier score with an explicit uncalibrated pressure-share label. Walk-forward rows distinguish in-sample training from out-of-sample evaluation; parameter-sweep results are labeled in-sample-only. The UI consumes backend results and does not recompute engine output.

No build, test, lint, format, or typecheck commands were run for this work. Source tests are present but were not executed. Live order submission remains disabled.
