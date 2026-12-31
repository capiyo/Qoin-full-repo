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

  return <section className="account-page-card qoin-replay-cost-panel" aria-label="Historical replay cost schedule">
    <div className="coverage-heading">
      <div><p className="eyebrow">HISTORICAL REPLAY</p><h3>Effective trading costs</h3>
        <p>Immutable cost schedule captured by the original run. Replay reads this snapshot; it does not recalculate changed provider defaults.</p>
      </div>
      {runs.length ? <label className="qoin-replay-run-select">Saved run
        <select value={selectedId} onChange={(event) => setSelectedId(event.target.value)}>
          {runs.map((run) => <option key={run.run_id} value={run.run_id}>{run.provider || run.config?.provider || run.config?.broker_id || "Replay"} · {run.symbol || run.run_id}</option>)}
        </select>
      </label> : null}
    </div>
    {status ? <p role="status" className="disclaimer">{status}</p> : null}
    {loading ? <p className="disclaimer">Loading saved cost snapshot…</p> : null}
    {schedule ? <>
      <div className="qoin-replay-cost-meta"><strong>{schedule.provider_id}</strong><span>{title}</span><small>Run {summary?.run_id}</small></div>
      <div className="qoin-replay-cost-grid">
        {fields.map(([key, label]) => {
          const field = schedule[key] as QoinCostField;
          return <article className="qoin-replay-cost-item" key={key}>
            <div className="qoin-replay-cost-title"><strong>{label}</strong>
              {field.source ? <span className={field.source === "published" ? "qoin-cost-source published" : "qoin-cost-source assumed"}>{field.source}</span> : null}
            </div>
            <strong className="qoin-replay-cost-value">{displayValue(field)}</strong>
            <small>Override: {field.override_level?.replaceAll("_", " ") || "—"}</small>
            <p>{field.source_reference || "No source reference was recorded."}</p>
          </article>;
        })}
      </div>
    </> : null}
  </section>;
}
