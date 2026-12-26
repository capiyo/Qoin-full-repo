import React from "react";
import { StyleSheet, View } from "react-native";
import { Text } from "./Typography";

type Props = { symbol: string; quote?: unknown };

/**
 * Safety boundary for the mock/demo mobile parity build.
 * This component intentionally has no broker, order, payment or reconciliation imports.
 */
export function OrderTicket({ symbol }: Props) {
  return (
    <View accessibilityLabel={"Live order entry disabled for " + symbol} style={styles.notice}>
      <Text style={styles.title}>LIVE EXECUTION DISABLED</Text>
      <Text style={styles.copy}>This mobile parity build is research-only. Broker order submission is disabled; no real orders are sent from this screen.</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  notice: { gap: 5, paddingVertical: 10, paddingHorizontal: 12, borderWidth: 1, borderColor: "#2B3139", backgroundColor: "#181A20" },
  title: { color: "#F0B90B", fontSize: 9, fontWeight: "800", letterSpacing: 0.8 },
  copy: { color: "#848E9C", fontSize: 10, lineHeight: 15 },
});
