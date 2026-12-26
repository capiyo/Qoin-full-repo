import React, { useCallback, useEffect, useState } from "react";
import { ActivityIndicator, Pressable, ScrollView, StyleSheet, View } from "react-native";
import { Text } from "../components/Typography";
import { SafeAreaView } from "react-native-safe-area-context";
import { getQoinPaymentHistory, getQoinWalletBalance, subscribeQoinAuth, type QoinPaymentTransaction, type QoinWalletBalance } from "@qoin/core";

type Props = { onAuthRequested: () => void; onBack?: () => void };
const money = (value: number) => new Intl.NumberFormat("en-KE", { maximumFractionDigits: 0 }).format(value);

export function WalletScreen({ onAuthRequested, onBack }: Props) {
  const [signedIn, setSignedIn] = useState(false);
  const [balance, setBalance] = useState<QoinWalletBalance | null>(null);
  const [history, setHistory] = useState<QoinPaymentTransaction[]>([]);
  const [loading, setLoading] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState("");

  const refresh = useCallback(async () => {
    setError("");
    setRefreshing(true);
    try {
      const [nextBalance, nextHistory] = await Promise.all([getQoinWalletBalance(), getQoinPaymentHistory()]);
      setBalance(nextBalance);
      setHistory(nextHistory.items);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "Wallet data is unavailable.");
    } finally {
      setRefreshing(false);
      setLoading(false);
    }
  }, []);

  useEffect(() => subscribeQoinAuth(user => setSignedIn(Boolean(user))), []);
  useEffect(() => {
    if (!signedIn) {
      setBalance(null);
      setHistory([]);
      setLoading(false);
      return;
    }
    setLoading(true);
    void refresh();
  }, [signedIn, refresh]);

  return (
    <SafeAreaView style={styles.screen}>
      <ScrollView contentContainerStyle={styles.content}>
        {onBack ? <Pressable accessibilityRole="button" onPress={onBack} style={styles.back}><Text style={styles.link}>‹ Back to research</Text></Pressable> : null}
        <Text style={styles.eyebrow}>YOUR QOIN ACCOUNT</Text>
        <Text style={styles.title}>Wallet</Text>
        <Text style={styles.subtitle}>Read-only wallet status. Payment actions are disabled in this mock/demo parity build.</Text>
        {!signedIn ? (
          <View style={styles.card}>
            <Text style={styles.body}>Sign in to access your wallet data.</Text>
            <Pressable style={styles.primary} onPress={onAuthRequested}><Text style={styles.primaryText}>Sign in</Text></Pressable>
          </View>
        ) : (
          <>
            <View style={styles.balance}>
              <Text style={styles.muted}>Available balance</Text>
              <Text style={styles.amount}>{balance ? "KES " + money(balance.available_kes ?? balance.balance_kes) : loading ? "Loading…" : "Unavailable"}</Text>
              {balance?.reserved_kes ? <Text style={styles.hint}>Reserved withdrawals · KES {money(balance.reserved_kes)}</Text> : null}
              {balance?.total_kes !== undefined ? <Text style={styles.hint}>Total wallet funds · KES {money(balance.total_kes)}</Text> : null}
            </View>
            <View style={styles.card}>
              <View style={styles.historyHead}>
                <Text style={styles.section}>Transactions</Text>
                <Pressable accessibilityRole="button" disabled={refreshing} onPress={() => void refresh()}>
                  {refreshing ? <ActivityIndicator color="#F0B90B" /> : <Text style={styles.link}>Refresh</Text>}
                </Pressable>
              </View>
              {error ? <Text accessibilityRole="alert" style={styles.error}>{error}</Text> : null}
              {loading && !history.length ? <Text style={styles.hint}>Loading wallet history…</Text> : history.length ? history.map(item => (
                <View key={item.id} style={styles.transaction}>
                  <View style={{ flex: 1 }}>
                    <Text style={styles.body}>{item.type === "deposit" ? "M-Pesa deposit" : "M-Pesa withdrawal"} · KES {money(item.amount_kes)}</Text>
                    <Text style={styles.hint}>{item.phone_number} · {item.created_at ? new Date(item.created_at).toLocaleDateString() : ""}</Text>
                    {item.manual_reconciliation_required ? <Text style={styles.error}>Manual provider reconciliation required.</Text> : null}
                    {item.status === "unknown" ? <Text style={styles.hint}>Provider outcome is being verified.</Text> : null}
                    {item.wallet_reversed ? <Text style={styles.success}>Provider reversal reconciled to wallet.</Text> : null}
                  </View>
                  <Text style={styles.status}>{item.status.toUpperCase()}</Text>
                </View>
              )) : !loading && !error ? <Text style={styles.hint}>No wallet transactions were returned.</Text> : null}
            </View>
            <Text style={styles.hint}>Deposits and withdrawals cannot be initiated from this build. No payment request is sent.</Text>
          </>
        )}
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: "#0B0E11" },
  content: { padding: 18, paddingBottom: 28, gap: 14 },
  back: { alignSelf: "flex-start", paddingVertical: 5 },
  eyebrow: { color: "#F0B90B", fontSize: 10, fontWeight: "800", letterSpacing: 1.2 },
  title: { color: "#EAECEF", fontSize: 26, fontWeight: "700" },
  subtitle: { color: "#848E9C", fontSize: 12, marginTop: -8 },
  balance: { backgroundColor: "transparent", padding: 18 },
  muted: { color: "#848E9C", fontSize: 12 },
  amount: { color: "#EAECEF", fontSize: 30, fontWeight: "700", marginTop: 8 },
  card: { backgroundColor: "transparent", padding: 16, gap: 12 },
  hint: { color: "#848E9C", fontSize: 11, lineHeight: 17 },
  body: { color: "#EAECEF", fontSize: 13 },
  primary: { backgroundColor: "#F0B90B", padding: 14, borderRadius: 24, alignItems: "center" },
  primaryText: { color: "#181A20", fontWeight: "800" },
  error: { color: "#F6465D", fontSize: 12 },
  success: { color: "#0ECB81", fontSize: 12 },
  historyHead: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  section: { color: "#EAECEF", fontWeight: "700", fontSize: 16 },
  link: { color: "#F0B90B", fontSize: 12 },
  transaction: { flexDirection: "row", alignItems: "center", gap: 10, paddingVertical: 12 },
  status: { color: "#F0B90B", fontSize: 9, fontWeight: "700" },
});
