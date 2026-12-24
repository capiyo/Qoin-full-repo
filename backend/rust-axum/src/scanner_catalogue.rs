//! Public, provider-native catalogue discovery for global market scanning.
//! Only endpoints implemented and documented by the provider adapters are enabled.
//! Account-only providers are deliberately not guessed or marked as covered.
use mongodb::{bson::{doc, Document}, Database};
use serde::Deserialize;
use rust_decimal::Decimal;
use std::{collections::{HashMap, HashSet}, str::FromStr, sync::{Arc, OnceLock}, time::Duration};
use tokio::sync::{Mutex, Semaphore};

#[derive(Debug, Deserialize)]
struct BinanceExchangeInfo {
    symbols: Vec<BinanceSymbol>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceSymbol {
    symbol: String,
    status: String,
    base_asset: String,
    quote_asset: String,
    #[serde(default)]
    contract_type: Option<String>,
    #[serde(default)]
    onboard_date: Option<i64>,
    #[serde(default)]
    delivery_date: Option<i64>,
    #[serde(default)]
    margin_asset: Option<String>,
    #[serde(default)]
    funding_interval_hours: Option<i64>,
    #[serde(default)]
    contract_size: Option<serde_json::Value>,
    #[serde(default)]
    filters: Vec<BinanceFilter>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinanceFilter {
    filter_type: String,
    #[serde(default)]
    tick_size: Option<String>,
    #[serde(default)]
    step_size: Option<String>,
}

#[derive(Clone)]
struct ProviderGate {
    semaphore: Arc<Semaphore>,
    state: Arc<Mutex<CircuitState>>,
}
#[derive(Default)]
struct CircuitState { failures: u32, open_until_ms: i64, last_request_ms: i64 }
fn gates() -> &'static HashMap<&'static str, ProviderGate> {
    static GATES: OnceLock<HashMap<&'static str, ProviderGate>> = OnceLock::new();
    GATES.get_or_init(|| ["binance_spot", "binance_usdm", "binance_coinm", "binance_options", "alpaca_stocks", "oanda_forex"].into_iter()
        .map(|id| (id, ProviderGate { semaphore: Arc::new(Semaphore::new(1)), state: Arc::new(Mutex::new(CircuitState::default())) }))
        .collect())
}

// Shared MongoDB lease for providers whose catalogue requests must be paced across
// every Qoin API replica. Expired leases are reclaimable; completion is fenced by owner.
fn shared_provider_gate_initial_state() -> Document {
    doc! {
        "failure_count": 0_i64,
        "circuit_open_until_ms": 0_i64,
        "next_allowed_at_ms": 0_i64,
        "lease_owner": mongodb::bson::Bson::Null,
        "lease_expires_at_ms": 0_i64,
    }
}

fn shared_provider_gate_failure_update(previous_failures:i64,now:i64,error:&str)->Document {
    let failures=previous_failures.saturating_add(1);
    let circuit_open=failures>=5;
    doc!{"$set":{
        "failure_count":if circuit_open {0_i64} else {failures},
        "circuit_open_until_ms":if circuit_open {now+60_000_i64} else {0_i64},
        "last_error":error,
        "last_error_at_ms":now,
        "lease_owner":mongodb::bson::Bson::Null,
        "lease_expires_at_ms":0_i64,
    }}
}

async fn acquire_shared_provider_gate(db:&Database,provider:&str,interval_ms:i64)->Result<String,String>{
    let now=chrono::Utc::now().timestamp_millis();
    let owner=format!("{}:{}:{}",std::process::id(),now,rand::random::<u64>());
    let gates=db.collection::<Document>("global_provider_catalogue_gates");
    let result=gates.find_one_and_update(
        doc!{"_id":provider,"circuit_open_until_ms":{"$lte":now},
            "next_allowed_at_ms":{"$lte":now},
            "$or":[{"lease_expires_at_ms":{"$lte":now}},{"lease_owner":mongodb::bson::Bson::Null},{"lease_owner":{"$exists":false}}]},
        doc!{"$set":{"provider_id":provider,"lease_owner":&owner,
            "lease_expires_at_ms":now+30_000_i64,"next_allowed_at_ms":now+interval_ms},
            "$setOnInsert":shared_provider_gate_initial_state()},
        mongodb::options::FindOneAndUpdateOptions::builder().upsert(true)
            .return_document(mongodb::options::ReturnDocument::After).build()
    ).await;
    match result {
        Ok(Some(_))=>Ok(owner),
        Ok(None)=>Err("distributed_provider_gate_not_acquired".to_owned()),
        Err(error) if error.to_string().contains("E11000") || error.to_string().contains("duplicate key")=>
            Err("distributed_provider_gate_busy_or_circuit_open".to_owned()),
        Err(error)=>Err(format!("distributed_provider_gate_error: {error}")),
    }
}
async fn finish_shared_provider_gate(db:&Database,provider:&str,owner:&str,result:Result<(),String>){
    let gates=db.collection::<Document>("global_provider_catalogue_gates");
    match result {
        Ok(())=>{
            let _=gates.update_one(doc!{"_id":provider,"lease_owner":owner},
                doc!{"$set":{"failure_count":0_i64,"circuit_open_until_ms":0_i64,
                    "last_success_at_ms":chrono::Utc::now().timestamp_millis(),
                    "lease_owner":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64},
                    "$unset":{"last_error":""}},None).await;
        }
        Err(error)=>{
            // Read the counter while this worker still owns the lease, then commit
            // the failure count, circuit state and lease release in one fenced write.
            let previous_failures=gates.find_one(doc!{"_id":provider,"lease_owner":owner},None).await
                .ok().flatten().and_then(|state|state.get_i64("failure_count").ok()).unwrap_or(0);
            let update=shared_provider_gate_failure_update(
                previous_failures,chrono::Utc::now().timestamp_millis(),&error);
            let _=gates.update_one(doc!{"_id":provider,"lease_owner":owner},update,None).await;
        }
    }
}

/// Serialize provider quote traffic within this API process and apply a small
/// provider-specific request spacing. Catalogue refreshes share the same gate.
pub(crate) async fn acquire_quote_permit(
    db:&Database,provider:&str,
)->Result<tokio::sync::OwnedSemaphorePermit,String>{
    let gate_id=match provider{
        "alpaca"=>"alpaca_stocks","oanda"=>"oanda_forex",other=>other,
    };
    let gate=gates().get(gate_id).ok_or_else(||format!("provider quote gate is not registered: {provider}"))?;
    let permit=gate.semaphore.clone().acquire_owned().await.map_err(|error|error.to_string())?;
    let interval_ms=match gate_id{
        "binance_spot"|"binance_usdm"|"binance_coinm"=>250_i64,
        "alpaca_stocks"=>600_i64,
        "oanda_forex"=>200_i64,
        _=>500_i64,
    };
    let wait_ms={
        let mut state=gate.state.lock().await;
        let now=chrono::Utc::now().timestamp_millis();
        let wait=interval_ms.saturating_sub(now.saturating_sub(state.last_request_ms));
        state.last_request_ms=now.saturating_add(wait);
        wait
    };
    if wait_ms>0{tokio::time::sleep(Duration::from_millis(wait_ms as u64)).await;}
    // A MongoDB schedule extends the pacing guarantee across independent API replicas.
    let distributed=db.collection::<Document>("global_provider_quote_gates");
    let deadline=chrono::Utc::now().timestamp_millis().saturating_add(10_000);
    loop {
        let now=chrono::Utc::now().timestamp_millis();
        if now>deadline{return Err(format!("distributed quote gate timed out for {provider}"));}
        let result=distributed.find_one_and_update(
            doc!{"_id":gate_id,"next_allowed_at_ms":{"$lte":now}},
            doc!{"$set":{"provider_id":gate_id,"last_request_at_ms":now,
                "next_allowed_at_ms":now+interval_ms}},
            mongodb::options::FindOneAndUpdateOptions::builder().upsert(true)
                .return_document(mongodb::options::ReturnDocument::After).build()
        ).await;
        match result {
            Ok(Some(_))=>return Ok(permit),
            Ok(None)=>tokio::time::sleep(Duration::from_millis(50)).await,
            Err(error) if error.to_string().contains("E11000") || error.to_string().contains("duplicate key")=>
                tokio::time::sleep(Duration::from_millis(50)).await,
            Err(error)=>return Err(format!("distributed quote gate failed: {error}")),
        }
    }
}

fn endpoint(provider: &str) -> Option<&'static str> {
    match provider {
        "binance_spot" => Some("https://api.binance.com/api/v3/exchangeInfo"),
        "binance_usdm" => Some("https://fapi.binance.com/fapi/v1/exchangeInfo"),
        "binance_coinm" => Some("https://dapi.binance.com/dapi/v1/exchangeInfo"),
        _ => None,
    }
}
fn parse_increment(filters: &[BinanceFilter], filter_type: &str, field: bool) -> Option<f64> {
    filters.iter().find(|f| f.filter_type == filter_type)
        .and_then(|f| if field { f.tick_size.as_deref() } else { f.step_size.as_deref() })
        .and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0)
}
async fn discover_one(db: &Database, provider: &'static str, client: &reqwest::Client) -> Result<usize, String> {
    let gate = gates().get(provider).expect("registered provider gate");
    let now = chrono::Utc::now().timestamp_millis();
    {
        let state = gate.state.lock().await;
        if state.open_until_ms > now { return Err(format!("local_circuit_open_until_ms={}", state.open_until_ms)); }
    }
    // Cross-process provider gate. A unique provider document serializes requests
    // across all Qoin API instances and stores the shared circuit-breaker state.
    let distributed = db.collection::<Document>("global_provider_catalogue_gates");
    let gate_id = provider.to_owned();
    let owner = format!("{}:{}", std::process::id(), now);
    let interval_ms = 1_100_i64;
    let lease = distributed.find_one_and_update(
        doc!{"_id":&gate_id,"circuit_open_until_ms":{"$lte":now},
            "next_allowed_at_ms":{"$lte":now},
            "$or":[{"lease_expires_at_ms":{"$lte":now}},{"lease_owner":&owner}]},
        doc!{"$set":{"lease_owner":&owner,"lease_expires_at_ms":now+30_000_i64,
            "next_allowed_at_ms":now+interval_ms},"$setOnInsert":{"provider_id":provider,
            "failure_count":0_i64,"circuit_open_until_ms":0_i64}},
        mongodb::options::FindOneAndUpdateOptions::builder().upsert(true)
            .return_document(mongodb::options::ReturnDocument::After).build()
    ).await;
    if let Err(error) = lease {
        if error.to_string().contains("E11000") || error.to_string().contains("duplicate key") {
            return Err("distributed_provider_gate_busy_or_circuit_open".to_owned());
        }
        return Err(format!("distributed_provider_gate_error: {error}"));
    }
    let _permit = gate.semaphore.acquire().await.map_err(|e| e.to_string())?;
    let min_interval_ms = match provider { "binance_spot" => 1_100_i64, "binance_usdm" => 1_100_i64, "binance_coinm" => 1_100_i64, _ => 5_000_i64 };
    let wait_ms = { let mut state = gate.state.lock().await; let current = chrono::Utc::now().timestamp_millis(); let wait = min_interval_ms.saturating_sub(current.saturating_sub(state.last_request_ms)); state.last_request_ms = current.saturating_add(wait); wait };
    if wait_ms > 0 { tokio::time::sleep(Duration::from_millis(wait_ms as u64)).await; }
    let url = endpoint(provider).ok_or_else(|| "provider has no public catalogue adapter".to_owned())?;
    let result = async {
        let response = client.get(url).timeout(Duration::from_secs(15)).send().await.map_err(|e| e.to_string())?;
        if !response.status().is_success() { return Err(format!("HTTP {}", response.status())); }
        response.json::<BinanceExchangeInfo>().await.map_err(|e| e.to_string())
    }.await;
    let catalogue = match result {
        Ok(value) => {
            let mut state = gate.state.lock().await;
            state.failures = 0;
            state.open_until_ms = 0;
            let _ = db.collection::<Document>("global_provider_catalogue_gates").update_one(
                doc!{"_id":provider,"lease_owner":&owner},
                doc!{"$set":{"failure_count":0_i64,"circuit_open_until_ms":0_i64,
                    "last_success_at_ms":now,"lease_owner":mongodb::bson::Bson::Null,
                    "lease_expires_at_ms":0_i64}},None).await;
            value
        }
        Err(error) => {
            let mut state = gate.state.lock().await;
            state.failures = state.failures.saturating_add(1);
            if state.failures >= 5 {
                state.open_until_ms = now.saturating_add(60_000);
                state.failures = 0;
            }
            let gate_doc = db.collection::<Document>("global_provider_catalogue_gates");
            let persisted = gate_doc.find_one(doc!{"_id":provider,"lease_owner":&owner},None).await.ok().flatten();
            let failures = persisted.as_ref().and_then(|d|d.get_i64("failure_count").ok()).unwrap_or(0)+1;
            let open_until = if failures >= 5 { now.saturating_add(60_000) } else { 0 };
            let _ = gate_doc.update_one(doc!{"_id":provider,"lease_owner":&owner},
                doc!{"$set":{"failure_count":if failures>=5 {0_i64} else {failures},
                    "circuit_open_until_ms":open_until,"last_error":&error,
                    "lease_owner":mongodb::bson::Bson::Null,"lease_expires_at_ms":0_i64}},None).await;
            return Err(error);
        }
    };
    if catalogue.symbols.is_empty() { return Err("provider catalogue returned zero symbols; refusing destructive reconciliation".to_owned()); }
    let collection = db.collection::<Document>("market_instrument_definitions");
    let generation = chrono::Utc::now().timestamp_millis();
    let mut count = 0usize;
    for item in catalogue.symbols.into_iter().filter(|s| s.status == "TRADING") {
        let onboard_date_bson = item.onboard_date.as_ref()
            .and_then(|value| mongodb::bson::to_bson(value).ok())
            .unwrap_or(mongodb::bson::Bson::Null);
        let contract_size_bson = item.contract_size.as_ref()
            .and_then(|value| mongodb::bson::to_bson(value).ok())
            .unwrap_or(mongodb::bson::Bson::Null);
        if item.symbol.trim().is_empty() || item.base_asset.trim().is_empty() || item.quote_asset.trim().is_empty() { continue; }
        let derivative = provider != "binance_spot";
        let perpetual = matches!(provider,"binance_usdm"|"binance_coinm")
            && item.contract_type.as_deref() == Some("PERPETUAL");
        let future_contract = matches!(provider,"binance_usdm"|"binance_coinm")
            && item.contract_type.as_deref().is_some_and(|kind|kind!="PERPETUAL")
            && item.delivery_date.is_some_and(|expiry|expiry>now);
        let market_class = if perpetual { "perpetual_swap" }
            else if future_contract { "future" }
            else if derivative { "derivative" } else { "crypto_spot" };
        let instrument_id = format!("{}:{}", provider, item.symbol);
        let tick = parse_increment(&item.filters, "PRICE_FILTER", true).unwrap_or(0.0);
        let step = parse_increment(&item.filters, "LOT_SIZE", false).unwrap_or(0.0);
        if provider=="binance_spot" {
            if let (Some(tick_size),Some(quantity_step))=(
                item.filters.iter().find(|filter|filter.filter_type=="PRICE_FILTER")
                    .and_then(|filter|decimal_increment(filter.tick_size.as_deref())),
                item.filters.iter().find(|filter|filter.filter_type=="LOT_SIZE")
                    .and_then(|filter|decimal_increment(filter.step_size.as_deref()))
            ) {
                let definition=crate::market_instrument::InstrumentDefinition {
                    instrument_id:instrument_id.clone(),
                    market_class:crate::market_instrument::MarketClass::CryptoSpot,
                    venue_id:provider.to_owned(),native_symbol:item.symbol.clone(),
                    underlying_instrument_id:None,base_currency:Some(item.base_asset.clone()),
                    quote_currency:item.quote_asset.clone(),settlement_currency:item.quote_asset.clone(),
                    contract_multiplier:Decimal::ONE,tick_size,quantity_step,expiry_ts_ms:None,
                    strike_price:None,option_right:None,settlement_type:None,exercise_style:None,
                    margin_currency:None,inverse:false,contract_value:None,funding_interval_ms:None,
                    last_trade_ts_ms:None,delivery_ts_ms:None,
                };
                let extra=doc!{
                    "contract_type":item.contract_type,"onboard_date_ms":onboard_date_bson.clone(),
                    "catalogue_generation":generation,"catalogue_seen_at_ms":now,
                    "catalogue_status":"TRADING"
                };
                persist_canonical_instrument(db,provider,"provider_native_exchange_info",&item.symbol,
                    definition,now,extra).await?;
                count+=1;
                continue;
            }
        }
        if future_contract {
            if let (Some(expiry),Some(tick_size),Some(quantity_step))=(
                item.delivery_date,
                item.filters.iter().find(|filter|filter.filter_type=="PRICE_FILTER")
                    .and_then(|filter|decimal_increment(filter.tick_size.as_deref())),
                item.filters.iter().find(|filter|filter.filter_type=="LOT_SIZE")
                    .and_then(|filter|decimal_increment(filter.step_size.as_deref()))
            ) {
                let coin_m=provider=="binance_coinm";
                let margin=if coin_m {item.base_asset.as_str()}
                    else {item.margin_asset.as_deref().unwrap_or(&item.quote_asset)};
                let inverse_contract_value=item.contract_size.as_ref().and_then(|value|{
                    let raw=value.as_str().map(str::to_owned)
                        .or_else(||value.as_f64().map(|number|number.to_string()))?;
                    decimal_increment(Some(&raw))
                });
                if !coin_m || inverse_contract_value.is_some() {
                    let definition=crate::market_instrument::InstrumentDefinition {
                        instrument_id:instrument_id.clone(),
                        market_class:crate::market_instrument::MarketClass::Future,
                        venue_id:provider.to_owned(),native_symbol:item.symbol.clone(),
                        underlying_instrument_id:Some(format!("underlying:{}",item.base_asset)),
                        base_currency:Some(item.base_asset.clone()),quote_currency:item.quote_asset.clone(),
                        settlement_currency:margin.to_owned(),contract_multiplier:Decimal::ONE,
                        tick_size,quantity_step,expiry_ts_ms:Some(expiry),strike_price:None,option_right:None,
                        settlement_type:Some(if coin_m {
                            crate::market_instrument::SettlementType::Physical
                        } else { crate::market_instrument::SettlementType::Cash }),
                        exercise_style:None,margin_currency:Some(margin.to_owned()),inverse:coin_m,
                        contract_value:if coin_m {inverse_contract_value} else {None},
                        funding_interval_ms:None,last_trade_ts_ms:None,delivery_ts_ms:Some(expiry),
                    };
                    let extra=doc!{
                        "contract_type":item.contract_type,"onboard_date_ms":onboard_date_bson.clone(),
                        "delivery_date_ms":expiry,"catalogue_generation":generation,
                        "catalogue_seen_at_ms":now,"catalogue_status":"TRADING",
                        "contract_size":contract_size_bson.clone()
                    };
                    persist_canonical_instrument(db,provider,"provider_native_exchange_info",&item.symbol,
                        definition,now,extra).await?;
                    count+=1;
                    continue;
                }
            }
        }
        if perpetual {
            if let (Some(tick_size),Some(quantity_step))=(
                item.filters.iter().find(|filter|filter.filter_type=="PRICE_FILTER")
                    .and_then(|filter|decimal_increment(filter.tick_size.as_deref())),
                item.filters.iter().find(|filter|filter.filter_type=="LOT_SIZE")
                    .and_then(|filter|decimal_increment(filter.step_size.as_deref()))
            ) {
                let coin_m=provider=="binance_coinm";
                let margin=if coin_m { item.base_asset.as_str() }
                    else { item.margin_asset.as_deref().unwrap_or(&item.quote_asset) };
                let funding_hours=item.funding_interval_hours.unwrap_or(8).clamp(1,24);
                let inverse_contract_value=item.contract_size.as_ref().and_then(|value|{
                    let raw=value.as_str().map(str::to_owned)
                        .or_else(||value.as_f64().map(|number|number.to_string()))?;
                    decimal_increment(Some(&raw))
                });
                if coin_m && inverse_contract_value.is_none() {
                    // Keep catalogue discovery, but do not claim adaptive readiness
                    // without the native inverse contract value.
                } else {
                let definition=crate::market_instrument::InstrumentDefinition {
                    instrument_id:instrument_id.clone(),
                    market_class:crate::market_instrument::MarketClass::PerpetualSwap,
                    venue_id:provider.to_owned(),native_symbol:item.symbol.clone(),
                    underlying_instrument_id:Some(format!("underlying:{}",item.base_asset)),
                    base_currency:Some(item.base_asset.clone()),quote_currency:item.quote_asset.clone(),
                    settlement_currency:margin.to_owned(),contract_multiplier:Decimal::ONE,
                    tick_size,quantity_step,expiry_ts_ms:None,strike_price:None,option_right:None,
                    settlement_type:Some(crate::market_instrument::SettlementType::Cash),
                    exercise_style:None,margin_currency:Some(margin.to_owned()),inverse:coin_m,
                    contract_value:if coin_m {inverse_contract_value} else {None},
                    funding_interval_ms:Some(funding_hours*60*60*1_000),
                    last_trade_ts_ms:None,delivery_ts_ms:None,
                };
                let extra=doc!{
                    "contract_type":item.contract_type,"onboard_date_ms":onboard_date_bson.clone(),
                    "delivery_date_ms":item.delivery_date,"catalogue_generation":generation,
                    "catalogue_seen_at_ms":now,"catalogue_status":"TRADING",
                    "funding_interval_source":if item.funding_interval_hours.is_some() {"provider_metadata"} else {"Binance default 8h"},
                    "contract_size":contract_size_bson.clone()
                };
                persist_canonical_instrument(db,provider,"provider_native_exchange_info",&item.symbol,
                    definition,now,extra).await?;
                count+=1;
                continue;
                }
            }
        }
        let result = collection.update_one(
            doc!{"provider_id":provider,"instrument_id":&instrument_id},
            doc!{"$set":{
                "provider_id":provider,"broker_id":provider,"instrument_id":&instrument_id,
                "market_class":market_class,"asset_class":market_class,
                "venue_id":provider,"venue":provider,"native_symbol":&item.symbol,"symbol":&item.symbol,
                "base_currency":&item.base_asset,"quote_currency":&item.quote_asset,
                "tick_size":tick,"quantity_step":step,
                "adaptive_mechanics_status":"canonical_contract_metadata_incomplete",
                "contract_type":item.contract_type,"onboard_date_ms":onboard_date_bson.clone(),
                "delivery_date_ms":item.delivery_date,"catalogue_status":"TRADING",
                "catalogue_source":"provider_native_exchange_info","catalogue_seen_at_ms":now,
                "catalogue_generation":generation
            },"$setOnInsert":{"created_at_ms":now}},
            mongodb::options::UpdateOptions::builder().upsert(true).build()
        ).await.map_err(|e| e.to_string())?;
        if result.matched_count > 0 || result.upserted_id.is_some() { count += 1; }
    }
    collection.update_many(doc!{"provider_id":provider,"catalogue_source":"provider_native_exchange_info","catalogue_seen_at_ms":{"$lt":generation},"catalogue_status":"TRADING"}, doc!{"$set":{"catalogue_status":"DELISTED","delisted_at_ms":generation,"catalogue_generation":generation}}, None).await.map_err(|e| e.to_string())?;
    db.collection::<Document>("global_market_discovery_runs").insert_one(doc!{
        "provider_id":provider,"completed_at_ms":chrono::Utc::now().timestamp_millis(), "catalogue_generation":generation,
        "status":"success","instruments_returned":i64::try_from(count).unwrap_or(i64::MAX),"catalogue_endpoint":url
    },None).await.map_err(|e|e.to_string())?;
    Ok(count)
}


async fn persist_canonical_instrument(
    db:&Database, provider:&str, source:&str, name:&str,
    definition:crate::market_instrument::InstrumentDefinition, now:i64, extra:Document,
)->Result<(),String>{
    definition.validate().map_err(|error|format!("canonical provider instrument is invalid: {error}"))?;
    let mut fields=mongodb::bson::to_document(&definition).map_err(|e|e.to_string())?;
    let market_class=match definition.market_class {
        crate::market_instrument::MarketClass::Forex=>"forex",
        crate::market_instrument::MarketClass::Equity=>"equity",
        crate::market_instrument::MarketClass::Etf=>"etf",
        crate::market_instrument::MarketClass::Index=>"index",
        crate::market_instrument::MarketClass::Commodity=>"commodity",
        crate::market_instrument::MarketClass::FixedIncome=>"fixed_income",
        crate::market_instrument::MarketClass::CryptoSpot=>"crypto_spot",
        crate::market_instrument::MarketClass::Future=>"future",
        crate::market_instrument::MarketClass::Option=>"option",
        crate::market_instrument::MarketClass::Forward=>"forward",
        crate::market_instrument::MarketClass::PerpetualSwap=>"perpetual_swap",
    };
    fields.insert("asset_class",market_class);
    fields.insert("provider_id",provider);
    fields.insert("broker_id",provider);
    fields.insert("display_name",name);
    fields.insert("catalogue_status","TRADING");
    fields.insert("adaptive_mechanics_status","canonical_definition_validated");
    fields.insert("catalogue_source",source);
    fields.insert("catalogue_seen_at_ms",now);
    for (key,value) in extra { fields.insert(key,value); }
    db.collection::<Document>("market_instrument_definitions").update_one(
        doc!{"provider_id":provider,"instrument_id":&definition.instrument_id},
        doc!{"$set":fields,"$setOnInsert":{"created_at_ms":now}},
        mongodb::options::UpdateOptions::builder().upsert(true).build()
    ).await.map_err(|e|e.to_string())?;
    Ok(())
}

fn decimal_increment(value:Option<&str>)->Option<Decimal>{
    value.and_then(|raw|Decimal::from_str(raw).ok()).filter(|number|*number>Decimal::ZERO)
}

fn positive_decimal_value(value:Option<&serde_json::Value>)->Option<Decimal>{
    value.and_then(|raw|raw.as_str().map(str::to_owned)
        .or_else(||raw.as_f64().map(|number|number.to_string())))
        .and_then(|raw|Decimal::from_str(&raw).ok())
        .filter(|number|*number>Decimal::ZERO)
}


struct ProviderInstrumentRecord<'a> {
    provider: &'a str,
    source: &'a str,
    instrument: &'a str,
    symbol: &'a str,
    name: &'a str,
    market_class: &'a str,
    venue: &'a str,
    now: i64,
    extra: Document,
}

async fn persist_provider_instrument(
    db: &Database,
    record: ProviderInstrumentRecord<'_>,
) -> Result<(), String> {
    let ProviderInstrumentRecord {
        provider, source, instrument, symbol, name, market_class, venue, now, extra,
    } = record;
    let mut fields=doc!{"provider_id":provider,"broker_id":provider,"instrument_id":instrument,
        "market_class":market_class,"asset_class":market_class,"venue_id":venue,"venue":venue,
        "native_symbol":symbol,"symbol":symbol,"display_name":name,"catalogue_status":"TRADING",
        "catalogue_source":source,"catalogue_seen_at_ms":now};
    for (key,value) in extra { fields.insert(key,value); }
    db.collection::<Document>("market_instrument_definitions").update_one(
        doc!{"provider_id":provider,"instrument_id":instrument},
        doc!{"$set":fields,"$setOnInsert":{"created_at_ms":now}},
        mongodb::options::UpdateOptions::builder().upsert(true).build()
    ).await.map_err(|e|e.to_string())?;
    Ok(())
}

/// Persist an incomplete Options listing without leaving stale canonical
/// contract fields from an earlier, previously valid catalogue generation.
async fn persist_incomplete_binance_option(
    db:&Database,
    provider:&str,
    source:&str,
    instrument:&str,
    symbol:&str,
    now:i64,
    extra:Document,
)->Result<(),String>{
    let mut fields=doc!{
        "provider_id":provider,"broker_id":provider,"instrument_id":instrument,
        "market_class":"options","asset_class":"options",
        "venue_id":"binance_options","venue":"binance_options",
        "native_symbol":symbol,"symbol":symbol,"display_name":symbol,
        "catalogue_status":"TRADING","catalogue_source":source,
        "catalogue_seen_at_ms":now,
        "adaptive_mechanics_status":"option_contract_terms_incomplete_not_engine_ready"
    };
    let has_strike=extra.contains_key("strike_price");
    let has_contract_unit=extra.contains_key("contract_unit");
    for (key,value) in extra { fields.insert(key,value); }
    let mut unset=doc!{
        "underlying_instrument_id":"","base_currency":"","settlement_currency":"",
        "contract_multiplier":"","tick_size":"","quantity_step":"",
        "settlement_type":"","exercise_style":"","margin_currency":"",
        "inverse":"","contract_value":"","funding_interval_ms":"",
        "last_trade_ts_ms":"","delivery_ts_ms":""
    };
    // Expiry and option right are retained as catalogue metadata above. A
    // missing strike must explicitly clear any value from an older canonical
    // definition; otherwise keep the current native strike string.
    if !has_strike { unset.insert("strike_price",""); }
    if !has_contract_unit { unset.insert("contract_unit",""); }
    db.collection::<Document>("market_instrument_definitions").update_one(
        doc!{"provider_id":provider,"instrument_id":instrument},
        doc!{"$set":fields,"$unset":unset,"$setOnInsert":{"created_at_ms":now}},
        mongodb::options::UpdateOptions::builder().upsert(true).build()
    ).await.map_err(|error|error.to_string())?;
    Ok(())
}

async fn reconcile_provider_generation(db:&Database, provider:&str, source:&str, generation:i64, count:usize)
    -> Result<(),String> {
    db.collection::<Document>("market_instrument_definitions").update_many(
        doc!{"provider_id":provider,"catalogue_source":source,"catalogue_seen_at_ms":{"$lt":generation},"catalogue_status":"TRADING"},
        doc!{"$set":{"catalogue_status":"DELISTED","delisted_at_ms":generation,"catalogue_generation":generation}},None
    ).await.map_err(|e|e.to_string())?;
    db.collection::<Document>("global_market_discovery_runs").insert_one(doc!{
        "provider_id":provider,"catalogue_source":source,"catalogue_generation":generation,
        "completed_at_ms":chrono::Utc::now().timestamp_millis(),"status":"success","instruments_returned":i64::try_from(count).unwrap_or(i64::MAX)
    },None).await.map_err(|e|e.to_string())?;
    Ok(())
}


/// Binance European options catalogue. The full native option identity and
/// contract terms are retained; options are not flattened into spot symbols.
fn binance_options_generation_is_reconcilable(active:usize,expired:usize,malformed:usize)->bool{
    malformed==0 && (active>0 || expired>0)
}

async fn discover_binance_options(db:&Database,client:&reqwest::Client)->Result<usize,String>{
    let url="https://eapi.binance.com/eapi/v1/exchangeInfo";
    let provider="binance_options";
    let gate_owner=acquire_shared_provider_gate(db,provider,5_000).await?;
    let payload_result=async {
        let response=client.get(url).timeout(Duration::from_secs(20)).send().await.map_err(|e|e.to_string())?;
        if !response.status().is_success(){return Err(format!("Binance options HTTP {}",response.status()));}
        response.json::<serde_json::Value>().await.map_err(|e|e.to_string())
    }.await;
    finish_shared_provider_gate(db,provider,&gate_owner,payload_result.as_ref().map(|_|()).map_err(|e|e.clone())).await;
    let payload=payload_result?;
    let symbols=payload.get("optionSymbols").and_then(|v|v.as_array()).ok_or_else(||"Binance options response missing optionSymbols".to_owned())?;
    if symbols.is_empty(){return Err("Binance options catalogue returned zero symbols; refusing destructive reconciliation".to_owned());}
    let now=chrono::Utc::now().timestamp_millis();let source="binance_eapi_exchange_info";
    let mut count=0usize;let mut expired_count=0usize;let mut malformed_count=0usize;
    for item in symbols {
        let Some(symbol)=item.get("symbol").and_then(|v|v.as_str()).filter(|value|crate::providers::binance_options::valid_native_symbol(value)) else {
            malformed_count+=1;
            continue;
        };
        let underlying=item.get("underlying").and_then(|v|v.as_str()).unwrap_or_default();
        let quote=item.get("quoteAsset").and_then(|v|v.as_str()).unwrap_or_default();
        let Some(expiry)=item.get("expiryDate").and_then(|v|v.as_i64()).filter(|value|*value>0) else {
            malformed_count+=1;
            continue;
        };
        // Explicitly expired native contracts are safe to retire. A malformed
        // response is not: never reconcile a partial/invalid catalogue as if
        // omitted instruments had genuinely expired.
        if expiry <= now {
            expired_count+=1;
            continue;
        }
        let quote_valid=crate::providers::binance_options::valid_asset_code(quote);
        let underlying_base=item.get("underlyingAsset").and_then(|value|value.as_str())
            .map(str::trim).filter(|value|crate::providers::binance_options::valid_asset_code(value));
        // Keep native decimal strings exact; f64 round-tripping can alter an option strike.
        let strike_decimal=positive_decimal_value(item.get("strikePrice"));
        let strike=strike_decimal.map(|value|value.to_string());
        let side=item.get("side").and_then(|v|v.as_str()).unwrap_or("UNKNOWN");
        let id=format!("{}:{}",provider,symbol);
        let mut extra=doc!{"underlying":underlying,"quote_currency":quote,"expiry_ts_ms":expiry,
            "option_right":side,"catalogue_status":"TRADING",
            "adaptive_mechanics_status":"option_contract_terms_validated_quote_pipeline_pending"};
        if let Some(value)=&strike {extra.insert("strike_price",value.clone());}
        let contract_multiplier=decimal_field(item.get("unit"));
        if let Some(value)=contract_multiplier {extra.insert("contract_unit",value.to_string());}

        // Promote only contracts with complete native terms and increments to
        // the canonical instrument master. Incomplete provider records remain
        // discoverable, but cannot masquerade as engine-ready options.
        let option_right=match side {
            "CALL"=>Some(crate::market_instrument::OptionRight::Call),
            "PUT"=>Some(crate::market_instrument::OptionRight::Put),
            _=>None,
        };
        let decimal_field=positive_decimal_value;
        let filters=item.get("filters").and_then(|value|value.as_array());
        let filter_increment=|kind:&str,field:&str|->Option<Decimal>{
            filters?.iter().find(|filter|filter.get("filterType").and_then(|v|v.as_str())==Some(kind))
                .and_then(|filter|decimal_field(filter.get(field)))
        };
        let tick_size=filter_increment("PRICE_FILTER","tickSize");
        let quantity_step=filter_increment("LOT_SIZE","stepSize");
        if let (Some(right),Some(strike_price),Some(tick_size),Some(quantity_step),Some(contract_multiplier),Some(underlying_base),true)=
            (option_right,strike_decimal,tick_size,quantity_step,contract_multiplier,underlying_base,quote_valid) {
            let definition=crate::market_instrument::InstrumentDefinition {
                instrument_id:id.clone(),
                market_class:crate::market_instrument::MarketClass::Option,
                venue_id:provider.to_owned(),native_symbol:symbol.to_owned(),
                underlying_instrument_id:Some(format!("underlying:{underlying_base}")),
                base_currency:None,quote_currency:quote.to_owned(),settlement_currency:quote.to_owned(),
                contract_multiplier,tick_size,quantity_step,expiry_ts_ms:Some(expiry),
                strike_price:Some(strike_price),option_right:Some(right),
                settlement_type:Some(crate::market_instrument::SettlementType::Cash),
                exercise_style:Some(crate::market_instrument::OptionExerciseStyle::European),
                margin_currency:Some(quote.to_owned()),inverse:false,contract_value:None,
                funding_interval_ms:None,last_trade_ts_ms:None,delivery_ts_ms:None,
            };
            extra.insert("adaptive_mechanics_status","canonical_option_terms_validated_quote_pipeline_pending");
            persist_canonical_instrument(db,provider,source,symbol,definition,now,extra).await?;
        } else {
            persist_incomplete_binance_option(
                db,provider,source,&id,symbol,now,extra,
            ).await?;
        }
        count+=1;
    }
    if !binance_options_generation_is_reconcilable(count,expired_count,malformed_count) {
        return Err(format!(
            "Binance options catalogue generation is incomplete (active={count}, expired={expired_count}, malformed={malformed_count}); refusing generation reconciliation"
        ));
    }
    reconcile_provider_generation(db,provider,source,now,count).await?;
    Ok(count)
}

/// Refresh public catalogues that do not require user credentials. OANDA and Alpaca
/// catalogues and quotes are refreshed by owner-scoped workers using each selected
/// account's encrypted credentials; deployment-wide broker secrets are never used.
/// Brokers currently used by at least one owner. The global market scanner
/// operates on the union of connected, verified and healthy accounts; it never
/// rotates through providers that no Qoin user has connected.
/// Intersect explicit market-data purpose selections with eligible owner-scoped
/// account records. A connected account alone is never scanner authorization.
fn selected_market_data_provider_ids(
    selections: &[Document],
    eligible_accounts: &HashSet<(String, String, String)>,
) -> HashSet<String> {
    let mut providers = HashSet::new();
    for selection in selections {
        for (owner, broker, account_id) in crate::routes::selected_market_data_account_refs(selection) {
            if eligible_accounts.contains(&(owner, broker.clone(), account_id)) {
                providers.insert(broker);
            }
        }
    }
    providers
}

pub(crate) async fn active_broker_ids(db: &Database) -> mongodb::error::Result<HashSet<String>> {
    use futures_util::TryStreamExt;
    let mut account_cursor = db.collection::<Document>("broker_accounts").find(doc! {
        "owner_uid": { "$type": "string" },
        "broker_id": { "$type": "string" },
        "account_id": { "$type": "string" },
        "$or": [
            { "market_data_verified": true, "status": { "$in": ["active", "pending_verification"] } },
            { "status": "active", "account_verified": true, "provider_account_healthy": true }
        ]
    }, Some(mongodb::options::FindOptions::builder()
        .projection(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1 }).build())).await?;
    let mut eligible_accounts = HashSet::new();
    while let Some(account) = account_cursor.try_next().await? {
        let owner = account.get_str("owner_uid").unwrap_or_default().trim();
        let broker = account.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
        let account_id = account.get_str("account_id").unwrap_or_default().trim();
        if !owner.is_empty() && !broker.is_empty() && !account_id.is_empty() {
            eligible_accounts.insert((owner.to_owned(), broker, account_id.to_owned()));
        }
    }

    let mut selection_cursor = db.collection::<Document>("broker_account_purpose_selections").find(
        doc! { "purpose": "market_data", "configured": true },
        Some(mongodb::options::FindOptions::builder()
            .projection(doc! { "owner_uid": 1, "purpose": 1, "configured": 1, "accounts": 1 }).build())
    ).await?;
    let mut selections = Vec::new();
    while let Some(selection) = selection_cursor.try_next().await? {
        selections.push(selection);
    }
    Ok(selected_market_data_provider_ids(&selections, &eligible_accounts))
}

pub(crate) async fn discover_public_catalogues(db: &Database) -> Vec<(String, Result<usize, String>)> {
    let active = match active_broker_ids(db).await {
        Ok(ids) => ids,
        Err(error) => return vec![("active_broker_inventory".to_owned(), Err(error.to_string()))],
    };
    let client = match reqwest::Client::builder().user_agent("QoinGlobalScanner/1.0").build() {
        Ok(client) => client,
        Err(error) => return vec![("http_client".to_owned(), Err(error.to_string()))],
    };
    let mut results = Vec::new();
    if active.contains("binance_spot") {
        results.push(("binance_spot".to_owned(), discover_one(db, "binance_spot", &client).await));
    }
    if active.contains("binance_usdm") {
        results.push(("binance_usdm".to_owned(), discover_one(db, "binance_usdm", &client).await));
    }
    if active.contains("binance_coinm") {
        results.push(("binance_coinm".to_owned(), discover_one(db, "binance_coinm", &client).await));
    }
    // Options are a public Binance market-data venue, not a separate
    // credential selector. Discover them whenever the user has selected any
    // Binance market-data account; the hierarchy still uses the same public feed.
    if active.iter().any(|provider|matches!(provider.as_str(),
        "binance_spot"|"binance_usdm"|"binance_coinm"|"binance_options")) {
        results.push(("binance_options".to_owned(), discover_binance_options(db, &client).await));
    }
    results
}

#[cfg(test)]
mod tests {
    #[test]
    fn malformed_options_catalogue_never_authorizes_generation_retirement() {
        assert!(!super::binance_options_generation_is_reconcilable(0,0,1));
        assert!(!super::binance_options_generation_is_reconcilable(3,2,1));
        assert!(!super::binance_options_generation_is_reconcilable(0,0,0));
        assert!(super::binance_options_generation_is_reconcilable(3,0,0));
        assert!(super::binance_options_generation_is_reconcilable(0,4,0));
    }

    #[test]
    fn option_contract_decimal_fields_preserve_native_string_precision() {
        let strike=serde_json::json!("12345.67890123456789");
        let parsed=positive_decimal_value(Some(&strike)).expect("positive strike");
        assert_eq!(parsed.to_string(),"12345.67890123456789");
        let unit=serde_json::json!("0.001250");
        assert_eq!(positive_decimal_value(Some(&unit)).unwrap().to_string(),"0.001250");
        for invalid in [serde_json::json!("0"),serde_json::json!("-1"),serde_json::json!("NaN"),serde_json::json!(null)] {
            assert!(positive_decimal_value(Some(&invalid)).is_none());
        }
    }

    use super::*;
    #[test]
    fn only_real_public_catalogue_adapters_are_enabled() {
        assert!(endpoint("binance_spot").unwrap().contains("exchangeInfo"));
        assert!(endpoint("binance_usdm").unwrap().contains("fapi"));
        assert!(endpoint("binance_coinm").unwrap().contains("dapi"));
        assert!(endpoint("exness").is_none());
        assert!(endpoint("alpaca").is_none());
    }
    #[test]
    fn global_catalogue_scanning_requires_exact_market_data_account_selection() {
        let eligible = HashSet::from([
            ("owner-a".to_owned(), "oanda".to_owned(), "acct-a".to_owned()),
            ("owner-b".to_owned(), "alpaca".to_owned(), "acct-b".to_owned()),
            ("owner-c".to_owned(), "binance_spot".to_owned(), "spot-c".to_owned()),
        ]);
        let selections = vec![
            doc! { "owner_uid":"owner-a", "purpose":"market_data", "configured":true,
                "accounts":[{"broker_id":"oanda","account_id":"acct-a"}] },
            doc! { "owner_uid":"owner-b", "purpose":"live_trading", "configured":true,
                "accounts":[{"broker_id":"alpaca","account_id":"acct-b"}] },
            doc! { "owner_uid":"owner-c", "purpose":"market_data", "configured":true,
                "accounts":[{"broker_id":"binance_spot","account_id":"another-account"}] },
        ];
        assert_eq!(
            selected_market_data_provider_ids(&selections, &eligible),
            HashSet::from(["oanda".to_owned()]),
        );
    }

    #[test]
    fn provider_gates_are_independent_and_bounded() {
        let all = gates();
        assert_eq!(all.len(), 6);
        assert!(all.values().all(|gate| gate.semaphore.available_permits() == 1));
    }

    #[test]
    fn shared_provider_gate_upsert_initializes_every_filter_field() {
        let initial = shared_provider_gate_initial_state();
        assert_eq!(initial.get_i64("failure_count").unwrap_or(-1), 0);
        assert_eq!(initial.get_i64("circuit_open_until_ms").unwrap_or(-1), 0);
        assert_eq!(initial.get_i64("next_allowed_at_ms").unwrap_or(-1), 0);
        assert_eq!(initial.get_i64("lease_expires_at_ms").unwrap_or(-1), 0);
        assert!(initial.get("lease_owner").is_some_and(|value| value == &mongodb::bson::Bson::Null));
    }

    #[test]
    fn shared_provider_gate_opens_after_five_consecutive_failures() {
        let fourth=shared_provider_gate_failure_update(3,1_000,"provider error");
        let fourth_set=fourth.get_document("$set").expect("set update");
        assert_eq!(fourth_set.get_i64("failure_count").unwrap_or(-1),4);
        assert_eq!(fourth_set.get_i64("circuit_open_until_ms").unwrap_or(-1),0);

        let fifth=shared_provider_gate_failure_update(4,1_000,"provider error");
        let fifth_set=fifth.get_document("$set").expect("set update");
        assert_eq!(fifth_set.get_i64("failure_count").unwrap_or(-1),0);
        assert_eq!(fifth_set.get_i64("circuit_open_until_ms").unwrap_or(-1),61_000);
        assert_eq!(fifth_set.get_str("last_error").unwrap_or_default(),"provider error");
        assert!(fifth_set.get("lease_owner").is_some_and(|value|value==&mongodb::bson::Bson::Null));
    }
}
