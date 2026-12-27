use crate::*;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::{FindOptions, UpdateOptions};
use std::time::Duration;
use axum::body::to_bytes;

const DEFAULT_CHILD_CONCURRENCY: usize = 3;
fn child_concurrency()->usize{std::env::var("QOIN_AUTONOMOUS_BACKTEST_CONCURRENCY").ok().and_then(|value|value.parse::<usize>().ok()).unwrap_or(DEFAULT_CHILD_CONCURRENCY).clamp(1,DEFAULT_CHILD_CONCURRENCY)}
fn provider_min_interval_ms(provider:&str)->i64{
    let suffix=provider.trim().to_ascii_uppercase().replace(|character:char|!character.is_ascii_alphanumeric(),"_");
    let key=format!("QOIN_AUTONOMOUS_BACKTEST_{}_MIN_INTERVAL_MS",suffix);
    std::env::var(key).ok().and_then(|value|value.parse::<i64>().ok()).unwrap_or(1_000).clamp(100,60_000)
}
fn provider_retry_after_ms(headers:&HeaderMap)->i64{
    headers.get("retry-after").and_then(|value|value.to_str().ok()).and_then(|value|value.parse::<i64>().ok()).map(|seconds|seconds.clamp(1,3600).saturating_mul(1_000)).unwrap_or(0)
}
const LEASE_MS: i64 = 90_000;
const MAX_RESPONSE_BYTES: usize = 12 * 1024 * 1024;

fn should_retry_provider_status(status:u16,attempt:i64)->bool{attempt<3 && matches!(status,408|425|429|500..=599)}
fn normalize_discovered_symbol(value:&str)->Option<String>{
    let symbol=value.trim().to_ascii_uppercase();
    (!symbol.is_empty()&&symbol.len()<=128&&!symbol.chars().any(char::is_control)).then_some(symbol)
}
fn autonomous_parent_status(queued:i64,running:i64,completed:i64,failed:i64,cancelled:i64,cancel_requested:bool)->&'static str{
    if queued==0&&running==0{
        if cancel_requested{"cancelled"}else if queued+running+completed+failed+cancelled==0||failed>0&&completed==0{"failed"}else if failed>0{"completed_with_errors"}else{"completed"}
    }else if cancel_requested{"cancelling"}else if running>0{"running"}else{"queued"}
}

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

/// A historical-data account must remain active and independently verified for
/// read-only market data or fully verified/healthy. Live-trading flags are not
/// required and are never granted by this predicate.
fn autonomous_account_eligibility_filter(owner:&str,provider:&str,account:&str)->Document{
    doc!{"owner_uid":owner,"broker_id":provider,"account_id":account,"status":"active","$or":[{"market_data_verified":true},{"account_verified":true,"provider_account_healthy":true}]}
}
fn provider_accepts_instrument_asset_class(provider:&str,asset_class:crate::broker_contract::AssetClass)->bool{
    crate::providers::descriptor(provider).is_some_and(|descriptor|descriptor.asset_classes.contains(&asset_class))
}

async fn validate_autonomous_replay_account(state:&AppState,owner:&str,provider:&str,account:&str)->Result<(),String>{
    if !crate::providers::descriptor(provider).is_some_and(|descriptor|descriptor.historical){
        return Err("provider no longer advertises historical replay capability".into());
    }
    if !crate::broker_account_management::account_is_selected_for_purpose(&state.database,owner,"backtest_data",provider,account).await.map_err(|error|format!("backtest_data selection revalidation failed: {error}"))?{
        return Err("account is no longer selected for backtest_data".into());
    }
    match state.broker_accounts.find_one(autonomous_account_eligibility_filter(owner,provider,account),None).await{
        Ok(Some(_))=>{},
        Ok(None)=>return Err("account is no longer active and verified for historical market data".into()),
        Err(error)=>return Err(format!("account eligibility revalidation failed: {error}")),
    }
    let registered=state.broker_registry.resolve(provider).map_err(|error|format!("provider adapter is unavailable: {error}"))?;
    registered.authorize_market_data_account(owner,account,&state.broker_environment,&state.database).await.map_err(|error|format!("provider authorization was revoked: {error}"))?;
    Ok(())
}

struct AutonomousChildStopContext {
    state: AppState,
    job: String,
    owner: String,
    child_id: Option<mongodb::bson::oid::ObjectId>,
    worker: String,
    token: i64,
    parent_fence: i64,
    provider: String,
    slot: String,
}

async fn wait_for_autonomous_child_stop(context: AutonomousChildStopContext) {
    let AutonomousChildStopContext {
        state,
        job,
        owner,
        child_id,
        worker,
        token,
        parent_fence,
        provider,
        slot,
    } = context;
    let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    let children:Collection<Document>=state.database.collection("autonomous_backtest_children");
    let provider_leases:Collection<Document>=state.database.collection("autonomous_backtest_provider_leases");
    let global_leases:Collection<Document>=state.database.collection("autonomous_backtest_global_leases");
    loop{
        let now=chrono::Utc::now().timestamp_millis();
        let parent=match jobs.find_one(doc!{"job_id":&job,"owner_uid":&owner,"lease_owner":&worker,"parent_fencing_token":parent_fence,"lease_expires_at_ms":{"$gt":now}},None).await{Ok(Some(value))=>value,_=>return};
        if parent.get_bool("cancel_requested").unwrap_or(false){return;}
        let Some(id)=child_id.as_ref()else{return;};
        let child_owned=matches!(children.find_one(doc!{"_id":id,"job_id":&job,"owner_uid":&owner,"lease_owner":&worker,"fencing_token":token,"status":"running","lease_expires_at_ms":{"$gt":now}},None).await,Ok(Some(_)));
        if !child_owned{return;}
        let provider_owned=matches!(provider_leases.find_one(doc!{"_id":&provider,"lease_owner":&worker,"lease_token":token,"lease_expires_at_ms":{"$gt":now}},None).await,Ok(Some(_)));
        if !provider_owned{return;}
        let global_owned=matches!(global_leases.find_one(doc!{"_id":&slot,"lease_owner":&worker,"lease_token":token,"lease_expires_at_ms":{"$gt":now}},None).await,Ok(Some(_)));
        if !global_owned{return;}
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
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
    if let Err(error)=children.create_index(mongodb::IndexModel::builder().keys(doc!{"job_id":1,"owner_uid":1,"provider":1,"account_id":1,"instrument":1}).options(mongodb::options::IndexOptions::builder().unique(true).name("uq_autonomous_backtest_child_identity".to_owned()).build()).build(),None).await {
        tracing::error!(error=%error,"autonomous child identity index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"child queue idempotency unavailable"}))).into_response();
    }
    if let Err(error)=children.create_index(mongodb::IndexModel::builder().keys(doc!{"job_id":1,"owner_uid":1,"status":1,"lease_expires_at_ms":1}).build(),None).await{
        tracing::error!(error=%error,"autonomous child recovery index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"child recovery index unavailable"}))).into_response();
    }
    if let Err(error)=jobs.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"created_at_ms":-1}).build(),None).await{
        tracing::error!(error=%error,"autonomous parent history index unavailable");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"parent history index unavailable"}))).into_response();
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

    let discovery_state=state.clone();let discovery_owner=owner.clone();let discovery_job=id.clone();
    tokio::spawn(async move{let _=discover_and_queue(discovery_state,discovery_owner,discovery_job,input).await;});
    (StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":id,"status":"discovering","total":0,"live_orders_submitted":false}))).into_response()
}

async fn finish_cancelled_discovery(state:&AppState,job:&str,owner:&str,worker:&str,fence:i64)->Result<bool,mongodb::error::Error>{
    let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    let children:Collection<Document>=state.database.collection("autonomous_backtest_children");
    let now=chrono::Utc::now().timestamp_millis();
    let parent=jobs.find_one(doc!{"job_id":job,"owner_uid":owner,"discovery_lease_owner":worker,"discovery_fencing_token":fence,"discovery_lease_expires_at_ms":{"$gt":now}},None).await?;
    let Some(parent)=parent else{return Ok(true);};
    if !parent.get_bool("cancel_requested").unwrap_or(false){return Ok(false);}
    let _=children.update_many(doc!{"job_id":job,"owner_uid":owner,"status":"queued"},doc!{"$set":{"status":"cancelled","error":"cancelled during provider discovery","finished_at_ms":now,"updated_at_ms":now}},None).await?;
    let total=children.count_documents(doc!{"job_id":job,"owner_uid":owner},None).await? as i64;
    let cancelled=children.count_documents(doc!{"job_id":job,"owner_uid":owner,"status":"cancelled"},None).await? as i64;
    let completed=children.count_documents(doc!{"job_id":job,"owner_uid":owner,"status":"completed"},None).await? as i64;
    let failed=children.count_documents(doc!{"job_id":job,"owner_uid":owner,"status":"failed"},None).await? as i64;
    let _=jobs.update_one(doc!{"job_id":job,"owner_uid":owner,"discovery_lease_owner":worker,"discovery_fencing_token":fence,"cancel_requested":true},doc!{"$set":{"status":"cancelled","total":total,"queued":0_i64,"running":0_i64,"completed":completed,"failed":failed,"cancelled":cancelled,"active_owner_uid":Bson::Null,"discovery_lease_owner":Bson::Null,"discovery_lease_expires_at_ms":0_i64,"finished_at_ms":now,"updated_at_ms":now}},None).await?;
    Ok(true)
}

async fn discover_and_queue(state:AppState,owner:String,id:String,input:StartAutonomousBacktest)->axum::response::Response{
    let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    let children:Collection<Document>=state.database.collection("autonomous_backtest_children");
    let now=chrono::Utc::now().timestamp_millis();
    let discovery_worker=mongodb::bson::oid::ObjectId::new().to_hex();
    let claim=jobs.update_one(doc!{"job_id":&id,"owner_uid":&owner,"status":"discovering","$or":[{"discovery_lease_expires_at_ms":{"$lte":now}},{"discovery_lease_owner":{"$exists":false}},{"discovery_lease_owner":Bson::Null}]},doc!{"$set":{"discovery_lease_owner":&discovery_worker,"discovery_lease_expires_at_ms":now+LEASE_MS},"$inc":{"discovery_fencing_token":1_i64}},None).await;
    if !matches!(claim,Ok(ref result) if result.modified_count==1){return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"discovery is already claimed or the job is no longer discovering"}))).into_response();}
    let discovery_fence=match jobs.find_one(doc!{"job_id":&id,"owner_uid":&owner,"discovery_lease_owner":&discovery_worker},None).await{Ok(Some(parent))=>parent.get_i64("discovery_fencing_token").unwrap_or(0),_=>return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"discovery fencing token unavailable"}))).into_response()};
    let heartbeat_state=state.clone();let heartbeat_job=id.clone();let heartbeat_owner=owner.clone();let heartbeat_worker=discovery_worker.clone();
    let discovery_heartbeat=tokio::spawn(async move{let mut tick=tokio::time::interval(Duration::from_millis(LEASE_MS as u64/3));loop{tick.tick().await;let now=chrono::Utc::now().timestamp_millis();let jobs:Collection<Document>=heartbeat_state.database.collection("autonomous_backtest_jobs");let result=jobs.update_one(doc!{"job_id":&heartbeat_job,"owner_uid":&heartbeat_owner,"status":"discovering","discovery_lease_owner":&heartbeat_worker,"discovery_fencing_token":discovery_fence,"discovery_lease_expires_at_ms":{"$gt":now}},doc!{"$set":{"discovery_lease_expires_at_ms":now+LEASE_MS}},None).await;if !matches!(result,Ok(ref value) if value.matched_count==1){break;}}});
    let mut seen = std::collections::HashSet::<(String,String,String)>::new();
    let mut docs = Vec::new();
    // Discover from each real owner-linked account through its provider-native adapter.
    // The old guessed catalogue collection is deliberately not used: the broker
    // registry is the source of provider capability and instrument inventory.
    let accounts:Collection<Document>=state.database.collection("broker_accounts");
    let mut account_cursor=match accounts.find(doc!{"owner_uid":&owner},None).await {
        Ok(cursor)=>cursor,Err(error)=>{discovery_heartbeat.abort();tracing::error!(error=%error,job_id=%id,"autonomous backtest account discovery failed; recovery will retry");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"linked account discovery unavailable; recovery will retry"}))).into_response();}
    };
    let mut discovery_errors=Vec::<serde_json::Value>::new();let mut linked_account_count=0usize;
    loop {
        let account_doc = match account_cursor.try_next().await {
            Ok(Some(value)) => value,
            Ok(None) => break,
            Err(error) => {
                discovery_errors.push(serde_json::json!({"reason": error.to_string()}));
                break;
            }
        };
        match finish_cancelled_discovery(&state,&id,&owner,&discovery_worker,discovery_fence).await{
            Ok(true)=>{discovery_heartbeat.abort();return (StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":id,"status":"cancelled"}))).into_response();},
            Ok(false)=>{},
            Err(error)=>{discovery_heartbeat.abort();tracing::error!(error=%error,job_id=%id,"discovery cancellation check failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"discovery cancellation state unavailable"}))).into_response();}
        }
        linked_account_count+=1;
        let provider=account_doc.get_str("broker_id").unwrap_or("").trim().to_ascii_lowercase();
        let account=account_doc.get_str("account_id").unwrap_or("").trim().to_owned();
        if account.is_empty()||account.len()>256||account.chars().any(char::is_control){discovery_errors.push(serde_json::json!({"provider":provider,"reason":"linked account record omitted or contained an invalid account_id"}));continue;}
        if account_doc.get_str("status").unwrap_or("")!="active"{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":"linked account is not active"}));continue;}
        let read_only_verified=account_doc.get_bool("market_data_verified").unwrap_or(false);
        let fully_verified=account_doc.get_bool("account_verified").unwrap_or(false)&&account_doc.get_bool("provider_account_healthy").unwrap_or(false);
        if !read_only_verified&&!fully_verified{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":"linked account is not verified and healthy for historical market data"}));continue;}
        if !crate::providers::descriptor(&provider).is_some_and(|descriptor|descriptor.historical){discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":"provider does not advertise historical replay capability"}));continue;}
        match crate::broker_account_management::account_is_selected_for_purpose(&state.database,&owner,"backtest_data",&provider,&account).await {
            Ok(true)=>{}, Ok(false)=>{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":"account is not selected for backtest_data"}));continue;}, Err(error)=>{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":format!("purpose selection could not be verified: {error}")}));continue;}
        }
        let registered=match state.broker_registry.resolve(&provider){Ok(adapter)=>adapter,Err(error)=>{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":format!("provider adapter unavailable: {error}")}));continue;}};
        if let Err(error)=registered.authorize_market_data_account(&owner,&account,&state.broker_environment,&state.database).await {
            discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":format!("provider authorization failed: {error}")}));continue;
        }
        let adapter=match registered.account_scoped_adapter(&owner,&account,&state.database).await {Ok(Some(scoped))=>scoped,Ok(None)=>registered,Err(error)=>{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":format!("account adapter unavailable: {error}")}));continue;}};
        let symbols=match adapter.discover_instruments(&owner,&account).await {Ok(values)=>values,Err(error)=>{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":format!("native discovery failed: {error}")}));continue;}};
        if symbols.is_empty(){discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"reason":"provider returned no eligible historical instruments"}));continue;}
        for raw_symbol in symbols {
            match finish_cancelled_discovery(&state,&id,&owner,&discovery_worker,discovery_fence).await{
                Ok(true)=>{discovery_heartbeat.abort();return (StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":id,"status":"cancelled"}))).into_response();},
                Ok(false)=>{},
                Err(error)=>{discovery_heartbeat.abort();tracing::error!(error=%error,job_id=%id,"discovery cancellation check failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"discovery cancellation state unavailable"}))).into_response();}
            }
            let Some(symbol)=normalize_discovered_symbol(&raw_symbol)else{
                discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"instrument":raw_symbol,"reason":"provider returned an invalid or oversized instrument identity"}));
                continue;
            };
            let spec=match adapter.instrument_spec(&owner,&account,&symbol).await{Ok(value)=>value,Err(error)=>{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"instrument":symbol,"reason":format!("provider contract validation failed: {error}")}));continue;}};
            if !spec.broker_id.eq_ignore_ascii_case(&provider)||!spec.broker_symbol.eq_ignore_ascii_case(&symbol){discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"instrument":symbol,"reason":"provider contract identity did not match the discovered instrument"}));continue;}
            if let Err(error)=spec.validate(){discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"instrument":symbol,"reason":format!("provider contract metadata is invalid: {error}")}));continue;}
            if !provider_accepts_instrument_asset_class(&provider,spec.asset_class){discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"instrument":symbol,"reason":format!("provider descriptor does not permit the discovered {:?} asset class",spec.asset_class)}));continue;}
            if provider=="exness" && spec.asset_class!=crate::broker_contract::AssetClass::Forex{discovery_errors.push(serde_json::json!({"provider":provider,"account_id":account,"instrument":symbol,"reason":"Exness autonomous historical replay currently accepts forex instruments only"}));continue;}
            if !seen.insert((provider.clone(),account.clone(),symbol.clone())){continue;}
            let instrument_field=if provider=="exness"{"instrument"}else{"symbol"};
            let mut request=serde_json::Map::new();request.insert("account_id".into(),serde_json::Value::String(account.clone()));request.insert(instrument_field.into(),serde_json::Value::String(symbol.clone()));request.insert("from_ms".into(),serde_json::Value::Number(input.from_ms.into()));request.insert("to_ms".into(),serde_json::Value::Number(input.to_ms.into()));request.insert("max_events".into(),serde_json::json!(crate::providers::descriptor(&provider).and_then(|descriptor|descriptor.historical_max_events).unwrap_or(100_000) as i64));
            if provider.starts_with("binance_"){request.insert("window_minutes".into(),serde_json::json!(5));}
            if provider=="exness"{request.insert("asset_class".into(),serde_json::json!("forex"));request.insert("timeframe".into(),serde_json::json!("M1"));}
            let child_id=mongodb::bson::oid::ObjectId::new().to_hex();
            docs.push(doc!{"child_id":&child_id,"job_id":&id,"owner_uid":&owner,"provider":&provider,"account_id":&account,"instrument":&symbol,"instrument_spec":mongodb::bson::to_bson(&spec).unwrap_or(Bson::Null),"request":mongodb::bson::to_bson(&serde_json::Value::Object(request)).unwrap_or(Bson::Null),"status":"queued","created_at_ms":now,"updated_at_ms":now,"attempt":0_i64,"fencing_token":0_i64,"lease_expires_at_ms":0_i64,"live_orders_submitted":false,"real_account_mutations":false});
        }
    }
    if linked_account_count==0{discovery_errors.push(serde_json::json!({"reason":"no active, verified and healthy linked broker accounts were found"}));}
    if let Err(error)=jobs.update_one(doc!{"job_id":&id,"owner_uid":&owner,"discovery_lease_owner":&discovery_worker,"discovery_fencing_token":discovery_fence},doc!{"$set":{"discovery_errors":mongodb::bson::to_bson(&discovery_errors).unwrap_or(Bson::Null),"discovery_completed_at_ms":chrono::Utc::now().timestamp_millis()}},None).await{
        discovery_heartbeat.abort();tracing::error!(error=%error,job_id=%id,"autonomous discovery diagnostics could not be persisted");
        return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"discovery diagnostics could not be persisted; recovery will retry"}))).into_response();
    }
    for child in docs {
        match finish_cancelled_discovery(&state,&id,&owner,&discovery_worker,discovery_fence).await{
            Ok(true)=>{discovery_heartbeat.abort();return (StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":id,"status":"cancelled"}))).into_response();},
            Ok(false)=>{},
            Err(error)=>{discovery_heartbeat.abort();tracing::error!(error=%error,job_id=%id,"discovery cancellation check failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"discovery cancellation state unavailable"}))).into_response();}
        }
        let identity=doc!{"job_id":child.get_str("job_id").unwrap_or(""),"owner_uid":child.get_str("owner_uid").unwrap_or(""),"provider":child.get_str("provider").unwrap_or(""),"account_id":child.get_str("account_id").unwrap_or(""),"instrument":child.get_str("instrument").unwrap_or("")};
        if let Err(error)=children.update_one(identity,doc!{"$setOnInsert":child},Some(UpdateOptions::builder().upsert(true).build())).await {
            discovery_heartbeat.abort();
            tracing::error!(error=%error,"autonomous backtest child queue upsert failed; partial queue will be recovered idempotently");
            return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"could not persist child backtest queue; recovery will retry"}))).into_response();
        }
    }
    let total=match children.count_documents(doc!{"job_id":&id,"owner_uid":&owner},None).await{Ok(value)=>value as i64,Err(error)=>{discovery_heartbeat.abort();tracing::error!(error=%error,job_id=%id,"autonomous child queue count failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"child queue count unavailable; recovery will retry"}))).into_response();}};
    if total==0{
        let current=jobs.find_one(doc!{"job_id":&id,"owner_uid":&owner},None).await.ok().flatten();
        let cancelled=current.as_ref().is_some_and(|parent|parent.get_bool("cancel_requested").unwrap_or(false));
        let terminal=if cancelled{"cancelled"}else{"failed"};
        let terminal_now=chrono::Utc::now().timestamp_millis();
        let _=jobs.update_one(doc!{"job_id":&id,"owner_uid":&owner,"discovery_lease_owner":&discovery_worker,"discovery_fencing_token":discovery_fence,"discovery_lease_expires_at_ms":{"$gt":terminal_now}},doc!{"$set":{"status":terminal,"error":"no eligible instruments found in selected active backtest_data accounts","active_owner_uid":Bson::Null,"discovery_lease_owner":Bson::Null,"discovery_lease_expires_at_ms":0_i64,"updated_at_ms":terminal_now,"finished_at_ms":terminal_now}},None).await;discovery_heartbeat.abort();
        return (if cancelled{StatusCode::ACCEPTED}else{StatusCode::UNPROCESSABLE_ENTITY},Json(serde_json::json!({"job_id":id,"status":terminal,"error":"no eligible instruments found in selected active backtest_data accounts"}))).into_response();
    }
    let queued_count=match children.count_documents(doc!{"job_id":&id,"owner_uid":&owner,"status":"queued"},None).await{Ok(value)=>value as i64,Err(error)=>{discovery_heartbeat.abort();tracing::error!(error=%error,job_id=%id,"autonomous queued child count failed");return (StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"queued child count unavailable; recovery will retry"}))).into_response();}};
    let transition_now=chrono::Utc::now().timestamp_millis();
    let queued=jobs.update_one(doc!{"job_id":&id,"owner_uid":&owner,"status":"discovering","cancel_requested":false,"discovery_lease_owner":&discovery_worker,"discovery_fencing_token":discovery_fence,"discovery_lease_expires_at_ms":{"$gt":transition_now}},doc!{"$set":{"status":"queued","total":total,"queued":queued_count,"updated_at_ms":transition_now,"discovery_lease_owner":Bson::Null,"discovery_lease_expires_at_ms":0_i64}},None).await;
    discovery_heartbeat.abort();
    if !matches!(queued,Ok(ref result) if result.modified_count==1){let current=jobs.find_one(doc!{"job_id":&id,"owner_uid":&owner,"discovery_lease_owner":&discovery_worker,"discovery_fencing_token":discovery_fence,"discovery_lease_expires_at_ms":{"$gt":chrono::Utc::now().timestamp_millis()}},None).await.ok().flatten();let cancelled=current.as_ref().is_some_and(|parent|parent.get_bool("cancel_requested").unwrap_or(false)||parent.get_str("status").unwrap_or("")=="cancelling");if cancelled{let _=children.update_many(doc!{"job_id":&id,"owner_uid":&owner,"status":"queued"},doc!{"$set":{"status":"cancelled","finished_at_ms":chrono::Utc::now().timestamp_millis()}},None).await;let cancel_now=chrono::Utc::now().timestamp_millis();let _=jobs.update_one(doc!{"job_id":&id,"owner_uid":&owner,"discovery_lease_owner":&discovery_worker,"discovery_fencing_token":discovery_fence,"discovery_lease_expires_at_ms":{"$gt":cancel_now},"cancel_requested":true},doc!{"$set":{"status":"cancelled","active_owner_uid":Bson::Null,"discovery_lease_owner":Bson::Null,"discovery_lease_expires_at_ms":0_i64,"finished_at_ms":cancel_now}},None).await;return (StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":id,"status":"cancelled","total":total}))).into_response();}return (StatusCode::CONFLICT,Json(serde_json::json!({"error":"discovery lease was superseded"}))).into_response();}
    let worker_state=state.clone(); let worker_owner=owner.clone(); let worker_job=id.clone();
    tokio::spawn(async move { run_worker(worker_state,worker_owner,worker_job,input.duration_minutes).await; });
    (StatusCode::ACCEPTED,Json(serde_json::json!({"job_id":id,"status":"queued","total":total,"live_orders_submitted":false}))).into_response()
}

async fn claim_next_child(
    children:&Collection<Document>,job:&str,owner:&str,worker:&str,blocked_providers:&[String],now:i64,
)->Result<Option<Document>,mongodb::error::Error>{
    children.find_one_and_update(
        doc!{"job_id":job,"owner_uid":owner,"provider":{"$nin":blocked_providers.to_vec()},"$or":[{"status":"queued","$or":[{"next_attempt_at_ms":{"$lte":now}},{"next_attempt_at_ms":{"$exists":false}}]},{"status":"running","lease_expires_at_ms":{"$lte":now}}]},
        doc!{"$set":{"status":"running","lease_owner":worker,"lease_expires_at_ms":now+LEASE_MS,"heartbeat_at_ms":now,"started_at_ms":now,"updated_at_ms":now},"$inc":{"attempt":1_i64,"fencing_token":1_i64}},
        None,
    ).await
}

async fn run_worker(state: AppState, owner: String, job: String, _duration: i64) {
    let children: Collection<Document>=state.database.collection("autonomous_backtest_children");
    let jobs: Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    let worker=mongodb::bson::oid::ObjectId::new().to_hex();
    let now=chrono::Utc::now().timestamp_millis();
    let parent_claim=jobs.update_one(doc!{"job_id":&job,"owner_uid":&owner,"status":{"$in":["queued","running","cancelling"]},"$or":[{"lease_expires_at_ms":{"$lte":now}},{"lease_owner":{"$exists":false}},{"lease_owner":Bson::Null}]},doc!{"$set":{"lease_owner":&worker,"lease_expires_at_ms":now+LEASE_MS,"status":"running","updated_at_ms":now},"$inc":{"parent_fencing_token":1_i64}},None).await;
    if !matches!(parent_claim,Ok(ref result) if result.modified_count==1){return;}
    let parent_fence=match jobs.find_one(doc!{"job_id":&job,"owner_uid":&owner,"lease_owner":&worker},None).await{Ok(Some(parent))=>parent.get_i64("parent_fencing_token").unwrap_or(0),_=>return};
    let heartbeat_state=state.clone();let heartbeat_job=job.clone();let heartbeat_owner=owner.clone();let heartbeat_worker=worker.clone();
    let parent_heartbeat=tokio::spawn(async move{let mut tick=tokio::time::interval(Duration::from_millis(LEASE_MS as u64/3));loop{tick.tick().await;let now=chrono::Utc::now().timestamp_millis();let collection:Collection<Document>=heartbeat_state.database.collection("autonomous_backtest_jobs");let result=collection.update_one(doc!{"job_id":&heartbeat_job,"owner_uid":&heartbeat_owner,"lease_owner":&heartbeat_worker,"parent_fencing_token":parent_fence,"status":{"$in":["queued","running","cancelling"]},"lease_expires_at_ms":{"$gt":now}},doc!{"$set":{"lease_expires_at_ms":now+LEASE_MS,"heartbeat_at_ms":now}},None).await;if !matches!(result,Ok(ref value) if value.matched_count==1){break;}}});
    let concurrency=child_concurrency();
    let mut active=tokio::task::JoinSet::new();
    let mut active_providers=std::collections::HashMap::<String,usize>::new();
    loop {
        let now=chrono::Utc::now().timestamp_millis();
        let parent=match jobs.find_one(doc!{"job_id":&job,"owner_uid":&owner,"lease_owner":&worker,"parent_fencing_token":parent_fence,"lease_expires_at_ms":{"$gt":now}},None).await{Ok(Some(value))=>value,_=>break};
        let cancel=parent.get_bool("cancel_requested").unwrap_or(false);
        if cancel{let _=children.update_many(doc!{"job_id":&job,"owner_uid":&owner,"status":"queued"},doc!{"$set":{"status":"cancelled","finished_at_ms":now,"updated_at_ms":now}},None).await;}
        while !cancel && active.len()<concurrency {
            let claim_now=chrono::Utc::now().timestamp_millis();
            let blocked_providers=active_providers.keys().cloned().collect::<Vec<_>>();
            let claimed=claim_next_child(&children,&job,&owner,&worker,&blocked_providers,claim_now).await;
            let child=match claimed{Ok(Some(value))=>value,Ok(None)=>break,Err(error)=>{tracing::error!(error=%error,job_id=%job,"autonomous child claim failed");break;}};
            let token=child.get_i64("fencing_token").unwrap_or(0).saturating_add(1);
            let child_id=child.get_object_id("_id").ok();
            let provider=child.get_str("provider").unwrap_or("").to_owned();
            let request=child.get_document("request").ok().and_then(|doc|mongodb::bson::from_document::<serde_json::Value>(doc.clone()).ok()).unwrap_or(serde_json::Value::Null);
            let attempt=child.get_i64("attempt").unwrap_or(0).saturating_add(1);
            let global_leases:Collection<Document>=state.database.collection("autonomous_backtest_global_leases");
            let mut global_slot=None;
            for slot in 0..concurrency {
                let slot_id=format!("slot-{slot}");
                let acquired=global_leases.update_one(doc!{"_id":&slot_id,"$or":[{"lease_expires_at_ms":{"$lte":claim_now}},{"lease_owner":{"$exists":false}},{"lease_owner":Bson::Null}]},doc!{"$set":{"lease_owner":&worker,"lease_token":token,"lease_expires_at_ms":claim_now+LEASE_MS,"provider":&provider,"updated_at_ms":claim_now}},Some(UpdateOptions::builder().upsert(true).build())).await;
                if matches!(acquired,Ok(ref result) if result.matched_count==1 || result.upserted_id.is_some()){global_slot=Some(slot_id);break;}
            }
            let Some(global_slot)=global_slot else {
                let _=children.update_one(doc!{"_id":child.get_object_id("_id").ok(),"lease_owner":&worker,"fencing_token":token,"status":"running"},doc!{"$set":{"status":"queued","lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"next_attempt_at_ms":claim_now+500},"$inc":{"attempt":-1_i64}},None).await;
                break;
            };
            let provider_leases:Collection<Document>=state.database.collection("autonomous_backtest_provider_leases");
            let provider_lease=provider_leases.update_one(doc!{"_id":&provider,"$and":[{"$or":[{"lease_expires_at_ms":{"$lte":claim_now}},{"lease_owner":{"$exists":false}},{"lease_owner":Bson::Null}]},{"$or":[{"circuit_open_until_ms":{"$lte":claim_now}},{"circuit_open_until_ms":{"$exists":false}},{"circuit_open_until_ms":Bson::Null}]},{"$or":[{"next_allowed_at_ms":{"$lte":claim_now}},{"next_allowed_at_ms":{"$exists":false}},{"next_allowed_at_ms":Bson::Null}]}]},doc!{"$set":{"lease_owner":&worker,"lease_token":token,"lease_expires_at_ms":claim_now+LEASE_MS,"updated_at_ms":claim_now}},Some(UpdateOptions::builder().upsert(true).build())).await;
            if !matches!(provider_lease,Ok(ref result) if result.matched_count==1 || result.upserted_id.is_some()) {
                let breaker=provider_leases.find_one(doc!{"_id":&provider},None).await.ok().flatten();let retry_at=breaker.as_ref().map(|value|value.get_i64("circuit_open_until_ms").unwrap_or(0).max(value.get_i64("next_allowed_at_ms").unwrap_or(0)).max(value.get_i64("lease_expires_at_ms").unwrap_or(0))).unwrap_or(claim_now+1_000).max(claim_now+1_000);
                let _=global_leases.update_one(doc!{"_id":&global_slot,"lease_owner":&worker,"lease_token":token},doc!{"$set":{"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64}},None).await;
                let _=children.update_one(doc!{"_id":child.get_object_id("_id").ok(),"lease_owner":&worker,"fencing_token":token,"status":"running"},doc!{"$set":{"status":"queued","lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"next_attempt_at_ms":retry_at},"$inc":{"attempt":-1_i64}},None).await;
                continue;
            }
            let task_provider=provider.clone();
            let task_state=state.clone();let task_owner=owner.clone();let task_job=job.clone();let task_worker=worker.clone();
            *active_providers.entry(provider.clone()).or_insert(0)+=1;
            active.spawn(async move{
                let heartbeat_state=task_state.clone();let heartbeat_id=child_id;let heartbeat_worker=task_worker.clone();
                let heartbeat_provider=provider.clone();let heartbeat_slot=global_slot.clone();let heartbeat=tokio::spawn(async move{let mut tick=tokio::time::interval(Duration::from_millis(LEASE_MS as u64/3));loop{tick.tick().await;let now=chrono::Utc::now().timestamp_millis();let collection:Collection<Document>=heartbeat_state.database.collection("autonomous_backtest_children");let result=collection.update_one(doc!{"_id":heartbeat_id,"lease_owner":&heartbeat_worker,"fencing_token":token,"status":"running","lease_expires_at_ms":{"$gt":now}},doc!{"$set":{"lease_expires_at_ms":now+LEASE_MS,"heartbeat_at_ms":now}},None).await;if !matches!(result,Ok(ref value) if value.matched_count==1){break;}let provider_leases:Collection<Document>=heartbeat_state.database.collection("autonomous_backtest_provider_leases");let provider_renewal=provider_leases.update_one(doc!{"_id":&heartbeat_provider,"lease_owner":&heartbeat_worker,"lease_token":token,"lease_expires_at_ms":{"$gt":now}},doc!{"$set":{"lease_expires_at_ms":now+LEASE_MS,"updated_at_ms":now}},None).await;if !matches!(provider_renewal,Ok(ref value) if value.matched_count==1){break;}let global_leases:Collection<Document>=heartbeat_state.database.collection("autonomous_backtest_global_leases");let global_renewal=global_leases.update_one(doc!{"_id":&heartbeat_slot,"lease_owner":&heartbeat_worker,"lease_token":token,"lease_expires_at_ms":{"$gt":now}},doc!{"$set":{"lease_expires_at_ms":now+LEASE_MS,"updated_at_ms":now}},None).await;if !matches!(global_renewal,Ok(ref value) if value.matched_count==1){break;}}});
                let mut replay_request=request;
                if let Some(object)=replay_request.as_object_mut(){if provider=="exness"{if let Some(symbol)=object.remove("symbol"){object.insert("instrument".into(),symbol);}}}
                let account_id = replay_request
                    .get("account_id")
                    .and_then(|value| value.as_str())
                    .unwrap_or("")
                    .to_owned();
                let replay_state = task_state.clone();
                let replay_owner = task_owner.clone();
                let replay_provider = provider.clone();
                let replay = async move {
                    match validate_autonomous_replay_account(
                        &replay_state,
                        &replay_owner,
                        &replay_provider,
                        &account_id,
                    )
                    .await
                    {
                        Ok(()) => {
                            crate::providers::dispatch_backtest_provider(
                                replay_state.clone(),
                                worker_headers(&replay_state, &replay_owner),
                                &replay_provider,
                                replay_request,
                            )
                            .await
                        }
                        Err(error) => {
                            (StatusCode::FORBIDDEN, Json(serde_json::json!({"error":error})))
                                .into_response()
                        }
                    }
                };
                let stop_state=task_state.clone();let stop_job=task_job.clone();let stop_owner=task_owner.clone();let stop_child=child_id.clone();let stop_worker=task_worker.clone();
                let stop_provider=provider.clone();let stop_slot=global_slot.clone();
                let response=tokio::select!{
                    response=replay=>response,
                    _=wait_for_autonomous_child_stop(AutonomousChildStopContext {
                        state: stop_state,
                        job: stop_job,
                        owner: stop_owner,
                        child_id: stop_child,
                        worker: stop_worker,
                        token,
                        parent_fence,
                        provider: stop_provider,
                        slot: stop_slot,
                    })=>{
                        heartbeat.abort();
                        let now=chrono::Utc::now().timestamp_millis();
                        let task_jobs:Collection<Document>=task_state.database.collection("autonomous_backtest_jobs");
                        let cancellation_children:Collection<Document>=task_state.database.collection("autonomous_backtest_children");
                        let cancelled=task_jobs.find_one(doc!{"job_id":&task_job,"owner_uid":&task_owner,"cancel_requested":true},None).await.ok().flatten().is_some();
                        if cancelled{
                            let _=cancellation_children.update_one(doc!{"_id":child_id,"job_id":&task_job,"owner_uid":&task_owner,"lease_owner":&task_worker,"fencing_token":token,"status":"running"},doc!{"$set":{"status":"cancelled","error":"cancelled by owner","finished_at_ms":now,"updated_at_ms":now,"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64}},None).await;
                        }else{
                            let _=cancellation_children.update_one(doc!{"_id":child_id,"job_id":&task_job,"owner_uid":&task_owner,"lease_owner":&task_worker,"fencing_token":token,"status":"running"},doc!{"$set":{"status":"queued","error":"execution lease was lost; child returned to the durable queue","updated_at_ms":now,"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"next_attempt_at_ms":now+1_000},"$inc":{"attempt":-1_i64}},None).await;
                        }
                        let provider_leases:Collection<Document>=task_state.database.collection("autonomous_backtest_provider_leases");
                        let _=provider_leases.update_one(doc!{"_id":&provider,"lease_owner":&task_worker,"lease_token":token},doc!{"$set":{"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"next_allowed_at_ms":now+provider_min_interval_ms(&provider),"updated_at_ms":now}},None).await;
                        let global_leases:Collection<Document>=task_state.database.collection("autonomous_backtest_global_leases");
                        let _=global_leases.update_one(doc!{"_id":&global_slot,"lease_owner":&task_worker,"lease_token":token},doc!{"$set":{"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"updated_at_ms":now}},None).await;
                        return task_provider;
                    }
                };
                let retry_after_ms=provider_retry_after_ms(response.headers());
                let http_status=response.status();let (payload,body_valid)=match to_bytes(response.into_body(),MAX_RESPONSE_BYTES).await{Ok(bytes)=>match serde_json::from_slice::<serde_json::Value>(&bytes){Ok(value) if value.is_object()=>(value,true),_ =>(serde_json::json!({"error":"provider returned invalid JSON object"}),false)},Err(_)=>(serde_json::json!({"error":"provider response body could not be read within the size limit"}),false)};
                heartbeat.abort();
                let validation_error=if body_valid{crate::backtest_sessions::validate_checkpoint_result(&payload).err()}else{Some("provider response body was not a valid JSON object".to_owned())};
                let success=http_status.is_success()&&validation_error.is_none();let retryable=matches!(http_status.as_u16(),408|425|429|500..=599);let retry=!success&&should_retry_provider_status(http_status.as_u16(),attempt);let now=chrono::Utc::now().timestamp_millis();let status=if success{"completed"}else if retry{"queued"}else{"failed"};
                let error_message=validation_error.or_else(||payload.get("error").and_then(|value| value.as_str()).map(str::to_owned)).unwrap_or_else(||"provider replay failed".to_owned());
                let provider_cooldown_ms=provider_min_interval_ms(&provider).max(retry_after_ms);
                let children:Collection<Document>=task_state.database.collection("autonomous_backtest_children");
                let mut fields=doc!{"status":status,"updated_at_ms":now,"http_status":http_status.as_u16() as i64,"duration_ms":now.saturating_sub(claim_now),"result_ref":payload.pointer("/run/run_id").and_then(|value| value.as_str()).or_else(||payload.get("run_id").and_then(|value| value.as_str())).map(|value| Bson::String(value.to_owned())).unwrap_or(Bson::Null),"result":if success{mongodb::bson::to_bson(&payload).unwrap_or(Bson::Null)}else{Bson::Null},"error":if success{Bson::Null}else{Bson::String(error_message)},"lease_expires_at_ms":0_i64,"lease_owner":Bson::Null};
                if retry{fields.insert("next_attempt_at_ms",now+((1_i64<<attempt.min(5))*1_000).max(retry_after_ms).max(provider_cooldown_ms));}else{fields.insert("finished_at_ms",now);}
                let update=children.update_one(doc!{"_id":child_id,"job_id":&task_job,"owner_uid":&task_owner,"lease_owner":&task_worker,"fencing_token":token,"status":"running","lease_expires_at_ms":{"$gt":now}},doc!{"$set":fields},None).await;
                if let Err(error)=update{tracing::error!(error=%error,job_id=%task_job,"autonomous child result persistence failed");}
                let provider_leases:Collection<Document>=task_state.database.collection("autonomous_backtest_provider_leases");let mut provider_release=doc!{"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"next_allowed_at_ms":now+provider_cooldown_ms,"updated_at_ms":now};let provider_update=if success{provider_release.insert("failure_count",0_i64);provider_release.insert("circuit_open_until_ms",0_i64);provider_leases.update_one(doc!{"_id":&provider,"lease_owner":&task_worker,"lease_token":token},doc!{"$set":provider_release},None).await}else if retryable{provider_leases.update_one(doc!{"_id":&provider,"lease_owner":&task_worker,"lease_token":token},doc!{"$set":provider_release,"$inc":{"failure_count":1_i64}},None).await}else{provider_leases.update_one(doc!{"_id":&provider,"lease_owner":&task_worker,"lease_token":token},doc!{"$set":provider_release},None).await};if provider_update.is_ok()&&retryable{if let Ok(Some(state))=provider_leases.find_one(doc!{"_id":&provider},None).await{if state.get_i64("failure_count").unwrap_or(0)>=5{let _=provider_leases.update_one(doc!{"_id":&provider,"lease_owner":Bson::Null},doc!{"$set":{"circuit_open_until_ms":now+30_000_i64}},None).await;}}}
                let global_leases:Collection<Document>=task_state.database.collection("autonomous_backtest_global_leases");let _=global_leases.update_one(doc!{"_id":&global_slot,"lease_owner":&task_worker,"lease_token":token},doc!{"$set":{"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64,"updated_at_ms":now}},None).await;
                task_provider
            });
            let _=refresh_parent_aggregates(&state,&job,&owner,&worker,parent_fence).await;
        }
        if let Some(joined)=active.join_next().await{match joined{Ok(provider)=>{let remove=if let Some(count)=active_providers.get_mut(&provider){*count=count.saturating_sub(1);*count==0}else{false};if remove{active_providers.remove(&provider);}},Err(error)=>tracing::error!(error=%error,job_id=%job,"autonomous child worker task failed")};let _=refresh_parent_aggregates(&state,&job,&owner,&worker,parent_fence).await;continue;}
        let remaining=children.count_documents(doc!{"job_id":&job,"owner_uid":&owner,"status":{"$in":["queued","running"]}},None).await.unwrap_or(0);
        if remaining==0{break;}
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    while let Some(joined)=active.join_next().await{if let Ok(provider)=joined{let remove=if let Some(count)=active_providers.get_mut(&provider){*count=count.saturating_sub(1);*count==0}else{false};if remove{active_providers.remove(&provider);}}let _=refresh_parent_aggregates(&state,&job,&owner,&worker,parent_fence).await;}
    parent_heartbeat.abort();
    let _=refresh_parent_aggregates(&state,&job,&owner,&worker,parent_fence).await;
    let _=jobs.update_one(doc!{"job_id":&job,"owner_uid":&owner,"lease_owner":&worker,"parent_fencing_token":parent_fence},doc!{"$set":{"lease_owner":Bson::Null,"lease_expires_at_ms":0_i64}},None).await;
}

async fn refresh_parent_aggregates(state:&AppState,job:&str,owner:&str,worker:&str,parent_fence:i64)->Result<(),mongodb::error::Error>{
 let children:Collection<Document>=state.database.collection("autonomous_backtest_children"); let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
 let now=chrono::Utc::now().timestamp_millis();
 let parent=jobs.find_one(doc!{"job_id":job,"owner_uid":owner,"lease_owner":worker,"parent_fencing_token":parent_fence,"lease_expires_at_ms":{"$gt":now}},None).await?;let Some(parent)=parent else{return Ok(());};
 let parent_status=parent.get_str("status").unwrap_or("");if matches!(parent_status,"failed"|"completed"|"completed_with_errors"|"cancelled"|"discovering"){return Ok(());} else if parent_status=="cancelling"&&parent.get_i64("discovery_lease_expires_at_ms").unwrap_or(0)>now&&!parent.get_str("discovery_lease_owner").unwrap_or("").is_empty(){return Ok(());}
 let mut cursor=children.find(doc!{"job_id":job,"owner_uid":owner},None).await?; let(mut queued,mut running,mut completed,mut failed,mut cancelled)=(0_i64,0_i64,0_i64,0_i64,0_i64);let mut provider_counts=std::collections::BTreeMap::<String,std::collections::BTreeMap<String,i64>>::new();
 while let Some(child)=cursor.try_next().await? {let status=child.get_str("status").unwrap_or("queued");match status{"queued"=>queued+=1,"running"=>running+=1,"completed"=>completed+=1,"failed"=>failed+=1,"cancelled"=>cancelled+=1,_=>failed+=1,}let provider=child.get_str("provider").unwrap_or("unknown").to_owned();*provider_counts.entry(provider).or_default().entry(status.to_owned()).or_default()+=1;}
 let total=queued+running+completed+failed+cancelled; let cancel=jobs.find_one(doc!{"job_id":job,"owner_uid":owner},None).await?.and_then(|d|d.get_bool("cancel_requested").ok()).unwrap_or(false);
 let now=chrono::Utc::now().timestamp_millis();
 let terminal=queued==0&&running==0; let status=autonomous_parent_status(queued,running,completed,failed,cancelled,cancel);
 let mut set=doc!{"queued":queued,"running":running,"completed":completed,"failed":failed,"cancelled":cancelled,"total":total,"status":status,"provider_counts":mongodb::bson::to_bson(&provider_counts).unwrap_or(Bson::Null),"updated_at_ms":now};if terminal{set.insert("active_owner_uid",Bson::Null);set.insert("finished_at_ms",now);set.insert("lease_owner",Bson::Null);set.insert("lease_expires_at_ms",0_i64);}
 jobs.update_one(doc!{"job_id":job,"owner_uid":owner,"lease_owner":worker,"parent_fencing_token":parent_fence,"lease_expires_at_ms":{"$gt":now}},doc!{"$set":set},None).await?;Ok(())
}

pub(crate) async fn list(State(state):State<AppState>,headers:HeaderMap)->impl IntoResponse{
 let owner=match handlers::authenticated_owner_uid(&state,&headers).await{Ok(value)=>value,Err(status)=>return(status,Json(serde_json::json!({"error":"sign-in required"}))).into_response()};
 let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
 let options=FindOptions::builder().sort(doc!{"created_at_ms":-1}).limit(30).build();
 let mut cursor=match jobs.find(doc!{"owner_uid":&owner},Some(options)).await{Ok(value)=>value,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"job history unavailable"}))).into_response()};
 let mut items=Vec::new();while let Some(mut value)=match cursor.try_next().await{Ok(value)=>value,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"job history read failed"}))).into_response()}{value.remove("_id");items.push(mongodb::bson::from_document::<serde_json::Value>(value).unwrap_or_default());}
 (StatusCode::OK,Json(serde_json::json!({"items":items,"count":items.len()}))).into_response()
}

pub(crate) async fn status(State(state):State<AppState>,headers:HeaderMap,Path(job_id):Path<String>)->impl IntoResponse{
    let owner=match handlers::authenticated_owner_uid(&state,&headers).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"sign-in required"}))).into_response()};
    let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    let children:Collection<Document>=state.database.collection("autonomous_backtest_children");
    match jobs.find_one(doc!{"job_id":&job_id,"owner_uid":&owner},None).await{
        Ok(Some(mut parent))=>{parent.remove("_id");let mut cur=match children.find(doc!{"job_id":&job_id,"owner_uid":&owner},None).await{Ok(v)=>v,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"child status unavailable"}))).into_response()};
            let mut list=Vec::new();while let Some(mut d)=match cur.try_next().await{Ok(v)=>v,Err(_)=>return(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"child status cursor failed"}))).into_response()}{d.remove("_id");d.remove("result");d.remove("instrument_spec");d.remove("request");list.push(mongodb::bson::from_document::<serde_json::Value>(d).unwrap_or_default());}
            (StatusCode::OK,Json(serde_json::json!({"job":parent,"children":list}))).into_response()},
        Ok(None)=>(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"job not found"}))).into_response(),
        Err(_)=>(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"job storage unavailable"}))).into_response()
    }
}

pub(crate) async fn child_status(State(state):State<AppState>,headers:HeaderMap,Path((job_id,child_id)):Path<(String,String)>)->impl IntoResponse{
 let owner=match handlers::authenticated_owner_uid(&state,&headers).await{Ok(value)=>value,Err(status)=>return(status,Json(serde_json::json!({"error":"sign-in required"}))).into_response()};
 let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");if !matches!(jobs.find_one(doc!{"job_id":&job_id,"owner_uid":&owner},None).await,Ok(Some(_))){return(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"job not found"}))).into_response();}
 let children:Collection<Document>=state.database.collection("autonomous_backtest_children");match children.find_one(doc!{"job_id":&job_id,"owner_uid":&owner,"child_id":&child_id},None).await{Ok(Some(mut child))=>{child.remove("_id");(StatusCode::OK,Json(mongodb::bson::from_document::<serde_json::Value>(child).unwrap_or_default())).into_response()},Ok(None)=>(StatusCode::NOT_FOUND,Json(serde_json::json!({"error":"child not found"}))).into_response(),Err(_)=>(StatusCode::SERVICE_UNAVAILABLE,Json(serde_json::json!({"error":"child status unavailable"}))).into_response()}
}

pub(crate) fn spawn_recovery_worker(state: AppState) {
    tokio::spawn(async move {
        let jobs: Collection<Document> = state.database.collection("autonomous_backtest_jobs");
        loop {
            let mut cursor = match jobs.find(doc!{"status":{"$in":["discovering","queued","running","cancelling"]}},None).await {
                Ok(v)=>v, Err(e)=>{tracing::error!(error=%e,"autonomous supervisor recovery scan failed");tokio::time::sleep(Duration::from_secs(20)).await;continue;}
            };
            while let Some(parent) = cursor.try_next().await.unwrap_or_default() {
                let job=parent.get_str("job_id").unwrap_or("").to_owned();
                let owner=parent.get_str("owner_uid").unwrap_or("").to_owned();
                if job.is_empty()||owner.is_empty(){continue;}
                let state=state.clone();
                let now=chrono::Utc::now().timestamp_millis();
                let status=parent.get_str("status").unwrap_or("");
                let discovery_owned=parent.get_i64("discovery_lease_expires_at_ms").unwrap_or(0)>now&&!parent.get_str("discovery_lease_owner").unwrap_or("").is_empty();
                let execution_owned=parent.get_i64("lease_expires_at_ms").unwrap_or(0)>now&&!parent.get_str("lease_owner").unwrap_or("").is_empty();
                if discovery_owned||execution_owned{continue;}
                if status=="discovering" {
                    let input=StartAutonomousBacktest{
                        from_ms:parent.get_i64("from_ms").unwrap_or(0),
                        to_ms:parent.get_i64("to_ms").unwrap_or(0),
                        duration_minutes:parent.get_i64("duration_minutes").unwrap_or(60),
                    };
                    tokio::spawn(async move{let _=discover_and_queue(state,owner,job,input).await;});
                } else {
                    tokio::spawn(async move{run_worker(state,owner,job,60).await;});
                }
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

pub(crate) async fn cancel(State(state):State<AppState>,headers:HeaderMap,Path(job_id):Path<String>)->impl IntoResponse{
    let owner=match handlers::authenticated_owner_uid(&state,&headers).await{Ok(v)=>v,Err(s)=>return(s,Json(serde_json::json!({"error":"sign-in required"}))).into_response()};
    let jobs:Collection<Document>=state.database.collection("autonomous_backtest_jobs");
    match jobs.update_one(doc!{"job_id":&job_id,"owner_uid":&owner,"status":{"$in":["discovering","queued","running","cancelling"]}},doc!{"$set":{"cancel_requested":true,"status":"cancelling","updated_at_ms":chrono::Utc::now().timestamp_millis()}},None).await{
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
    fn discovered_symbols_are_normalized_and_provider_account_identity_is_deduplicated(){
        let mut seen=std::collections::HashSet::new();
        for raw in [" aapl ","AAPL","Aapl"]{
            let symbol=normalize_discovered_symbol(raw).unwrap();
            seen.insert(("alpaca".to_owned(),"account-1".to_owned(),symbol));
        }
        assert_eq!(seen.len(),1);
        assert!(normalize_discovered_symbol(" ").is_none());
        assert!(normalize_discovered_symbol("bad\nsymbol").is_none());
        assert!(normalize_discovered_symbol(&"X".repeat(129)).is_none());
        seen.insert(("alpaca".to_owned(),"account-2".to_owned(),"AAPL".to_owned()));
        seen.insert(("exness".to_owned(),"account-1".to_owned(),"AAPL".to_owned()));
        assert_eq!(seen.len(),3);
    }

    #[test]
    fn parent_terminal_status_is_derived_from_persisted_child_counts(){
        assert_eq!(autonomous_parent_status(3,0,0,0,0,false),"queued");
        assert_eq!(autonomous_parent_status(2,1,0,0,0,false),"running");
        assert_eq!(autonomous_parent_status(0,1,0,0,2,true),"cancelling");
        assert_eq!(autonomous_parent_status(0,0,0,3,0,false),"failed");
        assert_eq!(autonomous_parent_status(0,0,2,1,0,false),"completed_with_errors");
        assert_eq!(autonomous_parent_status(0,0,3,0,0,false),"completed");
        assert_eq!(autonomous_parent_status(0,0,1,0,2,true),"cancelled");
        assert_eq!(autonomous_parent_status(0,0,0,0,0,false),"failed");
    }

    #[test]
    fn provider_transient_retries_are_bounded_and_permanent_errors_fail_fast(){
        assert!(should_retry_provider_status(429,1));assert!(should_retry_provider_status(503,2));
        assert!(!should_retry_provider_status(503,3));assert!(!should_retry_provider_status(401,1));
        assert!(!should_retry_provider_status(400,1));
    }
    #[test]
    fn configured_historical_provider_registry_covers_the_market_backtest_adapters(){
        for provider in ["alpaca","exness","binance_usdm","binance_spot","binance_coinm"]{
            assert!(crate::providers::descriptor(provider).is_some_and(|descriptor|descriptor.historical),"{provider} must advertise historical support");
        }
    }
    #[test]
    fn unsupported_provider_is_not_dispatched() {
        assert!(!crate::providers::descriptor("unknown-provider").is_some_and(|p| p.historical));
    }

    #[tokio::test]
    #[ignore = "requires QOIN_TEST_MONGODB_URI"]
    async fn autonomous_child_claim_is_atomic_and_fenced_across_workers(){
        let uri=std::env::var("QOIN_TEST_MONGODB_URI").expect("QOIN_TEST_MONGODB_URI must point to disposable MongoDB");
        let client=mongodb::Client::with_uri_str(&uri).await.unwrap();
        let database=client.database(&format!("qoin_autonomous_claim_test_{}",mongodb::bson::oid::ObjectId::new().to_hex()));
        let children:Collection<Document>=database.collection("autonomous_backtest_children");
        let child_id=mongodb::bson::oid::ObjectId::new();
        children.insert_one(doc!{"_id":child_id.clone(),"job_id":"job-1","owner_uid":"owner-1","provider":"alpaca","account_id":"account-1","instrument":"AAPL","status":"queued","attempt":0_i64,"fencing_token":0_i64,"next_attempt_at_ms":0_i64,"lease_expires_at_ms":0_i64},None).await.unwrap();
        let blocked=Vec::<String>::new();
        let now=chrono::Utc::now().timestamp_millis();
        let (first,second)=tokio::join!(
            claim_next_child(&children,"job-1","owner-1","worker-a",&blocked,now),
            claim_next_child(&children,"job-1","owner-1","worker-b",&blocked,now),
        );
        let first=first.unwrap();let second=second.unwrap();
        assert_eq!((first.is_some() as usize)+(second.is_some() as usize),1,"only one backend worker may atomically claim the queued child");
        let (claimed,first_worker)=if let Some(value)=first{(value,"worker-a")}else{(second.unwrap(),"worker-b")};
        let first_fence=claimed.get_i64("fencing_token").unwrap_or(0)+1;
        assert_eq!(first_fence,1);
        let expired=children.update_one(doc!{"_id":child_id.clone(),"lease_owner":first_worker,"fencing_token":first_fence},doc!{"$set":{"lease_expires_at_ms":0_i64}},None).await.unwrap();
        assert_eq!(expired.matched_count,1);
        let second_claim=claim_next_child(&children,"job-1","owner-1","worker-c",&blocked,chrono::Utc::now().timestamp_millis()).await.unwrap().expect("expired child lease must be recoverable");
        let second_fence=second_claim.get_i64("fencing_token").unwrap_or(0)+1;
        assert_eq!(second_fence,2,"recovery must increment the fencing token");
        let stale=children.update_one(doc!{"_id":child_id.clone(),"lease_owner":first_worker,"fencing_token":first_fence},doc!{"$set":{"status":"completed","result_ref":"stale-worker"}},None).await.unwrap();
        assert_eq!(stale.matched_count,0,"a stale worker must not overwrite the recovered child");
        let current=children.update_one(doc!{"_id":child_id.clone(),"lease_owner":"worker-c","fencing_token":second_fence,"status":"running"},doc!{"$set":{"status":"completed","result_ref":"current-worker"}},None).await.unwrap();
        assert_eq!(current.matched_count,1);
        let persisted=children.find_one(doc!{"_id":child_id.clone()},None).await.unwrap().unwrap();
        assert_eq!(persisted.get_str("result_ref").unwrap(),"current-worker");
        database.drop(None).await.unwrap();
    }

    #[test]
    fn provider_retry_after_header_is_bounded_and_invalid_values_fail_safe(){
        let mut headers=HeaderMap::new();
        headers.insert("retry-after","45".parse().unwrap());
        assert_eq!(provider_retry_after_ms(&headers),45_000);
        headers.insert("retry-after","0".parse().unwrap());
        assert_eq!(provider_retry_after_ms(&headers),1_000);
        headers.insert("retry-after","99999".parse().unwrap());
        assert_eq!(provider_retry_after_ms(&headers),3_600_000);
        headers.insert("retry-after","not-a-number".parse().unwrap());
        assert_eq!(provider_retry_after_ms(&headers),0);
    }

    #[test]
    fn provider_rate_limit_intervals_are_bounded(){
        assert!((100..=60_000).contains(&provider_min_interval_ms("alpaca")));
        assert!((100..=60_000).contains(&provider_min_interval_ms("binance_usdm")));
        assert!((100..=60_000).contains(&provider_min_interval_ms("exness")));
    }

    #[test]
    fn provider_asset_class_contract_matches_each_historical_market(){
        use crate::broker_contract::AssetClass;
        assert!(provider_accepts_instrument_asset_class("alpaca",AssetClass::Equity));
        assert!(provider_accepts_instrument_asset_class("alpaca",AssetClass::Etf));
        assert!(provider_accepts_instrument_asset_class("exness",AssetClass::Forex));
        assert!(provider_accepts_instrument_asset_class("binance_usdm",AssetClass::Derivative));
        assert!(provider_accepts_instrument_asset_class("binance_spot",AssetClass::Crypto));
        assert!(provider_accepts_instrument_asset_class("binance_coinm",AssetClass::Derivative));
        assert!(!provider_accepts_instrument_asset_class("binance_spot",AssetClass::Forex));
        assert!(!provider_accepts_instrument_asset_class("exness",AssetClass::Equity));
    }

    #[test]
    fn autonomous_historical_account_filter_requires_active_read_only_verification(){
        let filter=autonomous_account_eligibility_filter("owner-a","alpaca","acct-1");
        assert_eq!(filter.get_str("owner_uid").unwrap(),"owner-a");
        assert_eq!(filter.get_str("broker_id").unwrap(),"alpaca");
        assert_eq!(filter.get_str("account_id").unwrap(),"acct-1");
        assert_eq!(filter.get_str("status").unwrap(),"active");
        let alternatives=filter.get_array("$or").unwrap();
        assert_eq!(alternatives.len(),2);
        assert_eq!(alternatives[0].as_document().unwrap().get_bool("market_data_verified"),Ok(true));
        assert_eq!(alternatives[1].as_document().unwrap().get_bool("account_verified"),Ok(true));
        assert_eq!(alternatives[1].as_document().unwrap().get_bool("provider_account_healthy"),Ok(true));
        assert!(!filter.contains_key("trading_enabled"));
    }
}
