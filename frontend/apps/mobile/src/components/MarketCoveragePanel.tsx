import React, { useEffect, useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { Text } from "./Typography";
import { getQoinBrokerCatalogue, getQoinGlobalScannerStatus, type QoinBrokerCatalogue, type QoinGlobalScannerStatus, type QoinMarketClass } from "@qoin/core";
import { colors } from "../theme";

const LABELS: Record<QoinMarketClass, string> = {
  forex: "Forex",
  equity: "Stocks & equities",
  etf: "ETFs",
  index: "Indices",
  commodity: "Commodities",
  fixed_income: "Fixed income",
  futures: "Futures",
  options: "Options",
  forwards: "Forwards",
  perpetual_swaps: "Perpetual swaps",
  crypto_spot: "Crypto spot",
};
const COVERAGE: Record<QoinMarketClass, string> = {
  forex: "forex",
  equity: "equities",
  etf: "etfs",
  index: "indices_and_commodities",
  commodity: "indices_and_commodities",
  fixed_income: "fixed_income",
  futures: "futures",
  options: "options",
  forwards: "forwards",
  perpetual_swaps: "perpetual_swaps",
  crypto_spot: "crypto_spot",
};

export function MarketCoveragePanel() {
  const [catalogue, setCatalogue] = useState<QoinBrokerCatalogue | null>(null);
  const [error, setError] = useState("");
  const [scanner, setScanner] = useState<QoinGlobalScannerStatus | null>(null);
  const [scannerError, setScannerError] = useState("");

  useEffect(() => {
    let active = true;
    getQoinBrokerCatalogue()
      .then(value => { if (active) setCatalogue(value); })
      .catch(reason => {
        if (active) setError(reason instanceof Error ? reason.message : "Market coverage unavailable.");
      });
    const refreshScanner = () => {
      getQoinGlobalScannerStatus()
        .then(value => { if (active) { setScanner(value); setScannerError(""); } })
        .catch(reason => {
          if (active) setScannerError(reason instanceof Error ? reason.message : "Scanner status unavailable.");
        });
    };
    refreshScanner();
    const timer = setInterval(refreshScanner, 15000);
    return () => { active = false; clearInterval(timer); };
  }, []);

  return (
    <View style={styles.panel}>
      <View style={styles.heading}>
        <View style={styles.headingCopy}>
          <Text style={styles.eyebrow}>MULTI-MARKET DATA</Text>
          <Text style={styles.title}>Qoin markets</Text>
          <Text style={styles.subtitle}>One decision engine across forex, stocks, derivatives and crypto.</Text>
        </View>
        <Text style={styles.scope}>NOT CRYPTO-CENTERED</Text>
      </View>
      {error ? <Text style={styles.message}>{error}</Text> : null}
      {!catalogue && !error ? <Text style={styles.message}>Loading market coverage…</Text> : null}
      {scanner ? (
        <View style={styles.scanner}>
          <View style={styles.scannerHeading}>
            <Text style={styles.scannerTitle}>Global scanner · {scanner.status}</Text>
            <Text style={styles.scannerMeta}>{scanner.managers} market managers · {scanner.account_managers} account managers</Text>
          </View>
          <View style={styles.scannerStats}>
            <View style={styles.scannerStat}><Text style={styles.scannerValue}>{scanner.instruments_registered.toLocaleString()}</Text><Text style={styles.scannerLabel}>Public children</Text></View>
            <View style={styles.scannerStat}><Text style={styles.scannerValue}>{scanner.account_instruments_registered.toLocaleString()}</Text><Text style={styles.scannerLabel}>Account children</Text></View>
            <View style={styles.scannerStat}><Text style={styles.scannerValue}>{scanner.running.toLocaleString()}</Text><Text style={styles.scannerLabel}>Running scans</Text></View>
            <View style={styles.scannerStat}><Text style={styles.scannerValue}>{scanner.workers_configured.toLocaleString()}</Text><Text style={styles.scannerLabel}>Worker capacity</Text></View>
          </View>
          <Text style={styles.scannerMeta}>
            Public coverage {(scanner.coverage_ratio * 100).toFixed(1)}% · account coverage {(scanner.account_coverage_ratio * 100).toFixed(1)}% · account children running {scanner.account_instruments_running} · queue {scanner.queued} · failures {scanner.with_failures + scanner.account_instruments_with_failures}
          </Text>
        </View>
      ) : scannerError ? <Text style={styles.message}>{scannerError}</Text> : null}
      {catalogue ? (
        <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.list}>
          {catalogue.market_classes.map(marketClass => {
            const sources = catalogue.market_data_coverage[COVERAGE[marketClass]]?.implemented_sources ?? [];
            return (
              <View key={marketClass} style={styles.item}>
                <Text style={styles.market}>{LABELS[marketClass]}</Text>
                <Text style={[styles.status, sources.length ? styles.connected : styles.pending]}>
                  {sources.length ? "Adapter available" : "Not connected"}
                </Text>
                <Text style={styles.sources}>
                  {sources.length ? sources.join(", ") : "No qualified live feed yet"}
                </Text>
                {catalogue.market_data_coverage[COVERAGE[marketClass]]?.candidate_sources?.length ? (
                  <Text style={styles.candidates}>
                    Potential integrations: {catalogue.market_data_coverage[COVERAGE[marketClass]].candidate_sources!.join(", ")}
                  </Text>
                ) : null}
              </View>
            );
          })}
        </ScrollView>
      ) : null}
      {catalogue ? (
        <Text style={styles.footnote}>
          Research models do not imply connected derivatives data or enabled order execution.
        </Text>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  panel: { backgroundColor: "transparent", borderWidth: 0, borderColor: "transparent", borderRadius: 0, padding: 0, marginBottom: 18 },
  heading: { flexDirection: "row", alignItems: "flex-start", justifyContent: "space-between", marginBottom: 12 },
  headingCopy: { flex: 1, paddingRight: 8 },
  eyebrow: { color: colors.textMuted, fontSize: 9, fontWeight: "700", letterSpacing: 1.1, marginBottom: 4 },
  title: { color: colors.textPrimary, fontSize: 17, fontWeight: "700" },
  subtitle: { color: colors.textMuted, fontSize: 11, lineHeight: 16, marginTop: 4 },
  scope: { color: colors.textMuted, fontSize: 8, fontWeight: "700", letterSpacing: .5, marginTop: 3 },
  list: { gap: 8, paddingRight: 4 },
  item: { width: 154, minHeight: 94, padding: 10, borderRadius: 0, backgroundColor: "transparent" },
  market: { color: colors.textPrimary, fontSize: 12, fontWeight: "700" },
  status: { fontSize: 10, fontWeight: "700", marginTop: 7 },
  connected: { color: colors.accentCyan },
  pending: { color: colors.textMuted },
  sources: { color: colors.textMuted, fontSize: 9, lineHeight: 13, marginTop: 4 },
  candidates: { color: colors.textMuted, fontSize: 8, lineHeight: 12, marginTop: 5 },
  scanner: { backgroundColor: colors.surface, borderWidth: 1, borderColor: colors.border, borderRadius: 8, padding: 10, marginBottom: 12 },
  scannerHeading: { marginBottom: 8 },
  scannerTitle: { color: colors.textPrimary, fontSize: 12, fontWeight: "700" },
  scannerMeta: { color: colors.textMuted, fontSize: 9, lineHeight: 13, marginTop: 5 },
  scannerStats: { flexDirection: "row", flexWrap: "wrap", gap: 8, marginBottom: 6 },
  scannerStat: { minWidth: "22%", flexGrow: 1 },
  scannerValue: { color: colors.textPrimary, fontSize: 15, fontWeight: "700" },
  scannerLabel: { color: colors.textMuted, fontSize: 8, marginTop: 2 },
  message: { color: colors.textMuted, fontSize: 11 },
  footnote: { color: colors.textMuted, fontSize: 9, lineHeight: 13, marginTop: 10 },
});
