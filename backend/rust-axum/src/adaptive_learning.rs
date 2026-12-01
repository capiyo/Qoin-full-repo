//! MongoDB lifecycle for the V2 adaptive relationship shadow model.
//!
//! Snapshots share the existing append-only V2 relationship ledger. This module
//! never changes V1 signals, risk checks, broker state, or order dispatch.

use super::*;
use qoin_market_space::MarketVector;
use qoin_set_theoretic_attention::{AdaptiveConfig, AdaptiveDecision, AdaptiveError, AdaptiveModelState};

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
    config.warmup_ms = env_i64("QOIN_ADAPTIVE_WARMUP_MS", config.warmup_ms)?;
    config.resume_gap_ms = env_i64("QOIN_ADAPTIVE_RESUME_GAP_MS", config.resume_gap_ms)?;
    config.warmup_once_per_instrument = env_bool(
        "QOIN_ADAPTIVE_WARMUP_ONCE_PER_INSTRUMENT",
        config.warmup_once_per_instrument,
    )?;
    config.minimum_stable_observations = env_i64(
        "QOIN_ADAPTIVE_MIN_STABLE_OBSERVATIONS",
        config.minimum_stable_observations as i64,
    )?.try_into().map_err(|_| "QOIN_ADAPTIVE_MIN_STABLE_OBSERVATIONS must be positive".to_owned())?;
    config.label_horizon_ms = env_i64("QOIN_ADAPTIVE_LABEL_HORIZON_MS", config.label_horizon_ms)?;
    config.live_weight = env_f64("QOIN_ADAPTIVE_LIVE_WEIGHT", config.live_weight)?;
    config.learned_weight = env_f64("QOIN_ADAPTIVE_LEARNED_WEIGHT", config.learned_weight)?;
    config.enable_learned_influence = env_bool("QOIN_ADAPTIVE_ENABLE_LEARNED_INFLUENCE", false)?;
    config.validation_passed = env_bool("QOIN_ADAPTIVE_VALIDATION_PASSED", false)?;
    config.risk_checks_passed = env_bool("QOIN_ADAPTIVE_RISK_CHECKS_PASSED", false)?;
    config.validate().map_err(|error| error.to_string())?;
    Ok(config)
}

async fn latest_resumable_state(
    ledger: &Collection<Document>,
    vector: &MarketVector,
    config: &AdaptiveConfig,
) -> Result<Option<AdaptiveModelState>, String> {
    let filter = doc! {
        "record_type": "adaptive_model_snapshot",
        "venue": &vector.venue,
        "symbol": &vector.symbol,
    };
    let options = FindOptions::builder()
        .sort(doc! { "last_event_time_ms": -1, "last_available_at_ms": -1 })
        .limit(32)
        .build();
    let mut cursor = ledger.find(filter, Some(options)).await.map_err(|error| error.to_string())?;
    while let Some(mut document) = cursor.try_next().await.map_err(|error| error.to_string())? {
        for key in ["_id", "record_type", "event_id", "recorded_at_ms", "stored_at"] {
            document.remove(key);
        }
        let Ok(state) = mongodb::bson::from_document::<AdaptiveModelState>(document) else {
            continue;
        };
        if state.can_resume(vector.available_at_ms, config) {
            return Ok(Some(state));
        }
    }
    Ok(None)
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

pub(super) async fn update_adaptive_state(
    events: &Collection<Document>,
    ledger: &Collection<Document>,
    vector: &MarketVector,
    decision_id: &str,
    reference_price: Option<f64>,
    live_score: f64,
) -> Result<AdaptiveDecision, String> {
    let runtime_config = adaptive_config()?;
    let (mut state, config) = if runtime_config.warmup_once_per_instrument {
        match latest_resumable_state(ledger, vector, &runtime_config).await? {
            Some(resumed) => {
                // Resume with the exact persisted model parameters. Only
                // operational freshness and promotion gates are runtime values.
                let mut stored_config = resumed.config.clone();
                stored_config.resume_gap_ms = runtime_config.resume_gap_ms;
                stored_config.warmup_once_per_instrument = runtime_config.warmup_once_per_instrument;
                stored_config.enable_learned_influence = runtime_config.enable_learned_influence;
                stored_config.validation_passed = runtime_config.validation_passed;
                stored_config.risk_checks_passed = runtime_config.risk_checks_passed;
                (resumed, stored_config)
            }
            None => (
                AdaptiveModelState::new(vector, &runtime_config).map_err(|error| error.to_string())?,
                runtime_config.clone(),
            ),
        }
    } else {
        (
            AdaptiveModelState::new(vector, &runtime_config).map_err(|error| error.to_string())?,
            runtime_config.clone(),
        )
    };

    // A newly initialized/re-warmed state already contains this first vector.
    // A resumed state advances strictly to the next event-time frame.
    if state.last_vector_id != vector.vector_id {
        state.observe(vector, &config).map_err(|error| error.to_string())?;
    }
    attach_matured_labels(events, &mut state, vector.event_time_cutoff_ms, &config).await?;
    if let Some(price) = reference_price.filter(|price| price.is_finite() && *price > 0.0) {
        if !state.pending_outcomes.iter().any(|sample| sample.decision_id == decision_id)
            && !state.labeled_batch.iter().any(|sample| sample.decision_id == decision_id)
        {
            state.record_decision(decision_id, vector.event_time_cutoff_ms, price, &config)
                .map_err(|error| error.to_string())?;
        }
    }

    let decision = state.decision(live_score, &config).map_err(|error| error.to_string())?;
    let mut document = mongodb::bson::to_document(&state).map_err(|error| error.to_string())?;
    document.insert("record_type", "adaptive_model_snapshot");
    document.insert("venue", &vector.venue);
    document.insert("symbol", &vector.symbol);
    document.insert("event_id", format!("adaptive:{}:{}:{}", vector.venue, vector.symbol, vector.vector_id));
    document.insert("recorded_at_ms", vector.available_at_ms);
    document.insert("stored_at", mongodb::bson::DateTime::now());
    match ledger.insert_one(document, None).await {
        Ok(_) => {}
        Err(error) if error.to_string().contains("E11000") => {}
        Err(error) => return Err(format!("adaptive snapshot persistence failed: {error}")),
    }
    Ok(decision)
}
