//! Leakage-resistant planning primitives for walk-forward and parameter-sweep runs.
use serde::{Deserialize,Serialize};
use mongodb::{bson::{doc, Document}, Collection};

const MAX_FOLDS:usize=20;
const MAX_SWEEP_TRIALS:usize=256;

#[derive(Debug,Clone,Deserialize,Serialize,PartialEq,Eq)]
pub(crate) struct WalkForwardConfig{
 pub from_ms:i64,pub to_ms:i64,pub train_ms:i64,pub evaluate_ms:i64,pub step_ms:i64,
 pub holdout_ms:i64,pub folds:usize,#[serde(default)]pub carry_state:bool,
}

#[derive(Debug,Clone,Copy,Deserialize,Serialize,PartialEq,Eq)]
pub(crate) struct InSampleRange{start_ms:i64,end_ms:i64}
impl InSampleRange{
 pub(crate) fn new(start_ms:i64,end_ms:i64,holdout_start_ms:i64)->Result<Self,String>{
  if start_ms<=0||end_ms<=start_ms||end_ms>holdout_start_ms{
   return Err("in-sample range must be positive, non-empty, and end no later than the hold-out boundary".into())
  }
  Ok(Self{start_ms,end_ms})
 }
 pub(crate) fn start_ms(&self)->i64{self.start_ms}
 pub(crate) fn end_ms(&self)->i64{self.end_ms}
}

#[derive(Debug,Clone,Serialize,PartialEq,Eq)]
pub(crate) struct WalkForwardFold{
 pub index:usize,pub train:InSampleRange,pub evaluate_start_ms:i64,pub evaluate_end_ms:i64,
}

#[derive(Debug,Clone,Serialize,PartialEq,Eq)]
pub(crate) struct WalkForwardPlan{
 pub folds:Vec<WalkForwardFold>,pub holdout_start_ms:i64,pub holdout_end_ms:i64,
 pub carry_state:bool,
}

impl WalkForwardPlan{
 pub(crate) fn build(config:&WalkForwardConfig)->Result<Self,String>{
  if config.from_ms<=0||config.to_ms<=config.from_ms||config.train_ms<=0
   ||config.evaluate_ms<=0||config.step_ms<=0||config.holdout_ms<=0
   ||!(2..=MAX_FOLDS).contains(&config.folds){
   return Err("walk-forward range, durations, hold-out, or fold count is invalid".into())
  }
  let holdout_start=config.to_ms.checked_sub(config.holdout_ms)
   .filter(|value|*value>config.from_ms)
   .ok_or("hold-out segment must leave room for at least one in-sample fold")?;
  let mut folds=Vec::with_capacity(config.folds);
  let mut train_start=config.from_ms;
  for index in 0..config.folds{
   let train_end=train_start.checked_add(config.train_ms).ok_or("walk-forward train boundary overflow")?;
   let evaluate_end=train_end.checked_add(config.evaluate_ms).ok_or("walk-forward evaluation boundary overflow")?;
   if train_end>=holdout_start||evaluate_end>holdout_start{break}
   let train=InSampleRange::new(train_start,train_end,holdout_start)?;
   if train.end_ms()>train_end||train_end>evaluate_end||evaluate_end>holdout_start{
    return Err("walk-forward leakage guard rejected an overlapping fold".into())
   }
   folds.push(WalkForwardFold{index,train,evaluate_start_ms:train_end,evaluate_end_ms:evaluate_end});
   train_start=train_start.checked_add(config.step_ms).ok_or("walk-forward step overflow")?;
  }
  if folds.is_empty(){return Err("walk-forward configuration produces no complete in-sample/evaluation folds".into())}
  Ok(Self{folds,holdout_start_ms:holdout_start,holdout_end_ms:config.to_ms,carry_state:config.carry_state})
 }
}

#[derive(Debug,Clone,Deserialize,Serialize,PartialEq)]
pub(crate) struct ParameterSweepConfig{
 pub thresholds:Vec<f64>,pub max_trials:usize,
}
#[derive(Debug,Clone,Serialize,PartialEq)]
pub(crate) struct ParameterSweepTrial{pub threshold:f64,pub score:f64}
#[derive(Debug,Clone,Serialize,PartialEq)]
pub(crate) struct ParameterSweepResult{
 pub in_sample_start_ms:i64,pub in_sample_end_ms:i64,pub chosen_threshold:f64,
 pub trials:Vec<ParameterSweepTrial>,pub holdout_read:bool,
}

/// The evaluator receives only an InSampleRange; the hold-out interval is not
/// representable in this function's input and therefore cannot be searched.
pub(crate) fn run_parameter_sweep<F>(
 range:InSampleRange,config:&ParameterSweepConfig,mut evaluate:F,
)->Result<ParameterSweepResult,String>
where F:FnMut(InSampleRange,f64)->Result<f64,String>{
 if config.thresholds.is_empty()||config.max_trials==0||config.max_trials>MAX_SWEEP_TRIALS
  ||config.thresholds.len()>config.max_trials
  ||config.thresholds.iter().any(|value|!value.is_finite()){
  return Err("parameter sweep thresholds or hard trial cap are invalid".into())
 }
 let mut unique=std::collections::BTreeSet::new();
 let mut trials=Vec::with_capacity(config.thresholds.len());
 for threshold in &config.thresholds{
  if !unique.insert(threshold.to_bits()){continue}
  let score=evaluate(range,*threshold)?;
  if !score.is_finite(){return Err("parameter sweep evaluator returned a non-finite score".into())}
  trials.push(ParameterSweepTrial{threshold:*threshold,score});
 }
 let chosen=trials.iter().max_by(|a,b|a.score.total_cmp(&b.score))
  .ok_or("parameter sweep has no valid trials")?.threshold;
 Ok(ParameterSweepResult{in_sample_start_ms:range.start_ms(),in_sample_end_ms:range.end_ms(),
  chosen_threshold:chosen,trials,holdout_read:false})
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn folds_never_cross_holdout_or_overlap_train_and_evaluation(){
  let plan=WalkForwardPlan::build(&WalkForwardConfig{from_ms:1_000,to_ms:100_000,train_ms:20_000,
   evaluate_ms:10_000,step_ms:10_000,holdout_ms:10_000,folds:8,carry_state:false}).unwrap();
  assert!(!plan.folds.is_empty());
  for fold in &plan.folds{
   assert!(fold.train.end_ms()<=fold.evaluate_start_ms);
   assert!(fold.evaluate_start_ms<fold.evaluate_end_ms);
   assert!(fold.evaluate_end_ms<=plan.holdout_start_ms);
  }
 }
 #[test]fn sweep_evaluator_only_receives_the_in_sample_range(){
  let range=InSampleRange::new(1_000,8_000,9_000).unwrap();
  let result=run_parameter_sweep(range,&ParameterSweepConfig{thresholds:vec![0.1,0.2],max_trials:2},
   |in_sample,threshold|{assert_eq!(in_sample.end_ms(),8_000);Ok(threshold)}).unwrap();
  assert_eq!(result.chosen_threshold,0.2);assert!(!result.holdout_read);
 }
 #[test]fn invalid_holdout_and_excessive_sweeps_are_rejected(){
  assert!(InSampleRange::new(1,10,9).is_err());
  assert!(run_parameter_sweep(InSampleRange::new(1,8,9).unwrap(),
   &ParameterSweepConfig{thresholds:vec![0.1],max_trials:MAX_SWEEP_TRIALS+1},|_,_|Ok(1.0)).is_err());
 }
}

#[derive(Debug,Clone,Serialize,Deserialize)]
pub(crate) struct WalkForwardFoldResult{
 pub index:usize,pub train_start_ms:i64,pub train_end_ms:i64,
 pub evaluate_start_ms:i64,pub evaluate_end_ms:i64,pub metrics:serde_json::Value,
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub(crate) struct WalkForwardExecutionResult{
 pub folds:Vec<WalkForwardFoldResult>,pub aggregate_metrics:serde_json::Value,
 pub holdout_start_ms:i64,pub holdout_end_ms:i64,pub carry_state:bool,
 pub live_promotion_allowed:bool,
 #[serde(default)] pub learner_checkpoint:Vec<u8>,
 #[serde(default)] pub holdout_metrics:Option<serde_json::Value>,
}
pub(crate) fn execute_walk_forward<F>(plan:&WalkForwardPlan,evaluate:F)
 ->Result<WalkForwardExecutionResult,String>
where F:FnMut(&WalkForwardFold,&mut Vec<u8>)->Result<serde_json::Value,String>{
 execute_walk_forward_with_progress(plan,evaluate,|_,_|{})
}
pub(crate) fn execute_walk_forward_with_progress<F,P>(
 plan:&WalkForwardPlan,mut evaluate:F,mut progress:P,
)->Result<WalkForwardExecutionResult,String>
where F:FnMut(&WalkForwardFold,&mut Vec<u8>)->Result<serde_json::Value,String>,
 P:FnMut(usize,usize){
 if plan.folds.is_empty(){return Err("walk-forward plan has no folds".into())}
 let mut checkpoint=Vec::new();let mut results=Vec::with_capacity(plan.folds.len());
 for (offset,fold) in plan.folds.iter().enumerate(){
  if !plan.carry_state{checkpoint.clear()}
  if fold.train.end_ms()>fold.evaluate_start_ms||fold.evaluate_end_ms>plan.holdout_start_ms{
   return Err("walk-forward leakage guard rejected fold execution".into())
  }
  let metrics=evaluate(fold,&mut checkpoint)?;
  if !metrics.is_object(){return Err("walk-forward evaluator must return a metrics object".into())}
  results.push(WalkForwardFoldResult{index:fold.index,train_start_ms:fold.train.start_ms(),
   train_end_ms:fold.train.end_ms(),evaluate_start_ms:fold.evaluate_start_ms,
   evaluate_end_ms:fold.evaluate_end_ms,metrics});
  progress(offset+1,plan.folds.len());
 }
 let mut sums=std::collections::BTreeMap::<String,(f64,usize)>::new();
 for fold in &results{if let Some(object)=fold.metrics.as_object(){for (key,value) in object{
  if let Some(number)=value.as_f64().filter(|v|v.is_finite()){
   let entry=sums.entry(key.clone()).or_insert((0.0,0));entry.0+=number;entry.1+=1;
  }
 }}}
 let means=sums.into_iter().filter_map(|(key,(sum,count))|(count>0).then_some((key,serde_json::Value::from(sum/count as f64)))).collect::<serde_json::Map<_,_>>();
 let aggregate=serde_json::json!({"fold_count":results.len(),"state_policy":if plan.carry_state{"carry"}else{"fresh"},"mean_metrics":means});
 Ok(WalkForwardExecutionResult{folds:results,aggregate_metrics:aggregate,
  holdout_start_ms:plan.holdout_start_ms,holdout_end_ms:plan.holdout_end_ms,
  carry_state:plan.carry_state,live_promotion_allowed:false,learner_checkpoint:checkpoint,holdout_metrics:None})
}
pub(crate) async fn persist_walk_forward_result(
 collection:&Collection<Document>,owner_uid:&str,run_id:&str,result:&WalkForwardExecutionResult,
)->Result<(),String>{
 if owner_uid.trim().is_empty()||run_id.trim().is_empty(){return Err("walk-forward persistence requires owner and run identity".into())}
 let mut document=mongodb::bson::to_document(result).map_err(|e|format!("walk-forward serialization failed: {e}"))?;
 document.insert("owner_uid",owner_uid);document.insert("run_id",run_id);document.insert("kind","walk_forward");
 collection.update_one(doc!{"owner_uid":owner_uid,"run_id":run_id},
  doc!{"$setOnInsert":document},Some(mongodb::options::UpdateOptions::builder().upsert(true).build()))
  .await.map_err(|e|format!("walk-forward persistence failed: {e}"))?;
 Ok(())
}
pub(crate) async fn persist_parameter_sweep(
 collection:&Collection<Document>,owner_uid:&str,run_id:&str,result:&ParameterSweepResult,
)->Result<(),String>{
 if owner_uid.trim().is_empty()||run_id.trim().is_empty()||result.holdout_read{return Err("parameter sweep persistence identity or in-sample isolation is invalid".into())}
 let mut document=mongodb::bson::to_document(result).map_err(|e|format!("parameter sweep serialization failed: {e}"))?;
 document.insert("owner_uid",owner_uid);document.insert("run_id",run_id);document.insert("kind","parameter_sweep");
 collection.update_one(doc!{"owner_uid":owner_uid,"run_id":run_id,"kind":"parameter_sweep"},
  doc!{"$setOnInsert":document},Some(mongodb::options::UpdateOptions::builder().upsert(true).build()))
  .await.map_err(|e|format!("parameter sweep persistence failed: {e}"))?;
 Ok(())
}

#[cfg(test)]
mod walk_forward_execution_tests {
 use super::*;
 #[test]
 fn progress_checkpoint_and_aggregate_metrics_follow_fold_execution() {
  let plan=WalkForwardPlan::build(&WalkForwardConfig{from_ms:1_000,to_ms:100_000,train_ms:20_000,
   evaluate_ms:10_000,step_ms:10_000,holdout_ms:10_000,folds:3,carry_state:false}).unwrap();
  let mut progress=Vec::new();
  let result=execute_walk_forward_with_progress(&plan,|fold,checkpoint|{
   checkpoint.push(fold.index as u8);
   Ok(serde_json::json!({"return_pct":fold.index as f64+1.0,"trade_count":10.0}))
  },|completed,total|progress.push((completed,total))).unwrap();
  assert_eq!(progress.len(),plan.folds.len());
  assert_eq!(progress.last().copied(),Some((plan.folds.len(),plan.folds.len())));
  assert_eq!(result.learner_checkpoint.len(),1,"fresh-state folds must clear prior checkpoint bytes");
  assert_eq!(result.aggregate_metrics["mean_metrics"]["return_pct"],2.0);
  assert!(!result.live_promotion_allowed);
  assert_eq!(result.holdout_metrics,None);
 }
 #[test]
 fn carried_checkpoint_is_retained_between_folds_but_never_promotes_live() {
  let plan=WalkForwardPlan::build(&WalkForwardConfig{from_ms:1_000,to_ms:100_000,train_ms:20_000,
   evaluate_ms:10_000,step_ms:10_000,holdout_ms:10_000,folds:3,carry_state:true}).unwrap();
  let result=execute_walk_forward(&plan,|fold,checkpoint|{
   checkpoint.push(fold.index as u8);Ok(serde_json::json!({"fold":fold.index as f64}))
  }).unwrap();
  assert_eq!(result.learner_checkpoint.len(),plan.folds.len());
  assert!(!result.live_promotion_allowed);
 }
}
