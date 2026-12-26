import React, { useMemo, useState } from "react";
import { ActivityIndicator, View } from "react-native";
import { WebView } from "react-native-webview";
import { Text } from "./Typography";

function tradingViewSymbol(symbol: string, market: string): string {
  const raw = symbol.trim().toUpperCase();
  const compact = raw.replace(/[\\s/_-]/g, "");
  const normalizedMarket = market.toLowerCase();
  if (normalizedMarket.includes("crypto")) {
    const pair = compact.endsWith("USD") && !compact.endsWith("USDT") ? compact.slice(0, -3) + "USDT" : compact;
    return "BINANCE:" + pair;
  }
  if (normalizedMarket.includes("forex") || normalizedMarket === "fx") return "OANDA:" + compact;
  if (normalizedMarket.includes("commod")) {
    const map: Record<string,string> = { XAUUSD:"OANDA:XAUUSD", XAGUSD:"OANDA:XAGUSD", WTIUSD:"TVC:USOIL", USOIL:"TVC:USOIL", BRENTUSD:"TVC:UKOIL", UKOIL:"TVC:UKOIL", NATGAS:"NYMEX:NG1!" };
    return map[compact] || "TVC:" + compact;
  }
  if (normalizedMarket.includes("indice") || normalizedMarket === "index") {
    const map: Record<string,string> = { SPX:"SP:SPX", US500:"SP:SPX", NDX:"NASDAQ:NDX", NAS100:"NASDAQ:NDX", DAX:"XETR:DAX", GER40:"XETR:DAX", DJI:"DJ:DJI", US30:"DJ:DJI" };
    return map[compact] || "TVC:" + compact;
  }
  if (normalizedMarket.includes("equ") || normalizedMarket.includes("stock")) {
    const nyse = new Set(["BRK.B","JPM","V","XOM","WMT","COST","LLY","T","KO","DIS","ORCL","TSM","SAP"]);
    const ticker = raw.replace("/",":").replace("-",".");
    return (nyse.has(raw) ? "NYSE:" : "NASDAQ:") + ticker;
  }
  return raw.includes(":") ? raw : "BINANCE:" + compact;
}

export function TradingViewChart({ symbol, market }: { symbol:string; market:string }) {
  const [error,setError] = useState("");
  const tvSymbol = useMemo(() => tradingViewSymbol(symbol,market),[symbol,market]);
  const uri = useMemo(() => {
    const params = new URLSearchParams({
      symbol: tvSymbol, interval: "60", theme: "dark", style: "1", locale: "en",
      timezone: "Etc/UTC", toolbarbg: "0B0E11", backgroundColor: "rgba(11,14,17,1)",
      gridColor: "rgba(43,49,57,0.55)", hidesidetoolbar: "0", symboledit: "1",
      saveimage: "0", withdateranges: "1", showpopupbutton: "1", studies: "[]",
    });
    return "https://www.tradingview.com/widgetembed/?" + params.toString();
  },[tvSymbol]);
  return <View style={{flex:1,minHeight:320,backgroundColor:"#0B0E11"}}>
    {error ? <View style={{flex:1,alignItems:"center",justifyContent:"center",padding:20}}><Text style={{color:"#848E9C",fontSize:11,textAlign:"center"}}>TradingView chart unavailable: {error}</Text></View> : <WebView
      source={{uri}}
      originWhitelist={["https://www.tradingview.com"]}
      javaScriptEnabled
      domStorageEnabled
      setSupportMultipleWindows={false}
      startInLoadingState
      renderLoading={() => <View style={{flex:1,alignItems:"center",justifyContent:"center"}}><ActivityIndicator color="#F0B90B"/><Text style={{color:"#848E9C",fontSize:10,marginTop:8}}>Loading live chart…</Text></View>}
      onError={event => setError(event.nativeEvent.description || "The chart could not be loaded.")}
      onHttpError={event => { if (event.nativeEvent.statusCode >= 400) setError("TradingView returned HTTP " + event.nativeEvent.statusCode + "."); }}
      style={{flex:1,backgroundColor:"#0B0E11"}}
    />}
  </View>;
}
