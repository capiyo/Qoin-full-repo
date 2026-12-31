import { useEffect, useMemo, useState } from "react";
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

type Props = { authenticated: boolean };

const overrideFields: Array<[keyof QoinProviderCostOverrides, string, keyof QoinProviderCostSchedule]> = [
  ["commission_bps", "Commission (bps)", "commission"],
  ["spread_bps", "Spread (bps)", "spread"],
  ["slippage_bps", "Slippage (bps)", "slippage"],
  ["leverage", "Leverage (x)", "leverage"],
  ["initial_margin_ratio", "Initial margin (ratio)", "initial_margin"],
  ["maintenance_margin_ratio", "Maintenance margin (ratio)", "maintenance_margin"],
  ["funding_bps_per_interval", "Funding (bps / interval)", "funding"],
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

export default function ReplayCostPanel({ authenticated }: Props) {
  const [runs, setRuns] = useState<QoinBacktestRunSummary[]>([]);
  const [selectedId, setSelectedId] = useState("");
  const [summary, setSummary] = useState<QoinBacktestRunSummary | null>(null);
  const [status, setStatus] = useState("Loading saved replay runs…");
  const [loading, setLoading] = useState(false);
  const [accountOverrideValues, setAccountOverrideValues] = useState<Record<keyof QoinProviderCostOverrides, string>>({
    commission_bps: "", spread_bps: "", slippage_bps: "", leverage: "",
    initial_margin_ratio: "", maintenance_margin_ratio: "", funding_bps_per_interval: "",
  });
  const [accountOverrideStatus, setAccountOverrideStatus] = useState("");
  const [accountOverrideSaving, setAccountOverrideSaving] = useState(false);

  useEffect(() => {
    let active = true;
    if (!authenticated) {
      setRuns([]);
      setSelectedId("");
      setSummary(null);
      setStatus("Sign in to view your saved replay cost schedules.");
      return () => { active = false; };
    }
    void getQoinBacktestRuns(50).then((result) => {
      if (!active) return;
      setRuns(result.runs);
      setSelectedId(result.runs[0]?.run_id || "");
      setStatus(result.runs.length ? "" : "No saved historical replay runs are available yet.");
    }).catch((error: unknown) => {
      if (active) setStatus(error instanceof Error ? error.message : "Replay history is unavailable.");
    });
    return () => { active = false; };
  }, [authenticated]);

  useEffect(() => {
    let active = true;
    if (!selectedId) { setSummary(null); return () => { active = false; }; }
    setLoading(true);
    void getQoinBacktestRunSummary(selectedId).then((result) => {
      if (!active) return;
      setSummary(result);
      setStatus("");
    }).catch((error: unknown) => {
      if (active) { setSummary(null); setStatus(error instanceof Error ? error.message : "Replay details are unavailable."); }
    }).finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [selectedId]);

  const schedule = summary?.provider_cost_schedule;
  useEffect(() => {
    let active = true;
    if (!schedule?.account_id) {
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
  }, [schedule?.provider_id, schedule?.account_id]);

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
      setAccountOverrideStatus("Account overrides saved. They apply to future runs; this saved run remains unchanged.");
    } catch (error) {
      setAccountOverrideStatus(error instanceof Error ? error.message : "Account overrides could not be saved.");
    } finally {
      setAccountOverrideSaving(false);
    }
  }

  const title = useMemo(() => {
    const run = runs.find((item) => item.run_id === selectedId);
    return run?.symbol || summary?.symbol || schedule?.instrument_id || selectedId;
  }, [runs, selectedId, summary, schedule]);

  return <section className="account-page-card qoin-replay-cost-panel" aria-label="Historical replay cost schedule" style={{ marginTop: 14, padding: 16, border: "1px solid #303843", borderRadius: 12, background: "#10151B" }}>
    <div className="coverage-heading">
      <div><p className="eyebrow">HISTORICAL REPLAY</p><h3>Effective trading costs</h3>
        <p>Immutable cost schedule captured by the original run. Replay reads this snapshot; it does not recalculate changed provider defaults.</p>
      </div>
      {runs.length ? <label className="qoin-replay-run-select" style={{ display: "grid", gap: 5, color: "#AAB3BF", fontSize: 12 }}>Saved run
        <select style={{ minWidth: 180, padding: "8px 10px", borderRadius: 8, color: "#F4F6F8", background: "#171E27", border: "1px solid #39424E" }} value={selectedId} onChange={(event) => setSelectedId(event.target.value)}>
          {runs.map((run) => <option key={run.run_id} value={run.run_id}>{run.provider || run.config?.provider || run.config?.broker_id || "Replay"} · {run.symbol || run.run_id}</option>)}
        </select>
      </label> : null}
    </div>
    {status ? <p role="status" className="disclaimer">{status}</p> : null}
    {loading ? <p className="disclaimer">Loading saved cost snapshot…</p> : null}
    {schedule ? <>
      <div className="qoin-replay-cost-meta" style={{ display: "flex", flexWrap: "wrap", gap: 12, alignItems: "center", marginTop: 12, color: "#F0B90B" }}><strong>{schedule.provider_id}</strong><span>{title}</span><small>Run {summary?.run_id}</small></div>
      <div className="qoin-replay-cost-grid" style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(190px, 1fr))", gap: 10, marginTop: 12 }}>
        {fields.map(([key, label]) => {
          const field = schedule[key] as QoinCostField;
          return <article className="qoin-replay-cost-item" key={key} style={{ padding: 12, border: "1px solid #303843", borderRadius: 10, background: "#0B0E11" }}>
            <div className="qoin-replay-cost-title" style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}><strong>{label}</strong>
              {field.source ? <span className={field.source === "published" ? "qoin-cost-source published" : "qoin-cost-source assumed"} style={{ color: field.source === "published" ? "#9BE2B0" : "#FFD36A", background: field.source === "published" ? "#183326" : "#3A2D13", borderRadius: 8, padding: "3px 7px", fontSize: 10, fontWeight: 800 }}>{field.source}</span> : null}
            </div>
            <strong className="qoin-replay-cost-value" style={{ display: "block", marginTop: 8, color: "#FFFFFF", fontSize: 14 }}>{displayValue(field)}</strong>
            <small style={{ display: "block", marginTop: 5, color: "#AAB3BF" }}>Override: {field.override_level?.replaceAll("_", " ") || "—"}</small>
            <p style={{ color: "#8D98A6", fontSize: 11, lineHeight: 1.5, overflowWrap: "anywhere" }}>{field.source_reference || "No source reference was recorded."}</p>
          </article>;
        })}
      </div>
      {schedule.account_id ? <div style={{ marginTop: 18, paddingTop: 14, borderTop: "1px solid #303843" }}>
        <strong style={{ color: "#F4F6F8" }}>Account-level overrides</strong>
        <p style={{ color: "#AAB3BF", fontSize: 12 }}>Saved to this linked account in MongoDB. Blank values inherit the provider/instrument schedule. These settings affect future runs only.</p>
        <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(180px, 1fr))", gap: 10 }}>
          {overrideFields.map(([key, label, costKey]) => {
            const field = schedule[costKey] as QoinCostField;
            const disabled = field.availability !== "available";
            return <label key={key} style={{ display: "grid", gap: 4, color: "#AAB3BF", fontSize: 11 }}>
              {label}{disabled ? " · unavailable" : ""}
              <input type="number" step="any" disabled={disabled} value={accountOverrideValues[key]}
                onChange={(event) => setAccountOverrideValues(current => ({ ...current, [key]: event.target.value }))}
                style={{ minWidth: 0, padding: "8px 9px", borderRadius: 7, color: "#F4F6F8", background: disabled ? "#15191F" : "#171E27", border: "1px solid #39424E" }} />
            </label>;
          })}
        </div>
        <button type="button" disabled={accountOverrideSaving} onClick={() => void saveAccountOverrides()}
          style={{ marginTop: 10, padding: "9px 13px", borderRadius: 8, border: 0, background: "#F0B90B", color: "#10151B", fontWeight: 700, cursor: "pointer" }}>
          {accountOverrideSaving ? "Saving…" : "Save account overrides"}
        </button>
        {accountOverrideStatus ? <p role="status" style={{ color: "#AAB3BF", fontSize: 12 }}>{accountOverrideStatus}</p> : null}
      </div> : null}
    </> : null}
  </section>;
}
