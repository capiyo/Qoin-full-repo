//! Owner-scoped, cursor-paginated backtest replay reads.
//! These handlers expose persisted decisions, fills and equity summaries only;
//! raw market events and future windows are never returned.
use axum::{extract::{Path,Query,State},http::{HeaderMap,StatusCode},response::IntoResponse,Json};
use futures_util::TryStreamExt;
use mongodb::{bson::doc,options::FindOptions};
use serde::Deserialize;
use crate::models::AppState;

#[derive(Debug,Deserialize)]
pub(crate) struct ReplayQuery{
 pub from_ms:Option<i64>,pub to_ms:Option<i64>,pub cursor:Option<String>,pub limit:Option<usize>,
}
fn cursor_value(value:Option<&str>)->Result<Option<(i64,String)>,String>{
 let Some(value)=value else{return Ok(None)};
 let (ts,id)=value.split_once('|').ok_or("cursor must be timestamp|record_id")?;
 let ts=ts.parse::<i64>().map_err(|_|"cursor timestamp is invalid")?;
 if ts<=0||id.trim().is_empty()||id.len()>256{return Err("cursor is invalid".into())}
 Ok(Some((ts,id.to_owned())))
}
fn owner_run_filter(owner:&str,run:&str)->mongodb::bson::Document{
 doc!{"run_id":run,"config.owner_uid":owner}
}
async fn owner_run(state:&AppState,owner:&str,run:&str)->Result<bool,mongodb::error::Error>{
 Ok(state.backtest_runs.find_one(owner_run_filter(owner,run),None).await?.is_some())
}
async fn owner(headers:&HeaderMap,state:&AppState)->Result<String,StatusCode>{
 crate::handlers::authenticated_owner_uid(state,headers).await
}
fn valid_range(q:&ReplayQuery)->bool{
 !q.from_ms.is_some_and(|v|v<=0)&&!q.to_ms.is_some_and(|v|v<=0)
 &&!matches!((q.from_ms,q.to_ms),(Some(a),Some(b)) if b<a)
}

pub(crate) async fn equity(State(state):State<AppState>,headers:HeaderMap,Path(run_id):Path<String>,Query(q):Query<ReplayQuery>)->impl IntoResponse{
 let owner=match owner(&headers,&state).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"valid sign-in is required"})))};
 if !valid_range(&q){return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid equity range"})))}
 let limit=q.limit.unwrap_or(500);if !(1..=2_000).contains(&limit){return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"limit must be between 1 and 2000"})))}
 let cursor=match cursor_value(q.cursor.as_deref()){Ok(v)=>v,Err(e)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":e})))};
 let cursor_index=match cursor.as_ref(){Some((_,id))=>match id.parse::<usize>(){Ok(v)=>Some(v),Err(_)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"equity cursor index is invalid"})))},None=>None};
 let mut doc=match state.backtest_runs.find_one(doc!{"run_id":&run_id,"config.owner_uid":&owner},None).await{
  Ok(Some(v))=>v,Ok(None)=>return(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"backtest run not found"}))),Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest run unavailable"})))};
 doc.remove("_id");let run=match mongodb::bson::from_document::<serde_json::Value>(doc){Ok(v)=>v,Err(_)=>return(StatusCode::UNPROCESSABLE_ENTITY,Json(serde_json::json!({"error":"stored run is invalid"})))};
 let all=run.pointer("/aggregate_metrics/diagnostics/equity_series").and_then(|v|v.as_array()).cloned().unwrap_or_default();
 let mut filtered=all.into_iter().enumerate().filter_map(|(index,point)|{
  let ts=point.get("ts_ms").and_then(|v|v.as_i64())?;
  (q.from_ms.is_none_or(|v|ts>=v)&&q.to_ms.is_none_or(|v|ts<=v)
   &&cursor.as_ref().is_none_or(|(after,_)|ts>*after||ts==*after&&cursor_index.is_some_and(|n|index>n)))
   .then_some((index,ts,point))
 }).collect::<Vec<_>>();
 filtered.sort_by_key(|(_,ts,_)|*ts);
 let mut page=filtered.into_iter().take(limit+1).collect::<Vec<_>>();let more=page.len()>limit;
 if more{page.truncate(limit)}
 let next=page.last().map(|(index,ts,_)|format!("{ts}|{index}"));
 let points=page.into_iter().map(|(_,_,point)|point).collect::<Vec<_>>();
 (StatusCode::OK,Json(serde_json::json!({"run_id":run_id,"points":points,"next_cursor":if more{next}else{None},"has_more":more})))
}

pub(crate) async fn trades(State(state):State<AppState>,headers:HeaderMap,Path(run_id):Path<String>,Query(q):Query<ReplayQuery>)->impl IntoResponse{
 let owner=match owner(&headers,&state).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"valid sign-in is required"})))};
 if !valid_range(&q){return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid trade range"})))}
 let limit=q.limit.unwrap_or(500);if !(1..=2_000).contains(&limit){return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"limit must be between 1 and 2000"})))}
 let cursor=match cursor_value(q.cursor.as_deref()){Ok(v)=>v,Err(e)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":e})))};
 match owner_run(&state,&owner,&run_id).await{Ok(true)=>{},Ok(false)=>return(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"backtest run not found"}))),Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest run unavailable"})))}
 let mut db=match state.backtest_fills.find(doc!{"owner_uid":&owner,"run_id":&run_id,"record_type":{"$ne":"decision_chunk"}},Some(FindOptions::builder().sort(doc!{"chunk_index":1}).build())).await{
  Ok(v)=>v,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest trades unavailable"})))};
 let mut values=Vec::<serde_json::Value>::new();
 loop{match db.try_next().await{Ok(Some(chunk))=>{if let Ok(fills)=chunk.get_array("fills"){for fill in fills{if let Ok(v)=mongodb::bson::from_bson::<serde_json::Value>(fill.clone()){values.push(v)}}}},
  Ok(None)=>break,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest trades unavailable"})))}}
 values.sort_by(|a,b|a.get("ts_ms").and_then(|v|v.as_i64()).cmp(&b.get("ts_ms").and_then(|v|v.as_i64())).then_with(||a.get("event_id").and_then(|v|v.as_str()).cmp(&b.get("event_id").and_then(|v|v.as_str()))));
 values.retain(|v|{let ts=v.get("ts_ms").and_then(|v|v.as_i64()).unwrap_or_default();let id=v.get("event_id").and_then(|v|v.as_str()).unwrap_or("");q.from_ms.is_none_or(|n|ts>=n)&&q.to_ms.is_none_or(|n|ts<=n)&&cursor.as_ref().is_none_or(|(t,i)|ts>*t||(ts==*t&&id>*i))});
 let more=values.len()>limit;if more{values.truncate(limit)}
 let next=values.last().map(|v|format!("{}|{}",v.get("ts_ms").and_then(|v|v.as_i64()).unwrap_or_default(),v.get("event_id").and_then(|v|v.as_str()).unwrap_or("")));
 (StatusCode::OK,Json(serde_json::json!({"run_id":run_id,"trades":values,"next_cursor":if more{next}else{None},"has_more":more})))
}

pub(crate) async fn decisions(State(state):State<AppState>,headers:HeaderMap,Path(run_id):Path<String>,Query(q):Query<ReplayQuery>)->impl IntoResponse{
 let owner=match owner(&headers,&state).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"valid sign-in is required"})))};
 if !valid_range(&q){return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid decision range"})))}
 let limit=q.limit.unwrap_or(250);if !(1..=1_000).contains(&limit){return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"limit must be between 1 and 1000"})))}
 let cursor=match cursor_value(q.cursor.as_deref()){Ok(v)=>v,Err(e)=>return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":e})))};
 match owner_run(&state,&owner,&run_id).await{Ok(true)=>{},Ok(false)=>return(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"backtest run not found"}))),Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest run unavailable"})))}
 let mut db=match state.backtest_fills.find(doc!{"owner_uid":&owner,"run_id":&run_id,"record_type":"decision_chunk"},Some(FindOptions::builder().sort(doc!{"chunk_index":1}).build())).await{
  Ok(v)=>v,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest decisions unavailable"})))};
 let mut values=Vec::<crate::state_paced_backtest::StatePacedBacktestDecision>::new();
 loop{match db.try_next().await{Ok(Some(chunk))=>{if let Ok(items)=chunk.get_array("decisions"){for item in items{if let Ok(v)=mongodb::bson::from_bson::<crate::state_paced_backtest::StatePacedBacktestDecision>(item.clone()){values.push(v)}}}},
  Ok(None)=>break,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest decisions unavailable"})))}}
 values.sort_by(|a,b|a.decision_at_ms.cmp(&b.decision_at_ms).then_with(||a.decision_event_id.cmp(&b.decision_event_id)));
 values.retain(|v|q.from_ms.is_none_or(|n|v.decision_at_ms>=n)&&q.to_ms.is_none_or(|n|v.decision_at_ms<=n)&&cursor.as_ref().is_none_or(|(t,id)|v.decision_at_ms>*t||(v.decision_at_ms==*t&&v.decision_event_id>*id)));
 let more=values.len()>limit;if more{values.truncate(limit)}
 let next=values.last().map(|v|format!("{}|{}",v.decision_at_ms,v.decision_event_id));
 (StatusCode::OK,Json(serde_json::json!({"run_id":run_id,"decisions":values,"next_cursor":if more{next}else{None},"has_more":more})))
}

pub(crate) async fn decision(State(state):State<AppState>,headers:HeaderMap,Path((run_id,decision_id)):Path<(String,String)>)->impl IntoResponse{
 let owner=match owner(&headers,&state).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"valid sign-in is required"})))};
 match owner_run(&state,&owner,&run_id).await{Ok(true)=>{},Ok(false)=>return(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"backtest run not found"}))),Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest run unavailable"})))}
 if decision_id.trim().is_empty()||decision_id.len()>256{return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid decision ID"})))}
 let mut db=match state.backtest_fills.find(doc!{"owner_uid":&owner,"run_id":&run_id,"record_type":"decision_chunk"},None).await{Ok(v)=>v,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest decisions unavailable"})))};
 loop{match db.try_next().await{Ok(Some(chunk))=>{if let Ok(items)=chunk.get_array("decisions"){for item in items{if let Ok(v)=mongodb::bson::from_bson::<crate::state_paced_backtest::StatePacedBacktestDecision>(item.clone()){if v.decision_event_id==decision_id{return(StatusCode::OK,Json(serde_json::json!({"run_id":run_id,"decision":v})))}}}}},
  Ok(None)=>break,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest decisions unavailable"})))}}
 (StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"backtest decision not found"})))
}

pub(crate) async fn summary(State(state):State<AppState>,headers:HeaderMap,Path(run_id):Path<String>)->impl IntoResponse{
 let owner=match owner(&headers,&state).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"valid sign-in is required"})))};
 if run_id.trim().is_empty()||run_id.len()>160||!run_id.bytes().all(|b|b.is_ascii_alphanumeric()||b"-_".contains(&b)){
  return(StatusCode::BAD_REQUEST,Json(serde_json::json!({"error":"invalid run_id"})))
 }
 let mut document=match state.backtest_runs.find_one(doc!{"run_id":&run_id,"config.owner_uid":&owner},None).await{
  Ok(Some(v))=>v,Ok(None)=>return(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"backtest run not found"}))),
  Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"backtest run unavailable"})))};
 document.remove("_id");
 let value=match mongodb::bson::from_document::<serde_json::Value>(document){Ok(v)=>v,Err(_)=>return(StatusCode::UNPROCESSABLE_ENTITY,Json(serde_json::json!({"error":"stored backtest run is invalid"})))};
 (StatusCode::OK,Json(serde_json::json!({
  "run_id":value.get("run_id"),"model_version":value.get("model_version"),
  "symbol":value.get("symbol"),"range_start_ms":value.get("range_start_ms"),
  "range_end_ms":value.get("range_end_ms"),"data_mode":value.get("data_mode"),
  "aggregate_metrics":value.get("aggregate_metrics"),
  "execution_assumptions":value.pointer("/config/execution_assumptions"),
  "created_at_ms":value.get("created_at_ms")
 })))
}

#[cfg(test)]
mod replay_query_tests{
 use super::{cursor_value,valid_range,ReplayQuery};
 #[test]fn compound_cursor_rejects_malformed_and_accepts_timestamp_identity(){
  assert!(cursor_value(Some("not-a-cursor")).is_err());
  assert_eq!(cursor_value(Some("123|event-1")).unwrap(),Some((123,"event-1".into())));
  assert!(cursor_value(Some("0|event-1")).is_err());
 }
 #[test]fn replay_ranges_are_nonnegative_and_nonreversed(){
  assert!(valid_range(&ReplayQuery{from_ms:Some(100),to_ms:Some(200),cursor:None,limit:None}));
  assert!(!valid_range(&ReplayQuery{from_ms:Some(200),to_ms:Some(100),cursor:None,limit:None}));
  assert!(!valid_range(&ReplayQuery{from_ms:Some(0),to_ms:None,cursor:None,limit:None}));
 }
}

#[cfg(test)]
mod replay_query_tests {
 use super::{cursor_value,valid_range,ReplayQuery};
 #[test]
 fn replay_cursor_requires_positive_timestamp_and_record_id() {
  assert_eq!(cursor_value(Some("123|decision-1")).unwrap(),Some((123,"decision-1".into())));
  assert!(cursor_value(Some("0|decision-1")).is_err());
  assert!(cursor_value(Some("123|")).is_err());
  assert!(cursor_value(Some("bad")).is_err());
 }
 #[test]
 fn replay_range_rejects_nonpositive_and_inverted_bounds() {
  assert!(!valid_range(&ReplayQuery{from_ms:Some(20),to_ms:Some(10),cursor:None,limit:None}));
  assert!(!valid_range(&ReplayQuery{from_ms:Some(0),to_ms:None,cursor:None,limit:None}));
  assert!(valid_range(&ReplayQuery{from_ms:Some(10),to_ms:Some(20),cursor:None,limit:None}));
 }
}

#[cfg(test)]
mod owner_scope_tests{
 use super::owner_run_filter;
 #[test]
 fn every_run_lookup_is_bound_to_both_owner_and_run(){
  let filter=owner_run_filter("owner-a","run-123");
  assert_eq!(filter.get_str("config.owner_uid").unwrap(),"owner-a");
  assert_eq!(filter.get_str("run_id").unwrap(),"run-123");
  assert_eq!(filter.len(),2);
  assert_ne!(filter,owner_run_filter("owner-b","run-123"));
 }
}
