import type { QoinHistoricalBacktestProvider, QoinStatePacedBacktestResult, QoinStatePacedExecutionSummary } from "@qoin/core";

export type HistoricalBacktestAssetClass = "forex" | "derivatives" | "stocks" | "crypto_spot";
export type HistoricalBacktestTimeframe = "M1" | "M5" | "M15" | "M30" | "H1" | "H4" | "D1";
export type HistoricalBacktestInput = {
  providerId: string; assetClass: HistoricalBacktestAssetClass; instrument: string;
  accountId?: string; fromMs: number; toMs: number; maxEvents: number;
  windowMinutes: number; timeframe?: HistoricalBacktestTimeframe;
};
export type HistoricalBacktestOutput = QoinStatePacedBacktestResult & { execution: QoinStatePacedExecutionSummary };
export type HistoricalBacktestAdapter = {
  supportsSelection?: (assetClass: HistoricalBacktestAssetClass, rawAssetClass: string, contractType?: string) => boolean;
  run: (input: HistoricalBacktestInput) => Promise<HistoricalBacktestOutput>;
  sessionRequest: (input: HistoricalBacktestInput) => {provider:string;request:Record<string,unknown>};
  timeframeOptions?: readonly HistoricalBacktestTimeframe[];
  defaultTimeframe?: HistoricalBacktestTimeframe;
  defaultRangeDays?: number;
  defaultWindowMinutes?: number;
  minimumWindowMinutes?: (timeframe: HistoricalBacktestTimeframe) => number;
};
export type { QoinHistoricalBacktestProvider };
