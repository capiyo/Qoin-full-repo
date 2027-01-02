#![allow(unused_imports)]
use super::*;
use crate::handlers::*;
use rust_decimal::Decimal;
use std::str::FromStr;

const MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE: i64 = 500;

/// Match absent, null, and wrongly typed legacy values. MongoDB TTL indexes
/// only operate on BSON Date values, so integer timestamps are not sufficient.
fn market_vector_ttl_repair_filter() -> Document {
    doc! { "stored_at": { "$not": { "$type": "date" } }, "ttl_age_unknown": { "$ne": true } }
}

/// The original persistence time, only when the legacy value establishes it:
/// epoch milliseconds or RFC 3339 text, between 2000-01-01 and now.
fn legacy_stored_at_ms(value: Option<&mongodb::bson::Bson>) -> Option<i64> {
    use mongodb::bson::Bson;
    let millis = match value? {
        Bson::Int64(value) => *value,
        Bson::Double(value) if value.is_finite() => *value as i64,
        Bson::String(text) => chrono::DateTime::parse_from_rfc3339(text).ok()?.timestamp_millis(),
        _ => return None,
    };
    (946_684_800_000..=chrono::Utc::now().timestamp_millis())
        .contains(&millis)
        .then_some(millis)
}

/// Repair at most one bounded batch. The conditional update prevents this
/// migration from overwriting a valid timestamp written concurrently by the
/// current ingestion path. Rows with a readable original time keep that time.
/// Rows without one are marked and left undated, so TTL never deletes them.
async fn repair_market_vector_ttl_timestamps_once(
    collection: &Collection<Document>,
) -> mongodb::error::Result<u64> {
    let options = FindOptions::builder()
        .sort(doc! { "_id": 1 })
        .projection(doc! { "_id": 1, "stored_at": 1 })
        .limit(MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE)
        .build();
    let mut cursor = collection
        .find(market_vector_ttl_repair_filter(), Some(options))
        .await?;
    let mut selected_count = 0_u64;
    while let Some(document) = cursor.try_next().await? {
        let Some(id) = document.get("_id") else { continue };
        selected_count += 1;
        let change = match legacy_stored_at_ms(document.get("stored_at")) {
            Some(millis) => doc! { "stored_at": mongodb::bson::DateTime::from_millis(millis) },
            None => doc! { "ttl_age_unknown": true },
        };
        collection
            .update_one(
                doc! { "_id": id.clone(), "stored_at": { "$not": { "$type": "date" } } },
                doc! { "$set": change },
                None,
            )
            .await?;
    }
    // Selected, not modified: a concurrent writer may repair rows in between.
    Ok(selected_count)
}

/// Run one repair batch during startup. If the batch was full, continue in
/// background batches with a pause between them; never scan or update the
/// entire legacy collection in one startup operation.
async fn start_market_vector_ttl_repair(collection: Collection<Document>) {
    match repair_market_vector_ttl_timestamps_once(&collection).await {
        Ok(repaired) => {
            tracing::info!(
                processed_candidates = repaired,
                batch_limit = MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE,
                "processed legacy market-vector TTL timestamp repair batch"
            );
            if repaired < MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE as u64 {
                return;
            }
        }
        Err(error) => {
            tracing::error!(
                error = %error,
                "initial legacy market-vector TTL timestamp repair failed"
            );
            return;
        }
    }

    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            match repair_market_vector_ttl_timestamps_once(&collection).await {
                Ok(repaired) => {
                    tracing::info!(
                        processed_candidates = repaired,
                        batch_limit = MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE,
                        "processed legacy market-vector TTL timestamp repair batch"
                    );
                    if repaired < MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE as u64 {
                        break;
                    }
                }
                Err(error) => {
                    tracing::error!(
                        error = %error,
                        "legacy market-vector TTL timestamp repair failed; retrying"
                    );
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod market_vector_ttl_repair_tests {
    use super::{
        market_vector_ttl_repair_filter, repair_market_vector_ttl_timestamps_once,
        MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE,
    };
    use mongodb::{
        bson::{doc, DateTime, Document},
        Client,
    };

    #[tokio::test]
    async fn repairs_legacy_documents_in_bounded_batches() {
        let Ok(uri) = std::env::var("QOIN_TEST_MONGODB_URI") else {
            eprintln!("skipping MongoDB integration test: QOIN_TEST_MONGODB_URI is not set");
            return;
        };
        let client = Client::with_uri_str(&uri)
            .await
            .expect("connect to dedicated MongoDB test service");
        let database_name = format!("qoin_ttl_repair_test_{}", std::process::id());
        let database = client.database(&database_name);
        let collection_name = "market_vector_ttl_repair";
        let collection: mongodb::Collection<Document> = database.collection(collection_name);

        let valid_timestamp = DateTime::from_millis(1_700_000_000_000);
        let mut documents = Vec::with_capacity(504);
        documents.push(doc! { "_id": "legacy-missing" });
        for index in 0..502 {
            documents.push(doc! {
                "_id": format!("legacy-integer-{index}"),
                "stored_at": 1_700_000_000_000_i64
            });
        }
        documents.push(doc! {
            "_id": "already-valid",
            "stored_at": valid_timestamp.clone()
        });
        collection.insert_many(documents, None).await
            .expect("seed legacy and current market vector records");

        let first_batch = repair_market_vector_ttl_timestamps_once(&collection).await
            .expect("repair first bounded batch");
        assert_eq!(first_batch, MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE as u64);
        assert_eq!(
            collection.count_documents(market_vector_ttl_repair_filter(), None).await.unwrap(),
            3,
            "one pass must leave the three excess legacy records for the next batch"
        );

        let second_batch = repair_market_vector_ttl_timestamps_once(&collection).await
            .expect("repair second bounded batch");
        assert_eq!(second_batch, 3);
        assert_eq!(
            collection.count_documents(market_vector_ttl_repair_filter(), None).await.unwrap(),
            0,
            "all legacy records must now have BSON DateTime TTL timestamps"
        );

        assert_eq!(
            collection.count_documents(doc! { "ttl_age_unknown": true, "stored_at": { "$exists": false } }, None).await.unwrap(),
            1,
            "an undated record is kept and never given a date"
        );
        collection.insert_many(vec![
            doc! { "_id": "legacy-null", "stored_at": mongodb::bson::Bson::Null },
            doc! { "_id": "legacy-text", "stored_at": "2023-11-14T22:13:20Z" },
        ], None).await.unwrap();
        // A later run (as after a restart) picks up only what is still unrepaired.
        assert_eq!(repair_market_vector_ttl_timestamps_once(&collection).await.unwrap(), 2);
        assert_eq!(repair_market_vector_ttl_timestamps_once(&collection).await.unwrap(), 0);
        let text = collection.find_one(doc! { "_id": "legacy-text" }, None).await.unwrap().unwrap();
        assert_eq!(text.get_datetime("stored_at").unwrap(), &valid_timestamp);

        let preserved = collection.find_one(doc! { "_id": "already-valid" }, None).await
            .unwrap().expect("valid record remains present");
        assert_eq!(
            preserved.get_datetime("stored_at").unwrap(),
            &valid_timestamp,
            "migration must not reset a valid timestamp"
        );
        let _ = collection.drop(None).await;
        let _ = database.drop(None).await;
    }

    #[test]
    fn repair_filter_matches_missing_and_non_date_values_only() {
        let filter = market_vector_ttl_repair_filter();
        let stored_at = filter.get_document("stored_at").unwrap();
        let not = stored_at.get_document("$not").unwrap();
        assert_eq!(not.get_str("$type").unwrap(), "date");
    }

    #[test]
    fn repair_batches_are_bounded() {
        assert_eq!(MARKET_VECTOR_TTL_REPAIR_BATCH_SIZE, 500);
    }
}

#[cfg(test)]
fn is_legacy_checkpoint_ttl_index(index: &Document) -> bool {
    index.get_document("key").ok()
        .is_some_and(|keys| keys.contains_key("expires_at"))
        && index.contains_key("expireAfterSeconds")
}

#[cfg(test)]
mod checkpoint_index_migration_tests {
    use super::is_legacy_checkpoint_ttl_index;
    use mongodb::bson::doc;

    #[test]
    fn only_expiry_indexes_with_ttl_are_removed() {
        assert!(is_legacy_checkpoint_ttl_index(&doc! {
            "name":"expires_at_1",
            "key":{"expires_at":1},
            "expireAfterSeconds":0
        }));
        assert!(!is_legacy_checkpoint_ttl_index(&doc! {
            "name":"expires_at_1",
            "key":{"expires_at":1}
        }));
        assert!(!is_legacy_checkpoint_ttl_index(&doc! {
            "name":"session_id_1",
            "key":{"session_id":1},
            "expireAfterSeconds":0
        }));
    }
}


/// Run scanner evidence tasks with a hard upper bound on in-flight futures.
/// The provider semaphores used by the caller add a second, provider-specific cap.
const MAX_CANONICAL_BROKER_QUOTE_AGE_MS: i64 = 30_000;
const MAX_CANONICAL_BROKER_QUOTE_FUTURE_SKEW_MS: i64 = 5_000;

pub(crate) fn broker_quote_is_fresh_at(observed_at_ms: i64, now_ms: i64) -> bool {
    observed_at_ms > 0
        && observed_at_ms <= now_ms.saturating_add(MAX_CANONICAL_BROKER_QUOTE_FUTURE_SKEW_MS)
        && now_ms.saturating_sub(observed_at_ms) <= MAX_CANONICAL_BROKER_QUOTE_AGE_MS
}

/// Validate a broker account's native contract and submit its fresh quote to the
/// same canonical instrument registry and state-paced ingestion path used by
/// exchange streams. This is read-only market data; it never dispatches orders.
fn broker_quote_market_definition(
    broker_id: &str,
    spec: &crate::broker_contract::InstrumentSpec,
) -> Option<crate::market_instrument::InstrumentDefinition> {
    use crate::broker_contract::AssetClass;
    use crate::market_instrument::{InstrumentDefinition, MarketClass};

    if spec.validate().is_err()
        || !spec.broker_id.eq_ignore_ascii_case(broker_id)
        || spec.venue_id.trim().is_empty()
        || spec.venue_id.len() > 64
        || broker_id.trim().is_empty()
        || broker_id.len() > 64
    {
        return None;
    }
    let instrument_id = format!("broker:{}:{}", broker_id, spec.instrument_id);
    let native_symbol = format!("{}_{}", spec.broker_symbol, broker_id.to_ascii_uppercase());
    if native_symbol.len() > 96 { return None; }

    let mut definition = match spec.asset_class {
        AssetClass::Derivative => {
            // Derivatives are accepted only when the provider supplied and the
            // execution contract validated a complete canonical definition.
            let mut definition = spec.derivative_definition.clone()?;
            definition.instrument_id = instrument_id;
            definition.venue_id = spec.venue_id.clone();
            definition.native_symbol = native_symbol;
            if let Some(underlying) = definition.underlying_instrument_id.as_mut() {
                *underlying = format!("broker:{}:{}", broker_id, underlying);
            }
            definition
        }
        AssetClass::Other => return None,
        asset_class => {
            let market_class = match asset_class {
                AssetClass::Forex => MarketClass::Forex,
                AssetClass::Equity => MarketClass::Equity,
                AssetClass::Etf => MarketClass::Etf,
                AssetClass::Commodity => MarketClass::Commodity,
                AssetClass::Index => MarketClass::Index,
                AssetClass::FixedIncome => MarketClass::FixedIncome,
                AssetClass::Crypto => MarketClass::CryptoSpot,
                AssetClass::Derivative | AssetClass::Other => return None,
            };
            InstrumentDefinition {
                instrument_id,
                market_class,
                venue_id: spec.venue_id.clone(),
                native_symbol,
                underlying_instrument_id: None,
                base_currency: spec.base_currency.clone(),
                quote_currency: spec.quote_currency.clone(),
                settlement_currency: spec.settlement_currency.clone(),
                contract_multiplier: spec.contract_multiplier,
                tick_size: spec.tick_size,
                quantity_step: spec.quantity_step,
                activity_threshold: None,
                expiry_ts_ms: None,
                strike_price: None,
                option_right: None,
                settlement_type: None,
                exercise_style: None,
                margin_currency: None,
                inverse: false,
                contract_value: None,
                funding_interval_ms: None,
                last_trade_ts_ms: None,
                delivery_ts_ms: None,
            }
        }
    };
    if definition.validate().is_err() { return None; }
    // Keep venue and broker identity tied to the provider-native adapter.
    definition.venue_id = spec.venue_id.clone();
    Some(definition)
}

pub(crate) async fn ingest_broker_account_quote_into_engine(
    state: &AppState,
    broker_id: &str,
    spec: &crate::broker_contract::InstrumentSpec,
    quote: &crate::broker_contract::BrokerQuote,
) -> bool {
    use axum::response::IntoResponse as _;
    let now_ms = chrono::Utc::now().timestamp_millis();
    if !broker_quote_is_fresh_at(quote.observed_at_ms, now_ms)
        || !quote.broker_id.eq_ignore_ascii_case(broker_id)
        || quote.instrument_id != spec.instrument_id
        || quote.bid <= Decimal::ZERO
        || quote.ask < quote.bid
    {
        return false;
    }
    let Some(definition) = broker_quote_market_definition(broker_id, spec) else {
        return false;
    };
    let native_symbol = definition.native_symbol.clone();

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

#[cfg(test)]
mod broker_quote_market_definition_tests {
    use super::broker_quote_market_definition;
    use crate::broker_contract::{AssetClass, InstrumentSpec, QuantityUnit};
    use crate::market_instrument::{InstrumentDefinition, MarketClass, SettlementType};
    use rust_decimal::Decimal;

    fn perpetual_spec() -> InstrumentSpec {
        let terms = InstrumentDefinition {
            instrument_id: "BTCUSDT".into(),
            market_class: MarketClass::PerpetualSwap,
            venue_id: "binance_usdm".into(),
            native_symbol: "BTCUSDT".into(),
            underlying_instrument_id: Some("BTC".into()),
            base_currency: Some("BTC".into()),
            quote_currency: "USDT".into(),
            settlement_currency: "USDT".into(),
            contract_multiplier: Decimal::ONE,
            tick_size: Decimal::new(1, 1),
            quantity_step: Decimal::new(1, 3),
            activity_threshold: None,
            expiry_ts_ms: None,
            strike_price: None,
            option_right: None,
            settlement_type: Some(SettlementType::Cash),
            exercise_style: None,
            margin_currency: Some("USDT".into()),
            inverse: false,
            contract_value: None,
            funding_interval_ms: Some(28_800_000),
            last_trade_ts_ms: None,
            delivery_ts_ms: None,
        };
        InstrumentSpec {
            instrument_id: "BTCUSDT".into(),
            broker_id: "binance_usdm".into(),
            venue_id: "binance_usdm".into(),
            broker_symbol: "BTCUSDT".into(),
            asset_class: AssetClass::Derivative,
            base_currency: Some("BTC".into()),
            quote_currency: "USDT".into(),
            settlement_currency: "USDT".into(),
            quantity_unit: QuantityUnit::Contracts,
            contract_multiplier: Decimal::ONE,
            tick_size: Decimal::new(1, 1),
            quantity_step: Decimal::new(1, 3),
            minimum_quantity: Decimal::new(1, 3),
            minimum_notional: None,
            price_currency_to_account_rate: Decimal::ONE,
            conversion_rate_observed_at_ms: 1_700_000_000_000,
            derivative_definition: Some(terms),
        }
    }

    #[test]
    fn provider_derivative_contract_terms_survive_canonical_market_ingestion() {
        let spec = perpetual_spec();
        let definition = broker_quote_market_definition("binance_usdm", &spec)
            .expect("complete derivative terms should be accepted");
        assert_eq!(definition.market_class, MarketClass::PerpetualSwap);
        assert_eq!(definition.instrument_id, "broker:binance_usdm:BTCUSDT");
        assert_eq!(definition.native_symbol, "BTCUSDT_BINANCE_USDM");
        assert_eq!(definition.margin_currency.as_deref(), Some("USDT"));
        assert_eq!(definition.funding_interval_ms, Some(28_800_000));
        assert_eq!(definition.underlying_instrument_id.as_deref(), Some("broker:binance_usdm:BTC"));
        assert!(definition.validate().is_ok());
    }

    #[test]
    fn derivative_without_complete_contract_terms_is_not_ingested() {
        let mut spec = perpetual_spec();
        spec.derivative_definition = None;
        assert!(broker_quote_market_definition("binance_usdm", &spec).is_none());
    }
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
mod selected_market_data_account_tests {
    use super::selected_market_data_account_refs;
    use mongodb::bson::doc;

    #[test]
    fn worker_selection_is_exactly_market_data_and_owner_scoped() {
        let selection = doc! {
            "owner_uid": "owner-a",
            "purpose": "market_data",
            "configured": true,
            "accounts": [
                {"broker_id":"IG","account_id":"acct-1"},
                {"broker_id":"ctrader","account_id":"acct-2"},
                {"broker_id":"ctrader","account_id":"acct-2"},
                {"broker_id":"", "account_id":"invalid"},
            ]
        };
        let refs = selected_market_data_account_refs(&selection);
        assert_eq!(refs, vec![
            ("owner-a".to_owned(), "ig".to_owned(), "acct-1".to_owned()),
            ("owner-a".to_owned(), "ctrader".to_owned(), "acct-2".to_owned()),
        ]);
        let padded_owner = doc! {
            "owner_uid":"  owner-a  ","purpose":"market_data","configured":true,
            "accounts":[{"broker_id":" IG ","account_id":" acct-3 "}]
        };
        assert_eq!(
            selected_market_data_account_refs(&padded_owner),
            vec![("owner-a".to_owned(), "ig".to_owned(), "acct-3".to_owned())]
        );
        let invalid_owner = doc! {
            "owner_uid":"owner-a\\nattacker","purpose":"market_data","configured":true,
            "accounts":[{"broker_id":"ig","account_id":"acct-4"}]
        };
        assert!(selected_market_data_account_refs(&invalid_owner).is_empty());
        let funding = doc! {
            "owner_uid":"owner-a","purpose":"funding","configured":true,
            "accounts":[{"broker_id":"ig","account_id":"acct-1"}]
        };
        assert!(selected_market_data_account_refs(&funding).is_empty());
        let disabled = doc! {
            "owner_uid":"owner-a","purpose":"market_data","configured":false,
            "accounts":[{"broker_id":"ig","account_id":"acct-1"}]
        };
        assert!(selected_market_data_account_refs(&disabled).is_empty());
    }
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

pub(crate) async fn account_is_selected_for_market_data(
    db: &mongodb::Database,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
) -> Result<bool, String> {
    let selection=db.collection::<Document>("broker_account_purpose_selections")
        .find_one(doc!{"owner_uid":owner_uid,"purpose":"market_data","configured":true},None)
        .await.map_err(|error|error.to_string())?;
    let Some(selection)=selection else { return Ok(false); };
    Ok(selected_market_data_account_refs(&selection).iter().any(|(owner,broker,account)| {
        owner==owner_uid && broker.eq_ignore_ascii_case(broker_id) && account==account_id
    }))
}

/// Refresh the selected broker account's own instrument catalogue and quote cache.
/// Catalogue identity is scoped by owner + broker + account; quotes are never shared
/// between users or accounts. This is market-data work only and cannot submit orders.
pub(crate) async fn refresh_broker_account_instrument_quotes(
    state: &AppState,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
) -> (usize, usize) {
    match account_is_selected_for_market_data(
        &state.database,owner_uid,broker_id,account_id,
    ).await {
        Ok(true)=>{},
        Ok(false)=>{
            tracing::debug!(owner_uid,broker_id,account_id,
                "account market-data refresh denied: exact account is not selected for market_data");
            return (0,0);
        }
        Err(error)=>{
            tracing::warn!(owner_uid,broker_id,account_id,error=%error,
                "account market-data refresh denied: purpose selection could not be verified");
            return (0,0);
        }
    }
    let registered = match state.broker_registry.resolve(broker_id) {
        Ok(adapter) => adapter,
        Err(error) => {
            tracing::debug!(owner_uid, broker_id, account_id, error=%error,
                "account instrument discovery skipped: adapter unavailable");
            return (0, 0);
        }
    };
    if let Err(error) = registered.authorize_market_data_account(
        owner_uid, account_id, &state.broker_environment, &state.database,
    ).await {
        tracing::debug!(owner_uid, broker_id, account_id, error=%error,
            "account instrument discovery skipped: provider authorization failed");
        return (0, 0);
    }
    let adapter = match registered.account_scoped_adapter(
        owner_uid, account_id, &state.database,
    ).await {
        Ok(Some(scoped)) => scoped,
        Ok(None) => registered,
        Err(error) => {
            tracing::warn!(owner_uid, broker_id, account_id, error=%error,
                "account instrument discovery skipped: owner-scoped adapter unavailable");
            return (0, 0);
        }
    };
    let catalogues: Collection<Document> =
        state.database.collection("broker_account_instrument_catalogues");
    let quotes: Collection<Document> =
        state.database.collection("broker_account_market_quotes");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let catalogue_refresh_ms=env::var("QOIN_SCANNER_ACCOUNT_CATALOGUE_REFRESH_MS")
        .ok().and_then(|value|value.parse::<i64>().ok()).unwrap_or(60_000).clamp(15_000,300_000);
    let cached = catalogues.find_one(
        doc! {
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "discovered_at_ms": { "$gte": now_ms.saturating_sub(catalogue_refresh_ms) }
        },
        None,
    ).await.ok().flatten();

    let mut symbols = if let Some(document) = cached {
        document.get_array("instruments").ok().map(|values| values.iter()
            .filter_map(|value| value.as_str().map(str::to_owned)).collect::<Vec<_>>())
            .unwrap_or_default()
    } else {
        let _catalogue_permit = match crate::scanner_catalogue::acquire_quote_permit(
            &state.database, broker_id,
        ).await {
            Ok(permit) => permit,
            Err(error) => {
                tracing::debug!(owner_uid, broker_id, account_id, %error,
                    "account catalogue discovery deferred by provider gate");
                return (0, 0);
            }
        };
        match tokio::time::timeout(
            Duration::from_secs(15),
            adapter.discover_instruments(owner_uid, account_id),
        ).await {
            Ok(Ok(values)) => {
                crate::scanner_catalogue::finish_quote_permit(&state.database, broker_id, Ok(())).await;
                values
            }
            Ok(Err(crate::broker_contract::ContractError::Unsupported(reason))) => {
                tracing::debug!(owner_uid, broker_id, account_id, %reason,
                    "selected broker account does not expose native instrument discovery");
                return (0, 0);
            }
            Ok(Err(error)) => {
                crate::scanner_catalogue::finish_quote_permit(
                    &state.database, broker_id, Err(error.to_string()),
                ).await;
                tracing::debug!(owner_uid, broker_id, account_id, error=%error,
                    "selected broker account instrument catalogue discovery failed");
                return (0, 0);
            }
            Err(error) => {
                crate::scanner_catalogue::finish_quote_permit(
                    &state.database, broker_id, Err(error.to_string()),
                ).await;
                tracing::warn!(owner_uid, broker_id, account_id,
                    error=%error, "broker account instrument discovery timed out");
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
        if let Err(error)=crate::scanner_hierarchy::reconcile_account_instrument_children(
            &state.database,owner_uid,broker_id,account_id,&[],
        ).await {
            tracing::warn!(owner_uid,broker_id,account_id,error=%error,
                "empty account catalogue could not retire prior scanner children");
        }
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

    // Every discovered account instrument gets its own durable, owner-scoped
    // scanner child. The account worker below is the only worker allowed to feed
    // these children; public-feed workers cannot claim or read their credentials.
    if let Err(error)=crate::scanner_hierarchy::reconcile_account_instrument_children(
        &state.database,owner_uid,broker_id,account_id,&symbols,
    ).await {
        tracing::warn!(owner_uid,broker_id,account_id,error=%error,
            "account instrument scanner child reconciliation failed");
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

    // Pull native batch snapshots and maintain provider-native subscriptions
    // under the same cross-replica provider rate/circuit gate as quote requests.
    for operation in ["batch", "stream"] {
        let _permit = match crate::scanner_catalogue::acquire_quote_permit(
            &state.database, broker_id,
        ).await {
            Ok(permit) => permit,
            Err(error) => {
                tracing::debug!(owner_uid, broker_id, account_id, operation, %error,
                    "native account quote operation deferred by provider gate");
                continue;
            }
        };
        let result = match operation {
            "batch" => adapter.refresh_quote_batch(owner_uid, account_id, &quote_symbols).await,
            _ => adapter.ensure_quote_streams(owner_uid, account_id, &quote_symbols).await,
        };
        match &result {
            Ok(()) => crate::scanner_catalogue::finish_quote_permit(
                &state.database, broker_id, Ok(()),
            ).await,
            Err(crate::broker_contract::ContractError::Unsupported(_)) => {}
            Err(error) => crate::scanner_catalogue::finish_quote_permit(
                &state.database, broker_id, Err(error.to_string()),
            ).await,
        }
        if let Err(error) = result {
            tracing::debug!(owner_uid, broker_id, account_id, operation, error=%error,
                "native account quote operation unavailable; falling back to per-instrument quote capability");
        }
    }

    use futures_util::StreamExt;
    let owner = owner_uid.to_owned();
    let broker = broker_id.to_owned();
    let account = account_id.to_owned();
    let attempted_quote_count = quote_symbols.len();
    let quote_results = futures_util::stream::iter(quote_symbols)
        .map(|symbol| {
            let adapter = adapter.clone();
            let quotes = quotes.clone();
            let state = state.clone();
            let owner = owner.clone();
            let broker = broker.clone();
            let account = account.clone();
            async move {
                let observed_now = chrono::Utc::now().timestamp_millis();
                let worker_id=format!("account-child:{}:{}:{}:{}:{}:{}",
                    std::process::id(),observed_now,owner,broker,account,symbol);
                let claimed=match crate::scanner_hierarchy::claim_account_instrument_scanner_child(
                    &state.database,&owner,&broker,&account,&symbol,&worker_id,
                ).await {
                    Ok(value)=>value,
                    Err(error)=>{
                        tracing::debug!(owner_uid=%owner,broker_id=%broker,account_id=%account,
                            instrument=%symbol,error=%error,"account scanner child claim failed");
                        false
                    }
                };
                if !claimed { return (symbol,false); }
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
                    if let Some(cached) = cached_spec {
                        Ok(cached)
                    } else {
                        let _permit = crate::scanner_catalogue::acquire_quote_permit(
                            &state.database, &broker,
                        ).await.map_err(crate::broker_contract::ContractError::Broker)?;
                        let result = adapter.instrument_spec(&owner, &account, &symbol).await;
                        match result.as_ref() {
                            Ok(_) => crate::scanner_catalogue::finish_quote_permit(
                                &state.database, &broker, Ok(()),
                            ).await,
                            Err(crate::broker_contract::ContractError::Unsupported(_)) => {}
                            Err(error) => crate::scanner_catalogue::finish_quote_permit(
                                &state.database, &broker, Err(error.to_string()),
                            ).await,
                        }
                        result.map(|spec| (spec, observed_now))
                    }
                };
                let quote_future = async {
                    let _permit = crate::scanner_catalogue::acquire_quote_permit(
                        &state.database, &broker,
                    ).await.map_err(crate::broker_contract::ContractError::Broker)?;
                    let result = adapter.latest_quote(&owner, &account, &symbol).await;
                    match result.as_ref() {
                        Ok(_) => crate::scanner_catalogue::finish_quote_permit(
                            &state.database, &broker, Ok(()),
                        ).await,
                        Err(crate::broker_contract::ContractError::Unsupported(_)) => {}
                        Err(error) => crate::scanner_catalogue::finish_quote_permit(
                            &state.database, &broker, Err(error.to_string()),
                        ).await,
                    }
                    result
                };
                let provider_result = tokio::time::timeout(
                    Duration::from_secs(30),
                    async { tokio::join!(spec_future, quote_future) },
                ).await;
                let Ok((Ok((spec, spec_updated_at_ms)), Ok(quote))) = provider_result else {
                    let _=crate::scanner_hierarchy::record_account_instrument_scan_result(
                        &state.database,&owner,&broker,&account,&symbol,&worker_id,false,
                    ).await;
                    return (symbol,false);
                };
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
                    let _=crate::scanner_hierarchy::record_account_instrument_scan_result(
                        &state.database,&owner,&broker,&account,&symbol,&worker_id,false,
                    ).await;
                    return (symbol,false);
                }
                let Ok(quote_document) = mongodb::bson::to_document(&quote) else {
                    let _=crate::scanner_hierarchy::record_account_instrument_scan_result(
                        &state.database,&owner,&broker,&account,&symbol,&worker_id,false,
                    ).await;
                    return (symbol,false);
                };
                let Ok(spec_document) = mongodb::bson::to_document(&spec) else {
                    let _=crate::scanner_hierarchy::record_account_instrument_scan_result(
                        &state.database,&owner,&broker,&account,&symbol,&worker_id,false,
                    ).await;
                    return (symbol,false);
                };
                // Revalidate after all provider IO and serialization, immediately
                // before the shared quote-cache write. A worker whose lease was
                // replaced while processing must not publish into engine state.
                let lease_owned=match crate::scanner_hierarchy::account_instrument_child_lease_is_owned(
                    &state.database,&owner,&broker,&account,&symbol,&worker_id,
                ).await {
                    Ok(value)=>value,
                    Err(error)=>{
                        tracing::debug!(owner_uid=%owner,broker_id=%broker,account_id=%account,
                            instrument=%symbol,error=%error,
                            "account child lease revalidation failed; quote ingestion denied");
                        false
                    }
                };
                if !lease_owned { return (symbol,false); }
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
                    // The cache write can itself take long enough for a child
                    // lease to expire or be replaced. Recheck ownership again
                    // before publishing this quote into the shared vector engine.
                    let engine_lease_owned=match crate::scanner_hierarchy::account_instrument_child_lease_is_owned(
                        &state.database,&owner,&broker,&account,&symbol,&worker_id,
                    ).await {
                        Ok(value)=>value,
                        Err(error)=>{
                            tracing::debug!(owner_uid=%owner,broker_id=%broker,account_id=%account,
                                instrument=%symbol,error=%error,
                                "account child lease revalidation failed before engine ingestion");
                            false
                        }
                    };
                    if !engine_lease_owned {
                        tracing::debug!(owner_uid=%owner,broker_id=%broker,account_id=%account,
                            instrument=%symbol,
                            "cached account quote was not published because the child lease was lost");
                        return (symbol,false);
                    }
                    let worker_key = crate::instrument_workers::InstrumentWorkerKey {
                        owner: owner.clone(),
                        broker: broker.clone(),
                        account: account.clone(),
                        instrument: symbol.clone(),
                    };
                    if state.instrument_workers.start_worker(worker_key.clone(), None).await.is_ok() {
                        let worker_payload = serde_json::json!({
                            "instrument_spec": &spec,
                            "quote": &quote,
                            "scanner_worker_id": &worker_id
                        });
                        engine_accepted = state.instrument_workers.feed_market_data(
                            &worker_key, worker_payload, quote.observed_at_ms,
                        ).await.is_ok();
                    } else {
                        engine_accepted = false;
                    }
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
                let fresh=stored&&engine_accepted;
                if let Err(error)=crate::scanner_hierarchy::record_account_instrument_scan_result(
                    &state.database,&owner,&broker,&account,&symbol,&worker_id,fresh,
                ).await {
                    tracing::debug!(owner_uid=%owner,broker_id=%broker,account_id=%account,
                        instrument=%symbol,error=%error,
                        "account scanner child result could not be persisted");
                }
                (symbol,fresh)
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

/// Extract only exact market-data selections. This is the durable user intent
/// boundary for the account-scoped scanner; other purposes never start quote IO.
pub(crate) fn selected_market_data_account_refs(
    selection: &Document,
) -> Vec<(String, String, String)> {
    if selection.get_str("purpose").ok() != Some("market_data")
        || selection.get_bool("configured").ok() != Some(true) {
        return Vec::new();
    }
    let Some(owner_uid) = selection.get_str("owner_uid").ok()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 256
            && !value.chars().any(char::is_control)) else {
        return Vec::new();
    };
    let Some(accounts) = selection.get_array("accounts").ok() else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    accounts.iter().filter_map(|value| {
        let account = value.as_document()?;
        let broker_id = account.get_str("broker_id").ok()?.trim().to_ascii_lowercase();
        let account_id = account.get_str("account_id").ok()?.trim().to_owned();
        if broker_id.is_empty() || broker_id.len() > 64
            || !broker_id.bytes().all(|byte| byte.is_ascii_lowercase()
                || byte.is_ascii_digit() || matches!(byte, b'_' | b'-'))
            || account_id.is_empty() || account_id.len() > 256
            || account_id.chars().any(char::is_control) {
            return None;
        }
        let identity = (owner_uid.to_owned(), broker_id.clone(), account_id.clone());
        seen.insert(identity.clone()).then_some(identity)
    }).collect()
}

/// Durable account-scoped market-data worker. It follows only accounts explicitly
/// selected for market_data and revalidates active/verified/healthy state before
/// any provider request. No credentials are read for funding or execution purposes.
async fn run_selected_broker_account_market_data(state: AppState) {
    let selections = state.database.collection::<Document>("broker_account_purpose_selections");
    let accounts = state.database.collection::<Document>("broker_accounts");
    loop {
        let mut selected = Vec::new();
        match selections.find(doc! { "purpose": "market_data", "configured": true }, None).await {
            Ok(mut cursor) => {
                use futures_util::TryStreamExt;
                loop {
                    match cursor.try_next().await {
                        Ok(Some(document)) => selected.extend(selected_market_data_account_refs(&document)),
                        Ok(None) => break,
                        Err(error) => {
                            tracing::warn!(%error, "selected market-data account scan could not read all selections");
                            break;
                        }
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "selected market-data account selections unavailable"),
        }
        selected.sort();
        selected.dedup();

        let mut eligible = Vec::new();
        for (owner_uid, broker_id, account_id) in selected {
            match accounts.find_one(doc! {
                "owner_uid": &owner_uid,
                "broker_id": &broker_id,
                "account_id": &account_id,
                "$or": [
                    { "market_data_verified": true, "status": { "$in": ["active", "pending_verification"] } },
                    { "status": "active", "account_verified": true, "provider_account_healthy": true }
                ]
            }, None).await {
                Ok(Some(_)) => eligible.push((owner_uid, broker_id, account_id)),
                Ok(None) => {},
                Err(error) => tracing::warn!(%error, broker_id, account_id,
                    "market-data account eligibility revalidation failed; account scan skipped"),
            }
        }

        use futures_util::StreamExt;
        let results = futures_util::stream::iter(eligible)
            .map(|(owner_uid, broker_id, account_id)| {
                let state = state.clone();
                async move {
                    let (discovered, fresh) = refresh_broker_account_instrument_quotes(
                        &state, &owner_uid, &broker_id, &account_id,
                    ).await;
                    (owner_uid, broker_id, account_id, discovered, fresh)
                }
            })
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;

        // Keep streams only for accounts whose current owner-scoped authorization
        // and provider-native catalogue refresh succeeded. A stale market_data flag
        // cannot keep a revoked OAuth/credential stream alive.
        let active_accounts = results.iter()
            .filter(|result| result.3 > 0)
            .map(|result| (result.0.clone(), result.1.clone(), result.2.clone()))
            .collect::<HashSet<_>>();

        // Stop local provider streams for accounts no longer selected, no longer
        // eligible, or no longer authorized by their provider.
        let catalogues = state.database.collection::<Document>("broker_account_instrument_catalogues");
        let catalogue_options = FindOptions::builder()
            .projection(doc! { "owner_uid": 1, "broker_id": 1, "account_id": 1 })
            .batch_size(200)
            .build();
        match catalogues.find(doc! {}, Some(catalogue_options)).await {
            Ok(mut cursor) => {
                use futures_util::TryStreamExt;
                loop {
                    match cursor.try_next().await {
                        Ok(Some(document)) => {
                            let identity = (
                                document.get_str("owner_uid").unwrap_or_default().to_owned(),
                                document.get_str("broker_id").unwrap_or_default().to_owned(),
                                document.get_str("account_id").unwrap_or_default().to_owned(),
                            );
                            if identity.0.is_empty() || identity.1.is_empty() || identity.2.is_empty()
                                || active_accounts.contains(&identity) { continue; }
                            if let Ok(adapter) = state.broker_registry.resolve(&identity.1) {
                                if let Err(error) = adapter.stop_quote_streams(&identity.0, &identity.2).await {
                                    tracing::debug!(owner_uid=%identity.0, broker_id=%identity.1,
                                        account_id=%identity.2, error=%error,
                                        "deselected broker quote stream shutdown was incomplete");
                                }
                                // Revoking market_data selection also retires that
                                // account's scanner children. A child from a previously
                                // selected account must never remain claimable.
                                let scanner_nodes=state.database.collection::<Document>("global_market_scanners");
                                if let Err(error)=scanner_nodes.update_many(
                                    doc!{"node_type":"account_instrument_scanner",
                                        "owner_uid":&identity.0,"broker_id":&identity.1,
                                        "account_id":&identity.2,"desired_state":"running"},
                                    doc!{"$set":{"desired_state":"stopped","lifecycle":"STOPPED",
                                        "stopped_reason":"market_data_account_no_longer_selected_or_eligible",
                                        "lease_owner":mongodb::bson::Bson::Null,
                                        "worker_assignment":mongodb::bson::Bson::Null,
                                        "lease_expires_at_ms":0_i64}},None
                                ).await {
                                    tracing::warn!(owner_uid=%identity.0,broker_id=%identity.1,
                                        account_id=%identity.2,error=%error,
                                        "deselected account scanner children could not be stopped");
                                }
                                if let Err(error)=scanner_nodes.update_one(
                                    doc!{"node_type":"account_market_manager",
                                        "owner_uid":&identity.0,"broker_id":&identity.1,
                                        "account_id":&identity.2},
                                    doc!{"$set":{"desired_state":"stopped","lifecycle":"STOPPED",
                                        "stopped_at_ms":chrono::Utc::now().timestamp_millis()}},None
                                ).await {
                                    tracing::debug!(owner_uid=%identity.0,broker_id=%identity.1,
                                        account_id=%identity.2,error=%error,
                                        "deselected account scanner manager could not be stopped");
                                }
                            }
                        }
                        Ok(None) => break,
                        Err(error) => {
                            tracing::warn!(%error, "prior broker market-data stream inventory could not be read");
                            break;
                        }
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "prior broker market-data stream inventory unavailable"),
        }
        for (owner_uid, broker_id, account_id, discovered, fresh) in results {
            tracing::info!(owner_uid, broker_id, account_id, discovered, fresh,
                "selected broker account market-data refresh completed");
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}


#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HistoricalStrategyEvidence {
    pub(crate) sample_count: usize,
    pub(crate) expected_edge_bps: f64,
    pub(crate) adverse_excursion_bps: f64,
    pub(crate) horizon_ms: i64,
    pub(crate) first_sample_ts_ms: i64,
    pub(crate) last_sample_ts_ms: i64,
    pub(crate) sample_event_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
struct HistoricalOutcomeSample {
    signed_return_bps: f64,
    adverse_excursion_bps: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HistoricalSlippageEvidence {
    pub(crate) sample_count: usize,
    pub(crate) slippage_cost_bps: f64,
    pub(crate) latest_evidence_ts_ms: i64,
    pub(crate) evidence_ids: Vec<String>,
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

pub(crate) async fn load_historical_slippage_evidence(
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

#[allow(clippy::too_many_arguments)]
pub(crate) async fn load_historical_strategy_evidence(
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
pub(crate) struct OpportunityEconomics {
    pub(crate) gross_edge_bps: f64,
    pub(crate) spread_cost_bps: f64,
    pub(crate) commission_cost_bps: f64,
    pub(crate) slippage_cost_bps: f64,
    pub(crate) net_edge_bps: f64,
}

pub(crate) fn pending_validation_blockers(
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

pub(crate) fn bson_number(document: &Document, key: &str) -> Option<f64> {
    match document.get(key)? {
        mongodb::bson::Bson::Double(value) => Some(*value),
        mongodb::bson::Bson::Int32(value) => Some(*value as f64),
        mongodb::bson::Bson::Int64(value) => Some(*value as f64),
        _ => None,
    }
}

/// Build the only permitted join from a shared signal to private validation:
/// the authenticated owner, immutable signal id, verified state and unexpired evidence.
pub(crate) fn owner_validation_evidence_filter(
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

pub(crate) fn validate_opportunity_economics(document: &Document) -> Option<OpportunityEconomics> {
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
        if !document.get_bool(key).ok()? {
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
async fn run_live_learning_outbox_worker(state: AppState) {
    use mongodb::options::FindOneOptions;
    let outbox = state.database.collection::<Document>("adaptive_live_position_outcomes");
    loop {
        let pending = match outbox.find_one(
            doc! { "record_type": "live_position_learning_outbox", "consumption_state": "pending" },
            Some(FindOneOptions::builder().sort(doc! { "finalized_at_ms": 1_i32 }).build()),
        ).await {
            Ok(value) => value,
            Err(error) => {
                tracing::error!(error=%error, "Live learning outbox poll failed");
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                continue;
            }
        };
        let Some(document) = pending else {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            continue;
        };
        let Some(outcome_id) = document.get_str("outcome_id").ok().map(str::to_owned) else {
            tracing::error!("Live learning outbox record has no deterministic outcome id; leaving it pending");
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            continue;
        };
        match crate::provider_feeder_adapter::mature_finalized_live_position(
            &state.database, &document,
        ).await {
            Ok(_) => {
                let now_ms = chrono::Utc::now().timestamp_millis();
                match outbox.update_one(
                    doc! { "_id": document.get("_id").cloned().unwrap_or(mongodb::bson::Bson::Null),
                        "outcome_id": &outcome_id, "consumption_state": "pending" },
                    doc! { "$set": {
                        "consumption_state": "consumed",
                        "consumed_at_ms": now_ms,
                        "consumer": "account_adaptive_mechanics_v1",
                        "updated_at_ms": now_ms,
                    }},
                    None,
                ).await {
                    Ok(result) if result.matched_count == 1 => {
                        tracing::info!(outcome_id=%outcome_id,
                            "finalized Live outcome applied to both account-scoped adaptive learners");
                    }
                    Ok(_) => {
                        tracing::debug!(outcome_id=%outcome_id,
                            "Live learning outbox was acknowledged by another fenced consumer");
                    }
                    Err(error) => tracing::error!(error=%error, outcome_id=%outcome_id,
                        "Live learner checkpoints advanced but outbox acknowledgement will retry idempotently"),
                }
            }
            Err(error) => {
                tracing::warn!(error=%error, outcome_id=%outcome_id,
                    "finalized Live outcome remains pending until its exact account learner checkpoint is available");
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        }
    }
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
    // Global scanner startup is deferred until the canonical AppState exists; it remains user-independent.
    let events:Collection<Document>=db.collection("market_events");
    let dataset_manifests:Collection<Document>=db.collection("market_dataset_manifests");
    let backtest_jobs:Collection<Document>=db.collection("backtest_jobs");
    backtest_jobs.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"run_id":1,"kind":1})
        .options(IndexOptions::builder().unique(true).name("uq_owner_backtest_job".to_string()).build())
        .build(),None).await.expect("owner-scoped backtest job idempotency index");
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
    // Market vectors are high-volume, replayable research evidence. Retain them
    // for 24 hours only; durable learner checkpoints, weights, outcomes,
    // canonical instrument definitions and financial ledgers are not TTL data.
    market_vectors.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"stored_at":1})
            .options(IndexOptions::builder()
                .name(Some("market_vectors_24h_ttl".to_owned()))
                .expire_after(Some(Duration::from_secs(24 * 60 * 60)))
                .build())
            .build(),
        None,
    ).await.expect("24-hour market vector retention TTL index");
    // Legacy documents may predate the BSON DateTime field. Repair them in
    // bounded batches before the TTL monitor can be relied upon to expire them.
    start_market_vector_ttl_repair(market_vectors.clone()).await;
    let instrument_weight_states:Collection<Document>=db.collection("instrument_weight_states");
    let scanner_controls:Collection<Document>=db.collection("scanner_controls");
    let purpose_account_selections:Collection<Document>=db.collection("broker_account_purpose_selections");
    purpose_account_selections.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"purpose":1}).options(IndexOptions::builder().unique(true).name("uq_owner_account_selection_purpose".to_string()).build()).build(),None).await.expect("one independent account selection per owner and purpose");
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
    let adaptive_runtime_states: Collection<Document> = db.collection("adaptive_mechanics_runtime_states");
    adaptive_runtime_states.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! {
                "instrument_id": 1_i32,
                "venue_id": 1_i32,
                "schema_fingerprint": 1_i32,
            })
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        None,
    ).await.expect("one adaptive runtime checkpoint per instrument, venue and schema");
    let adaptive_edge_events: Collection<Document> = db.collection("adaptive_edge_lifecycle_events");
    adaptive_edge_events.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! { "edge_id": 1_i32, "event_time_ms": 1_i32, "to": 1_i32 })
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        None,
    ).await.expect("idempotent edge lifecycle transition identity index");
    let adaptive_live_position_outcomes: Collection<Document> = db.collection("adaptive_live_position_outcomes");
    adaptive_live_position_outcomes.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! { "record_type": 1_i32, "consumption_state": 1_i32, "finalized_at_ms": 1_i32 })
            .build(),
        None,
    ).await.expect("pending finalized Live learning outbox scan index");
    let adaptive_directional_outcomes: Collection<Document> = db.collection("adaptive_directional_outcomes");
    adaptive_directional_outcomes.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! { "decision_id": 1_i32 })
            .options(IndexOptions::builder().unique(true)
                .name("uq_adaptive_directional_outcome_decision".to_owned()).build())
            .build(),
        None,
    ).await.expect("one durable adaptive directional outcome per decision");
    let adaptive_edge_observations: Collection<Document> = db.collection("adaptive_edge_observations");
    adaptive_edge_observations.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! { "edge_id": 1_i32, "event_time_ms": 1_i32 })
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        None,
    ).await.expect("one edge strength observation per completed provider window");
    adaptive_edge_observations.create_index(
        mongodb::IndexModel::builder()
            .keys(doc! { "instrument_id": 1_i32, "venue_id": 1_i32, "event_time_ms": -1_i32 })
            .build(),
        None,
    ).await.expect("instrument-scoped edge lifecycle history index");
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
    let paper_session_adaptive_events:Collection<Document>=db.collection("paper_session_adaptive_events");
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
    let broker_capability_discovery_evidence: Collection<Document> = db.collection("broker_capability_discovery_evidence");
    broker_capability_discovery_evidence.create_index(
        mongodb::IndexModel::builder()
            .keys(doc!{"owner_uid":1,"broker_id":1,"account_id":1,"instrument_id":1,"observed_at_ms":-1})
            .build(),
        None,
    ).await.expect("owner/account/instrument capability discovery evidence history index");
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
    // Checkpoints are durable learned state, not expiring leases. Remove any
    // legacy TTL index before continuing startup: MongoDB can delete documents
    // containing an old expires_at field even though the current schema no
    // longer writes that field.
    let mut checkpoint_indexes = session_checkpoints.list_indexes(None).await
        .expect("list state-paced checkpoint indexes");
    let mut legacy_checkpoint_ttl_indexes = Vec::new();
    while let Some(index) = checkpoint_indexes.try_next().await
        .expect("read state-paced checkpoint index metadata") {
        if index.keys.contains_key("expires_at")
            && index.options.as_ref().is_some_and(|options| options.expire_after.is_some())
        {
            if let Some(name) = index.options.as_ref().and_then(|options| options.name.as_deref()) {
                legacy_checkpoint_ttl_indexes.push(name.to_owned());
            }
        }
    }
    for index_name in legacy_checkpoint_ttl_indexes {
        session_checkpoints.drop_index(&index_name, None).await
            .expect("drop legacy checkpoint TTL index before retaining learned state");
    }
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
    // MongoDB can already contain this key pattern under a generated or legacy
    // name. createIndexes then fails with IndexOptionsConflict (85) even when
    // the existing unique index already enforces insert-once identity.
    let poke_decision_keys = doc!{"owner_uid":1,"cycle_id":1,"venue":1,"symbol":1,"event_id":1};
    let poke_decision_partial = doc!{
        "owner_uid":{"$type":"string"},
        "cycle_id":{"$type":"string"},
        "venue":{"$type":"string"},
        "symbol":{"$type":"string"},
        "event_id":{"$type":"string"}
    };
    let mut existing_poke_indexes = paper_session_decisions
        .list_indexes(None)
        .await
        .expect("list existing Poke decision history indexes");
    let mut compatible_poke_index_found = false;
    while let Some(existing_index) = existing_poke_indexes
        .try_next()
        .await
        .expect("read existing Poke decision history indexes")
    {
        // mongodb 2.8 returns IndexModel values, not raw BSON documents.
        if existing_index.keys == poke_decision_keys {
            let options = existing_index.options.as_ref();
            let partial_is_compatible = options
                .and_then(|options| options.partial_filter_expression.as_ref())
                .map(|partial| partial == &poke_decision_partial)
                .unwrap_or(true); // No partial filter is stricter and remains safe.
            if options.and_then(|options| options.unique) == Some(true) && partial_is_compatible {
                compatible_poke_index_found = true;
                tracing::info!(
                    index_name = options
                        .and_then(|options| options.name.as_deref())
                        .unwrap_or("<unnamed>"),
                    "reusing existing unique Poke decision history index"
                );
                break;
            }
            panic!("Poke decision history key pattern exists without a compatible unique constraint; refusing unsafe index initialization");
        }
    }
    if !compatible_poke_index_found {
        paper_session_decisions
            .create_index(
                mongodb::IndexModel::builder()
                    .keys(poke_decision_keys)
                    .options(
                        IndexOptions::builder()
                            .unique(true)
                            .name(Some("uq_poke_decision_event_v2".to_owned()))
                            .partial_filter_expression(doc!{
                                "owner_uid":{"$type":"string"},
                                "cycle_id":{"$type":"string"},
                                "venue":{"$type":"string"},
                                "symbol":{"$type":"string"},
                                "event_id":{"$type":"string"}
                            })
                            .build()
                    )
                    .build(),
                None,
            )
            .await
            .expect("create unique Poke decision history index");
    }
    paper_session_adaptive_events.create_index(mongodb::IndexModel::builder()
        .keys(doc!{"owner_uid":1,"session_key":1,"cycle_id":1,"stage":1,"venue":1,"symbol":1,"event_id":1})
        .options(IndexOptions::builder().unique(true).name(Some("uq_poke_event_stage_source".to_owned())).build())
        .build(),None).await.expect("durable Poke adaptive source-event idempotency index");
    paper_session_trades.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"cycle_id":1,"venue":1,"symbol":1,"exit_event_id":1}).options(IndexOptions::builder().unique(true).name(Some("uq_poke_trade_exit_event".to_owned())).partial_filter_expression(doc!{"owner_uid":{"$type":"string"},"cycle_id":{"$type":"string"},"venue":{"$type":"string"},"symbol":{"$type":"string"},"exit_event_id":{"$type":"string"}}).build()).build(),None).await.expect("insert-once Poke trade history index");
    paper_session_runs.create_index(mongodb::IndexModel::builder().keys(doc!{"owner_uid":1,"cycle_id":1}).options(IndexOptions::builder().unique(true).name(Some("uq_poke_session_archive".to_owned())).partial_filter_expression(doc!{"owner_uid":{"$type":"string"},"cycle_id":{"$type":"string"}}).build()).build(),None).await.expect("unique Poke session archive index");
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
    // User-scoped credential providers are registered as stateless resolvers;
    // each request must load an active owner/account envelope before signing.
    // Deployment-only providers remain conditional on their configured secrets.
    let broker_registry = broker_contract::BrokerRegistry::default();
    // Binance Spot resolves each user's encrypted API key from MongoDB;
    // no deployment-wide API key is required to register its read-only adapter.
    let binance_spot_adapter = crate::providers::binance_spot::BinanceSpotBrokerAdapter::new(
        db.clone(), broker_environment.clone()
    ).expect("Binance Spot adapter must initialize");
    broker_registry.register(Arc::new(binance_spot_adapter))
        .expect("Binance Spot adapter registration must be unique");
    let binance_usdm_adapter = crate::providers::binance_usdm::broker_adapter::BinanceUsdmBrokerAdapter::new_registry(
        db.clone(), broker_environment.clone()
    ).expect("Binance USD-M registry adapter must initialize");
    broker_registry.register(Arc::new(binance_usdm_adapter))
        .expect("Binance USD-M adapter registration must be unique");
    // COIN-M is registered as a verified read-only market-data adapter for historical research; live order methods fail closed.
    broker_registry.register(Arc::new(crate::providers::binance_coinm::broker_adapter::BinanceCoinMBrokerAdapter::new()))
        .expect("Binance COIN-M adapter registration must be unique");
    let exness_adapter = crate::providers::exness::broker_adapter::ExnessBrokerAdapter::new(db.clone());
    broker_registry.register(Arc::new(exness_adapter))
        .expect("Exness adapter registration must be unique");
    let alpaca_adapter = crate::providers::alpaca::broker_adapter::AlpacaBrokerAdapter::new(db.clone());
    broker_registry.register(Arc::new(alpaca_adapter))
        .expect("Alpaca adapter registration must be unique");
    // OANDA uses per-user encrypted API tokens and is intentionally read-only
    // until its native execution, margin and reconciliation contract is complete.
    let oanda_adapter = crate::providers::oanda::OandaBrokerAdapter::new(db.clone())
        .expect("OANDA secure market-data adapter must initialize");
    broker_registry.register(Arc::new(oanda_adapter))
        .expect("OANDA adapter registration must be unique");
    // IG and cTrader authenticate against owner-scoped OAuth grants in MongoDB.
    // Register their stateless resolvers unconditionally; deployment environment
    // credentials are not a prerequisite for a normal user connecting their account.
    broker_registry.register(Arc::new(crate::providers::ig::IgBrokerAdapter::new(
        db.clone(), http_client.clone()
    ))).expect("IG broker adapter registration must be unique");
    broker_registry.register(Arc::new(crate::providers::ctrader::CTraderBrokerAdapter::new(
        db.clone(), http_client.clone()
    ))).expect("cTrader broker adapter registration must be unique");
    let (stream, _) = broadcast::channel(4096);
    let state=AppState{
        stream, database: db.clone(), events,dataset_manifests,backtest_sessions,backtest_jobs,backtest_runs,backtest_fills,set_ledger_records,state_paced_decisions,session_checkpoints,positions,state_paced_sessions:Arc::new(RwLock::new(restored_state_paced_sessions)),adaptive_tick_cache:Arc::new(RwLock::new(HashMap::new())),adaptive_tick_refresh_backoff:Arc::new(RwLock::new(HashMap::new())),state_paced_config,strategies,orders,trading_controls,
        users, notifications, market_vectors, instrument_weight_states, market_instrument_definitions,
        weight_book: crate::asset_universe::ConcurrentWeightBook::default(),
        algorithm_selections, broker_accounts,
        broker_registry,
        broker_environment: broker_environment.clone(),
        identity_verifier, auth_secret, auth_email_api_key, auth_email_from, http_client,
        memory:Arc::new(RwLock::new(restored_memory)),
        symbol_ingest_locks:Arc::new((0..64).map(|_| tokio::sync::Mutex::new(())).collect()),
        active_strategy:Arc::new(RwLock::new(active)),
        signal_config,
        signal_strategy_version,
        recovery_replayed_events: replayed_events,
        recovery_skipped_events: skipped_events,
        operating_cycles, paper_sessions, paper_session_runs, paper_session_decisions, paper_session_trades, paper_session_adaptive_events, investment_plans,
        active_cycles: Arc::new(Mutex::new(HashMap::new())),
        active_paper_sessions: Arc::new(Mutex::new(HashMap::new())),
        card_poke_sessions: Arc::new(Mutex::new(HashMap::new())),
        scanner_paper_sessions: Arc::new(Mutex::new(HashMap::new())),
        instrument_workers: crate::instrument_workers::InstrumentWorkerSupervisor::new_with_database(db.clone()),
    };
    state.instrument_workers.set_runtime_state(state.clone()).await;
    let restored_live_timing_positions = handlers::restore_active_live_position_timing_associations(&state).await
        .expect("confirmed Live position timing associations must be reconciled before market ingestion");
    tracing::info!(restored_live_timing_positions, "broker-confirmed Live position timing associations restored before scanner startup");
    handlers::spawn_live_timing_exit_supervisor(state.clone());
    let restored_poke_sessions = handlers::restore_active_poke_sessions(&state).await
        .expect("active Poke session recovery must complete before market ingestion");
    let restored_card_poke_sessions = handlers::restore_active_card_poke_sessions(&state).await
        .expect("independent instrument-card Poke recovery must complete before market ingestion");
    tracing::info!(restored_card_poke_sessions, "independent instrument-card Poke sessions restored before market ingestion");
    tracing::info!(restored_poke_sessions, "owner-scoped Poke sessions restored before scanner startup");
    handlers::spawn_poke_worker_reconciler(state.clone());
    let (restored_weight_states, rejected_weight_states) = crate::asset_universe::restore_weight_book(
        &state.instrument_weight_states, &state.weight_book,
    ).await.expect("instrument weight state recovery must complete before market ingestion");
    tracing::info!(restored_weight_states, rejected_weight_states,
        "instrument weight book restored from MongoDB before provider workers start");
    // Provider catalogues are optional external dependencies (Finnhub/Binance).
    // Do not block binding the Axum listener on provider latency, rate limits, or
    // regional HTTP restrictions. The registry endpoint can refresh the same cache
    // on demand; this background warm-up only accelerates the first request.
    let catalogue_state = state.clone();
    tokio::spawn(async move {
        let startup_catalogue = build_instrument_registry().await;
        let (registered_catalogue_instruments, skipped_catalogue_instruments) =
            sync_registry_definitions(&catalogue_state, &startup_catalogue).await;
        tracing::info!(registered_catalogue_instruments, skipped_catalogue_instruments,
            "provider catalogues synchronized in background after API startup");
    });
    crate::trading_sessions::spawn_status_reconciler(state.clone());
    crate::backtest_sessions::spawn_recovery_worker(state.clone());
    crate::autonomous_backtest_supervisor::spawn_recovery_worker(state.clone());
    crate::scanner_worker::spawn_scanner_worker(state.clone());
    crate::live_execution::spawn_live_order_queue_worker(state.clone());
    handlers::spawn_broker_execution_recovery_worker(state.clone());
    // Consume fully reconciled Live position outcomes even when no client is connected.
    // The shared Mongo lease fences replicas; learner checkpoints and outbox ack are
    // independently idempotent across process restarts.
    let live_learning_state = state.clone();
    tokio::spawn(run_leased_market_provider_worker(
        live_learning_state.clone(),
        "live-position-learning-outbox",
        move || {
            let worker_state = live_learning_state.clone();
            async move { run_live_learning_outbox_worker(worker_state).await; }
        },
    ));
    payments::initialize(&state).await.expect("Qoin payment indexes must be ready");
    broker_funding::initialize(&state).await.expect("broker funding indexes must be ready");
    broker_withdrawals::initialize(&state).await.expect("broker withdrawal indexes must be ready");
    payments::spawn_reconciliation_worker(state.clone());
    // Start account-independent global discovery after canonical engine state and provider workers are ready.
    crate::scanner_hierarchy::start(state.clone());
    crate::scanner_paper::spawn_supervisor(state.clone());
    let app=Router::new().route("/health",get(health))
        .route("/internal/trading/sessions", get(crate::trading_sessions::list).post(crate::trading_sessions::start))
        .route("/internal/trading/sessions/command", post(crate::trading_sessions::command))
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
        .route("/broker-credentials/catalogue",get(exness_api::get_provider_credential_catalogue))
        .route("/broker-credentials/:broker_id",post(exness_api::connect_provider_credentials))
        .route("/broker-credentials/:broker_id/native",post(exness_api::connect_provider_credentials_native))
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
        .route("/broker-withdrawals/intents",post(broker_withdrawals::create).get(broker_withdrawals::list))
        .route("/broker-funding/methods/:broker_id/:account_id",get(broker_funding::methods))
        .route("/broker-withdrawals/methods/:broker_id/:account_id",get(broker_withdrawals::methods))
        .route("/payments/callback/stk",post(payments::stk_callback))
        .route("/payments/callback/b2c/result",post(payments::b2c_result))
        .route("/payments/callback/b2c/timeout",post(payments::b2c_timeout))
        .route("/internal/brokers",get(broker_catalogue::get_brokers)).route("/v1/signal",post(evaluate_signal))
        .route("/internal/users/me",get(get_qoin_me))
        .route("/internal/me/preferences",get(get_qoin_user_preferences).put(update_qoin_user_preferences))
        .route("/internal/me/algorithm-selections",get(get_algorithm_selections).post(put_algorithm_selection))
        .route("/internal/me/algorithm-decision",get(get_algorithm_decision))
        .route("/internal/me/algorithm-decision/executions",get(get_decision_execution_attempts))
        .route("/internal/broker-accounts",get(get_broker_accounts))
        .route("/internal/broker-accounts/discover",get(crate::broker_account_management::discover))
        .route("/internal/broker-accounts/:broker_id/:account_id/verify",post(crate::broker_account_management::verify))
        .route("/internal/broker-accounts/:broker_id/:account_id/capabilities",get(crate::broker_account_management::capabilities))
        .route("/internal/broker-accounts/:broker_id/:account_id/instruments",get(crate::broker_account_management::discover_instruments))
        .route("/internal/broker-account-selections",get(crate::broker_account_management::get_purpose_account_selections).put(crate::broker_account_management::put_purpose_account_selection))
        .route("/internal/trading/readiness",get(broker_env_api::get_broker_readiness))
        .route("/internal/brokers/configuration",get(broker_env_api::get_broker_configuration))
        .route("/internal/brokers/exness/connection",get(exness_api::get_connection))
        .route("/internal/brokers/exness/transfers",post(exness_api::create_internal_transfer).get(exness_api::get_internal_transfer_status))
        .route("/internal/brokers/exness/instrument",get(exness_api::get_instrument_conditions))
        .route("/internal/brokers/exness/quote",get(exness_api::get_latest_quote))
        .route("/internal/live/brokers/:broker_id/quote",get(broker_env_api::get_broker_quote))
        .route("/internal/brokers/exness/candles",get(exness_api::get_candles))
        // User-facing Backtest session and autonomous supervisor routes are retired.\n        .route("/internal/backtest/run",post(crate::providers::run_backtest))
        .route("/internal/brokers/:broker_id/accounts/:account_id/cost-overrides",
            get(crate::cost_schedule_api::get_account_cost_overrides)
                .put(crate::cost_schedule_api::put_account_cost_overrides))
        // Deprecated compatibility alias; provider-neutral /internal/backtest/run is canonical.
        .route("/internal/backtest/state-paced/exness-stream",post(crate::providers::exness::historical_stream::run_exness_state_paced_backtest))
        .route("/internal/backtest/parameter-sweep",post(crate::backtest_validation::run_fee_sensitivity_sweep))
        .route("/internal/backtest/parameter-sweep/:run_id",get(crate::backtest_validation::get_parameter_sweep_status))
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
        .route("/internal/mechanics/adaptive/temporal",get(adaptive_mechanics_api::temporal_history))
        .route("/internal/mechanics/hierarchy",get(adaptive_mechanics_api::hierarchy_snapshot))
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
        .route("/internal/trading/kill-switch",get(get_global_trading_kill_switch).post(set_trading_enabled))
        .route("/internal/trading/kill-switch/engage",post(engage_global_trading_kill_switch))
        .route("/internal/trading/kill-switch/release",post(release_global_trading_kill_switch))
        .route("/internal/trading/owner-kill-switch",get(get_owner_trading_kill_switch))
        .route("/internal/trading/owner-kill-switch/engage",post(engage_owner_trading_kill_switch))
        .route("/internal/trading/owner-kill-switch/release",post(release_owner_trading_kill_switch))
        .route("/internal/stream",get(stream_ws))
        .route("/internal/events",post(ingest))
        .route("/internal/instrument-definitions",post(put_market_instrument_definition))
        .route("/internal/asset-universe/weights",get(get_asset_universe_weights))
        .route("/internal/trading/preferences",get(get_trading_preferences).put(put_trading_preferences))
        .route("/internal/scanner/global",get(crate::scanner_hierarchy::global_scanner_status))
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
        // Poke is the product-facing name for the isolated live-data simulated ledger.
        // These routes deliberately reuse the authenticated operating-cycle and paper-session
        // handlers; they do not create a second scanner, learner, or execution authority.
        .route("/internal/poke",get(get_paper_session))
        .route("/internal/poke/config",get(get_operating_cycle).put(configure_operating_cycle))
        .route("/internal/poke/start",post(start_operating_cycle))
        .route("/internal/poke/pause",post(pause_operating_cycle))
        .route("/internal/poke/resume",post(resume_operating_cycle))
        .route("/internal/poke/stop",post(stop_operating_cycle))
        .route("/internal/poke/history",get(get_paper_session_history))
        .route("/internal/poke/runs",get(get_paper_session_runs))
        .route("/internal/poke/instruments",get(list_instrument_poke_sessions))
        .route("/internal/poke/instrument",get(get_instrument_poke))
        .route("/internal/poke/instrument/start",post(start_instrument_poke))
        .route("/internal/poke/instrument/pause",post(pause_instrument_poke))
        .route("/internal/poke/instrument/resume",post(resume_instrument_poke))
        .route("/internal/poke/instrument/stop",post(stop_instrument_poke))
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

        // The all-market Spot book-ticker feed is selection-gated inside the
        // worker and automatically includes newly listed symbols without a static list.
        if stream_enabled("QOIN_BINANCE_SPOT_STREAM_ENABLED", true) {
            let provider_state=state.clone();
            let stream_state=state.clone();
            let worker_addr=internal_addr.clone();
            tokio::spawn(run_leased_market_provider_worker(
                provider_state,"binance-spot-all-market",move || {
                    let address=worker_addr.clone();
                    let database=stream_state.database.clone();
                    async move { spawn_binance_spot_market_stream(address,database).await; }
                }
            ));
        } else {
            tracing::info!("Binance Spot all-market stream disabled by configuration");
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

        // Activate the existing owner-scoped adapter catalogue/quote pipeline.
        // Its MongoDB lease prevents duplicate refresh workers across replicas.
        let account_market_state = state.clone();
        tokio::spawn(run_leased_market_provider_worker(
            account_market_state.clone(),
            "selected-broker-account-market-data",
            move || {
                let worker_state = account_market_state.clone();
                async move { run_selected_broker_account_market_data(worker_state).await; }
            },
        ));
    } else {
        tracing::error!("live market streams not started: QOIN_LEDGER_MAINTENANCE_TOKEN must be a non-empty secret of at least 32 characters");
    }
    let listener=tokio::net::TcpListener::bind(&addr).await.expect("bind Axum listener");
    tracing::info!("Qoin Axum research engine listening on {addr}; live dispatch remains release-gated");
    axum::serve(listener,app).await.expect("Axum server failed");
}


