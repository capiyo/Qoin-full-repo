//! Authenticated derivatives research API. Outputs are model estimates, never broker quotes.
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use qoin_derivatives::{
    black_scholes, forward_value, futures_fair_value, payer_swap_npv,
    BlackScholesInput, ForwardInput, FuturesFairValueInput, SwapInput,
};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{handlers::authenticated_owner_uid, models::AppState};

#[derive(Debug, Deserialize)]
#[serde(tag = "instrument_type", rename_all = "snake_case")]
pub(super) enum DerivativesRequest {
    Option(BlackScholesInput),
    Forward(ForwardInput),
    Future(FuturesFairValueInput),
    InterestRateSwap(SwapInput),
}

pub(super) async fn price(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<DerivativesRequest>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    let (kind, result) = match request {
        DerivativesRequest::Option(input) => (
            "european_option",
            serde_json::to_value(black_scholes(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        ),
        DerivativesRequest::Forward(input) => (
            "forward",
            json!({ "theoretical_value": forward_value(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)? }),
        ),
        DerivativesRequest::Future(input) => (
            "future",
            json!({ "theoretical_value": futures_fair_value(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)? }),
        ),
        DerivativesRequest::InterestRateSwap(input) => (
            "interest_rate_swap",
            json!({ "payer_npv": payer_swap_npv(input).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)? }),
        ),
    };
    Ok(Json(json!({
        "owner_uid": owner_uid,
        "asset_class": "derivative",
        "instrument_type": kind,
        "model": "qoin-derivatives-v1",
        "classification": "research_estimate",
        "execution_authorized": false,
        "result": result
    })))
}
