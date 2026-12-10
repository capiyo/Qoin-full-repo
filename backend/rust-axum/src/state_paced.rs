//! Durable contracts for the state-paced engine.
//! Compact summaries and financial decisions only; no raw market-data rows.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const WINDOW_SCHEMA_VERSION: u16 = 1;
pub const DEFAULT_WINDOW_MS: i64 = 5 * 60 * 1_000;
pub const DEFAULT_RING_CAPACITY: usize = 12;
pub const DEFAULT_MIN_OBSERVATIONS: u64 = 30;
pub const DEFAULT_MIN_VALID_WINDOWS: usize = 8;
pub const DEFAULT_LEARNING_ONLY_MS: i64 = 60 * 60 * 1_000;
pub const DEFAULT_CHECKPOINT_TTL_SECONDS: u64 = 24 * 60 * 60;
pub const DEFAULT_BACKTEST_RETENTION: usize = 100;
pub const DEFAULT_MODEL_VERSION: &str = "qoin-state-paced-v1";

/// Mergeable sufficient statistics; co_moment is a row-major centered D×D matrix.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowSummary<const D: usize> {
    pub schema_version: u16, pub dimension_count: usize, pub n: u64, pub mean: Vec<f64>, pub co_moment: Vec<f64>,
    pub buy_pressure: u64, pub sell_pressure: u64, pub window_start_ms: i64,
    pub window_end_ms: i64, pub max_feed_gap_ms: i64, pub valid: bool,
}
impl<const D: usize> WindowSummary<D> {
    pub fn has_expected_dimensions(&self) -> bool { self.dimension_count == D && self.mean.len() == D && self.co_moment.len() == D.saturating_mul(D) }
}
pub type V1WindowSummary = WindowSummary<7>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WindowRing<const D: usize> { pub capacity: usize, pub windows: VecDeque<WindowSummary<D>> }
impl<const D: usize> Default for WindowRing<D> {
    fn default() -> Self { Self { capacity: DEFAULT_RING_CAPACITY, windows: VecDeque::with_capacity(DEFAULT_RING_CAPACITY) } }
}
impl<const D: usize> WindowRing<D> {
    pub fn push(&mut self, summary: WindowSummary<D>) {
        let capacity = self.capacity.max(1);
        while self.windows.len() >= capacity { self.windows.pop_front(); }
        self.windows.push_back(summary);
    }
    pub fn valid_window_count(&self) -> usize {
        self.windows.iter().filter(|window| window.valid && window.has_expected_dimensions()).count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AccumulatorCheckpoint<const D: usize> {
    pub dimension_count: usize, pub n: u64, pub mean: Vec<f64>, pub co_moment: Vec<f64>, pub buy_pressure: u64,
    pub sell_pressure: u64, pub window_start_ms: i64, pub last_observation_ms: Option<i64>,
    pub max_feed_gap_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionState<const D: usize> {
    pub session_id: String, pub symbol: String, pub started_at_ms: i64,
    pub ring: WindowRing<D>, pub in_progress: AccumulatorCheckpoint<D>,
    pub learning_only_until_ms: i64, pub last_committed_window_end_ms: Option<i64>,
    pub last_decision_id: Option<String>,
}
pub type V1SessionState = SessionState<7>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DecisionRecord<const D: usize> {
    pub decision_id: String, pub session_id: String, pub symbol: String,
    pub window_start_ms: i64, pub window_end_ms: i64, pub model_version: String,
    pub windows_used: Vec<WindowSummary<D>>, pub combined_state: Vec<f64>,
    pub decision: String, pub size: f64, pub trigger_angle: Option<f64>,
    pub risk_results: serde_json::Value, pub order_id: Option<String>, pub created_at_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PositionRecord<const D: usize> {
    pub position_id: String, pub session_id: String, pub symbol: String, pub status: PositionStatus,
    pub entry_price: f64, pub size: f64, pub s_entry: Vec<f64>,
    pub entry_snapshot: Vec<WindowSummary<D>>, pub opened_at_ms: i64,
    pub exit_price: Option<f64>, pub exit_snapshot: Option<Vec<WindowSummary<D>>>,
    pub exit_reason: Option<ExitReason>, pub realized_pnl: Option<f64>, pub closed_at_ms: Option<i64>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PositionStatus { Open, Closed }
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExitReason { HardRisk, OppositeTrigger, Decay }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionCheckpoint<const D: usize> {
    pub session_id: String, pub state: SessionState<D>, pub updated_at_ms: i64,
    pub expires_at: mongodb::bson::DateTime,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BacktestDataMode { TradeLevel, Proxy }
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BacktestRun {
    pub run_id: String, pub config: serde_json::Value, pub model_version: String,
    pub symbol: String, pub range_start_ms: i64, pub range_end_ms: i64,
    pub dataset_hash: String, pub data_mode: BacktestDataMode,
    pub aggregate_metrics: serde_json::Value, pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StatePacedConfig {
    pub window_ms: i64, pub ring_capacity: usize, pub min_observations: u64,
    pub min_valid_windows: usize, pub max_feed_gap_ms: i64, pub decay_half_life_windows: f64,
    pub learning_only_ms: i64, pub learned_weight: f64, pub live_weight: f64,
    pub checkpoint_ttl_seconds: u64, pub backtest_retention: usize,
}
impl Default for StatePacedConfig {
    fn default() -> Self {
        Self { window_ms: DEFAULT_WINDOW_MS, ring_capacity: DEFAULT_RING_CAPACITY,
            min_observations: DEFAULT_MIN_OBSERVATIONS, min_valid_windows: DEFAULT_MIN_VALID_WINDOWS,
            max_feed_gap_ms: 30_000, decay_half_life_windows: 6.0,
            learning_only_ms: DEFAULT_LEARNING_ONLY_MS, learned_weight: 0.20, live_weight: 0.80,
            checkpoint_ttl_seconds: DEFAULT_CHECKPOINT_TTL_SECONDS, backtest_retention: DEFAULT_BACKTEST_RETENTION }
    }
}
impl StatePacedConfig {
    pub fn validate(&self) -> bool {
        self.window_ms > 0 && self.ring_capacity > 0 && self.min_observations > 0
            && self.min_valid_windows > 0 && self.min_valid_windows <= self.ring_capacity
            && self.max_feed_gap_ms >= 0 && self.decay_half_life_windows.is_finite()
            && self.decay_half_life_windows > 0.0 && self.learning_only_ms >= 0
            && self.learned_weight.is_finite() && self.live_weight.is_finite()
            && self.learned_weight >= 0.0 && self.live_weight >= 0.0
            && (self.learned_weight + self.live_weight - 1.0).abs() <= 1e-9
            && self.checkpoint_ttl_seconds > 0 && self.backtest_retention > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn summary(start: i64, valid: bool) -> V1WindowSummary {
        WindowSummary { schema_version: WINDOW_SCHEMA_VERSION, dimension_count: 7, n: 30, mean: vec![0.0; 7],
            co_moment: vec![0.0; 49], buy_pressure: 15, sell_pressure: 15,
            window_start_ms: start, window_end_ms: start + DEFAULT_WINDOW_MS,
            max_feed_gap_ms: 0, valid }
    }
    #[test]
    fn ring_is_bounded_and_counts_only_valid_dimensionally_correct_windows() {
        let mut ring = WindowRing::<7> { capacity: 2, windows: VecDeque::new() };
        ring.push(summary(0, true)); ring.push(summary(DEFAULT_WINDOW_MS, false));
        ring.push(summary(2 * DEFAULT_WINDOW_MS, true));
        assert_eq!(ring.windows.len(), 2); assert_eq!(ring.valid_window_count(), 1);
        assert!(ring.windows.back().unwrap().has_expected_dimensions());
    }
    #[test]
    fn default_config_is_valid_and_weights_sum_to_one() {
        let config = StatePacedConfig::default(); assert!(config.validate());
        assert!((config.learned_weight + config.live_weight - 1.0).abs() < 1e-12);
    }
    #[test]
    fn invalid_configuration_is_rejected() {
        let mut config = StatePacedConfig::default(); config.min_valid_windows = config.ring_capacity + 1;
        assert!(!config.validate());
    }
}
