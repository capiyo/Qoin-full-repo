import React, { useEffect, useState } from "react";
import { Pressable, ScrollView, StyleSheet, Text, TextInput, View } from "react-native";
import {
  getQoinBacktestRunSummary,
  getQoinBacktestRuns,
  getQoinAccountCostOverrides,
  putQoinAccountCostOverrides,
  type QoinBacktestRunSummary,
  type QoinCostField,
  type QoinProviderCostSchedule,
  type QoinProviderCostOverrides,
} from "@qoin/core";

type Props = { visible: boolean; authenticated: boolean };
const overrideFields: Array<[keyof QoinProviderCostOverrides, string, keyof QoinProviderCostSchedule]> = [
  ["commission_bps", "Commission · bps", "commission"],
  ["spread_bps", "Spread · bps", "spread"],
  ["slippage_bps", "Slippage · bps", "slippage"],
  ["leverage", "Leverage · x", "leverage"],
  ["initial_margin_ratio", "Initial margin · ratio", "initial_margin"],
  ["maintenance_margin_ratio", "Maintenance margin · ratio", "maintenance_margin"],
  ["funding_bps_per_interval", "Funding · bps / interval", "funding"],
];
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
  const [accountOverrideValues, setAccountOverrideValues] = useState<Record<keyof QoinProviderCostOverrides, string>>({
    commission_bps: "", spread_bps: "", slippage_bps: "", leverage: "",
    initial_margin_ratio: "", maintenance_margin_ratio: "", funding_bps_per_interval: "",
  });
  const [accountOverrideStatus, setAccountOverrideStatus] = useState("");
  const [accountOverrideSaving, setAccountOverrideSaving] = useState(false);
  const schedule = summary?.provider_cost_schedule;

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

  useEffect(() => {
    let active = true;
    if (!visible || !schedule?.account_id) {
      setAccountOverrideValues({ commission_bps: "", spread_bps: "", slippage_bps: "", leverage: "", initial_margin_ratio: "", maintenance_margin_ratio: "", funding_bps_per_interval: "" });
      setAccountOverrideStatus("");
      return () => { active = false; };
    }
    void getQoinAccountCostOverrides(schedule.provider_id, schedule.account_id).then((result) => {
      if (!active) return;
      const value = result.cost_overrides;
      setAccountOverrideValues({
        commission_bps: value.commission_bps == null ? "" : String(value.commission_bps),
        spread_bps: value.spread_bps == null ? "" : String(value.spread_bps),
        slippage_bps: value.slippage_bps == null ? "" : String(value.slippage_bps),
        leverage: value.leverage == null ? "" : String(value.leverage),
        initial_margin_ratio: value.initial_margin_ratio == null ? "" : String(value.initial_margin_ratio),
        maintenance_margin_ratio: value.maintenance_margin_ratio == null ? "" : String(value.maintenance_margin_ratio),
        funding_bps_per_interval: value.funding_bps_per_interval == null ? "" : String(value.funding_bps_per_interval),
      });
      setAccountOverrideStatus("");
    }).catch((error: unknown) => {
      if (active) setAccountOverrideStatus(error instanceof Error ? error.message : "Account overrides are unavailable.");
    });
    return () => { active = false; };
  }, [visible, schedule?.provider_id, schedule?.account_id]);

  async function saveAccountOverrides() {
    if (!schedule?.account_id) return;
    const parse = (key: keyof QoinProviderCostOverrides): number | null => {
      const raw = accountOverrideValues[key].trim();
      return raw === "" ? null : Number(raw);
    };
    const overrides: QoinProviderCostOverrides = {
      commission_bps: parse("commission_bps"),
      spread_bps: parse("spread_bps"),
      slippage_bps: parse("slippage_bps"),
      leverage: parse("leverage"),
      initial_margin_ratio: parse("initial_margin_ratio"),
      maintenance_margin_ratio: parse("maintenance_margin_ratio"),
      funding_bps_per_interval: parse("funding_bps_per_interval"),
    };
    // Do not resubmit a stale value for a field that this instrument marks unavailable.
    for (const [key, , costKey] of overrideFields) {
      if ((schedule[costKey] as QoinCostField).availability !== "available") overrides[key] = null;
    }
    if (Object.values(overrides).some((value) => value != null && !Number.isFinite(value))) {
      setAccountOverrideStatus("Every populated override must be a finite number.");
      return;
    }
    setAccountOverrideSaving(true);
    try {
      await putQoinAccountCostOverrides(schedule.provider_id, schedule.account_id, overrides);
      setAccountOverrideStatus("Saved for future runs. This historical run remains unchanged.");
    } catch (error) {
      setAccountOverrideStatus(error instanceof Error ? error.message : "Account overrides could not be saved.");
    } finally {
      setAccountOverrideSaving(false);
    }
  }

  if (!visible) return null;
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
      {schedule.account_id ? <View style={styles.accountEditor}>
        <Text style={styles.accountEditorTitle}>Account-level overrides</Text>
        <Text style={styles.reference}>Saved to this linked account in MongoDB. Blank fields inherit provider defaults. Changes apply to future runs only.</Text>
        {overrideFields.map(([key, label, costKey]) => {
          const field = schedule[costKey] as QoinCostField;
          const disabled = field.availability !== "available";
          return <View key={key} style={styles.overrideInputRow}>
            <Text style={styles.override}>{label}{disabled ? " · unavailable" : ""}</Text>
            <TextInput
              accessibilityLabel={label}
              value={accountOverrideValues[key]}
              onChangeText={(value) => setAccountOverrideValues(current => ({ ...current, [key]: value }))}
              keyboardType={key === "funding_bps_per_interval" ? "numbers-and-punctuation" : "decimal-pad"}
              editable={!disabled}
              style={[styles.overrideInput, disabled && styles.overrideInputDisabled]}
            />
          </View>;
        })}
        <Pressable accessibilityRole="button" disabled={accountOverrideSaving} onPress={() => void saveAccountOverrides()} style={styles.saveOverrides}>
          <Text style={styles.saveOverridesText}>{accountOverrideSaving ? "Saving…" : "Save account overrides"}</Text>
        </Pressable>
        {accountOverrideStatus ? <Text accessibilityLiveRegion="polite" style={styles.status}>{accountOverrideStatus}</Text> : null}
      </View> : null}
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
  accountEditor: { marginTop: 12, paddingTop: 12, borderTopWidth: 1, borderTopColor: "#303843", gap: 8 },
  accountEditorTitle: { color: "#F4F6F8", fontSize: 14, fontWeight: "700" },
  overrideInputRow: { gap: 4 },
  overrideInput: { paddingHorizontal: 10, paddingVertical: 8, borderRadius: 8, borderWidth: 1, borderColor: "#39424E", color: "#F4F6F8", backgroundColor: "#171E27", fontSize: 13 },
  overrideInputDisabled: { opacity: 0.45 },
  saveOverrides: { alignSelf: "flex-start", paddingHorizontal: 12, paddingVertical: 9, borderRadius: 8, backgroundColor: "#F0B90B" },
  saveOverridesText: { color: "#10151B", fontWeight: "700", fontSize: 12 },
});
