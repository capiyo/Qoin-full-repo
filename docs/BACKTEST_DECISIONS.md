# Backtest decision, replay, and validation records

## Persisted decision records

Historical provider runs persist bounded decision chunks in the backtest_fills collection, partitioned by owner_uid, run_id, and negative chunk_index values with record_type: decision_chunk. Fill chunks use non-negative indexes. Chunk writes are insert-once and verify that retries contain identical payloads.

A decision record stores the engine-emitted adaptive Mechanics payload in adaptive_mechanics/vector_state, including discovered feature names and values, availability, attention, learned relationship matrix, attended features, directional contributions, score, action, and engine warm-up status. interaction_state retains attention/relationship/attended feature output. learned_live_contribution retains the weighted learned and live feature inputs emitted by the adaptive evaluator. The original adaptive score and action thresholds are unchanged.

The current adaptive evaluator does not emit calibrated buy/sell probabilities, a sized position, or a fixed 20-element geometry record with per-element position/direction/magnitude/weight/spacing/connections. Those values remain absent (None) rather than being inferred from score or feature coordinates. The historical decision record includes fields for probabilities and size so a future engine output can populate them without changing replay consumers.

## Realized next-window labels

After the state-paced decision pass, each of the five historical provider handlers annotates decisions from the immediately following half-open window [window_end_ms, window_end_ms + window_ms). The label uses the first and last valid positive-size trade prices in that window and is up, down, or flat; no label is emitted if there are fewer than two distinct trade timestamps. It is added after the decision and never changes engine state, score, action, or threshold. Raw market events remain in memory only and are not persisted.

## Diagnostics

Calibration bins and the two-class Brier score consume only stored buy/sell probabilities paired with the realized next-window direction. They do not convert scores to probabilities. Flat labels and invalid/missing probability pairs are excluded. Current provider runs therefore report calibration unavailable until the engine supplies calibrated probabilities.

Sortino uses zero-target annualized arithmetic excess drift divided by annualized downside deviation. Calmar uses geometric annualized return divided by maximum peak-to-trough drawdown. Both return unavailable when their denominators are zero. FIFO holding time uses matched entry/exit quantities and excludes unmatched open lots. Volatility regimes are in-run feature-value terciles, not external labels.

## Replay API

The Axum API and Drogon gateway expose owner-scoped run summary, equity, trades, decision-range, and single-decision reads. Each endpoint first binds the run to the authenticated owner. Replay reads return derived run metrics, simulated fills, or persisted decisions; they do not return raw market events or future windows. Equity uses a timestamp/index cursor; trades and decisions use timestamp/record-ID cursors.

## Execution and walk-forward implementation boundary

The Decimal execution simulator contains explicit fee, spread, slippage, latency, participation, tick/lot, minimum-notional, leverage, maintenance-margin, stop-out, calendar/session and account-currency assumptions. It has source tests for margin rejection, stop-out, latency and lot/tick constraints. It is not yet called by the five provider handlers; provider handlers still use the established replay engine and persist their currently modeled scalar assumptions in the run config. No provider execution model or simulator output is claimed to be integrated.

Walk-forward planning, in-sample-only parameter sweep, fold event slicing, progress callbacks, serialized adaptive learner checkpoints, per-fold aggregation, and owner-scoped persistence primitives exist. They are not yet wired into a provider-backed POST /internal/backtest/walk-forward handler, a real fold replay, a hold-out run, or backtest-session progress. The UI displays server-provided fold/sweep results when present but does not submit those jobs yet.

No build, test, lint, format, or typecheck commands were run for this work. Tests are source code only and were not executed. Live order submission remains disabled.
