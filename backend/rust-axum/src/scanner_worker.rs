#![allow(unused_imports)]
use super::*;
use crate::handlers::*;
use crate::routes::{
    broker_quote_is_fresh_at, bson_number,
    load_historical_slippage_evidence, load_historical_strategy_evidence,
    owner_validation_evidence_filter, pending_validation_blockers,
    refresh_broker_account_instrument_quotes, validate_opportunity_economics,
};
use rust_decimal::Decimal;
use std::str::FromStr;

pub(crate) fn scanner_account_filter(
    owner_uid: &str,
    selected_broker_ids: &[String],
    selected_account_keys: Option<&[String]>,
) -> Result<Document, &'static str> {
    let mut filter = doc! {
        "owner_uid": owner_uid,
        "account_type": "live",
        "status": "active",
        "account_verified": true,
        "provider_account_healthy": true,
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

/// Market-data discovery is permissioned independently from live trading.
/// Keep the same owner, verified-account and exact selected-subaccount boundaries,
/// but do not require trading_enabled: read-only accounts must still feed the engine.
fn scanner_market_data_account_filter(
    owner_uid: &str,
    selected_broker_ids: &[String],
    selected_account_keys: Option<&[String]>,
) -> Result<Document, &'static str> {
    let mut filter=scanner_account_filter(owner_uid,selected_broker_ids,selected_account_keys)?;
    filter.remove("trading_enabled");
    Ok(filter)
}

#[cfg(test)]
mod scanner_account_filter_tests {
    use super::scanner_account_filter;
    use mongodb::bson::{doc, Document};

    #[test]
    fn account_filter_keeps_same_account_id_isolated_by_broker() {
        let brokers = vec!["broker-a".to_owned(), "broker-b".to_owned()];
        let keys = vec!["broker-a:12345".to_owned(), "broker-b:12345".to_owned()];
        let filter = scanner_account_filter("owner-a", &brokers, Some(&keys)).unwrap();
        let clauses = filter.get_array("$or").unwrap();
        assert_eq!(clauses.len(), 2);
        let pairs = clauses.iter().map(|value| {
            let document = value.as_document().unwrap();
            (document.get_str("broker_id").unwrap(), document.get_str("account_id").unwrap())
        }).collect::<Vec<_>>();
        assert!(pairs.contains(&("broker-a", "12345")));
        assert!(pairs.contains(&("broker-b", "12345")));
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-a");
        assert_eq!(filter.get_str("account_type").unwrap(), "live");
        assert!(filter.get_bool("account_verified").unwrap());
        assert!(filter.get_bool("provider_account_healthy").unwrap());
    }

    #[test]
    fn market_data_filter_allows_verified_read_only_accounts_without_trade_permission() {
        let brokers=vec!["alpaca".to_owned()];
        let filter=super::scanner_market_data_account_filter("owner-a",&brokers,None).unwrap();
        assert_eq!(filter.get_str("owner_uid").unwrap(),"owner-a");
        assert_eq!(filter.get_str("account_type").unwrap(),"live");
        assert!(filter.get_bool("account_verified").unwrap());
        assert!(filter.get_bool("provider_account_healthy").unwrap());
        assert!(!filter.contains_key("trading_enabled"));
    }

    #[test]
    fn market_data_filter_preserves_exact_broker_subaccount_selection() {
        let brokers=vec!["broker-a".to_owned(),"broker-b".to_owned()];
        let keys=vec!["broker-b:read-only-7".to_owned()];
        let filter=super::scanner_market_data_account_filter("owner-a",&brokers,Some(&keys)).unwrap();
        let clauses=filter.get_array("$or").unwrap();
        assert_eq!(clauses.len(),1);
        let selected=clauses[0].as_document().unwrap();
        assert_eq!(selected.get_str("broker_id").unwrap(),"broker-b");
        assert_eq!(selected.get_str("account_id").unwrap(),"read-only-7");
        assert!(!filter.contains_key("trading_enabled"));
    }

    #[test]
    fn scanner_never_selects_demo_paper_testnet_or_unverified_accounts() {
        let brokers = vec!["binance_usdm".to_owned(), "alpaca".to_owned(), "exness".to_owned()];
        let filter = scanner_account_filter("owner-a", &brokers, None).unwrap();
        assert_eq!(filter.get_str("account_type").unwrap(), "live");
        assert!(filter.get_bool("account_verified").unwrap());
        assert!(filter.get_bool("provider_account_healthy").unwrap());
    }

    #[test]
    fn account_filter_rejects_malformed_duplicate_and_unselected_pairs() {
        let brokers = vec!["broker-a".to_owned()];
        assert!(scanner_account_filter("owner-a", &brokers, Some(&["12345".into()])).is_err());
        assert!(scanner_account_filter("owner-a", &brokers, Some(&["broker-b:12345".into()])).is_err());
        assert!(scanner_account_filter("owner-a", &brokers, Some(&["broker-a:1".into(), "broker-a:1".into()])).is_err());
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
            doc! { "owner_uid":"owner-a", "broker_id":"broker-a", "account_id":"account-1", "account_type":"live", "account_verified":true, "provider_account_healthy":true, "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-a", "broker_id":"broker-b", "account_id":"account-1", "account_type":"live", "account_verified":true, "provider_account_healthy":true, "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-a", "broker_id":"broker-a", "account_id":"account-2", "account_type":"live", "account_verified":true, "provider_account_healthy":true, "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-b", "broker_id":"broker-a", "account_id":"account-1", "account_type":"live", "account_verified":true, "provider_account_healthy":true, "status":"active", "trading_enabled":true },
            doc! { "owner_uid":"owner-a", "broker_id":"broker-a", "account_id":"account-3", "status":"disabled", "trading_enabled":false },
        ], None).await.expect("seed isolated broker accounts");
        let brokers = vec!["broker-a".to_owned(), "broker-b".to_owned()];
        let selected = vec!["broker-a:account-1".to_owned()];
        let cursor = accounts.find(
            scanner_account_filter("owner-a", &brokers, Some(&selected)).unwrap(), None,
        ).await.expect("query exact selected account");
        let matches = cursor.try_collect::<Vec<_>>().await.expect("collect selected accounts");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].get_str("owner_uid").unwrap(), "owner-a");
        assert_eq!(matches[0].get_str("broker_id").unwrap(), "broker-a");
        assert_eq!(matches[0].get_str("account_id").unwrap(), "account-1");
        database.drop(None).await.expect("drop isolated MongoDB test database");
    }

}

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

// The scanner risk boundary keeps every independently sourced input explicit.
#[allow(clippy::too_many_arguments)]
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

/// Scanner selects a distinct causal learning window from instrument-specific
/// evidence. Stronger sample coverage and quality permit a shorter warm-up;
/// sparse/noisy evidence requires a longer one. This is not a readiness gate.
fn scanner_learning_window_minutes(observations: i64, data_quality: f64) -> i64 {
    crate::learning_window::select_configured(u64::try_from(observations).unwrap_or(0), data_quality)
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
        "execution_enabled": false,
        "execution_mode": "scanner",
        "lease_expires_at_ms": { "$gt": now_ms }
    }
}

/// Claim only this owner's current generation. A new process may reclaim an
/// expired lease after restart; a live lease held by another worker is exclusive.
fn scanner_lease_claim_filter(
    owner_uid: &str,
    generation: i64,
    worker_id: &str,
    now_ms: i64,
) -> Document {
    doc! {
        "owner_uid": owner_uid,
        "generation": generation,
        "desired_state": "running",
        "execution_enabled": false,
        "execution_mode": "scanner",
        "$or": [
            { "lease_expires_at_ms": { "$lte": now_ms } },
            { "lease_owner": worker_id }
        ]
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

pub(crate) fn scanner_decision_record_filter(decision_id: &str) -> Document {
    doc! { "decision_id": decision_id }
}

// Persist the full broker audit tuple together so attempt history stays causal.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_state_paced_execution(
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
    let fees_currency = payload.get("fees_currency").or_else(|| payload.get("commission_asset")).and_then(serde_json::Value::as_str).map(str::to_owned);
    let realized_pnl = payload.get("realized_pnl").or_else(|| payload.get("realizedPnl"))
        .and_then(|value| value.as_str().map(str::to_owned).or_else(|| value.as_f64().map(|number| number.to_string())));
    let fill_time_ms = payload.get("fill_time_ms").or_else(|| payload.get("transact_time_ms")).and_then(serde_json::Value::as_i64);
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
    let fees_currency_bson = option_string(fees_currency.clone());
    let realized_pnl_bson = option_string(realized_pnl.clone());
    let fill_time_bson = option_i64(fill_time_ms);
    let acknowledged_at_bson = option_i64(acknowledged_at_ms);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let adaptive_edge = if let Some(client_order_id) = client_order_id {
        let approvals = state.database.collection::<Document>("portfolio_risk_approvals");
        match approvals.find_one(doc! {
            "owner_uid": owner_uid,
            "client_order_id": client_order_id,
        }, None).await {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(error=%error, owner_uid=%owner_uid,
                    client_order_id=%client_order_id,
                    "adaptive edge approval link unavailable while recording execution attempt");
                None
            }
        }
    } else {
        None
    };
    let adaptive_edge_id = option_string(adaptive_edge.as_ref()
        .and_then(|approval| approval.get_str("adaptive_edge_id").ok())
        .map(str::to_owned));
    let adaptive_edge_generation = option_i64(adaptive_edge.as_ref()
        .and_then(|approval| approval.get_i64("adaptive_edge_generation").ok()));
    let adaptive_edge_direction = option_string(adaptive_edge.as_ref()
        .and_then(|approval| approval.get_str("adaptive_edge_direction").ok())
        .map(str::to_owned));
    let adaptive_edge_venue_id = option_string(adaptive_edge.as_ref()
        .and_then(|approval| approval.get_str("adaptive_edge_venue_id").ok())
        .map(str::to_owned));
    let adaptive_edge_eligible_at_ms = option_i64(adaptive_edge.as_ref()
        .and_then(|approval| approval.get_i64("adaptive_edge_eligible_at_ms").ok()));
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
        "fees_currency": fees_currency_bson.clone(),
        "realized_pnl": realized_pnl_bson.clone(),
        "fill_time_ms": fill_time_bson.clone(),
        "dispatched_at_ms": dispatched_at_ms,
        "acknowledged_at_ms": acknowledged_at_bson.clone(),
        "adaptive_edge_id": adaptive_edge_id.clone(),
        "adaptive_edge_generation": adaptive_edge_generation.clone(),
        "adaptive_edge_direction": adaptive_edge_direction.clone(),
        "adaptive_edge_venue_id": adaptive_edge_venue_id.clone(),
        "adaptive_edge_eligible_at_ms": adaptive_edge_eligible_at_ms.clone(),
        "updated_at_ms": now_ms
    };
    let mut set_fields = doc! {
        "execution_status": status,
        "execution_skip_reason": skip_reason_bson,
        "execution_client_order_id": client_order_id_bson,
        "execution_broker_order_id": broker_order_id_bson,
        "execution_fill_price": fill_price_bson,
        "execution_fill_quantity": fill_quantity_bson,
        "execution_fees": fees_bson,
        "execution_fees_currency": fees_currency_bson,
        "execution_realized_pnl": realized_pnl_bson,
        "execution_fill_time_ms": fill_time_bson,
        "execution_dispatched_at_ms": dispatched_at_ms,
        "execution_acknowledged_at_ms": acknowledged_at_bson,
        "execution_adaptive_edge_id": adaptive_edge_id,
        "execution_adaptive_edge_generation": adaptive_edge_generation,
        "execution_adaptive_edge_direction": adaptive_edge_direction,
        "execution_adaptive_edge_venue_id": adaptive_edge_venue_id,
        "execution_adaptive_edge_eligible_at_ms": adaptive_edge_eligible_at_ms,
        "execution_updated_at_ms": now_ms
    };
    // Per-owner recency is separate from the shared record's global latest
    // timestamp so one owner's newer dispatch cannot mask another owner's
    // last traded decision in Mechanics.
    set_fields.insert(format!("owner_execution_updated_at_ms.{}", crate::handlers::owner_execution_key(owner_uid)), now_ms);
    let update = doc! {
        "$push": {
            "execution_attempts": {
                "$each": [attempt],
                "$slice": -200_i64
            }
        },
        "$set": set_fields
    };
    let decisions = &state.state_paced_decisions;
    if let Err(error) = decisions.update_one(
        scanner_decision_record_filter(decision_id),
        update,
        None,
    ).await {
        tracing::error!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
            broker_id=%broker_id, account_id=%account_id,
            "state-paced decision execution record could not be updated");
    }
}


async fn record_scanner_opportunity_status(
    state: &AppState,
    controls: &Collection<Document>,
    owner_uid: &str,
    decision_id: &str,
    status: &str,
    reason: &str,
) {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let _ = controls.update_one(doc! { "owner_uid": owner_uid }, doc! { "$set": {
        "last_decision_id": decision_id,
        "last_order_result": status,
        "last_order_at_ms": now_ms,
        "last_opportunity_skip_reason": reason
    }}, None).await;
    let opportunities: Collection<Document> = state.database.collection("instrument_opportunities");
    let _ = opportunities.update_many(doc! {
        "owner_uid": owner_uid,
        "decision_id": decision_id
    }, doc! { "$set": {
        "execution_status": status,
        "execution_skip_reason": reason,
        "execution_updated_at_ms": now_ms
    }}, None).await;
}

fn scanner_kill_switch_block_reason(
    environment_override_engaged: bool,
    global_enabled: bool,
    owner_enabled: bool,
) -> Option<&'static str> {
    if environment_override_engaged { Some("environment kill switch is engaged") }
    else if !global_enabled { Some("global kill switch is engaged") }
    else if !owner_enabled { Some("owner kill switch is engaged") }
    else { None }
}
const SCANNER_WATCHLIST_ACTIVE_LIMIT: i64 = 5;

fn scanner_watchlist_slot_status(previous_status: &str, same_edge: bool, active_count: i64) -> &'static str {
    if same_edge && previous_status=="active" { "active" }
    else if active_count<SCANNER_WATCHLIST_ACTIVE_LIMIT { "active" }
    else { "queued" }
}

fn scanner_watchlist_signal_matches(entry: &Document, signal: &Document, now_ms: i64) -> bool {
    let mechanics=signal.get_document("adaptive_mechanics").ok();
    let edge=mechanics.and_then(|value|value.get_document("edge_lifecycle").ok());
    let signal_direction=signal.get_str("decision").unwrap_or_default();
    let event_ts=signal.get_i64("event_ts_ms")
        .or_else(|_|signal.get_i32("event_ts_ms").map(i64::from)).unwrap_or_default();
    edge.is_some_and(|edge|
        event_ts>0 && event_ts>=now_ms.saturating_sub(120_000) && event_ts<=now_ms.saturating_add(5_000)
            && mechanics.and_then(|value|value.get_bool("edge_execution_eligible").ok())==Some(true)
            && edge.get_str("edge_id").ok()==entry.get_str("edge_id").ok()
            && edge.get_i64("generation").ok()==entry.get_i64("generation").ok()
            && edge.get_str("direction").ok()==entry.get_str("direction").ok()
            && edge.get_str("direction").ok()==Some(signal_direction)
            && edge.get_str("lifecycle_status").ok()==Some("DECISION_ELIGIBLE")
            && edge.get("expired_at_ms").is_none_or(|value|matches!(value,mongodb::bson::Bson::Null))
            && edge.get("invalidated_at_ms").is_none_or(|value|matches!(value,mongodb::bson::Bson::Null))
    )
}

fn scanner_watchlist_entry_id(owner_uid: &str, provider: &str, instrument_id: &str) -> String {
    format!("{owner_uid}|{provider}|{instrument_id}")
}

async fn write_scanner_watchlist_event(
    state: &AppState,
    owner_uid: &str,
    provider: &str,
    instrument_id: &str,
    edge_id: &str,
    generation: i64,
    from_status: &str,
    to_status: &str,
    reason: &str,
    now_ms: i64,
) -> Result<(), String> {
    if from_status == to_status && reason != "qualified_edge_replaced" { return Ok(()); }
    let events=state.database.collection::<Document>("owner_scanner_watchlist_events");
    let id=format!("{owner_uid}|{provider}|{instrument_id}|{edge_id}|{generation}|{to_status}|{now_ms}");
    events.update_one(
        doc!{"_id":&id},
        doc!{"$setOnInsert":{
            "_id":&id,"owner_uid":owner_uid,"provider":provider,"instrument_id":instrument_id,
            "edge_id":edge_id,"generation":generation,
            "from_status":from_status,"to_status":to_status,
            "reason":reason,"event_time_ms":now_ms,
            "new_entries_allowed":to_status=="active"
        }},
        Some(UpdateOptions::builder().upsert(true).build())
    ).await.map_err(|error|format!("Scanner watchlist transition event persistence failed: {error}"))?;
    let opportunities=state.database.collection::<Document>("instrument_opportunities");
    let mut set_fields=doc!{
        "scanner_watchlist_state":to_status,
        "scanner_watchlist_active":to_status=="active",
        "scanner_watchlist_updated_at_ms":now_ms
    };
    if to_status!="active" { set_fields.insert("execution_authorized",false); }
    opportunities.update_many(doc!{
        "owner_uid":owner_uid,"provider":provider,"instrument_id":instrument_id,
        "strategy_version":"adaptive-mechanics-v1",
        "adaptive_mechanics.edge_lifecycle.edge_id":edge_id,
        "adaptive_mechanics.edge_lifecycle.generation":generation
    },doc!{"$set":set_fields},None).await
        .map_err(|error|format!("Scanner opportunity watchlist gate update failed: {error}"))?;
    Ok(())
}

async fn upsert_scanner_watchlist_entry(
    state: &AppState,
    owner_uid: &str,
    provider: &str,
    candidate: &Document,
    validation: &Document,
    learning_window_minutes: i64,
    now_ms: i64,
) -> Result<String, String> {
    let instrument_id=candidate.get_str("instrument_id").map_err(|_|"watchlist instrument is missing")?;
    let symbol=candidate.get_str("native_symbol").unwrap_or_default();
    let venue=candidate.get_str("venue_id").unwrap_or_default();
    let (edge_id,generation,direction)=scanner_edge_identity(candidate)
        .ok_or("watchlist edge identity is invalid")?;
    let entry_id=scanner_watchlist_entry_id(owner_uid,provider,instrument_id);
    let watchlist=state.database.collection::<Document>("owner_scanner_edge_watchlist");
    let previous=watchlist.find_one(doc!{"_id":&entry_id},None).await
        .map_err(|error|format!("Scanner watchlist entry lookup failed: {error}"))?;
    let previous_status=previous.as_ref().and_then(|doc|doc.get_str("status").ok()).unwrap_or("new");
    let same_edge=previous.as_ref().is_some_and(|doc|
        doc.get_str("edge_id").ok()==Some(edge_id.as_str())
            && doc.get_i64("generation").ok()==Some(generation));
    if !same_edge {
        if let Some(old)=previous.as_ref() {
            if let (Some(old_edge),Some(old_generation))=(
                old.get_str("edge_id").ok(),
                old.get_i64("generation").ok(),
            ) {
                let opportunities=state.database.collection::<Document>("instrument_opportunities");
                opportunities.update_many(doc!{
                    "owner_uid":owner_uid,"provider":provider,"instrument_id":instrument_id,
                    "strategy_version":"adaptive-mechanics-v1",
                    "adaptive_mechanics.edge_lifecycle.edge_id":old_edge,
                    "adaptive_mechanics.edge_lifecycle.generation":old_generation
                },doc!{"$set":{
                    "scanner_watchlist_state":"replaced",
                    "scanner_watchlist_active":false,
                    "execution_authorized":false,
                    "scanner_watchlist_updated_at_ms":now_ms
                }},None).await.map_err(|error|format!("replaced Scanner opportunity revocation failed: {error}"))?;
            }
        }
    }
    let active_count=watchlist.count_documents(doc!{"owner_uid":owner_uid,"status":"active"},None).await
        .map_err(|error|format!("Scanner active watchlist count failed: {error}"))? as i64;
    let active_without_this=active_count.saturating_sub(
        if previous_status=="active" {1} else {0}
    );
    let status=scanner_watchlist_slot_status(previous_status,same_edge,active_without_this);
    let edge=candidate.get_document("adaptive_mechanics").ok()
        .and_then(|value|value.get_document("edge_lifecycle").ok())
        .ok_or("watchlist lifecycle document is missing")?;
    let remaining=edge.get_i64("estimated_remaining_validity_windows")
        .or_else(|_|edge.get_i32("estimated_remaining_validity_windows").map(i64::from))
        .unwrap_or_default();
    if remaining<=0 { return Err("edge has no remaining validity windows".to_owned()); }
    let valid_until_ms=now_ms.saturating_add(
        remaining.saturating_mul(crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS)
    );
    let document=doc!{
        "owner_uid":owner_uid,"provider":provider,
        "instrument_id":instrument_id,"venue_id":venue,"native_symbol":symbol,
        "edge_id":&edge_id,"generation":generation,"direction":&direction,
        "edge_lifecycle_status":"DECISION_ELIGIBLE",
        "learning_window_minutes":learning_window_minutes,
        "learning_window_ms":learning_window_minutes.saturating_mul(60_000),
        "edge_valid_until_ms":valid_until_ms,
        "status":status,"new_entries_allowed":status=="active",
        "out_of_sample":true,"costs_included":true,
        "simulated_trade_count":validation.get_i64("simulated_trade_count").unwrap_or_default(),
        "net_expectancy_after_costs_bps":bson_number(validation,"net_expectancy_after_costs_bps").unwrap_or_default(),
        "consecutive_passing_checks":validation.get_i64("consecutive_passing_checks").unwrap_or_default(),
        "validation_id":validation.get_str("_id").unwrap_or_default(),
        "last_qualified_at_ms":validation.get_i64("updated_at_ms").unwrap_or(now_ms),
        "last_checked_at_ms":now_ms,
        "updated_at_ms":now_ms
    };
    watchlist.update_one(
        doc!{"_id":&entry_id},
        doc!{"$set":document,"$setOnInsert":{"_id":&entry_id,"created_at_ms":now_ms}},
        Some(UpdateOptions::builder().upsert(true).build())
    ).await.map_err(|error|format!("Scanner watchlist entry persistence failed: {error}"))?;
    let reason=if !same_edge && previous.is_some() {
        "qualified_edge_replaced"
    } else if status=="active" {
        if same_edge && previous_status=="active" {"qualified_edge_rechecked"} else {"qualified_edge_added_to_active_slots"}
    } else {"five_active_slots_full_edge_queued"};
    if let Err(error)=write_scanner_watchlist_event(
        state,owner_uid,provider,instrument_id,&edge_id,generation,previous_status,status,reason,now_ms,
    ).await {
        // A missing transition audit or opportunity revocation must never
        // leave an active entry slot. Pause the row; the next Scanner cycle
        // can revalidate and retry after persistence recovers.
        let _=watchlist.update_one(
            doc!{"_id":&entry_id},
            doc!{"$set":{"status":"paused","new_entries_allowed":false,
                "pause_reason":"watchlist_transition_audit_failed","updated_at_ms":now_ms}},None
        ).await;
        return Err(error);
    }
    Ok(status.to_owned())
}

async fn promote_scanner_watchlist_queue(
    state: &AppState,
    owner_uid: &str,
    now_ms: i64,
) -> Result<(), String> {
    let (minimum_trades,minimum_passes)=scanner_edge_outcome_policy();
    let watchlist=state.database.collection::<Document>("owner_scanner_edge_watchlist");
    let mut active=watchlist.count_documents(doc!{"owner_uid":owner_uid,"status":"active"},None).await
        .map_err(|error|format!("Scanner active slot count failed: {error}"))? as i64;
    if active>=SCANNER_WATCHLIST_ACTIVE_LIMIT { return Ok(()); }
    let mut queued=watchlist.find(doc!{"owner_uid":owner_uid,"status":"queued"},Some(
        FindOptions::builder().sort(doc!{"net_expectancy_after_costs_bps":-1,"created_at_ms":1})
            .limit(SCANNER_WATCHLIST_ACTIVE_LIMIT).build()
    )).await.map_err(|error|format!("Scanner queued watchlist lookup failed: {error}"))?;
    while active<SCANNER_WATCHLIST_ACTIVE_LIMIT {
        let Some(entry)=queued.try_next().await.map_err(|error|format!("Scanner queue cursor failed: {error}"))? else {break;};
        let provider=entry.get_str("provider").unwrap_or_default();
        let instrument_id=entry.get_str("instrument_id").unwrap_or_default();
        let edge_id=entry.get_str("edge_id").unwrap_or_default();
        let generation=entry.get_i64("generation").unwrap_or_default();
        let window=entry.get_i64("learning_window_minutes").unwrap_or_default();
        let validation_id=entry.get_str("validation_id").unwrap_or_default();
        let latest=state.database.collection::<Document>("market_signal_history")
            .find_one(doc!{"instrument_id":instrument_id,"venue_id":entry.get_str("venue_id").unwrap_or_default(),
                "strategy_version":"adaptive-mechanics-v1"},
                Some(FindOneOptions::builder().sort(doc!{"event_ts_ms":-1}).build()))
            .await.map_err(|error|format!("queued edge lifecycle recheck failed: {error}"))?;
        let signal_is_current=latest.as_ref().is_some_and(|signal|scanner_watchlist_signal_matches(&entry,signal,now_ms));
        let validation=state.database.collection::<Document>("owner_scanner_edge_outcome_validations")
            .find_one(doc!{
                "_id":validation_id,"owner_uid":owner_uid,"provider":provider,
                "instrument_id":instrument_id,"edge_id":edge_id,"generation":generation,
                "learning_window_minutes":window,"status":"qualified",
                "out_of_sample":true,"costs_included":true,
                "simulated_trade_count":{"$gte":minimum_trades as i64},
                "consecutive_passing_checks":{"$gte":minimum_passes as i64},
                "net_expectancy_after_costs_bps":{"$gt":0.0}
            },None).await.map_err(|error|format!("queued edge revalidation failed: {error}"))?;
        let valid_until=entry.get_i64("edge_valid_until_ms").unwrap_or_default();
        if validation.is_none() || valid_until<=now_ms || !signal_is_current {
            let reason=if valid_until<=now_ms {"queued_edge_validity_elapsed"}
                else if !signal_is_current {"queued_edge_lifecycle_no_longer_current"}
                else {"queued_edge_no_longer_qualified"};
            watchlist.update_one(doc!{"_id":entry.get_str("_id").unwrap_or_default(),"status":"queued"},
                doc!{"$set":{"status":"removed","new_entries_allowed":false,"removed_at_ms":now_ms,"removal_reason":reason,"updated_at_ms":now_ms}},None)
                .await.map_err(|error|format!("invalid queued edge removal failed: {error}"))?;
            write_scanner_watchlist_event(state,owner_uid,provider,instrument_id,edge_id,generation,"queued","removed",reason,now_ms).await?;
            continue;
        }
        let changed=watchlist.update_one(
            doc!{"_id":entry.get_str("_id").unwrap_or_default(),"status":"queued","edge_valid_until_ms":{"$gt":now_ms}},
            doc!{"$set":{"status":"active","new_entries_allowed":true,"activated_at_ms":now_ms,"updated_at_ms":now_ms}},None
        ).await.map_err(|error|format!("queued edge activation failed: {error}"))?;
        if changed.modified_count==1 {
            if let Err(error)=write_scanner_watchlist_event(
                state,owner_uid,provider,instrument_id,edge_id,generation,
                "queued","active","revalidated_queue_promotion",now_ms
            ).await {
                let _=watchlist.update_one(
                    doc!{"_id":entry.get_str("_id").unwrap_or_default(),"status":"active"},
                    doc!{"$set":{"status":"queued","new_entries_allowed":false,
                        "queue_reason":"watchlist_transition_audit_failed","updated_at_ms":now_ms}},None
                ).await;
                return Err(error);
            }
            active+=1;
        }
    }
    Ok(())
}

/// Remove active slots only when the latest engine lifecycle or its independent
/// outcome qualification says the edge has been lost. Open-position management
/// is untouched; this flag only controls permission for new entries.
async fn reconcile_scanner_watchlist_edges(
    state: &AppState,
    owner_uid: &str,
    now_ms: i64,
) -> Result<(), String> {
    let (minimum_trades,minimum_passes)=scanner_edge_outcome_policy();
    let watchlist=state.database.collection::<Document>("owner_scanner_edge_watchlist");
    let mut active=watchlist.find(doc!{"owner_uid":owner_uid,"status":"active"},Some(
        FindOptions::builder().sort(doc!{"last_qualified_at_ms":-1,"created_at_ms":1}).build()
    )).await.map_err(|error|format!("active Scanner watchlist lookup failed: {error}"))?;
    let mut retained_slots=0_i64;
    while let Some(entry)=active.try_next().await.map_err(|error|format!("active Scanner watchlist cursor failed: {error}"))? {
        let instrument_id=entry.get_str("instrument_id").unwrap_or_default();
        let venue=entry.get_str("venue_id").unwrap_or_default();
        let provider=entry.get_str("provider").unwrap_or_default();
        let edge_id=entry.get_str("edge_id").unwrap_or_default();
        let generation=entry.get_i64("generation").unwrap_or_default();
        let window=entry.get_i64("learning_window_minutes").unwrap_or_default();
        let validation_id=entry.get_str("validation_id").unwrap_or_default();
        let validation=state.database.collection::<Document>("owner_scanner_edge_outcome_validations")
            .find_one(doc!{
                "_id":validation_id,"owner_uid":owner_uid,"provider":provider,
                "instrument_id":instrument_id,"edge_id":edge_id,"generation":generation,
                "learning_window_minutes":window,"status":"qualified","out_of_sample":true,
                "costs_included":true,"simulated_trade_count":{"$gte":minimum_trades as i64},
                "consecutive_passing_checks":{"$gte":minimum_passes as i64},
                "net_expectancy_after_costs_bps":{"$gt":0.0}
            },None).await
            .map_err(|error|format!("active edge qualification recheck failed: {error}"))?;
        let latest=state.database.collection::<Document>("market_signal_history")
            .find_one(doc!{"instrument_id":instrument_id,"venue_id":venue,
                "strategy_version":"adaptive-mechanics-v1"},
                Some(FindOneOptions::builder().sort(doc!{"event_ts_ms":-1}).build()))
            .await.map_err(|error|format!("latest adaptive edge lifecycle lookup failed: {error}"))?;
        let lifecycle_ok=latest.as_ref().is_some_and(|signal|
            scanner_watchlist_signal_matches(&entry,signal,now_ms));
        let validity_ok=entry.get_i64("edge_valid_until_ms").unwrap_or_default()>now_ms;
        if retained_slots>=SCANNER_WATCHLIST_ACTIVE_LIMIT {
            watchlist.update_one(doc!{"_id":entry.get_str("_id").unwrap_or_default(),"status":"active"},
                doc!{"$set":{"status":"queued","new_entries_allowed":false,
                    "queued_at_ms":now_ms,"queue_reason":"five_active_slot_limit","updated_at_ms":now_ms}},None)
                .await.map_err(|error|format!("watchlist overflow demotion failed: {error}"))?;
            write_scanner_watchlist_event(state,owner_uid,provider,instrument_id,edge_id,generation,"active","queued","five_active_slot_limit",now_ms).await?;
            continue;
        }
        if validation.is_none() || !lifecycle_ok || !validity_ok {
            let reason=if validation.is_none() {"edge_after_cost_qualification_lost"}
                else if !lifecycle_ok {"engine_edge_lifecycle_lost"} else {"edge_validity_window_elapsed"};
            watchlist.update_one(doc!{"_id":entry.get_str("_id").unwrap_or_default(),"status":"active"},
                doc!{"$set":{"status":"removed","new_entries_allowed":false,"removed_at_ms":now_ms,
                    "removal_reason":reason,"updated_at_ms":now_ms}},None).await
                .map_err(|error|format!("active watchlist edge removal failed: {error}"))?;
            write_scanner_watchlist_event(state,owner_uid,provider,instrument_id,edge_id,generation,"active","removed",reason,now_ms).await?;
        } else {
            retained_slots+=1;
        }
        let _=(provider,window);
    }
    promote_scanner_watchlist_queue(state,owner_uid,now_ms).await
}

fn scanner_edge_learning_window_minutes(candidate: &Document) -> Option<i64> {
    let observations = candidate.get_i64("weight_observations")
        .or_else(|_| candidate.get_i32("weight_observations").map(i64::from)).ok()?;
    let quality = bson_number(candidate, "learning_window_data_quality")?;
    if !quality.is_finite() || !(0.0..=1.0).contains(&quality) { return None; }
    Some(scanner_learning_window_minutes(observations, quality))
}

async fn load_scanner_learning_window(
    state: &AppState,
    owner_uid: &str,
    provider: &str,
    candidate: &Document,
    scanner_generation: i64,
    now_ms: i64,
) -> Result<Option<i64>,String> {
    let instrument_id=candidate.get_str("instrument_id").unwrap_or_default();
    let native_symbol=candidate.get_str("native_symbol").unwrap_or_default().trim().to_ascii_uppercase();
    let windows=state.database.collection::<Document>("scanner_instrument_learning_windows");
    let selected=windows.find_one(doc!{
        "owner_uid":owner_uid,"provider":provider,"instrument_id":instrument_id,
        "native_symbol":&native_symbol,"scanner_generation":scanner_generation,
        "source":"scanner","updated_at_ms":{"$gte":now_ms.saturating_sub(120_000),"$lte":now_ms}
    },Some(FindOneOptions::builder().sort(doc!{"updated_at_ms":-1}).build()))
        .await.map_err(|error|format!("persisted Scanner learning-window lookup failed: {error}"))?;
    let Some(selected)=selected else { return Ok(None); };
    let minutes=selected.get_i64("learning_window_minutes")
        .or_else(|_|selected.get_i32("learning_window_minutes").map(i64::from))
        .map_err(|_|"persisted Scanner learning window is missing".to_owned())?;
    let (minimum, maximum) = crate::learning_window::configured_bounds();
    if !(minimum..=maximum).contains(&minutes)
        || selected.get_i64("learning_window_min_minutes").ok() != Some(minimum)
        || selected.get_i64("learning_window_max_minutes").ok() != Some(maximum) {
        return Err("persisted Scanner learning window is outside the current configured bounds".to_owned());
    }
    if scanner_edge_learning_window_minutes(candidate)!=Some(minutes) {
        return Err("persisted Scanner learning window does not match this instrument's engine evidence".to_owned());
    }
    let candidate_observations = candidate.get_i64("weight_observations")
        .or_else(|_| candidate.get_i32("weight_observations").map(i64::from)).unwrap_or_default();
    let selected_observations = selected.get_i64("evidence_observations").unwrap_or_default();
    let candidate_quality = bson_number(candidate,"learning_window_data_quality").unwrap_or(f64::NAN);
    let selected_quality = bson_number(&selected,"evidence_data_quality").unwrap_or(f64::NAN);
    if candidate_observations != selected_observations
        || !candidate_quality.is_finite() || !selected_quality.is_finite()
        || candidate_quality.to_bits() != selected_quality.to_bits() {
        return Err("persisted Scanner learning-window evidence does not match the decision's prior learner state".to_owned());
    }
    let evidence_cutoff = selected.get_i64("evidence_cutoff_exclusive_ms").unwrap_or_default();
    let candidate_cutoff = candidate.get_i64("event_ts_ms")
        .or_else(|_| candidate.get_i32("event_ts_ms").map(i64::from)).unwrap_or_default();
    let candidate_evidence_cutoff = candidate.get_i64("learning_window_evidence_cutoff_exclusive_ms").unwrap_or_default();
    let selected_event_id = selected.get_str("selection_event_id").unwrap_or_default();
    let candidate_event_id = candidate.get_str("event_id").unwrap_or_default();
    if evidence_cutoff <= 0 || evidence_cutoff != candidate_cutoff
        || candidate_evidence_cutoff != candidate_cutoff
        || selected_event_id.is_empty() || selected_event_id != candidate_event_id {
        return Err("persisted Scanner learning window is not bound to this decision's prior-data cutoff".to_owned());
    }
    Ok(Some(minutes))
}

fn scanner_edge_identity(candidate: &Document) -> Option<(String, i64, String)> {
    let mechanics = candidate.get_document("adaptive_mechanics").ok()?;
    let edge = mechanics.get_document("edge_lifecycle").ok()?;
    let edge_id = edge.get_str("edge_id").ok()?.trim();
    let generation = edge.get_i64("generation")
        .or_else(|_| edge.get_i32("generation").map(i64::from)).ok()?;
    let direction = edge.get_str("direction").ok()?.trim().to_ascii_uppercase();
    if edge_id.is_empty() || generation <= 0 || !matches!(direction.as_str(), "BUY" | "SELL") {
        return None;
    }
    Some((edge_id.to_owned(), generation, direction))
}

fn scanner_outcome_cost_inputs_verified(
    commission_verified: bool,
    slippage_verified: bool,
    spread_cost_bps: f64,
    quote_observed_at_ms: i64,
    commission_observed_at_ms: i64,
    slippage_latest_evidence_ts_ms: i64,
    slippage_evidence_count: usize,
    decision_ts_ms: i64,
) -> bool {
    commission_verified && slippage_verified
        && spread_cost_bps.is_finite() && spread_cost_bps>=0.0
        && decision_ts_ms>0
        && quote_observed_at_ms>0 && quote_observed_at_ms<=decision_ts_ms.saturating_add(5_000)
        && commission_observed_at_ms>0 && commission_observed_at_ms<=decision_ts_ms.saturating_add(5_000)
        && slippage_latest_evidence_ts_ms>0 && slippage_latest_evidence_ts_ms<=decision_ts_ms
        && slippage_evidence_count>0
}

fn scanner_edge_sample_id(
    owner_uid: &str, provider: &str, instrument_id: &str, edge_id: &str,
    generation: i64, learning_window_minutes: i64, event_id: &str,
) -> String {
    format!("{owner_uid}|{provider}|{instrument_id}|{edge_id}|{generation}|{learning_window_minutes}|{event_id}")
}

fn scanner_signed_gross_return_bps(direction: &str, entry: f64, exit: f64) -> Option<f64> {
    if !entry.is_finite() || entry <= 0.0 || !exit.is_finite() || exit <= 0.0 {
        return None;
    }
    // Both directions use entry notional as the denominator. Using
    // entry/exit for shorts overstates gains and losses asymmetrically.
    let gross = match direction {
        "BUY" => (exit - entry) / entry * 10_000.0,
        "SELL" => (entry - exit) / entry * 10_000.0,
        _ => return None,
    };
    gross.is_finite().then_some(gross)
}

fn scanner_edge_net_expectancy_lower_bound(values: &[f64]) -> Option<(f64, f64)> {
    if values.len() < 2 || values.iter().any(|value| !value.is_finite()) { return None; }
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let variance = values.iter().map(|value| (value - mean).powi(2)).sum::<f64>() / (count - 1.0);
    let lower = mean - 1.96 * (variance / count).sqrt();
    (mean.is_finite() && lower.is_finite()).then_some((mean, lower))
}

/// Persist one immutable, edge-specific simulated trade input. Entry is taken
/// from the exact source trade event; the instrument's bounded, evidence-selected
/// learning window determines when the forward label may mature. Costs must
/// come from the verified provider/account evidence collected for this signal.
async fn persist_scanner_edge_trade_sample(
    state: &AppState,
    owner_uid: &str,
    provider: &str,
    candidate: &Document,
    learning_window_minutes: i64,
    spread_cost_bps: f64,
    commission_cost_bps: f64,
    slippage_cost_bps: f64,
    quote_observed_at_ms: i64,
    commission_observed_at_ms: i64,
    slippage_evidence_latest_ts_ms: i64,
    slippage_evidence_ids: &[String],
    account_id: &str,
) -> Result<(), String> {
    if learning_window_minutes <= 0
        || [spread_cost_bps, commission_cost_bps, slippage_cost_bps]
            .iter().any(|value| !value.is_finite() || *value < 0.0)
        || quote_observed_at_ms <= 0
        || commission_observed_at_ms <= 0
        || slippage_evidence_latest_ts_ms <= 0
        || slippage_evidence_ids.is_empty()
    {
        return Err("edge outcome sample is missing verified cost inputs".to_owned());
    }
    let instrument_id = candidate.get_str("instrument_id").map_err(|_| "edge sample instrument is missing")?;
    let venue = candidate.get_str("venue_id").map_err(|_| "edge sample venue is missing")?;
    let symbol = candidate.get_str("native_symbol").map_err(|_| "edge sample symbol is missing")?;
    let event_id = candidate.get_str("event_id").map_err(|_| "edge sample event id is missing")?;
    let decision_ts_ms = candidate.get_i64("event_ts_ms")
        .or_else(|_| candidate.get_i32("event_ts_ms").map(i64::from))
        .map_err(|_| "edge sample decision timestamp is missing")?;
    if account_id.trim().is_empty()
        || !scanner_outcome_cost_inputs_verified(
            true,true,spread_cost_bps,quote_observed_at_ms,
            commission_observed_at_ms,slippage_evidence_latest_ts_ms,
            slippage_evidence_ids.len(),decision_ts_ms,
        ) {
        return Err("edge sample cost provenance is not complete and decision-time causal".to_owned());
    }
    let (edge_id, generation, direction) =
        scanner_edge_identity(candidate).ok_or("edge sample lifecycle identity is invalid")?;
    if candidate.get_str("decision").ok().unwrap_or_default() != direction {
        return Err("edge sample decision direction does not match its lifecycle".to_owned());
    }
    let entry = state.events.find_one(doc! {
        "venue": venue, "symbol": symbol, "event_id": event_id,
        "event_type": "trade", "price": { "$gt": 0.0 }
    }, Some(FindOneOptions::builder()
        .projection(doc! { "price":1, "ts_ms":1, "event_id":1 })
        .build())).await.map_err(|error| format!("edge sample entry lookup failed: {error}"))?
        .ok_or("edge sample source trade event is unavailable")?;
    let entry_ts_ms = entry.get_i64("ts_ms").or_else(|_| entry.get_i32("ts_ms").map(i64::from))
        .map_err(|_| "edge sample entry timestamp is invalid")?;
    let entry_price = bson_number(&entry, "price").ok_or("edge sample entry price is invalid")?;
    if entry_ts_ms < decision_ts_ms || entry_ts_ms > decision_ts_ms.saturating_add(5_000)
        || !entry_price.is_finite() || entry_price <= 0.0
    {
        return Err("edge sample entry event is not contemporaneous with its decision".to_owned());
    }
    // The selected learning window starts at the simulated entry fill,
    // not at signal generation; this prevents a delayed entry event from
    // shortening the out-of-sample horizon.
    let due_at_ms = entry_ts_ms.saturating_add(learning_window_minutes.saturating_mul(60_000));
    let id = scanner_edge_sample_id(
        owner_uid, provider, instrument_id, &edge_id, generation, learning_window_minutes, event_id,
    );
    let samples = state.database.collection::<Document>("scanner_edge_trade_outcomes");
    samples.update_one(
        doc! { "_id": &id },
        doc! {
            "$setOnInsert": {
                "_id": &id,
                "owner_uid": owner_uid,
                "provider": provider,
                "instrument_id": instrument_id,
                "venue_id": venue,
                "native_symbol": symbol,
                "edge_id": &edge_id,
                "generation": generation,
                "direction": &direction,
                "decision_id": event_id,
                "decision_event_id": event_id,
                "decision_ts_ms": decision_ts_ms,
                "entry_event_id": entry.get_str("event_id").unwrap_or(event_id),
                "entry_ts_ms": entry_ts_ms,
                "entry_price": entry_price,
                "learning_window_minutes": learning_window_minutes,
                "learning_window_ms": learning_window_minutes.saturating_mul(60_000),
                "outcome_due_at_ms": due_at_ms,
                "status": "pending",
                "out_of_sample": true,
                "costs_verified": true,
                "created_at_ms": chrono::Utc::now().timestamp_millis()
            },
            "$max": {
                "spread_cost_bps": spread_cost_bps,
                "commission_cost_bps": commission_cost_bps,
                "slippage_cost_bps": slippage_cost_bps,
                "quote_observed_at_ms": quote_observed_at_ms,
                "commission_observed_at_ms": commission_observed_at_ms,
                "slippage_evidence_latest_ts_ms": slippage_evidence_latest_ts_ms
            },
            "$addToSet": {
                "cost_account_ids": account_id,
                "slippage_evidence_ids": { "$each": slippage_evidence_ids },
                "cost_evidence": {
                    "account_id":account_id,
                    "spread_cost_bps":spread_cost_bps,
                    "commission_cost_bps":commission_cost_bps,
                    "slippage_cost_bps":slippage_cost_bps,
                    "quote_observed_at_ms":quote_observed_at_ms,
                    "commission_observed_at_ms":commission_observed_at_ms,
                    "slippage_evidence_latest_ts_ms":slippage_evidence_latest_ts_ms,
                    "slippage_evidence_ids":slippage_evidence_ids
                }
            }
        },
        Some(UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|error| format!("edge outcome sample persistence failed: {error}"))?;
    Ok(())
}

/// Mature pending samples only after the Scanner-selected learning window.
/// The earliest canonical trade at/after the due boundary supplies the label.
async fn refresh_scanner_edge_outcome_validation(
    state: &AppState,
    owner_uid: &str,
    provider: &str,
    instrument_id: &str,
    venue: &str,
    symbol: &str,
    edge_id: &str,
    generation: i64,
    learning_window_minutes: i64,
    now_ms: i64,
) -> Result<Option<Document>, String> {
    const MAX_FORWARD_GAP_MS: i64 = 5 * 60_000;
    const MAX_SAMPLES: i64 = 500;
    let (minimum_trades,minimum_passes)=scanner_edge_outcome_policy();
    let samples = state.database.collection::<Document>("scanner_edge_trade_outcomes");
    let mut pending = samples.find(doc! {
        "owner_uid":owner_uid, "provider":provider, "instrument_id":instrument_id,
        "edge_id":edge_id, "generation":generation,
        "learning_window_minutes":learning_window_minutes,
        "status":"pending", "outcome_due_at_ms":{"$lte":now_ms}
    }, Some(FindOptions::builder()
        .sort(doc!{"decision_ts_ms":1})
        .limit(MAX_SAMPLES)
        .build())).await.map_err(|error|format!("pending edge outcome lookup failed: {error}"))?;
    while let Some(sample) = pending.try_next().await.map_err(|error|format!("pending edge outcome cursor failed: {error}"))? {
        let due_at_ms = sample.get_i64("outcome_due_at_ms").unwrap_or_default();
        let decision_ts_ms = sample.get_i64("decision_ts_ms").unwrap_or_default();
        let direction = sample.get_str("direction").unwrap_or_default();
        let sample_id = sample.get_str("_id").unwrap_or_default();
        let entry_price = bson_number(&sample,"entry_price").unwrap_or(f64::NAN);
        let exit = state.events.find_one(doc! {
            "venue":venue,"symbol":symbol,"event_type":"trade",
            "ts_ms":{"$gte":due_at_ms,"$lte":due_at_ms.saturating_add(MAX_FORWARD_GAP_MS).min(now_ms)},
            "price":{"$gt":0.0}
        },Some(FindOneOptions::builder()
            .sort(doc!{"ts_ms":1,"event_id":1})
            .projection(doc!{"price":1,"ts_ms":1,"event_id":1})
            .build())).await.map_err(|error|format!("forward edge outcome lookup failed: {error}"))?;
        let Some(exit) = exit else {
            if now_ms>due_at_ms.saturating_add(MAX_FORWARD_GAP_MS) {
                samples.update_one(
                    doc!{"_id":sample_id,"status":"pending"},
                    doc!{"$set":{"status":"unlabelled_expired",
                        "label_failure_reason":"no_canonical_trade_within_forward_label_tolerance",
                        "label_expired_at_ms":now_ms}},None
                ).await.map_err(|error|format!("expired edge outcome sample update failed: {error}"))?;
            }
            continue;
        };
        let exit_ts_ms = exit.get_i64("ts_ms").or_else(|_|exit.get_i32("ts_ms").map(i64::from))
            .unwrap_or_default();
        if exit_ts_ms < due_at_ms || exit_ts_ms <= decision_ts_ms { continue; }
        let exit_price = bson_number(&exit,"price").unwrap_or(f64::NAN);
        let Some(gross_bps) = scanner_signed_gross_return_bps(direction,entry_price,exit_price) else { continue; };
        let spread = bson_number(&sample,"spread_cost_bps").unwrap_or(f64::NAN);
        let commission = bson_number(&sample,"commission_cost_bps").unwrap_or(f64::NAN);
        let slippage = bson_number(&sample,"slippage_cost_bps").unwrap_or(f64::NAN);
        if [spread,commission,slippage].iter().any(|value| !value.is_finite() || *value < 0.0)
            || sample.get_bool("costs_verified").ok()!=Some(true)
            || sample.get_bool("out_of_sample").ok()!=Some(true) {
            continue;
        }
        let net_bps = gross_bps - spread - commission - slippage;
        if !net_bps.is_finite() { continue; }
        samples.update_one(
            doc!{"_id":sample_id,"status":"pending","outcome_due_at_ms":{"$lte":now_ms}},
            doc!{"$set":{
                "status":"completed","exit_event_id":exit.get_str("event_id").unwrap_or_default(),
                "exit_ts_ms":exit_ts_ms,"exit_price":exit_price,
                "gross_return_bps":gross_bps,"net_return_after_costs_bps":net_bps,
                "label_available_at_ms":exit_ts_ms,"completed_at_ms":chrono::Utc::now().timestamp_millis()
            }},None
        ).await.map_err(|error|format!("edge outcome label persistence failed: {error}"))?;
    }

    let completed_filter=doc! {
        "owner_uid":owner_uid,"provider":provider,"instrument_id":instrument_id,
        "edge_id":edge_id,"generation":generation,
        "learning_window_minutes":learning_window_minutes,
        "status":"completed","out_of_sample":true,"costs_complete":true
    };
    let completed_sample_count=samples.count_documents(completed_filter.clone(),None).await
        .map_err(|error|format!("completed edge outcome count failed: {error}"))?;
    let mut completed = samples.find(completed_filter,Some(FindOptions::builder()
        // A later-decision sample can mature before an earlier one when its
        // forward event is available sooner. Advance qualification by label
        // completion order, not decision-time order, so no matured outcome is
        // silently skipped by the idempotency cursor.
        .sort(doc!{"completed_at_ms":-1,"_id":-1})
        .limit(MAX_SAMPLES)
        .build())).await.map_err(|error|format!("completed edge outcome lookup failed: {error}"))?;
    let mut net_returns=Vec::<f64>::new();
    let mut last_sample_id=String::new();
    let mut all_costs_included=true;
    while let Some(sample)=completed.try_next().await.map_err(|error|format!("completed edge outcome cursor failed: {error}"))? {
        let Some(value)=bson_number(&sample,"net_return_after_costs_bps") else { all_costs_included=false; continue; };
        if !value.is_finite() { all_costs_included=false; continue; }
        if last_sample_id.is_empty() {
            last_sample_id=sample.get_str("_id").unwrap_or_default().to_owned();
        }
        net_returns.push(value);
        if sample.get_bool("costs_complete").ok()!=Some(true) { all_costs_included=false; }
    }
    let trade_count=net_returns.len() as u64;
    let (mean_net,lower_bound)=scanner_edge_net_expectancy_lower_bound(&net_returns).unwrap_or((0.0,f64::NEG_INFINITY));
    let validation_id=format!("{owner_uid}|{provider}|{instrument_id}|{edge_id}|{generation}|{learning_window_minutes}");
    let validations=state.database.collection::<Document>("owner_scanner_edge_outcome_validations");
    let previous=validations.find_one(doc!{"_id":&validation_id},None).await
        .map_err(|error|format!("edge validation state lookup failed: {error}"))?;
    let previous_count=previous.as_ref()
        .and_then(|doc|doc.get_i64("last_check_completed_sample_count").ok()).unwrap_or(0);
    let previous_passes=previous.as_ref().and_then(|doc|doc.get_i64("consecutive_passing_checks").ok()).unwrap_or(0);
    // Count growth is the idempotency cursor. Timestamp/_id ordering alone can
    // miss a newly matured sample when several labels complete in the same ms.
    let has_new_check=completed_sample_count>u64::try_from(previous_count).unwrap_or(0);
    let enough_trades=trade_count>=minimum_trades;
    let positive_expectancy=enough_trades && lower_bound.is_finite() && lower_bound>0.0;
    let consecutive_passes=next_scanner_edge_consecutive_passes(
        previous_passes,has_new_check,enough_trades,positive_expectancy,
    );
    let status=if !enough_trades {"collecting"}
        else if !positive_expectancy {"not_qualified"}
        else if consecutive_passes<minimum_passes as i64 {"validating"}
        else {"qualified"};
    let now=chrono::Utc::now().timestamp_millis();
    validations.update_one(
        doc!{"_id":&validation_id},
        doc!{"$set":{
            "owner_uid":owner_uid,"provider":provider,"instrument_id":instrument_id,
            "venue_id":venue,"native_symbol":symbol,"edge_id":edge_id,
            "generation":generation,"learning_window_minutes":learning_window_minutes,
            "learning_window_ms":learning_window_minutes.saturating_mul(60_000),
            "status":status,"out_of_sample":true,"costs_included":all_costs_included,
            "simulated_trade_count":trade_count as i64,
            "mean_net_return_after_costs_bps":mean_net,
            "net_expectancy_after_costs_bps":if lower_bound.is_finite(){mongodb::bson::Bson::Double(lower_bound)}else{mongodb::bson::Bson::Null},
            "consecutive_passing_checks":consecutive_passes,
            "last_check_sample_id":last_sample_id,
            "last_check_completed_sample_count":completed_sample_count as i64,
            "last_check_advanced":has_new_check,
            "minimum_simulated_trades":minimum_trades as i64,
            "minimum_consecutive_passes":minimum_passes as i64,
            "updated_at_ms":now
        },"$setOnInsert":{"created_at_ms":now}},
        Some(UpdateOptions::builder().upsert(true).build())
    ).await.map_err(|error|format!("edge validation persistence failed: {error}"))?;
    validations.find_one(doc!{"_id":validation_id},None).await
        .map_err(|error|format!("edge validation read-after-write failed: {error}"))
}

async fn refresh_due_scanner_edge_outcomes_for_owner(
    state: &AppState,
    owner_uid: &str,
    selected_providers: &[String],
    now_ms: i64,
) -> Result<(),String> {
    if selected_providers.is_empty() { return Ok(()); }
    let samples=state.database.collection::<Document>("scanner_edge_trade_outcomes");
    let mut cursor=samples.find(doc!{
        "owner_uid":owner_uid,"provider":{"$in":selected_providers.to_vec()},
        "status":"pending","outcome_due_at_ms":{"$lte":now_ms}
    },Some(FindOptions::builder().sort(doc!{"outcome_due_at_ms":1})
        .limit(500).build())).await
        .map_err(|error|format!("due Scanner edge outcome lookup failed: {error}"))?;
    let mut processed=std::collections::HashSet::<String>::new();
    while let Some(sample)=cursor.try_next().await
        .map_err(|error|format!("due Scanner edge outcome cursor failed: {error}"))? {
        let owner=sample.get_str("owner_uid").unwrap_or_default();
        let provider=sample.get_str("provider").unwrap_or_default();
        let instrument=sample.get_str("instrument_id").unwrap_or_default();
        let venue=sample.get_str("venue_id").unwrap_or_default();
        let symbol=sample.get_str("native_symbol").unwrap_or_default();
        let edge_id=sample.get_str("edge_id").unwrap_or_default();
        let generation=sample.get_i64("generation").unwrap_or_default();
        let window=sample.get_i64("learning_window_minutes").unwrap_or_default();
        let group_key=format!("{owner}|{provider}|{instrument}|{edge_id}|{generation}|{window}");
        if !processed.insert(group_key) { continue; }
        if let Err(error)=refresh_scanner_edge_outcome_validation(
            state,owner,provider,instrument,venue,symbol,edge_id,generation,window,now_ms,
        ).await {
            tracing::warn!(error=%error,owner_uid=owner,provider,instrument,
                "due Scanner edge outcome could not be matured");
        }
    }
    Ok(())
}

fn edge_outcome_qualification_allows(
    edge: &Document,
    minimum_simulated_trades: u64,
    minimum_consecutive_passes: u64,
) -> bool {
    let Some(validation) = edge.get_document("outcome_validation").ok() else { return false; };
    let expectancy = validation.get_f64("net_expectancy_after_costs_bps")
        .ok().or_else(|| validation.get_i64("net_expectancy_after_costs_bps").ok().map(|value| value as f64));
    let trades = validation.get_i64("simulated_trade_count").ok()
        .or_else(|| validation.get_i32("simulated_trade_count").ok().map(i64::from))
        .and_then(|value| u64::try_from(value).ok());
    let passes = validation.get_i64("consecutive_passing_checks").ok()
        .or_else(|| validation.get_i32("consecutive_passing_checks").ok().map(i64::from))
        .and_then(|value| u64::try_from(value).ok());
    validation.get_str("status").ok() == Some("qualified")
        && validation.get_bool("out_of_sample").ok() == Some(true)
        && validation.get_bool("costs_included").ok() == Some(true)
        && expectancy.is_some_and(|value| value.is_finite() && value > 0.0)
        && trades.is_some_and(|value| value >= minimum_simulated_trades)
        && passes.is_some_and(|value| value >= minimum_consecutive_passes)
}

fn next_scanner_edge_consecutive_passes(
    previous_passes: i64,
    has_new_check: bool,
    enough_trades: bool,
    positive_expectancy: bool,
) -> i64 {
    if !enough_trades || !positive_expectancy {
        0
    } else if has_new_check {
        previous_passes.max(0).saturating_add(1).min(10_000)
    } else {
        previous_passes.max(0)
    }
}

fn bounded_scanner_edge_outcome_policy(minimum_trades: u64, minimum_passes: u64) -> (u64,u64) {
    // Configuration may make qualification stricter, never weaker than the
    // product's 30-trade / three-consecutive-check baseline.
    (minimum_trades.clamp(30,10_000),minimum_passes.clamp(3,100))
}

fn scanner_edge_outcome_policy() -> (u64, u64) {
    let minimum_trades = env::var("QOIN_EDGE_MIN_SIMULATED_TRADES")
        .ok().and_then(|value| value.parse::<u64>().ok()).unwrap_or(30);
    let minimum_passes = env::var("QOIN_EDGE_MIN_CONSECUTIVE_PASSES")
        .ok().and_then(|value| value.parse::<u64>().ok()).unwrap_or(3);
    bounded_scanner_edge_outcome_policy(minimum_trades,minimum_passes)
}

fn scanner_validation_matches_edge(
    validation: &Document,
    owner_uid: &str,
    provider: &str,
    instrument_id: &str,
    edge_id: &str,
    generation: i64,
    learning_window_minutes: i64,
    minimum_trades: u64,
    minimum_passes: u64,
) -> bool {
    let trades=validation.get_i64("simulated_trade_count")
        .or_else(|_|validation.get_i32("simulated_trade_count").map(i64::from))
        .ok().and_then(|value|u64::try_from(value).ok());
    let passes=validation.get_i64("consecutive_passing_checks")
        .or_else(|_|validation.get_i32("consecutive_passing_checks").map(i64::from))
        .ok().and_then(|value|u64::try_from(value).ok());
    validation.get_str("owner_uid").ok()==Some(owner_uid)
        && validation.get_str("provider").ok()==Some(provider)
        && validation.get_str("instrument_id").ok()==Some(instrument_id)
        && validation.get_str("edge_id").ok()==Some(edge_id)
        && validation.get_i64("generation").ok()==Some(generation)
        && validation.get_i64("learning_window_minutes").ok()==Some(learning_window_minutes)
        && validation.get_str("status").ok()==Some("qualified")
        && validation.get_bool("out_of_sample").ok()==Some(true)
        && validation.get_bool("costs_included").ok()==Some(true)
        && bson_number(validation,"net_expectancy_after_costs_bps")
            .is_some_and(|value|value.is_finite() && value>0.0)
        && trades.is_some_and(|value|value>=minimum_trades)
        && passes.is_some_and(|value|value>=minimum_passes)
}

fn scanner_edge_lifecycle_allows(candidate: &Document) -> bool {
    if candidate.get_str("strategy_version").ok() != Some("adaptive-mechanics-v1") {
        return true;
    }
    let Some(mechanics) = candidate.get_document("adaptive_mechanics").ok() else {
        return false;
    };
    if mechanics.get_bool("edge_execution_eligible").ok() != Some(true) {
        return false;
    }
    let Some(edge) = mechanics.get_document("edge_lifecycle").ok() else {
        return false;
    };
    let edge_id = edge.get_str("edge_id").unwrap_or_default();
    let direction = edge.get_str("direction").unwrap_or_default().to_ascii_uppercase();
    let signal_direction = candidate.get_str("decision").unwrap_or_default().to_ascii_uppercase();
    let eligible_at_ms = edge.get_i64("decision_eligible_at_ms")
        .or_else(|_| edge.get_i32("decision_eligible_at_ms").map(i64::from))
        .unwrap_or_default();
    let generation = edge.get_i64("generation")
        .or_else(|_| edge.get_i32("generation").map(i64::from))
        .unwrap_or_default();
    !edge_id.is_empty()
        && generation > 0
        && matches!(direction.as_str(), "BUY" | "SELL")
        && direction == signal_direction
        && edge.get_str("lifecycle_status").ok() == Some("DECISION_ELIGIBLE")
        && eligible_at_ms > 0
        && edge.get("expired_at_ms").is_none_or(|value| matches!(value, mongodb::bson::Bson::Null))
        && edge.get("invalidated_at_ms").is_none_or(|value| matches!(value, mongodb::bson::Bson::Null))
}

fn scanner_live_watchlist_entry_filter(owner_uid:&str,provider:&str,instrument_id:&str,native_symbol:&str,now_ms:i64)->Document{
    let (minimum_trades,minimum_passes)=scanner_edge_outcome_policy();
    doc!{
        "owner_uid":owner_uid,"provider":provider,
        "$or":[
            {"instrument_id":instrument_id},
            {"native_symbol":{"$regex":format!("^{}$",regex::escape(native_symbol.trim())),"$options":"i"}}
        ],
        "status":"active","new_entries_allowed":true,"edge_valid_until_ms":{"$gt":now_ms},
        "out_of_sample":true,"costs_included":true,
        "simulated_trade_count":{"$gte":minimum_trades as i64},
        "consecutive_passing_checks":{"$gte":minimum_passes as i64},
        "net_expectancy_after_costs_bps":{"$gt":0.0}
    }
}

async fn scanner_live_entry_is_watchlisted(state:&AppState,owner_uid:&str,provider:&str,instrument_id:&str,native_symbol:&str,now_ms:i64)->Result<bool,String>{
    let watchlist=state.database.collection::<Document>("owner_scanner_edge_watchlist");
    let Some(entry)=watchlist.find_one(scanner_live_watchlist_entry_filter(owner_uid,provider,instrument_id,native_symbol,now_ms),None).await
        .map_err(|error|format!("Live Scanner watchlist lookup failed: {error}"))? else { return Ok(false); };
    // Revalidate the current engine lifecycle at dispatch time as well as in
    // the Scanner supervisor. A stale active slot must never authorize a new
    // entry merely because its previous validation has not yet been reconciled.
    let latest_signal=state.database.collection::<Document>("market_signal_history")
        .find_one(doc!{
            "instrument_id":entry.get_str("instrument_id").unwrap_or_default(),
            "venue_id":entry.get_str("venue_id").unwrap_or_default(),
            "strategy_version":"adaptive-mechanics-v1"
        },Some(FindOneOptions::builder().sort(doc!{"event_ts_ms":-1}).build()))
        .await.map_err(|error|format!("Live current edge lifecycle lookup failed: {error}"))?;
    if !latest_signal.as_ref().is_some_and(|signal|
        scanner_watchlist_signal_matches(&entry,signal,now_ms)) {
        return Ok(false);
    }
    let (minimum_trades,minimum_passes)=scanner_edge_outcome_policy();
    let validation=state.database.collection::<Document>("owner_scanner_edge_outcome_validations")
        .find_one(doc!{
            "_id":entry.get_str("validation_id").unwrap_or_default(),
            "owner_uid":owner_uid,"provider":provider,"instrument_id":entry.get_str("instrument_id").unwrap_or_default(),
            "edge_id":entry.get_str("edge_id").unwrap_or_default(),
            "generation":entry.get_i64("generation").unwrap_or_default(),
            "learning_window_minutes":entry.get_i64("learning_window_minutes").unwrap_or_default(),
            "status":"qualified","out_of_sample":true,"costs_included":true,
            "simulated_trade_count":{"$gte":minimum_trades as i64},
            "consecutive_passing_checks":{"$gte":minimum_passes as i64},
            "net_expectancy_after_costs_bps":{"$gt":0.0}
        },None).await.map_err(|error|format!("Live edge validation lookup failed: {error}"))?;
    Ok(validation.is_some())
}

fn scanner_decision_is_supported(decision: &str) -> bool {
    matches!(decision.trim().to_ascii_uppercase().as_str(), "BUY" | "SELL" | "CLOSE")
}
fn scanner_provider_is_live_ready(live_ready: bool) -> bool { live_ready }

fn broker_disconnect_failure(status_code: u16, error: &str) -> bool {
    let message = error.to_ascii_lowercase();
    matches!(status_code, 401 | 403 | 410)
        || ["broker disconnected", "not connected", "connection closed", "connection lost",
            "authorization expired", "authentication failed", "invalid credentials",
            "account is unavailable", "provider account unavailable"]
            .iter()
            .any(|needle| message.contains(needle))
}

async fn scanner_kill_switch_is_clear(state: &AppState, owner_uid: &str) -> Result<(), String> {
    let forced = env::var("QOIN_LIVE_KILL_SWITCH_ENGAGED")
        .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false);
    let global = state.trading_controls.find_one(doc! { "_id": "execution" }, None).await
        .map_err(|error| format!("global kill switch lookup failed: {error}"))?;
    let global_enabled = global.as_ref().and_then(|value| value.get_bool("enabled").ok()).unwrap_or(false);
    let owner_controls = state.database.collection::<Document>("owner_trading_controls");
    let owner = owner_controls.find_one(doc! { "owner_uid": owner_uid }, None).await
        .map_err(|error| format!("owner kill switch lookup failed: {error}"))?;
    let owner_enabled = owner.as_ref().and_then(|value| value.get_bool("enabled").ok()).unwrap_or(true);
    match scanner_kill_switch_block_reason(forced, global_enabled, owner_enabled) {
        Some(reason) => Err(reason.into()),
        None => Ok(()),
    }
}

// The owner-scoped dispatcher receives the lease, account and decision context
// explicitly so no hidden global execution state can be substituted. It is retained
// for the separate Live worker; Scanner itself never calls it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn dispatch_live_state_paced_decisions_for_owner(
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
    let decisions_collection = state.state_paced_decisions.clone();
    // State-paced decisions are shared immutable market-engine records.
    // Account ownership belongs to each execution_attempt, not the decision.
    // This lets every owner evaluate the exact same decision_id/vector.
    let cursor = match decisions_collection.find(doc! {
        "decision": { "$in": ["BUY", "SELL", "CLOSE"] },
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
    if decisions.is_empty() {
        return;
    }
    if owner_accounts.is_empty() {
        for decision in &decisions {
            if let Ok(decision_id) = decision.get_str("decision_id") {
                record_scanner_opportunity_status(state, controls, owner_uid, decision_id,
                    "skipped_no_account", "no active, selected, owner-mapped live broker account").await;
            }
        }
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
            let lease_owned = crate::live_execution::scanner_lease_is_current(
                state, owner_uid, Some(worker_id), Some(generation)
            ).await.unwrap_or(false);
            if !lease_owned {
                tracing::warn!(owner_uid=%owner_uid, generation, "scanner lease lost; state-paced dispatch loop halted");
                for pending in &decisions {
                    if let Ok(pending_id) = pending.get_str("decision_id") {
                        record_scanner_opportunity_status(state, controls, owner_uid, pending_id,
                            "skipped_lease_lost", "scanner lease lost or generation changed before submit").await;
                    }
                }
                return;
            }
            let decision_id = match decision.get_str("decision_id") {
                Ok(value) if !value.trim().is_empty() => value.trim().to_owned(),
                _ => continue,
            };
            let decision_side = decision.get_str("decision").unwrap_or_default();
            if !scanner_decision_is_supported(decision_side) { continue; }
            let signal_side = match decision_side {
                "BUY" => Some(crate::broker_contract::OrderSide::Buy),
                "SELL" => Some(crate::broker_contract::OrderSide::Sell),
                "CLOSE" => None,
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
            // Only active Scanner edges may open positions. CLOSE is deliberately exempt.
            if matches!(decision_side,"BUY"|"SELL") {
                match scanner_live_entry_is_watchlisted(state,owner_uid,&broker_id,&instrument_id,raw_symbol,chrono::Utc::now().timestamp_millis()).await {
                    Ok(true)=>{},
                    Ok(false)=>{
                        record_scanner_opportunity_status(state,controls,owner_uid,&decision_id,
                            "skipped_not_in_scanner_watchlist","new entries require a currently qualified active Scanner edge").await;
                        continue;
                    }
                    Err(error)=>{
                        tracing::warn!(error=%error,owner_uid=%owner_uid,provider=%broker_id,instrument=%instrument_id,
                            "Live entry blocked because Scanner watchlist state is unavailable");
                        record_scanner_opportunity_status(state,controls,owner_uid,&decision_id,
                            "skipped_watchlist_unavailable","Scanner watchlist could not be verified; fail closed").await;
                        continue;
                    }
                }
            }
            let client_order_id = match crate::live_execution::deterministic_client_order_id(&decision_id, &account_id) {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(owner_uid=%owner_uid, decision_id=%decision_id, error, "state-paced client order ID could not be derived");
                    continue;
                }
            };
            if !descriptor.is_some_and(|provider| scanner_provider_is_live_ready(provider.live_ready)) {
                let reason = descriptor.map(|provider| provider.id.to_owned())
                    .map(|id| format!("provider {id} is not live_ready; adapter conformance has not been certified"))
                    .unwrap_or_else(|| format!("provider {broker_id} is absent from the provider registry"));
                record_state_paced_execution(
                    state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_provider_not_live_ready", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                ).await;
                record_scanner_opportunity_status(state, controls, owner_uid, &decision_id,
                    "skipped_provider_not_live_ready", &reason).await;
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
            let capabilities = match adapter.capabilities(owner_uid, &account_id, &instrument_id).await {
                Ok(value) => value,
                Err(error) => {
                    let reason = format!("provider capabilities unavailable: {error}");
                    record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_capabilities_unavailable", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                    continue;
                }
            };
            let conformance_gaps = capabilities.live_entry_conformance_gaps(adapter.supports_idempotency_key());
            if !conformance_gaps.is_empty() {
                let reason = format!(
                    "live adapter conformance requirements are missing: {}",
                    conformance_gaps.join(", ")
                );
                record_state_paced_execution(
                    state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_adapter_conformance_incomplete", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null,
                ).await;
                record_scanner_opportunity_status(
                    state, controls, owner_uid, &decision_id,
                    "skipped_adapter_conformance_incomplete", &reason
                ).await;
                continue;
            }
            let positions = if capabilities.position_inventory {
                match adapter.open_positions(owner_uid, &account_id).await {
                    Ok(values) => values.into_iter().filter(|position|
                        crate::live_execution::canonical_symbol(&position.instrument_id) == instrument_id
                    ).collect::<Vec<_>>(),
                    Err(error) if decision_side == "CLOSE" => {
                        let reason = format!("CLOSE requires authoritative open-position inventory: {error}");
                        record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                            "skipped_close_inventory_unavailable", Some(&reason), Some(&client_order_id),
                            chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                        continue;
                    }
                    Err(error) => {
                        tracing::warn!(owner_uid=%owner_uid,broker_id=%broker_id,account_id=%account_id,
                            error=%error,"open-position inventory unavailable; reverse-signal close cannot be evaluated");
                        Vec::new()
                    }
                }
            } else if decision_side == "CLOSE" {
                let reason = "provider does not expose authoritative position inventory".to_owned();
                record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_close_unsupported", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                continue;
            } else {
                Vec::new()
            };
            let closing_positions = positions.into_iter().filter(|position| {
                match signal_side {
                    Some(crate::broker_contract::OrderSide::Buy) => position.side == crate::broker_contract::OrderSide::Sell,
                    Some(crate::broker_contract::OrderSide::Sell) => position.side == crate::broker_contract::OrderSide::Buy,
                    None => true,
                }
            }).collect::<Vec<_>>();
            let reduce_only = !closing_positions.is_empty();
            if decision_side == "CLOSE" && !reduce_only {
                let reason = "CLOSE decision has no open position for this instrument".to_owned();
                record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_close_no_position", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                record_scanner_opportunity_status(state, controls, owner_uid, &decision_id,
                    "skipped_close_no_position", &reason).await;
                continue;
            }
            if reduce_only && !capabilities.close_positions {
                let reason = "provider does not support reduce-only position closes".to_owned();
                record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_close_unsupported", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                continue;
            }
            let close_side = if reduce_only {
                let first_side = closing_positions[0].side;
                if closing_positions.iter().any(|position| position.side != first_side) {
                    let reason = "hedged long and short positions require separate close intents; refusing an ambiguous aggregate close".to_owned();
                    record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_mixed_position_sides", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                    continue;
                }
                Some(match first_side {
                    crate::broker_contract::OrderSide::Buy => crate::broker_contract::OrderSide::Sell,
                    crate::broker_contract::OrderSide::Sell => crate::broker_contract::OrderSide::Buy,
                })
            } else { signal_side };
            let quantity = if reduce_only {
                closing_positions.iter().try_fold(Decimal::ZERO, |sum, position|
                    sum.checked_add(position.quantity)
                ).unwrap_or(Decimal::ZERO)
            } else {
                let raw_size = decision.get_f64("size").ok()
                    .or_else(|| decision.get_i64("size").ok().map(|value| value as f64));
                let raw_quantity = match raw_size.filter(|value| value.is_finite() && *value > 0.0)
                    .and_then(|value| Decimal::from_str(&value.to_string()).ok()) {
                    Some(value) => value,
                    None => {
                        let reason = "state-paced decision has no positive finite size".to_owned();
                        record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                            "skipped_invalid_size", Some(&reason), Some(&client_order_id),
                            chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                        continue;
                    }
                };
                match raw_quantity.checked_div(spec.contract_multiplier) {
                    Some(native) => (native / spec.quantity_step).floor() * spec.quantity_step,
                    None => Decimal::ZERO,
                }
            };
            let quantity = (quantity / spec.quantity_step).floor() * spec.quantity_step;
            if quantity < spec.minimum_quantity || quantity <= Decimal::ZERO {
                let reason = format!("order quantity rounds below provider minimum {} using step {}", spec.minimum_quantity, spec.quantity_step);
                record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_below_minimum_quantity", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                continue;
            }
            let side = match close_side {
                Some(value) => value,
                None => continue,
            };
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
            let protective_stop_price = if reduce_only { None } else { decision.get_f64("protective_stop_price")
                .ok().and_then(|value| Decimal::from_str(&value.to_string()).ok())
                .or_else(|| decision.get_str("protective_stop_price").ok()
                    .and_then(|value| Decimal::from_str(value).ok())) };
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
                reduce_only,
            };
            let submission = BrokerOrderSubmission {
                decision_id: decision_id.clone(),
                broker_id: broker_id.clone(),
                order,
                preflight: crate::broker_contract::ExecutionPreflight { protective_stop_price },
                scanner_lease_owner: Some(worker_id.to_owned()),
                scanner_lease_generation: Some(generation),
            };
            if let Err(reason) = scanner_kill_switch_is_clear(state, owner_uid).await {
                record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_kill_switch", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                record_scanner_opportunity_status(state, controls, owner_uid, &decision_id,
                    "skipped_kill_switch", &reason).await;
                continue;
            }
            let lease_still_owned = crate::live_execution::scanner_lease_is_current(
                state, owner_uid, Some(worker_id), Some(generation)
            ).await.unwrap_or(false);
            if !lease_still_owned {
                let reason = "scanner lease lost immediately before broker submit".to_owned();
                record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                    "skipped_lease_lost", Some(&reason), Some(&client_order_id),
                    chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                record_scanner_opportunity_status(state, controls, owner_uid, &decision_id,
                    "skipped_lease_lost", &reason).await;
                return;
            }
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
            let payload: serde_json::Value = serde_json::from_slice(&body)
                .unwrap_or(serde_json::Value::Null);
            let status_label = payload.get("status").and_then(serde_json::Value::as_str)
                .unwrap_or(if status.is_success() { "submitted" } else { "rejected" });
            let error_message = payload.get("error").and_then(serde_json::Value::as_str);
            record_state_paced_execution(
                state, owner_uid, &decision_id, &broker_id, &account_id,
                status_label, error_message, Some(&client_order_id),
                dispatched_at_ms, &payload,
            ).await;
            record_scanner_opportunity_status(
                state, controls, owner_uid, &decision_id, status_label,
                error_message.unwrap_or_default(),
            ).await;
            if broker_disconnect_failure(status.as_u16(), error_message.unwrap_or_default()) {
                let now = chrono::Utc::now().timestamp_millis();
                let _ = controls.update_one(
                    doc! { "owner_uid": owner_uid, "generation": generation },
                    doc! { "$set": {
                        "desired_state": "stopped",
                        "status": "error",
                        "last_error": "broker_disconnected",
                        "live_trading_enabled": false,
                        "execution_enabled": false,
                        "execution_mode": "disabled",
                        "lease_owner": mongodb::bson::Bson::Null,
                        "lease_expires_at_ms": 0_i64,
                        "updated_at_ms": now
                    }},
                    None,
                ).await;
                let scanner_controls: Collection<Document> = state.database.collection("scanner_controls");
                let _ = scanner_controls.update_one(
                    doc! { "owner_uid": owner_uid },
                    doc! { "$set": {
                        "desired_state": "stopped",
                        "status": "error",
                        "last_error": "broker_disconnected",
                        "live_scanner_enabled": false,
                        "live_trading_enabled": false,
                        "execution_enabled": false,
                        "execution_mode": "disabled",
                        "lease_owner": mongodb::bson::Bson::Null,
                        "lease_expires_at_ms": 0_i64,
                        "active_opportunities": 0_i64,
                        "updated_at_ms": now
                    }},
                    None,
                ).await;
                tracing::error!(owner_uid=%owner_uid, broker_id=%broker_id, account_id=%account_id,
                    "Live and Scanner stopped after broker authorization/connection failure; explicit restart required");
                return;
            }

        }
    }
}

pub(crate) fn spawn_scanner_worker(state: AppState) {
    let worker_started_nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let worker_host = env::var("HOSTNAME").unwrap_or_else(|_| "qoin-instance".to_owned());
    let worker_pid = std::process::id();
    let worker_concurrency = env::var("QOIN_SCANNER_WORKER_CONCURRENCY")
        .ok().and_then(|value| value.parse::<usize>().ok()).unwrap_or(10).clamp(1, 32);
    tracing::info!(worker_concurrency, "starting independent owner-scoped scanner worker pool");
    let registry_ready = Arc::new(tokio::sync::Mutex::new(false));
    let task_supervisor = state.task_supervisor.clone();
    for worker_slot in 0..worker_concurrency {
        let state = state.clone();
        let registry_ready = registry_ready.clone();
        let worker_id = format!(
            "{}:{}:{}:{}",
            worker_host, worker_pid, worker_started_nonce, worker_slot,
        );
        let task_key = format!("scanner-worker:{worker_id}");
        let _started = task_supervisor.spawn(task_key, move |mut cancellation| async move {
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
            if *cancellation.borrow() {
                break;
            }
            let now_ms = chrono::Utc::now().timestamp_millis();
            let requested = match controls.find(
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
                let mut ready = registry_ready.lock().await;
                if !*ready {
                    let registry_payload = build_instrument_registry().await;
                    let (registered, skipped) = sync_registry_definitions(&state, &registry_payload).await;
                    tracing::info!(
                        registered,
                        skipped,
                        "scanner synchronized provider catalogue into canonical instrument registry"
                    );
                    *ready = true;
                }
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
                    "learning_window_data_quality": { "$gte": 0.8 },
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
                    || selected_account_ids.as_ref().is_none_or(|ids| ids.is_empty())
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
                let lease_filter = scanner_lease_claim_filter(&owner_uid, generation, &worker_id, now_ms);
                let lease_update = doc! { "$set": {
                    "lease_owner": &worker_id,
                    "lease_generation": generation,
                    "lease_expires_at_ms": now_ms + 30_000_i64,
                    "heartbeat_at_ms": now_ms,
                    "status": "scanning",
                    "last_cycle_at_ms": now_ms,
                    "scanner_worker": "leased",
                    "worker_instance": &worker_id,
                    "active_opportunities": 0_i64,
                    "live_scanner_enabled": true,
                    "live_trading_enabled": false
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
                let candidates = match signal_snapshots.find(doc! {
                    "decision": { "$in": ["BUY", "SELL"] },
                    "event_ts_ms": { "$gte": fresh_cutoff_ms, "$lte": now_ms + 5_000_i64 },
                    "data_quality": { "$gte": 0.8 },
                    "learning_window_data_quality": { "$gte": 0.8 },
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
                        scanner_edge_lifecycle_allows(candidate)
                            && scanner_instrument_matches_scope(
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
                // Persist Scanner's per-instrument learning-window decision. The
                // evidence is instrument-local; Backtest refuses to substitute a global
                // default when this fresh record is missing.
                let learning_windows = state.database.collection::<Document>("scanner_instrument_learning_windows");
                for candidate in &candidate_documents {
                    let native_symbol = candidate.get_str("native_symbol").unwrap_or_default()
                        .trim().to_ascii_uppercase();
                    let instrument_id = candidate.get_str("instrument_id").unwrap_or_default().trim();
                    if native_symbol.is_empty() || instrument_id.is_empty() { continue; }
                    let observations = candidate.get_i64("weight_observations")
                        .or_else(|_| candidate.get_i32("weight_observations").map(i64::from)).unwrap_or(0);
                    let quality = bson_number(candidate,"learning_window_data_quality").unwrap_or(f64::NAN);
                    if !quality.is_finite() || !(0.0..=1.0).contains(&quality) { continue; }
                    let learning_window_minutes = scanner_learning_window_minutes(observations, quality);
                    for provider in &selected_broker_ids {
                        let filter = doc! {
                            "owner_uid": &owner_uid,
                            "provider": provider,
                            "native_symbol": &native_symbol
                        };
                        let update = doc! { "$set": {
                            "owner_uid": &owner_uid,
                            "provider": provider,
                            "instrument_id": instrument_id,
                            "native_symbol": &native_symbol,
                            "learning_window_minutes": learning_window_minutes,
                            "learning_window_min_minutes": crate::learning_window::configured_bounds().0,
                            "learning_window_max_minutes": crate::learning_window::configured_bounds().1,
                            "evidence_cutoff_exclusive_ms": candidate.get_i64("event_ts_ms").unwrap_or(0),
                            "selection_event_id": candidate.get_str("event_id").unwrap_or_default(),
                            "evidence_observations": observations,
                            "evidence_data_quality": quality,
                            "scanner_generation": generation,
                            "source": "scanner",
                            "updated_at_ms": chrono::Utc::now().timestamp_millis()
                        }};
                        if let Err(error) = learning_windows.update_one(
                            filter, update,
                            Some(mongodb::options::UpdateOptions::builder().upsert(true).build())
                        ).await {
                            tracing::warn!(error=%error, owner_uid=%owner_uid, provider=%provider,
                                instrument=%native_symbol, "Scanner learning-window decision persistence failed");
                        }
                    }
                }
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
                let owner_accounts = match state.broker_accounts.find(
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
                let expected_live_accounts = selected_account_ids.as_ref().map(Vec::len).unwrap_or(0);
                if owner_account_documents.is_empty()
                    || (expected_live_accounts > 0 && owner_account_documents.len() != expected_live_accounts)
                {
                    let reason = "broker_disconnected: one or more selected broker accounts are no longer active, verified, healthy and trading-enabled";
                    let _ = controls.update_one(
                        doc! {
                            "owner_uid": &owner_uid,
                            "generation": generation,
                            "lease_owner": &worker_id,
                            "desired_state": "running"
                        },
                        doc! { "$set": {
                            "desired_state": "stopped",
                            "status": "error",
                            "last_error": reason,
                            "live_scanner_enabled": false,
                            "live_trading_enabled": false,
                            "execution_enabled": false,
                            "execution_mode": "disabled",
                            "lease_owner": mongodb::bson::Bson::Null,
                            "lease_expires_at_ms": 0_i64,
                            "active_opportunities": 0_i64,
                            "updated_at_ms": chrono::Utc::now().timestamp_millis()
                        }},
                        None,
                    ).await;
                    tracing::warn!(owner_uid=%owner_uid, generation,
                        "scanner stopped because a selected broker account disconnected; explicit restart required");
                    continue;
                }
                // Read-only market-data accounts are a separate purpose from accounts
                // authorized for live trading. Include them in discovery/quote ingestion,
                // while keeping the trading-only list for dispatch and opportunity checks.
                let market_data_filter=match scanner_market_data_account_filter(
                    &owner_uid,&selected_broker_ids,selected_account_ids.as_deref(),
                ) {
                    Ok(filter)=>filter,
                    Err(error)=>{
                        tracing::warn!(owner_uid=%owner_uid,error,"scanner market-data account selection rejected");
                        continue;
                    }
                };
                let market_data_cursor=match state.broker_accounts.find(
                    market_data_filter,Some(FindOptions::builder().limit(100).build()),
                ).await {
                    Ok(cursor)=>cursor,
                    Err(error)=>{
                        tracing::warn!(error=%error,owner_uid=%owner_uid,
                            "scanner could not load owner market-data accounts");
                        continue;
                    }
                };
                let market_data_account_documents:Vec<Document>=match market_data_cursor.try_collect().await {
                    Ok(documents)=>documents,
                    Err(error)=>{
                        tracing::warn!(error=%error,owner_uid=%owner_uid,
                            "scanner market-data account cursor failed");
                        continue;
                    }
                };
                // Scanner owns discovery, validation and quote coverage only.
                // Broker order dispatch is intentionally absent from this task;
                // the separately supervised Live worker is the only order authority.

                // Discover and refresh live quote coverage independently for each
                // selected owner/broker/account. Bound cross-account concurrency so a
                // slow provider cannot serialize every selected account, while still
                // respecting each adapter's own provider-side limits.
                let discovery_jobs = market_data_account_documents.iter().filter_map(|document| {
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
                let selected_accounts=market_data_account_documents.iter().filter_map(|document|{
                    let broker=document.get_str("broker_id").ok()?.trim().to_ascii_lowercase();
                    let account=document.get_str("account_id").ok()?.trim().to_owned();
                    if broker.is_empty()||account.is_empty(){None}else{Some((broker,account))}
                }).collect::<HashSet<_>>();
                let mut account_quote_instrument_ids=HashMap::<(String,String,String),String>::new();
                let account_quote_cursor=match account_quotes.find(doc!{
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
                        let discovered_cursor = match signal_snapshots.find(doc! {
                            "native_symbol": { "$in": &symbols },
                            "decision": { "$in": ["BUY", "SELL"] },
                            "event_ts_ms": { "$gte": fresh_cutoff_ms, "$lte": now_ms + 5_000_i64 },
                            "data_quality": { "$gte": 0.8 },
                            "learning_window_data_quality": { "$gte": 0.8 },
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
                                    if !scanner_edge_lifecycle_allows(&candidate) { continue; }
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
                                // Some providers use numeric symbol IDs or venue-specific epics; neither may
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
                                    "execution_enabled": false,
                                    "execution_mode": "scanner"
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
                                        "execution_enabled": false,
                                        "execution_mode": "scanner"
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
                                candidate.get_str("venue_id").unwrap_or_default(),
                                &native_symbol,
                                strategy_version,
                                decision,
                                candidate.get_i64("event_ts_ms").unwrap_or_default(),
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
                                &native_symbol, decision, candidate.get_i64("event_ts_ms").unwrap_or_default(),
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
                            // Qualification samples must include losing and
                            // neutral outcomes too. Keep the Live preflight's positive
                            // expected-edge gate separate from whether the measured
                            // transaction-cost inputs themselves are complete.
                            let outcome_sample_costs_verified = scanner_outcome_cost_inputs_verified(
                                commission_inputs_verified,slippage_inputs_verified,
                                spread_bps.to_string().parse::<f64>().unwrap_or(f64::NAN),
                                quote.observed_at_ms,commission_observed_at_ms,
                                historical_slippage.as_ref().map(|value|value.latest_evidence_ts_ms).unwrap_or_default(),
                                historical_slippage.as_ref().map(|value|value.evidence_ids.len()).unwrap_or_default(),
                                candidate.get_i64("event_ts_ms").unwrap_or_default(),
                            );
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

                            // Store a causal per-edge outcome sample only when this exact
                            // owner/provider/account supplied complete spread, commission and
                            // authoritative fill-slippage evidence. Missing costs never become zero.
                            let sample_window=match load_scanner_learning_window(
                                &state,&owner_uid,&broker_id,&candidate,generation,evidence_now_ms,
                            ).await {
                                Ok(value)=>value,
                                Err(error)=>{
                                    tracing::warn!(error=%error,owner_uid=%owner_uid,provider=%broker_id,
                                        instrument=%native_symbol,"persisted Scanner learning window is unavailable");
                                    None
                                }
                            };
                            if let Some(learning_window_minutes) = sample_window {
                                if outcome_sample_costs_verified {
                                    let spread_cost = spread_bps.to_string().parse::<f64>().unwrap_or(f64::NAN);
                                    let sample_result = persist_scanner_edge_trade_sample(
                                        &state,&owner_uid,&broker_id,&candidate,learning_window_minutes,
                                        spread_cost,commission_cost_bps,slippage_cost_bps,
                                        quote.observed_at_ms,commission_observed_at_ms,
                                        historical_slippage.as_ref().map(|value|value.latest_evidence_ts_ms).unwrap_or_default(),
                                        historical_slippage.as_ref().map(|value|value.evidence_ids.as_slice()).unwrap_or(&[]),
                                        &account_id,
                                    ).await;
                                    if let Err(error)=sample_result {
                                        tracing::debug!(error=%error,owner_uid=%owner_uid,provider=%broker_id,
                                            instrument=%native_symbol,"Scanner edge outcome sample remains pending");
                                    }
                                }
                                if let Some((edge_id,generation,_))=scanner_edge_identity(&candidate) {
                                    if let Err(error)=refresh_scanner_edge_outcome_validation(
                                        &state,&owner_uid,&broker_id,&canonical_instrument_id,
                                        candidate.get_str("venue_id").unwrap_or_default(),&native_symbol,
                                        &edge_id,generation,learning_window_minutes,
                                        chrono::Utc::now().timestamp_millis(),
                                    ).await {
                                        tracing::warn!(error=%error,owner_uid=%owner_uid,provider=%broker_id,
                                            instrument=%native_symbol,"Scanner edge outcome validation refresh failed");
                                    }
                                }
                            }
                        }
                    }

                    // Re-read qualification independently for every selected provider.
                    // A multi-provider Scanner must not let find_one attach an arbitrary
                    // broker's evidence or learning window to another provider's slot.
                    let Some((edge_id,generation,_))=scanner_edge_identity(&candidate) else { continue; };
                    let validations=state.database.collection::<Document>("owner_scanner_edge_outcome_validations");
                    let (minimum_trades,minimum_passes)=scanner_edge_outcome_policy();
                    let mut active_slot: Option<(String, Document, i64)> = None;
                    for provider in &selected_broker_ids {
                        let learning_window_minutes=match load_scanner_learning_window(
                            &state,&owner_uid,provider,&candidate,generation,chrono::Utc::now().timestamp_millis(),
                        ).await {
                            Ok(Some(value))=>value,
                            Ok(None)=>continue,
                            Err(error)=>{
                                tracing::warn!(error=%error,owner_uid=%owner_uid,provider=%provider,
                                    instrument=%canonical_instrument_id,
                                    "provider-specific Scanner learning-window recheck failed");
                                continue;
                            }
                        };
                        let (minimum_learning_window,maximum_learning_window)=crate::learning_window::configured_bounds();
                        if !(minimum_learning_window..=maximum_learning_window).contains(&learning_window_minutes) {
                            continue;
                        }
                        let validation=match validations.find_one(doc!{
                            "owner_uid":&owner_uid,
                            "provider":provider,
                            "instrument_id":candidate.get_str("instrument_id").unwrap_or_default(),
                            "edge_id":&edge_id,
                            "generation":generation,
                            "learning_window_minutes":learning_window_minutes,
                            "status":"qualified",
                            "out_of_sample":true,
                            "costs_included":true,
                            "simulated_trade_count":{"$gte":minimum_trades as i64},
                            "consecutive_passing_checks":{"$gte":minimum_passes as i64},
                            "net_expectancy_after_costs_bps":{"$gt":0.0}
                        },None).await {
                            Ok(value)=>value,
                            Err(error)=>{
                                tracing::warn!(error=%error,owner_uid=%owner_uid,provider=%provider,
                                    instrument=%canonical_instrument_id,
                                    "provider-scoped Scanner edge validation lookup failed");
                                continue;
                            }
                        };
                        let Some(validation)=validation else { continue; };
                        if !scanner_validation_matches_edge(
                            &validation,&owner_uid,provider,
                            candidate.get_str("instrument_id").unwrap_or_default(),
                            &edge_id,generation,learning_window_minutes,
                            minimum_trades,minimum_passes,
                        ) {
                            tracing::warn!(owner_uid=%owner_uid,provider=%provider,
                                instrument=%canonical_instrument_id,
                                "Scanner rejected mismatched provider edge validation identity");
                            continue;
                        }
                        let mut provider_candidate=candidate.clone();
                        if let Ok(mechanics)=provider_candidate.get_document_mut("adaptive_mechanics") {
                            if let Ok(edge)=mechanics.get_document_mut("edge_lifecycle") {
                                edge.insert("outcome_validation",validation.clone());
                            }
                        }
                        let edge_document=provider_candidate.get_document("adaptive_mechanics").ok()
                            .and_then(|mechanics|mechanics.get_document("edge_lifecycle").ok());
                        if edge_document.is_none_or(|edge|
                            !edge_outcome_qualification_allows(edge,minimum_trades,minimum_passes)) {
                            continue;
                        }
                        let watchlist_status=match upsert_scanner_watchlist_entry(
                            &state,&owner_uid,provider,&provider_candidate,&validation,
                            learning_window_minutes,chrono::Utc::now().timestamp_millis(),
                        ).await {
                            Ok(status)=>status,
                            Err(error)=>{
                                tracing::warn!(error=%error,owner_uid=%owner_uid,provider=%provider,
                                    instrument=%canonical_instrument_id,
                                    "qualified provider edge could not enter the Scanner watchlist");
                                continue;
                            }
                        };
                        if watchlist_status=="active" {
                            if active_slot.is_none() {
                                active_slot=Some((provider.to_string(),validation.clone(),learning_window_minutes));
                            }
                        }
                    }
                    let Some((broker_id,validation,learning_window_minutes))=active_slot else {
                        continue;
                    };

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
                    // Never attach another provider's cost evidence to this slot.
                    if owner_evidence.get_str("broker_id").is_ok_and(|id| !id.eq_ignore_ascii_case(&broker_id)) {
                        continue;
                    }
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
                    let adaptive_edge_eligible = candidate.get_document("adaptive_mechanics").ok()
                        .and_then(|mechanics| mechanics.get_bool("edge_execution_eligible").ok())
                        .unwrap_or(false);
                    let adaptive_edge_lifecycle = candidate.get_document("adaptive_mechanics").ok()
                        .and_then(|mechanics| mechanics.get_document("edge_lifecycle").ok())
                        .cloned();
                    let mut opportunity = doc! {
                        "owner_uid": &owner_uid,
                        "provider": &broker_id,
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
                        "scanner_watchlist_state": "active",
                        "scanner_watchlist_active": true,
                        "scanner_watchlist_id": scanner_watchlist_entry_id(&owner_uid,&broker_id,&instrument_id),
                        "scanner_edge_validation_id": validation.get_str("_id").unwrap_or_default(),
                        "scanner_learning_window_minutes": learning_window_minutes,
                        "scanner_net_expectancy_after_costs_bps": bson_number(&validation,"net_expectancy_after_costs_bps").unwrap_or_default(),
                        "scanner_simulated_trade_count": validation.get_i64("simulated_trade_count").unwrap_or_default(),
                        "scanner_consecutive_passing_checks": validation.get_i64("consecutive_passing_checks").unwrap_or_default(),
                        "validated_at_ms": promotion_now_ms,
                        "expires_at_ms": signal_ts_ms + 120_000_i64
                    };
                    if strategy_version == "adaptive-mechanics-v1" {
                        opportunity.insert("adaptive_mechanics", doc! {
                            "edge_execution_eligible": adaptive_edge_eligible,
                            "edge_lifecycle": adaptive_edge_lifecycle
                                .map(mongodb::bson::Bson::Document)
                                .unwrap_or(mongodb::bson::Bson::Null),
                        });
                    }
                    let opportunity_filter = doc! {
                        "owner_uid": &owner_uid,
                        "provider": &broker_id,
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
                    if candidate.get_object_id("source_signal_id").is_err() {
                        continue;
                    }
                    // Market-signal opportunities remain research-only. Live dispatch
                    // is sourced exclusively from current state-paced decision records.
                    // Do not rewrite the shared market snapshot with owner-specific
                    // validation state. A single owner's approval must not change
                    // the raw signal lifecycle seen by other scanner owners.
                }

                // Mature every due edge sample independently of whether the
                // instrument emitted another fresh signal in this scan cycle.
                let outcome_refresh_now_ms=chrono::Utc::now().timestamp_millis();
                if let Err(error)=refresh_due_scanner_edge_outcomes_for_owner(
                    &state,&owner_uid,&selected_broker_ids,outcome_refresh_now_ms,
                ).await {
                    tracing::warn!(error=%error,owner_uid=%owner_uid,
                        "Scanner due edge outcome refresh failed");
                }

                // Reconcile active/queued edge slots after this cycle. Removing an
                // edge only disables new entries; open positions remain under the
                // independent position-management supervisor.
                let watchlist_now_ms=chrono::Utc::now().timestamp_millis();
                if let Err(error)=reconcile_scanner_watchlist_edges(&state,&owner_uid,watchlist_now_ms).await {
                    tracing::warn!(error=%error,owner_uid=%owner_uid,
                        "Scanner five-slot watchlist reconciliation failed");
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
                        "execution_enabled": false,
                        "execution_mode": "scanner"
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
                        "execution_enabled": false,
                        "execution_mode": "scanner"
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
    fn scanner_learning_window_is_selected_per_instrument_evidence() {
        let sparse = crate::learning_window::select_minutes(30, 0.85, 5, 15);
        let medium = crate::learning_window::select_minutes(80, 0.92, 5, 15);
        let strong = crate::learning_window::select_minutes(150, 0.97, 5, 15);
        assert!(sparse > medium && medium > strong);
        assert_eq!(crate::learning_window::select_minutes(0, 0.0, 5, 15), 15);
        assert_eq!(crate::learning_window::select_minutes(150, f64::NAN, 5, 15), 15);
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


#[cfg(test)]
mod scanner_live_dispatch_gate_tests {
    use super::*;

    #[test]
    fn outcome_qualification_requires_positive_after_costs_oos_expectancy_and_minimum_samples() {
        let qualified = doc! {
            "status":"qualified",
            "out_of_sample":true,
            "costs_included":true,
            "net_expectancy_after_costs_bps":0.25_f64,
            "simulated_trade_count":30_i64,
            "consecutive_passing_checks":3_i64
        };
        assert!(edge_outcome_qualification_allows(&doc!{"outcome_validation":qualified.clone()},30,3));
        for field in ["out_of_sample", "costs_included"] {
            let mut invalid=qualified.clone();
            invalid.insert(field,false);
            assert!(!edge_outcome_qualification_allows(&doc!{"outcome_validation":invalid},30,3));
        }
        let mut negative=qualified.clone();
        negative.insert("net_expectancy_after_costs_bps",-0.01_f64);
        assert!(!edge_outcome_qualification_allows(&doc!{"outcome_validation":negative},30,3));
        let mut too_few=qualified.clone();
        too_few.insert("simulated_trade_count",29_i64);
        assert!(!edge_outcome_qualification_allows(&doc!{"outcome_validation":too_few},30,3));
        let mut too_few_passes=qualified.clone();
        too_few_passes.insert("consecutive_passing_checks",2_i64);
        assert!(!edge_outcome_qualification_allows(&doc!{"outcome_validation":too_few_passes},30,3));
        assert!(!edge_outcome_qualification_allows(&doc!{"outcome_validation":{"status":"qualified"}},30,3));
    }

    #[test]
    fn restarted_worker_can_reclaim_only_an_expired_owner_generation() {
        let now = 1_800_000_000_000_i64;
        let filter = scanner_lease_claim_filter("owner-7", 12, "worker-new", now);
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-7");
        assert_eq!(filter.get_i64("generation").unwrap(), 12);
        assert_eq!(filter.get_str("desired_state").unwrap(), "running");
        assert!(!filter.get_bool("execution_enabled").unwrap());
        assert_eq!(filter.get_str("execution_mode").unwrap(), "scanner");
        let alternatives = filter.get_array("$or").unwrap();
        assert_eq!(alternatives.len(), 2);
        assert_eq!(alternatives[0].as_document().unwrap()
            .get_document("lease_expires_at_ms").unwrap().get_i64("$lte").unwrap(), now);
        assert_eq!(alternatives[1].as_document().unwrap()
            .get_str("lease_owner").unwrap(), "worker-new");
        assert!(filter.get_i64("lease_generation").is_err());
    }

    #[test]
    fn all_owner_scanners_append_attempts_to_the_same_decision_record() {
        let filter = scanner_decision_record_filter("decision-42");
        assert_eq!(filter.get_str("decision_id").unwrap(), "decision-42");
        assert!(filter.get_str("owner_uid").is_err());
    }

    #[test]
    fn worker_blocks_when_any_kill_switch_is_engaged() {
        assert!(scanner_kill_switch_block_reason(true, true, true).is_some());
        assert!(scanner_kill_switch_block_reason(false, false, true).is_some());
        assert!(scanner_kill_switch_block_reason(false, true, false).is_some());
        assert_eq!(scanner_kill_switch_block_reason(false, true, true), None);
    }

    #[test]
    fn wait_never_opens_and_close_is_a_supported_reduce_only_intent() {
        assert!(!scanner_decision_is_supported("WAIT"));
        assert!(!scanner_decision_is_supported("wait"));
        assert!(scanner_decision_is_supported("BUY"));
        assert!(scanner_decision_is_supported("SELL"));
        assert!(scanner_decision_is_supported("CLOSE"));
    }

    #[test]
    fn scanner_scope_only_includes_verified_healthy_live_accounts() {
        let filter = scanner_account_filter(
            "owner-1", &["binance_usdm".to_owned()], None,
        ).unwrap();
        assert_eq!(filter.get_str("account_type"), Ok("live"));
        assert_eq!(filter.get_str("status"), Ok("active"));
        assert_eq!(filter.get_bool("account_verified"), Ok(true));
        assert_eq!(filter.get_bool("provider_account_healthy"), Ok(true));
        assert_eq!(filter.get_bool("trading_enabled"), Ok(true));
        assert!(filter.get_array("$or").is_err());
    }

    #[test]
    fn adaptive_mechanics_signals_require_current_persisted_edge_lifecycle() {
        assert!(scanner_edge_lifecycle_allows(&doc! {
            "strategy_version": "legacy-strategy",
            "decision": "BUY"
        }));
        assert!(!scanner_edge_lifecycle_allows(&doc! {
            "strategy_version": "adaptive-mechanics-v1",
            "decision": "BUY"
        }));
        assert!(!scanner_edge_lifecycle_allows(&doc! {
            "strategy_version": "adaptive-mechanics-v1",
            "adaptive_mechanics": { "edge_execution_eligible": false }
        }));
        assert!(!scanner_edge_lifecycle_allows(&doc! {
            "strategy_version": "adaptive-mechanics-v1",
            "adaptive_mechanics": { "edge_execution_eligible": true }
        }));
        let eligible_edge = doc! {
            "strategy_version": "adaptive-mechanics-v1",
            "decision": "BUY",
            "adaptive_mechanics": {
                "edge_execution_eligible": true,
                "edge_lifecycle": {
                    "edge_id": "edge-1",
                    "generation": 1_i64,
                    "direction": "buy",
                    "lifecycle_status": "DECISION_ELIGIBLE",
                    "decision_eligible_at_ms": 10_000_i64,
                    "outcome_validation": {
                        "status":"qualified",
                        "out_of_sample":true,
                        "costs_included":true,
                        "net_expectancy_after_costs_bps":0.25_f64,
                        "simulated_trade_count":30_i64,
                        "consecutive_passing_checks":3_i64
                    },
                    "expired_at_ms": mongodb::bson::Bson::Null,
                    "invalidated_at_ms": mongodb::bson::Bson::Null,
                }
            }
        };
        assert!(scanner_edge_lifecycle_allows(&eligible_edge));
        let lifecycle_only = doc! {
            "strategy_version":"adaptive-mechanics-v1",
            "decision":"BUY",
            "adaptive_mechanics":{
                "edge_execution_eligible":true,
                "edge_lifecycle":{
                    "edge_id":"edge-no-outcome","generation":1_i64,
                    "direction":"BUY","lifecycle_status":"DECISION_ELIGIBLE",
                    "decision_eligible_at_ms":10_000_i64
                }
            }
        };
        assert!(scanner_edge_lifecycle_allows(&lifecycle_only));
        assert!(!edge_outcome_qualification_allows(
            lifecycle_only.get_document("adaptive_mechanics").unwrap()
                .get_document("edge_lifecycle").unwrap(),30,3
        ));
        assert!(edge_outcome_qualification_allows(
            eligible_edge.get_document("adaptive_mechanics").unwrap()
                .get_document("edge_lifecycle").unwrap(),30,3
        ));
        let mut expired = eligible_edge.clone();
        expired.get_document_mut("adaptive_mechanics").unwrap()
            .get_document_mut("edge_lifecycle").unwrap()
            .insert("expired_at_ms", 11_000_i64);
        assert!(!scanner_edge_lifecycle_allows(&expired));
    }

    #[test]
    fn scanner_edge_qualification_counts_only_new_checks_and_resets_on_failure() {
        // Replaying the same latest sample must not manufacture another pass.
        assert_eq!(next_scanner_edge_consecutive_passes(2,false,true,true),2);
        // The 30-trade baseline must be reached before a check can pass.
        assert_eq!(next_scanner_edge_consecutive_passes(0,true,false,true),0);
        assert_eq!(next_scanner_edge_consecutive_passes(0,true,true,true),1);
        assert_eq!(next_scanner_edge_consecutive_passes(1,true,true,true),2);
        assert_eq!(next_scanner_edge_consecutive_passes(2,true,true,true),3);
        // A newly matured losing/negative-expectancy check breaks the streak.
        assert_eq!(next_scanner_edge_consecutive_passes(3,true,true,false),0);
        assert_eq!(next_scanner_edge_consecutive_passes(3,true,false,false),0);
    }

    #[test]
    fn live_opening_orders_require_owner_provider_instrument_and_native_symbol_watchlist_match() {
        let filter=scanner_live_watchlist_entry_filter("owner","alpaca","stocks:ABC","ABC",10_000);
        assert_eq!(filter.get_str("owner_uid").unwrap(),"owner");
        assert_eq!(filter.get_str("provider").unwrap(),"alpaca");
        assert_eq!(filter.get_str("status").unwrap(),"active");
        assert!(filter.get_bool("new_entries_allowed").unwrap());
        assert_eq!(filter.get_document("edge_valid_until_ms").unwrap().get_i64("$gt").unwrap(),10_000);
        assert_eq!(filter.get_document("simulated_trade_count").unwrap().get_i64("$gte").unwrap(),30);
        let alternatives=filter.get_array("$or").unwrap();
        assert_eq!(alternatives.len(),2);
        assert_eq!(alternatives[0].as_document().unwrap().get_str("instrument_id").unwrap(),"stocks:ABC");
        let native=alternatives[1].as_document().unwrap().get_document("native_symbol").unwrap();
        assert_eq!(native.get_str("$options").unwrap(),"i");
        assert_eq!(native.get_str("$regex").unwrap(),"^ABC$");
    }

    #[test]
    fn scanner_edge_policy_configuration_cannot_lower_product_minimums() {
        assert_eq!(bounded_scanner_edge_outcome_policy(1,1),(30,3));
        assert_eq!(bounded_scanner_edge_outcome_policy(29,2),(30,3));
        assert_eq!(bounded_scanner_edge_outcome_policy(45,4),(45,4));
        assert_eq!(bounded_scanner_edge_outcome_policy(50_000,500),(10_000,100));
    }

    #[test]
    fn scanner_watchlist_identity_is_isolated_by_owner_provider_and_instrument() {
        let alpaca=scanner_watchlist_entry_id("owner","alpaca","ABC");
        assert_eq!(alpaca,scanner_watchlist_entry_id("owner","alpaca","ABC"));
        assert_ne!(alpaca,scanner_watchlist_entry_id("owner","binance_usdm","ABC"));
        assert_ne!(alpaca,scanner_watchlist_entry_id("other","alpaca","ABC"));
        assert_ne!(alpaca,scanner_watchlist_entry_id("owner","alpaca","XYZ"));
    }

    #[test]
    fn scanner_watchlist_never_exceeds_five_active_instruments_and_rechecks_queued_edges() {
        assert_eq!(SCANNER_WATCHLIST_ACTIVE_LIMIT,5);
        assert_eq!(scanner_watchlist_slot_status("new",false,0),"active");
        assert_eq!(scanner_watchlist_slot_status("active",true,5),"active");
        assert_eq!(scanner_watchlist_slot_status("queued",true,4),"active");
        assert_eq!(scanner_watchlist_slot_status("new",false,5),"queued");
        assert_eq!(scanner_watchlist_slot_status("removed",false,5),"queued");
    }

    #[test]
    fn scanner_outcome_horizon_starts_at_the_simulated_entry_not_the_signal_time() {
        let decision_ts=1_000_000_i64;
        let entry_ts=decision_ts+4_000;
        let horizon=15_i64*60_000;
        assert_eq!(entry_ts.saturating_add(horizon),1_904_000);
        assert!(entry_ts.saturating_add(horizon)>decision_ts.saturating_add(horizon));
    }

    #[test]
    fn scanner_edge_outcome_ingestion_is_idempotent_and_passes_reset_after_a_failed_check() {
        let first=scanner_edge_sample_id("owner","alpaca","stocks:ABC","edge-1",1,15,"event-1");
        let duplicate=scanner_edge_sample_id("owner","alpaca","stocks:ABC","edge-1",1,15,"event-1");
        assert_eq!(first,duplicate);
        assert_eq!(next_scanner_edge_consecutive_passes(0,true,true,true),1);
        assert_eq!(next_scanner_edge_consecutive_passes(1,true,true,true),2);
        assert_eq!(next_scanner_edge_consecutive_passes(2,true,true,false),0);
        assert_eq!(next_scanner_edge_consecutive_passes(2,false,true,true),2);
    }

    #[test]
    fn outcome_sample_cost_gate_is_independent_of_positive_expected_edge_and_requires_all_cost_sources() {
        assert!(scanner_outcome_cost_inputs_verified(true,true,1.5,100_003,100_004,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(false,true,1.5,100_003,100_004,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,false,1.5,100_003,100_004,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,f64::NAN,100_003,100_004,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,1.5,0,100_004,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,1.5,100_003,0,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,1.5,100_003,100_004,0,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,1.5,100_003,100_004,100_000,0,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,1.5,106_000,100_004,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,1.5,100_003,106_000,100_000,30,100_000));
        assert!(!scanner_outcome_cost_inputs_verified(true,true,1.5,100_003,100_004,100_001,30,100_000));
    }

    #[test]
    fn scanner_edge_outcome_returns_are_directional_and_costs_are_deducted() {
        assert_eq!(scanner_signed_gross_return_bps("BUY",100.0,101.0),Some(100.0));
        assert_eq!(scanner_signed_gross_return_bps("SELL",100.0,99.0),Some(100.0));
        assert_eq!(scanner_signed_gross_return_bps("SELL",100.0,101.0),Some(-100.0));
        assert_eq!(scanner_signed_gross_return_bps("BUY",100.0,99.0),Some(-100.0));
        let net= scanner_signed_gross_return_bps("BUY",100.0,101.0).unwrap()
            - 1.5 - 2.0 - 0.5;
        assert!((net-96.0).abs()<1e-9);
        assert!(scanner_signed_gross_return_bps("BUY",0.0,101.0).is_none());
        assert!(scanner_signed_gross_return_bps("WAIT",100.0,101.0).is_none());
    }

    #[test]
    fn scanner_edge_consecutive_checks_advance_only_when_completed_sample_count_grows() {
        assert_eq!(next_scanner_edge_consecutive_passes(0,true,true,true),1);
        assert_eq!(next_scanner_edge_consecutive_passes(2,false,true,true),2);
        assert_eq!(next_scanner_edge_consecutive_passes(2,false,false,true),0);
        assert_eq!(next_scanner_edge_consecutive_passes(2,false,true,false),0);
        assert_eq!(next_scanner_edge_consecutive_passes(2,true,true,true),3);
        assert_eq!(next_scanner_edge_consecutive_passes(2,true,true,false),0);
        assert_eq!(next_scanner_edge_consecutive_passes(2,true,false,false),0);
    }

    #[test]
    fn scanner_edge_expectancy_uses_a_conservative_lower_confidence_bound() {
        let positive=vec![8.0_f64;30];
        let (mean,lower)=scanner_edge_net_expectancy_lower_bound(&positive).unwrap();
        assert_eq!(mean,8.0);
        assert_eq!(lower,8.0);
        let negative=vec![-1.0_f64;30];
        assert!(scanner_edge_net_expectancy_lower_bound(&negative).unwrap().1<0.0);
        assert!(scanner_edge_net_expectancy_lower_bound(&[1.0]).is_none());
        assert!(scanner_edge_net_expectancy_lower_bound(&[1.0,f64::NAN]).is_none());
    }

    #[test]
    fn five_slot_watchlist_queues_new_edges_and_preserves_existing_slots() {
        assert_eq!(scanner_watchlist_slot_status("new",false,0),"active");
        assert_eq!(scanner_watchlist_slot_status("new",false,4),"active");
        assert_eq!(scanner_watchlist_slot_status("new",false,5),"queued");
        assert_eq!(scanner_watchlist_slot_status("queued",true,5),"queued");
        assert_eq!(scanner_watchlist_slot_status("active",true,5),"active");
        // Replacing an edge for the same instrument reuses its existing slot.
        assert_eq!(scanner_watchlist_slot_status("active",false,4),"active");
        assert_eq!(scanner_watchlist_slot_status("active",false,5),"queued");
        assert_eq!(SCANNER_WATCHLIST_ACTIVE_LIMIT,5);
    }

    #[test]
    fn watchlist_rechecks_latest_engine_edge_identity_and_freshness_before_activation() {
        let entry=doc!{"edge_id":"edge-1","generation":2_i64,"direction":"BUY"};
        let signal=doc!{
            "event_ts_ms":1_000_000_i64,"decision":"BUY",
            "adaptive_mechanics":{"edge_execution_eligible":true,"edge_lifecycle":{
                "edge_id":"edge-1","generation":2_i64,"direction":"BUY","lifecycle_status":"DECISION_ELIGIBLE",
                "expired_at_ms":mongodb::bson::Bson::Null,"invalidated_at_ms":mongodb::bson::Bson::Null
            }}
        };
        assert!(scanner_watchlist_signal_matches(&entry,&signal,1_000_000));
        assert!(!scanner_watchlist_signal_matches(&entry,&signal,1_200_001));
        let wrong_generation=doc!{
            "event_ts_ms":1_000_000_i64,"decision":"BUY",
            "adaptive_mechanics":{"edge_execution_eligible":true,"edge_lifecycle":{
                "edge_id":"edge-1","generation":3_i64,"direction":"BUY","lifecycle_status":"DECISION_ELIGIBLE"
            }}
        };
        assert!(!scanner_watchlist_signal_matches(&entry,&wrong_generation,1_000_000));
        let wrong_direction=doc!{
            "event_ts_ms":1_000_000_i64,"decision":"SELL",
            "adaptive_mechanics":{"edge_execution_eligible":true,"edge_lifecycle":{
                "edge_id":"edge-1","generation":2_i64,"direction":"SELL","lifecycle_status":"DECISION_ELIGIBLE"
            }}
        };
        assert!(!scanner_watchlist_signal_matches(&entry,&wrong_direction,1_000_000));
        let ineligible=doc!{
            "event_ts_ms":1_000_000_i64,"decision":"BUY",
            "adaptive_mechanics":{"edge_execution_eligible":false,"edge_lifecycle":{
                "edge_id":"edge-1","generation":2_i64,"direction":"BUY","lifecycle_status":"DECISION_ELIGIBLE"
            }}
        };
        assert!(!scanner_watchlist_signal_matches(&entry,&ineligible,1_000_000));
    }

    #[test]
    fn scanner_cost_evidence_provenance_keeps_account_and_all_three_source_timestamps() {
        let evidence=doc!{
            "account_id":"account-1",
            "spread_cost_bps":1.2_f64,
            "commission_cost_bps":0.8_f64,
            "slippage_cost_bps":0.4_f64,
            "quote_observed_at_ms":10_000_i64,
            "commission_observed_at_ms":10_100_i64,
            "slippage_evidence_latest_ts_ms":9_900_i64,
            "slippage_evidence_ids":["fill-1","fill-2"]
        };
        assert_eq!(evidence.get_str("account_id").unwrap(),"account-1");
        assert_eq!(evidence.get_i64("quote_observed_at_ms").unwrap(),10_000);
        assert_eq!(evidence.get_i64("commission_observed_at_ms").unwrap(),10_100);
        assert_eq!(evidence.get_i64("slippage_evidence_latest_ts_ms").unwrap(),9_900);
        assert_eq!(evidence.get_array("slippage_evidence_ids").unwrap().len(),2);
    }

    #[test]
    fn scanner_edge_validation_isolated_by_provider_instrument_edge_and_window() {
        let validation=doc!{
            "owner_uid":"owner-a","provider":"alpaca","instrument_id":"stocks:ABC",
            "edge_id":"edge-a","generation":2_i64,"learning_window_minutes":15_i64,
            "status":"qualified","out_of_sample":true,"costs_included":true,
            "net_expectancy_after_costs_bps":0.25_f64,
            "simulated_trade_count":30_i64,"consecutive_passing_checks":3_i64
        };
        assert!(scanner_validation_matches_edge(
            &validation,"owner-a","alpaca","stocks:ABC","edge-a",2,15,30,3
        ));
        assert!(!scanner_validation_matches_edge(
            &validation,"owner-a","exness","stocks:ABC","edge-a",2,15,30,3
        ));
        assert!(!scanner_validation_matches_edge(
            &validation,"owner-a","alpaca","forex:ABC","edge-a",2,15,30,3
        ));
        assert!(!scanner_validation_matches_edge(
            &validation,"owner-a","alpaca","stocks:ABC","edge-b",2,15,30,3
        ));
        assert!(!scanner_validation_matches_edge(
            &validation,"owner-a","alpaca","stocks:ABC","edge-a",2,30,30,3
        ));
        assert!(!scanner_validation_matches_edge(
            &validation,"owner-a","alpaca","stocks:ABC","edge-a",2,15,31,3
        ));
        assert!(!scanner_validation_matches_edge(
            &validation,"owner-a","alpaca","stocks:ABC","edge-a",2,15,30,4
        ));
    }

    #[test]
    fn scanner_edge_sample_identity_is_scoped_to_owner_provider_edge_and_learning_window() {
        let base=scanner_edge_sample_id("owner","alpaca","stocks:ABC","edge-1",2,15,"event-1");
        assert_eq!(base,scanner_edge_sample_id("owner","alpaca","stocks:ABC","edge-1",2,15,"event-1"));
        assert_ne!(base,scanner_edge_sample_id("owner-2","alpaca","stocks:ABC","edge-1",2,15,"event-1"));
        assert_ne!(base,scanner_edge_sample_id("owner","exness","stocks:ABC","edge-1",2,15,"event-1"));
        assert_ne!(base,scanner_edge_sample_id("owner","alpaca","stocks:ABC","edge-2",2,15,"event-1"));
        assert_ne!(base,scanner_edge_sample_id("owner","alpaca","stocks:ABC","edge-1",2,30,"event-1"));
    }

    #[test]
    fn scanner_edge_learning_window_uses_the_persisted_scanner_selection_policy() {
        let sparse = crate::learning_window::select_minutes(30, 0.85, 5, 45);
        let strong = crate::learning_window::select_minutes(150, 0.97, 5, 45);
        assert!(sparse > strong);
        assert!((5..=45).contains(&sparse));
        assert!((5..=45).contains(&strong));
        assert_eq!(scanner_edge_learning_window_minutes(&doc!{"weight_observations":80_i64,"learning_window_data_quality":1.2}),None);
    }

    #[test]
    fn broker_connection_failures_stop_live_and_scanner_but_transient_market_rejections_do_not() {
        assert!(broker_disconnect_failure(401, "unauthorized"));
        assert!(broker_disconnect_failure(403, "broker disconnected"));
        assert!(broker_disconnect_failure(200, "connection lost"));
        assert!(!broker_disconnect_failure(429, "rate limit exceeded"));
        assert!(!broker_disconnect_failure(422, "invalid order quantity"));
    }

    #[test]
    fn providers_without_live_readiness_are_skipped() {
        assert!(!scanner_provider_is_live_ready(false));
        assert!(scanner_provider_is_live_ready(true));
    }
}
