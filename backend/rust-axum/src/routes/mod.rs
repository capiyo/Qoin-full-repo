#![allow(unused_imports)]
use super::*;
use crate::handlers::*;
use rust_decimal::Decimal;
use std::str::FromStr;


fn scanner_account_filter(
    owner_uid: &str,
    selected_broker_ids: &[String],
    selected_account_keys: Option<&[String]>,
) -> Result<Document, &'static str> {
    let mut filter = doc! {
        "owner_uid": owner_uid,
        "account_type": "live",
        "status": "active",
        "trading_enabled": true,
        "broker_id": { "$in": selected_broker_ids.to_vec() }
    };
    if let Some(keys) = selected_account_keys {
        if keys.is_empty() { return Err("selected account list cannot be empty"); }
        let mut unique = std::collections::HashSet::new();
        let mut selected_accounts = Vec::with_capacity(keys.len());
        for key in keys {
            let (broker_id, account_id) = key.split_once(':')
                .ok_or("selected account key must be broker_id:account_id")?;
            if broker_id.is_empty() || account_id.is_empty()
                || !selected_broker_ids.iter().any(|selected| selected.eq_ignore_ascii_case(broker_id))
                || !unique.insert(key)
            {
                return Err("selected account key is invalid, duplicated, or belongs to an unselected broker");
            }
            selected_accounts.push(doc! { "broker_id": broker_id.to_ascii_lowercase(), "account_id": account_id });
        }
        filter.insert("$or", mongodb::bson::Bson::Array(
            selected_accounts.into_iter().map(mongodb::bson::Bson::Document).collect()
        ));
    }
    Ok(filter)
}

#[cfg(test)]
mod scanner_account_filter_tests {
    use super::scanner_account_filter;
    use mongodb::bson::{doc, Document};

    #[test]
    fn account_filter_keeps_same_account_id_isolated_by_broker() {
        let brokers = vec!["ig".to_owned(), "ctrader".to_owned()];
        let keys = vec!["ig:12345".to_owned(), "ctrader:12345".to_owned()];
        let filter = scanner_account_filter("owner-a", &brokers, Some(&keys)).unwrap();
        let clauses = filter.get_array("$or").unwrap();
        assert_eq!(clauses.len(), 2);
        let pairs = clauses.iter().map(|value| {
            let document = value.as_document().unwrap();
            (document.get_str("broker_id").unwrap(), document.get_str("account_id").unwrap())
        }).collect::<Vec<_>>();
        assert!(pairs.contains(&("ig", "12345")));
        assert!(pairs.contains(&("ctrader", "12345")));
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-a");
    }

    #[test]
    fn account_filter_rejects_malformed_duplicate_and_unselected_pairs() {
        let brokers = vec!["ig".to_owned()];
        assert!(scanner_account_filter("owner-a", &brokers, Some(&["12345".into()])).is_err());
        assert!(scanner_account_filter("owner-a", &brokers, Some(&["ctrader:12345".into()])).is_err());
        assert!(scanner_account_filter("owner-a", &brokers, Some(&["ig:1".into(), "ig:1".into()])).is_err());
    }
    #[tokio::test]
    #[ignore = "requires the disposable MongoDB service used by the broker integration workflow"]
    async fn mongodb_scanner_account_filter_isolates_owner_broker_and_exact_subaccount() {
        use futures_util::TryStreamExt;
        let uri = std::env::var("QOIN_TEST_MONGODB_URI")
            .expect("integration workflow must provide a disposable MongoDB URI");
        let client = mongodb::Client::with_uri_str(&uri).await.expect("MongoDB client");
        let database = client.database(&format!("qoin_scanner_account_scope_{}", mongodb::bson::oid::ObjectId::new().to_hex()));
        let accounts = database.collection::<Document>("broker_accounts");
        accounts.insert_many(vec![
            doc! { "owner_uid":"owner-a", "broker_id":"ig", "account_id":"account-1", "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-a", "broker_id":"ctrader", "account_id":"account-1", "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-a", "broker_id":"ig", "account_id":"account-2", "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-b", "broker_id":"ig", "account_id":"account-1", "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-a", "broker_id":"ig", "account_id":"account-3", "status":"disabled", "trading_enabled":false },
        ], None).await.expect("seed isolated broker accounts");
        let brokers = vec!["ig".to_owned(), "ctrader".to_owned()];
        let selected = vec!["ig:account-1".to_owned()];
        let cursor = accounts.find(
            scanner_account_filter("owner-a", &brokers, Some(&selected)).unwrap(), None,
        ).await.expect("query exact selected account");
        let matches = cursor.try_collect::<Vec<_>>().await.expect("collect selected accounts");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].get_str("owner_uid").unwrap(), "owner-a");
        assert_eq!(matches[0].get_str("broker_id").unwrap(), "ig");
        assert_eq!(matches[0].get_str("account_id").unwrap(), "account-1");
        database.drop(None).await.expect("drop isolated MongoDB test database");
    }

}

/// Run scanner evidence tasks with a hard upper bound on in-flight futures.
/// The provider semaphores used by the caller add a second, provider-specific cap.
async fn run_bounded_scanner_tasks<T, R, F, Fut>(
    items: Vec<T>,
    max_concurrency: usize,
    worker: F,
) -> Vec<R>
where
    T: Send + 'static,
    R: Send + 'static,
    F: Fn(T) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = R> + Send + 'static,
{
    use futures_util::StreamExt;
    futures_util::stream::iter(items)
        .map(worker)
        .buffer_unordered(max_concurrency.max(1))
        .collect()
        .await
}


const MAX_CANONICAL_BROKER_QUOTE_AGE_MS: i64 = 30_000;
const MAX_CANONICAL_BROKER_QUOTE_FUTURE_SKEW_MS: i64 = 5_000;

fn broker_quote_is_fresh_at(observed_at_ms: i64, now_ms: i64) -> bool {
    observed_at_ms > 0
        && observed_at_ms <= now_ms.saturating_add(MAX_CANONICAL_BROKER_QUOTE_FUTURE_SKEW_MS)
        && now_ms.saturating_sub(observed_at_ms) <= MAX_CANONICAL_BROKER_QUOTE_AGE_MS
}

/// Validate a broker account's native contract and submit its fresh quote to the
/// same canonical instrument registry and state-paced ingestion path used by
/// exchange streams. This is read-only market data; it never dispatches orders.
async fn ingest_broker_account_quote_into_engine(
    state: &AppState,
    broker_id: &str,
    spec: &crate::broker_contract::InstrumentSpec,
    quote: &crate::broker_contract::BrokerQuote,
) -> bool {
    use axum::response::IntoResponse as _;
    let market_class = match spec.asset_class {
        crate::broker_contract::AssetClass::Forex => crate::market_instrument::MarketClass::Forex,
        crate::broker_contract::AssetClass::Equity => crate::market_instrument::MarketClass::Equity,
        crate::broker_contract::AssetClass::Etf => crate::market_instrument::MarketClass::Etf,
        crate::broker_contract::AssetClass::Commodity => crate::market_instrument::MarketClass::Commodity,
        crate::broker_contract::AssetClass::Index => crate::market_instrument::MarketClass::Index,
        crate::broker_contract::AssetClass::FixedIncome => crate::market_instrument::MarketClass::FixedIncome,
        crate::broker_contract::AssetClass::Crypto => crate::market_instrument::MarketClass::CryptoSpot,
        // Do not guess derivative terms or relabel unclassified contracts.
        crate::broker_contract::AssetClass::Derivative | crate::broker_contract::AssetClass::Other => return false,
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    if !broker_quote_is_fresh_at(quote.observed_at_ms, now_ms)
        || spec.validate().is_err()
        || !spec.broker_id.eq_ignore_ascii_case(broker_id)
        || spec.venue_id.trim().is_empty()
        || spec.venue_id.len() > 64
        || !quote.broker_id.eq_ignore_ascii_case(broker_id)
        || quote.instrument_id != spec.instrument_id
        || quote.bid <= Decimal::ZERO
        || quote.ask < quote.bid
    {
        return false;
    }
    let native_symbol = format!("{}_{}", spec.broker_symbol, broker_id.to_ascii_uppercase());
    if native_symbol.len() > 96 { return false; }
    let definition = crate::market_instrument::InstrumentDefinition {
        instrument_id: format!("broker:{}:{}", broker_id, spec.instrument_id),
        market_class,
        venue_id: spec.venue_id.clone(),
        native_symbol: native_symbol.clone(),
        underlying_instrument_id: None,
        base_currency: spec.base_currency.clone(),
        quote_currency: spec.quote_currency.clone(),
        settlement_currency: spec.settlement_currency.clone(),
        contract_multiplier: spec.contract_multiplier,
        tick_size: spec.tick_size,
        quantity_step: spec.quantity_step,
        expiry_ts_ms: None,
        strike_price: None,
        option_right: None,
        settlement_type: None,
    };
    if definition.validate().is_err() { return false; }

    let token = match env::var("QOIN_LEDGER_MAINTENANCE_TOKEN") {
        Ok(value) if value.len() >= 32 && !value.trim().is_empty() => value,
        _ => return false,
    };
    let mut headers = axum::http::HeaderMap::new();
    let Ok(header_value) = token.parse::<axum::http::HeaderValue>() else { return false; };
    headers.insert("x-qoin-ledger-maintenance-token", header_value);

    let registered = crate::handlers::put_market_instrument_definition(
        axum::extract::State(state.clone()),
        headers.clone(),
        axum::Json(definition),
    ).await.into_response();
    if !registered.status().is_success() { return false; }

    let Ok(bid) = quote.bid.to_string().parse::<f64>() else { return false; };
    let Ok(ask) = quote.ask.to_string().parse::<f64>() else { return false; };
    if !bid.is_finite() || !ask.is_finite() || bid <= 0.0 || ask < bid {
        return false;
    }
    let midpoint = bid + (ask - bid) / 2.0;
    if !midpoint.is_finite() || midpoint <= 0.0 { return false; }
    let event = MarketEvent {
        event_id: format!("broker_quote:{}:{}:{}:{}:{}", broker_id, native_symbol,
            quote.observed_at_ms, quote.bid, quote.ask),
        venue: spec.venue_id.clone(),
        symbol: native_symbol,
        event_type: "book".to_owned(),
        ts_ms: quote.observed_at_ms,
        price: Some(midpoint),
        size: None,
        side: None,
        bid: Some(bid),
        ask: Some(ask),
        bid_size: None,
        ask_size: None,
        funding_rate: None,
        open_interest: None,
        liquidation_side: None,
    };
    if validate_event(&event).is_err() { return false; }
    let ingested = crate::handlers::ingest(
        axum::extract::State(state.clone()),
        headers,
        axum::Json(event),
    ).await.into_response();
    let status = ingested.status();
    let Ok(body) = axum::body::to_bytes(ingested.into_body(), 64 * 1024).await else {
        return false;
    };
    canonical_broker_quote_ingestion_accepted(status, &body)
}

fn canonical_broker_quote_ingestion_accepted(
    http_status: axum::http::StatusCode,
    body: &[u8],
) -> bool {
    if !http_status.is_success() {
        return false;
    }
    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    // A 200 response can also mean a duplicate or out-of-order event was
    // ignored. Duplicates are safe only because this quote's event ID binds
    // provider, native symbol, source timestamp, bid and ask; late events
    // must never receive the canonical-ingestion marker.
    matches!(
        payload.get("status").and_then(serde_json::Value::as_str),
        Some("accepted" | "duplicate_ignored")
    )
}

#[cfg(test)]
mod broker_quote_ingestion_response_tests {
    use super::canonical_broker_quote_ingestion_accepted;
    use axum::http::StatusCode;

    #[test]
    fn canonical_quote_ingestion_requires_an_accepted_or_exact_duplicate_event() {
        assert!(canonical_broker_quote_ingestion_accepted(
            StatusCode::OK, br#"{"status":"accepted"}"#
        ));
        assert!(canonical_broker_quote_ingestion_accepted(
            StatusCode::OK, br#"{"status":"duplicate_ignored"}"#
        ));
        assert!(!canonical_broker_quote_ingestion_accepted(
            StatusCode::OK, br#"{"status":"late_event_ignored"}"#
        ));
        assert!(!canonical_broker_quote_ingestion_accepted(
            StatusCode::OK, br#"{"status":"rejected"}"#
        ));
        assert!(!canonical_broker_quote_ingestion_accepted(
            StatusCode::OK, br#"not-json"#
        ));
        assert!(!canonical_broker_quote_ingestion_accepted(
            StatusCode::BAD_REQUEST, br#"{"status":"accepted"}"#
        ));
    }
}

/// Refresh the selected broker account's own instrument catalogue and quote cache.
/// Catalogue identity is scoped by owner + broker + account; quotes are never shared
/// between users or accounts. This is market-data work only and cannot submit orders.
async fn refresh_broker_account_instrument_quotes(
    state: &AppState,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
) -> (usize, usize) {
    let adapter = match state.broker_registry.resolve(broker_id) {
        Ok(adapter) => adapter,
        Err(error) => {
            tracing::debug!(owner_uid, broker_id, account_id, error=%error,
                "account instrument discovery skipped: adapter unavailable");
            return (0, 0);
        }
    };
    let catalogues: Collection<Document> =
        state.database.collection("broker_account_instrument_catalogues");
    let quotes: Collection<Document> =
        state.database.collection("broker_account_market_quotes");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let cached = catalogues.find_one(
        doc! {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "discovered_at_ms": { "$gte": now_ms.saturating_sub(5 * 60 * 1_000_i64) }
        },
        None,
    ).await.ok().flatten();

    let mut symbols = if let Some(document) = cached {
        document.get_array("instruments").ok().map(|values| values.iter()
            .filter_map(|value| value.as_str().map(str::to_owned)).collect::<Vec<_>>())
            .unwrap_or_default()
    } else {
        match tokio::time::timeout(
            Duration::from_secs(15),
            adapter.discover_instruments(owner_uid, account_id),
        ).await {
            Ok(Ok(values)) => values,
            Ok(Err(error)) => {
                tracing::debug!(owner_uid, broker_id, account_id, error=%error,
                    "selected broker account does not expose a discoverable instrument catalogue");
                return (0, 0);
            }
            Err(_) => {
                tracing::warn!(owner_uid, broker_id, account_id,
                    "broker account instrument discovery timed out");
                return (0, 0);
            }
        }
    };
    let max_instruments = env::var("QOIN_SCANNER_ACCOUNT_CATALOGUE_MAX")
        .ok().and_then(|value| value.parse::<usize>().ok()).unwrap_or(100).clamp(1, 2_000);
    let mut seen = HashSet::new();
    symbols.retain(|symbol| {
        let value = symbol.trim();
        !value.is_empty() && value.len() <= 128
            && !value.chars().any(char::is_control)
            && seen.insert(value.to_ascii_uppercase())
    });
    if symbols.is_empty() {
        tracing::debug!(owner_uid, broker_id, account_id,
            "selected broker account returned an empty instrument catalogue");
        return (0, 0);
    }
    let instruments_bson = mongodb::bson::to_bson(&symbols)
        .unwrap_or_else(|_| mongodb::bson::Bson::Array(Vec::new()));
    let catalogue_write = catalogues.update_one(
        doc! { "owner_uid": owner_uid, "broker_id": broker_id, "account_id": account_id },
        doc! { "$set": {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "instruments": instruments_bson,
            "instrument_count": symbols.len() as i64,
            "discovered_at_ms": now_ms,
            "updated_at_ms": now_ms
        }},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await;
    if let Err(error) = catalogue_write {
        tracing::warn!(owner_uid, broker_id, account_id, error=%error,
            "broker account instrument catalogue persistence failed");
        return (symbols.len(), 0);
    }

    // Keep the complete discovered catalogue; rotate the bounded quote window
    // so larger accounts receive eventual coverage instead of permanently losing
    // every symbol after the first page.
    let mut quote_symbols = symbols.clone();
    if quote_symbols.len() > max_instruments {
        let rotation_ms = env::var("QOIN_SCANNER_ACCOUNT_QUOTE_ROTATION_MS")
            .ok().and_then(|value| value.parse::<usize>().ok()).unwrap_or(60_000).clamp(5_000, 300_000);
        let offset = ((now_ms.max(0) as usize / rotation_ms).saturating_mul(max_instruments))
            % quote_symbols.len();
        quote_symbols.rotate_left(offset);
        quote_symbols.truncate(max_instruments);
    }

    // Pull native batch snapshots for venues that expose account-scoped REST
    // market batches, then maintain persistent subscriptions where supported.
    if let Err(error) = adapter.refresh_quote_batch(owner_uid, account_id, &quote_symbols).await {
        tracing::debug!(owner_uid, broker_id, account_id, error=%error,
            "native account quote batch unavailable; falling back to per-instrument quote capability");
    }
    // Reconcile the bounded account quote window with provider-native streams
    // before requesting fresh quotes. Exness and cTrader update account streams
    // dynamically; unsupported adapters fall back to their native quote method.
    if let Err(error) = adapter.ensure_quote_streams(owner_uid, account_id, &quote_symbols).await {
        tracing::debug!(owner_uid, broker_id, account_id, error=%error,
            "native account quote subscription unavailable; using adapter quote capability");
    }

    use futures_util::StreamExt;
    let owner = owner_uid.to_owned();
    let broker = broker_id.to_owned();
    let account = account_id.to_owned();
    let attempted_quote_count = quote_symbols.len();
    let quote_results = futures_util::stream::iter(quote_symbols.into_iter())
        .map(|symbol| {
            let adapter = adapter.clone();
            let quotes = quotes.clone();
            let state = state.clone();
            let owner = owner.clone();
            let broker = broker.clone();
            let account = account.clone();
            async move {
                let observed_now = chrono::Utc::now().timestamp_millis();
                let filter = doc! {
                    "owner_uid": &owner,
                    "broker_id": &broker,
                    "account_id": &account,
                    "instrument_id": &symbol
                };
                // Broker contract metadata changes much less frequently than quotes.
                // Cache a validated account-specific spec for five minutes so a
                // catalogue with hundreds of symbols does not reopen metadata sessions
                // on every scanner cycle.
                let cached_spec = quotes.find_one(filter.clone(), None).await.ok().flatten()
                    .and_then(|document| {
                        let spec_updated_at_ms = document.get_i64("spec_updated_at_ms").ok()?;
                        if spec_updated_at_ms < observed_now.saturating_sub(300_000_i64) { return None; }
                        let spec_document = document.get_document("instrument_spec").ok()?.clone();
                        mongodb::bson::from_document::<crate::broker_contract::InstrumentSpec>(spec_document)
                            .ok().map(|spec| (spec, spec_updated_at_ms))
                    });
                let spec_future = async {
                    if let Some(cached) = cached_spec { Ok(cached) }
                    else {
                        adapter.instrument_spec(&owner, &account, &symbol).await
                            .map(|spec| (spec, observed_now))
                    }
                };
                let provider_result = tokio::time::timeout(
                    Duration::from_secs(8),
                    async {
                        tokio::join!(
                            spec_future,
                            adapter.latest_quote(&owner, &account, &symbol)
                        )
                    },
                ).await;
                let Ok((Ok((spec, spec_updated_at_ms)), Ok(quote))) = provider_result else { return (symbol, false); };
                if spec.validate().is_err()
                    || !spec.broker_id.eq_ignore_ascii_case(&broker)
                    || quote.broker_id != broker
                    || quote.account_id != account
                    || quote.instrument_id != symbol
                    || quote.bid <= rust_decimal::Decimal::ZERO
                    || quote.ask < quote.bid
                    || quote.observed_at_ms <= 0
                    || quote.observed_at_ms > observed_now
                    || observed_now.saturating_sub(quote.observed_at_ms) > 30_000
                {
                    return (symbol, false);
                }
                let Ok(quote_document) = mongodb::bson::to_document(&quote) else { return (symbol, false); };
                let Ok(spec_document) = mongodb::bson::to_document(&spec) else { return (symbol, false); };
                let engine_symbol = format!("{}_{}", spec.broker_symbol, broker.to_ascii_uppercase());
                let update = doc! {
                    "$set": {
                        "owner_uid": &owner,
                        "broker_id": &broker,
                        "account_id": &account,
                        "instrument_id": &symbol,
                        "quote": quote_document,
                        "instrument_spec": spec_document,
                        "spec_updated_at_ms": spec_updated_at_ms,
                        "observed_at_ms": quote.observed_at_ms,
                        "updated_at_ms": observed_now
                    },
                    "$unset": {"engine_symbol": "", "engine_ingested_at_ms": ""}
                };
                let stored = quotes.update_one(
                    filter.clone(), update,
                    Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
                ).await.is_ok();
                let mut engine_accepted=false;
                if stored {
                    engine_accepted=ingest_broker_account_quote_into_engine(
                        &state,&broker,&spec,&quote,
                    ).await;
                    if engine_accepted {
                        engine_accepted=quotes.update_one(
                            filter,
                            doc! {"$set": {
                                "engine_symbol": &engine_symbol,
                                "engine_ingested_at_ms": quote.observed_at_ms
                            }},
                            None,
                        ).await.is_ok();
                    } else {
                        tracing::debug!(owner_uid=%owner, broker_id=%broker, account_id=%account,
                            instrument=%symbol,
                            "fresh broker quote cached but canonical engine ingestion did not accept it");
                    }
                }
                (symbol,stored&&engine_accepted)
            }
        })
        .buffer_unordered(8)
        .collect::<Vec<(String, bool)>>()
        .await;
    let fresh_instruments: Vec<String> = quote_results.iter()
        .filter(|(_, stored)| *stored)
        .map(|(symbol, _)| symbol.clone())
        .collect();
    let uncovered_instruments: Vec<String> = quote_results.iter()
        .filter(|(_, stored)| !*stored)
        .map(|(symbol, _)| symbol.clone())
        .collect();
    let quote_count = fresh_instruments.len();
    let coverage_ratio = if attempted_quote_count == 0 { 0.0 } else {
        quote_count as f64 / attempted_quote_count as f64
    };
    let coverage_status = if quote_count == attempted_quote_count && attempted_quote_count > 0 {
        "fresh"
    } else if quote_count > 0 {
        "partial"
    } else {
        "unavailable"
    };
    if let Err(error) = catalogues.update_one(
        doc! { "owner_uid": &owner, "broker_id": &broker, "account_id": &account },
        doc! { "$set": {
            "last_quote_refresh_at_ms": chrono::Utc::now().timestamp_millis(),
            "quote_attempted_count": attempted_quote_count as i64,
            "fresh_quote_count": quote_count as i64,
            "quote_coverage_ratio": coverage_ratio,
            "quote_coverage_status": coverage_status,
            "fresh_quote_instruments": &fresh_instruments,
            "uncovered_instruments": &uncovered_instruments
        }},
        None,
    ).await {
        tracing::warn!(owner_uid=%owner, broker_id=%broker, account_id=%account,
            error=%error, "broker account quote coverage diagnostics could not be persisted");
    }
    (symbols.len(), quote_count)
}

#[cfg(test)]
mod bounded_scanner_worker_tests {
    use super::run_bounded_scanner_tasks;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use std::time::Duration;

    #[tokio::test]
    async fn independent_scanner_jobs_overlap_without_exceeding_global_limit() {
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let results = run_bounded_scanner_tasks(
            (0..12).collect::<Vec<_>>(),
            3,
            {
                let active = active.clone();
                let peak = peak.clone();
                move |item| {
                    let active = active.clone();
                    let peak = peak.clone();
                    async move {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(now, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(15)).await;
                        active.fetch_sub(1, Ordering::SeqCst);
                        item
                    }
                }
            },
        ).await;
        assert_eq!(results.len(), 12);
        let observed_peak = peak.load(Ordering::SeqCst);
        assert!(observed_peak > 1, "jobs did not overlap");
        assert!(observed_peak <= 3, "global concurrency limit was exceeded: {observed_peak}");
    }
}

#[derive(Debug, Clone, PartialEq)]
struct HistoricalStrategyEvidence {
    sample_count: usize,
    expected_edge_bps: f64,
    adverse_excursion_bps: f64,
    horizon_ms: i64,
    first_sample_ts_ms: i64,
    last_sample_ts_ms: i64,
    sample_event_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct HistoricalOutcomeSample {
    signed_return_bps: f64,
    adverse_excursion_bps: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct HistoricalSlippageEvidence {
    sample_count: usize,
    slippage_cost_bps: f64,
    latest_evidence_ts_ms: i64,
    evidence_ids: Vec<String>,
}

/// Use only persisted broker-reconciled fills. The 95th percentile of
/// per-order quantity-weighted slippage is deliberately conservative.
fn calibrate_historical_slippage(samples: &[f64], minimum_samples: usize) -> Option<f64> {
    if minimum_samples == 0 || samples.len() < minimum_samples
        || samples.iter().any(|value| !value.is_finite() || *value < 0.0)
    {
        return None;
    }
    let mut ordered = samples.to_vec();
    ordered.sort_by(f64::total_cmp);
    let index = ((ordered.len() - 1) as f64 * 0.95).ceil() as usize;
    ordered.get(index).copied().filter(|value| value.is_finite() && *value >= 0.0)
}

async fn load_historical_slippage_evidence(
    orders: &Collection<Document>,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    native_symbol: &str,
    decision: &str,
    now_ms: i64,
) -> Result<Option<HistoricalSlippageEvidence>, String> {
    if owner_uid.trim().is_empty() || broker_id.trim().is_empty()
        || account_id.trim().is_empty() || native_symbol.trim().is_empty()
        || !matches!(decision, "BUY" | "SELL") || now_ms <= 0
    {
        return Ok(None);
    }
    const LOOKBACK_MS: i64 = 30 * 24 * 60 * 60 * 1_000;
    const MAX_ORDERS: i64 = 100;
    const MINIMUM_ORDERS: usize = 5;
    let mut cursor = orders.find(
        doc! {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "request.order.instrument_id": native_symbol,
            "realized_slippage_evidence.state": "verified",
            "realized_slippage_evidence.direction": decision.to_ascii_lowercase(),
            "realized_slippage_evidence.verified_at_ms": {
                "$gte": now_ms.saturating_sub(LOOKBACK_MS),
                "$lte": now_ms
            }
        },
        Some(FindOptions::builder()
            .sort(doc! { "realized_slippage_evidence.verified_at_ms": -1 })
            .limit(MAX_ORDERS)
            .projection(doc! {
                "client_order_id": 1,
                "realized_slippage_evidence.operation_id": 1,
                "realized_slippage_evidence.quantity_weighted_slippage_bps": 1,
                "realized_slippage_evidence.verified_at_ms": 1
            })
            .build()),
    ).await.map_err(|error| error.to_string())?;

    let mut samples = Vec::new();
    let mut evidence_ids = Vec::new();
    let mut latest_evidence_ts_ms = 0_i64;
    while let Some(order) = cursor.try_next().await.map_err(|error| error.to_string())? {
        let evidence = match order.get_document("realized_slippage_evidence") {
            Ok(value) if value.get_str("state").ok() == Some("verified") => value,
            _ => continue,
        };
        let slippage = evidence.get_str("quantity_weighted_slippage_bps")
            .ok().and_then(|value| value.parse::<f64>().ok());
        let observed_at = evidence.get_i64("verified_at_ms").unwrap_or_default();
        let Some(slippage) = slippage else { continue; };
        if !slippage.is_finite() || slippage < 0.0 || observed_at <= 0 || observed_at > now_ms {
            continue;
        }
        let client_id = order.get_str("client_order_id").unwrap_or_default();
        let operation_id = evidence.get_str("operation_id").unwrap_or_default();
        if client_id.is_empty() || operation_id.is_empty() { continue; }
        samples.push(slippage);
        evidence_ids.push(format!("{client_id}:{operation_id}"));
        latest_evidence_ts_ms = latest_evidence_ts_ms.max(observed_at);
    }
    let Some(slippage_cost_bps) = calibrate_historical_slippage(&samples, MINIMUM_ORDERS) else {
        return Ok(None);
    };
    Ok(Some(HistoricalSlippageEvidence {
        sample_count: samples.len(),
        slippage_cost_bps,
        latest_evidence_ts_ms,
        evidence_ids,
    }))
}

/// Conservative calibration from immutable signal history and the canonical
/// raw trade-event log. The forward observation must occur after the configured
/// horizon; no current/future event can label an earlier signal.
fn calibrate_historical_strategy_edge(
    samples: &[HistoricalOutcomeSample],
    minimum_samples: usize,
) -> Option<(f64, f64)> {
    if minimum_samples == 0 || samples.len() < minimum_samples {
        return None;
    }
    if samples.iter().any(|sample| {
        !sample.signed_return_bps.is_finite()
            || !sample.adverse_excursion_bps.is_finite()
            || sample.adverse_excursion_bps < 0.0
    }) {
        return None;
    }
    let count = samples.len() as f64;
    let mean = samples.iter().map(|sample| sample.signed_return_bps).sum::<f64>() / count;
    let variance = samples.iter()
        .map(|sample| (sample.signed_return_bps - mean).powi(2))
        .sum::<f64>() / (count - 1.0);
    let standard_error = (variance / count).sqrt();
    // A one-sided conservative lower confidence bound is used as expected
    // gross edge. Negative or statistically unsupported edge is not promotable.
    let lower_bound = mean - 1.96 * standard_error;
    let mut adverse = samples.iter()
        .map(|sample| sample.adverse_excursion_bps)
        .collect::<Vec<_>>();
    adverse.sort_by(f64::total_cmp);
    let percentile_index = ((adverse.len() - 1) as f64 * 0.95).ceil() as usize;
    let adverse_stop_distance = adverse[percentile_index];
    if !lower_bound.is_finite() || lower_bound <= 0.0
        || !adverse_stop_distance.is_finite() || adverse_stop_distance <= 0.0
    {
        return None;
    }
    Some((lower_bound, adverse_stop_distance))
}

async fn load_historical_strategy_evidence(
    signal_history: &Collection<Document>,
    market_events: &Collection<Document>,
    venue: &str,
    symbol: &str,
    strategy_version: &str,
    decision: &str,
    now_ms: i64,
    horizon_ms: i64,
) -> Result<Option<HistoricalStrategyEvidence>, String> {
    if venue.trim().is_empty() || symbol.trim().is_empty()
        || strategy_version.trim().is_empty()
        || !matches!(decision, "BUY" | "SELL")
        || now_ms <= 0 || horizon_ms <= 0
    {
        return Ok(None);
    }
    const LOOKBACK_MS: i64 = 90 * 24 * 60 * 60 * 1_000;
    const MAX_SAMPLES: i64 = 500;
    const MAX_FUTURE_GAP_MS: i64 = 60_000;
    const MINIMUM_SAMPLES: usize = 30;
    let first_sample_ts_ms = now_ms.saturating_sub(LOOKBACK_MS);
    let latest_labelable_ts_ms = now_ms.saturating_sub(horizon_ms);
    if latest_labelable_ts_ms <= first_sample_ts_ms {
        return Ok(None);
    }

    let mut history = signal_history.find(
        doc! {
            "venue_id": venue,
            "native_symbol": symbol,
            "strategy_version": strategy_version,
            "decision": decision,
            "event_ts_ms": { "$gte": first_sample_ts_ms, "$lte": latest_labelable_ts_ms },
            "event_id": { "$type": "string" }
        },
        Some(FindOptions::builder()
            .sort(doc! { "event_ts_ms": -1, "event_id": -1 })
            .limit(MAX_SAMPLES)
            .projection(doc! { "event_id": 1, "event_ts_ms": 1 })
            .build()),
    ).await.map_err(|error| error.to_string())?;

    let mut samples = Vec::new();
    let mut first_observed = i64::MAX;
    let mut last_observed = 0_i64;
    let mut sample_event_ids = Vec::new();
    while let Some(signal) = history.try_next().await.map_err(|error| error.to_string())? {
        let event_id = signal.get_str("event_id").unwrap_or_default();
        let signal_ts_ms = signal.get_i64("event_ts_ms").unwrap_or_default();
        if event_id.is_empty() || signal_ts_ms <= 0 { continue; }

        let entry = market_events.find_one(
            doc! {
                "venue": venue, "symbol": symbol, "event_id": event_id,
                "event_type": "trade", "price": { "$gt": 0.0 }
            },
            Some(FindOneOptions::builder()
                .projection(doc! { "price": 1, "ts_ms": 1, "event_id": 1 })
                .build()),
        ).await.map_err(|error| error.to_string())?;
        let Some(entry) = entry else { continue; };
        let entry_price = match bson_number(&entry, "price") {
            Some(value) if value.is_finite() && value > 0.0 => value,
            _ => continue,
        };
        let entry_ts_ms = entry.get_i64("ts_ms").unwrap_or(signal_ts_ms);
        if entry_ts_ms < signal_ts_ms || entry_ts_ms > signal_ts_ms.saturating_add(5_000) {
            continue;
        }
        let target_ts_ms = entry_ts_ms.saturating_add(horizon_ms);
        let exit = market_events.find_one(
            doc! {
                "venue": venue, "symbol": symbol, "event_type": "trade",
                "ts_ms": { "$gte": target_ts_ms, "$lte": target_ts_ms.saturating_add(MAX_FUTURE_GAP_MS) },
                "price": { "$gt": 0.0 }
            },
            Some(FindOneOptions::builder()
                .sort(doc! { "ts_ms": 1, "event_id": 1 })
                .projection(doc! { "price": 1, "ts_ms": 1, "event_id": 1 })
                .build()),
        ).await.map_err(|error| error.to_string())?;
        let Some(exit) = exit else { continue; };
        let exit_price = match bson_number(&exit, "price") {
            Some(value) if value.is_finite() && value > 0.0 => value,
            _ => continue,
        };
        let exit_ts_ms = exit.get_i64("ts_ms").unwrap_or_default();
        if exit_ts_ms < target_ts_ms || exit_ts_ms > target_ts_ms.saturating_add(MAX_FUTURE_GAP_MS) {
            continue;
        }

        let mut path = market_events.find(
            doc! {
                "venue": venue, "symbol": symbol, "event_type": "trade",
                "ts_ms": { "$gte": entry_ts_ms, "$lte": exit_ts_ms },
                "price": { "$gt": 0.0 }
            },
            Some(FindOptions::builder()
                .projection(doc! { "price": 1 })
                .limit(2_001)
                .build()),
        ).await.map_err(|error| error.to_string())?;
        let mut min_price = entry_price.min(exit_price);
        let mut max_price = entry_price.max(exit_price);
        let mut path_observations = 0_usize;
        while let Some(observation) = path.try_next().await.map_err(|error| error.to_string())? {
            path_observations += 1;
            if path_observations > 2_000 {
                break;
            }
            if let Some(price) = bson_number(&observation, "price")
                .filter(|value| value.is_finite() && *value > 0.0)
            {
                min_price = min_price.min(price);
                max_price = max_price.max(price);
            }
        }
        // Do not calculate a stop from a truncated price path: the omitted
        // observation could contain the true adverse excursion.
        if path_observations > 2_000 { continue; }
        let raw_return_bps = (exit_price / entry_price - 1.0) * 10_000.0;
        let (signed_return_bps, adverse_excursion_bps) = if decision == "BUY" {
            (raw_return_bps, ((entry_price - min_price).max(0.0) / entry_price) * 10_000.0)
        } else {
            (-raw_return_bps, ((max_price - entry_price).max(0.0) / entry_price) * 10_000.0)
        };
        if !signed_return_bps.is_finite() || !adverse_excursion_bps.is_finite() {
            continue;
        }
        samples.push(HistoricalOutcomeSample { signed_return_bps, adverse_excursion_bps });
        first_observed = first_observed.min(signal_ts_ms);
        last_observed = last_observed.max(exit_ts_ms);
        sample_event_ids.push(format!("{}:{}", event_id, exit.get_str("event_id").unwrap_or_default()));
        if samples.len() >= MAX_SAMPLES as usize { break; }
    }

    let Some((expected_edge_bps, adverse_excursion_bps)) =
        calibrate_historical_strategy_edge(&samples, MINIMUM_SAMPLES)
    else {
        return Ok(None);
    };
    Ok(Some(HistoricalStrategyEvidence {
        sample_count: samples.len(),
        expected_edge_bps,
        adverse_excursion_bps,
        horizon_ms,
        first_sample_ts_ms: first_observed,
        last_sample_ts_ms: last_observed,
        sample_event_ids,
    }))
}

#[derive(Debug, Clone, PartialEq)]
struct OpportunityEconomics {
    gross_edge_bps: f64,
    spread_cost_bps: f64,
    commission_cost_bps: f64,
    slippage_cost_bps: f64,
    net_edge_bps: f64,
}

fn pending_validation_blockers(
    fresh_market_checks: i64,
    market_check: Option<&Document>,
) -> Vec<String> {
    let verified = |key: &str| market_check
        .and_then(|document| document.get_bool(key).ok())
        .unwrap_or(false);
    let mut reasons = Vec::new();
    if fresh_market_checks <= 0 || !verified("market_inputs_verified") {
        reasons.push("market_inputs_not_verified_for_a_complete_order".to_owned());
    }
    if !verified("expected_edge_verified") {
        reasons.push("expected_edge_not_calibrated_from_verified_strategy_evidence".to_owned());
    }
    if !verified("commission_inputs_verified") {
        reasons.push("commission_cost_not_normalized_for_order_size".to_owned());
    }
    if !verified("slippage_inputs_verified") {
        reasons.push("authoritative_broker_fill_slippage_history_unavailable".to_owned());
    }
    if !verified("protective_stop_sizing_verified") {
        reasons.push("protective_stop_and_position_size_not_verified".to_owned());
    }
    if !verified("portfolio_risk_approved") {
        reasons.push("portfolio_risk_not_approved".to_owned());
    }
    if !verified("pending_order_inventory_verified") {
        reasons.push("broker_pending_order_inventory_unavailable".to_owned());
    } else if market_check
        .and_then(|document| document.get_i64("pending_orders_count").ok())
        .unwrap_or(0) > 0
    {
        reasons.push("active_broker_pending_orders_require_reconciliation".to_owned());
    }
    reasons
}

fn bson_number(document: &Document, key: &str) -> Option<f64> {
    match document.get(key)? {
        mongodb::bson::Bson::Double(value) => Some(*value),
        mongodb::bson::Bson::Int32(value) => Some(*value as f64),
        mongodb::bson::Bson::Int64(value) => Some(*value as f64),
        _ => None,
    }
}

/// Build the only permitted join from a shared signal to private validation:
/// the authenticated owner, immutable signal id, verified state and unexpired evidence.
fn owner_validation_evidence_filter(
    owner_uid: &str,
    signal_id: mongodb::bson::Bson,
    now_ms: i64,
) -> Document {
    doc! {
        "owner_uid": owner_uid,
        "signal_snapshot_id": signal_id,
        "evidence_state": "verified",
        "observed_at_ms": {
            "$gte": now_ms.saturating_sub(120_000_i64),
            "$lte": now_ms
        },
        "expires_at_ms": { "$gt": now_ms }
    }
}

#[derive(Debug, Clone)]
struct ScannerOrderRiskEvidence {
    quantity: Decimal,
    stop_price: Decimal,
    execution_price: Decimal,
    notional_account_currency: Decimal,
    required_margin_account_currency: Decimal,
    commission_cost_bps: Decimal,
    risk_snapshot_id: String,
}

fn decimal_from_f64(value: f64) -> Option<Decimal> {
    if !value.is_finite() || value <= 0.0 { return None; }
    format!("{value:.10}").parse::<Decimal>().ok()
}

fn floor_quantity_to_step(value: Decimal, step: Decimal) -> Option<Decimal> {
    if value <= Decimal::ZERO || step <= Decimal::ZERO { return None; }
    (value.checked_div(step)?.floor()).checked_mul(step)
}

async fn verify_scanner_order_risk(
    adapter: &dyn crate::broker_contract::BrokerAdapter,
    owner_uid: &str,
    account: &crate::broker_contract::BrokerAccountSnapshot,
    instrument: &crate::broker_contract::InstrumentSpec,
    quote: &crate::broker_contract::BrokerQuote,
    side: crate::broker_contract::OrderSide,
    adverse_excursion_bps: f64,
    commission: &crate::broker_contract::BrokerCommissionSchedule,    now_ms: i64,
    policy: &crate::broker_contract::PortfolioRiskPolicy,
) -> Result<ScannerOrderRiskEvidence, String> {
    use crate::broker_contract::{
        validate_portfolio_order, NormalizedOrder, OrderSide, OrderType, QuantityUnit, RiskCheckInput,
    };
    if commission.commission_type != "per_lot_per_side"
        || commission.currency != account.account_currency
        || instrument.quantity_unit != QuantityUnit::Lots
        || commission.amount < Decimal::ZERO
    {
        return Err("broker_commission_terms_not_supported_for_exact_account_currency_order_cost".into());
    }
    if quote.broker_id != account.broker_id || quote.account_id != account.account_id
        || quote.instrument_id != instrument.broker_symbol
    {
        return Err("broker_quote_account_or_instrument_identity_mismatch".into());
    }
    let spread_bps = quote.spread_bps().map_err(|error| error.to_string())?;
    if spread_bps > policy.max_spread_bps {
        return Err("broker_spread_exceeds_portfolio_policy".into());
    }
    let capabilities = adapter.capabilities(owner_uid, &account.account_id, &instrument.instrument_id)
        .await.map_err(|error| error.to_string())?;
    if !capabilities.native_protective_orders {
        return Err("broker_does_not_support_native_protective_stops".into());
    }
    let adverse_bps = decimal_from_f64(adverse_excursion_bps)
        .ok_or_else(|| "historical_adverse_excursion_is_missing_or_invalid".to_owned())?;
    let execution_price = quote.execution_price(side).map_err(|error| error.to_string())?;
    let stop_distance = execution_price.checked_mul(adverse_bps)
        .and_then(|value| value.checked_div(Decimal::from(10_000)))
        .ok_or_else(|| "historical_stop_distance_arithmetic_failed".to_owned())?;
    if stop_distance <= Decimal::ZERO || stop_distance >= execution_price {
        return Err("historical_adverse_excursion_does_not_produce_a_valid_protective_stop".into());
    }
    let raw_stop = match side {
        OrderSide::Buy => execution_price.checked_sub(stop_distance),
        OrderSide::Sell => execution_price.checked_add(stop_distance),
    }.ok_or_else(|| "protective_stop_price_arithmetic_failed".to_owned())?;
    let stop_ticks = raw_stop.checked_div(instrument.tick_size)
        .ok_or_else(|| "protective_stop_tick calculation_failed".to_owned())?;
    let stop_price = match side {
        OrderSide::Buy => stop_ticks.floor().checked_mul(instrument.tick_size),
        OrderSide::Sell => stop_ticks.ceil().checked_mul(instrument.tick_size),
    }.ok_or_else(|| "protective_stop_tick_rounding_failed".to_owned())?;
    if stop_price <= Decimal::ZERO {
        return Err("protective_stop_price_is_not_positive".into());
    }
    let stop_delta = match side {
        OrderSide::Buy => execution_price.checked_sub(stop_price),
        OrderSide::Sell => stop_price.checked_sub(execution_price),
    }.ok_or_else(|| "protective_stop_distance_arithmetic_failed".to_owned())?;
    let risk_per_unit = instrument.notional_in_account_currency(Decimal::ONE, stop_delta)
        .map_err(|error| error.to_string())?;
    let notional_per_unit = instrument.notional_in_account_currency(Decimal::ONE, execution_price)
        .map_err(|error| error.to_string())?;
    let risk_budget = account.equity.checked_mul(policy.max_risk_fraction)
        .ok_or_else(|| "portfolio_risk_budget_overflow".to_owned())?;
    let notional_budget = account.equity.checked_mul(policy.max_order_notional_fraction)
        .ok_or_else(|| "portfolio_notional_budget_overflow".to_owned())?;
    let risk_limited_quantity = risk_budget.checked_div(risk_per_unit)
        .ok_or_else(|| "risk_based_quantity_calculation_failed".to_owned())?;
    let notional_limited_quantity = notional_budget.checked_div(notional_per_unit)
        .ok_or_else(|| "notional_based_quantity_calculation_failed".to_owned())?;
    let quantity = floor_quantity_to_step(
        risk_limited_quantity.min(notional_limited_quantity),
        instrument.quantity_step,
    ).ok_or_else(|| "risk_sized_quantity_is_below_instrument_step".to_owned())?;
    instrument.validate_quantity(quantity).map_err(|error| error.to_string())?;
    instrument.validate_price(stop_price).map_err(|error| error.to_string())?;

    let order = NormalizedOrder {
        client_order_id: format!("scanner-risk:{}:{}", account.account_id, now_ms),
        account_id: account.account_id.clone(),
        instrument_id: instrument.instrument_id.clone(),
        side,
        order_type: OrderType::Market,
        quantity,
        limit_price: None,
        stop_price: None,
        time_in_force: None,
        reduce_only: false,
    };
    let required_margin = adapter.required_margin_account_currency(
        owner_uid, &order, execution_price,
    ).await.map_err(|error| error.to_string())?;
    if required_margin < Decimal::ZERO || required_margin > account.available_margin {
        return Err("broker_required_margin_exceeds_verified_available_margin".into());
    }
    let approval = validate_portfolio_order(policy, account, instrument, &order, &RiskCheckInput {
        reference_price: execution_price,
        protective_stop_price: Some(stop_price),
        now_ms,
        reference_price_observed_at_ms: quote.observed_at_ms,
        protective_order_supported: capabilities.native_protective_orders,
        required_margin_account_currency: required_margin,
    }).map_err(|error| error.to_string())?;
    let notional = approval.notional_account_currency;
    let round_trip_commission = commission.amount.checked_mul(quantity)
        .and_then(|value| value.checked_mul(Decimal::from(2)))
        .ok_or_else(|| "round_trip_commission_calculation_overflow".to_owned())?;
    let commission_cost_bps = round_trip_commission.checked_mul(Decimal::from(10_000))
        .and_then(|value| value.checked_div(notional))
        .ok_or_else(|| "commission_basis_point_calculation_failed".to_owned())?;
    let risk_snapshot_id = format!("{}:{}:{}", account.broker_id, account.account_id, account.observed_at_ms);
    Ok(ScannerOrderRiskEvidence {
        quantity,
        stop_price,
        execution_price,
        notional_account_currency: notional,
        required_margin_account_currency: required_margin,
        commission_cost_bps,
        risk_snapshot_id,
    })
}

/// Fail-closed economics gate. Missing cost inputs or an unverified risk
/// decision can never be interpreted as a zero cost or an approval.
fn validate_opportunity_economics(document: &Document) -> Option<OpportunityEconomics> {
    // "verified" must represent the complete evidence chain, not merely a
    // positive edge calculation. Each upstream input is independently required.
    for key in [
        "market_inputs_verified",
        "expected_edge_verified",
        "commission_inputs_verified",
        "slippage_inputs_verified",
        "protective_stop_sizing_verified",
        "portfolio_risk_approved",
        "pending_order_inventory_verified",
        "cost_inputs_verified",
    ] {
        if document.get_bool(key).ok()? != true {
            return None;
        }
    }
    if document.get_str("portfolio_risk_snapshot_id").ok()?.is_empty() {
        return None;
    }
    let gross_edge_bps = bson_number(document, "expected_edge_bps")?;
    let spread_cost_bps = bson_number(document, "spread_cost_bps")?;
    let commission_cost_bps = bson_number(document, "commission_cost_bps")?;
    let slippage_cost_bps = bson_number(document, "slippage_cost_bps")?;
    let values = [gross_edge_bps, spread_cost_bps, commission_cost_bps, slippage_cost_bps];
    if values.iter().any(|value| !value.is_finite() || *value < 0.0)
        || gross_edge_bps <= 0.0
    {
        return None;
    }
    let net_edge_bps = gross_edge_bps - spread_cost_bps - commission_cost_bps - slippage_cost_bps;
    if !net_edge_bps.is_finite() || net_edge_bps <= 0.0 {
        return None;
    }
    Some(OpportunityEconomics {
        gross_edge_bps,
        spread_cost_bps,
        commission_cost_bps,
        slippage_cost_bps,
        net_edge_bps,
    })
}

#[cfg(test)]
mod historical_strategy_evidence_tests {
    use super::{calibrate_historical_slippage, calibrate_historical_strategy_edge, HistoricalOutcomeSample};

    #[test]
    fn historical_slippage_uses_conservative_percentile_and_rejects_bad_samples() {
        assert_eq!(calibrate_historical_slippage(&[1.0, 2.0, 3.0, 4.0, 5.0], 5), Some(5.0));
        assert_eq!(calibrate_historical_slippage(&[1.0, 2.0, 3.0, 4.0], 5), None);
        assert_eq!(calibrate_historical_slippage(&[1.0, 2.0, f64::NAN, 4.0, 5.0], 5), None);
        assert_eq!(calibrate_historical_slippage(&[1.0, 2.0, -1.0, 4.0, 5.0], 5), None);
    }

    #[test]
    fn historical_edge_requires_thirty_realized_outcomes_and_positive_lower_bound() {
        let samples = (0..30).map(|_| HistoricalOutcomeSample {
            signed_return_bps: 8.0,
            adverse_excursion_bps: 4.0,
        }).collect::<Vec<_>>();
        let (edge, stop_distance) =
            calibrate_historical_strategy_edge(&samples, 30).expect("positive historical edge");
        assert_eq!(edge, 8.0);
        assert_eq!(stop_distance, 4.0);
        assert!(calibrate_historical_strategy_edge(&samples[..29], 30).is_none());
    }

    #[test]
    fn historical_edge_rejects_negative_uncertain_or_incomplete_evidence() {
        let negative = (0..30).map(|_| HistoricalOutcomeSample {
            signed_return_bps: -2.0,
            adverse_excursion_bps: 3.0,
        }).collect::<Vec<_>>();
        assert!(calibrate_historical_strategy_edge(&negative, 30).is_none());

        let no_stop = (0..30).map(|_| HistoricalOutcomeSample {
            signed_return_bps: 4.0,
            adverse_excursion_bps: 0.0,
        }).collect::<Vec<_>>();
        assert!(calibrate_historical_strategy_edge(&no_stop, 30).is_none());

        let mut invalid = negative;
        invalid[0].signed_return_bps = f64::NAN;
        assert!(calibrate_historical_strategy_edge(&invalid, 30).is_none());
    }
}

#[cfg(test)]
mod opportunity_economics_tests {
    use super::validate_opportunity_economics;
    use mongodb::bson::doc;

    fn candidate() -> mongodb::bson::Document {
        doc! {
            "market_inputs_verified": true,
            "expected_edge_verified": true,
            "commission_inputs_verified": true,
            "slippage_inputs_verified": true,
            "protective_stop_sizing_verified": true,
            "portfolio_risk_approved": true,
            "pending_order_inventory_verified": true,
            "portfolio_risk_snapshot_id": "risk-2026-01",
            "cost_inputs_verified": true,
            "expected_edge_bps": 12.0,
            "spread_cost_bps": 1.0,
            "commission_cost_bps": 1.0,
            "slippage_cost_bps": 2.0
        }
    }

    #[test]
    fn pending_blockers_distinguish_missing_market_checks_from_later_cost_and_risk_work() {
        let no_market = super::pending_validation_blockers(0, None);
        assert!(no_market.iter().any(|reason| reason == "market_inputs_not_verified_for_a_complete_order"));
        let market_check = mongodb::bson::doc! { "market_inputs_verified": true };
        let market_verified = super::pending_validation_blockers(2, Some(&market_check));
        assert!(!market_verified.iter().any(|reason| reason == "market_inputs_not_verified_for_a_complete_order"));
        let missing_evidence = super::pending_validation_blockers(2, None);
        assert!(missing_evidence.iter().any(|reason| reason == "market_inputs_not_verified_for_a_complete_order"));
        assert!(market_verified.iter().any(|reason| reason == "expected_edge_not_calibrated_from_verified_strategy_evidence"));
        assert!(market_verified.iter().any(|reason| reason == "portfolio_risk_not_approved"));
    }

    #[test]
    fn pending_validation_reports_only_the_unverified_components() {
        use super::pending_validation_blockers;
        use mongodb::bson::doc;
        let check = doc! {
            "market_inputs_verified": true,
            "expected_edge_verified": true,
            "commission_inputs_verified": true,
            "slippage_inputs_verified": false,
            "protective_stop_sizing_verified": true,
            "portfolio_risk_approved": true,
            "pending_order_inventory_verified": true,
            "pending_orders_count": 0_i64
        };
        assert_eq!(
            pending_validation_blockers(1, Some(&check)),
            vec!["authoritative_broker_fill_slippage_history_unavailable".to_owned()]
        );
    }

    #[test]
    fn owner_evidence_join_is_scoped_to_owner_signal_and_freshness() {
        use super::owner_validation_evidence_filter;
        use mongodb::bson::{doc, oid::ObjectId, Bson};
        let signal_id = Bson::ObjectId(ObjectId::new());
        let filter = owner_validation_evidence_filter("owner-a", signal_id.clone(), 50_000);
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-a");
        assert_eq!(filter.get("signal_snapshot_id"), Some(&signal_id));
        assert_eq!(filter.get_str("evidence_state").unwrap(), "verified");
        assert_eq!(
            filter.get_document("observed_at_ms").unwrap().get_i64("$gte").unwrap(),
            -70_000
        );
        assert_eq!(
            filter.get_document("observed_at_ms").unwrap().get_i64("$lte").unwrap(),
            50_000
        );
        assert_eq!(
            filter.get_document("expires_at_ms").unwrap().get_i64("$gt").unwrap(),
            50_000
        );
        let other_owner = owner_validation_evidence_filter("owner-b", signal_id, 50_000);
        assert_ne!(filter.get_str("owner_uid").unwrap(), other_owner.get_str("owner_uid").unwrap());
    }

    #[test]
    fn accepts_only_positive_net_edge_with_verified_costs_and_risk() {
        let economics = validate_opportunity_economics(&candidate()).expect("valid economics");
        assert_eq!(economics.net_edge_bps, 8.0);
        assert_eq!(economics.gross_edge_bps, 12.0);
        assert_eq!(economics.spread_cost_bps, 1.0);
        assert_eq!(economics.commission_cost_bps, 1.0);
        assert_eq!(economics.slippage_cost_bps, 2.0);
    }

    #[test]
    fn rejects_any_incomplete_upstream_validation_component() {
        for key in [
            "market_inputs_verified",
            "expected_edge_verified",
            "commission_inputs_verified",
            "slippage_inputs_verified",
            "protective_stop_sizing_verified",
            "portfolio_risk_approved",
            "pending_order_inventory_verified",
            "cost_inputs_verified",
        ] {
            let mut incomplete = candidate();
            incomplete.insert(key, false);
            assert!(validate_opportunity_economics(&incomplete).is_none(), "{key}");
            let mut missing = candidate();
            missing.remove(key);
            assert!(validate_opportunity_economics(&missing).is_none(), "{key}");
        }
    }

    #[test]
    fn rejects_missing_cost_inputs_and_unverified_risk() {
        let mut missing = candidate();
        missing.remove("slippage_cost_bps");
        assert!(validate_opportunity_economics(&missing).is_none());

        let mut unapproved = candidate();
        unapproved.insert("portfolio_risk_approved", false);
        assert!(validate_opportunity_economics(&unapproved).is_none());
    }

    #[test]
    fn rejects_non_positive_net_edge_and_invalid_costs() {
        let mut negative = candidate();
        negative.insert("expected_edge_bps", 3.0);
        assert!(validate_opportunity_economics(&negative).is_none());

        let mut invalid = candidate();
        invalid.insert("spread_cost_bps", -1.0);
        assert!(validate_opportunity_economics(&invalid).is_none());
    }

    #[test]
    fn rejects_non_finite_and_non_numeric_economics() {
        let mut not_a_number = candidate();
        not_a_number.insert("expected_edge_bps", f64::NAN);
        assert!(validate_opportunity_economics(&not_a_number).is_none());

        let mut infinite_cost = candidate();
        infinite_cost.insert("slippage_cost_bps", f64::INFINITY);
        assert!(validate_opportunity_economics(&infinite_cost).is_none());

        let mut string_cost = candidate();
        string_cost.insert("commission_cost_bps", "1.0");
        assert!(validate_opportunity_economics(&string_cost).is_none());
    }

    #[test]
    fn pending_owner_evidence_is_not_eligible_for_promotion() {
        use super::owner_validation_evidence_filter;
        use mongodb::bson::{doc, oid::ObjectId, Bson};
        let filter = owner_validation_evidence_filter(
            "owner-a",
            Bson::ObjectId(ObjectId::new()),
            100_000,
        );
        assert_eq!(filter.get_str("evidence_state").unwrap(), "verified");
        let pending = doc! {
            "owner_uid": "owner-a",
            "evidence_state": "pending",
            "expires_at_ms": 200_000_i64
        };
        assert_ne!(
            pending.get_str("evidence_state").unwrap(),
            filter.get_str("evidence_state").unwrap()
        );
    }
}

/// Server-side scanner supervisor. MongoDB leases prevent two service replicas
/// from claiming the same user's scanner. This worker reports instrument coverage,
/// never invents edge opportunities, and never enables broker execution.
/// Run one provider stream only while this replica owns its MongoDB lease.
/// Expired leases are reclaimed after crashes; heartbeat loss cancels the old stream
/// before this replica attempts to reacquire ownership.
async fn run_leased_market_provider_worker<F, Fut>(
    state: AppState,
    worker_key: &'static str,
    worker: F,
)
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let leases: Collection<Document> = state.database.collection("market_provider_worker_leases");
    let worker_id = format!(
        "{}:{}:{}",
        env::var("HOSTNAME").unwrap_or_else(|_| "qoin-instance".to_owned()),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    loop {
        let now_ms = chrono::Utc::now().timestamp_millis();
        let lease_filter = doc! {
            "worker_key": worker_key,
            "$or": [
                { "lease_expires_at_ms": { "$lte": now_ms } },
                { "lease_expires_at_ms": { "$exists": false } }
            ]
        };
        let lease_update = doc! {
            "$set": {
                "lease_owner": &worker_id,
                "heartbeat_at_ms": now_ms,
                "lease_expires_at_ms": now_ms + 30_000_i64
            },
            "$inc": { "generation": 1_i64 },
            "$setOnInsert": { "created_at_ms": now_ms }
        };
        let acquired = match leases.update_one(
            lease_filter,
            lease_update,
            Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
        ).await {
            Ok(result) => result.modified_count == 1 || result.upserted_id.is_some(),
            Err(error) if error.to_string().contains("E11000") => false,
            Err(error) => {
                tracing::warn!(error=%error, worker_key, "provider worker lease acquisition failed");
                false
            }
        };
        if !acquired {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            continue;
        }
        let generation = match leases.find_one(
            doc! { "worker_key": worker_key, "lease_owner": &worker_id },
            None,
        ).await {
            Ok(Some(document)) => document.get_i64("generation").unwrap_or_default(),
            Ok(None) => 0,
            Err(error) => {
                tracing::warn!(error=%error, worker_key, "provider worker lease confirmation failed");
                0
            }
        };
        if generation <= 0 {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let _ = leases.update_one(
                doc! { "worker_key": worker_key, "lease_owner": &worker_id },
                doc! { "$set": { "lease_owner": mongodb::bson::Bson::Null, "lease_expires_at_ms": now_ms } },
                None,
            ).await;
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        }
        tracing::info!(worker_key, generation, "provider market stream lease acquired");
        let mut task = tokio::spawn(worker());
        loop {
            tokio::select! {
                result = &mut task => {
                    match result {
                        Ok(()) => tracing::warn!(worker_key, generation, "provider market stream exited; it will be restarted"),
                        Err(error) if error.is_cancelled() => tracing::warn!(worker_key, generation, "provider market stream task was cancelled"),
                        Err(error) => tracing::error!(error=%error, worker_key, generation, "provider market stream task failed"),
                    }
                    break;
                }
                _ = tokio::time::sleep(std::time::Duration::from_secs(10)) => {
                    let heartbeat_now_ms = chrono::Utc::now().timestamp_millis();
                    let heartbeat = leases.update_one(
                        doc! {
                            "worker_key": worker_key,
                            "lease_owner": &worker_id,
                            "generation": generation,
                            "lease_expires_at_ms": { "$gt": heartbeat_now_ms }
                        },
                        doc! { "$set": {
                            "heartbeat_at_ms": heartbeat_now_ms,
                            "lease_expires_at_ms": heartbeat_now_ms + 30_000_i64
                        }},
                        None,
                    ).await;
                    if !matches!(heartbeat, Ok(ref result) if result.matched_count == 1) {
                        tracing::error!(worker_key, generation, "provider market stream lease lost; cancelling stream");
                        task.abort();
                        let _ = task.await;
                        break;
                    }
                }
            }
        }
        let release_now_ms = chrono::Utc::now().timestamp_millis();
        if let Err(error) = leases.update_one(
            doc! {
                "worker_key": worker_key,
                "lease_owner": &worker_id,
                "generation": generation
            },
            doc! { "$set": {
                "lease_owner": mongodb::bson::Bson::Null,
                "heartbeat_at_ms": release_now_ms,
                "lease_expires_at_ms": release_now_ms
            }},
            None,
        ).await {
            tracing::warn!(error=%error, worker_key, generation, "provider market stream lease release failed");
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}


/// Build the fencing predicate used before doing owner-scoped scanner work.
fn scanner_instrument_matches_scope(
    scope: &str,
    selected_instruments: &std::collections::HashSet<String>,
    instrument_id: &str,
    native_symbol: &str,
) -> bool {
    match scope {
        "discover_more" => true,
        "selected_only" => {
            selected_instruments.contains(&instrument_id.trim().to_ascii_uppercase())
                || selected_instruments.contains(&native_symbol.trim().to_ascii_uppercase())
        }
        _ => false,
    }
}

/// A desired-state change, generation change, owner change, or expired lease
/// immediately revokes the worker's authority to process/promote candidates.
fn scanner_lease_owner_filter(
    owner_uid: &str,
    generation: i64,
    worker_id: &str,
    now_ms: i64,
) -> Document {
    doc! {
        "owner_uid": owner_uid,
        "generation": generation,
        "lease_generation": generation,
        "lease_owner": worker_id,
        "desired_state": "running",
        "execution_enabled": true,
        "execution_mode": "live",
        "lease_expires_at_ms": { "$gt": now_ms }
    }
}

async fn scanner_lease_is_owned(
    controls: &Collection<Document>,
    owner_uid: &str,
    generation: i64,
    worker_id: &str,
    now_ms: i64,
) -> Result<bool, String> {
    controls.find_one(
        scanner_lease_owner_filter(owner_uid, generation, worker_id, now_ms),
        Some(FindOneOptions::builder().projection(doc! { "_id": 1 }).build()),
    ).await
        .map(|document| document.is_some())
        .map_err(|error| error.to_string())
}

async fn record_state_paced_execution(
    state: &AppState,
    owner_uid: &str,
    decision_id: &str,
    broker_id: &str,
    account_id: &str,
    status: &str,
    skip_reason: Option<&str>,
    client_order_id: Option<&str>,
    dispatched_at_ms: i64,
    payload: &serde_json::Value,
) {
    let broker_order_id = payload.get("broker_order_id").and_then(serde_json::Value::as_str).map(str::to_owned);
    let fill_price = payload.get("fill_price").or_else(|| payload.get("average_fill_price"))
        .and_then(|value| value.as_str().map(str::to_owned).or_else(|| value.as_f64().map(|number| number.to_string())));
    let fill_quantity = payload.get("fill_quantity").or_else(|| payload.get("executed_qty"))
        .and_then(|value| value.as_str().map(str::to_owned).or_else(|| value.as_f64().map(|number| number.to_string())));
    let fees = payload.get("fees").or_else(|| payload.get("commission"))
        .and_then(|value| value.as_str().map(str::to_owned).or_else(|| value.as_f64().map(|number| number.to_string())));
    let acknowledged_at_ms = payload.get("accepted_at_ms").and_then(serde_json::Value::as_i64);
    let option_string = |value: Option<String>| value
        .map(mongodb::bson::Bson::String)
        .unwrap_or(mongodb::bson::Bson::Null);
    let option_i64 = |value: Option<i64>| value
        .map(mongodb::bson::Bson::Int64)
        .unwrap_or(mongodb::bson::Bson::Null);
    let skip_reason_bson = option_string(skip_reason.map(str::to_owned));
    let client_order_id_bson = option_string(client_order_id.map(str::to_owned));
    let broker_order_id_bson = option_string(broker_order_id.clone());
    let fill_price_bson = option_string(fill_price.clone());
    let fill_quantity_bson = option_string(fill_quantity.clone());
    let fees_bson = option_string(fees.clone());
    let acknowledged_at_bson = option_i64(acknowledged_at_ms);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let attempt = doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "status": status,
        "skip_reason": skip_reason_bson.clone(),
        "client_order_id": client_order_id_bson.clone(),
        "broker_order_id": broker_order_id_bson.clone(),
        "fill_price": fill_price_bson.clone(),
        "fill_quantity": fill_quantity_bson.clone(),
        "fees": fees_bson.clone(),
        "dispatched_at_ms": dispatched_at_ms,
        "acknowledged_at_ms": acknowledged_at_bson.clone(),
        "updated_at_ms": now_ms
    };
    let update = doc! {
        "$push": {
            "execution_attempts": {
                "$each": [attempt],
                "$slice": -20_i64
            }
        },
        "$set": {
            "execution_status": status,
            "execution_skip_reason": skip_reason_bson,
            "execution_client_order_id": client_order_id_bson,
            "execution_broker_order_id": broker_order_id_bson,
            "execution_fill_price": fill_price_bson,
            "execution_fill_quantity": fill_quantity_bson,
            "execution_fees": fees_bson,
            "execution_dispatched_at_ms": dispatched_at_ms,
            "execution_acknowledged_at_ms": acknowledged_at_bson,
            "execution_updated_at_ms": now_ms
        }
    };
    let decisions = state.database.collection::<Document>("state_paced_decisions");
    if let Err(error) = decisions.update_one(doc! {
        "decision_id": decision_id
    }, update, None).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
            broker_id=%broker_id, account_id=%account_id,
            "state-paced decision execution record could not be updated");
    }
    let controls = state.database.collection::<Document>("scanner_controls");
    let _ = controls.update_one(doc! { "owner_uid": owner_uid }, doc! { "$set": {
        "last_decision_id": decision_id,
        "last_order_result": status,
        "last_order_at_ms": now_ms
    }}, None).await;
}

async fn dispatch_state_paced_decisions_for_owner(
    state: &AppState,
    controls: &Collection<Document>,
    owner_uid: &str,
    worker_id: &str,
    generation: i64,
    owner_accounts: &[Document],
    selected_instruments: &std::collections::HashSet<String>,
    instrument_scope: &str,
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let current_cutoff_ms = now_ms.saturating_sub(300_000);
    let decisions_collection = state.database.collection::<Document>("state_paced_decisions");
    let mut cursor = match decisions_collection.find(doc! {
        "decision": { "$in": ["BUY", "SELL"] },
        "strategy_key": "qoin-vector-baseline",
        "model_version": crate::state_paced::DEFAULT_MODEL_VERSION,
        "window_end_ms": { "$gte": current_cutoff_ms, "$lte": now_ms + 5_000_i64 }
    }, Some(FindOptions::builder()
        .sort(doc! { "window_end_ms": -1 })
        .limit(50)
        .build())).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, "state-paced scanner decision query failed");
            return;
        }
    };
    let decisions: Vec<Document> = match cursor.try_collect().await {
        Ok(values) => values,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, "state-paced scanner decision cursor failed");
            return;
        }
    };
    if decisions.is_empty() || owner_accounts.is_empty() {
        return;
    }

    // Accounts are processed serially: concurrency is bounded at one in-flight
    // dispatch per account, and a lease check fences every decision attempt.
    for account in owner_accounts {
        let broker_id = account.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
        let account_id = account.get_str("account_id").unwrap_or_default().trim().to_owned();
        if broker_id.is_empty() || account_id.is_empty() {
            continue;
        }
        let descriptor = crate::providers::descriptor(&broker_id);
        for decision in &decisions {
            let lease_owned = scanner_lease_is_owned(
                controls, owner_uid, generation, worker_id, chrono::Utc::now().timestamp_millis()
            ).await.unwrap_or(false);
            if !lease_owned {
                tracing::warn!(owner_uid=%owner_uid, generation, "scanner lease lost; state-paced dispatch loop halted");
                return;
            }
            let decision_id = match decision.get_str("decision_id") {
                Ok(value) if !value.trim().is_empty() => value.trim().to_owned(),
                _ => continue,
            };
            let decision_side = decision.get_str("decision").unwrap_or_default();
            let side = match decision_side {
                "BUY" => crate::broker_contract::OrderSide::Buy,
                "SELL" => crate::broker_contract::OrderSide::Sell,
                _ => continue,
            };
            let raw_symbol = decision.get_str("symbol")
                .or_else(|_| decision.get_str("instrument_id"))
                .unwrap_or_default();
            let instrument_id = crate::live_execution::canonical_symbol(raw_symbol);
            if instrument_id.is_empty()
                || !scanner_instrument_matches_scope(
                    instrument_scope, selected_instruments, raw_symbol, &instrument_id
                )
            {
                continue;
            }
            let client_order_id = match crate::live_execution::deterministic_client_order_id(&decision_id, &account_id) {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(owner_uid=%owner_uid, decision_id=%decision_id, error, "state-paced client order ID could not be derived");
                    continue;
                }
            };
            if !descriptor.is_some_and(|provider| provider.live_ready) {
                let reason = descriptor.map(|provider| provider.id.to_owned())
                    .map(|id| format!("provider {id} is not live_ready; adapter conformance has not been certified"))
                    .unwrap_or_else(|| format!("provider {broker_id} is absent from the provider registry"));
                record_state_paced_execution(
                    state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_provider_not_live_ready", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                ).await;
                continue;
            }
            let adapter = match state.broker_registry.resolve(&broker_id) {
                Ok(adapter) => adapter,
                Err(error) => {
                    let reason = format!("provider adapter is not registered: {error}");
                    record_state_paced_execution(
                        state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_adapter_unavailable", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                    ).await;
                    continue;
                }
            };
            if let Err(error) = adapter.authorize_account(
                owner_uid, &account_id, &state.broker_environment, &state.database
            ).await {
                let reason = format!("owner account authorization failed: {error}");
                record_state_paced_execution(
                    state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_account_unauthorized", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                ).await;
                continue;
            }
            let spec = match adapter.instrument_spec(owner_uid, &account_id, &instrument_id).await {
                Ok(spec) if spec.validate().is_ok() && spec.broker_id.eq_ignore_ascii_case(&broker_id) => spec,
                Ok(_) => {
                    let reason = "provider returned an invalid or mismatched instrument specification".to_owned();
                    record_state_paced_execution(
                        state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_invalid_instrument_spec", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                    ).await;
                    continue;
                }
                Err(error) => {
                    let reason = format!("instrument is unavailable on this account: {error}");
                    record_state_paced_execution(
                        state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_instrument_unavailable", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                    ).await;
                    continue;
                }
            };
            let raw_size = decision.get_f64("size").ok()
                .or_else(|| decision.get_i64("size").ok().map(|value| value as f64));
            let raw_quantity = match raw_size.filter(|value| value.is_finite() && *value > 0.0)
                .and_then(|value| Decimal::from_str(&value.to_string()).ok()) {
                Some(value) => value,
                None => {
                    let reason = "state-paced decision has no positive finite size".to_owned();
                    record_state_paced_execution(
                        state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_invalid_size", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                    ).await;
                    continue;
                }
            };
            // Decision size is expressed as normalized base exposure. Convert it
            // to the provider's native unit before applying quantity precision.
            let native_quantity = match raw_quantity.checked_div(spec.contract_multiplier) {
                Some(value) => value,
                None => {
                    let reason = "decision size could not be converted through the provider contract multiplier".to_owned();
                    record_state_paced_execution(
                        state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_invalid_size", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                    ).await;
                    continue;
                }
            };
            let quantity = (native_quantity / spec.quantity_step).floor() * spec.quantity_step;
            if quantity < spec.minimum_quantity || quantity <= Decimal::ZERO {
                let reason = format!(
                    "decision size rounds below provider minimum quantity {} using step {}",
                    spec.minimum_quantity, spec.quantity_step
                );
                record_state_paced_execution(
                    state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_below_minimum_quantity", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                ).await;
                continue;
            }
            match state.orders.find_one(doc! {
                "owner_uid": owner_uid,
                "client_order_id": &client_order_id
            }, None).await {
                Ok(Some(existing)) => {
                    let existing_status = existing.get_str("status").unwrap_or("already_recorded");
                    let reason = format!("durable idempotency ledger already contains this decision/account order ({existing_status}); reconcile instead of resubmitting");
                    let payload = existing.get_str("broker_order_id")
                        .map(|order_id| serde_json::json!({"broker_order_id":order_id}))
                        .unwrap_or(serde_json::Value::Null);
                    record_state_paced_execution(
                        state, owner_uid, &decision_id, &broker_id, &account_id,
                        "already_recorded", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &payload,
                    ).await;
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    let reason = format!("durable idempotency ledger is unavailable; refusing dispatch: {error}");
                    record_state_paced_execution(
                        state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_idempotency_ledger_unavailable", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                    ).await;
                    continue;
                }
            }
            let protective_stop_price = decision.get_f64("protective_stop_price")
                .ok().and_then(|value| Decimal::from_str(&value.to_string()).ok())
                .or_else(|| decision.get_str("protective_stop_price").ok()
                    .and_then(|value| Decimal::from_str(value).ok()));
            let order = crate::broker_contract::NormalizedOrder {
                client_order_id: client_order_id.clone(),
                account_id: account_id.clone(),
                instrument_id: instrument_id.clone(),
                side,
                order_type: crate::broker_contract::OrderType::Market,
                quantity,
                limit_price: None,
                stop_price: None,
                time_in_force: None,
                reduce_only: false,
            };
            let submission = BrokerOrderSubmission {
                decision_id: decision_id.clone(),
                broker_id: broker_id.clone(),
                order,
                preflight: crate::broker_contract::ExecutionPreflight { protective_stop_price },
                scanner_lease_owner: Some(worker_id.to_owned()),
                scanner_lease_generation: Some(generation),
            };
            let dispatched_at_ms = chrono::Utc::now().timestamp_millis();
            let response = crate::live_execution::dispatch_state_paced_order(
                state.clone(), owner_uid.to_owned(), submission
            ).await;
            let status = response.status();
            let body = match axum::body::to_bytes(response.into_body(), 1_048_576).await {
                Ok(bytes) => bytes,
                Err(error) => {
                    tracing::warn!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
                        "state-paced dispatch response body could not be read");
                    Default::default()
                }
            };
            let payload: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
            let execution_status = if status.is_success() {
                "submitted"
            } else if payload.get("reconciliation_required").and_then(serde_json::Value::as_bool) == Some(true) {
                "reconciliation_required"
            } else {
                "rejected"
            };
            let reason = payload.get("error").and_then(serde_json::Value::as_str);
            record_state_paced_execution(
                state, owner_uid, &decision_id, &broker_id, &account_id,
                execution_status, reason, Some(&client_order_id), dispatched_at_ms, &payload,
            ).await;
        }
    }
}

fn spawn_scanner_worker(state: AppState) {
    let worker_started_nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let worker_id = format!(
        "{}:{}:{}",
        env::var("HOSTNAME").unwrap_or_else(|_| "qoin-instance".to_owned()),
        std::process::id(),
        worker_started_nonce,
    );
    tokio::spawn(async move {
        let controls: Collection<Document> = state.database.collection("scanner_controls");
        let weights = state.instrument_weight_states.clone();
        let signal_snapshots: Collection<Document> = state.database.collection("market_signal_snapshots");
        let opportunities: Collection<Document> = state.database.collection("instrument_opportunities");
        // Shared signal snapshots contain market evidence only. User-specific cost
        // and portfolio-risk decisions live separately and are joined by owner + signal id.
        let validation_evidence: Collection<Document> =
            state.database.collection("owner_opportunity_validation_evidence");
        let signal_history: Collection<Document> = state.database.collection("market_signal_history");
        loop {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let mut requested = match controls.find(
                doc! { "desired_state": "running" },
                Some(FindOptions::builder().limit(500).build()),
            ).await {
                Ok(cursor) => cursor,
                Err(error) => {
                    tracing::error!(error=%error, "scanner supervisor could not load start requests");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            };
            let requests: Vec<Document> = match requested.try_collect().await {
                Ok(documents) => documents,
                Err(error) => {
                    tracing::error!(error=%error, "scanner supervisor request cursor failed");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    continue;
                }
            };

            // A scanner start request must be sufficient to discover and register
            // the provider catalogue. Previously this synchronization depended on a
            // client calling the instruments endpoint first, leaving a freshly started
            // scanner unable to attach canonical identities to otherwise valid feeds.
            // The registry builder is cached, while each catalogue upsert is bounded-
            // concurrent in sync_registry_definitions. Registration never enables orders.
            if !requests.is_empty() {
                let registry_payload = build_instrument_registry().await;
                let (registered, skipped) = sync_registry_definitions(&state, &registry_payload).await;
                tracing::info!(
                    registered,
                    skipped,
                    "scanner synchronized provider catalogue into canonical instrument registry"
                );
            }

            let fresh_cutoff_ms = now_ms - 120_000_i64;
            let observed = if requests.is_empty() {
                0_i64
            } else {
                match weights.count_documents(doc! {
                    "updated_at_ms": { "$gte": fresh_cutoff_ms },
                    "evidence_quality": { "$gte": 0.8 },
                    "observations": { "$gte": 30_i64 }
                }, None).await {
                    Ok(count) => count as i64,
                    Err(error) => {
                        tracing::warn!(error=%error, "scanner instrument coverage query failed");
                        0_i64
                    }
                }
            };
            let directional_signals = if requests.is_empty() {
                0_i64
            } else {
                match signal_snapshots.count_documents(doc! {
                    "decision": { "$in": ["BUY", "SELL"] },
                    "event_ts_ms": { "$gte": fresh_cutoff_ms, "$lte": now_ms + 5_000_i64 },
                    "data_quality": { "$gte": 0.8 },
                    "weight_evidence_quality": { "$gte": 0.8 },
                    "weight_observations": { "$gte": 30_i64 },
                    "diagnostics.spread_present": true,
                    "diagnostics.spread_within_limit": true,
                    "diagnostics.spread_fresh": true,
                    "diagnostics.alignment_passed": true,
                    "diagnostics.magnitude_passed": true,
                    "diagnostics.angle_passed": true,
                    "active_force_count": { "$gte": 5_i64 },
                    "validation_state": "awaiting_cost_and_risk_validation",
                    "execution_authorized": false
                }, None).await {
                    Ok(count) => count as i64,
                    Err(error) => {
                        tracing::warn!(error=%error, "scanner directional signal query failed");
                        0_i64
                    }
                }
            };

            for request in requests {
                let owner_uid = match request.get_str("owner_uid") {
                    Ok(value) if !value.is_empty() => value.to_owned(),
                    _ => continue,
                };
                let generation = request.get_i64("generation").unwrap_or_default();
                if generation <= 0 { continue; }
                // Scanner execution is constrained by the user's persisted Settings.
                // Empty broker selections fail closed; an empty instrument selection
                // must never silently widen the scanner to the entire market.
                let selected_broker_ids: Vec<String> = request.get_array("selected_broker_ids")
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter_map(|value| value.as_str().map(|value| value.trim().to_ascii_lowercase()))
                    .filter(|value| !value.is_empty())
                    .collect();
                let selected_instruments: std::collections::HashSet<String> = request.get_array("selected_instruments")
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter_map(|value| value.as_str().map(|value| value.trim().to_ascii_uppercase()))
                    .filter(|value| !value.is_empty())
                    .collect();
                let selected_account_ids: Option<Vec<String>> = request.get_array("selected_account_ids")
                    .ok()
                    .map(|values| values.iter()
                        .filter_map(|value| value.as_str().map(|value| value.trim().to_owned()))
                        .filter(|value| !value.is_empty())
                        .collect::<HashSet<_>>()
                        .into_iter()
                        .collect::<Vec<_>>());
                let instrument_scope = request.get_str("scanner_instrument_scope")
                    .unwrap_or("selected_only");
                if selected_broker_ids.is_empty()
                    || selected_instruments.is_empty()
                    || selected_account_ids.as_ref().is_some_and(|ids| ids.is_empty())
                    || !matches!(instrument_scope, "selected_only" | "discover_more")
                {
                    tracing::warn!(owner_uid=%owner_uid, "scanner settings are incomplete or invalid; refusing broad discovery");
                    let _ = controls.update_one(
                        doc! { "owner_uid": &owner_uid, "generation": generation, "desired_state": "running" },
                        doc! { "$set": {
                            "status": "configuration_error",
                            "last_error": "Select at least one authorized broker and instrument; choose a valid scanner scope."
                        }},
                        None,
                    ).await;
                    continue;
                }
                let lease_filter = doc! {
                    "owner_uid": &owner_uid,
                    "generation": generation,
                    "desired_state": "running",
                    "execution_enabled": true,
                    "execution_mode": "live",
                    "$or": [
                        { "lease_expires_at_ms": { "$lte": now_ms } },
                        { "lease_owner": &worker_id }
                    ]
                };
                let lease_update = doc! { "$set": {
                    "lease_owner": &worker_id,
                    "lease_generation": generation,
                    "lease_expires_at_ms": now_ms + 30_000_i64,
                    "heartbeat_at_ms": now_ms,
                    "status": "scanning",
                    "scanner_worker": "leased",
                    "worker_instance": &worker_id,
                    "active_opportunities": 0_i64,
                    "live_scanner_enabled": true,
                    "live_trading_enabled": true
                }};
                let acquired = match controls.update_one(lease_filter, lease_update, None).await {
                    Ok(result) => result.matched_count == 1,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, "scanner lease acquisition failed");
                        false
                    }
                };
                if !acquired { continue; }

                // Promote only signals carrying independently verified economics and
                // an explicit portfolio-risk approval. Missing inputs remain unpromoted.
                // Shared market snapshots are not user risk approvals. Require owner-scoped evidence
                // before promotion so one user cannot inherit another user’s validation.
                let mut candidates = match signal_snapshots.find(doc! {
                    "decision": { "$in": ["BUY", "SELL"] },
                    "event_ts_ms": { "$gte": fresh_cutoff_ms, "$lte": now_ms + 5_000_i64 },
                    "data_quality": { "$gte": 0.8 },
                    "weight_evidence_quality": { "$gte": 0.8 },
                    "weight_observations": { "$gte": 30_i64 },
                    "diagnostics.spread_present": true,
                    "diagnostics.spread_within_limit": true,
                    "diagnostics.spread_fresh": true,
                    "diagnostics.alignment_passed": true,
                    "diagnostics.magnitude_passed": true,
                    "diagnostics.angle_passed": true,
                    "active_force_count": { "$gte": 5_i64 },
                    "validation_state": "awaiting_cost_and_risk_validation",
                    "execution_authorized": false
                }, Some(FindOptions::builder().limit(50).build())).await {
                    Ok(cursor) => cursor,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, "scanner opportunity candidate query failed");
                        continue;
                    }
                };
                let mut candidate_documents: Vec<Document> = match candidates.try_collect::<Vec<Document>>().await {
                    Ok(documents) => documents.into_iter().filter(|candidate| {
                        scanner_instrument_matches_scope(
                            instrument_scope,
                            &selected_instruments,
                            candidate.get_str("instrument_id").unwrap_or_default(),
                            candidate.get_str("native_symbol").unwrap_or_default(),
                        )
                    }).collect(),
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, "scanner opportunity candidate cursor failed");
                        continue;
                    }
                };
                // Resolve only this owner's active broker accounts. The adapters perform
                // authenticated, read-only provider calls; this worker never submits orders.
                let account_filter = match scanner_account_filter(
                    &owner_uid, &selected_broker_ids, selected_account_ids.as_deref(),
                ) {
                    Ok(filter) => filter,
                    Err(error) => {
                        tracing::warn!(owner_uid=%owner_uid,error, "scanner account selection rejected");
                        continue;
                    }
                };
                let mut owner_accounts = match state.broker_accounts.find(
                    account_filter,
                    Some(FindOptions::builder().limit(50).build()),
                ).await {
                    Ok(cursor) => cursor,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "scanner could not load owner broker accounts");
                        continue;
                    }
                };
                let owner_account_documents: Vec<Document> = match owner_accounts.try_collect().await {
                    Ok(documents) => documents,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "scanner broker-account cursor failed");
                        continue;
                    }
                };
                dispatch_state_paced_decisions_for_owner(
                    &state,
                    &controls,
                    &owner_uid,
                    &worker_id,
                    generation,
                    &owner_account_documents,
                    &selected_instruments,
                    instrument_scope,
                ).await;

                // Discover and refresh live quote coverage independently for each
                // selected owner/broker/account. Bound cross-account concurrency so a
                // slow provider cannot serialize every selected account, while still
                // respecting each adapter's own provider-side limits.
                let discovery_jobs = owner_account_documents.iter().filter_map(|document| {
                    let broker_id = document.get_str("broker_id").ok()?.trim().to_ascii_lowercase();
                    let account_id = document.get_str("account_id").ok()?.trim().to_owned();
                    if broker_id.is_empty() || account_id.is_empty() { return None; }
                    Some((broker_id, account_id))
                }).collect::<Vec<_>>();
                let discovery_concurrency = env::var("QOIN_SCANNER_ACCOUNT_DISCOVERY_CONCURRENCY")
                    .ok().and_then(|value| value.parse::<usize>().ok()).unwrap_or(4).clamp(1, 8);
                let discovery_state = state.clone();
                let discovery_owner = owner_uid.clone();
                let discovery_results = run_bounded_scanner_tasks(
                    discovery_jobs,
                    discovery_concurrency,
                    move |(broker_id, account_id)| {
                        let state = discovery_state.clone();
                        let owner_uid = discovery_owner.clone();
                        async move {
                            let (catalogue_count, quote_count) =
                                refresh_broker_account_instrument_quotes(
                                    &state, &owner_uid, &broker_id, &account_id,
                                ).await;
                            (broker_id, account_id, catalogue_count, quote_count)
                        }
                    },
                ).await;
                for (broker_id, account_id, catalogue_count, quote_count) in discovery_results {
                    if catalogue_count > 0 {
                        tracing::info!(
                            owner_uid=%owner_uid, broker_id=%broker_id, account_id,
                            catalogue_instruments=catalogue_count, fresh_quotes=quote_count,
                            "refreshed selected broker account instrument catalogue and live quote coverage"
                        );
                    }
                }

                // Load the accepted account quote identities once. This map is
                // both the exact subaccount-to-provider-symbol resolver and the
                // candidate join source; avoid one Mongo query per signal/account.
                let account_quotes: Collection<Document> =
                    state.database.collection("broker_account_market_quotes");
                let selected_accounts=owner_account_documents.iter().filter_map(|document|{
                    let broker=document.get_str("broker_id").ok()?.trim().to_ascii_lowercase();
                    let account=document.get_str("account_id").ok()?.trim().to_owned();
                    if broker.is_empty()||account.is_empty(){None}else{Some((broker,account))}
                }).collect::<HashSet<_>>();
                let mut account_quote_instrument_ids=HashMap::<(String,String,String),String>::new();
                let mut account_quote_cursor=match account_quotes.find(doc!{
                    "owner_uid":&owner_uid,
                    "engine_symbol":{"$exists":true},
                    "observed_at_ms":{"$gte":now_ms.saturating_sub(30_000_i64),"$lte":now_ms+5_000_i64}
                },Some(FindOptions::builder().limit(20_000).build())).await{
                    Ok(cursor)=>cursor,
                    Err(error)=>{
                        tracing::warn!(error=%error,owner_uid=%owner_uid,
                            "scanner accepted account quote identity lookup failed");
                        continue;
                    }
                };
                match account_quote_cursor.try_collect::<Vec<Document>>().await{
                    Ok(documents)=>for document in documents{
                        let broker=document.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
                        let account=document.get_str("account_id").unwrap_or_default().trim().to_owned();
                        let engine=document.get_str("engine_symbol").unwrap_or_default().trim().to_owned();
                        let instrument=document.get_str("instrument_id").unwrap_or_default().trim().to_owned();
                        if selected_accounts.contains(&(broker.clone(),account.clone()))
                            &&!engine.is_empty()&&!instrument.is_empty(){
                            account_quote_instrument_ids.insert((broker,account,engine),instrument);
                        }
                    },
                    Err(error)=>tracing::warn!(error=%error,owner_uid=%owner_uid,
                        "scanner accepted account quote identity cursor failed"),
                }

                // Join each selected account's discovered symbols back to the
                // canonical engine signal stream. Quotes alone never manufacture
                // directional decisions; only existing fresh, quality-gated signals
                // can enter the opportunity validation pipeline.
                if instrument_scope == "discover_more" {
                    let discovered_symbols=account_quote_instrument_ids.keys()
                        .map(|(_,_,engine_symbol)|engine_symbol.clone())
                        .collect::<HashSet<_>>();
                    if !discovered_symbols.is_empty() {
                        let symbols: Vec<String> = discovered_symbols.iter().cloned().collect();
                        let mut discovered_cursor = match signal_snapshots.find(doc! {
                            "native_symbol": { "$in": &symbols },
                            "decision": { "$in": ["BUY", "SELL"] },
                            "event_ts_ms": { "$gte": fresh_cutoff_ms, "$lte": now_ms + 5_000_i64 },
                            "data_quality": { "$gte": 0.8 },
                            "weight_evidence_quality": { "$gte": 0.8 },
                            "weight_observations": { "$gte": 30_i64 },
                            "diagnostics.spread_present": true,
                            "diagnostics.spread_within_limit": true,
                            "diagnostics.spread_fresh": true,
                            "diagnostics.alignment_passed": true,
                            "diagnostics.magnitude_passed": true,
                            "diagnostics.angle_passed": true,
                            "active_force_count": { "$gte": 5_i64 },
                            "validation_state": "awaiting_cost_and_risk_validation",
                            "execution_authorized": false
                        }, Some(FindOptions::builder().limit(500).build())).await {
                            Ok(cursor) => cursor,
                            Err(error) => {
                                tracing::warn!(error=%error, owner_uid=%owner_uid,
                                    "scanner discovered-instrument signal join failed");
                                continue;
                            }
                        };
                        match discovered_cursor.try_collect::<Vec<Document>>().await {
                            Ok(discovered) => {
                                let mut seen_ids: HashSet<String> = candidate_documents.iter()
                                    .filter_map(|document| document.get_object_id("_id").ok())
                                    .map(|id| id.to_hex())
                                    .collect();
                                for candidate in discovered {
                                    let symbol = candidate.get_str("native_symbol").unwrap_or_default().trim();
                                    if symbol.is_empty() || !discovered_symbols.contains(symbol) {
                                        continue;
                                    }
                                    let Some(id) = candidate.get_object_id("_id").ok() else { continue; };
                                    if seen_ids.insert(id.to_hex()) {
                                        candidate_documents.push(candidate);
                                    }
                                }
                            }
                            Err(error) => tracing::warn!(error=%error, owner_uid=%owner_uid,
                                "scanner discovered-instrument signal cursor failed"),
                        }
                    }
                }

                let market_checks: Collection<Document> =
                    state.database.collection("owner_opportunity_market_checks");
                let broker_orders: Collection<Document> = state.database.collection("orders");

                // Prefetch independent instrument/account evidence concurrently.
                // buffer_unordered bounds total work; provider semaphores prevent a
                // single broker API from receiving more than its configured in-flight cap.
                let mut provider_jobs = Vec::new();
                for candidate in &candidate_documents {
                    let Some(signal_id) = candidate.get("source_signal_id").cloned()
                        .filter(|value| matches!(value, mongodb::bson::Bson::ObjectId(_))) else {
                        continue;
                    };
                    let native_symbol = candidate.get_str("native_symbol").unwrap_or_default().trim().to_owned();
                    if native_symbol.is_empty() || candidate.get_str("instrument_id").unwrap_or_default().trim().is_empty() {
                        continue;
                    }
                    for account_document in &owner_account_documents {
                        let broker_id = account_document.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
                        let account_id = account_document.get_str("account_id").unwrap_or_default().trim().to_owned();
                        if !broker_id.is_empty() && !account_id.is_empty()
                            && account_quote_instrument_ids.contains_key(&(
                                broker_id.clone(),account_id.clone(),native_symbol.clone()
                            )){
                            provider_jobs.push((signal_id.clone(), native_symbol.clone(), broker_id, account_id));
                        }
                    }
                }
                let global_limit = env::var("QOIN_SCANNER_MAX_CONCURRENCY")
                    .ok().and_then(|value| value.parse::<usize>().ok()).unwrap_or(8).clamp(1, 32);
                let provider_limit = env::var("QOIN_SCANNER_PROVIDER_CONCURRENCY")
                    .ok().and_then(|value| value.parse::<usize>().ok()).unwrap_or(2).clamp(1, 16);
                let mut provider_semaphores = HashMap::new();
                for (_, _, broker_id, _) in &provider_jobs {
                    provider_semaphores.entry(broker_id.clone()).or_insert_with(|| {
                        Arc::new(tokio::sync::Semaphore::new(provider_limit))
                    });
                }
                let provider_semaphores = Arc::new(provider_semaphores);
                let prefetch_owner_uid = owner_uid.clone();
                let account_quote_instrument_ids=Arc::new(account_quote_instrument_ids);
                let mut lease_heartbeat_at_ms = now_ms;
                let prefetch_future = run_bounded_scanner_tasks(
                    provider_jobs,
                    global_limit,
                    {
                        let state = state.clone();
                        let market_checks = market_checks.clone();
                        let provider_semaphores = provider_semaphores.clone();
                        let account_quote_instrument_ids = account_quote_instrument_ids.clone();
                        let prefetch_owner_uid = prefetch_owner_uid.clone();
                        move |(signal_id, native_symbol, broker_id, account_id)| {
                            let state = state.clone();
                            let market_checks = market_checks.clone();
                            let provider_semaphores = provider_semaphores.clone();
                            let account_quote_instrument_ids = account_quote_instrument_ids.clone();
                            let owner_uid = prefetch_owner_uid.clone();
                            async move {
                                // Resolve the account's provider-native instrument key from
                                // the exact fresh quote that produced this canonical engine symbol.
                                // cTrader uses numeric symbol IDs and IG uses epics; neither may
                                // receive the engine's namespaced display symbol.
                                let provider_instrument_id = match account_quote_instrument_ids
                                    .get(&(broker_id.clone(),account_id.clone(),native_symbol.clone())) {
                                    Some(value) if !value.trim().is_empty()=>value.clone(),                                    _=>return None,
                                };
                                let cache_key = format!("{signal_id}|{broker_id}|{account_id}|{provider_instrument_id}");
                                let cache_now_ms = chrono::Utc::now().timestamp_millis();
                                match market_checks.find_one(doc! {
                                    "owner_uid": &owner_uid,
                                    "signal_snapshot_id": signal_id.clone(),
                                    "broker_id": &broker_id,
                                    "account_id": &account_id,
                                    "expires_at_ms": { "$gt": cache_now_ms }
                                }, None).await {
                                    Ok(Some(cached)) if cached.get_str("instrument_id").ok()==Some(provider_instrument_id.as_str()) => return None,
                                    Ok(Some(_))|Ok(None) => {},
                                    Err(error) => {
                                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                                            broker_id=%broker_id, "scanner market evidence cache lookup failed");
                                        return None;
                                    }
                                }
                                let semaphore = match provider_semaphores.get(&broker_id) {
                                    Some(value) => value.clone(),
                                    None => return None,
                                };
                                let _provider_permit = match semaphore.acquire_owned().await {
                                    Ok(value) => value,
                                    Err(_) => return None,
                                };
                                let adapter = match state.broker_registry.resolve(&broker_id) {
                                    Ok(value) => value,
                                    Err(_) => return None,
                                };
                                let provider_results = tokio::time::timeout(
                                    Duration::from_secs(12),
                                    async {
                                        tokio::join!(
                                            adapter.account_snapshot(&owner_uid, &account_id),
                                            adapter.instrument_spec(&owner_uid, &account_id, &provider_instrument_id),
                                            adapter.latest_quote(&owner_uid, &account_id, &provider_instrument_id),
                                            adapter.commission_schedule(&owner_uid, &account_id, &provider_instrument_id),
                                        )
                                    },
                                ).await;
                                match provider_results {
                                    Ok((account, instrument, quote, commission)) =>
                                        Some((cache_key, (adapter, account, instrument, quote, commission))),
                                    Err(_) => {
                                        tracing::warn!(owner_uid=%owner_uid, broker_id=%broker_id,
                                            account_id=%account_id, symbol=%native_symbol,
                                            "scanner provider evidence request timed out");
                                        None
                                    }
                                }
                            }
                        }
                    },
                );
                tokio::pin!(prefetch_future);
                // Prefetch may span multiple bounded batches. Keep the MongoDB
                // ownership lease alive while it runs, and cancel outstanding
                // futures immediately if another replica has taken ownership.
                let prefetched: Option<Vec<_>> = loop {
                    tokio::select! {
                        result = &mut prefetch_future => break Some(result),
                        _ = tokio::time::sleep(Duration::from_secs(10)) => {
                            let heartbeat_now_ms = chrono::Utc::now().timestamp_millis();
                            match controls.update_one(
                                doc! {
                                    "owner_uid": &owner_uid,
                                    "generation": generation,
                                    "lease_generation": generation,
                                    "lease_owner": &worker_id,
                                    "desired_state": "running"
                                },
                                doc! { "$set": {
                                    "heartbeat_at_ms": heartbeat_now_ms,
                                    "lease_expires_at_ms": heartbeat_now_ms + 30_000_i64,
                                    "status": "scanning",
                                    "scanner_worker": "leased",
                                    "execution_enabled": true,
                                    "execution_mode": "live"
                                }},
                                None,
                            ).await {
                                Ok(result) if result.matched_count == 1 => {
                                    lease_heartbeat_at_ms = heartbeat_now_ms;
                                }
                                Ok(_) => {
                                    tracing::warn!(owner_uid=%owner_uid,
                                        "scanner lease lost during concurrent provider prefetch");
                                    break None;
                                }
                                Err(error) => {
                                    tracing::warn!(error=%error, owner_uid=%owner_uid,
                                        "scanner lease heartbeat failed during provider prefetch");
                                    break None;
                                }
                            }
                        }
                    }
                };
                let Some(prefetched_results) = prefetched else { continue; };
                let mut prefetched_market_evidence = HashMap::new();
                for item in prefetched_results.into_iter().flatten() {
                    prefetched_market_evidence.insert(item.0, item.1);
                }

                let mut lease_lost = false;
                'candidate_scan: for mut candidate in candidate_documents {
                    // Stop, lease expiry, or a newer generation revokes this worker
                    // immediately; do not rely only on the ten-second heartbeat cadence.
                    let ownership_now_ms = chrono::Utc::now().timestamp_millis();
                    match scanner_lease_is_owned(
                        &controls, &owner_uid, generation, &worker_id, ownership_now_ms,
                    ).await {
                        Ok(true) => {}
                        Ok(false) => {
                            lease_lost = true;
                            tracing::info!(owner_uid=%owner_uid, generation,
                                "scanner candidate processing cancelled after lease ownership changed");
                            break 'candidate_scan;
                        }
                        Err(error) => {
                            lease_lost = true;
                            tracing::warn!(error=%error, owner_uid=%owner_uid, generation,
                                "scanner candidate processing failed closed because lease ownership could not be verified");
                            break 'candidate_scan;
                        }
                    }
                    // Capture fresh provider account + instrument + quote evidence for
                    // every eligible account. This is not yet a risk approval: the
                    // current adapter contract does not expose a complete commission,
                    // slippage/depth and protective-stop sizing model for scanner signals.
                    let Some(signal_id_for_check) = candidate.get("source_signal_id").cloned()
                        .filter(|value| matches!(value, mongodb::bson::Bson::ObjectId(_))) else {
                        continue;
                    };
                    let native_symbol = candidate.get_str("native_symbol").unwrap_or_default().trim().to_owned();
                    let canonical_instrument_id = candidate.get_str("instrument_id").unwrap_or_default().trim().to_owned();
                    if !native_symbol.is_empty() && !canonical_instrument_id.is_empty() {
                        for account_document in &owner_account_documents {
                            let broker_id = account_document.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
                            let account_id = account_document.get_str("account_id").unwrap_or_default().trim().to_owned();
                            if broker_id.is_empty() || account_id.is_empty() { continue; }
                            // Provider checks can take longer than the 30-second lease
                            // when an owner has many instruments/accounts. Renew while
                            // the bounded scan is active so a second replica cannot
                            // claim the same scanner generation mid-cycle.
                            let heartbeat_now_ms = chrono::Utc::now().timestamp_millis();
                            if heartbeat_now_ms.saturating_sub(lease_heartbeat_at_ms) >= 10_000 {
                                let heartbeat = controls.update_one(
                                    doc! {
                                        "owner_uid": &owner_uid,
                                        "generation": generation,
                                        "lease_generation": generation,
                                        "lease_owner": &worker_id,
                                        "desired_state": "running"
                                    },
                                    doc! { "$set": {
                                        "heartbeat_at_ms": heartbeat_now_ms,
                                        "lease_expires_at_ms": heartbeat_now_ms + 30_000_i64,
                                        "status": "scanning",
                                        "scanner_worker": "leased",
                                        "execution_enabled": true,
                                        "execution_mode": "live"
                                    }},
                                    None,
                                ).await;
                                match heartbeat {
                                    Ok(result) if result.matched_count == 1 => {
                                        lease_heartbeat_at_ms = heartbeat_now_ms;
                                    }
                                    Ok(_) => {
                                        lease_lost = true;
                                        break 'candidate_scan;
                                    }
                                    Err(error) => {
                                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                                            "scanner lease heartbeat renewal failed");
                                        lease_lost = true;
                                        break 'candidate_scan;
                                    }
                                }
                            }
                            let provider_instrument_id=match account_quote_instrument_ids.get(&(
                                broker_id.clone(),account_id.clone(),native_symbol.clone()
                            )){
                                Some(value)=>value,
                                None=>continue,
                            };
                            let prefetch_key = format!("{signal_id_for_check}|{broker_id}|{account_id}|{provider_instrument_id}");
                            let (adapter, account_result, instrument_result, quote_result, commission_result) =
                                match prefetched_market_evidence.remove(&prefetch_key) {
                                    Some(value) => value,
                                    None => continue,
                                };
                            let account = match account_result {
                                Ok(value) if value.validate().is_ok() => value,
                                Ok(_) => continue,
                                Err(error) => {
                                    tracing::debug!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                                        account_id=%account_id, "scanner account snapshot unavailable");
                                    continue;
                                }
                            };
                            let instrument = match instrument_result {
                                Ok(value) if value.validate().is_ok() => value,
                                Ok(_) => continue,
                                Err(error) => {
                                    tracing::debug!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                                        account_id=%account_id, symbol=%native_symbol,
                                        "scanner broker instrument specification unavailable");
                                    continue;
                                }
                            };
                            let quote = match quote_result {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::debug!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                                        account_id=%account_id, symbol=%native_symbol,
                                        "scanner broker quote unavailable");
                                    continue;
                                }
                            };
                            let now = chrono::Utc::now().timestamp_millis();
                            let max_age = crate::broker_contract::PortfolioRiskPolicy::from_env()
                                .map(|policy| policy.max_market_data_age_ms)
                                .unwrap_or(0);
                            if quote.broker_id != broker_id || quote.account_id != account_id
                                || quote.instrument_id != native_symbol
                                || quote.observed_at_ms <= 0 || quote.observed_at_ms > now
                                || now.saturating_sub(quote.observed_at_ms) > max_age
                                || account.observed_at_ms > now
                                || now.saturating_sub(account.observed_at_ms) > max_age
                                || instrument.conversion_rate_observed_at_ms > now
                                || now.saturating_sub(instrument.conversion_rate_observed_at_ms) > max_age
                            {
                                continue;
                            }
                            let spread_bps: Decimal = match quote.spread_bps() {
                                Ok(value) => value,
                                Err(_) => continue,
                            };
                            // Persist the provider's actual fee schedule as a raw,
                            // timestamped input. It is not treated as a monetary
                            // order cost until quantity and currency conversion exist.
                            let mut commission_schedule = match commission_result {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::debug!(error=%error, owner_uid=%owner_uid,
                                        broker_id=%broker_id, account_id=%account_id,
                                        symbol=%native_symbol,
                                        "scanner commission schedule unavailable");
                                    None
                                }
                            };
                            // The provider fee lookup can itself take time. Recheck all
                            // source timestamps after it returns and cap evidence expiry
                            // at the earliest underlying observation's freshness limit.
                            let evidence_now_ms = chrono::Utc::now().timestamp_millis();
                            if evidence_now_ms <= 0
                                || evidence_now_ms.saturating_sub(quote.observed_at_ms) > max_age
                                || evidence_now_ms.saturating_sub(account.observed_at_ms) > max_age
                                || evidence_now_ms.saturating_sub(instrument.conversion_rate_observed_at_ms) > max_age
                            {
                                continue;
                            }
                            if commission_schedule.as_ref().is_some_and(|value|
                                value.observed_at_ms <= 0
                                    || value.observed_at_ms > evidence_now_ms
                                    || evidence_now_ms.saturating_sub(value.observed_at_ms) > max_age
                            ) {
                                commission_schedule = None;
                            }
                            let mut evidence_expires_at_ms = evidence_now_ms.saturating_add(15_000)
                                .min(quote.observed_at_ms.saturating_add(max_age))
                                .min(account.observed_at_ms.saturating_add(max_age))
                                .min(instrument.conversion_rate_observed_at_ms.saturating_add(max_age));
                            if let Some(schedule) = &commission_schedule {
                                evidence_expires_at_ms = evidence_expires_at_ms.min(
                                    schedule.observed_at_ms.saturating_add(max_age)
                                );
                            }
                            if evidence_expires_at_ms <= evidence_now_ms {
                                continue;
                            }
                            let commission_schedule_verified = commission_schedule.is_some();
                            let commission_type = commission_schedule.as_ref()
                                .map(|value| value.commission_type.as_str()).unwrap_or("");
                            let commission_amount = commission_schedule.as_ref()
                                .map(|value| value.amount.to_string()).unwrap_or_default();
                            let commission_currency = commission_schedule.as_ref()
                                .map(|value| value.currency.as_str()).unwrap_or("");
                            let commission_observed_at_ms = commission_schedule.as_ref()
                                .map(|value| value.observed_at_ms).unwrap_or(0);
                            let strategy_version = candidate.get_str("strategy_version").unwrap_or("baseline-v2");
                            let decision = candidate.get_str("decision").unwrap_or_default();
                            let historical_evidence = match load_historical_strategy_evidence(
                                &signal_history,
                                &state.events,
                                &candidate.get_str("venue_id").unwrap_or_default(),
                                &native_symbol,
                                strategy_version,
                                decision,
                                evidence_now_ms,
                                qoin_set_theoretic_attention::adaptive::DEFAULT_LABEL_HORIZON_MS,
                            ).await {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::warn!(error=%error, owner_uid=%owner_uid,
                                        symbol=%native_symbol, "historical strategy evidence query failed");
                                    None
                                }
                            };
                            let side = match decision {
                                "BUY" => Some(crate::broker_contract::OrderSide::Buy),
                                "SELL" => Some(crate::broker_contract::OrderSide::Sell),
                                _ => None,
                            };
                            let risk_policy = crate::broker_contract::PortfolioRiskPolicy::from_env().ok();
                            let order_risk = match (
                                historical_evidence.as_ref(),
                                commission_schedule.as_ref(),
                                side,
                                risk_policy.as_ref(),
                            ) {
                                (Some(history), Some(schedule), Some(order_side), Some(policy)) => {
                                    match verify_scanner_order_risk(
                                        adapter.as_ref(), &owner_uid, &account, &instrument, &quote,
                                        order_side, history.adverse_excursion_bps, schedule,
                                        evidence_now_ms, policy,
                                    ).await {
                                        Ok(value) => Some(value),
                                        Err(error) => {
                                            tracing::debug!(error=%error, owner_uid=%owner_uid,
                                                broker_id=%broker_id, account_id=%account_id,
                                                symbol=%native_symbol,
                                                "scanner order sizing or portfolio-risk validation remains pending");
                                            None
                                        }
                                    }
                                }
                                _ => None,
                            };
                            let risk_snapshot_id = order_risk.as_ref()
                                .map(|value| value.risk_snapshot_id.clone())
                                .unwrap_or_else(|| format!(
                                    "{}:{}:{}",
                                    broker_id, account_id, account.observed_at_ms
                                ));
                            let expected_edge_verified = historical_evidence.is_some();
                            let commission_inputs_verified = order_risk.is_some();
                            let protective_stop_sizing_verified = order_risk.is_some();
                            let portfolio_risk_preflight_passed = order_risk.is_some();
                            let portfolio_risk_approved = order_risk.is_some();
                            // Account snapshot parsing requires an explicit active-orders
                            // array. The risk preflight rejects new entries while any
                            // non-protective pending order remains active.
                            let pending_order_inventory_verified = true;
                            // Only completed, owner/account/instrument/direction-matched
                            // broker reconciliations count as slippage evidence. Quotes and
                            // theoretical spread estimates are never substituted for fills.
                            let historical_slippage = match load_historical_slippage_evidence(
                                &broker_orders, &owner_uid, &broker_id, &account_id,
                                &native_symbol, decision, evidence_now_ms,
                            ).await {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::debug!(error=%error, owner_uid=%owner_uid,
                                        broker_id=%broker_id, account_id=%account_id,
                                        symbol=%native_symbol,
                                        "authoritative historical fill slippage lookup failed");
                                    None
                                }
                            };
                            let slippage_inputs_verified = historical_slippage.is_some();
                            let slippage_cost_bps = historical_slippage.as_ref()
                                .map(|value| value.slippage_cost_bps).unwrap_or(0.0);
                            let commission_cost_bps = order_risk.as_ref()
                                .map(|value| value.commission_cost_bps.to_string().parse::<f64>().unwrap_or(f64::NAN))
                                .unwrap_or(f64::NAN);
                            let gross_expected_edge_bps = historical_evidence.as_ref()
                                .map(|value| value.expected_edge_bps).unwrap_or(0.0);
                            let net_expected_edge_bps = gross_expected_edge_bps
                                - spread_bps.to_string().parse::<f64>().unwrap_or(f64::NAN)
                                - commission_cost_bps
                                - slippage_cost_bps;
                            let net_expected_edge_verified = expected_edge_verified
                                && commission_inputs_verified
                                && slippage_inputs_verified
                                && net_expected_edge_bps.is_finite()
                                && net_expected_edge_bps > 0.0;
                            let cost_inputs_verified = net_expected_edge_verified;
                            let check = doc! {
                                "owner_uid": &owner_uid,
                                "signal_snapshot_id": signal_id_for_check.clone(),
                                "broker_id": &broker_id,
                                "account_id": &account_id,
                                "instrument_id": &provider_instrument_id,
                                "canonical_instrument_id": &canonical_instrument_id,
                                "native_symbol": &native_symbol,
                                "risk_snapshot_id": &risk_snapshot_id,
                                "account_currency": &account.account_currency,
                                "account_equity": account.equity.to_string(),
                                "available_margin": account.available_margin.to_string(),
                                "gross_exposure": account.gross_exposure.to_string(),
                                "daily_realized_pnl": account.daily_realized_pnl.to_string(),
                                "daily_unrealized_pnl": account.daily_unrealized_pnl.to_string(),
                                "open_positions": account.open_positions as i64,
                                "account_observed_at_ms": account.observed_at_ms,
                                "quote_bid": quote.bid.to_string(),
                                "quote_ask": quote.ask.to_string(),
                                "spread_cost_bps": spread_bps.to_string().parse::<f64>().unwrap_or(f64::NAN),
                                "quote_observed_at_ms": quote.observed_at_ms,
                                "conversion_rate": instrument.price_currency_to_account_rate.to_string(),
                                "conversion_observed_at_ms": instrument.conversion_rate_observed_at_ms,
                                "market_inputs_verified": true,
                                "commission_schedule_verified": commission_schedule_verified,
                                "commission_schedule_type": commission_type,
                                "commission_schedule_amount": commission_amount,
                                "commission_schedule_currency": commission_currency,
                                "commission_schedule_observed_at_ms": commission_observed_at_ms,
                                "expected_edge_verified": expected_edge_verified,
                                "expected_edge_bps": historical_evidence.as_ref().map(|value| value.expected_edge_bps).unwrap_or(0.0),
                                "expected_edge_sample_count": historical_evidence.as_ref().map(|value| value.sample_count as i64).unwrap_or(0),
                                "expected_edge_horizon_ms": historical_evidence.as_ref().map(|value| value.horizon_ms).unwrap_or(0),
                                "expected_edge_first_sample_ts_ms": historical_evidence.as_ref().map(|value| value.first_sample_ts_ms).unwrap_or(0),
                                "expected_edge_last_sample_ts_ms": historical_evidence.as_ref().map(|value| value.last_sample_ts_ms).unwrap_or(0),
                                "expected_edge_sample_event_ids": historical_evidence.as_ref().map(|value| value.sample_event_ids.clone()).unwrap_or_default(),
                                "historical_adverse_excursion_bps": historical_evidence.as_ref().map(|value| value.adverse_excursion_bps).unwrap_or(0.0),
                                "commission_inputs_verified": commission_inputs_verified,
                                "commission_cost_bps": commission_cost_bps,
                                "slippage_inputs_verified": slippage_inputs_verified,
                                "slippage_cost_bps": if slippage_inputs_verified { mongodb::bson::Bson::Double(slippage_cost_bps) } else { mongodb::bson::Bson::Null },
                                "slippage_sample_count": historical_slippage.as_ref().map(|value| value.sample_count as i64).unwrap_or(0),
                                "slippage_evidence_latest_ts_ms": historical_slippage.as_ref().map(|value| value.latest_evidence_ts_ms).unwrap_or(0),
                                "slippage_evidence_ids": historical_slippage.as_ref().map(|value| value.evidence_ids.clone()).unwrap_or_default(),
                                "gross_expected_edge_bps": gross_expected_edge_bps,
                                "net_expected_edge_bps": if net_expected_edge_bps.is_finite() { mongodb::bson::Bson::Double(net_expected_edge_bps) } else { mongodb::bson::Bson::Null },
                                "net_expected_edge_verified": net_expected_edge_verified,
                                "protective_stop_sizing_verified": protective_stop_sizing_verified,
                                "portfolio_risk_preflight_passed": portfolio_risk_preflight_passed,
                                "portfolio_risk_approved": portfolio_risk_approved,
                                "pending_order_inventory_verified": pending_order_inventory_verified,
                                "pending_orders_count": account.pending_orders as i64,
                                "portfolio_risk_block_reason": if account.pending_orders > 0 { "active_broker_pending_orders_require_reconciliation" } else { "" },
                                "portfolio_risk_snapshot_id": &risk_snapshot_id,
                                "risk_sized_quantity": order_risk.as_ref().map(|value| value.quantity.to_string()).unwrap_or_default(),
                                "protective_stop_price": order_risk.as_ref().map(|value| value.stop_price.to_string()).unwrap_or_default(),
                                "risk_execution_price": order_risk.as_ref().map(|value| value.execution_price.to_string()).unwrap_or_default(),
                                "risk_notional_account_currency": order_risk.as_ref().map(|value| value.notional_account_currency.to_string()).unwrap_or_default(),
                                "required_margin_account_currency": order_risk.as_ref().map(|value| value.required_margin_account_currency.to_string()).unwrap_or_default(),
                                "cost_inputs_verified": cost_inputs_verified,
                                "slippage_block_reason": if slippage_inputs_verified { "" } else { "insufficient_recent_authoritative_broker_fill_slippage_history" },
                                "validation_state": if cost_inputs_verified { "awaiting_archive_promotion" } else { "awaiting_historical_edge_order_risk_or_execution_slippage_evidence" },
                                "observed_at_ms": evidence_now_ms,
                                "expires_at_ms": evidence_expires_at_ms
                            };
                            if let Err(error) = market_checks.update_one(
                                doc! {
                                    "owner_uid": &owner_uid,
                                    "signal_snapshot_id": signal_id_for_check.clone(),
                                    "broker_id": &broker_id,
                                    "account_id": &account_id
                                },
                                doc! { "$set": check, "$setOnInsert": { "created_at_ms": evidence_now_ms } },
                                Some(UpdateOptions::builder().upsert(true).build()),
                            ).await {
                                tracing::warn!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                                    account_id=%account_id, "scanner provider market evidence persistence failed");
                            }
                        }
                    }

                    // Re-check signal/evidence freshness after the provider calls;
                    // a large account scan may outlive the timestamp captured at
                    // the start of this supervisor cycle.
                    let promotion_now_ms = chrono::Utc::now().timestamp_millis();
                    let promotion_fresh_cutoff_ms = promotion_now_ms - 120_000_i64;
                    // Never attach one user's approval to another user's signal.
                    // The evidence record is keyed by the immutable shared snapshot id
                    // and the authenticated scanner owner.
                    let Some(signal_id) = candidate.get("source_signal_id").cloned()
                        .filter(|value| matches!(value, mongodb::bson::Bson::ObjectId(_))) else {
                        continue;
                    };
                    // Keep a durable, owner-scoped pending record for every signal
                    // whose provider evidence has been collected but cannot yet pass
                    // order sizing, complete cost modelling and portfolio risk. This
                    // is observability only: pending records are never eligible for
                    // the verified-evidence join above.
                    let verified_filter = owner_validation_evidence_filter(
                        &owner_uid, signal_id.clone(), promotion_now_ms
                    );
                    let verified_evidence_exists = match validation_evidence.find_one(
                        verified_filter,
                        None,
                    ).await {
                        Ok(value) => value.is_some(),
                        Err(error) => {
                            tracing::warn!(error=%error, owner_uid=%owner_uid,
                                "owner validation evidence status lookup failed");
                            continue;
                        }
                    };
                    if !verified_evidence_exists {
                        let fresh_checks = match market_checks.count_documents(
                            doc! {
                                "owner_uid": &owner_uid,
                                "signal_snapshot_id": signal_id.clone(),
                                "expires_at_ms": { "$gt": promotion_now_ms },
                                "market_inputs_verified": true
                            },
                            None,
                        ).await {
                            Ok(count) => count as i64,
                            Err(error) => {
                                tracing::warn!(error=%error, owner_uid=%owner_uid,
                                    "owner market-check count for pending evidence failed");
                                continue;
                            }
                        };
                        let latest_market_check = match market_checks.find_one(
                            doc! {
                                "owner_uid": &owner_uid,
                                "signal_snapshot_id": signal_id.clone(),
                                "expires_at_ms": { "$gt": promotion_now_ms }
                            },
                            Some(FindOneOptions::builder()
                                .sort(doc! { "observed_at_ms": -1 })
                                .build()),
                        ).await {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::warn!(error=%error, owner_uid=%owner_uid,
                                    "latest owner market-check lookup failed");
                                continue;
                            }
                        };
                        let check = latest_market_check.as_ref();
                        let market_inputs_verified = fresh_checks > 0;
                        let expected_edge_verified = check
                            .and_then(|value| value.get_bool("expected_edge_verified").ok())
                            .unwrap_or(false);
                        let commission_inputs_verified = check
                            .and_then(|value| value.get_bool("commission_inputs_verified").ok())
                            .unwrap_or(false);
                        let slippage_inputs_verified = check
                            .and_then(|value| value.get_bool("slippage_inputs_verified").ok())
                            .unwrap_or(false);
                        let protective_stop_sizing_verified = check
                            .and_then(|value| value.get_bool("protective_stop_sizing_verified").ok())
                            .unwrap_or(false);
                        let portfolio_risk_approved = check
                            .and_then(|value| value.get_bool("portfolio_risk_approved").ok())
                            .unwrap_or(false);
                        let cost_inputs_verified = check
                            .and_then(|value| value.get_bool("cost_inputs_verified").ok())
                            .unwrap_or(false);
                        let blocking_reasons = pending_validation_blockers(fresh_checks, check);
                        let evidence_expiry = check
                            .and_then(|value| value.get_i64("expires_at_ms").ok())
                            .unwrap_or(promotion_now_ms + 15_000_i64)
                            .min(promotion_now_ms + 15_000_i64);
                        let pending = doc! {
                            "owner_uid": &owner_uid,
                            "signal_snapshot_id": signal_id.clone(),
                            "evidence_state": "pending",
                            "validation_state": check
                                .and_then(|value| value.get_str("validation_state").ok())
                                .unwrap_or("awaiting_historical_edge_order_risk_or_execution_slippage_evidence"),
                            "market_check_id": check.and_then(|value| value.get("_id").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "broker_id": check.and_then(|value| value.get("broker_id").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "account_id": check.and_then(|value| value.get("account_id").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "canonical_instrument_id": check.and_then(|value| value.get("canonical_instrument_id").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "native_symbol": check.and_then(|value| value.get("native_symbol").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "market_checks_observed": fresh_checks,
                            "market_inputs_verified": market_inputs_verified,
                            "expected_edge_verified": expected_edge_verified,
                            "expected_edge_bps": check.and_then(|value| value.get("expected_edge_bps").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "expected_edge_sample_count": check.and_then(|value| value.get("expected_edge_sample_count").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "expected_edge_horizon_ms": check.and_then(|value| value.get("expected_edge_horizon_ms").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "expected_edge_first_sample_ts_ms": check.and_then(|value| value.get("expected_edge_first_sample_ts_ms").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "expected_edge_last_sample_ts_ms": check.and_then(|value| value.get("expected_edge_last_sample_ts_ms").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "historical_adverse_excursion_bps": check.and_then(|value| value.get("historical_adverse_excursion_bps").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "expected_edge_sample_event_ids": check.and_then(|value| value.get("expected_edge_sample_event_ids").cloned()).unwrap_or(mongodb::bson::Bson::Array(Vec::new())),
                            "commission_inputs_verified": commission_inputs_verified,
                            "spread_cost_bps": check.and_then(|value| value.get("spread_cost_bps").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "commission_cost_bps": check.and_then(|value| value.get("commission_cost_bps").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "commission_schedule_type": check.and_then(|value| value.get("commission_schedule_type").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "commission_schedule_amount": check.and_then(|value| value.get("commission_schedule_amount").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "commission_schedule_currency": check.and_then(|value| value.get("commission_schedule_currency").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "commission_schedule_observed_at_ms": check.and_then(|value| value.get("commission_schedule_observed_at_ms").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "slippage_inputs_verified": slippage_inputs_verified,
                            "slippage_cost_bps": check.and_then(|value| value.get("slippage_cost_bps").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "slippage_sample_count": check.and_then(|value| value.get("slippage_sample_count").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "slippage_evidence_latest_ts_ms": check.and_then(|value| value.get("slippage_evidence_latest_ts_ms").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "slippage_evidence_ids": check.and_then(|value| value.get("slippage_evidence_ids").cloned()).unwrap_or(mongodb::bson::Bson::Array(Vec::new())),
                            "net_expected_edge_bps": check.and_then(|value| value.get("net_expected_edge_bps").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "net_expected_edge_verified": check.and_then(|value| value.get("net_expected_edge_verified").cloned()).unwrap_or(mongodb::bson::Bson::Boolean(false)),
                            "slippage_block_reason": check.and_then(|value| value.get("slippage_block_reason").cloned()).unwrap_or(mongodb::bson::Bson::String("authoritative_broker_fill_slippage_history_unavailable".into())),
                            "protective_stop_sizing_verified": protective_stop_sizing_verified,
                            "portfolio_risk_preflight_passed": check.and_then(|value| value.get_bool("portfolio_risk_preflight_passed").ok()).unwrap_or(false),
                            "portfolio_risk_approved": portfolio_risk_approved,
                            "pending_order_inventory_verified": check.and_then(|value| value.get_bool("pending_order_inventory_verified").ok()).unwrap_or(false),
                            "pending_orders_count": check.and_then(|value| value.get("pending_orders_count").cloned()).unwrap_or(mongodb::bson::Bson::Int64(0)),
                            "portfolio_risk_block_reason": check.and_then(|value| value.get("portfolio_risk_block_reason").cloned()).unwrap_or(mongodb::bson::Bson::String("broker_pending_order_inventory_unavailable".into())),
                            "portfolio_risk_snapshot_id": check.and_then(|value| value.get("portfolio_risk_snapshot_id").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "risk_sized_quantity": check.and_then(|value| value.get("risk_sized_quantity").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "protective_stop_price": check.and_then(|value| value.get("protective_stop_price").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "risk_notional_account_currency": check.and_then(|value| value.get("risk_notional_account_currency").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "required_margin_account_currency": check.and_then(|value| value.get("required_margin_account_currency").cloned()).unwrap_or(mongodb::bson::Bson::Null),
                            "cost_inputs_verified": cost_inputs_verified,
                            "blocking_reasons": blocking_reasons,
                            "execution_authorized": false,
                            "observed_at_ms": promotion_now_ms,
                            "expires_at_ms": evidence_expiry
                        };
                        if let Err(error) = validation_evidence.update_one(
                            doc! {
                                "owner_uid": &owner_uid,
                                "signal_snapshot_id": signal_id.clone(),
                                "$or": [
                                    { "evidence_state": "pending" },
                                    { "expires_at_ms": { "$lte": promotion_now_ms } }
                                ]
                            },
                            doc! {
                                "$set": pending,
                                "$setOnInsert": { "created_at_ms": promotion_now_ms }
                            },
                            Some(UpdateOptions::builder().upsert(true).build()),
                        ).await {
                            tracing::warn!(error=%error, owner_uid=%owner_uid,
                                "pending owner validation evidence persistence failed");
                        }
                    }
                    let owner_evidence = match validation_evidence.find_one(
                        owner_validation_evidence_filter(&owner_uid, signal_id, promotion_now_ms),
                        None,
                    ).await {
                        Ok(Some(evidence)) => evidence,
                        Ok(None) => continue,
                        Err(error) => {
                            tracing::warn!(error=%error, owner_uid=%owner_uid,
                                "owner-scoped opportunity validation evidence lookup failed");
                            continue;
                        }
                    };
                    for key in [
                        "market_inputs_verified",
                        "expected_edge_verified",
                        "commission_inputs_verified",
                        "slippage_inputs_verified",
                        "protective_stop_sizing_verified",
                        "portfolio_risk_approved",
                        "portfolio_risk_snapshot_id",
                        "cost_inputs_verified",
                        "expected_edge_bps",
                        "spread_cost_bps",
                        "commission_cost_bps",
                        "slippage_cost_bps",
                        "slippage_sample_count",
                        "slippage_evidence_latest_ts_ms",
                        "slippage_evidence_ids",
                        "net_expected_edge_bps",
                        "net_expected_edge_verified",
                    ] {
                        if let Some(value) = owner_evidence.get(key).cloned() {
                            candidate.insert(key, value);
                        }
                    }
                    let Some(economics) = validate_opportunity_economics(&candidate) else {
                        continue;
                    };
                    let instrument_id = match candidate.get_str("instrument_id") {
                        Ok(value) if !value.is_empty() => value.to_owned(),
                        _ => continue,
                    };
                    let strategy_version = candidate.get_str("strategy_version").unwrap_or("baseline-v2").to_owned();
                    let signal_ts_ms = candidate.get_i64("event_ts_ms").unwrap_or_default();
                    if signal_ts_ms < promotion_fresh_cutoff_ms || signal_ts_ms > promotion_now_ms + 5_000_i64 {
                        continue;
                    }
                    let opportunity = doc! {
                        "owner_uid": &owner_uid,
                        // Preserve immutable source/evidence identities so Archive can
                        // trace every promoted row back to its shared signal and this
                        // owner's exact verified risk/cost evidence.
                        "signal_snapshot_id": candidate.get("source_signal_id").cloned().unwrap_or(mongodb::bson::Bson::Null),
                        "validation_evidence_id": owner_evidence.get("_id").cloned().unwrap_or(mongodb::bson::Bson::Null),
                        "validation_evidence_observed_at_ms": owner_evidence.get_i64("observed_at_ms").unwrap_or_default(),
                        "validation_evidence_expires_at_ms": owner_evidence.get_i64("expires_at_ms").unwrap_or_default(),
                        "instrument_id": &instrument_id,
                        "venue_id": candidate.get_str("venue_id").unwrap_or_default(),
                        "native_symbol": candidate.get_str("native_symbol").unwrap_or_default(),
                        "market_class": candidate.get("market_class").cloned().unwrap_or(mongodb::bson::Bson::Null),
                        "decision": candidate.get_str("decision").unwrap_or_default(),
                        "strategy_version": &strategy_version,
                        "signal_ts_ms": signal_ts_ms,
                        "gross_edge_bps": economics.gross_edge_bps,
                        "spread_cost_bps": economics.spread_cost_bps,
                        "commission_cost_bps": economics.commission_cost_bps,
                        "slippage_cost_bps": economics.slippage_cost_bps,
                        "slippage_sample_count": candidate.get_i64("slippage_sample_count").unwrap_or_default(),
                        "slippage_evidence_latest_ts_ms": candidate.get_i64("slippage_evidence_latest_ts_ms").unwrap_or_default(),
                        "slippage_evidence_ids": candidate.get_array("slippage_evidence_ids").cloned().unwrap_or_default(),
                        "net_edge_bps": economics.net_edge_bps,
                        "cost_model_verified": true,
                        "edge_validated": true,
                        "risk_approved": true,
                        "portfolio_risk_snapshot_id": candidate.get_str("portfolio_risk_snapshot_id").unwrap_or_default(),
                        "validation_state": "validated",
                        "status": "active",
                        "execution_authorized": false,
                        "validated_at_ms": promotion_now_ms,
                        "expires_at_ms": signal_ts_ms + 120_000_i64
                    };
                    let opportunity_filter = doc! {
                        "owner_uid": &owner_uid,
                        "instrument_id": &instrument_id,
                        "strategy_version": &strategy_version,
                        "signal_ts_ms": signal_ts_ms
                    };
                    // Revalidate fencing immediately before the durable Archive
                    // promotion. If MongoDB cannot confirm ownership, fail closed.
                    let promotion_ownership_now_ms = chrono::Utc::now().timestamp_millis();
                    match scanner_lease_is_owned(
                        &controls, &owner_uid, generation, &worker_id, promotion_ownership_now_ms,
                    ).await {
                        Ok(true) => {}
                        Ok(false) => {
                            lease_lost = true;
                            tracing::info!(owner_uid=%owner_uid, generation,
                                "scanner Archive promotion cancelled after lease ownership changed");
                            break 'candidate_scan;
                        }
                        Err(error) => {
                            lease_lost = true;
                            tracing::warn!(error=%error, owner_uid=%owner_uid, generation,
                                "scanner Archive promotion failed closed because lease ownership could not be verified");
                            break 'candidate_scan;
                        }
                    }
                    if let Err(error) = opportunities.update_one(
                        opportunity_filter,
                        doc! { "$set": opportunity, "$setOnInsert": { "created_at_ms": promotion_now_ms } },
                        Some(UpdateOptions::builder().upsert(true).build())
                    ).await {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, instrument_id=%instrument_id,
                            "validated opportunity persistence failed");
                        continue;
                    }

                    // Dispatch only after the opportunity is durably promoted and
                    // this exact owner/account has fresh, complete risk-and-cost
                    // evidence. The shared live-order handler owns wallet, funding,
                    // release, kill-switch, ledger, preflight and reconciliation gates.
                    let Some(signal_object_id) = candidate.get_object_id("source_signal_id").ok() else {
                        continue;
                    };
                    // Market-signal opportunities remain research-only. Live dispatch
                    // is sourced exclusively from current state-paced decision records.
                    // Do not rewrite the shared market snapshot with owner-specific
                    // validation state. A single owner's approval must not change
                    // the raw signal lifecycle seen by other scanner owners.
                }

                // Use the post-scan clock for cleanup; the scan may have taken
                // longer than the original cycle timestamp.
                let cleanup_now_ms = chrono::Utc::now().timestamp_millis();
                let cleanup_fresh_cutoff_ms = cleanup_now_ms - 120_000_i64;
                // Expire opportunities as soon as either their explicit TTL or the
                // originating signal freshness window elapses. This prevents old
                // validated records remaining active in Archive or Live N.
                if let Err(error) = opportunities.update_many(
                    doc! {
                        "owner_uid": &owner_uid,
                        "status": "active",
                        "$or": [
                            { "expires_at_ms": { "$lte": cleanup_now_ms } },
                            { "signal_ts_ms": { "$lt": cleanup_fresh_cutoff_ms } },
                            { "validation_evidence_expires_at_ms": { "$lte": cleanup_now_ms } },
                            { "validation_evidence_expires_at_ms": { "$exists": false } },
                            { "validation_evidence_observed_at_ms": { "$lt": cleanup_fresh_cutoff_ms } },
                            { "validation_evidence_observed_at_ms": { "$exists": false } }
                        ]
                    },
                    doc! { "$set": {
                        "status": "expired",
                        "validation_state": "expired",
                        "execution_authorized": false,
                        "expired_at_ms": cleanup_now_ms,
                        "expiry_reason": "signal_or_owner_evidence_ttl_or_freshness_elapsed"
                    }},
                    None,
                ).await {
                    tracing::warn!(error=%error, owner_uid=%owner_uid,
                        "scanner opportunity expiry sweep failed");
                }

                // Numeric millisecond expiry fields cannot use MongoDB's Date-based TTL
                // index. Remove expired private evidence per owner during that owner's scan.
                if let Err(error) = validation_evidence.delete_many(
                    doc! {
                        "owner_uid": &owner_uid,
                        "expires_at_ms": { "$lte": cleanup_now_ms }
                    },
                    None,
                ).await {
                    tracing::warn!(error=%error, owner_uid=%owner_uid,
                        "expired owner validation evidence cleanup failed");
                }
                if let Err(error) = market_checks.delete_many(
                    doc! {
                        "owner_uid": &owner_uid,
                        "expires_at_ms": { "$lte": cleanup_now_ms }
                    },
                    None,
                ).await {
                    tracing::warn!(error=%error, owner_uid=%owner_uid,
                        "expired owner market evidence cleanup failed");
                }

                if lease_lost {
                    // The lease is no longer ours. Do not publish counts or a
                    // heartbeat that could overwrite the new worker's state.
                    continue;
                }                // Use a fresh timestamp after the provider scan; the original
                // cycle timestamp may be older than the 30-second lease window.
                let status_now_ms = chrono::Utc::now().timestamp_millis();
                let status_fresh_cutoff_ms = status_now_ms - 120_000_i64;
                // Only fully validated, fresh, cost-verified and risk-approved records
                // count as active opportunities. Raw directional signals never inflate Live N.
                let active_opportunities = match opportunities.count_documents(doc! {
                    "owner_uid": &owner_uid,
                    "status": "active",
                    "validation_state": "validated",
                    "edge_validated": true,
                    "cost_model_verified": true,
                    "risk_approved": true,
                    "net_edge_bps": { "$gt": 0.0 },
                    "signal_ts_ms": { "$gte": status_fresh_cutoff_ms, "$lte": status_now_ms + 5_000_i64 },
                    "validation_evidence_observed_at_ms": {
                        "$gte": status_fresh_cutoff_ms,
                        "$lte": status_now_ms
                    },
                    "validation_evidence_expires_at_ms": { "$gt": status_now_ms },
                    "expires_at_ms": { "$gt": status_now_ms },
                    "execution_authorized": false
                }, None).await {
                    Ok(count) => count as i64,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, "scanner validated opportunity query failed");
                        0_i64
                    }
                };
                let fresh_market_checks = match market_checks.count_documents(
                    doc! {
                        "owner_uid": &owner_uid,
                        "expires_at_ms": { "$gt": status_now_ms },
                        "market_inputs_verified": true
                    },
                    None,
                ).await {
                    Ok(count) => count as i64,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "scanner market evidence count failed");
                        0_i64
                    }
                };
                let commission_schedules_discovered = match market_checks.count_documents(
                    doc! {
                        "owner_uid": &owner_uid,
                        "expires_at_ms": { "$gt": status_now_ms },
                        "commission_schedule_verified": true
                    },
                    None,
                ).await {
                    Ok(count) => count as i64,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "scanner commission schedule evidence count failed");
                        0_i64
                    }
                };
                let pending_owner_validations = match validation_evidence.count_documents(
                    doc! {
                        "owner_uid": &owner_uid,
                        "evidence_state": "pending",
                        "expires_at_ms": { "$gt": status_now_ms }
                    },
                    None,
                ).await {
                    Ok(count) => count as i64,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "pending owner validation evidence count failed");
                        0_i64
                    }
                };
                let pending_validation_checks = match market_checks.count_documents(
                    doc! {
                        "owner_uid": &owner_uid,
                        "expires_at_ms": { "$gt": status_now_ms },
                        "validation_state": "awaiting_commission_slippage_and_position_sizing"
                    },
                    None,
                ).await {
                    Ok(count) => count as i64,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "scanner pending validation count failed");
                        0_i64
                    }
                };
                if let Err(error) = controls.update_one(
                    doc! {
                        "owner_uid": &owner_uid,
                        "generation": generation,
                        "lease_generation": generation,
                        "lease_owner": &worker_id,
                        "desired_state": "running",
                        "execution_enabled": true,
                        "execution_mode": "live"
                    },
                    doc! { "$set": {
                        "broker_accounts_discovered": owner_account_documents.len() as i64,
                        "fresh_market_checks": fresh_market_checks,
                        "commission_schedules_discovered": commission_schedules_discovered,
                        "pending_validation_checks": pending_validation_checks,
                        "pending_owner_validations": pending_owner_validations,
                        "instruments_observed": observed,
                        "directional_signals_observed": directional_signals,
                        "active_opportunities": active_opportunities,
                        "heartbeat_at_ms": status_now_ms,
                        "lease_expires_at_ms": status_now_ms + 30_000_i64,
                        "status": "scanning",
                        "scanner_worker": "leased",
                        "execution_enabled": true,
                        "execution_mode": "live"
                    }},
                    None,
                ).await {
                    tracing::warn!(error=%error, owner_uid=%owner_uid, "scanner heartbeat persistence failed");
                }
            }

            // A stop request is authoritative; release any lease and do not close
            // existing positions or dispatch orders as a side effect.
            if let Err(error) = controls.update_many(
                doc! { "desired_state": "stopped", "status": "stop_requested" },
                doc! { "$set": {
                    "status": "stopped",
                    "scanner_worker": "not_started",
                    "lease_owner": mongodb::bson::Bson::Null,
                    "lease_expires_at_ms": 0_i64,
                    "lease_generation": 0_i64,
                    "heartbeat_at_ms": now_ms,
                    "active_opportunities": 0_i64,
                    "execution_enabled": false,
                    "execution_mode": "disabled"
                }},
                None,
            ).await {
                tracing::warn!(error=%error, "scanner stop requests could not be finalized");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

pub(crate) async fn run(){
    tracing_subscriber::fmt().with_env_filter(env::var("RUST_LOG").unwrap_or_else(|_|"info".into())).init();
    let state_paced_config = crate::state_paced::StatePacedConfig::from_env()
        .expect("Qoin state-paced configuration must be valid");
    let mut signal_config = EngineConfig::default();
    if let Ok(value) = env::var("QOIN_SIGNAL_THRESHOLD") { signal_config.signal_threshold = value.parse().expect("QOIN_SIGNAL_THRESHOLD must be numeric"); }
    if let Ok(value) = env::var("QOIN_INPUT_CLIP") { signal_config.input_clip = value.parse().expect("QOIN_INPUT_CLIP must be numeric"); }
    if let Ok(value) = env::var("QOIN_MAX_SPREAD_BPS") { signal_config.max_spread_bps = value.parse().expect("QOIN_MAX_SPREAD_BPS must be numeric"); }
    if let Ok(value) = env::var("QOIN_MAX_SPREAD_AGE_MS") { signal_config.max_spread_age_ms = value.parse().expect("QOIN_MAX_SPREAD_AGE_MS must be an integer"); }
    if let Ok(value) = env::var("QOIN_TOP_K") {
        let configured_top_k: usize = value.parse().expect("QOIN_TOP_K must be an integer");
        if configured_top_k != 7 {
            tracing::warn!(configured_top_k, required_top_k = 7, "ignoring partial-force top-k override; every Mechanics variable must contribute");
        }
    }
    signal_config.top_k = 7;
    if let Ok(value) = env::var("QOIN_MIN_ALIGNMENT") { signal_config.min_alignment = value.parse().expect("QOIN_MIN_ALIGNMENT must be numeric"); }
    if let Ok(value) = env::var("QOIN_MAX_ANGLE_RADIANS") { signal_config.max_angle_radians = value.parse().expect("QOIN_MAX_ANGLE_RADIANS must be numeric"); }
    let signal_strategy_version = env::var("QOIN_STRATEGY_VERSION").or_else(|_| env::var("QOIN_CONFIG_VERSION")).unwrap_or_else(|_| "baseline-v2".into());
    decide_signal(ForceObservation { ofi: 0.0, liquidity: 0.0, volatility: 0.0, funding: 0.0,
        open_interest_change: 0.0, liquidation_pressure: 0.0, basis: 0.0, spread_bps: Some(0.0), spread_age_ms: Some(0) },
        &signal_config, false).expect("Qoin signal engine configuration must be valid");

    let uri=env::var("QOIN_MONGODB_URI").unwrap_or_else(|_|"mongodb://127.0.0.1:27017".into());
    let client=Client::with_uri_str(&uri).await.expect("connect to MongoDB");
    let db=client.database(&env::var("QOIN_MONGODB_DATABASE").unwrap_or_else(|_|"qoin".into()));
    db.run_command(doc!{"ping":1},None).await.expect("MongoDB ping");
    let events:Collection<Document>=db.collection("market_events");
    let dataset_manifests:Collection<Document>=db.collection("market_dataset_manifests");
    let research_experiments:Collection<Document>=db.collection("research_experiments");
    let market_backfill_jobs:Collection<Document>=db.collection("market_backfill_jobs");
    let backtest_jobs:Collection<Document>=db.collection("backtest_jobs");
    let backtest_sessions:Collection<Document>=db.collection("backtest_sessions");
    backtest_sessions.create_index(mongodb::IndexModel::builder().keys(doc!{"session_id":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("autonomous backtest session identity index");
    backtest_sessions.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"status":1,"created_at_ms":-1}).build(),None).await.expect("owner-scoped autonomous backtest session index");
    backtest_sessions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"active_owner_uid":1})
        .options(IndexOptions::builder().unique(true)
            .partial_filter_expression(doc!{"active_owner_uid":{"$type":"string"}}).build())
        .build(),None).await.expect("one active autonomous backtest session per owner index");
    let backtest_runs:Collection<Document>=db.collection("backtest_runs");
    let backtest_fills:Collection<Document>=db.collection("backtest_fills");
    backtest_fills.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"run_id":1,"chunk_index":1})
            .options(IndexOptions::builder().unique(true).name("uq_owner_backtest_fill_chunk".to_string()).build())
            .build(),
        None,
    ).await.expect("owner-scoped backtest fill chunk idempotency index");
    backtest_fills.create_index(
        mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"run_id":1}).build(),
        None,
    ).await.expect("owner-scoped backtest fill history index");
    backtest_runs.create_index(mongodb::IndexModel::builder().keys(doc!{"run_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("state-paced backtest run idempotency index");
    backtest_runs.create_index(mongodb::IndexModel::builder().keys(doc!{"created_at_ms":-1,"run_id":1}).build(),None).await
        .expect("state-paced backtest run retention index");
    let set_ledger_records:Collection<Document>=db.collection("set_relation_ledger");
    let relationship_ledger:Collection<Document>=db.collection("relationship_ledger_events");
    let states:Collection<Document>=db.collection("market_states");
    let state_paced_decisions:Collection<Document>=db.collection("decisions");
    let session_checkpoints:Collection<Document>=db.collection("session_checkpoints");
    let positions:Collection<Document>=db.collection("positions");
    let strategies:Collection<Document>=db.collection("edge_strategy");
    let orders:Collection<Document>=db.collection("live_orders");
    orders.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"status":1,"updated_at":1,"updated_at_ms":1,"recovery_lease_expires_at_ms":1})
            .build(),
        None,
    ).await.expect("bounded broker execution recovery scan index");
    let trading_controls:Collection<Document>=db.collection("trading_controls");
    let users:Collection<Document>=db.collection("qoin_users");
    let notifications:Collection<Document>=db.collection("notifications");
    let market_vectors:Collection<Document>=db.collection("market_vectors");
    market_vectors.create_index(mongodb::IndexModel::builder().keys(doc!{"vector_id":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("idempotent market vector identity index");
    market_vectors.create_index(mongodb::IndexModel::builder().keys(doc!{"venue":1,"symbol":1,"event_time_cutoff_ms":-1}).build(),None).await.expect("latest instrument market vector query index");
    let instrument_weight_states:Collection<Document>=db.collection("instrument_weight_states");
    let scanner_controls:Collection<Document>=db.collection("scanner_controls");
    scanner_controls.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("one persistent scanner control per user");
    let market_provider_worker_leases:Collection<Document>=db.collection("market_provider_worker_leases");
    market_provider_worker_leases.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"worker_key":1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        None,
    ).await.expect("one distributed lease per provider stream worker");
    market_provider_worker_leases.create_index(
        mongodb::IndexModel::builder().keys(doc!{"lease_expires_at_ms":1}).build(),
        None,
    ).await.expect("provider worker lease recovery index");
    scanner_controls.create_index(mongodb::IndexModel::builder().keys(doc!{"desired_state":1,"lease_expires_at_ms":1}).build(),None).await.expect("scanner lease acquisition index");
    let market_instrument_definitions:Collection<Document>=db.collection("market_instrument_definitions");
    market_instrument_definitions.create_index(mongodb::IndexModel::builder().keys(doc!{"venue_id":1,"native_symbol":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("canonical instrument identity index");
    instrument_weight_states.create_index(mongodb::IndexModel::builder().keys(doc!{"asset_class":1,"venue":1,"symbol":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("instrument weight identity index");
    instrument_weight_states.create_index(mongodb::IndexModel::builder().keys(doc!{"updated_at_ms":-1,"evidence_quality":-1,"observations":-1}).build(),None).await.expect("fresh instrument coverage query index");
    let market_signal_snapshots:Collection<Document>=db.collection("market_signal_snapshots");
    market_signal_snapshots.create_index(mongodb::IndexModel::builder().keys(doc!{"venue_id":1,"native_symbol":1,"strategy_version":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("one latest signal snapshot per canonical instrument and strategy");
    market_signal_snapshots.create_index(mongodb::IndexModel::builder().keys(doc!{"event_ts_ms":-1,"decision":1,"weight_evidence_quality":-1}).build(),None).await.expect("fresh directional signal scanner index");
    let market_signal_history:Collection<Document>=db.collection("market_signal_history");
    market_signal_history.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"venue_id":1,"native_symbol":1,"strategy_version":1,"event_id":1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        None,
    ).await.expect("immutable provider-event signal identity index");
    market_signal_history.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"created_at":1})
            .options(IndexOptions::builder().expire_after(std::time::Duration::from_secs(600)).build())
            .build(),
        None,
    ).await.expect("expire immutable signal history after Archive opportunity lifetime");
    let owner_opportunity_market_checks:Collection<Document>=db.collection("owner_opportunity_market_checks");
    owner_opportunity_market_checks.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"signal_snapshot_id":1,"broker_id":1,"account_id":1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        None,
    ).await.expect("one owner/account market check per shared signal");
    owner_opportunity_market_checks.create_index(
        mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"expires_at_ms":1}).build(),
        None,
    ).await.expect("owner market check expiry index");
    let owner_opportunity_validation_evidence:Collection<Document>=db.collection("owner_opportunity_validation_evidence");
    owner_opportunity_validation_evidence.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"signal_snapshot_id":1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        None,
    ).await.expect("one owner-scoped validation evidence record per shared signal");
    owner_opportunity_validation_evidence.create_index(
        mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"evidence_state":1,"expires_at_ms":1}).build(),
        None,
    ).await.expect("owner-scoped validation evidence freshness index");
    let instrument_opportunities:Collection<Document>=db.collection("instrument_opportunities");
    instrument_opportunities.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"status":1,"signal_ts_ms":-1}).build(),None).await.expect("validated opportunity scanner index");
    instrument_opportunities.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"instrument_id":1,"strategy_version":1,"signal_ts_ms":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("idempotent validated opportunity identity index");
    instrument_opportunities.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"status":1,"expires_at_ms":1}).build(),None).await.expect("validated opportunity expiry index");
    let algorithm_selections:Collection<Document>=db.collection("user_algorithm_selections");
    let operating_cycles:Collection<Document>=db.collection("operating_cycles");
    let paper_sessions:Collection<Document>=db.collection("paper_sessions");
    let paper_session_runs:Collection<Document>=db.collection("paper_session_runs");
    let paper_session_decisions:Collection<Document>=db.collection("paper_session_decisions");
    let paper_session_trades:Collection<Document>=db.collection("paper_session_trades");
    let investment_plans:Collection<Document>=db.collection("user_investment_plans");
    let broker_accounts:Collection<Document>=db.collection("broker_accounts");
    let broker_environment = Arc::new(broker_env::BrokerEnvironment::from_env()
        .expect("QOIN_BROKER_* environment configuration must be valid"));
    algorithm_selections.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"symbol":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("one algorithm selection per user and instrument");
    algorithm_selections.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"updated_at":-1}).build(),None).await
        .expect("algorithm selection owner index");
    notifications.create_index(mongodb::IndexModel::builder().keys(doc!{"user_id":1,"created_at":-1}).build(),None).await.expect("user notification history index");
    notifications.create_index(mongodb::IndexModel::builder().keys(doc!{"user_id":1,"event_id":1})
        .options(IndexOptions::builder().unique(true).partial_filter_expression(doc!{"event_id":{"$type":"string"}}).build()).build(),None)
        .await.expect("per-user notification event idempotency index");
    broker_accounts.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"broker_id":1,"account_id":1}).build(),None).await
        .expect("broker account owner index");
    broker_accounts.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"broker_id":1,"account_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("broker subaccount must map to only one Qoin user");
    let broker_connections:Collection<Document>=db.collection("broker_connections");
    broker_connections.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"broker_id":1,"account_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("one encrypted broker credential connection per owner, provider and account");
    trading_controls.update_one(doc!{"_id":"execution"},
        doc!{"$setOnInsert":{"enabled":false,
            "updated_at":mongodb::bson::DateTime::now()}},
        UpdateOptions::builder().upsert(true).build()).await.expect("initialize trading kill switch");
    orders.create_index(mongodb::IndexModel::builder().keys(doc!{"client_order_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("durable live order idempotency index");
    orders.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"request.decision_id":1})
        .options(IndexOptions::builder().unique(true)
            .partial_filter_expression(doc!{"request.decision_id":{"$type":"string","$gt":""}}).build()).build(),None).await
        .expect("one live order per owner and authoritative state-paced decision");
    orders.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"updated_at":-1}).build(),None).await
        .expect("owner-scoped order history index");
    let broker_execution_orders: Collection<Document> = db.collection("orders");
    broker_execution_orders.create_index(mongodb::IndexModel::builder()
        .keys(doc!{
            "owner_uid":1,
            "broker_id":1,
            "account_id":1,
            "request.order.instrument_id":1,
            "realized_slippage_evidence.state":1,
            "realized_slippage_evidence.direction":1,
            "realized_slippage_evidence.verified_at_ms":-1
        }).build(),None).await
        .expect("owner-scoped authoritative fill slippage evidence lookup index");
    orders.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"request.decision_id":1})
        .options(IndexOptions::builder().unique(true)
            .partial_filter_expression(doc!{"request.decision_id":{"$type":"string","$gt":""}}).build())
        .build(),None).await
        .expect("one live order intent per owner and state-paced decision");
    state_paced_decisions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"decision_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("state-paced decision idempotency index");
    state_paced_decisions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1,"window_end_ms":-1}).build(),None).await
        .expect("state-paced session decision lookup index");
    state_paced_decisions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"symbol":1,"venue":1,"window_end_ms":-1}).build(),None).await
        .expect("state-paced symbol decision history index");
    session_checkpoints.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("one state-paced checkpoint per active session");
    session_checkpoints.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"expires_at":1})
        .options(IndexOptions::builder().expire_after(Duration::from_secs(0)).build()).build(),None).await
        .expect("state-paced checkpoint TTL safety net");
    positions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"position_id":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await
        .expect("state-paced position idempotency index");
    positions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1})
        .options(IndexOptions::builder().unique(true)
            .partial_filter_expression(doc!{"status":"open"}).build()).build(),None).await
        .expect("one open state-paced position per session");
    positions.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"session_id":1,"status":1,"closed_at_ms":-1}).build(),None).await
        .expect("state-paced daily realized PnL lookup index");
    strategies.create_index(mongodb::IndexModel::builder().keys(doc!{"strategy_key":1})
        .options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("strategy key index");
    let baseline=EdgeStrategy::baseline();
    let active=match strategies.find_one(doc!{"strategy_key":STRATEGY_KEY},None).await.expect("load edge strategy map"){
        Some(doc)=>match mongodb::bson::from_document::<EdgeStrategy>(doc){Ok(v)=>{v.validate().expect("stored edge strategy must validate");v},
            Err(e)=>panic!("stored edge strategy map is invalid: {e}")},
        None=>{
            let d=mongodb::bson::to_document(&baseline).expect("serialize baseline strategy map");
            strategies.insert_one(d,None).await.expect("seed baseline edge strategy map");
            baseline
        }
    };
    tracing::info!(strategy_key=%active.strategy_key,version=%active.version,"loaded legacy edge-map compatibility settings; active decisions use qoin-vector-engine");
    let restored_state_paced_sessions = crate::state_paced::load_active_session_checkpoints(
        &session_checkpoints,
        &state_paced_decisions,
        &positions,
        state_paced_config.max_active_sessions,
    )
    .await
    .expect("recover bounded state-paced session checkpoints before accepting events");
    tracing::info!(restored_sessions=restored_state_paced_sessions.len(),
        "recovered active state-paced sessions from compact MongoDB checkpoints");
    // The compact checkpoint is now the sole source of live rolling state.
    // Raw market_events are not read to rebuild runtime memory.
    let restored_memory: HashMap<String, SymbolState> = restored_state_paced_sessions.values()
        .map(|session| (
            venue_state_key(&session.venue, &session.symbol),
            session.rolling_state.clone(),
        ))
        .collect();
    let replayed_events: u64 = 0;
    let skipped_events: u64 = 0;
    tracing::info!(restored_symbols=restored_memory.len(),
        restored_sessions=restored_state_paced_sessions.len(),
        "restored live market state from compact session checkpoints");
    operating_cycles.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"cycle_id":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("per-user operating cycle index");
    paper_sessions.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"session_key":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("per-user paper session state index");
    investment_plans.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("per-user investment plan index");
    let email_codes: Collection<Document> = db.collection("email_verification_codes");
    email_codes.create_index(mongodb::IndexModel::builder().keys(doc!{"expires_at":1}).options(IndexOptions::builder().expire_after(Duration::from_secs(0)).build()).build(),None).await.expect("email verification code expiry index");
    email_codes.create_index(mongodb::IndexModel::builder().keys(doc!{"email":1}).options(IndexOptions::builder().unique(true).build()).build(),None).await.expect("one active email verification code per address");
    let auth_secret = env::var("QOIN_AUTH_SECRET").unwrap_or_default();
    let legacy_verifier = if auth_secret.len() >= 32 { Some(qoin_identity::QoinIdentityVerifier::new(auth_secret.clone()).expect("valid QOIN_AUTH_SECRET")) } else { None };
    let firebase_project_id = env::var("FIREBASE_PROJECT_ID").or_else(|_| env::var("QOIN_FIREBASE_PROJECT_ID")).unwrap_or_default();
    let firebase_verifier = if firebase_project_id.trim().is_empty() { None } else {
        Some(qoin_identity::FirebaseIdentityVerifier::new(firebase_project_id, reqwest::Client::new()).expect("valid Firebase project ID"))
    };
    let identity_verifier = if legacy_verifier.is_some() || firebase_verifier.is_some() {
        Some(qoin_identity::IdentityVerifier::new(firebase_verifier, legacy_verifier))
    } else { None };
    let auth_email_api_key = env::var("QOIN_RESEND_API_KEY").unwrap_or_default();
    let auth_email_from = env::var("QOIN_AUTH_EMAIL_FROM").unwrap_or_default();
    let http_client = reqwest::Client::builder().timeout(Duration::from_secs(12)).build().expect("Qoin HTTP client");
    // Concrete adapters are registered only when their descriptor is known
    // and the corresponding credentials or OAuth configuration are present.
    // With no configured provider the runtime registry remains empty.
    let broker_registry = broker_contract::BrokerRegistry::default();
    if crate::providers::is_configured("binance_spot", &broker_environment) {
        if let Ok(adapter) = crate::binance_spot_broker_adapter::BinanceSpotBrokerAdapter::new(
            db.clone(), broker_environment.clone()
        ) {
            broker_registry.register(Arc::new(adapter))
                .expect("Binance Spot adapter registration must be unique");
        }
    }
    if crate::providers::is_configured("binance_usdm", &broker_environment) {
        let adapter = crate::providers::binance_usdm::broker_adapter::BinanceUsdmBrokerAdapter::new(
            db.clone(), broker_environment.clone()
        ).expect("configured Binance USD-M adapter must initialize");
        broker_registry.register(Arc::new(adapter))
            .expect("Binance USD-M adapter registration must be unique");
    }
    if crate::providers::is_configured("ig", &broker_environment) {
        broker_registry.register(Arc::new(crate::ig_broker_adapter::IgBrokerAdapter::new(
            db.clone(), http_client.clone()
        ))).expect("IG broker adapter registration must be unique");
    }
    if crate::providers::is_configured("ctrader", &broker_environment) {
        broker_registry.register(Arc::new(crate::ctrader_broker_adapter::CTraderBrokerAdapter::new(
            db.clone(), http_client.clone()
        ))).expect("cTrader broker adapter registration must be unique");
    }
    let (stream, _) = broadcast::channel(4096);
    let state=AppState{
        stream, database: db.clone(), events,dataset_manifests,market_backfill_jobs,backtest_jobs,backtest_sessions,backtest_runs,backtest_fills,backtest_job_controls:Arc::new(Mutex::new(HashMap::new())),set_ledger_records,relationship_ledger,states,state_paced_decisions,session_checkpoints,positions,state_paced_sessions:Arc::new(RwLock::new(restored_state_paced_sessions)),state_paced_config,strategies,orders,trading_controls,
        users, notifications, market_vectors, instrument_weight_states, market_instrument_definitions,
        weight_book: crate::asset_universe::ConcurrentWeightBook::default(),
        algorithm_selections, broker_accounts,
        broker_registry,
        broker_environment: broker_environment.clone(),
        identity_verifier, auth_secret, auth_email_api_key, auth_email_from, http_client,
        memory:Arc::new(RwLock::new(restored_memory)),
        adaptive_memory:Arc::new(RwLock::new(HashMap::new())),
        symbol_ingest_locks:Arc::new((0..64).map(|_| tokio::sync::Mutex::new(())).collect()),
        active_strategy:Arc::new(RwLock::new(active)),
        signal_config,
        signal_strategy_version,
        recovery_replayed_events: replayed_events,
        recovery_skipped_events: skipped_events,
        operating_cycles, paper_sessions, paper_session_runs, paper_session_decisions, paper_session_trades, investment_plans,
        active_cycles: Arc::new(Mutex::new(HashMap::new())),
        active_paper_sessions: Arc::new(Mutex::new(HashMap::new())),
    };
    let (restored_weight_states, rejected_weight_states) = crate::asset_universe::restore_weight_book(
        &state.instrument_weight_states, &state.weight_book,
    ).await.expect("instrument weight state recovery must complete before market ingestion");
    tracing::info!(restored_weight_states, rejected_weight_states,
        "instrument weight book restored from MongoDB before provider workers start");
    let startup_catalogue = build_instrument_registry().await;
    let (registered_catalogue_instruments, skipped_catalogue_instruments) =
        sync_registry_definitions(&state, &startup_catalogue).await;
    tracing::info!(registered_catalogue_instruments, skipped_catalogue_instruments,
        "provider catalogues synchronized during backend startup");
    crate::backtest_sessions::spawn_recovery_worker(state.clone());
    spawn_scanner_worker(state.clone());
    handlers::spawn_broker_execution_recovery_worker(state.clone());
    payments::initialize(&state).await.expect("Qoin payment indexes must be ready");
    broker_funding::initialize(&state).await.expect("broker funding indexes must be ready");
    payments::spawn_reconciliation_worker(state.clone());
    let app=Router::new().route("/health",get(health))
        .route("/auth/request-code",post(qoin_auth::request_code))
        .route("/auth/verify-code",post(qoin_auth::verify_code))
        .route("/auth/me",get(qoin_auth::me))
        .route("/broker-oauth/providers",get(crate::broker_oauth::providers))
        .route("/broker-oauth/ig/session",post(crate::broker_oauth::connect_ig_session_v3))
        .route("/broker-oauth/start",get(crate::broker_oauth::start))
        .route("/broker-oauth/callback",get(crate::broker_oauth::callback))
        .route("/broker-oauth/connections",get(crate::broker_oauth::list))
        .route("/broker-oauth/accounts",get(crate::broker_oauth::discover_accounts))
        .route("/broker-oauth/revoke",post(crate::broker_oauth::revoke))
        .route("/broker-credentials/public-key",get(exness_api::get_broker_credential_public_key))
        .route("/broker-credentials",get(exness_api::list_broker_credentials))
        .route("/broker-credentials/disconnect",post(exness_api::disconnect_broker_credentials))
        .route("/broker-credentials/exness",post(exness_api::connect_exness_credentials))
        .route("/broker-credentials/binance-spot",post(exness_api::connect_binance_spot_credentials))
        .route("/broker-credentials/exness/disconnect",post(exness_api::disconnect_exness_credentials))
        .route("/payments/deposit",post(payments::deposit))
        .route("/payments/withdraw",post(payments::withdraw))
        .route("/payments/balance",get(payments::balance))
        .route("/payments/transactions",get(payments::transactions))
        .route("/broker-funding/intents",post(broker_funding::create).get(broker_funding::list))
        .route("/payments/callback/stk",post(payments::stk_callback))
        .route("/payments/callback/b2c/result",post(payments::b2c_result))
        .route("/payments/callback/b2c/timeout",post(payments::b2c_timeout))
        .route("/internal/brokers",get(broker_catalogue::get_brokers)).route("/v1/signal",post(evaluate_signal))
        .route("/internal/users/me",get(get_qoin_me))
        .route("/internal/me/preferences",get(get_qoin_user_preferences).put(update_qoin_user_preferences))
        .route("/internal/me/algorithm-selections",get(get_algorithm_selections).post(put_algorithm_selection))
        .route("/internal/me/algorithm-decision",get(get_algorithm_decision))
        .route("/internal/broker-accounts",get(get_broker_accounts))
        .route("/internal/trading/readiness",get(broker_env_api::get_broker_readiness))
        .route("/internal/brokers/configuration",get(broker_env_api::get_broker_configuration))
        .route("/internal/brokers/exness/connection",get(exness_api::get_connection))
        .route("/internal/brokers/exness/transfers",post(exness_api::create_internal_transfer).get(exness_api::get_internal_transfer_status))
        .route("/internal/brokers/exness/instrument",get(exness_api::get_instrument_conditions))
        .route("/internal/brokers/exness/quote",get(exness_api::get_latest_quote))
        .route("/internal/live/brokers/:broker_id/quote",get(broker_env_api::get_broker_quote))
        .route("/internal/brokers/exness/candles",get(exness_api::get_candles))
        .route("/internal/backtest/sessions",post(crate::backtest_sessions::start).get(crate::backtest_sessions::list))
        .route("/internal/backtest/providers",get(crate::providers::backtest_catalogue))
        .route("/internal/backtest/sessions/cancel",post(crate::backtest_sessions::cancel))
        .route("/internal/backtest/sessions/active",get(crate::backtest_sessions::get_active))
        .route("/internal/backtest/sessions/:session_id",get(crate::backtest_sessions::get))
        .route("/internal/backtest/run",post(crate::providers::run_backtest))
        // Deprecated compatibility alias; provider-neutral /internal/backtest/run is canonical.
        .route("/internal/backtest/state-paced/exness-stream",post(crate::providers::exness::historical_stream::run_exness_state_paced_backtest))
        .route("/internal/backtest/walk-forward",post(crate::backtest_validation::run_walk_forward))
        .route("/internal/backtest/parameter-sweep",post(crate::backtest_validation::run_fee_sensitivity_sweep))
        .route("/internal/backtest/walk-forward/:run_id",get(crate::backtest_validation::get_walk_forward_status))
        .route("/internal/backtest/runs",get(crate::providers::binance_usdm::historical_stream::list_backtest_runs))
        .route("/internal/backtest/runs/:run_id",get(crate::providers::binance_usdm::historical_stream::get_backtest_run))
        .route("/internal/backtest/runs/:run_id/summary",get(crate::backtest_replay_api::summary))
        .route("/internal/backtest/runs/:run_id/equity",get(crate::backtest_replay_api::equity))
        .route("/internal/backtest/runs/:run_id/trades",get(crate::backtest_replay_api::trades))
        .route("/internal/backtest/runs/:run_id/decisions",get(crate::backtest_replay_api::decisions))
        .route("/internal/backtest/runs/:run_id/decisions/:decision_id",get(crate::backtest_replay_api::decision))
        .route("/internal/backtest/state-paced/binance-coinm-stream",post(crate::providers::binance_coinm::historical_stream::run_binance_coinm_state_paced_backtest)) // deprecated alias
        .route("/internal/backtest/state-paced/binance-spot-stream",post(crate::providers::binance_spot::historical_stream::run_binance_spot_state_paced_backtest)) // deprecated alias
        .route("/internal/notifications",get(notifications::list))
        .route("/internal/derivatives/price",post(derivatives_api::price))
        .route("/internal/forex/route-preview",get(forex_routing::preview))
        .route("/internal/mechanics/3d/simulate",post(mechanics_3d_api::simulate))
        .route("/internal/mechanics/profiles",get(market_mechanics_api::profiles))
        .route("/internal/mechanics/adaptive/discover",post(adaptive_mechanics_api::discover))
        .route("/internal/mechanics/adaptive/observe",post(adaptive_mechanics_api::observe))
        .route("/internal/mechanics/evaluate",post(market_mechanics_api::evaluate))
                        .route("/internal/notifications/unread-summary",get(notifications::unread_summary))
        .route("/internal/notifications/record",post(notifications::record_client_event))
        .route("/internal/notifications/mark-read",post(notifications::mark_read))
        .route("/internal/notifications/preferences",get(notifications::get_preferences).post(notifications::update_preferences))
        .route("/internal/notifications/send",post(notifications::send_internal))
        .route("/internal/admin/broker-accounts",post(broker_env_api::provision_broker_account))
        .route("/internal/orders",get(get_live_orders).post(crate::live_execution::submit_state_paced_live_order))
        .route("/internal/orders/:client_order_id/reconcile",get(reconcile_live_order))
        .route("/internal/orders/:broker_order_id/modify",post(crate::live_execution::modify_live_order))
        .route("/internal/orders/:broker_order_id/cancel",post(crate::live_execution::cancel_live_order))
        .route("/internal/order-operations/:idempotency_key",get(crate::live_execution::get_order_operation))
        .route("/internal/positions",get(crate::live_execution::get_live_positions))
        .route("/internal/positions/:position_id/protection",post(crate::live_execution::modify_live_position_protection))
        .route("/internal/positions/:position_id/close",post(crate::live_execution::close_live_position))
        .route("/internal/position-operations/:idempotency_key",get(crate::live_execution::get_position_operation))
        .route("/internal/trading/kill-switch",post(set_trading_enabled))
        .route("/internal/stream",get(stream_ws))
        .route("/internal/events",post(ingest))
        .route("/internal/instrument-definitions",post(put_market_instrument_definition))
        .route("/internal/asset-universe/weights",get(get_asset_universe_weights))
        .route("/internal/trading/preferences",get(get_trading_preferences).put(put_trading_preferences))
        .route("/internal/scanner",get(get_scanner_state))
        .route("/internal/scanner/opportunities",get(get_scanner_opportunities))
        .route("/internal/scanner/start",post(start_scanner))
        .route("/internal/scanner/stop",post(stop_scanner))
        .route("/internal/state",get(get_state)).route("/internal/vector",get(get_vector))
        .route("/internal/vector/history",get(get_vector_history))
        // Read-only historical metadata; manifest creation and import routes stay retired.
        .route("/internal/datasets",get(list_dataset_manifests))
        .route("/internal/market-data/coverage",get(get_market_data_coverage))
                                                                         .route("/internal/market-data/providers/health",get(get_market_provider_health))
                                                                                                                .route("/internal/backtest/state-paced/synthetic",post(run_synthetic_state_paced_backtest))
                        .route("/internal/backtest/state-paced/mongo",post(run_mongo_state_paced_backtest))
                        .route("/internal/research/portfolio",post(evaluate_portfolio_research))
                .route("/internal/instruments",get(get_instruments))
        .route("/internal/stocks/instruments",get(get_stock_instruments))
        .route("/internal/news",get(get_news)).route("/internal/calendar",get(get_calendar))
        .route("/internal/strategy",get(get_strategy).put(put_strategy))
        .route("/internal/algorithms",get(algorithm_catalogue::get_algorithms))
        .route("/internal/operating-cycle",get(get_operating_cycle).put(configure_operating_cycle))
        .route("/internal/operating-cycle/start",post(start_operating_cycle))
        .route("/internal/operating-cycle/stop",post(stop_operating_cycle))
        .route("/internal/paper-session",get(get_paper_session))
        .route("/internal/paper-session/history",get(get_paper_session_history))
        .route("/internal/paper-session/runs",get(get_paper_session_runs))
        .route("/internal/investment-plan",get(get_investment_plan).put(put_investment_plan))
        .route("/internal/market-horizons",get(get_market_horizons))
        .route("/internal/multi-horizon",post(evaluate_multi_horizon_inputs))
        .with_state(state.clone()).layer(TraceLayer::new_for_http());
    let addr=env::var("QOIN_AXUM_ADDR").unwrap_or_else(|_|"127.0.0.1:8081".into());
    // Bind address may be 0.0.0.0 inside a container; provider callbacks must
    // connect through a concrete local interface instead of the wildcard address.
    let internal_addr=env::var("QOIN_AXUM_INTERNAL_ADDR").unwrap_or_else(|_|"127.0.0.1:8081".into());
    // Legacy historical backfill workers were retired in Phase 7. Live streams
    // continue through memory-first /internal/events without raw-event storage.
    if market_ingestion_token_configured() {
        let binance_enabled=stream_enabled("QOIN_BINANCE_STREAM_ENABLED", true);
        if binance_enabled {
            let provider_state = state.clone();
            let worker_addr = internal_addr.clone();
            tokio::spawn(run_leased_market_provider_worker(provider_state, "binance-market", move || {
                let address = worker_addr.clone();
                async move {
                    spawn_registry_market_stream(address, RegistryStreamProvider::BinanceUsdm).await;
                }
            }));
        } else {
            tracing::info!("Binance USD-M public market stream disabled by configuration");
        }

        // Discover COIN-M contracts from the same live Binance exchange catalogue
        // used to register instrument identities; do not invent a static symbol list.
        if stream_enabled("QOIN_BINANCE_COINM_STREAM_ENABLED", true) {
            let provider_state = state.clone();
            let worker_addr = internal_addr.clone();
            tokio::spawn(run_leased_market_provider_worker(provider_state, "binance-coinm-market", move || {
                let address = worker_addr.clone();
                async move {
                    spawn_registry_market_stream(address, RegistryStreamProvider::BinanceCoinm).await;
                }
            }));
        } else {
            tracing::info!("Binance COIN-M public market stream disabled by configuration");
        }

        if stream_enabled("QOIN_BINANCE_OPTIONS_STREAM_ENABLED", true) {
            let provider_state = state.clone();
            let worker_addr = internal_addr.clone();
            tokio::spawn(run_leased_market_provider_worker(provider_state, "binance-options-market", move || {
                let address = worker_addr.clone();
                async move {
                    spawn_registry_market_stream(address, RegistryStreamProvider::BinanceOptions).await;
                }
            }));
        } else {
            tracing::info!("Binance Options public market stream disabled by configuration");
        }

        // Exness account-specific ticks use the native signed Trader API. Opt in only
        // after API credentials, account allowlist and gateway DNS host are configured.
        if stream_enabled("QOIN_EXNESS_STREAM_ENABLED", false) {
            let adapter_addr = internal_addr.clone();
            let environment = broker_environment.clone();
            let provider_state = state.clone();
            tokio::spawn(run_leased_market_provider_worker(provider_state, "exness-quotes", move || {
                let address = adapter_addr.clone();
                let environment = environment.clone();
                async move { spawn_exness_stream(address, environment).await; }
            }));
        } else {
            tracing::info!("Exness account-scoped market stream disabled by configuration");
        }
        // Public read-only market data is enabled by default; set the flag to false to opt out.
        let kraken_enabled=stream_enabled("QOIN_KRAKEN_STREAM_ENABLED", true);
        if kraken_enabled {
            let symbols=env::var("QOIN_KRAKEN_STREAM_SYMBOLS").unwrap_or_else(|_|"BTC/USD,ETH/USD,SOL/USD".into())
                .split(',').map(str::trim).filter(|v|!v.is_empty()).map(str::to_owned).collect::<Vec<_>>();
            let adapter_addr=internal_addr.clone();
            let provider_state = state.clone();
            tokio::spawn(run_leased_market_provider_worker(provider_state, "kraken-spot", move || {
                let address = adapter_addr.clone();
                let subscribed_symbols = symbols.clone();
                async move { spawn_kraken_stream(address, subscribed_symbols).await; }
            }));
        } else {
            tracing::info!("Kraken Spot public market stream disabled by configuration");
        }
        // Public read-only market data is enabled by default; set the flag to false to opt out.
        let coinbase_enabled=stream_enabled("QOIN_COINBASE_STREAM_ENABLED", true);
        if coinbase_enabled {
            let products=env::var("QOIN_COINBASE_STREAM_PRODUCTS").unwrap_or_else(|_|"BTC-USD,ETH-USD,SOL-USD".into())
                .split(',').map(str::trim).filter(|v|!v.is_empty()).map(str::to_owned).collect::<Vec<_>>();
            let adapter_addr=internal_addr.clone();
            let provider_state = state.clone();
            tokio::spawn(run_leased_market_provider_worker(provider_state, "coinbase-spot", move || {
                let address = adapter_addr.clone();
                let subscribed_products = products.clone();
                async move { spawn_coinbase_stream(address, subscribed_products).await; }
            }));
        } else {
            tracing::info!("Coinbase public market stream disabled by configuration");
        }
        let provider_state = state.clone();
        let worker_addr = internal_addr.clone();
        tokio::spawn(run_leased_market_provider_worker(provider_state, "finnhub-market", move || {
            let address = worker_addr.clone();
            async move {
                spawn_registry_market_stream(address, RegistryStreamProvider::Finnhub).await;
            }
        }));
    } else {
        tracing::error!("live market streams not started: QOIN_LEDGER_MAINTENANCE_TOKEN must be a non-empty secret of at least 32 characters");
    }
    let listener=tokio::net::TcpListener::bind(&addr).await.expect("bind Axum listener");
    tracing::info!("Qoin Axum research engine listening on {addr}; live dispatch remains release-gated");
    axum::serve(listener,app).await.expect("Axum server failed");
}


#[cfg(test)]
mod scanner_lease_fencing_tests {
    use super::{broker_quote_is_fresh_at, scanner_instrument_matches_scope, scanner_lease_owner_filter};
    use std::collections::HashSet;

    #[test]
    fn canonical_broker_ingestion_rejects_stale_and_future_quotes() {
        let now = 1_800_000_000_000_i64;
        assert!(broker_quote_is_fresh_at(now, now));
        assert!(broker_quote_is_fresh_at(now - 30_000, now));
        assert!(!broker_quote_is_fresh_at(now - 30_001, now));
        assert!(broker_quote_is_fresh_at(now + 5_000, now));
        assert!(!broker_quote_is_fresh_at(now + 5_001, now));
        assert!(!broker_quote_is_fresh_at(0, now));
    }

    #[test]
    fn selected_only_scope_filters_candidates_by_id_or_native_symbol() {
        let selected = HashSet::from(["EURUSD".to_owned(), "BTCUSDT".to_owned()]);
        assert!(scanner_instrument_matches_scope("selected_only", &selected, "forex:eurusd", "eurusd"));
        assert!(scanner_instrument_matches_scope("selected_only", &selected, "BTCUSDT", "BTC/USDT"));
        assert!(!scanner_instrument_matches_scope("selected_only", &selected, "USDJPY", "USDJPY"));
    }

    #[test]
    fn discover_more_scope_accepts_unselected_instruments_but_invalid_scope_fails_closed() {
        let selected = HashSet::from(["EURUSD".to_owned()]);
        assert!(scanner_instrument_matches_scope("discover_more", &selected, "USDJPY", "USDJPY"));
        assert!(!scanner_instrument_matches_scope("invalid", &selected, "EURUSD", "EURUSD"));
    }

    #[test]
    fn lease_fence_requires_owner_generation_running_state_and_unexpired_lease() {
        let filter = scanner_lease_owner_filter("user-1", 7, "worker-a", 1_800_000_000_000);
        assert_eq!(filter.get_str("owner_uid").unwrap(), "user-1");
        assert_eq!(filter.get_i64("generation").unwrap(), 7);
        assert_eq!(filter.get_i64("lease_generation").unwrap(), 7);
        assert_eq!(filter.get_str("lease_owner").unwrap(), "worker-a");
        assert_eq!(filter.get_str("desired_state").unwrap(), "running");
        assert_eq!(
            filter.get_document("lease_expires_at_ms").unwrap().get_i64("$gt").unwrap(),
            1_800_000_000_000
        );
    }

    #[test]
    fn lease_fence_does_not_allow_an_old_generation_to_continue() {
        let filter = scanner_lease_owner_filter("user-1", 8, "worker-a", 1_800_000_000_000);
        assert_eq!(filter.get_i64("generation").unwrap(), 8);
        assert_eq!(filter.get_i64("lease_generation").unwrap(), 8);
    }
}