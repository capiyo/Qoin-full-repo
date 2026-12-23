import type { QoinHistoricalBacktestProvider } from "@qoin/core";
import { exnessHistoricalBacktestAdapter } from "./exness";
import { alpacaHistoricalBacktestAdapter } from "./alpaca";
import { binanceUsdMHistoricalBacktestAdapter } from "./binance_usdm";
import { binanceSpotHistoricalBacktestAdapter } from "./binance_spot";
import { binanceCoinMHistoricalBacktestAdapter } from "./binance_coinm";
import type { HistoricalBacktestAdapter, HistoricalBacktestAssetClass } from "./types";

const adapters: Record<string, HistoricalBacktestAdapter> = {
  exness: exnessHistoricalBacktestAdapter,
  alpaca: alpacaHistoricalBacktestAdapter,
  binance_usdm: binanceUsdMHistoricalBacktestAdapter,
  binance_spot: binanceSpotHistoricalBacktestAdapter,
  binance_coinm: binanceCoinMHistoricalBacktestAdapter,
};

export function resolveHistoricalBacktestAdapter(providerId: string): HistoricalBacktestAdapter | null {
  return adapters[providerId.trim().toLowerCase()] || null;
}

export function normalizeHistoricalAssetClass(value: string, providerId = ""): HistoricalBacktestAssetClass | null {
  if (/deriv|index|indices|commodit|future|option|swap|perpetual/i.test(value)) return "derivatives";
  if (/stock|equity|etf/i.test(value)) return "stocks";
  if (/forex|foreign exchange|^fx$/i.test(value)) return "forex";
  if (/crypto|digital asset/i.test(value)) return /binance_(usdm|coinm)/i.test(providerId) ? "derivatives" : "crypto_spot";
  return null;
}

export function historicalProviderSupportsAssetClass(provider: QoinHistoricalBacktestProvider | undefined, assetClass: string, contractType?: string): boolean {
  if (!provider?.historical || !resolveHistoricalBacktestAdapter(provider.id)) return false;
  const normalized = normalizeHistoricalAssetClass(assetClass, provider.id);
  const supported = provider.asset_classes.some(value => normalizeHistoricalAssetClass(value, provider.id) === normalized);
  const adapter = resolveHistoricalBacktestAdapter(provider.id);
  return Boolean(normalized && supported && (!adapter?.supportsSelection || adapter.supportsSelection(normalized, assetClass, contractType)));
}

export type { HistoricalBacktestAdapter, HistoricalBacktestAssetClass, HistoricalBacktestInput, HistoricalBacktestOutput, HistoricalBacktestTimeframe, QoinHistoricalBacktestProvider } from "./types";
