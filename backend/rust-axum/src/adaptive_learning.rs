//! MongoDB lifecycle for the V2 adaptive relationship shadow model.
//!
//! Snapshots share the existing append-only V2 relationship ledger. This module
//! never changes V1 signals, risk checks, broker state, or order dispatch.

use super::*;
use qoin_market_space::MarketVector;
use qoin_set_theoretic_attention::{adaptive::ADAPTIVE_SCHEMA_VERSION, AdaptiveConfig, AdaptiveDecision, AdaptiveError, AdaptiveModelState};

fn adaptive_replay_sort() -> Document {
    doc! {
        "event_time_cutoff_ms": 1,
        "available_at_ms": 1,
        "vector_id": 1,
    }
}

fn adaptive_snapshot_event_id(venue: &str, symbol: &str, vector_id: &str, revision: u64) -> String {
    format!("adaptive:{venue}:{symbol}:{vector_id}:r{revision}")
}

fn env_i64(name: &str, default: i64) -> Result<i64, String> {
    match env::var(name) {
        Ok(value) => value.parse::<i64>().map_err(|error| format!("{name}: {error}")),
        Err(_) => Ok(default),
    }
}

fn env_f64(name: &str, default: f64) -> Result<f64, String> {
    match env::var(name) {
        Ok(value) => value.parse::<f64>().map_err(|error| format!("{name}: {error}")),
        Err(_) => Ok(default),
    }
}

fn env_bool(name: &str, default: bool) -> Result<bool, String> {
    match env::var(name) {
        Ok(value) => value.parse::<bool>().map_err(|error| format!("{name}: {error}")),
        Err(_) => Ok(default),
    }
}

fn adaptive_config() -> Result<AdaptiveConfig, String> {
    let mut config = AdaptiveConfig::default();
    config.snapshot_interval_ms = env_i64("QOIN_ADAPTIVE_SNAPSHOT_INTERVAL_MS", config.snapshot_interval_ms)?;
    config.minimum_stable_observations = env_i64(
        "QOIN_ADAPTIVE_MIN_STABLE_OBSERVATIONS",
        config.minimum_stable_observations as i64,
    )?.try_into().map_err(|_| "QOIN_ADAPTIVE_MIN_STABLE_OBSERVATIONS must be positive".to_owned())?;
    config.stability_tolerance = env_f64(
        "QOIN_ADAPTIVE_STABILITY_TOLERANCE",
        config.stability_tolerance,
    )?;
    config.label_horizon_ms = env_i64("QOIN_ADAPTIVE_LABEL_HORIZON_MS", config.label_horizon_ms)?;
    let adaptive_live_weight = env_f64("QOIN_ADAPTIVE_LIVE_WEIGHT", config.live_weight)?;
    let adaptive_learned_weight = env_f64("QOIN_ADAPTIVE_LEARNED_WEIGHT", config.learned_weight)?;
    config.live_weight = env_f64("QOIN_STATE_PACED_LIVE_WEIGHT", adaptive_live_weight)?;
    config.learned_weight = env_f64("QOIN_STATE_PACED_LEARNED_WEIGHT", adaptive_learned_weight)?;
    config.enable_learned_influence = env_bool("QOIN_ADAPTIVE_ENABLE_LEARNED_INFLUENCE", false)?;
    config.validation_passed = env_bool("QOIN_ADAPTIVE_VALIDATION_PASSED", false)?;
    config.risk_checks_passed = env_bool("QOIN_ADAPTIVE_RISK_CHECKS_PASSED", false)?;
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}

async fn attach_matured_labels(
    events: &Collection<Document>,
    state: &mut AdaptiveModelState,
    current_event_time_ms: i64,
    config: &AdaptiveConfig,
) -> Result<(), String> {
    let pending = state.pending_outcomes.clone();
    for sample in pending {
        let earliest_label_ms = sample.decision_ts_ms.saturating_add(sample.horizon_ms);
        if earliest_label_ms > current_event_time_ms {
            continue;
        }
        let filter = doc! {
            "venue": &state.venue,
            "symbol": &state.symbol,
            "event_type": "trade",
            "ts_ms": { "$gte": earliest_label_ms, "$lte": current_event_time_ms },
            "price": { "$gt": 0.0 },
        };
        let options = FindOneOptions::builder()
            .sort(doc! { "ts_ms": 1, "event_id": 1 })
            .build();
        let Some(mut document) = events.find_one(filter, Some(options)).await.map_err(|error| error.to_string())? else {
            continue;
        };
        document.remove("_id");
        let future = mongodb::bson::from_document::<MarketEvent>(document).map_err(|error| error.to_string())?;
        let Some(future_price) = future.price.filter(|price| price.is_finite() && *price > 0.0) else {
            continue;
        };
        let realized_return_bps = ((future_price / sample.reference_price) - 1.0) * 10_000.0;
        match state.label_outcome(
            &sample.decision_id,
            future.ts_ms,
            &future.event_id,
            realized_return_bps,
            config,
        ) {
            Ok(_) => {}
            Err(AdaptiveError::InvalidState) => {
                // Drift guard rejected the whole batch. Restore the last good
                // shadow snapshot and keep V1 ingestion independent.
                state.rollback_last_good().map_err(|error| error.to_string())?;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}

async fn replay_vectors_after_snapshot(
    vectors: &Collection<Document>,
    events: &Collection<Document>,
    state: &mut AdaptiveModelState,
    current_vector_id: &str,
    config: &AdaptiveConfig,
) -> Result<bool, String> {
    let filter = doc! {
        "venue": &state.venue,
        "symbol": &state.symbol,
        "event_time_cutoff_ms": { "$gte": state.last_event_time_ms },
    };
    let options = FindOptions::builder().sort(adaptive_replay_sort()).build();
    let mut cursor = vectors.find(filter, Some(options)).await.map_err(|error| error.to_string())?;
    let mut found_anchor = false;
    let mut found_current = false;
    while let Some(mut document) = cursor.try_next().await.map_err(|error| error.to_string())? {
        let vector_id = document.get_str("vector_id").unwrap_or_default().to_owned();
        if !found_anchor {
            if vector_id == state.last_vector_id { found_anchor = true; }
            continue;
        }
        let source_event_id = document.get_str("source_event_id").ok().map(str::to_owned);
        let source_event_type = document.get_str("source_event_type").ok().map(str::to_owned);
        let source_event_price = document.get_f64("source_event_price").ok();
        for key in ["_id", "stored_at", "source_event_id", "source_event_type", "source_event_price"] {
            document.remove(key);
        }
        let Ok(vector) = mongodb::bson::from_document::<MarketVector>(document) else {
            return Ok(false);
        };
        if state.observe(&vector, config).is_err() {
            return Ok(false);
        }
        attach_matured_labels(events, state, vector.event_time_cutoff_ms, config).await?;
        if source_event_type.as_deref() == Some("trade") {
            if let (Some(event_id), Some(price)) = (source_event_id, source_event_price) {
                if price.is_finite() && price > 0.0 {
                    state.record_decision(event_id, vector.event_time_cutoff_ms, price, config)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
        if vector_id == current_vector_id {
            found_current = true;
            break;
        }
    }
    Ok(found_anchor && found_current)
}


async fn latest_resumable_state(
    ledger: &Collection<Document>,
    vector: &MarketVector,
) -> Result<Option<AdaptiveModelState>, String> {
    let filter = doc! {
        "record_type": "adaptive_model_snapshot",
        "venue": &vector.venue,
        "symbol": &vector.symbol,
    };
    let options = FindOneOptions::builder()
        .sort(doc! { "recorded_at_ms": -1, "snapshot_revision": -1 })
        .build();
    let Some(mut document) = ledger.find_one(filter, Some(options)).await
        .map_err(|error| format!("adaptive snapshot lookup failed: {error}"))?
    else {
        return Ok(None);
    };
    document.remove("_id");
    document.remove("stored_at");
    let state = mongodb::bson::from_document::<AdaptiveModelState>(document)
        .map_err(|error| format!("adaptive snapshot is invalid: {error}"))?;
    if state.venue != vector.venue || state.symbol != vector.symbol
        || !state.can_resume(vector.available_at_ms)
    {
        return Ok(None);
    }
    Ok(Some(state))
}

/// Update the existing V2 learner entirely in memory. The caller stores this
/// exact AdaptiveModelState inside the active session checkpoint; no append-only
/// snapshot or vector/event collection is written.
pub(super) fn update_adaptive_state_memory(
    cached_state: &mut Option<AdaptiveModelState>,
    vector: &MarketVector,
    decision_id: &str,
    reference_price: Option<f64>,
    is_trade: bool,
    live_score: f64,
) -> Result<AdaptiveDecision, String> {
    let runtime_config = adaptive_config()?;
    let (mut state, config) = if let Some(existing) = cached_state.take() {
        if !existing.can_resume(vector.available_at_ms) {
            return Err("cached adaptive checkpoint cannot be resumed; refusing to cold-reset learned state".to_owned());
        }
        let mut config = existing.config.clone();
        config.snapshot_interval_ms = runtime_config.snapshot_interval_ms;
        config.enable_learned_influence = runtime_config.enable_learned_influence;
        config.validation_passed = runtime_config.validation_passed;
        config.risk_checks_passed = runtime_config.risk_checks_passed;
        (existing, config)
    } else {
        (
            AdaptiveModelState::new(vector, &runtime_config).map_err(|error| error.to_string())?,
            runtime_config.clone(),
        )
    };

    if state.last_vector_id != vector.vector_id {
        state.observe(vector, &config).map_err(|error| error.to_string())?;
    }

    if is_trade {
        if let Some(price) = reference_price.filter(|value| value.is_finite() && *value > 0.0) {
            for sample in state.pending_outcomes.clone() {
                let earliest_label_ms = sample.decision_ts_ms.saturating_add(sample.horizon_ms);
                if earliest_label_ms > vector.event_time_cutoff_ms { continue; }
                let realized_return_bps = ((price / sample.reference_price) - 1.0) * 10_000.0;
                match state.label_outcome(
                    &sample.decision_id,
                    vector.event_time_cutoff_ms,
                    &vector.vector_id,
                    realized_return_bps,
                    &config,
                ) {
                    Ok(_) => {}
                    Err(AdaptiveError::InvalidState) => {
                        state.rollback_last_good().map_err(|error| error.to_string())?;
                    }
                    Err(error) => return Err(error.to_string()),
                }
            }
        }
    }

    if let Some(price) = reference_price.filter(|value| value.is_finite() && *value > 0.0) {
        if !decision_id.trim().is_empty() && state.last_vector_id == vector.vector_id {
            state.record_decision(decision_id, vector.event_time_cutoff_ms, price, &config)
                .map_err(|error| error.to_string())?;
        }
    }
    state.config = config.clone();
    let decision = state.decision(live_score, &config).map_err(|error| error.to_string())?;
    *cached_state = Some(state);
    Ok(decision)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn update_adaptive_state(
    cache: &Arc<RwLock<HashMap<String, AdaptiveModelState>>>,
    events: &Collection<Document>,
    vectors: &Collection<Document>,
    ledger: &Collection<Document>,
    vector: &MarketVector,
    decision_id: &str,
    reference_price: Option<f64>,
    live_score: f64,
) -> Result<AdaptiveDecision, String> {
    if !crate::legacy_write_guards::explicitly_enabled("QOIN_SET_RELATION_LEDGER_WRITES_ENABLED") {
        return Err("legacy adaptive snapshots in set_relation_ledger are disabled by default".to_owned());
    }
    let runtime_config = adaptive_config()?;
    let cache_key = format!("{}:{}", vector.venue, vector.symbol);
    let cached = cache.read().map_err(|_| "adaptive state cache lock poisoned".to_owned())?
        .get(&cache_key).cloned();

    let mut did_resume = false;
    let (mut state, config) = if let Some(cached_state) = cached {
        if !cached_state.can_resume(vector.available_at_ms) {
            return Err("cached adaptive checkpoint cannot be resumed; refusing to cold-reset learned state".to_owned());
        }
        let mut stored_config = cached_state.config.clone();
        stored_config.snapshot_interval_ms = runtime_config.snapshot_interval_ms;
        stored_config.enable_learned_influence = runtime_config.enable_learned_influence;
        stored_config.validation_passed = runtime_config.validation_passed;
        stored_config.risk_checks_passed = runtime_config.risk_checks_passed;
        did_resume = true;
        (cached_state, stored_config)
    } else if let Some(resumed_state) = latest_resumable_state(ledger, vector).await? {
        let mut stored_config = resumed_state.config.clone();
        stored_config.snapshot_interval_ms = runtime_config.snapshot_interval_ms;
        stored_config.enable_learned_influence = runtime_config.enable_learned_influence;
        stored_config.validation_passed = runtime_config.validation_passed;
        stored_config.risk_checks_passed = runtime_config.risk_checks_passed;
        let mut resumed_state = resumed_state;
        let recovered = replay_vectors_after_snapshot(
            vectors, events, &mut resumed_state, &vector.vector_id, &stored_config,
        ).await?;
        if !recovered {
            return Err("adaptive checkpoint history is incomplete; refusing to cold-reset learned state".to_owned());
        }
        did_resume = true;
        (resumed_state, stored_config)
    } else {
        (
            AdaptiveModelState::new(vector, &runtime_config).map_err(|error| error.to_string())?,
            runtime_config.clone(),
        )
    };

    // A cached state is already at the prior frame; a database-recovered state
    // has replayed through the current frame; a new state starts at this frame.
    if !did_resume || state.last_vector_id != vector.vector_id {
        if state.last_vector_id != vector.vector_id {
            state.observe(vector, &config).map_err(|error| error.to_string())?;
        }
        attach_matured_labels(events, &mut state, vector.event_time_cutoff_ms, &config).await?;
        if let Some(price) = reference_price.filter(|price| price.is_finite() && *price > 0.0) {
            state.record_decision(decision_id, vector.event_time_cutoff_ms, price, &config)
                .map_err(|error| error.to_string())?;
        }
    }
    state.config = config.clone();

    let decision = state.decision(live_score, &config).map_err(|error| error.to_string())?;
    let should_persist = state.snapshot_at_ms == 0
        || vector.available_at_ms.saturating_sub(state.snapshot_at_ms) >= config.snapshot_interval_ms
        || state.version != state.persisted_version
        || state.warmup.phase != state.persisted_warmup_phase;
    if should_persist {
        let previous_snapshot = (
            state.snapshot_at_ms,
            state.persisted_version,
            state.persisted_warmup_phase,
            state.snapshot_revision,
        );
        state.snapshot_revision = state.snapshot_revision.saturating_add(1);
        state.snapshot_at_ms = vector.available_at_ms;
        state.persisted_version = state.version;
        state.persisted_warmup_phase = state.warmup.phase;
        let mut document = mongodb::bson::to_document(&state).map_err(|error| error.to_string())?;
        document.insert("record_type", "adaptive_model_snapshot");
        document.insert("venue", &vector.venue);
        document.insert("symbol", &vector.symbol);
        document.insert("event_id", adaptive_snapshot_event_id(
            &vector.venue, &vector.symbol, &vector.vector_id, state.snapshot_revision,
        ));
        document.insert("recorded_at_ms", vector.available_at_ms);
        document.insert("stored_at", mongodb::bson::DateTime::now());
        match ledger.insert_one(document, None).await {
            Ok(_) => {}
            Err(error) if error.to_string().contains("E11000") => {}
            Err(error) => {
                state.snapshot_at_ms = previous_snapshot.0;
                state.persisted_version = previous_snapshot.1;
                state.persisted_warmup_phase = previous_snapshot.2;
                state.snapshot_revision = previous_snapshot.3;
                cache.write().map_err(|_| "adaptive state cache lock poisoned".to_owned())?
                    .insert(cache_key, state);
                return Err(format!("adaptive snapshot persistence failed: {error}"));
            }
        }
    }
    cache.write().map_err(|_| "adaptive state cache lock poisoned".to_owned())?
        .insert(cache_key, state);
    let _ = did_resume;
    Ok(decision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_snapshot_event_ids_are_revisioned_and_deterministic() {
        let first = adaptive_snapshot_event_id("binance_usdm", "BTCUSDT", "vector-1", 1);
        let repeated = adaptive_snapshot_event_id("binance_usdm", "BTCUSDT", "vector-1", 1);
        let next = adaptive_snapshot_event_id("binance_usdm", "BTCUSDT", "vector-1", 2);
        assert_eq!(first, repeated);
        assert_ne!(first, next);
    }

    #[test]
    fn adaptive_replay_sort_has_stable_event_time_tie_breakers() {
        let sort = adaptive_replay_sort();
        assert_eq!(sort.get_i32("event_time_cutoff_ms").unwrap(), 1);
        assert_eq!(sort.get_i32("available_at_ms").unwrap(), 1);
        assert_eq!(sort.get_i32("vector_id").unwrap(), 1);
        assert_eq!(sort.len(), 3);
    }
}


#[cfg(test)]
mod bson_checkpoint_tests {
    use qoin_market_space::{MarketFeature, MarketVector};
    use qoin_set_theoretic_attention::{AdaptiveConfig, AdaptiveModelState};

    #[test]
    fn bson_round_trips_full_width_config_fingerprint() {
        let mut vector = MarketVector::new(
            "vector-bson-test",
            "kraken_spot",
            "BTCUSD_KRAKEN",
            "5m",
            1_700_000_000_000,
            1_700_000_000_001,
        )
        .expect("valid test vector");
        vector
            .set_value(MarketFeature::OrderFlowImbalance, Some(0.4), 1.0)
            .expect("valid adaptive feature");
        let mut state = AdaptiveModelState::new(&vector, &AdaptiveConfig::default())
            .expect("valid adaptive state");
        // Exercise BSON's full-width unsigned representation independently
        // of the deterministic fingerprint's particular high bit.
        state.config_fingerprint = u64::MAX;
        assert!(state.config_fingerprint > i64::MAX as u64);

        let document = mongodb::bson::to_document(&state)
            .expect("full-width adaptive fingerprint must serialize to BSON");
        let restored: AdaptiveModelState = mongodb::bson::from_document(document)
            .expect("BSON adaptive checkpoint must deserialize");
        assert_eq!(restored, state);
    }

    #[test]
    fn bson_round_trips_full_width_adaptive_counters() {
        let mut vector = MarketVector::new(
            "vector-bson-counter-test",
            "kraken_spot",
            "BTCUSD_KRAKEN",
            "5m",
            1_700_000_000_000,
            1_700_000_000_001,
        )
        .expect("valid test vector");
        vector.set_value(MarketFeature::OrderFlowImbalance, Some(0.4), 1.0)
            .expect("valid order-flow feature");
        vector.set_value(MarketFeature::LiquidityConcentration, Some(0.2), 1.0)
            .expect("valid liquidity feature");
        let mut state = AdaptiveModelState::new(&vector, &AdaptiveConfig::default())
            .expect("valid adaptive state");

        state.config.minimum_stable_observations = u64::MAX;
        state.warmup.stable_observation_count = u64::MAX;
        state.snapshot_revision = u64::MAX;
        state.persisted_version = u64::MAX;
        state.version = u64::MAX;
        state.stable_frame_count = u64::MAX;
        state.relationships.push(qoin_set_theoretic_attention::RelationshipCell {
            source: MarketFeature::OrderFlowImbalance,
            target: MarketFeature::LiquidityConcentration,
            observations: u64::MAX,
            contemporaneous_product_mean: 0.0,
            source_leads_target_product_mean: 0.0,
            target_leads_source_product_mean: 0.0,
            low_volatility_product_mean: None,
            high_volatility_product_mean: None,
            low_volatility_observations: u64::MAX,
            high_volatility_observations: u64::MAX,
            low_volume_product_mean: None,
            high_volume_product_mean: None,
            low_volume_observations: u64::MAX,
            high_volume_observations: u64::MAX,
            reversed_across_volatility_regimes: false,
            reversed_across_volume_regimes: false,
            last_contemporaneous_product: 0.0,
            samples: Vec::new(),
            last_event_time_ms: 0,
            last_available_at_ms: 0,
        });
        state.snapshots.push(qoin_set_theoretic_attention::AdaptiveSnapshot {
            schema_version: qoin_set_theoretic_attention::adaptive::ADAPTIVE_SCHEMA_VERSION,
            version: u64::MAX,
            created_at_ms: 1,
            shadow_weights: state.shadow_weights.clone(),
            relationship_weights: state.relationship_weights.clone(),
            config: state.config.clone(),
            config_fingerprint: u64::MAX,
            checksum: "full-width-counter-test".to_owned(),
        });

        let document = mongodb::bson::to_document(&state)
            .expect("all adaptive counters must serialize without unsigned BSON values");
        let restored: AdaptiveModelState = mongodb::bson::from_document(document)
            .expect("full-width adaptive counters must deserialize");
        assert_eq!(restored, state);
    }
}

#[cfg(test)]
mod live_checkpoint_causality_tests {
    use super::*;
    use qoin_market_space::MarketFeature;

    fn test_vector(id: &str, event_time_ms: i64, available_at_ms: i64) -> MarketVector {
        let mut vector = MarketVector::new(
            id, "test_venue", "TEST-USD", "1m", event_time_ms, available_at_ms,
        ).expect("valid causal test vector");
        vector.set_value(MarketFeature::OrderFlowImbalance, Some(0.4), 1.0)
            .expect("valid order-flow feature");
        vector.set_value(MarketFeature::LiquidityConcentration, Some(-0.2), 1.0)
            .expect("valid liquidity feature");
        vector
    }

    #[test]
    fn checkpoint_memory_labels_only_after_the_complete_forward_horizon() {
        let config = adaptive_config().expect("valid runtime adaptive config");
        let start_ms = 1_700_000_000_000_i64;
        let horizon_ms = config.label_horizon_ms;
        let mut cached_state = None;

        let first = test_vector("causal-first", start_ms, start_ms + 1);
        update_adaptive_state_memory(
            &mut cached_state, &first, "decision-first", Some(100.0), true, 0.2,
        ).expect("first live observation should initialize the checkpoint");
        assert_eq!(cached_state.as_ref().unwrap().pending_outcomes.len(), 1);
        assert!(cached_state.as_ref().unwrap().labeled_batch.is_empty());

        if horizon_ms > 1 {
            let before_horizon = start_ms + horizon_ms - 1;
            let premature = test_vector(
                "causal-before-horizon", before_horizon, before_horizon + 1,
            );
            update_adaptive_state_memory(
                &mut cached_state, &premature, "decision-before-horizon",
                Some(105.0), true, 0.3,
            ).expect("pre-horizon observation should be accepted without labeling");
            let state = cached_state.as_ref().unwrap();
            assert!(state.pending_outcomes.iter().any(|sample| sample.decision_id == "decision-first"));
            assert!(state.labeled_batch.is_empty(), "a forward outcome must not be consumed before its full horizon");
        }

        let matured_at = start_ms + horizon_ms;
        let matured = test_vector("causal-matured", matured_at, matured_at + 1);
        update_adaptive_state_memory(
            &mut cached_state, &matured, "decision-matured", Some(110.0), true, 0.4,
        ).expect("matured observation should label the prior decision");

        let state = cached_state.as_ref().unwrap();
        assert!(!state.pending_outcomes.iter().any(|sample| sample.decision_id == "decision-first"));
        let labeled = state.labeled_batch.iter()
            .find(|sample| sample.decision_id == "decision-first")
            .expect("the first decision should have one matured outcome");
        assert_eq!(labeled.evaluated_at_ms, Some(matured_at));
        assert_eq!(labeled.outcome_event_id.as_deref(), Some("causal-matured"));
        assert!((labeled.realized_return_bps.unwrap() - 1_000.0).abs() < 1e-9);
    }
}
