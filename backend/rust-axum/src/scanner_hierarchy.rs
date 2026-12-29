//! Durable hierarchical market-scanner registry.
//!
//! Global discovery is deliberately independent of owner-scoped execution controls.
//! Provider adapters remain responsible for producing canonical instrument definitions;
//! this module turns every discovered definition into a durable manager/child hierarchy.
use axum::response::IntoResponse;
use mongodb::{
    bson::{doc, Document},
    options::{FindOneAndUpdateOptions, IndexOptions, ReturnDocument, UpdateOptions},
    Database,
};
use std::{env, time::Duration};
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

/// Exponential retry prevents a failing provider/instrument from monopolizing
/// scanner capacity. The claimed child stores consecutive failures; cap at 60s.
fn child_failure_retry_delay_ms(consecutive_failures:i64)->i64 {
    let exponent=consecutive_failures.saturating_sub(1).clamp(0,5) as u32;
    2_000_i64.saturating_mul(1_i64 << exponent).min(60_000)
}

/// Stable identity makes child birth idempotent across supervisor replicas and
/// restarts while keeping equal native symbols on different venues independent.
fn canonical_definition_is_scanner_eligible(definition:&Document)->bool{
    let is_option=["option","options"].contains(&definition.get_str("market_class").unwrap_or_default())
        || ["option","options"].contains(&definition.get_str("asset_class").unwrap_or_default());
    if !is_option { return true; }
    definition.get_str("adaptive_mechanics_status").ok()
        ==Some("canonical_option_terms_validated_quote_pipeline_pending")
}

fn child_scanner_identity(provider: &str, instrument: &str) -> Option<(String, String)> {
    let provider=provider.trim().to_ascii_lowercase();
    let instrument=instrument.trim();
    if provider.is_empty() || instrument.is_empty() { return None; }
    let dedupe=format!("{provider}|{instrument}|{CONFIG_VERSION}");
    let id=format!("global-{}",hex::encode(sha2::Sha256::digest(dedupe.as_bytes())));
    Some((dedupe,id))
}

const REACTIVATABLE_CHILD_LIFECYCLES: [&str; 2] = ["STOPPED", "DELISTED"];
fn market_event_freshness(event_ts_ms:i64,price:Option<f64>,now_ms:i64,max_age_ms:i64)->(bool,i64,bool){
    let age=if event_ts_ms>0 {now_ms.saturating_sub(event_ts_ms)} else {i64::MAX};
    let valid_price=price.is_some_and(|value|value.is_finite() && value>0.0);
    let timestamp_plausible=event_ts_ms>0 && event_ts_ms<=now_ms.saturating_add(5_000);
    (timestamp_plausible && age>=0 && age<=max_age_ms && valid_price,age,valid_price)
}

async fn ensure_indexes(db: &Database) -> mongodb::error::Result<()> {
    let scanners = db.collection::<Document>("global_market_scanners");
    // Backfill stable keys before creating/enforcing the unique dedupe index.
    // Older deployments may already contain root/manager nodes created before
    // those records were assigned dedupe keys; MongoDB's unique single-field
    // index permits only one missing/null key.
    scanners.update_one(
        doc!{"scanner_id":ROOT_ID,"node_type":"global_supervisor","$or":[
            {"dedupe_key":{"$exists":false}},
            {"dedupe_key":mongodb::bson::Bson::Null}
        ]},
        doc!{"$set":{"dedupe_key":format!("root|{ROOT_ID}|{CONFIG_VERSION}")}},None
    ).await?;
    for manager in [MarketManager::Forex,MarketManager::Stocks,MarketManager::Derivatives,MarketManager::Other] {
        let id=format!("qoin-market-manager-{}",manager.key());
        let dedupe=format!("manager|{}|{CONFIG_VERSION}",manager.key());
        scanners.update_one(
            doc!{"scanner_id":&id,"node_type":"market_manager","$or":[
                {"dedupe_key":{"$exists":false}},
                {"dedupe_key":mongodb::bson::Bson::Null}
            ]},
            doc!{"$set":{"dedupe_key":dedupe}},None
        ).await?;
    }
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"scanner_id":1})
        .options(IndexOptions::builder().unique(true).name(String::from("uq_global_scanner_id")).build()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"dedupe_key":1})
        .options(IndexOptions::builder().unique(true).name(String::from("uq_global_scanner_dedupe")).build()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"lifecycle":1,"next_scan_at_ms":1,"lease_expires_at_ms":1,"priority":-1})
        .options(IndexOptions::builder().name(String::from("global_scanner_claim_queue")).build()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"parent_scanner_id":1,"lifecycle":1})
        .options(IndexOptions::builder().name(String::from("global_scanner_children")).build()).build(), None).await?;
    scanners.create_index(mongodb::IndexModel::builder().keys(doc!{"node_type":1,"market_data_fresh":1})
        .options(IndexOptions::builder().name(String::from("global_scanner_market_data_freshness")).build()).build(),None).await?;
    db.collection::<Document>("global_market_discovery_runs")
        .create_index(mongodb::IndexModel::builder().keys(doc!{"provider_id":1,"completed_at_ms":-1}).build(),None).await?;
    Ok(())
}

/// Idempotently materialize the root, market managers and all canonical instruments
/// currently registered by the existing provider/catalogue adapters.
async fn reconcile_universe(db: &Database) -> mongodb::error::Result<(u64, u64)> {
    let scanners = db.collection::<Document>("global_market_scanners");
    let now = chrono::Utc::now().timestamp_millis();
    let active_brokers = active_global_public_provider_ids(db).await?;
    // Stop provider scanners when their last eligible Qoin account is disconnected.
    let inactive_filter = if active_brokers.is_empty() {
        doc! { "node_type":"instrument_scanner", "desired_state":"running" }
    } else {
        doc! { "node_type":"instrument_scanner", "desired_state":"running",
            "provider_id": { "$nin": active_brokers.iter().cloned().collect::<Vec<_>>() } }
    };
    scanners.update_many(inactive_filter, doc! { "$set": {
        "desired_state":"stopped", "lifecycle":"STOPPED",
        "lease_owner":mongodb::bson::Bson::Null,
        "worker_assignment":mongodb::bson::Bson::Null,
        "lease_expires_at_ms":0_i64, "stopped_reason":"no_active_verified_broker_account"
    }}, None).await?;
    let root_dedupe=format!("root|{ROOT_ID}|{CONFIG_VERSION}");
    scanners.update_one(doc!{"scanner_id":ROOT_ID}, doc!{
        "$set":{"dedupe_key":&root_dedupe,"lifecycle":"RUNNING","desired_state":"running",
            "last_reconciled_at_ms":now},
        "$setOnInsert":{
            "scanner_id":ROOT_ID,"parent_scanner_id":mongodb::bson::Bson::Null,
            "node_type":"global_supervisor","market_category":"all",
            "created_at_ms":now,"config_version":CONFIG_VERSION
        }
    }, UpdateOptions::builder().upsert(true).build()).await?;
    let managers = [MarketManager::Forex,MarketManager::Stocks,MarketManager::Derivatives,MarketManager::Other];
    for manager in managers {
        let id = format!("qoin-market-manager-{}",manager.key());
        let manager_dedupe=format!("manager|{}|{CONFIG_VERSION}",manager.key());
        scanners.update_one(doc!{"scanner_id":&id},doc!{
            "$set":{"dedupe_key":&manager_dedupe,"lifecycle":"RUNNING",
                "desired_state":"running","last_reconciled_at_ms":now},
            "$setOnInsert":{
                "scanner_id":&id,"parent_scanner_id":ROOT_ID,"node_type":"market_manager",
                "market_category":manager.key(),"created_at_ms":now,"config_version":CONFIG_VERSION
            }
        },UpdateOptions::builder().upsert(true).build()).await?;
    }

    // This is the same canonical registry populated by validated provider ingestion.
    // No static symbol list is used and unavailable catalogues are not represented as coverage.
    let definitions = db.collection::<Document>("market_instrument_definitions");
    if active_brokers.is_empty() { return Ok((0, 0)); }
    let active_ids = active_brokers.iter().cloned().collect::<Vec<_>>();
    let mut cursor = definitions.find(doc!{
        "instrument_id":{"$type":"string"},
        "$or":[{"provider_id":{"$in":active_ids.clone()}},{"broker_id":{"$in":active_ids.clone()}}]
    },None).await?;
    let mut created = 0u64;
    let mut seen = 0u64;
    use futures_util::TryStreamExt;
    while let Some(definition) = cursor.try_next().await? {
        let instrument = match definition.get_str("instrument_id") { Ok(v) if !v.trim().is_empty()=>v.to_owned(), _=>continue };
        if !canonical_definition_is_scanner_eligible(&definition) {
            let provider=definition.get_str("provider_id").or_else(|_|definition.get_str("broker_id")).unwrap_or("canonical").to_ascii_lowercase();
            if let Some((dedupe,_))=child_scanner_identity(&provider,&instrument) {
                scanners.update_one(doc!{"dedupe_key":&dedupe,"node_type":"instrument_scanner"},
                    doc!{"$set":{"desired_state":"stopped","lifecycle":"STOPPED",
                        "stopped_reason":"instrument_definition_not_engine_ready",
                        "lease_owner":mongodb::bson::Bson::Null,
                        "worker_assignment":mongodb::bson::Bson::Null,
                        "lease_expires_at_ms":0_i64}},None).await?;
            }
            continue;
        }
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
        let provider = definition.get_str("provider_id").or_else(|_|definition.get_str("broker_id")).unwrap_or("canonical").to_ascii_lowercase();
        if !active_brokers.contains(&provider) || !global_scanner_uses_public_feed(&provider) { continue; }
        let (dedupe,child_id)=match child_scanner_identity(&provider,&instrument) {
            Some(identity)=>identity,
            None=>continue,
        };
        let parent_id = format!("qoin-market-manager-{}",manager.key());
        let category = definition.get_str("market_class").or_else(|_|definition.get_str("asset_class")).unwrap_or("other");
        let capabilities=definition.get("capabilities").cloned()
            .unwrap_or(mongodb::bson::Bson::Array(vec![]));
        let result = scanners.update_one(doc!{"dedupe_key":&dedupe},doc!{
            "$set":{
                // Refresh mutable instrument metadata on every reconciliation. A
                // venue rename or contract metadata update must not leave a child
                // permanently bound to its original catalogue snapshot.
                "parent_scanner_id":&parent_id,"market_category":category,"provider_id":provider,
                "canonical_instrument_id":&instrument,"native_symbol":symbol,"venue_id":venue,
                "capabilities":capabilities,"desired_state":"running",
                "instrument_definition_updated_at_ms":now
            },
            "$setOnInsert":{
                "scanner_id":&child_id,"dedupe_key":&dedupe,
                "node_type":"instrument_scanner","lifecycle":"QUEUED",
                "worker_assignment":mongodb::bson::Bson::Null,
                "lease_owner":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
                "heartbeat_at_ms":0_i64,"generation":0_i64,"last_successful_scan_ms":0_i64,
                "restart_count":0_i64,"failure_count":0_i64,"created_at_ms":now,
                "config_version":CONFIG_VERSION
            }
        },UpdateOptions::builder().upsert(true).build()).await?;
        if result.upserted_id.is_some(){created+=1;}
        // A relisted instrument or reconnected provider gets a fresh queued child.
        // Never steal a currently running lease during ordinary reconciliation.
        scanners.update_one(doc!{"dedupe_key":&dedupe,"node_type":"instrument_scanner",
            "lifecycle":{"$in":REACTIVATABLE_CHILD_LIFECYCLES.to_vec()}},
            doc!{"$set":{"desired_state":"running","lifecycle":"QUEUED","next_scan_at_ms":now,
                "lease_owner":mongodb::bson::Bson::Null,"worker_assignment":mongodb::bson::Bson::Null,
                "lease_expires_at_ms":0_i64,"stopped_reason":mongodb::bson::Bson::Null}},None).await?;
        seen+=1;
    }
    Ok((seen,created))
}


async fn claim_child(
    db: &Database,
    worker_id: &str,
    now_ms: i64,
    active_provider_ids: &[String],
) -> mongodb::error::Result<Option<Document>> {
    if active_provider_ids.is_empty() {
        return Ok(None);
    }
    db.collection::<Document>("global_market_scanners").find_one_and_update(
        doc! { "node_type":"instrument_scanner", "desired_state":"running",
            "provider_id":{"$in":active_provider_ids},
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


/// Pull one provider-native trade and order-book snapshot for a discovered
/// Binance instrument, then submit both through the canonical live ingestion
/// handler. This deliberately shares the existing adaptive/state-paced path.
fn global_ingestion_headers()->Result<axum::http::HeaderMap,String>{
    let token=env::var("QOIN_LEDGER_MAINTENANCE_TOKEN")
        .ok().filter(|value|value.len()>=32 && !value.trim().is_empty())
        .ok_or_else(||"canonical market-ingestion token is not configured".to_owned())?;
    let value=token.parse::<axum::http::HeaderValue>()
        .map_err(|_|"market-ingestion token is not a valid HTTP header".to_owned())?;
    let mut headers=axum::http::HeaderMap::new();
    headers.insert("x-qoin-ledger-maintenance-token",value);
    Ok(headers)
}

async fn submit_global_market_event(
    state:&crate::AppState,headers:axum::http::HeaderMap,event:crate::MarketEvent,
)->Result<bool,String>{
    let response=crate::handlers::ingest(
        axum::extract::State(state.clone()),headers,axum::Json(event)
    ).await.into_response();
    let status=response.status();
    let body=axum::body::to_bytes(response.into_body(),64*1024).await
        .map_err(|error|format!("canonical ingestion response failed: {error}"))?;
    if !status.is_success(){
        return Err(format!("canonical ingestion rejected provider event with HTTP {status}"));
    }
    let payload:serde_json::Value=serde_json::from_slice(&body)
        .map_err(|error|format!("canonical ingestion response was invalid: {error}"))?;
    Ok(payload.get("status").and_then(|value|value.as_str())==Some("accepted"))
}

/// The global supervisor may poll only public market-data endpoints. Providers
/// requiring user credentials are refreshed by the owner/account-scoped worker;
/// deployment-wide broker secrets must never be used as a user's market-data grant.
fn global_scanner_uses_public_feed(provider: &str) -> bool {
    matches!(provider, "binance_spot" | "binance_usdm" | "binance_coinm" | "binance_options")
}

/// Reuse the canonical in-memory market state fed by provider WebSocket streams.
/// This avoids issuing one REST request per child when a provider already has a
/// live stream subscription for the same instrument.
fn stream_observation_from_snapshot(
    venue: &str,
    symbol: &str,
    snapshot: &crate::models::SymbolState,
) -> Option<(String, i64, Option<f64>)> {
    // A present-but-zero price timestamp is not a usable observation. Fall
    // back to the event timestamp instead of letting Some(0) mask valid data.
    let timestamp=snapshot.last_price_ts_ms.filter(|value|*value>0)
        .or_else(||snapshot.last_event_ts_ms.filter(|value|*value>0))?;
    let price=snapshot.last_price.filter(|value|value.is_finite() && *value>0.0)?;
    if timestamp<=0 { return None; }
    let event_id=snapshot.last_event_id.clone()
        .filter(|value|!value.is_empty())
        .unwrap_or_else(||format!("shared_stream:{venue}:{symbol}:{timestamp}"));
    Some((event_id,timestamp,Some(price)))
}

fn latest_stream_observation(
    state: &crate::AppState,
    venue: &str,
    symbol: &str,
) -> Option<(String, i64, Option<f64>)> {
    let key=crate::handlers::venue_state_key(venue,symbol);
    let memory=state.memory.read().ok()?;
    let snapshot=memory.get(&key)?;
    stream_observation_from_snapshot(venue,symbol,snapshot)
}

fn global_public_provider_ids(
    selected: &std::collections::HashSet<String>,
) -> std::collections::HashSet<String> {
    let mut providers=selected.iter()
        .filter(|provider|global_scanner_uses_public_feed(provider))
        .cloned().collect::<std::collections::HashSet<_>>();
    // Binance Options is a public market-data venue under the same connected
    // Binance relationship; it is not a separate credential/account selector.
    if selected.iter().any(|provider|matches!(provider.as_str(),
        "binance_spot"|"binance_usdm"|"binance_coinm")) {
        providers.insert("binance_options".to_owned());
    }
    providers
}

async fn active_global_public_provider_ids(
    db: &Database,
) -> mongodb::error::Result<std::collections::HashSet<String>> {
    let selected = crate::scanner_catalogue::active_broker_ids(db).await?;
    Ok(global_public_provider_ids(&selected))
}

fn parse_binance_public_trade(
    provider: &str,
    venue: &str,
    symbol: &str,
    trade: &serde_json::Value,
    now_ms: i64,
) -> Option<crate::MarketEvent> {
    if provider=="binance_options" {
        return crate::providers::binance_options::parse_trade(
            venue,symbol,trade,now_ms,max_market_event_age_ms(),
        );
    }
    if !global_scanner_uses_public_feed(provider)
        || venue.trim().is_empty()
        || symbol.trim().is_empty()
        || now_ms <= 0
    {
        return None;
    }
    let trade_id = trade.get("id")?.as_i64()
        .map(|value| value.to_string())
        .or_else(|| trade.get("id")?.as_str().map(str::to_owned))?;
    let price = trade.get("price")?.as_str()?.parse::<f64>().ok()?;
    let size = trade.get("qty")?.as_str()?.parse::<f64>().ok()?;
    let timestamp = trade.get("time")?.as_i64()?;
    let side = if trade.get("isBuyerMaker")?.as_bool()? { "sell" } else { "buy" };
    if trade_id.is_empty()
        || timestamp <= 0
        || timestamp > now_ms
        || now_ms.saturating_sub(timestamp) > max_market_event_age_ms()
        || !price.is_finite() || price <= 0.0
        || !size.is_finite() || size <= 0.0
    {
        return None;
    }
    Some(crate::MarketEvent {
        event_id: format!("global_scan_00_trade:{provider}:{symbol}:{trade_id}"),
        venue: venue.to_owned(),
        symbol: symbol.to_owned(),
        event_type: "trade".to_owned(),
        ts_ms: timestamp,
        price: Some(price),
        size: Some(size),
        side: Some(side.to_owned()),
        bid: None,
        ask: None,
        bid_size: None,
        ask_size: None,
        funding_rate: None,
        open_interest: None,
        liquidation_side: None,
    })
}

/// Ingest canonical public-provider snapshots. Provider-native parsing and
/// endpoint contracts live in each provider module.

async fn ingest_public_provider_snapshot(state:&crate::AppState, child:&Document)
    -> Result<Option<(String,i64,Option<f64>)>,String> {
    let provider=child.get_str("provider_id").unwrap_or_default();
    let symbol=child.get_str("native_symbol").unwrap_or_default();
    let valid_symbol=symbol.bytes().all(|byte|byte.is_ascii_alphanumeric()
        || byte==b'_' || byte==b'-');
    if symbol.is_empty() || !valid_symbol { return Ok(None); }
    if !global_scanner_uses_public_feed(provider) {
        return Ok(None);
    }
    // Fail closed before consuming provider request budget when the canonical
    // ingestion service credential is absent.
    let _=global_ingestion_headers()?;
    let _provider_permit=crate::scanner_catalogue::acquire_quote_permit(&state.database,provider).await?;
    let result = async {
    let (base,trade_path,book_path)=match provider {
        "binance_spot"=>("https://api.binance.com","/api/v3/trades","/api/v3/ticker/bookTicker"),
        "binance_usdm"=>("https://fapi.binance.com","/fapi/v1/trades","/fapi/v1/ticker/bookTicker"),
        "binance_coinm"=>("https://dapi.binance.com","/dapi/v1/trades","/dapi/v1/ticker/bookTicker"),
        "binance_options"=>crate::providers::binance_options::market_data_endpoints(),
        _=>return Ok(None),
    };
    let _token_headers=global_ingestion_headers()?;
    let client=&state.http_client;
    let trade_url=format!("{base}{trade_path}?symbol={symbol}&limit=1");
    let trade_response=client.get(&trade_url).timeout(Duration::from_secs(8)).send().await
        .map_err(|error|format!("provider trade request failed: {error}"))?;
    if !trade_response.status().is_success(){
        return Err(format!("provider trade endpoint returned HTTP {}",trade_response.status()));
    }
    let trades:serde_json::Value=trade_response.json().await
        .map_err(|error|format!("provider trade response invalid: {error}"))?;
    // Binance Spot's historical adapter is aggregate-trade based. Keep its
    // live feature stream trade-only so realized-volatility replay is causal
    // and uses the same observations; derivative venues additionally ingest books.
    let book=if provider=="binance_spot" {
        serde_json::Value::Null
    } else {
        let book_url=format!("{base}{book_path}?symbol={symbol}");
        let response=client.get(&book_url).timeout(Duration::from_secs(8)).send().await
            .map_err(|error|format!("provider book request failed: {error}"))?;
        if !response.status().is_success(){
            return Err(format!("provider book endpoint returned HTTP {}",response.status()));
        }
        response.json::<serde_json::Value>().await
            .map_err(|error|format!("provider book response invalid: {error}"))?
    };
    let now=chrono::Utc::now().timestamp_millis();
    let venue=child.get_str("venue_id").unwrap_or(provider).to_owned();
    let mut events=Vec::<crate::MarketEvent>::new();

    if let Some(trade) = trades.as_array().and_then(|values| values.first()) {
        if let Some(event) = parse_binance_public_trade(provider, &venue, symbol, trade, now) {
            events.push(event);
        }
    }

    // USD-M and COIN-M expose provider-native mark/funding and open-interest
    // snapshots. Keep them as separate typed events so missing dimensions stay missing.
    if matches!(provider,"binance_usdm"|"binance_coinm") {
        let (premium_path,interest_path)=if provider=="binance_usdm"{
            ("/fapi/v1/premiumIndex","/fapi/v1/openInterest")
        }else{
            ("/dapi/v1/premiumIndex","/dapi/v1/openInterest")
        };
        let premium_url=format!("{base}{premium_path}?symbol={symbol}");
        if let Ok(response)=client.get(&premium_url).timeout(Duration::from_secs(8)).send().await {
            if response.status().is_success() {
                if let Ok(payload)=response.json::<serde_json::Value>().await {
                    let timestamp=payload.get("time").and_then(|value|value.as_i64()).unwrap_or_default();
                    let mark=payload.get("markPrice").and_then(|value|value.as_str()).and_then(|value|value.parse::<f64>().ok());
                    let funding=payload.get("lastFundingRate").and_then(|value|value.as_str()).and_then(|value|value.parse::<f64>().ok());
                    if timestamp>0 && timestamp<=now
                        && now.saturating_sub(timestamp)<=max_market_event_age_ms()
                        && mark.is_some_and(|value|value.is_finite() && value>0.0) {
                        events.push(crate::MarketEvent{
                            event_id:format!("global_scan_10_mark_funding:{provider}:{symbol}:{timestamp}"),
                            venue:venue.clone(),symbol:symbol.to_owned(),event_type:"mark_price".to_owned(),
                            ts_ms:timestamp,price:mark,size:None,side:None,bid:None,ask:None,
                            bid_size:None,ask_size:None,
                            funding_rate:funding.filter(|value|value.is_finite()),
                            open_interest:None,liquidation_side:None,
                        });
                    }
                }
            }
        }
        let interest_url=format!("{base}{interest_path}?symbol={symbol}");
        if let Ok(response)=client.get(&interest_url).timeout(Duration::from_secs(8)).send().await {
            if response.status().is_success() {
                if let Ok(payload)=response.json::<serde_json::Value>().await {
                    let timestamp=payload.get("time").and_then(|value|value.as_i64()).unwrap_or_default();
                    let interest=payload.get("openInterest").and_then(|value|value.as_str()).and_then(|value|value.parse::<f64>().ok());
                    if timestamp>0 && timestamp<=now
                        && now.saturating_sub(timestamp)<=max_market_event_age_ms()
                        && interest.is_some_and(|value|value.is_finite() && value>0.0) {
                        events.push(crate::MarketEvent{
                            event_id:format!("global_scan_20_open_interest:{provider}:{symbol}:{timestamp}"),
                            venue:venue.clone(),symbol:symbol.to_owned(),event_type:"open_interest".to_owned(),
                            ts_ms:timestamp,price:None,size:None,side:None,bid:None,ask:None,
                            bid_size:None,ask_size:None,funding_rate:None,open_interest:interest,
                            liquidation_side:None,
                        });
                    }
                }
            }
        }
    }

    let (bid,ask,bid_size,ask_size,book_timestamp)=if provider=="binance_options" {
        crate::providers::binance_options::parse_depth_book(&book)
    } else {
        (book.get("bidPrice").and_then(|value|value.as_str()).and_then(|value|value.parse::<f64>().ok()),
         book.get("askPrice").and_then(|value|value.as_str()).and_then(|value|value.parse::<f64>().ok()),
         book.get("bidQty").and_then(|value|value.as_str()).and_then(|value|value.parse::<f64>().ok()),
         book.get("askQty").and_then(|value|value.as_str()).and_then(|value|value.parse::<f64>().ok()),now)
    };
    if let (Some(bid),Some(ask))=(bid,ask) {
        if bid.is_finite() && ask.is_finite() && bid>0.0 && ask>=bid
            && book_timestamp>0 && book_timestamp<=now
            && now.saturating_sub(book_timestamp)<=max_market_event_age_ms() {
            let midpoint=bid+(ask-bid)/2.0;
            events.push(crate::MarketEvent{
                event_id:format!("global_scan_30_book:{provider}:{symbol}:{book_timestamp}"),
                venue,symbol:symbol.to_owned(),event_type:"book".to_owned(),ts_ms:book_timestamp,
                price:Some(midpoint),size:None,side:None,bid:Some(bid),ask:Some(ask),
                bid_size:bid_size.filter(|value|value.is_finite() && *value>=0.0),
                ask_size:ask_size.filter(|value|value.is_finite() && *value>=0.0),
                funding_rate:None,open_interest:None,liquidation_side:None,
            });
        }
    }
    events.sort_by(|left,right|{
        let rank=|event:&crate::MarketEvent|match event.event_type.as_str(){
            "trade"=>0_u8,"mark_price"=>1,"open_interest"=>2,"book"=>3,_=>4,
        };
        (left.ts_ms,rank(left),&left.event_id).cmp(&(right.ts_ms,rank(right),&right.event_id))
    });
    let mut latest_ingested=None;
    for event in events {
        let event_id=event.event_id.clone();
        let timestamp=event.ts_ms;
        let price=event.price;
        if submit_global_market_event(state,_token_headers.clone(),event).await? && price.is_some() {
            // Freshness telemetry is anchored to a price-bearing trade or quote,
            // never to a later funding/open-interest event with no price.
            latest_ingested=Some((event_id,timestamp,price));
        }
    }
    Ok(latest_ingested)
    }.await;
    crate::scanner_catalogue::finish_quote_permit(
        &state.database, provider,
        result.as_ref().map(|_| ()).map_err(|error| error.clone()),
    ).await;
    result
}

async fn scan_child(db:&Database, state:&crate::AppState, child:&Document, owner:&str, generation:i64)
    -> mongodb::error::Result<bool> {
    let id=child.get_str("scanner_id").unwrap_or_default();
    let venue=child.get_str("venue_id").unwrap_or_default();
    let symbol=child.get_str("native_symbol").unwrap_or_default();
    let now=chrono::Utc::now().timestamp_millis();
    if id.is_empty() || venue.is_empty() || symbol.is_empty() { return Ok(false); }
    let provider = child.get_str("provider_id").unwrap_or_default().to_ascii_lowercase();
    let active_brokers = active_global_public_provider_ids(db).await?;
    if provider.is_empty() || !active_brokers.contains(&provider) {
        // A broker can be disconnected after a worker claims its child. Fence
        // that generation and stop it before any provider request is issued.
        db.collection::<Document>("global_market_scanners").update_one(
            doc!{"scanner_id":id,"lease_owner":owner,"generation":generation},
            doc!{"$set":{"desired_state":"stopped","lifecycle":"STOPPED",
                "stopped_reason":"no_active_verified_broker_account",
                "lease_owner":mongodb::bson::Bson::Null,
                "worker_assignment":mongodb::bson::Bson::Null,
                "lease_expires_at_ms":0_i64}},
            None
        ).await?;
        return Ok(false);
    }
    if !heartbeat(db,id,owner,generation,now).await? { return Ok(false); }
    let provider_event=if let Some(observation)=latest_stream_observation(state,venue,symbol) {
        Some(observation)
    } else {
        match ingest_public_provider_snapshot(state,child).await {
            Ok(Some(value))=>Some(value),
            Ok(None)=>None,
            Err(error)=>{tracing::debug!(scanner_id=%id,%error,
                "global provider snapshot unavailable; retaining last validated event");None}
        }
    }.or_else(||{
        // Raw market_events are intentionally not retained by the shared engine.
        // Reuse the scanner's last accepted provider observation until its
        // own freshness limit expires, including duplicate quote responses.
        let event_id=child.get_str("last_event_id").ok()?.to_owned();
        let timestamp=child.get_i64("last_event_ts_ms").ok()?;
        let price=child.get_f64("last_event_price").ok();
        if event_id.is_empty() || timestamp<=0 {None} else {Some((event_id,timestamp,price))}
    });
    let event=if provider_event.is_none() {
        db.collection::<Document>("market_events").find_one(
            doc!{"venue":venue,"symbol":symbol},
            Some(mongodb::options::FindOneOptions::builder().sort(doc!{"ts_ms":-1})
                .projection(doc!{"event_id":1,"ts_ms":1,"event_type":1,"price":1,"bid":1,"ask":1}).build())
        ).await?
    } else { None };
    let signal=db.collection::<Document>("market_signal_snapshots").find_one(
        doc!{"venue_id":venue,"native_symbol":symbol},
        Some(mongodb::options::FindOneOptions::builder().sort(doc!{"event_ts_ms":-1})
            .projection(doc!{"decision":1,"event_ts_ms":1,"strategy_version":1,"confidence":1,"signal_id":1}).build())
    ).await?;
    let event_id=provider_event.as_ref().map(|value|value.0.as_str())
        .or_else(||event.as_ref().and_then(|v|v.get_str("event_id").ok())).unwrap_or_default();
    let event_ts=provider_event.as_ref().map(|value|value.1)
        .or_else(||event.as_ref().and_then(|v|v.get_i64("ts_ms").ok())).unwrap_or_default();
    let signal_ts=signal.as_ref().and_then(|v|v.get_i64("event_ts_ms").ok()).unwrap_or_default();
    let decision=signal.as_ref().and_then(|v|v.get_str("decision").ok()).unwrap_or("NEUTRAL");
    let current=chrono::Utc::now().timestamp_millis();
    let event_price=provider_event.as_ref().and_then(|value|value.2)
        .or_else(||event.as_ref().and_then(|v|v.get_f64("price").ok()))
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
            "last_event_price":event_price,"last_event_age_ms":if event_ts>0 {event_age_ms} else {-1_i64},
            "last_event_price_valid":event_price_valid,"market_data_fresh":market_data_fresh,
            "latest_signal_ts_ms":signal_ts,"latest_signal_decision":decision,
            "latest_signal_snapshot":signal.unwrap_or_else(||doc!{}),
            "last_scan_status":scan_status,
            "lease_expires_at_ms":current+lease_ms()
        },"$inc":{"scan_count":1_i64}},None
    ).await?;
    Ok(r.matched_count==1)
}

async fn child_worker(db:Database,state:crate::AppState,owner:String) {
    let mut active_provider_ids = Vec::<String>::new();
    let mut broker_inventory_refreshed_at_ms = 0_i64;
    loop {
        let now = chrono::Utc::now().timestamp_millis();
        // Avoid making every idle worker poll MongoDB for the same inventory on
        // every 750ms claim cycle. Each worker refreshes its allow-list every
        // five seconds; scan_child independently revalidates before provider IO.
        if now.saturating_sub(broker_inventory_refreshed_at_ms) >= 5_000 {
            match active_global_public_provider_ids(&db).await {
                Ok(ids) => {
                    active_provider_ids = ids.into_iter().collect();
                    broker_inventory_refreshed_at_ms = now;
                }
                Err(error) => {
                    tracing::warn!(%error, worker_id=%owner, "active broker inventory refresh failed; scanner claim denied");
                    active_provider_ids.clear();
                    broker_inventory_refreshed_at_ms = now;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
            }
        }
        match claim_child(&db,&owner,now,&active_provider_ids).await {
            Ok(Some(child))=>{
                let id=child.get_str("scanner_id").unwrap_or_default().to_owned();
                let generation=child.get_i64("generation").unwrap_or_default();
                // Keep long provider requests inside the durable lease. The heartbeat
                // is fenced by scanner ID, worker ID and generation, so an old task
                // cannot extend a replacement worker's lease.
                let heartbeat_db=db.clone();
                let heartbeat_id=id.clone();
                let heartbeat_owner=owner.clone();
                let heartbeat_task=tokio::spawn(async move {
                    let cadence=Duration::from_millis((lease_ms()/3).max(1_000) as u64);
                    let mut ticker=tokio::time::interval(cadence);
                    ticker.tick().await;
                    loop {
                        ticker.tick().await;
                        let now=chrono::Utc::now().timestamp_millis();
                        match heartbeat(&heartbeat_db,&heartbeat_id,&heartbeat_owner,generation,now).await {
                            Ok(true)=>{},
                            Ok(false)=>break,
                            Err(error)=>{
                                tracing::warn!(%error,scanner_id=%heartbeat_id,
                                    "child scanner lease heartbeat failed; stopping heartbeat");
                                break;
                            }
                        }
                    }
                });
                let scan_result=scan_child(&db,&state,&child,&owner,generation).await;
                heartbeat_task.abort();
                match scan_result {
                    Ok(true)=>{
                        let _=db.collection::<Document>("global_market_scanners").update_one(
                            doc!{"scanner_id":&id,"lease_owner":&owner,"generation":generation,"lifecycle":"RUNNING"},
                            doc!{"$set":{"lifecycle":"QUEUED","lease_owner":mongodb::bson::Bson::Null,
                                "worker_assignment":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
                                "last_successful_scan_ms":chrono::Utc::now().timestamp_millis(),
                                "failure_count":0_i64,
                                "next_scan_at_ms":chrono::Utc::now().timestamp_millis()+scan_interval_ms()},
                                "$unset":{"last_error":"","last_error_at_ms":""}},None).await;
                    }
                    Ok(false)=>{
                        // Release only if this exact generation still owns the child.
                        // A revoked provider or stolen lease makes this a harmless no-op.
                        let now=chrono::Utc::now().timestamp_millis();
                        let _=db.collection::<Document>("global_market_scanners").update_one(
                            doc!{"scanner_id":&id,"lease_owner":&owner,"generation":generation,"lifecycle":"RUNNING"},
                            doc!{"$set":{"lifecycle":"QUEUED","lease_owner":mongodb::bson::Bson::Null,
                                "worker_assignment":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
                                "next_scan_at_ms":now+2_000_i64}},None).await;
                    }
                    Err(error)=>{
                        tracing::warn!(%error,scanner_id=%id,"global child scan failed");
                        let failed_attempt=child.get_i64("failure_count").unwrap_or(0).saturating_add(1);
                        let retry_at=chrono::Utc::now().timestamp_millis()
                            .saturating_add(child_failure_retry_delay_ms(failed_attempt));
                        let _=db.collection::<Document>("global_market_scanners").update_one(
                            doc!{"scanner_id":&id,"lease_owner":&owner,"generation":generation,"lifecycle":"RUNNING"},
                            doc!{"$set":{"lifecycle":"QUEUED","lease_owner":mongodb::bson::Bson::Null,
                                "worker_assignment":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
                                "last_error":error.to_string(),"last_error_at_ms":chrono::Utc::now().timestamp_millis(),
                                "next_scan_at_ms":retry_at},
                                "$inc":{"failure_count":1_i64}},None).await;
                    }
                }
            }
            Ok(None)=>tokio::time::sleep(Duration::from_millis(750)).await,
            Err(error)=>{tracing::warn!(%error,worker_id=%owner,"global scanner claim failed");tokio::time::sleep(Duration::from_secs(2)).await;}
        }
    }
}

async fn run_child_workers(db:Database,state:crate::AppState) {
    for slot in 0..global_concurrency() {
        let worker_db=db.clone();
        let owner=format!("qoin-global-{}-{slot}",std::process::id());
        tokio::spawn(child_worker(worker_db,state.clone(),owner));
    }
}


/// Materialize owner/account-scoped children for every instrument returned by a
/// broker account that the user explicitly selected for market_data. These children
/// are processed by the existing bounded account quote worker, never by the public
/// feed worker and never with another user's credentials.
pub(crate) async fn reconcile_account_instrument_children(
    db: &Database,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instruments: &[String],
) -> Result<usize, String> {
    if owner_uid.trim().is_empty() || broker_id.trim().is_empty() || account_id.trim().is_empty() {
        return Err("account scanner identity is incomplete".to_owned());
    }
    ensure_indexes(db).await.map_err(|error|error.to_string())?;
    let owner=owner_uid.trim();
    let broker=broker_id.trim().to_ascii_lowercase();
    let account=account_id.trim();
    let now=chrono::Utc::now().timestamp_millis();
    let manager_dedupe=format!("account|{owner}|{broker}|{account}|{CONFIG_VERSION}");
    let manager_id=format!("account-manager-{}",hex::encode(sha2::Sha256::digest(manager_dedupe.as_bytes())));
    let scanners=db.collection::<Document>("global_market_scanners");
    let root_dedupe=format!("root|{ROOT_ID}|{CONFIG_VERSION}");
    scanners.update_one(doc!{"scanner_id":ROOT_ID},doc!{
        "$set":{"dedupe_key":&root_dedupe,"lifecycle":"RUNNING","desired_state":"running"},
        "$setOnInsert":{
            "scanner_id":ROOT_ID,"parent_scanner_id":mongodb::bson::Bson::Null,
            "node_type":"global_supervisor","market_category":"all",
            "created_at_ms":now,"config_version":CONFIG_VERSION
        }
    },UpdateOptions::builder().upsert(true).build()).await.map_err(|error|error.to_string())?;
    scanners.update_one(doc!{"scanner_id":&manager_id},doc!{
        "$set":{"lifecycle":"RUNNING","desired_state":"running","last_reconciled_at_ms":now},
        "$setOnInsert":{
            "scanner_id":&manager_id,"dedupe_key":&manager_dedupe,
            "parent_scanner_id":ROOT_ID,"node_type":"account_market_manager",
            "market_category":"account","owner_uid":owner,"provider_id":&broker,
            "broker_id":&broker,"account_id":account,"created_at_ms":now,
            "config_version":CONFIG_VERSION
        }
    },UpdateOptions::builder().upsert(true).build()).await.map_err(|error|error.to_string())?;

    // Recover account children whose bounded quote task died before recording
    // its result. The old worker is fenced by its expired lease owner.
    scanners.update_many(doc!{"parent_scanner_id":&manager_id,
        "node_type":"account_instrument_scanner","desired_state":"running",
        "lifecycle":{"$in":["RUNNING","LEASED"]},"lease_expires_at_ms":{"$lte":now}},
        doc!{"$set":{"lifecycle":"QUEUED","lease_owner":mongodb::bson::Bson::Null,
            "worker_assignment":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
            "next_scan_at_ms":now,"recovery_reason":"account_child_lease_expired"}},None)
        .await.map_err(|error|error.to_string())?;

    let mut normalized=Vec::new();
    let mut unique=std::collections::HashSet::new();
    for instrument in instruments {
        let symbol=instrument.trim();
        if symbol.is_empty() || symbol.len()>128 || symbol.chars().any(char::is_control)
            || !unique.insert(symbol.to_ascii_uppercase()) { continue; }
        normalized.push(symbol.to_owned());
    }
    let mut created=0usize;
    for symbol in &normalized {
        let dedupe=format!("account|{owner}|{broker}|{account}|{symbol}|{CONFIG_VERSION}");
        let child_id=format!("account-child-{}",hex::encode(sha2::Sha256::digest(dedupe.as_bytes())));
        let result=scanners.update_one(doc!{"dedupe_key":&dedupe},doc!{
            "$set":{
                "parent_scanner_id":&manager_id,"owner_uid":owner,"provider_id":&broker,
                "broker_id":&broker,"account_id":account,"native_symbol":symbol,
                "desired_state":"running","catalogue_seen_at_ms":now
            },
            "$setOnInsert":{
                "scanner_id":&child_id,"dedupe_key":&dedupe,
                "node_type":"account_instrument_scanner","market_category":"account",
                "instrument_id":format!("{broker}:{symbol}"),"lifecycle":"QUEUED",
                "worker_assignment":mongodb::bson::Bson::Null,
                "lease_owner":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
                "heartbeat_at_ms":0_i64,"generation":0_i64,"scan_count":0_i64,
                "failure_count":0_i64,"created_at_ms":now,"config_version":CONFIG_VERSION
            }
        },UpdateOptions::builder().upsert(true).build()).await.map_err(|error|error.to_string())?;
        if result.upserted_id.is_some(){created+=1;}
        scanners.update_one(doc!{"dedupe_key":&dedupe,"node_type":"account_instrument_scanner",
            "lifecycle":{"$in":REACTIVATABLE_CHILD_LIFECYCLES.to_vec()}},
            doc!{"$set":{"lifecycle":"QUEUED","desired_state":"running","next_scan_at_ms":now,
                "lease_owner":mongodb::bson::Bson::Null,"worker_assignment":mongodb::bson::Bson::Null,
                "lease_expires_at_ms":0_i64,"stopped_reason":mongodb::bson::Bson::Null}},None)
            .await.map_err(|error|error.to_string())?;
    }

    let stale_filter=if normalized.is_empty() {
        doc!{"parent_scanner_id":&manager_id,"node_type":"account_instrument_scanner","desired_state":"running"}
    } else {
        doc!{"parent_scanner_id":&manager_id,"node_type":"account_instrument_scanner",
            "desired_state":"running","native_symbol":{"$nin":normalized.clone()}}
    };
    scanners.update_many(stale_filter,doc!{"$set":{
        "desired_state":"stopped","lifecycle":"STOPPED",
        "stopped_reason":"instrument_not_in_current_account_catalogue",
        "lease_owner":mongodb::bson::Bson::Null,"worker_assignment":mongodb::bson::Bson::Null,
        "lease_expires_at_ms":0_i64
    }},None).await.map_err(|error|error.to_string())?;
    Ok(created)
}

/// Atomically claim one owner/account-scoped instrument child. The account
/// worker already bounds concurrency; this lease prevents two scanner paths from
/// processing the same account instrument concurrently.
pub(crate) async fn claim_account_instrument_scanner_child(
    db: &Database,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument: &str,
    worker_id: &str,
) -> Result<bool, String> {
    let owner=owner_uid.trim();
    let broker=broker_id.trim().to_ascii_lowercase();
    let account=account_id.trim();
    let symbol=instrument.trim();
    if owner.is_empty() || broker.is_empty() || account.is_empty() || symbol.is_empty()
        || worker_id.trim().is_empty() {
        return Ok(false);
    }
    let dedupe=format!("account|{owner}|{broker}|{account}|{symbol}|{CONFIG_VERSION}");
    let now=chrono::Utc::now().timestamp_millis();
    let result=db.collection::<Document>("global_market_scanners").update_one(
        doc!{"dedupe_key":&dedupe,"node_type":"account_instrument_scanner",
            "owner_uid":owner,"broker_id":&broker,"account_id":account,"desired_state":"running",
            "$and":[
                {"$or":[
                    {"lifecycle":"QUEUED"},
                    {"lifecycle":"RUNNING","lease_expires_at_ms":{"$lte":now}},
                    {"lifecycle":"LEASED","lease_expires_at_ms":{"$lte":now}}
                ]},
                {"$or":[
                    {"next_scan_at_ms":{"$lte":now}},
                    {"next_scan_at_ms":{"$exists":false}}
                ]}
            ]},
        doc!{"$set":{
            "lifecycle":"RUNNING","lease_owner":worker_id,"worker_assignment":worker_id,
            "heartbeat_at_ms":now,"lease_expires_at_ms":now+60_000_i64
        },"$inc":{"generation":1_i64}},None
    ).await.map_err(|error|error.to_string())?;
    Ok(result.modified_count==1)
}

/// Revalidate the exact child lease after provider IO and before persisting a
/// quote into shared engine state. Revocation or lease replacement fails closed.
pub(crate) async fn account_instrument_child_lease_is_owned(
    db: &Database,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument: &str,
    worker_id: &str,
) -> Result<bool, String> {
    let owner=owner_uid.trim();
    let broker=broker_id.trim().to_ascii_lowercase();
    let account=account_id.trim();
    let symbol=instrument.trim();
    let dedupe=format!("account|{owner}|{broker}|{account}|{symbol}|{CONFIG_VERSION}");
    let now=chrono::Utc::now().timestamp_millis();
    let owned=db.collection::<Document>("global_market_scanners").find_one(
        doc!{"dedupe_key":dedupe,"node_type":"account_instrument_scanner",
            "owner_uid":owner,"broker_id":&broker,"account_id":account,
            "desired_state":"running","lifecycle":"RUNNING","lease_owner":worker_id,
            "lease_expires_at_ms":{"$gt":now}},None
    ).await.map_err(|error|error.to_string())?;
    Ok(owned.is_some())
}

fn account_child_retry_delay_ms(consecutive_failures:i64)->i64 {
    let exponent=consecutive_failures.saturating_sub(1).clamp(0,6) as u32;
    5_000_i64.saturating_mul(1_i64 << exponent).min(300_000)
}

/// Persist the result of the account worker's bounded per-instrument quote task.
pub(crate) async fn record_account_instrument_scan_result(
    db: &Database,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument: &str,
    worker_id: &str,
    fresh: bool,
) -> Result<(), String> {
    let owner=owner_uid.trim();
    let broker=broker_id.trim().to_ascii_lowercase();
    let account=account_id.trim();
    let symbol=instrument.trim();
    let dedupe=format!("account|{owner}|{broker}|{account}|{symbol}|{CONFIG_VERSION}");
    let now=chrono::Utc::now().timestamp_millis();
    // The worker owns this exact lease, so read its current failure streak before
    // scheduling the next attempt. A successful ingest clears the streak; repeated
    // misses back off without permanently starving an account instrument.
    let scanners=db.collection::<Document>("global_market_scanners");
    let current=scanners.find_one(doc!{"dedupe_key":&dedupe,"node_type":"account_instrument_scanner",
        "owner_uid":owner,"broker_id":&broker,"account_id":account,"desired_state":"running",
        "lifecycle":"RUNNING","lease_owner":worker_id,"lease_expires_at_ms":{"$gt":now}},None)
        .await.map_err(|error|error.to_string())?;
    let current=current.ok_or_else(||"account scanner child lease expired before result scheduling".to_owned())?;
    let failures=current.get_i64("failure_count").unwrap_or(0);
    let next_failures=if fresh {0} else {failures.saturating_add(1)};
    let retry_delay_ms=if fresh {25_000_i64} else {account_child_retry_delay_ms(next_failures)};
    let mut fields=doc!{
        "lifecycle":"QUEUED","lease_owner":mongodb::bson::Bson::Null,
        "worker_assignment":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64,
        "heartbeat_at_ms":now,"next_scan_at_ms":now+retry_delay_ms,
        "last_scan_at_ms":now,
        "last_scan_status":if fresh {"fresh_market_data_ingested"} else {"quote_unavailable_or_engine_rejected"},
        "market_data_fresh":fresh,"failure_count":next_failures
    };
    if fresh {
        fields.insert("last_successful_scan_ms",now);
        fields.insert("last_event_ts_ms",now);
    } else {
        fields.insert("last_error","account quote unavailable or engine rejected market data");
        fields.insert("last_error_at_ms",now);
    }
    let update=if fresh {
        doc!{"$set":fields,"$unset":{"last_error":"","last_error_at_ms":""},"$inc":{"scan_count":1_i64}}
    } else {
        doc!{"$set":fields,"$inc":{"scan_count":1_i64}}
    };
    // Re-read wall time immediately before the conditional write. Reusing the
    // pre-read timestamp here could let a slow database round trip persist after
    // the lease actually expired, weakening the fencing check.
    let persist_now=chrono::Utc::now().timestamp_millis();
    let result=scanners.update_one(
        doc!{"dedupe_key":dedupe,"node_type":"account_instrument_scanner",
            "owner_uid":owner,"broker_id":&broker,"account_id":account,"desired_state":"running",
            "lifecycle":"RUNNING","lease_owner":worker_id,"lease_expires_at_ms":{"$gt":persist_now}},
        update,None
    ).await.map_err(|error|error.to_string())?;
    if result.matched_count==0 {
        return Err("account scanner child disappeared or was revoked before result persistence".to_owned());
    }
    Ok(())
}

async fn scanner_count(db:&Database, filter:Document)->u64 {
    db.collection::<Document>("global_market_scanners").count_documents(filter,None).await.unwrap_or(0)
}

pub(crate) async fn global_scanner_status(
    axum::extract::State(state): axum::extract::State<crate::models::AppState>,
) -> axum::Json<serde_json::Value> {
    let db=&state.database;
    let now=chrono::Utc::now().timestamp_millis();
    let total=scanner_count(db,doc!{"node_type":"instrument_scanner","desired_state":"running",
        "lifecycle":{"$ne":"DELISTED"}}).await;
    let queued=scanner_count(db,doc!{"node_type":"instrument_scanner","desired_state":"running","lifecycle":"QUEUED"}).await;
    let running=scanner_count(db,doc!{"node_type":"instrument_scanner","desired_state":"running","lifecycle":"RUNNING"}).await;
    let failed=scanner_count(db,doc!{"node_type":"instrument_scanner","failure_count":{"$gt":0}}).await;
    let stale=scanner_count(db,doc!{"node_type":{"$in":["instrument_scanner","account_instrument_scanner"]},
        "$or":[
            {"lifecycle":"RUNNING","lease_expires_at_ms":{"$lte":now}},
            {"lifecycle":"LEASED","lease_expires_at_ms":{"$lte":now}}
        ]}).await;
    let managers=scanner_count(db,doc!{"node_type":"market_manager","desired_state":"running"}).await;
    let account_managers=scanner_count(db,doc!{"node_type":"account_market_manager","desired_state":"running"}).await;
    let account_total=scanner_count(db,doc!{"node_type":"account_instrument_scanner","desired_state":"running",
        "lifecycle":{"$ne":"DELISTED"}}).await;
    let account_running=scanner_count(db,doc!{"node_type":"account_instrument_scanner",
        "desired_state":"running","lifecycle":"RUNNING","lease_expires_at_ms":{"$gt":now}}).await;
    let account_queued=scanner_count(db,doc!{"node_type":"account_instrument_scanner",
        "desired_state":"running","lifecycle":"QUEUED"}).await;
    let account_retry_waiting=scanner_count(db,doc!{"node_type":"account_instrument_scanner",
        "desired_state":"running","failure_count":{"$gt":0},"next_scan_at_ms":{"$gt":now}}).await;
    let account_expired_leases=scanner_count(db,doc!{"node_type":"account_instrument_scanner",
        "desired_state":"running","lifecycle":{"$in":["RUNNING","LEASED"]},
        "lease_expires_at_ms":{"$lte":now}}).await;
    let freshness_cutoff=now.saturating_sub(max_market_event_age_ms());
    let account_fresh=scanner_count(db,doc!{"node_type":"account_instrument_scanner","desired_state":"running",
        "market_data_fresh":true,"last_successful_scan_ms":{"$gte":freshness_cutoff}}).await;
    let account_failed=scanner_count(db,doc!{"node_type":"account_instrument_scanner","failure_count":{"$gt":0}}).await;
    let account_stale=account_total.saturating_sub(account_fresh);
    let discovered=scanner_count(db,doc!{"node_type":"instrument_scanner","desired_state":"running",
        "last_event_ts_ms":{"$gt":0}}).await;
    let fresh=scanner_count(db,doc!{"node_type":"instrument_scanner","desired_state":"running",
        "market_data_fresh":true,"last_scan_at_ms":{"$gte":freshness_cutoff}}).await;
    let stale_or_invalid=scanner_count(db,doc!{"node_type":"instrument_scanner","desired_state":"running",
        "last_scan_status":"stale_or_invalid_market_data"}).await;
    let root=db.collection::<Document>("global_market_scanners")
        .find_one(doc!{"scanner_id":ROOT_ID},None).await.ok().flatten();
    let root_running=root.as_ref().and_then(|value|value.get_str("lifecycle").ok())==Some("RUNNING");
    let scanner_paper_instances = scanner_count(&state.database,
        doc! {"session_key":{"$regex":"^scanner:"},"active":true,"paused":{"$ne":true}}).await;
    let scanner_paper_paused = scanner_count(&state.database,
        doc! {"session_key":{"$regex":"^scanner:"},"active":true,"paused":true}).await;
    use futures_util::TryStreamExt;
    let mut instance_cursor = state.paper_sessions.find(
        doc! {"session_key":{"$regex":"^scanner:"},"active":true},
        Some(mongodb::options::FindOptions::builder()
            .projection(doc! {"session_key":1,"cycle_id":1,"active":1,"paused":1}).limit(100).build())
    ).await.ok();
    let mut paper_instances = Vec::new();
    if let Some(ref mut cursor) = instance_cursor {
        while let Ok(Some(document)) = cursor.try_next().await {
            let session_key = document.get_str("session_key").unwrap_or_default();
            let suffix = session_key.trim_start_matches("scanner:");
            let mut parts = suffix.splitn(2, ':');
            let venue = parts.next().unwrap_or_default();
            let symbol = parts.next().unwrap_or_default();
            paper_instances.push(serde_json::json!({
                "venue":venue,"symbol":symbol,
                "cycle_id":document.get_str("cycle_id").unwrap_or_default(),
                "active":document.get_bool("active").unwrap_or(false),
                "paused":document.get_bool("paused").unwrap_or(false),
                "owner":"global_scanner"
            }));
        }
    }
    axum::Json(serde_json::json!({
        "service":"qoin-global-market-scanner",
        "root_id":ROOT_ID,
        "status":if root_running && managers==4 {"running"} else {"initializing"},
        "managers":managers,"account_managers":account_managers,
        "workers_configured":global_concurrency(),
        "lease_ms":lease_ms(),"scan_interval_ms":scan_interval_ms(),"instruments_registered":total,
        "account_instruments_registered":account_total,
        "account_instruments_queued":account_queued,
        "account_instruments_running":account_running,
        "account_instruments_retry_waiting":account_retry_waiting,
        "account_instruments_expired_leases":account_expired_leases,
        "queued":queued,"running":running,"with_failures":failed,
        "account_instruments_fresh":account_fresh,"account_instruments_stale":account_stale,
        "account_instruments_with_failures":account_failed,
        "expired_leases":stale,"with_any_historical_market_data":discovered,
        "with_fresh_market_data":fresh,"with_stale_or_invalid_market_data":stale_or_invalid,
        "market_event_freshness_limit_ms":max_market_event_age_ms(),
        "coverage_ratio":if total>0 {fresh as f64/total as f64} else {0.0},
        "account_coverage_ratio":if account_total>0 {account_fresh as f64/account_total as f64} else {0.0},
        "scanner_paper_instances_active":scanner_paper_instances,
        "scanner_paper_instances_paused":scanner_paper_paused,
        "scanner_paper_instances":paper_instances,
        "observed_at_ms":chrono::Utc::now().timestamp_millis()
    }))
}

async fn refresh_public_catalogues(db: &Database) {
    for (provider, result) in crate::scanner_catalogue::discover_public_catalogues(db).await {
        match result {
            Ok(count) => tracing::info!(provider=%provider, instruments=count, "provider-native catalogue refreshed"),
            Err(error) => tracing::warn!(provider=%provider, %error, "provider-native catalogue refresh unavailable"),
        }
    }
}

/// Starts the global supervisor. Catalogue polling and child birth are deliberately
/// separate loops: every newly persisted canonical instrument is materialized into
/// a child within the short reconciliation interval, without waiting for the next
/// provider catalogue refresh. Discovery remains durable and client-independent.
pub(crate) fn start(state: crate::AppState) {
    tokio::spawn(async move {
        let db=state.database.clone();
        loop {
            let scanner_indexes = ensure_indexes(&db).await;
            let instrument_pipeline_indexes = crate::instrument_pipeline::ensure_indexes(&db).await;
            match (scanner_indexes, instrument_pipeline_indexes) {
                (Ok(()), Ok(())) => break,
                (scanner_error, pipeline_error) => {
                    tracing::error!(
                        scanner_error=?scanner_error.err(),
                        instrument_pipeline_error=?pipeline_error.err(),
                        "scanner or instrument-pipeline indexes unavailable; retrying"
                    );
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
        run_child_workers(db.clone(),state.clone()).await;

        let discovery_interval = env::var("QOIN_GLOBAL_SCANNER_DISCOVERY_INTERVAL_SECS").ok()
            .and_then(|v|v.parse::<u64>().ok()).unwrap_or(60).clamp(5,3600);
        let reconcile_interval_ms = env::var("QOIN_GLOBAL_SCANNER_RECONCILE_INTERVAL_MS").ok()
            .and_then(|v|v.parse::<u64>().ok()).unwrap_or(2_000).clamp(250,30_000);

        // Populate the catalogue before the first hierarchy pass so existing
        // instruments receive child scanners during startup.
        refresh_public_catalogues(&db).await;
        match reconcile_universe(&db).await {
            Ok((seen,created)) => tracing::info!(seen,created,worker_capacity=global_concurrency(),
                lease_ms=lease_ms(),"initial global scanner hierarchy reconciled"),
            Err(error)=>tracing::warn!(%error,"initial global scanner universe reconciliation failed"),
        }

        let discovery_db=db.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(discovery_interval)).await;
                refresh_public_catalogues(&discovery_db).await;
            }
        });

        // Reconcile frequently so instruments inserted by any validated provider
        // adapter are born into the hierarchy promptly, not only at catalogue poll.
        loop {
            match reconcile_universe(&db).await {
                Ok((seen,created)) => {
                    if created>0 {
                        tracing::info!(seen,created,worker_capacity=global_concurrency(),
                            "new instrument child scanners born");
                    }
                }
                Err(error)=>tracing::warn!(%error,"global scanner universe reconciliation failed"),
            }
            tokio::time::sleep(Duration::from_millis(reconcile_interval_ms)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_child_retry_delay_is_bounded_and_resets_after_success() {
        assert_eq!(account_child_retry_delay_ms(1),5_000);
        assert_eq!(account_child_retry_delay_ms(2),10_000);
        assert_eq!(account_child_retry_delay_ms(3),20_000);
        assert_eq!(account_child_retry_delay_ms(100),300_000);
    }
    #[test] fn global_scanner_never_uses_deployment_credentials_for_user_brokers() {
        assert!(global_scanner_uses_public_feed("binance_spot"));
        assert!(global_scanner_uses_public_feed("binance_usdm"));
        assert!(global_scanner_uses_public_feed("binance_coinm"));
        assert!(global_scanner_uses_public_feed("binance_options"));
        for provider in ["oanda", "alpaca", "exness", "ig", "ctrader"] {
            assert!(!global_scanner_uses_public_feed(provider), "{provider} must use owner-scoped credentials");
        }
    }
    #[test]
    fn options_children_follow_an_explicitly_selected_binance_market_data_account() {
        let selected=std::collections::HashSet::from(["binance_usdm".to_owned()]);
        let providers=global_public_provider_ids(&selected);
        assert!(providers.contains("binance_usdm"));
        assert!(providers.contains("binance_options"));
        let no_binance=global_public_provider_ids(&std::collections::HashSet::from(["alpaca".to_owned()]));
        assert!(no_binance.is_empty());
    }

    #[test]
    fn public_trade_adapter_rejects_stale_future_and_malformed_provider_data() {
        let now = 1_000_000_i64;
        let valid = serde_json::json!({
            "id": 42,
            "price": "100.5",
            "qty": "0.25",
            "time": now - 100,
            "isBuyerMaker": false
        });
        let event = parse_binance_public_trade("binance_spot", "binance_spot", "BTCUSDT", &valid, now)
            .expect("valid provider trade should become a canonical market event");
        assert_eq!(event.event_id, "global_scan_00_trade:binance_spot:BTCUSDT:42");
        assert_eq!(event.event_type, "trade");
        assert_eq!(event.price, Some(100.5));
        assert_eq!(event.size, Some(0.25));
        assert_eq!(event.side.as_deref(), Some("buy"));
        let maker = serde_json::json!({
            "id": "43", "price": "100.5", "qty": "0.25",
            "time": now - 100, "isBuyerMaker": true
        });
        assert_eq!(
            parse_binance_public_trade("binance_usdm", "binance_usdm", "BTCUSDT", &maker, now)
                .and_then(|event| event.side),
            Some("sell".to_owned())
        );
        let mut stale = valid.clone();
        stale["time"] = serde_json::json!(now - max_market_event_age_ms() - 1);
        assert!(parse_binance_public_trade("binance_spot", "binance_spot", "BTCUSDT", &stale, now).is_none());
        let mut future = valid.clone();
        future["time"] = serde_json::json!(now + 1);
        assert!(parse_binance_public_trade("binance_spot", "binance_spot", "BTCUSDT", &future, now).is_none());
        let mut invalid_price = valid.clone();
        invalid_price["price"] = serde_json::json!("NaN");
        assert!(parse_binance_public_trade("binance_spot", "binance_spot", "BTCUSDT", &invalid_price, now).is_none());
        assert!(parse_binance_public_trade("oanda", "oanda", "EUR_USD", &valid, now).is_none());
    }

    #[test]
    fn incomplete_option_definitions_cannot_birth_or_keep_running_scanner_children() {
        let incomplete=doc!{
            "market_class":"options",
            "adaptive_mechanics_status":"option_contract_terms_incomplete_not_engine_ready"
        };
        let canonical=doc!{
            "market_class":"option",
            "adaptive_mechanics_status":"canonical_option_terms_validated_quote_pipeline_pending"
        };
        let other_provider=doc!{"provider_id":"alpaca"};
        let unknown_option_state=doc!{
            "market_class":"option","adaptive_mechanics_status":"unrecognized_state"
        };
        assert!(!canonical_definition_is_scanner_eligible(&incomplete));
        assert!(canonical_definition_is_scanner_eligible(&canonical));
        assert!(canonical_definition_is_scanner_eligible(&other_provider));
        assert!(!canonical_definition_is_scanner_eligible(&unknown_option_state));
    }

    #[test]
    fn child_birth_identity_is_stable_and_provider_scoped() {
        let first=child_scanner_identity("BINANCE_SPOT","binance_spot:BTCUSDT").unwrap();
        let repeated=child_scanner_identity("binance_spot","binance_spot:BTCUSDT").unwrap();
        let other_provider=child_scanner_identity("binance_usdm","binance_usdm:BTCUSDT").unwrap();
        assert_eq!(first,repeated);
        assert_ne!(first.0,other_provider.0);
        assert_ne!(first.1,other_provider.1);
        assert!(child_scanner_identity(" ","BTCUSDT").is_none());
        assert!(child_scanner_identity("binance_spot"," ").is_none());
    }

    #[test]
    fn stopped_and_delisted_children_can_be_reborn_but_active_leases_are_not_reset() {
        assert!(REACTIVATABLE_CHILD_LIFECYCLES.contains(&"STOPPED"));
        assert!(REACTIVATABLE_CHILD_LIFECYCLES.contains(&"DELISTED"));
        assert!(!REACTIVATABLE_CHILD_LIFECYCLES.contains(&"RUNNING"));
        assert!(!REACTIVATABLE_CHILD_LIFECYCLES.contains(&"QUEUED"));
    }

    #[test]
    fn child_failure_backoff_grows_exponentially_and_is_bounded() {
        assert_eq!(child_failure_retry_delay_ms(0),2_000);
        assert_eq!(child_failure_retry_delay_ms(1),2_000);
        assert_eq!(child_failure_retry_delay_ms(2),4_000);
        assert_eq!(child_failure_retry_delay_ms(3),8_000);
        assert_eq!(child_failure_retry_delay_ms(4),16_000);
        assert_eq!(child_failure_retry_delay_ms(5),32_000);
        assert_eq!(child_failure_retry_delay_ms(6),60_000);
        assert_eq!(child_failure_retry_delay_ms(100),60_000);
    }

    #[test]
    fn child_scanner_consumes_only_a_valid_timestamped_price_from_shared_stream_state() {
        let snapshot=crate::models::SymbolState {
            last_event_id:Some("trade-1".into()),
            last_price_ts_ms:Some(10_000),
            last_event_ts_ms:Some(11_000),
            last_price:Some(125.5),
            ..Default::default()
        };
        assert_eq!(
            stream_observation_from_snapshot("binance_usdm","BTCUSDT",&snapshot),
            Some(("trade-1".into(),10_000,Some(125.5)))
        );
        let no_price=crate::models::SymbolState { last_price:None, ..snapshot.clone() };
        assert!(stream_observation_from_snapshot("binance_usdm","BTCUSDT",&no_price).is_none());
        let no_timestamp=crate::models::SymbolState { last_price_ts_ms:None,last_event_ts_ms:None,..snapshot.clone() };
        assert!(stream_observation_from_snapshot("binance_usdm","BTCUSDT",&no_timestamp).is_none());
        let zero_price_timestamp=crate::models::SymbolState {
            last_price_ts_ms:Some(0),last_event_ts_ms:Some(12_000),
            last_price:Some(126.0),last_event_id:Some("event-fallback".into()),
            ..Default::default()
        };
        assert_eq!(
            stream_observation_from_snapshot("binance_usdm","BTCUSDT",&zero_price_timestamp),
            Some(("event-fallback".into(),12_000,Some(126.0)))
        );
    }

    #[test] fn classifies_all_required_manager_families() {
        for value in ["forex","FX"] { assert_eq!(MarketManager::from_definition(&doc!{"market_class":value}),MarketManager::Forex); }
        for value in ["equity","stock","etf"] { assert_eq!(MarketManager::from_definition(&doc!{"market_class":value}),MarketManager::Stocks); }
        for value in ["future","option","derivative","perpetual_swap"] { assert_eq!(MarketManager::from_definition(&doc!{"market_class":value}),MarketManager::Derivatives); }
        assert_eq!(MarketManager::from_definition(&doc!{"market_class":"commodity"}),MarketManager::Other);
    }
    #[test] fn concurrency_is_bounded_and_never_zero() {
        assert!((1..=512).contains(&global_concurrency()));
    }
    #[test] fn scanner_coverage_rejects_stale_future_and_invalid_prices() {
        let now=1_000_000_i64;
        assert!(market_event_freshness(now-1_000,Some(12.5),now,30_000).0);
        assert!(!market_event_freshness(now-31_000,Some(12.5),now,30_000).0);
        assert!(!market_event_freshness(now+10_000,Some(12.5),now,30_000).0);
        assert!(!market_event_freshness(now,Some(f64::NAN),now,30_000).0);
        assert!(!market_event_freshness(now,Some(0.0),now,30_000).0);
        assert!(!market_event_freshness(0,Some(12.5),now,30_000).0);
    }
}
