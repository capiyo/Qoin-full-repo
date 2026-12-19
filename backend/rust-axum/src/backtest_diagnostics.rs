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
 let holding_time=matched_holding_time_ms(&execution.fills);\n
 let calibration=calibration_metrics(decisions);
 let agreement=learned_live_agreement(decisions);
 let regimes=volatility_regime_counts(decisions);
 let diagnostics=json!({
  "sortino_ratio":execution.sortino_ratio,"calmar_ratio":execution.calmar_ratio,
  "average_win":average_win,"average_loss":average_loss,
  "expectancy_per_exit_order":execution.expectancy_per_exit_order,
  "average_exposure_pct":execution.average_exposure_pct,
  "holding_time_ms":holding_time,"holding_time_status":if holding_time.is_some(){"computed by FIFO matching entry and closing fills"}else{"unavailable: no matched round-trip fills in this run"},
  "turnover":execution.turnover_quote,"cost_share_of_gross_pnl_pct":cost_share,
  "gross_pnl_before_execution_costs_and_funding":gross_pnl,
  "longest_drawdown_duration_ms":longest_drawdown_ms,
  "per_symbol":per_symbol,"per_regime":regimes,
  "equity_series":equity_series,"drawdown_series":drawdown_series,
  "bootstrap":{
   "return_ci_95_pct":bootstrap.return_ci_95_pct,
   "sharpe_ci_95":bootstrap.sharpe_ci_95,
   "win_rate_ci_95_pct":bootstrap.win_rate_ci_95_pct,
   "iterations":bootstrap.iterations,"block_length":bootstrap.block_length,"seed":bootstrap.seed
  },
  "calibration_bins":calibration.0,"brier_score":calibration.1,
  "calibration_status":if calibration.2>0{"reliability measured from uncalibrated pressure-share scores and next-window labels"}else{"unavailable: no decisions have both pressure-share scores and realized next-window direction"},
   "calibration_score_semantics":"uncalibrated_pressure_share_not_probability",
  "signal_counts":signal_counts,"signals_per_hour":frequency,
  "learned_live_relationship_agreement":agreement.0,
  "learned_live_agreement_observations":agreement.1,
  "relationship_agreement_status":if agreement.1>0{"computed from persisted learned/live score signs"}else{"unavailable: no comparable learned/live score pairs in this run"},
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

/// FIFO position-lifecycle estimate from actual simulated fill timestamps.
/// Unmatched opening lots are not treated as completed holding periods.
fn matched_holding_time_ms(fills:&[crate::backtest::ReplayFill])->Option<f64>{
 use std::collections::VecDeque;
 let mut longs=VecDeque::<(f64,i64)>::new();
 let mut shorts=VecDeque::<(f64,i64)>::new();
 let mut weighted_duration=0.0f64;let mut matched_quantity=0.0f64;
 let mut ordered=fills.iter().collect::<Vec<_>>();
 ordered.sort_by_key(|fill|fill.ts_ms);
 for fill in ordered{
  if !fill.quantity.is_finite()||fill.quantity<=0.0||fill.ts_ms<=0{continue}
  match fill.action.as_str(){
   "BUY"=>longs.push_back((fill.quantity,fill.ts_ms)),
   "SELL_SHORT"=>shorts.push_back((fill.quantity,fill.ts_ms)),
   "SELL"|"BUY_TO_COVER"=>{
    let queue=if fill.action=="SELL"{&mut longs}else{&mut shorts};
    let mut remaining=fill.quantity;
    while remaining>f64::EPSILON{
     let Some((quantity,opened))=queue.pop_front() else{break};
     let matched=quantity.min(remaining);
     if fill.ts_ms>=opened{weighted_duration+=(fill.ts_ms-opened) as f64*matched;matched_quantity+=matched;}
     if quantity>matched+f64::EPSILON{queue.push_front((quantity-matched,opened));}
     remaining-=matched;
    }
   }
   _=>{}
  }
 }
 (matched_quantity>0.0).then_some(weighted_duration/matched_quantity)
}

/// Reliability bins and Brier score use the uncalibrated pressure-share score
/// and the label persisted after the next evaluation window completed. These
/// scores are not calibrated probabilities and no score conversion is done.
fn calibration_metrics(decisions:&[StatePacedBacktestDecision])->(Vec<serde_json::Value>,Option<f64>,usize){
 let mut bins=vec![(0usize,0.0f64,0usize);10];let mut squared=0.0;let mut count=0usize;
 for decision in decisions{
  let (Some(buy),Some(sell),Some(direction))=(decision.buy_probability,decision.sell_probability,decision.realized_next_window_direction.as_deref()) else{continue};
  if !buy.is_finite()||!sell.is_finite()||!(0.0..=1.0).contains(&buy)||!(0.0..=1.0).contains(&sell)||!matches!(direction,"up"|"down"){continue}
  let y_buy=if direction=="up"{1.0}else{0.0};let y_sell=1.0-y_buy;
  squared+=(buy-y_buy).powi(2)+(sell-y_sell).powi(2);count+=1;
  let index=((buy*10.0).floor() as usize).min(9);bins[index].0+=1;bins[index].1+=buy;bins[index].2+=y_buy as usize;
 }
 let output=bins.into_iter().enumerate().filter_map(|(index,(n,sum,positive))|(n>0).then_some(json!({
  "bin":index,"lower":index as f64/10.0,"upper":(index+1) as f64/10.0,
  "count":n,"mean_predicted_buy":sum/n as f64,"observed_buy_rate":positive as f64/n as f64
 }))).collect();
 (output,(count>0).then_some(squared/(2.0*count as f64)),count)
}
fn learned_live_agreement(decisions:&[StatePacedBacktestDecision])->(Option<f64>,usize){
 let mut comparable=0usize;let mut matched=0usize;
 for decision in decisions{
  if let Some(value)=decision.learned_live_contribution.as_ref(){
   let learned=value.get("learned_weighted_features").and_then(|v|v.as_array());
   let live=value.get("live_weighted_features").and_then(|v|v.as_array());
   if let (Some(learned),Some(live))=(learned,live){
    for (learned,live) in learned.iter().zip(live){
     let (Some(learned),Some(live))=(learned.as_f64(),live.as_f64()) else{continue};
     if !learned.is_finite()||!live.is_finite(){continue}
     comparable+=1;
     if learned.total_cmp(&0.0)==live.total_cmp(&0.0){matched+=1}
    }
    continue;
   }
  }
  if let Some(trace)=decision.entry_trace.as_ref(){
   if !trace.learned_score.is_finite()||!trace.live_score.is_finite(){continue}
   comparable+=1;
   if trace.learned_score.total_cmp(&0.0)==trace.live_score.total_cmp(&0.0){matched+=1}
  }
 }
 ((comparable>0).then_some(matched as f64/comparable as f64),comparable)
}

fn volatility_feature_value(state:&serde_json::Value)->Option<f64>{
 if let Some(variables)=state.get("variables").and_then(|value|value.as_array()){
  return variables.iter().find_map(|variable|{
   let name=variable.get("name")?.as_str()?.to_ascii_lowercase();
   (name.contains("volatility")||name=="volatility")
    .then(||variable.get("value").and_then(|value|value.as_f64())).flatten()
    .filter(|number|number.is_finite()&&*number>=0.0)
  });
 }
 let names=state.get("feature_names")?.as_array()?;
 let values=state.get("feature_values").or_else(||state.get("features"))?.as_array()?;
 names.iter().zip(values).find_map(|(name,value)|{
  let key=name.as_str()?.to_ascii_lowercase();
  (key.contains("volatility")||key=="volatility").then(||value.as_f64()).flatten()
   .filter(|number|number.is_finite()&&*number>=0.0)
 })
}
fn volatility_regime_counts(decisions:&[StatePacedBacktestDecision])->serde_json::Value{
 let mut values=decisions.iter().filter_map(|decision|{
  volatility_feature_value(decision.vector_state.as_ref()?)
 }).collect::<Vec<_>>();
 if values.is_empty(){return json!({"status":"unavailable","reason":"no persisted volatility feature values"})}
 values.sort_by(f64::total_cmp);
 let low=values[(values.len()-1)/3];let high=values[((values.len()-1)*2)/3];
 let mut counts=std::collections::BTreeMap::<&str,usize>::new();
 for decision in decisions{
  let Some(state)=decision.vector_state.as_ref() else{continue};
  if let Some(value)=volatility_feature_value(state){
   let label=if value<=low{"low_volatility"}else if value<=high{"mid_volatility"}else{"high_volatility"};
   *counts.entry(label).or_default()+=1;
  }
 }
 json!({"method":"in_run_volatility_terciles","low_upper":low,"mid_upper":high,"decision_counts":counts})
}

#[cfg(test)]
mod calibration_tests {
    use super::calibration_metrics;
    use crate::state_paced_backtest::StatePacedBacktestDecision;

    fn decision(buy:f64,sell:f64,direction:&str)->StatePacedBacktestDecision {
        serde_json::from_value(serde_json::json!({
            "decision_at_ms":1000,"decision_event_id":"event-1",
            "window_start_ms":0,"window_end_ms":300000,"valid_windows":20,
            "action":"buy","score":0.4,"reason":null,"entry_trace":null,
            "vector_trace":null,"market_mechanics":null,"adaptive_mechanics":null,
            "vector_state":null,"interaction_state":null,"learned_live_contribution":null,
            "warmup_complete":true,"buy_probability":buy,"sell_probability":sell,
            "decision_size":null,"realized_next_window_direction":direction
        })).unwrap()
    }

    #[test]
    fn brier_score_uses_stored_pressure_shares_and_realized_direction_only() {
        let decisions=vec![decision(0.8,0.2,"up"),decision(0.3,0.7,"down")];
        let (bins,brier,count)=calibration_metrics(&decisions);
        assert_eq!(count,2);
        assert_eq!(bins.len(),2);
        assert!((brier.unwrap()-0.065).abs()<1e-12);
    }

    #[test]
    fn missing_or_flat_realized_labels_are_excluded_from_pressure_share_reliability() {
        let decisions=vec![decision(0.9,0.1,"flat"),decision(0.8,0.2,"up")];
        let (_,brier,count)=calibration_metrics(&decisions);
        assert_eq!(count,1);
        assert!((brier.unwrap()-0.04).abs()<1e-12);
    }

    #[test]
    fn invalid_pressure_share_pairs_are_excluded_not_clamped() {
        let decisions=vec![decision(1.2,-0.2,"up")];
        let (bins,brier,count)=calibration_metrics(&decisions);
        assert!(bins.is_empty());
        assert_eq!(brier,None);
        assert_eq!(count,0);
    }
}

#[cfg(test)]
mod learned_live_agreement_tests {
 use super::learned_live_agreement;
 use crate::state_paced_backtest::StatePacedBacktestDecision;
 #[test]
 fn adaptive_weighted_feature_pairs_contribute_to_learned_live_agreement(){
  let decision:StatePacedBacktestDecision=serde_json::from_value(serde_json::json!({
   "decision_at_ms":1000,"decision_event_id":"a","window_start_ms":1,"window_end_ms":2,
   "valid_windows":20,"action":"buy","score":0.5,"reason":null,"entry_trace":null,
   "vector_trace":null,"market_mechanics":null,"adaptive_mechanics":null,"vector_state":null,
   "interaction_state":null,"learned_live_contribution":{
    "learned_weighted_features":[0.4,-0.2,0.0],"live_weighted_features":[0.3,-0.1,0.8]},
   "warmup_complete":true,"buy_probability":null,"sell_probability":null,"decision_size":null,
   "realized_next_window_direction":null
  })).unwrap();
  let (agreement,count)=learned_live_agreement(&[decision]);
  assert_eq!(count,3);
  assert_eq!(agreement,Some(2.0/3.0));
 }
}
