//! Durable contracts for the state-paced engine.
//! Compact summaries and financial decisions only; no raw market-data rows.
use crate::adaptive_mechanics::EvidenceReadiness;
use mongodb::{
    bson::{doc, Document},
    options::{FindOptions, UpdateOptions},
    Collection,
};
use qoin_vector_engine::{Decision as EngineDecision, EngineConfig, RejectReason, Signal};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};

pub const WINDOW_SCHEMA_VERSION: u16 = 1;
pub const DEFAULT_WINDOW_MS: i64 = 5 * 60 * 1_000;
pub const DEFAULT_RING_CAPACITY: usize = 12;
pub const DEFAULT_MIN_OBSERVATIONS: u64 = 30;
pub const DEFAULT_MIN_VALID_WINDOWS: usize = 8;
pub const DEFAULT_CHECKPOINT_TTL_SECONDS: u64 = 24 * 60 * 60;
pub const DEFAULT_BACKTEST_RETENTION: usize = 100;
pub const DEFAULT_MODEL_VERSION: &str = "qoin-state-paced-v1";

/// Recursively convert positive JSON u64 numbers to BSON-compatible i64 values.
/// MongoDB BSON has no unsigned integer representation; preserve the exact value
/// when it fits rather than allowing a vector trace to fail during persistence.
pub(crate) fn normalize_bson_json_numbers(value: &mut serde_json::Value) -> Result<(), String> {
    match value {
        serde_json::Value::Number(number) if number.is_u64() => {
            let unsigned = number
                .as_u64()
                .ok_or_else(|| "invalid unsigned JSON integer".to_owned())?;
            let signed = i64::try_from(unsigned)
                .map_err(|_| "unsigned JSON integer exceeds BSON signed 64-bit range".to_owned())?;
            *number = serde_json::Number::from(signed);
        }
        serde_json::Value::Array(items) => {
            for item in items {
                normalize_bson_json_numbers(item)?;
            }
        }
        serde_json::Value::Object(fields) => {
            for item in fields.values_mut() {
                normalize_bson_json_numbers(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Atomically admits a new active session while holding the registry write lock.
/// Existing keys are already admitted; new keys cannot exceed the configured cap.
pub fn reserve_session_slot<T>(
    sessions: &mut HashMap<String, T>,
    session_id: String,
    value: T,
    max_active_sessions: usize,
) -> bool {
    if sessions.contains_key(&session_id) {
        return true;
    }
    if sessions.len() >= max_active_sessions {
        return false;
    }
    sessions.insert(session_id, value);
    true
}

/// Mergeable sufficient statistics; co_moment is a row-major centered DÃD matrix.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowSummary<const D: usize> {
    pub schema_version: u16,
    pub dimension_count: usize,
    pub n: u64,
    pub mean: Vec<f64>,
    pub co_moment: Vec<f64>,
    pub buy_pressure: u64,
    pub sell_pressure: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub first_observation_ms: Option<i64>,
    pub last_observation_ms: Option<i64>,
    pub max_feed_gap_ms: i64,
    pub valid: bool,
}
impl<const D: usize> WindowSummary<D> {
    pub fn has_expected_dimensions(&self) -> bool {
        self.dimension_count == D
            && self.mean.len() == D
            && self.co_moment.len() == D.saturating_mul(D)
    }
}
pub type V1WindowSummary = WindowSummary<7>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowRing<const D: usize> {
    pub capacity: usize,
    pub windows: VecDeque<WindowSummary<D>>,
}
impl<const D: usize> Default for WindowRing<D> {
    fn default() -> Self {
        Self {
            capacity: DEFAULT_RING_CAPACITY,
            windows: VecDeque::with_capacity(DEFAULT_RING_CAPACITY),
        }
    }
}
impl<const D: usize> WindowRing<D> {
    pub fn push(&mut self, summary: WindowSummary<D>) {
        let capacity = self.capacity.max(1);
        while self.windows.len() >= capacity {
            self.windows.pop_front();
        }
        self.windows.push_back(summary);
    }
    pub fn valid_window_count(&self) -> usize {
        self.windows
            .iter()
            .filter(|window| window.valid && window.has_expected_dimensions())
            .count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AccumulatorCheckpoint<const D: usize> {
    pub dimension_count: usize,
    pub n: u64,
    pub mean: Vec<f64>,
    pub co_moment: Vec<f64>,
    pub buy_pressure: u64,
    pub sell_pressure: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub first_observation_ms: Option<i64>,
    pub last_observation_ms: Option<i64>,
    pub max_feed_gap_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState<const D: usize> {
    pub session_id: String,
    pub venue: String,
    pub symbol: String,
    pub started_at_ms: i64,
    pub rolling_state: crate::SymbolState,
    pub adaptive_state: Option<qoin_set_theoretic_attention::AdaptiveModelState>,
    pub ring: WindowRing<D>,
    pub in_progress: AccumulatorCheckpoint<D>,
    pub last_committed_window_end_ms: Option<i64>,
    pub last_decision_id: Option<String>,
    #[serde(default)]
    pub last_checkpoint_at_ms: i64,
    pub pending_decision: Option<DecisionRecord<D>>,
    pub pending_position: Option<PositionRecord<D>>,
    /// Schema-scoped adaptive history; independent of the legacy V1 ring dimension.
    #[serde(default)]
    pub adaptive_ring: Option<DynamicWindowRing>,
    #[serde(default)]
    pub adaptive_in_progress: Option<DynamicAccumulatorCheckpoint>,
    /// Adaptive position lifecycle is persisted separately from the V1 position
    /// record so arbitrary feature dimensions never enter a seven-slot snapshot.
    #[serde(default)]
    pub pending_adaptive_position: Option<DynamicPositionRecord>,
}
pub type V1SessionState = SessionState<7>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeightedEntryTrace {
    pub entry_score: f64,
    pub learned_score: f64,
    pub live_score: f64,
    pub learned_weight: f64,
    pub live_weight: f64,
    pub angular_trigger_radians: f64,
    pub angular_trigger_threshold_radians: f64,
    pub angular_trigger_passed: bool,
    pub angular_trigger_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DecisionRecord<const D: usize> {
    pub decision_id: String,
    pub session_id: String,
    pub venue: String,
    pub symbol: String,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub model_version: String,
    pub strategy_key: String,
    pub windows_used: Vec<WindowSummary<D>>,
    pub combined_state: Vec<f64>,
    pub decision: String,
    pub size: f64,
    pub trigger_angle: Option<f64>,
    #[serde(default)]
    pub entry_trace: Option<WeightedEntryTrace>,
    /// Exact deterministic seven-force signal used by the decision, retained for API replay and 3D rendering.
    /// Older decision records deserialize with no trace.
    #[serde(default)]
    pub vector_trace: Option<serde_json::Value>,
    /// Evidence quality and typed readiness reason available at this decision time.
    #[serde(default)]
    pub evidence_readiness: EvidenceReadiness,
    pub risk_results: serde_json::Value,
    pub order_id: Option<String>,
    pub position_id: Option<String>,
    pub created_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PositionRecord<const D: usize> {
    pub position_id: String,
    pub session_id: String,
    pub venue: String,
    pub symbol: String,
    pub status: PositionStatus,
    pub side: PositionSide,
    pub execution_mode: String,
    pub entry_price: f64,
    pub last_mark_price: f64,
    pub size: f64,
    pub entry_score: f64,
    pub s_entry: Vec<f64>,
    pub entry_snapshot: Vec<WindowSummary<D>>,
    pub opened_at_ms: i64,
    pub stop_loss_bps: f64,
    pub max_hold_ms: i64,
    pub exit_price: Option<f64>,
    pub exit_snapshot: Option<Vec<WindowSummary<D>>>,
    pub exit_reason: Option<ExitReason>,
    pub realized_pnl: Option<f64>,
    pub closed_at_ms: Option<i64>,
}
/// Schema-independent position snapshot used by adaptive Mechanics.
/// Feature vectors and their provenance are stored as keyed observations, not
/// padded/truncated into the legacy seven-force WindowSummary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicPositionWindow {
    pub schema_fingerprint: String,
    pub dimension_count: usize,
    pub feature_keys: Vec<String>,
    pub feature_values: Vec<Option<f64>>,
    pub directional_contributions: Vec<f64>,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub observed_at_ms: i64,
}

impl DynamicPositionWindow {
    pub fn validate(&self) -> bool {
        !self.schema_fingerprint.trim().is_empty()
            && self.dimension_count > 0
            && self.feature_keys.len() == self.dimension_count
            && self.feature_values.len() == self.dimension_count
            && self.directional_contributions.len() == self.dimension_count
            && self.feature_keys.iter().all(|key| !key.trim().is_empty())
            && self
                .feature_keys
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                == self.dimension_count
            && self
                .feature_values
                .iter()
                .flatten()
                .all(|value| value.is_finite())
            && self
                .directional_contributions
                .iter()
                .all(|value| value.is_finite())
            && self.window_end_ms > self.window_start_ms
            && self.observed_at_ms >= self.window_start_ms
            && self.observed_at_ms < self.window_end_ms
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicPositionRecord {
    pub position_id: String,
    pub session_id: String,
    pub venue: String,
    pub symbol: String,
    pub status: PositionStatus,
    pub side: PositionSide,
    pub execution_mode: String,
    pub entry_price: f64,
    pub last_mark_price: f64,
    pub size: f64,
    pub entry_score: f64,
    pub schema_fingerprint: String,
    pub entry_features: Vec<f64>,
    pub entry_snapshot: Vec<DynamicPositionWindow>,
    pub opened_at_ms: i64,
    pub stop_loss_bps: f64,
    pub max_hold_ms: i64,
    pub exit_price: Option<f64>,
    pub exit_snapshot: Option<Vec<DynamicPositionWindow>>,
    pub exit_reason: Option<ExitReason>,
    pub realized_pnl: Option<f64>,
    pub closed_at_ms: Option<i64>,
}

impl DynamicPositionRecord {
    pub fn validate(&self) -> bool {
        !self.position_id.trim().is_empty()
            && !self.session_id.trim().is_empty()
            && !self.schema_fingerprint.trim().is_empty()
            && self.entry_price.is_finite()
            && self.entry_price > 0.0
            && self.last_mark_price.is_finite()
            && self.last_mark_price > 0.0
            && self.size.is_finite()
            && self.size > 0.0
            && self.entry_score.is_finite()
            && self.stop_loss_bps.is_finite()
            && self.stop_loss_bps > 0.0
            && self.max_hold_ms > 0
            && !self.entry_features.is_empty()
            && self.entry_features.iter().all(|value| value.is_finite())
            && self.entry_snapshot.iter().all(|window| {
                window.validate()
                    && window.schema_fingerprint == self.schema_fingerprint
                    && window.feature_values.len() == self.entry_features.len()
            })
            && self.exit_snapshot.as_ref().is_none_or(|windows| {
                windows.iter().all(|window| {
                    window.validate()
                        && window.schema_fingerprint == self.schema_fingerprint
                        && window.feature_values.len() == self.entry_features.len()
                })
            })
            && self
                .exit_price
                .is_none_or(|value| value.is_finite() && value > 0.0)
            && self.realized_pnl.is_none_or(f64::is_finite)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PositionSide {
    Long,
    Short,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PositionStatus {
    Open,
    Closed,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExitReason {
    HardRisk,
    OppositeTrigger,
    Decay,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionCheckpoint<const D: usize> {
    pub session_id: String,
    pub state: SessionState<D>,
    pub updated_at_ms: i64,
    pub expires_at: mongodb::bson::DateTime,
    #[serde(default)]
    pub checkpoint_revision: i64,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BacktestDataMode {
    TradeLevel,
    Proxy,
    Synthetic,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BacktestRun {
    pub run_id: String,
    pub config: serde_json::Value,
    pub model_version: String,
    pub symbol: String,
    pub range_start_ms: i64,
    pub range_end_ms: i64,
    pub dataset_hash: String,
    pub data_mode: BacktestDataMode,
    pub aggregate_metrics: serde_json::Value,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PositionRiskConfig {
    pub stop_loss_bps: f64,
    pub max_hold_ms: i64,
    pub max_daily_loss_bps: f64,
    pub max_relationship_angle_radians: f64,
    pub position_size: f64,
}

impl PositionRiskConfig {
    pub fn validate(&self) -> bool {
        self.stop_loss_bps.is_finite()
            && self.stop_loss_bps > 0.0
            && self.max_hold_ms > 0
            && self.max_daily_loss_bps.is_finite()
            && self.max_daily_loss_bps > 0.0
            && self.max_relationship_angle_radians.is_finite()
            && self.max_relationship_angle_radians > 0.0
            && self.max_relationship_angle_radians <= std::f64::consts::PI
            && self.position_size.is_finite()
            && self.position_size > 0.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StatePacedConfig {
    pub window_ms: i64,
    pub ring_capacity: usize,
    pub min_observations: u64,
    pub min_valid_windows: usize,
    pub max_feed_gap_ms: i64,
    pub decay_half_life_windows: f64,
    pub learned_weight: f64,
    pub live_weight: f64,
    pub checkpoint_ttl_seconds: u64,
    pub backtest_retention: usize,
    pub max_active_sessions: usize,
    /// Position management is disabled until every risk parameter is explicitly configured.
    pub position_risk: Option<PositionRiskConfig>,
}
impl Default for StatePacedConfig {
    fn default() -> Self {
        Self {
            window_ms: DEFAULT_WINDOW_MS,
            ring_capacity: DEFAULT_RING_CAPACITY,
            min_observations: DEFAULT_MIN_OBSERVATIONS,
            min_valid_windows: DEFAULT_MIN_VALID_WINDOWS,
            max_feed_gap_ms: 30_000,
            decay_half_life_windows: 6.0,
            learned_weight: 0.20,
            live_weight: 0.80,
            checkpoint_ttl_seconds: DEFAULT_CHECKPOINT_TTL_SECONDS,
            backtest_retention: DEFAULT_BACKTEST_RETENTION,
            max_active_sessions: 256,
            position_risk: None,
        }
    }
}
impl StatePacedConfig {
    pub fn from_env() -> Result<Self, String> {
        let mut config = Self::default();
        fn integer(name: &str, default: i64) -> Result<i64, String> {
            match std::env::var(name) {
                Ok(value) => value
                    .parse::<i64>()
                    .map_err(|error| format!("{name}: {error}")),
                Err(_) => Ok(default),
            }
        }
        fn float(name: &str, default: f64) -> Result<f64, String> {
            match std::env::var(name) {
                Ok(value) => value
                    .parse::<f64>()
                    .map_err(|error| format!("{name}: {error}")),
                Err(_) => Ok(default),
            }
        }
        fn optional_float(name: &str) -> Result<Option<f64>, String> {
            match std::env::var(name) {
                Ok(value) => value
                    .parse::<f64>()
                    .map(Some)
                    .map_err(|error| format!("{name}: {error}")),
                Err(std::env::VarError::NotPresent) => Ok(None),
                Err(error) => Err(format!("{name}: {error}")),
            }
        }
        fn optional_integer(name: &str) -> Result<Option<i64>, String> {
            match std::env::var(name) {
                Ok(value) => value
                    .parse::<i64>()
                    .map(Some)
                    .map_err(|error| format!("{name}: {error}")),
                Err(std::env::VarError::NotPresent) => Ok(None),
                Err(error) => Err(format!("{name}: {error}")),
            }
        }
        config.window_ms = integer("QOIN_STATE_PACED_WINDOW_MS", config.window_ms)?;
        config.ring_capacity = integer(
            "QOIN_STATE_PACED_RING_CAPACITY",
            config.ring_capacity as i64,
        )?
        .try_into()
        .map_err(|_| "QOIN_STATE_PACED_RING_CAPACITY must be positive".to_owned())?;
        config.min_observations = integer(
            "QOIN_STATE_PACED_MIN_OBSERVATIONS",
            config.min_observations as i64,
        )?
        .try_into()
        .map_err(|_| "QOIN_STATE_PACED_MIN_OBSERVATIONS must be positive".to_owned())?;
        config.min_valid_windows = integer(
            "QOIN_STATE_PACED_MIN_VALID_WINDOWS",
            config.min_valid_windows as i64,
        )?
        .try_into()
        .map_err(|_| "QOIN_STATE_PACED_MIN_VALID_WINDOWS must be positive".to_owned())?;
        config.max_feed_gap_ms =
            integer("QOIN_STATE_PACED_MAX_FEED_GAP_MS", config.max_feed_gap_ms)?;
        config.decay_half_life_windows = float(
            "QOIN_STATE_PACED_DECAY_HALF_LIFE_WINDOWS",
            config.decay_half_life_windows,
        )?;
        // State-paced V1 weights are independent of the adaptive V2 learner's
        // influence settings and must never inherit its environment variables.
        config.learned_weight = float("QOIN_STATE_PACED_LEARNED_WEIGHT", config.learned_weight)?;
        config.live_weight = float("QOIN_STATE_PACED_LIVE_WEIGHT", config.live_weight)?;
        config.checkpoint_ttl_seconds = integer(
            "QOIN_STATE_PACED_CHECKPOINT_TTL_SECONDS",
            config.checkpoint_ttl_seconds as i64,
        )?
        .try_into()
        .map_err(|_| "QOIN_STATE_PACED_CHECKPOINT_TTL_SECONDS must be positive".to_owned())?;
        config.backtest_retention = integer(
            "QOIN_STATE_PACED_BACKTEST_RETENTION",
            config.backtest_retention as i64,
        )?
        .try_into()
        .map_err(|_| "QOIN_STATE_PACED_BACKTEST_RETENTION must be positive".to_owned())?;
        config.max_active_sessions = integer(
            "QOIN_STATE_PACED_MAX_ACTIVE_SESSIONS",
            config.max_active_sessions as i64,
        )?
        .try_into()
        .map_err(|_| "QOIN_STATE_PACED_MAX_ACTIVE_SESSIONS must be positive".to_owned())?;

        // Risk parameters have no inferred defaults. Configure all five together
        // before enabling position lifecycle; absent configuration keeps positions disabled.
        let stop_loss_bps = optional_float("QOIN_STATE_PACED_STOP_LOSS_BPS")?;
        let max_hold_ms = optional_integer("QOIN_STATE_PACED_MAX_HOLD_MS")?;
        let max_daily_loss_bps = optional_float("QOIN_STATE_PACED_MAX_DAILY_LOSS_BPS")?;
        let max_relationship_angle_radians =
            optional_float("QOIN_STATE_PACED_MAX_RELATIONSHIP_ANGLE_RADIANS")?;
        let position_size = optional_float("QOIN_STATE_PACED_POSITION_SIZE")?;
        let configured = [
            stop_loss_bps.is_some(),
            max_hold_ms.is_some(),
            max_daily_loss_bps.is_some(),
            max_relationship_angle_radians.is_some(),
            position_size.is_some(),
        ]
        .into_iter()
        .filter(|value| *value)
        .count();
        config.position_risk = match configured {
            0 => None,
            5 => Some(PositionRiskConfig {
                stop_loss_bps: stop_loss_bps.unwrap(),
                max_hold_ms: max_hold_ms.unwrap(),
                max_daily_loss_bps: max_daily_loss_bps.unwrap(),
                max_relationship_angle_radians: max_relationship_angle_radians.unwrap(),
                position_size: position_size.unwrap(),
            }),
            _ => return Err("configure all five QOIN_STATE_PACED position-risk settings together; no risk defaults are inferred".to_owned()),
        };
        if !config.validate() {
            return Err("state-paced configuration contains an invalid value".to_owned());
        }
        Ok(config)
    }

    pub fn validate(&self) -> bool {
        self.window_ms > 0
            && self.ring_capacity > 0
            && self.ring_capacity <= DEFAULT_RING_CAPACITY
            && self.min_observations > 0
            && self.min_valid_windows > 0
            && self.min_valid_windows <= self.ring_capacity
            && self.max_feed_gap_ms >= 0
            && self.decay_half_life_windows.is_finite()
            && self.decay_half_life_windows > 0.0
            && self.learned_weight.is_finite()
            && self.live_weight.is_finite()
            && self.learned_weight >= 0.0
            && self.live_weight >= 0.0
            && (self.learned_weight + self.live_weight - 1.0).abs() <= 1e-9
            && self.checkpoint_ttl_seconds > 0
            && self.backtest_retention > 0
            && self.backtest_retention <= 10_000
            && self.max_active_sessions > 0
            && self.max_active_sessions <= 10_000
            && self
                .position_risk
                .as_ref()
                .is_none_or(PositionRiskConfig::validate)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowSide {
    Buy,
    Sell,
    Neutral,
}

/// Runtime-dimension rolling moments for discovered Mechanics schemas.
/// Unlike the V1 const-generic accumulator, its dimension is fixed by the
/// discovered schema fingerprint and validated on every restore/update.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicWindowSummary {
    pub schema_version: u16,
    pub schema_fingerprint: String,
    pub dimension_count: usize,
    pub n: u64,
    pub mean: Vec<f64>,
    pub co_moment: Vec<f64>,
    pub buy_pressure: u64,
    pub sell_pressure: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub first_observation_ms: Option<i64>,
    pub last_observation_ms: Option<i64>,
    pub max_feed_gap_ms: i64,
    pub valid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicAccumulatorCheckpoint {
    pub schema_fingerprint: String,
    pub dimension_count: usize,
    pub n: u64,
    pub mean: Vec<f64>,
    pub co_moment: Vec<f64>,
    pub buy_pressure: u64,
    pub sell_pressure: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub first_observation_ms: Option<i64>,
    pub last_observation_ms: Option<i64>,
    pub max_feed_gap_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicWindowRing {
    pub capacity: usize,
    pub schema_fingerprint: String,
    pub dimension_count: usize,
    pub windows: VecDeque<DynamicWindowSummary>,
}

impl DynamicWindowRing {
    pub fn new(
        capacity: usize,
        schema_fingerprint: impl Into<String>,
        dimension_count: usize,
    ) -> Result<Self, &'static str> {
        let schema_fingerprint = schema_fingerprint.into();
        if capacity == 0 || schema_fingerprint.trim().is_empty() || dimension_count == 0 {
            return Err("dynamic window ring requires capacity, schema fingerprint and dimensions");
        }
        Ok(Self {
            capacity,
            schema_fingerprint,
            dimension_count,
            windows: VecDeque::with_capacity(capacity),
        })
    }

    pub fn push(&mut self, summary: DynamicWindowSummary) -> Result<(), &'static str> {
        if summary.schema_fingerprint != self.schema_fingerprint
            || summary.dimension_count != self.dimension_count
            || summary.mean.len() != self.dimension_count
            || summary.co_moment.len() != self.dimension_count.saturating_mul(self.dimension_count)
            || summary.window_end_ms <= summary.window_start_ms
            || summary.first_observation_ms.is_some_and(|timestamp| timestamp < summary.window_start_ms || timestamp >= summary.window_end_ms)
            || summary.last_observation_ms.is_some_and(|timestamp| timestamp < summary.window_start_ms || timestamp >= summary.window_end_ms)
            || summary.first_observation_ms.zip(summary.last_observation_ms).is_some_and(|(first,last)| last < first)
            // Mechanics snapshots are rolling windows and may overlap; only
            // their decision-time starts must advance monotonically.
            || self.windows.back().is_some_and(|last| summary.window_start_ms <= last.window_start_ms)
        {
            return Err("dynamic window summary does not match ring schema or chronology");
        }
        while self.windows.len() >= self.capacity.max(1) {
            self.windows.pop_front();
        }
        self.windows.push_back(summary);
        Ok(())
    }

    pub fn valid_window_count(&self) -> usize {
        self.windows
            .iter()
            .filter(|window| {
                window.valid
                    && window.schema_fingerprint == self.schema_fingerprint
                    && window.dimension_count == self.dimension_count
            })
            .count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicMomentAccumulator {
    pub schema_fingerprint: String,
    pub dimension_count: usize,
    pub n: u64,
    pub mean: Vec<f64>,
    pub co_moment: Vec<f64>,
    pub buy_pressure: u64,
    pub sell_pressure: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub first_observation_ms: Option<i64>,
    pub last_observation_ms: Option<i64>,
    pub max_feed_gap_ms: i64,
}

impl DynamicMomentAccumulator {
    pub fn new(
        schema_fingerprint: impl Into<String>,
        dimension_count: usize,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Self, &'static str> {
        let schema_fingerprint = schema_fingerprint.into();
        if schema_fingerprint.trim().is_empty() || dimension_count == 0 || end_ms <= start_ms {
            return Err("invalid dynamic accumulator schema or window bounds");
        }
        Ok(Self {
            schema_fingerprint,
            dimension_count,
            n: 0,
            mean: vec![0.0; dimension_count],
            co_moment: vec![0.0; dimension_count.saturating_mul(dimension_count)],
            buy_pressure: 0,
            sell_pressure: 0,
            window_start_ms: start_ms,
            window_end_ms: end_ms,
            first_observation_ms: None,
            last_observation_ms: None,
            max_feed_gap_ms: 0,
        })
    }

    pub fn update(
        &mut self,
        timestamp_ms: i64,
        values: &[f64],
        side: FlowSide,
    ) -> Result<(), &'static str> {
        if values.len() != self.dimension_count || values.iter().any(|v| !v.is_finite()) {
            return Err("dynamic observation has mismatched dimensions or non-finite values");
        }
        if timestamp_ms < self.window_start_ms || timestamp_ms >= self.window_end_ms {
            return Err("dynamic observation is outside its window");
        }
        if let Some(previous) = self.last_observation_ms {
            if timestamp_ms < previous {
                return Err("dynamic observations must be timestamp ordered");
            }
            self.max_feed_gap_ms = self
                .max_feed_gap_ms
                .max(timestamp_ms.saturating_sub(previous));
        } else {
            self.first_observation_ms = Some(timestamp_ms);
        }
        let next = self
            .n
            .checked_add(1)
            .ok_or("dynamic observation count overflow")?;
        let delta: Vec<f64> = values.iter().zip(&self.mean).map(|(v, m)| v - m).collect();
        for (mean, value) in self.mean.iter_mut().zip(values) {
            *mean += (*value - *mean) / next as f64;
        }
        for i in 0..self.dimension_count {
            for j in 0..self.dimension_count {
                self.co_moment[i * self.dimension_count + j] +=
                    delta[i] * (values[j] - self.mean[j]);
            }
        }
        self.n = next;
        match side {
            FlowSide::Buy => self.buy_pressure += 1,
            FlowSide::Sell => self.sell_pressure += 1,
            FlowSide::Neutral => {}
        }
        self.last_observation_ms = Some(timestamp_ms);
        Ok(())
    }

    pub fn checkpoint(&self) -> DynamicAccumulatorCheckpoint {
        DynamicAccumulatorCheckpoint {
            schema_fingerprint: self.schema_fingerprint.clone(),
            dimension_count: self.dimension_count,
            n: self.n,
            mean: self.mean.clone(),
            co_moment: self.co_moment.clone(),
            buy_pressure: self.buy_pressure,
            sell_pressure: self.sell_pressure,
            window_start_ms: self.window_start_ms,
            window_end_ms: self.window_end_ms,
            first_observation_ms: self.first_observation_ms,
            last_observation_ms: self.last_observation_ms,
            max_feed_gap_ms: self.max_feed_gap_ms,
        }
    }

    pub fn from_checkpoint(
        checkpoint: &DynamicAccumulatorCheckpoint,
        fingerprint: &str,
        dimensions: usize,
        end_ms: i64,
    ) -> Result<Self, &'static str> {
        if checkpoint.schema_fingerprint != fingerprint
            || checkpoint.dimension_count != dimensions
            || checkpoint.window_end_ms != end_ms
            || checkpoint.window_end_ms <= checkpoint.window_start_ms
            || checkpoint.mean.len() != dimensions
            || checkpoint.co_moment.len() != dimensions.saturating_mul(dimensions)
            || checkpoint
                .mean
                .iter()
                .chain(&checkpoint.co_moment)
                .any(|v| !v.is_finite())
            || (checkpoint.n == 0
                && (checkpoint.first_observation_ms.is_some()
                    || checkpoint.last_observation_ms.is_some()))
            || (checkpoint.n > 0
                && (checkpoint.first_observation_ms.is_none()
                    || checkpoint.last_observation_ms.is_none()))
            || checkpoint.first_observation_ms.is_some_and(|timestamp| {
                timestamp < checkpoint.window_start_ms || timestamp >= checkpoint.window_end_ms
            })
            || checkpoint.last_observation_ms.is_some_and(|timestamp| {
                timestamp < checkpoint.window_start_ms || timestamp >= checkpoint.window_end_ms
            })
            || checkpoint
                .first_observation_ms
                .zip(checkpoint.last_observation_ms)
                .is_some_and(|(a, b)| b < a)
        {
            return Err("dynamic accumulator checkpoint does not match schema or is invalid");
        }
        Ok(Self {
            schema_fingerprint: checkpoint.schema_fingerprint.clone(),
            dimension_count: dimensions,
            n: checkpoint.n,
            mean: checkpoint.mean.clone(),
            co_moment: checkpoint.co_moment.clone(),
            buy_pressure: checkpoint.buy_pressure,
            sell_pressure: checkpoint.sell_pressure,
            window_start_ms: checkpoint.window_start_ms,
            window_end_ms: checkpoint.window_end_ms,
            first_observation_ms: checkpoint.first_observation_ms,
            last_observation_ms: checkpoint.last_observation_ms,
            max_feed_gap_ms: checkpoint.max_feed_gap_ms,
        })
    }

    pub fn summary(&self, min_observations: u64, max_feed_gap_ms: i64) -> DynamicWindowSummary {
        DynamicWindowSummary {
            schema_version: WINDOW_SCHEMA_VERSION,
            schema_fingerprint: self.schema_fingerprint.clone(),
            dimension_count: self.dimension_count,
            n: self.n,
            mean: self.mean.clone(),
            co_moment: self.co_moment.clone(),
            buy_pressure: self.buy_pressure,
            sell_pressure: self.sell_pressure,
            window_start_ms: self.window_start_ms,
            window_end_ms: self.window_end_ms,
            first_observation_ms: self.first_observation_ms,
            last_observation_ms: self.last_observation_ms,
            max_feed_gap_ms: self.max_feed_gap_ms,
            valid: self.n >= min_observations && self.max_feed_gap_ms <= max_feed_gap_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MomentAccumulator<const D: usize> {
    pub n: u64,
    pub mean: Vec<f64>,
    pub co_moment: Vec<f64>,
    pub buy_pressure: u64,
    pub sell_pressure: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub first_observation_ms: Option<i64>,
    pub last_observation_ms: Option<i64>,
    pub max_feed_gap_ms: i64,
}

impl<const D: usize> MomentAccumulator<D> {
    pub fn new(window_start_ms: i64, window_end_ms: i64) -> Result<Self, &'static str> {
        if D == 0 || window_end_ms <= window_start_ms {
            return Err("invalid accumulator dimensions or window bounds");
        }
        Ok(Self {
            n: 0,
            mean: vec![0.0; D],
            co_moment: vec![0.0; D * D],
            buy_pressure: 0,
            sell_pressure: 0,
            window_start_ms,
            window_end_ms,
            first_observation_ms: None,
            last_observation_ms: None,
            max_feed_gap_ms: 0,
        })
    }

    pub fn update(
        &mut self,
        timestamp_ms: i64,
        values: &[f64],
        side: FlowSide,
    ) -> Result<(), &'static str> {
        if values.len() != D || values.iter().any(|value| !value.is_finite()) {
            return Err("observation has invalid dimensions or non-finite values");
        }
        if timestamp_ms < self.window_start_ms || timestamp_ms >= self.window_end_ms {
            return Err("observation is outside the accumulator window");
        }
        if let Some(previous) = self.last_observation_ms {
            if timestamp_ms < previous {
                return Err("observations must be timestamp ordered");
            }
            self.max_feed_gap_ms = self
                .max_feed_gap_ms
                .max(timestamp_ms.saturating_sub(previous));
        } else {
            self.first_observation_ms = Some(timestamp_ms);
        }

        let next_n = self.n.checked_add(1).ok_or("observation count overflow")?;
        let mut delta = vec![0.0; D];
        for i in 0..D {
            delta[i] = values[i] - self.mean[i];
            self.mean[i] += delta[i] / next_n as f64;
        }
        for i in 0..D {
            for j in 0..D {
                self.co_moment[i * D + j] += delta[i] * (values[j] - self.mean[j]);
            }
        }
        self.n = next_n;
        match side {
            FlowSide::Buy => self.buy_pressure += 1,
            FlowSide::Sell => self.sell_pressure += 1,
            FlowSide::Neutral => {}
        }
        self.last_observation_ms = Some(timestamp_ms);
        Ok(())
    }

    /// Chan merge of two chronologically adjacent partitions of the same window.
    pub fn merge(&mut self, other: &Self) -> Result<(), &'static str> {
        if self.window_start_ms != other.window_start_ms
            || self.window_end_ms != other.window_end_ms
        {
            return Err("cannot merge accumulators from different windows");
        }
        if self.n == 0 {
            *self = other.clone();
            return Ok(());
        }
        if other.n == 0 {
            return Ok(());
        }
        if other.first_observation_ms < self.last_observation_ms {
            return Err("accumulator partitions overlap or are out of order");
        }
        let total = self
            .n
            .checked_add(other.n)
            .ok_or("observation count overflow")?;
        let n_a = self.n as f64;
        let n_b = other.n as f64;
        let n_total = total as f64;
        let cross_scale = n_a * n_b / n_total;
        let delta: Vec<f64> = (0..D).map(|i| other.mean[i] - self.mean[i]).collect();
        for i in 0..D {
            for j in 0..D {
                let index = i * D + j;
                self.co_moment[index] += other.co_moment[index] + delta[i] * delta[j] * cross_scale;
            }
            self.mean[i] += delta[i] * (n_b / n_total);
        }
        if let (Some(left), Some(right)) = (self.last_observation_ms, other.first_observation_ms) {
            self.max_feed_gap_ms = self.max_feed_gap_ms.max(right.saturating_sub(left));
        }
        self.max_feed_gap_ms = self.max_feed_gap_ms.max(other.max_feed_gap_ms);
        self.last_observation_ms = other.last_observation_ms.or(self.last_observation_ms);
        self.buy_pressure = self.buy_pressure.saturating_add(other.buy_pressure);
        self.sell_pressure = self.sell_pressure.saturating_add(other.sell_pressure);
        self.n = total;
        Ok(())
    }

    pub fn summary(&self, min_observations: u64, max_feed_gap_ms: i64) -> WindowSummary<D> {
        WindowSummary {
            schema_version: WINDOW_SCHEMA_VERSION,
            dimension_count: D,
            n: self.n,
            mean: self.mean.clone(),
            co_moment: self.co_moment.clone(),
            buy_pressure: self.buy_pressure,
            sell_pressure: self.sell_pressure,
            window_start_ms: self.window_start_ms,
            window_end_ms: self.window_end_ms,
            first_observation_ms: self.first_observation_ms,
            last_observation_ms: self.last_observation_ms,
            max_feed_gap_ms: self.max_feed_gap_ms,
            valid: self.n >= min_observations && self.max_feed_gap_ms <= max_feed_gap_ms,
        }
    }

    pub fn checkpoint(&self) -> AccumulatorCheckpoint<D> {
        AccumulatorCheckpoint {
            dimension_count: D,
            n: self.n,
            mean: self.mean.clone(),
            co_moment: self.co_moment.clone(),
            buy_pressure: self.buy_pressure,
            sell_pressure: self.sell_pressure,
            window_start_ms: self.window_start_ms,
            window_end_ms: self.window_end_ms,
            first_observation_ms: self.first_observation_ms,
            last_observation_ms: self.last_observation_ms,
            max_feed_gap_ms: self.max_feed_gap_ms,
        }
    }

    pub fn from_checkpoint(
        checkpoint: &AccumulatorCheckpoint<D>,
        window_end_ms: i64,
    ) -> Result<Self, &'static str> {
        if checkpoint.dimension_count != D
            || checkpoint.window_end_ms != window_end_ms
            || checkpoint.window_end_ms <= checkpoint.window_start_ms
            || checkpoint.mean.len() != D
            || checkpoint.co_moment.len() != D * D
            || checkpoint
                .mean
                .iter()
                .chain(checkpoint.co_moment.iter())
                .any(|value| !value.is_finite())
            || checkpoint.n == 0
                && (checkpoint.first_observation_ms.is_some()
                    || checkpoint.last_observation_ms.is_some())
            || checkpoint.n > 0
                && (checkpoint.first_observation_ms.is_none()
                    || checkpoint.last_observation_ms.is_none())
            || checkpoint.first_observation_ms.is_some_and(|timestamp| {
                timestamp < checkpoint.window_start_ms || timestamp >= checkpoint.window_end_ms
            })
            || checkpoint.last_observation_ms.is_some_and(|timestamp| {
                timestamp < checkpoint.window_start_ms || timestamp >= checkpoint.window_end_ms
            })
            || checkpoint
                .first_observation_ms
                .zip(checkpoint.last_observation_ms)
                .is_some_and(|(first, last)| last < first)
        {
            return Err("invalid accumulator checkpoint");
        }
        Ok(Self {
            n: checkpoint.n,
            mean: checkpoint.mean.clone(),
            co_moment: checkpoint.co_moment.clone(),
            buy_pressure: checkpoint.buy_pressure,
            sell_pressure: checkpoint.sell_pressure,
            window_start_ms: checkpoint.window_start_ms,
            window_end_ms: checkpoint.window_end_ms,
            first_observation_ms: checkpoint.first_observation_ms,
            last_observation_ms: checkpoint.last_observation_ms,
            max_feed_gap_ms: checkpoint.max_feed_gap_ms,
        })
    }
}

impl<const D: usize> WindowSummary<D> {
    /// Chan merge for chronological summaries from adjacent portions of one sample stream.
    pub fn merge(&self, other: &Self) -> Result<Self, &'static str> {
        if !self.has_expected_dimensions()
            || !other.has_expected_dimensions()
            || other.window_start_ms < self.window_end_ms
        {
            return Err("summary dimensions or chronological window bounds do not match");
        }
        if self.n == 0 {
            return Ok(other.clone());
        }
        if other.n == 0 {
            return Ok(self.clone());
        }
        let left_last = self
            .last_observation_ms
            .ok_or("left summary missing last timestamp")?;
        let right_first = other
            .first_observation_ms
            .ok_or("right summary missing first timestamp")?;
        if right_first < left_last {
            return Err("summaries overlap or are out of order");
        }
        let total = self
            .n
            .checked_add(other.n)
            .ok_or("observation count overflow")?;
        let na = self.n as f64;
        let nb = other.n as f64;
        let nt = total as f64;
        let mut mean = vec![0.0; D];
        let mut co_moment = vec![0.0; D * D];
        for i in 0..D {
            mean[i] = self.mean[i] + (other.mean[i] - self.mean[i]) * nb / nt;
        }
        for i in 0..D {
            for j in 0..D {
                let index = i * D + j;
                let delta_i = other.mean[i] - self.mean[i];
                let delta_j = other.mean[j] - self.mean[j];
                co_moment[index] = self.co_moment[index]
                    + other.co_moment[index]
                    + delta_i * delta_j * na * nb / nt;
            }
        }
        Ok(Self {
            schema_version: WINDOW_SCHEMA_VERSION,
            dimension_count: D,
            n: total,
            mean,
            co_moment,
            buy_pressure: self.buy_pressure.saturating_add(other.buy_pressure),
            sell_pressure: self.sell_pressure.saturating_add(other.sell_pressure),
            window_start_ms: self.window_start_ms,
            window_end_ms: other.window_end_ms,
            first_observation_ms: self.first_observation_ms,
            last_observation_ms: other.last_observation_ms,
            max_feed_gap_ms: self
                .max_feed_gap_ms
                .max(other.max_feed_gap_ms)
                .max(right_first.saturating_sub(left_last)),
            valid: self.valid && other.valid,
        })
    }
}

impl<const D: usize> WindowRing<D> {
    pub fn combined_mean(&self, half_life_windows: f64) -> Option<Vec<f64>> {
        let decay = self.decay_weights(half_life_windows)?;
        let mut weighted = vec![0.0; D];
        let mut total_weight = 0.0;
        for (window, decay_weight) in self.windows.iter().zip(decay) {
            if !window.valid || !window.has_expected_dimensions() || window.n == 0 {
                continue;
            }
            let weight = decay_weight * window.n as f64;
            if !weight.is_finite() || weight <= 0.0 {
                continue;
            }
            for (sum, value) in weighted.iter_mut().zip(&window.mean) {
                *sum += *value * weight;
            }
            total_weight += weight;
        }
        if total_weight <= 0.0 {
            return None;
        }
        for value in &mut weighted {
            *value /= total_weight;
        }
        Some(weighted)
    }

    /// Relative exponential weights in chronological order; newest always has weight 1.
    pub fn decay_weights(&self, half_life_windows: f64) -> Option<Vec<f64>> {
        if !half_life_windows.is_finite() || half_life_windows <= 0.0 {
            return None;
        }
        let newest = self.windows.len().saturating_sub(1);
        Some(
            (0..self.windows.len())
                .map(|index| 2.0_f64.powf(-((newest - index) as f64) / half_life_windows))
                .collect(),
        )
    }
}

impl<const D: usize> SessionState<D> {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.session_id.trim().is_empty()
            || self.venue.trim().is_empty()
            || self.symbol.trim().is_empty()
            || self.rolling_state.venue != self.venue
            || self.rolling_state.symbol != self.symbol
            || self.ring.capacity == 0
            || self.ring.capacity > DEFAULT_RING_CAPACITY
            || self.ring.windows.len() > self.ring.capacity
        {
            return Err("invalid session identity or ring bounds");
        }
        let mut previous_end = None;
        for window in &self.ring.windows {
            if !window.has_expected_dimensions()
                || window.window_end_ms <= window.window_start_ms
                || window
                    .mean
                    .iter()
                    .chain(window.co_moment.iter())
                    .any(|value| !value.is_finite())
                || (window.n == 0
                    && (window.first_observation_ms.is_some()
                        || window.last_observation_ms.is_some()))
                || (window.n > 0
                    && (window.first_observation_ms.is_none()
                        || window.last_observation_ms.is_none()))
                || window.first_observation_ms.is_some_and(|timestamp| {
                    timestamp < window.window_start_ms || timestamp >= window.window_end_ms
                })
                || window.last_observation_ms.is_some_and(|timestamp| {
                    timestamp < window.window_start_ms || timestamp >= window.window_end_ms
                })
                || window
                    .first_observation_ms
                    .zip(window.last_observation_ms)
                    .is_some_and(|(first, last)| last < first)
            {
                return Err("invalid completed window summary");
            }
            if previous_end.is_some_and(|end| window.window_start_ms < end) {
                return Err("session window ring is not chronological");
            }
            previous_end = Some(window.window_end_ms);
        }
        if let Some(ring) = &self.adaptive_ring {
            if ring.capacity == 0
                || ring.capacity > DEFAULT_RING_CAPACITY
                || ring.windows.len() > ring.capacity
                || ring.dimension_count == 0
                || ring.schema_fingerprint.trim().is_empty()
            {
                return Err("invalid adaptive dynamic ring identity or bounds");
            }
            let mut previous_start = None;
            for window in &ring.windows {
                if window.schema_fingerprint != ring.schema_fingerprint
                    || window.dimension_count != ring.dimension_count
                    || window.mean.len() != ring.dimension_count
                    || window.co_moment.len()
                        != ring.dimension_count.saturating_mul(ring.dimension_count)
                    || window.window_end_ms <= window.window_start_ms
                    || window
                        .mean
                        .iter()
                        .chain(&window.co_moment)
                        .any(|value| !value.is_finite())
                    || window.first_observation_ms.is_some_and(|timestamp| {
                        timestamp < window.window_start_ms || timestamp >= window.window_end_ms
                    })
                    || window.last_observation_ms.is_some_and(|timestamp| {
                        timestamp < window.window_start_ms || timestamp >= window.window_end_ms
                    })
                    || window
                        .first_observation_ms
                        .zip(window.last_observation_ms)
                        .is_some_and(|(first, last)| last < first)
                    || previous_start.is_some_and(|start| window.window_start_ms <= start)
                {
                    return Err("invalid adaptive dynamic window history");
                }
                previous_start = Some(window.window_start_ms);
            }
            if let Some(checkpoint) = &self.adaptive_in_progress {
                DynamicMomentAccumulator::from_checkpoint(
                    checkpoint,
                    &ring.schema_fingerprint,
                    ring.dimension_count,
                    checkpoint.window_end_ms,
                )?;
            }
        } else if self.adaptive_in_progress.is_some() {
            return Err("adaptive accumulator exists without its discovered schema ring");
        }
        MomentAccumulator::<D>::from_checkpoint(&self.in_progress, self.in_progress.window_end_ms)?;
        if self.last_committed_window_end_ms.is_some_and(|end| {
            self.in_progress.window_start_ms != end || self.in_progress.window_end_ms <= end
        }) {
            return Err("in-progress window does not follow the last committed window");
        }
        if self.adaptive_ring.is_none() {
            if self.rolling_state.last_event_ts_ms != self.in_progress.last_observation_ms {
                return Err("rolling state and in-progress accumulator cursors disagree");
            }
            if let Some(last_event_ms) = self.rolling_state.last_event_ts_ms {
                if last_event_ms < self.in_progress.window_start_ms
                    || last_event_ms >= self.in_progress.window_end_ms
                {
                    return Err("rolling state timestamp is outside the in-progress window");
                }
            }
        }
        if self.adaptive_ring.is_none() {
            if let (Some(end), Some(last_window)) =
                (self.last_committed_window_end_ms, self.ring.windows.back())
            {
                if last_window.window_end_ms != end {
                    return Err("ring tail and committed-window cursor disagree");
                }
            }
        }
        if let Some(pending) = &self.pending_decision {
            if pending.session_id != self.session_id
                || self.last_decision_id.as_deref() != Some(pending.decision_id.as_str())
            {
                return Err("pending decision identity does not match session checkpoint");
            }
        }
        if let Some(position) = &self.pending_position {
            if position.session_id != self.session_id
                || position.venue != self.venue
                || position.symbol != self.symbol
                || position.position_id.trim().is_empty()
                || !(position.s_entry.len() == D
                    || self.adaptive_ring.as_ref().is_some_and(|ring| {
                        !position.s_entry.is_empty()
                            && position.s_entry.len() <= ring.dimension_count
                            && ring.dimension_count > 0
                    }))
                || position.s_entry.iter().any(|value| !value.is_finite())
                || !position.entry_price.is_finite()
                || position.entry_price <= 0.0
                || !position.last_mark_price.is_finite()
                || position.last_mark_price <= 0.0
                || !position.size.is_finite()
                || position.size <= 0.0
                || !position.entry_score.is_finite()
                || !position.stop_loss_bps.is_finite()
                || position.stop_loss_bps <= 0.0
                || position.max_hold_ms <= 0
                || position.entry_snapshot.iter().any(|window| {
                    !window.has_expected_dimensions()
                        || window
                            .mean
                            .iter()
                            .chain(window.co_moment.iter())
                            .any(|value| !value.is_finite())
                })
                || position.exit_snapshot.as_ref().is_some_and(|windows| {
                    windows.iter().any(|window| {
                        !window.has_expected_dimensions()
                            || window
                                .mean
                                .iter()
                                .chain(window.co_moment.iter())
                                .any(|value| !value.is_finite())
                    })
                })
                || position
                    .exit_price
                    .is_some_and(|price| !price.is_finite() || price <= 0.0)
                || position.realized_pnl.is_some_and(|pnl| !pnl.is_finite())
            {
                return Err("pending position identity or snapshot is invalid");
            }
            match position.status {
                PositionStatus::Open
                    if position.exit_price.is_some()
                        || position.exit_reason.is_some()
                        || position.closed_at_ms.is_some() =>
                {
                    return Err("open pending position contains exit fields");
                }
                PositionStatus::Closed
                    if position.exit_price.is_none()
                        || position.exit_reason.is_none()
                        || position.closed_at_ms.is_none()
                        || position
                            .closed_at_ms
                            .is_some_and(|closed| closed < position.opened_at_ms) =>
                {
                    return Err("closed pending position is missing valid exit evidence");
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// Deterministic identity for one evaluation boundary. Replays of the same
/// session/window/model produce the same key and cannot create duplicate rows.
pub fn deterministic_decision_id(
    session_id: &str,
    symbol: &str,
    window_end_ms: i64,
    model_version: &str,
) -> String {
    let mut digest = Sha256::new();
    for part in [
        session_id.as_bytes(),
        symbol.as_bytes(),
        model_version.as_bytes(),
    ] {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part);
    }
    digest.update(window_end_ms.to_be_bytes());
    format!("qoin-decision-{}", hex::encode(digest.finalize()))
}

/// One document per active session. Upsert replaces the complete checkpoint
/// atomically; the unique session_id index is installed during service startup.
pub async fn save_session_checkpoint(
    collection: &Collection<Document>,
    checkpoint: &SessionCheckpoint<7>,
) -> Result<(), String> {
    let filter = doc! { "session_id": &checkpoint.session_id };
    let existing = collection
        .find_one(filter.clone(), None)
        .await
        .map_err(|error| format!("session checkpoint revision read failed: {error}"))?;
    let is_new = existing.is_none();
    let revision = existing
        .as_ref()
        .and_then(|document| {
            document
                .get_i64("checkpoint_revision")
                .ok()
                .or_else(|| document.get_i32("checkpoint_revision").ok().map(i64::from))
        })
        .unwrap_or(0);
    if revision < 0 {
        return Err("session checkpoint revision is negative".to_owned());
    }
    let has_revision = existing
        .as_ref()
        .is_some_and(|document| document.contains_key("checkpoint_revision"));
    let mut write_filter = filter;
    if is_new {
        write_filter.insert("checkpoint_revision", doc! { "$exists": false });
    } else if has_revision {
        write_filter.insert("checkpoint_revision", revision);
    } else {
        write_filter.insert(
            "$or",
            vec![
                doc! { "checkpoint_revision": { "$exists": false } },
                doc! { "checkpoint_revision": 0_i64 },
            ],
        );
    }
    let next_revision = revision
        .checked_add(1)
        .ok_or_else(|| "session checkpoint revision overflow".to_owned())?;
    let mut document = mongodb::bson::to_document(checkpoint).map_err(|error| error.to_string())?;
    document.remove("_id");
    document.insert("checkpoint_revision", next_revision);
    let result = collection
        .update_one(
            write_filter,
            doc! { "$set": document },
            UpdateOptions::builder().upsert(is_new).build(),
        )
        .await
        .map_err(|error| format!("session checkpoint upsert failed: {error}"))?;
    if !is_new && result.matched_count != 1 {
        return Err(
            "session checkpoint changed concurrently; stale state was not written".to_owned(),
        );
    }
    if is_new && result.upserted_id.is_none() {
        return Err("session checkpoint insert was not confirmed".to_owned());
    }
    Ok(())
}

pub async fn load_session_checkpoint(
    collection: &Collection<Document>,
    session_id: &str,
) -> Result<Option<SessionCheckpoint<7>>, String> {
    let Some(mut document) = collection
        .find_one(doc! { "session_id": session_id }, None)
        .await
        .map_err(|error| format!("session checkpoint read failed: {error}"))?
    else {
        return Ok(None);
    };
    document.remove("_id");
    let checkpoint: SessionCheckpoint<7> = mongodb::bson::from_document(document)
        .map_err(|error| format!("stored session checkpoint is invalid: {error}"))?;
    if checkpoint.checkpoint_revision < 0 {
        return Err("stored session checkpoint revision is negative".to_owned());
    }
    Ok(Some(checkpoint))
}

/// Explicit normal-session cleanup; TTL is only a crash-safety backstop.
pub async fn delete_session_checkpoint(
    collection: &Collection<Document>,
    session_id: &str,
) -> Result<(), String> {
    collection
        .delete_one(doc! { "session_id": session_id }, None)
        .await
        .map_err(|error| format!("session checkpoint cleanup failed: {error}"))?;
    Ok(())
}

/// Insert-once decision persistence. A unique decision_id index makes retries
/// safe even when the client loses the response after MongoDB commits.
pub async fn persist_decision_once(
    collection: &Collection<Document>,
    decision: &DecisionRecord<7>,
) -> Result<bool, String> {
    let mut document = mongodb::bson::to_document(decision).map_err(|error| error.to_string())?;
    document.remove("_id");
    let result = collection
        .update_one(
            doc! { "decision_id": &decision.decision_id },
            doc! { "$setOnInsert": document },
            UpdateOptions::builder().upsert(true).build(),
        )
        .await
        .map_err(|error| format!("decision persistence failed: {error}"))?;
    Ok(result.upserted_id.is_some())
}

pub fn deterministic_position_id(
    session_id: &str,
    window_end_ms: i64,
    model_version: &str,
) -> String {
    let mut digest = Sha256::new();
    digest.update((session_id.len() as u64).to_be_bytes());
    digest.update(session_id.as_bytes());
    digest.update(window_end_ms.to_be_bytes());
    digest.update((model_version.len() as u64).to_be_bytes());
    digest.update(model_version.as_bytes());
    format!("qoin-position-{}", hex::encode(digest.finalize()))
}

pub fn deterministic_position_exit_decision_id(position_id: &str, reason: ExitReason) -> String {
    let reason = match reason {
        ExitReason::HardRisk => "hard_risk",
        ExitReason::OppositeTrigger => "opposite_trigger",
        ExitReason::Decay => "decay",
    };
    let mut digest = Sha256::new();
    digest.update((position_id.len() as u64).to_be_bytes());
    digest.update(position_id.as_bytes());
    digest.update(reason.as_bytes());
    format!("qoin-position-exit-{}", hex::encode(digest.finalize()))
}

/// Construct a decision-only position snapshot after the state-paced entry
/// decision has passed its learned-state trigger. This does not submit an order
/// or imply a fill; the caller must also have a configured daily-loss source
/// before persisting an open position.
pub fn position_from_entry(
    session_id: &str,
    venue: &str,
    symbol: &str,
    window_end_ms: i64,
    model_version: &str,
    signal: &Signal,
    mark_price: f64,
    learned_state: &[f64],
    entry_snapshot: &[WindowSummary<7>],
    risk: &PositionRiskConfig,
) -> Result<PositionRecord<7>, &'static str> {
    if !risk.validate()
        || session_id.trim().is_empty()
        || venue.trim().is_empty()
        || symbol.trim().is_empty()
        || window_end_ms <= 0
        || model_version.trim().is_empty()
        || !mark_price.is_finite()
        || mark_price <= 0.0
        || !signal.score.is_finite()
        || learned_state.len() != 7
        || learned_state.iter().any(|value| !value.is_finite())
        || entry_snapshot.is_empty()
        || entry_snapshot.len() > DEFAULT_RING_CAPACITY
        || entry_snapshot
            .iter()
            .filter(|window| window.valid && window.n >= DEFAULT_MIN_OBSERVATIONS)
            .count()
            < DEFAULT_MIN_VALID_WINDOWS
        || entry_snapshot.iter().any(|window| {
            !window.has_expected_dimensions()
                || window.mean.iter().any(|value| !value.is_finite())
                || window.co_moment.iter().any(|value| !value.is_finite())
        })
    {
        return Err("position entry snapshot or risk configuration is invalid");
    }
    let side = match signal.decision {
        EngineDecision::Buy => PositionSide::Long,
        EngineDecision::Sell => PositionSide::Short,
        _ => return Err("only learned-state BUY or SELL decisions can open a position"),
    };
    Ok(PositionRecord {
        position_id: deterministic_position_id(session_id, window_end_ms, model_version),
        session_id: session_id.to_owned(),
        venue: venue.trim().to_ascii_lowercase(),
        symbol: symbol.trim().to_ascii_uppercase(),
        status: PositionStatus::Open,
        side,
        execution_mode: "decision_only".to_owned(),
        entry_price: mark_price,
        last_mark_price: mark_price,
        size: risk.position_size,
        entry_score: signal.score,
        s_entry: learned_state.to_vec(),
        entry_snapshot: entry_snapshot.to_vec(),
        opened_at_ms: window_end_ms,
        stop_loss_bps: risk.stop_loss_bps,
        max_hold_ms: risk.max_hold_ms,
        exit_price: None,
        exit_snapshot: None,
        exit_reason: None,
        realized_pnl: None,
        closed_at_ms: None,
    })
}

/// Adaptive entry constructor. The risk/settlement record remains wire-compatible
/// with V1, but its state vector contains only observed adaptive features and
/// does not fabricate a seven-element feature snapshot.
pub fn position_from_adaptive_entry(
    session_id: &str,
    venue: &str,
    symbol: &str,
    window_end_ms: i64,
    model_version: &str,
    signal: &Signal,
    mark_price: f64,
    observed_features: &[f64],
    risk: &PositionRiskConfig,
) -> Result<PositionRecord<7>, &'static str> {
    if !risk.validate()
        || session_id.trim().is_empty()
        || venue.trim().is_empty()
        || symbol.trim().is_empty()
        || window_end_ms <= 0
        || model_version.trim().is_empty()
        || !mark_price.is_finite()
        || mark_price <= 0.0
        || !signal.score.is_finite()
        || observed_features.is_empty()
        || observed_features.len() > 128
        || observed_features.iter().any(|value| !value.is_finite())
    {
        return Err("adaptive position features or risk configuration are invalid");
    }
    let side = match signal.decision {
        EngineDecision::Buy => PositionSide::Long,
        EngineDecision::Sell => PositionSide::Short,
        _ => return Err("only adaptive BUY or SELL decisions can open a position"),
    };
    Ok(PositionRecord {
        position_id: deterministic_position_id(session_id, window_end_ms, model_version),
        session_id: session_id.to_owned(),
        venue: venue.trim().to_ascii_lowercase(),
        symbol: symbol.trim().to_ascii_uppercase(),
        status: PositionStatus::Open,
        side,
        execution_mode: "decision_only".to_owned(),
        entry_price: mark_price,
        last_mark_price: mark_price,
        size: risk.position_size,
        entry_score: signal.score,
        s_entry: observed_features.to_vec(),
        entry_snapshot: Vec::new(),
        opened_at_ms: window_end_ms,
        stop_loss_bps: risk.stop_loss_bps,
        max_hold_ms: risk.max_hold_ms,
        exit_price: None,
        exit_snapshot: None,
        exit_reason: None,
        realized_pnl: None,
        closed_at_ms: None,
    })
}

pub fn dynamic_position_pnl_bps(position: &DynamicPositionRecord, mark_price: f64) -> Option<f64> {
    position_pnl_bps(position.side, position.entry_price, mark_price)
}

/// Hard-risk evaluation for adaptive positions uses the same independent
/// price/time/daily-loss controls as legacy positions, without requiring a
/// seven-dimensional entry state.
pub fn dynamic_hard_risk_exit_reason(
    position: &DynamicPositionRecord,
    mark_price: f64,
    now_ms: i64,
    daily_realized_loss_bps: Option<f64>,
    risk: &PositionRiskConfig,
) -> Result<Option<ExitReason>, &'static str> {
    if !position.validate()
        || !risk.validate()
        || !mark_price.is_finite()
        || mark_price <= 0.0
        || position.stop_loss_bps <= 0.0
        || position.max_hold_ms <= 0
    {
        return Err("adaptive position or hard-risk configuration is invalid");
    }
    if let Some(loss_bps) = daily_realized_loss_bps {
        if !loss_bps.is_finite() {
            return Err("daily realized loss input must be finite");
        }
        if loss_bps <= -risk.max_daily_loss_bps {
            return Ok(Some(ExitReason::HardRisk));
        }
    }
    if dynamic_position_pnl_bps(position, mark_price)
        .is_some_and(|pnl_bps| pnl_bps <= -position.stop_loss_bps)
    {
        return Ok(Some(ExitReason::HardRisk));
    }
    if now_ms.saturating_sub(position.opened_at_ms) >= position.max_hold_ms {
        return Ok(Some(ExitReason::HardRisk));
    }
    if daily_realized_loss_bps.is_none() {
        return Err(
            "daily realized loss input is unavailable; position lifecycle must fail closed",
        );
    }
    Ok(None)
}

pub fn position_pnl_bps(side: PositionSide, entry_price: f64, mark_price: f64) -> Option<f64> {
    if !entry_price.is_finite()
        || !mark_price.is_finite()
        || entry_price <= 0.0
        || mark_price <= 0.0
    {
        return None;
    }
    Some(match side {
        PositionSide::Long => (mark_price / entry_price - 1.0) * 10_000.0,
        PositionSide::Short => ((entry_price - mark_price) / entry_price) * 10_000.0,
    })
}

pub fn realized_position_pnl(
    side: PositionSide,
    entry_price: f64,
    exit_price: f64,
    size: f64,
) -> Option<f64> {
    if !entry_price.is_finite()
        || !exit_price.is_finite()
        || !size.is_finite()
        || entry_price <= 0.0
        || exit_price <= 0.0
        || size < 0.0
    {
        return None;
    }
    Some(match side {
        PositionSide::Long => (exit_price - entry_price) * size,
        PositionSide::Short => (entry_price - exit_price) * size,
    })
}

/// Hard risk is deliberately independent of model state and takes precedence
/// over every model-derived exit.
pub fn hard_risk_exit_reason<const D: usize>(
    position: &PositionRecord<D>,
    mark_price: f64,
    now_ms: i64,
    daily_realized_loss_bps: Option<f64>,
    risk: &PositionRiskConfig,
) -> Result<Option<ExitReason>, &'static str> {
    if !risk.validate()
        || !mark_price.is_finite()
        || mark_price <= 0.0
        || !position.entry_price.is_finite()
        || position.entry_price <= 0.0
        || !position.stop_loss_bps.is_finite()
        || position.stop_loss_bps <= 0.0
        || position.max_hold_ms <= 0
    {
        return Err("position or hard-risk configuration is invalid");
    }
    if let Some(loss_bps) = daily_realized_loss_bps {
        if !loss_bps.is_finite() {
            return Err("daily realized loss input must be finite");
        }
        if loss_bps <= -risk.max_daily_loss_bps {
            return Ok(Some(ExitReason::HardRisk));
        }
    }
    if position_pnl_bps(position.side, position.entry_price, mark_price)
        .is_some_and(|pnl_bps| pnl_bps <= -position.stop_loss_bps)
    {
        return Ok(Some(ExitReason::HardRisk));
    }
    if now_ms.saturating_sub(position.opened_at_ms) >= position.max_hold_ms {
        return Ok(Some(ExitReason::HardRisk));
    }
    if daily_realized_loss_bps.is_none() {
        return Err(
            "daily realized loss input is unavailable; position lifecycle must fail closed",
        );
    }
    Ok(None)
}

/// Model-derived exits are evaluated only after hard risk has returned no exit.
/// The learned-state engine signal controls opposite-trigger exits; live state
/// cannot override the learned-state exit rule.
pub fn model_exit_reason<const D: usize>(
    position: &PositionRecord<D>,
    learned_signal: &Signal,
    current_learned_state: &[f64],
    risk: &PositionRiskConfig,
) -> Result<Option<ExitReason>, &'static str> {
    if !risk.validate()
        || position.s_entry.len() != D
        || current_learned_state.len() != D
        || position
            .s_entry
            .iter()
            .chain(current_learned_state)
            .any(|value| !value.is_finite())
    {
        return Err("position relationship state or risk configuration is invalid");
    }
    let opposite_trigger = match position.side {
        PositionSide::Long => {
            matches!(
                learned_signal.decision,
                EngineDecision::Sell | EngineDecision::Close
            )
        }
        PositionSide::Short => {
            matches!(
                learned_signal.decision,
                EngineDecision::Buy | EngineDecision::Close
            )
        }
    };
    if opposite_trigger {
        return Ok(Some(ExitReason::OppositeTrigger));
    }
    let angle = relationship_angle(&position.s_entry, current_learned_state)
        .ok_or("position relationship angle could not be evaluated")?;
    if angle >= risk.max_relationship_angle_radians {
        return Ok(Some(ExitReason::Decay));
    }
    Ok(None)
}

/// The single exit evaluator enforces hard-risk-first ordering on every tick.
pub fn evaluate_position_exit<const D: usize>(
    position: &PositionRecord<D>,
    mark_price: f64,
    now_ms: i64,
    daily_realized_loss_bps: Option<f64>,
    learned_signal: &Signal,
    current_learned_state: &[f64],
    risk: &PositionRiskConfig,
) -> Result<Option<ExitReason>, &'static str> {
    if let Some(reason) =
        hard_risk_exit_reason(position, mark_price, now_ms, daily_realized_loss_bps, risk)?
    {
        return Ok(Some(reason));
    }
    model_exit_reason(position, learned_signal, current_learned_state, risk)
}

pub fn weighted_entry_signal(
    learned: &Signal,
    live: &Signal,
    engine: &EngineConfig,
    config: &StatePacedConfig,
) -> Result<(Signal, WeightedEntryTrace), &'static str> {
    if !learned.score.is_finite()
        || !live.score.is_finite()
        || !learned.angle_radians.is_finite()
        || !engine.signal_threshold.is_finite()
        || !engine.max_angle_radians.is_finite()
    {
        return Err("weighted entry inputs must be finite");
    }
    let entry_score = config.learned_weight * learned.score + config.live_weight * live.score;
    if !entry_score.is_finite() {
        return Err("weighted entry score is not finite");
    }

    // Preserve the existing angular trigger against S_learned. Only the scalar
    // score is blended; no seven-force math is repeated or modified here.
    let angular_trigger_passed = if entry_score > 0.0 {
        learned.angle_radians <= engine.max_angle_radians
    } else if entry_score < 0.0 {
        (std::f64::consts::PI - learned.angle_radians) <= engine.max_angle_radians
    } else {
        false
    };
    let spread_present = learned.diagnostics.spread_present && live.diagnostics.spread_present;
    let spread_within_limit =
        learned.diagnostics.spread_within_limit && live.diagnostics.spread_within_limit;
    let spread_fresh = learned.diagnostics.spread_fresh && live.diagnostics.spread_fresh;
    let alignment_passed = learned.diagnostics.alignment_passed;
    let magnitude_passed = entry_score.abs() >= engine.signal_threshold;
    let flat_vector = learned.active_force_count == 0;

    let decision = if !spread_present || !spread_within_limit || !spread_fresh || flat_vector {
        EngineDecision::Wait
    } else if magnitude_passed && alignment_passed && angular_trigger_passed && entry_score > 0.0 {
        EngineDecision::Buy
    } else if magnitude_passed && alignment_passed && angular_trigger_passed && entry_score < 0.0 {
        EngineDecision::Sell
    } else {
        EngineDecision::Wait
    };
    let reject_reason = match decision {
        EngineDecision::Buy | EngineDecision::Sell => None,
        EngineDecision::Close => Some(RejectReason::Misaligned),
        EngineDecision::Wait if !spread_present || !spread_within_limit => {
            Some(RejectReason::SpreadMissingOrWide)
        }
        EngineDecision::Wait if !spread_fresh => Some(RejectReason::SpreadStale),
        EngineDecision::Wait if flat_vector => Some(RejectReason::FlatVector),
        EngineDecision::Wait
            if !magnitude_passed && !(alignment_passed && angular_trigger_passed) =>
        {
            Some(RejectReason::Both)
        }
        EngineDecision::Wait if !magnitude_passed => Some(RejectReason::LowMagnitude),
        EngineDecision::Wait => Some(RejectReason::Misaligned),
    };

    let mut signal = learned.clone();
    signal.score = entry_score;
    signal.magnitude = entry_score.abs();
    signal.decision_vector = [entry_score.max(0.0), (-entry_score).max(0.0)];
    signal.decision = decision;
    signal.action = match decision {
        EngineDecision::Buy => "buy",
        EngineDecision::Sell => "sell",
        EngineDecision::Close => "close",
        EngineDecision::Wait => "wait",
    }
    .to_owned();
    signal.diagnostics.spread_present = spread_present;
    signal.diagnostics.spread_within_limit = spread_within_limit;
    signal.diagnostics.spread_fresh = spread_fresh;
    signal.diagnostics.alignment_passed = alignment_passed;
    signal.diagnostics.magnitude_passed = magnitude_passed;
    signal.diagnostics.angle_passed = angular_trigger_passed;
    signal.diagnostics.signal_threshold = engine.signal_threshold;
    signal.diagnostics.alignment_threshold = engine.min_alignment;
    signal.diagnostics.angle_limit_radians = engine.max_angle_radians;
    signal.reject_reason = reject_reason;
    signal.rationale = match decision {
        EngineDecision::Buy | EngineDecision::Sell => format!(
            "State-paced entry score {:.6} passed the existing learned-state angular trigger.",
            entry_score
        ),
        EngineDecision::Wait => format!(
            "WAIT: state-paced entry score {:.6} did not pass the existing spread, magnitude, alignment and learned-state angular gates.",
            entry_score
        ),
        EngineDecision::Close => "CLOSE is reserved for the position lifecycle.".to_owned(),
    };

    let trace = WeightedEntryTrace {
        entry_score,
        learned_score: learned.score,
        live_score: live.score,
        learned_weight: config.learned_weight,
        live_weight: config.live_weight,
        angular_trigger_radians: learned.angle_radians,
        angular_trigger_threshold_radians: engine.max_angle_radians,
        angular_trigger_passed,
        angular_trigger_source: "S_learned".to_owned(),
    };
    Ok((signal, trace))
}

pub fn relationship_angle(left: &[f64], right: &[f64]) -> Option<f64> {
    if left.is_empty()
        || left.len() != right.len()
        || left
            .iter()
            .chain(right.iter())
            .any(|value| !value.is_finite())
    {
        return None;
    }
    let dot = left.iter().zip(right).map(|(a, b)| a * b).sum::<f64>();
    let left_norm = left.iter().map(|value| value * value).sum::<f64>().sqrt();
    let right_norm = right.iter().map(|value| value * value).sum::<f64>().sqrt();
    if left_norm <= f64::EPSILON || right_norm <= f64::EPSILON {
        return None;
    }
    Some((dot / (left_norm * right_norm)).clamp(-1.0, 1.0).acos())
}

pub async fn load_open_position(
    collection: &Collection<Document>,
    session_id: &str,
) -> Result<Option<PositionRecord<7>>, String> {
    let Some(mut document) = collection
        .find_one(
            doc! {
                "session_id": session_id,
                "status": "open",
                "position_model": { "$ne": "adaptive_dynamic_v1" }
            },
            None,
        )
        .await
        .map_err(|error| format!("open position lookup failed: {error}"))?
    else {
        return Ok(None);
    };
    document.remove("_id");
    mongodb::bson::from_document(document)
        .map(Some)
        .map_err(|error| format!("stored open position is invalid: {error}"))
}

/// Open positions are insert-once; closing is a conditional open→closed update.
/// Replays cannot reopen a closed position or overwrite its exit evidence.
pub async fn persist_position_state(
    collection: &Collection<Document>,
    position: &PositionRecord<7>,
) -> Result<bool, String> {
    let mut document = mongodb::bson::to_document(position).map_err(|error| error.to_string())?;
    document.remove("_id");
    if position.status == PositionStatus::Open {
        let result = collection
            .update_one(
                doc! { "position_id": &position.position_id },
                doc! { "$setOnInsert": document },
                UpdateOptions::builder().upsert(true).build(),
            )
            .await
            .map_err(|error| format!("position insert-once persistence failed: {error}"))?;
        return Ok(result.upserted_id.is_some());
    }
    let result = collection
        .update_one(
            doc! { "position_id": &position.position_id, "status": "open" },
            doc! { "$set": document },
            None,
        )
        .await
        .map_err(|error| format!("position close update failed: {error}"))?;
    if result.modified_count > 0 {
        return Ok(true);
    }
    let existing = collection
        .find_one(doc! { "position_id": &position.position_id }, None)
        .await
        .map_err(|error| format!("position idempotency lookup failed: {error}"))?;
    match existing {
        Some(existing) if existing.get_str("status").ok() == Some("closed") => Ok(false),
        _ => Err("position close found no matching open position".to_owned()),
    }
}

pub async fn load_open_dynamic_position(
    collection: &Collection<Document>,
    session_id: &str,
) -> Result<Option<DynamicPositionRecord>, String> {
    let Some(mut document) = collection
        .find_one(
            doc! {
                "session_id": session_id,
                "status": "open",
                "position_model": "adaptive_dynamic_v1"
            },
            None,
        )
        .await
        .map_err(|error| format!("adaptive open position lookup failed: {error}"))?
    else {
        return Ok(None);
    };
    document.remove("_id");
    let position: DynamicPositionRecord = mongodb::bson::from_document(document)
        .map_err(|error| format!("stored adaptive position is invalid: {error}"))?;
    if !position.validate() {
        return Err("stored adaptive position failed schema validation".to_owned());
    }
    Ok(Some(position))
}

pub async fn persist_dynamic_position_state(
    collection: &Collection<Document>,
    position: &DynamicPositionRecord,
) -> Result<bool, String> {
    if !position.validate() {
        return Err("adaptive position failed schema validation".to_owned());
    }
    let mut document = mongodb::bson::to_document(position).map_err(|error| error.to_string())?;
    document.insert("position_model", "adaptive_dynamic_v1");
    document.remove("_id");
    if position.status == PositionStatus::Open {
        let result = collection
            .update_one(
                doc! { "position_id": &position.position_id },
                doc! { "$setOnInsert": document },
                UpdateOptions::builder().upsert(true).build(),
            )
            .await
            .map_err(|error| {
                format!("adaptive position insert-once persistence failed: {error}")
            })?;
        return Ok(result.upserted_id.is_some());
    }
    let result = collection.update_one(
        doc! { "position_id": &position.position_id, "status": "open", "position_model": "adaptive_dynamic_v1" },
        doc! { "$set": document },
        None,
    ).await.map_err(|error| format!("adaptive position close update failed: {error}"))?;
    if result.modified_count > 0 {
        return Ok(true);
    }
    let existing = collection
        .find_one(doc! { "position_id": &position.position_id }, None)
        .await
        .map_err(|error| format!("adaptive position idempotency lookup failed: {error}"))?;
    match existing {
        Some(existing) if existing.get_str("status").ok() == Some("closed") => Ok(false),
        _ => Err("adaptive position close found no matching open position".to_owned()),
    }
}

/// Load and validate every unexpired active-session checkpoint before the
/// server begins accepting new events. Corrupt checkpoints fail closed rather
/// than silently discarding resumable state.
pub async fn load_active_session_checkpoints(
    collection: &Collection<Document>,
    decisions: &Collection<Document>,
    positions: &Collection<Document>,
    max_active_sessions: usize,
) -> Result<std::collections::HashMap<String, V1SessionState>, String> {
    use futures_util::TryStreamExt;
    if max_active_sessions == 0 {
        return Err("max_active_sessions must be positive".to_owned());
    }
    let now = mongodb::bson::DateTime::from_millis(chrono::Utc::now().timestamp_millis());
    let limit = i64::try_from(max_active_sessions)
        .map_err(|_| "max_active_sessions exceeds the supported range".to_owned())?
        .saturating_add(1);
    // The expiry predicate uses the checkpoint TTL index; the cursor itself
    // is capped at max_active_sessions + 1 before materializing any state.
    let options = FindOptions::builder().limit(limit).build();
    let mut cursor = collection
        .find(doc! { "expires_at": { "$gt": now } }, options)
        .await
        .map_err(|error| format!("open session checkpoint recovery cursor failed: {error}"))?;
    // Materialize at most max_active_sessions + 1 compact checkpoints first.
    // If the cap is exceeded, fail startup before replaying any pending writes.
    let mut checkpoints = Vec::with_capacity(max_active_sessions);
    let mut checkpoint_ids = std::collections::HashSet::new();
    while let Some(mut document) = cursor
        .try_next()
        .await
        .map_err(|error| format!("read session checkpoint failed: {error}"))?
    {
        document.remove("_id");
        let mut checkpoint: SessionCheckpoint<7> = mongodb::bson::from_document(document)
            .map_err(|error| format!("decode session checkpoint failed: {error}"))?;
        if checkpoint.checkpoint_revision < 0 {
            return Err("session checkpoint revision is negative".to_owned());
        }
        // The checkpoint envelope is authoritative for the last durable write,
        // including checkpoints created before last_checkpoint_at_ms existed.
        checkpoint.state.last_checkpoint_at_ms = checkpoint.updated_at_ms;
        if checkpoint.session_id != checkpoint.state.session_id {
            return Err("session checkpoint identity mismatch".to_owned());
        }
        checkpoint
            .state
            .validate()
            .map_err(|error| format!("invalid session checkpoint: {error}"))?;
        if !checkpoint_ids.insert(checkpoint.session_id.clone()) {
            return Err("duplicate active session checkpoint identity".to_owned());
        }
        checkpoints.push(checkpoint);
        if checkpoints.len() > max_active_sessions {
            return Err(format!(
                "active session checkpoints exceed configured max_active_sessions ({max_active_sessions}); increase the bounded limit or resolve stale checkpoints before startup"
            ));
        }
    }

    let mut sessions = std::collections::HashMap::with_capacity(checkpoints.len());
    for mut checkpoint in checkpoints {
        let mut checkpoint_changed = false;
        if let Some(position) = checkpoint.state.pending_position.clone() {
            persist_position_state(positions, &position).await?;
            checkpoint.state.pending_position = None;
            checkpoint_changed = true;
        }
        if let Some(pending) = checkpoint.state.pending_decision.clone() {
            persist_decision_once(decisions, &pending).await?;
            checkpoint.state.pending_decision = None;
            checkpoint_changed = true;
        }
        if checkpoint_changed {
            save_session_checkpoint(collection, &checkpoint).await?;
        }
        sessions.insert(checkpoint.session_id.clone(), checkpoint.state);
    }
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adaptive_position_records_preserve_variable_dimensions_without_padding() {
        for dimensions in [3usize, 12] {
            let fingerprint = format!("position-schema-{dimensions}");
            let keys = (0..dimensions)
                .map(|index| format!("feature_{index}"))
                .collect::<Vec<_>>();
            let values = (0..dimensions)
                .map(|index| Some(index as f64 / 10.0))
                .collect::<Vec<_>>();
            let contributions = (0..dimensions)
                .map(|index| index as f64 / 100.0)
                .collect::<Vec<_>>();
            let window = DynamicPositionWindow {
                schema_fingerprint: fingerprint.clone(),
                dimension_count: dimensions,
                feature_keys: keys,
                feature_values: values,
                directional_contributions: contributions,
                window_start_ms: 1_000,
                window_end_ms: 301_000,
                observed_at_ms: 300_000,
            };
            let position = DynamicPositionRecord {
                position_id: format!("position-{dimensions}"),
                session_id: "session".to_owned(),
                venue: "venue".to_owned(),
                symbol: "instrument".to_owned(),
                status: PositionStatus::Open,
                side: PositionSide::Long,
                execution_mode: "paper".to_owned(),
                entry_price: 100.0,
                last_mark_price: 101.0,
                size: 0.5,
                entry_score: 0.7,
                schema_fingerprint: fingerprint,
                entry_features: (0..dimensions).map(|index| index as f64).collect(),
                entry_snapshot: vec![window],
                opened_at_ms: 300_000,
                stop_loss_bps: 50.0,
                max_hold_ms: 60_000,
                exit_price: None,
                exit_snapshot: None,
                exit_reason: None,
                realized_pnl: None,
                closed_at_ms: None,
            };
            assert!(position.validate());
            assert_eq!(position.entry_features.len(), dimensions);
            assert_eq!(position.entry_snapshot[0].dimension_count, dimensions);
            let bson = mongodb::bson::to_document(&position).unwrap();
            let restored: DynamicPositionRecord = mongodb::bson::from_document(bson).unwrap();
            assert_eq!(restored, position);
        }
    }

    #[test]
    fn adaptive_position_hard_risk_is_dimension_independent_and_fails_closed() {
        let position = DynamicPositionRecord {
            position_id: "risk-position".to_owned(),
            session_id: "risk-session".to_owned(),
            venue: "venue".to_owned(),
            symbol: "instrument".to_owned(),
            status: PositionStatus::Open,
            side: PositionSide::Long,
            execution_mode: "decision_only".to_owned(),
            entry_price: 100.0,
            last_mark_price: 100.0,
            size: 1.0,
            entry_score: 0.8,
            schema_fingerprint: "risk-schema".to_owned(),
            entry_features: vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9],
            entry_snapshot: vec![],
            opened_at_ms: 1_000,
            stop_loss_bps: 50.0,
            max_hold_ms: 60_000,
            exit_price: None,
            exit_snapshot: None,
            exit_reason: None,
            realized_pnl: None,
            closed_at_ms: None,
        };
        let risk = PositionRiskConfig {
            stop_loss_bps: 50.0,
            max_hold_ms: 60_000,
            max_daily_loss_bps: 500.0,
            max_relationship_angle_radians: 1.0,
            position_size: 1.0,
        };
        assert_eq!(
            dynamic_hard_risk_exit_reason(&position, 99.0, 2_000, Some(0.0), &risk).unwrap(),
            Some(ExitReason::HardRisk)
        );
        assert_eq!(
            dynamic_hard_risk_exit_reason(&position, 100.0, 62_000, Some(0.0), &risk).unwrap(),
            Some(ExitReason::HardRisk)
        );
        assert!(dynamic_hard_risk_exit_reason(&position, 100.0, 2_000, None, &risk).is_err());
    }

    #[test]
    fn adaptive_position_rejects_mixed_schema_or_dimension_snapshots() {
        let window = DynamicPositionWindow {
            schema_fingerprint: "schema-a".to_owned(),
            dimension_count: 2,
            feature_keys: vec!["a".to_owned(), "b".to_owned()],
            feature_values: vec![Some(1.0), Some(2.0)],
            directional_contributions: vec![0.1, -0.2],
            window_start_ms: 0,
            window_end_ms: 300_000,
            observed_at_ms: 10,
        };
        let position = DynamicPositionRecord {
            position_id: "position".to_owned(),
            session_id: "session".to_owned(),
            venue: "venue".to_owned(),
            symbol: "symbol".to_owned(),
            status: PositionStatus::Open,
            side: PositionSide::Long,
            execution_mode: "paper".to_owned(),
            entry_price: 100.0,
            last_mark_price: 100.0,
            size: 1.0,
            entry_score: 0.5,
            schema_fingerprint: "schema-a".to_owned(),
            entry_features: vec![1.0, 2.0],
            entry_snapshot: vec![window],
            opened_at_ms: 10,
            stop_loss_bps: 50.0,
            max_hold_ms: 60_000,
            exit_price: None,
            exit_snapshot: None,
            exit_reason: None,
            realized_pnl: None,
            closed_at_ms: None,
        };
        assert!(position.validate());
        let mut invalid = position.clone();
        invalid.schema_fingerprint = "schema-b".to_owned();
        assert!(!invalid.validate());
    }

    fn summary(start: i64, valid: bool) -> V1WindowSummary {
        WindowSummary {
            schema_version: WINDOW_SCHEMA_VERSION,
            dimension_count: 7,
            n: 30,
            mean: vec![0.0; 7],
            co_moment: vec![0.0; 49],
            buy_pressure: 15,
            sell_pressure: 15,
            window_start_ms: start,
            window_end_ms: start + DEFAULT_WINDOW_MS,
            first_observation_ms: Some(start + 1),
            last_observation_ms: Some(start + 2),
            max_feed_gap_ms: 0,
            valid,
        }
    }
    #[test]
    fn runtime_accumulator_supports_market_schemas_below_and_above_seven() {
        for dimensions in [2usize, 4, 12] {
            let mut accumulator = DynamicMomentAccumulator::new(
                format!("schema-{dimensions}"),
                dimensions,
                1_000,
                301_000,
            )
            .unwrap();
            let values = (0..dimensions)
                .map(|i| (i as f64 + 1.0) * 0.25)
                .collect::<Vec<_>>();
            accumulator.update(1_100, &values, FlowSide::Buy).unwrap();
            let second = values.iter().map(|v| v * 2.0).collect::<Vec<_>>();
            accumulator.update(1_200, &second, FlowSide::Sell).unwrap();
            assert_eq!(accumulator.mean.len(), dimensions);
            assert_eq!(accumulator.co_moment.len(), dimensions * dimensions);
            assert_eq!(accumulator.n, 2);

            let checkpoint = accumulator.checkpoint();
            let restored = DynamicMomentAccumulator::from_checkpoint(
                &checkpoint,
                &format!("schema-{dimensions}"),
                dimensions,
                301_000,
            )
            .unwrap();
            assert_eq!(restored, accumulator);
            let summary = restored.summary(2, 10_000);
            assert!(summary.valid);
            assert_eq!(summary.dimension_count, dimensions);

            let mut ring =
                DynamicWindowRing::new(2, format!("schema-{dimensions}"), dimensions).unwrap();
            ring.push(summary).unwrap();
            assert_eq!(ring.valid_window_count(), 1);
        }
    }

    #[test]
    fn dynamic_ring_accepts_overlapping_rolling_windows_in_time_order() {
        let mut ring = DynamicWindowRing::new(3, "rolling-schema", 2).unwrap();
        for (start, cutoff) in [(0_i64, 300_000_i64), (60_000, 360_000), (120_000, 420_000)] {
            let mut accumulator =
                DynamicMomentAccumulator::new("rolling-schema", 2, start, cutoff + 1).unwrap();
            accumulator
                .update(cutoff, &[0.1, -0.2], FlowSide::Neutral)
                .unwrap();
            ring.push(accumulator.summary(1, 10_000)).unwrap();
        }
        assert_eq!(ring.windows.len(), 3);
        assert_eq!(ring.valid_window_count(), 3);
    }

    #[test]
    fn runtime_accumulator_rejects_wrong_dimensions_and_schema_restore() {
        let mut accumulator = DynamicMomentAccumulator::new("forex-schema", 3, 0, 300_000).unwrap();
        assert!(accumulator
            .update(1, &[1.0, 2.0], FlowSide::Neutral)
            .is_err());
        assert!(accumulator
            .update(1, &[1.0, f64::NAN, 3.0], FlowSide::Neutral)
            .is_err());
        let checkpoint = accumulator.checkpoint();
        assert!(
            DynamicMomentAccumulator::from_checkpoint(&checkpoint, "other-schema", 3, 300_000)
                .is_err()
        );
        assert!(
            DynamicMomentAccumulator::from_checkpoint(&checkpoint, "forex-schema", 7, 300_000)
                .is_err()
        );
        assert!(DynamicWindowRing::new(2, "empty-schema", 0).is_err());
    }

    #[test]
    fn dynamic_window_ring_rejects_cross_schema_and_out_of_order_windows() {
        let mut ring = DynamicWindowRing::new(3, "equity-schema", 2).unwrap();
        let mut accumulator =
            DynamicMomentAccumulator::new("equity-schema", 2, 0, 300_000).unwrap();
        accumulator.update(10, &[1.0, 2.0], FlowSide::Buy).unwrap();
        let first = accumulator.summary(1, 10_000);
        ring.push(first.clone()).unwrap();
        assert!(ring.push(first).is_err());

        let mut foreign =
            DynamicMomentAccumulator::new("other-schema", 2, 300_000, 600_000).unwrap();
        foreign
            .update(300_010, &[1.0, 2.0], FlowSide::Sell)
            .unwrap();
        assert!(ring.push(foreign.summary(1, 10_000)).is_err());
    }

    #[test]
    fn ring_is_bounded_and_counts_only_valid_dimensionally_correct_windows() {
        let mut ring = WindowRing::<7> {
            capacity: 2,
            windows: VecDeque::new(),
        };
        ring.push(summary(0, true));
        ring.push(summary(DEFAULT_WINDOW_MS, false));
        ring.push(summary(2 * DEFAULT_WINDOW_MS, true));
        assert_eq!(ring.windows.len(), 2);
        assert_eq!(ring.valid_window_count(), 1);
        assert!(ring.windows.back().unwrap().has_expected_dimensions());
    }
    #[test]
    fn active_session_reservation_enforces_capacity_atomically() {
        let mut sessions = HashMap::new();
        assert!(reserve_session_slot(&mut sessions, "one".to_owned(), 1, 2));
        assert!(reserve_session_slot(&mut sessions, "two".to_owned(), 2, 2));
        assert!(!reserve_session_slot(
            &mut sessions,
            "three".to_owned(),
            3,
            2
        ));
        assert_eq!(sessions.len(), 2);
        // A retry for an already-admitted key is not rejected or double-counted.
        assert!(reserve_session_slot(&mut sessions, "one".to_owned(), 99, 2));
        assert_eq!(sessions.get("one"), Some(&1));
    }

    #[test]
    fn default_config_is_valid_and_weights_sum_to_one_without_enabling_positions() {
        let config = StatePacedConfig::default();
        assert!(config.validate());
        assert!((config.learned_weight + config.live_weight - 1.0).abs() < 1e-12);
        assert!(config.position_risk.is_none());
    }
    #[test]
    fn invalid_configuration_is_rejected() {
        let mut config = StatePacedConfig::default();
        config.min_valid_windows = config.ring_capacity + 1;
        assert!(!config.validate());
    }

    fn close(left: f64, right: f64, tolerance: f64) {
        assert!((left - right).abs() <= tolerance, "{left} != {right}");
    }

    fn observation(index: usize) -> [f64; 3] {
        let x = index as f64;
        [
            (x * 0.17).sin(),
            (x * 0.071).cos() * 2.0,
            ((index % 11) as f64 - 5.0) / 7.0,
        ]
    }

    #[test]
    fn chan_merge_matches_single_pass_across_twelve_partitions() {
        let mut whole = MomentAccumulator::<3>::new(0, 10_000).unwrap();
        let mut pieces = Vec::new();
        for part in 0..12 {
            pieces.push(MomentAccumulator::<3>::new(0, 10_000).unwrap());
            for index in (part * 10)..((part + 1) * 10) {
                let values = observation(index);
                let side = if index % 2 == 0 {
                    FlowSide::Buy
                } else {
                    FlowSide::Sell
                };
                whole.update(index as i64 + 1, &values, side).unwrap();
                pieces[part]
                    .update(index as i64 + 1, &values, side)
                    .unwrap();
            }
        }
        let mut merged = pieces.remove(0);
        for piece in pieces {
            merged.merge(&piece).unwrap();
        }
        assert_eq!(merged.n, whole.n);
        assert_eq!(merged.buy_pressure, whole.buy_pressure);
        assert_eq!(merged.sell_pressure, whole.sell_pressure);
        for (left, right) in merged.mean.iter().zip(&whole.mean) {
            close(*left, *right, 1e-12);
        }
        for (left, right) in merged.co_moment.iter().zip(&whole.co_moment) {
            close(*left, *right, 1e-9);
        }
    }

    #[test]
    fn chan_merge_matches_single_pass_for_deterministic_random_splits() {
        let mut seed = 0x9e37_79b9_u64;
        let mut boundaries = vec![0usize];
        while *boundaries.last().unwrap() < 120 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let next = (boundaries.last().unwrap() + 1 + ((seed >> 32) as usize % 13)).min(120);
            boundaries.push(next);
        }
        let mut whole = MomentAccumulator::<3>::new(0, 10_000).unwrap();
        let mut parts = Vec::new();
        for pair in boundaries.windows(2) {
            let mut part = MomentAccumulator::<3>::new(0, 10_000).unwrap();
            for index in pair[0]..pair[1] {
                let values = observation(index);
                whole
                    .update(index as i64 + 1, &values, FlowSide::Neutral)
                    .unwrap();
                part.update(index as i64 + 1, &values, FlowSide::Neutral)
                    .unwrap();
            }
            parts.push(part);
        }
        let mut merged = parts.remove(0);
        for part in parts {
            merged.merge(&part).unwrap();
        }
        for (left, right) in merged.mean.iter().zip(&whole.mean) {
            close(*left, *right, 1e-11);
        }
        for (left, right) in merged.co_moment.iter().zip(&whole.co_moment) {
            close(*left, *right, 1e-8);
        }
    }

    #[test]
    fn welford_remains_stable_for_large_offsets() {
        let mut accumulator = MomentAccumulator::<1>::new(0, 10_000).unwrap();
        for index in 0..1_000 {
            let value = 1.0e12 + (index % 17) as f64 * 0.125;
            accumulator
                .update(index + 1, &[value], FlowSide::Neutral)
                .unwrap();
        }
        let variance = accumulator.co_moment[0] / (accumulator.n - 1) as f64;
        assert!(variance.is_finite());
        assert!(
            variance > 0.25 && variance < 0.40,
            "unexpected variance {variance}"
        );
    }

    #[test]
    fn checkpoint_round_trip_preserves_in_progress_moments() {
        let mut accumulator = MomentAccumulator::<2>::new(0, 10_000).unwrap();
        accumulator.update(10, &[1.0, 2.0], FlowSide::Buy).unwrap();
        accumulator.update(20, &[3.0, 4.0], FlowSide::Sell).unwrap();
        let checkpoint = accumulator.checkpoint();
        let restored = MomentAccumulator::from_checkpoint(&checkpoint, 10_000).unwrap();
        assert_eq!(restored, accumulator);
    }

    #[test]
    fn feed_gap_controls_window_validity() {
        let mut accumulator = MomentAccumulator::<1>::new(0, 100_000).unwrap();
        for index in 0..30 {
            accumulator
                .update(index * 2_000, &[index as f64], FlowSide::Neutral)
                .unwrap();
        }
        let summary = accumulator.summary(30, 1_000);
        assert!(!summary.valid);
        assert_eq!(summary.max_feed_gap_ms, 2_000);
    }

    #[test]
    fn exponential_decay_weights_oldest_windows_less() {
        let mut ring = WindowRing::<7>::default();
        for index in 0..12 {
            ring.push(summary(index * DEFAULT_WINDOW_MS, true));
        }
        let weights = ring.decay_weights(6.0).unwrap();
        assert_eq!(weights.len(), 12);
        close(*weights.last().unwrap(), 1.0, 1e-12);
        assert!(weights[0] < weights[5] && weights[5] < weights[11]);
        assert!(ring.decay_weights(0.0).is_none());
    }

    #[test]
    fn twelve_window_summaries_merge_to_the_single_pass_state() {
        let mut whole = MomentAccumulator::<3>::new(0, 12 * DEFAULT_WINDOW_MS).unwrap();
        let mut merged_summary: Option<WindowSummary<3>> = None;
        for window in 0..12 {
            let start = window as i64 * DEFAULT_WINDOW_MS;
            let end = start + DEFAULT_WINDOW_MS;
            let mut current = MomentAccumulator::<3>::new(start, end).unwrap();
            for offset in 0..10 {
                let index = window * 10 + offset;
                let timestamp = start + offset as i64 * 10_000 + 1;
                let values = observation(index);
                current
                    .update(timestamp, &values, FlowSide::Neutral)
                    .unwrap();
                whole.update(timestamp, &values, FlowSide::Neutral).unwrap();
            }
            let summary = current.summary(10, 30_000);
            merged_summary = Some(match merged_summary {
                Some(previous) => previous.merge(&summary).unwrap(),
                None => summary,
            });
        }
        let combined = merged_summary.unwrap();
        assert_eq!(combined.n, whole.n);
        for (left, right) in combined.mean.iter().zip(&whole.mean) {
            close(*left, *right, 1e-11);
        }
        for (left, right) in combined.co_moment.iter().zip(&whole.co_moment) {
            close(*left, *right, 1e-8);
        }
    }

    #[test]
    fn session_checkpoint_round_trips_mid_hour_state_and_completed_windows() {
        let mut ring = WindowRing::<7>::default();
        ring.push(summary(0, true));
        let mut partial =
            MomentAccumulator::<7>::new(DEFAULT_WINDOW_MS, 2 * DEFAULT_WINDOW_MS).unwrap();
        partial
            .update(DEFAULT_WINDOW_MS + 1, &[1.0; 7], FlowSide::Buy)
            .unwrap();
        partial
            .update(DEFAULT_WINDOW_MS + 2, &[2.0; 7], FlowSide::Sell)
            .unwrap();
        let state = SessionState {
            session_id: "session-1".to_owned(),
            venue: "binance_usdm".to_owned(),
            symbol: "BTCUSDT".to_owned(),
            started_at_ms: 0,
            rolling_state: crate::SymbolState {
                venue: "binance_usdm".to_owned(),
                symbol: "BTCUSDT".to_owned(),
                last_event_ts_ms: Some(DEFAULT_WINDOW_MS + 2),
                last_event_id: Some("event-2".to_owned()),
                last_event_venue: Some("binance_usdm".to_owned()),
                ..Default::default()
            },
            adaptive_state: None,
            ring,
            in_progress: partial.checkpoint(),
            last_committed_window_end_ms: Some(DEFAULT_WINDOW_MS),
            last_decision_id: Some("decision-1".to_owned()),
            last_checkpoint_at_ms: DEFAULT_WINDOW_MS + 2,
            pending_decision: None,
            pending_position: None,
            adaptive_ring: None,
            adaptive_in_progress: None,
            pending_adaptive_position: None,
        };
        let checkpoint = SessionCheckpoint {
            session_id: "session-1".to_owned(),
            state,
            updated_at_ms: DEFAULT_WINDOW_MS + 2,
            expires_at: mongodb::bson::DateTime::from_millis(86_400_000),
            checkpoint_revision: 4,
        };
        let encoded = mongodb::bson::to_document(&checkpoint).unwrap();
        let restored: SessionCheckpoint<7> = mongodb::bson::from_document(encoded).unwrap();
        assert_eq!(restored.checkpoint_revision, 4);
        assert_eq!(restored.state.last_checkpoint_at_ms, DEFAULT_WINDOW_MS + 2);
        assert_eq!(restored.state.ring.windows.len(), 1);

        let mut legacy_encoded = mongodb::bson::to_document(&checkpoint).unwrap();
        legacy_encoded.remove("checkpoint_revision");
        legacy_encoded
            .get_document_mut("state")
            .unwrap()
            .remove("last_checkpoint_at_ms");
        let legacy_restored: SessionCheckpoint<7> =
            mongodb::bson::from_document(legacy_encoded).unwrap();
        assert_eq!(legacy_restored.state.last_checkpoint_at_ms, 0);
        assert_eq!(legacy_restored.checkpoint_revision, 0);
        assert_eq!(restored.state.in_progress.n, 2);
        assert_eq!(
            restored.state.last_committed_window_end_ms,
            Some(DEFAULT_WINDOW_MS)
        );
        restored.state.validate().unwrap();
        let mut resumed =
            MomentAccumulator::from_checkpoint(&restored.state.in_progress, 2 * DEFAULT_WINDOW_MS)
                .unwrap();
        resumed
            .update(DEFAULT_WINDOW_MS + 3, &[3.0; 7], FlowSide::Buy)
            .unwrap();
        assert_eq!(resumed.n, 3);
        assert_eq!(resumed.buy_pressure, 2);
        assert_eq!(resumed.sell_pressure, 1);
    }

    #[test]
    fn decision_id_is_stable_across_restart_and_replay() {
        let first =
            deterministic_decision_id("session-a", "BTCUSDT", 900_000, DEFAULT_MODEL_VERSION);
        let replay =
            deterministic_decision_id("session-a", "BTCUSDT", 900_000, DEFAULT_MODEL_VERSION);
        let next_window =
            deterministic_decision_id("session-a", "BTCUSDT", 1_200_000, DEFAULT_MODEL_VERSION);
        assert_eq!(first, replay);
        assert_ne!(first, next_window);
    }

    #[test]
    fn pending_decision_must_match_checkpoint_session_cursor() {
        let accumulator = MomentAccumulator::<7>::new(0, DEFAULT_WINDOW_MS).unwrap();
        let decision = DecisionRecord {
            decision_id: "decision-pending".to_owned(),
            session_id: "session-pending".to_owned(),
            venue: "binance_usdm".to_owned(),
            symbol: "BTCUSDT".to_owned(),
            window_start_ms: 0,
            window_end_ms: DEFAULT_WINDOW_MS,
            model_version: DEFAULT_MODEL_VERSION.to_owned(),
            strategy_key: "qoin-vector-baseline".to_owned(),
            windows_used: Vec::new(),
            combined_state: vec![0.0; 7],
            decision: "WAIT".to_owned(),
            size: 0.0,
            trigger_angle: None,
            entry_trace: None,
            vector_trace: Some(serde_json::json!({
                "feature_names": ["order_flow_imbalance", "liquidity_imbalance"],
                "attention": [[0.5, 0.5], [0.4, 0.6]],
                "decision_vector": [0.7, 0.0]
            })),
            evidence_readiness: EvidenceReadiness::default(),
            risk_results: serde_json::json!({"passed": false}),
            order_id: None,
            position_id: None,
            created_at_ms: DEFAULT_WINDOW_MS,
        };
        let encoded = mongodb::bson::to_document(&decision)
            .expect("decision vector trace must serialize to BSON");
        let restored: DecisionRecord<7> = mongodb::bson::from_document(encoded)
            .expect("decision vector trace must deserialize from BSON");
        assert_eq!(restored.vector_trace, decision.vector_trace);

        let mut state = SessionState {
            session_id: "session-pending".to_owned(),
            venue: "binance_usdm".to_owned(),
            symbol: "BTCUSDT".to_owned(),
            started_at_ms: 0,
            rolling_state: crate::SymbolState {
                venue: "binance_usdm".to_owned(),
                symbol: "BTCUSDT".to_owned(),
                ..Default::default()
            },
            adaptive_state: None,
            ring: WindowRing::default(),
            in_progress: accumulator.checkpoint(),
            last_committed_window_end_ms: None,
            last_decision_id: Some(decision.decision_id.clone()),
            last_checkpoint_at_ms: 0,
            pending_decision: Some(decision),
            pending_position: None,
            adaptive_ring: None,
            adaptive_in_progress: None,
            pending_adaptive_position: None,
        };
        assert!(state.validate().is_ok());
        state.last_decision_id = Some("different-decision".to_owned());
        assert!(state.validate().is_err());
    }

    fn sample_position() -> PositionRecord<7> {
        PositionRecord {
            position_id: "position-1".to_owned(),
            session_id: "session-1".to_owned(),
            venue: "binance_usdm".to_owned(),
            symbol: "BTCUSDT".to_owned(),
            status: PositionStatus::Open,
            side: PositionSide::Long,
            execution_mode: "decision_only".to_owned(),
            entry_price: 100.0,
            last_mark_price: 100.0,
            size: 1.0,
            entry_score: 0.5,
            s_entry: vec![1.0; 7],
            entry_snapshot: Vec::new(),
            opened_at_ms: 1_000,
            stop_loss_bps: 100.0,
            max_hold_ms: 60_000,
            exit_price: None,
            exit_snapshot: None,
            exit_reason: None,
            realized_pnl: None,
            closed_at_ms: None,
        }
    }

    fn sample_engine_signal() -> Signal {
        qoin_vector_engine::decide(
            qoin_vector_engine::ForceObservation {
                ofi: 2.0,
                liquidity: 1.0,
                volatility: 0.2,
                funding: -0.5,
                open_interest_change: 1.0,
                liquidation_pressure: 0.5,
                basis: 0.0,
                spread_bps: Some(2.0),
                spread_age_ms: Some(0),
            },
            &EngineConfig::default(),
            false,
        )
        .unwrap()
    }

    fn sample_risk_config() -> PositionRiskConfig {
        PositionRiskConfig {
            stop_loss_bps: 100.0,
            max_hold_ms: 60_000,
            max_daily_loss_bps: 300.0,
            max_relationship_angle_radians: 0.75,
            position_size: 1.0,
        }
    }

    #[test]
    fn adaptive_positions_preserve_discovered_feature_dimensions() {
        let risk = sample_risk_config();
        for dimensions in [3usize, 12] {
            let mut signal = sample_engine_signal();
            signal.decision = EngineDecision::Buy;
            signal.action = "buy".to_owned();
            let features = (0..dimensions)
                .map(|index| index as f64 / 10.0)
                .collect::<Vec<_>>();
            let position = position_from_adaptive_entry(
                "adaptive-session",
                "binance_usdm",
                "BTCUSDT",
                300_000,
                "adaptive-mechanics-v1",
                &signal,
                50_000.0,
                &features,
                &risk,
            )
            .unwrap();
            assert_eq!(position.s_entry.len(), dimensions);
            assert!(position.entry_snapshot.is_empty());
            assert_eq!(position.execution_mode, "decision_only");
        }
    }

    #[test]
    fn position_entry_persists_learned_state_and_window_snapshot_without_order() {
        let risk = sample_risk_config();
        let mut signal = sample_engine_signal();
        signal.decision = EngineDecision::Buy;
        signal.action = "buy".to_owned();
        signal.score = 0.75;
        let windows = (0..DEFAULT_RING_CAPACITY)
            .map(|index| WindowSummary {
                schema_version: WINDOW_SCHEMA_VERSION,
                dimension_count: 7,
                n: if index < DEFAULT_MIN_VALID_WINDOWS {
                    DEFAULT_MIN_OBSERVATIONS
                } else {
                    DEFAULT_MIN_OBSERVATIONS - 1
                },
                mean: vec![index as f64; 7],
                co_moment: vec![0.0; 49],
                buy_pressure: 20,
                sell_pressure: 10,
                window_start_ms: index as i64 * DEFAULT_WINDOW_MS,
                window_end_ms: (index as i64 + 1) * DEFAULT_WINDOW_MS,
                first_observation_ms: Some(index as i64 * DEFAULT_WINDOW_MS + 1),
                last_observation_ms: Some((index as i64 + 1) * DEFAULT_WINDOW_MS - 1),
                max_feed_gap_ms: 1_000,
                valid: index < DEFAULT_MIN_VALID_WINDOWS,
            })
            .collect::<Vec<_>>();
        let learned_state = vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7];
        let position = position_from_entry(
            "session-entry",
            "BINANCE_USDM",
            "btcusdt",
            3_600_000,
            DEFAULT_MODEL_VERSION,
            &signal,
            100.25,
            &learned_state,
            &windows,
            &risk,
        )
        .unwrap();

        assert_eq!(position.status, PositionStatus::Open);
        assert_eq!(position.side, PositionSide::Long);
        assert_eq!(position.execution_mode, "decision_only");
        assert_eq!(position.s_entry, learned_state);
        assert_eq!(position.entry_snapshot, windows);
        assert_eq!(position.entry_price, 100.25);
        assert_eq!(position.size, risk.position_size);
        assert!(position.exit_price.is_none());
        assert!(position.exit_reason.is_none());
    }

    #[test]
    fn session_checkpoint_validates_pending_position_identity_and_exit_evidence() {
        let accumulator = MomentAccumulator::<7>::new(0, DEFAULT_WINDOW_MS).unwrap();
        let mut state = SessionState {
            session_id: "session-1".to_owned(),
            venue: "binance_usdm".to_owned(),
            symbol: "BTCUSDT".to_owned(),
            started_at_ms: 0,
            rolling_state: crate::SymbolState {
                venue: "binance_usdm".to_owned(),
                symbol: "BTCUSDT".to_owned(),
                ..Default::default()
            },
            adaptive_state: None,
            ring: WindowRing::default(),
            in_progress: accumulator.checkpoint(),
            last_committed_window_end_ms: None,
            last_decision_id: None,
            last_checkpoint_at_ms: 0,
            pending_decision: None,
            pending_position: Some(sample_position()),
            adaptive_ring: None,
            adaptive_in_progress: None,
            pending_adaptive_position: None,
        };
        assert!(state.validate().is_ok());

        let mut invalid = sample_position();
        invalid.session_id = "another-session".to_owned();
        state.pending_position = Some(invalid);
        assert!(state.validate().is_err());

        let mut invalid_exit = sample_position();
        invalid_exit.status = PositionStatus::Closed;
        state.pending_position = Some(invalid_exit);
        assert!(state.validate().is_err());
    }

    #[test]
    fn position_entry_rejects_wait_and_incomplete_snapshots() {
        let risk = sample_risk_config();
        let mut signal = sample_engine_signal();
        signal.decision = EngineDecision::Wait;
        let windows = Vec::new();
        assert!(position_from_entry(
            "session-entry",
            "binance_usdm",
            "BTCUSDT",
            3_600_000,
            DEFAULT_MODEL_VERSION,
            &signal,
            100.0,
            &[0.0; 7],
            &windows,
            &risk,
        )
        .is_err());
    }

    #[test]
    fn hard_risk_overrides_model_state_and_missing_daily_loss_fails_closed() {
        let risk = sample_risk_config();
        assert!(risk.validate());
        let position = sample_position();
        assert_eq!(
            hard_risk_exit_reason(&position, 98.0, 2_000, None, &risk).unwrap(),
            Some(ExitReason::HardRisk)
        );
        assert_eq!(
            hard_risk_exit_reason(&position, 100.0, 62_000, None, &risk).unwrap(),
            Some(ExitReason::HardRisk)
        );
        assert_eq!(
            hard_risk_exit_reason(
                &position,
                100.0,
                2_000,
                Some(-risk.max_daily_loss_bps),
                &risk,
            )
            .unwrap(),
            Some(ExitReason::HardRisk)
        );
        assert!(hard_risk_exit_reason(&position, 100.0, 2_000, None, &risk).is_err());
        assert_eq!(
            hard_risk_exit_reason(&position, 100.0, 2_000, Some(0.0), &risk).unwrap(),
            None
        );
    }

    #[test]
    fn position_exit_order_is_hard_risk_then_opposite_trigger_then_decay() {
        let risk = sample_risk_config();
        let position = sample_position();
        let mut learned = sample_engine_signal();
        learned.decision = EngineDecision::Sell;
        let orthogonal_state = vec![1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0];

        // A stop loss wins even when the learned signal is already opposite.
        assert_eq!(
            evaluate_position_exit(
                &position,
                98.0,
                2_000,
                None,
                &learned,
                &orthogonal_state,
                &risk,
            )
            .unwrap(),
            Some(ExitReason::HardRisk)
        );

        // With hard risk clear, an opposite learned trigger wins over decay.
        assert_eq!(
            evaluate_position_exit(
                &position,
                100.0,
                2_000,
                Some(0.0),
                &learned,
                &orthogonal_state,
                &risk,
            )
            .unwrap(),
            Some(ExitReason::OppositeTrigger)
        );

        // Same-direction learned signal allows the relationship-decay exit.
        learned.decision = EngineDecision::Buy;
        assert_eq!(
            evaluate_position_exit(
                &position,
                100.0,
                2_000,
                Some(0.0),
                &learned,
                &orthogonal_state,
                &risk,
            )
            .unwrap(),
            Some(ExitReason::Decay)
        );

        // Similarity to S_entry and no hard risk means hold.
        assert_eq!(
            evaluate_position_exit(
                &position,
                100.0,
                2_000,
                Some(0.0),
                &learned,
                &position.s_entry,
                &risk,
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn weighted_entry_uses_twenty_eighty_scores_and_learned_angular_trigger() {
        let engine = EngineConfig::default();
        let mut config = StatePacedConfig::default();
        config.learned_weight = 0.20;
        config.live_weight = 0.80;
        let positive = qoin_vector_engine::decide(
            qoin_vector_engine::ForceObservation {
                ofi: 2.0,
                liquidity: 1.0,
                volatility: 0.2,
                funding: -0.5,
                open_interest_change: 1.0,
                liquidation_pressure: 0.5,
                basis: 0.0,
                spread_bps: Some(2.0),
                spread_age_ms: Some(0),
            },
            &engine,
            false,
        )
        .unwrap();
        let mut learned = positive.clone();
        learned.score = 0.10;
        let mut live = positive.clone();
        live.score = 0.80;

        let (signal, trace) = weighted_entry_signal(&learned, &live, &engine, &config).unwrap();
        close(trace.entry_score, 0.66, 1e-12);
        assert_eq!(signal.decision, EngineDecision::Buy);
        assert_eq!(trace.learned_weight, 0.20);
        assert_eq!(trace.live_weight, 0.80);
        assert!(trace.angular_trigger_passed);
        assert_eq!(trace.angular_trigger_source, "S_learned");

        // A live score that reverses the weighted sign cannot bypass the
        // learned-state angular trigger.
        live.score = -1.0;
        let (rejected, trace) = weighted_entry_signal(&learned, &live, &engine, &config).unwrap();
        assert_eq!(rejected.decision, EngineDecision::Wait);
        assert!(!trace.angular_trigger_passed);
    }

    #[test]
    fn position_risk_configuration_has_no_inferred_defaults() {
        let config = StatePacedConfig::default();
        assert!(config.position_risk.is_none());
        assert!(config.validate());
        let risk = PositionRiskConfig {
            stop_loss_bps: 100.0,
            max_hold_ms: 60_000,
            max_daily_loss_bps: 300.0,
            max_relationship_angle_radians: 0.75,
            position_size: 1.0,
        };
        assert!(risk.validate());
        let mut invalid = risk;
        invalid.position_size = 0.0;
        assert!(!invalid.validate());
    }

    #[test]
    fn position_pnl_and_relationship_angle_are_directional() {
        close(
            position_pnl_bps(PositionSide::Long, 100.0, 101.0).unwrap(),
            100.0,
            1e-9,
        );
        close(
            position_pnl_bps(PositionSide::Short, 100.0, 99.0).unwrap(),
            100.0,
            1e-9,
        );
        close(
            realized_position_pnl(PositionSide::Long, 100.0, 101.0, 2.0).unwrap(),
            2.0,
            1e-12,
        );
        close(
            realized_position_pnl(PositionSide::Short, 100.0, 101.0, 2.0).unwrap(),
            -2.0,
            1e-12,
        );
        close(
            relationship_angle(&[1.0, 0.0], &[1.0, 0.0]).unwrap(),
            0.0,
            1e-12,
        );
        close(
            relationship_angle(&[1.0, 0.0], &[0.0, 1.0]).unwrap(),
            std::f64::consts::FRAC_PI_2,
            1e-12,
        );
        assert!(relationship_angle(&[0.0, 0.0], &[1.0, 0.0]).is_none());
    }

    #[test]
    fn position_ids_are_stable_per_session_boundary() {
        assert_eq!(
            deterministic_position_id("session-1", 900_000, DEFAULT_MODEL_VERSION),
            deterministic_position_id("session-1", 900_000, DEFAULT_MODEL_VERSION),
        );
        assert_ne!(
            deterministic_position_id("session-1", 900_000, DEFAULT_MODEL_VERSION),
            deterministic_position_id("session-1", 1_200_000, DEFAULT_MODEL_VERSION),
        );
    }
}

#[cfg(test)]
mod evidence_readiness_record_tests {
    use super::{DecisionRecord, EvidenceReadiness};
    use crate::adaptive_mechanics::EvidenceReadinessReason;

    fn record_value() -> serde_json::Value {
        serde_json::json!({
            "decision_id":"decision-1",
            "session_id":"session-1",
            "venue":"venue-1",
            "symbol":"EURUSD",
            "window_start_ms":0,
            "window_end_ms":300000,
            "model_version":"qoin-state-paced-v1",
            "strategy_key":"qoin-vector-baseline",
            "windows_used":[],
            "combined_state":[],
            "decision":"WAIT",
            "size":0.0,
            "trigger_angle":null,
            "entry_trace":null,
            "vector_trace":null,
            "evidence_readiness":{
                "independent_observations":24,
                "pairwise_relationships":[],
                "maximum_pairwise_uncertainty":0.42,
                "relationship_stability":0.91,
                "stability_observations":8,
                "feature_coverage":1.0,
                "data_fresh":true,
                "ready":true,
                "reasons":[]
            },
            "risk_results":{},
            "order_id":null,
            "position_id":null,
            "created_at_ms":300000
        })
    }

    #[test]
    fn live_decision_record_persists_evidence_readiness() {
        let record: DecisionRecord<7> = serde_json::from_value(record_value()).unwrap();
        let encoded = serde_json::to_value(&record).unwrap();
        assert_eq!(
            encoded["evidence_readiness"]["independent_observations"],
            24
        );
        assert_eq!(encoded["evidence_readiness"]["ready"], true);
    }

    #[test]
    fn legacy_decision_record_defaults_to_explicit_not_ready_evidence() {
        let mut value = record_value();
        value.as_object_mut().unwrap().remove("evidence_readiness");
        let record: DecisionRecord<7> = serde_json::from_value(value).unwrap();
        assert_eq!(record.evidence_readiness, EvidenceReadiness::default());
        assert_eq!(
            record.evidence_readiness.reasons.first(),
            Some(&EvidenceReadinessReason::InsufficientObservations)
        );
    }
}
