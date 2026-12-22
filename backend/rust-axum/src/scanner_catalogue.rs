//! Public, provider-native catalogue discovery for global market scanning.
//! Only endpoints implemented and documented by the provider adapters are enabled.
//! Account-only providers are deliberately not guessed or marked as covered.
use mongodb::{bson::{doc, Document}, Database};
use serde::Deserialize;
use std::{collections::HashMap, sync::{Arc, OnceLock}, time::Duration};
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
    GATES.get_or_init(|| ["binance_spot", "binance_usdm", "binance_coinm"].into_iter()
        .map(|id| (id, ProviderGate { semaphore: Arc::new(Semaphore::new(1)), state: Arc::new(Mutex::new(CircuitState::default())) }))
        .collect())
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
    let collection = db.collection::<Document>("market_instrument_definitions");
    let generation = chrono::Utc::now().timestamp_millis();
    let mut count = 0usize;
    for item in catalogue.symbols.into_iter().filter(|s| s.status == "TRADING") {
        if item.symbol.trim().is_empty() || item.base_asset.trim().is_empty() || item.quote_asset.trim().is_empty() { continue; }
        let derivative = provider != "binance_spot";
        let market_class = if derivative { "derivative" } else { "crypto_spot" };
        let instrument_id = format!("{}:{}", provider, item.symbol);
        let tick = parse_increment(&item.filters, "PRICE_FILTER", true).unwrap_or(0.0);
        let step = parse_increment(&item.filters, "LOT_SIZE", false).unwrap_or(0.0);
        let result = collection.update_one(
            doc!{"provider_id":provider,"instrument_id":&instrument_id},
            doc!{"$set":{
                "provider_id":provider,"broker_id":provider,"instrument_id":&instrument_id,
                "market_class":market_class,"asset_class":market_class,
                "venue_id":provider,"venue":provider,"native_symbol":&item.symbol,"symbol":&item.symbol,
                "base_currency":&item.base_asset,"quote_currency":&item.quote_asset,
                "tick_size":tick,"quantity_step":step,
                "contract_type":item.contract_type,"onboard_date_ms":item.onboard_date,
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
        "status":"success","instruments_returned":count,"catalogue_endpoint":url
    },None).await.map_err(|e|e.to_string())?;
    Ok(count)
}

/// Refresh all currently implemented public catalogues. Providers that require
/// credentials or lack a concrete catalogue adapter remain explicitly unsupported.
pub(crate) async fn discover_public_catalogues(db: &Database) -> Vec<(String, Result<usize, String>)> {
    let client = match reqwest::Client::builder().user_agent("QoinGlobalScanner/1.0").build() {
        Ok(client) => client,
        Err(error) => return vec![("http_client".to_owned(), Err(error.to_string()))],
    };
    let mut results = Vec::new();
    for provider in ["binance_spot", "binance_usdm", "binance_coinm"] {
        results.push((provider.to_owned(), discover_one(db, provider, &client).await));
    }
    results
}

#[cfg(test)]
mod tests {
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
    fn provider_gates_are_independent_and_bounded() {
        let all = gates();
        assert_eq!(all.len(), 3);
        assert!(all.values().all(|gate| gate.semaphore.available_permits() == 1));
    }
}
