import React, { useState } from "react";
import { View, ScrollView, Pressable, StyleSheet } from "react-native";
import { Text } from "../components/Typography";
import { SafeAreaView } from "react-native-safe-area-context";
import { colors } from "../theme";
import { DASHBOARD_WATCHLIST, useMarketFeed } from "../useMarketFeed";
import { StatusBadge } from "../components/StatusBadge";
import { CandleChart } from "../components/CandleChart";
import { FeedBanner } from "../components/FeedBanner";
import { OrderTicket } from "../components/OrderTicket";
import { MarketCoveragePanel } from "../components/MarketCoveragePanel";

function fmt(n: number) {
  return n.toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 });
}

export function DashboardScreen() {
  const { status, candlesBySymbol, quotes } = useMarketFeed();
  const [active, setActive] = useState<string>(DASHBOARD_WATCHLIST[0]);
  const q = quotes[active];
  const up = q.changePct24h >= 0;
  const market = ["EUR/USD", "GBP/USD", "USD/JPY", "AUD/USD"].includes(active)
    ? "FOREX" : ["XAU/USD", "WTI"].includes(active) ? "COMMODITY"
      : ["AAPL", "MSFT", "NVDA", "AMZN"].includes(active) ? "EQUITY"
        : ["SPX500", "NAS100"].includes(active) ? "INDEX" : "CRYPTO";
  const quoteCurrency = active === "USD/JPY" ? "JPY" : "USD";
  const currencyMark = quoteCurrency === "JPY" ? "¥" : "$";

  return (
    <SafeAreaView style={styles.screen}>
      <View style={styles.header}>
        <Text style={styles.title}>Dashboard</Text>
        <StatusBadge status={status} />
      </View>

      <FeedBanner status={status} />

      <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.watchlist}>
        {DASHBOARD_WATCHLIST.map((symbol) => {
          const qt = quotes[symbol];
          const itemUp = qt.changePct24h >= 0;
          const isActive = symbol === active;
          return (
            <Pressable
              key={symbol}
              onPress={() => setActive(symbol)}
              style={[styles.chip, isActive && styles.chipActive]}
            >
              <Text style={styles.chipSymbol}>{symbol}</Text>
              <Text style={[styles.chipPct, { color: itemUp ? colors.bullish : colors.bearish }]}>
                {itemUp ? "+" : ""}
                {qt.changePct24h.toFixed(2)}%
              </Text>
            </Pressable>
          );
        })}
      </ScrollView>

      <ScrollView showsVerticalScrollIndicator={false}>
        <MarketCoveragePanel />
        <View style={styles.card}>
          <View style={styles.instrumentHeading}>
            <Text style={styles.symbol}>{active}</Text>
            <Text style={styles.marketTag}>{market}</Text>
          </View>
          <Text style={styles.price}>{q.price > 0 ? currencyMark + fmt(q.price) : "—"}</Text>
          <Text style={{ color: up ? colors.bullish : colors.bearish, fontWeight: "600", marginBottom: 8 }}>
            {q.price > 0 ? (up ? "+" : "") + q.changePct24h.toFixed(2) + "% (observed window)" : "Waiting for live provider data"}
          </Text>
          <CandleChart candles={candlesBySymbol[active]} width={320} height={200} />
        </View>
        <OrderTicket symbol={active} quote={q} />
        {market !== "FOREX" ? (
          <View style={styles.executionNote}>
            <Text style={styles.executionNoteTitle}>Provider-gated execution</Text>
            <Text style={styles.executionNoteText}>Live order entry is available only when the selected broker confirms this exact instrument, market data, trading permissions and protective-order support. Research coverage alone never enables execution.</Text>
          </View>
        ) : null}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: colors.bgPrimary, padding: 16 },
  header: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", marginBottom: 12 },
  title: { color: colors.textPrimary, fontSize: 20, fontWeight: "700" },
  watchlist: { flexGrow: 0, marginBottom: 12 },
  chip: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 0, padding: 10, marginRight: 8, minWidth: 100 },
  chipActive: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent" },
  chipSymbol: { color: colors.textPrimary, fontSize: 12, fontWeight: "600" },
  chipPct: { fontSize: 12, marginTop: 2, fontWeight: "600" },
  card: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 0, padding: 16 },
  instrumentHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  symbol: { color: colors.textMuted, fontSize: 13, fontWeight: "600" },
  marketTag: { color: colors.textMuted, fontSize: 9, fontWeight: "700", letterSpacing: .6 },
  price: { color: colors.textPrimary, fontSize: 28, fontWeight: "700" },
  executionNote: { marginTop: 12, padding: 12, borderRadius: 0, backgroundColor: "transparent" },
  executionNoteTitle: { color: colors.textPrimary, fontSize: 11, fontWeight: "700" },
  executionNoteText: { color: colors.textMuted, fontSize: 10, lineHeight: 15, marginTop: 4 },
});
