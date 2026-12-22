//! Leakage-resistant planning primitives for walk-forward and parameter-sweep runs.
use serde::{Deserialize,Serialize};
use mongodb::{bson::{doc, Document}, Collection};
use futures_util::TryStreamExt;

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
#[derive(Debug,Clone,Serialize,Deserialize,PartialEq)]
pub(crate) struct ParameterSweepTrial{pub threshold:f64,pub score:f64}
#[derive(Debug,Clone,Serialize,Deserialize,PartialEq)]
pub(crate) struct ParameterSweepResult{
 pub in_sample_start_ms:i64,pub in_sample_end_ms:i64,pub chosen_threshold:f64,
 pub trials:Vec<ParameterSweepTrial>,pub holdout_read:bool,
 #[serde(default)]pub parameter:Option<String>,
 #[serde(default)]pub provider:Option<String>,
 #[serde(default)]pub trial_run_ids:Vec<String>,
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
  chosen_threshold:chosen,trials,holdout_read:false,parameter:None,provider:None,trial_run_ids:Vec::new()})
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
 #[serde(default)]pub learner_checkpoint:Option<Vec<u8>>,
}
#[derive(Debug,Clone,Serialize,Deserialize)]
pub(crate) struct WalkForwardExecutionResult{
 pub folds:Vec<WalkForwardFoldResult>,pub aggregate_metrics:serde_json::Value,
 pub holdout_start_ms:i64,pub holdout_end_ms:i64,pub carry_state:bool,
 pub live_promotion_allowed:bool,
 #[serde(default)] pub learner_checkpoint:Option<Vec<u8>>,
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
  let fold_checkpoint=(!checkpoint.is_empty()).then(||checkpoint.clone());
  results.push(WalkForwardFoldResult{index:fold.index,train_start_ms:fold.train.start_ms(),
   train_end_ms:fold.train.end_ms(),evaluate_start_ms:fold.evaluate_start_ms,
   evaluate_end_ms:fold.evaluate_end_ms,metrics,learner_checkpoint:fold_checkpoint});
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
  carry_state:plan.carry_state,live_promotion_allowed:false,learner_checkpoint:Some(checkpoint),holdout_metrics:None})
}
pub(crate) async fn persist_walk_forward_result(
 collection:&Collection<Document>,owner_uid:&str,run_id:&str,result:&WalkForwardExecutionResult,
)->Result<(),String>{
 if owner_uid.trim().is_empty()||run_id.trim().is_empty(){return Err("walk-forward persistence requires owner and run identity".into())}
 let mut document=mongodb::bson::to_document(result).map_err(|e|format!("walk-forward serialization failed: {e}"))?;
 document.insert("owner_uid",owner_uid);document.insert("run_id",run_id);document.insert("kind","walk_forward");document.insert("status","completed");document.insert("progress",doc!{"completed_folds":result.folds.len() as i64,"total_folds":result.folds.len() as i64,"phase":"completed"});
 collection.update_one(doc!{"owner_uid":owner_uid,"run_id":run_id,"kind":"walk_forward"},
  doc!{"$set":document},Some(mongodb::options::UpdateOptions::builder().upsert(true).build()))
  .await.map_err(|e|format!("walk-forward persistence failed: {e}"))?;
 Ok(())
}
pub(crate) async fn persist_parameter_sweep(
 collection:&Collection<Document>,owner_uid:&str,run_id:&str,result:&ParameterSweepResult,
)->Result<(),String>{
 if owner_uid.trim().is_empty()||run_id.trim().is_empty()||result.holdout_read{return Err("parameter sweep persistence identity or in-sample isolation is invalid".into())}
 let mut document=mongodb::bson::to_document(result).map_err(|e|format!("parameter sweep serialization failed: {e}"))?;
 document.insert("owner_uid",owner_uid);document.insert("run_id",run_id);document.insert("kind","parameter_sweep");document.insert("status","completed");document.insert("progress",doc!{"completed_trials":result.trials.len() as i64,"total_trials":result.trials.len() as i64,"phase":"completed"});
 collection.update_one(doc!{"owner_uid":owner_uid,"run_id":run_id,"kind":"parameter_sweep"},
  doc!{"$set":document},Some(mongodb::options::UpdateOptions::builder().upsert(true).build()))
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
  assert_eq!(result.learner_checkpoint.as_ref().map(Vec::len).unwrap_or_default(),1,"fresh-state folds must clear prior checkpoint bytes");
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
  assert_eq!(result.learner_checkpoint.as_ref().map(Vec::len).unwrap_or_default(),plan.folds.len());
  assert!(!result.live_promotion_allowed);
 }
}

#[derive(Debug,Clone,Deserialize)]
pub(crate) struct WalkForwardRequest{
 #[serde(default)]pub run_id:Option<String>,
 pub provider:String,pub request:serde_json::Value,pub config:WalkForwardConfig,
 #[serde(default)]pub session_id:Option<String>,
}
async fn run_provider_payload(
 state:crate::models::AppState,headers:axum::http::HeaderMap,provider:&str,
 mut request:serde_json::Value,from_ms:i64,to_ms:i64,
)->Result<serde_json::Value,String>{
 let object=request.as_object_mut().ok_or("provider request must be an object")?;
 object.insert("from_ms".into(),serde_json::Value::from(from_ms));
 object.insert("to_ms".into(),serde_json::Value::from(to_ms));
 let mut replay_headers=headers;
 replay_headers.insert("x-qoin-backtest-persist-fills",axum::http::HeaderValue::from_static("true"));
 let response=crate::providers::dispatch_backtest_provider(state,replay_headers,provider,request).await;
 let status=response.status();
 let body=axum::body::to_bytes(response.into_body(),32*1024*1024).await
  .map_err(|e|format!("provider replay response read failed: {e}"))?;
 if !status.is_success(){return Err(format!("provider replay returned HTTP {}",status.as_u16()))}
 serde_json::from_slice(&body).map_err(|e|format!("provider replay returned invalid JSON: {e}"))
}
async fn persisted_fold_metrics(state:&crate::models::AppState,owner:&str,payload:&serde_json::Value,from:i64,to:i64)->Result<serde_json::Value,String>{
 let run_id=payload.pointer("/run/run_id").and_then(serde_json::Value::as_str).ok_or("provider replay run ID is missing")?;
 let mut decisions=Vec::new();let mut fills=Vec::new();
 for (decision,target) in [(true,&mut decisions),(false,&mut fills)]{
  let filter=if decision{doc!{"owner_uid":owner,"run_id":run_id,"chunk_index":{"$lt":0}}}else{doc!{"owner_uid":owner,"run_id":run_id,"chunk_index":{"$gte":0}}};
  let mut cursor=state.backtest_fills.find(filter,None).await.map_err(|e|format!("persisted replay query failed: {e}"))?;
  while let Some(chunk)=cursor.try_next().await.map_err(|e|format!("persisted replay cursor failed: {e}"))?{
   let key=if decision{"decisions"}else{"fills"};
   if let Ok(items)=chunk.get_array(key){for item in items{target.push(mongodb::bson::from_bson::<serde_json::Value>(item.clone()).map_err(|e|e.to_string())?);}}
  }
 }
 let ds=decisions.iter().filter(|d|{let t=d.get("decision_at_ms").and_then(|v|v.as_i64()).unwrap_or(0);t>=from&&t<to}).collect::<Vec<_>>();
 let fs=fills.iter().filter(|f|{let t=f.get("ts_ms").and_then(|v|v.as_i64()).unwrap_or(0);t>=from&&t<to}).collect::<Vec<_>>();
 let count=|action:&str|ds.iter().filter(|d|d.get("action").and_then(|v|v.as_str()).is_some_and(|a|a.eq_ignore_ascii_case(action))).count();
 let pnl=fs.iter().filter_map(|f|f.get("realized_pnl").and_then(|v|v.as_f64())).sum::<f64>();
 Ok(serde_json::json!({"decision_count":ds.len(),"buy_decisions":count("buy"),"sell_decisions":count("sell"),"wait_decisions":count("wait"),"fills_returned_in_range":fs.len(),"realized_pnl_from_returned_fills":pnl,"provider_run_id":run_id,"metrics_source":"persisted_owner_scoped_chunks"}))
}

pub(crate) async fn run_walk_forward(
 axum::extract::State(state):axum::extract::State<crate::models::AppState>,
 headers:axum::http::HeaderMap,axum::Json(input):axum::Json<WalkForwardRequest>,
)->axum::response::Response{
 use axum::response::IntoResponse;
 let owner=match crate::handlers::authenticated_owner_uid(&state,&headers).await{
  Ok(uid)=>uid,Err(status)=>return(status,axum::Json(serde_json::json!({"error":"valid sign-in is required"}))).into_response()
 };
 let provider=input.provider.trim().to_ascii_lowercase();
 if !crate::providers::descriptor(&provider).is_some_and(|item|item.historical){
  return (axum::http::StatusCode::UNPROCESSABLE_ENTITY,axum::Json(serde_json::json!({"error":"provider does not support historical replay"}))).into_response()
 }
 let Some(request_from)=input.request.get("from_ms").and_then(|v|v.as_i64()) else{
  return (axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"provider request must include from_ms"}))).into_response()
 };
 let Some(request_to)=input.request.get("to_ms").and_then(|v|v.as_i64()) else{
  return (axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"provider request must include to_ms"}))).into_response()
 };
 if request_from!=input.config.from_ms||request_to!=input.config.to_ms{
  return (axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"walk-forward config range must exactly match provider request range"}))).into_response()
 }
 let plan=match WalkForwardPlan::build(&input.config){Ok(v)=>v,Err(e)=>return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":e}))).into_response()};
 let run_id=input.run_id.as_deref().map(str::trim).filter(|value|!value.is_empty()).map(str::to_owned)
  .unwrap_or_else(||format!("walk-forward-{:032x}", rand::random::<u128>()));
 if run_id.len()>160||!run_id.bytes().all(|byte|byte.is_ascii_alphanumeric()||b"-_".contains(&byte)){
  return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"invalid walk-forward run ID"}))).into_response()
 }
 let initial=doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"walk_forward","status":"queued",
  "progress":{"completed_folds":0,"total_folds":plan.folds.len() as i64,"phase":"queued"}};
 if let Err(error)=state.backtest_jobs.update_one(doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"walk_forward"},
  doc!{"$setOnInsert":initial},Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await{
  return(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":"walk-forward job initialization failed","details":error.to_string()}))).into_response()
 }
 let mut fold_payloads=Vec::<serde_json::Value>::new();
 let mut fold_metrics=Vec::<serde_json::Value>::new();
 if plan.carry_state{
  let Some(first)=plan.folds.first() else{return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"walk-forward plan has no folds"}))).into_response()};
  let Some(last)=plan.folds.last() else{return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"walk-forward plan has no folds"}))).into_response()};
  match run_provider_payload(state.clone(),headers.clone(),&provider,input.request.clone(),first.train.start_ms(),last.evaluate_end_ms).await{
   Ok(payload)=>{
    for fold in &plan.folds{
     match persisted_fold_metrics(&state,&owner,&payload,fold.evaluate_start_ms,fold.evaluate_end_ms).await{Ok(value)=>fold_metrics.push(value),Err(error)=>return(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":error}))).into_response()}
    }
    fold_payloads=vec![payload;plan.folds.len()];
   },
   Err(error)=>return (axum::http::StatusCode::BAD_GATEWAY,axum::Json(serde_json::json!({"error":error}))).into_response(),
  }
  let _=state.backtest_jobs.update_one(doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"walk_forward"},
   doc!{"$set":{"status":"running","progress.completed_folds":plan.folds.len() as i64,
    "progress.total_folds":plan.folds.len() as i64,"progress.phase":"in_sample_carry"}},None).await;
  if let Some(session_id)=input.session_id.as_deref(){
   let _=state.backtest_sessions.update_one(doc!{"owner_uid":&owner,"session_id":session_id},
    doc!{"$set":{"walk_forward_progress.completed_folds":plan.folds.len() as i64,
     "walk_forward_progress.total_folds":plan.folds.len() as i64,"walk_forward_progress.status":"running"}},None).await;
  }
 }else{
  for (index,fold) in plan.folds.iter().enumerate(){
   match run_provider_payload(state.clone(),headers.clone(),&provider,input.request.clone(),fold.train.start_ms(),fold.evaluate_end_ms).await{
    Ok(payload)=>{
     match persisted_fold_metrics(&state,&owner,&payload,fold.evaluate_start_ms,fold.evaluate_end_ms).await{Ok(value)=>fold_metrics.push(value),Err(error)=>return(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":error}))).into_response()}
     fold_payloads.push(payload)
    },
    Err(error)=>return (axum::http::StatusCode::BAD_GATEWAY,axum::Json(serde_json::json!({"error":error}))).into_response(),
   }
   let _=state.backtest_jobs.update_one(doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"walk_forward"},doc!{"$set":{"status":"running","progress.completed_folds":(index+1) as i64,"progress.total_folds":plan.folds.len() as i64,"progress.phase":"in_sample"}},None).await;
   if let Some(session_id)=input.session_id.as_deref(){
    let _=state.backtest_sessions.update_one(doc!{"owner_uid":&owner,"session_id":session_id},
     doc!{"$set":{"walk_forward_progress.completed_folds":(index+1) as i64,
      "walk_forward_progress.total_folds":plan.folds.len() as i64,"walk_forward_progress.status":"running"}},None).await;
   }
  }
 }
 let _=state.backtest_jobs.update_one(doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"walk_forward"},doc!{"$set":{"status":"running","progress.phase":"out_of_sample"}},None).await;
 let holdout_payload=match run_provider_payload(state.clone(),headers.clone(),&provider,input.request.clone(),input.config.from_ms,plan.holdout_end_ms).await{
  Ok(v)=>v,Err(error)=>return(axum::http::StatusCode::BAD_GATEWAY,axum::Json(serde_json::json!({"error":"hold-out replay failed","details":error}))).into_response()
 };
 let holdout=match persisted_fold_metrics(&state,&owner,&holdout_payload,plan.holdout_start_ms,plan.holdout_end_ms).await{Ok(value)=>value,Err(error)=>return(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":error}))).into_response()};
 let result=match execute_walk_forward(&plan,|fold,checkpoint|{
  let payload=fold_payloads.get(fold.index).ok_or("provider replay fold result is missing")?;
  if !plan.carry_state||fold.index+1==plan.folds.len(){
  if let Some(snapshot)=payload.get("adaptive_learning_snapshot"){
   *checkpoint=serde_json::to_vec(snapshot).map_err(|e|format!("adaptive checkpoint serialization failed: {e}"))?;
  }}
  fold_metrics.get(fold.index).cloned().ok_or("persisted fold metrics are missing".into())
 }){
  Ok(mut result)=>{result.holdout_metrics=Some(holdout);result},
  Err(error)=>return (axum::http::StatusCode::UNPROCESSABLE_ENTITY,axum::Json(serde_json::json!({"error":error}))).into_response()
 };
 if let Err(error)=persist_walk_forward_result(&state.backtest_jobs,&owner,&run_id,&result).await{
  return(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":"walk-forward result persistence failed","details":error}))).into_response()
 }
 if let Some(session_id)=input.session_id.as_deref(){
  let _=state.backtest_sessions.update_one(doc!{"owner_uid":&owner,"session_id":session_id},
   doc!{"$set":{"walk_forward_progress.completed_folds":plan.folds.len() as i64,
    "walk_forward_progress.total_folds":plan.folds.len() as i64,"walk_forward_progress.status":"completed",
    "walk_forward_run_id":&run_id}},None).await;
 }
 axum::Json(serde_json::json!({"run_id":run_id,"result":result,"mode":"historical_simulation_only","live_promotion_allowed":false})).into_response()
}

fn owner_job_filter(owner:&str,run_id:&str,kind:&str)->mongodb::bson::Document{
 doc!{"owner_uid":owner,"run_id":run_id,"kind":kind}
}
fn valid_job_id(value:&str)->bool{
 !value.trim().is_empty()&&value.len()<=160
  &&value.bytes().all(|byte|byte.is_ascii_alphanumeric()||b"-_".contains(&byte))
}
pub(crate) async fn get_walk_forward_status(
 axum::extract::State(state):axum::extract::State<crate::models::AppState>,headers:axum::http::HeaderMap,
 axum::extract::Path(run_id):axum::extract::Path<String>,
)->axum::response::Response{
 use axum::response::IntoResponse;
 let owner=match crate::handlers::authenticated_owner_uid(&state,&headers).await{Ok(uid)=>uid,Err(status)=>return(status,axum::Json(serde_json::json!({"error":"valid sign-in is required"}))).into_response()};
 if !valid_job_id(&run_id){return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"invalid walk-forward run ID"}))).into_response()}
 match state.backtest_jobs.find_one(owner_job_filter(&owner,&run_id,"walk_forward"),None).await{
  Ok(Some(mut doc))=>{
   doc.remove("_id");
   let mut value=mongodb::bson::from_document::<serde_json::Value>(doc).unwrap_or(serde_json::Value::Null);
   if let Some(object)=value.as_object_mut(){
    let result=serde_json::json!({"folds":object.get("folds"),"aggregate_metrics":object.get("aggregate_metrics"),
     "holdout_metrics":object.get("holdout_metrics"),"holdout_start_ms":object.get("holdout_start_ms"),
     "holdout_end_ms":object.get("holdout_end_ms"),"carry_state":object.get("carry_state"),
     "live_promotion_allowed":object.get("live_promotion_allowed")});
    object.insert("result".into(),result);
   }
   axum::Json(value).into_response()
  },
  Ok(None)=>(axum::http::StatusCode::NOT_FOUND,axum::Json(serde_json::json!({"error":"walk-forward run not found"}))).into_response(),
  Err(_)=>(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":"walk-forward progress unavailable"}))).into_response()
 }
}

#[derive(Debug,Clone,Deserialize)]
pub(crate) struct FeeSensitivitySweepRequest{
 #[serde(default)]pub run_id:Option<String>,
 pub provider:String,pub request:serde_json::Value,pub config:ParameterSweepConfig,
 pub holdout_start_ms:i64,#[serde(default)]pub session_id:Option<String>,
}
pub(crate) async fn run_fee_sensitivity_sweep(
 axum::extract::State(state):axum::extract::State<crate::models::AppState>,
 headers:axum::http::HeaderMap,axum::Json(input):axum::Json<FeeSensitivitySweepRequest>,
)->axum::response::Response{
 use axum::response::IntoResponse;
 let owner=match crate::handlers::authenticated_owner_uid(&state,&headers).await{
  Ok(uid)=>uid,Err(status)=>return(status,axum::Json(serde_json::json!({"error":"valid sign-in is required"}))).into_response()
 };
 let provider=input.provider.trim().to_ascii_lowercase();
 if !crate::providers::descriptor(&provider).is_some_and(|item|item.historical){
  return(axum::http::StatusCode::UNPROCESSABLE_ENTITY,axum::Json(serde_json::json!({"error":"provider does not support historical replay"}))).into_response()
 }
 let Some(from_ms)=input.request.get("from_ms").and_then(serde_json::Value::as_i64) else{
  return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"provider request must include from_ms"}))).into_response()
 };
 let Some(to_ms)=input.request.get("to_ms").and_then(serde_json::Value::as_i64) else{
  return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"provider request must include to_ms"}))).into_response()
 };
 let range=match InSampleRange::new(from_ms,input.holdout_start_ms,input.holdout_start_ms){
  Ok(value)=>value,Err(error)=>return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":error}))).into_response()
 };
 if input.holdout_start_ms>=to_ms{
  return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"holdout_start_ms must precede provider request to_ms"}))).into_response()
 }
 if input.config.thresholds.is_empty()||input.config.max_trials==0||input.config.max_trials>MAX_SWEEP_TRIALS
  ||input.config.thresholds.len()>input.config.max_trials
  ||input.config.thresholds.iter().any(|value|!value.is_finite()||*value<0.0||*value>1_000.0){
  return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"fee basis-point trials must be finite, non-negative and within the 256-trial cap"}))).into_response()
 }
 let run_id=input.run_id.as_deref().map(str::trim).filter(|value|!value.is_empty()).map(str::to_owned)
  .unwrap_or_else(||format!("fee-sweep-{:032x}", rand::random::<u128>()));
 if run_id.len()>160||!run_id.bytes().all(|byte|byte.is_ascii_alphanumeric()||b"-_".contains(&byte)){
  return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"invalid fee sweep run ID"}))).into_response()
 }
 let initial=doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"parameter_sweep","status":"queued",
  "progress":{"completed_trials":0,"total_trials":input.config.thresholds.len() as i64,"phase":"in_sample"}};
 if let Err(error)=state.backtest_jobs.update_one(doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"parameter_sweep"},
  doc!{"$setOnInsert":initial},Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await{
  return(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":"fee sweep job initialization failed","details":error.to_string()}))).into_response()
 }
 let mut scores=std::collections::BTreeMap::<u64,f64>::new();
 let mut unique=std::collections::BTreeSet::new();
 let mut trial_payloads=Vec::new();
 for (index,fee_bps) in input.config.thresholds.iter().enumerate(){
  if !unique.insert(fee_bps.to_bits()){continue}
  let mut request=input.request.clone();
  let Some(object)=request.as_object_mut() else{return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"provider request must be an object"}))).into_response()};
  object.insert("fee_bps".into(),serde_json::Value::from(*fee_bps));
  match run_provider_payload(state.clone(),headers.clone(),&provider,request,range.start_ms(),range.end_ms()).await{
   Ok(payload)=>{
    let score=payload.pointer("/execution/net_return_pct").and_then(serde_json::Value::as_f64)
     .filter(|value|value.is_finite());
    let Some(score)=score else{return(axum::http::StatusCode::UNPROCESSABLE_ENTITY,axum::Json(serde_json::json!({"error":"provider replay did not return a finite net return for the fee sweep"}))).into_response()};
    scores.insert(fee_bps.to_bits(),score);
    trial_payloads.push(serde_json::json!({"fee_bps":fee_bps,"score_net_return_pct":score,"provider_run_id":payload.pointer("/run/run_id")}));
   }
   Err(error)=>return(axum::http::StatusCode::BAD_GATEWAY,axum::Json(serde_json::json!({"error":error,"fee_bps":fee_bps}))).into_response()
  }
  let _=state.backtest_jobs.update_one(doc!{"owner_uid":&owner,"run_id":&run_id,"kind":"parameter_sweep"},
   doc!{"$set":{"status":"running","progress.completed_trials":trial_payloads.len() as i64,
    "progress.total_trials":input.config.thresholds.len() as i64,"progress.phase":"in_sample"}},None).await;
  if let Some(session_id)=input.session_id.as_deref(){
   let _=state.backtest_sessions.update_one(doc!{"owner_uid":&owner,"session_id":session_id},
    doc!{"$set":{"fee_sweep_progress.completed_trials":(index+1) as i64,
     "fee_sweep_progress.total_trials":input.config.thresholds.len() as i64,"fee_sweep_progress.status":"running"}},None).await;
  }
 }
 let mut result=match run_parameter_sweep(range,&input.config,|_,fee|scores.get(&fee.to_bits()).copied().ok_or("fee sweep trial score missing".into())){
  Ok(value)=>value,Err(error)=>return(axum::http::StatusCode::UNPROCESSABLE_ENTITY,axum::Json(serde_json::json!({"error":error}))).into_response()
 };
 result.parameter=Some("fee_bps".into());
 result.provider=Some(provider.clone());
 result.trial_run_ids=trial_payloads.iter().filter_map(|trial|trial.get("provider_run_id").and_then(serde_json::Value::as_str).map(str::to_owned)).collect();
 if let Err(error)=persist_parameter_sweep(&state.backtest_jobs,&owner,&run_id,&result).await{
  return(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":"parameter sweep persistence failed","details":error}))).into_response()
 }
 if let Some(session_id)=input.session_id.as_deref(){
  let _=state.backtest_sessions.update_one(doc!{"owner_uid":&owner,"session_id":session_id},
   doc!{"$set":{"fee_sweep_progress.completed_trials":trial_payloads.len() as i64,
    "fee_sweep_progress.total_trials":trial_payloads.len() as i64,"fee_sweep_progress.status":"completed"}},None).await;
 }
 axum::Json(serde_json::json!({"run_id":run_id,"status":"completed","parameter":"fee_bps","score":"net_return_pct",
  "result":result,"trial_runs":trial_payloads,"holdout_read":false,"label":"in_sample_only"})).into_response()
}

#[cfg(test)]
fn fold_payload_metrics(
    payload: &serde_json::Value,
    start_ms: i64,
    end_ms: i64,
) -> serde_json::Value {
    let in_range = |value: &serde_json::Value, key: &str| {
        value.get(key).and_then(serde_json::Value::as_i64)
            .is_some_and(|timestamp| timestamp >= start_ms && timestamp < end_ms)
    };
    let decisions = payload.get("decisions").and_then(serde_json::Value::as_array)
        .map(Vec::as_slice).unwrap_or_default();
    let decisions = decisions.iter().filter(|decision| in_range(decision, "decision_at_ms"))
        .collect::<Vec<_>>();
    let buy_decisions = decisions.iter().filter(|decision| {
        decision.get("action").and_then(serde_json::Value::as_str)
            .is_some_and(|action| action.eq_ignore_ascii_case("buy"))
    }).count();
    let sell_decisions = decisions.iter().filter(|decision| {
        decision.get("action").and_then(serde_json::Value::as_str)
            .is_some_and(|action| action.eq_ignore_ascii_case("sell"))
    }).count();
    let fills = payload.pointer("/execution/fills")
        .and_then(serde_json::Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let fills = fills.iter().filter(|fill| in_range(fill, "ts_ms"))
        .collect::<Vec<_>>();
    let realized_pnl = fills.iter().filter_map(|fill| {
        fill.get("realized_pnl").and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite())
    }).sum::<f64>();
    serde_json::json!({
        "decision_count": decisions.len(),
        "buy_decisions": buy_decisions,
        "sell_decisions": sell_decisions,
        "fills_returned_in_range": fills.len(),
        "realized_pnl_from_returned_fills": realized_pnl,
    })
}

#[cfg(test)]
mod fold_payload_metric_tests{
 use super::fold_payload_metrics;
 #[test]
 fn fold_metrics_exclude_training_and_future_decisions_and_fills(){
  let payload=serde_json::json!({
   "events":[{"ts_ms":999,"raw":"must-not-escape"}],
   "run":{"run_id":"provider-run"},
   "decisions":[
    {"decision_at_ms":99,"action":"buy"},
    {"decision_at_ms":100,"action":"buy"},
    {"decision_at_ms":199,"action":"sell"},
    {"decision_at_ms":200,"action":"sell"}
   ],
   "execution":{"net_return_pct":12.0,"fills":[
    {"ts_ms":99,"realized_pnl":10.0},
    {"ts_ms":100,"realized_pnl":1.0},
    {"ts_ms":199,"realized_pnl":2.0},
    {"ts_ms":200,"realized_pnl":20.0}
   ]}
  });
  let metrics=fold_payload_metrics(&payload,100,200);
  assert_eq!(metrics["decision_count"],2);
  assert_eq!(metrics["buy_decisions"],1);
  assert_eq!(metrics["sell_decisions"],1);
  assert_eq!(metrics["fills_returned_in_range"],2);
  assert_eq!(metrics["realized_pnl_from_returned_fills"],3.0);
  assert!(metrics.get("execution_summary").is_none());
  assert!(metrics.get("events").is_none());
 }
}

pub(crate) async fn get_parameter_sweep_status(
 axum::extract::State(state):axum::extract::State<crate::models::AppState>,headers:axum::http::HeaderMap,
 axum::extract::Path(run_id):axum::extract::Path<String>,
)->axum::response::Response{
 use axum::response::IntoResponse;
 let owner=match crate::handlers::authenticated_owner_uid(&state,&headers).await{
  Ok(uid)=>uid,Err(status)=>return(status,axum::Json(serde_json::json!({"error":"valid sign-in is required"}))).into_response()
 };
 if !valid_job_id(&run_id){return(axum::http::StatusCode::BAD_REQUEST,axum::Json(serde_json::json!({"error":"invalid parameter sweep run ID"}))).into_response()}
 match state.backtest_jobs.find_one(owner_job_filter(&owner,&run_id,"parameter_sweep"),None).await{
  Ok(Some(mut document))=>{document.remove("_id");axum::Json(mongodb::bson::from_document::<serde_json::Value>(document).unwrap_or(serde_json::Value::Null)).into_response()},
  Ok(None)=>(axum::http::StatusCode::NOT_FOUND,axum::Json(serde_json::json!({"error":"parameter sweep run not found"}))).into_response(),
  Err(_)=>(axum::http::StatusCode::SERVICE_UNAVAILABLE,axum::Json(serde_json::json!({"error":"parameter sweep progress unavailable"}))).into_response()
 }
}

#[cfg(test)]
mod validation_job_scope_tests{
 use super::{owner_job_filter,valid_job_id};
 #[test]
 fn progress_queries_are_owner_scoped_and_kind_scoped(){
  let filter=owner_job_filter("owner-1","wf-1","walk_forward");
  assert_eq!(filter.get_str("owner_uid").unwrap(),"owner-1");
  assert_eq!(filter.get_str("run_id").unwrap(),"wf-1");
  assert_eq!(filter.get_str("kind").unwrap(),"walk_forward");
  assert_ne!(filter,owner_job_filter("owner-2","wf-1","walk_forward"));
  assert_ne!(filter,owner_job_filter("owner-1","wf-1","parameter_sweep"));
 }
 #[test]
 fn job_ids_reject_blank_and_unbounded_or_untrusted_values(){
  assert!(valid_job_id("wf-123"));
  assert!(!valid_job_id(""));
  assert!(!valid_job_id("../other-owner"));
  assert!(!valid_job_id(&"x".repeat(161)));
 }
}

#[cfg(test)]
mod walk_forward_checkpoint_tests{
 use super::*;
 #[test]
 fn fresh_folds_persist_independent_serialized_learner_checkpoints(){
  let plan=WalkForwardPlan::build(&WalkForwardConfig{from_ms:1_000,to_ms:100_000,train_ms:20_000,
   evaluate_ms:10_000,step_ms:10_000,holdout_ms:10_000,folds:3,carry_state:false}).unwrap();
  let result=execute_walk_forward(&plan,|fold,checkpoint|{
   checkpoint.extend_from_slice(format!("checkpoint-{}",fold.index).as_bytes());
   Ok(serde_json::json!({"score":fold.index as f64}))
  }).unwrap();
  assert!(result.folds.iter().all(|fold|fold.learner_checkpoint.is_some()));
  assert_ne!(result.folds[0].learner_checkpoint,result.folds[1].learner_checkpoint);
  assert_eq!(result.learner_checkpoint,result.folds.last().unwrap().learner_checkpoint);
 }
 #[test]
 fn carry_mode_retains_a_single_serialized_checkpoint_across_folds(){
  let plan=WalkForwardPlan::build(&WalkForwardConfig{from_ms:1_000,to_ms:100_000,train_ms:20_000,
   evaluate_ms:10_000,step_ms:10_000,holdout_ms:10_000,folds:3,carry_state:true}).unwrap();
  let result=execute_walk_forward(&plan,|fold,checkpoint|{
   checkpoint.extend_from_slice(format!("fold-{}",fold.index).as_bytes());
   Ok(serde_json::json!({"score":1.0}))
  }).unwrap();
  assert!(result.folds.iter().all(|fold|fold.learner_checkpoint.is_some()));
  assert_eq!(result.learner_checkpoint,result.folds.last().unwrap().learner_checkpoint);
 }
}
