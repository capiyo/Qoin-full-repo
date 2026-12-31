import { useEffect, useMemo, useState } from "react";
import {
  getQoinBacktestRunSummary,
  getQoinBacktestRuns,
  type QoinBacktestRunSummary,
  type QoinCostField,
  type QoinProviderCostSchedule,
} from "@qoin/core";

type Props = { authenticated: boolean };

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
    </> : null}
  </section>;
}
