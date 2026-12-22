import { runQoinProviderStatePacedBacktest } from "@qoin/core";
import type { HistoricalBacktestAdapter } from "./types";

export const binanceUsdMHistoricalBacktestAdapter: HistoricalBacktestAdapter = {
  defaultRangeDays: 1,
  defaultWindowMinutes: 5,
  supportsSelection: (_assetClass, rawAssetClass, contractType) => contractType?.toUpperCase() === "PERPETUAL" && !/indices|commodit|stock|equity|forex|foreign exchange|^fx$/i.test(rawAssetClass),
  run: input => runQoinProviderStatePacedBacktest("binance_usdm", {
    symbol: input.instrument, from_ms: input.fromMs, to_ms: input.toMs,
    max_events: input.maxEvents, window_minutes: input.windowMinutes,
  }),
  sessionRequest: input => ({provider:"binance_usdm",request:{
    symbol:input.instrument,from_ms:input.fromMs,to_ms:input.toMs,
    max_events:input.maxEvents,window_minutes:input.windowMinutes,
  }}),
};
