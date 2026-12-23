import { runQoinProviderStatePacedBacktest } from "@qoin/core";
import type { HistoricalBacktestAdapter } from "./types";

/** Cash-spot replay uses Binance aggregate trades and never permits short or margin fills. */
export const binanceSpotHistoricalBacktestAdapter: HistoricalBacktestAdapter = {
  defaultRangeDays: 1,
  defaultWindowMinutes: 5,
  supportsSelection: assetClass => assetClass === "crypto_spot",
  run: input => runQoinProviderStatePacedBacktest("binance_spot", {
    symbol: input.instrument,
    from_ms: input.fromMs,
    to_ms: input.toMs,
    max_events: input.maxEvents,
    window_minutes: input.windowMinutes,
  }),
  sessionRequest: input => ({
    provider: "binance_spot",
    request: {
      symbol: input.instrument,
      from_ms: input.fromMs,
      to_ms: input.toMs,
      max_events: input.maxEvents,
      window_minutes: input.windowMinutes,
    },
  }),
};
