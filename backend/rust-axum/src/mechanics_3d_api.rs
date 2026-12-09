//! Authenticated deterministic 3D mechanics simulation endpoint.
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use qoin_vector_motion::{simulate_3d, Motion3DConfig, Particle3DInput};
use serde::Deserialize;
use serde_json::{json, Value};
use crate::{handlers::authenticated_owner_uid, models::AppState};

#[derive(Debug, Deserialize)]
pub(super) struct Mechanics3DRequest {
    pub particles: Vec<Particle3DInput>,
    #[serde(default)]
    pub config: Option<Motion3DConfig>,
}

pub(super) async fn simulate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<Mechanics3DRequest>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    let config = request.config.unwrap_or_default();
    let particles = simulate_3d(&request.particles, config)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok(Json(json!({
        "owner_uid": owner_uid,
        "engine": "qoin-vector-motion-3d-v1",
        "schema_version": 1,
        "simulation_only": true,
        "execution_authorized": false,
        "iterations": config.iterations.clamp(1, 120),
        "particle_count": particles.len(),
        "particles": particles
    })))
}
