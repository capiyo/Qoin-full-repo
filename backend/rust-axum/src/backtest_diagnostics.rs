//! Persistable backtest metrics derived from the authoritative execution replay.
use crate::{backtest::{ReplayResult},state_paced::{BacktestRun},state_paced_backtest::StatePacedBacktestDecision};
use serde_json::{json,Map};
use sha2::{Digest,Sha256};

pub(crate) fn augment_run_metrics(
 run:&mut BacktestRun,execution:&ReplayResult,decisions:&[StatePacedBacktestDecision],symbol:&str,
){
 let mut peak=execution.initial_capital.max(0.0);
 let mut drawdown_start:Option<i64>=None;
 let mut longest_drawdown_ms=0_i64;
 let mut equity_series=Vec::with_capacity(execution.equity_curve.len());
 let mut drawdown_series=Vec::with_capacity(execution.equity_curve.len());
 let mut returns=Vec::with_capacity(execution.equity_curve.len().saturating_sub(1));
 let mut previous_equity:Option<f64>=None;
 for point in &execution.equity_curve{
  if let Some(previous)=previous_equity.filter(|v|*v>0.0){
   let value=point.equity/previous-1.0;
   if value.is_finite(){returns.push(value)}
  }
  previous_equity=Some(point.equity);
  peak=peak.max(point.equity);
  let drawdown=if peak>0.0{((peak-point.equity)/peak*100.0).max(0.0)}else{0.0};
  if drawdown>f64::EPSILON{
   if drawdown_start.is_none(){drawdown_start=Some(point.ts_ms)}
  }else if let Some(start)=drawdown_start.take(){
   longest_drawdown_ms=longest_drawdown_ms.max(point.ts_ms.saturating_sub(start));
  }
  equity_series.push(json!({"ts_ms":point.ts_ms,"equity":point.equity,"exposure_pct":point.exposure_pct}));
  drawdown_series.push(json!({"ts_ms":point.ts_ms,"drawdown_pct":drawdown}));
 }
 if let Some(start)=drawdown_start{
  if let Some(last)=execution.equity_curve.last(){longest_drawdown_ms=longest_drawdown_ms.max(last.ts_ms.saturating_sub(start));}
 }
 let realized=execution.fills.iter().map(|fill|fill.realized_pnl).filter(|value|value.is_finite()&&value.abs()>f64::EPSILON).collect::<Vec<_>>();
 let (average_win,average_loss)=trade_averages(&realized);
 let costs=execution.fees_paid+execution.slippage_paid+execution.market_impact_paid;
 let gross_pnl=execution.net_pnl-execution.net_funding_cashflow+costs;
 let cost_share=if gross_pnl.abs()>f64::EPSILON{Some(costs/gross_pnl.abs()*100.0)}else{None};
 let trade_pnls=realized.clone();
 let digest=Sha256::digest(run.dataset_hash.as_bytes());
 let mut seed_bytes=[0_u8;8];seed_bytes.copy_from_slice(&digest[..8]);
 let seed=u64::from_be_bytes(seed_bytes);
 let bootstrap=crate::research_statistics::bootstrap_execution_metrics(&returns,&trade_pnls,2_000,seed);
 let mut signal_counts=Map::new();
 for action in ["buy","sell","close","wait"]{
  signal_counts.insert(action.to_owned(),json!(decisions.iter().filter(|d|d.action.eq_ignore_ascii_case(action)).count()));
 }
 let duration_hours=match (decisions.first(),decisions.last()){
  (Some(first),Some(last)) if last.decision_at_ms>first.decision_at_ms=>(last.decision_at_ms-first.decision_at_ms) as f64/3_600_000.0,
  _=>0.0,
 };
 let frequency=if duration_hours>0.0{Some(decisions.len() as f64/duration_hours)}else{None};
 let mut per_symbol=Map::new();
 per_symbol.insert(symbol.to_owned(),json!({
  "trade_count":execution.trade_count,"net_pnl":execution.net_pnl,
  "turnover":execution.turnover_quote,"average_exposure_pct":execution.average_exposure_pct
 }));
 let diagnostics=json!({
  "sortino_ratio":execution.sortino_ratio,"calmar_ratio":execution.calmar_ratio,
  "average_win":average_win,"average_loss":average_loss,
  "expectancy_per_exit_order":execution.expectancy_per_exit_order,
  "average_exposure_pct":execution.average_exposure_pct,
  "holding_time_ms":null,"holding_time_status":"unavailable: replay fill records do not yet retain position-lifecycle linkage",
  "turnover":execution.turnover_quote,"cost_share_of_gross_pnl_pct":cost_share,
  "gross_pnl_before_execution_costs_and_funding":gross_pnl,
  "longest_drawdown_duration_ms":longest_drawdown_ms,
  "per_symbol":per_symbol,"per_regime":{},
  "equity_series":equity_series,"drawdown_series":drawdown_series,
  "bootstrap":{
   "return_ci_95_pct":bootstrap.return_ci_95_pct,
   "sharpe_ci_95":bootstrap.sharpe_ci_95,
   "win_rate_ci_95_pct":bootstrap.win_rate_ci_95_pct,
   "iterations":bootstrap.iterations,"block_length":bootstrap.block_length,"seed":bootstrap.seed
  },
  "calibration_bins":[],"brier_score":null,
  "calibration_status":"unavailable: provider decision records do not expose calibrated outcome probabilities",
  "signal_counts":signal_counts,"signals_per_hour":frequency,
  "learned_live_relationship_agreement":null,
  "relationship_agreement_status":"unavailable: decision payload does not retain a comparable learned/live agreement label",
 });
 if let Some(object)=run.aggregate_metrics.as_object_mut(){object.insert("diagnostics".into(),diagnostics);}
}

fn trade_averages(realized:&[f64])->(Option<f64>,Option<f64>){
 let wins=realized.iter().copied().filter(|value|value.is_finite()&&*value>0.0).collect::<Vec<_>>();
 let losses=realized.iter().copied().filter(|value|value.is_finite()&&*value<0.0).collect::<Vec<_>>();
 let average_win=(!wins.is_empty()).then(||wins.iter().sum::<f64>()/wins.len() as f64);
 let average_loss=(!losses.is_empty()).then(||losses.iter().sum::<f64>()/losses.len() as f64);
 (average_win,average_loss)
}

#[cfg(test)]
mod diagnostics_edge_case_tests{
 use super::trade_averages;
 #[test]fn zero_trade_run_has_no_fabricated_win_or_loss_average(){
  assert_eq!(trade_averages(&[]),(None,None));
 }
 #[test]fn one_trade_run_reports_only_the_observed_side(){
  assert_eq!(trade_averages(&[2.5]),(Some(2.5),None));
  assert_eq!(trade_averages(&[-1.25]),(None,Some(-1.25)));
 }
}
