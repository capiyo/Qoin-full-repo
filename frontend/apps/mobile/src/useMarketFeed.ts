import { useEffect, useRef, useState } from "react";
import { quoteFromCandles, mockPositions, subscribeQoinStream, type Candle, type FeedStatus } from "@qoin/core";
import { useQuery } from "@tanstack/react-query";

// Deliberately spans asset classes. Finnhub supplies equity trade prints and
// OANDA-namespaced FX/CFD price ticks; crypto symbols retain venue-specific IDs.
 // Price-only observations update candles without adding fabricated trade volume.
export const DASHBOARD_WATCHLIST = [
  "EUR/USD", "GBP/USD", "USD/JPY", "AUD/USD",
  "AAPL", "MSFT", "NVDA", "AMZN",
  "SPX500", "NAS100", "XAU/USD", "WTI",
  "BTC/USD", "ETH/USD", "SOL/USD",
] as const;

const STREAM_SYMBOLS = [
  "AAPL", "MSFT", "NVDA", "AMZN",
  "OANDA:EUR_USD", "OANDA:GBP_USD", "OANDA:USD_JPY", "OANDA:AUD_USD",
  "OANDA:SPX500_USD", "OANDA:NAS100_USD", "OANDA:XAU_USD", "OANDA:WTICO_USD",
  "BTCUSDT", "ETHUSDT", "SOLUSDT",
  "BTCUSD_COINBASE", "ETHUSD_COINBASE", "SOLUSD_COINBASE",
  "BTC/USD", "ETH/USD", "SOL/USD",
];

const SYMBOL_ALIASES: Record<string, string> = {
  "OANDA:EUR_USD": "EUR/USD",
  "OANDA:GBP_USD": "GBP/USD",
  "OANDA:USD_JPY": "USD/JPY",
  "OANDA:AUD_USD": "AUD/USD",
  "OANDA:SPX500_USD": "SPX500",
  "OANDA:NAS100_USD": "NAS100",
  "OANDA:XAU_USD": "XAU/USD",
  "OANDA:WTICO_USD": "WTI",
  "BTCUSDT": "BTC/USD", "ETHUSDT": "ETH/USD", "SOLUSDT": "SOL/USD",
  "BTCUSD_COINBASE": "BTC/USD", "ETHUSD_COINBASE": "ETH/USD", "SOLUSD_COINBASE": "SOL/USD",
  "BTC/USD": "BTC/USD", "ETH/USD": "ETH/USD", "SOL/USD": "SOL/USD",
};

function watchlistKey(raw: string): string | null {
  const normalized = raw.trim().toUpperCase();
  const direct = SYMBOL_ALIASES[normalized] ?? normalized;
  return (DASHBOARD_WATCHLIST as readonly string[]).includes(direct) ? direct : null;
}

/** Candles use only provider events; no generated prices or synthetic volume. */
export function useMarketFeed() {
  const [status, setStatus] = useState<FeedStatus>("connecting");
  const [candlesBySymbol, setCandlesBySymbol] = useState<Record<string, Candle[]>>(() =>
    Object.fromEntries(DASHBOARD_WATCHLIST.map((symbol) => [symbol, []]))
  );
  const staleTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    const unsubscribe = subscribeQoinStream(STREAM_SYMBOLS, (update) => {
      const event = update.event;
      if (!event || (event.event_type !== "trade" && event.event_type !== "mark_price") || !event.price || !event.ts_ms) return;
      const symbol = watchlistKey(event.symbol || update.symbol || "");
      if (!symbol) return;
      const time = Math.floor(event.ts_ms / 60_000) * 60;
      // Only exchange trade prints contribute volume. FX/CFD mark-price ticks
      // update price candles but must never manufacture traded volume.
      const observedSize = event.event_type === "trade" && Number.isFinite(event.size) && (event.size ?? 0) > 0
        ? event.size! : 0;
      setCandlesBySymbol((current) => {
        const series = current[symbol] || [];
        const last = series[series.length - 1];
        if (last && time < last.time) return current;
        let next: Candle[];
        if (last && last.time === time) {
          next = [...series.slice(0, -1), {
            ...last,
            high: Math.max(last.high, event.price!),
            low: Math.min(last.low, event.price!),
            close: event.price!,
            volume: last.volume + observedSize,
          }];
        } else {
          next = [...series, {
            time,
            open: event.price!,
            high: event.price!,
            low: event.price!,
            close: event.price!,
            volume: observedSize,
          }].slice(-1440);
        }
        return { ...current, [symbol]: next };
      });
      setStatus("live");
      if (staleTimer.current) clearTimeout(staleTimer.current);
      staleTimer.current = setTimeout(() => setStatus("stale"), 5000);
    }, (connection) => {
      if (connection === "connected") {
        setStatus("connecting");
        if (staleTimer.current) clearTimeout(staleTimer.current);
        staleTimer.current = setTimeout(() => setStatus("stale"), 10000);
      } else if (connection === "disconnected") setStatus("disconnected");
      else if (connection === "error") setStatus("stale");
      else setStatus("connecting");
    });
    return () => {
      unsubscribe();
      if (staleTimer.current) clearTimeout(staleTimer.current);
    };
  }, []);

  const quotes = Object.fromEntries(DASHBOARD_WATCHLIST.map((symbol) => {
    const candles = candlesBySymbol[symbol];
    return [symbol, candles.length
      ? quoteFromCandles(symbol, candles)
      : { symbol, price: 0, changePct24h: 0, volume24h: 0 }];
  }));

  return { status, candlesBySymbol, quotes };
}

export function usePositions(quotes: ReturnType<typeof useMarketFeed>["quotes"]) {
  return useQuery({
    queryKey: ["positions", Object.values(quotes).map((q) => q.price).join(",")],
    queryFn: async () => mockPositions(quotes),
    placeholderData: (prev) => prev,
  });
}
