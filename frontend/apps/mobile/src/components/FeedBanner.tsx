import React from "react";
import { View, StyleSheet } from "react-native";
import { Text } from "./Typography";
import type { FeedStatus } from "@qoin/core";
import { colors } from "../theme";

export function FeedBanner({ status }: { status: FeedStatus }) {
  if (status === "live" || status === "connecting") return null;
  const isStale = status === "stale";
  return (
    <View
      style={[
        styles.banner,
        { borderColor: "transparent", backgroundColor: "transparent" },
      ]}
    >
      <Text style={{ color: isStale ? colors.warning : colors.bearish, fontSize: 12, fontWeight: "600" }}>
        {isStale ? "Price data may be delayed — last update over 5s ago." : "Disconnected. Reconnecting…"}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  banner: { borderWidth: 0, borderRadius: 0, padding: 10, marginBottom: 12 },
});
