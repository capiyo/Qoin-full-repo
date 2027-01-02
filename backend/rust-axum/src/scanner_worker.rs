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

/// Resolve the exact account/instrument worker's durable adaptive timing contract.
/// Entry requires the worker lease, a fresh provider activity watermark, matured
/// direction-specific outcomes, verified costs and verified protective-stop sizing.
async fn scanner_archive_timing_contract(
    database: &mongodb::Database,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    worker_instrument: &str,
    edge: Option<&Document>,
    stop_sizing_verified: bool,
    now_ms: i64,
) -> Document {
    let pending = |reason: &str| doc! {
        "entry_timing_state": "pending_adaptive_worker_evidence",
        "exit_timing_state": "pending_adaptive_worker_evidence",
        "live_timing_eligible": false,
        "timing_contract_reason": reason,
        "timing_contract_observed_at_ms": now_ms,
    };
    let Some(edge) = edge else { return pending("adaptive_edge_lifecycle_missing"); };
    let edge_id = edge.get_str("edge_id").unwrap_or_default();
    let pattern_key = edge.get_str("relationship_fingerprint").unwrap_or_default();
    let model_version = edge.get_str("model_version").unwrap_or_default();
    let direction = match edge.get_str("direction").unwrap_or_default().to_ascii_uppercase().as_str() {
        "BUY" => 1_i8,
        "SELL" => -1_i8,
        _ => return pending("adaptive_edge_direction_invalid"),
    };
    if edge_id.trim().is_empty() || pattern_key.trim().is_empty() || model_version.trim().is_empty() {
        return pending("adaptive_edge_timing_identity_incomplete");
    }
    let identity = doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "instrument_id": worker_instrument,
    };
    let leases = database.collection::<Document>("instrument_worker_leases");
    let lease = match leases.find_one(doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "instrument_id": worker_instrument,
        "session_active": true,
        "session_paused": false,
        "lease_expires_at_ms": { "$gt": now_ms },
        "heartbeat_at_ms": { "$gt": now_ms.saturating_sub(60_000_i64), "$lte": now_ms },
    }, None).await {
        Ok(Some(value)) => value,
        Ok(None) => return pending("exact_instrument_worker_lease_not_current"),
        Err(_) => return pending("instrument_worker_lease_lookup_failed"),
    };
    let checkpoints = database.collection::<Document>("instrument_worker_checkpoints");
    let checkpoint = match checkpoints.find_one(identity, None).await {
        Ok(Some(value)) => value,
        Ok(None) => return pending("exact_instrument_worker_checkpoint_missing"),
        Err(_) => return pending("instrument_worker_checkpoint_lookup_failed"),
    };
    if checkpoint.get_i64("fencing_generation").unwrap_or_default()
        != lease.get_i64("fencing_generation").unwrap_or_default()
        || checkpoint.get_str("lease_owner").unwrap_or_default()
            != lease.get_str("lease_owner").unwrap_or_default()
    {
        return pending("instrument_worker_checkpoint_fence_mismatch");
    }
    let state_document = match checkpoint.get_document("state") {
        Ok(value) => value.clone(),
        Err(_) => return pending("instrument_worker_checkpoint_state_missing"),
    };
    let worker_state = match mongodb::bson::from_document::<crate::instrument_workers::InstrumentWorkerState>(state_document) {
        Ok(value) if value.schema_version == 5 => value,
        _ => return pending("instrument_worker_checkpoint_invalid"),
    };
    let Some(timing) = worker_state.adaptive_timing.as_ref() else {
        return pending("adaptive_timing_worker_not_initialized");
    };
    let max_age_ms = 120_000_i64;
    let entry_eligible = timing.entry_eligible_for_pattern(
        pattern_key, model_version, edge_id, direction, now_ms, max_age_ms,
        stop_sizing_verified, &worker_state.timing_config,
    );
    let exit_required = timing.should_exit_for_pattern(
        pattern_key, model_version, edge_id, direction, now_ms, max_age_ms,
        &worker_state.timing_config,
    );
    let Some(outcome) = timing.outcomes.iter().rev().find(|outcome|
        outcome.pattern_key == pattern_key
            && outcome.model_version == model_version
            && outcome.edge_id == edge_id
            && outcome.direction == direction
    ) else {
        return pending("no_matured_outcome_for_exact_edge_direction");
    };
    if outcome.label_due_at_ms <= 0 || outcome.label_due_at_ms > now_ms {
        return pending("edge_timing_outcome_not_yet_mature");
    }
    if !outcome.transaction_cost_verified {
        return pending("edge_timing_transaction_costs_unverified");
    }
    let eligible = entry_eligible && !exit_required;
    doc! {
        "entry_timing_state": if eligible { "eligible" } else { "not_eligible" },
        "exit_timing_state": if exit_required { "exit_required" } else { "armed" },
        "live_timing_eligible": eligible,
        "timing_contract_reason": if eligible {
            "exact_worker_matured_edge_entry_and_exit_contract_confirmed"
        } else if exit_required {
            "edge_timing_model_requires_risk_reduction"
        } else {
            "exact_worker_entry_threshold_not_satisfied"
        },
        "timing_contract_observed_at_ms": now_ms,
        "timing_worker_revision": i64::try_from(worker_state.revision).unwrap_or(i64::MAX),
        "timing_worker_heartbeat_at_ms": worker_state.heartbeat_at_ms,
        "timing_last_bar_closed_at_ms": timing.last_bar_closed_at_ms,
        "timing_outcome_prediction_id": &outcome.prediction_id,
        "timing_outcome_available_at_ms": outcome.label_due_at_ms,
        "timing_edge_id": edge_id,
        "timing_pattern_key": pattern_key,
        "timing_model_version": model_version,
        "timing_direction": direction as i32,
        "timing_net_edge_bps": outcome.net_edge_bps,
        "timing_expected_move_bps": outcome.expected_move_bps,
        "timing_transaction_cost_bps": outcome.transaction_cost_bps,
        "timing_transaction_cost_verified": outcome.transaction_cost_verified,
    }
}

fn scanner_account_filter(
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
    let eligibility=doc!{"$or":[
        {"market_data_verified":true,"status":{"$in":["active","pending_verification"]}},
        {"status":"active","account_verified":true,"provider_account_healthy":true}
    ]};
    let mut clauses=vec![eligibility];
    if let Some(keys)=selected_account_keys {
        if keys.is_empty(){return Err("selected account list cannot be empty");}
        let mut unique=std::collections::HashSet::new();
        let mut selected_accounts=Vec::with_capacity(keys.len());
        for key in keys {
            let (broker_id,account_id)=key.split_once(':')
                .ok_or("selected account key must be broker_id:account_id")?;
            if broker_id.is_empty()||account_id.is_empty()
                ||!selected_broker_ids.iter().any(|selected|selected.eq_ignore_ascii_case(broker_id))
                ||!unique.insert(key) {
                return Err("selected account key is invalid, duplicated, or belongs to an unselected broker");
            }
            selected_accounts.push(doc!{"broker_id":broker_id.to_ascii_lowercase(),"account_id":account_id});
        }
        clauses.push(doc!{"$or":selected_accounts});
    }
    Ok(doc!{
        "owner_uid":owner_uid,
        "broker_id":{"$in":selected_broker_ids.to_vec()},
        "$and":clauses
    })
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
        assert!(!filter.contains_key("account_type"));
        assert!(!filter.contains_key("trading_enabled"));
        let clauses=filter.get_array("$and").unwrap();
        let eligibility=clauses[0].as_document().unwrap().get_array("$or").unwrap();
        assert_eq!(eligibility.len(),2);
    }

    #[test]
    fn market_data_filter_preserves_exact_broker_subaccount_selection() {
        let brokers=vec!["broker-a".to_owned(),"broker-b".to_owned()];
        let keys=vec!["broker-b:read-only-7".to_owned()];
        let filter=super::scanner_market_data_account_filter("owner-a",&brokers,Some(&keys)).unwrap();
        let clauses=filter.get_array("$and").unwrap();
        assert_eq!(clauses.len(),2);
        let selected=clauses[1].as_document().unwrap().get_array("$or").unwrap();
        assert_eq!(selected.len(),1);
        let pair=selected[0].as_document().unwrap();
        assert_eq!(pair.get_str("broker_id").unwrap(),"broker-b");
        assert_eq!(pair.get_str("account_id").unwrap(),"read-only-7");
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
fn normalized_commission_cost_bps(
    commission: &crate::broker_contract::BrokerCommissionSchedule,
    account_currency: &str,
    quantity_unit: crate::broker_contract::QuantityUnit,
    quantity: Decimal,
    notional: Decimal,
) -> Result<Decimal, String> {
    if commission.amount < Decimal::ZERO || notional <= Decimal::ZERO {
        return Err("broker_commission_amount_or_order_notional_is_invalid".into());
    }
    match commission.commission_type.as_str() {
        "per_lot_per_side"
            if commission.currency.eq_ignore_ascii_case(account_currency)
                && quantity_unit == crate::broker_contract::QuantityUnit::Lots =>
        {
            commission.amount.checked_mul(quantity)
                .and_then(|value| value.checked_mul(Decimal::from(2)))
                .and_then(|value| value.checked_mul(Decimal::from(10_000)))
                .and_then(|value| value.checked_div(notional))
                .ok_or_else(|| "round_trip_commission_calculation_failed".to_owned())
        }
        "round_trip_taker_bps" if commission.currency.eq_ignore_ascii_case("bps") => {
            // Provider already normalized both market-order legs to basis points.
            Ok(commission.amount)
        }
        _ => Err("broker_commission_terms_not_supported_for_exact_account_currency_order_cost".into()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn verify_scanner_order_risk(
    adapter: &dyn crate::broker_contract::BrokerAdapter,
    owner_uid: &str,
    account: &crate::broker_contract::BrokerAccountSnapshot,
    instrument: &crate::broker_contract::InstrumentSpec,
    quote: &crate::broker_contract::BrokerQuote,
    side: crate::broker_contract::OrderSide,
    adverse_excursion_bps: f64,
    commission: &crate::broker_contract::BrokerCommissionSchedule,
    now_ms: i64,
    policy: &crate::broker_contract::PortfolioRiskPolicy,
) -> Result<ScannerOrderRiskEvidence, String> {
    use crate::broker_contract::{
        validate_portfolio_order, NormalizedOrder, OrderSide, OrderType, RiskCheckInput,
    };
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
    let commission_cost_bps = normalized_commission_cost_bps(
        commission, &account.account_currency, instrument.quantity_unit, quantity, notional,
    )?;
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

/// Scanner leases authorize discovery only; this explicit owner session gate
/// is required before any state-paced decision can enter broker dispatch.
fn live_session_authorized(control: Option<&Document>) -> bool {
    control.is_some_and(|document| {
        document.get_str("desired_state").ok() == Some("running")
            && document.get_bool("execution_enabled").unwrap_or(false)
            && document.get_str("execution_mode").ok() == Some("live")
            && document.get_str("live_session_state").ok() == Some("active")
    })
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
    let account_decisions = state.database.collection::<Document>("account_live_mechanics_decisions");
    let account_decision_identity = decision_id.ends_with("|window") || decision_id.ends_with("|tick");
    let account_decision_record = if account_decision_identity {
        match account_decisions.find_one(doc! {
            "_id": decision_id,
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
        }, Some(FindOneOptions::builder().projection(doc! {"instrument_id":1}).build())).await {
            Ok(record) => record,
            Err(error) => {
                tracing::error!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
                    broker_id=%broker_id, account_id=%account_id,
                    "account Mechanics decision identity lookup failed while recording execution");
                None
            }
        }
    } else {
        None
    };
    let instrument_id = if account_decision_identity {
        account_decision_record.as_ref()
            .and_then(|record| record.get_str("instrument_id").ok())
            .map(str::to_owned)
    } else {
        state.state_paced_decisions.find_one(
            scanner_decision_record_filter(decision_id),
            Some(FindOneOptions::builder().projection(doc! {"symbol":1}).build()),
        ).await.ok().flatten()
            .and_then(|record| record.get_str("symbol").ok().map(str::to_owned))
    };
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
    let account_risk_plan_id = option_string(adaptive_edge.as_ref()
        .and_then(|approval| approval.get_str("account_risk_plan_id").ok())
        .map(str::to_owned));
    let attempt = doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "instrument_id": instrument_id.clone().unwrap_or_default(),
        "account_mechanics_decision_id": decision_id,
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
        "account_risk_plan_id": account_risk_plan_id.clone(),
        "updated_at_ms": now_ms
    };
    let mut set_fields = doc! {
        "execution_status": status,
        "execution_instrument_id": instrument_id.clone().unwrap_or_default(),
        "execution_account_mechanics_decision_id": decision_id,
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
        "execution_account_risk_plan_id": account_risk_plan_id,
        "execution_updated_at_ms": now_ms
    };
    // Per-owner recency is separate from the shared record's global latest
    // timestamp so one owner's newer dispatch cannot mask another owner's
    // last traded decision in Mechanics.
    set_fields.insert(format!("owner_execution_updated_at_ms.{}", crate::handlers::owner_execution_key(owner_uid)), now_ms);
    let update = doc! {
        "$push": {
            "execution_attempts": {
                "$each": [attempt.clone()],
                "$slice": -200_i64
            }
        },
        "$set": set_fields.clone()
    };
    if account_decision_identity {
        let mut account_fields = set_fields;
        account_fields.insert("account_execution_updated_at_ms", now_ms);
        match account_decisions.update_one(
            doc! {
                "_id": decision_id,
                "owner_uid": owner_uid,
                "broker_id": broker_id,
                "account_id": account_id,
            },
            doc! {
                "$push": {
                    "execution_attempts": {
                        "$each": [attempt],
                        "$slice": -200_i64
                    }
                },
                "$set": account_fields
            },
            None,
        ).await {
            Ok(result) if result.matched_count == 0 => tracing::error!(
                owner_uid=%owner_uid, decision_id=%decision_id, broker_id=%broker_id,
                account_id=%account_id,
                "account Mechanics decision disappeared before execution attempt persistence"
            ),
            Ok(_) => {}
            Err(error) => tracing::error!(error=%error, owner_uid=%owner_uid,
                decision_id=%decision_id, broker_id=%broker_id, account_id=%account_id,
                "account Mechanics decision execution record could not be updated"),
        }
    } else {
        match state.state_paced_decisions.update_one(
            scanner_decision_record_filter(decision_id),
            update,
            None,
        ).await {
            Ok(_) => {}
            Err(error) => tracing::error!(error=%error, owner_uid=%owner_uid,
                decision_id=%decision_id, broker_id=%broker_id, account_id=%account_id,
                "shared market diagnostic execution record could not be updated"),
        }
    }
    let controls = state.database.collection::<Document>("scanner_controls");
    let _ = controls.update_one(doc! { "owner_uid": owner_uid }, doc! { "$set": {
        "last_decision_id": decision_id,
        "last_order_result": status,
        "last_order_at_ms": now_ms
    }}, None).await;
}


fn archive_opportunity_event_id(
    owner_uid: &str,
    instrument_id: &str,
    strategy_version: &str,
    signal_ts_ms: i64,
    event_type: &str,
    lifecycle_state: &str,
    validation_state: &str,
    execution_state: &str,
) -> String {
    format!("archive:{}:{}:{}:{}:{}:{}:{}:{}",
        owner_uid, instrument_id, strategy_version, signal_ts_ms, event_type,
        lifecycle_state, validation_state, execution_state)
}

async fn persist_archive_opportunity(
    state: &AppState,
    opportunity: &Document,
    event_type: &str,
    reason: &str,
    metrics: Document,
    now_ms: i64,
) -> Result<(), String> {
    let owner_uid = opportunity.get_str("owner_uid").map_err(|_| "Archive opportunity owner is missing")?;
    let instrument_id = opportunity.get_str("instrument_id").map_err(|_| "Archive opportunity instrument is missing")?;
    let strategy_version = opportunity.get_str("strategy_version").unwrap_or("baseline-v2");
    let signal_ts_ms = opportunity.get_i64("signal_ts_ms").unwrap_or_default();
    let lifecycle_state = opportunity.get_str("status").unwrap_or("unknown");
    let execution_state = opportunity.get_str("execution_status").unwrap_or("not_dispatched");
    let validation_state = opportunity.get_str("validation_state").unwrap_or("unknown");
    let event_id = archive_opportunity_event_id(
        owner_uid, instrument_id, strategy_version, signal_ts_ms, event_type,
        lifecycle_state, validation_state, execution_state,
    );
    let events: Collection<Document> = state.database.collection("archive_event_outbox");
    events.update_one(
        doc! { "event_id": &event_id },
        doc! { "$setOnInsert": {
            "event_id": &event_id,
            "event_type": event_type,
            "owner_uid": owner_uid,
            "instrument_id": instrument_id,
            "strategy_version": strategy_version,
            "signal_ts_ms": signal_ts_ms,
            "lifecycle_state": lifecycle_state,
            "reason": reason,
            "metrics": metrics,
            "created_at_ms": now_ms,
            "delivery_state": "pending",
            "attempt_count": 0_i64
        }},
        Some(UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|error| format!("Archive lifecycle outbox persistence failed: {error}"))?;
    let symbol = opportunity.get_str("native_symbol").unwrap_or_default().to_ascii_uppercase();
    let _ = state.stream.send(serde_json::json!({
        "type": "archive.opportunity.updated",
        "event_id": event_id,
        "symbol": symbol,
        "instrument_id": instrument_id,
        "server_ts_ms": now_ms
    }));
    Ok(())
}

async fn persist_archive_edge_stop(
    state: &AppState,
    owner_uid: &str,
    raw_instrument_id: &str,
    canonical_instrument_id: &str,
    reason: &str,
    now_ms: i64,
) {
    let opportunities: Collection<Document> = state.database.collection("instrument_opportunities");
    let mut cursor = match opportunities.find(doc! {
        "owner_uid": owner_uid,
        "status": "active",
        "$or": [
            { "instrument_id": raw_instrument_id },
            { "native_symbol": raw_instrument_id },
            { "instrument_id": canonical_instrument_id },
            { "native_symbol": canonical_instrument_id }
        ]
    }, None).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid, raw_instrument_id,
                "Archive STOP candidates could not be loaded");
            return;
        }
    };
    loop {
        match cursor.try_next().await {
            Ok(Some(mut opportunity)) => {
                let filter = opportunity.get("_id").cloned().map(|id| doc! {
                    "_id": id, "owner_uid": owner_uid, "status": "active"
                }).unwrap_or_else(|| doc! {
                    "owner_uid": owner_uid,
                    "instrument_id": opportunity.get_str("instrument_id").unwrap_or_default(),
                    "status": "active"
                });
                match opportunities.update_one(filter, doc! { "$set": {
                    "status": "edge_faded",
                    "validation_state": "faded",
                    "engine_action": "STOP",
                    "execution_authorized": false,
                    "removed_at_ms": now_ms,
                    "removal_reason": reason
                }}, None).await {
                    Ok(result) if result.modified_count == 1 => {
                        opportunity.insert("status", "edge_faded");
                        opportunity.insert("validation_state", "faded");
                        opportunity.insert("engine_action", "STOP");
                        opportunity.insert("removed_at_ms", now_ms);
                        let mut metrics = archive_opportunity_metrics(&opportunity);
                        metrics.insert("removal_reason", reason);
                        if let Err(error) = persist_archive_opportunity(
                            state, &opportunity, "opportunity_removed", reason, metrics, now_ms,
                        ).await {
                            tracing::warn!(error=%error, owner_uid,
                                "Archive STOP lifecycle event persistence failed");
                        }
                    }
                    Ok(_) => {}
                    Err(error) => tracing::warn!(error=%error, owner_uid,
                        "Archive STOP transition failed"),
                }
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(error=%error, owner_uid,
                    "Archive STOP cursor failed");
                break;
            }
        }
    }
}

fn archive_opportunity_metrics(opportunity: &Document) -> Document {
    doc! {
        "gross_edge_bps": opportunity.get("gross_edge_bps").cloned().unwrap_or(mongodb::bson::Bson::Null),
        "net_edge_bps": opportunity.get("net_edge_bps").cloned().unwrap_or(mongodb::bson::Bson::Null),
        "spread_cost_bps": opportunity.get("spread_cost_bps").cloned().unwrap_or(mongodb::bson::Bson::Null),
        "commission_cost_bps": opportunity.get("commission_cost_bps").cloned().unwrap_or(mongodb::bson::Bson::Null),
        "slippage_cost_bps": opportunity.get("slippage_cost_bps").cloned().unwrap_or(mongodb::bson::Bson::Null),
        "validation_state": opportunity.get_str("validation_state").unwrap_or("unknown"),
        "execution_status": opportunity.get_str("execution_status").unwrap_or("not_dispatched")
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
    if let Err(error) = opportunities.update_many(doc! {
        "owner_uid": owner_uid,
        "decision_id": decision_id
    }, doc! { "$set": {
        "execution_status": status,
        "execution_skip_reason": reason,
        "execution_updated_at_ms": now_ms
    }}, None).await {
        tracing::warn!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
            "Archive execution-state update failed");
        return;
    }
    let mut cursor = match opportunities.find(doc! {
        "owner_uid": owner_uid,
        "decision_id": decision_id
    }, None).await {
        Ok(cursor) => cursor,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
                "Archive execution-state lifecycle rows could not be loaded");
            return;
        }
    };
    loop {
        match cursor.try_next().await {
            Ok(Some(mut opportunity)) => {
                opportunity.insert("execution_status", status);
                let mut metrics = archive_opportunity_metrics(&opportunity);
                metrics.insert("execution_skip_reason", reason);
                if let Err(error) = persist_archive_opportunity(
                    state, &opportunity, "opportunity_state_changed", reason, metrics, now_ms,
                ).await {
                    tracing::warn!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
                        "Archive execution-state event persistence failed");
                }
            }
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(error=%error, owner_uid=%owner_uid, decision_id=%decision_id,
                    "Archive execution-state lifecycle cursor failed");
                break;
            }
        }
    }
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

fn scanner_decision_is_supported(decision: &str) -> bool {
    matches!(decision.trim().to_ascii_uppercase().as_str(), "BUY" | "SELL" | "CLOSE" | "EXIT")
}

fn scanner_normalize_execution_action(decision: &str) -> Option<&'static str> {
    match decision.trim().to_ascii_uppercase().as_str() {
        "BUY" => Some("BUY"),
        "SELL" => Some("SELL"),
        "CLOSE" | "EXIT" => Some("CLOSE"),
        _ => None,
    }
}
fn scanner_provider_is_live_ready(live_ready: bool) -> bool { live_ready }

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
// explicitly so no hidden global execution state can be substituted.
#[allow(clippy::too_many_arguments)]
async fn dispatch_account_mechanics_decisions_for_owner(
    state: &AppState,
    controls: &Collection<Document>,
    owner_uid: &str,
    worker_id: &str,
    generation: i64,
    owner_accounts: &[Document],
    selected_instruments: &std::collections::HashSet<String>,
    instrument_scope: &str,
) {
    // Scanner only forwards engine decisions. Live remains the execution authority.
    // Entry instructions require an active Live session; reduce-only exits are
    // deliberately not disabled by the entry switch or kill switch.
    let live_control = match controls.find_one(doc! {"owner_uid":owner_uid},
        Some(FindOneOptions::builder().projection(doc! {"_id":0,"desired_state":1,
            "execution_enabled":1,"execution_mode":1,"live_session_state":1}).build())).await {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(error=%error, owner_uid=%owner_uid,
                "Live session authorization lookup failed closed");
            return;
        }
    };
    let entries_authorized = live_session_authorized(live_control.as_ref());
    let now_ms = chrono::Utc::now().timestamp_millis();
    let current_cutoff_ms = now_ms.saturating_sub(300_000);
    if owner_accounts.is_empty() {
        return;
    }

    // Live scanner direction and edge eligibility come only from the exact
    // account worker's completed-window decision. Shared state-paced records
    // are fetched later solely as market-window provenance for dispatch.
    let account_decisions_collection = state.database.collection::<Document>("account_live_mechanics_decisions");

    // Accounts are processed serially: concurrency is bounded at one in-flight
    // dispatch per account, and a lease check fences every decision attempt.
    for account in owner_accounts {
        let broker_id = account.get_str("broker_id").unwrap_or_default().trim().to_ascii_lowercase();
        let account_id = account.get_str("account_id").unwrap_or_default().trim().to_owned();
        if broker_id.is_empty() || account_id.is_empty() {
            continue;
        }
        let descriptor = crate::providers::descriptor(&broker_id);
        let account_cursor = match account_decisions_collection.find(
            doc! {
                "owner_uid": owner_uid,
                "broker_id": &broker_id,
                "account_id": &account_id,
                "decision_source": "completed_window",
                "$or": [
                    { "edge_execution_eligible": true },
                    { "decision.action": { "$in": ["CLOSE", "EXIT", "close", "exit"] } }
                ],
                "event_time_ms": { "$gte": current_cutoff_ms, "$lte": now_ms + 5_000_i64 },
            },
            Some(FindOptions::builder().sort(doc! { "event_time_ms": -1_i32 }).limit(50).build()),
        ).await {
            Ok(cursor) => cursor,
            Err(error) => {
                tracing::warn!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                    account_id=%account_id, "account-scoped scanner Mechanics decision query failed");
                continue;
            }
        };
        let account_decisions: Vec<Document> = match account_cursor.try_collect().await {
            Ok(values) => values,
            Err(error) => {
                tracing::warn!(error=%error, owner_uid=%owner_uid, broker_id=%broker_id,
                    account_id=%account_id, "account-scoped scanner Mechanics decision cursor failed");
                continue;
            }
        };
        for account_record in &account_decisions {
            let lease_owned = scanner_lease_is_owned(
                controls, owner_uid, generation, worker_id, chrono::Utc::now().timestamp_millis()
            ).await.unwrap_or(false);
            if !lease_owned {
                tracing::warn!(owner_uid=%owner_uid, generation, "scanner lease lost; state-paced dispatch loop halted");
                for pending in &account_decisions {
                    if let Ok(pending_id) = pending.get_str("_id") {
                        record_scanner_opportunity_status(state, controls, owner_uid, pending_id,
                            "skipped_lease_lost", "scanner lease lost or generation changed before submit").await;
                    }
                }
                return;
            }
            let account_mechanics_decision_id = match account_record.get_str("_id") {
                Ok(value) if !value.trim().is_empty() => value.trim().to_owned(),
                _ => continue,
            };
            let account_mechanics = match account_record.get_document("decision") {
                Ok(value) => value,
                Err(_) => continue,
            };
            let raw_action = account_mechanics.get_str("action").unwrap_or_default();
            let Some(decision_side) = scanner_normalize_execution_action(raw_action) else { continue; };
            let is_exit_instruction = decision_side == "CLOSE";
            if !is_exit_instruction && !entries_authorized {
                record_scanner_opportunity_status(
                    state, controls, owner_uid, &account_mechanics_decision_id,
                    "skipped_live_entry_not_authorized",
                    "Live entry session is not active; engine exit instructions remain eligible",
                ).await;
                continue;
            }
            let signal_side = match decision_side {
                "BUY" => Some(crate::broker_contract::OrderSide::Buy),
                "SELL" => Some(crate::broker_contract::OrderSide::Sell),
                "CLOSE" => None,
                _ => continue,
            };
            let raw_symbol = account_record.get_str("instrument_id").unwrap_or_default();
            let instrument_id = crate::live_execution::canonical_symbol(raw_symbol);
            // The account decision ID is the execution identity. No shared
            // state-paced decision is needed to authorize or veto this account.
            let decision_id = account_mechanics_decision_id.clone();
            if instrument_id.is_empty()
                || !scanner_instrument_matches_scope(
                    instrument_scope, selected_instruments, raw_symbol, &instrument_id
                )
            {
                continue;
            }
            if is_exit_instruction {
                persist_archive_edge_stop(
                    state, owner_uid, raw_symbol, &instrument_id,
                    "engine_emitted_CLOSE_or_EXIT_for_archived_instrument",
                    chrono::Utc::now().timestamp_millis(),
                ).await;
            }
            let client_order_id = match crate::live_execution::deterministic_client_order_id(&account_mechanics_decision_id, &account_id) {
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
            let conformance_gaps = if decision_side == "CLOSE" {
                capabilities.live_exit_conformance_gaps(adapter.supports_idempotency_key())
            } else {
                capabilities.live_entry_conformance_gaps(adapter.supports_idempotency_key())
            };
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
                // Until an account-owned sizing policy is persisted, use only
                // the provider's exact minimum valid quantity. Aggregate and
                // broker preflight risk gates remain authoritative downstream.
                spec.minimum_quantity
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
            // No shared market learner may supply an account's protective stop.
            // Until an account-local risk plan supplies a native stop, dispatch
            // remains fail-closed at the provider-guaranteed protection gate.
            let protective_stop_price = None;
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
                account_mechanics_decision_id: String::new(),
                broker_id: broker_id.clone(),
                order,
                preflight: crate::broker_contract::ExecutionPreflight { protective_stop_price },
                scanner_lease_owner: Some(worker_id.to_owned()),
                scanner_lease_generation: Some(generation),
                live_queue_intent_id: None,
                live_queue_worker_id: None,
                live_queue_lease_generation: None,
                live_session_generation: None,
                worker_lease_owner: None,
                worker_fencing_generation: None,
                account_edge_schema_fingerprint: None,
                account_edge_id: None,
                account_edge_generation: None,
            };
            if !reduce_only {
                if let Err(reason) = scanner_kill_switch_is_clear(state, owner_uid).await {
                    record_state_paced_execution(state, owner_uid, &decision_id, &broker_id, &account_id,
                        "skipped_kill_switch", Some(&reason), Some(&client_order_id),
                        chrono::Utc::now().timestamp_millis(), &serde_json::Value::Null).await;
                    record_scanner_opportunity_status(state, controls, owner_uid, &decision_id,
                        "skipped_kill_switch", &reason).await;
                    continue;
                }
            }
            let lease_still_owned = scanner_lease_is_owned(
                controls, owner_uid, generation, worker_id, chrono::Utc::now().timestamp_millis()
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
            let (status_label, error_message, payload) =
                match crate::live_execution::enqueue_state_paced_order(
                    state, owner_uid, submission
                ).await {
                    Ok(intent_id) => (
                        "queued",
                        None,
                        serde_json::json!({
                            "status": "queued",
                            "intent_id": intent_id,
                            "dispatch_started": false
                        }),
                    ),
                    Err(error) => (
                        "queue_rejected",
                        Some(error),
                        serde_json::json!({
                            "status": "queue_rejected",
                            "dispatch_started": false
                        }),
                    ),
                };
            record_state_paced_execution(
                state, owner_uid, &decision_id, &broker_id, &account_id,
                status_label, error_message.as_deref(), Some(&client_order_id),
                dispatched_at_ms, &payload,
            ).await;
            record_scanner_opportunity_status(
                state, controls, owner_uid, &decision_id, status_label,
                error_message.as_deref().unwrap_or_default(),
            ).await;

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
    for worker_slot in 0..worker_concurrency {
        let state = state.clone();
        let registry_ready = registry_ready.clone();
        let worker_id = format!(
            "{}:{}:{}:{}",
            worker_host, worker_pid, worker_started_nonce, worker_slot,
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
                // Market-data scope and Live execution scope are independent.
                // Scanner Start populates only market-data selections; Live Start
                // later populates the exact trading-account fields.
                let selected_broker_ids: Vec<String> = request.get_array("selected_broker_ids")
                    .ok().into_iter().flatten()
                    .filter_map(|value|value.as_str().map(|value|value.trim().to_ascii_lowercase()))
                    .filter(|value|!value.is_empty()).collect();
                let selected_instruments: std::collections::HashSet<String> = request.get_array("selected_instruments")
                    .ok().into_iter().flatten()
                    .filter_map(|value|value.as_str().map(|value|value.trim().to_ascii_uppercase()))
                    .filter(|value|!value.is_empty()).collect();
                let selected_account_ids: Option<Vec<String>> = request.get_array("selected_account_ids")
                    .ok().map(|values|values.iter()
                        .filter_map(|value|value.as_str().map(|value|value.trim().to_owned()))
                        .filter(|value|!value.is_empty()).collect::<HashSet<_>>().into_iter().collect());
                let selected_market_data_broker_ids: Vec<String> = request.get_array("selected_market_data_broker_ids").or_else(|_|request.get_array("selected_broker_ids"))
                    .ok().into_iter().flatten()
                    .filter_map(|value|value.as_str().map(|value|value.trim().to_ascii_lowercase()))
                    .filter(|value|!value.is_empty()).collect();
                let selected_market_data_account_ids: Option<Vec<String>> = request.get_array("selected_market_data_account_ids").or_else(|_|request.get_array("selected_account_ids"))
                    .ok().map(|values|values.iter()
                        .filter_map(|value|value.as_str().map(|value|value.trim().to_owned()))
                        .filter(|value|!value.is_empty()).collect::<HashSet<_>>().into_iter().collect());
                let instrument_scope = request.get_str("scanner_instrument_scope")
                    .unwrap_or("selected_only");
                if selected_market_data_broker_ids.is_empty()
                    || selected_instruments.is_empty()
                    || selected_market_data_account_ids.as_ref().is_none_or(|ids| ids.is_empty())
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
                // Resolve only this owner's active broker accounts. The adapters perform
                // authenticated, read-only provider calls; this worker never submits orders.
                let owner_account_documents: Vec<Document> =
                    if !selected_broker_ids.is_empty() && selected_account_ids.as_ref().is_some_and(|ids|!ids.is_empty()) {
                        let account_filter=match scanner_account_filter(
                            &owner_uid,&selected_broker_ids,selected_account_ids.as_deref(),
                        ) {
                            Ok(filter)=>filter,
                            Err(error)=>{
                                tracing::warn!(owner_uid=%owner_uid,error,"scanner live account selection rejected");
                                continue;
                            }
                        };
                        let cursor=match state.broker_accounts.find(
                            account_filter,Some(FindOptions::builder().limit(50).build()),
                        ).await {
                            Ok(cursor)=>cursor,
                            Err(error)=>{
                                tracing::warn!(error=%error,owner_uid=%owner_uid,
                                    "scanner could not load selected Live accounts");
                                continue;
                            }
                        };
                        match cursor.try_collect().await {
                            Ok(documents)=>documents,
                            Err(error)=>{
                                tracing::warn!(error=%error,owner_uid=%owner_uid,
                                    "scanner Live account cursor failed");
                                continue;
                            }
                        }
                    } else { Vec::new() };
                // Read-only market-data accounts are a separate purpose from accounts
                // authorized for live trading. Include them in discovery/quote ingestion,
                // while keeping the trading-only list for dispatch and opportunity checks.
                let market_data_filter=match scanner_market_data_account_filter(
                    &owner_uid,&selected_market_data_broker_ids,selected_market_data_account_ids.as_deref(),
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
                dispatch_account_mechanics_decisions_for_owner(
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
                    let adaptive_edge_eligible = candidate.get_document("adaptive_mechanics").ok()
                        .and_then(|mechanics| mechanics.get_bool("edge_execution_eligible").ok())
                        .unwrap_or(false);
                    let adaptive_edge_lifecycle = candidate.get_document("adaptive_mechanics").ok()
                        .and_then(|mechanics| mechanics.get_document("edge_lifecycle").ok())
                        .cloned();
                    let timing_contract = scanner_archive_timing_contract(
                        &state.database,
                        &owner_uid,
                        owner_evidence.get_str("broker_id").unwrap_or_default(),
                        owner_evidence.get_str("account_id").unwrap_or_default(),
                        candidate.get_str("native_symbol").unwrap_or_default(),
                        adaptive_edge_lifecycle.as_ref(),
                        owner_evidence.get_bool("protective_stop_sizing_verified").unwrap_or(false)
                            && owner_evidence.get_bool("portfolio_risk_approved").unwrap_or(false)
                            && owner_evidence.get_bool("cost_inputs_verified").unwrap_or(false),
                        promotion_now_ms,
                    ).await;
                    let candidate_direction = candidate.get_str("decision").unwrap_or_default().to_ascii_uppercase();
                    let engine_action = if adaptive_edge_eligible
                        && matches!(candidate_direction.as_str(), "BUY" | "SELL")
                        && timing_contract.get_bool("live_timing_eligible").unwrap_or(false) {
                        "START"
                    } else if candidate.get_str("engine_action").ok() == Some("STOP") {
                        "STOP"
                    } else {
                        "WAIT"
                    };
                    let mut opportunity = doc! {
                        "owner_uid": &owner_uid,
                        "decision_id": candidate.get_str("decision_id").unwrap_or_default(),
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
                        "engine_action": engine_action,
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
                        // Preserve whatever causal temporal estimate the engine
                        // actually supplied, but never reinterpret a horizon estimate
                        // as an executable entry window or exit policy.
                        "adaptive_temporal_estimate": candidate.get_document("adaptive_mechanics").ok()
                            .and_then(|mechanics|mechanics.get_document("temporal_estimate").ok())
                            .cloned().map(mongodb::bson::Bson::Document)
                            .unwrap_or(mongodb::bson::Bson::Null),
                        "entry_timing_state": "pending_full_entry_exit_contract",
                        "exit_timing_state": "pending_full_entry_exit_contract",
                        "live_timing_eligible": false,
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
                    for (field, value) in timing_contract {
                        opportunity.insert(field, value);
                    }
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
                        doc! { "$set": opportunity.clone(), "$setOnInsert": { "created_at_ms": promotion_now_ms } },
                        Some(UpdateOptions::builder().upsert(true).build())
                    ).await {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, instrument_id=%instrument_id,
                            "validated opportunity persistence failed");
                        continue;
                    }

                    // Archive add/validation is durably recorded before notifying clients.
                    if let Err(error) = persist_archive_opportunity(
                        &state,
                        &opportunity,
                        "opportunity_validated",
                        "scanner_promoted_fresh_cost_and_risk_validated_signal",
                        archive_opportunity_metrics(&opportunity),
                        promotion_now_ms,
                    ).await {
                        tracing::warn!(error=%error, owner_uid=%owner_uid, instrument_id=%instrument_id,
                            "Archive lifecycle event persistence failed; durable opportunity remains available");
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

                // Use the post-scan clock for cleanup; the scan may have taken
                // longer than the original cycle timestamp.
                let cleanup_now_ms = chrono::Utc::now().timestamp_millis();
                let cleanup_fresh_cutoff_ms = cleanup_now_ms - 120_000_i64;
                // Expire opportunities as soon as either their explicit TTL or the
                // originating signal freshness window elapses. This prevents old
                // validated records remaining active in Archive or Live N.
                let expiry_filter = doc! {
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
                };
                let expired_cursor = match opportunities.find(expiry_filter.clone(), None).await {
                    Ok(cursor) => cursor,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "scanner opportunity expiry candidates could not be loaded");
                        continue;
                    }
                };
                let expired_opportunities: Vec<Document> = match expired_cursor.try_collect().await {
                    Ok(values) => values,
                    Err(error) => {
                        tracing::warn!(error=%error, owner_uid=%owner_uid,
                            "scanner opportunity expiry cursor failed");
                        continue;
                    }
                };
                if let Err(error) = opportunities.update_many(
                    expiry_filter,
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
                } else {
                    for mut expired in expired_opportunities {
                        expired.insert("status", "expired");
                        expired.insert("validation_state", "expired");
                        expired.insert("expired_at_ms", cleanup_now_ms);
                        let reason = "signal_or_owner_evidence_ttl_or_freshness_elapsed";
                        if let Err(error) = persist_archive_opportunity(
                            &state, &expired, "opportunity_removed", reason,
                            archive_opportunity_metrics(&expired), cleanup_now_ms,
                        ).await {
                            tracing::warn!(error=%error, owner_uid=%owner_uid,
                                "Archive expiry lifecycle event persistence failed");
                        }
                    }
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
                        "live_session_status": request.get_str("live_session_state").unwrap_or("inactive"),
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
    use super::{
        broker_quote_is_fresh_at, normalized_commission_cost_bps,
        scanner_instrument_matches_scope, scanner_lease_owner_filter,
    };
    use rust_decimal::Decimal;
    use std::collections::HashSet;

    #[test]
    fn commission_cost_normalizer_supports_exact_account_currency_and_round_trip_bps() {
        let per_lot = crate::broker_contract::BrokerCommissionSchedule {
            commission_type: "per_lot_per_side".into(),
            amount: Decimal::from(5),
            currency: "USD".into(),
            observed_at_ms: 1_000,
        };
        assert_eq!(
            normalized_commission_cost_bps(
                &per_lot, "USD", crate::broker_contract::QuantityUnit::Lots,
                Decimal::from(2), Decimal::from(100_000),
            ).unwrap(),
            Decimal::from(2),
        );
        let normalized = crate::broker_contract::BrokerCommissionSchedule {
            commission_type: "round_trip_taker_bps".into(),
            amount: Decimal::from(8),
            currency: "bps".into(),
            observed_at_ms: 1_000,
        };
        assert_eq!(
            normalized_commission_cost_bps(
                &normalized, "USDT", crate::broker_contract::QuantityUnit::Contracts,
                Decimal::ONE, Decimal::from(10_000),
            ).unwrap(),
            Decimal::from(8),
        );
        let wrong_currency = crate::broker_contract::BrokerCommissionSchedule {
            commission_type: "per_lot_per_side".into(),
            amount: Decimal::ONE,
            currency: "EUR".into(),
            observed_at_ms: 1_000,
        };
        assert!(normalized_commission_cost_bps(
            &wrong_currency, "USD", crate::broker_contract::QuantityUnit::Lots,
            Decimal::ONE, Decimal::from(100_000),
        ).is_err());
    }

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
    fn scanner_lease_does_not_authorize_live_orders() {
        let mut control = doc! {
            "desired_state":"running",
            "execution_enabled":false,
            "execution_mode":"disabled",
            "live_session_state":"inactive"
        };
        assert!(!live_session_authorized(Some(&control)));
        control.insert("execution_enabled", true);
        control.insert("execution_mode", "live");
        assert!(!live_session_authorized(Some(&control)));
        control.insert("live_session_state", "active");
        assert!(live_session_authorized(Some(&control)));
        control.insert("desired_state", "stopped");
        assert!(!live_session_authorized(Some(&control)));
        assert!(!live_session_authorized(None));
    }

    #[test]
    fn restarted_worker_can_reclaim_only_an_expired_owner_generation() {
        let now = 1_800_000_000_000_i64;
        let filter = scanner_lease_claim_filter("owner-7", 12, "worker-new", now);
        assert_eq!(filter.get_str("owner_uid").unwrap(), "owner-7");
        assert_eq!(filter.get_i64("generation").unwrap(), 12);
        assert_eq!(filter.get_str("desired_state").unwrap(), "running");
        assert!(!filter.contains_key("execution_enabled"));
        assert!(!filter.contains_key("execution_mode"));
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
    fn wait_never_opens_and_engine_exit_actions_normalize_to_reduce_only_close() {
        assert!(!scanner_decision_is_supported("WAIT"));
        assert!(!scanner_decision_is_supported("wait"));
        assert!(scanner_decision_is_supported("BUY"));
        assert!(scanner_decision_is_supported("SELL"));
        assert!(scanner_decision_is_supported("CLOSE"));
        assert!(scanner_decision_is_supported("EXIT"));
        assert_eq!(scanner_normalize_execution_action("BUY"), Some("BUY"));
        assert_eq!(scanner_normalize_execution_action("SELL"), Some("SELL"));
        assert_eq!(scanner_normalize_execution_action("CLOSE"), Some("CLOSE"));
        assert_eq!(scanner_normalize_execution_action("EXIT"), Some("CLOSE"));
        assert_eq!(scanner_normalize_execution_action("WAIT"), None);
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
    fn adaptive_mechanics_signals_require_persisted_edge_eligibility() {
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
                    "expired_at_ms": mongodb::bson::Bson::Null,
                    "invalidated_at_ms": mongodb::bson::Bson::Null,
                }
            }
        };
        assert!(scanner_edge_lifecycle_allows(&eligible_edge));
        let mut expired = eligible_edge.clone();
        expired.get_document_mut("adaptive_mechanics").unwrap()
            .get_document_mut("edge_lifecycle").unwrap()
            .insert("expired_at_ms", 11_000_i64);
        assert!(!scanner_edge_lifecycle_allows(&expired));
    }

    #[test]
    fn providers_without_live_readiness_are_skipped() {
        assert!(!scanner_provider_is_live_ready(false));
        assert!(scanner_provider_is_live_ready(true));
    }
}


#[cfg(test)]
mod archive_lifecycle_event_tests {
    use super::*;

    #[test]
    fn archive_lifecycle_events_are_idempotent_per_state_and_distinct_across_transitions() {
        let added = archive_opportunity_event_id(
            "owner-a", "FX:EURUSD", "adaptive-mechanics-v1", 10_000,
            "opportunity_validated", "active", "validated", "not_dispatched",
        );
        let duplicate_add = archive_opportunity_event_id(
            "owner-a", "FX:EURUSD", "adaptive-mechanics-v1", 10_000,
            "opportunity_validated", "active", "validated", "not_dispatched",
        );
        let queued = archive_opportunity_event_id(
            "owner-a", "FX:EURUSD", "adaptive-mechanics-v1", 10_000,
            "opportunity_state_changed", "active", "validated", "queued",
        );
        let stopped = archive_opportunity_event_id(
            "owner-a", "FX:EURUSD", "adaptive-mechanics-v1", 10_000,
            "opportunity_removed", "edge_faded", "faded", "not_dispatched",
        );
        assert_eq!(added, duplicate_add);
        assert_ne!(added, queued);
        assert_ne!(queued, stopped);
    }

    #[test]
    fn archive_metrics_preserve_unknown_values_instead_of_inventing_zero() {
        let metrics = archive_opportunity_metrics(&doc! {
            "net_edge_bps": mongodb::bson::Bson::Null,
            "validation_state": "validated"
        });
        assert!(matches!(metrics.get("net_edge_bps"), Some(mongodb::bson::Bson::Null)));
        assert_eq!(metrics.get_str("validation_state").unwrap(), "validated");
    }
}
