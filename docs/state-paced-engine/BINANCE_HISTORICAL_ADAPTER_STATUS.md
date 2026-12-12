# Binance historical backtest adapter status

**Updated:** 2026-12-12  
**Development branch:** `master`

This note distinguishes market-data ingestion from execution-model fidelity. A registered endpoint is not evidence that the instrument's contract accounting is complete.

## Shared decision path

Binance historical streams are read once on demand in bounded pages and passed through the same Qoin state-paced decision engine. A bounded in-memory event tape is captured during that pass and reused by simulated execution, so the fill simulator sees exactly the observations that produced the decisions without a second provider fetch. Raw provider events are not written to MongoDB. Only compact backtest-run metadata and bounded results are retained.

All historical routes are read-only with respect to brokers. They do not submit live orders.

## Current support

| Binance market | Historical observations | Execution accounting | Status |
|---|---|---|---|
| Spot | Spot aggregate trades from `api.binance.com/api/v3/aggTrades`. No funding, mark-index, open-interest or liquidation series is claimed. | Fully funded, long-only cash simulation in base-asset quantity and quote-currency capital. No leverage or shorting. | **Enabled as a cash-spot research backtest.** |
| USD-M futures | USD-M aggregate trades, funding observations, mark-price klines and open-interest observations where the exchange retains them. Historical open interest is limited to the recent retention window. | The shared simulator supports signed long/short positions using a 1x cash-equivalent model. It does not model futures leverage, maintenance margin, liquidation, contract-specific collateral or exchange funding settlement details. | **Enabled only as a simplified 1x long/short research proxy; not a full futures margin or liquidation P&L model.** |
| COIN-M futures | A bounded DAPI aggregate-trade/funding/mark-price ingestion implementation exists. | COIN-M is inverse: contract counts, fixed quote face value, reciprocal-price P&L, and base-asset fees/funding settlement must be handled. The current shared cash simulator does not do that. | **Backtest endpoint deliberately returns HTTP 501 until inverse-contract execution accounting is integrated and tested.** |

## Inverse settlement primitive

The `qoin-derivatives` crate now exposes a pure inverse-futures cash-flow function with unit tests for long/short P&L direction, base-asset fees, funding settlement and invalid inputs. This is a math primitive only; it is not yet wired into the backtest fill/equity engine and does not by itself enable COIN-M backtests.

## Cross-asset work still required

- Implement a contract-aware execution model for linear USD-M futures, including long/short positions, contract quantity, margin, funding and liquidation assumptions.
- Integrate inverse COIN-M settlement into the same execution engine, using verified `exchangeInfo` contract metadata (face value, margin asset, tick/step size and contract type) rather than guessed multipliers.
- Add provider adapters for equities, listed futures, options and broader FX history. MT5/Exness availability remains account-, symbol- and entitlement-specific.
- Validate data licensing, historical coverage, event semantics and regional/commercial rights before production use.

A market-data adapter being available must never be presented as proof that all execution mechanics for that asset class are modeled.
