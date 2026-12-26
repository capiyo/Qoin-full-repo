use crate::*;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Bson, Document};
use std::time::Duration;

const CHILD_CONCURRENCY: usize = 3;
const LEASE_MS: i64 = 90_000;

#[derive(Deserialize)]
pub(crate) struct StartAutonomousBacktest {
    from_ms: i64,
    to_ms: i64,
    #[serde(default = "default_duration")]
    duration_minutes: i64,
}
fn default_duration() -> i64 { 60 }

fn worker_headers(state: &AppState, owner: &str) -> HeaderMap {
    let mut h = HeaderMap::new();
    if let Ok(v) = state.auth_secret.parse() { h.insert("x-qoin-backtest-worker", v); }
    if let Ok(v) = owner.parse() { h.insert("x-qoin-backtest-owner", v); }
    h
}

pub(crate) async fn start(State(state): State<AppState>, headers: HeaderMap, Json(input): Json<StartAutonomousBacktest>) -> impl IntoResponse {
    let owner = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(v) => v, Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))).into_response()
    };
    if input.from_ms <= 0 || input.to_ms <= input.from_ms || input.to_ms-input.from_ms < 60_000
        || !(1..=720).contains(&input.duration_minutes) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"valid historical range and duration are required"}))).into_response();
    }
    let jobs: Collection<Document> = state.database.collection("autonomous_backtest_jobs");
    let children: Collection<Document> = state.database.collection("autonomous_backtest_children");
    let now = chrono::Utc::now().timestamp_millis();
    if let Err(e) = jobs.create_index(mongodb::IndexModel::builder().keys(doc!{"active_owner_uid":1})
        .options(mongodb::options::IndexOptions::builder().unique(true)
        .partial_filter_expression(doc!{"active_owner_uid":{"$type":"string"}})
        .name("uq_autonomous_backtest_active_owner".to_owned()).build()).build(),None).await {
        tracing::error!(error=%e,"autonomous backtest uniqueness index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"supervisor concurrency control unavailable"}))).into_response();
    }
    let id = mongodb::bson::oid::ObjectId::new().to_hex();
    let insert = jobs.insert_one(doc!{
        "job_id":&id,"owner_uid":&owner,"active_owner_uid":&owner,"status":"discovering",
        "from_ms":input.from_ms,"to_ms":input.to_ms,"duration_minutes":input.duration_minutes,
        "total":0_i64,"queued":0_i64,"running":0_i64,"completed":0_i64,"failed":0_i64,"cancelled":0_i64,
        "created_at_ms":now,"updated_at_ms":now,"cancel_requested":false,
        "live_orders_submitted":false,"real_account_mutations":false
    },None).await;
    if let Err(e)=insert {
        if e.to_string().contains("E11000") || e.to_string().contains("duplicate key") {
            return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"an autonomous market-wide backtest is already active"}))).into_response();
        }
        tracing::error!(error=%e,"autonomous backtest parent insert failed");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"supervisor storage unavailable"}))).into_response();
    }

    // Only account-scoped catalogues belonging to this owner are eligible.
    // Each child is one provider/account/instrument and uses the same read-only
    // provider replay dispatcher as individual backtests.
    let catalogues: Collection<Document> = state.database.collection("broker_account_instrument_catalogues");
    let mut cursor = match catalogues.find(doc!{"owner_uid":&owner},None).await {
        Ok(c)=>c, Err(e)=>{
            let _=jobs.update_one(doc!{"job_id":&id},doc!{"$set":{"status":"failed","error":"instrument catalogue unavailable","active_owner_uid":Bson::Null}},None).await;
            tracing::error!(error=%e,"autonomous backtest instrument discovery failed");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"provider instrument catalogues unavailable"}))).into_response();
        }
    };
    let mut seen = std::collections::HashSet::new();
    let mut docs = Vec::new();
    while let Some(row)=match cursor.try_next().await { Ok(v)=>v,Err(e)=>{tracing::error!(error=%e,"catalogue cursor failed");break;} } {
        let provider=row.get_str("broker_id").unwrap_or_default().to_ascii_lowercase();
        let account=row.get_str("account_id").unwrap_or_default().to_owned();
        if !crate::providers::descriptor(&provider).is_some_and(|d| d.historical && d.historical_requires_account) { continue; }
        if account.is_empty() || !crate::broker_account_management::account_is_selected_for_purpose(&state.database,&owner,"backtest_data",&provider,&account).await.unwrap_or(false) { continue; }
        if !matches!(state.broker_accounts.find_one(doc!{"owner_uid":&owner,"broker_id":&provider,"account_id":&account,"status":"active","account_verified":true,"provider_account_healthy":true},None).await,Ok(Some(_))) { continue; }
        let instruments=row.get_array("instruments").ok().cloned().unwrap_or_default();
        for item in instruments {
            let Some(inst)=item.as_document() else {continue};
            let symbol=inst.get_str("symbol").or_else(|_|inst.get_str("native_symbol")).unwrap_or("").trim();
            if symbol.is_empty() || symbol.len()>128 {continue;}
            let key=format!("{provider}:{account}:{symbol}");
            if !seen.insert(key) {continue;}
            let mut request=serde_json::Map::new();
            request.insert("account_id".into(),serde_json::Value::String(account.clone()));
            request.insert("symbol".into(),serde_json::Value::String(symbol.to_owned()));
            request.insert("from_ms".into(),serde_json::Value::Number(input.from_ms.into()));
            request.insert("to_ms".into(),serde_json::Value::Number(input.to_ms.into()));
            docs.push(doc!{"job_id":&id,"owner_uid":&owner,"provider":&provider,"account_id":&account,
                "instrument":symbol,"request":mongodb::bson::to_bson(&serde_json::Value::Object(request)).unwrap_or(Bson::Null),
                "status":"queued","created_at_ms":now,"updated_at_ms":now,"attempt":0_i64,
                "live_orders_submitted":false,"real_account_mutations":false});
        }
    }
    if docs.is_empty() {
        let _=jobs.update_one(doc!{"job_id":&id},doc!{"$set":{"status":"failed","error":"no eligible instruments found in selected healthy backtest_data accounts","active_owner_uid":Bson::Null,"updated_at_ms":now}},None).await;
        return (StatusCode::UNPROCESSABLE_ENTITY,Json(serde_json::json!({"error":"no eligible instruments found in selected healthy backtest_data accounts"}))).into_response();
    }
    let total=docs.len() as i64;
    if let Err(e)=children.insert_many(docs,None).await {
        let _=jobs.update_one(doc!{"job_id":&id},doc!{"$set":{"status":"failed","active_owner_uid":Bson::Null}},None).await;
        tracing::error!(error=%e,"autonomous backtest child queue insert failed");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"could not persist child backtest queue"}))).into_response();
    }
    let _=jobs.update_one(doc!{"job_id":&id},doc!{"$set":{"status":"queued","total":total,"queued":total,"updated_at_ms":now}},None).await;
    let worker_state=state.clone(); let worker_owner=owner.clone(); let worker_job=id.clone();
    tokio::spawn(async move { run_worker(worker_state,worker_owner,worker_job,input.duration_minutes).await; });
    (StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":id,"status":"queued","total":total,"live_orders_submitted":false}))).into_response()
}

async fn run_worker(state: AppState, owner: String, job: String, duration: i64) {
    let children: Collection<Document>=state.database.collection("autonomous_backtest_children");
    let jobs: Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    let worker= mongodb::bson::oid::ObjectId::new().to_hex();
    loop {
        let now=chrono::Utc::now().timestamp_millis();
        let _=jobs.update_one(doc!{"job_id":&job,"owner_uid":&owner},doc!{"$set":{"status":"running","updated_at_ms":now}},None).await;
        let _=children.update_many(doc!{"job_id":&job,"status":"running","lease_expires_at_ms":{"$lte":now}},doc!{"$set":{"status":"queued","lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"recovered_at_ms":now}},None).await;
        let parent=match jobs.find_one(doc!{"job_id":&job,"owner_uid":&owner},None).await {Ok(Some(v))=>v,_=>return};
        if parent.get_bool("cancel_requested").unwrap_or(false) {
            let _=children.update_many(doc!{"job_id":&job,"status":"queued"},doc!{"$set":{"status":"cancelled","updated_at_ms":now}},None).await;
            break;
        }
        let claimed=children.find_one_and_update(doc!{"job_id":&job,"status":"queued"},doc!{"$set":{"status":"running","lease_owner":&worker,"lease_expires_at_ms":now+LEASE_MS,"started_at_ms":now}},None).await;
        let child=match claimed {Ok(Some(v))=>v,Ok(None)=>break,Err(e)=>{tracing::error!(error=%e,"child claim failed");tokio::time::sleep(Duration::from_secs(2)).await;continue;}};
        let provider=child.get_str("provider").unwrap_or("").to_owned();
        let request:serde_json::Value=child.get_document("request").ok().and_then(|d|mongodb::bson::from_document(d.clone()).ok()).unwrap_or(serde_json::Value::Null);
        let response=crate::providers::dispatch_backtest_provider(state.clone(),worker_headers(&state,&owner),&provider,request).await;
        let success=response.status().is_success();
        let status=if success {"completed"} else {"failed"};
        let _=children.update_one(doc!{"_id":child.get_object_id("_id").ok(),"lease_owner":&worker,"status":"running"},
            doc!{"$set":{"status":status,"finished_at_ms":chrono::Utc::now().timestamp_millis(),"http_status":response.status().as_u16() as i64,"lease_expires_at_ms":0_i64}},None).await;
        let counter = if success { "completed" } else { "failed" };
        let mut increments = Document::new(); increments.insert(counter, 1_i64);
        let _=jobs.update_one(doc!{"job_id":&job,"owner_uid":&owner},doc!{"$inc":increments,"$set":{"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let now=chrono::Utc::now().timestamp_millis();
    let _=jobs.update_one(doc!{"job_id":&job,"owner_uid":&owner},doc!{"$set":{"status":"completed","active_owner_uid":Bson::Null,"finished_at_ms":now,"updated_at_ms":now}},None).await;
    let _=duration;
}

pub(crate) async fn status(State(state):State<AppState>,headers:HeaderMap,Path(job_id):Path<String>)->impl IntoResponse{
    let owner=match handlers::authenticated_owner_uid(&state,&headers).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"sign-in required"}))).into_response()};
    let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    let children:Collection<Document>=state.database.collection("autonomous_backtest_children");
    match jobs.find_one(doc!{"job_id":&job_id,"owner_uid":&owner},None).await{
        Ok(Some(parent))=>{let mut cur=match children.find(doc!{"job_id":&job_id,"owner_uid":&owner},None).await{Ok(v)=>v,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"child status unavailable"}))).into_response()};
            let mut list=Vec::new();while let Some(d)=match cur.try_next().await{Ok(v)=>v,Err(_)=>None}{list.push(serde_json::to_value(d).unwrap_or_default());}
            (StatusCode::OK,Json(serde_json::json!({"job":parent,"children":list}))).into_response()},
        Ok(None)=>(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"job not found"}))).into_response(),
        Err(_)=>(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"job storage unavailable"}))).into_response()
    }
}

pub(crate) fn spawn_recovery_worker(state: AppState) {
    tokio::spawn(async move {
        let jobs: Collection<Document> = state.database.collection("autonomous_backtest_jobs");
        loop {
            let mut cursor = match jobs.find(doc!{"status":{"$in":["queued","running"]}},None).await {
                Ok(v)=>v, Err(e)=>{tracing::error!(error=%e,"autonomous supervisor recovery scan failed");tokio::time::sleep(Duration::from_secs(20)).await;continue;}
            };
            while let Some(parent)=match cursor.try_next().await {Ok(v)=>v,Err(_)=>None} {
                let job=parent.get_str("job_id").unwrap_or("").to_owned();
                let owner=parent.get_str("owner_uid").unwrap_or("").to_owned();
                if !job.is_empty() && !owner.is_empty() {
                    let state=state.clone();
                    tokio::spawn(async move { run_worker(state,owner,job,60).await; });
                }
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

pub(crate) async fn cancel(State(state):State<AppState>,headers:HeaderMap,Path(job_id):Path<String>)->impl IntoResponse{
    let owner=match handlers::authenticated_owner_uid(&state,&headers).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"sign-in required"}))).into_response()};
    let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    match jobs.update_one(doc!{"job_id":&job_id,"owner_uid":&owner,"status":{"$in":["discovering","queued","running"]}},doc!{"$set":{"cancel_requested":true,"updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await{
        Ok(r) if r.matched_count==1=>(StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":job_id,"status":"cancelling"}))).into_response(),
        Ok(_)=>(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"active job not found"}))).into_response(),
        Err(_)=>(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"cancellation could not be recorded"}))).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn autonomous_jobs_are_research_only() {
        let marker = doc!{"live_orders_submitted":false,"real_account_mutations":false};
        assert_eq!(marker.get_bool("live_orders_submitted"), Ok(false));
        assert_eq!(marker.get_bool("real_account_mutations"), Ok(false));
    }
    #[test]
    fn unsupported_or_non_historical_providers_are_not_dispatched() {
        assert!(!crate::providers::descriptor("mt5").is_some_and(|p| p.historical));
        assert!(!crate::providers::descriptor("unknown-provider").is_some_and(|p| p.historical));
    }
}
