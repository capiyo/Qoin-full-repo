//! Authenticated API for the shared Forex, Stocks and Derivatives mechanics kernel.
//! This endpoint evaluates explicitly supplied observations only. It does not
//! infer unavailable market data, persist client assertions, or authorize trading.
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use qoin_vector_engine::{
    evaluate_market_snapshot, profile_variables, MarketMechanicsConfig,
    MarketMechanicsSnapshot, MarketProfile,
};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{handlers::authenticated_owner_uid, models::AppState};

#[derive(Debug, Deserialize)]
pub(super) struct EvaluateMarketMechanicsRequest {
    pub snapshot: MarketMechanicsSnapshot,
    #[serde(default)]
    pub config: Option<MarketMechanicsConfig>,
}

pub(super) async fn profiles() -> Json<Value> {
    let profiles = [MarketProfile::Forex, MarketProfile::Stocks, MarketProfile::Derivatives, MarketProfile::CryptoSpot]
        .into_iter()
        .map(|profile| {
            let variables = profile_variables(profile).iter().map(|definition| json!({
                "key": definition.key,
                "label": definition.label,
                "feeders": definition.feeders,
            })).collect::<Vec<_>>();
            let name = match profile {
                MarketProfile::Forex => "forex",
                MarketProfile::Stocks => "stocks",
                MarketProfile::Derivatives => "derivatives",
                MarketProfile::CryptoSpot => "crypto_spot",
            };
            json!({"profile": name, "variable_count": variables.len(), "variables": variables})
        })
        .collect::<Vec<_>>();
    Json(json!({
        "engine": "qoin-general-market-mechanics-v1",
        "schema_version": 1,
        "profiles": profiles,
        "adaptive_engine": {
            "engine": "qoin-adaptive-mechanics-v1",
            "schema_version": 2,
            "dimension_policy": "provider_capability_instrument_intersection",
            "fixed_dimension": false,
            "schema_discovery_endpoint": "/internal/mechanics/adaptive/discover",
            "status": "schema_discovery_available_live_and_backtest_integration_pending"
        },
        "attention": {"rows": 7, "columns": 7, "fully_connected": true},
        "missing_data_policy": "abstain_wait_no_imputation",
        "execution_authorized": false
    }))
}

pub(super) async fn evaluate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<EvaluateMarketMechanicsRequest>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    let config = request.config.unwrap_or_default();
    let decision = evaluate_market_snapshot(&request.snapshot, &config)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let response = serde_json::to_value(decision)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(json!({
        "owner_uid": owner_uid,
        "engine": "qoin-general-market-mechanics-v1",
        "schema_version": 1,
        "research_only": true,
        "execution_authorized": false,
        "decision": response
    })))
}
