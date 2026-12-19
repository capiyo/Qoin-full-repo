import { useMemo, useState } from "react";

type RecordValue = Record<string, unknown>;
type SortKey = "ts_ms" | "price" | "quantity" | "realized_pnl";

function record(value: unknown): RecordValue {
  return value && typeof value === "object" && !Array.isArray(value) ? value as RecordValue : {};
}
function number(value: unknown): number | null {
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed : null;
}
function interval(value: unknown): string {
  if (!Array.isArray(value) || value.length !== 2) return "—";
  const low = number(value[0]);
  const high = number(value[1]);
  return low == null || high == null ? "—" : `${low.toFixed(3)} to ${high.toFixed(3)}`;
}

export default function BacktestDiagnosticsPanel({
  diagnostics,
  fills,
  decisions,
  onOpenDecision,
  currency,
  quantityLabel,
}: {
  diagnostics: unknown;
  fills: unknown[];
  decisions: Array<RecordValue>;
  onOpenDecision?: (decisionId:string) => void;
  currency: string;
  quantityLabel: string;
}) {
  const data = record(diagnostics);
  const bootstrap = record(data.bootstrap);
  const drawdown = Array.isArray(data.drawdown_series)
    ? data.drawdown_series.map(record).filter(point => number(point.drawdown_pct) != null)
    : [];
  const calibration = Array.isArray(data.calibration_bins)
    ? data.calibration_bins.map(record).filter(point=>number(point.mean_predicted_buy)!=null&&number(point.observed_buy_rate)!=null)
    : [];
  const calibrationPoints=calibration.map(point=>{
    const x=4+(number(point.mean_predicted_buy)||0)*92;
    const y=38-(number(point.observed_buy_rate)||0)*34;
    return {x,y};
  });
  const maximumDrawdown = Math.max(0, ...drawdown.map(point => number(point.drawdown_pct) || 0));
  const drawdownPoints = drawdown.map((point, index) => {
    const x = drawdown.length <= 1 ? 0 : index / (drawdown.length - 1) * 100;
    const y = 4 + ((number(point.drawdown_pct) || 0) / Math.max(maximumDrawdown, 0.000001)) * 32;
    return `${x.toFixed(2)},${y.toFixed(2)}`;
  }).join(" ");
  const [sortKey, setSortKey] = useState<SortKey>("ts_ms");
  const [descending, setDescending] = useState(true);
  const sortedFills = useMemo(() => {
    const rows = fills.map(record);
    rows.sort((left, right) => {
      const a = number(left[sortKey]);
      const b = number(right[sortKey]);
      const order = a == null && b == null ? 0 : a == null ? -1 : b == null ? 1 : a - b;
      return descending ? -order : order;
    });
    return rows.slice(0, 100);
  }, [fills, sortKey, descending]);
  const toggleSort = (key: SortKey) => {
    if (sortKey === key) setDescending(value => !value);
    else { setSortKey(key); setDescending(true); }
  };
  const metric = (label: string, value: unknown, suffix = "") => {
    const parsed = number(value);
    return <div key={label}><span>{label}</span><strong>{parsed == null ? "—" : parsed.toLocaleString(undefined, { maximumFractionDigits: 3 }) + suffix}</strong></div>;
  };

  return <section className="backtest-diagnostics-report" aria-label="Backtest diagnostics">
    <div className="backtest-progress-heading"><strong>Execution diagnostics</strong><span>Derived from the stored replay output</span></div>
    <div className="backtest-metrics">
      {metric("Sortino ratio", data.sortino_ratio)}
      {metric("Calmar ratio", data.calmar_ratio)}
      {metric("Average win", data.average_win, currency ? ` ${currency}` : "")}
      {metric("Average loss", data.average_loss, currency ? ` ${currency}` : "")}
      {metric("Expectancy", data.expectancy_per_exit_order, currency ? ` ${currency}` : "")}
      {metric("Average exposure", data.average_exposure_pct, "%")}
      {metric("Turnover", data.turnover, currency ? ` ${currency}` : "")}
      {metric("Cost share of gross P/L", data.cost_share_of_gross_pnl_pct, "%")}
      {metric("Longest drawdown", number(data.longest_drawdown_duration_ms) == null ? null : (number(data.longest_drawdown_duration_ms) || 0) / 3_600_000, " h")}
    </div>
    <section className="backtest-equity-report" aria-label="Drawdown chart">
      <div className="backtest-progress-heading"><strong>Drawdown curve</strong><span>{drawdown.length.toLocaleString()} stored points</span></div>
      {drawdown.length > 1
        ? <svg viewBox="0 0 100 42" role="img" aria-label={`Maximum observed drawdown ${maximumDrawdown.toFixed(2)} percent`} preserveAspectRatio="none">
            <line x1="0" y1="4" x2="100" y2="4" stroke="currentColor" opacity=".18" strokeWidth=".5"/>
            <polyline points={drawdownPoints} fill="none" stroke="#F0B90B" strokeWidth="1.35" vectorEffect="non-scaling-stroke" strokeLinejoin="round" strokeLinecap="round"/>
          </svg>
        : <p className="disclaimer">Drawdown series was not stored for this run.</p>}
    </section>
    <div className="backtest-fill-report">
      <div className="backtest-progress-heading"><strong>Seeded block-bootstrap 95% intervals</strong><span>{number(bootstrap.iterations)?.toLocaleString() || "—"} resamples · seed {String(bootstrap.seed ?? "—")}</span></div>
      <div className="backtest-metrics">
        <div><span>Return (%)</span><strong>{interval(bootstrap.return_ci_95_pct)}</strong></div>
        <div><span>Sharpe</span><strong>{interval(bootstrap.sharpe_ci_95)}</strong></div>
        <div><span>Win rate (%)</span><strong>{interval(bootstrap.win_rate_ci_95_pct)}</strong></div>
      </div>
    </div>
    <div className="backtest-fill-report">
      <div className="backtest-progress-heading"><strong>Pressure-share reliability</strong><span>{calibration.length} bins</span></div>
      {calibration.length
        ? <div className="backtest-metrics">{metric("Pressure-share Brier score", data.brier_score)}{metric("Calibration bins", calibration.length)}</div>
        : <p className="disclaimer">{String(data.calibration_status || "Pressure-share reliability is not available for this replay.")}</p>}
    </div>
    <section className="backtest-fill-report" aria-label="Uncalibrated pressure-share reliability chart">
      <div className="backtest-progress-heading"><strong>Calibration reliability</strong><span>Observed outcomes vs uncalibrated buy-pressure share</span></div>
      {calibrationPoints.length ? <svg viewBox="0 0 100 42" role="img" aria-label="Uncalibrated pressure-share reliability chart" preserveAspectRatio="none">
        <line x1="4" y1="38" x2="96" y2="4" stroke="currentColor" opacity=".35" strokeDasharray="2 2" strokeWidth=".7"/>
        <line x1="4" y1="38" x2="96" y2="38" stroke="currentColor" opacity=".18" strokeWidth=".5"/>
        {calibrationPoints.map((point,index)=><circle key={index} cx={point.x} cy={point.y} r="1.7" fill="#F0B90B"/>)}
      </svg> : <p className="disclaimer">A reliability curve appears when pressure-share scores and realized next-window outcomes are available.</p>}
    </section>
    {(() => {
      const walkForward = record(data.walk_forward);
      const folds = Array.isArray(walkForward.folds) ? walkForward.folds.map(record) : [];
      const sweep = record(data.parameter_sweep);
      const trials = Array.isArray(sweep.trials) ? sweep.trials.map(record) : [];
      if (!folds.length && !trials.length && !walkForward.status && !sweep.status) return null;
      const completed = number(walkForward.completed_folds) ?? folds.length;
      const total = number(walkForward.total_folds) ?? folds.length;
      return <section className="backtest-fill-report" aria-label="Walk-forward and parameter sweep results">
        <div className="backtest-progress-heading"><strong>Walk-forward validation</strong><span>{completed}/{total} folds reported</span></div>
        {folds.length ? <div className="backtest-results-scroll"><table><thead><tr><th>Fold</th><th>Training</th><th>Evaluation</th><th>Result</th></tr></thead><tbody>
          {folds.map((fold,index)=><tr key={String(fold.index??index)}>
            <td>{String(fold.index??index+1)}</td>
            <td><span>In-sample</span><br/>{String(fold.train_start_ms??"—")} – {String(fold.train_end_ms??"—")}</td>
            <td><span>Out-of-sample</span><br/>{String(fold.evaluate_start_ms??"—")} – {String(fold.evaluate_end_ms??"—")}</td>
            <td>{String(record(fold.metrics).status??"Recorded")}</td>
          </tr>)}
        </tbody></table></div> : <p className="disclaimer">{String(walkForward.status??"Walk-forward execution has not been submitted for this run.")}</p>}
        <div className="backtest-progress-heading"><strong>Parameter sweep</strong><span>{trials.length} trials · in-sample only</span></div>
        {trials.length ? <div className="backtest-results-scroll"><table><thead><tr><th>Threshold</th><th>In-sample score</th></tr></thead><tbody>
          {trials.map((trial,index)=><tr key={index}><td>{String(trial.threshold??"—")}</td><td>{String(trial.score??"—")}</td></tr>)}
        </tbody></table></div> : <p className="disclaimer">{String(sweep.status??"No in-sample parameter sweep is stored for this run.")}</p>}
        {walkForward.live_promotion_allowed === false ? <p className="disclaimer">Out-of-sample validation does not authorize live promotion.</p> : null}
      </section>;
    })()}
    <section className="backtest-fill-report" aria-label="Replay decisions">
      <div className="backtest-progress-heading"><strong>Decision replay</strong><span>{decisions.length.toLocaleString()} persisted decisions</span></div>
      {decisions.length ? <div className="backtest-results-scroll"><table><thead><tr><th>Time</th><th>Decision</th><th>Score</th><th>Warm-up</th><th>Next window</th><th>Mechanics</th></tr></thead><tbody>
        {decisions.slice(0,100).map((decision,index)=><tr key={String(decision.decision_event_id??index)}>
          <td>{number(decision.decision_at_ms)==null?"—":new Date(number(decision.decision_at_ms)!).toLocaleString()}</td>
          <td>{String(decision.action??"wait").toUpperCase()}</td>
          <td>{number(decision.score)?.toFixed(4)??"—"}</td>
          <td>{decision.warmup_complete===true?"Complete":decision.warmup_complete===false?"Learning":"—"}</td>
          <td>{String(decision.realized_next_window_direction??"pending")}</td>
          <td><button type="button" onClick={()=>onOpenDecision?.(String(decision.decision_event_id??""))} disabled={!onOpenDecision||!decision.vector_state&&!decision.vector_trace&&!decision.adaptive_mechanics}>Open</button></td>
        </tr>)}
      </tbody></table></div> : <p className="disclaimer">No persisted decisions are available for this run.</p>}
    </section>
    <section className="backtest-fill-report" aria-label="Sortable simulated trades">
      <div className="backtest-progress-heading"><strong>Sortable simulated trades</strong><span>{fills.length.toLocaleString()} returned fills · first 100 sorted rows</span></div>
      {sortedFills.length
        ? <div className="backtest-results-scroll"><table><thead><tr>
            <th><button type="button" onClick={() => toggleSort("ts_ms")}>Time {sortKey === "ts_ms" ? (descending ? "↓" : "↑") : ""}</button></th>
            <th>Side</th>
            <th><button type="button" onClick={() => toggleSort("price")}>Price {sortKey === "price" ? (descending ? "↓" : "↑") : ""}</button></th>
            <th><button type="button" onClick={() => toggleSort("quantity")}>{quantityLabel} {sortKey === "quantity" ? (descending ? "↓" : "↑") : ""}</button></th>
            <th>Fee</th>
            <th>Slippage</th>
            <th><button type="button" onClick={() => toggleSort("realized_pnl")}>Realized P/L {sortKey === "realized_pnl" ? (descending ? "↓" : "↑") : ""}</button></th>
          </tr></thead><tbody>
            {sortedFills.map((fill,index)=><tr key={String(fill.order_id ?? fill.event_id ?? index)}>
              <td>{number(fill.ts_ms) == null ? "—" : new Date(number(fill.ts_ms)!).toLocaleString()}</td>
              <td>{String(fill.action ?? "—")}</td>
              <td>{number(fill.price)?.toLocaleString(undefined,{maximumFractionDigits:8}) ?? "—"}</td>
              <td>{number(fill.quantity)?.toLocaleString(undefined,{maximumFractionDigits:6}) ?? "—"}</td>
              <td>{number(fill.fee)?.toFixed(4) ?? "—"}</td>
              <td>{number(fill.slippage_cost)?.toFixed(4) ?? "—"}</td>
              <td>{number(fill.realized_pnl)?.toFixed(4) ?? "—"}</td>
            </tr>)}
          </tbody></table></div>
        : <p className="disclaimer">No simulated fills were produced for this range.</p>}
    </section>
  </section>;
}
