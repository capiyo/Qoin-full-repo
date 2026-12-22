import { runQoinProviderStatePacedBacktest } from "@qoin/core";
import type { HistoricalBacktestAdapter } from "./types";

/**
 * Binance COIN-M is inverse and settles P&L, fees and funding in its verified
 * margin coin. The backend derives the contract face value and settlement
 * asset from Binance exchange metadata; this adapter never guesses either.
 */
export const binanceCoinMHistoricalBacktestAdapter: HistoricalBacktestAdapter = {
  defaultRangeDays: 1,
  defaultWindowMinutes: 5,
  supportsSelection: (assetClass, rawAssetClass, contractType) =>
    assetClass === "derivatives" && contractType?.toUpperCase() === "PERPETUAL" &&
    !/indices|commodit|stock|equity|forex|foreign exchange|^fx$/i.test(rawAssetClass),
  run: input => runQoinProviderStatePacedBacktest("binance_coinm", {
    symbol: input.instrument,
    from_ms: input.fromMs,
    to_ms: input.toMs,
    max_events: input.maxEvents,
    window_minutes: input.windowMinutes,
  }),
  sessionRequest: input => ({
    provider: "binance_coinm",
    request: {
      symbol: input.instrument,
      from_ms: input.fromMs,
      to_ms: input.toMs,
      max_events: input.maxEvents,
      window_minutes: input.windowMinutes,
    },
  }),
};
