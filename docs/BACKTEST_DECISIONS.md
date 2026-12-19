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

The Decimal execution simulator contains explicit fee, spread, slippage, latency, participation, tick/lot, minimum-notional, leverage, maintenance-margin, stop-out, calendar/session and account-currency assumptions. Its inverse contract model computes notional as contracts × quote face value ÷ mark price, and inverse PnL as contracts × quote face value × (1 / entry − 1 / exit) for a long (the sign is reversed for a short). For Binance COIN-M, `settlement_currency` and `account_currency` must both be the margin coin (for example BTC), `price_currency_to_account_rate` is one when the run is denominated in that same coin, and margin, fees, PnL and equity therefore remain coin-denominated. It must never be routed through the linear quantity × price model or converted to quote-currency equity without an observed conversion rate.

Provider-specific regression fixtures have been added for Alpaca equity, Exness FX lots, Binance USD-M linear contracts, Binance Spot and Binance COIN-M inverse contracts. Each fixture asserts a known fill price/quantity, taker fee and forced stop-out using the shared Decimal simulator. These are simulator-profile tests; they do not prove that a provider HTTP replay handler invokes the simulator.

Provider handler integration is in progress in the requested order. Alpaca now constructs an equity InstrumentSpec and calls `replay_with_decimal_provider_execution`, which routes the engine's BUY/SELL/CLOSE decisions into `simulate_provider_execution`, applies the NYSE regular-session calendar, enforces long-only position closes (an oversized sell cannot reverse into a short), and persists the USD instrument and Decimal assumptions in the run configuration. Alpaca bars contain no bid/ask, so the execution spread assumption is explicitly zero rather than inferred; requested slippage and market-impact basis points are combined into the simulator's adverse slippage term. The current Alpaca fee is the request's configured fee assumption (default 10 bps), not an asserted Alpaca commission schedule. Alpaca's Decimal migration therefore still needs a provider-specific verified fee model and adapter-level regression test.

All five historical handlers now call `replay_with_decimal_provider_execution`. Exness uses the provider's verified contract size, point digits, minimum lot and lot step; Binance USD-M uses its canonical perpetual spec, tick and quantity step; Binance Spot fetches `exchangeInfo` filters for price tick, lot step, minimum quantity and minimum notional; Binance COIN-M uses the verified inverse face value, margin asset, tick and contract step. Each run persists its InstrumentSpec and Decimal execution assumptions. Exness derives a median spread from its observed candle bid/ask closes; historical trade/candle streams without bid/ask use an explicit zero spread rather than a fabricated quote; configured fee basis points remain simulation assumptions, not verified account commission schedules. Exness and Binance derivative routes use conservative 1x leverage, documented maintenance and stop-out assumptions because account-specific leverage tiers are not supplied by the public historical endpoints. COIN-M now routes through the shared inverse Decimal model: contracts × quote face value ÷ mark price for notional, and contracts × quote face value × (1 / entry − 1 / exit) for long PnL, with margin, fees, PnL and equity denominated in the settlement coin. Provider-module regression fixtures now exist for all five provider specs, but they call the shared simulator directly and do not invoke the HTTP handlers. Item 4 remains unchecked until handler-path regression tests run through each provider route and provider fee/margin assumptions are supported by verified provider metadata.

## Walk-forward, hold-out, and sweep

The owner-authenticated POST /internal/backtest/walk-forward route builds chronological training/evaluation folds from the requested provider range. Fresh-state mode calls the provider replay over each fold's train-start through evaluation-end range and derives metrics only from the fold's evaluation interval. Carry-state mode uses one continuous provider replay and slices evaluation metrics by fold to preserve chronological learner state. A separate out-of-sample hold-out replay is run after the in-sample folds. Fold and hold-out metrics, progress, and serialized adaptive checkpoints are persisted in owner-scoped MongoDB job records. The Drogon gateway exposes POST/GET proxies for walk-forward and progress.

The parameter-sweep endpoint executes bounded provider-backed fee-sensitivity trials over the in-sample range, persists the full trial result and progress in owner-scoped MongoDB, and labels the result in-sample-only. It does not read hold-out data. This is a fee-sensitivity sweep only: signal thresholds and engine decision parameters are fixed, and the sweep does not vary strategy parameters.

## Replay API and results UI

Owner-scoped run summary, equity, trade, decision-range, and single-decision endpoints are registered in Axum. Equity uses a timestamp/index cursor; trades and decisions use timestamp/record-ID cursors. Drogon proxies the routes and forwards cursor/limit query parameters. Reads return derived run metrics, fills, or persisted decisions only, never raw market events or future windows.

The results panel renders the pressure-share reliability chart and Brier score with an explicit uncalibrated pressure-share label. Walk-forward rows distinguish in-sample training from out-of-sample evaluation; parameter-sweep results are labeled in-sample-only. The UI consumes backend results and does not recompute engine output. The browser UI's fill sorting, sort-direction toggle, selected-decision callback, walk-forward range validation, and fee-sensitivity input validation are extracted into `backtestUiModel.mjs`; Node built-in interaction-behavior tests cover those paths without adding a test framework dependency. Mounted React component tests now render `BacktestDiagnosticsPanel` and `BacktestWalkForwardControls` with React Test Renderer, exercise fill sorting and decision navigation, update walk-forward settings, and invoke both fee-sweep and walk-forward actions. The mounted tests are included in the broker integration workflow.

Mongo replay, walk-forward and fee-sensitivity sweep persistence remains on the existing concrete MongoDB Collection helpers; this work deliberately does not refactor the persistence layer to introduce a fake database/repository abstraction. Persistence coverage is through the existing owner/run/kind query-helper and persisted-chunk metric helper tests, plus the MongoDB-backed integration runs in `.github/workflows/broker-integration-verification.yml`. Integration runs exercise actual MongoDB writes and owner-scoped reads; source-only helper tests are not represented as a fake database. The sweep is a fee-sensitivity sweep only: it changes execution fee basis points and does not sweep strategy thresholds or engine parameters.

No build, test, lint, format, or typecheck commands were run for this work. Source tests are present but were not executed. Live order submission remains disabled.


## Live Mechanics decision identity

The authenticated live algorithm-decision endpoint now reads the same owner-scoped `state_paced_decisions` record written by the scanner worker. It returns that record's immutable `decision_id`; callers may pass `decision_id` to pin a read to the exact scanner decision instead of silently switching to a newer window. The owner filter prevents a Mechanics read from selecting another user's decision for the same symbol. The endpoint does not re-evaluate the vector or alter engine output.


## Owner-scoped execution attempts

The authenticated `GET /api/v1/me/algorithm-decision/executions?decision_id=...` endpoint reads the execution-attempt array attached to the exact owner-scoped state-paced decision. Its response is an explicit allowlist: account, provider, status/skip reason, client and broker order IDs, fill price/quantity, fees/currency, realized PnL, and dispatch/acknowledgement/fill/update timestamps. Credentials, owner identity, raw request payloads, and broker credential documents are not serialized. The Drogon gateway forwards the authenticated request to the Axum endpoint. A projection unit test asserts that credential-like fields are absent.


## Mechanics execution outcome display

Web and native Mechanics now fetch the owner-scoped execution attempts for the selected live `decision_id` and render the provider/account, skip reason or order status, fill, fees, and realized PnL as returned. They do not derive or alter the decision/vector. Shared pure display helpers cover live attempt and replay execution payload formatting, with tests for fill/fee/PnL and skip rendering; the Axum projection test verifies owner/decision filtering and credential-field exclusion.

Historical Mechanics renders the simulated execution object supplied on its replay decision payload and does not fall back to live execution attempts. The existing event-time `QoinReplayFrame` feed currently contains the mechanics decision and equity but does not itself populate a simulated-fill object; until the selected backtest decision is hydrated from the persisted replay decision/trade endpoints, that panel explicitly reports that no simulated fill was recorded rather than inventing one. This replay hydration remains outstanding.


## Mechanics decision identity and execution visibility — completion update

The shared state-paced decision record is the canonical market-engine output. It is not owner-owned: the scanner evaluates the same `state_paced_decisions` records for each owner's eligible broker accounts. The previous owner filter on the scanner read/update path did not match the persisted `DecisionRecord` schema (which has no `owner_uid`). The scanner now selects the shared records and appends each owner's execution attempt to that same record by `decision_id`. Live Mechanics reads that same shared record, pinned by symbol, venue, strategy key, current model version, and optional exact `decision_id`; the response exposes `decision_id`. This makes the displayed vector trace and the worker's traded vector the same persisted record.

The execution-attempt API retrieves the shared decision by exact ID, then returns only attempts whose embedded `owner_uid` matches the authenticated caller. Its output remains an allowlist of account/provider, status or skip reason, client/broker order IDs, fill price/quantity, fees/currency, realized PnL, and timestamps. It never serializes credential fields. The Axum gateway route and Drogon authenticated proxy are in place. Rust tests cover exact decision lookup, owner filtering, and credential exclusion.

Live web and native Mechanics show the decision action beside the owner-scoped execution result. Backtest Mechanics now associates the replay API's simulated fills to each decision by the exact `decision_event_id` / `SimulatedFill.decision_id`; it displays the fill side, quantity, price, fee, and realized PnL from the returned fill records without recalculating any engine or execution values. Shared display helpers have live, skip, and replay fill-association tests, and the frontend CI test script includes them.

GitHub Actions exposed and code fixes were applied for a malformed scanner test fixture string, an Exness module doc-comment placement, a web timeout ref type, a stale walk-forward variable reference, and an unused React test import. The remaining external production smoke failure on the last checked run was the configured Render gateway returning HTTP 502 for the full 30-attempt health wait; the diagnostic alternate hostname returned 404. The Android Gradle baseline check also failed because the generated project did not match the workflow's pinned Gradle/AGP/Kotlin assertions. These are not represented as passing and require fresh CI results after the current commits.


The live Mechanics endpoint's default lookup now first selects the newest decision record containing an execution attempt for the authenticated owner and requested symbol/venue, ordered by the scanner-written execution update timestamp. Only when that owner has no attempt for the instrument does it fall back to the latest engine decision. Supplying `decision_id` always pins the exact shared record. This prevents the UI from showing a newer, untraded window while the scanner's previous decision is the one that actually produced the order/skip.


The replay display now carries the decision action alongside its exact-ID fill association. Zero realized PnL on an opening fill is suppressed; a CLOSE or explicitly closed/liquidated live attempt may display a breakeven zero. This remains a presentation rule over the replay/broker response fields; no PnL is calculated in the client. Regression cases cover opening zero-PnL suppression and closed breakeven display.


CI follow-up: the latest completed Rust workspace job on the feature commits failed only at the repository's existing `Check state-paced formatting` step, with rustfmt diffs in `backend/rust-axum/src/state_paced_backtest.rs` at lines 1043, 1124, 1278, 1298, 1311, 1329, 1336, 1366, 1401, 1454, 1563, 1571, and 2692–2846. Compilation, Clippy, and tests were skipped by the workflow after that formatting failure. This file is outside the Mechanics execution change; it remains an outstanding repository formatting failure, not a passing check. The current feature-commit Rust/frontend workflow runs were still queued at the time of this note.


Per-owner latest-decision selection now sorts on a dedicated `owner_execution_updated_at_ms.<owner_uid>` field written with each attempt. This avoids one owner's newer attempt timestamp causing another owner's Mechanics view to select the wrong decision from the shared record. Embedded attempt retention was raised to 200 entries per decision to preserve multi-account visibility while remaining bounded.


Owner-specific recency field keys are hex-encoded from the authenticated owner UID before use as MongoDB dotted update paths; the raw UID is not embedded in the field name.


The Mechanics decision label normalizes close variants such as `CLOSE_HARD_RISK` to the requested `CLOSE` label while preserving the source action and execution record unchanged.


Live web and mobile Mechanics refresh the selected decision's owner-scoped execution attempts every five seconds while the screen is open, so order acknowledgements, fills, and realized PnL that arrive after the initial decision load become visible without changing the engine decision.
