//! Authenticated adaptive Mechanics schema discovery and window learning API.
//!
//! Authenticated clients submit canonical instrument identifiers; the server
//! discovers provider capabilities from registered adapters. The persisted learner
//! stores bounded sufficient statistics and delayed feature/outcome samples, never raw rows.
use axum::{extract::{Query, State}, http::{HeaderMap, StatusCode}, Json};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{FindOneOptions, FindOptions, IndexOptions, ReplaceOptions},
    IndexModel,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    adaptive_mechanics::{
        evaluate_adaptive_snapshot, AdaptiveMechanicsConfig, AdaptiveRelationshipState,
        AdaptiveWindowSnapshot, InstrumentFeatureMetadata,
    },
    handlers::authenticated_owner_uid,
    market_instrument::{InstrumentDefinition, MarketClass},
    state_paced_backtest::{adaptive_schema_for_profile, market_profile_for_definition},
    adaptive_vector_hierarchy::{HierarchicalVectorSchema, HierarchicalVectorLearner, FeederMeasurement},
    models::AppState,
};

fn adaptive_account_scope_filter(
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
    venue_id: &str,
) -> Document {
    doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "instrument_id": instrument_id,
        "venue_id": venue_id,
    }
}

async fn require_canonical_instrument(
    state: &AppState,
    metadata: &InstrumentFeatureMetadata,
) -> Result<InstrumentDefinition, StatusCode> {
    let document = state.market_instrument_definitions
        .find_one(doc! {
            "instrument_id": &metadata.instrument_id,
            "venue_id": &metadata.venue_id,
        }, None)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let definition: InstrumentDefinition = mongodb::bson::from_document(document)
        .map_err(|_| StatusCode::CONFLICT)?;
    definition.validate().map_err(|_| StatusCode::CONFLICT)?;
    let expected_market_type = match &definition.market_class {
        MarketClass::Forex => "forex",
        MarketClass::Equity | MarketClass::Etf => "stocks",
        MarketClass::Future | MarketClass::Option | MarketClass::Forward | MarketClass::PerpetualSwap => "derivatives",
        MarketClass::CryptoSpot => "crypto",
        MarketClass::Index => "index",
        MarketClass::Commodity => "commodity",
        MarketClass::FixedIncome => "fixed_income",
    };
    if metadata.market_type != expected_market_type {
        return Err(StatusCode::CONFLICT);
    }
    Ok(definition)
}

#[derive(Debug, Deserialize)]
pub(super) struct DiscoverAdaptiveSchemaRequest {
    pub instrument: InstrumentFeatureMetadata,
}

pub(super) async fn discover(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<DiscoverAdaptiveSchemaRequest>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    // Discovery metadata must be anchored to the authoritative instrument registry;
    // authenticated clients cannot invent venue or market classifications.
    let definition = require_canonical_instrument(&state, &request.instrument).await?;
    let profile = market_profile_for_definition(&definition)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let schema = adaptive_schema_for_profile(
        profile,
        &definition.instrument_id,
        &definition.venue_id,
        &definition.native_symbol,
    ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    if schema.variables.is_empty() {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let schema_value = serde_json::to_value(&schema)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let schemas = state.database.collection::<Document>("adaptive_mechanics_schemas");
    let schema_index = IndexModel::builder()
        .keys(doc! {
            "owner_uid": 1_i32,
            "instrument_id": 1_i32,
            "venue_id": 1_i32,
            "schema_fingerprint": 1_i32,
        })
        .options(IndexOptions::builder().unique(true).build())
        .build();
    schemas.create_index(schema_index, None).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let schema_document = mongodb::bson::to_document(&schema)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let schema_filter = doc! {
        "owner_uid": &owner_uid,
        "instrument_id": &schema.instrument_id,
        "venue_id": &schema.venue_id,
        "schema_fingerprint": &schema.schema_fingerprint,
    };
    schemas.update_one(
        schema_filter,
        doc! {
            "$setOnInsert": {
                "owner_uid": &owner_uid,
                "instrument_id": &schema.instrument_id,
                "venue_id": &schema.venue_id,
                "schema_fingerprint": &schema.schema_fingerprint,
                "schema_version": 4_i32,
                "lifecycle_status": "discovered",
                "schema": schema_document,
                "discovered_at_ms": now_ms,
            },
            "$set": { "last_discovered_at_ms": now_ms },
        },
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let runs = state.database.collection::<Document>("adaptive_mechanics_discovery_runs");
    runs.insert_one(doc! {
        "owner_uid": &owner_uid,
        "instrument_id": &schema.instrument_id,
        "venue_id": &schema.venue_id,
        "schema_fingerprint": &schema.schema_fingerprint,
        "variable_count": schema.variables.len() as i64,
        "discovery_mode": "provider_capability_instrument_intersection",
        "discovered_at_ms": now_ms,
    }, None).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(json!({
        "owner_uid": owner_uid,
        "engine": "qoin-adaptive-mechanics-v1",
        "schema_version": 4,
        "discovery_mode": "provider_capability_instrument_intersection",
        "preview_only": false,
        "lifecycle_status": "discovered",
        "persisted": true,
        "execution_authorized": false,
        "schema": schema_value
    })))
}

#[derive(Debug, Deserialize)]
pub(super) struct ObserveAdaptiveWindowRequest {
    pub instrument: InstrumentFeatureMetadata,
    /// Must resolve to an active account linked to the authenticated owner.
    pub broker_id: String,
    pub account_id: String,
    pub snapshot: AdaptiveWindowSnapshot,
    #[serde(default)]
    pub config: Option<AdaptiveMechanicsConfig>,
    /// Causal instrument price observed at snapshot.event_time_cutoff_ms.
    #[serde(default)]
    pub reference_price: Option<f64>,
    /// Optional edge identity supplied by the lifecycle pipeline.
    #[serde(default)]
    pub edge_id: Option<String>,
    /// Optional explicit label horizon; otherwise use the learned decision horizon.
    #[serde(default)]
    pub outcome_horizon_ms: Option<i64>,
    /// Actual price observed at snapshot.event_time_cutoff_ms for maturing prior labels.
    #[serde(default)]
    pub observed_price: Option<f64>,
    /// Feeder schema is checked against the canonical mainstream schema and instrument.
    #[serde(default)]
    pub hierarchy_schema: Option<HierarchicalVectorSchema>,
    /// Point-in-time feeder measurements supplied by the selected provider data adapter.
    #[serde(default)]
    pub feeder_measurements: Vec<FeederMeasurement>,
}

//// Resolve edges already attached to a live provider position. Those edges
/// must wait for the immutable execution settlement outcome; forward-market
/// labels remain available only to decisions that were never executed.
async fn live_executed_edge_ids(
    state: &AppState,
    owner_uid: &str,
    broker_id: &str,
    account_id: &str,
    instrument_id: &str,
    venue_id: &str,
    edge_ids: &[String],
    candidate_decision_times: &std::collections::BTreeMap<String, std::collections::BTreeSet<i64>>,
) -> Result<std::collections::BTreeSet<(String, i64)>, StatusCode> {
    if edge_ids.is_empty() {
        return Ok(std::collections::BTreeSet::new());
    }
    let associations = state.database.collection::<Document>("live_position_timing_associations");
    let mut cursor = associations.find(doc! {
        "owner_uid": owner_uid,
        "broker_id": broker_id,
        "account_id": account_id,
        "instrument_id": instrument_id,
        "opening_edge_id": { "$in": edge_ids },
    }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let decisions = state.database.collection::<Document>("account_live_mechanics_decisions");
    let mut executed = std::collections::BTreeSet::new();
    while let Some(association) = cursor.try_next().await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? {
        let edge_id = association.get_str("opening_edge_id")
            .map_err(|_| StatusCode::CONFLICT)?;
        let decision_id = association.get_str("account_mechanics_decision_id")
            .map_err(|_| StatusCode::CONFLICT)?;
        let provider_position_id = association.get_str("provider_position_id")
            .map_err(|_| StatusCode::CONFLICT)?;
        let schema_fingerprint = association.get_str("schema_fingerprint")
            .map_err(|_| StatusCode::CONFLICT)?;
        let edge_generation = association.get_i64("edge_generation")
            .or_else(|_| association.get_i32("edge_generation").map(i64::from))
            .map_err(|_| StatusCode::CONFLICT)?;
        if edge_id.trim().is_empty() || decision_id.trim().is_empty()
            || provider_position_id.trim().is_empty() || schema_fingerprint.trim().is_empty()
            || edge_generation <= 0 {
            return Err(StatusCode::CONFLICT);
        }
        let decision = decisions.find_one(doc! {
            "_id": decision_id,
            "owner_uid": owner_uid,
            "broker_id": broker_id,
            "account_id": account_id,
            "instrument_id": instrument_id,
            "venue_id": venue_id,
            "schema_fingerprint": schema_fingerprint,
        }, None).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            .ok_or(StatusCode::CONFLICT)?;
        let decision_time_ms = decision.get_i64("event_time_ms")
            .map_err(|_| StatusCode::CONFLICT)?;
        let edge = decision.get_document("edge_lifecycle")
            .map_err(|_| StatusCode::CONFLICT)?;
        let decision_generation = edge.get_i64("generation")
            .or_else(|_| edge.get_i32("generation").map(i64::from)).ok();
        if edge.get_str("edge_id").ok() != Some(edge_id)
            || decision_generation != Some(edge_generation)
            || edge.get_str("schema_fingerprint").ok() != Some(schema_fingerprint)
            || !candidate_decision_times.get(edge_id)
                .is_some_and(|timestamps| timestamps.contains(&decision_time_ms)) {
            return Err(StatusCode::CONFLICT);
        }
        executed.insert((edge_id.to_owned(), decision_time_ms));
    }
    Ok(executed)
}
/// Evaluate using relationships from earlier windows, then learn from the
/// current completed window and persist only compact sufficient statistics.
/// The order is intentional: today's window cannot train its own decision.

#[derive(Debug, Deserialize)]
pub(super) struct AdaptiveTemporalHistoryQuery {
    pub instrument_id: String,
    pub venue_id: String,
    pub broker_id: String,
    pub account_id: String,
    pub before_ms: Option<i64>,
    pub limit: Option<i64>,
}

pub(super) async fn temporal_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdaptiveTemporalHistoryQuery>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    if query.instrument_id.trim().is_empty() || query.instrument_id.len() > 160
        || query.venue_id.trim().is_empty() || query.venue_id.len() > 120
        || query.broker_id.trim().is_empty() || query.broker_id.len() > 80
        || query.account_id.trim().is_empty() || query.account_id.len() > 160
        || query.before_ms.is_some_and(|value| value <= 0)
    { return Err(StatusCode::BAD_REQUEST); }
    let linked = state.broker_accounts.find_one(doc! {
        "owner_uid": &owner_uid, "broker_id": &query.broker_id,
        "account_id": &query.account_id, "status": "active"
    }, None).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if linked.is_none() { return Err(StatusCode::FORBIDDEN); }
    let selected = crate::routes::account_is_selected_for_market_data(
        &state.database, &owner_uid, &query.broker_id, &query.account_id,
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !selected { return Err(StatusCode::FORBIDDEN); }
    let limit = query.limit.unwrap_or(50).clamp(1, 100);
    let mut items = Vec::<Value>::new();

    // Owner-scoped research observations.
    let mut research_filter = doc! {
        "owner_uid": &owner_uid,
        "broker_id": &query.broker_id,
        "account_id": &query.account_id,
        "instrument_id": &query.instrument_id,
        "venue_id": &query.venue_id,
    };
    if let Some(before_ms) = query.before_ms {
        research_filter.insert("event_time_ms", doc! { "$lt": before_ms });
    }
    let research = state.database.collection::<Document>("adaptive_account_temporal_events");
    let options = FindOptions::builder()
        .sort(doc! { "event_time_ms": -1_i32 })
        .limit(limit)
        .build();
    let mut cursor = research.find(research_filter, Some(options)).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    while let Some(document) = cursor.try_next().await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        let value = mongodb::bson::from_document::<Value>(document)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        items.push(value);
    }

    // The authoritative live ingestion path persists the same temporal estimate
    // inside its compact market-signal history record. Return only temporal fields;
    // never expose the underlying signal snapshot or raw market observations here.
    let live_history = state.database.collection::<Document>("market_signal_history");
    let live_index = IndexModel::builder()
        .keys(doc! { "instrument_id": 1_i32, "venue_id": 1_i32, "event_ts_ms": -1_i32 })
        .build();
    live_history.create_index(live_index, None).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut live_filter = doc! {
        "owner_uid": &owner_uid,
        "broker_id": &query.broker_id,
        "account_id": &query.account_id,
        "instrument_id": &query.instrument_id,
        "venue_id": &query.venue_id,
        "strategy_version": "adaptive-mechanics-v1",
        "adaptive_mechanics.temporal": { "$exists": true },
    };
    if let Some(before_ms) = query.before_ms {
        live_filter.insert("event_ts_ms", doc! { "$lt": before_ms });
    }
    let live_options = FindOptions::builder()
        .sort(doc! { "event_ts_ms": -1_i32 })
        .limit(limit)
        .build();
    let mut live_cursor = live_history.find(live_filter, Some(live_options)).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    while let Some(document) = live_cursor.try_next().await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        let temporal_document = document.get_document("adaptive_mechanics")
            .and_then(|adaptive| adaptive.get_document("temporal"))
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let temporal = mongodb::bson::from_document::<Value>(temporal_document.clone())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let event_time_ms = document.get_i64("event_ts_ms")
            .or_else(|_| document.get_i32("event_ts_ms").map(i64::from))
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let edge_lifecycle = document.get_document("adaptive_mechanics")
            .ok()
            .and_then(|adaptive| adaptive.get_document("edge_lifecycle").ok())
            .and_then(|edge| mongodb::bson::from_document::<Value>(edge.clone()).ok());
        let action = document.get_str("decision").ok().unwrap_or("WAIT");
        let score = document.get_f64("score").ok();
        items.push(json!({
            "instrument_id": &query.instrument_id,
            "venue_id": &query.venue_id,
            "event_time_ms": event_time_ms,
            "temporal": temporal,
            "edge_lifecycle": edge_lifecycle,
            "action": action,
            "score": score,
            "source": "live_market_signal_history"
        }));
    }
    // Legacy/global instrument calibration is never returned to an account-scoped reader.
    let temporal_calibration: Option<serde_json::Value> = None;
    let edge_observations = state.database.collection::<Document>("adaptive_edge_observations");
    let mut edge_filter = doc! {
        "owner_uid": &owner_uid, "broker_id": &query.broker_id, "account_id": &query.account_id,
        "instrument_id": &query.instrument_id, "venue_id": &query.venue_id,
    };
    if let Some(before_ms) = query.before_ms {
        edge_filter.insert("event_time_ms", doc! { "$lt": before_ms });
    }
    let edge_options = FindOptions::builder()
        .sort(doc! { "event_time_ms": -1_i32 })
        .limit(limit)
        .build();
    let mut edge_cursor = edge_observations.find(edge_filter, Some(edge_options)).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut edge_history = Vec::new();
    while let Some(document) = edge_cursor.try_next().await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        edge_history.push(json!({
            "edge_id": document.get_str("edge_id").ok(),
            "generation": document.get_i64("generation").ok().or_else(|| document.get_i32("generation").ok().map(i64::from)),
            "instrument_id": document.get_str("instrument_id").ok(),
            "venue_id": document.get_str("venue_id").ok(),
            "event_time_ms": document.get_i64("event_time_ms").ok().or_else(|| document.get_i32("event_time_ms").ok().map(i64::from)),
            "data_availability_status": document.get_str("data_availability_status").ok(),
            "missed_observation_windows": document.get_i64("missed_observation_windows").ok().or_else(|| document.get_i32("missed_observation_windows").ok().map(i64::from)),
            "direction": document.get_str("direction").ok(),
            "originating_scale": document.get_str("originating_scale").ok(),
            "lifecycle_status": document.get_str("lifecycle_status").ok(),
            "strength": document.get_f64("strength").ok(),
            "maximum_strength": document.get_f64("maximum_strength").ok(),
            "peak_strength_at_ms": document.get_i64("peak_strength_at_ms").ok(),
            "maturity": document.get_f64("maturity").ok(),
            "decay_progression": document.get_f64("decay_progression").ok(),
            "estimated_remaining_validity_windows": document.get_i64("estimated_remaining_validity_windows").ok(),
            "dominant_scale": document.get_str("dominant_scale").ok(),
            "conflicting_scales": document.get_bool("conflicting_scales").ok(),
            "scales": document.get_array("scales").ok().and_then(|value| mongodb::bson::from_bson::<Value>(mongodb::bson::Bson::Array(value.clone())).ok()),
            "transitions": document.get_array("transitions").ok().and_then(|value| mongodb::bson::from_bson::<Value>(mongodb::bson::Bson::Array(value.clone())).ok()),
            "decision_eligible_at_ms": document.get_i64("decision_eligible_at_ms").ok(),
            "first_deterioration_at_ms": document.get_i64("first_deterioration_at_ms").ok(),
            "expired_at_ms": document.get_i64("expired_at_ms").ok(),
            "invalidated_at_ms": document.get_i64("invalidated_at_ms").ok(),
            "outcome": document.get_str("outcome").ok(),
            "outcome_available_at_ms": document.get_i64("outcome_available_at_ms").ok(),
            "calibration_version": document.get_str("calibration_version").ok(),
        }));
    }
    items.sort_by(|left, right| {
        right.get("event_time_ms").and_then(Value::as_i64)
            .cmp(&left.get("event_time_ms").and_then(Value::as_i64))
    });
    items.dedup_by(|left, right| {
        left.get("event_time_ms").and_then(Value::as_i64)
            == right.get("event_time_ms").and_then(Value::as_i64)
    });
    items.truncate(limit as usize);
    let next_before_ms = items.last()
        .and_then(|item| item.get("event_time_ms"))
        .and_then(Value::as_i64);
    let has_more = items.len() as i64 == limit;
    Ok(Json(json!({
        "items": items,
        "edge_observations": edge_history,
        "temporal_calibration": temporal_calibration,
        "next_before_ms": next_before_ms,
        "has_more": has_more,
        "execution_authorized": false
    })))
}

pub(super) async fn observe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<ObserveAdaptiveWindowRequest>,
) -> Result<Json<Value>, StatusCode> {
    // Caller-authored feature windows and feeder measurements are not an
    // authoritative source for adaptive learning. Only the trusted ingestion
    // service may use this legacy window API; live decisions use the canonical
    // provider reducer and provider_feeder_adapter boundary.
    if !crate::handlers::ledger_maintenance_token_authorized(&headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    if request.broker_id.trim().is_empty() || request.broker_id.len() > 80
        || request.account_id.trim().is_empty() || request.account_id.len() > 160
    { return Err(StatusCode::BAD_REQUEST); }
    let linked_account = state.broker_accounts.find_one(doc! {
        "owner_uid": &owner_uid, "broker_id": &request.broker_id,
        "account_id": &request.account_id, "status": "active"
    }, None).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if linked_account.is_none() { return Err(StatusCode::FORBIDDEN); }
    if request.broker_id != request.broker_id.trim().to_ascii_lowercase()
        || request.account_id != request.account_id.trim()
    { return Err(StatusCode::BAD_REQUEST); }
    let selected = crate::routes::account_is_selected_for_market_data(
        &state.database, &owner_uid, &request.broker_id, &request.account_id,
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !selected { return Err(StatusCode::FORBIDDEN); }
    let definition = require_canonical_instrument(&state, &request.instrument).await?;
    let profile = market_profile_for_definition(&definition)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let schema = adaptive_schema_for_profile(
        profile,
        &definition.instrument_id,
        &definition.venue_id,
        &definition.native_symbol,
    ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    if schema.variables.is_empty() {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    if request.snapshot.instrument_id != schema.instrument_id
        || request.snapshot.venue_id != schema.venue_id
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }

    // A separate scoped collection preserves legacy owner-only checkpoints unchanged.
    let collection = state.database.collection::<Document>("adaptive_mechanics_account_sessions");
    let unique_key = IndexModel::builder()
        .keys(doc! {
            "owner_uid": 1_i32,
            "broker_id": 1_i32,
            "account_id": 1_i32,
            "instrument_id": 1_i32,
            "venue_id": 1_i32,
            "schema_fingerprint": 1_i32,
        })
        .options(IndexOptions::builder().unique(true).build())
        .build();
    collection.create_index(unique_key, None).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let mut filter = adaptive_account_scope_filter(
        &owner_uid, &request.broker_id, &request.account_id,
        &schema.instrument_id, &schema.venue_id,
    );
    filter.insert("schema_fingerprint", schema.schema_fingerprint.clone());
    filter.insert("schema_version", 4_i32);
    let mut stored = collection.find_one(filter.clone(), None).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    // Reuse the latest owner-scoped checkpoint when the provider schema changes.
    if stored.is_none() {
        // Migrate schema versions only within this exact account scope.
        let migration_filter = adaptive_account_scope_filter(
            &owner_uid, &request.broker_id, &request.account_id,
            &schema.instrument_id, &schema.venue_id,
        );
        let options = FindOneOptions::builder()
            .sort(doc! { "updated_at_ms": -1_i32 })
            .build();
        stored = collection.find_one(migration_filter, Some(options)).await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if let Some(document) = stored.as_ref() {
            let id = document.get("_id").cloned().ok_or(StatusCode::CONFLICT)?;
            filter = doc! { "_id": id };
        }
    }
    let (mut relationships, expected_revision, is_new) = if let Some(document) = stored.clone() {
        let state_document = document.get_document("relationship_state")
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .clone();
        let restored: AdaptiveRelationshipState = mongodb::bson::from_document(state_document)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let restored = match restored.normalized_for_schema(&schema) {
            Ok(normalized) => normalized,
            Err(_) => {
                let previous_schema_document = document.get_document("schema")
                    .map_err(|_| StatusCode::CONFLICT)?
                    .clone();
                let previous_schema = mongodb::bson::from_document::<
                    crate::adaptive_mechanics::AdaptiveVariableSchema
                >(previous_schema_document).map_err(|_| StatusCode::CONFLICT)?;
                let restored_previous = restored.normalized_for_schema(&previous_schema)
                    .map_err(|_| StatusCode::CONFLICT)?;
                restored_previous.migrate_to_schema(&previous_schema, &schema)
                    .map_err(|_| StatusCode::CONFLICT)?
            }
        };
        let revision = document.get_i64("checkpoint_revision")
            .or_else(|_| document.get_i32("checkpoint_revision").map(i64::from))
            .map_err(|_| StatusCode::CONFLICT)?;
        (restored, revision, false)
    } else {
        (
            AdaptiveRelationshipState::new(&schema)
                .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?,
            0_i64,
            true,
        )
    };

    // Build the feeder inventory from the trusted server-side adapter mapping.
    // A request may carry measurements, but it cannot redefine feeder identities,
    // sources, scales or normalization rules.
    let canonical_hierarchy_schema =
        crate::provider_feeder_adapter::schema_for_adaptive_variables(&schema);
    relationships.register_provider_feeders(&schema, &canonical_hierarchy_schema)
        .map_err(|_| StatusCode::CONFLICT)?;

    // Live-executed edges are excluded from forward-price maturity. Preserve
    // their exact captured directional sample until the reconciled execution
    // outbox supplies the account-currency result. An association read failure
    // fails closed: no pending label is matured on this request.
    let mut candidate_decision_times = std::collections::BTreeMap::<
        String, std::collections::BTreeSet<i64>,
    >::new();
    for sample in &relationships.pending_directional_outcomes {
        if let Some(edge_id) = sample.edge_id.as_ref() {
            candidate_decision_times.entry(edge_id.clone()).or_default()
                .insert(sample.decision_ts_ms);
        }
    }
    let candidate_edge_ids = candidate_decision_times.keys().cloned().collect::<Vec<_>>();
    let executed_edge_ids = live_executed_edge_ids(
        &state, &owner_uid, &request.broker_id, &request.account_id,
        &schema.instrument_id, &schema.venue_id, &candidate_edge_ids,
        &candidate_decision_times,
    ).await?;
    let mut held_for_execution = Vec::new();
    if !executed_edge_ids.is_empty() {
        let mut forward_research = Vec::with_capacity(relationships.pending_directional_outcomes.len());
        for sample in std::mem::take(&mut relationships.pending_directional_outcomes) {
            if sample.edge_id.as_ref().is_some_and(|edge| executed_edge_ids.contains(&(edge.clone(), sample.decision_ts_ms))) {
                held_for_execution.push(sample);
            } else {
                forward_research.push(sample);
            }
        }
        relationships.pending_directional_outcomes = forward_research;
    }

    // Mature never-executed research decisions only against a price explicitly
    // observed at this window's event-time boundary.
    let matured_directional_outcomes = if let Some(observed_price) = request.observed_price {
        relationships.mature_directional_outcomes(
            &schema,
            request.snapshot.event_time_cutoff_ms,
            observed_price,
        ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?
    } else {
        0
    };
    if !held_for_execution.is_empty() {
        let mut retained = std::mem::take(&mut relationships.pending_directional_outcomes);
        held_for_execution.append(&mut retained);
        held_for_execution.sort_by_key(|sample| sample.decision_ts_ms);
        relationships.pending_directional_outcomes = held_for_execution;
    }

    // The hierarchical learner shares the exact account/instrument checkpoint.
    // Schema coordinates must correspond to the server-discovered mainstream keys;
    // source equality is checked again for every individual feeder observation.
    let mut hierarchy_result = if let Some(requested_hierarchy_schema) = request.hierarchy_schema.as_ref() {
        let hierarchy_schema = &canonical_hierarchy_schema;
        if requested_hierarchy_schema != hierarchy_schema {
            return Err(StatusCode::CONFLICT);
        }
        hierarchy_schema.validate().map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        let hierarchy_mainstream_keys = hierarchy_schema.mainstreams.iter()
            .map(|mainstream| mainstream.key.as_str()).collect::<Vec<_>>();
        let adaptive_mainstream_keys = schema.variables.iter()
            .map(|variable| variable.key.as_str()).collect::<Vec<_>>();
        if hierarchy_schema.instrument_id != schema.instrument_id
            || hierarchy_schema.venue_id != schema.venue_id
            || hierarchy_schema.market_type != schema.market_type
            || hierarchy_mainstream_keys != adaptive_mainstream_keys
            || hierarchy_schema.fingerprint.trim().is_empty()
        { return Err(StatusCode::CONFLICT); }
        let mut hierarchy = if let Some(document) = stored.as_ref() {
            if let Ok(state_document) = document.get_document("hierarchy_state") {
                let stored_state: HierarchicalVectorLearner = mongodb::bson::from_document(
                    state_document.clone(),
                ).map_err(|_| StatusCode::CONFLICT)?;
                let bytes = serde_json::to_vec(&stored_state)
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                match HierarchicalVectorLearner::restore(hierarchy_schema, &bytes) {
                    Ok(state) => state,
                    Err(_) => {
                        let previous_schema_document = document.get_document("hierarchy_schema")
                            .map_err(|_| StatusCode::CONFLICT)?.clone();
                        let previous_schema = mongodb::bson::from_document::<HierarchicalVectorSchema>(
                            previous_schema_document,
                        ).map_err(|_| StatusCode::CONFLICT)?;
                        let previous_state = HierarchicalVectorLearner::restore(&previous_schema, &bytes)
                            .map_err(|_| StatusCode::CONFLICT)?;
                        previous_state.migrate_to_schema(&previous_schema, hierarchy_schema)
                            .map_err(|_| StatusCode::CONFLICT)?
                    }
                }
            } else {
                HierarchicalVectorLearner::new(hierarchy_schema)
                    .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?
            }
        } else {
            HierarchicalVectorLearner::new(hierarchy_schema)
                .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?
        };
        let direct_measurements = hierarchy_schema.mainstreams.iter()
            .filter(|mainstream| mainstream.feeders.is_empty())
            .filter_map(|mainstream| {
                let observation = request.snapshot.variables.iter()
                    .find(|observation| observation.key == mainstream.key)?;
                let normalized_value = observation.value
                    .map(|direction| ((direction.clamp(-1.0, 1.0) + 1.0) * 0.5));
                Some(crate::adaptive_vector_hierarchy::DirectMainstreamMeasurement {
                    key: mainstream.key.clone(),
                    normalized_value,
                    quality: if normalized_value.is_some() { observation.quality } else { 0.0 },
                    source: observation.source.clone(),
                    event_time_ms: observation.event_time_ms,
                    available_at_ms: observation.available_at_ms,
                })
            }).collect::<Vec<_>>();
        let snapshot = hierarchy.observe_with_direct_measurements(
            hierarchy_schema,
            request.snapshot.event_time_cutoff_ms,
            &request.feeder_measurements,
            &direct_measurements,
        ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        relationships.observe_provider_feeder_snapshot(&schema, hierarchy_schema, &snapshot)
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        Some((hierarchy_schema.clone(), hierarchy, snapshot))
    } else if request.feeder_measurements.is_empty() {
        None
    } else {
        return Err(StatusCode::BAD_REQUEST);
    };

    // Mature only the feeder vector saved with the matching prior edge decision.
    // Current-window measurements are never substituted for historical features.
    if let Some((hierarchy_schema, learner, hierarchy_snapshot)) = hierarchy_result.as_mut() {
        for evidence in relationships.directional_outcome_evidence.iter()
            .filter(|evidence| evidence.available_at_ms == request.snapshot.event_time_cutoff_ms
                && !executed_edge_ids.contains(&(evidence.edge_id.clone(), evidence.decision_ts_ms))) {
            let net_directional_bps = evidence.gross_directional_move_bps - evidence.transaction_cost_bps;
            let signed_outcome = (net_directional_bps / 25.0).tanh();
            learner.mature_edge_outcome(
                hierarchy_schema,
                &evidence.edge_id,
                evidence.decision_ts_ms,
                evidence.available_at_ms,
                signed_outcome,
            ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        }
        relationships.sync_provider_feeder_learning_state(&schema, hierarchy_schema, learner)
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        // Return the newly matured relationship lifecycle/evidence with the
        // current snapshot. The current vector values were calculated before
        // maturation, so newly activated links can only affect the next bar.
        hierarchy_snapshot.feeder_relationship_states =
            learner.feeder_relationships.values().cloned().collect();
        hierarchy_snapshot.mainstream_relationship_states =
            learner.mainstream_relationships.values().cloned().collect();
    }

    // Feed the same hierarchy snapshot into the existing adaptive decision learner.
    // An unavailable feeder aggregate remains missing; never fall back to a caller-
    // supplied mainstream value when its provider feeder group has no evidence.
    let mut effective_snapshot = request.snapshot.clone();
    if let Some((_, _, hierarchy_snapshot)) = hierarchy_result.as_ref() {
        for mainstream in &hierarchy_snapshot.mainstreams {
            // Every mainstream, including a direct-only node, receives the
            // previously validated incoming network influences. Feeder-backed
            // values originate from their feeder network; direct-only values
            // originate from their canonical observation.
            if let Some(observation) = effective_snapshot.variables.iter_mut()
                .find(|observation| observation.key == mainstream.key)
            {
                observation.value = mainstream.directional_value
                    .map(|direction| direction.clamp(-1.0, 1.0));
                observation.quality = if observation.value.is_some() {
                    mainstream.coverage.clamp(0.0, 1.0)
                } else { 0.0 };
                observation.source = mainstream.direct_source.clone()
                    .unwrap_or_else(|| format!("adaptive_hierarchy:{}", mainstream.key));
                observation.event_time_ms = mainstream.event_time_ms
                    .unwrap_or(request.snapshot.event_time_cutoff_ms);
                observation.available_at_ms = mainstream.available_at_ms
                    .unwrap_or(request.snapshot.event_time_cutoff_ms);
            }
        }
    }

    let config = request.config.unwrap_or_default();
    let decision = evaluate_adaptive_snapshot(
        &schema,
        &relationships,
        &effective_snapshot,
        &config,
    ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;

    // Queue the exact vector that produced this decision. It remains pending
    // until a later event supplies a price at or beyond the label horizon.
    let queued_directional_outcome = if decision.evidence_readiness.ready
        && request.reference_price.is_some()
        && request.snapshot.spread_bps.is_some()
        && request.snapshot.spread_age_ms.is_some_and(|age| (0..=30_000).contains(&age))
    {
        let relationship_fingerprint = crate::edge_lifecycle::relationship_fingerprint(&decision);
        let edge_filter = doc! {
            "instrument_id": &schema.instrument_id,
            "venue_id": &request.snapshot.venue_id,
            "schema_fingerprint": &schema.schema_fingerprint,
            "model_version": crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION,
            "relationship_fingerprint": &relationship_fingerprint,
            "direction": decision.action.to_ascii_lowercase(),
            "event_time_ms": request.snapshot.event_time_cutoff_ms,
            "lifecycle_status": "DECISION_ELIGIBLE",
        };
        let edge_observation = state.database
            .collection::<Document>("adaptive_edge_observations")
            .find_one(edge_filter, None).await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if let Some(edge_observation) = edge_observation {
            let edge_id = edge_observation.get_str("edge_id")
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?.to_owned();
            if request.edge_id.as_deref().is_some_and(|provided| provided != edge_id) {
                return Err(StatusCode::CONFLICT);
            }
            let horizon_ms = request.outcome_horizon_ms.unwrap_or_else(|| {
                crate::adaptive_mechanics::ADAPTIVE_WINDOW_DURATION_MS.saturating_mul(
                    decision.temporal.decision_horizon_windows.clamp(1, 288) as i64,
                )
            });
            relationships.record_directional_decision(
                &schema,
                &effective_snapshot,
                &decision,
                &edge_id,
                request.reference_price.unwrap_or_default(),
                horizon_ms,
            ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
            true
        } else {
            false
        }
    } else {
        false
    };

    // Capture the exact normalized feeder coordinates for this edge. The learner
    // will consume them only after the existing adaptive label matures.
    if queued_directional_outcome {
        if let Some((_, learner, hierarchy_snapshot)) = hierarchy_result.as_mut() {
            if let Some(pending) = relationships.pending_directional_outcomes.last() {
                if let Some(edge_id) = pending.edge_id.as_deref() {
                    let feeder_values = hierarchy_snapshot.feeders.iter()
                        .filter(|feeder| feeder.status == crate::adaptive_vector_hierarchy::FeederStatus::Available
                            && feeder.quality.is_finite() && feeder.quality > 0.0)
                        .filter_map(|feeder| feeder.normalized_value
                            .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
                            .map(|value| (feeder.key.clone(), value)))
                        .collect::<std::collections::BTreeMap<_, _>>();
                    // Use the post-relationship mainstream output that was fed
                    // into this decision, not the pre-network base coordinate.
                    let mainstream_values = hierarchy_snapshot.mainstreams.iter()
                        .filter_map(|mainstream| mainstream.directional_value
                            .filter(|value| value.is_finite() && (-1.0..=1.0).contains(value))
                            .map(|value| (mainstream.key.clone(), value)))
                        .collect::<std::collections::BTreeMap<_, _>>();
                    let market_value = hierarchy_snapshot.market_directional_value
                        .filter(|value| value.is_finite() && (-1.0..=1.0).contains(value));
                    if !feeder_values.is_empty() || !mainstream_values.is_empty() || market_value.is_some() {
                        learner.queue_edge_outcome_with_source_snapshot(
                            edge_id,
                            pending.decision_ts_ms,
                            feeder_values,
                            mainstream_values,
                            market_value,
                            hierarchy_snapshot.source_layer_values.clone(),
                            hierarchy_snapshot.source_event_time_ms,
                        ).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
                    }
                }
            }
        }
    }

    // Decision first, observation second: every completed bar advances causal
    // chronology, including an all-missing bar. Missing values remain None.
    relationships.observe_window(&schema, &effective_snapshot)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;

    // Lifecycle status mirrors the same evidence result returned to live and backtest callers.
    let lifecycle_status = if schema.variables.is_empty() {
        "discovered"
    } else if decision.coverage < config.minimum_coverage {
        "degraded"
    } else if decision.evidence_readiness.ready {
        "active"
    } else {
        "not_ready"
    };
    let schemas = state.database.collection::<Document>("adaptive_mechanics_schemas");
    let lifecycle_filter = doc! {
        "owner_uid": &owner_uid,
        "instrument_id": &schema.instrument_id,
        "venue_id": &schema.venue_id,
        "schema_fingerprint": &schema.schema_fingerprint,
    };
    let previous_schema = schemas.find_one(lifecycle_filter.clone(), None).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let previous_status = previous_schema.as_ref()
        .and_then(|document| document.get_str("lifecycle_status").ok())
        .unwrap_or("discovered")
        .to_owned();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let superseded = if lifecycle_status == "active" {
        schemas.update_many(
            doc! {
                "owner_uid": &owner_uid,
                "instrument_id": &schema.instrument_id,
                "venue_id": &schema.venue_id,
                "schema_fingerprint": { "$ne": &schema.schema_fingerprint },
                "lifecycle_status": "active",
            },
            doc! { "$set": {
                "lifecycle_status": "retired",
                "retired_at_ms": now_ms,
                "retirement_reason": "superseded_by_validated_schema",
                "updated_at_ms": now_ms,
            }},
            None,
        ).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.modified_count
    } else {
        0
    };
    let lifecycle_schema_document = mongodb::bson::to_document(&schema)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    schemas.update_one(
        lifecycle_filter,
        doc! { "$set": {
            "schema_version": 4_i32,
            "schema": lifecycle_schema_document,
            "lifecycle_status": lifecycle_status,
            "lifecycle_reason": &decision.reason,
            "last_coverage": decision.coverage,
            "last_observed_at_ms": now_ms,
            "updated_at_ms": now_ms,
        }},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if previous_status != lifecycle_status || superseded > 0 {
        let events = state.database.collection::<Document>("adaptive_mechanics_lifecycle_events");
        events.insert_one(doc! {
            "owner_uid": &owner_uid,
            "instrument_id": &schema.instrument_id,
            "venue_id": &schema.venue_id,
            "schema_fingerprint": &schema.schema_fingerprint,
            "from_status": previous_status,
            "to_status": lifecycle_status,
            "reason": &decision.reason,
            "superseded_schema_count": superseded as i64,
            "event_time_ms": now_ms,
        }, None).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }

    let schema_document = mongodb::bson::to_document(&schema)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let relationship_document = mongodb::bson::to_document(&relationships)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let checkpoint = doc! {
        "owner_uid": &owner_uid,
        "broker_id": &request.broker_id,
        "account_id": &request.account_id,
        "instrument_id": &schema.instrument_id,
        "venue_id": &schema.venue_id,
        "schema_fingerprint": &schema.schema_fingerprint,
        "schema_version": 4_i32,
        "schema": schema_document,
        "relationship_state": relationship_document,
        "hierarchy_schema": hierarchy_result.as_ref().map(|(schema, _, _)| mongodb::bson::to_document(schema))
            .transpose().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        "hierarchy_state": hierarchy_result.as_ref().map(|(_, learner, _)| {
            mongodb::bson::to_document(learner).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
        }).transpose()?,
        "hierarchy_snapshot": hierarchy_result.as_ref().map(|(_, _, snapshot)| mongodb::bson::to_document(snapshot))
            .transpose().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        "temporal_state": mongodb::bson::to_document(&decision.temporal)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        "last_window_end_ms": request.snapshot.event_time_cutoff_ms,
        "checkpoint_revision": expected_revision.saturating_add(1),
        "updated_at_ms": chrono::Utc::now().timestamp_millis(),
    };
    let write_filter = if is_new {
        filter
    } else {
        let mut optimistic_filter = filter;
        optimistic_filter.insert("checkpoint_revision", expected_revision);
        optimistic_filter
    };
    let write_result = collection.replace_one(
        write_filter,
        checkpoint,
        Some(ReplaceOptions::builder().upsert(is_new).build()),
    ).await.map_err(|error| {
        if error.to_string().contains("E11000") {
            StatusCode::CONFLICT
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    })?;
    if !is_new && write_result.matched_count != 1 {
        return Err(StatusCode::CONFLICT);
    }

    // Compact, idempotent temporal audit events retain estimates and lifecycle
    // transitions without persisting raw market observations.
    // Keep pre-account temporal records intact; account-specific labels live separately.
    let temporal_events = state.database.collection::<Document>("adaptive_account_temporal_events");
    let temporal_index = IndexModel::builder()
        .keys(doc! { "owner_uid": 1_i32, "broker_id": 1_i32, "account_id": 1_i32,
            "instrument_id": 1_i32, "venue_id": 1_i32, "event_time_ms": 1_i32 })
        .options(IndexOptions::builder().unique(true).build())
        .build();
    temporal_events.create_index(temporal_index, None).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    temporal_events.update_one(
        doc! {
            "owner_uid": &owner_uid, "broker_id": &request.broker_id,
            "account_id": &request.account_id,
            "instrument_id": &schema.instrument_id, "venue_id": &schema.venue_id,
            "event_time_ms": request.snapshot.event_time_cutoff_ms,
        },
        doc! { "$setOnInsert": {
            "owner_uid": &owner_uid, "broker_id": &request.broker_id,
            "account_id": &request.account_id,
            "instrument_id": &schema.instrument_id,
            "venue_id": &schema.venue_id,
            "schema_fingerprint": &schema.schema_fingerprint,
            "event_time_ms": request.snapshot.event_time_cutoff_ms,
            "temporal": mongodb::bson::to_document(&decision.temporal)
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
            "action": &decision.action,
            "score": decision.score,
            "model_version": crate::adaptive_mechanics::ADAPTIVE_MECHANICS_MODEL_VERSION,
            "raw_market_data_persisted": false,
        }},
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build()),
    ).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let hierarchy_value = hierarchy_result.as_ref().map(|(hierarchy_schema, learner, snapshot)| json!({
        "schema_fingerprint": hierarchy_schema.fingerprint,
        "observations": learner.observations,
        "feeder_count": learner.feeder_keys.len(),
        "mainstream_count": learner.mainstream_keys.len(),
        "layer_keys": snapshot.layer_keys,
        "normalized_snapshot": snapshot,
        "persisted_in_same_account_checkpoint": true
    }));
    let mut decision_value = serde_json::to_value(&decision)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if let (Some(hierarchy), Some(decision_object)) =
        (hierarchy_value.as_ref(), decision_value.as_object_mut()) {
        // Mechanics consumers receive the same persisted hierarchy alongside
        // the exact decision features; the top-level field remains for clients
        // that consume the account checkpoint envelope directly.
        decision_object.insert("hierarchy".to_owned(), hierarchy.clone());
    }
    Ok(Json(json!({
        "owner_uid": owner_uid,
        "engine": "qoin-adaptive-mechanics-v1",
        "schema_version": 2,
        "decision": decision_value,
        "hierarchy": hierarchy_value,
        "learner": {
            "observations_after_update": relationships.observations,
            "directional_outcomes_matured": matured_directional_outcomes,
            "directional_outcomes_pending": relationships.pending_directional_outcomes.len(),
            "directional_outcome_queued": queued_directional_outcome,
            "directional_weights": relationships.directional_weights,
            "directional_weight_observations": relationships.directional_weight_observations,
            "variable_count": schema.variables.len(),
            "schema_fingerprint": schema.schema_fingerprint,
            "last_window_end_ms": relationships.last_window_end_ms,
            "lifecycle_status": lifecycle_status,
            "lifecycle_reason": &decision.reason,
            "superseded_schema_count": superseded
        },
        "raw_market_data_persisted": false,
        "execution_authorized": false
    })))
}

#[derive(Debug, Deserialize)]
pub(super) struct HierarchySnapshotQuery {
    pub instrument_id: String,
    pub venue_id: String,
    pub broker_id: String,
    pub account_id: String,
    pub workflow_id: String,
}

/// Read the latest provider-fed hierarchy for an authorized market-data account.
/// Workflow keys are owner-scoped except the shared live market learner, which
/// still requires a currently selected linked account for this venue.
pub(super) async fn hierarchy_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HierarchySnapshotQuery>,
) -> Result<Json<Value>, StatusCode> {
    let owner_uid = authenticated_owner_uid(&state, &headers).await?;
    if query.instrument_id.trim().is_empty() || query.venue_id.trim().is_empty()
        || query.broker_id.trim().is_empty() || query.account_id.trim().is_empty()
        || query.workflow_id.trim().is_empty() || query.workflow_id.len() > 512
    { return Err(StatusCode::BAD_REQUEST); }
    let linked = state.broker_accounts.find_one(doc! {
        "owner_uid": &owner_uid, "broker_id": &query.broker_id,
        "account_id": &query.account_id, "status": "active"
    }, None).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if linked.is_none() { return Err(StatusCode::FORBIDDEN); }
    let selected = crate::routes::account_is_selected_for_market_data(
        &state.database, &owner_uid, &query.broker_id, &query.account_id,
    ).await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !selected { return Err(StatusCode::FORBIDDEN); }
    let definition = state.market_instrument_definitions.find_one(doc! {
        "instrument_id": &query.instrument_id, "venue_id": &query.venue_id
    }, None).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let definition: InstrumentDefinition = mongodb::bson::from_document(definition)
        .map_err(|_| StatusCode::CONFLICT)?;
    definition.validate().map_err(|_| StatusCode::CONFLICT)?;
    let live_key = format!("live:{}:{}", query.venue_id, definition.native_symbol);
    let owner_key = format!("appheader-poke:{owner_uid}:{}:{}", query.venue_id, definition.native_symbol);
    let card_prefix = format!("card-poke:{owner_uid}|");
    let scanner_prefix = format!("scanner-paper:{owner_uid}|");
    let authorized_workflow = query.workflow_id == live_key
        || query.workflow_id == owner_key
        || query.workflow_id.starts_with(&card_prefix)
        || query.workflow_id.starts_with(&scanner_prefix);
    if !authorized_workflow { return Err(StatusCode::FORBIDDEN); }
    let collection = state.database.collection::<Document>("adaptive_vector_hierarchy_checkpoints");
    let document = collection.find_one(doc! {
        "workflow_id": &query.workflow_id,
        "instrument_id": &query.instrument_id,
        "venue_id": &query.venue_id,
    }, None).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let snapshot = document.get_document("latest_snapshot")
        .map_err(|_| StatusCode::CONFLICT)?;
    let schema = document.get_document("schema").map_err(|_| StatusCode::CONFLICT)?;
    Ok(Json(json!({
        "workflow_id": query.workflow_id,
        "instrument_id": query.instrument_id,
        "venue_id": query.venue_id,
        "schema": mongodb::bson::from_document::<Value>(schema.clone())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        "snapshot": mongodb::bson::from_document::<Value>(snapshot.clone())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        "last_event_ts_ms": document.get_i64("last_event_ts_ms").ok(),
        "last_event_id": document.get_str("last_event_id").ok(),
        "execution_authorized": false
    })))
}



#[cfg(test)]
mod adaptive_account_scope_tests {
    use super::*;

    #[test]
    fn checkpoint_scope_isolated_by_owner_broker_account_instrument_and_venue() {
        let base = adaptive_account_scope_filter(
            "owner-a", "binance", "account-a", "instrument-a", "binance",
        );
        let variants = [
            adaptive_account_scope_filter("owner-b", "binance", "account-a", "instrument-a", "binance"),
            adaptive_account_scope_filter("owner-a", "alpaca", "account-a", "instrument-a", "binance"),
            adaptive_account_scope_filter("owner-a", "binance", "account-b", "instrument-a", "binance"),
            adaptive_account_scope_filter("owner-a", "binance", "account-a", "instrument-b", "binance"),
            adaptive_account_scope_filter("owner-a", "binance", "account-a", "instrument-a", "alpaca"),
        ];
        assert!(variants.iter().all(|filter| filter != &base));
        assert_eq!(base.len(), 5);
        assert!(base.contains_key("owner_uid"));
        assert!(base.contains_key("broker_id"));
        assert!(base.contains_key("account_id"));
        assert!(base.contains_key("instrument_id"));
        assert!(base.contains_key("venue_id"));
    }
}
