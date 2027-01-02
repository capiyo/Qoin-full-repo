import React, { useCallback, useEffect, useState } from "react";
import { ActivityIndicator, FlatList, Pressable, StyleSheet, View } from "react-native";
import { Text } from "../components/Typography";
import { SafeAreaView } from "react-native-safe-area-context";
import { colors } from "../theme";
import { getQoinBrokerAccounts, getQoinBrokerPositions, getQoinBrokerAccountPurposeSelections, getQoinTradingSessions, type QoinTradingSessionsResponse, type QoinBrokerPosition } from "@qoin/core";

type PositionRow = QoinBrokerPosition & { account_name: string };

function numeric(value: string | undefined): string {
  if (value == null || value.trim() === "") return "—";
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed.toLocaleString(undefined, { maximumFractionDigits: 8 }) : "—";
}

export function PositionsScreen() {
  const [positions, setPositions] = useState<PositionRow[]>([]);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState("");
  const [liveStatus, setLiveStatus] = useState<QoinTradingSessionsResponse | null>(null);

  const load = useCallback(async () => {
    setError("");
    setRefreshing(true);
    try {
      const [accountResult, purposeResult, sessionResult] = await Promise.all([getQoinBrokerAccounts(), getQoinBrokerAccountPurposeSelections(), getQoinTradingSessions()]);
      setLiveStatus(sessionResult);
      const reportingSelection = purposeResult.items.find(item => item.purpose === "portfolio_reporting");
      const selectedKeys = new Set((reportingSelection?.accounts ?? []).map(account => account.broker_id + ":" + account.account_id));
      const activeAccounts = accountResult.items.filter(account => account.status === "active" && selectedKeys.has(account.broker_id + ":" + account.account_id));
      const results = await Promise.all(activeAccounts.map(async account => {
        const result = await getQoinBrokerPositions(account.broker_id, account.account_id);
        return result.items.map(position => ({ ...position, account_name: account.account_name || account.account_id }));
      }));
      setPositions(results.flat());
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Broker positions are unavailable.");
      setPositions([]);
    } finally {
      setLoading(false);
      setRefreshing(false);
    }
  }, []);

  useEffect(() => { void load(); }, [load]);

  return (
    <SafeAreaView style={styles.screen}>
      <View style={styles.heading}>
        <Text style={styles.title}>Positions</Text>
        <Pressable accessibilityRole="button" disabled={refreshing} onPress={() => void load()}>
          {refreshing ? <ActivityIndicator color={colors.accent} /> : <Text style={styles.refresh}>Refresh</Text>}
        </Pressable>
      </View>
      {liveStatus ? <View style={styles.livePanel} accessibilityLabel="Live recovery status">
        <Text style={styles.liveTitle}>Live recovery</Text>
        <Text style={styles.liveText}>Recovery: {liveStatus.recovery_ready === true ? "Ready" : "Blocked or unknown"}</Text>
        <Text style={styles.liveText}>Queue intents: {liveStatus.live_queue?.length ?? 0}</Text>
        <Text style={styles.liveText}>Unresolved: {liveStatus.live_queue?.filter(item => ["processing", "reconciliation_required", "unknown"].includes((item.status ?? "").toLowerCase())).length ?? 0}</Text>
        <Text style={styles.liveText}>Worker heartbeat: {liveStatus.live_worker_heartbeats?.some(item => (item.lease_expires_at_ms ?? 0) > Date.now()) ? "Active" : "Missing / expired"}</Text>
        <Text style={styles.liveText}>Active alerts: {liveStatus.live_alerts?.length ?? 0}</Text>
        {liveStatus.live_alerts?.slice(0, 5).map((alert, index) => <Text key={alert._id ?? index} style={styles.error}>{alert.severity ?? "Alert"} · {alert.message ?? alert.alert_type ?? "Live execution requires attention"}</Text>)}
      </View> : null}
      {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
      {loading ? <View style={styles.state}><ActivityIndicator color={colors.accent} /><Text style={styles.muted}>Loading broker-confirmed positions…</Text></View> : (
        <FlatList
          data={positions}
          keyExtractor={position => position.broker_id + ":" + position.account_id + ":" + position.position_id}
          renderItem={({ item }) => (
            <View style={styles.row}>
              <View style={{ flex: 1, minWidth: 0 }}>
                <Text style={styles.symbol}>{item.instrument_id}</Text>
                <Text style={[styles.side, { color: item.side.toLowerCase() === "buy" ? colors.bullish : colors.bearish }]}>{item.side.toUpperCase()} · {item.account_name}</Text>
                <Text style={styles.muted}>{item.broker_id} · Qty {numeric(item.quantity)} · Entry {numeric(item.entry_price)}</Text>
              </View>
              <View style={styles.right}>
                <Text style={styles.mark}>{numeric(item.mark_price)}</Text>
                <Text style={styles.pnl}>P/L {numeric(item.unrealized_pnl)}</Text>
              </View>
            </View>
          )}
          ListEmptyComponent={<Text style={styles.muted}>{error ? "Positions could not be loaded." : "No broker-confirmed open positions were returned for accounts assigned to portfolio reporting."}</Text>}
          contentContainerStyle={positions.length ? undefined : styles.empty}
          onRefresh={() => void load()}
          refreshing={refreshing}
        />
      )}
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: colors.bgPrimary, padding: 16 },
  heading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", marginBottom: 12 },
  title: { color: colors.textPrimary, fontSize: 20, fontWeight: "700" },
  refresh: { color: colors.accent, fontSize: 12, fontWeight: "700" },
  row: { flexDirection: "row", justifyContent: "space-between", paddingVertical: 13, gap: 12 },
  symbol: { color: colors.textPrimary, fontWeight: "700" },
  side: { fontSize: 11, fontWeight: "600", marginTop: 3 },
  muted: { color: colors.textMuted, fontSize: 11, marginTop: 3 },
  right: { alignItems: "flex-end", justifyContent: "center" },
  mark: { color: colors.textPrimary, fontWeight: "600" },
  pnl: { color: colors.textMuted, fontSize: 11, marginTop: 3 },
  error: { color: colors.bearish, fontSize: 12, marginBottom: 8 },
  livePanel: { borderWidth: 1, borderColor: colors.border, borderRadius: 10, padding: 12, marginBottom: 12, gap: 5 },
  liveTitle: { color: colors.textPrimary, fontSize: 14, fontWeight: "700" },
  liveText: { color: colors.textMuted, fontSize: 11 },
  state: { flex: 1, alignItems: "center", justifyContent: "center", gap: 8 },
  empty: { flexGrow: 1, alignItems: "center", justifyContent: "center", padding: 24 },
});
