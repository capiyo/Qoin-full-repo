//! Bind every live opening order to the latest authoritative state-paced vector decision.
//! The wrapper validates the signal before delegating to the existing broker-neutral
//! execution pipeline; quote, margin, wallet, account and portfolio-risk checks remain there.
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use mongodb::bson::{doc, Document};
use crate::{handlers, models::{AppState, BrokerOrderSubmission}};

fn canonical_symbol(value: &str) -> String {
    let mut symbol = value.trim().to_ascii_uppercase();
    if let Some((_, tail)) = symbol.rsplit_once(':') {
        symbol = tail.to_owned();
    }
    for suffix in ["_EXNESS", "_MT5"] {
        if let Some(stripped) = symbol.strip_suffix(suffix) {
            symbol = stripped.to_owned();
        }
    }
    symbol.chars().filter(|character| character.is_ascii_alphanumeric()).collect()
}

fn validate_decision_record(
    decision: &Document,
    decision_id: &str,
    instrument_id: &str,
    side: crate::broker_contract::OrderSide,
    now_ms: i64,
    max_age_ms: i64,
) -> Result<(), &'static str> {
    if decision.get_str("decision_id").ok() != Some(decision_id) {
        return Err("state-paced decision identity does not match the requested decision");
    }
    if decision.get_str("strategy_key").ok() != Some("qoin-vector-baseline")
        || decision.get_str("model_version").ok() != Some(crate::state_paced::DEFAULT_MODEL_VERSION)
    {
        return Err("live orders require the authoritative state-paced vector engine");
    }
    let decision_symbol = decision.get_str("symbol").unwrap_or_default();
    if canonical_symbol(decision_symbol).is_empty()
        || canonical_symbol(decision_symbol) != canonical_symbol(instrument_id)
    {
        return Err("state-paced decision symbol does not match the selected broker instrument");
    }
    let decision_side = decision.get_str("decision").unwrap_or_default().to_ascii_uppercase();
    let order_side = match side {
        crate::broker_contract::OrderSide::Buy => "BUY",
        crate::broker_contract::OrderSide::Sell => "SELL",
    };
    if !matches!(decision_side.as_str(), "BUY" | "SELL") || decision_side != order_side {
        return Err("live order side must match a current BUY or SELL vector decision; WAIT and CLOSE cannot open positions");
    }
    let daily_loss_available = decision.get_document("risk_results").ok()
        .and_then(|risk| risk.get_bool("daily_realized_loss_bps_available").ok());
    if daily_loss_available != Some(true) {
        return Err("state-paced live execution is blocked because its authoritative daily realized-loss source is unavailable");
    }
    let approved_size = decision.get_f64("size").unwrap_or_default();
    if !approved_size.is_finite() || approved_size <= 0.0 {
        return Err("state-paced live execution has no validated position size");
    }
    let window_end_ms = decision.get_i64("window_end_ms").unwrap_or_default();
    if now_ms <= 0 || window_end_ms <= 0 || window_end_ms > now_ms.saturating_add(5_000)
        || now_ms.saturating_sub(window_end_ms) > max_age_ms
    {
        return Err("state-paced vector decision is stale or has an invalid timestamp");
    }
    let venue = decision.get_str("venue").unwrap_or_default();
    if venue.trim().is_empty() {
        return Err("state-paced decision is missing its market venue");
    }
    Ok(())
}

pub(crate) async fn submit_state_paced_live_order(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(submission): Json<BrokerOrderSubmission>,
) -> Response {
    let owner_uid = match handlers::authenticated_owner_uid(&state, &headers).await {
        Ok(uid) => uid,
        Err(status) => return (status, Json(serde_json::json!({
            "error":"valid signed-in Qoin user is required for state-paced live execution",
            "dispatch_started":false
        }))).into_response(),
    };
    let decision_id = submission.decision_id.trim();
    if decision_id.is_empty() || decision_id.len() > 128 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "error":"decision_id is required and must identify a persisted state-paced decision",
            "dispatch_started":false
        }))).into_response();
    }
    let decision = match state.state_paced_decisions.find_one(
        doc! {"decision_id":decision_id}, None
    ).await {
        Ok(Some(decision)) => decision,
        Ok(None) => return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"the referenced state-paced decision does not exist",
            "decision_id":decision_id,
            "dispatch_started":false
        }))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, decision_id=%decision_id,
                "state-paced decision lookup failed before live order submission");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"state-paced decision could not be verified; no broker order was submitted",
                "dispatch_started":false
            }))).into_response();
        }
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    let max_age_ms = state.state_paced_config.window_ms.saturating_mul(2).max(60_000);
    if let Err(reason) = validate_decision_record(
        &decision,
        decision_id,
        &submission.order.instrument_id,
        submission.order.side,
        now_ms,
        max_age_ms,
    ) {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
            "error":reason,
            "decision_id":decision_id,
            "dispatch_started":false
        }))).into_response();
    }
    let symbol = decision.get_str("symbol").unwrap_or_default();
    let venue = decision.get_str("venue").unwrap_or_default();
    let latest = match state.state_paced_decisions.find_one(
        doc! {"symbol":symbol,"venue":venue,"strategy_key":"qoin-vector-baseline"},
        mongodb::options::FindOneOptions::builder().sort(doc! {"window_end_ms":-1,"created_at_ms":-1}).build(),
    ).await {
        Ok(Some(latest)) => latest,
        Ok(None) => return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"no current state-paced decision exists for this market",
            "dispatch_started":false
        }))).into_response(),
        Err(error) => {
            tracing::error!(error=%error, decision_id=%decision_id,
                "latest state-paced decision lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"latest state-paced decision could not be verified",
                "dispatch_started":false
            }))).into_response();
        }
    };
    if latest.get_str("decision_id").ok() != Some(decision_id) {
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"the referenced vector signal has been superseded; refresh the live decision before submitting",
            "dispatch_started":false
        }))).into_response();
    }
    // A decision may be executed only once per Qoin owner, even if a client
    // retries with a different client_order_id. The partial unique index below
    // provides the final race-safe enforcement at the durable order ledger.
    match state.orders.find_one(doc! {
        "owner_uid":&owner_uid,
        "request.decision_id":decision_id
    }, None).await {
        Ok(Some(_)) => return (StatusCode::CONFLICT, Json(serde_json::json!({
            "error":"this state-paced decision already has a live order intent; reconcile it instead of submitting again",
            "decision_id":decision_id,
            "dispatch_started":false
        }))).into_response(),
        Ok(None) => {},
        Err(error) => {
            tracing::error!(error=%error, decision_id=%decision_id,
                "live order decision idempotency lookup failed");
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "error":"live order idempotency could not be verified; no broker order was submitted",
                "dispatch_started":false
            }))).into_response();
        }
    }
    handlers::submit_live_order(State(state), headers, Json(submission)).await.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(symbol: &str, action: &str) -> Document {
        doc! {
            "decision_id":"decision-1",
            "strategy_key":"qoin-vector-baseline",
            "model_version":crate::state_paced::DEFAULT_MODEL_VERSION,
            "symbol":symbol,
            "venue":"test-venue",
            "decision":action,
            "size":1.0,
            "risk_results":{"daily_realized_loss_bps_available":true},
            "window_end_ms":100_000_i64
        }
    }

    #[test]
    fn canonical_symbols_match_broker_aliases() {
        assert_eq!(canonical_symbol("OANDA:EUR_USD"), "EURUSD");
        assert_eq!(canonical_symbol("FX:EURUSD"), "EURUSD");
        assert_eq!(canonical_symbol("BTCUSDT"), "BTCUSDT");
    }

    #[test]
    fn only_fresh_matching_vector_entries_can_open_live_orders() {
        assert!(validate_decision_record(&decision("EURUSD", "BUY"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000).is_ok());
        assert!(validate_decision_record(&decision("EURUSD", "SELL"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000).is_err());
        assert!(validate_decision_record(&decision("EURUSD", "WAIT"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000).is_err());
        assert!(validate_decision_record(&decision("EURUSD", "BUY"), "decision-1", "GBPUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000).is_err());
        assert!(validate_decision_record(&decision("EURUSD", "BUY"), "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 200_001, 60_000).is_err());
        let mut missing_daily_loss = decision("EURUSD", "BUY");
        missing_daily_loss.insert("risk_results", doc!{"daily_realized_loss_bps_available":false});
        assert!(validate_decision_record(&missing_daily_loss, "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000).is_err());
        let mut missing_size = decision("EURUSD", "BUY");
        missing_size.insert("size", 0.0);
        assert!(validate_decision_record(&missing_size, "decision-1", "FX:EURUSD",
            crate::broker_contract::OrderSide::Buy, 110_000, 60_000).is_err());
    }
}
