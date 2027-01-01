//! Market-adaptive Mechanics and Vector Engine primitives.
//!
//! The schema is discovered from the intersection of authoritative provider
//! capabilities and instrument metadata. Vector dimensions are therefore data
//! driven; this module deliberately has no fixed seven- or twenty-variable shape.
//! Adapters must supply past-only, normalized observations with source/time
//! provenance. This module never invents unavailable coordinates.

use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_ADAPTIVE_VARIABLES: usize = 128;
pub const ADAPTIVE_VARIABLE_REGISTRY_VERSION: u32 = 2;
pub const MAX_CROSS_VARIABLE_DEPENDENCIES: usize = 2_048;
pub const MAX_CROSS_VARIABLE_SAMPLES: usize = 48;
pub const MIN_CROSS_VARIABLE_SAMPLES: usize = 32;
pub const CROSS_VARIABLE_DEACTIVATION_FAILURES: u8 = 3;
pub const ADAPTIVE_WINDOW_DURATION_MS: i64 = 5 * 60 * 1_000;
pub const ADAPTIVE_MECHANICS_MODEL_VERSION: &str = "qoin-adaptive-temporal-v1";

/// Resolve the actual observation timestamp for a forward-price label. A cached
/// last price may be newer than the decision but still predate the label horizon;
/// callers must pass its source timestamp rather than the enclosing event time.
pub(crate) fn causal_forward_price_observation(
    event_price: Option<f64>,
    event_time_ms: i64,
    fallback_price: Option<f64>,
    fallback_time_ms: Option<i64>,
    maximum_fallback_age_ms: i64,
) -> Option<(f64, i64)> {
    if let Some(price) = event_price {
        return Some((price, event_time_ms));
    }
    fallback_price.zip(fallback_time_ms).filter(|(price, observed_at_ms)| {
        price.is_finite()
            && *price > 0.0
            && *observed_at_ms > 0
            && *observed_at_ms <= event_time_ms
            && maximum_fallback_age_ms >= 0
            && event_time_ms.saturating_sub(*observed_at_ms) <= maximum_fallback_age_ms
    })
}
/// Bounded history of derived relationship estimates; a count cap, not a time window.
pub const MAX_RECENT_RELATIONSHIP_SNAPSHOTS: usize = 16;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstrumentFeatureMetadata {
    pub instrument_id: String,
    pub venue_id: String,
    pub market_type: String,
    /// Legacy client hint; server-side provider adapters are authoritative.
    #[serde(default)]
    pub supported_variable_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProviderVariableCapability {
    pub key: String,
    pub label: String,
    pub source: String,
    /// Research prior only; learned relationship state supplies adaptive influence.
    pub prior_directional_weight: f64,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveVariableDefinition {
    pub key: String,
    pub label: String,
    pub source: String,
    pub prior_directional_weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveVariableSchema {
    pub instrument_id: String,
    pub venue_id: String,
    pub market_type: String,
    pub variables: Vec<AdaptiveVariableDefinition>,
    pub schema_fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveVariableObservation {
    pub key: String,
    /// Past-only normalized signed value. None is unavailable, never neutral zero.
    pub value: Option<f64>,
    pub quality: f64,
    pub source: String,
    pub event_time_ms: i64,
    pub available_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveWindowSnapshot {
    pub instrument_id: String,
    pub venue_id: String,
    pub window_start_ms: i64,
    pub event_time_cutoff_ms: i64,
    pub variables: Vec<AdaptiveVariableObservation>,
    pub spread_bps: Option<f64>,
    pub spread_age_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveTemporalScale {
    pub name: String,
    pub learning_horizon_windows: u64,
    pub observation_horizon_windows: u64,
    pub decision_horizon_windows: u64,
    pub edge_validity_horizon_windows: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AdaptiveTemporalEstimate {
    pub learning_horizon_windows: u64,
    pub observation_horizon_windows: u64,
    pub decision_horizon_windows: u64,
    pub edge_validity_horizon_windows: u64,
    pub temporal_confidence: f64,
    pub temporal_uncertainty: f64,
    pub relationship_stability: f64,
    pub opportunity_maturity: f64,
    pub edge_decay_pressure: f64,
    pub lifecycle_status: String,
    pub dominant_scale: String,
    pub decision_eligible: bool,
    pub scales: Vec<AdaptiveTemporalScale>,
}
impl Default for AdaptiveTemporalEstimate {
    fn default() -> Self {
        Self { learning_horizon_windows: 0, observation_horizon_windows: 0, decision_horizon_windows: 0,
            edge_validity_horizon_windows: 0, temporal_confidence: 0.0, temporal_uncertainty: 1.0,
            relationship_stability: 0.0, opportunity_maturity: 0.0, edge_decay_pressure: 1.0,
            lifecycle_status: "DETECTED".to_owned(), dominant_scale: "developing".to_owned(),
            decision_eligible: false, scales: Vec::new() }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceReadinessReason {
    InsufficientObservations,
    RelationshipUncertaintyTooHigh,
    UnstableRelationship,
    InsufficientFeatureCoverage,
    StaleData,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PairwiseRelationshipEvidence {
    pub left_variable: String,
    pub right_variable: String,
    pub observations: u64,
    pub correlation: f64,
    pub uncertainty: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvidenceReadiness {
    pub independent_observations: u64,
    pub pairwise_relationships: Vec<PairwiseRelationshipEvidence>,
    pub maximum_pairwise_uncertainty: f64,
    pub relationship_stability: f64,
    pub stability_observations: u64,
    pub feature_coverage: f64,
    /// True when one varying provider feature is trained without pairwise relationships.
    #[serde(default)]
    pub univariate_mode: bool,
    pub data_fresh: bool,
    pub ready: bool,
    pub reasons: Vec<EvidenceReadinessReason>,
}
impl Default for EvidenceReadiness {
    fn default() -> Self {
        Self {
            independent_observations: 0,
            pairwise_relationships: Vec::new(),
            maximum_pairwise_uncertainty: 1.0,
            relationship_stability: 0.0,
            stability_observations: 0,
            feature_coverage: 0.0,
            univariate_mode: false,
            data_fresh: false,
            ready: false,
            reasons: vec![EvidenceReadinessReason::InsufficientObservations],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveMechanicsDecision {
    pub instrument_id: String,
    pub venue_id: String,
    pub schema_fingerprint: String,
    pub feature_names: Vec<String>,
    pub feature_values: Vec<Option<f64>>,
    pub availability: Vec<bool>,
    pub coverage: f64,
    pub attention: Vec<Vec<f64>>,
    pub learned_relationships: Vec<Vec<f64>>,
    pub attended_features: Vec<f64>,
    pub directional_contributions: Vec<f64>,
    /// Per-variable signed contribution from active previous-bar dependencies.
    #[serde(default)]
    pub cross_variable_contributions: Vec<f64>,
    #[serde(default)]
    pub active_cross_variable_dependencies: Vec<String>,
    /// Outcome-trained directional coefficients and their matured label counts.
    #[serde(default)]
    pub directional_weights: Vec<f64>,
    #[serde(default)]
    pub directional_weight_observations: Vec<u64>,
    #[serde(default)]
    pub directional_outcomes_matured: u64,
    /// Exact weighted input components used to form the combined feature vector.
    #[serde(default)]
    pub learned_weighted_features: Vec<Option<f64>>,
    #[serde(default)]
    pub live_weighted_features: Vec<Option<f64>>,
    pub score: f64,
    pub action: String,
    pub reason: String,
    /// Engine-owned warm-up gate at the exact decision boundary.
    #[serde(default)]
    pub warmup_complete: bool,
    #[serde(default)]
    pub evidence_readiness: EvidenceReadiness,
    #[serde(default)]
    pub temporal: AdaptiveTemporalEstimate,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AdaptiveMechanicsConfig {
    pub minimum_coverage: f64,
    pub signal_threshold: f64,
    pub maximum_spread_bps: f64,
    pub maximum_spread_age_ms: i64,
    pub relationship_strength: f64,
    pub relationship_learning_rate: f64,
    /// Weight assigned to prior learned variable means after warm-up.
    pub learned_weight: f64,
    /// Weight assigned to the current live window.
    pub live_weight: f64,
    /// Maximum 95% Fisher-z confidence half-width for each pairwise correlation.
    pub maximum_relationship_uncertainty: f64,
    /// Minimum convergence across recent completed relationship snapshots.
    pub minimum_relationship_stability: f64,
    /// Minimum count of independent completed observations required for readiness.
    pub minimum_independent_observations: u64,
    /// Minimum count of recent completed snapshots used to assess stability.
    pub minimum_stability_observations: usize,
}

impl Default for AdaptiveMechanicsConfig {
    fn default() -> Self {
        Self {
            minimum_coverage: 0.5,
            signal_threshold: 0.2,
            maximum_spread_bps: 25.0,
            maximum_spread_age_ms: 30_000,
            relationship_strength: 0.25,
            relationship_learning_rate: 0.05,
            learned_weight: 0.20,
            live_weight: 0.80,
            maximum_relationship_uncertainty: 0.5,
            minimum_relationship_stability: 0.7,
            minimum_independent_observations: 8,
            minimum_stability_observations: 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdaptiveMechanicsError {
    InvalidInstrumentMetadata,
    EmptySchema,
    SchemaTooLarge,
    InvalidCapability(String),
    InvalidSnapshot,
    DuplicateObservation(String),
    UnknownObservation(String),
    OutOfOrderWindow,
}

impl std::fmt::Display for AdaptiveMechanicsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidInstrumentMetadata => write!(f, "instrument metadata is incomplete"),
            Self::EmptySchema => write!(f, "no provider-supported variables are available for this instrument"),
            Self::SchemaTooLarge => write!(f, "adaptive variable schema exceeds the safety limit"),
            Self::InvalidCapability(key) => write!(f, "invalid provider variable capability: {key}"),
            Self::InvalidSnapshot => write!(f, "snapshot is invalid or violates event-time causality"),
            Self::DuplicateObservation(key) => write!(f, "duplicate variable observation: {key}"),
            Self::UnknownObservation(key) => write!(f, "observation is not in the discovered schema: {key}"),
            Self::OutOfOrderWindow => write!(f, "adaptive learning windows must be strictly chronological"),
        }
    }
}
impl std::error::Error for AdaptiveMechanicsError {}

/// Build a deterministic schema from the intersection of provider capabilities
/// and instrument metadata. A feature is not included merely because a market
/// profile says it is theoretically relevant.
pub fn discover_adaptive_schema(
    metadata: &InstrumentFeatureMetadata,
    capabilities: &[ProviderVariableCapability],
) -> Result<AdaptiveVariableSchema, AdaptiveMechanicsError> {
    if metadata.instrument_id.trim().is_empty()
        || metadata.venue_id.trim().is_empty()
        || metadata.market_type.trim().is_empty()
    {
        return Err(AdaptiveMechanicsError::InvalidInstrumentMetadata);
    }
    // Capability identifiers are protocol keys, not display labels. Normalize
    // both sides before intersection so provider casing/whitespace cannot make
    // a genuinely supported variable disappear or create duplicate dimensions.
    let supported = metadata.supported_variable_keys.iter()
        .map(|key| key.trim().to_ascii_lowercase())
        .filter(|key| !key.is_empty())
        .collect::<BTreeSet<_>>();
    let mut selected = BTreeMap::new();
    for capability in capabilities.iter().filter(|item| item.enabled) {
        let key = capability.key.trim().to_ascii_lowercase();
        if key.is_empty()
            || capability.label.trim().is_empty()
            || capability.source.trim().is_empty()
            || !capability.prior_directional_weight.is_finite()
            || capability.prior_directional_weight.abs() > 1.0
        {
            return Err(AdaptiveMechanicsError::InvalidCapability(capability.key.clone()));
        }
        if supported.contains(&key)
            && selected.insert(key.clone(), AdaptiveVariableDefinition {
                key,
                label: capability.label.trim().to_owned(),
                source: capability.source.trim().to_owned(),
                prior_directional_weight: capability.prior_directional_weight,
            }).is_some()
        {
            return Err(AdaptiveMechanicsError::InvalidCapability(capability.key.clone()));
        }
    }
    if selected.len() > MAX_ADAPTIVE_VARIABLES {
        return Err(AdaptiveMechanicsError::SchemaTooLarge);
    }
    let variables = selected.into_values().collect::<Vec<_>>();
    let identity = format!(
        "{}|{}|{}|{}",
        metadata.venue_id,
        metadata.instrument_id,
        metadata.market_type,
        variables.iter().map(|item| format!("{}:{}:{}", item.key, item.source, item.prior_directional_weight))
            .collect::<Vec<_>>().join("|")
    );
    let schema_fingerprint = hex::encode(sha2::Sha256::digest(identity.as_bytes()));
    Ok(AdaptiveVariableSchema {
        instrument_id: metadata.instrument_id.clone(),
        venue_id: metadata.venue_id.clone(),
        market_type: metadata.market_type.clone(),
        variables,
        schema_fingerprint,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TemporalCalibrationState {
    pub version: String,
    pub completed_edges: u64,
    pub mean_maturity_windows: f64,
    #[serde(default)]
    pub maturity_timing_observations: u64,
    #[serde(default)]
    pub mean_time_to_peak_windows: f64,
    #[serde(default)]
    pub peak_timing_observations: u64,
    pub mean_lifetime_windows: f64,
    pub mean_peak_strength: f64,
    pub mean_decay_at_completion: f64,
    pub timely_decisions: u64,
    pub late_decisions: u64,
    pub unpromoted_expired_edges: u64,
    pub scale_completed_outcomes: std::collections::BTreeMap<String, u64>,
    pub scale_timely_outcomes: std::collections::BTreeMap<String, u64>,
    pub last_outcome_available_at_ms: Option<i64>,
}
impl Default for TemporalCalibrationState {
    fn default() -> Self {
        Self { version: "qoin-temporal-calibration-v2".into(), completed_edges: 0,
            mean_maturity_windows: 0.0, maturity_timing_observations: 0,
            mean_time_to_peak_windows: 0.0, peak_timing_observations: 0,
            mean_lifetime_windows: 0.0, mean_peak_strength: 0.0, mean_decay_at_completion: 0.0,
            timely_decisions: 0, late_decisions: 0, unpromoted_expired_edges: 0,
            scale_completed_outcomes: std::collections::BTreeMap::new(),
            scale_timely_outcomes: std::collections::BTreeMap::new(),
            last_outcome_available_at_ms: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecentRelationshipSnapshot {
    pub event_time_cutoff_ms: i64,
    pub correlations: Vec<f64>,
    pub pair_counts: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PendingDirectionalOutcome {
    pub decision_id: String,
    /// Stable edge identity from the lifecycle decision that produced this label.
    /// Optional only for checkpoints written before edge-linked labels existed.
    #[serde(default)]
    pub edge_id: Option<String>,
    #[serde(default)]
    pub decision_action: String,
    pub decision_ts_ms: i64,
    pub label_due_at_ms: i64,
    pub reference_price: f64,
    pub round_trip_cost_bps: f64,
    pub feature_values: Vec<Option<f64>>,
    /// Per-coordinate source quality at decision time, aligned to the discovered schema.
    /// Empty only for legacy checkpoints predating explicit quality provenance.
    #[serde(default)]
    pub feature_qualities: Vec<f64>,
}

/// Compact, causally matured directional evidence retained for timing calibration.
/// This stores outcomes, not raw market events or quote history.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DirectionalOutcomeEvidence {
    pub decision_id: String,
    pub edge_id: String,
    pub decision_ts_ms: i64,
    pub available_at_ms: i64,
    pub direction: i8,
    /// Observed move in the predicted direction, before transaction costs.
    pub gross_directional_move_bps: f64,
    pub transaction_cost_bps: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct DirectionalTimingCalibration {
    pub expected_move_bps: f64,
    pub validation_pass_id: u8,
    pub independent_samples: usize,
    pub last_outcome_available_at_ms: i64,
}

pub const DIRECTIONAL_TIMING_MIN_SAMPLES: usize = 3;
pub const DIRECTIONAL_TIMING_SAMPLES_PER_PASS: usize = 10;
pub const MAX_DIRECTIONAL_OUTCOME_EVIDENCE: usize = 800;

/// Persisted registry metadata for one provider-backed engine variable. A feeder is
/// registered only when its source is explicitly advertised by the provider capability;
/// absent sources are never synthesized.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveFeederRegistryEntry {
    pub key: String,
    pub source: String,
    pub normalized_weight: f64,
    pub measurement_scale: String,
    pub normalization: String,
    pub normalization_center: f64,
    pub normalization_scale: f64,
    pub normalization_polarity: f64,
    pub update_path: String,
    pub learning_observations: u64,
    #[serde(default)]
    pub matured_outcomes: u64,
    #[serde(default)]
    pub last_observed_at_ms: Option<i64>,
    #[serde(default)]
    pub stale_after_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveVariableRegistryEntry {
    pub key: String,
    pub source: String,
    pub feeders: Vec<AdaptiveFeederRegistryEntry>,
    pub aggregation_rule: String,
    pub cross_variable_dependencies: Vec<String>,
    pub measurement_scale: String,
    pub normalization: String,
    pub missing_policy: String,
    /// None means the provider contract has not supplied a defensible staleness limit.
    pub stale_after_ms: Option<i64>,
    pub invalid_policy: String,
    pub update_path: String,
    pub causal_timestamp: String,
    /// Signed direction is separate from the non-negative normalized variable weight.
    pub signed_influence: f64,
    pub normalized_weight: f64,
    pub learning_observations: u64,
}

/// One causal training sample: source and no-link baseline are read from the
/// previous completed bar; target is observed only on the current completed bar.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CrossVariableDependencySample {
    pub source_value: f64,
    pub previous_target_value: f64,
    pub target_value: f64,
    pub event_time_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CrossVariableDependencyState {
    pub source_key: String,
    pub target_key: String,
    pub samples: Vec<CrossVariableDependencySample>,
    pub active: bool,
    pub signed_influence: f64,
    #[serde(default)]
    pub intercept: f64,
    pub normalized_weight: f64,
    pub improvement_score: f64,
    pub baseline_validation_mse: f64,
    pub linked_validation_mse: f64,
    pub validation_samples: u64,
    pub validation_passes: u64,
    pub failed_validation_passes: u8,
    pub last_validation_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MaturedLivePositionOutcomeIdentity {
    pub decision_id: String,
    pub signed_net_outcome: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveRelationshipState {
    /// Immutable identity of this learner. Persisted identity prevents accidental
    /// reuse across instruments even if a caller supplies a matching fingerprint.
    #[serde(default)]
    pub instrument_id: String,
    #[serde(default)]
    pub venue_id: String,
    pub schema_fingerprint: String,
    pub variable_keys: Vec<String>,
    /// Explicit migration version for the persisted variable registry.
    #[serde(default)]
    pub variable_registry_version: u32,
    /// Versioned, persisted registry aligned to variable_keys.
    #[serde(default)]
    pub variable_registry: Vec<AdaptiveVariableRegistryEntry>,
    /// Persisted previous completed-bar vector used by causal dependency links.
    #[serde(default)]
    pub last_completed_values: Vec<Option<f64>>,
    #[serde(default)]
    pub last_completed_at_ms: Option<i64>,
    #[serde(default)]
    pub cross_variable_dependencies: Vec<CrossVariableDependencyState>,
    pub observations: u64,
    /// Outcome-trained coefficients aligned to variable_keys. Initialized from
    /// research priors and updated only after a forward return is observable.
    #[serde(default)]
    pub directional_weights: Vec<f64>,
    #[serde(default)]
    pub directional_weight_observations: Vec<u64>,
    #[serde(default)]
    pub directional_outcomes_matured: u64,
    #[serde(default)]
    pub pending_directional_outcomes: Vec<PendingDirectionalOutcome>,
    /// Durable idempotency markers for execution-linked outcomes. A caller may
    /// replay its pending outbox after learner persistence but before its own
    /// checkpoint/acknowledgement; these IDs distinguish applied labels from
    /// genuinely missing decision samples.
    #[serde(default)]
    pub matured_live_position_outcomes: Vec<MaturedLivePositionOutcomeIdentity>,
    /// Bounded matured, edge-linked outcomes used to calibrate timing forecasts.
    #[serde(default)]
    pub directional_outcome_evidence: Vec<DirectionalOutcomeEvidence>,
    #[serde(default)]
    pub last_directional_label_at_ms: Option<i64>,
    /// Pair-specific online means, required when coordinates are intermittently missing.
    pub pair_means_left: Vec<f64>,
    pub pair_means_right: Vec<f64>,
    /// Row-major pairwise co-moment matrix; only jointly observed pairs advance.
    pub co_moment: Vec<f64>,
    pub pair_counts: Vec<u64>,
    /// Last accepted point-in-time relationship sample; legacy checkpoints default to none.
    #[serde(default)]
    pub last_tick_observation_at_ms: Option<i64>,
    /// Derived pairwise relationship estimates from recent completed, non-overlapping windows.
    #[serde(default)]
    pub recent_relationships: Vec<RecentRelationshipSnapshot>,
    pub first_window_start_ms: Option<i64>,
    pub last_window_end_ms: Option<i64>,
    /// Causal instrument-local calibration from terminal edge observations.
    #[serde(default)]
    pub temporal_calibration: TemporalCalibrationState,
}

impl AdaptiveRelationshipState {
    pub fn new(schema: &AdaptiveVariableSchema) -> Result<Self, AdaptiveMechanicsError> {
        let n = schema.variables.len();
        if n > MAX_ADAPTIVE_VARIABLES { return Err(AdaptiveMechanicsError::SchemaTooLarge); }
        // Independent variable weights start from an explicit equal-weight
        // aggregation prior. Signed influence remains a separate coefficient.
        let equal_variable_weight = if n > 0 { 1.0 / n as f64 } else { 0.0 };
        let variable_registry = schema.variables.iter().map(|item| {
            let normalized_weight = equal_variable_weight;
            AdaptiveVariableRegistryEntry {
                key: item.key.clone(),
                source: item.source.clone(),
                feeders: vec![AdaptiveFeederRegistryEntry {
                    key: format!("{}:provider", item.key),
                    source: item.source.clone(),
                    normalized_weight: 1.0,
                    measurement_scale: "signed_unit_interval".into(),
                    normalization: "provider_normalized_identity".into(),
                    normalization_center: 0.0,
                    normalization_scale: 1.0,
                    normalization_polarity: 1.0,
                    update_path: "provider_observation".into(),
                    learning_observations: 0,
                    matured_outcomes: 0,
                    last_observed_at_ms: None,
                    stale_after_ms: None,
                }],
                aggregation_rule: "normalized_weighted_mean".into(),
                cross_variable_dependencies: Vec::new(),
                measurement_scale: "signed_unit_interval".into(),
                normalization: "provider_normalized_identity".into(),
                missing_policy: "preserve_none".into(),
                stale_after_ms: None,
                invalid_policy: "reject_non_finite_or_out_of_range".into(),
                update_path: "provider_observation".into(),
                causal_timestamp: "available_at_ms".into(),
                signed_influence: item.prior_directional_weight,
                normalized_weight,
                learning_observations: 0,
            }
        }).collect::<Vec<_>>();
        Ok(Self {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            schema_fingerprint: schema.schema_fingerprint.clone(),
            variable_keys: schema.variables.iter().map(|item| item.key.clone()).collect(),
            variable_registry_version: ADAPTIVE_VARIABLE_REGISTRY_VERSION,
            variable_registry,
            last_completed_values: vec![None; n],
            last_completed_at_ms: None,
            cross_variable_dependencies: Vec::new(),
            observations: 0,
            directional_weights: schema.variables.iter().map(|item| item.prior_directional_weight).collect(),
            directional_weight_observations: vec![0; n],
            directional_outcomes_matured: 0,
            pending_directional_outcomes: Vec::new(),
            matured_live_position_outcomes: Vec::new(),
            directional_outcome_evidence: Vec::new(),
            last_directional_label_at_ms: None,
            pair_means_left: vec![0.0; n * n],
            pair_means_right: vec![0.0; n * n],
            co_moment: vec![0.0; n * n],
            pair_counts: vec![0; n * n],
            last_tick_observation_at_ms: None,
            recent_relationships: Vec::new(),
            first_window_start_ms: None,
            last_window_end_ms: None,
            temporal_calibration: TemporalCalibrationState::default(),
        })
    }

    /// Replace the compatibility single-source feeder with the exact feeder
    /// inventory from the server-derived provider adapter hierarchy. Unsupported
    /// placeholder entries are excluded; an unavailable variable has no feeder.
    pub fn register_provider_feeders(
        &mut self,
        schema: &AdaptiveVariableSchema,
        hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSchema,
    ) -> Result<(), String> {
        hierarchy.validate()?;
        let expected_keys = schema.variables.iter().map(|item| item.key.as_str()).collect::<Vec<_>>();
        let actual_keys = hierarchy.mainstreams.iter().map(|item| item.key.as_str()).collect::<Vec<_>>();
        if self.instrument_id != schema.instrument_id
            || self.venue_id != schema.venue_id
            || self.schema_fingerprint != schema.schema_fingerprint
            || self.variable_keys != schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>()
            || hierarchy.instrument_id != schema.instrument_id
            || hierarchy.venue_id != schema.venue_id
            || hierarchy.market_type != schema.market_type
            || actual_keys != expected_keys
            || self.variable_registry.len() != schema.variables.len()
        {
            return Err("provider feeder registry identity does not match the adaptive schema".into());
        }
        let mut next_registry = self.variable_registry.clone();
        let mut all_feeder_keys = BTreeSet::new();
        let mut all_sources = BTreeSet::new();
        for (entry, mainstream) in next_registry.iter_mut().zip(&hierarchy.mainstreams) {
            let actual = mainstream.feeders.iter()
                .filter(|feeder| !feeder.source.starts_with("unavailable:"))
                .collect::<Vec<_>>();
            let total_prior = actual.iter().map(|feeder| feeder.prior_influence).sum::<f64>();
            if !total_prior.is_finite() || actual.iter().any(|feeder| {
                feeder.key.trim().is_empty() || feeder.source.trim().is_empty()
                    || !feeder.prior_influence.is_finite() || feeder.prior_influence < 0.0
                    || !feeder.normalization.center.is_finite()
                    || !feeder.normalization.scale.is_finite() || feeder.normalization.scale <= 0.0
                    || !feeder.normalization.polarity.is_finite()
                    || !(-1.0..=1.0).contains(&feeder.normalization.polarity)
            }) {
                return Err(format!("provider feeder definition is invalid for {}", entry.key));
            }
            let mut next_feeders = Vec::with_capacity(actual.len());
            for feeder in actual {
                if !all_feeder_keys.insert(feeder.key.clone()) || !all_sources.insert(feeder.source.clone()) {
                    return Err(format!("provider feeder key or source is duplicated: {}", feeder.key));
                }
                let stale_after_ms = crate::provider_feeder_adapter::feeder_max_age_ms(&feeder.source)
                    .ok_or_else(|| format!("provider feeder has no declared stale-age contract: {}", feeder.source))?;
                let previous_observations = entry.feeders.iter()
                    .find(|previous| previous.key == feeder.key && previous.source == feeder.source)
                    .map(|previous| previous.learning_observations)
                    .unwrap_or(0);
                next_feeders.push(AdaptiveFeederRegistryEntry {
                    key: feeder.key.clone(),
                    source: feeder.source.clone(),
                    normalized_weight: if total_prior > 0.0 { feeder.prior_influence / total_prior } else { 0.0 },
                    measurement_scale: "provider_raw".into(),
                    normalization: "affine_tanh".into(),
                    normalization_center: feeder.normalization.center,
                    normalization_scale: feeder.normalization.scale,
                    normalization_polarity: feeder.normalization.polarity,
                    update_path: "provider_feeder_adapter".into(),
                    learning_observations: previous_observations,
                    matured_outcomes: entry.feeders.iter()
                        .find(|previous| previous.key == feeder.key && previous.source == feeder.source)
                        .map(|previous| previous.matured_outcomes)
                        .unwrap_or(0),
                    last_observed_at_ms: entry.feeders.iter()
                        .find(|previous| previous.key == feeder.key && previous.source == feeder.source)
                        .and_then(|previous| previous.last_observed_at_ms),
                    stale_after_ms: Some(stale_after_ms),
                });
            }
            entry.feeders = next_feeders;
            entry.aggregation_rule = "normalized_weighted_mean".into();
            if !entry.feeders.is_empty() {
                entry.normalization = "hierarchical_weighted_normalized_projection".into();
                entry.update_path = "provider_feeder_aggregation".into();
            }
        }
        self.variable_registry = next_registry;
        Ok(())
    }

    /// Mirror the hierarchy learner's outcome-trained feeder weights and counts
    /// into the authoritative Adaptive Mechanics registry checkpoint.
    pub fn sync_provider_feeder_learning_state(
        &mut self,
        schema: &AdaptiveVariableSchema,
        hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSchema,
        learner: &crate::adaptive_vector_hierarchy::HierarchicalVectorLearner,
    ) -> Result<(), String> {
        if !registry_matches_schema(&self.variable_registry, schema)
            || hierarchy.validate().is_err()
            || hierarchy.instrument_id != schema.instrument_id
            || hierarchy.venue_id != schema.venue_id
            || learner.schema_fingerprint != hierarchy.fingerprint
            || learner.feeder_keys != hierarchy.mainstreams.iter()
                .flat_map(|mainstream| mainstream.feeders.iter().map(|feeder| feeder.key.clone()))
                .collect::<Vec<_>>()
            || learner.mainstream_keys != hierarchy.mainstreams.iter()
                .map(|mainstream| mainstream.key.clone()).collect::<Vec<_>>()
        {
            return Err("provider feeder learning state identity is invalid".into());
        }
        let mut next = self.variable_registry.clone();
        for entry in &mut next {
            let mut total = 0.0;
            for feeder in &mut entry.feeders {
                let weight = learner.feeder_influence.get(&feeder.key)
                    .copied().ok_or_else(|| format!("provider feeder learner weight missing: {}", feeder.key))?;
                if !weight.is_finite() || !(0.0..=1.0).contains(&weight) {
                    return Err("provider feeder learner weight is outside [0,1]".into());
                }
                feeder.normalized_weight = weight;
                feeder.matured_outcomes = learner.feeder_outcome_counts.get(&feeder.key).copied().unwrap_or(0);
                total += weight;
            }
            let all_zero = entry.feeders.iter().all(|feeder| feeder.normalized_weight == 0.0);
            if !total.is_finite() || (!entry.feeders.is_empty() && !all_zero && (total - 1.0).abs() > 1e-9) {
                return Err("learned provider feeder weights are not normalized within their mainstream".into());
            }
        }
        self.variable_registry = next;
        Ok(())
    }

    /// Synchronize learned feeder weights from the exact persisted hierarchy
    /// snapshot used by the live tick evaluator.
    pub fn sync_provider_feeder_snapshot_weights(
        &mut self,
        schema: &AdaptiveVariableSchema,
        hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSchema,
        snapshot: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    ) -> Result<(), String> {
        if !registry_matches_schema(&self.variable_registry, schema)
            || hierarchy.validate().is_err()
            || hierarchy.instrument_id != schema.instrument_id
            || hierarchy.venue_id != schema.venue_id
            || snapshot.instrument_id != schema.instrument_id
            || snapshot.venue_id != schema.venue_id
            || snapshot.event_time_ms <= 0
        {
            return Err("provider feeder weight snapshot identity is invalid".into());
        }
        let mut next = self.variable_registry.clone();
        for entry in &mut next {
            for feeder in &mut entry.feeders {
                let observed = snapshot.feeders.iter().find(|value| value.key == feeder.key
                    && value.mainstream_key == entry.key && value.source == feeder.source)
                    .ok_or_else(|| format!("provider feeder weight is missing: {}", feeder.key))?;
                if !observed.learned_influence.is_finite()
                    || !(0.0..=1.0).contains(&observed.learned_influence)
                {
                    return Err("provider feeder learned weight is outside [0,1]".into());
                }
                feeder.normalized_weight = observed.learned_influence;
                feeder.matured_outcomes = observed.matured_outcomes;
            }
            let total = entry.feeders.iter().map(|feeder| feeder.normalized_weight).sum::<f64>();
            let all_zero = entry.feeders.iter().all(|feeder| feeder.normalized_weight == 0.0);
            if !total.is_finite() || (!entry.feeders.is_empty() && !all_zero && (total - 1.0).abs() > 1e-9) {
                return Err("provider feeder snapshot weights are not normalized".into());
            }
        }
        self.variable_registry = next;
        Ok(())
    }

    /// Record only provider-confirmed feeder values from the exact hierarchy
    /// snapshot that was aggregated into this completed Mechanics window.
    pub fn observe_provider_feeder_snapshot(
        &mut self,
        schema: &AdaptiveVariableSchema,
        hierarchy: &crate::adaptive_vector_hierarchy::HierarchicalVectorSchema,
        snapshot: &crate::adaptive_vector_hierarchy::HierarchicalVectorSnapshot,
    ) -> Result<(), String> {
        if !registry_matches_schema(&self.variable_registry, schema)
            || self.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
            || hierarchy.validate().is_err()
            || hierarchy.mainstreams.len() != self.variable_registry.len()
            || hierarchy.instrument_id != schema.instrument_id
            || hierarchy.venue_id != schema.venue_id
            || snapshot.instrument_id != schema.instrument_id
            || snapshot.venue_id != schema.venue_id
            || snapshot.event_time_ms <= 0
        {
            return Err("provider feeder snapshot identity is invalid".into());
        }
        for (entry, mainstream) in self.variable_registry.iter().zip(&hierarchy.mainstreams) {
            let actual = mainstream.feeders.iter()
                .filter(|feeder| !feeder.source.starts_with("unavailable:"))
                .collect::<Vec<_>>();
            if entry.key != mainstream.key || entry.feeders.len() != actual.len()
                || entry.feeders.iter().any(|registered| {
                    actual.iter().find(|feeder| feeder.key == registered.key).is_none_or(|feeder| {
                        feeder.source != registered.source
                            || feeder.normalization.center != registered.normalization_center
                            || feeder.normalization.scale != registered.normalization_scale
                            || feeder.normalization.polarity != registered.normalization_polarity
                            || crate::provider_feeder_adapter::feeder_max_age_ms(&feeder.source)
                                != registered.stale_after_ms
                    })
                })
            {
                return Err("provider feeder snapshot schema differs from its persisted registry".into());
            }
        }
        let expected_feeder_count = self.variable_registry.iter()
            .map(|variable| variable.feeders.len()).sum::<usize>();
        let mut seen = BTreeSet::new();
        for feeder in snapshot.feeders.iter()
            .filter(|feeder| !feeder.source.starts_with("unavailable:")) {
            if !seen.insert(feeder.key.as_str())
                || !feeder.quality.is_finite() || !(0.0..=1.0).contains(&feeder.quality)
                || feeder.event_time_ms <= 0 || feeder.available_at_ms < feeder.event_time_ms
                || feeder.available_at_ms > snapshot.event_time_ms
                || feeder.normalized_value.is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
            {
                return Err("provider feeder snapshot contains duplicate or invalid provenance".into());
            }
            let (mainstream_key, entry) = self.variable_registry.iter_mut().find_map(|variable| {
                let key = variable.key.clone();
                variable.feeders.iter_mut()
                    .find(|registered| registered.key == feeder.key)
                    .map(|registered| (key, registered))
            }).ok_or_else(|| format!("unregistered provider feeder snapshot: {}", feeder.key))?;
            let age_ms = snapshot.event_time_ms.saturating_sub(feeder.event_time_ms);
            if mainstream_key != feeder.mainstream_key
                || entry.source != feeder.source
                || entry.last_observed_at_ms.is_some_and(|last| snapshot.event_time_ms <= last)
                || entry.stale_after_ms.is_none_or(|maximum_age| maximum_age <= 0)
                || (feeder.status == crate::adaptive_vector_hierarchy::FeederStatus::Available
                    && (feeder.normalized_value.is_none()
                        || age_ms > entry.stale_after_ms.unwrap_or_default()))
                || (feeder.status == crate::adaptive_vector_hierarchy::FeederStatus::Stale
                    && age_ms <= entry.stale_after_ms.unwrap_or_default())
                || (feeder.status != crate::adaptive_vector_hierarchy::FeederStatus::Available
                    && feeder.normalized_value.is_some())
            {
                return Err("provider feeder source, mainstream, status or chronology does not match its registry".into());
            }
            if feeder.status == crate::adaptive_vector_hierarchy::FeederStatus::Available
                && feeder.normalized_value.is_some() && feeder.quality > 0.0
            {
                entry.learning_observations = entry.learning_observations.saturating_add(1);
                entry.last_observed_at_ms = Some(snapshot.event_time_ms);
            }
        }
        if seen.len() != expected_feeder_count {
            return Err("provider feeder snapshot does not contain the complete registered feeder inventory".into());
        }
        Ok(())
    }

    /// Train pairwise relationships from causally valid point-in-time market ticks.
    /// This updates bounded sufficient statistics only; it does not advance completed
    /// window chronology, edge lifecycle, directional labels, or stability snapshots.
    /// One accepted sample per second per instrument bounds autocorrelation and CPU.
    pub fn observe_tick(&mut self, schema: &AdaptiveVariableSchema, tick: &AdaptiveTickSnapshot)
        -> Result<bool, AdaptiveMechanicsError> {
        let n = schema.variables.len();
        let keys = schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>();
        if self.instrument_id != schema.instrument_id || self.venue_id != schema.venue_id
            || self.schema_fingerprint != schema.schema_fingerprint
            || self.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
            || !registry_matches_schema(&self.variable_registry, schema) || self.variable_keys != keys
            || self.pair_means_left.len() != n*n || self.pair_means_right.len() != n*n
            || self.co_moment.len() != n*n || self.pair_counts.len() != n*n
            || tick.instrument_id != schema.instrument_id || tick.venue_id != schema.venue_id
            || tick.event_time_ms <= 0
            || self.last_window_end_ms.is_some_and(|last| tick.event_time_ms <= last)
            || self.last_tick_observation_at_ms.is_some_and(|last| tick.event_time_ms <= last)
            || tick.variables.iter().any(|item| item.key.trim().is_empty()
                || item.source.trim().is_empty() || item.event_time_ms <= 0
                || item.event_time_ms > tick.event_time_ms || item.available_at_ms < item.event_time_ms
                || item.available_at_ms > tick.event_time_ms || !item.quality.is_finite()
                || !(0.0..=1.0).contains(&item.quality)
                || item.value.is_some_and(|v| !v.is_finite() || !(-1.0..=1.0).contains(&v)))
            || tick.spread_bps.is_some_and(|v| !v.is_finite() || v < 0.0)
            || tick.spread_age_ms.is_some_and(|v| v < 0)
        { return Err(AdaptiveMechanicsError::InvalidSnapshot); }
        let known = schema.variables.iter().map(|v| v.key.as_str()).collect::<BTreeSet<_>>();
        let mut seen = BTreeSet::new();
        for item in &tick.variables {
            if !known.contains(item.key.as_str()) { return Err(AdaptiveMechanicsError::UnknownObservation(item.key.clone())); }
            if !seen.insert(item.key.as_str()) { return Err(AdaptiveMechanicsError::DuplicateObservation(item.key.clone())); }
            let definition = schema.variables.iter().find(|v| v.key == item.key)
                .ok_or_else(|| AdaptiveMechanicsError::UnknownObservation(item.key.clone()))?;
            if item.source != definition.source { return Err(AdaptiveMechanicsError::InvalidSnapshot); }
        }
        if self.last_tick_observation_at_ms.is_some_and(|last| tick.event_time_ms - last < 1_000) {
            return Ok(false);
        }
        let values = schema.variables.iter().map(|definition| tick.variables.iter()
            .find(|item| item.key == definition.key).filter(|item| item.quality > 0.0)
            .and_then(|item| item.value)).collect::<Vec<_>>();
        if values.iter().all(Option::is_none) { return Ok(false); }
        for (i, left) in values.iter().enumerate() {
            let Some(x) = *left else { continue };
            for (j, right) in values.iter().enumerate().skip(i) {
                let Some(y) = *right else { continue };
                let index=i*n+j; let reverse=j*n+i;
                let count=self.pair_counts[index].checked_add(1).ok_or(AdaptiveMechanicsError::InvalidSnapshot)?;
                let dl=x-self.pair_means_left[index];
                let ml=self.pair_means_left[index]+dl/count as f64;
                let mr=self.pair_means_right[index]+(y-self.pair_means_right[index])/count as f64;
                let cm=self.co_moment[index]+dl*(y-mr);
                if !ml.is_finite() || !mr.is_finite() || !cm.is_finite() { return Err(AdaptiveMechanicsError::InvalidSnapshot); }
                self.pair_means_left[index]=ml; self.pair_means_right[index]=mr;
                self.co_moment[index]=cm; self.pair_counts[index]=count;
                if i!=j { self.pair_means_left[reverse]=mr; self.pair_means_right[reverse]=ml;
                    self.co_moment[reverse]=cm; self.pair_counts[reverse]=count; }
            }
        }
        self.observations=self.observations.checked_add(1).ok_or(AdaptiveMechanicsError::InvalidSnapshot)?;
        for (entry, value) in self.variable_registry.iter_mut().zip(&values) {
            if value.is_some() {
                entry.learning_observations = entry.learning_observations.saturating_add(1);
            }
        }
        self.last_tick_observation_at_ms=Some(tick.event_time_ms);
        Ok(true)
    }

    /// Update from exactly one completed window. No raw rows or history handle
    /// are accepted, so the learner cannot inspect previous/future market data.
    pub fn observe_window(
        &mut self,
        schema: &AdaptiveVariableSchema,
        snapshot: &AdaptiveWindowSnapshot,
    ) -> Result<(), AdaptiveMechanicsError> {
        validate_snapshot(schema, snapshot)?;
        if self.instrument_id != schema.instrument_id
            || self.venue_id != schema.venue_id
            || self.schema_fingerprint != schema.schema_fingerprint
            || self.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
            || !registry_matches_schema(&self.variable_registry, schema)
            || self.variable_keys != schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>()
        {
            return Err(AdaptiveMechanicsError::InvalidSnapshot);
        }
        if self.last_window_end_ms.is_some_and(|last| {
            snapshot.event_time_cutoff_ms <= last || snapshot.window_start_ms < last
        }) {
            return Err(AdaptiveMechanicsError::OutOfOrderWindow);
        }
        // A completed bar with no available coordinates still advances causal
        // chronology. Its missing values remain None and cannot train any pair.
        let values = ordered_values(schema, snapshot);
        let n = values.len();
        // Pair-specific bivariate Welford updates. This remains statistically
        // correct when each provider feature has a different missing-data pattern.
        for (i, left) in values.iter().enumerate() {
            let Some(x) = *left else { continue };
            for (j, right) in values.iter().enumerate().skip(i) {
                let Some(y) = *right else { continue };
                let idx = i * n + j;
                let reverse = j * n + i;
                let count = self.pair_counts[idx].saturating_add(1);
                let delta_left = x - self.pair_means_left[idx];
                let delta_right = y - self.pair_means_right[idx];
                self.pair_means_left[idx] += delta_left / count as f64;
                self.pair_means_right[idx] += delta_right / count as f64;
                self.co_moment[idx] += delta_left * (y - self.pair_means_right[idx]);
                self.pair_counts[idx] = count;
                if i != j {
                    self.pair_means_left[reverse] = self.pair_means_right[idx];
                    self.pair_means_right[reverse] = self.pair_means_left[idx];
                    self.co_moment[reverse] = self.co_moment[idx];
                    self.pair_counts[reverse] = count;
                }
            }
        }
        update_cross_variable_dependencies(self, schema, &values, snapshot.event_time_cutoff_ms)?;
        self.last_completed_values = values.clone();
        self.last_completed_at_ms = Some(snapshot.event_time_cutoff_ms);
        self.observations = self.observations.saturating_add(1);
        for (entry, value) in self.variable_registry.iter_mut().zip(&values) {
            if value.is_some() {
                entry.learning_observations = entry.learning_observations.saturating_add(1);
            }
        }
        self.first_window_start_ms.get_or_insert(snapshot.window_start_ms);
        self.last_window_end_ms = Some(snapshot.event_time_cutoff_ms);
        let correlations = self.correlation_matrix().into_iter().flatten().collect();
        self.recent_relationships.push(RecentRelationshipSnapshot {
            event_time_cutoff_ms: snapshot.event_time_cutoff_ms,
            correlations,
            pair_counts: self.pair_counts.clone(),
        });
        if self.recent_relationships.len() > MAX_RECENT_RELATIONSHIP_SNAPSHOTS {
            self.recent_relationships.remove(0);
        }
        Ok(())
    }

    /// Queue the exact feature vector used by a decision for delayed, forward-only
    /// outcome supervision. Labels cannot mature before the configured horizon.
    pub fn record_directional_decision(
        &mut self,
        schema: &AdaptiveVariableSchema,
        snapshot: &AdaptiveWindowSnapshot,
        decision: &AdaptiveMechanicsDecision,
        edge_id: &str,
        reference_price: f64,
        horizon_ms: i64,
    ) -> Result<(), &'static str> {
        validate_snapshot(schema, snapshot).map_err(|_| "directional decision snapshot is invalid")?;
        let expected_keys = schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>();
        if self.instrument_id != schema.instrument_id
            || self.venue_id != schema.venue_id
            || self.schema_fingerprint != schema.schema_fingerprint
            || self.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
            || !registry_matches_schema(&self.variable_registry, schema)
            || self.variable_keys != expected_keys
            || self.directional_weights.len() != schema.variables.len()
            || decision.schema_fingerprint != schema.schema_fingerprint
            || decision.instrument_id != snapshot.instrument_id
            || decision.venue_id != snapshot.venue_id
            || decision.feature_names != expected_keys
            || decision.attended_features.len() != schema.variables.len()
            || decision.attended_features.iter().any(|value| !value.is_finite() || value.abs() > 3.0)
            || edge_id.trim().is_empty()
            || !matches!(decision.action.to_ascii_lowercase().as_str(), "buy" | "sell" | "neutral")
            || self.last_window_end_ms.is_some_and(|last| snapshot.event_time_cutoff_ms <= last)
            || self.pending_directional_outcomes.last().is_some_and(|sample|
                snapshot.event_time_cutoff_ms <= sample.decision_ts_ms)
            || !reference_price.is_finite() || reference_price <= 0.0
            || !snapshot.spread_bps.is_some_and(|spread| spread.is_finite() && spread >= 0.0)
            || !snapshot.spread_age_ms.is_some_and(|age| (0..=30_000).contains(&age))
            || !(ADAPTIVE_WINDOW_DURATION_MS..=24 * 60 * 60 * 1_000).contains(&horizon_ms)
            || self.pending_directional_outcomes.iter().any(|sample| sample.decision_ts_ms == snapshot.event_time_cutoff_ms)
        {
            return Err("directional decision identity, price, horizon or duplicate guard is invalid");
        }
        let features = schema.variables.iter().enumerate().map(|(index, definition)| {
            let quality = snapshot.variables.iter().find(|item| item.key == definition.key)
                .map(|item| item.quality).unwrap_or(0.0);
            if quality > 0.0 {
                Some(decision.attended_features[index] * quality)
            } else {
                None
            }
        }).collect::<Vec<_>>();
        if features.iter().all(Option::is_none)
            || features.iter().flatten().any(|value| !value.is_finite() || value.abs() > 3.0)
        {
            return Err("directional decision has no valid observed attended features");
        }
        // spread_bps is the full bid/ask spread, paid once across a
        // buy-at-ask/sell-at-bid round trip.
        let round_trip_cost_bps = snapshot.spread_bps.unwrap_or_default();
        if !round_trip_cost_bps.is_finite() {
            return Err("directional decision transaction-cost estimate overflowed");
        }
        let feature_qualities = schema.variables.iter().map(|definition| {
            snapshot.variables.iter().find(|item| item.key == definition.key)
                .filter(|item| item.value.is_some())
                .map(|item| item.quality.clamp(0.0, 1.0))
                .unwrap_or(0.0)
        }).collect::<Vec<_>>();
        let decision_id = format!("{}:{}", self.schema_fingerprint, snapshot.event_time_cutoff_ms);
        self.pending_directional_outcomes.push(PendingDirectionalOutcome {
            decision_id,
            edge_id: Some(edge_id.to_owned()),
            decision_action: decision.action.to_ascii_lowercase(),
            decision_ts_ms: snapshot.event_time_cutoff_ms,
            label_due_at_ms: snapshot.event_time_cutoff_ms.saturating_add(horizon_ms),
            reference_price,
            round_trip_cost_bps,
            feature_values: features,
            feature_qualities,
        });
        // Bound memory without silently discarding immature labels: reject
        // additional samples while the queue is full.
        if self.pending_directional_outcomes.len() > 512 {
            self.pending_directional_outcomes.pop();
            return Err("directional outcome queue reached its safety limit");
        }
        Ok(())
    }

    /// Mature one exact executed-position decision from its fully reconciled
    /// account-currency result. The caller supplies net P&L divided by the
    /// immutable opening risk budget, already bounded to [-1, 1].
    /// Unlike forward-price research labels, this consumes only the exact
    /// held-back live decision and never fabricates a market exit price.
    pub fn mature_live_position_outcome(
        &mut self,
        schema: &AdaptiveVariableSchema,
        decision_id: &str,
        available_at_ms: i64,
        signed_net_outcome: f64,
    ) -> Result<bool, &'static str> {
        let n = schema.variables.len();
        if self.instrument_id != schema.instrument_id
            || self.venue_id != schema.venue_id
            || self.schema_fingerprint != schema.schema_fingerprint
            || self.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
            || !registry_matches_schema(&self.variable_registry, schema)
            || self.variable_keys != schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>()
            || self.directional_weights.len() != n
            || self.directional_weight_observations.len() != n
            || decision_id.trim().is_empty()
            || available_at_ms <= 0
            || !signed_net_outcome.is_finite()
            || !(-1.0..=1.0).contains(&signed_net_outcome)
        {
            return Err("live position outcome identity or normalized result is invalid");
        }
        if let Some(applied) = self.matured_live_position_outcomes.iter()
            .find(|item| item.decision_id == decision_id)
        {
            // The learner may have committed before the paper/outbox owner
            // persisted its acknowledgement. Only the identical immutable
            // result is a successful replay; conflicting economics are rejected.
            return if (applied.signed_net_outcome - signed_net_outcome).abs() <= f64::EPSILON {
                Ok(true)
            } else {
                Err("live position outcome replay conflicts with the applied result")
            };
        }
        let Some(index) = self.pending_directional_outcomes.iter()
            .position(|sample| sample.decision_id == decision_id) else {
            return Ok(false);
        };
        if self.matured_live_position_outcomes.len() >= 4_096 {
            return Err("live outcome idempotency history reached its safety limit");
        }
        let sample = &self.pending_directional_outcomes[index];
        if sample.edge_id.as_deref().is_none_or(str::is_empty)
            || sample.decision_ts_ms <= 0
            || available_at_ms <= sample.decision_ts_ms
            || sample.feature_values.len() != n
            || sample.feature_values.iter().flatten().any(|value| !value.is_finite() || value.abs() > 3.0)
            || (!sample.feature_qualities.is_empty()
                && (sample.feature_qualities.len() != n
                    || sample.feature_qualities.iter().any(|quality| !quality.is_finite() || !(0.0..=1.0).contains(quality))))
        {
            return Err("held live directional sample is corrupt or has not matured");
        }
        let mut next_weights = self.directional_weights.clone();
        let mut next_observations = self.directional_weight_observations.clone();
        let prediction = sample.feature_values.iter().enumerate()
            .filter_map(|(i, value)| value.map(|feature| next_weights[i] * feature))
            .sum::<f64>().clamp(-1.0, 1.0);
        let error = (signed_net_outcome - prediction).clamp(-2.0, 2.0);
        for (i, feature) in sample.feature_values.iter().enumerate() {
            if let Some(value) = feature {
                next_weights[i] = (next_weights[i] + 0.005 * error * value).clamp(-1.0, 1.0);
                next_observations[i] = next_observations[i].saturating_add(1);
            }
        }
        let mut importance = self.variable_registry.iter().enumerate().map(|(i, entry)| {
            let observations = next_observations[i] as f64;
            let confidence = (observations / (observations + 8.0)).clamp(0.0, 1.0);
            entry.normalized_weight * (1.0 - confidence) + next_weights[i].abs() * confidence
        }).collect::<Vec<_>>();
        let total = importance.iter().sum::<f64>();
        if total.is_finite() && total > f64::EPSILON {
            for weight in &mut importance { *weight = (*weight / total).clamp(0.0, 1.0); }
            let normalized_total = importance.iter().sum::<f64>();
            if normalized_total.is_finite() && normalized_total > f64::EPSILON {
                for weight in &mut importance { *weight /= normalized_total; }
            }
            for (entry, weight) in self.variable_registry.iter_mut().zip(importance) {
                entry.normalized_weight = weight;
            }
        }
        self.directional_weights = next_weights;
        self.directional_weight_observations = next_observations;
        for (entry, coefficient) in self.variable_registry.iter_mut().zip(&self.directional_weights) {
            entry.signed_influence = *coefficient;
        }
        self.pending_directional_outcomes.remove(index);
        self.matured_live_position_outcomes.push(MaturedLivePositionOutcomeIdentity {
            decision_id: decision_id.to_owned(), signed_net_outcome,
        });
        self.directional_outcomes_matured = self.directional_outcomes_matured.saturating_add(1);
        self.last_directional_label_at_ms = Some(
            self.last_directional_label_at_ms.map_or(available_at_ms, |last| last.max(available_at_ms)),
        );
        Ok(true)
    }

    /// Mature every due sample against an actually observed later price. The
    /// gradient update is per-variable online regression on signed net return;
    /// no current/future value is used before label_due_at_ms.
    pub fn mature_directional_outcomes(
        &mut self,
        schema: &AdaptiveVariableSchema,
        available_at_ms: i64,
        observed_price: f64,
    ) -> Result<u64, &'static str> {
        let n = schema.variables.len();
        if self.instrument_id != schema.instrument_id
            || self.venue_id != schema.venue_id
            || self.schema_fingerprint != schema.schema_fingerprint
            || self.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
            || !registry_matches_schema(&self.variable_registry, schema)
            || self.variable_keys != schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>()
            || self.directional_weights.len() != n
            || self.directional_weight_observations.len() != n
            || available_at_ms <= 0 || !observed_price.is_finite() || observed_price <= 0.0
            || self.last_directional_label_at_ms.is_some_and(|last| available_at_ms < last)
        {
            return Err("directional outcome label identity, timestamp or price is invalid");
        }

        // Validate the entire queue before changing any learned state. A corrupt
        // later sample must not drain earlier pending labels or partially train
        // coefficients when this method returns an error.
        if self.pending_directional_outcomes.len() > 512
            || self.pending_directional_outcomes.iter().any(|sample| {
                sample.decision_id.trim().is_empty()
                    || sample.edge_id.as_ref().is_some_and(|edge_id| edge_id.trim().is_empty())
                    || (!sample.decision_action.is_empty()
                        && !matches!(sample.decision_action.as_str(), "buy" | "sell" | "neutral"))
                    || sample.decision_ts_ms <= 0
                    || sample.label_due_at_ms <= sample.decision_ts_ms
                    || !sample.reference_price.is_finite()
                    || sample.reference_price <= 0.0
                    || !sample.round_trip_cost_bps.is_finite()
                    || sample.round_trip_cost_bps < 0.0
                    || sample.feature_values.len() != n
                    || sample.feature_values.iter().flatten().any(|value| !value.is_finite() || value.abs() > 3.0)
                    || (!sample.feature_qualities.is_empty() && sample.feature_qualities.len() != n)
                    || sample.feature_qualities.iter().any(|quality| !quality.is_finite() || !(0.0..=1.0).contains(quality))
            })
        {
            return Err("pending directional outcome queue is corrupt");
        }

        let mut next_weights = self.directional_weights.clone();
        let mut next_observations = self.directional_weight_observations.clone();
        let mut next_evidence = self.directional_outcome_evidence.clone();
        let mut remaining = Vec::with_capacity(self.pending_directional_outcomes.len());
        let mut matured = 0_u64;
        for sample in &self.pending_directional_outcomes {
            if available_at_ms < sample.label_due_at_ms {
                remaining.push(sample.clone());
                continue;
            }

            let price_ratio = observed_price / sample.reference_price;
            let gross_bps = (price_ratio - 1.0) * 10_000.0;
            if !price_ratio.is_finite() || !gross_bps.is_finite() {
                return Err("forward return calculation overflowed");
            }
            // Trading costs reduce returns in either direction. Subtracting the
            // cost from a negative return makes the realized loss more negative.
            let net_bps = gross_bps - sample.round_trip_cost_bps;
            if !net_bps.is_finite() {
                return Err("net forward return calculation overflowed");
            }
            let direction = match sample.decision_action.as_str() {
                "buy" => 1,
                "sell" => -1,
                _ => 0,
            };
            if direction != 0 {
                if let Some(edge_id) = sample.edge_id.as_ref() {
                    let gross_directional_move_bps = direction as f64 * gross_bps;
                    if !gross_directional_move_bps.is_finite() {
                        return Err("directional outcome evidence overflowed");
                    }
                    next_evidence.push(DirectionalOutcomeEvidence {
                        decision_id: sample.decision_id.clone(),
                        edge_id: edge_id.clone(),
                        decision_ts_ms: sample.decision_ts_ms,
                        available_at_ms: available_at_ms.max(sample.label_due_at_ms),
                        direction,
                        gross_directional_move_bps,
                        transaction_cost_bps: sample.round_trip_cost_bps,
                    });
                    if next_evidence.len() > MAX_DIRECTIONAL_OUTCOME_EVIDENCE {
                        next_evidence.remove(0);
                    }
                }
            }
            let target = (net_bps / 20.0).tanh();
            let prediction = sample.feature_values.iter().enumerate().filter_map(|(index, value)| {
                value.map(|feature| next_weights[index] * feature)
            }).sum::<f64>().clamp(-1.0, 1.0);
            let error = (target - prediction).clamp(-2.0, 2.0);
            for (index, feature) in sample.feature_values.iter().enumerate() {
                if let Some(value) = feature.filter(|value| value.is_finite()) {
                    // Conservative bounded SGD. A coefficient only adapts when
                    // that feature was actually present in the original sample.
                    next_weights[index] = (next_weights[index] + 0.005 * error * value)
                        .clamp(-1.0, 1.0);
                    next_observations[index] = next_observations[index].saturating_add(1);
                }
            }
            matured = matured.saturating_add(1);
        }

        // Commit the batch atomically in memory after every due label validates.
        if matured > 0 {
            // Learn the non-negative mainstream-variable importance weights from
            // matured per-variable predictive coefficients. Confidence grows only
            // with that variable's own observed labels; unseen/missing variables
            // retain their prior share. Signed direction remains in directional_weights.
            let mut importance = self.variable_registry.iter().enumerate().map(|(index, entry)| {
                let observations = next_observations[index] as f64;
                let confidence = (observations / (observations + 8.0)).clamp(0.0, 1.0);
                entry.normalized_weight * (1.0 - confidence)
                    + next_weights[index].abs() * confidence
            }).collect::<Vec<_>>();
            let total_importance = importance.iter().sum::<f64>();
            if total_importance.is_finite() && total_importance > f64::EPSILON {
                for value in &mut importance {
                    *value = (*value / total_importance).clamp(0.0, 1.0);
                }
                // Correct floating-point accumulation while preserving [0,1].
                let normalized_total = importance.iter().sum::<f64>();
                if normalized_total.is_finite() && normalized_total > f64::EPSILON {
                    for value in &mut importance { *value /= normalized_total; }
                }
                for (entry, weight) in self.variable_registry.iter_mut().zip(importance) {
                    entry.normalized_weight = weight;
                }
            }
        }
        self.directional_weights = next_weights;
        self.directional_weight_observations = next_observations;
        for (entry, coefficient) in self.variable_registry.iter_mut().zip(&self.directional_weights) {
            entry.signed_influence = *coefficient;
        }
        self.pending_directional_outcomes = remaining;
        self.directional_outcome_evidence = next_evidence;
        if matured > 0 {
            self.directional_outcomes_matured = self.directional_outcomes_matured.saturating_add(matured);
            self.last_directional_label_at_ms = Some(available_at_ms);
        }
        Ok(matured)
    }

    /// Estimate a direction-specific move from matured, edge-linked Mechanics outcomes.
    /// The three validation passes are non-overlapping chronological groups of ten
    /// matured samples; no score magnitude or pending/future label is used.
    pub fn timing_calibration_for_direction(
        &self,
        direction: i8,
    ) -> Option<DirectionalTimingCalibration> {
        if !matches!(direction, -1 | 1) {
            return None;
        }
        let samples = self.directional_outcome_evidence.iter()
            .filter(|sample| sample.direction == direction)
            .collect::<Vec<_>>();
        if samples.len() < DIRECTIONAL_TIMING_MIN_SAMPLES {
            return None;
        }
        let mut decision_ids = BTreeSet::new();
        let mut previous_available_at_ms = 0_i64;
        if samples.iter().any(|sample| {
            let invalid = sample.decision_id.trim().is_empty()
                || sample.edge_id.trim().is_empty()
                || sample.decision_ts_ms <= 0
                || sample.available_at_ms <= sample.decision_ts_ms
                || sample.available_at_ms < previous_available_at_ms
                || !sample.gross_directional_move_bps.is_finite()
                || !sample.transaction_cost_bps.is_finite()
                || sample.transaction_cost_bps < 0.0
                || !decision_ids.insert(sample.decision_id.as_str());
            previous_available_at_ms = sample.available_at_ms;
            invalid
        }) {
            return None;
        }
        let mut recent = samples.iter().rev().take(30)
            .map(|sample| sample.gross_directional_move_bps)
            .collect::<Vec<_>>();
        if recent.iter().any(|value| !value.is_finite()) {
            return None;
        }
        recent.sort_by(f64::total_cmp);
        let middle = recent.len() / 2;
        let expected_move_bps = if recent.len() % 2 == 0 {
            (recent[middle - 1] + recent[middle]) / 2.0
        } else {
            recent[middle]
        };
        if !expected_move_bps.is_finite() || expected_move_bps <= 0.0 {
            return None;
        }
        let last_outcome_available_at_ms = samples.last()?.available_at_ms;
        if last_outcome_available_at_ms <= 0 {
            return None;
        }
        Some(DirectionalTimingCalibration {
            expected_move_bps,
            validation_pass_id: (samples.len() / DIRECTIONAL_TIMING_SAMPLES_PER_PASS).min(2) as u8,
            independent_samples: samples.len(),
            last_outcome_available_at_ms,
        })
    }

    /// Incorporate a terminal edge only when its outcome becomes observable.
    /// This updates temporal horizon calibration, never directional or risk thresholds.
    // Keep the distinct causal timestamps and scale outcomes explicit so
    // callers cannot accidentally conflate detection, maturity, peak and availability.
    #[allow(clippy::too_many_arguments)]
    pub fn record_completed_edge(
        &mut self,
        first_detectable_at_ms: i64,
        first_mature_at_ms: Option<i64>,
        peak_strength_at_ms: Option<i64>,
        completed_at_ms: i64,
        peak_strength: f64,
        decay_progression: f64,
        decision_eligible_at_ms: Option<i64>,
        first_deterioration_at_ms: Option<i64>,
        scale_outcomes: &[(String, bool)],
    ) -> Result<(), &'static str> {
        let timestamps_valid = first_mature_at_ms.is_none_or(|time| {
                time >= first_detectable_at_ms && time <= completed_at_ms
            })
            && peak_strength_at_ms.is_none_or(|time| {
                time >= first_detectable_at_ms && time <= completed_at_ms
            })
            && decision_eligible_at_ms.is_none_or(|time| {
                time >= first_detectable_at_ms && time <= completed_at_ms
            })
            && first_deterioration_at_ms.is_none_or(|time| {
                time >= first_detectable_at_ms && time <= completed_at_ms
            });
        if first_detectable_at_ms <= 0 || completed_at_ms <= first_detectable_at_ms
            || !timestamps_valid
            || !peak_strength.is_finite() || !(0.0..=1.0).contains(&peak_strength)
            || !decay_progression.is_finite() || !(0.0..=1.0).contains(&decay_progression)
            || self.temporal_calibration.last_outcome_available_at_ms
                .is_some_and(|last| completed_at_ms <= last)
        {
            return Err("temporal edge outcome is invalid, duplicated, or not yet chronologically available");
        }
        let calibration = &mut self.temporal_calibration;
        if calibration.version == "qoin-temporal-calibration-v1" {
            // v1 treated every completed edge as a maturity-time sample. Keep
            // its learned mean as legacy evidence, then count only observed
            // maturity timestamps from this version onward.
            if calibration.maturity_timing_observations == 0
                && calibration.mean_maturity_windows > 0.0
            {
                calibration.maturity_timing_observations = calibration.completed_edges;
            }
            calibration.version = "qoin-temporal-calibration-v2".into();
        }
        let lifetime_windows = (completed_at_ms - first_detectable_at_ms) as f64
            / ADAPTIVE_WINDOW_DURATION_MS as f64;
        if let Some(mature_at_ms) = first_mature_at_ms {
            let maturity_windows = (mature_at_ms - first_detectable_at_ms) as f64
                / ADAPTIVE_WINDOW_DURATION_MS as f64;
            calibration.maturity_timing_observations =
                calibration.maturity_timing_observations.saturating_add(1);
            let maturity_alpha = 1.0 / calibration.maturity_timing_observations as f64;
            calibration.mean_maturity_windows += maturity_alpha
                * (maturity_windows - calibration.mean_maturity_windows);
        }
        if let Some(peak_at_ms) = peak_strength_at_ms {
            let peak_windows = (peak_at_ms - first_detectable_at_ms) as f64 / ADAPTIVE_WINDOW_DURATION_MS as f64;
            calibration.peak_timing_observations = calibration.peak_timing_observations.saturating_add(1);
            let peak_alpha = 1.0 / calibration.peak_timing_observations as f64;
            calibration.mean_time_to_peak_windows += peak_alpha * (peak_windows - calibration.mean_time_to_peak_windows);
        }
        let count = calibration.completed_edges.saturating_add(1) as f64;
        let alpha = 1.0 / count;
        calibration.mean_lifetime_windows += alpha * (lifetime_windows - calibration.mean_lifetime_windows);
        calibration.mean_peak_strength += alpha * (peak_strength - calibration.mean_peak_strength);
        calibration.mean_decay_at_completion += alpha * (decay_progression - calibration.mean_decay_at_completion);
        calibration.completed_edges = calibration.completed_edges.saturating_add(1);
        match (decision_eligible_at_ms, first_deterioration_at_ms) {
            (Some(eligible_at), Some(deteriorated_at)) if eligible_at <= deteriorated_at => {
                calibration.timely_decisions = calibration.timely_decisions.saturating_add(1);
            }
            (Some(_), Some(_)) | (None, Some(_)) => {
                calibration.late_decisions = calibration.late_decisions.saturating_add(1);
            }
            (None, None) => {
                calibration.unpromoted_expired_edges = calibration.unpromoted_expired_edges.saturating_add(1);
            }
            (Some(_), None) => {
                calibration.timely_decisions = calibration.timely_decisions.saturating_add(1);
            }
        }
        for (scale_name, timely) in scale_outcomes {
            let completed = calibration.scale_completed_outcomes.entry(scale_name.clone()).or_default();
            *completed = completed.saturating_add(1);
            if *timely {
                let successes = calibration.scale_timely_outcomes.entry(scale_name.clone()).or_default();
                *successes = successes.saturating_add(1);
            }
        }
        calibration.last_outcome_available_at_ms = Some(completed_at_ms);
        Ok(())
    }

    /// Serialize the complete online learner state for deterministic fold carry-over.
    pub fn serialize_checkpoint(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Normalize and validate a restored MongoDB or session checkpoint against
    /// the discovered schema. This returns serde-defaulted/migrated fields too;
    /// callers must use the returned state rather than the unnormalized input.
    pub fn normalized_for_schema(
        &self,
        schema: &AdaptiveVariableSchema,
    ) -> Result<Self, String> {
        let bytes = self.serialize_checkpoint()
            .map_err(|error| format!("adaptive learner checkpoint encode failed: {error}"))?;
        Self::restore_checkpoint(schema, &bytes)
    }

    /// Validate a checkpoint when the normalized value is not needed.
    pub fn validate_for_schema(&self, schema: &AdaptiveVariableSchema) -> Result<(), String> {
        self.normalized_for_schema(schema).map(|_| ())
    }

    /// Project a valid learner checkpoint onto a newly discovered provider
    /// schema. Shared variables retain their pair statistics, directional
    /// coefficients, matured-label counts and pending forward labels; new
    /// variables start from their declared research priors. Removed variables
    /// are discarded. Instrument/venue identity is checked by the caller.
    pub fn migrate_to_schema(
        &self,
        old_schema: &AdaptiveVariableSchema,
        schema: &AdaptiveVariableSchema,
    ) -> Result<Self, String> {
        let old_n = self.variable_keys.len();
        if !self.variable_registry.is_empty()
            && (self.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
                || !registry_matches_schema(&self.variable_registry, old_schema)) {
            return Err("persisted variable registry version or schema does not match the old schema".into());
        }
        let old_schema_keys = old_schema.variables.iter()
            .map(|definition| definition.key.clone()).collect::<Vec<_>>();
        let legacy_identity_missing = self.instrument_id.is_empty() && self.venue_id.is_empty();
        if (!legacy_identity_missing
                && (self.instrument_id != old_schema.instrument_id
                    || self.venue_id != old_schema.venue_id))
            || self.schema_fingerprint.trim().is_empty()
            || old_schema.schema_fingerprint != self.schema_fingerprint
            || old_schema.instrument_id != schema.instrument_id
            || old_schema.venue_id != schema.venue_id
            || old_schema.market_type != schema.market_type
            || old_schema_keys != self.variable_keys
            || old_n > MAX_ADAPTIVE_VARIABLES
            || self.pair_means_left.len() != old_n * old_n
            || self.pair_means_right.len() != old_n * old_n
            || self.co_moment.len() != old_n * old_n
            || self.pair_counts.len() != old_n * old_n
            || self.recent_relationships.len() > MAX_RECENT_RELATIONSHIP_SNAPSHOTS
            || (self.last_completed_values.is_empty()
                && (self.last_completed_at_ms.is_some() || !self.cross_variable_dependencies.is_empty()))
            || (!self.last_completed_values.is_empty() && self.last_completed_values.len() != old_n)
            || self.last_completed_values.iter().flatten()
                .any(|value| !value.is_finite() || !(-1.0..=1.0).contains(value))
            || self.last_completed_at_ms.is_some_and(|timestamp| timestamp <= 0)
            || self.cross_variable_dependencies.len() > MAX_CROSS_VARIABLE_DEPENDENCIES
            || self.pending_directional_outcomes.len() > 512
            || self.pair_means_left.iter().chain(&self.pair_means_right)
                .chain(&self.co_moment).any(|value| !value.is_finite())
            || self.pair_counts.iter().any(|count| *count > self.observations)
        {
            return Err("legacy adaptive checkpoint dimensions or accumulators are invalid".into());
        }
        let old_metadata = InstrumentFeatureMetadata {
            instrument_id: old_schema.instrument_id.clone(),
            venue_id: old_schema.venue_id.clone(),
            market_type: old_schema.market_type.clone(),
            supported_variable_keys: old_schema_keys.clone(),
        };
        let old_capabilities = old_schema.variables.iter().map(|definition| ProviderVariableCapability {
            key: definition.key.clone(),
            label: definition.label.clone(),
            source: definition.source.clone(),
            prior_directional_weight: definition.prior_directional_weight,
            enabled: true,
        }).collect::<Vec<_>>();
        let canonical_old_schema = discover_adaptive_schema(&old_metadata, &old_capabilities)
            .map_err(|error| format!("legacy adaptive schema cannot be reconstructed: {error}"))?;
        if canonical_old_schema.schema_fingerprint != old_schema.schema_fingerprint {
            return Err("legacy adaptive schema fingerprint is not canonical".into());
        }
        let mut old_indices = BTreeMap::new();
        for (index, key) in self.variable_keys.iter().enumerate() {
            if key.trim().is_empty() || old_indices.insert(key.clone(), index).is_some() {
                return Err("legacy adaptive checkpoint contains duplicate or empty variable keys".into());
            }
        }
        let old_weights = if self.directional_weights.is_empty() {
            vec![0.0; old_n]
        } else if self.directional_weights.len() == old_n
            && self.directional_weights.iter().all(|weight| weight.is_finite() && weight.abs() <= 1.0)
        {
            self.directional_weights.clone()
        } else {
            return Err("legacy adaptive directional coefficient dimensions are invalid".into());
        };
        let old_weight_counts = if self.directional_weight_observations.is_empty() {
            vec![0; old_n]
        } else if self.directional_weight_observations.len() == old_n
            && self.directional_weight_observations.iter().all(|count| *count <= self.directional_outcomes_matured)
        {
            self.directional_weight_observations.clone()
        } else {
            return Err("legacy adaptive directional label counts are invalid".into());
        };
        if self.recent_relationships.iter().any(|recent| {
            recent.correlations.len() != old_n * old_n
                || recent.pair_counts.len() != old_n * old_n
                || recent.correlations.iter().any(|value| !value.is_finite() || !(-1.0..=1.0).contains(value))
                || recent.pair_counts.iter().any(|count| *count > self.observations)
        }) || self.pending_directional_outcomes.iter().any(|sample| {
            sample.feature_values.len() != old_n
                || sample.decision_ts_ms <= 0
                || sample.label_due_at_ms <= sample.decision_ts_ms
                || !sample.reference_price.is_finite() || sample.reference_price <= 0.0
                || !sample.round_trip_cost_bps.is_finite() || sample.round_trip_cost_bps < 0.0
                || sample.feature_values.iter().flatten().any(|value| !value.is_finite() || value.abs() > 3.0)
        }) {
            return Err("legacy adaptive checkpoint contains invalid relationship or pending outcome state".into());
        }

        let mut migrated = Self::new(schema)
            .map_err(|error| format!("new adaptive schema is invalid: {error}"))?;
        let new_n = schema.variables.len();
        migrated.observations = self.observations;
        migrated.last_tick_observation_at_ms = self.last_tick_observation_at_ms;
        migrated.first_window_start_ms = self.first_window_start_ms;
        migrated.last_window_end_ms = self.last_window_end_ms;
        migrated.temporal_calibration = self.temporal_calibration.clone();
        migrated.directional_outcomes_matured = self.directional_outcomes_matured;
        migrated.last_directional_label_at_ms = self.last_directional_label_at_ms;

        // Reuse learned state only when both the canonical key and extractor
        // provenance are unchanged. A renamed/redefined source starts fresh.
        let new_to_old = schema.variables.iter().map(|definition| {
            old_schema.variables.iter().position(|old_definition| {
                old_definition.key == definition.key && old_definition.source == definition.source
            })
        }).collect::<Vec<_>>();
        for (new_index, old_index) in new_to_old.iter().enumerate() {
            if let Some(old_index) = old_index {
                if let Some(old_entry) = self.variable_registry.get(*old_index) {
                    migrated.variable_registry[new_index].normalized_weight = old_entry.normalized_weight;
                    migrated.variable_registry[new_index].learning_observations = old_entry.learning_observations;
                    migrated.variable_registry[new_index].signed_influence = old_entry.signed_influence;
                    migrated.variable_registry[new_index].feeders = old_entry.feeders.clone();
                    migrated.variable_registry[new_index].aggregation_rule = old_entry.aggregation_rule.clone();
                    migrated.variable_registry[new_index].normalization = old_entry.normalization.clone();
                    migrated.variable_registry[new_index].update_path = old_entry.update_path.clone();
                    migrated.variable_registry[new_index].cross_variable_dependencies =
                        old_entry.cross_variable_dependencies.iter()
                            .filter(|key| schema.variables.iter().any(|variable| &variable.key == *key))
                            .cloned().collect();
                }
            }
        }
        normalize_registry_variable_weights(&mut migrated.variable_registry);
        for (new_i, old_i) in new_to_old.iter().enumerate() {
            if let Some(old_i) = old_i {
                if !self.directional_weights.is_empty() {
                    migrated.directional_weights[new_i] = old_weights[*old_i];
                }
                migrated.directional_weight_observations[new_i] = old_weight_counts[*old_i];
                for (new_j, old_j) in new_to_old.iter().enumerate() {
                    if let Some(old_j) = old_j {
                        let old_index = *old_i * old_n + *old_j;
                        let new_index = new_i * new_n + new_j;
                        migrated.pair_means_left[new_index] = self.pair_means_left[old_index];
                        migrated.pair_means_right[new_index] = self.pair_means_right[old_index];
                        migrated.co_moment[new_index] = self.co_moment[old_index];
                        migrated.pair_counts[new_index] = self.pair_counts[old_index];
                    }
                }
            }
        }
        migrated.last_completed_at_ms = self.last_completed_at_ms;
        migrated.last_completed_values = new_to_old.iter().map(|old_index| {
            (*old_index).and_then(|index| self.last_completed_values.get(index).copied().flatten())
        }).collect();
        migrated.cross_variable_dependencies = self.cross_variable_dependencies.iter()
            .filter(|dependency| {
                new_to_old.iter().enumerate().any(|(index, old_index)|
                    old_index.is_some() && schema.variables[index].key == dependency.source_key)
                    && new_to_old.iter().enumerate().any(|(index, old_index)|
                        old_index.is_some() && schema.variables[index].key == dependency.target_key)
            })
            .cloned().collect();
        for target in &schema.variables {
            let total = migrated.cross_variable_dependencies.iter()
                .filter(|dependency| dependency.target_key == target.key && dependency.active)
                .map(|dependency| dependency.improvement_score).sum::<f64>();
            for dependency in migrated.cross_variable_dependencies.iter_mut()
                .filter(|dependency| dependency.target_key == target.key) {
                dependency.normalized_weight = if dependency.active && total > 0.0 {
                    dependency.improvement_score / total
                } else { 0.0 };
            }
        }
        for entry in &mut migrated.variable_registry {
            entry.cross_variable_dependencies = migrated.cross_variable_dependencies.iter()
                .filter(|dependency| dependency.target_key == entry.key && dependency.active)
                .map(|dependency| dependency.source_key.clone()).collect();
            entry.cross_variable_dependencies.sort();
        }
        migrated.recent_relationships = self.recent_relationships.iter().map(|recent| {
            let mut projected = RecentRelationshipSnapshot {
                event_time_cutoff_ms: recent.event_time_cutoff_ms,
                correlations: vec![0.0; new_n * new_n],
                pair_counts: vec![0; new_n * new_n],
            };
            for (new_i, old_i) in new_to_old.iter().enumerate() {
                if let Some(old_i) = old_i {
                    for (new_j, old_j) in new_to_old.iter().enumerate() {
                        if let Some(old_j) = old_j {
                            let old_index = *old_i * old_n + *old_j;
                            let new_index = new_i * new_n + new_j;
                            projected.correlations[new_index] = recent.correlations[old_index];
                            projected.pair_counts[new_index] = recent.pair_counts[old_index];
                        }
                    }
                }
            }
            projected
        }).collect();
        migrated.pending_directional_outcomes = self.pending_directional_outcomes.iter()
            .filter_map(|sample| {
                let feature_values = new_to_old.iter().map(|old_index| {
                    (*old_index).and_then(|index| sample.feature_values[index])
                }).collect::<Vec<_>>();
                let feature_qualities = if sample.feature_qualities.is_empty() {
                    Vec::new()
                } else {
                    new_to_old.iter().map(|old_index| {
                        old_index.map(|index| sample.feature_qualities[index]).unwrap_or(0.0)
                    }).collect::<Vec<_>>()
                };
                if feature_values.iter().all(Option::is_none) {
                    return None;
                }
                Some(PendingDirectionalOutcome {
                    decision_id: sample.decision_id.clone(),
                    edge_id: sample.edge_id.clone(),
                    decision_action: sample.decision_action.clone(),
                    decision_ts_ms: sample.decision_ts_ms,
                    label_due_at_ms: sample.label_due_at_ms,
                    reference_price: sample.reference_price,
                    round_trip_cost_bps: sample.round_trip_cost_bps,
                    feature_values,
                    feature_qualities,
                })
            })
            .collect();
        migrated.validate_for_schema(schema)?;
        Ok(migrated)
    }

    /// Restore a checkpoint only when its schema identity and all pairwise
    /// accumulator dimensions match the currently discovered instrument schema.
    pub fn restore_checkpoint(
        schema: &AdaptiveVariableSchema,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let mut state: Self = serde_json::from_slice(bytes)
            .map_err(|error| format!("adaptive learner checkpoint decode failed: {error}"))?;
        // Legacy checkpoints predate explicit identity fields. Their fingerprint
        // included venue, instrument and market type, so only a fully absent
        // identity can be safely backfilled from the validated schema.
        if state.instrument_id.is_empty() && state.venue_id.is_empty() {
            state.instrument_id = schema.instrument_id.clone();
            state.venue_id = schema.venue_id.clone();
        }
        let n = schema.variables.len();
        if state.variable_registry.is_empty() && state.variable_registry_version == 0 {
            // Explicit deterministic v0 -> v1 migration: rebuild registry metadata from
            // the canonical schema and preserve the legacy directional coefficients.
            let mut migrated = Self::new(schema)
                .map_err(|error| format!("adaptive registry migration failed: {error}"))?;
            if state.directional_weights.len() == n {
                for (entry, coefficient) in migrated.variable_registry.iter_mut().zip(&state.directional_weights) {
                    entry.signed_influence = *coefficient;
                }
            }
            migrated.observations = state.observations;
            migrated.variable_registry_version = ADAPTIVE_VARIABLE_REGISTRY_VERSION;
            migrated.last_completed_values = vec![None; n];
            migrated.last_completed_at_ms = None;
            migrated.directional_weights = state.directional_weights.clone();
            migrated.directional_weight_observations = state.directional_weight_observations.clone();
            migrated.directional_outcomes_matured = state.directional_outcomes_matured;
            migrated.pending_directional_outcomes = state.pending_directional_outcomes.clone();
            migrated.directional_outcome_evidence = state.directional_outcome_evidence.clone();
            migrated.last_directional_label_at_ms = state.last_directional_label_at_ms;
            migrated.pair_means_left = state.pair_means_left.clone();
            migrated.pair_means_right = state.pair_means_right.clone();
            migrated.co_moment = state.co_moment.clone();
            migrated.pair_counts = state.pair_counts.clone();
            migrated.last_tick_observation_at_ms = state.last_tick_observation_at_ms;
            migrated.recent_relationships = state.recent_relationships.clone();
            migrated.first_window_start_ms = state.first_window_start_ms;
            migrated.last_window_end_ms = state.last_window_end_ms;
            migrated.temporal_calibration = state.temporal_calibration.clone();
            state = migrated;
        }
        // Registry v1 did not persist the fitted dependency intercept. The
        // missing field deserializes to zero and is promoted deterministically.
        if state.variable_registry_version == 1 {
            state.variable_registry_version = ADAPTIVE_VARIABLE_REGISTRY_VERSION;
        }
        // Registry-v1 checkpoints written before causal dependency state was
        // introduced have no previous-bar vector. Migrate only the fully absent
        // legacy shape; partial or contradictory state remains invalid.
        if state.last_completed_values.is_empty() && n > 0
            && state.last_completed_at_ms.is_none()
            && state.cross_variable_dependencies.is_empty()
        {
            state.last_completed_values = vec![None; n];
        }
        // Backward-compatible migration for checkpoints written before
        // outcome-trained coefficients were introduced.
        if state.directional_weights.is_empty() && n > 0 {
            state.directional_weights = schema.variables.iter()
                .map(|definition| definition.prior_directional_weight).collect();
        }
        if state.directional_weight_observations.is_empty() && n > 0 {
            state.directional_weight_observations = vec![0; n];
        }
        let keys = schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>();
        let calibration = &state.temporal_calibration;
        let calibration_counts = calibration.timely_decisions
            .saturating_add(calibration.late_decisions)
            .saturating_add(calibration.unpromoted_expired_edges);
        let calibration_valid = !calibration.version.trim().is_empty()
            && calibration.version.len() <= 128
            && calibration.mean_maturity_windows.is_finite()
            && calibration.mean_maturity_windows >= 0.0
            && calibration.maturity_timing_observations <= calibration.completed_edges
            && calibration.mean_time_to_peak_windows.is_finite()
            && calibration.mean_time_to_peak_windows >= 0.0
            && calibration.mean_lifetime_windows.is_finite()
            && calibration.mean_lifetime_windows >= 0.0
            && calibration.mean_peak_strength.is_finite()
            && (0.0..=1.0).contains(&calibration.mean_peak_strength)
            && calibration.mean_decay_at_completion.is_finite()
            && (0.0..=1.0).contains(&calibration.mean_decay_at_completion)
            && calibration.peak_timing_observations <= calibration.completed_edges
            && calibration_counts <= calibration.completed_edges
            && calibration.last_outcome_available_at_ms.is_none_or(|value| value > 0)
            && calibration.scale_completed_outcomes.iter().all(|(name, completed)| {
                !name.trim().is_empty()
                    && *completed <= calibration.completed_edges
                    && calibration.scale_timely_outcomes.get(name).copied().unwrap_or(0) <= *completed
            })
            && calibration.scale_timely_outcomes.iter().all(|(name, timely)| {
                !name.trim().is_empty()
                    && *timely <= calibration.scale_completed_outcomes.get(name).copied().unwrap_or(0)
            });
        if state.variable_registry_version != ADAPTIVE_VARIABLE_REGISTRY_VERSION
            || !cross_variable_state_valid(&state, schema)
            || state.instrument_id != schema.instrument_id
            || state.venue_id != schema.venue_id
            || state.schema_fingerprint != schema.schema_fingerprint
            || state.variable_keys != keys
            || !registry_matches_schema(&state.variable_registry, schema)
            || state.variable_registry.iter().any(|entry| entry.learning_observations > state.observations
                || entry.feeders.iter().any(|feeder| feeder.learning_observations > state.observations
                    || feeder.last_observed_at_ms.is_some_and(|timestamp|
                        state.last_window_end_ms.is_some_and(|last| timestamp > last))))
            || state.directional_weights.len() != n
            || state.directional_weight_observations.len() != n
            || state.directional_weights.iter().any(|weight| !weight.is_finite() || weight.abs() > 1.0)
            || state.variable_registry.iter().zip(&state.directional_weights)
                .any(|(entry, coefficient)| (entry.signed_influence - coefficient).abs() > 1e-12)
            || state.directional_weight_observations.iter().any(|count| *count > state.directional_outcomes_matured)
            || state.pending_directional_outcomes.len() > 512
            || state.pending_directional_outcomes.iter().any(|sample| {
                sample.decision_id.trim().is_empty()
                    || sample.edge_id.as_ref().is_some_and(|edge_id| edge_id.trim().is_empty())
                    || (!sample.decision_action.is_empty()
                        && !matches!(sample.decision_action.as_str(), "buy" | "sell" | "neutral"))
                    || sample.decision_ts_ms <= 0
                    || sample.label_due_at_ms <= sample.decision_ts_ms
                    || !sample.reference_price.is_finite() || sample.reference_price <= 0.0
                    || !sample.round_trip_cost_bps.is_finite() || sample.round_trip_cost_bps < 0.0
                    || sample.feature_values.len() != n
                    || sample.feature_values.iter().flatten().any(|value| !value.is_finite() || value.abs() > 3.0)
                    || (!sample.feature_qualities.is_empty() && sample.feature_qualities.len() != n)
                    || sample.feature_qualities.iter().any(|quality| !quality.is_finite() || !(0.0..=1.0).contains(quality))
            })
            || state.last_directional_label_at_ms.is_some_and(|value| value <= 0)
            || state.last_tick_observation_at_ms.is_some_and(|value| value <= 0)
            || state.pair_means_left.len() != n*n || state.pair_means_right.len() != n*n
            || state.co_moment.len() != n*n || state.pair_counts.len() != n*n
            || state.recent_relationships.len() > MAX_RECENT_RELATIONSHIP_SNAPSHOTS
            || state.recent_relationships.iter().any(|recent| {
                recent.event_time_cutoff_ms <= 0
                    || recent.correlations.len() != n*n
                    || recent.pair_counts.len() != n*n
                    || recent.correlations.iter().any(|value| !value.is_finite() || !(-1.0..=1.0).contains(value))
                    || recent.pair_counts.iter().any(|count| *count > state.observations)
            })
            || state.recent_relationships.windows(2).any(|pair| {
                pair[1].event_time_cutoff_ms <= pair[0].event_time_cutoff_ms
            })
            || state.recent_relationships.last().is_some_and(|recent| {
                state.last_window_end_ms != Some(recent.event_time_cutoff_ms)
            })
            || state.pair_means_left.iter().chain(&state.pair_means_right).chain(&state.co_moment)
                .any(|value| !value.is_finite())
            || state.pair_means_left.iter().chain(&state.pair_means_right)
                .any(|value| !(-1.0..=1.0).contains(value))
            || (0..n).any(|index| state.co_moment[index * n + index] < -1e-9)
            || state.pair_counts.iter().any(|count| *count > state.observations)
            || !calibration_valid
            || state.first_window_start_ms.is_some_and(|value| value <= 0)
            || state.last_window_end_ms.is_some_and(|value| value <= 0)
            || matches!((state.first_window_start_ms,state.last_window_end_ms), (Some(first),Some(last)) if last < first)
        {
            return Err("adaptive learner checkpoint does not match the discovered schema or accumulator dimensions".into());
        }
        Ok(state)
    }

    pub fn correlation_matrix(&self) -> Vec<Vec<f64>> {
        let n = self.variable_keys.len();
        let mut matrix = vec![vec![0.0; n]; n];
        for i in 0..n {
            matrix[i][i] = if self.pair_counts[i * n + i] >= 2 { 1.0 } else { 0.0 };
            for j in (i + 1)..n {
                let idx = i * n + j;
                let count = self.pair_counts[idx];
                if count < 2 { continue; }
                let cov = self.co_moment[idx] / (count - 1) as f64;
                let left_var = self.co_moment[i * n + i] / (self.pair_counts[i * n + i] - 1) as f64;
                let right_var = self.co_moment[j * n + j] / (self.pair_counts[j * n + j] - 1) as f64;
                let denom = (left_var.max(0.0) * right_var.max(0.0)).sqrt();
                if denom > f64::EPSILON {
                    let corr = (cov / denom).clamp(-1.0, 1.0);
                    matrix[i][j] = corr;
                    matrix[j][i] = corr;
                }
            }
        }
        matrix
    }
}

fn normalize_registry_variable_weights(registry: &mut [AdaptiveVariableRegistryEntry]) {
    let total = registry.iter().map(|entry| entry.normalized_weight).sum::<f64>();
    if total > 0.0 && total.is_finite() {
        for entry in registry { entry.normalized_weight /= total; }
    }
}

fn registry_matches_schema(
    registry: &[AdaptiveVariableRegistryEntry],
    schema: &AdaptiveVariableSchema,
) -> bool {
    if registry.len() != schema.variables.len() { return false; }
    let mut all_feeder_keys = BTreeSet::new();
    let mut all_feeder_sources = BTreeSet::new();
    if registry.iter().flat_map(|entry| entry.feeders.iter()).any(|feeder| {
        !all_feeder_keys.insert(feeder.key.as_str())
            || !all_feeder_sources.insert(feeder.source.as_str())
    }) { return false; }
    let total = registry.iter().map(|entry| entry.normalized_weight).sum::<f64>();
    let all_zero = registry.iter().all(|entry| entry.normalized_weight == 0.0);
    if !total.is_finite() || (!all_zero && (total - 1.0).abs() > 1e-9) { return false; }
    registry.iter().zip(&schema.variables).all(|(entry, definition)| {
        entry.key == definition.key
            && entry.source == definition.source
            && (0.0..=1.0).contains(&entry.normalized_weight)
            && entry.signed_influence.is_finite()
            && (-1.0..=1.0).contains(&entry.signed_influence)
            && entry.aggregation_rule == "normalized_weighted_mean"
            && entry.measurement_scale == "signed_unit_interval"
            && (entry.normalization == "provider_normalized_identity"
                || entry.normalization == "hierarchical_weighted_normalized_projection")
            && entry.missing_policy == "preserve_none"
            && entry.invalid_policy == "reject_non_finite_or_out_of_range"
            && (entry.update_path == "provider_observation"
                || entry.update_path == "provider_feeder_aggregation")
            && entry.causal_timestamp == "available_at_ms"
            && entry.stale_after_ms.is_none_or(|age| age > 0)
            && {
                let feeder_total = entry.feeders.iter().map(|feeder| feeder.normalized_weight).sum::<f64>();
                let all_zero = entry.feeders.iter().all(|feeder| feeder.normalized_weight == 0.0);
                feeder_total.is_finite()
                    && (entry.feeders.is_empty() || all_zero || (feeder_total - 1.0).abs() <= 1e-9)
                    && entry.feeders.iter().all(|feeder| {
                        !feeder.key.trim().is_empty() && !feeder.source.trim().is_empty()
                            && (0.0..=1.0).contains(&feeder.normalized_weight)
                            && feeder.normalization_center.is_finite()
                            && feeder.normalization_scale.is_finite() && feeder.normalization_scale > 0.0
                            && feeder.normalization_polarity.is_finite()
                            && (feeder.normalization_polarity == 1.0 || feeder.normalization_polarity == -1.0)
                            && !feeder.measurement_scale.trim().is_empty()
                            && !feeder.normalization.trim().is_empty()
                            && !feeder.update_path.trim().is_empty()
                            && feeder.last_observed_at_ms.is_none_or(|timestamp| timestamp > 0)
                            && feeder.stale_after_ms.is_none_or(|age| age > 0)
                    })
            }
            && entry.feeders.iter().map(|feeder| feeder.key.as_str()).collect::<BTreeSet<_>>().len() == entry.feeders.len()
            && entry.feeders.iter().map(|feeder| feeder.source.as_str()).collect::<BTreeSet<_>>().len() == entry.feeders.len()
            && entry.cross_variable_dependencies.iter().all(|key| {
                key != &entry.key && schema.variables.iter().any(|variable| &variable.key == key)
            })
    })
}

fn validate_snapshot(
    schema: &AdaptiveVariableSchema,
    snapshot: &AdaptiveWindowSnapshot,
) -> Result<(), AdaptiveMechanicsError> {
    if snapshot.instrument_id != schema.instrument_id
        || snapshot.venue_id != schema.venue_id
        || snapshot.window_start_ms <= 0
        || snapshot.event_time_cutoff_ms.saturating_sub(snapshot.window_start_ms) != ADAPTIVE_WINDOW_DURATION_MS
        || snapshot.variables.iter().any(|item| {
            item.key.trim().is_empty()
                || item.source.trim().is_empty()
                || item.event_time_ms <= 0
                || item.available_at_ms < item.event_time_ms
                || item.event_time_ms > snapshot.event_time_cutoff_ms
                || item.available_at_ms > snapshot.event_time_cutoff_ms
                || !item.quality.is_finite()
                || !(0.0..=1.0).contains(&item.quality)
                || item.value.is_some_and(|value| !value.is_finite() || !(-1.0..=1.0).contains(&value))
        })
        || snapshot.spread_bps.is_some_and(|value| !value.is_finite() || value < 0.0)
        || snapshot.spread_age_ms.is_some_and(|value| value < 0)
    {
        return Err(AdaptiveMechanicsError::InvalidSnapshot);
    }
    let known = schema.variables.iter().map(|item| item.key.as_str()).collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    for observation in &snapshot.variables {
        if !known.contains(observation.key.as_str()) {
            return Err(AdaptiveMechanicsError::UnknownObservation(observation.key.clone()));
        }
        if !seen.insert(observation.key.as_str()) {
            return Err(AdaptiveMechanicsError::DuplicateObservation(observation.key.clone()));
        }
        let definition = schema.variables.iter().find(|item| item.key == observation.key)
            .ok_or_else(|| AdaptiveMechanicsError::UnknownObservation(observation.key.clone()))?;
        if observation.source != definition.source {
            return Err(AdaptiveMechanicsError::InvalidSnapshot);
        }
    }
    Ok(())
}

fn ordered_values(
    schema: &AdaptiveVariableSchema,
    snapshot: &AdaptiveWindowSnapshot,
) -> Vec<Option<f64>> {
    schema.variables.iter().map(|definition| {
        snapshot.variables.iter().find(|item| item.key == definition.key)
            .filter(|item| item.quality > 0.0)
            .and_then(|item| item.value)
    }).collect()
}

fn cross_variable_state_valid(
    state: &AdaptiveRelationshipState,
    schema: &AdaptiveVariableSchema,
) -> bool {
    let n = schema.variables.len();
    if state.last_completed_values.len() != n
        || state.last_completed_at_ms.is_some_and(|timestamp| timestamp <= 0
            || state.last_window_end_ms.is_some_and(|window_end| window_end != timestamp))
        || state.last_completed_values.iter().flatten()
            .any(|value| !value.is_finite() || !(-1.0..=1.0).contains(value))
        || state.cross_variable_dependencies.len() > MAX_CROSS_VARIABLE_DEPENDENCIES
    { return false; }
    let keys = schema.variables.iter().map(|variable| variable.key.as_str()).collect::<BTreeSet<_>>();
    if state.cross_variable_dependencies.windows(2).any(|pair| {
        (&pair[0].source_key, &pair[0].target_key) >= (&pair[1].source_key, &pair[1].target_key)
    }) { return false; }
    let mut pairs = BTreeSet::new();
    for dependency in &state.cross_variable_dependencies {
        if dependency.source_key == dependency.target_key
            || !keys.contains(dependency.source_key.as_str())
            || !keys.contains(dependency.target_key.as_str())
            || !pairs.insert((dependency.source_key.as_str(), dependency.target_key.as_str()))
            || dependency.samples.len() > MAX_CROSS_VARIABLE_SAMPLES
            || !dependency.signed_influence.is_finite()
            || !(-1.0..=1.0).contains(&dependency.signed_influence)
            || !dependency.intercept.is_finite()
            || !(-1.0..=1.0).contains(&dependency.intercept)
            || !dependency.normalized_weight.is_finite()
            || !(0.0..=1.0).contains(&dependency.normalized_weight)
            || !dependency.improvement_score.is_finite()
            || !(0.0..=1.0).contains(&dependency.improvement_score)
            || !dependency.baseline_validation_mse.is_finite()
            || dependency.baseline_validation_mse < 0.0
            || !dependency.linked_validation_mse.is_finite()
            || dependency.linked_validation_mse < 0.0
            || dependency.failed_validation_passes > CROSS_VARIABLE_DEACTIVATION_FAILURES
            || dependency.last_validation_at_ms.is_some_and(|timestamp| timestamp <= 0
                || state.last_completed_at_ms.is_some_and(|last| timestamp > last)
                || dependency.samples.last().is_none_or(|sample| timestamp > sample.event_time_ms))
            || dependency.samples.last().is_some_and(|sample|
                state.last_completed_at_ms.is_none_or(|last| sample.event_time_ms > last))
            || (!dependency.active && (dependency.normalized_weight != 0.0
                || dependency.signed_influence != 0.0 || dependency.intercept != 0.0
                || dependency.improvement_score != 0.0))
            || (dependency.active && (dependency.normalized_weight <= 0.0
                || dependency.failed_validation_passes >= CROSS_VARIABLE_DEACTIVATION_FAILURES
                || dependency.samples.len() < MIN_CROSS_VARIABLE_SAMPLES
                || dependency.signed_influence == 0.0
                || dependency.improvement_score <= 0.0
                || dependency.last_validation_at_ms.is_none()
                || dependency.validation_samples < 8))
            || dependency.samples.iter().any(|sample| sample.event_time_ms <= 0
                || !sample.source_value.is_finite() || !(-1.0..=1.0).contains(&sample.source_value)
                || !sample.previous_target_value.is_finite() || !(-1.0..=1.0).contains(&sample.previous_target_value)
                || !sample.target_value.is_finite() || !(-1.0..=1.0).contains(&sample.target_value))
            || dependency.samples.windows(2).any(|pair| pair[1].event_time_ms <= pair[0].event_time_ms)
        { return false; }
    }
    for target in &schema.variables {
        let active = state.cross_variable_dependencies.iter()
            .filter(|dependency| dependency.target_key == target.key && dependency.active)
            .collect::<Vec<_>>();
        let total = active.iter().map(|dependency| dependency.normalized_weight).sum::<f64>();
        if !total.is_finite() || (!active.is_empty() && (total - 1.0).abs() > 1e-9) {
            return false;
        }
        let expected_sources = active.iter().map(|dependency| dependency.source_key.as_str())
            .collect::<BTreeSet<_>>();
        let entry = state.variable_registry.iter().find(|entry| entry.key == target.key);
        if entry.is_none_or(|entry| {
            let registered = entry.cross_variable_dependencies.iter().map(String::as_str)
                .collect::<BTreeSet<_>>();
            registered.len() != entry.cross_variable_dependencies.len()
                || entry.cross_variable_dependencies.windows(2).any(|pair| pair[0] >= pair[1])
                || registered != expected_sources
        }) { return false; }
    }
    true
}

fn dependency_validation(samples: &[CrossVariableDependencySample]) -> Option<(f64, f64, f64, f64)> {
    if samples.len() < MIN_CROSS_VARIABLE_SAMPLES { return None; }
    let training_len = samples.len().saturating_mul(3) / 4;
    let validation = samples.get(training_len..)?;
    if training_len < 16 || validation.len() < 8 { return None; }
    let mean_x = samples[..training_len].iter().map(|sample| sample.source_value).sum::<f64>()
        / training_len as f64;
    let mean_y = samples[..training_len].iter().map(|sample| sample.target_value).sum::<f64>()
        / training_len as f64;
    let variance_x = samples[..training_len].iter()
        .map(|sample| (sample.source_value - mean_x).powi(2)).sum::<f64>();
    let covariance = samples[..training_len].iter()
        .map(|sample| (sample.source_value - mean_x) * (sample.target_value - mean_y))
        .sum::<f64>();
    if !mean_x.is_finite() || !mean_y.is_finite() || !variance_x.is_finite()
        || !covariance.is_finite() || variance_x <= 1e-12 {
        return None;
    }
    let slope = (covariance / variance_x).clamp(-1.0, 1.0);
    let intercept = (mean_y - slope * mean_x).clamp(-1.0, 1.0);
    if !slope.is_finite() || !intercept.is_finite() { return None; }
    let baseline_mse = validation.iter().map(|sample| {
        (sample.target_value - sample.previous_target_value).powi(2)
    }).sum::<f64>() / validation.len() as f64;
    let linked_mse = validation.iter().map(|sample| {
        (sample.target_value - (intercept + slope * sample.source_value).clamp(-1.0, 1.0)).powi(2)
    }).sum::<f64>() / validation.len() as f64;
    if !baseline_mse.is_finite() || !linked_mse.is_finite() || baseline_mse <= 1e-12 {
        return None;
    }
    Some((slope.clamp(-1.0, 1.0), intercept.clamp(-1.0, 1.0), baseline_mse, linked_mse))
}

/// Advance every dependency candidate once, using only the previous completed
/// bar as predictor input and the current completed bar as its held-out label.
fn update_cross_variable_dependencies(
    state: &mut AdaptiveRelationshipState,
    schema: &AdaptiveVariableSchema,
    current_values: &[Option<f64>],
    event_time_ms: i64,
) -> Result<(), AdaptiveMechanicsError> {
    let n = schema.variables.len();
    if current_values.len() != n || state.last_completed_values.len() != n {
        return Err(AdaptiveMechanicsError::InvalidSnapshot);
    }
    if let Some(previous_at_ms) = state.last_completed_at_ms {
        if previous_at_ms >= event_time_ms { return Err(AdaptiveMechanicsError::OutOfOrderWindow); }
        for source_index in 0..n {
            let Some(source_value) = state.last_completed_values[source_index] else { continue };
            for target_index in 0..n {
                if source_index == target_index { continue; }
                let (Some(previous_target_value), Some(target_value)) = (
                    state.last_completed_values[target_index], current_values[target_index],
                ) else { continue };
                let source_key = schema.variables[source_index].key.clone();
                let target_key = schema.variables[target_index].key.clone();
                let existing = state.cross_variable_dependencies.iter()
                    .position(|dependency| dependency.source_key == source_key
                        && dependency.target_key == target_key);
                let index = if let Some(index) = existing {
                    index
                } else {
                    if state.cross_variable_dependencies.len() >= MAX_CROSS_VARIABLE_DEPENDENCIES {
                        continue;
                    }
                    state.cross_variable_dependencies.push(CrossVariableDependencyState {
                        source_key: source_key.clone(),
                        target_key: target_key.clone(),
                        samples: Vec::new(),
                        active: false,
                        signed_influence: 0.0,
                        intercept: 0.0,
                        normalized_weight: 0.0,
                        improvement_score: 0.0,
                        baseline_validation_mse: 0.0,
                        linked_validation_mse: 0.0,
                        validation_samples: 0,
                        validation_passes: 0,
                        failed_validation_passes: 0,
                        last_validation_at_ms: None,
                    });
                    state.cross_variable_dependencies.len() - 1
                };
                let dependency = &mut state.cross_variable_dependencies[index];
                if dependency.samples.last().is_some_and(|sample| sample.event_time_ms >= event_time_ms) {
                    return Err(AdaptiveMechanicsError::OutOfOrderWindow);
                }
                dependency.samples.push(CrossVariableDependencySample {
                    source_value,
                    previous_target_value,
                    target_value,
                    event_time_ms,
                });
                if dependency.samples.len() > MAX_CROSS_VARIABLE_SAMPLES {
                    dependency.samples.remove(0);
                }
                if let Some((slope, intercept, baseline_mse, linked_mse)) =
                    dependency_validation(&dependency.samples) {
                    dependency.baseline_validation_mse = baseline_mse;
                    dependency.linked_validation_mse = linked_mse;
                    dependency.validation_samples = (dependency.samples.len()
                        - dependency.samples.len().saturating_mul(3) / 4) as u64;
                    dependency.last_validation_at_ms = Some(event_time_ms);
                    if linked_mse + 1e-12 < baseline_mse && slope.abs() > 1e-9 {
                        dependency.active = true;
                        dependency.signed_influence = slope;
                        dependency.intercept = intercept;
                        dependency.improvement_score =
                            ((baseline_mse - linked_mse) / baseline_mse).clamp(0.0, 1.0);
                        dependency.validation_passes = dependency.validation_passes.saturating_add(1);
                        dependency.failed_validation_passes = 0;
                    } else if dependency.active {
                        dependency.failed_validation_passes =
                            dependency.failed_validation_passes.saturating_add(1);
                        if dependency.failed_validation_passes >= CROSS_VARIABLE_DEACTIVATION_FAILURES {
                            dependency.active = false;
                            dependency.signed_influence = 0.0;
                            dependency.intercept = 0.0;
                            dependency.normalized_weight = 0.0;
                            dependency.improvement_score = 0.0;
                        }
                    }
                } else if dependency.active {
                    // A candidate that can no longer produce a valid held-out
                    // comparison (constant source or perfect baseline) is not
                    // supported by current evidence and counts as a failed pass.
                    dependency.failed_validation_passes =
                        dependency.failed_validation_passes.saturating_add(1);
                    dependency.last_validation_at_ms = Some(event_time_ms);
                    if dependency.failed_validation_passes >= CROSS_VARIABLE_DEACTIVATION_FAILURES {
                        dependency.active = false;
                        dependency.signed_influence = 0.0;
                        dependency.intercept = 0.0;
                        dependency.normalized_weight = 0.0;
                        dependency.improvement_score = 0.0;
                    }
                }
            }
        }
    }

    // Normalize active incoming links independently for each target variable.
    for target in &schema.variables {
        let total = state.cross_variable_dependencies.iter()
            .filter(|dependency| dependency.target_key == target.key && dependency.active)
            .map(|dependency| dependency.improvement_score).sum::<f64>();
        for dependency in state.cross_variable_dependencies.iter_mut()
            .filter(|dependency| dependency.target_key == target.key) {
            dependency.normalized_weight = if dependency.active && total > 0.0 {
                dependency.improvement_score / total
            } else { 0.0 };
        }
    }
    for entry in &mut state.variable_registry {
        entry.cross_variable_dependencies = state.cross_variable_dependencies.iter()
            .filter(|dependency| dependency.target_key == entry.key && dependency.active)
            .map(|dependency| dependency.source_key.clone())
            .collect();
        entry.cross_variable_dependencies.sort();
    }
    Ok(())
}

fn softmax(values: &[f64]) -> Vec<f64> {
    if values.is_empty() { return Vec::new(); }
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let exps = values.iter().map(|value| (value - max).exp()).collect::<Vec<_>>();
    let sum = exps.iter().sum::<f64>();
    if !sum.is_finite() || sum <= 0.0 { return vec![1.0 / values.len() as f64; values.len()]; }
    exps.into_iter().map(|value| value / sum).collect()
}


fn pairwise_uncertainty(
    relationships: &AdaptiveRelationshipState,
    left: usize,
    right: usize,
) -> f64 {
    let n = relationships.variable_keys.len();
    let index = left * n + right;
    let count = relationships.pair_counts.get(index).copied().unwrap_or(0);
    if count <= 3 {
        return 1.0;
    }
    let left_count = relationships.pair_counts.get(left * n + left).copied().unwrap_or(0);
    let right_count = relationships.pair_counts.get(right * n + right).copied().unwrap_or(0);
    if left_count <= 1 || right_count <= 1 {
        return 1.0;
    }
    let covariance = relationships.co_moment.get(index).copied().unwrap_or(0.0)
        / (count - 1) as f64;
    let left_variance = relationships.co_moment.get(left * n + left).copied().unwrap_or(0.0)
        / (left_count - 1) as f64;
    let right_variance = relationships.co_moment.get(right * n + right).copied().unwrap_or(0.0)
        / (right_count - 1) as f64;
    let denominator = (left_variance.max(0.0) * right_variance.max(0.0)).sqrt();
    if !denominator.is_finite() || denominator <= f64::EPSILON || !covariance.is_finite() {
        return 1.0;
    }
    // Fisher-z 95% confidence interval mapped back to correlation space.
    // This is statistical uncertainty, not a time or elapsed-duration threshold.
    let correlation = (covariance / denominator).clamp(-0.999_999, 0.999_999);
    let z = correlation.atanh();
    let half_width = 1.96 / ((count - 3) as f64).sqrt();
    let lower = (z - half_width).tanh();
    let upper = (z + half_width).tanh();
    (correlation - lower).abs().max((upper - correlation).abs()).clamp(0.0, 1.0)
}

fn recent_relationship_stability(
    relationships: &AdaptiveRelationshipState,
    minimum_observations: usize,
) -> (f64, u64) {
    let available = relationships.recent_relationships.len();
    let required = minimum_observations.min(MAX_RECENT_RELATIONSHIP_SNAPSHOTS);
    if available < required || required < 2 {
        return (0.0, available as u64);
    }
    let recent = &relationships.recent_relationships[available - required..];
    let n = relationships.variable_keys.len();
    let mut total_change = 0.0;
    let mut comparisons = 0_u64;
    for adjacent in recent.windows(2) {
        for left in 0..n {
            for right in (left + 1)..n {
                let index = left * n + right;
                let left_count = relationships.pair_counts[left * n + left];
                let right_count = relationships.pair_counts[right * n + right];
                let left_variance = if left_count > 1 {
                    relationships.co_moment[left * n + left] / (left_count - 1) as f64
                } else {
                    0.0
                };
                let right_variance = if right_count > 1 {
                    relationships.co_moment[right * n + right] / (right_count - 1) as f64
                } else {
                    0.0
                };
                if adjacent[0].pair_counts[index] < 2
                    || adjacent[1].pair_counts[index] < 2
                    || left_variance <= f64::EPSILON
                    || right_variance <= f64::EPSILON
                {
                    continue;
                }
                total_change += (adjacent[1].correlations[index] - adjacent[0].correlations[index]).abs() / 2.0;
                comparisons = comparisons.saturating_add(1);
            }
        }
    }
    let stability = if comparisons == 0 {
        0.0
    } else {
        (1.0 - total_change / comparisons as f64).clamp(0.0, 1.0)
    };
    (stability, available as u64)
}

pub fn compute_evidence_readiness(
    schema: &AdaptiveVariableSchema,
    relationships: &AdaptiveRelationshipState,
    snapshot: &AdaptiveWindowSnapshot,
    coverage: f64,
    config: &AdaptiveMechanicsConfig,
) -> EvidenceReadiness {
    if relationships.instrument_id != schema.instrument_id
        || relationships.venue_id != schema.venue_id
    {
        return EvidenceReadiness::default();
    }
    let correlations = relationships.correlation_matrix();
    let n = schema.variables.len();
    let current_values = ordered_values(schema, snapshot);
    // A profile may define seven possible variables while a given provider
    // supplies only a subset. Activate dimensions from actual observations or
    // prior evidence; never penalize the model for a feature the adapter has
    // never supplied.
    let active_indices = (0..n).filter(|index| {
        current_values[*index].is_some()
            || relationships.pair_counts.get(*index * n + *index).copied().unwrap_or(0) > 0
    }).collect::<Vec<_>>();
    let relationship_indices = active_indices.iter().copied().filter(|index| {
        let count = relationships.pair_counts[*index * n + *index];
        if count <= 1 {
            return false;
        }
        let variance = relationships.co_moment[*index * n + *index] / (count - 1) as f64;
        variance.is_finite() && variance > f64::EPSILON
    }).collect::<Vec<_>>();
    let mut pairwise_relationships = Vec::new();
    let mut maximum_pairwise_uncertainty: f64 = 0.0;
    for (left_offset, left) in relationship_indices.iter().enumerate() {
        for right in relationship_indices.iter().skip(left_offset + 1) {
            let index = *left * n + *right;
            let observations = relationships.pair_counts.get(index).copied().unwrap_or(0);
            let uncertainty = pairwise_uncertainty(relationships, *left, *right);
            maximum_pairwise_uncertainty = maximum_pairwise_uncertainty.max(uncertainty);
            pairwise_relationships.push(PairwiseRelationshipEvidence {
                left_variable: schema.variables[*left].key.clone(),
                right_variable: schema.variables[*right].key.clone(),
                observations,
                correlation: correlations.get(*left).and_then(|row| row.get(*right)).copied().unwrap_or(0.0),
                uncertainty,
            });
        }
    }
    let univariate_mode = relationship_indices.len() == 1;
    if pairwise_relationships.is_empty() {
        maximum_pairwise_uncertainty = if univariate_mode { 0.0 } else { 1.0 };
    }
    let (relationship_stability, stability_observations) = if univariate_mode {
        // A single varying coordinate has no pairwise relationship matrix.
        // Its readiness is based on independent feature windows and freshness.
        (1.0, relationships.recent_relationships.len() as u64)
    } else {
        recent_relationship_stability(relationships, config.minimum_stability_observations)
    };
    let data_fresh = snapshot.spread_age_ms
        .is_some_and(|age| age <= config.maximum_spread_age_ms)
        && snapshot.variables.iter()
            .filter(|item| item.value.is_some() && item.quality > 0.0)
            .all(|item| snapshot.event_time_cutoff_ms.saturating_sub(item.event_time_ms)
                <= config.maximum_spread_age_ms);
    let insufficient_pair_observations = match relationship_indices.as_slice() {
        [] => true,
        [index] => relationships.pair_counts[*index * n + *index]
            < config.minimum_independent_observations,
        _ => pairwise_relationships.is_empty()
            || pairwise_relationships.iter()
                .any(|pair| pair.observations < config.minimum_independent_observations),
    };
    let mut reasons = Vec::new();
    if relationships.observations < config.minimum_independent_observations
        || insufficient_pair_observations
    {
        reasons.push(EvidenceReadinessReason::InsufficientObservations);
    }
    if maximum_pairwise_uncertainty > config.maximum_relationship_uncertainty {
        reasons.push(EvidenceReadinessReason::RelationshipUncertaintyTooHigh);
    }
    if stability_observations < config.minimum_stability_observations as u64
        || relationship_stability < config.minimum_relationship_stability
    {
        reasons.push(EvidenceReadinessReason::UnstableRelationship);
    }
    if coverage < config.minimum_coverage {
        reasons.push(EvidenceReadinessReason::InsufficientFeatureCoverage);
    }
    if !data_fresh {
        reasons.push(EvidenceReadinessReason::StaleData);
    }
    EvidenceReadiness {
        independent_observations: relationships.observations,
        pairwise_relationships,
        maximum_pairwise_uncertainty,
        relationship_stability,
        stability_observations,
        feature_coverage: coverage,
        univariate_mode,
        data_fresh,
        ready: reasons.is_empty(),
        reasons,
    }
}

fn estimate_adaptive_temporal(
    schema: &AdaptiveVariableSchema, relationships: &AdaptiveRelationshipState,
    snapshot: &AdaptiveWindowSnapshot, coverage: f64, score: f64, config: &AdaptiveMechanicsConfig,
) -> AdaptiveTemporalEstimate {
    let correlations = relationships.correlation_matrix();
    let n = schema.variables.len();
    let mut total = 0.0;
    let mut pairs = 0_u64;
    for (i, row) in correlations.iter().enumerate() {
        for (j, correlation) in row.iter().enumerate().skip(i + 1) {
            let index = i * n + j;
            if relationships.pair_counts.get(index).copied().unwrap_or(0) >= 2 {
                total += correlation.abs();
                pairs += 1;
            }
        }
    }
    let stability = if pairs == 0 { 0.5 } else { (total / pairs as f64).clamp(0.0, 1.0) };
    let freshness = snapshot.spread_age_ms.map(|age|
        (1.0 - age.max(0) as f64 / config.maximum_spread_age_ms as f64).clamp(0.0, 1.0)
    ).unwrap_or(0.0);
    let sample_maturity = (relationships.observations as f64 /
        (relationships.observations as f64 + 2.0)).clamp(0.0, 1.0);
    let maturity = (coverage * sample_maturity * (0.5 + 0.5 * stability)).clamp(0.0, 1.0);
    let confidence = (coverage * freshness * sample_maturity * (0.5 + 0.5 * stability)).clamp(0.0, 1.0);
    let uncertainty = 1.0 - confidence;
    let decay = (1.0 - stability) * (1.0 - score.abs().clamp(0.0, 1.0));
    let calibration = &relationships.temporal_calibration;
    // Older v1 checkpoints accumulated maturity time for every completed edge.
    // Preserve that evidence when migrating, while new checkpoints count only
    // edges that actually reached maturity.
    let maturity_samples = if calibration.maturity_timing_observations == 0
        && calibration.mean_maturity_windows > 0.0
    {
        calibration.completed_edges
    } else {
        calibration.maturity_timing_observations
    };
    let maturity_calibration_confidence = maturity_samples as f64
        / (maturity_samples as f64 + 2.0);
    let learned_maturity = if maturity_samples > 0 {
        maturity * (1.0 - maturity_calibration_confidence)
            + (1.0 / (calibration.mean_maturity_windows + 1.0)).clamp(0.0, 1.0)
                * maturity_calibration_confidence
    } else { maturity };
    let learning_base = 2 + (uncertainty * 8.0).ceil() as u64;
    let learning = if maturity_samples > 0 {
        ((learning_base as f64 * (1.0 - maturity_calibration_confidence))
            + (calibration.mean_maturity_windows.max(1.0) * maturity_calibration_confidence))
            .round().max(1.0) as u64
    } else { learning_base };
    let lifetime_calibration_confidence = calibration.completed_edges as f64
        / (calibration.completed_edges as f64 + 2.0);
    let observation = 1 + ((1.0 - stability) * 6.0).ceil() as u64;
    let timing_samples = calibration.timely_decisions
        .saturating_add(calibration.late_decisions)
        .saturating_add(calibration.unpromoted_expired_edges);
    let late_pressure = if timing_samples == 0 { 0.0 } else {
        calibration.late_decisions.saturating_add(calibration.unpromoted_expired_edges) as f64
            / timing_samples as f64
    };
    let decision_base = 1.0 + uncertainty * 4.0;
    let decision = (decision_base * (1.0 - 0.5 * late_pressure)).round().max(1.0) as u64;
    let validity_base = if score.abs() >= config.signal_threshold {
        1 + (stability * learned_maturity * 8.0).ceil() as u64
    } else { 0 };
    let validity = if calibration.completed_edges > 0 && validity_base > 0 {
        ((validity_base as f64 * (1.0 - lifetime_calibration_confidence))
            + (calibration.mean_lifetime_windows.max(1.0) * lifetime_calibration_confidence))
            .round().max(1.0) as u64
    } else { validity_base };
    let eligible = relationships.observations >= 2 && coverage >= config.minimum_coverage
        && freshness > 0.0 && confidence >= 0.35 && score.abs() >= config.signal_threshold;
    let lifecycle = if coverage < config.minimum_coverage { "INVALIDATED" }
        else if freshness <= 0.0 { "DATA_UNAVAILABLE" }
        else if relationships.observations == 0 { "DETECTED" }
        else if relationships.observations < 2 { "DEVELOPING" }
        else if eligible { "DECISION_ELIGIBLE" }
        else if maturity >= 0.55 { "VALIDATED" } else { "MATURING" };
    let dominant = if observation <= 2 && confidence >= 0.65 { "short" }
        else if learning >= 7 || uncertainty >= 0.65 { "long" } else { "developing" };
    let scales = vec![
        AdaptiveTemporalScale { name: "short".into(), learning_horizon_windows: learning.clamp(1, 3),
            observation_horizon_windows: observation.clamp(1, 2), decision_horizon_windows: decision.clamp(1, 2),
            edge_validity_horizon_windows: validity.min(3) },
        AdaptiveTemporalScale { name: "developing".into(), learning_horizon_windows: learning,
            observation_horizon_windows: observation, decision_horizon_windows: decision,
            edge_validity_horizon_windows: validity },
        AdaptiveTemporalScale { name: "long".into(), learning_horizon_windows: learning.saturating_mul(2),
            observation_horizon_windows: observation.saturating_mul(2), decision_horizon_windows: decision.saturating_mul(2),
            edge_validity_horizon_windows: validity.saturating_mul(2) },
    ];
    AdaptiveTemporalEstimate { learning_horizon_windows: learning, observation_horizon_windows: observation,
        decision_horizon_windows: decision, edge_validity_horizon_windows: validity, temporal_confidence: confidence,
        temporal_uncertainty: uncertainty, relationship_stability: stability, opportunity_maturity: maturity,
        edge_decay_pressure: decay, lifecycle_status: lifecycle.into(), dominant_scale: dominant.into(),
        decision_eligible: eligible, scales }
}

/// Evaluate the current completed window using a market-sized NxN attention
/// matrix and relationships learned only from earlier completed windows.
pub fn evaluate_adaptive_snapshot(
    schema: &AdaptiveVariableSchema,
    relationships: &AdaptiveRelationshipState,
    snapshot: &AdaptiveWindowSnapshot,
    config: &AdaptiveMechanicsConfig,
) -> Result<AdaptiveMechanicsDecision, AdaptiveMechanicsError> {
    validate_snapshot(schema, snapshot)?;
    if relationships.instrument_id != schema.instrument_id
        || relationships.venue_id != schema.venue_id
        || relationships.schema_fingerprint != schema.schema_fingerprint
        || relationships.variable_keys != schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>()
        || relationships.last_completed_at_ms.is_some_and(|previous| previous >= snapshot.event_time_cutoff_ms)
        || !config.minimum_coverage.is_finite()
        || !(0.0..=1.0).contains(&config.minimum_coverage)
        || !config.signal_threshold.is_finite()
        || config.signal_threshold <= 0.0
        || !config.maximum_spread_bps.is_finite()
        || config.maximum_spread_bps <= 0.0
        || config.maximum_spread_age_ms <= 0
        || !config.relationship_strength.is_finite()
        || config.relationship_strength.abs() > 1.0
        || !config.relationship_learning_rate.is_finite()
        || !(0.0..=1.0).contains(&config.relationship_learning_rate)
        || !config.learned_weight.is_finite()
        || !config.live_weight.is_finite()
        || config.learned_weight < 0.0
        || config.live_weight < 0.0
        || (config.learned_weight + config.live_weight - 1.0).abs() > 1e-9
        || !config.maximum_relationship_uncertainty.is_finite()
        || !(0.0..=1.0).contains(&config.maximum_relationship_uncertainty)
        || !config.minimum_relationship_stability.is_finite()
        || !(0.0..=1.0).contains(&config.minimum_relationship_stability)
        || config.minimum_independent_observations == 0
        || !(2..=MAX_RECENT_RELATIONSHIP_SNAPSHOTS).contains(&config.minimum_stability_observations)
    {
        return Err(AdaptiveMechanicsError::InvalidSnapshot);
    }
    let live_values = ordered_values(schema, snapshot);
    let n = live_values.len();
    let active_indices = (0..n).filter(|index| {
        live_values[*index].is_some()
            || relationships.pair_counts.get(*index * n + *index).copied().unwrap_or(0) > 0
    }).collect::<Vec<_>>();
    let available = active_indices.iter().filter(|index| live_values[**index].is_some()).count();
    // Coverage is measured over the provider's observed feature universe,
    // not over theoretical profile coordinates that this adapter has never
    // supplied. Missing previously-active features still reduce coverage.
    let coverage = if active_indices.is_empty() { 0.0 } else {
        available as f64 / active_indices.len() as f64
    };
    let values = live_values.iter().enumerate().map(|(index, live)| {
        live.map(|current| {
            let diagonal = index * n + index;
            let learned_mean = if relationships.pair_counts[diagonal] > 0 {
                relationships.pair_means_left[diagonal]
            } else {
                current
            };
            (config.learned_weight * learned_mean + config.live_weight * current).clamp(-1.0, 1.0)
        })
    }).collect::<Vec<_>>();
    // Persist the two weighted input components without changing the combined
    // values consumed by attention or any downstream decision threshold.
    let learned_weighted_features = live_values.iter().enumerate().map(|(index, live)| {
        live.map(|current| {
            let diagonal = index * n + index;
            let learned_mean = if relationships.pair_counts[diagonal] > 0 {
                relationships.pair_means_left[diagonal]
            } else { current };
            config.learned_weight * learned_mean
        })
    }).collect::<Vec<_>>();
    let live_weighted_features = live_values.iter().map(|live| {
        live.map(|current| config.live_weight * current)
    }).collect::<Vec<_>>();
    let learned = relationships.correlation_matrix();
    let mut attention = vec![vec![0.0; n]; n];
    let mut attended = vec![0.0; n];
    for i in 0..n {
        let Some(row_value) = values[i] else { continue };
        let active = (0..n).filter(|j| values[*j].is_some()).collect::<Vec<_>>();
        let logits = active.iter().map(|j| {
            row_value * values[*j].unwrap()
                + config.relationship_strength * config.relationship_learning_rate * learned[i][*j]
        }).collect::<Vec<_>>();
        let weights = softmax(&logits);
        for (offset, j) in active.iter().enumerate() {
            attention[i][*j] = weights[offset];
            // Each coordinate sends a signed message to every other available
            // coordinate. Positive learned relationships reinforce the message;
            // negative relationships attenuate it. The NxN attention matrix
            // controls how much of that relationship-adjusted message is received.
            let relationship = learned[i][*j].clamp(-1.0, 1.0);
            let coupling = (1.0 + config.relationship_strength * relationship)
                .clamp(0.0, 2.0);
            attended[i] += weights[offset] * values[*j].unwrap() * coupling;
        }
        attended[i] += row_value;
    }
    let mut cross_variable_contributions = vec![0.0; n];
    let mut active_cross_variable_dependencies = Vec::new();
    if !cross_variable_state_valid(relationships, schema) {
        return Err(AdaptiveMechanicsError::InvalidSnapshot);
    }
    if relationships.last_completed_at_ms.is_some_and(|previous_at| previous_at < snapshot.event_time_cutoff_ms) {
        for dependency in relationships.cross_variable_dependencies.iter().filter(|dependency| dependency.active) {
            let source_index = schema.variables.iter().position(|variable| variable.key == dependency.source_key)
                .ok_or(AdaptiveMechanicsError::InvalidSnapshot)?;
            let target_index = schema.variables.iter().position(|variable| variable.key == dependency.target_key)
                .ok_or(AdaptiveMechanicsError::InvalidSnapshot)?;
            if values[target_index].is_some() {
                if let (Some(previous_source_value), Some(previous_target_value)) = (
                    relationships.last_completed_values[source_index],
                    relationships.last_completed_values[target_index],
                ) {
                    let predicted_target = dependency.intercept
                        + dependency.signed_influence * previous_source_value;
                    let contribution = (predicted_target - previous_target_value) * dependency.normalized_weight;
                    if !contribution.is_finite() {
                        return Err(AdaptiveMechanicsError::InvalidSnapshot);
                    }
                    attended[target_index] = (attended[target_index] + contribution).clamp(-3.0, 3.0);
                    cross_variable_contributions[target_index] += contribution;
                    active_cross_variable_dependencies.push(format!(
                        "{}->{}", dependency.source_key, dependency.target_key,
                    ));
                }
            }
        }
    }
    let directional_weights_valid = relationships.directional_weights.len() == n
        && relationships.directional_weight_observations.len() == n
        && relationships.directional_weights.iter().all(|weight| weight.is_finite() && weight.abs() <= 1.0)
        && registry_matches_schema(&relationships.variable_registry, schema)
        && relationships.variable_registry.iter().zip(&relationships.directional_weights)
            .all(|(entry, coefficient)| (entry.signed_influence - coefficient).abs() <= 1e-12);
    if !directional_weights_valid {
        return Err(AdaptiveMechanicsError::InvalidSnapshot);
    }
    let directional_contributions = schema.variables.iter().enumerate().map(|(i, definition)| {
        let quality = snapshot.variables.iter().find(|item| item.key == definition.key)
            .map(|item| item.quality).unwrap_or(0.0);
        // Keep the research prior active until this feature has enough matured
        // forward-return labels to justify learned directional influence.
        let learned_weight_ready = relationships.directional_weight_observations[i]
            >= config.minimum_independent_observations;
        let weight = if learned_weight_ready {
            relationships.directional_weights[i]
        } else {
            definition.prior_directional_weight
        };
        attended[i] * weight * relationships.variable_registry[i].normalized_weight * quality
    }).collect::<Vec<_>>();
    let score = directional_contributions.iter().sum::<f64>().clamp(-1.0, 1.0);
    let spread_ok = snapshot.spread_bps.is_some_and(|value| value <= config.maximum_spread_bps)
        && snapshot.spread_age_ms.is_some_and(|age| age <= config.maximum_spread_age_ms);
    // Both live Mechanics and provider-backed backtests call this pure function
    // before the current completed window is learned, preserving causal parity.
    let evidence_readiness = compute_evidence_readiness(schema, relationships, snapshot, coverage, config);
    // Temporal calibration remains a separate descriptive horizon estimate.
    let temporal = estimate_adaptive_temporal(schema, relationships, snapshot, coverage, score, config);
    // Backward-compatible output alias; the gate is now the complete evidence result.
    let warmup_complete = evidence_readiness.ready;
    let (action, reason) = if n == 0 {
        ("neutral", "insufficient provider-supported variable coverage")
    } else if !evidence_readiness.ready {
        ("neutral", "adaptive evidence readiness criteria are not met")
    } else if coverage < config.minimum_coverage {
        ("neutral", "insufficient provider-supported variable coverage")
    } else if !spread_ok {
        ("neutral", "spread is missing, stale, or outside the configured limit")
    } else if !temporal.decision_eligible {
        ("neutral", "adaptive temporal evidence is not sufficiently mature")
    } else if score >= config.signal_threshold {
        ("buy", "adaptive vector score exceeds the positive decision threshold")
    } else if score <= -config.signal_threshold {
        ("sell", "adaptive vector score exceeds the negative decision threshold")
    } else {
        ("neutral", "adaptive vector score is inside the neutral band")
    };
    let availability = live_values.iter().map(Option::is_some).collect();
    Ok(AdaptiveMechanicsDecision {
        instrument_id: snapshot.instrument_id.clone(),
        venue_id: snapshot.venue_id.clone(),
        schema_fingerprint: schema.schema_fingerprint.clone(),
        feature_names: schema.variables.iter().map(|item| item.key.clone()).collect(),
        feature_values: live_values,
        availability,
        coverage,
        attention,
        learned_relationships: learned,
        attended_features: attended,
        directional_contributions,
        cross_variable_contributions,
        active_cross_variable_dependencies,
        directional_weights: relationships.directional_weights.clone(),
        directional_weight_observations: relationships.directional_weight_observations.clone(),
        directional_outcomes_matured: relationships.directional_outcomes_matured,
        learned_weighted_features,
        live_weighted_features,
        score,
        action: action.to_owned(),
        reason: reason.to_owned(),
        warmup_complete,
        evidence_readiness,
        temporal,
    })
}

/// A point-in-time feature vector. It may train bounded pairwise relationship
/// statistics, but cannot advance completed-window chronology or mature outcomes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveTickSnapshot {
    pub instrument_id: String,
    pub venue_id: String,
    pub event_time_ms: i64,
    pub variables: Vec<AdaptiveVariableObservation>,
    pub spread_bps: Option<f64>,
    pub spread_age_ms: Option<i64>,
}

/// Evaluate a live tick against the instrument's current learned relationships.
/// Relationship training is a separate explicit call to observe_tick(), preventing
/// the decision from learning from its own input.
pub fn evaluate_adaptive_tick_snapshot(
    schema: &AdaptiveVariableSchema,
    relationships: &AdaptiveRelationshipState,
    tick: &AdaptiveTickSnapshot,
    config: &AdaptiveMechanicsConfig,
) -> Result<AdaptiveMechanicsDecision, AdaptiveMechanicsError> {
    if tick.event_time_ms <= ADAPTIVE_WINDOW_DURATION_MS
        || tick.instrument_id != schema.instrument_id
        || tick.venue_id != schema.venue_id
        || relationships.last_window_end_ms.is_some_and(|last| tick.event_time_ms <= last)
        || tick.variables.iter().any(|item| {
            item.event_time_ms <= 0
                || item.event_time_ms > tick.event_time_ms
                || item.available_at_ms > tick.event_time_ms
        })
    {
        return Err(AdaptiveMechanicsError::InvalidSnapshot);
    }
    let decision_view = AdaptiveWindowSnapshot {
        instrument_id: tick.instrument_id.clone(),
        venue_id: tick.venue_id.clone(),
        // This is a synthetic decision-only boundary, not a learning window.
        window_start_ms: tick.event_time_ms - ADAPTIVE_WINDOW_DURATION_MS,
        event_time_cutoff_ms: tick.event_time_ms,
        variables: tick.variables.clone(),
        spread_bps: tick.spread_bps,
        spread_age_ms: tick.spread_age_ms,
    };
    evaluate_adaptive_snapshot(schema, relationships, &decision_view, config)
}

/// Compatibility wrapper for callers that already hold a market snapshot.
/// New ingestion code should construct AdaptiveTickSnapshot explicitly.
pub fn evaluate_adaptive_tick(
    schema: &AdaptiveVariableSchema,
    relationships: &AdaptiveRelationshipState,
    tick: &AdaptiveWindowSnapshot,
    config: &AdaptiveMechanicsConfig,
) -> Result<AdaptiveMechanicsDecision, AdaptiveMechanicsError> {
    evaluate_adaptive_tick_snapshot(
        schema,
        relationships,
        &AdaptiveTickSnapshot {
            instrument_id: tick.instrument_id.clone(),
            venue_id: tick.venue_id.clone(),
            event_time_ms: tick.event_time_cutoff_ms,
            variables: tick.variables.clone(),
            spread_bps: tick.spread_bps,
            spread_age_ms: tick.spread_age_ms,
        },
        config,
    )
}

#[cfg(test)]
mod tick_relationship_training_tests {
    use super::*;
    fn schema() -> AdaptiveVariableSchema {
        let metadata=InstrumentFeatureMetadata { instrument_id:"i1".into(), venue_id:"v1".into(), market_type:"fx".into(), supported_variable_keys:vec!["a".into(),"b".into()] };
        let caps=vec![ProviderVariableCapability{key:"a".into(),label:"A".into(),source:"p".into(),prior_directional_weight:0.1,enabled:true},ProviderVariableCapability{key:"b".into(),label:"B".into(),source:"p".into(),prior_directional_weight:0.1,enabled:true}];
        discover_adaptive_schema(&metadata,&caps).unwrap()
    }
    fn tick(ts:i64,a:f64,b:f64)->AdaptiveTickSnapshot {
        AdaptiveTickSnapshot{instrument_id:"i1".into(),venue_id:"v1".into(),event_time_ms:ts,
            variables:vec![("a",a),("b",b)].into_iter().map(|(key,value)|AdaptiveVariableObservation{
                key:key.into(),value:Some(value),quality:1.0,source:"p".into(),event_time_ms:ts,available_at_ms:ts}).collect(),
            spread_bps:Some(1.0),spread_age_ms:Some(0)}
    }
    #[test] fn ticks_train_pairwise_correlations_but_not_window_lifecycle() {
        let s=schema(); let mut l=AdaptiveRelationshipState::new(&s).unwrap();
        for i in 0..12 { let v=-0.8+i as f64*0.14; assert!(l.observe_tick(&s,&tick(1_800_000_000_000+i*1_000,v,v)).unwrap()); }
        assert_eq!(l.observations,12); assert_eq!(l.pair_counts[1],12);
        assert!(l.correlation_matrix()[0][1]>0.99); assert_eq!(l.last_window_end_ms,None); assert!(l.recent_relationships.is_empty());
    }
    #[test] fn tick_sampling_is_causal_ordered_instrument_scoped_and_checkpointed() {
        let s=schema(); let mut l=AdaptiveRelationshipState::new(&s).unwrap(); let t=1_800_000_000_000;
        assert!(l.observe_tick(&s,&tick(t,0.2,0.3)).unwrap());
        assert!(!l.observe_tick(&s,&tick(t+500,0.4,0.5)).unwrap()); assert_eq!(l.pair_counts[1],1);
        assert_eq!(l.observe_tick(&s,&tick(t,0.4,0.5)),Err(AdaptiveMechanicsError::InvalidSnapshot));
        let mut bad=tick(t+1_000,0.4,0.5); bad.venue_id="other".into();
        assert_eq!(l.observe_tick(&s,&bad),Err(AdaptiveMechanicsError::InvalidSnapshot));
        let restored=AdaptiveRelationshipState::restore_checkpoint(&s,&l.serialize_checkpoint().unwrap()).unwrap();
        assert_eq!(restored.last_tick_observation_at_ms,Some(t)); assert_eq!(restored.pair_counts,l.pair_counts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (AdaptiveVariableSchema, AdaptiveWindowSnapshot) {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "EURUSD".into(),
            venue_id: "provider-a".into(),
            market_type: "forex".into(),
            supported_variable_keys: vec!["order_flow".into(), "rate_spread".into(), "session_momentum".into()],
        };
        let capabilities = vec![
            ProviderVariableCapability { key: "order_flow".into(), label: "Order flow".into(), source: "ticks".into(), prior_directional_weight: 0.5, enabled: true },
            ProviderVariableCapability { key: "rate_spread".into(), label: "Rate spread".into(), source: "macro".into(), prior_directional_weight: 0.2, enabled: true },
            ProviderVariableCapability { key: "session_momentum".into(), label: "Session momentum".into(), source: "bars".into(), prior_directional_weight: 0.3, enabled: true },
            ProviderVariableCapability { key: "options_greeks".into(), label: "Greeks".into(), source: "options-chain".into(), prior_directional_weight: 0.1, enabled: true },
        ];
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        let snapshot = AdaptiveWindowSnapshot {
            instrument_id: "EURUSD".into(), venue_id: "provider-a".into(), window_start_ms: 1, event_time_cutoff_ms: 300_001,
            variables: vec![
                AdaptiveVariableObservation { key: "order_flow".into(), value: Some(0.8), quality: 1.0, source: "ticks".into(), event_time_ms: 290_000, available_at_ms: 295_000 },
                AdaptiveVariableObservation { key: "rate_spread".into(), value: Some(0.3), quality: 0.8, source: "macro".into(), event_time_ms: 280_000, available_at_ms: 285_000 },
                AdaptiveVariableObservation { key: "session_momentum".into(), value: None, quality: 0.0, source: "bars".into(), event_time_ms: 290_000, available_at_ms: 295_000 },
            ],
            spread_bps: Some(1.2), spread_age_ms: Some(100),
        };
        (schema, snapshot)
    }

    fn readiness_window(schema: &AdaptiveVariableSchema, index: usize) -> AdaptiveWindowSnapshot {
        let start = 1 + index as i64 * ADAPTIVE_WINDOW_DURATION_MS;
        let cutoff = start + ADAPTIVE_WINDOW_DURATION_MS;
        let phase = index as f64;
        let base = (phase * 0.37).sin();
        let independent = (phase * 0.17).cos();
        let values = [
            ("order_flow", base),
            ("rate_spread", base * 0.7 + independent * 0.05),
            ("session_momentum", base * 0.4 + independent * 0.08),
        ];
        AdaptiveWindowSnapshot {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            window_start_ms: start,
            event_time_cutoff_ms: cutoff,
            variables: schema.variables.iter().map(|definition| {
                let value = values.iter().find(|(key, _)| *key == definition.key.as_str())
                    .map(|(_, value)| *value).unwrap_or(0.0);
                AdaptiveVariableObservation {
                    key: definition.key.clone(),
                    value: Some(value),
                    quality: 1.0,
                    source: definition.source.clone(),
                    event_time_ms: cutoff - 1_000,
                    available_at_ms: cutoff - 500,
                }
            }).collect(),
            spread_bps: Some(1.0),
            spread_age_ms: Some(100),
        }
    }

    fn readiness_learner(
        schema: &AdaptiveVariableSchema,
        count: usize,
    ) -> AdaptiveRelationshipState {
        let mut learner = AdaptiveRelationshipState::new(schema).unwrap();
        for index in 0..count {
            learner.observe_window(schema, &readiness_window(schema, index)).unwrap();
        }
        learner
    }

    #[test]
    fn tick_evaluation_is_read_only_and_does_not_count_ticks_as_learning_windows() {
        let (schema, mut tick) = fixture();
        let learner = readiness_learner(&schema, 12);
        let before = learner.clone();
        tick.event_time_cutoff_ms = learner.last_window_end_ms.unwrap_or(tick.event_time_cutoff_ms).saturating_add(1);
        tick.window_start_ms = tick.event_time_cutoff_ms - 250;
        let decision = evaluate_adaptive_tick(&schema, &learner, &tick,
            &AdaptiveMechanicsConfig::default()).unwrap();
        assert_eq!(decision.instrument_id, schema.instrument_id);
        assert_eq!(learner, before);
        let repeated = evaluate_adaptive_tick(&schema, &learner, &tick,
            &AdaptiveMechanicsConfig::default()).unwrap();
        assert_eq!(decision, repeated);
        assert_eq!(learner.observations, before.observations);
    }

    #[test]
    fn point_in_time_tick_snapshot_has_no_learning_window_contract() {
        let (schema, mut window) = fixture();
        let learner = readiness_learner(&schema, 12);
        let before = learner.clone();
        let tick = AdaptiveTickSnapshot {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            event_time_ms: learner.last_window_end_ms.unwrap_or(window.event_time_cutoff_ms).saturating_add(1),
            variables: window.variables.clone(),
            spread_bps: window.spread_bps,
            spread_age_ms: window.spread_age_ms,
        };
        window.window_start_ms = 1;
        let first = evaluate_adaptive_tick_snapshot(
            &schema, &learner, &tick, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        let second = evaluate_adaptive_tick_snapshot(
            &schema, &learner, &tick, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        assert_eq!(first, second);
        assert_eq!(learner, before);
    }

    #[test]
    fn point_in_time_tick_rejects_evidence_at_or_before_checkpoint() {
        let (schema, window) = fixture();
        let learner = readiness_learner(&schema, 12);
        let tick = AdaptiveTickSnapshot {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            event_time_ms: learner.last_window_end_ms.unwrap(),
            variables: window.variables.clone(),
            spread_bps: window.spread_bps,
            spread_age_ms: window.spread_age_ms,
        };
        assert!(evaluate_adaptive_tick_snapshot(
            &schema, &learner, &tick, &AdaptiveMechanicsConfig::default(),
        ).is_err());
    }

    #[test]
    fn point_in_time_tick_rejects_future_or_mismatched_observations() {
        let (schema, window) = fixture();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let mut tick = AdaptiveTickSnapshot {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            event_time_ms: learner.last_window_end_ms.unwrap_or(window.event_time_cutoff_ms).saturating_add(1),
            variables: window.variables.clone(),
            spread_bps: window.spread_bps,
            spread_age_ms: window.spread_age_ms,
        };
        tick.variables[0].available_at_ms = tick.event_time_ms + 1;
        assert!(evaluate_adaptive_tick_snapshot(
            &schema, &learner, &tick, &AdaptiveMechanicsConfig::default(),
        ).is_err());
        tick.variables[0].available_at_ms = tick.event_time_ms;
        tick.instrument_id = "another-instrument".into();
        assert!(evaluate_adaptive_tick_snapshot(
            &schema, &learner, &tick, &AdaptiveMechanicsConfig::default(),
        ).is_err());
    }

    #[test]
    fn tick_evaluation_rejects_invalid_tick_evidence() {
        let (schema, mut tick) = fixture();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        tick.event_time_cutoff_ms = 1;
        assert!(evaluate_adaptive_tick(&schema, &learner, &tick,
            &AdaptiveMechanicsConfig::default()).is_err());
    }

    #[test]
    fn timing_calibration_uses_only_matured_directional_outcomes_and_chronological_passes() {
        let (schema, _) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.directional_outcome_evidence = vec![
            DirectionalOutcomeEvidence { decision_id:"d1".into(), edge_id:"e1".into(),
                decision_ts_ms:1, available_at_ms:2, direction:1,
                gross_directional_move_bps:4.0, transaction_cost_bps:1.0 },
            DirectionalOutcomeEvidence { decision_id:"d2".into(), edge_id:"e1".into(),
                decision_ts_ms:3, available_at_ms:4, direction:1,
                gross_directional_move_bps:6.0, transaction_cost_bps:1.0 },
            DirectionalOutcomeEvidence { decision_id:"d3".into(), edge_id:"e1".into(),
                decision_ts_ms:5, available_at_ms:6, direction:1,
                gross_directional_move_bps:5.0, transaction_cost_bps:1.0 },
        ];
        let first = learner.timing_calibration_for_direction(1).unwrap();
        assert_eq!(first.expected_move_bps, 5.0);
        assert_eq!(first.validation_pass_id, 0);
        assert_eq!(first.independent_samples, 3);
        assert!(learner.timing_calibration_for_direction(-1).is_none());

        for index in 4..11 {
            learner.directional_outcome_evidence.push(DirectionalOutcomeEvidence {
                decision_id:format!("d{index}"), edge_id:"e1".into(),
                decision_ts_ms:index as i64 * 2, available_at_ms:index as i64 * 2 + 1,
                direction:1, gross_directional_move_bps:5.0, transaction_cost_bps:1.0,
            });
        }
        assert_eq!(learner.timing_calibration_for_direction(1).unwrap().validation_pass_id, 1);
        for index in 11..21 {
            learner.directional_outcome_evidence.push(DirectionalOutcomeEvidence {
                decision_id:format!("d{index}"), edge_id:"e1".into(),
                decision_ts_ms:index as i64 * 2, available_at_ms:index as i64 * 2 + 1,
                direction:1, gross_directional_move_bps:5.0, transaction_cost_bps:1.0,
            });
        }
        assert_eq!(learner.timing_calibration_for_direction(1).unwrap().validation_pass_id, 2);
    }

    #[test]
    fn capability_keys_are_normalized_and_case_collisions_are_rejected() {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "normalized-keys".into(),
            venue_id: "adapter".into(),
            market_type: "forex".into(),
            supported_variable_keys: vec![" Order_Flow ".into(), "RATE_SPREAD".into()],
        };
        let capabilities = vec![
            ProviderVariableCapability {
                key: " order_flow ".into(), label: " Order Flow ".into(),
                source: " ticks ".into(), prior_directional_weight: 0.4, enabled: true,
            },
            ProviderVariableCapability {
                key: "rate_spread".into(), label: "Rate Spread".into(),
                source: "macro".into(), prior_directional_weight: -0.2, enabled: true,
            },
        ];
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        assert_eq!(schema.variables.iter().map(|item| item.key.as_str()).collect::<Vec<_>>(),
            vec!["order_flow", "rate_spread"]);
        assert_eq!(schema.variables[0].label, "Order Flow");
        assert_eq!(schema.variables[0].source, "ticks");

        let mut duplicate = capabilities;
        duplicate.push(ProviderVariableCapability {
            key: "ORDER_FLOW".into(), label: "Duplicate".into(),
            source: "other".into(), prior_directional_weight: 0.1, enabled: true,
        });
        assert!(matches!(
            discover_adaptive_schema(&metadata, &duplicate),
            Err(AdaptiveMechanicsError::InvalidCapability(_))
        ));
    }

    #[test]
    fn evidence_readiness_becomes_ready_from_stable_independent_relationship_evidence() {
        let (schema, _) = fixture();
        let learner = readiness_learner(&schema, 24);
        let snapshot = readiness_window(&schema, 24);
        let readiness = compute_evidence_readiness(
            &schema, &learner, &snapshot, 1.0, &AdaptiveMechanicsConfig::default(),
        );
        assert!(readiness.ready, "unexpected readiness reasons: {:?}", readiness.reasons);
        assert!(readiness.independent_observations >= 8);
        assert_eq!(readiness.pairwise_relationships.len(), 3);
        assert!(readiness.maximum_pairwise_uncertainty <= 0.5);
        assert!(readiness.relationship_stability >= 0.7);
        assert!(readiness.data_fresh);
    }

    #[test]
    fn one_varying_provider_feature_can_reach_univariate_evidence_readiness() {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "alpaca-single-feature".into(),
            venue_id: "alpaca".into(),
            market_type: "stocks".into(),
            supported_variable_keys: vec!["realized_volatility".into()],
        };
        let capabilities = vec![ProviderVariableCapability {
            key: "realized_volatility".into(),
            label: "Realized volatility".into(),
            source: "alpaca:bars:close_returns".into(),
            prior_directional_weight: 0.0,
            enabled: true,
        }];
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let make_window = |index: usize| {
            let start = 1 + index as i64 * ADAPTIVE_WINDOW_DURATION_MS;
            let cutoff = start + ADAPTIVE_WINDOW_DURATION_MS;
            AdaptiveWindowSnapshot {
                instrument_id: metadata.instrument_id.clone(),
                venue_id: metadata.venue_id.clone(),
                window_start_ms: start,
                event_time_cutoff_ms: cutoff,
                variables: vec![AdaptiveVariableObservation {
                    key: "realized_volatility".into(),
                    value: Some((index as f64 * 0.19).sin().abs()),
                    quality: 1.0,
                    source: "alpaca:bars:close_returns".into(),
                    event_time_ms: cutoff - 1_000,
                    available_at_ms: cutoff - 1_000,
                }],
                spread_bps: Some(2.0),
                spread_age_ms: Some(0),
            }
        };
        for index in 0..24 {
            learner.observe_window(&schema, &make_window(index)).unwrap();
        }
        let current = make_window(24);
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &current, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        assert!(decision.evidence_readiness.ready, "{:?}", decision.evidence_readiness.reasons);
        assert!(decision.evidence_readiness.univariate_mode);
        assert!(decision.evidence_readiness.pairwise_relationships.is_empty());
    }

    #[test]
    fn inactive_profile_coordinates_do_not_block_observed_provider_feature_readiness() {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "instrument-seven".into(),
            venue_id: "provider-adapter".into(),
            market_type: "derivatives".into(),
            supported_variable_keys: (0..7).map(|i| format!("feature_{i}")).collect(),
        };
        let capabilities = (0..7).map(|i| ProviderVariableCapability {
            key: format!("feature_{i}"), label: format!("Feature {i}"),
            source: format!("adapter:feature_{i}"), prior_directional_weight: 0.1,
            enabled: true,
        }).collect::<Vec<_>>();
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let make_window = |index: usize| {
            let start = 1 + index as i64 * ADAPTIVE_WINDOW_DURATION_MS;
            let cutoff = start + ADAPTIVE_WINDOW_DURATION_MS;
            let phase = index as f64;
            let base = (phase * 0.37).sin();
            let independent = (phase * 0.17).cos();
            AdaptiveWindowSnapshot {
                instrument_id: metadata.instrument_id.clone(),
                venue_id: metadata.venue_id.clone(),
                window_start_ms: start,
                event_time_cutoff_ms: cutoff,
                variables: vec![
                    ("feature_0", base),
                    ("feature_1", base * 0.7 + independent * 0.05),
                    ("feature_2", base * 0.4 + independent * 0.08),
                    ("feature_3", 0.2),
                ].into_iter().map(|(key, value)| AdaptiveVariableObservation {
                    key: key.into(), value: Some(value), quality: 1.0,
                    source: format!("adapter:{key}"), event_time_ms: cutoff - 1_000,
                    available_at_ms: cutoff - 500,
                }).collect(),
                spread_bps: Some(1.0), spread_age_ms: Some(100),
            }
        };
        for index in 0..24 {
            learner.observe_window(&schema, &make_window(index)).unwrap();
        }
        let current = make_window(24);
        let readiness = compute_evidence_readiness(
            &schema, &learner, &current, 1.0, &AdaptiveMechanicsConfig::default(),
        );
        assert!(readiness.ready, "inactive theoretical dimensions blocked readiness: {:?}", readiness.reasons);
        assert_eq!(readiness.pairwise_relationships.len(), 3);
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &current, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        assert_eq!(decision.feature_names.len(), 7);
        assert_eq!(decision.coverage, 1.0);
        assert_eq!(decision.availability.iter().filter(|available| **available).count(), 4);
    }

    #[test]
    fn evidence_readiness_reports_insufficient_observations() {
        let (schema, _) = fixture();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let readiness = compute_evidence_readiness(
            &schema, &learner, &readiness_window(&schema, 0), 1.0,
            &AdaptiveMechanicsConfig::default(),
        );
        assert!(readiness.reasons.contains(&EvidenceReadinessReason::InsufficientObservations));
    }

    #[test]
    fn evidence_readiness_reports_pairwise_uncertainty_above_configured_ceiling() {
        let (schema, _) = fixture();
        let learner = readiness_learner(&schema, 4);
        let config = AdaptiveMechanicsConfig {
            minimum_independent_observations: 2,
            minimum_stability_observations: 2,
            minimum_relationship_stability: 0.0,
            maximum_relationship_uncertainty: 0.0,
            ..AdaptiveMechanicsConfig::default()
        };
        let readiness = compute_evidence_readiness(
            &schema, &learner, &readiness_window(&schema, 4), 1.0, &config,
        );
        assert!(readiness.reasons.contains(&EvidenceReadinessReason::RelationshipUncertaintyTooHigh));
    }

    #[test]
    fn evidence_readiness_reports_unstable_recent_relationships() {
        let (schema, _) = fixture();
        let mut learner = readiness_learner(&schema, 6);
        let last = learner.recent_relationships.last_mut().unwrap();
        last.correlations[1] = -1.0;
        let config = AdaptiveMechanicsConfig {
            minimum_independent_observations: 2,
            maximum_relationship_uncertainty: 1.0,
            minimum_relationship_stability: 1.0,
            ..AdaptiveMechanicsConfig::default()
        };
        let readiness = compute_evidence_readiness(
            &schema, &learner, &readiness_window(&schema, 6), 1.0, &config,
        );
        assert!(readiness.reasons.contains(&EvidenceReadinessReason::UnstableRelationship));
    }

    #[test]
    fn evidence_readiness_reports_insufficient_feature_coverage() {
        let (schema, _) = fixture();
        let learner = readiness_learner(&schema, 24);
        let readiness = compute_evidence_readiness(
            &schema, &learner, &readiness_window(&schema, 24), 0.1,
            &AdaptiveMechanicsConfig::default(),
        );
        assert!(readiness.reasons.contains(&EvidenceReadinessReason::InsufficientFeatureCoverage));
    }

    #[test]
    fn evidence_readiness_reports_stale_source_data() {
        let (schema, _) = fixture();
        let learner = readiness_learner(&schema, 24);
        let mut snapshot = readiness_window(&schema, 24);
        snapshot.spread_age_ms = Some(AdaptiveMechanicsConfig::default().maximum_spread_age_ms + 1);
        let readiness = compute_evidence_readiness(
            &schema, &learner, &snapshot, 1.0, &AdaptiveMechanicsConfig::default(),
        );
        assert!(readiness.reasons.contains(&EvidenceReadinessReason::StaleData));
    }

    #[test]
    fn zero_discovered_variables_produce_an_explicit_neutral_decision() {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "unsupported-instrument".into(),
            venue_id: "provider-with-no-features".into(),
            market_type: "unknown_market".into(),
            supported_variable_keys: Vec::new(),
        };
        let schema = discover_adaptive_schema(&metadata, &[]).unwrap();
        assert!(schema.variables.is_empty());
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let snapshot = AdaptiveWindowSnapshot {
            instrument_id: metadata.instrument_id,
            venue_id: metadata.venue_id,
            window_start_ms: 1,
            event_time_cutoff_ms: 300_001,
            variables: Vec::new(),
            spread_bps: Some(1.0),
            spread_age_ms: Some(10),
        };
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        assert_eq!(decision.action, "neutral");
        assert_eq!(decision.reason, "insufficient provider-supported variable coverage");
        assert_eq!(decision.coverage, 0.0);
        assert!(decision.feature_names.is_empty());
        assert!(decision.attention.is_empty());
        assert!(decision.learned_relationships.is_empty());
    }

    #[test]
    fn adaptive_checkpoint_round_trips_and_rejects_a_different_schema() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.observe_window(&schema, &snapshot).unwrap();
        let bytes = learner.serialize_checkpoint().unwrap();
        let restored = AdaptiveRelationshipState::restore_checkpoint(&schema, &bytes).unwrap();
        assert_eq!(restored, learner);
        assert!(restored.validate_for_schema(&schema).is_ok());

        let other_metadata = InstrumentFeatureMetadata {
            instrument_id: "GBPUSD".into(), venue_id: "provider-a".into(), market_type: "forex".into(),
            supported_variable_keys: schema.variables.iter().map(|item|item.key.clone()).collect(),
        };
        let capabilities = schema.variables.iter().map(|item|ProviderVariableCapability{
            key:item.key.clone(),label:item.label.clone(),source:item.source.clone(),
            prior_directional_weight:item.prior_directional_weight,enabled:true,
        }).collect::<Vec<_>>();
        let other_schema = discover_adaptive_schema(&other_metadata,&capabilities).unwrap();
        assert!(AdaptiveRelationshipState::restore_checkpoint(&other_schema,&bytes).is_err());
    }

    #[test]
    fn learner_identity_fences_cross_instrument_state_even_if_fingerprint_is_reused() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();

        // Simulate a faulty caller that reuses a fingerprint while changing the
        // instrument metadata. The learner itself must still reject the state.
        let mut other_schema = schema.clone();
        other_schema.instrument_id = "BTCUSD".into();
        let mut other_snapshot = snapshot.clone();
        other_snapshot.instrument_id = "BTCUSD".into();

        assert!(learner.observe_window(&other_schema, &other_snapshot).is_err());
        assert!(evaluate_adaptive_snapshot(
            &other_schema,
            &learner,
            &other_snapshot,
            &AdaptiveMechanicsConfig::default(),
        ).is_err());
        assert_eq!(learner.instrument_id, schema.instrument_id);
        assert_eq!(learner.venue_id, schema.venue_id);
    }

    #[test]
    fn cached_forward_price_keeps_its_own_observation_timestamp() {
        assert_eq!(
            causal_forward_price_observation(None, 20_000, Some(101.0), Some(8_000), 30_000),
            Some((101.0, 8_000)),
        );
        assert_eq!(
            causal_forward_price_observation(None, 20_000, Some(101.0), Some(25_000), 30_000),
            None,
        );
        assert_eq!(
            causal_forward_price_observation(None, 20_000, Some(101.0), Some(0), 30_000),
            None,
        );
        assert_eq!(
            causal_forward_price_observation(Some(102.0), 20_000, Some(101.0), Some(8_000), 30_000),
            Some((102.0, 20_000)),
        );
    }

    #[test]
    fn directional_weights_train_only_after_forward_outcome_is_observable() {
        let (schema, mut snapshot) = fixture();
        for item in &mut snapshot.variables {
            if item.value.is_some() { item.quality = 1.0; }
        }
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let initial = learner.directional_weights[0];
        let initial_variable_weights = learner.variable_registry.iter()
            .map(|entry| entry.normalized_weight).collect::<Vec<_>>();
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        learner.record_directional_decision(
            &schema, &snapshot, &decision, "edge-test", 100.0, ADAPTIVE_WINDOW_DURATION_MS,
        ).unwrap();
        assert_eq!(learner.pending_directional_outcomes[0].edge_id.as_deref(), Some("edge-test"));
        assert_eq!(learner.pending_directional_outcomes[0].decision_action, decision.action.to_ascii_lowercase());
        assert_eq!(learner.pending_directional_outcomes[0].feature_qualities.len(), schema.variables.len());
        assert!(learner.pending_directional_outcomes[0].feature_qualities.iter()
            .all(|quality| quality.is_finite() && (0.0..=1.0).contains(quality)));
        assert_eq!(learner.mature_directional_outcomes(
            &schema, snapshot.event_time_cutoff_ms + ADAPTIVE_WINDOW_DURATION_MS - 1, 101.0,
        ).unwrap(), 0);
        assert_eq!(learner.directional_weights[0], initial);
        assert_eq!(learner.mature_directional_outcomes(
            &schema, snapshot.event_time_cutoff_ms + ADAPTIVE_WINDOW_DURATION_MS, 101.0,
        ).unwrap(), 1);
        assert!(learner.directional_weights[0] > initial);
        assert_eq!(learner.directional_weight_observations[0], 1);
        assert!(learner.pending_directional_outcomes.is_empty());
        let learned_variable_weights = learner.variable_registry.iter()
            .map(|entry| entry.normalized_weight).collect::<Vec<_>>();
        assert!(learned_variable_weights.iter().all(|weight| (0.0..=1.0).contains(weight)));
        assert!((learned_variable_weights.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(learned_variable_weights.iter().zip(&initial_variable_weights)
            .any(|(learned, prior)| (learned - prior).abs() > 1e-12),
            "matured per-variable outcomes must update normalized mainstream importance weights");
        let bytes = learner.serialize_checkpoint().unwrap();
        let restored = AdaptiveRelationshipState::restore_checkpoint(&schema, &bytes).unwrap();
        assert_eq!(restored.directional_weights, learner.directional_weights);
        // The production learner checkpoint is stored as a MongoDB BSON
        // subdocument; verify trained coefficients and evidence counts survive
        // the exact persistence representation used by live ingestion.
        let bson = mongodb::bson::to_document(&learner).unwrap();
        let restored_bson =
            mongodb::bson::from_document::<AdaptiveRelationshipState>(bson).unwrap();
        assert_eq!(restored_bson.directional_weights, learner.directional_weights);
        assert_eq!(
            restored_bson.directional_weight_observations,
            learner.directional_weight_observations
        );
        assert_eq!(
            restored_bson.directional_outcomes_matured,
            learner.directional_outcomes_matured
        );
    }

    #[test]
    fn directional_training_subtracts_costs_from_negative_returns_and_commits_atomically() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        learner.record_directional_decision(
            &schema, &snapshot, &decision, "edge-test", 100.0, ADAPTIVE_WINDOW_DURATION_MS,
        ).unwrap();

        let pending = learner.pending_directional_outcomes[0].clone();
        let gross_bps = (99.5_f64 / pending.reference_price - 1.0) * 10_000.0;
        let net_bps = gross_bps - pending.round_trip_cost_bps;
        let target = (net_bps / 20.0).tanh();
        let prediction = pending.feature_values.iter().enumerate().filter_map(|(index, value)| {
            value.map(|feature| learner.directional_weights[index] * feature)
        }).sum::<f64>().clamp(-1.0, 1.0);
        let expected_first_weight = (learner.directional_weights[0]
            + 0.005 * (target - prediction).clamp(-2.0, 2.0)
                * pending.feature_values[0].unwrap()).clamp(-1.0, 1.0);

        let due_at = pending.label_due_at_ms;
        assert_eq!(learner.mature_directional_outcomes(&schema, due_at, 99.5).unwrap(), 1);
        assert!((learner.directional_weights[0] - expected_first_weight).abs() < 1e-12);
        assert!(learner.directional_weights[0] < 0.5);
        assert_eq!(learner.pending_directional_outcomes.len(), 0);
    }

    #[test]
    fn overflowing_forward_return_rejects_the_batch_without_mutating_state() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        learner.record_directional_decision(
            &schema, &snapshot, &decision, "edge-test", 1.0e-308, ADAPTIVE_WINDOW_DURATION_MS,
        ).unwrap();
        let before_weights = learner.directional_weights.clone();
        let before_queue = learner.pending_directional_outcomes.clone();
        assert!(learner.mature_directional_outcomes(
            &schema, snapshot.event_time_cutoff_ms + ADAPTIVE_WINDOW_DURATION_MS, 1.0e308,
        ).is_err());
        assert_eq!(learner.directional_weights, before_weights);
        assert_eq!(learner.pending_directional_outcomes.len(), before_queue.len());
        for (actual, expected) in learner.pending_directional_outcomes.iter().zip(&before_queue) {
            assert_eq!(actual.decision_id, expected.decision_id);
            assert_eq!(actual.edge_id, expected.edge_id);
            assert_eq!(actual.decision_action, expected.decision_action);
            assert_eq!(actual.decision_ts_ms, expected.decision_ts_ms);
            assert_eq!(actual.label_due_at_ms, expected.label_due_at_ms);
            assert_eq!(actual.reference_price.to_bits(), expected.reference_price.to_bits());
            assert_eq!(actual.round_trip_cost_bps, expected.round_trip_cost_bps);
            assert_eq!(actual.feature_values, expected.feature_values);
            assert_eq!(actual.feature_qualities, expected.feature_qualities);
        }
    }

    #[test]
    fn corrupt_pending_label_does_not_partially_drain_or_train_the_queue() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        learner.record_directional_decision(
            &schema, &snapshot, &decision, "edge-test", 100.0, ADAPTIVE_WINDOW_DURATION_MS,
        ).unwrap();
        learner.pending_directional_outcomes.push(PendingDirectionalOutcome {
            decision_id: "corrupt".into(),
            edge_id: Some("edge-test".into()),
            decision_action: "buy".into(),
            decision_ts_ms: snapshot.event_time_cutoff_ms + 1,
            label_due_at_ms: snapshot.event_time_cutoff_ms + ADAPTIVE_WINDOW_DURATION_MS + 1,
            reference_price: f64::NAN,
            round_trip_cost_bps: 0.0,
            feature_values: vec![Some(1.0); schema.variables.len()],
            feature_qualities: vec![1.0; schema.variables.len()],
        });
        let before_weights = learner.directional_weights.clone();
        let before_queue = learner.pending_directional_outcomes.clone();
        assert!(learner.mature_directional_outcomes(
            &schema, snapshot.event_time_cutoff_ms + ADAPTIVE_WINDOW_DURATION_MS, 101.0,
        ).is_err());
        assert_eq!(learner.directional_weights, before_weights);
        assert_eq!(learner.pending_directional_outcomes.len(), before_queue.len());
        for (actual, expected) in learner.pending_directional_outcomes.iter().zip(&before_queue) {
            assert_eq!(actual.decision_id, expected.decision_id);
            assert_eq!(actual.edge_id, expected.edge_id);
            assert_eq!(actual.decision_action, expected.decision_action);
            assert_eq!(actual.decision_ts_ms, expected.decision_ts_ms);
            assert_eq!(actual.label_due_at_ms, expected.label_due_at_ms);
            assert_eq!(actual.reference_price.to_bits(), expected.reference_price.to_bits());
            assert_eq!(actual.round_trip_cost_bps, expected.round_trip_cost_bps);
            assert_eq!(actual.feature_values, expected.feature_values);
            assert_eq!(actual.feature_qualities, expected.feature_qualities);
        }
    }

    #[test]
    fn directional_outcome_training_rejects_duplicate_decision_and_future_labels() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        assert!(learner.record_directional_decision(
            &schema, &snapshot, &decision, "", 100.0, ADAPTIVE_WINDOW_DURATION_MS,
        ).is_err());
        learner.record_directional_decision(
            &schema, &snapshot, &decision, "edge-test", 100.0, ADAPTIVE_WINDOW_DURATION_MS,
        ).unwrap();
        assert!(learner.record_directional_decision(
            &schema, &snapshot, &decision, "edge-test", 100.0, ADAPTIVE_WINDOW_DURATION_MS,
        ).is_err());
        assert_eq!(
            learner.mature_directional_outcomes(&schema, snapshot.event_time_cutoff_ms - 1, 101.0).unwrap(),
            0,
        );
    }

    #[test]
    fn provider_schema_migration_preserves_shared_learning_and_pending_labels() {
        let (old_schema, snapshot) = fixture();
        let mut old_state = AdaptiveRelationshipState::new(&old_schema).unwrap();
        let decision = evaluate_adaptive_snapshot(
            &old_schema, &old_state, &snapshot, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        old_state.record_directional_decision(
            &old_schema, &snapshot, &decision, "edge-test", 100.0, ADAPTIVE_WINDOW_DURATION_MS,
        ).unwrap();
        old_state.observe_window(&old_schema, &snapshot).unwrap();

        let shared = old_schema.variables.iter()
            .filter(|definition| definition.key != "session_momentum")
            .cloned().collect::<Vec<_>>();
        let new_metadata = InstrumentFeatureMetadata {
            instrument_id: old_schema.instrument_id.clone(),
            venue_id: old_schema.venue_id.clone(),
            market_type: old_schema.market_type.clone(),
            supported_variable_keys: shared.iter().map(|definition| definition.key.clone()).collect(),
        };
        let capabilities = shared.iter().map(|definition| ProviderVariableCapability {
            key: definition.key.clone(),
            label: definition.label.clone(),
            source: if definition.key == "rate_spread" {
                "new_adapter:rate_spread".into()
            } else {
                definition.source.clone()
            },
            prior_directional_weight: definition.prior_directional_weight,
            enabled: true,
        }).collect::<Vec<_>>();
        let new_schema = discover_adaptive_schema(&new_metadata, &capabilities).unwrap();
        let mut migrated = old_state.migrate_to_schema(&old_schema, &new_schema).unwrap();

        assert_eq!(migrated.variable_keys, new_schema.variables.iter().map(|item| item.key.clone()).collect::<Vec<_>>());
        assert_eq!(migrated.observations, old_state.observations);
        assert_eq!(migrated.pair_counts.len(), new_schema.variables.len().pow(2));
        assert_eq!(migrated.pending_directional_outcomes.len(), 1);
        assert_eq!(migrated.pending_directional_outcomes[0].feature_values.len(), new_schema.variables.len());
        assert_eq!(migrated.pending_directional_outcomes[0].feature_qualities.len(), new_schema.variables.len());
        let flow_index = new_schema.variables.iter().position(|item| item.key == "order_flow").unwrap();
        let spread_index = new_schema.variables.iter().position(|item| item.key == "rate_spread").unwrap();
        assert!(migrated.pending_directional_outcomes[0].feature_values[flow_index].is_some());
        assert_eq!(migrated.pending_directional_outcomes[0].feature_values[spread_index], None);
        assert!(migrated.pair_counts[flow_index * new_schema.variables.len() + flow_index] > 0);
        assert_eq!(migrated.pair_counts[spread_index * new_schema.variables.len() + spread_index], 0);
        assert_eq!(migrated.directional_weight_observations.len(), new_schema.variables.len());
        assert!(migrated.validate_for_schema(&new_schema).is_ok());
        assert_eq!(
            migrated.mature_directional_outcomes(
                &new_schema, snapshot.event_time_cutoff_ms + ADAPTIVE_WINDOW_DURATION_MS, 101.0,
            ).unwrap(),
            1,
        );
    }

    #[test]
    fn legacy_learner_checkpoints_backfill_identity_only_from_their_validated_schema() {
        let (schema, _) = fixture();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let mut legacy_json: serde_json::Value =
            serde_json::from_slice(&learner.serialize_checkpoint().unwrap()).unwrap();
        let object = legacy_json.as_object_mut().unwrap();
        object.remove("instrument_id");
        object.remove("venue_id");
        let legacy: AdaptiveRelationshipState = serde_json::from_value(legacy_json).unwrap();

        let restored = AdaptiveRelationshipState::restore_checkpoint(
            &schema,
            &serde_json::to_vec(&legacy).unwrap(),
        ).unwrap();
        assert_eq!(restored.instrument_id, schema.instrument_id);
        assert_eq!(restored.venue_id, schema.venue_id);

        // Schema migration also sees older BSON/JSON documents before restore
        // succeeds against the new schema, so it must safely accept a fully
        // absent legacy identity only when old and new schemas share scope.
        let migrated = legacy.migrate_to_schema(&schema, &schema).unwrap();
        assert_eq!(migrated.instrument_id, schema.instrument_id);
        assert_eq!(migrated.venue_id, schema.venue_id);
    }

    #[test]
    fn schema_dimensions_follow_provider_and_instrument_intersection() {
        let (schema, _) = fixture();
        assert_eq!(schema.variables.len(), 3);
        assert_eq!(schema.variables[0].key, "order_flow");
        assert!(!schema.variables.iter().any(|item| item.key == "options_greeks"));
    }

    #[test]
    fn attention_dimensions_are_discovered_not_fixed() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.observe_window(&schema, &snapshot).unwrap();
        let mut next = snapshot.clone();
        next.window_start_ms += 300_000;
        next.event_time_cutoff_ms += 300_000;
        for observation in &mut next.variables {
            observation.event_time_ms += 300_000;
            observation.available_at_ms += 300_000;
            if observation.key == "session_momentum" {
                observation.value = Some(-0.2);
                observation.quality = 0.9;
            }
        }
        learner.observe_window(&schema, &next).unwrap();
        let decision = evaluate_adaptive_snapshot(&schema, &learner, &next, &AdaptiveMechanicsConfig::default()).unwrap();
        assert_eq!(decision.attention.len(), 3);
        assert!(decision.attention.iter().all(|row| row.len() == 3));
        assert_eq!(decision.feature_names.len(), 3);
        assert!(decision.learned_relationships.iter().all(|row| row.len() == 3));
    }


    #[test]
    fn learned_and_live_weighted_components_are_exposed_without_changing_combined_vector() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.observe_window(&schema, &snapshot).unwrap();
        let decision = evaluate_adaptive_snapshot(&schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default()).unwrap();
        for index in 0..schema.variables.len() {
            match snapshot.variables.iter().find(|item| item.key == schema.variables[index].key).and_then(|item|item.value) {
                Some(value) => {
                    assert!((decision.learned_weighted_features[index].unwrap() - 0.20 * value).abs() < 1e-12);
                    assert!((decision.live_weighted_features[index].unwrap() - 0.80 * value).abs() < 1e-12);
                }
                None => {
                    assert_eq!(decision.learned_weighted_features[index],None);
                    assert_eq!(decision.live_weighted_features[index],None);
                }
            }
        }
        assert_eq!(decision.score, decision.directional_contributions.iter().sum::<f64>().clamp(-1.0,1.0));
    }

    #[test]
    fn learned_numeric_relationships_change_messages_across_the_full_vector() {
        let (schema, template) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();

        // Three jointly observed completed windows establish a strong positive
        // relationship between order flow and rate spread.
        for (index, value) in [-0.8_f64, 0.0, 0.8].into_iter().enumerate() {
            let shift = index as i64 * ADAPTIVE_WINDOW_DURATION_MS;
            let mut window = template.clone();
            window.window_start_ms += shift;
            window.event_time_cutoff_ms += shift;
            for observation in &mut window.variables {
                observation.event_time_ms += shift;
                observation.available_at_ms += shift;
                observation.value = Some(match observation.key.as_str() {
                    "order_flow" | "rate_spread" => value,
                    "session_momentum" => if index == 1 { -0.8 } else { 0.8 },
                    _ => unreachable!(),
                });
                observation.quality = 1.0;
            }
            learner.observe_window(&schema, &window).unwrap();
        }

        let mut current = template;
        current.window_start_ms += 3 * ADAPTIVE_WINDOW_DURATION_MS;
        current.event_time_cutoff_ms += 3 * ADAPTIVE_WINDOW_DURATION_MS;
        for observation in &mut current.variables {
            observation.event_time_ms += 3 * ADAPTIVE_WINDOW_DURATION_MS;
            observation.available_at_ms += 3 * ADAPTIVE_WINDOW_DURATION_MS;
            observation.value = Some(match observation.key.as_str() {
                "order_flow" | "rate_spread" => 0.5,
                "session_momentum" => -0.4,
                _ => unreachable!(),
            });
            observation.quality = 1.0;
        }

        let learned_decision = evaluate_adaptive_snapshot(
            &schema, &learner, &current, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        // Hold learned means constant while removing only cross-coordinate
        // relationship evidence. This isolates message coupling from the
        // separate learned/live feature blend.
        let mut relationship_free = learner.clone();
        let dimension = schema.variables.len();
        for row in 0..dimension {
            for column in 0..dimension {
                if row != column {
                    relationship_free.co_moment[row * dimension + column] = 0.0;
                }
            }
        }
        let relationship_free_decision = evaluate_adaptive_snapshot(
            &schema, &relationship_free, &current, &AdaptiveMechanicsConfig::default(),
        ).unwrap();

        assert!(learned_decision.learned_relationships[0][1] > 0.99);
        assert_eq!(learned_decision.attention.len(), schema.variables.len());
        assert!(learned_decision.attention.iter().all(|row| row.len() == schema.variables.len()));
        assert!(
            learned_decision.attended_features[0] > relationship_free_decision.attended_features[0],
            "a learned positive relationship must reinforce the connected coordinate's message"
        );
    }

    #[test]
    fn unavailable_features_are_not_zero_filled() {
        let (schema, snapshot) = fixture();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let decision = evaluate_adaptive_snapshot(&schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default()).unwrap();
        assert_eq!(decision.feature_values[2], None);
        assert_eq!(decision.attention[2], vec![0.0; 3]);
    }

    #[test]
    fn learner_rejects_non_chronological_windows() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.observe_window(&schema, &snapshot).unwrap();
        assert_eq!(learner.observe_window(&schema, &snapshot), Err(AdaptiveMechanicsError::OutOfOrderWindow));
    }

    #[test]
    fn adaptive_readiness_uses_completed_evidence_not_a_wall_clock_warmup() {
        let (schema, mut snapshot) = fixture();
        snapshot.spread_age_ms = Some(0);
        for observation in &mut snapshot.variables {
            observation.value = Some(match observation.key.as_str() {
                "order_flow" => 0.8,
                "rate_spread" => 0.3,
                _ => 0.2,
            });
            observation.quality = 1.0;
        }
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let initial = evaluate_adaptive_snapshot(&schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default()).unwrap();
        assert!(!initial.warmup_complete);
        assert!(!initial.temporal.decision_eligible);
        assert_eq!(initial.temporal.lifecycle_status, "DETECTED");

        let mut latest = snapshot.clone();
        // The configured Fisher-z uncertainty ceiling requires more than
        // the minimum observation count; readiness follows evidence quality.
        for observation_index in 0..24 {
            let sample = (observation_index as f64 - 12.0) / 12.0;
            for item in &mut latest.variables {
                let multiplier = match item.key.as_str() {
                    "order_flow" => 1.0,
                    "rate_spread" => 0.6,
                    "session_momentum" => 0.3,
                    _ => 0.0,
                };
                item.value = Some(sample * multiplier);
                item.quality = 1.0;
                item.event_time_ms = latest.event_time_cutoff_ms;
                item.available_at_ms = latest.event_time_cutoff_ms;
            }
            learner.observe_window(&schema, &latest).unwrap();
            latest.window_start_ms += ADAPTIVE_WINDOW_DURATION_MS;
            latest.event_time_cutoff_ms += ADAPTIVE_WINDOW_DURATION_MS;
        }
        for item in &mut latest.variables {
            item.event_time_ms = latest.event_time_cutoff_ms;
            item.available_at_ms = latest.event_time_cutoff_ms;
        }
        let decision = evaluate_adaptive_snapshot(&schema, &learner, &latest, &AdaptiveMechanicsConfig::default()).unwrap();
        assert!(
            decision.warmup_complete,
            "evidence readiness reasons: {:?}",
            decision.evidence_readiness.reasons
        );
        assert!(
            decision.evidence_readiness.ready,
            "evidence readiness reasons: {:?}",
            decision.evidence_readiness.reasons
        );
        assert!(decision.temporal.learning_horizon_windows > 0);
        assert!(decision.temporal.observation_horizon_windows > 0);
        assert!(decision.temporal.decision_horizon_windows > 0);
        assert_eq!(decision.temporal.scales.len(), 3);
        assert_ne!(decision.temporal.learning_horizon_windows, 60 * 60 * 1_000);
    }

    #[test]
    fn vector_uses_twenty_percent_learned_mean_and_eighty_percent_live_value() {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "single-feature".into(),
            venue_id: "fixture".into(),
            market_type: "forex".into(),
            supported_variable_keys: vec!["flow".into()],
        };
        let capabilities = vec![ProviderVariableCapability {
            key: "flow".into(),
            label: "Flow".into(),
            source: "ticks".into(),
            prior_directional_weight: 0.25,
            enabled: true,
        }];
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        let first = AdaptiveWindowSnapshot {
            instrument_id: "single-feature".into(),
            venue_id: "fixture".into(),
            window_start_ms: 1,
            event_time_cutoff_ms: 300_001,
            variables: vec![AdaptiveVariableObservation {
                key: "flow".into(), value: Some(0.0), quality: 1.0,
                source: "ticks".into(), event_time_ms: 200_000, available_at_ms: 250_000,
            }],
            spread_bps: Some(1.0),
            spread_age_ms: Some(10),
        };
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.observe_window(&schema, &first).unwrap();
        let mut live = first;
        live.window_start_ms = 300_001;
        live.event_time_cutoff_ms = 600_001;
        live.variables[0].value = Some(1.0);
        live.variables[0].event_time_ms = 590_000;
        live.variables[0].available_at_ms = 595_000;
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &live, &AdaptiveMechanicsConfig::default(),
        ).unwrap();
        // A one-coordinate attention row has weight 1: attended = blended + self.
        // (0.20 * 0.0 + 0.80 * 1.0) * 2 = 1.6.
        assert!((decision.attended_features[0] - 1.6).abs() < 1e-9);
    }

    #[test]
    fn empty_learning_windows_do_not_advance_relationship_history() {
        let (schema, mut snapshot) = fixture();
        for observation in &mut snapshot.variables {
            observation.value = None;
            observation.quality = 0.0;
        }
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        assert_eq!(
            learner.observe_window(&schema, &snapshot),
            Err(AdaptiveMechanicsError::InvalidSnapshot)
        );
        assert_eq!(learner.observations, 0);
        assert_eq!(learner.last_window_end_ms, None);
        assert_eq!(learner.first_window_start_ms, None);
    }

    #[test]
    fn future_timestamps_are_rejected() {
        let (schema, mut snapshot) = fixture();
        snapshot.variables[0].available_at_ms = snapshot.event_time_cutoff_ms + 1;
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        assert_eq!(evaluate_adaptive_snapshot(&schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default()), Err(AdaptiveMechanicsError::InvalidSnapshot));
    }

    #[test]
    fn attention_and_relationships_support_the_full_128_variable_limit() {
        let keys = (0..MAX_ADAPTIVE_VARIABLES).map(|index| format!("provider_feature_{index}")).collect::<Vec<_>>();
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "adaptive-twelve".into(),
            venue_id: "verified-provider".into(),
            market_type: "derivatives".into(),
            supported_variable_keys: keys.clone(),
        };
        let capabilities = keys.iter().enumerate().map(|(index, key)| ProviderVariableCapability {
            key: key.clone(),
            label: format!("Provider feature {index}"),
            source: format!("adapter:verified-provider:field-{index}"),
            prior_directional_weight: if index % 2 == 0 { 0.1 } else { -0.1 },
            enabled: true,
        }).collect::<Vec<_>>();
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        assert_eq!(schema.variables.len(), MAX_ADAPTIVE_VARIABLES);

        let make_window = |window: i64| AdaptiveWindowSnapshot {
            instrument_id: metadata.instrument_id.clone(),
            venue_id: metadata.venue_id.clone(),
            window_start_ms: 1 + window * ADAPTIVE_WINDOW_DURATION_MS,
            event_time_cutoff_ms: 1 + (window + 1) * ADAPTIVE_WINDOW_DURATION_MS,
            variables: schema.variables.iter().enumerate().map(|(index, definition)| {
                let event_time_ms = 100 + window * ADAPTIVE_WINDOW_DURATION_MS;
                AdaptiveVariableObservation {
                    key: definition.key.clone(),
                    value: Some(((index as f64 / MAX_ADAPTIVE_VARIABLES as f64) - 0.5).clamp(-1.0, 1.0)),
                    quality: 1.0,
                    source: definition.source.clone(),
                    event_time_ms,
                    available_at_ms: event_time_ms,
                }
            }).collect(),
            spread_bps: Some(1.0),
            spread_age_ms: Some(10),
        };

        let first = make_window(0);
        let second = make_window(1);
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.observe_window(&schema, &first).unwrap();
        learner.observe_window(&schema, &second).unwrap();
        let decision = evaluate_adaptive_snapshot(
            &schema, &learner, &second, &AdaptiveMechanicsConfig::default(),
        ).unwrap();

        assert_eq!(decision.feature_names.len(), MAX_ADAPTIVE_VARIABLES);
        assert_eq!(decision.feature_values.len(), MAX_ADAPTIVE_VARIABLES);
        assert_eq!(decision.directional_contributions.len(), MAX_ADAPTIVE_VARIABLES);
        assert_eq!(decision.attention.len(), MAX_ADAPTIVE_VARIABLES);
        assert!(decision.attention.iter().all(|row| row.len() == MAX_ADAPTIVE_VARIABLES));
        assert_eq!(decision.learned_relationships.len(), MAX_ADAPTIVE_VARIABLES);
        assert!(decision.learned_relationships.iter().all(|row| row.len() == MAX_ADAPTIVE_VARIABLES));
    }

    #[test]
    fn learned_relationship_checkpoint_roundtrips_through_mongodb_bson() {
        let (schema, first) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.first_window_start_ms = Some(first.window_start_ms);
        learner.observe_window(&schema, &first).unwrap();

        let document = mongodb::bson::to_document(&learner).unwrap();
        let restored: AdaptiveRelationshipState =
            mongodb::bson::from_document(document).unwrap();

        assert_eq!(restored, learner);
        assert_eq!(restored.schema_fingerprint, schema.schema_fingerprint);
        assert_eq!(restored.last_window_end_ms, Some(first.event_time_cutoff_ms));
        assert_eq!(restored.observations, 1);
    }

    #[test]
    fn checkpoint_rejects_corrupt_temporal_calibration_and_pair_counts() {
        let (schema, snapshot) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.observe_window(&schema, &snapshot).unwrap();

        let mut corrupt_calibration = learner.clone();
        corrupt_calibration.temporal_calibration.mean_time_to_peak_windows = f64::NAN;
        assert!(AdaptiveRelationshipState::restore_checkpoint(
            &schema, &corrupt_calibration.serialize_checkpoint().unwrap(),
        ).is_err());

        let mut corrupt_counts = learner;
        corrupt_counts.pair_counts[0] = corrupt_counts.observations + 1;
        assert!(AdaptiveRelationshipState::restore_checkpoint(
            &schema, &corrupt_counts.serialize_checkpoint().unwrap(),
        ).is_err());
    }

    #[test]
    fn edges_that_never_mature_do_not_pollute_maturity_or_peak_timing() {
        let (schema, _) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.record_completed_edge(
            300_000, None, Some(600_000), 900_000, 0.8, 1.0,
            None, None, &[],
        ).unwrap();
        assert_eq!(learner.temporal_calibration.completed_edges, 1);
        assert_eq!(learner.temporal_calibration.maturity_timing_observations, 0);
        assert_eq!(learner.temporal_calibration.mean_maturity_windows, 0.0);
        assert_eq!(learner.temporal_calibration.peak_timing_observations, 1);
        assert_eq!(learner.temporal_calibration.version, "qoin-temporal-calibration-v2");
        assert!(learner.record_completed_edge(
            1_000_000, Some(1_100_000), Some(1_900_000), 1_800_000,
            0.8, 0.2, None, None, &[],
        ).is_err());
    }

    #[test]
    fn observation_cannot_claim_a_different_provider_than_the_discovered_schema() {
        let (schema, mut snapshot) = fixture();
        snapshot.variables[0].source = "unverified-client-claim".into();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        assert_eq!(
            evaluate_adaptive_snapshot(&schema, &learner, &snapshot, &AdaptiveMechanicsConfig::default()),
            Err(AdaptiveMechanicsError::InvalidSnapshot)
        );
    }

    #[test]
    fn temporal_calibration_accepts_only_chronologically_available_completed_edges() {
        let (schema, first) = fixture();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        assert!(learner.record_completed_edge(
            300_000, Some(600_000), Some(900_000), 1_500_000, 0.92, 0.88, Some(900_000), Some(1_200_000), &[( "short".into(), true )],
        ).is_ok());
        assert_eq!(learner.temporal_calibration.completed_edges, 1);
        assert_eq!(learner.temporal_calibration.timely_decisions, 1);
        assert!((learner.temporal_calibration.mean_maturity_windows - 1.0).abs() < 1e-9);
        assert!((learner.temporal_calibration.mean_lifetime_windows - 4.0).abs() < 1e-9);
        assert_eq!(learner.temporal_calibration.peak_timing_observations, 1);
        assert!((learner.temporal_calibration.mean_time_to_peak_windows - 2.0).abs() < 1e-9);
        learner.record_completed_edge(
            1_600_000, Some(1_800_000), Some(1_950_000), 2_100_000, 0.85, 1.0, Some(1_950_000), Some(1_850_000), &[( "short".into(), false )],
        ).unwrap();
        assert_eq!(learner.temporal_calibration.late_decisions, 1);
        assert!(learner.record_completed_edge(
            300_000, Some(600_000), Some(900_000), 1_500_000, 0.92, 0.88, Some(900_000), Some(1_200_000), &[],
        ).is_err());
        assert!(learner.record_completed_edge(
            1_600_000, None, Some(1_700_000), 1_500_000, 0.5, 0.5, None, None, &[],
        ).is_err());
        let document = mongodb::bson::to_document(&learner).unwrap();
        let restored: AdaptiveRelationshipState = mongodb::bson::from_document(document).unwrap();
        assert_eq!(restored.temporal_calibration, learner.temporal_calibration);
        let _ = (schema, first);
    }

}


#[cfg(test)]
mod authoritative_variable_registry_tests {
    use super::*;

    #[test]
    fn registry_is_complete_normalized_and_checkpointed_without_fabricated_feeders() {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "registry-instrument".into(),
            venue_id: "registry-provider".into(),
            market_type: "forex".into(),
            supported_variable_keys: vec!["volatility".into(), "flow".into(), "momentum".into()],
        };
        let capabilities = vec![
            ProviderVariableCapability { key: "volatility".into(), label: "Volatility".into(),
                source: "provider:atr".into(), prior_directional_weight: -0.5, enabled: true },
            ProviderVariableCapability { key: "flow".into(), label: "Flow".into(),
                source: "provider:trades".into(), prior_directional_weight: 0.25, enabled: true },
            ProviderVariableCapability { key: "momentum".into(), label: "Momentum".into(),
                source: "provider:bars".into(), prior_directional_weight: 0.25, enabled: true },
        ];
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        assert_eq!(learner.variable_registry.len(), schema.variables.len());
        assert_eq!(learner.variable_registry.iter().map(|entry| entry.key.as_str()).collect::<Vec<_>>(),
            vec!["flow", "momentum", "volatility"]);
        assert!((learner.variable_registry.iter().map(|entry| entry.normalized_weight).sum::<f64>() - 1.0).abs() < 1e-12);
        for entry in &learner.variable_registry {
            let definition = schema.variables.iter().find(|item| item.key == entry.key).unwrap();
            assert_eq!(entry.source, definition.source);
            assert_eq!(entry.feeders.len(), 1);
            assert_eq!(entry.feeders[0].source, definition.source);
            assert_eq!(entry.feeders[0].normalized_weight, 1.0);
            assert_eq!(entry.measurement_scale, "signed_unit_interval");
            assert_eq!(entry.normalization, "provider_normalized_identity");
            assert_eq!(entry.missing_policy, "preserve_none");
            assert!(entry.cross_variable_dependencies.is_empty());
        }
        let bytes = learner.serialize_checkpoint().unwrap();
        let restored = AdaptiveRelationshipState::restore_checkpoint(&schema, &bytes).unwrap();
        assert_eq!(restored.variable_registry, learner.variable_registry);
    }

    #[test]
    fn registry_preserves_zero_variable_weights_and_rejects_corrupt_state() {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "zero-registry".into(), venue_id: "provider".into(),
            market_type: "equity".into(), supported_variable_keys: vec!["a".into(), "b".into()],
        };
        let capabilities = vec![
            ProviderVariableCapability { key: "a".into(), label: "A".into(),
                source: "source:a".into(), prior_directional_weight: 0.0, enabled: true },
            ProviderVariableCapability { key: "b".into(), label: "B".into(),
                source: "source:b".into(), prior_directional_weight: 0.0, enabled: true },
        ];
        let schema = discover_adaptive_schema(&metadata, &capabilities).unwrap();
        let learner = AdaptiveRelationshipState::new(&schema).unwrap();
        assert!(learner.variable_registry.iter().all(|entry| entry.normalized_weight == 0.0));
        let mut legacy: serde_json::Value = serde_json::from_slice(&learner.serialize_checkpoint().unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("variable_registry");
        legacy.as_object_mut().unwrap().remove("variable_registry_version");
        let migrated = AdaptiveRelationshipState::restore_checkpoint(&schema, &serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(migrated.variable_registry_version, ADAPTIVE_VARIABLE_REGISTRY_VERSION);
        assert_eq!(migrated.variable_registry.len(), schema.variables.len());

        let mut value: serde_json::Value = serde_json::from_slice(&learner.serialize_checkpoint().unwrap()).unwrap();
        value["variable_registry"][0]["normalized_weight"] = serde_json::json!(0.25);
        let corrupt = serde_json::to_vec(&value).unwrap();
        assert!(AdaptiveRelationshipState::restore_checkpoint(&schema, &corrupt).is_err());

        let mut bad_version: serde_json::Value = serde_json::from_slice(&learner.serialize_checkpoint().unwrap()).unwrap();
        bad_version["variable_registry_version"] = serde_json::json!(0);
        assert!(AdaptiveRelationshipState::restore_checkpoint(&schema, &serde_json::to_vec(&bad_version).unwrap()).is_err());
    }
}


#[cfg(test)]
mod adaptive_mechanics_registry_replay_tests {
    use super::*;

    pub(super) fn replay_schema() -> AdaptiveVariableSchema {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "replay-eurusd".into(),
            venue_id: "provider-replay".into(),
            market_type: "forex".into(),
            supported_variable_keys: vec!["flow".into(), "volatility".into(), "momentum".into()],
        };
        let capabilities = vec![
            ProviderVariableCapability { key: "flow".into(), label: "Flow".into(),
                source: "provider:trades".into(), prior_directional_weight: 0.4, enabled: true },
            ProviderVariableCapability { key: "volatility".into(), label: "Volatility".into(),
                source: "provider:atr".into(), prior_directional_weight: -0.3, enabled: true },
            ProviderVariableCapability { key: "momentum".into(), label: "Momentum".into(),
                source: "provider:bars".into(), prior_directional_weight: 0.3, enabled: true },
        ];
        discover_adaptive_schema(&metadata, &capabilities).unwrap()
    }

    pub(super) fn replay_window(schema: &AdaptiveVariableSchema, index: usize) -> AdaptiveWindowSnapshot {
        let start = 1_800_000_000_000_i64 + index as i64 * ADAPTIVE_WINDOW_DURATION_MS;
        let cutoff = start + ADAPTIVE_WINDOW_DURATION_MS;
        let phase = index as f64 * 0.31;
        let values = [
            ("flow", Some(phase.sin())),
            ("volatility", if index == 4 { None } else { Some(phase.cos() * 0.7) }),
            ("momentum", Some((phase * 0.6).sin())),
        ];
        AdaptiveWindowSnapshot {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            window_start_ms: start,
            event_time_cutoff_ms: cutoff,
            variables: schema.variables.iter().map(|definition| {
                let value = values.iter().find(|(key, _)| *key == definition.key.as_str())
                    .and_then(|(_, value)| *value);
                let stale = index == 7 && definition.key == "momentum";
                AdaptiveVariableObservation {
                    key: definition.key.clone(),
                    value,
                    quality: if value.is_some() { if stale { 0.5 } else { 1.0 } } else { 0.0 },
                    source: definition.source.clone(),
                    event_time_ms: cutoff - if stale { 120_000 } else { 1_000 },
                    available_at_ms: cutoff - if stale { 110_000 } else { 500 },
                }
            }).collect(),
            spread_bps: Some(1.0),
            spread_age_ms: Some(if index == 7 { 120_000 } else { 100 }),
        }
    }

    fn run_replay(restart_after: Option<usize>) -> (Vec<(AdaptiveWindowSnapshot, AdaptiveMechanicsDecision)>, Vec<u8>) {
        let schema = replay_schema();
        let config = AdaptiveMechanicsConfig::default();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let mut trace = Vec::new();
        for index in 0..64 {
            let window = replay_window(&schema, index);
            // Decision is always computed before the current completed bar is learned.
            let decision = evaluate_adaptive_snapshot(&schema, &learner, &window, &config).unwrap();
            trace.push((window.clone(), decision));
            learner.observe_window(&schema, &window).unwrap();
            if restart_after == Some(index + 1) {
                let checkpoint = learner.serialize_checkpoint().unwrap();
                learner = AdaptiveRelationshipState::restore_checkpoint(&schema, &checkpoint).unwrap();
            }
        }
        (trace, learner.serialize_checkpoint().unwrap())
    }

    #[test]
    fn adaptive_mechanics_registry_replay_matches_identical_and_mid_restart_runs() {
        let normal = run_replay(None);
        let identical = run_replay(None);
        let restarted = run_replay(Some(32));
        assert_eq!(normal, identical, "identical event streams must produce identical snapshots, decisions and checkpoint bytes");
        assert_eq!(normal, restarted, "checkpoint restart must preserve every registry and learner coordinate");
    }

    #[test]
    fn all_missing_completed_bar_advances_time_without_becoming_zero_or_training_links() {
        let schema = replay_schema();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let mut missing = replay_window(&schema, 0);
        for observation in &mut missing.variables {
            observation.value = None;
            observation.quality = 0.0;
        }
        learner.observe_window(&schema, &missing).unwrap();
        assert_eq!(learner.observations, 1);
        assert_eq!(learner.last_completed_at_ms, Some(missing.event_time_cutoff_ms));
        assert!(learner.last_completed_values.iter().all(Option::is_none));
        assert!(learner.cross_variable_dependencies.is_empty());
        let next = replay_window(&schema, 1);
        learner.observe_window(&schema, &next).unwrap();
        assert!(learner.cross_variable_dependencies.is_empty(),
            "a missing previous bar must not be replaced by zero or used as a dependency predictor");
    }

    #[test]
    fn registry_replay_rejects_duplicate_out_of_order_and_invalid_feeders() {
        let schema = replay_schema();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let first = replay_window(&schema, 0);
        learner.observe_window(&schema, &first).unwrap();

        let mut duplicate = replay_window(&schema, 1);
        duplicate.variables.push(duplicate.variables[0].clone());
        assert!(matches!(learner.observe_window(&schema, &duplicate),
            Err(AdaptiveMechanicsError::DuplicateObservation(_))));

        let mut invalid = replay_window(&schema, 1);
        invalid.variables[0].value = Some(f64::NAN);
        assert_eq!(learner.observe_window(&schema, &invalid), Err(AdaptiveMechanicsError::InvalidSnapshot));

        assert_eq!(learner.observe_window(&schema, &first), Err(AdaptiveMechanicsError::OutOfOrderWindow));
        assert!(learner.variable_registry.iter().any(|entry| entry.learning_observations > 0));
        assert!(learner.variable_registry.iter().all(|entry| entry.learning_observations <= learner.observations));
    }
}


#[cfg(test)]
mod provider_feeder_registry_tests {
    use super::*;
    use crate::adaptive_vector_hierarchy::{FeederDefinition, HierarchicalVectorSchema, MainstreamDefinition, Normalization};

    #[test]
    fn binds_only_provider_confirmed_feeders_and_normalizes_each_variable_group() {
        let schema = super::adaptive_mechanics_registry_replay_tests::replay_schema();
        let hierarchy = HierarchicalVectorSchema {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            market_type: schema.market_type.clone(),
            fingerprint: "provider-feeder-registry-test-v1".into(),
            mainstreams: vec![
                MainstreamDefinition { key: "flow".into(), label: "Flow".into(), feeders: vec![
                    FeederDefinition { key: "flow:trades".into(), label: "Trades".into(),
                        source: "symbol_state.order_flow_imbalance".into(),
                        normalization: Normalization { center: 0.0, scale: 1.0, polarity: 1.0 },
                        prior_influence: 1.0 },
                    FeederDefinition { key: "flow:quotes".into(), label: "Quotes".into(),
                        source: "symbol_state.signed_quote_flow".into(),
                        normalization: Normalization { center: 0.0, scale: 10.0, polarity: -1.0 },
                        prior_influence: 3.0 },
                ]},
                MainstreamDefinition { key: "momentum".into(), label: "Momentum".into(), feeders: vec![
                    FeederDefinition { key: "momentum:unavailable".into(), label: "Unavailable".into(),
                        source: "unavailable:provider:momentum".into(),
                        normalization: Normalization { center: 0.0, scale: 1.0, polarity: 1.0 },
                        prior_influence: 0.0 },
                ]},
                MainstreamDefinition { key: "volatility".into(), label: "Volatility".into(), feeders: vec![
                    FeederDefinition { key: "volatility:atr".into(), label: "ATR".into(),
                        source: "symbol_state.ewma_abs_return".into(),
                        normalization: Normalization { center: 0.0, scale: 0.01, polarity: 1.0 },
                        prior_influence: 0.0 },
                ]},
            ],
        };
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.register_provider_feeders(&schema, &hierarchy).unwrap();
        let flow = learner.variable_registry.iter().find(|entry| entry.key == "flow").unwrap();
        assert_eq!(flow.feeders.len(), 2);
        assert_eq!(flow.feeders[0].normalized_weight, 0.25);
        assert_eq!(flow.feeders[1].normalized_weight, 0.75);
        assert_eq!(flow.feeders[1].normalization_polarity, -1.0);
        let momentum = learner.variable_registry.iter().find(|entry| entry.key == "momentum").unwrap();
        assert!(momentum.feeders.is_empty(), "unavailable placeholders must not enter the authoritative registry");
        let volatility = learner.variable_registry.iter().find(|entry| entry.key == "volatility").unwrap();
        assert_eq!(volatility.feeders.len(), 1);
        assert_eq!(volatility.feeders[0].normalized_weight, 0.0);
        let restored = AdaptiveRelationshipState::restore_checkpoint(&schema, &learner.serialize_checkpoint().unwrap()).unwrap();
        assert_eq!(restored.variable_registry, learner.variable_registry);
    }

    #[test]
    fn provider_feeder_observations_are_counted_with_source_and_timestamp_provenance() {
        use crate::adaptive_vector_hierarchy::{FeederMeasurement, FeederStatus, HierarchicalVectorLearner};
        let schema = super::adaptive_mechanics_registry_replay_tests::replay_schema();
        let hierarchy = HierarchicalVectorSchema {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            market_type: schema.market_type.clone(),
            fingerprint: "provider-feeder-observation-test-v1".into(),
            mainstreams: schema.variables.iter().map(|variable| MainstreamDefinition {
                key: variable.key.clone(), label: variable.label.clone(), feeders: vec![
                    FeederDefinition { key: format!("{}:source", variable.key), label: "Provider source".into(),
                        source: match variable.key.as_str() {
                            "flow" => "symbol_state.order_flow_imbalance",
                            "momentum" => "symbol_state.session_momentum",
                            _ => "symbol_state.ewma_abs_return",
                        }.into(),
                        normalization: Normalization { center: 0.0, scale: 1.0, polarity: 1.0 },
                        prior_influence: 1.0 },
                ],
            }).collect(),
        };
        let measurements = hierarchy.mainstreams.iter().flat_map(|mainstream| mainstream.feeders.iter())
            .map(|feeder| FeederMeasurement {
                key: feeder.key.clone(), raw_value: Some(0.2), quality: 1.0,
                source: feeder.source.clone(), event_time_ms: 1_000, available_at_ms: 1_000,
                status: FeederStatus::Available,
            }).collect::<Vec<_>>();
        let mut hierarchy_learner = HierarchicalVectorLearner::new(&hierarchy).unwrap();
        let hierarchy_snapshot = hierarchy_learner.observe(&hierarchy, 1_000, &measurements).unwrap();

        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.register_provider_feeders(&schema, &hierarchy).unwrap();
        learner.observe_provider_feeder_snapshot(&schema, &hierarchy, &hierarchy_snapshot).unwrap();
        learner.observe_window(&schema, &super::adaptive_mechanics_registry_replay_tests::replay_window(&schema, 0)).unwrap();
        assert!(learner.variable_registry.iter().all(|variable|
            variable.feeders.iter().all(|feeder| feeder.learning_observations == 1
                && feeder.last_observed_at_ms == Some(1_000))));
        let restored = AdaptiveRelationshipState::restore_checkpoint(&schema, &learner.serialize_checkpoint().unwrap()).unwrap();
        assert_eq!(restored.variable_registry, learner.variable_registry);
    }

    #[test]
    fn feeder_registry_rejects_mismatched_or_duplicate_provider_sources() {
        let schema = super::adaptive_mechanics_registry_replay_tests::replay_schema();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let mut hierarchy = HierarchicalVectorSchema {
            instrument_id: schema.instrument_id.clone(),
            venue_id: schema.venue_id.clone(),
            market_type: schema.market_type.clone(),
            fingerprint: "provider-feeder-registry-invalid-v1".into(),
            mainstreams: schema.variables.iter().map(|variable| MainstreamDefinition {
                key: variable.key.clone(), label: variable.label.clone(), feeders: vec![
                    FeederDefinition { key: format!("{}:f", variable.key), label: "Feeder".into(),
                        source: "symbol_state.shared".into(),
                        normalization: Normalization { center: 0.0, scale: 1.0, polarity: 1.0 },
                        prior_influence: 1.0 },
                ],
            }).collect(),
        };
        assert!(learner.register_provider_feeders(&schema, &hierarchy).is_err());
        hierarchy.mainstreams[0].feeders[0].source = "unavailable:provider".into();
        hierarchy.instrument_id = "another-instrument".into();
        assert!(learner.register_provider_feeders(&schema, &hierarchy).is_err());
    }
}


#[cfg(test)]
mod causal_dependency_promotion_tests {
    use super::*;

    fn schema() -> AdaptiveVariableSchema {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "dependency-test".into(), venue_id: "provider".into(),
            market_type: "forex".into(), supported_variable_keys: vec!["source".into(), "target".into()],
        };
        let capabilities = vec![
            ProviderVariableCapability { key: "source".into(), label: "Source".into(),
                source: "provider:source".into(), prior_directional_weight: 0.5, enabled: true },
            ProviderVariableCapability { key: "target".into(), label: "Target".into(),
                source: "provider:target".into(), prior_directional_weight: 0.5, enabled: true },
        ];
        discover_adaptive_schema(&metadata, &capabilities).unwrap()
    }

    fn window(schema: &AdaptiveVariableSchema, index: usize, target: f64) -> AdaptiveWindowSnapshot {
        let start = 1_800_000_000_000_i64 + index as i64 * ADAPTIVE_WINDOW_DURATION_MS;
        let cutoff = start + ADAPTIVE_WINDOW_DURATION_MS;
        let source = (index as f64 * 0.37).sin() * 0.8;
        AdaptiveWindowSnapshot {
            instrument_id: schema.instrument_id.clone(), venue_id: schema.venue_id.clone(),
            window_start_ms: start, event_time_cutoff_ms: cutoff,
            variables: vec![
                AdaptiveVariableObservation { key: "source".into(), value: Some(source), quality: 1.0,
                    source: "provider:source".into(), event_time_ms: cutoff - 1_000, available_at_ms: cutoff - 500 },
                AdaptiveVariableObservation { key: "target".into(), value: Some(target), quality: 1.0,
                    source: "provider:target".into(), event_time_ms: cutoff - 1_000, available_at_ms: cutoff - 500 },
            ],
            spread_bps: Some(1.0), spread_age_ms: Some(100),
        }
    }

    #[test]
    fn dependency_deactivates_after_three_consecutive_failed_held_out_validations() {
        let schema = schema();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let base = 1_800_000_000_000_i64;
        let samples = (0..MAX_CROSS_VARIABLE_SAMPLES).map(|index| {
            let x = (index as f64 * 0.37).sin() * 0.8;
            let previous = ((index as f64 - 1.0) * 0.37).sin() * 0.8;
            CrossVariableDependencySample {
                source_value: x,
                previous_target_value: previous,
                target_value: x,
                event_time_ms: base + index as i64 * ADAPTIVE_WINDOW_DURATION_MS,
            }
        }).collect::<Vec<_>>();
        let last_at = samples.last().unwrap().event_time_ms;
        learner.cross_variable_dependencies.push(CrossVariableDependencyState {
            source_key: "source".into(), target_key: "target".into(), samples,
            active: true, signed_influence: 1.0, intercept: 0.0, normalized_weight: 1.0,
            improvement_score: 1.0, baseline_validation_mse: 0.1,
            linked_validation_mse: 0.0, validation_samples: 12,
            validation_passes: 1, failed_validation_passes: 0,
            last_validation_at_ms: Some(last_at),
        });
        learner.variable_registry.iter_mut().find(|entry| entry.key == "target").unwrap()
            .cross_variable_dependencies = vec!["source".into()];
        let last_value = ((MAX_CROSS_VARIABLE_SAMPLES - 1) as f64 * 0.37).sin() * 0.8;
        learner.last_completed_values = vec![Some(last_value), Some(last_value)];
        learner.last_completed_at_ms = Some(last_at);
        for step in 1..=16 {
            let event_time = last_at + step * ADAPTIVE_WINDOW_DURATION_MS;
            let previous_target = learner.last_completed_values[1].unwrap();
            let current = vec![
                Some((step as f64 * 0.41).sin() * 0.8),
                Some((previous_target + 0.005 * (step as f64 * 0.73).sin()).clamp(-1.0, 1.0)),
            ];
            update_cross_variable_dependencies(&mut learner, &schema, &current, event_time).unwrap();
            learner.last_completed_values = current;
            learner.last_completed_at_ms = Some(event_time);
        }
        let dependency = learner.cross_variable_dependencies.iter()
            .find(|dependency| dependency.source_key == "source" && dependency.target_key == "target")
            .unwrap();
        assert!(!dependency.active);
        assert_eq!(dependency.failed_validation_passes, CROSS_VARIABLE_DEACTIVATION_FAILURES);
        assert_eq!(dependency.normalized_weight, 0.0);
        assert!(learner.variable_registry.iter().find(|entry| entry.key == "target").unwrap()
            .cross_variable_dependencies.is_empty());
    }

    #[test]
    fn previous_completed_bar_link_requires_strict_held_out_improvement_and_replays() {
        let schema = schema();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        for index in 0..40 {
            let target = if index == 0 { 0.0 } else {
                (((index - 1) as f64) * 0.37).sin() * 0.8
            };
            learner.observe_window(&schema, &window(&schema, index, target)).unwrap();
        }
        let dependency = learner.cross_variable_dependencies.iter()
            .find(|dependency| dependency.source_key == "source" && dependency.target_key == "target")
            .expect("causal source-to-target candidate must be recorded");
        assert!(dependency.samples.len() >= MIN_CROSS_VARIABLE_SAMPLES);
        assert!(dependency.active, "the held-out link must strictly outperform the previous-target baseline");
        assert!(dependency.linked_validation_mse < dependency.baseline_validation_mse);
        assert!(dependency.signed_influence > 0.0);
        assert!((dependency.normalized_weight - 1.0).abs() < 1e-9);

        let checkpoint = learner.serialize_checkpoint().unwrap();
        let restored = AdaptiveRelationshipState::restore_checkpoint(&schema, &checkpoint).unwrap();
        assert_eq!(restored, learner);

        let mut legacy_v1: serde_json::Value = serde_json::from_slice(&checkpoint).unwrap();
        legacy_v1["variable_registry_version"] = serde_json::json!(1);
        if let Some(dependencies) = legacy_v1["cross_variable_dependencies"].as_array_mut() {
            for dependency in dependencies {
                dependency.as_object_mut().unwrap().remove("intercept");
            }
        }
        if let Some(variables) = legacy_v1["variable_registry"].as_array_mut() {
            for variable in variables {
                if let Some(feeders) = variable["feeders"].as_array_mut() {
                    for feeder in feeders {
                        let object = feeder.as_object_mut().unwrap();
                        object.remove("matured_outcomes");
                        object.remove("last_observed_at_ms");
                        object.remove("stale_after_ms");
                    }
                }
            }
        }
        let migrated_v1 = AdaptiveRelationshipState::restore_checkpoint(
            &schema, &serde_json::to_vec(&legacy_v1).unwrap(),
        ).unwrap();
        assert_eq!(migrated_v1.variable_registry_version, ADAPTIVE_VARIABLE_REGISTRY_VERSION);

        let next_index = 40;
        let next_target = (39.0_f64 * 0.37).sin() * 0.8;
        let next = window(&schema, next_index, next_target);
        let decision = evaluate_adaptive_snapshot(&schema, &restored, &next,
            &AdaptiveMechanicsConfig::default()).unwrap();
        assert!(decision.active_cross_variable_dependencies.iter()
            .any(|key| key == "source->target"));
        assert_ne!(decision.cross_variable_contributions[1], 0.0);
    }
}


#[cfg(test)]
mod provider_feeder_full_replay_tests {
    use super::*;
    use crate::adaptive_vector_hierarchy::{FeederMeasurement, FeederStatus, HierarchicalVectorLearner, HierarchicalVectorSnapshot};

    fn replay_schema() -> AdaptiveVariableSchema {
        let metadata = InstrumentFeatureMetadata {
            instrument_id: "provider-replay-instrument".into(),
            venue_id: "binance_usdm".into(),
            market_type: "derivatives".into(),
            supported_variable_keys: vec![
                "order_flow_imbalance".into(), "realized_volatility".into(), "session_momentum".into(),
            ],
        };
        let capabilities = vec![
            ProviderVariableCapability { key: "order_flow_imbalance".into(), label: "Order flow".into(),
                source: "provider:order-flow".into(), prior_directional_weight: 0.5, enabled: true },
            ProviderVariableCapability { key: "realized_volatility".into(), label: "Volatility".into(),
                source: "provider:volatility".into(), prior_directional_weight: -0.3, enabled: true },
            ProviderVariableCapability { key: "session_momentum".into(), label: "Session momentum".into(),
                source: "provider:session".into(), prior_directional_weight: 0.2, enabled: true },
        ];
        discover_adaptive_schema(&metadata, &capabilities).unwrap()
    }

    fn measurements(schema: &crate::adaptive_vector_hierarchy::HierarchicalVectorSchema,
        index: usize, cutoff: i64) -> Vec<FeederMeasurement> {
        schema.mainstreams.iter().flat_map(|mainstream| mainstream.feeders.iter()).map(|feeder| {
            let phase = index as f64 * 0.29;
            let missing = index == 4 && feeder.source == "symbol_state.signed_quote_flow";
            let stale = index == 7 && feeder.source == "symbol_state.event_intensity";
            let invalid = index == 9 && feeder.source == "symbol_state.ewma_abs_return";
            let raw_value = match feeder.source.as_str() {
                "symbol_state.order_flow_imbalance" => Some(phase.sin()),
                "symbol_state.signed_quote_flow" => Some(phase.cos() * 10_000.0),
                "symbol_state.ewma_abs_return" => Some(0.004 + phase.sin().abs() * 0.002),
                "symbol_state.event_intensity" => Some(2.0 + phase.cos().abs() * 2.0),
                "symbol_state.session_momentum" => Some(phase.sin() * 0.02),
                _ => None,
            };
            FeederMeasurement {
                key: feeder.key.clone(),
                raw_value: if missing || stale || invalid { None } else { raw_value },
                quality: if missing || stale || invalid { 0.0 } else { 1.0 },
                source: feeder.source.clone(),
                event_time_ms: if stale { cutoff - 120_000 } else { cutoff - 1_000 },
                available_at_ms: cutoff - 500,
                status: if stale { FeederStatus::Stale }
                    else if missing { FeederStatus::Missing }
                    else if invalid { FeederStatus::Invalid }
                    else { FeederStatus::Available },
            }
        }).collect()
    }

    fn adaptive_window(schema: &AdaptiveVariableSchema, hierarchy: &HierarchicalVectorSnapshot,
        cutoff: i64) -> AdaptiveWindowSnapshot {
        AdaptiveWindowSnapshot {
            instrument_id: schema.instrument_id.clone(), venue_id: schema.venue_id.clone(),
            window_start_ms: cutoff - ADAPTIVE_WINDOW_DURATION_MS, event_time_cutoff_ms: cutoff,
            variables: schema.variables.iter().map(|definition| {
                let mainstream = hierarchy.mainstreams.iter().find(|item| item.key == definition.key).unwrap();
                AdaptiveVariableObservation {
                    key: definition.key.clone(),
                    value: mainstream.directional_value,
                    quality: if mainstream.directional_value.is_some() { mainstream.coverage } else { 0.0 },
                    source: definition.source.clone(),
                    event_time_ms: cutoff - 1_000,
                    available_at_ms: cutoff - 500,
                }
            }).collect(),
            spread_bps: Some(1.0), spread_age_ms: Some(100),
        }
    }

    fn run(restart_after: Option<usize>) -> (Vec<(AdaptiveWindowSnapshot, HierarchicalVectorSnapshot, AdaptiveMechanicsDecision)>, Vec<u8>, Vec<u8>) {
        let schema = replay_schema();
        let hierarchy_schema = crate::provider_feeder_adapter::schema_for_adaptive_variables(&schema);
        let mut hierarchy_learner = HierarchicalVectorLearner::new(&hierarchy_schema).unwrap();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        learner.register_provider_feeders(&schema, &hierarchy_schema).unwrap();
        let mut trace = Vec::new();
        for index in 0..64 {
            let cutoff = 1_800_000_000_000_i64 + (index as i64 + 1) * ADAPTIVE_WINDOW_DURATION_MS;
            let provider_measurements = measurements(&hierarchy_schema, index, cutoff);
            let hierarchy = hierarchy_learner.observe(&hierarchy_schema, cutoff, &provider_measurements).unwrap();
            learner.register_provider_feeders(&schema, &hierarchy_schema).unwrap();
            learner.observe_provider_feeder_snapshot(&schema, &hierarchy_schema, &hierarchy).unwrap();
            learner.sync_provider_feeder_learning_state(&schema, &hierarchy_schema, &hierarchy_learner).unwrap();
            let window = adaptive_window(&schema, &hierarchy, cutoff);
            let decision = evaluate_adaptive_snapshot(&schema, &learner, &window,
                &AdaptiveMechanicsConfig::default()).unwrap();
            trace.push((window.clone(), hierarchy, decision));
            learner.observe_window(&schema, &window).unwrap();
            if restart_after == Some(index + 1) {
                let relationship_checkpoint = learner.serialize_checkpoint().unwrap();
                let hierarchy_checkpoint = hierarchy_learner.checkpoint().unwrap();
                learner = AdaptiveRelationshipState::restore_checkpoint(&schema, &relationship_checkpoint).unwrap();
                hierarchy_learner = HierarchicalVectorLearner::restore(&hierarchy_schema, &hierarchy_checkpoint).unwrap();
            }
        }
        (trace, learner.serialize_checkpoint().unwrap(), hierarchy_learner.checkpoint().unwrap())
    }

    #[test]
    fn provider_feeder_replay_matches_normal_identical_and_midpoint_restart_runs() {
        let normal = run(None);
        let identical = run(None);
        let restarted = run(Some(32));
        assert_eq!(normal, identical);
        assert_eq!(normal, restarted);
        assert!(normal.0.iter().any(|(_, hierarchy, _)| hierarchy.feeders.iter()
            .any(|feeder| feeder.status == FeederStatus::Missing)));
        assert!(normal.0.iter().any(|(_, hierarchy, _)| hierarchy.feeders.iter()
            .any(|feeder| feeder.status == FeederStatus::Stale)));
        assert!(normal.0.iter().any(|(_, hierarchy, _)| hierarchy.feeders.iter()
            .any(|feeder| feeder.status == FeederStatus::Invalid)));
    }
    #[test]
    fn live_position_outcome_replay_is_idempotent_after_checkpoint_restore() {
        let schema = replay_schema();
        let mut learner = AdaptiveRelationshipState::new(&schema).unwrap();
        let decision_id = format!("{}:{}", schema.schema_fingerprint, 1_800_000_000_000_i64);
        learner.pending_directional_outcomes.push(PendingDirectionalOutcome {
            decision_id: decision_id.clone(),
            edge_id: Some("edge-live-replay".into()),
            decision_action: "buy".into(),
            decision_ts_ms: 1_800_000_000_000,
            label_due_at_ms: 1_800_000_060_000,
            reference_price: 100.0,
            round_trip_cost_bps: 2.0,
            feature_values: vec![Some(0.8), Some(-0.2), Some(0.4)],
            feature_qualities: vec![1.0, 1.0, 1.0],
        });
        assert!(learner.mature_live_position_outcome(
            &schema, &decision_id, 1_800_000_120_000, 0.25,
        ).unwrap());
        let observations = learner.directional_weight_observations.clone();
        let weights = learner.directional_weights.clone();
        assert_eq!(learner.directional_outcomes_matured, 1);
        assert_eq!(learner.matured_live_position_outcomes.len(), 1);
        assert_eq!(learner.matured_live_position_outcomes[0].decision_id, decision_id);

        let checkpoint = learner.serialize_checkpoint().unwrap();
        let mut restored = AdaptiveRelationshipState::restore_checkpoint(&schema, &checkpoint).unwrap();
        // Simulate a stale paper-session checkpoint retrying after the learner
        // committed but before the paper-side acknowledgement was persisted.
        assert!(restored.mature_live_position_outcome(
            &schema, &decision_id, 1_800_000_120_000, 0.25,
        ).unwrap());
        assert!(restored.mature_live_position_outcome(
            &schema, &decision_id, 1_800_000_120_000, -0.75,
        ).is_err());
        assert_eq!(restored.directional_weight_observations, observations);
        assert_eq!(restored.directional_weights, weights);
        assert_eq!(restored.directional_outcomes_matured, 1);
        assert!(restored.pending_directional_outcomes.is_empty());
    }

}
