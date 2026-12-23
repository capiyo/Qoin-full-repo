import { runQoinProviderStatePacedBacktest } from "@qoin/core";
import type { HistoricalBacktestAdapter } from "./types";

export const exnessHistoricalBacktestAdapter: HistoricalBacktestAdapter = {
  run: input => runQoinProviderStatePacedBacktest("exness", {
    account_id: input.accountId!, instrument: input.instrument, asset_class: "forex",
    timeframe: input.timeframe ?? "M1", from_ms: input.fromMs, to_ms: input.toMs,
    max_events: input.maxEvents, window_minutes: input.windowMinutes,
  }),
  sessionRequest: input => ({provider:"exness",request:{
    account_id:input.accountId!,instrument:input.instrument,asset_class:"forex",
    timeframe:input.timeframe ?? "M1",from_ms:input.fromMs,to_ms:input.toMs,
    max_events:input.maxEvents,window_minutes:input.windowMinutes,
  }}),
};
