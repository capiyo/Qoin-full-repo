import { useEffect, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  WATCHLIST,
  quoteFromCandles,
  mockPositions,
  subscribeQoinStream,
  type Candle,
  type FeedStatus,
} from "@qoin/core";

const STREAM_SYMBOLS = WATCHLIST.flatMap((symbol) => {
  const base = symbol.split("/")[0];
  return [base + "USDT", base + "USD_COINBASE", base + "USD_KRAKEN"];
});

function watchlistKey(raw: string): string | null {
  const normalized = raw.toUpperCase().replace(/_(COINBASE|KRAKEN)$/, "").replace(/USDT$/, "USD");
  if (!normalized.endsWith("USD")) return null;
  const key = normalized.slice(0, -3) + "/USD";
  return (WATCHLIST as readonly string[]).includes(key) ? key : null;
}

/** Mobile dashboard candles are built only from the same real provider stream
 * consumed by the web engine. No random walk or seeded prices are shown. */
export function useMarketFeed() {
  const [status, setStatus] = useState<FeedStatus>("connecting");
  const [candlesBySymbol, setCandlesBySymbol] = useState<Record<string, Candle[]>>(() =>
    Object.fromEntries(WATCHLIST.map((symbol) => [symbol, []]))
  );
  const staleTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    const unsubscribe = subscribeQoinStream(STREAM_SYMBOLS, (update) => {
      const event = update.event;
      if (!event || event.event_type !== "trade" || !event.price || !event.size || !event.ts_ms) return;
      const symbol = watchlistKey(event.symbol || update.symbol || "");
      if (!symbol) return;
      const time = Math.floor(event.ts_ms / 60_000) * 60;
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
            volume: last.volume + event.size!,
          }];
        } else {
          next = [...series, {
            time,
            open: event.price!,
            high: event.price!,
            low: event.price!,
            close: event.price!,
            volume: event.size!,
          }].slice(-1440);
        }
        return { ...current, [symbol]: next };
      });
      setStatus("live");
      if (staleTimer.current) clearTimeout(staleTimer.current);
      staleTimer.current = setTimeout(() => setStatus("stale"), 5000);
    }, (connection) => {
      if (connection === "connected") { setStatus("connecting"); if (staleTimer.current) clearTimeout(staleTimer.current); staleTimer.current = setTimeout(() => setStatus("stale"), 10000); }
      else if (connection === "disconnected") setStatus("disconnected");
      else if (connection === "error") setStatus("stale");
      else setStatus("connecting");
    });
    return () => {
      unsubscribe();
      if (staleTimer.current) clearTimeout(staleTimer.current);
    };
  }, []);

  const quotes = Object.fromEntries(WATCHLIST.map((symbol) => {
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
