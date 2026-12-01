import { useMemo } from "react";

type Props = {
  symbol: string;
  market: string;
  name?: string;
  mode?: "live" | "backtest";
};

function tradingViewSymbol(symbol: string, market: string): string {
  const raw = symbol.trim().toUpperCase();
  const compact = raw.replace(/[\s/_-]/g, "");
  const normalizedMarket = market.toLowerCase();

  if (normalizedMarket.includes("crypto")) {
    const pair = compact.endsWith("USD") && !compact.endsWith("USDT")
      ? compact.slice(0, -3) + "USDT"
      : compact;
    return "BINANCE:" + pair;
  }
  if (normalizedMarket.includes("forex") || normalizedMarket === "fx") {
    return "OANDA:" + compact;
  }
  if (normalizedMarket.includes("commod")) {
    const commoditySymbols: Record<string, string> = {
      XAUUSD: "OANDA:XAUUSD",
      XAGUSD: "OANDA:XAGUSD",
      WTIUSD: "TVC:USOIL",
      USOIL: "TVC:USOIL",
      BRENTUSD: "TVC:UKOIL",
      UKOIL: "TVC:UKOIL",
      NATGAS: "NYMEX:NG1!",
    };
    return commoditySymbols[compact] || "TVC:" + compact;
  }
  if (normalizedMarket.includes("indice") || normalizedMarket === "index" || normalizedMarket.includes("indices")) {
    const indexSymbols: Record<string, string> = {
      SPX: "SP:SPX",
      US500: "SP:SPX",
      NDX: "NASDAQ:NDX",
      NAS100: "NASDAQ:NDX",
      DAX: "XETR:DAX",
      GER40: "XETR:DAX",
      DJI: "DJ:DJI",
      US30: "DJ:DJI",
    };
    return indexSymbols[compact] || "TVC:" + compact;
  }
  if (normalizedMarket.includes("equ") || normalizedMarket.includes("stock")) {
    const nyse = new Set(["BRK.B", "JPM", "V", "XOM", "WMT", "COST", "LLY", "T", "KO", "DIS", "ORCL", "TSM", "SAP"]);
    const ticker = raw.replace("/", ":").replace("-", ".");
    return (nyse.has(raw) ? "NYSE:" : "NASDAQ:") + ticker;
  }

  // Live registry instruments may already carry an exchange-qualified symbol.
  return raw.includes(":") ? raw : "BINANCE:" + compact;
}

export default function TradingChart({ symbol, market, name, mode = "live" }: Props) {
  const tvSymbol = useMemo(() => tradingViewSymbol(symbol, market), [symbol, market]);
  const src = useMemo(() => {
    const params = new URLSearchParams({
      symbol: tvSymbol,
      interval: "60",
      theme: "dark",
      style: "1",
      locale: "en",
      timezone: "Etc/UTC",
      withdateranges: "1",
      hide_side_toolbar: "0",
      allow_symbol_change: "1",
      save_image: "0",
      details: "1",
      hotlist: "0",
      calendar: "0",
      studies: "[]",
    });
    return "https://www.tradingview.com/widgetembed/?" + params.toString();
  }, [tvSymbol]);

  return <section className="qoin-trading-chart-panel" aria-label={name ? name + " market chart" : "Market chart"}>
    <div className="qoin-trading-chart-heading">
      <div><strong>Price chart</strong><span>{tvSymbol}</span></div>
      <small>{mode === "backtest" ? "LIVE MARKET REFERENCE" : "LIVE MARKET DATA"} · TRADINGVIEW</small>
    </div>
    <div className="qoin-trading-chart-frame">
      <iframe
        title={name ? name + " live trading chart" : symbol + " live trading chart"}
        src={src}
        loading="lazy"
        allow="fullscreen"
        referrerPolicy="no-referrer-when-downgrade"
      />
    </div>
  </section>;
}
