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
