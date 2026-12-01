import { useMemo } from "react";

type Props = {
  symbol: string;
  market: string;
  name?: string;
  mode?: "live" | "backtest";
};

function tradingViewSymbol(symbol: string, market: string): string {
  const raw = symbol.trim().toUpperCase();
  const compact = raw.replace(/[\\s/_-]/g, "");
  const normalizedMarket = market.toLowerCase();

  if (normalizedMarket.includes("crypto")) {
    const pair = compact.endsWith("USD") && !compact.endsWith("USDT")
      ? compact.slice(0, -3) + "USDT"
      : compact;
    return "BINANCE:" + pair;
  }
  if (normalizedMarket.includes("forex") || normalizedMarket === "fx") return "OANDA:" + compact;
  if (normalizedMarket.includes("commod")) {
    const map: Record<string, string> = {
      XAUUSD: "OANDA:XAUUSD", XAGUSD: "OANDA:XAGUSD",
      WTIUSD: "TVC:USOIL", USOIL: "TVC:USOIL",
      BRENTUSD: "TVC:UKOIL", UKOIL: "TVC:UKOIL", NATGAS: "NYMEX:NG1!",
    };
    return map[compact] || "TVC:" + compact;
  }
  if (normalizedMarket.includes("indice") || normalizedMarket === "index" || normalizedMarket.includes("indices")) {
    const map: Record<string, string> = {
      SPX: "SP:SPX", US500: "SP:SPX", NDX: "NASDAQ:NDX",
      NAS100: "NASDAQ:NDX", DAX: "XETR:DAX", GER40: "XETR:DAX",
      DJI: "DJ:DJI", US30: "DJ:DJI",
    };
    return map[compact] || "TVC:" + compact;
  }
  if (normalizedMarket.includes("equ") || normalizedMarket.includes("stock")) {
    const nyse = new Set(["BRK.B", "JPM", "V", "XOM", "WMT", "COST", "LLY", "T", "KO", "DIS", "ORCL", "TSM", "SAP"]);
    const ticker = raw.replace("/", ":").replace("-", ".");
    return (nyse.has(raw) ? "NYSE:" : "NASDAQ:") + ticker;
  }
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
      toolbarbg: "0E1612",
      hidesidetoolbar: "0",
      symboledit: "1",
      saveimage: "0",
      withdateranges: "1",
      showpopupbutton: "1",
      studies: "[]",
    });
    return "https://www.tradingview.com/widgetembed/?" + params.toString();
  }, [tvSymbol]);

  return (
    <section className="qoin-trading-chart-panel" aria-label={name ? name + " market chart" : "Market chart"}>
      <div className="qoin-trading-chart-heading">
        <div><strong>Price chart</strong><span>{tvSymbol}</span></div>
        <small>{mode === "backtest" ? "HISTORICAL RESEARCH · LIVE REFERENCE" : "LIVE MARKET CHART"} · TRADINGVIEW</small>
      </div>
      <div className="qoin-trading-chart-frame">
        <iframe
          title={name ? name + " TradingView price chart" : symbol + " TradingView price chart"}
          src={src}
          loading="eager"
          allow="fullscreen; clipboard-write"
          referrerPolicy="strict-origin-when-cross-origin"
        />
      </div>
    </section>
  );
}
