use crate::*;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

const RUNNING: u8 = 0;
const PAUSED: u8 = 1;
const STOPPED: u8 = 2;

pub(crate) struct BacktestJobControl {
    state: AtomicU8,
    progress: AtomicUsize,
    total: AtomicUsize,
}
impl BacktestJobControl {
    fn new() -> Self {
        Self { state: AtomicU8::new(RUNNING), progress: AtomicUsize::new(0), total: AtomicUsize::new(0) }
    }
}

fn job_doc(job_id: &str, owner_uid: &str) -> Document {
    doc! { "job_id": job_id, "owner_uid": owner_uid }
}

pub(crate) async fn start(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(query): Json<BacktestQuery>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    if !crate::legacy_write_guards::explicitly_enabled("QOIN_LEGACY_BACKTEST_JOBS_ENABLED") {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "error":"legacy asynchronous backtest jobs are disabled by default",
            "opt_in":"QOIN_LEGACY_BACKTEST_JOBS_ENABLED=true"
        })));
    }
    let symbol = query.symbol.as_deref().unwrap_or_default().trim();
    if symbol.is_empty() || symbol.len() > 64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"symbol must contain 1 to 64 characters"})));
    }
    let from_ts_ms = query.from_ts_ms.unwrap_or(0);
    let to_ts_ms = query.to_ts_ms.unwrap_or_else(||chrono::Utc::now().timestamp_millis());
    if from_ts_ms < 0 || to_ts_ms <= 0 || from_ts_ms > to_ts_ms {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid replay time range"})));
    }
    let limit = query.limit.unwrap_or(50_000);
    if !(1..=50_000).contains(&limit) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"limit must be between 1 and 50000"})));
    }
    match s.backtest_jobs.find_one(doc!{
        "owner_uid":&owner_uid,
        "status":{"$in":["queued","running","paused","stop_requested"]}
    },None).await {
        Ok(Some(_)) => return (StatusCode::CONFLICT, Json(serde_json::json!({"error":"you already have an active backtest job; resume or stop it before starting another"}))),
        Err(error) => {
            tracing::error!(error=%error,owner_uid=%owner_uid,"active backtest job lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest job storage unavailable"})));
        }
        Ok(None) => {}
    }
    let job_id = mongodb::bson::oid::ObjectId::new().to_hex();
    let request = match mongodb::bson::to_document(&query) {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error=%error,"backtest job request serialization failed");
            return (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error":"invalid backtest request"})));
        }
    };
    let now = mongodb::bson::DateTime::now();
    let document = doc! {
        "job_id": &job_id, "owner_uid": &owner_uid, "status": "queued",
        "progress": 0_i64, "total": 0_i64, "request": request,
        "result": mongodb::bson::Bson::Null, "error": mongodb::bson::Bson::Null,
        "created_at": now, "updated_at": now,
    };
    if let Err(error) = s.backtest_jobs.insert_one(document, None).await {
        tracing::error!(error=%error,owner_uid=%owner_uid,"backtest job could not be persisted");
        return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest job storage unavailable"})));
    }
    let control = Arc::new(BacktestJobControl::new());
    s.backtest_job_controls.lock().await.insert(job_id.clone(), control.clone());
    let state = s.clone();
    let job_owner = owner_uid.clone();
    let id = job_id.clone();
    tokio::spawn(async move {
        execute_job(state, job_owner, id, query, control).await;
    });
    (StatusCode::ACCEPTED, Json(serde_json::json!({
        "job_id": job_id, "status": "queued", "progress": 0, "total": 0
    })))
}

pub(crate) async fn get(
    State(s): State<AppState>, headers: HeaderMap, Path(job_id): Path<String>,
) -> impl IntoResponse {
    let owner_uid = match crate::handlers::authenticated_owner_uid(&s, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({"error":"valid Qoin sign-in is required"}))),
    };
    match s.backtest_jobs.find_one(job_doc(&job_id, &owner_uid), None).await {
        Ok(Some(mut value)) => {
            value.remove("_id");
            (StatusCode::OK, Json(mongodb::bson::from_document::<serde_json::Value>(value).unwrap_or_else(|_|serde_json::json!({"error":"stored job record is invalid"}))))
        }
        Ok(None) => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error":"backtest job not found"}))),
        Err(error) => {
            tracing::error!(error=%error,job_id=%job_id,"backtest job lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"error":"backtest job storage unavailable"})))
        }
    }
}

async fn set_control_state(
    s: &AppState, headers: &HeaderMap, job_id: &str, next_state: u8, status: &str,
) -> Result<serde_json::Value, (StatusCode, serde_json::Value)> {
    if !crate::legacy_write_guards::explicitly_enabled("QOIN_LEGACY_BACKTEST_JOBS_ENABLED") {
        return Err((StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({
            "error":"legacy asynchronous backtest job controls are disabled by default",
            "opt_in":"QOIN_LEGACY_BACKTEST_JOBS_ENABLED=true"
        })));
    }
    let owner_uid = crate::handlers::authenticated_owner_uid(s, headers).await
        .map_err(|status|(status,serde_json::json!({"error":"valid Qoin sign-in is required"})))?;
    let filter = job_doc(job_id, &owner_uid);
    let current = s.backtest_jobs.find_one(filter.clone(), None).await
        .map_err(|error| {
            tracing::error!(error=%error,job_id=%job_id,"backtest job control lookup failed");
            (StatusCode::SERVICE_UNAVAILABLE,serde_json::json!({"error":"backtest job storage unavailable"}))
        })?.ok_or((StatusCode::NOT_FOUND,serde_json::json!({"error":"backtest job not found"})))?;
    let current_status = current.get_str("status").unwrap_or("unknown");
    if matches!(current_status, "completed" | "failed" | "stopped" | "interrupted") {
        return Err((StatusCode::CONFLICT,serde_json::json!({"error":format!("job is already {current_status}")})));
    }
    if next_state == PAUSED && current_status != "running" {
        return Err((StatusCode::CONFLICT,serde_json::json!({"error":"only a running job can be paused"})));
    }
    if next_state == RUNNING && current_status != "paused" {
        return Err((StatusCode::CONFLICT,serde_json::json!({"error":"only a paused job can be resumed"})));
    }
    if let Some(control) = s.backtest_job_controls.lock().await.get(job_id).cloned() {
        control.state.store(next_state, Ordering::SeqCst);
    } else if next_state != STOPPED {
        return Err((StatusCode::CONFLICT,serde_json::json!({"error":"job is not active on this server; it cannot be resumed"})));
    }
    let stored_status = if next_state == STOPPED && current_status == "queued" { "stopped" } else { status };
    s.backtest_jobs.update_one(filter, doc! {"$set":{"status":stored_status,"updated_at":mongodb::bson::DateTime::now()}}, None).await
        .map_err(|error| {
            tracing::error!(error=%error,job_id=%job_id,"backtest job state update failed");
            (StatusCode::SERVICE_UNAVAILABLE,serde_json::json!({"error":"backtest job state could not be saved"}))
        })?;
    Ok(serde_json::json!({"job_id":job_id,"status":stored_status}))
}

pub(crate) async fn pause(State(s): State<AppState>, headers: HeaderMap, Path(job_id): Path<String>) -> impl IntoResponse {
    match set_control_state(&s,&headers,&job_id,PAUSED,"paused").await {
        Ok(value)=>(StatusCode::OK,Json(value)),Err((status,value))=>(status,Json(value))
    }
}
pub(crate) async fn resume(State(s): State<AppState>, headers: HeaderMap, Path(job_id): Path<String>) -> impl IntoResponse {
    match set_control_state(&s,&headers,&job_id,RUNNING,"running").await {
        Ok(value)=>(StatusCode::OK,Json(value)),Err((status,value))=>(status,Json(value))
    }
}
pub(crate) async fn stop(State(s): State<AppState>, headers: HeaderMap, Path(job_id): Path<String>) -> impl IntoResponse {
    match set_control_state(&s,&headers,&job_id,STOPPED,"stop_requested").await {
        Ok(value)=>(StatusCode::OK,Json(value)),Err((status,value))=>(status,Json(value))
    }
}

async fn execute_job(s: AppState, owner_uid: String, job_id: String, query: BacktestQuery, control: Arc<BacktestJobControl>) {
    let filter = job_doc(&job_id, &owner_uid);
    if control.state.load(Ordering::SeqCst) == STOPPED {
        finish_job(&s,&filter,"stopped",None,Some("replay stopped before execution")).await;
        s.backtest_job_controls.lock().await.remove(&job_id);
        return;
    }
    let set_status = |status: &str| doc! {"$set":{"status":status,"updated_at":mongodb::bson::DateTime::now()}};
    let _ = s.backtest_jobs.update_one(filter.clone(),set_status("running"),None).await;
    let symbol = query.symbol.clone().unwrap_or_else(||"BTCUSDT".into());
    let from_ts_ms = query.from_ts_ms.unwrap_or(0);
    let to_ts_ms = query.to_ts_ms.unwrap_or_else(||chrono::Utc::now().timestamp_millis());
    let limit = query.limit.unwrap_or(50_000);
    let mut event_filter = doc! {"symbol":&symbol,"ts_ms":{"$gte":from_ts_ms,"$lte":to_ts_ms}};
    if query.historical_only.unwrap_or(true) { event_filter.insert("historical_only",true); }
    else { event_filter.insert("historical_only",doc!{"$ne":true}); }
    if let Some(venue) = query.venue.as_deref().map(str::trim).filter(|v|!v.is_empty()) { event_filter.insert("venue",venue); }
    let options = FindOptions::builder().sort(doc!{"ts_ms":1,"event_id":1}).limit(limit+1).build();
    let events_result = async {
        let mut cursor=s.events.find(event_filter,Some(options)).await.map_err(|error|error.to_string())?;
        let mut events=Vec::new();
        while let Some(mut document)=cursor.try_next().await.map_err(|error|error.to_string())? {
            document.remove("_id");
            events.push(mongodb::bson::from_document::<backtest::ReplayEvent>(document).map_err(|error|error.to_string())?);
        }
        Ok::<_,String>(events)
    }.await;
    let events = match events_result {
        Ok(events) if events.len() as i64 <= limit => events,
        Ok(_) => {
            finish_job(&s,&filter,"failed",None,Some("replay window exceeds event limit; narrow the time range or select a venue")).await;
            s.backtest_job_controls.lock().await.remove(&job_id);
            return;
        }
        Err(error) => {
            finish_job(&s,&filter,"failed",None,Some(&error)).await;
            s.backtest_job_controls.lock().await.remove(&job_id);
            return;
        }
    };
    let total=events.len();
    control.total.store(total,Ordering::SeqCst);
    let _ = s.backtest_jobs.update_one(filter.clone(),doc!{"$set":{"total":total as i64,"updated_at":mongodb::bson::DateTime::now()}},None).await;
    if control.state.load(Ordering::SeqCst) == STOPPED {
        finish_job(&s,&filter,"stopped",None,Some("replay stopped before simulation")).await;
        s.backtest_job_controls.lock().await.remove(&job_id);
        return;
    }
    let algorithm_id=query.algorithm_id.clone().unwrap_or_else(||"qoin-vector-baseline".into());
    let manifest=algorithm_catalogue::registered_algorithms().into_iter()
        .find(|item|item.algorithm_id==algorithm_id&&item.status==algorithm_catalogue::AlgorithmStatus::Active);
    let Some(manifest)=manifest else {
        finish_job(&s,&filter,"failed",None,Some("algorithm ID is not registered for backtesting")).await;
        s.backtest_job_controls.lock().await.remove(&job_id);
        return;
    };
    if query.algorithm_version.as_deref().is_some_and(|version|version!=manifest.version) {
        finish_job(&s,&filter,"failed",None,Some("requested algorithm version is no longer active")).await;
        s.backtest_job_controls.lock().await.remove(&job_id);
        return;
    }
    let scope=serde_json::json!({"schema_version":1,"symbol":symbol,"venue":query.venue,"from_ts_ms":from_ts_ms,"to_ts_ms":to_ts_ms,"historical_only":query.historical_only.unwrap_or(true),"event_count":total});
    let mut digest=market_data_quality::DatasetDigest::new(&scope);
    for event in &events {
        match serde_json::to_vec(event) {
            Ok(encoded)=>{let mut identity=Vec::with_capacity(encoded.len()+1);identity.push(1);identity.extend_from_slice(&encoded);digest.update(&identity);}
            Err(error)=>{finish_job(&s,&filter,"failed",None,Some(&error.to_string())).await;s.backtest_job_controls.lock().await.remove(&job_id);return;}
        }
    }
    let dataset_version=digest.finish();
    let config=s.signal_config.clone();
    let strategy_version=s.signal_strategy_version.clone();
    let initial_capital=query.initial_capital.unwrap_or(10_000.0);
    let fee_bps=query.fee_bps.unwrap_or(10.0);
    let slippage_bps=query.slippage_bps.unwrap_or(5.0);
    let latency_ms=query.latency_ms.unwrap_or(0);
    let participation=query.max_participation_rate.unwrap_or(0.10);
    let impact=query.market_impact_bps.unwrap_or(5.0);
    let worker_control=control.clone();
    let worker_algorithm_id=algorithm_id.clone();
    let worker_strategy_version=strategy_version.clone();
    let progress_control=control.clone();
    let progress_collection=s.backtest_jobs.clone();
    let progress_filter=filter.clone();
    let progress_task=tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            let progress=progress_control.progress.load(Ordering::SeqCst) as i64;
            let total=progress_control.total.load(Ordering::SeqCst) as i64;
            let _=progress_collection.update_one(progress_filter.clone(),doc!{"$set":{"progress":progress,"total":total,"updated_at":mongodb::bson::DateTime::now()}},None).await;
            if total > 0 && progress >= total { break; }
        }
    });
    let replay=tokio::task::spawn_blocking(move || {
        backtest::replay_with_algorithm_controlled(events,&worker_algorithm_id,&config,&worker_strategy_version,
            initial_capital,fee_bps,slippage_bps,latency_ms,participation,impact,
            &mut |progress,_total| {
                worker_control.progress.store(progress,Ordering::SeqCst);
                loop {
                    match worker_control.state.load(Ordering::SeqCst) {
                        STOPPED => return Err("replay stopped by user".into()),
                        PAUSED => std::thread::sleep(std::time::Duration::from_millis(50)),
                        _ => break,
                    }
                }
                Ok(())
            })
    }).await;
    progress_task.abort();
    let progress=control.progress.load(Ordering::SeqCst) as i64;
    let total=control.total.load(Ordering::SeqCst) as i64;
    let _=s.backtest_jobs.update_one(filter.clone(),doc!{"$set":{"progress":progress,"total":total}},None).await;
    let result = match replay {
        Ok(Ok(result)) => {
            let mut payload=serde_json::to_value(result).unwrap_or_default();
            if let Some(object)=payload.as_object_mut() {
                object.insert("reproducibility".into(),serde_json::json!({
                    "replay_dataset_version":dataset_version,"algorithm_id":algorithm_id,
                    "algorithm_version":manifest.version,"signal_strategy_version":strategy_version,
                    "signal_config":serde_json::to_value(&s.signal_config).unwrap_or_default(),
                    "historical_only":query.historical_only.unwrap_or(true),"event_count":total,
                    "from_ts_ms":from_ts_ms,"to_ts_ms":to_ts_ms,
                    "execution_assumptions":{"initial_capital":initial_capital,"fee_bps":fee_bps,
                        "slippage_bps":slippage_bps,"latency_ms":latency_ms,
                        "max_participation_rate":participation,"market_impact_bps":impact}
                }));
            }
            Some(payload)
        }
        Ok(Err(error)) => {
            let status=if control.state.load(Ordering::SeqCst)==STOPPED {"stopped"} else {"failed"};
            finish_job(&s,&filter,status,None,Some(&error)).await;
            s.backtest_job_controls.lock().await.remove(&job_id);
            return;
        }
        Err(error) => {
            finish_job(&s,&filter,"failed",None,Some(&error.to_string())).await;
            s.backtest_job_controls.lock().await.remove(&job_id);
            return;
        }
    };
    finish_job(&s,&filter,"completed",result,None).await;
    s.backtest_job_controls.lock().await.remove(&job_id);
}

async fn finish_job(s:&AppState,filter:&Document,status:&str,result:Option<serde_json::Value>,error:Option<&str>) {
    let result_bson=result.and_then(|value|mongodb::bson::to_bson(&value).ok()).unwrap_or(mongodb::bson::Bson::Null);
    let error_bson=error.map(|value|mongodb::bson::Bson::String(value.to_owned())).unwrap_or(mongodb::bson::Bson::Null);
    if let Err(error)=s.backtest_jobs.update_one(filter.clone(),doc!{"$set":{
        "status":status,"result":result_bson,"error":error_bson,"updated_at":mongodb::bson::DateTime::now()
    }},None).await {
        tracing::error!(error=%error,"backtest job terminal state could not be persisted");
    }
}
