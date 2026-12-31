import React, { useEffect, useState } from "react";
import { Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import {
  getQoinBacktestRunSummary,
  getQoinBacktestRuns,
  type QoinBacktestRunSummary,
  type QoinCostField,
  type QoinProviderCostSchedule,
} from "@qoin/core";

type Props = { visible: boolean; authenticated: boolean };
const fields: Array<[keyof Omit<QoinProviderCostSchedule, "provider_id" | "instrument_id" | "account_id">, string]> = [
  ["commission", "Commission"], ["spread", "Spread"], ["slippage", "Slippage"],
  ["leverage", "Leverage"], ["initial_margin", "Initial margin"],
  ["maintenance_margin", "Maintenance margin"], ["funding", "Funding"],
];
function displayValue(field: QoinCostField): string {
  if (field.availability !== "available" || field.value == null) {
    return field.availability === "not_applicable" ? "Not applicable" : "Unavailable";
  }
  return `${field.value} ${field.unit.replaceAll("_", " ")}`;
}

export default function ReplayCostPanel({ visible, authenticated }: Props) {
  const [runs, setRuns] = useState<QoinBacktestRunSummary[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [summary, setSummary] = useState<QoinBacktestRunSummary | null>(null);
  const [status, setStatus] = useState("");
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    let active = true;
    if (!visible) return () => { active = false; };
    if (!authenticated) {
      setRuns([]); setSelectedId(""); setSummary(null);
      setStatus("Sign in to view saved replay costs.");
      return () => { active = false; };
    }
    setStatus("Loading saved replay runs…");
    void getQoinBacktestRuns(50).then((result) => {
      if (!active) return;
      setRuns(result.runs);
      setSelectedId(result.runs[0]?.run_id || "");
      setStatus(result.runs.length ? "" : "No saved historical replay runs yet.");
    }).catch((error: unknown) => {
      if (active) setStatus(error instanceof Error ? error.message : "Replay history is unavailable.");
    });
    return () => { active = false; };
  }, [visible, authenticated]);

  useEffect(() => {
    let active = true;
    if (!visible || !selectedId) { setSummary(null); return () => { active = false; }; }
    setLoading(true);
    void getQoinBacktestRunSummary(selectedId).then((result) => {
      if (active) { setSummary(result); setStatus(""); }
    }).catch((error: unknown) => {
      if (active) { setSummary(null); setStatus(error instanceof Error ? error.message : "Replay details are unavailable."); }
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [visible, selectedId]);

  if (!visible) return null;
  const schedule = summary?.provider_cost_schedule;
  return <View style={styles.panel} accessibilityLabel="Historical replay cost schedule">
    <Text style={styles.eyebrow}>HISTORICAL REPLAY</Text>
    <Text style={styles.title}>Effective trading costs</Text>
    <Text style={styles.description}>Immutable cost snapshot from the original run. Replay never silently recalculates changed provider defaults.</Text>
    {runs.length ? <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.runList}>
      {runs.map((run) => <Pressable key={run.run_id} onPress={() => setSelectedId(run.run_id)} style={[styles.runChip, selectedId === run.run_id && styles.runChipSelected]}>
        <Text style={[styles.runChipText, selectedId === run.run_id && styles.runChipTextSelected]}>{run.provider || run.config?.provider || run.config?.broker_id || "Replay"} · {run.symbol || run.run_id.slice(0, 12)}</Text>
      </Pressable>)}
    </ScrollView> : null}
    {status ? <Text accessibilityLiveRegion="polite" style={styles.status}>{status}</Text> : null}
    {loading ? <Text style={styles.status}>Loading saved cost snapshot…</Text> : null}
    {schedule ? <>
      <Text style={styles.meta}>{schedule.provider_id} · {schedule.instrument_id}</Text>
      {fields.map(([key, label]) => {
        const field = schedule[key] as QoinCostField;
        return <View key={key} style={styles.costRow}>
          <View style={styles.rowTop}>
            <Text style={styles.label}>{label}</Text>
            {field.source ? <Text style={[styles.source, field.source === "published" ? styles.published : styles.assumed]}>{field.source.toUpperCase()}</Text> : null}
          </View>
          <Text style={styles.value}>{displayValue(field)}</Text>
          <Text style={styles.override}>Override: {field.override_level?.replaceAll("_", " ") || "—"}</Text>
          <Text style={styles.reference}>{field.source_reference || "No source reference recorded."}</Text>
        </View>;
      })}
    </> : null}
  </View>;
}

const styles = StyleSheet.create({
  panel: { marginHorizontal: 14, marginTop: 12, marginBottom: 14, padding: 14, borderRadius: 14, borderWidth: 1, borderColor: "#303843", backgroundColor: "#10151B", gap: 8 },
  eyebrow: { color: "#F0B90B", fontSize: 10, fontWeight: "700", letterSpacing: 1.2 },
  title: { color: "#F4F6F8", fontSize: 18, fontWeight: "700" },
  description: { color: "#AAB3BF", fontSize: 12, lineHeight: 18 },
  runList: { gap: 7, paddingVertical: 4 },
  runChip: { paddingHorizontal: 10, paddingVertical: 8, borderRadius: 16, borderWidth: 1, borderColor: "#39424E", backgroundColor: "#171E27" },
  runChipSelected: { borderColor: "#F0B90B", backgroundColor: "#292514" },
  runChipText: { color: "#AAB3BF", fontSize: 11 },
  runChipTextSelected: { color: "#F0B90B", fontWeight: "700" },
  status: { color: "#AAB3BF", fontSize: 12, lineHeight: 18 },
  meta: { color: "#F0B90B", fontSize: 12, fontWeight: "700" },
  costRow: { paddingVertical: 10, borderTopWidth: 1, borderTopColor: "#29313B", gap: 4 },
  rowTop: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  label: { color: "#E7EBEF", fontSize: 13, fontWeight: "700" },
  source: { fontSize: 9, fontWeight: "800", paddingHorizontal: 7, paddingVertical: 3, overflow: "hidden", borderRadius: 8 },
  published: { color: "#9BE2B0", backgroundColor: "#183326" },
  assumed: { color: "#FFD36A", backgroundColor: "#3A2D13" },
  value: { color: "#FFFFFF", fontSize: 14, fontWeight: "700" },
  override: { color: "#AAB3BF", fontSize: 11 },
  reference: { color: "#8D98A6", fontSize: 10, lineHeight: 15 },
});
