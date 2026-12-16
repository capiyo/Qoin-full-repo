//! Authenticated adaptive Mechanics schema discovery endpoint.
//!
//! This endpoint previews the exact variable intersection for an instrument and
//! provider capability set. It does not accept a trading decision or authorize
//! execution; the live provider adapters remain the source of production
//! capabilities and must call the same discovery function server-side.
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    adaptive_mechanics::{
        discover_adaptive_schema, InstrumentFeatureMetadata, ProviderVariableCapability,
    },
    handlers::authenticated_owner_uid,
    models::AppState,
};

#[derive(Debug, Deserialize)]
pub(super) struct DiscoverAdaptiveSchemaRequest {
    pub instrument: InstrumentFeatureMetadata,
    pub provider_capabilities: Vec<ProviderVariableCapability>,
}

pub(super) async fn discover(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<DiscoverAdaptiveSchemaRequest>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    let schema = discover_adaptive_schema(
        &request.instrument,
        &request.provider_capabilities,
    ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let schema_value = serde_json::to_value(schema)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(json!({
        "owner_uid": owner_uid,
        "engine": "funspot-adaptive-mechanics-v1",
        "schema_version": 2,
        "discovery_mode": "provider_capability_instrument_intersection",
        "preview_only": true,
        "execution_authorized": false,
        "schema": schema_value
    })))
}
