//! Durable hierarchical market-scanner registry.
//!
//! Global discovery is deliberately independent of owner-scoped execution controls.
//! Provider adapters remain responsible for producing canonical instrument definitions;
//! this module turns every discovered definition into a durable manager/child hierarchy.
use mongodb::{
    bson::{doc, Document},
    options::{FindOneAndUpdateOptions, IndexOptions, ReturnDocument, UpdateOptions},
    Database,
};
use std::{env, time::Duration};
use futures_util::TryStreamExt;
use sha2::Digest;

const ROOT_ID: &str = "qoin-global-market-scanner-v1";
const CONFIG_VERSION: &str = "global-market-scan-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarketManager {
    Forex, Stocks, Derivatives, Other,
}
impl MarketManager {
    fn key(self) -> &'static str {
        match self { Self::Forex => "forex", Self::Stocks => "stocks", Self::Derivatives => "derivatives", Self::Other => "other" }
    }
    fn from_definition(d: &Document) -> Self {
        let class = d.get_str("market_class").or_else(|_| d.get_str("asset_class")).unwrap_or("other").to_ascii_lowercase();
        if class.contains("forex") || class == "fx" { Self::Forex }
        else if class.contains("equity") || class.contains("stock") || class == "etf" { Self::Stocks }
        else if class.contains("future") || class.contains("option") || class.contains("derivative") || class.contains("swap") { Self::Derivatives }
        else { Self::Other }
    }
}

fn global_concurrency() -> usize {
    env::var("QOIN_GLOBAL_SCANNER_CONCURRENCY").ok()
        .and_then(|v| v.parse::<usize>().ok()).unwrap_or(32).clamp(1, 512)
}
fn lease_ms() -> i64 {
    env::var("QOIN_GLOBAL_SCANNER_LEASE_MS").ok()
        .and_then(|v| v.parse::<i64>().ok()).unwrap_or(30_000).clamp(5_000, 300_000)
}
fn scan_interval_ms() -> i64 {
    env::var("QOIN_GLOBAL_SCANNER_INTERVAL_MS").ok()
        .and_then(|v| v.parse::<i64>().ok()).unwrap_or(5_000).clamp(1_000, 300_000)
}
fn max_market_event_age_ms() -> i64 {
    env::var("QOIN_GLOBAL_SCANNER_MAX_EVENT_AGE_MS").ok()
        .and_then(|v| v.parse::<i64>().ok()).unwrap_or(30_000).clamp(1_000, 3_600_000)
}
fn market_event_freshness(event_ts_ms:i64,price:Option<f64>,now_ms:i64,max_age_ms:i64)->(bool,i64,bool){
    let age=if event_ts_ms>0 {now_ms.saturating_sub(event_ts_ms)} else {i64::MAX};
    let valid_price=price.is_some_and(|value|value.is_finite() && value>0.0);
    let timestamp_plausible=event_ts_ms>0 && event_ts_ms<=now_ms.saturating_add(5_000);
    (timestamp_plausible && age>=0 && age<=max_age_ms && valid_price,age,valid_price)
}

async fn ensure_indexes(db: &Database) -> mongodb::error::Result<()> {
    let scanners = db.collection::<Document>("global_market_scanners");
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"scanner_id":1})
        .options(IndexOptions::builder().unique(true).name("uq_global_scanner_id".into()).build()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"dedupe_key":1})
        .options(IndexOptions::builder().unique(true).name("uq_global_scanner_dedupe".into()).build()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"lifecycle":1,"next_scan_at_ms":1,"lease_expires_at_ms":1,"priority":-1})
        .options(IndexOptions::builder().name("global_scanner_claim_queue".into()).build()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"parent_scanner_id":1,"lifecycle":1})
        .name("global_scanner_children".into()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"node_type":1,"market_data_fresh":1})
        .name("global_scanner_market_data_freshness".into()).build(),None).await?;
    db.collection::<Document>("global_market_discovery_runs")
        .create_index(mongodb::IndexModel::builder().keys(doc!{"provider_id":1,"completed_at_ms":-1}).build(),None).await?;
    Ok(())
}

/// Idempotently materialize the root, market managers and all canonical instruments
/// currently registered by the existing provider/catalogue adapters.
async fn reconcile_universe(db: &Database) -> mongodb::error::Result<(u64, u64)> {
    let scanners = db.collection::<Document>("global_market_scanners");
    let now = chrono::Utc::now().timestamp_millis();
    scanners.update_one(doc!{"scanner_id":ROOT_ID}, doc!{"$setOnInsert":{
        "scanner_id":ROOT_ID,"parent_scanner_id":mongodb::bson::Bson::Null,
        "node_type":"global_supervisor","market_category":"all","lifecycle":"DISCOVERING",
        "desired_state":"running","created_at_ms":now,"config_version":CONFIG_VERSION
    }}, UpdateOptions::builder().upsert(true).build()).await?;
    let managers = [MarketManager::Forex,MarketManager::Stocks,MarketManager::Derivatives,MarketManager::Other];
    for manager in managers {
        let id = format!("qoin-market-manager-{}",manager.key());
        scanners.update_one(doc!{"scanner_id":&id},doc!{"$setOnInsert":{
            "scanner_id":&id,"parent_scanner_id":ROOT_ID,"node_type":"market_manager",
            "market_category":manager.key(),"lifecycle":"DISCOVERING","desired_state":"running",
            "created_at_ms":now,"config_version":CONFIG_VERSION
        }},UpdateOptions::builder().upsert(true).build()).await?;
    }

    // This is the same canonical registry populated by validated provider ingestion.
    // No static symbol list is used and unavailable catalogues are not represented as coverage.
    let definitions = db.collection::<Document>("market_instrument_definitions");
    let mut cursor = definitions.find(doc!{"instrument_id":{"$type":"string"}},None).await?;
    let mut created = 0u64;
    let mut seen = 0u64;
    use futures_util::TryStreamExt;
    while let Some(definition) = cursor.try_next().await? {
        let instrument = match definition.get_str("instrument_id") { Ok(v) if !v.trim().is_empty()=>v.to_owned(), _=>continue };
        if definition.get_str("catalogue_status").ok() == Some("DELISTED") {
            let provider = definition.get_str("provider_id").or_else(|_|definition.get_str("broker_id")).unwrap_or("canonical");
            let dedupe = format!("{provider}|{instrument}|{CONFIG_VERSION}");
            scanners.update_one(doc!{"dedupe_key":&dedupe,"node_type":"instrument_scanner"},
                doc!{"$set":{"desired_state":"stopped","lifecycle":"DELISTED",
                    "delisted_at_ms":definition.get_i64("delisted_at_ms").unwrap_or(now),
                    "lease_owner":mongodb::bson::Bson::Null,"worker_assignment":mongodb::bson::Bson::Null,
                    "lease_expires_at_ms":0_i64}},None).await?;
            continue;
        }
        let venue = definition.get_str("venue_id").or_else(|_|definition.get_str("venue")).unwrap_or("unknown").to_ascii_lowercase();
        let symbol = definition.get_str("native_symbol").or_else(|_|definition.get_str("symbol")).unwrap_or("");
        if symbol.trim().is_empty() || venue.trim().is_empty() { continue; }
        let manager = MarketManager::from_definition(&definition);
        let provider = definition.get_str("provider_id").or_else(|_|definition.get_str("broker_id")).unwrap_or("canonical");
        let dedupe = format!("{provider}|{instrument}|{CONFIG_VERSION}");
        let child_id = format!("global-{}",hex::encode(sha2::Sha256::digest(dedupe.as_bytes())));
        let parent_id = format!("qoin-market-manager-{}",manager.key());
        let category = definition.get_str("market_class").or_else(|_|definition.get_str("asset_class")).unwrap_or("other");
        let result = scanners.update_one(doc!{"dedupe_key":&dedupe},doc!{"$setOnInsert":{
            "scanner_id":&child_id,"dedupe_key":&dedupe,"parent_scanner_id":&parent_id,
            "node_type":"instrument_scanner","market_category":category,"provider_id":provider,
            "canonical_instrument_id":&instrument,"native_symbol":symbol,"venue_id":venue,
            "capabilities":definition.get("capabilities").cloned().unwrap_or(mongodb::bson::Bson::Array(vec![])),
            "lifecycle":"QUEUED","desired_state":"running","worker_assignment":mongodb::bson::Bson::Null,
            "lease_owner":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
            "heartbeat_at_ms":0_i64,"generation":0_i64,"last_successful_scan_ms":0_i64,
            "restart_count":0_i64,"failure_count":0_i64,"created_at_ms":now,
            "config_version":CONFIG_VERSION
        }},UpdateOptions::builder().upsert(true).build()).await?;
        if result.upserted_id.is_some(){created+=1;}
        seen+=1;
    }
    Ok((seen,created))
}


async fn claim_child(db: &Database, worker_id: &str, now_ms: i64) -> mongodb::error::Result<Option<Document>> {
    db.collection::<Document>("global_market_scanners").find_one_and_update(
        doc! { "node_type":"instrument_scanner", "desired_state":"running",
            "$and":[
                {"$or":[
                    {"lifecycle":"QUEUED"},
                    {"lifecycle":"RUNNING","lease_expires_at_ms":{"$lte":now_ms}},
                    {"lifecycle":"LEASED","lease_expires_at_ms":{"$lte":now_ms}}
                ]},
                {"$or":[{"next_scan_at_ms":{"$exists":false}},{"next_scan_at_ms":{"$lte":now_ms}}]}
            ]},
        doc! { "$set":{"lifecycle":"RUNNING","lease_owner":worker_id,
            "lease_expires_at_ms":now_ms+lease_ms(),"heartbeat_at_ms":now_ms,
            "worker_assignment":worker_id},
            "$inc":{"generation":1_i64,"lease_claim_count":1_i64}},
        FindOneAndUpdateOptions::builder().sort(doc!{"priority":-1,"created_at_ms":1})
            .return_document(ReturnDocument::After).build()
    ).await
}

async fn heartbeat(db:&Database,id:&str,owner:&str,generation:i64,now:i64)
    -> mongodb::error::Result<bool> {
    let r=db.collection::<Document>("global_market_scanners").update_one(
        doc!{"scanner_id":id,"lease_owner":owner,"generation":generation,
            "lifecycle":"RUNNING","lease_expires_at_ms":{"$gt":now}},
        doc!{"$set":{"heartbeat_at_ms":now,"lease_expires_at_ms":now+lease_ms()}},None
    ).await?;
    Ok(r.matched_count==1)
}

async fn scan_child(db:&Database, child:&Document, owner:&str, generation:i64)
    -> mongodb::error::Result<bool> {
    let id=child.get_str("scanner_id").unwrap_or_default();
    let venue=child.get_str("venue_id").unwrap_or_default();
    let symbol=child.get_str("native_symbol").unwrap_or_default();
    let now=chrono::Utc::now().timestamp_millis();
    if id.is_empty() || venue.is_empty() || symbol.is_empty() { return Ok(false); }
    if !heartbeat(db,id,owner,generation,now).await? { return Ok(false); }
    let event=db.collection::<Document>("market_events").find_one(
        doc!{"venue":venue,"symbol":symbol},
        Some(mongodb::options::FindOneOptions::builder().sort(doc!{"ts_ms":-1})
            .projection(doc!{"event_id":1,"ts_ms":1,"event_type":1,"price":1,"bid":1,"ask":1}).build())
    ).await?;
    let signal=db.collection::<Document>("market_signal_snapshots").find_one(
        doc!{"venue_id":venue,"native_symbol":symbol},
        Some(mongodb::options::FindOneOptions::builder().sort(doc!{"event_ts_ms":-1})
            .projection(doc!{"decision":1,"event_ts_ms":1,"strategy_version":1,"confidence":1,"signal_id":1}).build())
    ).await?;
    let event_id=event.as_ref().and_then(|v|v.get_str("event_id").ok()).unwrap_or_default();
    let event_ts=event.as_ref().and_then(|v|v.get_i64("ts_ms").ok()).unwrap_or_default();
    let signal_ts=signal.as_ref().and_then(|v|v.get_i64("event_ts_ms").ok()).unwrap_or_default();
    let decision=signal.as_ref().and_then(|v|v.get_str("decision").ok()).unwrap_or("NEUTRAL");
    let current=chrono::Utc::now().timestamp_millis();
    let event_price=event.as_ref().and_then(|v|v.get_f64("price").ok())
        .or_else(||event.as_ref().and_then(|v|v.get_i64("price").ok()).map(|v|v as f64))
        .or_else(||event.as_ref().and_then(|v|v.get_i32("price").ok()).map(|v|v as f64));
    let (market_data_fresh,event_age_ms,event_price_valid)=
        market_event_freshness(event_ts,event_price,current,max_market_event_age_ms());
    let scan_status=if market_data_fresh {"fresh_market_data_observed"}
        else if event_ts>0 {"stale_or_invalid_market_data"} else {"awaiting_market_data"};
    let r=db.collection::<Document>("global_market_scanners").update_one(
        doc!{"scanner_id":id,"lease_owner":owner,"generation":generation,
            "lifecycle":"RUNNING","lease_expires_at_ms":{"$gt":current}},
        doc!{"$set":{
            "last_scan_at_ms":current,"last_event_id":event_id,"last_event_ts_ms":event_ts,
            "last_event_age_ms":if event_ts>0 {event_age_ms} else {-1_i64},
            "last_event_price_valid":event_price_valid,"market_data_fresh":market_data_fresh,
            "latest_signal_ts_ms":signal_ts,"latest_signal_decision":decision,
            "latest_signal_snapshot":signal.unwrap_or_else(||doc!{}),
            "last_scan_status":scan_status,
            "lease_expires_at_ms":current+lease_ms()
        },"$inc":{"scan_count":1_i64}},None
    ).await?;
    Ok(r.matched_count==1)
}

async fn child_worker(db:Database,owner:String) {
    loop {
        match claim_child(&db,&owner,chrono::Utc::now().timestamp_millis()).await {
            Ok(Some(child))=>{
                let id=child.get_str("scanner_id").unwrap_or_default().to_owned();
                let generation=child.get_i64("generation").unwrap_or_default();
                match scan_child(&db,&child,&owner,generation).await {
                    Ok(true)=>{
                        let _=db.collection::<Document>("global_market_scanners").update_one(
                            doc!{"scanner_id":&id,"lease_owner":&owner,"generation":generation,"lifecycle":"RUNNING"},
                            doc!{"$set":{"lifecycle":"QUEUED","lease_owner":mongodb::bson::Bson::Null,
                                "worker_assignment":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
                                "last_successful_scan_ms":chrono::Utc::now().timestamp_millis(),
                                "next_scan_at_ms":chrono::Utc::now().timestamp_millis()+scan_interval_ms()}},None).await;
                    }
                    Ok(false)=>{},
                    Err(error)=>{
                        tracing::warn!(%error,scanner_id=%id,"global child scan failed");
                        let _=db.collection::<Document>("global_market_scanners").update_one(
                            doc!{"scanner_id":&id,"lease_owner":&owner,"generation":generation},
                            doc!{"$set":{"lifecycle":"QUEUED","lease_owner":mongodb::bson::Bson::Null,
                                "worker_assignment":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
                                "last_error":error.to_string(),"last_error_at_ms":chrono::Utc::now().timestamp_millis(),
                                "next_scan_at_ms":chrono::Utc::now().timestamp_millis()+2_000_i64},
                                "$inc":{"failure_count":1_i64}},None).await;
                    }
                }
            }
            Ok(None)=>tokio::time::sleep(Duration::from_millis(750)).await,
            Err(error)=>{tracing::warn!(%error,worker_id=%owner,"global scanner claim failed");tokio::time::sleep(Duration::from_secs(2)).await;}
        }
    }
}

async fn run_child_workers(db:Database) {
    for slot in 0..global_concurrency() {
        let worker_db=db.clone();
        let owner=format!("qoin-global-{}-{slot}",std::process::id());
        tokio::spawn(child_worker(worker_db,owner));
    }
}


async fn scanner_count(db:&Database, filter:Document)->u64 {
    db.collection::<Document>("global_market_scanners").count_documents(filter,None).await.unwrap_or(0)
}

pub(crate) async fn global_scanner_status(
    axum::extract::State(state): axum::extract::State<crate::models::AppState>,
) -> axum::Json<serde_json::Value> {
    let db=&state.database;
    let total=scanner_count(db,doc!{"node_type":"instrument_scanner"}).await;
    let queued=scanner_count(db,doc!{"node_type":"instrument_scanner","lifecycle":"QUEUED"}).await;
    let running=scanner_count(db,doc!{"node_type":"instrument_scanner","lifecycle":"RUNNING"}).await;
    let failed=scanner_count(db,doc!{"node_type":"instrument_scanner","failure_count":{"$gt":0}}).await;
    let stale=scanner_count(db,doc!{"node_type":"instrument_scanner","lifecycle":"RUNNING",
        "lease_expires_at_ms":{"$lte":chrono::Utc::now().timestamp_millis()}}).await;
    let managers=scanner_count(db,doc!{"node_type":"market_manager"}).await;
    let discovered=scanner_count(db,doc!{"node_type":"instrument_scanner",
        "last_event_ts_ms":{"$gt":0}}).await;
    let fresh=scanner_count(db,doc!{"node_type":"instrument_scanner","market_data_fresh":true}).await;
    let stale_or_invalid=scanner_count(db,doc!{"node_type":"instrument_scanner","last_scan_status":"stale_or_invalid_market_data"}).await;
    axum::Json(serde_json::json!({
        "service":"qoin-global-market-scanner",
        "root_id":ROOT_ID,
        "status":if managers==4 {"discovering"} else {"initializing"},
        "managers":managers,"workers_configured":global_concurrency(),
        "lease_ms":lease_ms(),"scan_interval_ms":scan_interval_ms(),"instruments_registered":total,
        "queued":queued,"running":running,"with_failures":failed,
        "expired_leases":stale,"with_any_historical_market_data":discovered,
        "with_fresh_market_data":fresh,"with_stale_or_invalid_market_data":stale_or_invalid,
        "market_event_freshness_limit_ms":max_market_event_age_ms(),
        "coverage_ratio":if total>0 {fresh as f64/total as f64} else {0.0},
        "observed_at_ms":chrono::Utc::now().timestamp_millis()
    }))
}

/// Starts the global supervisor. Discovery is durable and continues with no users or clients.
pub(crate) fn start(db: Database) {
    tokio::spawn(async move {
        loop {
            match ensure_indexes(&db).await {
                Ok(())=>break,
                Err(error)=>{tracing::error!(%error,"global scanner indexes unavailable; retrying");tokio::time::sleep(Duration::from_secs(5)).await;}
            }
        }
        run_child_workers(db.clone()).await;
        let interval = env::var("QOIN_GLOBAL_SCANNER_DISCOVERY_INTERVAL_SECS").ok()
            .and_then(|v|v.parse::<u64>().ok()).unwrap_or(60).clamp(5,3600);
        loop {
            for (provider, result) in crate::scanner_catalogue::discover_public_catalogues(&db).await {
                match result {
                    Ok(count) => tracing::info!(provider=%provider, instruments=count, "provider-native catalogue refreshed"),
                    Err(error) => tracing::warn!(provider=%provider, %error, "provider-native catalogue refresh unavailable"),
                }
            }
            match reconcile_universe(&db).await {
                Ok((seen,created)) => tracing::info!(seen,created,worker_capacity=global_concurrency(),
                    lease_ms=lease_ms(),"global scanner hierarchy reconciled"),
                Err(error)=>tracing::warn!(%error,"global scanner universe reconciliation failed"),
            }
            tokio::time::sleep(Duration::from_secs(interval)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn classifies_all_required_manager_families() {
        for value in ["forex","FX"] { assert_eq!(MarketManager::from_definition(&doc!{"market_class":value}),MarketManager::Forex); }
        for value in ["equity","stock","etf"] { assert_eq!(MarketManager::from_definition(&doc!{"market_class":value}),MarketManager::Stocks); }
        for value in ["future","option","derivative"] { assert_eq!(MarketManager::from_definition(&doc!{"market_class":value}),MarketManager::Derivatives); }
        assert_eq!(MarketManager::from_definition(&doc!{"market_class":"commodity"}),MarketManager::Other);
    }
    #[test] fn concurrency_is_bounded_and_never_zero() {
        assert!((1..=512).contains(&global_concurrency()));
    }
    #[test] fn scanner_coverage_rejects_stale_future_and_invalid_prices() {
        let now=1_000_000_i64;
        assert_eq!(market_event_freshness(now-1_000,Some(12.5),now,30_000).0,true);
        assert_eq!(market_event_freshness(now-31_000,Some(12.5),now,30_000).0,false);
        assert_eq!(market_event_freshness(now+10_000,Some(12.5),now,30_000).0,false);
        assert_eq!(market_event_freshness(now,Some(f64::NAN),now,30_000).0,false);
        assert_eq!(market_event_freshness(now,Some(0.0),now,30_000).0,false);
        assert_eq!(market_event_freshness(0,Some(12.5),now,30_000).0,false);
    }
}
