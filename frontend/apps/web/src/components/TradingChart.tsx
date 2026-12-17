import { useEffect, useMemo, useState } from "react";
import { getQoinHistoricalCandles, type QoinHistoricalCandle, type QoinHistoricalCandles } from "@qoin/core";

type Props = {
  symbol: string;
  market: string;
  name?: string;
  venue?: string;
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

function HistoricalEventChart({symbol,venue,name}:{symbol:string;venue?:string;name?:string}) {
  const [history,setHistory]=useState<QoinHistoricalCandles|null>(null);
  const [loading,setLoading]=useState(true);
  const [error,setError]=useState("");
  useEffect(()=>{
    let active=true;
    setLoading(true);setError("");setHistory(null);
    getQoinHistoricalCandles(symbol,venue,"5m",undefined,undefined,50000)
      .then(value=>{if(active)setHistory(value);})
      .catch(reason=>{if(active)setError(reason instanceof Error?reason.message:"Historical chart data unavailable");})
      .finally(()=>{if(active)setLoading(false);});
    return()=>{active=false;};
  },[symbol,venue]);
  const candles=history?.items??[];
  const displayCandles=useMemo(()=>{
    const groupSize=Math.max(1,Math.ceil(candles.length/2500));
    if(groupSize===1)return candles;
    const output:QoinHistoricalCandle[]=[];
    for(let index=0;index<candles.length;index+=groupSize){
      const group=candles.slice(index,index+groupSize);
      const first=group[0],last=group[group.length-1];
      output.push({time:first.time,time_ms:first.time_ms,open:first.open,high:Math.max(...group.map(item=>item.high)),
        low:Math.min(...group.map(item=>item.low)),close:last.close,
        volume:group.reduce((sum,item)=>sum+item.volume,0),event_count:group.reduce((sum,item)=>sum+item.event_count,0)});
    }
    return output;
  },[candles]);
  const minPrice=displayCandles.reduce((value,item)=>Math.min(value,item.low),Number.POSITIVE_INFINITY);
  const maxPrice=displayCandles.reduce((value,item)=>Math.max(value,item.high),Number.NEGATIVE_INFINITY);
  const priceRange=maxPrice-minPrice||1;
  const maxVolume=displayCandles.reduce((value,item)=>Math.max(value,item.volume),1);
  const slot=displayCandles.length?1000/displayCandles.length:0;
  const y=(price:number)=>12+(maxPrice-price)/priceRange*210;
  const dateRange=history?.first_event_ts_ms&&history?.last_event_ts_ms
    ? new Date(history.first_event_ts_ms).toLocaleString()+" – "+new Date(history.last_event_ts_ms).toLocaleString()
    : "No stored time range";
  return <section className="qoin-trading-chart-panel qoin-historical-chart qoin-chart-ambient" aria-label={name?name+" historical Qoin chart":"Qoin historical event chart"}>
    <div className="qoin-trading-chart-heading">
      <div><strong>Historical price & volume</strong><span>{symbol}{venue?" · "+venue:""}</span></div>
      <small>QOIN EVENT REPLAY · 5 MINUTE BARS</small>
    </div>
    <div className="qoin-historical-chart-frame">
      {loading?<p>Loading imported historical market events…</p>:error?<p>{error}</p>:candles.length===0?<p>No historical provider events have been imported for this instrument and venue yet.</p>:
        <svg viewBox="0 0 1000 300" preserveAspectRatio="none" role="img" aria-label="Historical OHLC price candles with traded volume">
          
          {displayCandles.map((candle:QoinHistoricalCandle,index:number)=>{
            const x=index*slot+slot/2;
            const up=candle.close>=candle.open;
            const color=up?"#0ECB81":"#F6465D";
            const top=y(Math.max(candle.open,candle.close));
            const bottom=y(Math.min(candle.open,candle.close));
            const bodyWidth=Math.max(1,slot*0.62);
            const volumeHeight=(candle.volume/maxVolume)*48;
            return <g key={candle.time_ms}>
              <line x1={x} x2={x} y1={y(candle.high)} y2={y(candle.low)} stroke={color} strokeWidth="1" opacity="0.72"/>
              <rect x={x-bodyWidth/2} y={top} width={bodyWidth} height={Math.max(1,bottom-top)} fill={color} opacity="0.76"/>
              {candle.volume>0?<rect x={x-bodyWidth/2} y={246-volumeHeight} width={bodyWidth} height={volumeHeight} fill={color} opacity="0.45"/>:null}
            </g>;
          })}
        </svg>}
    </div>
    <div className="qoin-historical-chart-meta">
      <span>{history?history.event_count.toLocaleString()+" source events · "+history.bar_count.toLocaleString()+" bars"+(displayCandles.length<history.bar_count?" · downsampled for display":""):""}</span>
      <span>{dateRange}{history?.truncated?" · Result capped at 50,000 events":""}</span>
    </div>
    {history?.volume_note?<small className="qoin-historical-chart-note">{history.volume_note}</small>:null}
  </section>;
}

export default function TradingChart({ symbol, market, name, venue, mode = "live" }: Props) {
  const tvSymbol = useMemo(() => tradingViewSymbol(symbol, market), [symbol, market]);
  const src = useMemo(() => {
    const params = new URLSearchParams({
      symbol: tvSymbol,
      interval: "60",
      theme: "dark",
      style: "1",
      locale: "en",
      timezone: "Etc/UTC",
      toolbarbg: "0B0E11",
      backgroundColor: "rgba(11,14,17,1)",
      gridColor: "rgba(43,49,57,0.55)",
      hidesidetoolbar: "0",
      symboledit: "1",
      saveimage: "0",
      withdateranges: "1",
      showpopupbutton: "1",
      studies: "[]",
    });
    return "https://www.tradingview.com/widgetembed/?" + params.toString();
  }, [tvSymbol]);

  if(mode==="backtest") return <HistoricalEventChart symbol={symbol} venue={venue} name={name}/>;

  return (
    <section className="qoin-trading-chart-panel qoin-chart-ambient" aria-label={name ? name + " market chart" : "Market chart"}>
      <div className="qoin-trading-chart-heading">
        <div><strong>Price chart</strong><span>{tvSymbol}</span></div>
        <small>LIVE REFERENCE · TRADINGVIEW</small>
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
