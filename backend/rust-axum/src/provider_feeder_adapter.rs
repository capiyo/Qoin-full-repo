//! Provider-ingestion adapter for hierarchical feeder measurements.
//!
//! Values are read only from the accepted, canonical SymbolState produced by
//! the provider event reducer. A missing field stays unavailable; no feeder is
//! synthesized from a mainstream variable or from a neutral default.
use crate::{adaptive_vector_hierarchy::{FeederDefinition, FeederMeasurement, FeederStatus, HierarchicalVectorLearner, HierarchicalVectorSchema, Normalization, MainstreamDefinition}, models::{MarketEvent, SymbolState}};
use mongodb::{bson::{doc, Document}, options::FindOneOptions, Collection};

#[derive(Clone, Copy)]
struct SourceValue {
    value: Option<f64>,
    observed_at_ms: Option<i64>,
    quality: f64,
    max_age_ms: i64,
    status: FeederStatus,
}

fn source_value(source: &str, state: &SymbolState) -> Option<SourceValue> {
    let (value, timestamp, max_age_ms) = match source {
        "symbol_state.ewma_abs_return" => (
            (state.recent_return_observations.len() > 1).then_some(state.ewma_abs_return),
            state.last_price_ts_ms, 60_000,
        ),
        "symbol_state.session_momentum" => {
            let cutoff = state.last_event_ts_ms.unwrap_or_default();
            let window_start_ms = cutoff.saturating_sub(60 * 60 * 1_000);
            let mut cumulative_return = 0.0;
            let mut count = 0usize;
            let mut first = None;
            let mut latest = None;
            for (timestamp, log_return) in &state.recent_return_observations {
                if *timestamp >= window_start_ms && *timestamp <= cutoff && log_return.is_finite() {
                    first.get_or_insert(*timestamp);
                    latest = Some(*timestamp);
                    cumulative_return += *log_return;
                    count += 1;
                }
            }
            match (count, first, latest) {
                (n, Some(first_ts), Some(last_ts)) if n >= 2
                    && last_ts.saturating_sub(first_ts) >= 15 * 60 * 1_000 =>
                    (Some(cumulative_return / 0.02), Some(last_ts), 60 * 60 * 1_000),
                _ => (None, None, 60 * 60 * 1_000),
            }
        },
        "symbol_state.spread_bps" => (state.spread_bps, state.last_book_ts_ms, 30_000),
        "symbol_state.liquidity_imbalance" => (
            state.liquidity_available.then_some(state.liquidity_imbalance),
            state.last_book_ts_ms, 30_000,
        ),
        "symbol_state.order_flow_imbalance" => (
            (state.classified_trade_size > 0.0).then_some(state.order_flow_imbalance),
            state.last_signed_trade_ts_ms, 60_000,
        ),
        "symbol_state.signed_quote_flow" => (
            (state.classified_trade_size > 0.0).then_some(state.signed_quote_flow),
            state.last_signed_trade_ts_ms, 60_000,
        ),
        "symbol_state.event_intensity" => (
            (state.event_count > 0).then_some(state.event_intensity),
            state.last_event_ts_ms, 60_000,
        ),
        "symbol_state.funding_rate" => (state.funding_rate, state.last_funding_ts_ms, 900_000),
        "symbol_state.open_interest_change" => (
            state.last_open_interest_change_ts_ms
                .filter(|_| state.open_interest.is_some())
                .map(|_| state.open_interest_change),
            state.last_open_interest_change_ts_ms, 300_000,
        ),
        "symbol_state.liquidation_pressure" => (
            state.last_liquidation_ts_ms.map(|_| state.liquidation_pressure),
            state.last_liquidation_ts_ms, 60_000,
        ),
        "symbol_state.basis_bps" => (
            state.basis_bps,
            state.last_price_ts_ms, 30_000,
        ),
        source if source.starts_with("unavailable:") => (None, None, 0),
        _ => return None,
    };
    let source_range_valid = match source {
        "symbol_state.ewma_abs_return" | "symbol_state.event_intensity" =>
            value.is_none_or(|raw| raw >= 0.0),
        "symbol_state.spread_bps" =>
            value.is_none_or(|raw| raw >= 0.0),
        "symbol_state.liquidity_imbalance" | "symbol_state.order_flow_imbalance" =>
            value.is_none_or(|raw| (-1.0..=1.0).contains(&raw)),
        _ => true,
    };
    let status = if source.starts_with("unavailable:") {
        FeederStatus::Unsupported
    } else if !state.state_quality.is_finite() || !source_range_valid {
        FeederStatus::Invalid
    } else {
        match value {
            Some(raw) if !raw.is_finite() => FeederStatus::Invalid,
            Some(_) if timestamp.is_none() => FeederStatus::Invalid,
            Some(_) => FeederStatus::Available,
            None => FeederStatus::Missing,
        }
    };
    Some(SourceValue {
        value: value.filter(|v| v.is_finite()),
        observed_at_ms: timestamp,
        quality: if value.is_some() && state.state_quality.is_finite() {
            state.state_quality.clamp(0.0, 1.0)
        } else { 0.0 },
        max_age_ms,
        status,
    })
}

/// Maximum accepted source age used by the same provider feeder extractor.
pub(crate) fn feeder_max_age_ms(source: &str) -> Option<i64> {
    match source {
        "symbol_state.ewma_abs_return" | "symbol_state.order_flow_imbalance"
        | "symbol_state.signed_quote_flow" | "symbol_state.event_intensity"
        | "symbol_state.liquidation_pressure" => Some(60_000),
        "symbol_state.session_momentum" => Some(60 * 60 * 1_000),
        "symbol_state.spread_bps" | "symbol_state.liquidity_imbalance"
        | "symbol_state.basis_bps" => Some(30_000),
        "symbol_state.funding_rate" => Some(900_000),
        "symbol_state.open_interest_change" => Some(300_000),
        _ => None,
    }
}

/// Build a dynamic feeder hierarchy whose mainstream keys exactly match the
/// discovered provider-capability schema. Unsupported capabilities remain unavailable.
pub(crate) fn schema_for_adaptive_variables(
    adaptive: &crate::adaptive_mechanics::AdaptiveVariableSchema,
) -> HierarchicalVectorSchema {
    let mut mainstreams = Vec::with_capacity(adaptive.variables.len());
    // A canonical raw feeder can belong to only one mainstream. Prefer the
    // exact generic factor, then a market-specific alias when it is the only
    // declared order-flow coordinate for this provider.
    let preferred_order_flow_key = ["order_flow_imbalance", "derivative_order_flow", "equity_order_flow"]
        .into_iter().find(|candidate| adaptive.variables.iter().any(|variable| variable.key == *candidate));
    for variable in &adaptive.variables {
        let mapped: Vec<(&str, &str, f64, f64, f64)> = match variable.key.as_str() {
            "order_flow_imbalance" | "equity_order_flow" | "derivative_order_flow"
                if preferred_order_flow_key == Some(variable.key.as_str()) =>
                vec![("order_flow_imbalance", "Signed order-flow imbalance", 0.0, 1.0, 1.0),
                     ("signed_quote_flow", "Signed quote flow", 0.0, 100_000.0, 1.0)],
            "liquidity_spread" =>
                vec![("spread_bps", "Quoted spread", 2.0, 10.0, -1.0)],
            "market_depth_liquidity" =>
                vec![("liquidity_imbalance", "Book liquidity imbalance", 0.0, 1.0, 1.0)],
            "realized_volatility" =>
                vec![("ewma_abs_return", "EWMA absolute return", 0.0, 0.01, 1.0),
                     ("event_intensity", "Market event intensity", 0.0, 10.0, 1.0)],
            "session_momentum" =>
                vec![("session_momentum", "Rolling 60-minute momentum", 0.0, 1.0, 1.0)],
            "open_interest_change" =>
                vec![("open_interest_change", "Open-interest change", 0.0, 0.05, 1.0)],
            "funding_pressure" =>
                vec![("funding_rate", "Funding rate", 0.0, 0.001, 1.0)],
            "liquidation_pressure" =>
                vec![("liquidation_pressure", "Liquidation pressure", 0.0, 100.0, 1.0)],
            // The provider reducer currently has no spot-versus-futures basis
            // contract. Mark/last premium is not a substitute and stays unavailable.
            "futures_basis_carry" => Vec::new(),
            _ => Vec::new(),
        };
        // No provider mapping means this is a direct mainstream variable,
        // not a fabricated unavailable feeder. Genuine missing provider readings
        // for a declared feeder are represented by FeederMeasurement::Missing.
        let feeders = mapped.into_iter().map(|(suffix, label, center, scale, polarity)| FeederDefinition {
            key: format!("{}__{}", variable.key, suffix),
            label: label.to_owned(),
            source: format!("symbol_state.{}", suffix),
            normalization: Normalization { center, scale, polarity },
            prior_influence: variable.prior_directional_weight.abs(),
        }).collect();
        mainstreams.push(MainstreamDefinition {
            key: variable.key.clone(), label: variable.label.clone(), feeders,
        });
    }
    let mapping_bytes = serde_json::to_vec(&mainstreams).unwrap_or_default();
    let mapping_fingerprint = hex::encode(Sha256::digest(&mapping_bytes));
    HierarchicalVectorSchema {
        instrument_id: adaptive.instrument_id.clone(),
        venue_id: adaptive.venue_id.clone(),
        market_type: adaptive.market_type.clone(),
        mainstreams,
        fingerprint: format!("provider-feeder-v2:{}:{}:{}:{}:{}",
            adaptive.schema_fingerprint, adaptive.instrument_id, adaptive.market_type, adaptive.venue_id, mapping_fingerprint),
    }
}

/// One independent learner per workflow and instrument. The checkpoint and the
/// latest full hierarchy snapshot are replaced together in one Mongo document.
pub(crate) async fn observe_and_persist(
    collection: &Collection<Document>,
    workflow_id: &str,
    schema: &HierarchicalVectorSchema,
    event: &MarketEvent,
    state: &SymbolState,
) -> Result<serde_json::Value, String> {
    let measurements = measurements_from_provider_state(schema, event, state)?;
    // One durable learner per workflow/instrument/venue. Schema changes migrate
    // compatible feeder state instead of silently creating a fresh learner.
    let identity_filter = doc! { "workflow_id": workflow_id, "instrument_id": &schema.instrument_id,
        "venue_id": &schema.venue_id };
    let current_schema_filter = doc! { "workflow_id": workflow_id,
        "instrument_id": &schema.instrument_id, "venue_id": &schema.venue_id,
        "schema_fingerprint": &schema.fingerprint };
    let stored = match collection.find_one(current_schema_filter, None).await
        .map_err(|e| format!("hierarchy current checkpoint read failed: {e}"))? {
        Some(current) => Some(current),
        None => collection.find_one(identity_filter.clone(), Some(
            FindOneOptions::builder().sort(doc! { "updated_at_ms": -1 }).build()
        )).await.map_err(|e| format!("hierarchy migration checkpoint read failed: {e}"))?,
    };
    let write_filter = if let Some(document) = stored.as_ref() {
        let previous_fingerprint = document.get_str("schema_fingerprint")
            .map_err(|e| format!("hierarchy stored schema fingerprint missing: {e}"))?;
        let previous_event_ts_ms = document.get_i64("last_event_ts_ms")
            .map_err(|e| format!("hierarchy stored event cursor missing: {e}"))?;
        let previous_event_id = document.get_str("last_event_id")
            .map_err(|e| format!("hierarchy stored event identity missing: {e}"))?;
        let previous_learner = document.get_document("learner")
            .map_err(|e| format!("hierarchy stored learner missing: {e}"))?.clone();
        // Fence both provider chronology and learner-only outcome mutations.
        // Queue/maturity writes do not advance the provider event cursor, so
        // matching the exact old learner prevents an observation from erasing them.
        doc! { "workflow_id": workflow_id, "instrument_id": &schema.instrument_id,
            "venue_id": &schema.venue_id, "schema_fingerprint": previous_fingerprint,
            "last_event_ts_ms": previous_event_ts_ms, "last_event_id": previous_event_id,
            "learner": previous_learner }
    } else {
        identity_filter
    };
    if let Some(document) = stored.as_ref() {
        if document.get_i64("last_event_ts_ms").ok() == Some(event.ts_ms)
            && document.get_str("last_event_id").ok() == Some(event.event_id.as_str())
            && document.get_str("schema_fingerprint").ok() == Some(schema.fingerprint.as_str())
        {
            let snapshot = document.get_document("latest_snapshot")
                .map_err(|e| format!("hierarchy idempotency snapshot missing: {e}"))?;
            return mongodb::bson::from_document::<serde_json::Value>(snapshot.clone())
                .map_err(|e| format!("hierarchy idempotency snapshot decode failed: {e}"));
        }
        if document.get_i64("last_event_ts_ms").ok().is_some_and(|last| event.ts_ms < last) {
            return Err("hierarchy event is older than its durable checkpoint".to_owned());
        }
    }
    let mut learner = match stored.as_ref() {
        Some(document) => {
            let learner_document = document.get_document("learner")
                .map_err(|e| format!("hierarchy learner checkpoint missing: {e}"))?.clone();
            let bytes = mongodb::bson::to_vec(&learner_document)
                .map_err(|e| format!("hierarchy learner checkpoint encode failed: {e}"))?;
            let previous_schema_document = document.get_document("schema")
                .map_err(|e| format!("hierarchy schema checkpoint missing: {e}"))?.clone();
            let previous_schema: HierarchicalVectorSchema = mongodb::bson::from_document(previous_schema_document)
                .map_err(|e| format!("hierarchy schema checkpoint decode failed: {e}"))?;
            let previous = HierarchicalVectorLearner::restore(&previous_schema, &bytes)?;
            if previous_schema.fingerprint == schema.fingerprint {
                previous
            } else {
                previous.migrate_to_schema(&previous_schema, schema)?
            }
        }
        None => HierarchicalVectorLearner::new(schema)?,
    };
    let snapshot = learner.observe(schema, event.ts_ms, &measurements)?;
    let learner_document = mongodb::bson::to_document(&learner)
        .map_err(|e| format!("hierarchy learner encode failed: {e}"))?;
    let schema_document = mongodb::bson::to_document(schema)
        .map_err(|e| format!("hierarchy schema encode failed: {e}"))?;
    let snapshot_document = mongodb::bson::to_document(&snapshot)
        .map_err(|e| format!("hierarchy snapshot encode failed: {e}"))?;
    let write_result = collection.update_one(write_filter,
        doc! { "$set": { "workflow_id": workflow_id, "instrument_id": &schema.instrument_id,
            "venue_id": &schema.venue_id, "schema_fingerprint": &schema.fingerprint,
            "schema": schema_document, "learner": learner_document,
            "latest_snapshot": snapshot_document, "last_event_ts_ms": event.ts_ms,
            "last_event_id": &event.event_id, "updated_at_ms": chrono::Utc::now().timestamp_millis() } },
        Some(mongodb::options::UpdateOptions::builder().upsert(stored.is_none()).build())).await
        .map_err(|e| format!("hierarchy checkpoint write failed: {e}"))?;
    if stored.is_some() && write_result.matched_count != 1 {
        return Err("hierarchy checkpoint advanced concurrently; retry the accepted provider event".into());
    }
    if stored.is_none() && write_result.upserted_id.is_none() {
        return Err("hierarchy checkpoint initialization did not create its durable record".into());
    }
    serde_json::to_value(snapshot).map_err(|e| format!("hierarchy snapshot serialization failed: {e}"))
}


use futures_util::TryStreamExt;
use std::collections::BTreeMap;
use sha2::{Digest, Sha256};

/// Queue the exact provider-fed vector that supported an eligible edge decision
/// into every workflow checkpoint that observed that same accepted event.
pub(crate) async fn queue_edge_outcome_for_observed_workflows(
    collection: &Collection<Document>,
    instrument_id: &str,
    venue_id: &str,
    workflow_id: &str,
    decision_ts_ms: i64,
    edge_id: &str,
) -> Result<usize, String> {
    let mut cursor = collection.find(doc! {
        "workflow_id": workflow_id,
        "instrument_id": instrument_id, "venue_id": venue_id,
        "last_event_ts_ms": decision_ts_ms,
    }, None).await.map_err(|e| format!("hierarchy outcome queue query failed: {e}"))?;
    let mut queued = 0usize;
    while let Some(document) = cursor.try_next().await
        .map_err(|e| format!("hierarchy outcome queue cursor failed: {e}"))? {
        let schema_doc = document.get_document("schema")
            .map_err(|e| format!("hierarchy schema missing while queueing outcome: {e}"))?.clone();
        let schema: HierarchicalVectorSchema = mongodb::bson::from_document(schema_doc)
            .map_err(|e| format!("hierarchy schema decode failed while queueing outcome: {e}"))?;
        let original_learner_doc = document.get_document("learner")
            .map_err(|e| format!("hierarchy learner missing while queueing outcome: {e}"))?.clone();
        let learner_bytes = mongodb::bson::to_vec(&original_learner_doc)
            .map_err(|e| format!("hierarchy learner encode failed while queueing outcome: {e}"))?;
        let mut learner = HierarchicalVectorLearner::restore(&schema, &learner_bytes)?;
        let snapshot_doc = document.get_document("latest_snapshot")
            .map_err(|e| format!("hierarchy snapshot missing while queueing outcome: {e}"))?.clone();
        let snapshot: crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot =
            mongodb::bson::from_document(snapshot_doc)
                .map_err(|e| format!("hierarchy snapshot decode failed while queueing outcome: {e}"))?;
        let feeder_values = snapshot.feeders.iter()
            .filter(|feeder| feeder.status == crate::adaptive_vector_hierarchy::FeederStatus::Available
                && feeder.quality > 0.0)
            .filter_map(|feeder| feeder.normalized_value.map(|value| (feeder.key.clone(), value)))
            .collect::<BTreeMap<_, _>>();
        // Capture the adjusted output that actually fed the decision. The
        // pre-relationship base value is not a substitute for the downstream
        // mainstream coordinate in this decision's immutable feature vector.
        let mainstream_values = snapshot.mainstreams.iter()
            .filter_map(|mainstream| mainstream.directional_value
                .map(|value| (mainstream.key.clone(), value)))
            .collect::<BTreeMap<_, _>>();
        let market_value = snapshot.market_directional_value;
        if feeder_values.is_empty() && mainstream_values.is_empty() && market_value.is_none() { continue; }
        let existing = learner.pending_outcomes.iter().find(|sample|
            sample.edge_id == edge_id && sample.decision_ts_ms == decision_ts_ms);
        if let Some(existing) = existing {
            if existing.feeder_values != feeder_values
                || (!existing.mainstream_values.is_empty() && existing.mainstream_values != mainstream_values)
                || (existing.market_value.is_some() && existing.market_value != market_value)
                || (!existing.source_layer_values.is_empty()
                    && existing.source_layer_values != snapshot.source_layer_values)
                || (existing.source_event_time_ms.is_some()
                    && existing.source_event_time_ms != snapshot.source_event_time_ms) {
                return Err("edge decision already queued with a different hierarchical vector".into());
            }
            // A pre-mainstream-network checkpoint may contain the original
            // feeder vector only. Keep that historical label idempotent rather
            // than rewriting the decision with newly introduced coordinates.
            // Count an identical durable sample as successfully queued so an
            // event retry is idempotent rather than reported as missing.
            queued += 1;
            continue;
        }
        learner.queue_edge_outcome_with_source_snapshot(
            edge_id, decision_ts_ms, feeder_values, mainstream_values, market_value,
            snapshot.source_layer_values.clone(), snapshot.source_event_time_ms,
        )?;
        let learner_doc = mongodb::bson::to_document(&learner)
            .map_err(|e| format!("hierarchy learner encode failed after queue: {e}"))?;
        let workflow_id = document.get_str("workflow_id")
            .map_err(|e| format!("hierarchy workflow identity missing: {e}"))?;
        let fingerprint = document.get_str("schema_fingerprint")
            .map_err(|e| format!("hierarchy schema fingerprint missing: {e}"))?;
        let last_event_id = document.get_str("last_event_id")
            .map_err(|e| format!("hierarchy last event identity missing: {e}"))?;
        let result = collection.update_one(doc! {
            "workflow_id": workflow_id, "instrument_id": instrument_id,
            "venue_id": venue_id, "schema_fingerprint": fingerprint,
            "last_event_ts_ms": decision_ts_ms, "last_event_id": last_event_id,
            "learner": original_learner_doc,
        }, doc! { "$set": { "learner": learner_doc, "updated_at_ms": chrono::Utc::now().timestamp_millis() } }, None)
            .await.map_err(|e| format!("hierarchy pending outcome persistence failed: {e}"))?;
        if result.matched_count != 1 {
            return Err("hierarchy checkpoint changed while queueing edge outcome".into());
        }
        queued += 1;
    }
    Ok(queued)
}

/// Mature only the exact edge/decision pair, using the already net-of-costs
/// forward outcome. Replays are idempotent because a consumed pending label
/// cannot train the learner twice.
pub(crate) async fn mature_edge_outcome_for_workflows(
    collection: &Collection<Document>,
    instrument_id: &str,
    venue_id: &str,
    workflow_id: &str,
    edge_id: &str,
    decision_ts_ms: i64,
    available_at_ms: i64,
    signed_net_outcome: f64,
) -> Result<usize, String> {
    let mut cursor = collection.find(doc! {
        "workflow_id": workflow_id,
        "instrument_id": instrument_id, "venue_id": venue_id,
    }, None).await.map_err(|e| format!("hierarchy outcome maturity query failed: {e}"))?;
    let mut matured = 0usize;
    while let Some(document) = cursor.try_next().await
        .map_err(|e| format!("hierarchy outcome maturity cursor failed: {e}"))? {
        let schema_doc = document.get_document("schema")
            .map_err(|e| format!("hierarchy schema missing during maturity: {e}"))?.clone();
        let schema: HierarchicalVectorSchema = mongodb::bson::from_document(schema_doc)
            .map_err(|e| format!("hierarchy schema decode failed during maturity: {e}"))?;
        let original_learner_doc = document.get_document("learner")
            .map_err(|e| format!("hierarchy learner missing during maturity: {e}"))?.clone();
        let learner_bytes = mongodb::bson::to_vec(&original_learner_doc)
            .map_err(|e| format!("hierarchy learner encode failed during maturity: {e}"))?;
        let mut learner = HierarchicalVectorLearner::restore(&schema, &learner_bytes)?;
        if !learner.pending_outcomes.iter().any(|sample|
            sample.edge_id == edge_id && sample.decision_ts_ms == decision_ts_ms) {
            continue;
        }
        if !learner.mature_edge_outcome(
            &schema, edge_id, decision_ts_ms, available_at_ms, signed_net_outcome,
        )? { continue; }
        let learner_doc = mongodb::bson::to_document(&learner)
            .map_err(|e| format!("hierarchy learner encode after maturity failed: {e}"))?;
        let workflow_id = document.get_str("workflow_id")
            .map_err(|e| format!("hierarchy workflow identity missing during maturity: {e}"))?;
        let fingerprint = document.get_str("schema_fingerprint")
            .map_err(|e| format!("hierarchy schema fingerprint missing during maturity: {e}"))?;
        let last_event_ts_ms = document.get_i64("last_event_ts_ms")
            .map_err(|e| format!("hierarchy last event time missing during maturity: {e}"))?;
        let last_event_id = document.get_str("last_event_id")
            .map_err(|e| format!("hierarchy last event identity missing during maturity: {e}"))?;
        let result = collection.update_one(doc! {
            "workflow_id": workflow_id, "instrument_id": instrument_id,
            "venue_id": venue_id, "schema_fingerprint": fingerprint,
            "last_event_ts_ms": last_event_ts_ms, "last_event_id": last_event_id,
            "learner": original_learner_doc,
            "learner.pending_outcomes": { "$elemMatch": {
                "edge_id": edge_id, "decision_ts_ms": decision_ts_ms,
            }},
        }, doc! { "$set": {
            "learner": learner_doc,
            "last_matured_edge_id": edge_id,
            "last_matured_decision_ts_ms": decision_ts_ms,
            "last_matured_available_at_ms": available_at_ms,
            "last_matured_signed_net_outcome": signed_net_outcome,
            "updated_at_ms": chrono::Utc::now().timestamp_millis(),
        } }, None).await.map_err(|e| format!("hierarchy matured outcome persistence failed: {e}"))?;
        // The pending edge predicate is consumed atomically with the checkpoint
        // replacement. A concurrent replay that loses this compare-and-set is
        // already matured and must not train the same sample again.
        if result.matched_count == 1 {
            matured += 1;
        } else {
            return Err("hierarchy checkpoint changed during outcome maturity; retry the causal event".into());
        }
    }
    Ok(matured)
}

/// Apply one immutable finalized Live position to both account-local learners.
/// The account-session checkpoint is the atomic acknowledgement boundary: both
/// learners and the outcome idempotency marker advance in one Mongo CAS write.
pub(crate) async fn mature_finalized_live_position(
    database: &mongodb::Database,
    outcome_document: &Document,
) -> Result<bool, String> {
    use crate::execution_accounting::FinalizedPositionOutcome;
    use mongodb::bson::{from_document, to_document};
    let outcome: FinalizedPositionOutcome = from_document(outcome_document.clone())
        .map_err(|error| format!("live learning outbox decode failed: {error}"))?;
    let outcome_id = outcome_document.get_str("outcome_id")
        .map_err(|_| "live learning outbox identity is missing")?.to_owned();
    let available_at_ms = outcome.finalized_at_ms;
    if outcome_id.trim().is_empty() || available_at_ms <= 0 {
        return Err("live learning outbox identity or finalization time is invalid".into());
    }

    let associations = database.collection::<Document>("live_position_timing_associations");
    let association = associations.find_one(doc! {
        "owner_uid": &outcome.owner_uid, "broker_id": &outcome.broker_id,
        "account_id": &outcome.account_id, "instrument_id": &outcome.instrument_id,
        "provider_position_id": &outcome.position_id,
        "opening_edge_id": &outcome.opening_edge_id,
        "schema_fingerprint": &outcome.opening_schema_fingerprint,
        "edge_generation": outcome.opening_edge_generation,
        "session_generation": outcome.opening_session_generation,
        "worker_fencing_generation": outcome.opening_worker_fencing_generation,
        "association_fencing_generation": outcome.association_fencing_generation,
        "account_mechanics_decision_id": &outcome.opening_account_mechanics_decision_id,
    }, None).await.map_err(|error| format!("live learning association lookup failed: {error}"))?
        .ok_or_else(|| "finalized Live outcome no longer matches its exact opening association fence".to_owned())?;

    let decisions = database.collection::<Document>("account_live_mechanics_decisions");
    let decision = decisions.find_one(doc! {
        "_id": &outcome.opening_account_mechanics_decision_id,
        "owner_uid": &outcome.owner_uid, "broker_id": &outcome.broker_id,
        "account_id": &outcome.account_id, "instrument_id": &outcome.instrument_id,
        "schema_fingerprint": &outcome.opening_schema_fingerprint,
    }, None).await.map_err(|error| format!("opening Mechanics decision lookup failed: {error}"))?
        .ok_or_else(|| "opening account Mechanics decision is missing".to_owned())?;
    let venue_id = decision.get_str("venue_id")
        .map_err(|_| "opening account Mechanics decision venue is missing")?.to_owned();
    let decision_ts_ms = decision.get_i64("event_time_ms")
        .or_else(|_| decision.get_i32("event_time_ms").map(i64::from))
        .map_err(|_| "opening account Mechanics decision timestamp is missing")?;
    if decision_ts_ms <= 0 || available_at_ms <= decision_ts_ms
        || association.get_str("provider_position_id").ok() != Some(outcome.position_id.as_str()) {
        return Err("finalized Live outcome does not mature after its exact opening decision".into());
    }

    let plans = database.collection::<Document>("account_live_execution_risk_plans");
    let plan = plans.find_one(doc! {
        "_id": &outcome.opening_account_mechanics_decision_id,
        "owner_uid": &outcome.owner_uid, "broker_id": &outcome.broker_id,
        "account_id": &outcome.account_id, "instrument_id": &outcome.instrument_id,
        "edge_id": &outcome.opening_edge_id,
        "edge_generation": outcome.opening_edge_generation,
        "schema_fingerprint": &outcome.opening_schema_fingerprint,
    }, None).await.map_err(|error| format!("opening risk plan lookup failed: {error}"))?
        .ok_or_else(|| "immutable opening risk budget is unavailable for Live learning".to_owned())?;
    let risk_budget = plan.get_decimal128("risk_budget_account_currency")
        .map_err(|_| "opening account-currency risk budget is missing")?
        .to_string().parse::<f64>()
        .map_err(|_| "opening account-currency risk budget is invalid")?;
    let net_pnl = outcome.net_realized_pnl.to_string().parse::<f64>()
        .map_err(|_| "finalized account-currency P&L is invalid")?;
    if !risk_budget.is_finite() || risk_budget <= 0.0 || !net_pnl.is_finite() {
        return Err("finalized Live outcome has no valid positive risk denominator".into());
    }
    let signed_net_outcome = (net_pnl / risk_budget).tanh();
    if !signed_net_outcome.is_finite() || !(-1.0..=1.0).contains(&signed_net_outcome) {
        return Err("normalized finalized Live outcome is outside [-1,1]".into());
    }

    let sessions = database.collection::<Document>("adaptive_mechanics_account_sessions");
    let session = sessions.find_one(doc! {
        "owner_uid": &outcome.owner_uid, "broker_id": &outcome.broker_id,
        "account_id": &outcome.account_id, "instrument_id": &outcome.instrument_id,
        "venue_id": &venue_id, "schema_fingerprint": &outcome.opening_schema_fingerprint,
        "schema_version": 4_i32,
    }, None).await.map_err(|error| format!("account learning checkpoint lookup failed: {error}"))?
        .ok_or_else(|| "account-local learning checkpoint is missing".to_owned())?;
    let decision_marker = format!("{}|{}|{}", outcome.opening_account_mechanics_decision_id,
        outcome.opening_edge_id, decision.get_i64("event_time_ms")
            .or_else(|_| decision.get_i32("event_time_ms").map(i64::from)
                .map_err(|_| mongodb::bson::document::ValueAccessError::NotPresent))
            .unwrap_or_default());
    if session.get_array("applied_live_position_outcome_ids").ok()
        .is_some_and(|ids| ids.iter().any(|value| value.as_str() == Some(outcome_id.as_str())))
        || session.get_array("applied_live_position_decision_ids").ok()
            .is_some_and(|ids| ids.iter().any(|value| value.as_str() == Some(decision_marker.as_str()))) {
        return Ok(false);
    }
    let revision = session.get_i64("checkpoint_revision")
        .or_else(|_| session.get_i32("checkpoint_revision").map(i64::from))
        .map_err(|_| "account learning checkpoint revision is missing")?;
    let schema: crate::adaptive_mechanics::AdaptiveVariableSchema =
        from_document(session.get_document("schema")
            .map_err(|_| "account learning schema is missing")?.clone())
            .map_err(|error| format!("account learning schema decode failed: {error}"))?;
    if schema.instrument_id != outcome.instrument_id || schema.venue_id != venue_id
        || schema.schema_fingerprint != outcome.opening_schema_fingerprint {
        return Err("account learning schema does not match finalized Live outcome".into());
    }
    let mut relationships: crate::adaptive_mechanics::AdaptiveRelationshipState =
        from_document(session.get_document("relationship_state")
            .map_err(|_| "account directional learner checkpoint is missing")?.clone())
            .map_err(|error| format!("account directional learner decode failed: {error}"))?;
    let pending = relationships.pending_directional_outcomes.iter()
        .find(|sample| sample.edge_id.as_deref() == Some(outcome.opening_edge_id.as_str())
            && sample.decision_ts_ms == decision_ts_ms)
        .map(|sample| sample.decision_id.clone())
        .ok_or_else(|| "exact executed directional decision is not pending in its account learner".to_owned())?;

    let hierarchy_schema: HierarchicalVectorSchema = from_document(
        session.get_document("hierarchy_schema")
            .map_err(|_| "account hierarchy schema is missing")?.clone())
        .map_err(|error| format!("account hierarchy schema decode failed: {error}"))?;
    let original_hierarchy_document = session.get_document("hierarchy_state")
        .map_err(|_| "account hierarchy learner checkpoint is missing")?.clone();
    let stored_hierarchy: HierarchicalVectorLearner = from_document(original_hierarchy_document.clone())
        .map_err(|error| format!("account hierarchy checkpoint decode failed: {error}"))?;
    let hierarchy_bytes = serde_json::to_vec(&stored_hierarchy)
        .map_err(|error| format!("account hierarchy checkpoint encoding failed: {error}"))?;
    let mut hierarchy = HierarchicalVectorLearner::restore(&hierarchy_schema, &hierarchy_bytes)?;
    if !hierarchy.pending_outcomes.iter().any(|sample|
        sample.edge_id == outcome.opening_edge_id && sample.decision_ts_ms == decision_ts_ms) {
        return Err("exact executed hierarchy vector is not pending in its account learner".into());
    }

    if !relationships.mature_live_position_outcome(
        &schema, &pending, available_at_ms, signed_net_outcome,
    )? {
        return Err("exact executed directional sample was already consumed without its outcome marker".into());
    }
    if !hierarchy.mature_edge_outcome(
        &hierarchy_schema, &outcome.opening_edge_id, decision_ts_ms,
        available_at_ms, signed_net_outcome,
    )? {
        return Err("exact executed hierarchy sample was already consumed without its outcome marker".into());
    }

    let relationship_document = to_document(&relationships)
        .map_err(|error| format!("updated directional learner encoding failed: {error}"))?;
    let hierarchy_document = to_document(&hierarchy)
        .map_err(|error| format!("updated hierarchy learner encoding failed: {error}"))?;
    let result = sessions.update_one(doc! {
        "_id": session.get("_id").cloned().ok_or("account learning checkpoint id is missing")?,
        "checkpoint_revision": revision,
        "relationship_state": session.get_document("relationship_state")
            .map_err(|_| "account directional learner checkpoint disappeared")?.clone(),
        "hierarchy_state": original_hierarchy_document,
        "applied_live_position_outcome_ids": { "$ne": &outcome_id },
    }, doc! {
        "$set": {
            "relationship_state": relationship_document,
            "hierarchy_state": hierarchy_document,
            "checkpoint_revision": revision.saturating_add(1),
            "updated_at_ms": chrono::Utc::now().timestamp_millis(),
        },
        "$addToSet": {
            "applied_live_position_outcome_ids": &outcome_id,
            "applied_live_position_decision_ids": &decision_marker,
        },
    }, None).await.map_err(|error| format!("atomic account learner checkpoint update failed: {error}"))?;
    if result.matched_count != 1 {
        return Err("account learner checkpoint changed concurrently; retry finalized Live outcome".into());
    }
    Ok(true)
}

/// Persist this Poke session's own pending and matured edge labels into
/// its own hierarchy checkpoint. No label is borrowed from the global Live learner.
pub(crate) async fn sync_poke_workflow_outcomes(
    collection: &Collection<Document>,
    workflow_id: &str,
    instrument_id: &str,
    venue_id: &str,
    session: &crate::paper_session::PaperSession,
    event: &MarketEvent,
) -> Result<(), String> {
    if let Some((edge_id, decision_ts_ms)) =
        session.adaptive_edge_outcome_identity_for_event(event) {
        let queued = queue_edge_outcome_for_observed_workflows(
            collection, instrument_id, venue_id, workflow_id, decision_ts_ms, &edge_id,
        ).await?;
        if queued != 1 {
            return Err(format!("Poke edge {edge_id} queued into {queued} hierarchy checkpoints; expected exactly one"));
        }
    }
    for (edge_id, decision_ts_ms, available_at_ms, signed_net_outcome)
        in session.adaptive_matured_edge_outcomes_for_event(event) {
        mature_edge_outcome_for_workflows(
            collection, instrument_id, venue_id, workflow_id, &edge_id,
            decision_ts_ms, available_at_ms, signed_net_outcome,
        ).await?;
    }
    Ok(())
}

/// Build one point-in-time observation per schema feeder from provider-reduced
/// market state. Unsupported source contracts are rejected, not silently
/// populated with a similarly named or duplicated value.
pub(crate) fn measurements_from_provider_state(
    schema: &HierarchicalVectorSchema,
    event: &MarketEvent,
    state: &SymbolState,
) -> Result<Vec<FeederMeasurement>, String> {
    schema.validate()?;
    // instrument_id is the canonical registry identifier, not necessarily the provider-native symbol.
    // The caller resolves that mapping through market_instrument_definitions before this boundary.
    if !schema.venue_id.eq_ignore_ascii_case(&event.venue)
        || !state.symbol.eq_ignore_ascii_case(&event.symbol)
        || !state.venue.eq_ignore_ascii_case(&event.venue)
        || state.last_event_ts_ms != Some(event.ts_ms)
    {
        return Err("provider feeder state does not match accepted event identity".into());
    }
    let mut result = Vec::new();
    for mainstream in &schema.mainstreams {
        for feeder in &mainstream.feeders {
            let source = source_value(&feeder.source, state)
                .ok_or_else(|| format!("unsupported provider feeder source contract: {}", feeder.source))?;
            let observed_at_ms = source.observed_at_ms.unwrap_or(event.ts_ms);
            let age_ms = event.ts_ms.saturating_sub(observed_at_ms);
            let status = if observed_at_ms <= 0 {
                if source.status == FeederStatus::Unsupported { FeederStatus::Unsupported }
                else { FeederStatus::Invalid }
            } else { match source.status {
                FeederStatus::Unsupported => FeederStatus::Unsupported,
                FeederStatus::Invalid => FeederStatus::Invalid,
                FeederStatus::Available if observed_at_ms > event.ts_ms => FeederStatus::Invalid,
                FeederStatus::Available if age_ms > source.max_age_ms => FeederStatus::Stale,
                FeederStatus::Available if source.quality <= 0.0 => FeederStatus::Missing,
                FeederStatus::Available => FeederStatus::Available,
                FeederStatus::Missing if source.observed_at_ms.is_some()
                    && age_ms > source.max_age_ms => FeederStatus::Stale,
                FeederStatus::Missing => FeederStatus::Missing,
                FeederStatus::Stale => FeederStatus::Stale,
            }};
            let available = status == FeederStatus::Available;
            result.push(FeederMeasurement {
                key: feeder.key.clone(),
                raw_value: if available { source.value } else { None },
                quality: if available { source.quality * (1.0 - age_ms as f64 / source.max_age_ms.max(1) as f64).clamp(0.05, 1.0) } else { 0.0 },
                source: feeder.source.clone(),
                event_time_ms: if status == FeederStatus::Stale { observed_at_ms } else { event.ts_ms },
                available_at_ms: event.ts_ms,
                status,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adaptive_vector_hierarchy::{FeederDefinition, MainstreamDefinition, Normalization};

    fn schema(source: &str) -> HierarchicalVectorSchema {
        HierarchicalVectorSchema {
            instrument_id: "BTCUSDT".into(), venue_id: "binance_usdm".into(),
            market_type: "derivatives".into(), fingerprint: "provider-state-test-v1".into(),
            mainstreams: vec![MainstreamDefinition {
                key: "volatility".into(), label: "Volatility".into(),
                feeders: vec![FeederDefinition {
                    key: "realized_volatility".into(), label: "Realized volatility".into(),
                    source: source.into(),
                    normalization: Normalization { center: 0.0, scale: 1.0, polarity: 1.0 },
                    prior_influence: 1.0,
                }],
            }],
        }
    }

    #[test]
    fn dynamic_hierarchy_mainstreams_match_discovered_provider_schema() {
        let adaptive = crate::adaptive_mechanics::AdaptiveVariableSchema {
            instrument_id: "BTC-USD".into(),
            venue_id: "binance_usdm".into(),
            market_type: "derivatives".into(),
            schema_fingerprint: "adaptive-provider-schema".into(),
            variables: vec![
                crate::adaptive_mechanics::AdaptiveVariableDefinition {
                    key: "realized_volatility".into(), label: "Realized volatility".into(),
                    source: "state_paced_rolling:binance_usdm:BTCUSDT:realized_volatility".into(),
                    prior_directional_weight: 1.0,
                },
                crate::adaptive_mechanics::AdaptiveVariableDefinition {
                    key: "provider_unknown_factor".into(), label: "Unknown factor".into(),
                    source: "provider_adapter:binance_usdm:BTCUSDT:unknown".into(),
                    prior_directional_weight: 0.5,
                },
                crate::adaptive_mechanics::AdaptiveVariableDefinition {
                    key: "order_flow_imbalance".into(), label: "Order flow".into(),
                    source: "state_paced_rolling:binance_usdm:BTCUSDT:order_flow_imbalance".into(),
                    prior_directional_weight: 1.0,
                },
                crate::adaptive_mechanics::AdaptiveVariableDefinition {
                    key: "equity_order_flow".into(), label: "Equity order flow".into(),
                    source: "state_paced_rolling:binance_usdm:BTCUSDT:equity_order_flow".into(),
                    prior_directional_weight: 0.5,
                },
                crate::adaptive_mechanics::AdaptiveVariableDefinition {
                    key: "derivative_order_flow".into(), label: "Derivative order flow".into(),
                    source: "state_paced_rolling:binance_usdm:BTCUSDT:derivative_order_flow".into(),
                    prior_directional_weight: 0.5,
                },
            ],
        };
        let hierarchy = schema_for_adaptive_variables(&adaptive);
        assert_eq!(hierarchy.mainstreams.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(),
            vec!["realized_volatility", "provider_unknown_factor", "order_flow_imbalance", "equity_order_flow", "derivative_order_flow"]);
        assert_eq!(hierarchy.mainstreams[0].feeders[0].source, "symbol_state.ewma_abs_return");
        assert!(hierarchy.mainstreams[1].feeders.is_empty(),
            "an unsupported/direct-only mainstream must not receive a fabricated feeder");
        assert_eq!(hierarchy.mainstreams[2].feeders[0].source, "symbol_state.order_flow_imbalance");
        assert!(hierarchy.mainstreams[3].feeders[0].source.starts_with("unavailable:"));
        assert!(hierarchy.mainstreams[4].feeders[0].source.starts_with("unavailable:"));
        let observed_sources = hierarchy.mainstreams.iter().flat_map(|mainstream|
            mainstream.feeders.iter().filter(|feeder| !feeder.source.starts_with("unavailable:"))
                .map(|feeder| feeder.source.as_str())
        ).collect::<std::collections::BTreeSet<_>>();
        let observed_source_count = hierarchy.mainstreams.iter().flat_map(|mainstream|
            mainstream.feeders.iter().filter(|feeder| !feeder.source.starts_with("unavailable:"))
        ).count();
        assert_eq!(observed_sources.len(), observed_source_count,
            "a provider raw source must not be duplicated across mainstream feeders");
        assert!(hierarchy.validate().is_ok());
    }

    #[test]
    fn reads_real_provider_reduced_value_and_preserves_source_time() {
        let event = MarketEvent {
            event_id: "e1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: Some(100.0), size: Some(1.0),
            side: Some("buy".into()), bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), last_book_ts_ms: Some(9_900),
            spread_bps: Some(4.0), state_quality: 0.8, ..SymbolState::default()
        };
        let values = measurements_from_provider_state(&schema("symbol_state.spread_bps"), &event, &state).unwrap();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].raw_value, Some(4.0));
        assert_eq!(values[0].status, FeederStatus::Available);
        assert_eq!(values[0].event_time_ms, 9_900);
        assert_eq!(values[0].available_at_ms, 10_000);
        assert!((values[0].quality - 0.8 * (1.0 - 100.0 / 30_000.0)).abs() < 1e-9);
    }

    #[test]
    fn unknown_sources_fail_closed_instead_of_becoming_zero() {
        let event = MarketEvent {
            event_id: "e1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: None, size: None, side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), ..SymbolState::default()
        };
        assert!(measurements_from_provider_state(&schema("synthetic.volatility"), &event, &state).is_err());
    }

    #[test]
    fn stale_provider_measurement_is_unavailable_and_zero_quality() {
        let event = MarketEvent {
            event_id: "e-stale".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 500_000, price: None, size: None, side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), last_book_ts_ms: Some(1_000),
            spread_bps: Some(4.0), state_quality: 1.0, ..SymbolState::default()
        };
        let values = measurements_from_provider_state(
            &schema("symbol_state.spread_bps"), &event, &state,
        ).unwrap();
        assert_eq!(values[0].raw_value, None);
        assert_eq!(values[0].quality, 0.0);
        assert_eq!(values[0].status, FeederStatus::Stale);
        assert_eq!(values[0].event_time_ms, 1_000);
    }

    #[test]
    fn missing_provider_field_stays_unavailable() {
        let event = MarketEvent {
            event_id: "e1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: None, size: None, side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), ..SymbolState::default()
        };
        let values = measurements_from_provider_state(&schema("symbol_state.funding_rate"), &event, &state).unwrap();
        assert_eq!(values[0].raw_value, None);
        assert_eq!(values[0].quality, 0.0);
        assert_eq!(values[0].status, FeederStatus::Missing);
    }

    #[test]
    fn invalid_provider_value_is_not_normalized_as_neutral() {
        let event = MarketEvent {
            event_id: "e-invalid".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "book".into(), ts_ms: 10_000, price: None, size: None, side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), last_book_ts_ms: Some(event.ts_ms),
            spread_bps: Some(f64::NAN), state_quality: 1.0, ..SymbolState::default()
        };
        let values = measurements_from_provider_state(
            &schema("symbol_state.spread_bps"), &event, &state,
        ).unwrap();
        assert_eq!(values[0].status, FeederStatus::Invalid);
        assert_eq!(values[0].raw_value, None);
        assert_eq!(values[0].quality, 0.0);
    }

    #[test]
    fn unsupported_provider_capability_is_explicit() {
        let event = MarketEvent {
            event_id: "e-unsupported".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: None, size: None, side: None,
            bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), ..SymbolState::default()
        };
        let values = measurements_from_provider_state(
            &schema("unavailable:provider_adapter:unknown"), &event, &state,
        ).unwrap();
        assert_eq!(values[0].status, FeederStatus::Unsupported);
        assert_eq!(values[0].raw_value, None);
    }
}
