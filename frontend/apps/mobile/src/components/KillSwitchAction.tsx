import React, { useCallback, useEffect, useState } from "react";
import { Alert, Pressable, Text } from "react-native";
import { engageQoinKillSwitch, getQoinKillSwitch, releaseQoinKillSwitch, type QoinKillSwitchState } from "@qoin/core";

/** Owner kill switch. Engaging is one tap; releasing needs confirmation. */
export function KillSwitchAction({ signedIn }: { signedIn: boolean }) {
  const [state, setState] = useState<QoinKillSwitchState | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(() => {
    getQoinKillSwitch().then(setState).catch(() => setState(null));
  }, []);

  useEffect(() => {
    if (!signedIn) { setState(null); return; }
    refresh();
    const timer = setInterval(refresh, 15000);
    return () => clearInterval(timer);
  }, [signedIn, refresh]);

  if (!signedIn) return null;

  const run = async (action: () => Promise<QoinKillSwitchState>) => {
    setBusy(true);
    try {
      setState(await action());
    } catch (error) {
      setState(null);
      Alert.alert("Kill switch not confirmed", error instanceof Error ? error.message : "Check your connection and try again.");
    } finally {
      setBusy(false);
    }
  };

  const onPress = () => {
    // Unknown state always engages: the safe direction.
    if (!state?.owner.engaged) { void run(engageQoinKillSwitch); return; }
    Alert.alert("Release kill switch?", "New entries will be allowed again.", [
      { text: "Cancel", style: "cancel" },
      { text: "Release", style: "destructive", onPress: () => void run(releaseQoinKillSwitch) },
    ]);
  };

  const label = busy ? "…" : !state ? "Kill ?" : state.owner.engaged ? "Killed" : state.engaged ? "Global kill" : "Kill";
  return (
    <Pressable accessibilityRole="button" accessibilityLabel={`Kill switch: ${label}`} disabled={busy} onPress={onPress} style={{ flex: 1, height: 32, alignItems: "center", justifyContent: "center" }}>
      <Text style={{ fontSize: 10, fontWeight: "700", color: state?.engaged ? "#F6465D" : "#EAECEF" }}>{label}</Text>
    </Pressable>
  );
}
