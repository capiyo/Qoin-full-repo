import { runQoinProviderStatePacedBacktest } from "@qoin/core";
import type { HistoricalBacktestAdapter } from "./types";

export const alpacaHistoricalBacktestAdapter: HistoricalBacktestAdapter = {
  defaultRangeDays: 30,
  defaultWindowMinutes: 5,
  supportsSelection: assetClass => assetClass === "stocks",
  run: input => runQoinProviderStatePacedBacktest("alpaca", {
    symbol: input.instrument,
    from_ms: input.fromMs,
    to_ms: input.toMs,
    max_events: input.maxEvents,
  }),
  sessionRequest: input => ({
    provider: "alpaca",
    request: {
      symbol: input.instrument,
      from_ms: input.fromMs,
      to_ms: input.toMs,
      max_events: input.maxEvents,
    },
  }),
};
