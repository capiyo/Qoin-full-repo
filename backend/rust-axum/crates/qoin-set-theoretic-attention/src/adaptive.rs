//! Adaptive, non-causal relationship research over observed market-vector coordinates.
//!
//! This module is deliberately separate from V1 decision authority. It records
//! contemporaneous, lagged and volatility-conditioned association state. It
//! does not infer causality, emit calibrated probabilities, or place orders.

use qoin_market_space::{FeatureAvailability, MarketFeature, MarketVector};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// BSON has no unsigned 64-bit integer type. Keep u64 values numeric in
/// human-readable formats, but encode them as decimal strings in BSON so
/// full-width fingerprints survive checkpoint persistence without truncation.
mod serde_u64 {
    use serde::{de, Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(value: &u64, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        // Preserve the existing BSON Int64 representation whenever possible.
        // BSON has no UInt64, so only values above i64::MAX use a decimal string.
        // The deserializer accepts both legacy numeric values and overflow strings.
        match i64::try_from(*value) {
            Ok(value) => serializer.serialize_i64(value),
            Err(_) => serializer.serialize_str(&value.to_string()),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<u64, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Unsigned(u64),
            Signed(i64),
            Decimal(String),
        }

        match Repr::deserialize(deserializer)? {
            Repr::Unsigned(value) => Ok(value),
            Repr::Signed(value) => u64::try_from(value).map_err(de::Error::custom),
            Repr::Decimal(value) => value.parse::<u64>().map_err(de::Error::custom),
        }
    }
}

pub const ADAPTIVE_SCHEMA_VERSION: u16 = 3;
pub const LIVE_WEIGHT: f64 = 0.80;
pub const LEARNED_WEIGHT: f64 = 0.20;
pub const MAX_ADAPTIVE_VARIABLES: usize = 53;
pub const MAX_RELATIONSHIP_SAMPLES: usize = 64;
pub const MAX_SHADOW_LABEL_BUFFER: usize = 2_048;
pub const MAX_CONSUMED_OUTCOME_IDS: usize = 100_000;
pub const DEFAULT_WARMUP_MS: i64 = 60 * 60 * 1_000;
pub const DEFAULT_RESUME_GAP_MS: i64 = 6 * 60 * 60 * 1_000;
pub const DEFAULT_LABEL_HORIZON_MS: i64 = 5 * 60 * 1_000;
pub const MIN_OUTCOME_BATCH: usize = 16;
pub const MAX_LEARNING_RATE: f64 = 0.01;
pub const DEFAULT_WEIGHT_DECAY: f64 = 0.995;
pub const DEFAULT_DRIFT_GUARD: f64 = 0.25;

/// Coordinates actually populated by the current market-vector producer.
/// The observed-status check is still mandatory; membership here is not
/// permission to synthesize a missing value.
pub const QUALIFIED_FEATURES: [MarketFeature; 53] = MarketFeature::ALL;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveConfig {
    pub warmup_ms: i64,
    pub resume_gap_ms: i64,
    pub snapshot_interval_ms: i64,
    pub warmup_once_per_instrument: bool,
    #[serde(with = "serde_u64")]
    pub minimum_stable_observations: u64,
    pub stability_tolerance: f64,
    pub enable_interactions: bool,
    pub excluded_features: Vec<MarketFeature>,
    pub label_horizon_ms: i64,
    pub live_weight: f64,
    pub learned_weight: f64,
    pub enable_learned_influence: bool,
    pub min_outcome_batch: usize,
    pub learning_rate: f64,
    pub weight_decay: f64,
    pub drift_guard: f64,
    pub validation_passed: bool,
    pub risk_checks_passed: bool,
    /// Enables parameter fitting only inside the offline walk-forward harness.
    /// Persisted/live configurations default to false.
    #[serde(default)]
    pub offline_training_mode: bool,
}

impl Default for AdaptiveConfig {
    fn default() -> Self {
        Self {
            warmup_ms: DEFAULT_WARMUP_MS,
            resume_gap_ms: DEFAULT_RESUME_GAP_MS,
            snapshot_interval_ms: 60_000,
            warmup_once_per_instrument: true,
            minimum_stable_observations: 30,
            stability_tolerance: 0.05,
            enable_interactions: true,
            excluded_features: Vec::new(),
            label_horizon_ms: DEFAULT_LABEL_HORIZON_MS,
            live_weight: LIVE_WEIGHT,
            learned_weight: LEARNED_WEIGHT,
            enable_learned_influence: false,
            min_outcome_batch: MIN_OUTCOME_BATCH,
            learning_rate: MAX_LEARNING_RATE,
            weight_decay: DEFAULT_WEIGHT_DECAY,
            drift_guard: DEFAULT_DRIFT_GUARD,
            validation_passed: false,
            risk_checks_passed: false,
            offline_training_mode: false,
        }
    }
}

impl AdaptiveConfig {
    /// Stable fingerprint of model-affecting settings. Runtime promotion and
    /// validation gates are intentionally excluded so they can change without
    /// discarding a valid per-instrument warm-up.
    pub fn model_fingerprint(&self) -> u64 {
        let mut hash = 0xcbf29ce484222325_u64;
        let mut feed = |byte: u8| { hash ^= u64::from(byte); hash = hash.wrapping_mul(0x100000001b3); };
        for byte in self.warmup_ms.to_le_bytes()
            .into_iter().chain(self.label_horizon_ms.to_le_bytes())
            .chain(self.minimum_stable_observations.to_le_bytes())
            .chain(self.stability_tolerance.to_bits().to_le_bytes())
            .chain((self.min_outcome_batch as u64).to_le_bytes())
            .chain(self.learning_rate.to_bits().to_le_bytes())
            .chain(self.weight_decay.to_bits().to_le_bytes())
            .chain(self.drift_guard.to_bits().to_le_bytes())
        { feed(byte); }
        feed(u8::from(self.enable_interactions));
        let mut excluded = self.excluded_features.clone();
        excluded.sort();
        excluded.dedup();
        for feature in excluded {
            for byte in feature.as_str().as_bytes() { feed(*byte); }
            feed(0xfe);
        }
        hash
    }

    pub fn validate(&self) -> Result<(), AdaptiveError> {
        if self.warmup_ms < DEFAULT_WARMUP_MS || self.resume_gap_ms <= 0
            || self.snapshot_interval_ms <= 0 || self.label_horizon_ms <= 0
            || self.min_outcome_batch < 2 || self.min_outcome_batch > MAX_SHADOW_LABEL_BUFFER
            || self.minimum_stable_observations == 0
            || !self.stability_tolerance.is_finite() || self.stability_tolerance <= 0.0 || self.stability_tolerance > 2.0
            || self.excluded_features.iter().any(|feature| !QUALIFIED_FEATURES.contains(feature))
            || {
                let mut excluded = self.excluded_features.clone();
                excluded.sort();
                excluded.dedup();
                excluded.len() != self.excluded_features.len()
            }
            || !self.live_weight.is_finite() || !self.learned_weight.is_finite()
            || (self.live_weight + self.learned_weight - 1.0).abs() > 1e-12
            || self.live_weight < 0.0 || self.learned_weight < 0.0
            || !self.learning_rate.is_finite() || !(0.0..=MAX_LEARNING_RATE).contains(&self.learning_rate)
            || !self.weight_decay.is_finite() || !(0.0..=1.0).contains(&self.weight_decay)
            || !self.drift_guard.is_finite() || !(0.0..=1.0).contains(&self.drift_guard)
        {
            return Err(AdaptiveError::InvalidConfig);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WarmupPhase {
    CollectOnly,
    EstablishRelationships,
    LearnInteractionsShadow,
    RefineAndCheckStability,
    AwaitingValidation,
    Ready,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WarmupState {
    pub started_at_ms: i64,
    pub last_observed_at_ms: i64,
    pub phase: WarmupPhase,
    #[serde(with = "serde_u64")]
    pub stable_observation_count: u64,
    pub trading_enabled: bool,
}

impl WarmupState {
    fn new(ts_ms: i64) -> Self {
        Self {
            started_at_ms: ts_ms,
            last_observed_at_ms: ts_ms,
            phase: WarmupPhase::CollectOnly,
            stable_observation_count: 0,
            trading_enabled: false,
        }
    }

    fn advance(&mut self, ts_ms: i64, config: &AdaptiveConfig) {
        self.last_observed_at_ms = ts_ms;
        let elapsed = ts_ms.saturating_sub(self.started_at_ms);
        self.phase = if elapsed < 15 * 60 * 1_000 {
            WarmupPhase::CollectOnly
        } else if elapsed < 30 * 60 * 1_000 {
            WarmupPhase::EstablishRelationships
        } else if elapsed < 45 * 60 * 1_000 {
            WarmupPhase::LearnInteractionsShadow
        } else if elapsed < config.warmup_ms
            || self.stable_observation_count < config.minimum_stable_observations {
            WarmupPhase::RefineAndCheckStability
        } else if config.validation_passed && config.risk_checks_passed {
            WarmupPhase::Ready
        } else {
            WarmupPhase::AwaitingValidation
        };
        self.trading_enabled = self.phase == WarmupPhase::Ready;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RelationshipSample {
    pub source_event_time_ms: i64,
    pub target_event_time_ms: i64,
    pub source_lag_event_time_ms: Option<i64>,
    pub target_lag_event_time_ms: Option<i64>,
    pub available_at_ms: i64,
    pub source_value: f64,
    pub target_value: f64,
    pub volatility_context: Option<f64>,
    pub volume_context: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RelationshipCell {
    pub source: MarketFeature,
    pub target: MarketFeature,
    #[serde(with = "serde_u64")]
    pub observations: u64,
    pub contemporaneous_product_mean: f64,
    pub source_leads_target_product_mean: f64,
    pub target_leads_source_product_mean: f64,
    pub low_volatility_product_mean: Option<f64>,
    pub high_volatility_product_mean: Option<f64>,
    #[serde(with = "serde_u64")]
    pub low_volatility_observations: u64,
    #[serde(with = "serde_u64")]
    pub high_volatility_observations: u64,
    pub low_volume_product_mean: Option<f64>,
    pub high_volume_product_mean: Option<f64>,
    #[serde(with = "serde_u64")]
    pub low_volume_observations: u64,
    #[serde(with = "serde_u64")]
    pub high_volume_observations: u64,
    pub reversed_across_volatility_regimes: bool,
    pub reversed_across_volume_regimes: bool,
    pub last_contemporaneous_product: f64,
    pub samples: Vec<RelationshipSample>,
    pub last_event_time_ms: i64,
    pub last_available_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PendingOutcome {
    pub decision_id: String,
    pub decision_ts_ms: i64,
    pub reference_price: f64,
    pub horizon_ms: i64,
    pub feature_snapshot: BTreeMap<MarketFeature, f64>,
    /// Directed pair products captured at decision time; never rebuilt from future frames.
    #[serde(default)]
    pub relationship_snapshot: BTreeMap<String, f64>,
    pub realized_return_bps: Option<f64>,
    pub evaluated_at_ms: Option<i64>,
    pub outcome_event_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveSnapshot {
    pub schema_version: u16,
    #[serde(with = "serde_u64")]
    pub version: u64,
    pub created_at_ms: i64,
    pub shadow_weights: BTreeMap<MarketFeature, f64>,
    #[serde(default)]
    pub relationship_weights: BTreeMap<String, f64>,
    pub config: AdaptiveConfig,
    #[serde(with = "serde_u64")]
    pub config_fingerprint: u64,
    pub checksum: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CompositionBreakdown {
    pub live_weight: f64,
    pub learned_weight: f64,
    pub live_component: f64,
    pub learned_component: f64,
    pub candidate_composed_score: f64,
    pub effective_score: f64,
    pub learned_influence_enabled: bool,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveDecision {
    pub live_score: f64,
    pub learned_score: f64,
    pub composition: CompositionBreakdown,
    #[serde(with = "serde_u64")]
    pub learned_state_version: u64,
    pub warmup: WarmupState,
    pub matrix: Vec<RelationshipCell>,
    pub variable_weights: BTreeMap<MarketFeature, f64>,
    #[serde(default)]
    pub relationship_weights: BTreeMap<String, f64>,
    pub trading_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveModelState {
    pub schema_version: u16,
    #[serde(default)]
    #[serde(with = "serde_u64")]
    pub snapshot_revision: u64,
    pub snapshot_at_ms: i64,
    #[serde(with = "serde_u64")]
    pub persisted_version: u64,
    pub persisted_warmup_phase: WarmupPhase,
    pub venue: String,
    pub symbol: String,
    pub warmup: WarmupState,
    pub variables: Vec<MarketFeature>,
    pub variable_weights: BTreeMap<MarketFeature, f64>,
    pub shadow_weights: BTreeMap<MarketFeature, f64>,
    #[serde(default)]
    pub relationship_weights: BTreeMap<String, f64>,
    pub relationships: Vec<RelationshipCell>,
    pub pending_outcomes: Vec<PendingOutcome>,
    pub labeled_batch: Vec<PendingOutcome>,
    /// Recent future trade IDs already consumed by a matured label, across batches.
    #[serde(default)]
    pub consumed_outcome_event_ids: BTreeMap<String, i64>,
    pub snapshots: Vec<AdaptiveSnapshot>,
    #[serde(with = "serde_u64")]
    pub version: u64,
    pub config: AdaptiveConfig,
    #[serde(with = "serde_u64")]
    pub config_fingerprint: u64,
    pub last_vector_id: String,
    pub last_event_time_ms: i64,
    pub last_available_at_ms: i64,
    pub previous_values: BTreeMap<MarketFeature, (i64, f64)>,
    pub previous_volatility: Option<f64>,
    #[serde(with = "serde_u64")]
    pub stable_frame_count: u64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AdaptiveError {
    #[error("invalid adaptive configuration")]
    InvalidConfig,
    #[error("market vectors must be chronological and have matching instrument identity")]
    InvalidChronology,
    #[error("outcome label is premature or invalid")]
    PrematureOutcome,
    #[error("adaptive state is invalid or corrupt")]
    InvalidState,
    #[error("unknown pending decision label")]
    UnknownDecision,
}

fn observed_values(vector: &MarketVector) -> BTreeMap<MarketFeature, f64> {
    QUALIFIED_FEATURES.iter().filter_map(|feature| {
        let coordinate = vector.coordinates.get(feature)?;
        if coordinate.status != FeatureAvailability::Observed {
            return None;
        }
        coordinate.value.filter(|value| value.is_finite()).map(|value| (*feature, value.clamp(-1.0, 1.0)))
    }).collect()
}

fn mean_update(previous: f64, next: f64, count: u64) -> f64 {
    previous + (next - previous) / (count.max(1) as f64)
}

fn relationship_key(source: MarketFeature, target: MarketFeature) -> String {
    format!("{}::{}", source.as_str(), target.as_str())
}

fn snapshot_checksum_with_relationships(
    version: u64,
    created_at_ms: i64,
    config_fingerprint: u64,
    weights: &BTreeMap<MarketFeature, f64>,
    relationship_weights: &BTreeMap<String, f64>,
) -> String {
    let base = snapshot_checksum(version, created_at_ms, config_fingerprint, weights);
    let mut hash = 0xcbf29ce484222325_u64;
    let mut feed = |byte: u8| {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    };
    for byte in base.as_bytes() { feed(*byte); }
    for (key, weight) in relationship_weights {
        for byte in key.as_bytes().iter().copied().chain(weight.to_bits().to_le_bytes()) {
            feed(byte);
        }
        feed(0xfe);
    }
    format!("{hash:016x}")
}

fn snapshot_checksum(version: u64, created_at_ms: i64, config_fingerprint: u64, weights: &BTreeMap<MarketFeature, f64>) -> String {
    // Stable, platform-independent checksum over enum order and IEEE-754 bits.
    let mut hash = 0xcbf29ce484222325_u64;
    let mut feed = |byte: u8| {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    };
    for byte in version.to_le_bytes().into_iter().chain(created_at_ms.to_le_bytes()).chain(config_fingerprint.to_le_bytes()) {
        feed(byte);
    }
    for (feature, weight) in weights {
        for byte in feature.as_str().as_bytes().iter().copied().chain(weight.to_bits().to_le_bytes()) {
            feed(byte);
        }
        feed(0xff);
    }
    format!("{hash:016x}")
}

impl AdaptiveModelState {
    pub fn new(vector: &MarketVector, config: &AdaptiveConfig) -> Result<Self, AdaptiveError> {
        config.validate()?;
        vector.validate().map_err(|_| AdaptiveError::InvalidState)?;
        let mut variables = QUALIFIED_FEATURES.iter().copied()
            .filter(|feature| !config.excluded_features.contains(feature))
            .filter(|feature| vector.value(*feature).is_some())
            .take(MAX_ADAPTIVE_VARIABLES)
            .collect::<Vec<_>>();
        variables.sort();
        let initial_weight = if variables.is_empty() { 0.0 } else { 1.0 / variables.len() as f64 };
        let variable_weights = variables.iter().map(|feature| (*feature, initial_weight)).collect();
        let shadow_weights = variables.iter().map(|feature| (*feature, 0.0)).collect::<BTreeMap<_, _>>();
        let previous_values = observed_values(vector).into_iter()
            .filter(|(feature, _)| !config.excluded_features.contains(feature))
            .map(|(feature, value)| (feature, (vector.event_time_cutoff_ms, value)))
            .collect();
        let previous_volatility = vector.value(MarketFeature::RealizedVolatility);
        let config_fingerprint = config.model_fingerprint();
        let initial_snapshot = AdaptiveSnapshot {
            schema_version: ADAPTIVE_SCHEMA_VERSION,
            version: 0,
            created_at_ms: vector.available_at_ms,
            shadow_weights: shadow_weights.clone(),
            relationship_weights: BTreeMap::new(),
            config: config.clone(),
            config_fingerprint,
            checksum: snapshot_checksum_with_relationships(
                0, vector.available_at_ms, config_fingerprint, &shadow_weights, &BTreeMap::new(),
            ),
        };
        Ok(Self {
            schema_version: ADAPTIVE_SCHEMA_VERSION,
            snapshot_revision: 0,
            snapshot_at_ms: 0,
            persisted_version: 0,
            persisted_warmup_phase: WarmupPhase::CollectOnly,
            venue: vector.venue.clone(),
            symbol: vector.symbol.clone(),
            warmup: WarmupState::new(vector.event_time_cutoff_ms),
            variables,
            variable_weights,
            shadow_weights,
            relationship_weights: BTreeMap::new(),
            relationships: Vec::new(),
            pending_outcomes: Vec::new(),
            labeled_batch: Vec::new(),
            consumed_outcome_event_ids: BTreeMap::new(),
            snapshots: vec![initial_snapshot],
            version: 0,
            config: config.clone(),
            config_fingerprint,
            last_vector_id: vector.vector_id.clone(),
            last_event_time_ms: vector.event_time_cutoff_ms,
            last_available_at_ms: vector.available_at_ms,
            previous_values,
            previous_volatility,
            stable_frame_count: 0,
        })
    }

    pub fn validate(&self) -> Result<(), AdaptiveError> {
        if self.schema_version != ADAPTIVE_SCHEMA_VERSION || self.config.validate().is_err()
            || self.config.model_fingerprint() != self.config_fingerprint
            || self.venue.trim().is_empty()
            || self.symbol.trim().is_empty() || self.warmup.started_at_ms <= 0
            || self.last_vector_id.trim().is_empty()
            || self.snapshot_at_ms < 0
            || (self.snapshot_at_ms > 0 && self.snapshot_at_ms > self.last_available_at_ms)
            || self.persisted_version > self.version
            || self.last_event_time_ms < self.warmup.started_at_ms
            || self.variables.len() > MAX_ADAPTIVE_VARIABLES
            || self.variables.windows(2).any(|pair| pair[0] >= pair[1])
            || self.variable_weights.values().chain(self.shadow_weights.values())
                .chain(self.relationship_weights.values())
                .any(|weight| !weight.is_finite() || !(-1.0..=1.0).contains(weight))
            || self.snapshots.is_empty() || self.snapshots.len() > 2
            || self.snapshots.last().is_some_and(|snapshot|
                snapshot.version == self.version
                    && (snapshot.shadow_weights != self.shadow_weights
                        || snapshot.relationship_weights != self.relationship_weights))
            || self.snapshots.iter().any(|snapshot| {
                snapshot.schema_version != ADAPTIVE_SCHEMA_VERSION
                    || snapshot.version > self.version
                    || snapshot.created_at_ms > self.last_available_at_ms
                    || snapshot.config.validate().is_err()
                    || snapshot.config_fingerprint != self.config_fingerprint
                    || snapshot.config.model_fingerprint() != self.config_fingerprint
                    || (snapshot.checksum != snapshot_checksum_with_relationships(
                        snapshot.version, snapshot.created_at_ms, snapshot.config_fingerprint,
                        &snapshot.shadow_weights, &snapshot.relationship_weights,
                    ) && !(snapshot.relationship_weights.is_empty()
                        && snapshot.checksum == snapshot_checksum(
                            snapshot.version, snapshot.created_at_ms, snapshot.config_fingerprint, &snapshot.shadow_weights,
                        )))
                    || snapshot.shadow_weights.values().chain(snapshot.relationship_weights.values())
                        .any(|weight| !weight.is_finite() || !(-1.0..=1.0).contains(weight))
            })
            || self.pending_outcomes.iter().any(|sample| {
                sample.decision_id.is_empty() || sample.decision_ts_ms <= 0
                    || sample.decision_ts_ms > self.last_event_time_ms || sample.horizon_ms <= 0
                    || !sample.reference_price.is_finite() || sample.reference_price <= 0.0
                    || sample.realized_return_bps.is_some() || sample.evaluated_at_ms.is_some()
                    || sample.feature_snapshot.values().chain(sample.relationship_snapshot.values())
                        .any(|value| !value.is_finite() || !(-1.0..=1.0).contains(value))
            })
            || self.labeled_batch.len() > MAX_SHADOW_LABEL_BUFFER
            || self.consumed_outcome_event_ids.len() > MAX_CONSUMED_OUTCOME_IDS
            || self.consumed_outcome_event_ids.iter().any(|(id, ts)| {
                id.trim().is_empty() || *ts <= 0 || *ts > self.last_available_at_ms
            })
            || self.labeled_batch.iter().filter_map(|sample| sample.outcome_event_id.as_deref())
                .collect::<std::collections::BTreeSet<_>>().len() != self.labeled_batch.len()
            || self.labeled_batch.iter().any(|sample| {
                sample.realized_return_bps.is_none() || sample.evaluated_at_ms.is_none()
                    || sample.outcome_event_id.as_deref().is_none_or(str::is_empty)
                    || sample.evaluated_at_ms.is_some_and(|ts| ts < sample.decision_ts_ms.saturating_add(sample.horizon_ms)
                        || ts > self.last_available_at_ms)
            })
            || self.relationships.iter().any(|cell| {
                cell.source == cell.target || !self.variables.contains(&cell.source) || !self.variables.contains(&cell.target)
                    || cell.observations == 0 || cell.last_event_time_ms <= 0
                    || cell.last_event_time_ms > self.last_event_time_ms
                    || cell.last_available_at_ms > self.last_available_at_ms
                    || cell.samples.len() > MAX_RELATIONSHIP_SAMPLES
                    || !cell.contemporaneous_product_mean.is_finite()
                    || !cell.source_leads_target_product_mean.is_finite()
                    || !cell.target_leads_source_product_mean.is_finite()
                    || !cell.last_contemporaneous_product.is_finite()
                    || [cell.low_volatility_product_mean, cell.high_volatility_product_mean,
                        cell.low_volume_product_mean, cell.high_volume_product_mean]
                        .into_iter().flatten().any(|value| !value.is_finite())
                    || cell.samples.windows(2).any(|pair| pair[0].available_at_ms > pair[1].available_at_ms)
                    || cell.samples.iter().any(|sample| sample.available_at_ms < sample.source_event_time_ms
                        || sample.available_at_ms < sample.target_event_time_ms
                        || sample.source_lag_event_time_ms.is_some_and(|ts| ts > sample.source_event_time_ms)
                        || sample.target_lag_event_time_ms.is_some_and(|ts| ts > sample.target_event_time_ms)
                        || !sample.source_value.is_finite() || !(-1.0..=1.0).contains(&sample.source_value)
                        || !sample.target_value.is_finite() || !(-1.0..=1.0).contains(&sample.target_value)
                        || sample.volatility_context.is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value))
                        || sample.volume_context.is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value)))
            })
        {
            return Err(AdaptiveError::InvalidState);
        }
        Ok(())
    }

    /// Incorporate one causally available market-vector frame. Only observed
    /// coordinates participate; missing and not_applicable values stay absent.
    pub fn observe(&mut self, vector: &MarketVector, config: &AdaptiveConfig) -> Result<(), AdaptiveError> {
        config.validate()?;
        vector.validate().map_err(|_| AdaptiveError::InvalidState)?;
        if config.model_fingerprint() != self.config_fingerprint
            || vector.venue != self.venue || vector.symbol != self.symbol
            || vector.event_time_cutoff_ms < self.last_event_time_ms
            || vector.vector_id == self.last_vector_id
            || vector.available_at_ms < self.last_available_at_ms
            || vector.available_at_ms < vector.event_time_cutoff_ms
        {
            return Err(AdaptiveError::InvalidChronology);
        }

        self.config = config.clone();
        let values = observed_values(vector).into_iter()
            .filter(|(feature, _)| !config.excluded_features.contains(feature))
            .collect::<BTreeMap<_, _>>();
        for feature in values.keys() {
            if !self.variables.contains(feature) && self.variables.len() < MAX_ADAPTIVE_VARIABLES {
                self.variables.push(*feature);
                self.variables.sort();
                self.variable_weights.entry(*feature).or_insert(0.0);
            }
        }

        let volatility = values.get(&MarketFeature::RealizedVolatility).copied();
        let elapsed_warmup_ms = vector.event_time_cutoff_ms.saturating_sub(self.warmup.started_at_ms);
        // The first 15 minutes collect only. Contemporaneous relationships are
        // established from minute 15; lead/lag and context-conditioned learning
        // begin only after minute 30.
        let relationships_enabled = elapsed_warmup_ms >= 15 * 60 * 1_000;
        let lagged_context_enabled = elapsed_warmup_ms >= 30 * 60 * 1_000;
        let mut frame_stable = true;
        let mut frame_has_relationship = false;
        let volume_context = vector.value(MarketFeature::VolumeDelta)
            .filter(|value| value.is_finite()).map(|value| value.clamp(-1.0, 1.0));
        if config.enable_interactions && relationships_enabled {
        for source in &self.variables {
            let Some(source_value) = values.get(source).copied() else { continue; };
            for target in &self.variables {
                if source == target { continue; }
                let Some(target_value) = values.get(target).copied() else { continue; };
                let source_previous = self.previous_values.get(source).copied();
                let target_previous = self.previous_values.get(target).copied();
                let cell = self.relationships.iter_mut().find(|cell| cell.source == *source && cell.target == *target);
                let cell = match cell {
                    Some(cell) => cell,
                    None => {
                        self.relationships.push(RelationshipCell {
                            source: *source, target: *target, observations: 0,
                            contemporaneous_product_mean: 0.0,
                            source_leads_target_product_mean: 0.0,
                            target_leads_source_product_mean: 0.0,
                            low_volatility_product_mean: None,
                            high_volatility_product_mean: None,
                            low_volatility_observations: 0,
                            high_volatility_observations: 0,
                            low_volume_product_mean: None,
                            high_volume_product_mean: None,
                            low_volume_observations: 0,
                            high_volume_observations: 0,
                            reversed_across_volatility_regimes: false,
                            reversed_across_volume_regimes: false,
                            last_contemporaneous_product: 0.0,
                            samples: Vec::new(),
                            last_event_time_ms: vector.event_time_cutoff_ms,
                            last_available_at_ms: vector.available_at_ms,
                        });
                        self.relationships.last_mut().expect("relationship just inserted")
                    }
                };
                let next_count = cell.observations + 1;
                let product = source_value * target_value;
                if cell.observations > 0 && (product - cell.last_contemporaneous_product).abs() > config.stability_tolerance {
                    frame_stable = false;
                }
                frame_has_relationship = true;
                cell.last_contemporaneous_product = product;
                cell.contemporaneous_product_mean = mean_update(cell.contemporaneous_product_mean, product, next_count);
                if lagged_context_enabled {
                    if let Some((_, previous_source)) = source_previous {
                        cell.source_leads_target_product_mean = mean_update(
                            cell.source_leads_target_product_mean, previous_source * target_value, next_count
                        );
                    }
                    if let Some((_, previous_target)) = target_previous {
                        cell.target_leads_source_product_mean = mean_update(
                            cell.target_leads_source_product_mean, previous_target * source_value, next_count
                        );
                    }
                }
                if lagged_context_enabled {
                if let Some(vol) = volatility {
                    if vol.abs() >= 0.5 {
                        cell.high_volatility_observations += 1;
                        cell.high_volatility_product_mean = Some(mean_update(
                            cell.high_volatility_product_mean.unwrap_or(0.0), product, cell.high_volatility_observations
                        ));
                    } else {
                        cell.low_volatility_observations += 1;
                        cell.low_volatility_product_mean = Some(mean_update(
                            cell.low_volatility_product_mean.unwrap_or(0.0), product, cell.low_volatility_observations
                        ));
                    }
                }
                if let Some(volume) = volume_context {
                    if volume.abs() >= 0.5 {
                        cell.high_volume_observations += 1;
                        cell.high_volume_product_mean = Some(mean_update(
                            cell.high_volume_product_mean.unwrap_or(0.0), product, cell.high_volume_observations
                        ));
                    } else {
                        cell.low_volume_observations += 1;
                        cell.low_volume_product_mean = Some(mean_update(
                            cell.low_volume_product_mean.unwrap_or(0.0), product, cell.low_volume_observations
                        ));
                    }
                }
                }
                if let (Some(low), Some(high)) = (cell.low_volatility_product_mean, cell.high_volatility_product_mean) {
                    cell.reversed_across_volatility_regimes = low.signum() != high.signum()
                        && low.abs() > f64::EPSILON && high.abs() > f64::EPSILON;
                }
                if let (Some(low), Some(high)) = (cell.low_volume_product_mean, cell.high_volume_product_mean) {
                    cell.reversed_across_volume_regimes = low.signum() != high.signum()
                        && low.abs() > f64::EPSILON && high.abs() > f64::EPSILON;
                }
                cell.samples.push(RelationshipSample {
                    source_event_time_ms: vector.event_time_cutoff_ms,
                    target_event_time_ms: vector.event_time_cutoff_ms,
                    source_lag_event_time_ms: lagged_context_enabled.then(|| source_previous.map(|item| item.0)).flatten(),
                    target_lag_event_time_ms: lagged_context_enabled.then(|| target_previous.map(|item| item.0)).flatten(),
                    available_at_ms: vector.available_at_ms,
                    source_value,
                    target_value,
                    volatility_context: lagged_context_enabled.then_some(volatility).flatten(),
                    volume_context: lagged_context_enabled.then_some(volume_context).flatten(),
                });
                if cell.samples.len() > MAX_RELATIONSHIP_SAMPLES { cell.samples.remove(0); }
                cell.observations = next_count;
                cell.last_event_time_ms = vector.event_time_cutoff_ms;
                cell.last_available_at_ms = vector.available_at_ms;
            }
        }

        }
        if !frame_has_relationship {
            frame_stable = !values.is_empty() && values.iter().all(|(feature, value)| {
                self.previous_values.get(feature)
                    .is_none_or(|(_, previous)| (value - previous).abs() <= config.stability_tolerance)
            });
        }
        // A missing or not_applicable coordinate is absent from this frame.
        // Drop its prior value rather than carrying stale data into a decision.
        self.previous_values.retain(|feature, _| values.contains_key(feature));
        for (feature, value) in &values {
            self.previous_values.insert(*feature, (vector.event_time_cutoff_ms, *value));
        }
        self.previous_volatility = volatility;
        if frame_stable {
            self.stable_frame_count = self.stable_frame_count.saturating_add(1);
            self.warmup.stable_observation_count = self.warmup.stable_observation_count.saturating_add(1);
        } else {
            self.stable_frame_count = 0;
            self.warmup.stable_observation_count = 0;
        }
        self.warmup.advance(vector.event_time_cutoff_ms, config);
        self.last_vector_id = vector.vector_id.clone();
        self.last_event_time_ms = vector.event_time_cutoff_ms;
        self.last_available_at_ms = vector.available_at_ms;
        self.validate()
    }

    pub fn record_decision(&mut self, decision_id: impl Into<String>, decision_ts_ms: i64, reference_price: f64, config: &AdaptiveConfig) -> Result<(), AdaptiveError> {
        config.validate()?;
        if config.model_fingerprint() != self.config_fingerprint {
            return Err(AdaptiveError::InvalidConfig);
        }
        let decision_id = decision_id.into();
        if decision_ts_ms <= 0 || decision_ts_ms > self.last_event_time_ms
            || !reference_price.is_finite() || reference_price <= 0.0
            || self.pending_outcomes.iter().any(|item| item.decision_id == decision_id)
        {
            return Err(AdaptiveError::InvalidChronology);
        }
        let feature_snapshot = self.previous_values.iter()
            .map(|(feature, (_, value))| (*feature, *value))
            .collect();
        let relationship_snapshot = self.relationships.iter()
            .filter(|cell| self.previous_values.contains_key(&cell.source)
                && self.previous_values.contains_key(&cell.target))
            .map(|cell| (
                relationship_key(cell.source, cell.target),
                cell.last_contemporaneous_product,
            ))
            .collect();
        self.pending_outcomes.push(PendingOutcome {
            decision_id,
            decision_ts_ms,
            reference_price,
            horizon_ms: config.label_horizon_ms,
            feature_snapshot,
            relationship_snapshot,
            realized_return_bps: None,
            evaluated_at_ms: None,
            outcome_event_id: None,
        });
        Ok(())
    }

    /// Attach a realized forward outcome only after its entire label horizon.
    /// This rejects look-ahead and label leakage at the state boundary.
    pub fn label_outcome(
        &mut self,
        decision_id: &str,
        evaluated_at_ms: i64,
        outcome_event_id: &str,
        realized_return_bps: f64,
        config: &AdaptiveConfig,
    ) -> Result<bool, AdaptiveError> {
        config.validate()?;
        if config.model_fingerprint() != self.config_fingerprint {
            return Err(AdaptiveError::InvalidConfig);
        }
        let index = self.pending_outcomes.iter()
            .position(|item| item.decision_id == decision_id)
            .ok_or(AdaptiveError::UnknownDecision)?;
        let pending = &self.pending_outcomes[index];
        if outcome_event_id.trim().is_empty()
            || !realized_return_bps.is_finite()
            || evaluated_at_ms < pending.decision_ts_ms.saturating_add(pending.horizon_ms)
            || evaluated_at_ms > self.last_available_at_ms
        {
            return Err(AdaptiveError::PrematureOutcome);
        }
        // One future trade can label many overlapping decision snapshots, even
        // when an earlier batch has already been fitted and cleared. Persist the
        // dedupe ledger across batches and restarts.
        if self.consumed_outcome_event_ids.contains_key(outcome_event_id)
            || self.labeled_batch.iter().any(|sample| sample.outcome_event_id.as_deref() == Some(outcome_event_id)) {
            self.pending_outcomes.remove(index);
            return Ok(false);
        }
        let mut labeled = self.pending_outcomes.remove(index);
        labeled.realized_return_bps = Some(realized_return_bps.clamp(-10_000.0, 10_000.0));
        labeled.evaluated_at_ms = Some(evaluated_at_ms);
        labeled.outcome_event_id = Some(outcome_event_id.to_owned());
        self.consumed_outcome_event_ids.insert(outcome_event_id.to_owned(), evaluated_at_ms);
        while self.consumed_outcome_event_ids.len() > MAX_CONSUMED_OUTCOME_IDS {
            let oldest = self.consumed_outcome_event_ids.iter()
                .min_by_key(|(_, timestamp)| *timestamp)
                .map(|(id, _)| id.clone());
            if let Some(oldest_id) = oldest {
                self.consumed_outcome_event_ids.remove(&oldest_id);
            } else {
                break;
            }
        }
        self.labeled_batch.push(labeled);
        if self.labeled_batch.len() < config.min_outcome_batch {
            return Ok(false);
        }
        // Online mode only records matured shadow evidence. Parameter fitting
        // is restricted to the offline walk-forward replay harness.
        if !config.offline_training_mode {
            while self.labeled_batch.len() > MAX_SHADOW_LABEL_BUFFER {
                self.labeled_batch.remove(0);
            }
            return Ok(false);
        }
        self.update_shadow_batch(config)?;
        Ok(true)
    }

    fn update_shadow_batch(&mut self, config: &AdaptiveConfig) -> Result<(), AdaptiveError> {
        let baseline = self.shadow_weights.clone();
        let relationship_baseline = self.relationship_weights.clone();
        let mut updates = BTreeMap::<MarketFeature, (f64, usize)>::new();
        let mut relationship_updates = BTreeMap::<String, (f64, usize)>::new();
        for sample in &self.labeled_batch {
            let label = sample.realized_return_bps.ok_or(AdaptiveError::InvalidState)?;
            let target = (label / 100.0).tanh();
            for (feature, value) in &sample.feature_snapshot {
                let entry = updates.entry(*feature).or_insert((0.0, 0));
                entry.0 += target * *value;
                entry.1 += 1;
            }
            for (key, value) in &sample.relationship_snapshot {
                let entry = relationship_updates.entry(key.clone()).or_insert((0.0, 0));
                entry.0 += target * *value;
                entry.1 += 1;
            }
        }
        for (feature, (sum, count)) in updates {
            if count == 0 { continue; }
            let prior = self.shadow_weights.get(&feature).copied().unwrap_or(0.0);
            let proposal = prior * config.weight_decay
                + config.learning_rate * (sum / count as f64 - prior);
            self.shadow_weights.insert(feature, proposal.clamp(-1.0, 1.0));
        }
        for (key, (sum, count)) in relationship_updates {
            if count == 0 { continue; }
            let prior = self.relationship_weights.get(&key).copied().unwrap_or(0.0);
            let proposal = prior * config.weight_decay
                + config.learning_rate * (sum / count as f64 - prior);
            self.relationship_weights.insert(key, proposal.clamp(-1.0, 1.0));
        }
        let feature_drift = self.shadow_weights.iter().map(|(feature, weight)| {
            (weight - baseline.get(feature).copied().unwrap_or(0.0)).abs()
        }).fold(0.0, f64::max);
        let relationship_drift = self.relationship_weights.iter().map(|(key, weight)| {
            (weight - relationship_baseline.get(key).copied().unwrap_or(0.0)).abs()
        }).fold(0.0, f64::max);
        if feature_drift.max(relationship_drift) > config.drift_guard {
            self.shadow_weights = baseline;
            self.relationship_weights = relationship_baseline;
            self.labeled_batch.clear();
            return Err(AdaptiveError::InvalidState);
        }
        self.version = self.version.saturating_add(1);
        let checksum = snapshot_checksum_with_relationships(
            self.version, self.last_available_at_ms, self.config_fingerprint,
            &self.shadow_weights, &self.relationship_weights,
        );
        self.snapshots.push(AdaptiveSnapshot {
            schema_version: ADAPTIVE_SCHEMA_VERSION,
            version: self.version,
            created_at_ms: self.last_available_at_ms,
            shadow_weights: self.shadow_weights.clone(),
            relationship_weights: self.relationship_weights.clone(),
            config: self.config.clone(),
            config_fingerprint: self.config_fingerprint,
            checksum,
        });
        if self.snapshots.len() > 2 {
            self.snapshots.remove(0);
        }
        self.labeled_batch.clear();
        Ok(())
    }

    /// Restore the latest valid snapshot; if it is corrupt, roll back to the
    /// immediately preceding retained snapshot. No active decision weights move.
    pub fn rollback_last_good(&mut self) -> Result<(), AdaptiveError> {
        let snapshot_index = self.snapshots.iter().rposition(|snapshot| {
            snapshot.schema_version == ADAPTIVE_SCHEMA_VERSION
                && snapshot.version <= self.version
                && snapshot.created_at_ms <= self.last_available_at_ms
                && snapshot.config_fingerprint == self.config_fingerprint
                && snapshot.config.validate().is_ok()
                && (snapshot.checksum == snapshot_checksum_with_relationships(
                    snapshot.version, snapshot.created_at_ms, snapshot.config_fingerprint,
                    &snapshot.shadow_weights, &snapshot.relationship_weights,
                ) || (snapshot.relationship_weights.is_empty()
                    && snapshot.checksum == snapshot_checksum(
                        snapshot.version, snapshot.created_at_ms, snapshot.config_fingerprint, &snapshot.shadow_weights,
                    )))
        }).ok_or(AdaptiveError::InvalidState)?;
        let snapshot = self.snapshots[snapshot_index].clone();
        // Discard corrupt/newer snapshots so the restored state validates and
        // cannot accidentally persist a known-bad candidate again.
        self.snapshots.truncate(snapshot_index + 1);
        self.shadow_weights = snapshot.shadow_weights.clone();
        self.relationship_weights = snapshot.relationship_weights.clone();
        self.config = snapshot.config.clone();
        self.version = snapshot.version;
        self.persisted_version = snapshot.version;
        // Force the restored state to be written as a new Mongo ledger record;
        // otherwise the previously persisted corrupt snapshot could be selected
        // again after a process restart.
        self.snapshot_at_ms = 0;
        Ok(())
    }

    pub fn decision(&self, live_score: f64, config: &AdaptiveConfig) -> Result<AdaptiveDecision, AdaptiveError> {
        config.validate()?;
        if !live_score.is_finite() || config.model_fingerprint() != self.config_fingerprint {
            return Err(AdaptiveError::InvalidConfig);
        }
        let mut learned_numerator = 0.0;
        let mut total_weight = 0.0;
        for (feature, weight) in &self.shadow_weights {
            if let Some((_, value)) = self.previous_values.get(feature) {
                learned_numerator += value * weight;
                total_weight += weight.abs();
            }
        }
        for cell in &self.relationships {
            if !self.previous_values.contains_key(&cell.source)
                || !self.previous_values.contains_key(&cell.target) {
                continue;
            }
            let key = relationship_key(cell.source, cell.target);
            if let Some(weight) = self.relationship_weights.get(&key) {
                learned_numerator += cell.last_contemporaneous_product * weight;
                total_weight += weight.abs();
            }
        }
        let learned_score = if total_weight > f64::EPSILON {
            (learned_numerator / total_weight).clamp(-1.0, 1.0)
        } else { 0.0 };
        let candidate = (config.live_weight * live_score + config.learned_weight * learned_score).clamp(-1.0, 1.0);
        let elapsed = self.last_event_time_ms.saturating_sub(self.warmup.started_at_ms);
        let warmup_complete = elapsed >= config.warmup_ms;
        let stability_passed = self.warmup.stable_observation_count >= config.minimum_stable_observations;
        let trading_enabled = !self.variables.is_empty() && warmup_complete && stability_passed
            && config.validation_passed && config.risk_checks_passed;
        let mut warmup = self.warmup.clone();
        if warmup_complete {
            warmup.phase = if !stability_passed { WarmupPhase::RefineAndCheckStability }
                else if trading_enabled { WarmupPhase::Ready }
                else { WarmupPhase::AwaitingValidation };
        }
        warmup.trading_enabled = trading_enabled;
        let enabled = config.enable_learned_influence && trading_enabled;
        let effective = if enabled { candidate } else { live_score.clamp(-1.0, 1.0) };
        Ok(AdaptiveDecision {
            live_score,
            learned_score,
            composition: CompositionBreakdown {
                live_weight: config.live_weight,
                learned_weight: config.learned_weight,
                live_component: config.live_weight * live_score,
                learned_component: config.learned_weight * learned_score,
                candidate_composed_score: candidate,
                effective_score: effective,
                learned_influence_enabled: enabled,
                mode: if enabled { "active".into() } else { "shadow".into() },
            },
            learned_state_version: self.version,
            warmup,
            matrix: self.relationships.clone(),
            variable_weights: self.variables.iter().map(|feature| (
                *feature, self.shadow_weights.get(feature).copied().unwrap_or(0.0),
            )).collect(),
            relationship_weights: self.relationship_weights.clone(),
            trading_enabled,
        })
    }

    /// A persisted state is resumable only when schema, chronology and configured
    /// gap are valid. The caller must re-warm on any error.
    /// Preserve offline-fitted coefficients while rebuilding relationship
    /// history and the warm-up clock from a fresh first test frame.
    pub fn informed_prior(
        prior: &Self,
        first_test_vector: &MarketVector,
        config: &AdaptiveConfig,
    ) -> Result<Self, AdaptiveError> {
        config.validate()?;
        prior.validate()?;
        if prior.venue != first_test_vector.venue || prior.symbol != first_test_vector.symbol
            || prior.config_fingerprint != config.model_fingerprint()
            || prior.last_event_time_ms > first_test_vector.event_time_cutoff_ms
            || prior.last_available_at_ms > first_test_vector.available_at_ms
        {
            return Err(AdaptiveError::InvalidChronology);
        }
        let mut fresh = Self::new(first_test_vector, config)?;
        // Preserve the exact fitted coefficient map so the copied last-good
        // snapshot remains byte-for-byte consistent. Newly observed features
        // enter with zero influence on a later observe/decision cycle.
        fresh.shadow_weights = prior.shadow_weights.iter()
            .filter(|(feature, _)| !config.excluded_features.contains(feature))
            .map(|(feature, weight)| (*feature, *weight))
            .collect();
        fresh.relationship_weights = prior.relationship_weights.clone();
        fresh.version = prior.version;
        fresh.snapshots = prior.snapshots.clone();
        fresh.snapshot_at_ms = 0;
        fresh.persisted_version = 0;
        fresh.persisted_warmup_phase = WarmupPhase::CollectOnly;
        fresh.validate()?;
        Ok(fresh)
    }

    pub fn can_resume(&self, now_ms: i64, config: &AdaptiveConfig) -> bool {
        self.validate().is_ok() && now_ms >= self.last_available_at_ms
            && now_ms.saturating_sub(self.last_available_at_ms) <= config.resume_gap_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qoin_market_space::MarketVector;

    fn vector(ts: i64, values: &[(MarketFeature, f64)]) -> MarketVector {
        let mut vector = MarketVector::new(format!("mv-{ts}"), "coinbase", "BTC-USD", "event", ts, ts).unwrap();
        for (feature, value) in values {
            vector.set_value(*feature, Some(*value), 1.0).unwrap();
        }
        vector
    }

    #[test]
    fn all_observed_market_feeders_form_a_complete_directed_interaction_graph() {
        let config = AdaptiveConfig::default();
        let all_features = MarketFeature::ALL
            .iter()
            .enumerate()
            .map(|(index, feature)| (*feature, ((index as f64 % 9.0) - 4.0) / 4.0))
            .collect::<Vec<_>>();
        let first = vector(1_000, &all_features);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        assert_eq!(state.variables.len(), MarketFeature::ALL.len());
        assert_eq!(state.previous_values.len(), MarketFeature::ALL.len());

        // Relationship tracking begins after the documented 15-minute collection phase.
        let next = vector(16 * 60_000, &all_features);
        state.observe(&next, &config).unwrap();

        let expected = MarketFeature::ALL.len() * (MarketFeature::ALL.len() - 1);
        assert_eq!(state.relationships.len(), expected);
        for source in MarketFeature::ALL {
            for target in MarketFeature::ALL {
                if source == target { continue; }
                assert!(state.relationships.iter().any(|cell|
                    cell.source == source && cell.target == target
                        && cell.observations == 1
                        && cell.last_contemporaneous_product.is_finite()
                ), "missing directed feeder connection: {} -> {}", source.as_str(), target.as_str());
            }
        }
        state.validate().unwrap();
    }

    #[test]
    fn every_feeder_relationship_can_contribute_to_the_validated_composed_decision() {
        let mut config = AdaptiveConfig::default();
        config.enable_learned_influence = true;
        config.validation_passed = true;
        config.risk_checks_passed = true;
        let values = MarketFeature::ALL.iter()
            .enumerate()
            .map(|(index, feature)| (*feature, 0.1 + (index as f64 * 0.01)))
            .collect::<Vec<_>>();
        let first = vector(1_000, &values);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        let source = MarketFeature::OrderFlowImbalance;
        let target = MarketFeature::MacroSurprise;
        let key = relationship_key(source, target);
        state.relationship_weights.insert(key.clone(), 0.5);
        state.relationships.push(RelationshipCell {
            source, target, observations: 1,
            contemporaneous_product_mean: 0.25,
            source_leads_target_product_mean: 0.0,
            target_leads_source_product_mean: 0.0,
            low_volatility_product_mean: None, high_volatility_product_mean: None,
            low_volatility_observations: 0, high_volatility_observations: 0,
            low_volume_product_mean: None, high_volume_product_mean: None,
            low_volume_observations: 0, high_volume_observations: 0,
            reversed_across_volatility_regimes: false,
            reversed_across_volume_regimes: false,
            last_contemporaneous_product: 0.25, samples: Vec::new(),
            last_event_time_ms: 1_000, last_available_at_ms: 1_000,
        });
        state.last_event_time_ms = state.warmup.started_at_ms + config.warmup_ms;
        state.warmup.stable_observation_count = config.minimum_stable_observations;
        let decision = state.decision(0.0, &config).unwrap();
        assert!(decision.trading_enabled);
        assert!(decision.composition.learned_influence_enabled);
        assert!(decision.learned_score > 0.0);
        assert!(decision.composition.effective_score > 0.0);
        assert_eq!(decision.relationship_weights[&key], 0.5);
    }

    #[test]
    fn missing_and_not_applicable_coordinates_are_never_zero_filled() {
        let mut v = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        v.set_not_applicable(MarketFeature::FundingPressure);
        let state = AdaptiveModelState::new(&v, &AdaptiveConfig::default()).unwrap();
        assert_eq!(state.variables, vec![MarketFeature::OrderFlowImbalance]);
        assert!(!state.previous_values.contains_key(&MarketFeature::FundingPressure));
    }

    #[test]
    fn newly_observed_features_do_not_mutate_the_snapshot_weight_map() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        let later = vector(16 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.3),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.observe(&later, &config).unwrap();
        state.validate().unwrap();
        assert!(state.variables.contains(&MarketFeature::RealizedVolatility));
        assert!(!state.shadow_weights.contains_key(&MarketFeature::RealizedVolatility));
        assert_eq!(state.decision(0.0, &config).unwrap().variable_weights[
            &MarketFeature::RealizedVolatility
        ], 0.0);
    }

    #[test]
    fn missing_coordinates_are_not_reused_in_feature_or_pairwise_scores() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.5),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let establishing = vector(16 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.4),
            (MarketFeature::RealizedVolatility, 0.3),
        ]);
        let missing_volatility = vector(17 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.4),
        ]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        let pair_key = relationship_key(MarketFeature::OrderFlowImbalance, MarketFeature::RealizedVolatility);
        state.shadow_weights.insert(MarketFeature::RealizedVolatility, 1.0);
        state.relationship_weights.insert(pair_key.clone(), 1.0);
        state.snapshots[0].shadow_weights = state.shadow_weights.clone();
        state.snapshots[0].relationship_weights = state.relationship_weights.clone();
        state.snapshots[0].checksum = snapshot_checksum_with_relationships(
            state.snapshots[0].version,
            state.snapshots[0].created_at_ms,
            state.snapshots[0].config_fingerprint,
            &state.shadow_weights,
            &state.relationship_weights,
        );
        state.observe(&establishing, &config).unwrap();
        assert!(state.decision(0.0, &config).unwrap().learned_score > 0.0);

        state.observe(&missing_volatility, &config).unwrap();
        assert!(!state.previous_values.contains_key(&MarketFeature::RealizedVolatility));
        assert!(!state.record_decision(
            "missing-frame", missing_volatility.event_time_cutoff_ms, 100.0, &config,
        ).is_err());
        let pending = state.pending_outcomes.iter().find(|item| item.decision_id == "missing-frame").unwrap();
        assert!(!pending.feature_snapshot.contains_key(&MarketFeature::RealizedVolatility));
        assert!(!pending.relationship_snapshot.contains_key(&pair_key));
        assert_eq!(state.decision(0.0, &config).unwrap().learned_score, 0.0);
    }

    #[test]
    fn relationships_preserve_event_order_and_context_conditioning() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.5),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let establish = vector(16 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.4),
            (MarketFeature::RealizedVolatility, 0.3),
        ]);
        let learn = vector(31 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, -0.5),
            (MarketFeature::RealizedVolatility, 0.8),
        ]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.observe(&establish, &config).unwrap();
        state.observe(&learn, &config).unwrap();
        let cell = state.relationships.iter().find(|cell|
            cell.source == MarketFeature::OrderFlowImbalance
                && cell.target == MarketFeature::RealizedVolatility
        ).unwrap();
        assert_eq!(cell.last_event_time_ms, 31 * 60_000);
        assert!(cell.high_volatility_product_mean.is_some());
        assert!(cell.source_leads_target_product_mean.is_finite());
        assert!(cell.samples.last().unwrap().source_lag_event_time_ms.is_some());
    }

    #[test]
    fn warmup_collects_before_relationships_and_delays_lagged_learning() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.5),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let collecting = vector(14 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.5),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let establishing = vector(16 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.4),
            (MarketFeature::RealizedVolatility, 0.3),
        ]);
        let learning = vector(31 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.2),
            (MarketFeature::RealizedVolatility, 0.8),
        ]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.observe(&collecting, &config).unwrap();
        assert!(state.relationships.is_empty());

        state.observe(&establishing, &config).unwrap();
        let cell = state.relationships.iter().find(|cell|
            cell.source == MarketFeature::OrderFlowImbalance
                && cell.target == MarketFeature::RealizedVolatility
        ).unwrap();
        assert_eq!(cell.observations, 1);
        assert_eq!(cell.source_leads_target_product_mean, 0.0);
        assert!(cell.high_volatility_product_mean.is_none());

        state.observe(&learning, &config).unwrap();
        let cell = state.relationships.iter().find(|cell|
            cell.source == MarketFeature::OrderFlowImbalance
                && cell.target == MarketFeature::RealizedVolatility
        ).unwrap();
        assert_eq!(cell.observations, 2);
        assert!(cell.source_leads_target_product_mean > 0.0);
        assert!(cell.high_volatility_product_mean.is_some());
    }

    #[test]
    fn premature_labels_are_rejected_and_single_outcomes_never_update_weights() {
        let config = AdaptiveConfig::default();
        let v = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        let mut state = AdaptiveModelState::new(&v, &config).unwrap();
        state.record_decision("d1", 1_000, 100.0, &config).unwrap();
        assert_eq!(state.label_outcome("d1", 1_000 + config.label_horizon_ms - 1, "future-1", 12.0, &config),
            Err(AdaptiveError::PrematureOutcome));
        let future = vector(1_000 + config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        state.observe(&future, &config).unwrap();
        assert!(!state.label_outcome("d1", 1_000 + config.label_horizon_ms, "future-1", 12.0, &config).unwrap());
        assert_eq!(state.version, 0);
    }

    #[test]
    fn single_trade_learning_batches_are_rejected() {
        let mut config = AdaptiveConfig::default();
        config.min_outcome_batch = 1;
        assert_eq!(config.validate(), Err(AdaptiveError::InvalidConfig));
        config.min_outcome_batch = 2;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn offline_training_mode_defaults_off_and_old_configs_remain_readable() {
        let config = AdaptiveConfig::default();
        assert!(!config.offline_training_mode);

        let mut encoded = serde_json::to_value(&config).unwrap();
        encoded.as_object_mut().unwrap().remove("offline_training_mode");
        let restored: AdaptiveConfig = serde_json::from_value(encoded).unwrap();
        assert!(!restored.offline_training_mode);
        assert_eq!(config.model_fingerprint(), restored.model_fingerprint());
    }

    #[test]
    fn composition_and_execution_mode_do_not_change_model_identity() {
        let base = AdaptiveConfig::default();
        let mut ablation = base.clone();
        ablation.live_weight = 1.0;
        ablation.learned_weight = 0.0;
        ablation.offline_training_mode = true;
        ablation.enable_learned_influence = true;
        assert_eq!(base.model_fingerprint(), ablation.model_fingerprint());
    }

    #[test]
    fn learned_component_is_shadow_only_until_explicitly_enabled() {
        let config = AdaptiveConfig::default();
        let v = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        let state = AdaptiveModelState::new(&v, &config).unwrap();
        let decision = state.decision(0.4, &config).unwrap();
        assert_eq!(decision.composition.mode, "shadow");
        assert!(!decision.composition.learned_influence_enabled);
        assert_eq!(decision.composition.effective_score, 0.4);
        assert!((config.live_weight + config.learned_weight - 1.0).abs() < 1e-12);
    }

    #[test]
    fn warmup_configuration_cannot_bypass_the_four_stages() {
        let mut config = AdaptiveConfig::default();
        config.warmup_ms = DEFAULT_WARMUP_MS - 1;
        assert_eq!(config.validate(), Err(AdaptiveError::InvalidConfig));

        config.warmup_ms = DEFAULT_WARMUP_MS;
        assert!(config.validate().is_ok());
        config.warmup_ms = DEFAULT_WARMUP_MS + 15 * 60 * 1_000;
        assert!(config.validate().is_ok());
    }

    #[test]
    fn warmup_blocks_trading_until_sixty_minutes_and_validation() {
        let mut config = AdaptiveConfig::default();
        config.validation_passed = true;
        config.risk_checks_passed = true;
        config.minimum_stable_observations = 1;
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.2)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        let before = vector(1_000 + config.warmup_ms - 1, &[(MarketFeature::OrderFlowImbalance, 0.2)]);
        state.observe(&before, &config).unwrap();
        assert!(!state.warmup.trading_enabled);
        let after = vector(1_001 + config.warmup_ms, &[(MarketFeature::OrderFlowImbalance, 0.2)]);
        state.observe(&after, &config).unwrap();
        assert!(state.warmup.trading_enabled);
        config.validation_passed = false;
        assert!(!state.decision(0.1, &config).unwrap().trading_enabled);
    }

    #[test]
    fn resume_gap_and_deterministic_snapshot_checksum_are_stable() {
        let config = AdaptiveConfig::default();
        let v = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.3)]);
        let state = AdaptiveModelState::new(&v, &config).unwrap();
        assert!(state.can_resume(1_001, &config));
        let mut runtime_gates = config.clone();
        runtime_gates.enable_learned_influence = true;
        runtime_gates.validation_passed = true;
        runtime_gates.risk_checks_passed = true;
        runtime_gates.resume_gap_ms += 60_000;
        assert!(state.can_resume(1_001, &runtime_gates));
        assert!(!state.can_resume(1_000 + config.resume_gap_ms + 1, &config));
        let a = snapshot_checksum(1, 1_000, state.config_fingerprint, &state.shadow_weights);
        let b = snapshot_checksum(1, 1_000, state.config_fingerprint, &state.shadow_weights);
        assert_eq!(a, b);
    }

    #[test]
    fn seven_observed_variables_produce_a_directed_pair_matrix() {
        let features = &QUALIFIED_FEATURES[..7];
        let first_values = features.iter().enumerate()
            .map(|(index, feature)| (*feature, (index as f64 + 1.0) / 10.0))
            .collect::<Vec<_>>();
        let first = vector(1_000, &first_values);
        let mut state = AdaptiveModelState::new(&first, &AdaptiveConfig::default()).unwrap();
        assert_eq!(state.variables.len(), 7);
        let second_values = features.iter().enumerate()
            .map(|(index, feature)| (*feature, (index as f64 + 1.0) / 12.0))
            .collect::<Vec<_>>();
        let second = vector(16 * 60_000, &second_values);
        state.observe(&second, &AdaptiveConfig::default()).unwrap();
        assert_eq!(state.relationships.len(), 7 * 6);
    }

    #[test]
    fn all_schema_coordinates_are_filtered_to_real_qualified_variables() {
        let mut v = MarketVector::new("all", "binance_usdm", "BTCUSDT", "event", 1_000, 1_000).unwrap();
        for feature in MarketFeature::ALL {
            v.set_value(feature, Some(0.25), 1.0).unwrap();
        }
        let state = AdaptiveModelState::new(&v, &AdaptiveConfig::default()).unwrap();
        assert_eq!(state.variables.len(), QUALIFIED_FEATURES.len());
        assert!(state.variables.len() <= MAX_ADAPTIVE_VARIABLES);
        assert!(state.variables.iter().all(|feature| QUALIFIED_FEATURES.contains(feature)));
        assert!(state.variables.iter().all(|feature| v.coordinates.get(feature).is_some_and(|coordinate| coordinate.status == FeatureAvailability::Observed)));
    }

    #[test]
    fn decision_snapshot_cannot_be_changed_by_future_feature_values() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.record_decision("sealed", 1_000, 100.0, &config).unwrap();
        let future = vector(1_000 + config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, -0.9)]);
        state.observe(&future, &config).unwrap();
        let pending = state.pending_outcomes.iter().find(|item| item.decision_id == "sealed").unwrap();
        assert_eq!(pending.feature_snapshot[&MarketFeature::OrderFlowImbalance], 0.4);
        assert_eq!(pending.realized_return_bps, None);
    }

    #[test]
    fn shadow_weights_update_only_after_a_complete_delayed_batch() {
        let mut config = AdaptiveConfig::default();
        config.offline_training_mode = true;
        config.min_outcome_batch = 2;
        config.drift_guard = 1.0;
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.record_decision("one", 1_000, 100.0, &config).unwrap();
        let second = vector(1_000 + config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        state.observe(&second, &config).unwrap();
        assert!(!state.label_outcome("one", second.event_time_cutoff_ms, "future-one", 100.0, &config).unwrap());
        assert_eq!(state.version, 0);

        state.record_decision("two", second.event_time_cutoff_ms, 100.0, &config).unwrap();
        let third = vector(1_000 + 2 * config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.3)]);
        state.observe(&third, &config).unwrap();
        assert!(state.label_outcome("two", third.event_time_cutoff_ms, "future-two", 100.0, &config).unwrap());
        assert_eq!(state.version, 1);
        assert!(state.shadow_weights[&MarketFeature::OrderFlowImbalance] > 0.0);
    }

    #[test]
    fn learned_relationship_weights_are_batch_trained_and_composed() {
        let mut config = AdaptiveConfig::default();
        config.offline_training_mode = true;
        config.min_outcome_batch = 2;
        config.drift_guard = 1.0;
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.5),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let establish = vector(16 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.4),
            (MarketFeature::RealizedVolatility, 0.3),
        ]);
        let second = vector(21 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.3),
            (MarketFeature::RealizedVolatility, 0.4),
        ]);
        let third = vector(26 * 60_000, &[
            (MarketFeature::OrderFlowImbalance, 0.2),
            (MarketFeature::RealizedVolatility, 0.5),
        ]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.observe(&establish, &config).unwrap();
        state.record_decision("pair-one", establish.event_time_cutoff_ms, 100.0, &config).unwrap();
        state.observe(&second, &config).unwrap();
        assert!(!state.label_outcome(
            "pair-one", second.event_time_cutoff_ms, "future-trade-one", 100.0, &config,
        ).unwrap());
        state.record_decision("pair-two", second.event_time_cutoff_ms, 100.0, &config).unwrap();
        state.observe(&third, &config).unwrap();
        assert!(state.label_outcome(
            "pair-two", third.event_time_cutoff_ms, "future-trade-two", 100.0, &config,
        ).unwrap());

        assert!(state.relationship_weights.values().any(|weight| *weight > 0.0));
        let mut decision_state = state.clone();
        decision_state.shadow_weights.values_mut().for_each(|weight| *weight = 0.0);
        let decision = decision_state.decision(0.0, &config).unwrap();
        assert!(decision.learned_score > 0.0);
        assert_eq!(decision.relationship_weights.len(), state.relationship_weights.len());
        for (key, weight) in &state.relationship_weights {
            let observed = decision.relationship_weights.get(key).expect("decision preserves each learned relationship");
            assert!((observed - weight).abs() < 1e-15);
        }
        state.validate().unwrap();
        let encoded = serde_json::to_vec(&state).unwrap();
        let restored: AdaptiveModelState = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored.relationship_weights, state.relationship_weights);
        assert_eq!(restored.snapshots, state.snapshots);
    }

    #[test]
    fn online_shadow_mode_records_labels_without_fitting_weights() {
        let mut config = AdaptiveConfig::default();
        config.min_outcome_batch = 2;
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.record_decision("one", 1_000, 100.0, &config).unwrap();
        let second = vector(1_000 + config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        state.observe(&second, &config).unwrap();
        assert!(!state.label_outcome("one", second.event_time_cutoff_ms, "future-one", 100.0, &config).unwrap());
        state.record_decision("two", second.event_time_cutoff_ms, 100.0, &config).unwrap();
        let third = vector(1_000 + 2 * config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.3)]);
        state.observe(&third, &config).unwrap();
        assert!(!state.label_outcome("two", third.event_time_cutoff_ms, "future-two", 100.0, &config).unwrap());
        assert_eq!(state.version, 0);
        assert_eq!(state.labeled_batch.len(), 2);
        assert!(state.shadow_weights.values().all(|weight| *weight == 0.0));
    }

    #[test]
    fn one_future_trade_cannot_count_as_multiple_batch_labels() {
        let mut config = AdaptiveConfig::default();
        config.min_outcome_batch = 2;
        config.offline_training_mode = true;
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.record_decision("one", 1_000, 100.0, &config).unwrap();
        let second = vector(1_000 + config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        state.observe(&second, &config).unwrap();
        assert!(!state.label_outcome("one", second.event_time_cutoff_ms, "same-outcome-trade", 100.0, &config).unwrap());
        state.record_decision("two", second.event_time_cutoff_ms, 100.0, &config).unwrap();
        let third = vector(1_000 + 2 * config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.3)]);
        state.observe(&third, &config).unwrap();
        assert!(!state.label_outcome("two", third.event_time_cutoff_ms, "same-outcome-trade", 100.0, &config).unwrap());
        assert_eq!(state.labeled_batch.len(), 1);
        assert_eq!(state.version, 0);
    }

    #[test]
    fn one_future_trade_cannot_update_multiple_batches() {
        let mut config = AdaptiveConfig::default();
        config.offline_training_mode = true;
        config.min_outcome_batch = 2;
        config.drift_guard = 1.0;
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.record_decision("one", 1_000, 100.0, &config).unwrap();
        state.record_decision("two", 1_000, 100.0, &config).unwrap();
        state.record_decision("three", 1_000, 100.0, &config).unwrap();

        let future = vector(1_000 + config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        state.observe(&future, &config).unwrap();
        assert!(!state.label_outcome(
            "one", future.event_time_cutoff_ms, "trade-a", 100.0, &config,
        ).unwrap());
        assert!(state.label_outcome(
            "two", future.event_time_cutoff_ms, "trade-b", 100.0, &config,
        ).unwrap());
        // The first batch has been fitted and cleared. The same future trade
        // must still be rejected for the third overlapping decision snapshot.
        assert!(!state.label_outcome(
            "three", future.event_time_cutoff_ms, "trade-a", 100.0, &config,
        ).unwrap());
        assert_eq!(state.version, 1);
        assert!(state.labeled_batch.is_empty());
        assert!(!state.pending_outcomes.iter().any(|sample| sample.decision_id == "three"));
        assert_eq!(state.consumed_outcome_event_ids.len(), 2);
        state.validate().unwrap();
        let encoded = serde_json::to_vec(&state).unwrap();
        let restored: AdaptiveModelState = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored, state);
        assert_eq!(restored.consumed_outcome_event_ids, state.consumed_outcome_event_ids);
        restored.validate().unwrap();
    }

    #[test]
    fn drift_guard_restores_the_last_good_snapshot() {
        let mut config = AdaptiveConfig::default();
        config.offline_training_mode = true;
        config.min_outcome_batch = 2;
        config.drift_guard = 0.00001;
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.5)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.record_decision("one", 1_000, 100.0, &config).unwrap();
        let second = vector(1_000 + config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        state.observe(&second, &config).unwrap();
        assert!(!state.label_outcome("one", second.event_time_cutoff_ms, "future-one", 100.0, &config).unwrap());
        state.record_decision("two", second.event_time_cutoff_ms, 100.0, &config).unwrap();
        let third = vector(1_000 + 2 * config.label_horizon_ms, &[(MarketFeature::OrderFlowImbalance, 0.3)]);
        state.observe(&third, &config).unwrap();
        assert_eq!(
            state.label_outcome("two", third.event_time_cutoff_ms, "future-two", 100.0, &config),
            Err(AdaptiveError::InvalidState)
        );
        state.rollback_last_good().unwrap();
        assert_eq!(state.version, 0);
        assert_eq!(state.shadow_weights[&MarketFeature::OrderFlowImbalance], 0.0);
        assert!(state.relationship_weights.is_empty());
    }

    #[test]
    fn snapshot_revision_defaults_for_legacy_state_documents() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        let state = AdaptiveModelState::new(&first, &config).unwrap();
        let mut encoded = serde_json::to_value(&state).unwrap();
        encoded.as_object_mut().unwrap().remove("snapshot_revision");
        let restored: AdaptiveModelState = serde_json::from_value(encoded).unwrap();
        assert_eq!(restored.snapshot_revision, 0);
        restored.validate().unwrap();
    }

    #[test]
    fn rollback_discards_a_corrupt_latest_snapshot_and_restores_valid_state() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[(MarketFeature::OrderFlowImbalance, 0.4)]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        state.shadow_weights.insert(MarketFeature::OrderFlowImbalance, 0.2);
        state.version = 1;
        let checksum = snapshot_checksum_with_relationships(
            1, first.available_at_ms, state.config_fingerprint,
            &state.shadow_weights, &state.relationship_weights,
        );
        state.snapshots.push(AdaptiveSnapshot {
            schema_version: ADAPTIVE_SCHEMA_VERSION,
            version: 1,
            created_at_ms: first.available_at_ms,
            shadow_weights: state.shadow_weights.clone(),
            relationship_weights: state.relationship_weights.clone(),
            config: config.clone(),
            config_fingerprint: state.config_fingerprint,
            checksum,
        });
        state.snapshots.last_mut().unwrap().checksum = "corrupt".into();

        state.rollback_last_good().unwrap();
        assert_eq!(state.version, 0);
        assert_eq!(state.persisted_version, 0);
        assert_eq!(state.snapshot_at_ms, 0);
        assert_eq!(state.snapshots.len(), 1);
        state.validate().unwrap();
    }

    #[test]
    fn invalid_snapshot_interval_is_rejected() {
        let mut config = AdaptiveConfig::default();
        config.snapshot_interval_ms = 0;
        assert_eq!(config.validate(), Err(AdaptiveError::InvalidConfig));
    }

    #[test]
    fn informed_prior_keeps_offline_weights_but_resets_warmup_and_relationships() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.4),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let mut prior = AdaptiveModelState::new(&first, &config).unwrap();
        prior.shadow_weights.insert(MarketFeature::OrderFlowImbalance, 0.35);
        let relation_key = relationship_key(MarketFeature::OrderFlowImbalance, MarketFeature::RealizedVolatility);
        prior.relationship_weights.insert(relation_key.clone(), 0.25);
        prior.version = 3;
        prior.snapshots[0].version = 3;
        prior.snapshots[0].shadow_weights = prior.shadow_weights.clone();
        prior.snapshots[0].relationship_weights = prior.relationship_weights.clone();
        prior.snapshots[0].checksum = snapshot_checksum_with_relationships(
            3, prior.snapshots[0].created_at_ms, prior.config_fingerprint,
            &prior.shadow_weights, &prior.relationship_weights,
        );
        let next = vector(2_000, &[
            (MarketFeature::OrderFlowImbalance, 0.3),
            (MarketFeature::RealizedVolatility, 0.25),
        ]);
        let informed = AdaptiveModelState::informed_prior(&prior, &next, &config).unwrap();
        assert_eq!(informed.shadow_weights[&MarketFeature::OrderFlowImbalance], 0.35);
        assert_eq!(informed.relationship_weights[&relation_key], 0.25);
        assert_eq!(informed.version, 3);
        assert!(informed.relationships.is_empty());
        assert_eq!(informed.warmup.started_at_ms, next.event_time_cutoff_ms);
        assert_eq!(informed.warmup.phase, WarmupPhase::CollectOnly);
    }

    #[test]
    fn persisted_state_round_trips_with_config_and_recovery_cursor() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.4),
            (MarketFeature::RealizedVolatility, 0.2),
        ]);
        let state = AdaptiveModelState::new(&first, &config).unwrap();
        let encoded = serde_json::to_vec(&state).unwrap();
        let restored: AdaptiveModelState = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(state, restored);
        assert!(restored.can_resume(1_001, &config));
        assert_eq!(restored.last_vector_id, first.vector_id);
        assert_eq!(restored.config.model_fingerprint(), restored.config_fingerprint);
    }

    #[test]
    fn interaction_and_variable_ablations_are_explicit() {
        let mut config = AdaptiveConfig::default();
        config.enable_interactions = false;
        config.excluded_features = vec![MarketFeature::RealizedVolatility];
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.3),
            (MarketFeature::RealizedVolatility, 0.4),
        ]);
        let mut state = AdaptiveModelState::new(&first, &config).unwrap();
        assert_eq!(state.variables, vec![MarketFeature::OrderFlowImbalance]);
        let next = vector(2_000, &[
            (MarketFeature::OrderFlowImbalance, 0.5),
            (MarketFeature::RealizedVolatility, 0.8),
        ]);
        state.observe(&next, &config).unwrap();
        assert!(state.relationships.is_empty());
        assert!(state.relationship_weights.is_empty());
        assert!(!state.variables.contains(&MarketFeature::RealizedVolatility));
    }

    #[test]
    fn replaying_the_same_timestamped_stream_is_deterministic() {
        let config = AdaptiveConfig::default();
        let first = vector(1_000, &[
            (MarketFeature::OrderFlowImbalance, 0.2),
            (MarketFeature::RealizedVolatility, 0.1),
        ]);
        let stream = [
            vector(2_000, &[
                (MarketFeature::OrderFlowImbalance, 0.3),
                (MarketFeature::RealizedVolatility, 0.2),
            ]),
            vector(3_000, &[
                (MarketFeature::OrderFlowImbalance, -0.2),
                (MarketFeature::RealizedVolatility, 0.7),
            ]),
        ];
        let mut left = AdaptiveModelState::new(&first, &config).unwrap();
        let mut right = AdaptiveModelState::new(&first, &config).unwrap();
        for frame in &stream {
            left.observe(frame, &config).unwrap();
            right.observe(frame, &config).unwrap();
        }
        assert_eq!(left, right);
        assert_eq!(left.decision(0.2, &config).unwrap(), right.decision(0.2, &config).unwrap());
    }

}
