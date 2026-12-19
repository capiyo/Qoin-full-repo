import type { QoinWalkForwardStatus } from "@qoin/core";

export default function BacktestWalkForwardControls({
  trainDays, evaluateDays, stepDays, holdoutDays, foldCount, carryState,
  feeSweepValues, busy, feeSweepBusy, walkForwardBusy, historicalProvidersLoading,
  providerAvailable, walkForwardError, walkForwardStatus,
  onTrainDays, onEvaluateDays, onStepDays, onHoldoutDays, onFoldCount, onCarryState,
  onFeeSweepValues, onRunFeeSweep, onRunWalkForward,
}: {
  trainDays:number; evaluateDays:number; stepDays:number; holdoutDays:number; foldCount:number;
  carryState:boolean; feeSweepValues:string; busy:boolean; feeSweepBusy:boolean;
  walkForwardBusy:boolean; historicalProvidersLoading:boolean; providerAvailable:boolean;
  walkForwardError:string; walkForwardStatus:QoinWalkForwardStatus|null;
  onTrainDays:(value:number)=>void; onEvaluateDays:(value:number)=>void; onStepDays:(value:number)=>void;
  onHoldoutDays:(value:number)=>void; onFoldCount:(value:number)=>void; onCarryState:(value:boolean)=>void;
  onFeeSweepValues:(value:string)=>void; onRunFeeSweep:()=>void; onRunWalkForward:()=>void;
}) {
  return <>
    <div className="backtest-fill-report" aria-label="Walk-forward configuration">
      <div className="backtest-progress-heading"><strong>Walk-forward validation</strong><span>Chronological folds · separate hold-out</span></div>
      <label>Training days <input type="number" min={1} max={3650} step={1} value={trainDays} onChange={event=>onTrainDays(Math.max(1,Math.trunc(Number(event.target.value)||1)))}/></label>
      <label>Evaluation days <input type="number" min={1} max={3650} step={1} value={evaluateDays} onChange={event=>onEvaluateDays(Math.max(1,Math.trunc(Number(event.target.value)||1)))}/></label>
      <label>Step days <input type="number" min={1} max={3650} step={1} value={stepDays} onChange={event=>onStepDays(Math.max(1,Math.trunc(Number(event.target.value)||1)))}/></label>
      <label>Hold-out days <input type="number" min={1} max={3650} step={1} value={holdoutDays} onChange={event=>onHoldoutDays(Math.max(1,Math.trunc(Number(event.target.value)||1)))}/></label>
      <label>Fold count <input type="number" min={2} max={20} step={1} value={foldCount} onChange={event=>onFoldCount(Math.max(2,Math.min(20,Math.trunc(Number(event.target.value)||2))))}/></label>
      <label><input type="checkbox" checked={carryState} onChange={event=>onCarryState(event.target.checked)}/> Carry learner state across folds</label>
      <div className="backtest-progress-heading"><strong>Execution fee sensitivity</strong><span>In-sample only · no hold-out reads</span></div>
      <label>Fee values (basis points, comma-separated) <input value={feeSweepValues} onChange={event=>onFeeSweepValues(event.target.value)} placeholder="5,10,15,20"/></label>
      <button type="button" className="secondary-button" onClick={onRunFeeSweep} disabled={busy||feeSweepBusy||historicalProvidersLoading||!providerAvailable}>{feeSweepBusy?"Running fee sweep…":"Run in-sample fee sweep"}</button>
    </div>
    <button type="button" className="secondary-button" onClick={onRunWalkForward} disabled={walkForwardBusy||busy||historicalProvidersLoading||!providerAvailable}>{walkForwardBusy?"Running walk-forward…":"Run walk-forward validation"}</button>
    {walkForwardError?<p className="disclaimer" role="alert">{walkForwardError}</p>:null}
    {walkForwardStatus?<div className="backtest-session-progress" aria-live="polite">
      <div className="backtest-progress-heading"><strong>In-sample walk-forward</strong><span>{walkForwardStatus.progress?.completed_folds??0}/{walkForwardStatus.progress?.total_folds??0} folds · {walkForwardStatus.status}</span></div>
      <progress aria-label="In-sample walk-forward progress" value={walkForwardStatus.progress?.completed_folds??0} max={Math.max(1,walkForwardStatus.progress?.total_folds??1)}/>
      <p className="disclaimer">In-sample folds are evaluated before the separate out-of-sample hold-out. Live promotion is disabled.</p>
      <div className="backtest-progress-heading"><strong>Out-of-sample hold-out</strong><span>{walkForwardStatus.result?.holdout_metrics?"Evaluated":"Pending"}</span></div>
      {walkForwardStatus.result?.holdout_metrics?<pre>{JSON.stringify(walkForwardStatus.result.holdout_metrics,null,2)}</pre>:null}
      {Array.isArray(walkForwardStatus.result?.folds)?<ol>{(walkForwardStatus.result.folds as Array<Record<string,unknown>>).map((fold,index)=><li key={index}>Fold {index+1}: in-sample {String(fold.train_start_ms)}–{String(fold.train_end_ms)} · out-of-sample {String(fold.evaluate_start_ms)}–{String(fold.evaluate_end_ms)}</li>)}</ol>:null}
    </div>:null}
  </>;
}
