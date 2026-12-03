import React, { useEffect, useMemo, useState } from "react";
import { ActivityIndicator, Alert, Pressable, Text, TextInput, View, StyleSheet } from "react-native";
import {
  getQoinBrokerAccounts,
  getQoinBrokerReadiness,
  submitQoinOrder,
  type QoinBrokerAccount,
  type TickerQuote,
} from "@qoin/core";
import { colors } from "../theme";

export function OrderTicket({ symbol, quote }: { symbol: string; quote?: TickerQuote }) {
  const [accounts, setAccounts] = useState<QoinBrokerAccount[]>([]);
  const [selectedKey, setSelectedKey] = useState("");
  const [ready, setReady] = useState(false);
  const [side, setSide] = useState<"buy" | "sell">("buy");
  const [quantity, setQuantity] = useState("0.01");
  const [stop, setStop] = useState("");
  const [loading, setLoading] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [status, setStatus] = useState("");

  const account = useMemo(() => accounts.find(item => item.broker_id + ":" + item.account_id === selectedKey) ?? null, [accounts, selectedKey]);

  useEffect(() => {
    let active = true;
    getQoinBrokerAccounts().then(result => {
      if (!active) return;
      const eligible = result.items.filter(item => item.status === "active" && item.trading_enabled);
      setAccounts(eligible);
      setSelectedKey(current => eligible.some(item => item.broker_id + ":" + item.account_id === current)
        ? current : eligible[0] ? eligible[0].broker_id + ":" + eligible[0].account_id : "");
    }).catch(error => {
      if (active) setStatus(error instanceof Error ? error.message : "Could not load broker accounts.");
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, []);

  useEffect(() => {
    let active = true;
    setReady(false);
    if (!account) return () => { active = false; };
    getQoinBrokerReadiness([account.broker_id]).then(result => {
      if (active) setReady(Boolean(result.can_submit && result.dispatch_enabled &&
        result.items.some(item => item.id === account.broker_id && item.execution_ready)));
    }).catch(error => {
      if (active) setStatus(error instanceof Error ? error.message : "Broker readiness check failed.");
    });
    return () => { active = false; };
  }, [account?.broker_id, account?.account_id]);

  async function commit() {
    if (!account || !ready || submitting) return;
    const amount = Number(quantity), protectiveStop = Number(stop);
    if (!Number.isFinite(amount) || amount <= 0 || !Number.isFinite(protectiveStop) || protectiveStop <= 0) {
      setStatus("Enter a positive quantity and protective stop.");
      return;
    }
    setSubmitting(true);
    setStatus("");
    const clientOrderId = "qoin-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2);
    try {
      const receipt = await submitQoinOrder({
        broker_id: account.broker_id,
        order: {
          client_order_id: clientOrderId,
          account_id: account.account_id,
          instrument_id: symbol,
          side,
          order_type: "market",
          quantity: String(amount),
          reduce_only: false,
        },
        preflight: { protective_stop_price: String(protectiveStop) },
      });
      setStatus("Broker acknowledged " + receipt.broker_receipt.broker_order_id + " · " + receipt.broker_receipt.status);
      Alert.alert("Order acknowledged", "Broker order " + receipt.broker_receipt.broker_order_id + " was acknowledged. Check order reconciliation for fills.");
    } catch (error) {
      setStatus(error instanceof Error ? error.message : "Order was not confirmed. Reconcile before retrying.");
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <View style={styles.card} accessibilityRole="summary">
      <View style={styles.heading}>
        <Text style={styles.title}>Live trading</Text>
        <Text style={[styles.state, ready && styles.ready]}>{ready ? "READY" : "NOT READY"}</Text>
      </View>
      {loading ? <ActivityIndicator color={colors.textPrimary} /> : accounts.length === 0
        ? <Text style={styles.message}>No active trading-enabled broker account is linked to this Qoin profile.</Text>
        : <>
          <Text style={styles.label}>Broker account</Text>
          {accounts.map(item => {
            const key = item.broker_id + ":" + item.account_id;
            return <Pressable key={key} onPress={() => setSelectedKey(key)} style={[styles.account, selectedKey === key && styles.selected]}>
              <Text style={styles.accountText}>{item.account_name} · {item.broker_id.toUpperCase()} · {item.account_type}</Text>
            </Pressable>;
          })}
          <View style={styles.row}>
            <Pressable onPress={() => setSide("buy")} style={[styles.side, side === "buy" && styles.sideActive]}><Text style={styles.sideText}>Buy</Text></Pressable>
            <Pressable onPress={() => setSide("sell")} style={[styles.side, side === "sell" && styles.sideActive]}><Text style={styles.sideText}>Sell</Text></Pressable>
          </View>
          <Text style={styles.label}>Quantity</Text>
          <TextInput value={quantity} onChangeText={setQuantity} keyboardType="decimal-pad" style={styles.input} placeholder="0.01" placeholderTextColor={colors.textMuted} />
          <Text style={styles.label}>Protective stop price</Text>
          <TextInput value={stop} onChangeText={setStop} keyboardType="decimal-pad" style={styles.input} placeholder="Required" placeholderTextColor={colors.textMuted} />
          <Pressable disabled={!ready || submitting || !account} onPress={commit} style={[styles.commit, (!ready || submitting || !account) && styles.disabled]}>
            {submitting ? <ActivityIndicator color="#102016" /> : <Text style={styles.commitText}>Commit trade</Text>}
          </Pressable>
        </>}
      {status ? <Text style={styles.message}>{status}</Text> : null}
      <Text style={styles.footnote}>Real broker orders are subject to fresh quotes, margin and portfolio risk checks. Reconcile an uncertain order before retrying.</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  card: { backgroundColor: colors.bgSecondary, borderRadius: 12, padding: 14, marginTop: 12, gap: 9 },
  heading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  title: { color: colors.textPrimary, fontSize: 14, fontWeight: "700" },
  state: { color: "#d6b66d", fontSize: 10, fontWeight: "800" },
  ready: { color: "#9de4b0" },
  label: { color: colors.textMuted, fontSize: 11, fontWeight: "600" },
  account: { padding: 10, borderWidth: 1, borderColor: "#345440", borderRadius: 9 },
  selected: { borderColor: "#9de4b0", backgroundColor: "#17291e" },
  accountText: { color: colors.textPrimary, fontSize: 12 },
  row: { flexDirection: "row", gap: 8 },
  side: { flex: 1, padding: 10, borderRadius: 9, borderWidth: 1, borderColor: "#345440", alignItems: "center" },
  sideActive: { backgroundColor: "#254b32", borderColor: "#9de4b0" },
  sideText: { color: colors.textPrimary, fontWeight: "700" },
  input: { color: colors.textPrimary, borderWidth: 1, borderColor: "#345440", borderRadius: 9, padding: 10, fontSize: 13 },
  commit: { backgroundColor: "#9de4b0", borderRadius: 20, padding: 12, alignItems: "center" },
  commitText: { color: "#102016", fontWeight: "800" },
  disabled: { opacity: 0.4 },
  message: { color: colors.textPrimary, fontSize: 11, lineHeight: 16 },
  footnote: { color: colors.textMuted, fontSize: 10, lineHeight: 15 },
});
