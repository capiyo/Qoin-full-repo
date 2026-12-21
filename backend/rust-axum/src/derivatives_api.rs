//! Authenticated derivatives research API. Outputs are model estimates, never broker quotes.
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use qoin_derivatives::{
    black_scholes, forward_value, futures_fair_value, payer_swap_npv,
    BlackScholesInput, ForwardInput, FuturesFairValueInput, SwapInput,
};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{handlers::authenticated_owner_uid, models::AppState};

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Deserialize)]
#[serde(tag = "instrument_type", rename_all = "snake_case")]
pub(super) enum DerivativesRequest {
    Option(BlackScholesInput),
    Forward(ForwardInput),
    Future(FuturesFairValueInput),
    InterestRateSwap(SwapInput),
}

fn calculate(request: DerivativesRequest) -> Result<(&'static str, Value), StatusCode> {
    match request {
        DerivativesRequest::Option(input) => Ok((
            "european_option",
            serde_json::to_value(black_scholes(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        )),
        DerivativesRequest::Forward(input) => Ok((
            "forward",
            json!({ "theoretical_value": forward_value(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)? }),
        )),
        DerivativesRequest::Future(input) => Ok((
            "future",
            json!({ "theoretical_value": futures_fair_value(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)? }),
        )),
        DerivativesRequest::InterestRateSwap(input) => Ok((
            "interest_rate_swap",
            json!({ "payer_npv": payer_swap_npv(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)? }),
        )),
    }
}

fn response(owner_uid: &str, kind: &str, result: Value) -> Value {
    json!({
        "owner_uid": owner_uid,
        "asset_class": "derivative",
        "instrument_type": kind,
        "model": "qoin-derivatives-v1",
        "classification": "research_estimate",
        "execution_authorized": false,
        "result": result
    })
}

pub(super) async fn price(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<DerivativesRequest>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    let (kind, result) = calculate(request)?;
    Ok(Json(response(&owner_uid, kind, result)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_api_returns_price_and_full_greeks() {
        let request: DerivativesRequest = serde_json::from_value(json!({
            "instrument_type":"option","kind":"call","spot":100.0,"strike":100.0,
            "time_years":1.0,"risk_free_rate":0.05,"dividend_yield":0.0,
            "volatility":0.2,"multiplier":100.0
        })).expect("tagged option request");
        let (kind, result) = calculate(request).expect("option pricing");
        assert_eq!(kind, "european_option");
        assert!(result["theoretical_price"].as_f64().unwrap() > 1044.0);
        assert!(result["delta"].as_f64().unwrap() > 50.0);
        assert!(result["gamma"].as_f64().unwrap() > 0.0);
        assert!(result["vega_per_vol_point"].as_f64().unwrap() > 0.0);
        assert!(result["theta_per_day"].as_f64().unwrap() < 0.0);
        assert!(result["rho_per_rate_point"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn forward_future_and_swap_requests_are_priced_by_their_tagged_models() {
        let forward: DerivativesRequest = serde_json::from_value(json!({
            "instrument_type":"forward","spot":100.0,"risk_free_rate":0.05,
            "dividend_yield":0.02,"time_years":1.0
        })).unwrap();
        let future: DerivativesRequest = serde_json::from_value(json!({
            "instrument_type":"future","spot":100.0,"risk_free_rate":0.05,
            "dividend_yield":0.02,"time_years":1.0,"storage_cost_rate":0.0
        })).unwrap();
        let swap: DerivativesRequest = serde_json::from_value(json!({
            "instrument_type":"interest_rate_swap","notional":1000000.0,
            "fixed_rate":0.04,"discount_factors":[0.96,0.92,0.88,0.84,0.80,0.76,0.72,0.68,0.64,0.60,0.56,0.52,0.48,0.44,0.40,0.36],
            "accrual_fractions":[1.0,1.0,1.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0],
            "periods":3
        })).unwrap();
        let (forward_kind, forward_value) = calculate(forward).unwrap();
        let (future_kind, future_value) = calculate(future).unwrap();
        let (swap_kind, swap_value) = calculate(swap).unwrap();
        assert_eq!(forward_kind, "forward");
        assert_eq!(future_kind, "future");
        assert_eq!(swap_kind, "interest_rate_swap");
        assert!(forward_value["theoretical_value"].as_f64().unwrap() > 100.0);
        assert_eq!(forward_value["theoretical_value"], future_value["theoretical_value"]);
        assert!(swap_value["payer_npv"].as_f64().is_some());
    }

    #[test]
    fn api_rejects_invalid_inputs_and_never_authorizes_execution() {
        let invalid: DerivativesRequest = serde_json::from_value(json!({
            "instrument_type":"option","kind":"put","spot":100.0,"strike":100.0,
            "time_years":0.0,"risk_free_rate":0.05,"dividend_yield":0.0,
            "volatility":0.2,"multiplier":1.0
        })).unwrap();
        assert_eq!(calculate(invalid).unwrap_err(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(calculate(DerivativesRequest::Forward(ForwardInput {
            spot: 100.0, risk_free_rate: 0.05, dividend_yield: 0.02, time_years: -1.0,
        })).unwrap_err(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(calculate(DerivativesRequest::Future(FuturesFairValueInput {
            spot: 100.0, risk_free_rate: 0.05, dividend_yield: 0.02, time_years: 1.0,
            storage_cost_rate: -0.01,
        })).unwrap_err(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(calculate(DerivativesRequest::InterestRateSwap(SwapInput {
            notional: 1_000_000.0, fixed_rate: 0.04, discount_factors: [0.96; 16],
            accrual_fractions: [1.0; 16], periods: 17,
        })).unwrap_err(), StatusCode::UNPROCESSABLE_ENTITY);
        let result = response("owner-1", "forward", json!({"theoretical_value": 101.0}));
        assert_eq!(result["classification"], "research_estimate");
        assert_eq!(result["execution_authorized"], false);
        assert_eq!(result["owner_uid"], "owner-1");
    }
}
