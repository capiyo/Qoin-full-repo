import type { QoinHistoricalBacktestProvider, QoinStatePacedBacktestResult, QoinStatePacedExecutionSummary } from "@qoin/core";

export type HistoricalBacktestAssetClass = "forex" | "derivatives" | "stocks" | "crypto_spot";
export type HistoricalBacktestInput = {
  providerId: string; assetClass: HistoricalBacktestAssetClass; instrument: string;
  accountId?: string; fromMs: number; toMs: number; maxEvents: number;
  windowMinutes: number; exnessTimeframe: "M1"|"M5"|"M15"|"M30"|"H1"|"H4"|"D1";
};
export type HistoricalBacktestOutput = QoinStatePacedBacktestResult & { execution: QoinStatePacedExecutionSummary };
export type HistoricalBacktestAdapter = {
  supportsSelection?: (assetClass: HistoricalBacktestAssetClass, rawAssetClass: string, contractType?: string) => boolean;
  run: (input: HistoricalBacktestInput) => Promise<HistoricalBacktestOutput>;
  sessionRequest: (input: HistoricalBacktestInput) => {provider:string;request:Record<string,unknown>};
};
export type { QoinHistoricalBacktestProvider };
