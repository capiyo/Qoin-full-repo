# Qoin derivatives research suite

Status: deterministic V1 research primitives, not a dealer pricing system, valuation control, clearing member, or execution service. All outputs are model estimates and must carry input provenance and model/version metadata in the calling application.

## V1 scope

- Listed and OTC product taxonomy: spot-underlying references, forwards, futures, vanilla European options, and fixed-for-floating interest-rate swaps.
- Black–Scholes–Merton European call/put price and first-/second-order Greeks (delta, gamma, vega, theta, rho); carry-adjusted forward/futures fair value; fixed-leg vs par-reset floating-leg swap NPV.
- Strict finite/range validation and explicit contract multiplier. Volatility and rates are decimals (0.20 = 20%; 0.05 = 5%); vega/rho are per one percentage point; theta is per calendar day.
- Unit tests cover reference call/put prices, put-call parity, finite-difference validation of call and put delta/gamma/vega/theta/rho, contract-multiplier scaling, invalid/expired/non-finite options, forward/futures carry and storage cost, negative-rate swap valuation, par swap NPV, invalid curves and period bounds.

## V1 boundaries and required next stages

The first implementation intentionally does not pretend to price every derivative. American/Bermudan exercise, discrete dividends, stochastic/local volatility, volatility-surface calibration, SABR/Heston, yield-curve bootstrapping, collateral/discounting, cross-currency basis, convexity adjustments, XVA, credit valuation, funding, market impact, exchange margin, clearing, lifecycle events, corporate actions, and collateral haircuts remain later work.

Before using outputs for decisions, add independent reference-price tests, market-data freshness and provenance, curve/surface versioning, calendars/day-count conventions, contract-specific settlement/expiry rules, independent valuation, stress scenarios, and walk-forward backtests. Do not infer a tradable edge from model price vs market price without executable quotes, fees, spread, liquidity, and out-of-sample validation.

## Risk and safety

- Research/paper-only. No broker adapter, order endpoint, wallet, custody, or exchange credential is introduced by this crate.
- Missing, stale, non-finite or inconsistent market inputs must result in an error/abstention, never a fabricated price.
- Options can have nonlinear/gap risk; short-option exposure can be theoretically unbounded. Report scenario loss and margin separately from Greeks.
- A model price is not a quote, a fair-value opinion is not an executable price, and Greeks are local sensitivities rather than worst-case risk.

## Authenticated API integration

The web instrument backtest page includes a Derivatives Research panel for European calls/puts, forwards, futures and interest-rate swaps. Spot can be seeded from the currently observed instrument price but remains an editable model input. The Axum backend exposes `POST /internal/derivatives/price`; the Drogon gateway exposes `POST /api/v1/derivatives/price` and forwards only the caller's session. Requests are authenticated through the Qoin identity verifier and accept a tagged `instrument_type` of `option`, `forward`, `future` or `interest_rate_swap`. Unit tests exercise all four request types and validation failures. The Axum-Drogon integration smoke test verifies unauthenticated rejection and end-to-end option/Greeks, forward, future and interest-rate-swap responses, plus invalid-input rejection. The endpoint returns the model version, instrument classification and calculated result. It is a research-pricing endpoint only: `execution_authorized` is always false. It does not persist valuations, fetch a live option surface or submit an order.
