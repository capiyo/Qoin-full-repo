//! Provider-ingestion adapter for hierarchical feeder measurements.
//!
//! Values are read only from the accepted, canonical SymbolState produced by
//! the provider event reducer. A missing field stays unavailable; no feeder is
//! synthesized from a mainstream variable or from a neutral default.
use crate::{adaptive_vector_hierarchy::{FeederDefinition, FeederMeasurement, HierarchicalVectorLearner, HierarchicalVectorSchema, Normalization, MainstreamDefinition}, models::{MarketEvent, SymbolState}};
use mongodb::{bson::{doc, Document}, Collection};

#[derive(Clone, Copy)]
struct SourceValue {
    value: Option<f64>,
    observed_at_ms: Option<i64>,
    quality: f64,
    max_age_ms: i64,
}

fn source_value(source: &str, state: &SymbolState) -> Option<SourceValue> {
    let (value, timestamp, max_age_ms) = match source {
        "symbol_state.ewma_abs_return" => (Some(state.ewma_abs_return), state.last_price_ts_ms, 300_000),
        "symbol_state.spread_bps" => (state.spread_bps, state.last_book_ts_ms, 30_000),
        "symbol_state.liquidity_imbalance" => (
            state.liquidity_available.then_some(state.liquidity_imbalance),
            state.last_book_ts_ms, 30_000,
        ),
        "symbol_state.order_flow_imbalance" => (
            (state.trade_count > 0).then_some(state.order_flow_imbalance),
            state.last_signed_trade_ts_ms, 60_000,
        ),
        "symbol_state.signed_quote_flow" => (
            (state.trade_count > 0).then_some(state.signed_quote_flow),
            state.last_signed_trade_ts_ms, 60_000,
        ),
        "symbol_state.event_intensity" => (
            (state.event_count > 0).then_some(state.event_intensity),
            state.last_event_ts_ms, 60_000,
        ),
        "symbol_state.funding_rate" => (state.funding_rate, state.last_funding_ts_ms, 900_000),
        "symbol_state.open_interest_change" => (
            state.last_open_interest_change_ts_ms.map(|_| state.open_interest_change),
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
        _ => return None,
    };
    Some(SourceValue {
        value: value.filter(|v| v.is_finite()),
        observed_at_ms: timestamp,
        quality: if value.is_some() { state.state_quality.clamp(0.0, 1.0) } else { 0.0 },
        max_age_ms,
    })
}

/// Stable, provider-neutral hierarchy schema for the canonical fields emitted by
/// the market-event reducer. Unsupported/unobserved fields remain unavailable.
pub(crate) fn schema_for_instrument(instrument_id: &str, venue_id: &str, market_type: &str) -> HierarchicalVectorSchema {
    let feeder = |key: &str, label: &str, source: &str, center: f64, scale: f64, polarity: f64, prior: f64| {
        FeederDefinition { key: key.into(), label: label.into(), source: source.into(),
            normalization: Normalization { center, scale, polarity }, prior_influence: prior }
    };
    let mainstreams = vec![
        MainstreamDefinition { key:"volatility".into(), label:"Volatility".into(), feeders:vec![
            feeder("ewma_abs_return","EWMA absolute return","symbol_state.ewma_abs_return",0.0,0.01,1.0,1.0),
            feeder("event_intensity","Event intensity","symbol_state.event_intensity",0.0,10.0,1.0,0.7),
        ]},
        MainstreamDefinition { key:"liquidity".into(), label:"Liquidity".into(), feeders:vec![
            feeder("spread_bps","Quoted spread","symbol_state.spread_bps",2.0,10.0,-1.0,1.0),
            feeder("liquidity_imbalance","Book liquidity imbalance","symbol_state.liquidity_imbalance",0.0,1.0,1.0,0.8),
        ]},
        MainstreamDefinition { key:"order_flow".into(), label:"Order flow".into(), feeders:vec![
            feeder("order_flow_imbalance","Signed order-flow imbalance","symbol_state.order_flow_imbalance",0.0,1.0,1.0,1.0),
            feeder("signed_quote_flow","Signed quote flow","symbol_state.signed_quote_flow",0.0,100_000.0,1.0,0.8),
        ]},
        MainstreamDefinition { key:"derivatives_pressure".into(), label:"Derivatives pressure".into(), feeders:vec![
            feeder("funding_rate","Funding rate","symbol_state.funding_rate",0.0,0.001,1.0,0.8),
            feeder("open_interest_change","Open-interest change","symbol_state.open_interest_change",0.0,0.05,1.0,0.8),
            feeder("liquidation_pressure","Liquidation pressure","symbol_state.liquidation_pressure",0.0,100.0,1.0,0.8),
            feeder("basis_bps","Mark/last basis","symbol_state.basis_bps",0.0,50.0,1.0,0.8),
        ]},
    ];
    HierarchicalVectorSchema {
        instrument_id: instrument_id.to_owned(), venue_id: venue_id.to_owned(),
        market_type: market_type.to_owned(), mainstreams,
        fingerprint: format!("provider-state-v1:{venue_id}:{instrument_id}"),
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
    let filter = doc! { "workflow_id": workflow_id, "instrument_id": &schema.instrument_id,
        "venue_id": &schema.venue_id, "schema_fingerprint": &schema.fingerprint };
    let stored = collection.find_one(filter.clone(), None).await
        .map_err(|e| format!("hierarchy checkpoint read failed: {e}"))?;
    if let Some(document) = stored.as_ref() {
        if document.get_i64("last_event_ts_ms").ok() == Some(event.ts_ms)
            && document.get_str("last_event_id").ok() == Some(event.event_id.as_str())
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
    let mut learner = match stored.as_ref().and_then(|d| d.get_document("learner").ok()).cloned() {
        Some(document) => {
            let bytes = mongodb::bson::to_vec(&document)
                .map_err(|e| format!("hierarchy learner checkpoint encode failed: {e}"))?;
            HierarchicalVectorLearner::restore(schema, &bytes)?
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
    collection.update_one(filter,
        doc! { "$set": { "workflow_id": workflow_id, "instrument_id": &schema.instrument_id,
            "venue_id": &schema.venue_id, "schema_fingerprint": &schema.fingerprint,
            "schema": schema_document, "learner": learner_document,
            "latest_snapshot": snapshot_document, "last_event_ts_ms": event.ts_ms,
            "last_event_id": &event.event_id, "updated_at_ms": chrono::Utc::now().timestamp_millis() } },
        Some(mongodb::options::UpdateOptions::builder().upsert(true).build())).await
        .map_err(|e| format!("hierarchy checkpoint write failed: {e}"))?;
    serde_json::to_value(snapshot).map_err(|e| format!("hierarchy snapshot serialization failed: {e}"))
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
            let observed_at_ms = source.observed_at_ms.unwrap_or(0);
            let age_ms = event.ts_ms.saturating_sub(observed_at_ms);
            let causal = observed_at_ms > 0 && observed_at_ms <= event.ts_ms && age_ms <= source.max_age_ms;
            result.push(FeederMeasurement {
                key: feeder.key.clone(),
                raw_value: if causal { source.value } else { None },
                quality: if causal { source.quality * (1.0 - age_ms as f64 / source.max_age_ms.max(1) as f64).clamp(0.05, 1.0) } else { 0.0 },
                source: feeder.source.clone(),
                event_time_ms: if causal { observed_at_ms } else { event.ts_ms },
                available_at_ms: event.ts_ms,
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
    fn reads_real_provider_reduced_value_and_preserves_source_time() {
        let event = MarketEvent {
            event_id: "e1".into(), venue: "binance_usdm".into(), symbol: "BTCUSDT".into(),
            event_type: "trade".into(), ts_ms: 10_000, price: Some(100.0), size: Some(1.0),
            side: Some("buy".into()), bid: None, ask: None, bid_size: None, ask_size: None,
            funding_rate: None, open_interest: None, liquidation_side: None,
        };
        let state = SymbolState {
            venue: event.venue.clone(), symbol: event.symbol.clone(),
            last_event_ts_ms: Some(event.ts_ms), last_price_ts_ms: Some(9_900),
            ewma_abs_return: 0.02, state_quality: 0.8, ..SymbolState::default()
        };
        let values = measurements_from_provider_state(&schema("symbol_state.ewma_abs_return"), &event, &state).unwrap();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].raw_value, Some(0.02));
        assert_eq!(values[0].event_time_ms, 9_900);
        assert_eq!(values[0].available_at_ms, 10_000);
        assert_eq!(values[0].quality, 0.8);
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
            last_event_ts_ms: Some(event.ts_ms), last_price_ts_ms: Some(1_000),
            ewma_abs_return: 0.02, state_quality: 1.0, ..SymbolState::default()
        };
        let values = measurements_from_provider_state(
            &schema("symbol_state.ewma_abs_return"), &event, &state,
        ).unwrap();
        assert_eq!(values[0].raw_value, None);
        assert_eq!(values[0].quality, 0.0);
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
    }
}
