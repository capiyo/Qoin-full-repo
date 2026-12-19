# Backtesting implementation decisions

## Repository baseline
- Work starts from live `master` HEAD `ffc09a5fb6c7f3550a9a1e2632793e8b445cef72` (`ffc09a5f`), superseding the earlier task snapshot `a2fbfba0`.
- Preserve Rust/Axum + C++/Drogon + React and MongoDB authority.
- Backtesting is research-only; no broker orders are submitted.
- No build, test, lint, or typecheck commands are run.

## Task 1 — Alpaca historical stream
- Add a provider-owned paginated Alpaca historical stock-bars adapter using server environment credentials.
- Request five-minute bars and timestamp each event at candle close (bar open + five minutes), never at candle open.
- Include 60 minutes of pre-range history for warmup; retain the user's requested range separately in run configuration.
- Classify OHLCV as proxy observations, never fabricated trade-level flow. No aggressor side, bid/ask, depth, or intrabar path is inferred.
- Bound response size, page size, event count, symbol syntax, chronological ordering, supported feed, and closed-bar time.
- Alpaca remains not live-ready; no execution adapter or order path is enabled.
- Known limitation: result output is a research state-paced replay of proxy bars; execution fills/metrics and provider-neutral adapter extraction remain future tasks.

## Task 2 — Alpaca frontend discovery and request shaping

- Register the Alpaca adapter in the web historical-provider resolver.
- Expose a typed shared-core request for the Alpaca symbol/range/event-limit contract.
- Restrict the adapter to the Stocks asset class; do not offer Alpaca as Forex, crypto, or derivatives history.
- Keep transport provider-neutral through the existing `runQoinProviderStatePacedBacktest` function. Provider-specific shaping stays in the Alpaca adapter.
- Session requests retain the same provider ID and request fields as direct runs.

## Task 3 — Alpaca execution replay and result durability

- Replay the exact captured OHLCV event tape against the state-paced decisions from the same provider pass; do not make a second historical-data request.
- Apply the shared simulated execution-cost model (capital, fees, slippage, latency, participation cap, and market impact) and expose its fills/equity summary.
- Persist fills and run metadata through the existing idempotent backtest persistence helpers when the request policy enables persistence; verify persisted fill counts and apply configured retention.
- Bound returned decisions and fill details while retaining total counts and truncation flags.
- Execution remains simulated only; no broker adapter is resolved and no live order is submitted.

## Task 4 — Alpaca autonomous-session execution

- Extend the existing owner-scoped autonomous backtest worker dispatcher to invoke the Alpaca stream handler.
- Retain the existing durable session lease, cancellation, checkpoint, and owner-scope machinery; no parallel Alpaca-specific session lifecycle is introduced.
- Keep provider eligibility derived from the shared historical provider catalogue.
- The worker continues to use the exact request payload saved when the session was created. No live broker calls or account mutations are part of session replay.

## Task 5 — One provider dispatch path

- Consolidate provider-specific request deserialization and handler invocation into `providers::dispatch_backtest_provider`.
- Route both the public provider-neutral backtest endpoint and autonomous session worker through the same dispatch function.
- Keep provider eligibility sourced from the single catalogue; unsupported catalogue entries remain non-executable.
- This removes duplicate provider switches that could otherwise diverge (including missing Alpaca support in session execution).
- No market-engine mathematics, thresholds, risk gates, or live execution paths are changed.

## Task 6 — Capability and session regression coverage

- Update source-level regression expectations to include Alpaca as a historical provider.
- Assert that historical Alpaca access does not require a linked broker account, while its live and live-ready flags remain false.
- Keep unsupported providers excluded from autonomous historical sessions.
- These are source edits only; no test or other verification commands were run.

## Task 7 — Alpaca stream boundary regression cases

- Add source-level tests for malformed symbols, inverted ranges, and ranges that include an unfinished/current five-minute bar.
- These tests exercise validation before credentials or network access are needed.
- No tests were executed, per the explicit no-test-command instruction.

## Task 8 — Repository-state documentation

- Updated `docs/STATE_OF_REPO.md` with the current historical provider capability matrix, Alpaca's proxy-bar limitations, the shared dispatch path, session support, and the no-raw-history-persistence boundary.
- Historical support and live execution readiness are documented as separate capabilities.

## Task 9 — Completion record and final constraints

The following implementation commits were created individually and pushed directly to `master`:

| Task | Commit | Scope |
|---|---|---|
| 1 | `e02c1f64` | Alpaca historical stream |
| 2 | `91257c8e` | Web Stocks adapter and shared request contract |
| 3 | `b909a182` | Simulated execution replay and bounded/idempotent persistence |
| 4 | `bb067cb5` | Alpaca autonomous backtest-session support |
| 5 | `9395152b` | Shared provider dispatch for synchronous and session runs |
| 6 | `157ca6e5` | Provider capability and session eligibility regression coverage |
| 7 | `c89b278f` | Alpaca stream input-boundary regression cases |
| 8 | `e7d35b73` | Repository-state documentation |

The baseline discrepancy is recorded above: work began from live `master` HEAD `ffc09a5f`, not the earlier `a2fbfba0` snapshot. The last confirmed `master` HEAD before this completion-record commit is `e7d35b7303500ba86fe6d0ab0793aa7ac9fe82db`.

Constraints preserved:
- No changes to live-engine mathematics, signal thresholds, or risk gates.
- No raw Alpaca bar archive or historical tick/bar warehouse in MongoDB.
- Bar close timestamps are used; no future candle close is visible at bar open.
- Alpaca OHLCV remains proxy data; no synthetic aggressor side, quotes, depth, or intrabar path.
- No live broker orders are submitted or enabled by backtesting.
- No build, test, lint, or typecheck commands were run. Source-level regression cases were edited but not executed.

## Task 1 — Alpaca market calendar and gaps (checklist revision)
- Added an embedded NYSE holiday and early-close date table covering 2015–2035, with America/New_York daylight-saving conversion, regular-hours filtering, and a no-session range rejection.
- Alpaca requests split-adjusted five-minute bars; the adjustment identifier is included in source metadata used by the dataset digest and the run configuration records `adjustment_mode=split`.
- The table uses annual NYSE holiday dates (New Year's Day, MLK Day, Presidents Day, Good Friday, Memorial Day, Juneteenth from its market-observed start, Independence Day, Labor Day, Thanksgiving, Christmas) and known early closes around Independence Day, Thanksgiving, and Christmas. Calendar test cases are written but not run.
- **Not complete:** a gap-specific reset of the adaptive learner and its 60-minute warm-up after each overnight/weekend/holiday closure has not yet been wired into the shared window runner. The existing large-gap ring clear is not sufficient evidence of learner reset. Checklist item 1 remains unchecked.

- The shared window runner now accepts an optional source gap threshold. When exceeded it clears rolling windows, resets the symbol snapshot and adaptive learner, and starts a fresh 60-minute learning-only interval. Alpaca sets this threshold to 60 minutes; other providers retain their existing behavior.
- The run digest scope and stored source metadata include the restart threshold, and run metrics count warm-up restarts.

## Task 2 — Move Exness history into providers/exness/{mod.rs, config.rs, historical_stream.rs}
- Moved the Exness historical candle stream and state-paced request handler into the provider-owned module; moved provider candle-limit and instrument metadata parsing into `config.rs`.
- Kept Exness account credential resolution and API client operations in `exness_api.rs`; retained a deprecated `/internal/backtest/state-paced/exness-stream` alias to the new handler.
- Parsed the requested asset class into shared asset-class and market-class enums and checked it against the Exness descriptor before requesting history. The provider-reported instrument category must match the request; unsupported classes return a clear error. Run metadata records the parsed request class, not a hard-coded Forex literal.

## Task 3 — Move Binance Spot and COIN-M into provider-owned modules
- Relocated both historical stream implementations and handlers into their provider folders; request contracts, endpoint constants, and bounds live in each `config.rs`.
- Registered provider modules, updated the shared dispatch, and retargeted the old direct routes as deprecated aliases. Removed the old root-level module declarations and source files.
- Updated Alpaca and COIN-M web adapters to use the provider-neutral request function; the Alpaca-specific transport wrapper was removed. Removed the four named provider-specific transport wrappers from `qoinApi.ts`; the shared provider catalogue and `runQoinProviderStatePacedBacktest` are the transport entry points.
- **Not complete:** the inspected Spot handler had no explicit blocked response; its existing cash-spot replay behavior is preserved rather than inventing a new policy message. Checklist item 3 remains unchecked for this missing requirement.

## Task 4 — Shared execution simulator
- Added `backtest_execution.rs` as the provider-neutral simulation entry point and routed Alpaca, Exness, Binance USD-M, Spot, and COIN-M handlers through it. The existing shared replay remains the delegated implementation, preserving next-observation fill causality and the existing partial-fill/participation behavior.
- **Not complete:** this is a compatibility boundary, not the requested extraction of the simulator. Provider execution models sourced from `InstrumentSpec`, universal margin/stop-out handling, equity share/session rules, and persisted per-run model assumptions are not implemented here. The item remains unchecked; no engine math or live risk gates were changed.

## Task 5 — Validation tools
- Added bounded walk-forward fold planning with train/evaluation separation, a reserved hold-out segment, a fold-count cap, and an explicit fresh-versus-carry-state plan flag.
- Added an `InSampleRange` type and a bounded parameter-sweep evaluator whose callback receives only that in-sample range; the hold-out range is never passed to the sweep.
- **Not complete:** no POST route, gateway proxy, engine fold execution, fresh/carry learner orchestration, progress reporting, or persisted full sweep record is wired. Item 5 remains unchecked; the added code is the leakage-safe planning and sweep boundary, not a complete validation runner.

## Task 6 — Metrics and diagnostics
- Added stored execution diagnostics for Sortino/Calmar, average win/loss, expectancy, exposure, turnover, cost share, longest drawdown duration, per-symbol summary, signal counts/frequency, per-window equity and drawdown series, and deterministic seeded block-bootstrap intervals for return, Sharpe, and win rate. The bootstrap uses the existing research-statistics module.
- Calibration bins/Brier score and learned-versus-live relationship agreement are explicitly marked unavailable because the current decision records do not carry calibrated probabilities or a comparable agreement label. Holding time is likewise marked unavailable because fill records do not retain a linked position lifecycle. Per-regime breakdown is empty until regime labels are retained.
- **Not complete:** calibration, holding-time, per-regime and learned/live agreement calculations are not implemented. Item 6 remains unchecked; no inference of missing probabilities or regime labels is fabricated.

## Task 7 — Replay API
- Source inspection found existing owner-scoped run-list and run-detail endpoints, with fill chunks stored separately and read through the run-detail endpoint.
- **Not complete:** the state-paced decision records are returned by the synchronous handler but are not persisted as an owner-scoped replay collection. The current decision type also lacks the required 20-vector state, calibrated buy/sell probabilities, and explicit learned-versus-live contribution fields. Adding replay endpoints before that storage contract exists would return incomplete or fabricated records, so no misleading endpoints were added. Item 7 remains unchecked.

## Task 8 — Frontend results view and controls
- Added a reusable diagnostics panel imported and rendered by `App.tsx`. It displays engine-produced Sortino/Calmar, average win/loss, expectancy, exposure, turnover, cost share, drawdown series, seeded confidence intervals, calibration availability, and a sortable simulated-fill table.
- The existing `BacktestPanel` already obtains provider choices, asset classes, account requirements and limits from the historical provider endpoint, and the existing decision list can open Mechanics for the replay result.
- **Not complete:** walk-forward and parameter-sweep controls/progress are not wired because Task 5 has no execution endpoint; the decision list does not deep-link to one selected decision through replay endpoints; the calibration chart has no bins because the backend cannot yet produce calibrated probabilities. Item 8 remains unchecked.

## Registry-driven provider dispatch correction
- Replaced the provider-ID match statement with a static handler registry. The dispatcher now performs descriptor validation and a single registry lookup; provider-specific request deserialization and handler calls live in registry entries.
- Added a no-network fake-provider registry lookup test.
- Corrected the Alpaca descriptor to advertise the already-implemented historical OHLCV source (one-million-event cap, proxy mode, no linked account requirement). The web UI's provider-status list explicitly keeps Spot non-selectable with its existing explanation that the live CryptoSpot decision profile is pending.

## Task 9 — Tests and operating documentation
- Added source-level tests for NYSE calendar/DST/early-close behavior, overnight/weekend warm-up restarts, walk-forward fold boundaries, in-sample-only sweep callbacks, deterministic seeded bootstrap intervals, zero/one-trade metric handling, and fake-provider handler-registry lookup. Existing replay tests cover partial fills and COIN-M native lot-step behavior.
- Updated repository state, broker-neutral execution, unified backtesting, and state-paced engine decision docs with provider sources, limits, assumptions, missing market microstructure, provider onboarding steps, and the profitability disclaimer.
- **Not complete:** no stop-out test exists because the universal margin/stop-out simulator is not implemented; replay API, calibration metrics, and registry fake-handler integration are only partially represented. Tests were written but not run, per instruction.

## Completion checkpoint
The nine-item checklist was implemented in order on `master`. Items 1–3 are source-complete. Items 4–9 have committed partial implementations and explicit limitations recorded in `docs/BACKTEST_LEDGER.md`; they are not marked complete. No build, test, lint, format, or typecheck commands were run.
