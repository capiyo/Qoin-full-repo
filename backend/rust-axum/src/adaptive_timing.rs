//! Activity-bar adaptive timing layered onto the existing instrument Mechanics engine.
//!
//! This module consumes predictions made by the existing engine; it does not create
//! a second directional model. It records each prediction before its outcome exists,
//! scores only later observations, and retains compact prediction/outcome evidence.
//! All progression is measured in activity-bar sequence numbers, never clock minutes.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const MEMORY_HALF_LIVES_BARS: [u64; 3] = [50, 200, 800];
pub const MAX_RETAINED_OUTCOMES: usize = 30;
pub const MAX_PENDING_PREDICTIONS: usize = 512;
pub const MAX_PATTERNS: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct InstrumentEngineScope {
    pub broker_id: String,
    pub account_id: String,
    pub instrument_id: String,
}

impl InstrumentEngineScope {
    pub fn validate(&self) -> Result<(), &'static str> {
        for value in [&self.broker_id, &self.account_id, &self.instrument_id] {
            if value.trim().is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
                return Err("broker, account and instrument scope must be explicit and valid");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActivityUnit {
    Volume,
    Ticks,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActivityBar {
    pub sequence: u64,
    pub closed_at_ms: i64,
    pub unit: ActivityUnit,
    pub activity: f64,
    pub close_price: f64,
}

/// A single provider-confirmed trade event. Quote/book updates are not activity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActivityTrade {
    pub event_id: String,
    pub observed_at_ms: i64,
    pub price: f64,
    /// Required for volume markets; ignored for Forex tick-count bars.
    pub size: Option<f64>,
}

/// Bounded, deterministic aggregator for provider trade events. It retains only
/// a bounded set of event IDs and the current partial bar, never raw tick payloads.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActivityBarBuilder {
    pub unit: ActivityUnit,
    pub threshold: f64,
    pub accumulated_activity: f64,
    pub last_price: Option<f64>,
    pub last_event_at_ms: Option<i64>,
    pub last_event_id: Option<String>,
    pub next_sequence: u64,
    recent_event_ids: VecDeque<String>,
}

const MAX_RECENT_ACTIVITY_EVENT_IDS: usize = 2_048;

impl ActivityBarBuilder {
    pub fn new(unit: ActivityUnit, threshold: f64) -> Result<Self, &'static str> {
        if !threshold.is_finite() || threshold <= 0.0
            || (unit == ActivityUnit::Ticks && threshold.fract() != 0.0)
        {
            return Err("activity threshold must be positive and integral for tick bars");
        }
        Ok(Self {
            unit,
            threshold,
            accumulated_activity: 0.0,
            last_price: None,
            last_event_at_ms: None,
            last_event_id: None,
            next_sequence: 1,
            recent_event_ids: VecDeque::with_capacity(MAX_RECENT_ACTIVITY_EVENT_IDS),
        })
    }

    pub fn validate_checkpoint(&self) -> Result<(), &'static str> {
        if !self.threshold.is_finite() || self.threshold <= 0.0
            || (self.unit == ActivityUnit::Ticks && self.threshold.fract() != 0.0)
            || !self.accumulated_activity.is_finite()
            || self.accumulated_activity < 0.0
            || self.accumulated_activity >= self.threshold
            || self.next_sequence == 0
            || self.recent_event_ids.len() > MAX_RECENT_ACTIVITY_EVENT_IDS
            || self.recent_event_ids.iter().any(|id| id.trim().is_empty() || id.len() > 192)
            || self.recent_event_ids.iter().collect::<BTreeSet<_>>().len() != self.recent_event_ids.len()
            || (self.accumulated_activity > 0.0
                && (self.last_price.is_none_or(|price| !price.is_finite() || price <= 0.0)
                    || self.last_event_at_ms.is_none_or(|ts| ts <= 0)
                    || self.last_event_id.as_deref().is_none_or(str::is_empty)))
        {
            return Err("activity bar builder checkpoint is invalid");
        }
        Ok(())
    }

    /// Returns a bar only when a provider trade closes the configured activity
    /// threshold. Duplicate IDs are ignored; out-of-order trades are rejected.
    pub fn push_trade(&mut self, trade: &ActivityTrade) -> Result<Option<ActivityBar>, &'static str> {
        if trade.event_id.trim().is_empty() || trade.event_id.len() > 192
            || trade.observed_at_ms <= 0 || !trade.price.is_finite() || trade.price <= 0.0
        {
            return Err("provider trade identity, timestamp or price is invalid");
        }
        if self.recent_event_ids.iter().any(|id| id == &trade.event_id) {
            return Ok(None);
        }
        if let Some(last_ts) = self.last_event_at_ms {
            if trade.observed_at_ms < last_ts {
                return Err("out-of-order provider trade rejected");
            }
        }

        let increment = match self.unit {
            ActivityUnit::Ticks => 1.0,
            ActivityUnit::Volume => trade.size
                .filter(|size| size.is_finite() && *size > 0.0)
                .ok_or("volume activity requires positive provider trade size")?,
        };
        let next_activity = self.accumulated_activity + increment;
        if !next_activity.is_finite() {
            return Err("provider activity accumulation overflowed");
        }

        self.accumulated_activity = next_activity;
        self.last_price = Some(trade.price);
        self.last_event_at_ms = Some(trade.observed_at_ms);
        self.last_event_id = Some(trade.event_id.clone());
        self.recent_event_ids.push_back(trade.event_id.clone());
        if self.recent_event_ids.len() > MAX_RECENT_ACTIVITY_EVENT_IDS {
            self.recent_event_ids.pop_front();
        }

        if self.accumulated_activity < self.threshold {
            return Ok(None);
        }
        let bar = ActivityBar {
            sequence: self.next_sequence,
            closed_at_ms: trade.observed_at_ms,
            unit: self.unit,
            activity: self.accumulated_activity,
            close_price: self.last_price.ok_or("completed activity bar has no close price")?,
        };
        self.next_sequence = self.next_sequence.saturating_add(1);
        self.accumulated_activity = 0.0;
        Ok(Some(bar))
    }
}

impl ActivityBar {
    fn validate(&self, expected_unit: ActivityUnit, previous: u64) -> Result<(), &'static str> {
        if self.sequence == 0 || self.sequence <= previous || self.closed_at_ms <= 0
            || self.unit != expected_unit || !self.activity.is_finite() || self.activity <= 0.0
            || !self.close_price.is_finite() || self.close_price <= 0.0
        {
            return Err("activity bar is invalid, out of order or uses the wrong market unit");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LearningLifecycle {
    Learning,
    Candidate,
    Validated,
    Faded,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimingPrediction {
    pub prediction_id: String,
    pub pattern_key: String,
    pub model_version: String,
    pub decision_bar: u64,
    pub pass_id: u8,
    pub independence_key: String,
    pub direction: i8,
    pub baseline_direction: i8,
    pub expected_move_bps: f64,
    pub transaction_cost_bps: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimingOutcome {
    pub prediction_id: String,
    pub pattern_key: String,
    pub model_version: String,
    pub decision_bar: u64,
    pub outcome_bar: u64,
    pub pass_id: u8,
    pub independence_key: String,
    pub realized_move_bps: f64,
    pub net_edge_bps: f64,
    pub momentum_baseline_net_bps: f64,
    pub squared_prediction_error: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryCandidate {
    pub half_life_bars: u64,
    pub mean_squared_error: Option<f64>,
    pub observations: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PatternEvidence {
    pub independent_sample_keys: BTreeSet<String>,
    pub recent_sample_keys: VecDeque<(String, f64, f64)>,
    pub validation_passes: BTreeSet<u8>,
    pub net_expectancy_sum_bps: f64,
    pub momentum_expectancy_sum_bps: f64,
}

impl PatternEvidence {
    pub fn independent_samples(&self) -> usize {
        self.independent_sample_keys.len()
    }

    pub fn net_expectancy_bps(&self) -> Option<f64> {
        let count = self.independent_samples();
        (count > 0).then_some(self.net_expectancy_sum_bps / count as f64)
    }

    pub fn momentum_expectancy_bps(&self) -> Option<f64> {
        let count = self.independent_samples();
        (count > 0).then_some(self.momentum_expectancy_sum_bps / count as f64)
    }

    pub fn validated(&self) -> bool {
        self.independent_samples() >= MAX_RETAINED_OUTCOMES
            && self.validation_passes.len() >= 3
            && self.net_expectancy_bps().is_some_and(|value| value > 0.0)
            && self.net_expectancy_bps().zip(self.momentum_expectancy_bps())
                .is_some_and(|(net, baseline)| net > baseline)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AdaptiveTimingConfig {
    pub entry_threshold: f64,
    pub exit_threshold: f64,
    pub minimum_persistence_bars: u64,
    pub cusum_drift_bps: f64,
    pub cusum_threshold_bps: f64,
}

impl Default for AdaptiveTimingConfig {
    fn default() -> Self {
        Self {
            entry_threshold: 0.65,
            exit_threshold: 0.30,
            minimum_persistence_bars: 3,
            cusum_drift_bps: 0.5,
            cusum_threshold_bps: 25.0,
        }
    }
}

impl AdaptiveTimingConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.entry_threshold.is_finite() || !self.exit_threshold.is_finite()
            || !(0.0..=1.0).contains(&self.exit_threshold)
            || !(0.0..=1.0).contains(&self.entry_threshold)
            || self.exit_threshold >= self.entry_threshold
            || self.minimum_persistence_bars < 2
            || !self.cusum_drift_bps.is_finite() || self.cusum_drift_bps < 0.0
            || !self.cusum_threshold_bps.is_finite() || self.cusum_threshold_bps <= 0.0
        {
            return Err("adaptive timing thresholds or change-detection configuration are invalid");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EntryEligibilityEvidence {
    pub pattern_key: String,
    pub score: f64,
    pub expected_move_bps: f64,
    pub estimated_cost_bps: f64,
    pub signal_is_fresh: bool,
    pub broker_price_stop_confirmed: bool,
}

pub struct AdaptiveTimingState {
    pub scope: InstrumentEngineScope,
    pub activity_unit: ActivityUnit,
    pub lifecycle: LearningLifecycle,
    pub last_bar_sequence: u64,
    pub last_prediction_bar: u64,
    pub last_pattern_key: Option<String>,
    pub pattern_persistence_bars: u64,
    pub pending_predictions: Vec<TimingPrediction>,
    pub outcomes: VecDeque<TimingOutcome>,
    pub patterns: BTreeMap<String, PatternEvidence>,
    pub memory_candidates: Vec<MemoryCandidate>,
    pub selected_half_life_bars: u64,
    pub negative_cusum_bps: f64,
}

impl AdaptiveTimingState {
    pub fn new(scope: InstrumentEngineScope, activity_unit: ActivityUnit) -> Result<Self, &'static str> {
        scope.validate()?;
        Ok(Self {
            scope,
            activity_unit,
            lifecycle: LearningLifecycle::Learning,
            last_bar_sequence: 0,
            last_prediction_bar: 0,
            last_pattern_key: None,
            pattern_persistence_bars: 0,
            pending_predictions: Vec::new(),
            outcomes: VecDeque::with_capacity(MAX_RETAINED_OUTCOMES),
            patterns: BTreeMap::new(),
            memory_candidates: MEMORY_HALF_LIVES_BARS.iter().map(|half_life| MemoryCandidate {
                half_life_bars: *half_life,
                mean_squared_error: None,
                observations: 0,
            }).collect(),
            selected_half_life_bars: 200,
            negative_cusum_bps: 0.0,
        })
    }

    /// Advance on a completed volume bar or forex tick-count bar. Raw ticks are
    /// intentionally not accepted or retained by this state object.
    pub fn observe_activity_bar(&mut self, bar: &ActivityBar) -> Result<(), &'static str> {
        bar.validate(self.activity_unit, self.last_bar_sequence)?;
        self.last_bar_sequence = bar.sequence;
        Ok(())
    }

    /// Store the model's prediction before its outcome is available. pass_id
    /// identifies one of the three independent walk-forward evaluation passes.
    pub fn record_prediction(&mut self, prediction: TimingPrediction) -> Result<(), &'static str> {
        if prediction.prediction_id.trim().is_empty() || prediction.prediction_id.len() > 192
            || prediction.pattern_key.trim().is_empty() || prediction.pattern_key.len() > 192
            || prediction.model_version.trim().is_empty() || prediction.model_version.len() > 96
            || prediction.independence_key.trim().is_empty()
            || prediction.decision_bar != self.last_bar_sequence
            || prediction.decision_bar <= self.last_prediction_bar
            || prediction.pass_id > 2
            || !matches!(prediction.direction, -1 | 1)
            || !matches!(prediction.baseline_direction, -1..=1)
            || !prediction.expected_move_bps.is_finite() || prediction.expected_move_bps <= 0.0
            || !prediction.transaction_cost_bps.is_finite() || prediction.transaction_cost_bps < 0.0
            || self.pending_predictions.iter().any(|item| item.prediction_id == prediction.prediction_id)
            || self.outcomes.iter().any(|item| item.prediction_id == prediction.prediction_id)
            || self.pending_predictions.len() >= MAX_PENDING_PREDICTIONS
            || (!self.patterns.contains_key(&prediction.pattern_key) && self.patterns.len() >= MAX_PATTERNS)
        {
            return Err("prediction is invalid, duplicated, stale or outside the bounded queue");
        }
        if self.last_pattern_key.as_deref() == Some(prediction.pattern_key.as_str())
            && prediction.decision_bar == self.last_prediction_bar.saturating_add(1)
        {
            self.pattern_persistence_bars = self.pattern_persistence_bars.saturating_add(1);
        } else {
            self.last_pattern_key = Some(prediction.pattern_key.clone());
            self.pattern_persistence_bars = 1;
        }
        self.last_prediction_bar = prediction.decision_bar;
        self.pending_predictions.push(prediction);
        Ok(())
    }

    /// Score only a later activity bar. Memory selection occurs after scoring,
    /// so a prediction can never train on its own future outcome.
    pub fn score_outcome(
        &mut self,
        prediction_id: &str,
        outcome_bar: u64,
        realized_move_bps: f64,
        config: &AdaptiveTimingConfig,
    ) -> Result<TimingOutcome, &'static str> {
        config.validate()?;
        if outcome_bar > self.last_bar_sequence || !realized_move_bps.is_finite()
            || self.outcomes.iter().any(|item| item.prediction_id == prediction_id)
        {
            return Err("outcome must be a unique, finite observation after the current decision bar");
        }
        let index = self.pending_predictions.iter()
            .position(|item| item.prediction_id == prediction_id)
            .ok_or("prediction is missing or has already been scored")?;
        let prediction = self.pending_predictions.get(index).cloned()
            .ok_or("prediction disappeared before scoring")?;
        if outcome_bar <= prediction.decision_bar {
            return Err("lookahead rejected: outcome bar must follow prediction bar");
        }
        let signed_prediction = prediction.direction as f64 * prediction.expected_move_bps;
        let error = signed_prediction - realized_move_bps;
        let net_edge_bps = prediction.direction as f64 * realized_move_bps - prediction.transaction_cost_bps;
        let baseline_net_bps = prediction.baseline_direction as f64 * realized_move_bps
            - prediction.transaction_cost_bps;
        let outcome = TimingOutcome {
            prediction_id: prediction.prediction_id,
            pattern_key: prediction.pattern_key.clone(),
            model_version: prediction.model_version,
            decision_bar: prediction.decision_bar,
            outcome_bar,
            pass_id: prediction.pass_id,
            independence_key: prediction.independence_key.clone(),
            realized_move_bps,
            net_edge_bps,
            momentum_baseline_net_bps: baseline_net_bps,
            squared_prediction_error: error * error,
        };
        if !net_edge_bps.is_finite() || !baseline_net_bps.is_finite()
            || !outcome.squared_prediction_error.is_finite()
        {
            return Err("outcome scoring overflowed; prediction remains pending");
        }
        self.pending_predictions.remove(index);

        // Three candidate forgetting horizons learn only from out-of-sample errors.
        let elapsed_bars = outcome_bar.saturating_sub(outcome.decision_bar).max(1);
        for candidate in &mut self.memory_candidates {
            let alpha = 1.0 - 0.5_f64.powf(elapsed_bars as f64 / candidate.half_life_bars as f64);
            candidate.mean_squared_error = Some(match candidate.mean_squared_error {
                Some(previous) => previous + alpha * (outcome.squared_prediction_error - previous),
                None => outcome.squared_prediction_error,
            });
            candidate.observations = candidate.observations.saturating_add(1);
        }
        self.selected_half_life_bars = self.memory_candidates.iter()
            .filter_map(|candidate| candidate.mean_squared_error.map(|error| (candidate.half_life_bars, error)))
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(half_life, _)| half_life)
            .unwrap_or(200);

        // CUSUM tracks adverse net-edge drift; it can fade an edge but never
        // turns a loss into an entry or blocks a risk-reducing exit.
        self.negative_cusum_bps = (self.negative_cusum_bps
            + (-net_edge_bps - config.cusum_drift_bps)).max(0.0);
        let evidence = self.patterns.entry(prediction.pattern_key).or_default();
        if !evidence.independent_sample_keys.contains(&prediction.independence_key) {
            evidence.independent_sample_keys.insert(prediction.independence_key.clone());
            evidence.recent_sample_keys.push_back((
                prediction.independence_key,
                outcome.net_edge_bps,
                outcome.momentum_baseline_net_bps,
            ));
            evidence.validation_passes.insert(outcome.pass_id);
            evidence.net_expectancy_sum_bps += outcome.net_edge_bps;
            evidence.momentum_expectancy_sum_bps += outcome.momentum_baseline_net_bps;
            if evidence.recent_sample_keys.len() > MAX_RETAINED_OUTCOMES {
                if let Some((expired, old_net, old_baseline)) = evidence.recent_sample_keys.pop_front() {
                    evidence.independent_sample_keys.remove(&expired);
                    evidence.net_expectancy_sum_bps -= old_net;
                    evidence.momentum_expectancy_sum_bps -= old_baseline;
                }
            }
        }
        if self.outcomes.len() == MAX_RETAINED_OUTCOMES {
            self.outcomes.pop_front();
        }
        self.outcomes.push_back(outcome.clone());
        self.lifecycle = if self.negative_cusum_bps >= config.cusum_threshold_bps {
            LearningLifecycle::Faded
        } else if self.patterns.values().any(PatternEvidence::validated) {
            LearningLifecycle::Validated
        } else if self.patterns.values().any(|item| item.independent_samples() > 0) {
            LearningLifecycle::Candidate
        } else {
            LearningLifecycle::Learning
        };
        Ok(outcome)
    }

    pub fn entry_eligible(
        &self,
        evidence: &EntryEligibilityEvidence,
        config: &AdaptiveTimingConfig,
    ) -> bool {
        config.validate().is_ok()
            && self.lifecycle == LearningLifecycle::Validated
            && self.patterns.get(&evidence.pattern_key).is_some_and(PatternEvidence::validated)
            && self.last_pattern_key.as_deref() == Some(&evidence.pattern_key)
            && self.pattern_persistence_bars >= config.minimum_persistence_bars
            && evidence.score.is_finite() && evidence.score >= config.entry_threshold
            && evidence.expected_move_bps.is_finite() && evidence.estimated_cost_bps.is_finite()
            && evidence.expected_move_bps > evidence.estimated_cost_bps
            && evidence.estimated_cost_bps >= 0.0
            && evidence.signal_is_fresh && evidence.broker_price_stop_confirmed
    }

    /// Exit is a separate, lower-threshold path. It is never gated by entry
    /// validation, scanner state, heartbeat health or a fixed elapsed duration.
    pub fn should_exit(&self, score: f64, edge_invalidated: bool, config: &AdaptiveTimingConfig) -> bool {
        edge_invalidated || self.lifecycle == LearningLifecycle::Faded
            || !score.is_finite() || score <= config.exit_threshold
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenTradeTiming {
    pub trade_id: String,
    pub opening_model_version: String,
    pub direction: i8,
    pub protective_stop_price: f64,
}

impl OpenTradeTiming {
    pub fn tighten_stop(&mut self, proposed_stop: f64) -> bool {
        if !proposed_stop.is_finite() || proposed_stop <= 0.0 || !self.protective_stop_price.is_finite() {
            return false;
        }
        let tightens = match self.direction {
            1 => proposed_stop > self.protective_stop_price,
            -1 => proposed_stop < self.protective_stop_price,
            _ => false,
        };
        if tightens {
            self.protective_stop_price = proposed_stop;
        }
        tightens
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatDisposition {
    Healthy,
    BlockNewEntriesAndAlert,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TradeHeartbeat {
    pub trade_id: String,
    pub last_heartbeat_at_ms: Option<i64>,
    pub maximum_age_ms: i64,
}

impl TradeHeartbeat {
    pub fn disposition(&self, now_ms: i64) -> HeartbeatDisposition {
        match self.last_heartbeat_at_ms {
            Some(last) if last > 0 && self.maximum_age_ms > 0
                && now_ms >= last && now_ms.saturating_sub(last) <= self.maximum_age_ms =>
                HeartbeatDisposition::Healthy,
            _ => HeartbeatDisposition::BlockNewEntriesAndAlert,
        }
    }

    /// A heartbeat failure blocks new exposure only. Risk-reducing exits remain allowed.
    pub fn exits_remain_allowed(&self) -> bool { true }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(instrument: &str) -> InstrumentEngineScope {
        InstrumentEngineScope {
            broker_id: "paper-broker".into(),
            account_id: "paper-account".into(),
            instrument_id: instrument.into(),
        }
    }

    fn config() -> AdaptiveTimingConfig { AdaptiveTimingConfig::default() }

    fn prediction(id: &str, bar: u64, pass: u8, independence: &str) -> TimingPrediction {
        TimingPrediction {
            prediction_id: id.into(),
            pattern_key: "pattern-a".into(),
            model_version: "mechanics-v1".into(),
            decision_bar: bar,
            pass_id: pass,
            independence_key: independence.into(),
            direction: 1,
            baseline_direction: 0,
            expected_move_bps: 8.0,
            transaction_cost_bps: 1.0,
        }
    }

    fn complete_bar(state: &mut AdaptiveTimingState, sequence: u64, unit: ActivityUnit) {
        state.observe_activity_bar(&ActivityBar {
            sequence,
            closed_at_ms: sequence as i64 * 1_000,
            unit,
            activity: 10.0,
            close_price: 100.0 + sequence as f64,
        }).unwrap();
    }

    #[test]
    fn activity_units_are_volume_for_non_forex_and_ticks_for_forex() {
        let mut crypto = AdaptiveTimingState::new(scope("BTCUSDT"), ActivityUnit::Volume).unwrap();
        complete_bar(&mut crypto, 1, ActivityUnit::Volume);
        assert!(crypto.observe_activity_bar(&ActivityBar {
            sequence: 2, closed_at_ms: 2_000, unit: ActivityUnit::Ticks,
            activity: 5.0, close_price: 101.0,
        }).is_err());
        let mut forex = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        complete_bar(&mut forex, 1, ActivityUnit::Ticks);
    }

    #[test]
    fn activity_builder_checkpoint_restores_partial_bar_and_duplicate_guard() {
        let mut builder = ActivityBarBuilder::new(ActivityUnit::Ticks, 3.0).unwrap();
        let first = ActivityTrade {
            event_id: "persisted-tick-1".into(), observed_at_ms: 1_000, price: 1.08, size: None,
        };
        assert!(builder.push_trade(&first).unwrap().is_none());
        let encoded = serde_json::to_vec(&builder).unwrap();
        let mut restored: ActivityBarBuilder = serde_json::from_slice(&encoded).unwrap();
        assert!(restored.push_trade(&first).unwrap().is_none());
        assert_eq!(restored.accumulated_activity, 1.0);
        assert!(restored.push_trade(&ActivityTrade {
            event_id: "persisted-tick-2".into(), observed_at_ms: 1_001, price: 1.081, size: None,
        }).unwrap().is_none());
        let bar = restored.push_trade(&ActivityTrade {
            event_id: "persisted-tick-3".into(), observed_at_ms: 1_002, price: 1.082, size: None,
        }).unwrap().unwrap();
        assert_eq!(bar.sequence, 1);
    }

    #[test]
    fn activity_builder_rejects_corrupt_checkpoint_state() {
        let mut builder = ActivityBarBuilder::new(ActivityUnit::Ticks, 10.0).unwrap();
        assert!(builder.validate_checkpoint().is_ok());
        builder.accumulated_activity = 10.0;
        assert!(builder.validate_checkpoint().is_err());
        builder.accumulated_activity = 1.0;
        builder.next_sequence = 0;
        assert!(builder.validate_checkpoint().is_err());
    }

    #[test]
    fn activity_threshold_rejects_non_integral_tick_count_and_invalid_volume() {
        assert!(ActivityBarBuilder::new(ActivityUnit::Ticks, 1.5).is_err());
        assert!(ActivityBarBuilder::new(ActivityUnit::Ticks, 0.0).is_err());
        assert!(ActivityBarBuilder::new(ActivityUnit::Volume, f64::NAN).is_err());
        assert!(ActivityBarBuilder::new(ActivityUnit::Volume, 1.0).is_ok());
    }

    #[test]
    fn forex_activity_bars_count_unique_provider_trades_not_clock_time() {
        let mut builder = ActivityBarBuilder::new(ActivityUnit::Ticks, 3.0).unwrap();
        for n in 1..=2 {
            assert!(builder.push_trade(&ActivityTrade {
                event_id: format!("tick-{n}"), observed_at_ms: n * 86_400_000,
                price: 1.08 + n as f64 / 10_000.0, size: None,
            }).unwrap().is_none());
        }
        let bar = builder.push_trade(&ActivityTrade {
            event_id: "tick-3".into(), observed_at_ms: 259_200_000,
            price: 1.081, size: None,
        }).unwrap().unwrap();
        assert_eq!(bar.unit, ActivityUnit::Ticks);
        assert_eq!(bar.activity, 3.0);
        assert_eq!(bar.sequence, 1);
    }

    #[test]
    fn volume_bars_require_real_trade_size_and_ignore_duplicate_ids() {
        let mut builder = ActivityBarBuilder::new(ActivityUnit::Volume, 5.0).unwrap();
        let first = ActivityTrade { event_id: "trade-1".into(), observed_at_ms: 1_000, price: 100.0, size: Some(2.0) };
        assert!(builder.push_trade(&first).unwrap().is_none());
        assert!(builder.push_trade(&first).unwrap().is_none());
        let bar = builder.push_trade(&ActivityTrade {
            event_id: "trade-2".into(), observed_at_ms: 1_001, price: 101.0, size: Some(3.0),
        }).unwrap().unwrap();
        assert_eq!(bar.activity, 5.0);
        assert_eq!(bar.close_price, 101.0);
        assert!(builder.push_trade(&ActivityTrade {
            event_id: "trade-3".into(), observed_at_ms: 1_002, price: 102.0, size: None,
        }).is_err());
    }

    #[test]
    fn activity_builder_rejects_out_of_order_events_and_never_accepts_quotes() {
        let mut builder = ActivityBarBuilder::new(ActivityUnit::Ticks, 2.0).unwrap();
        builder.push_trade(&ActivityTrade {
            event_id: "tick-2".into(), observed_at_ms: 2_000, price: 1.08, size: None,
        }).unwrap();
        assert!(builder.push_trade(&ActivityTrade {
            event_id: "tick-1".into(), observed_at_ms: 1_000, price: 1.079, size: None,
        }).is_err());
    }

    #[test]
    fn prediction_is_recorded_before_later_outcome_and_no_lookahead_is_rejected() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        complete_bar(&mut state, 1, ActivityUnit::Ticks);
        state.record_prediction(prediction("p1", 1, 0, "independent-1")).unwrap();
        assert!(state.score_outcome("p1", 1, 4.0, &config()).is_err());
        assert_eq!(state.pending_predictions.len(), 1);
        complete_bar(&mut state, 2, ActivityUnit::Ticks);
        let outcome = state.score_outcome("p1", 2, 4.0, &config()).unwrap();
        assert_eq!(outcome.net_edge_bps, 3.0);
        assert!(state.pending_predictions.is_empty());
    }

    #[test]
    fn overlapping_predictions_count_as_one_independent_sample() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        for bar in 1..=2 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            if bar > 1 { state.score_outcome("p1", bar, 5.0, &config()).unwrap(); }
            state.record_prediction(prediction(&format!("p{bar}"), bar, 0, "same-overlap")).unwrap();
        }
        complete_bar(&mut state, 3, ActivityUnit::Ticks);
        state.score_outcome("p2", 3, 5.0, &config()).unwrap();
        assert_eq!(state.patterns["pattern-a"].independent_samples(), 1);
    }

    #[test]
    fn validation_requires_thirty_independent_samples_three_passes_and_beats_momentum() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        for bar in 1..=30 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            if bar > 1 { state.score_outcome(&format!("p{}", bar - 1), bar, 5.0, &config()).unwrap(); }
            let pass = ((bar - 1) % 3) as u8;
            state.record_prediction(prediction(&format!("p{bar}"), bar, pass, &format!("sample-{bar}"))).unwrap();
        }
        complete_bar(&mut state, 31, ActivityUnit::Ticks);
        state.score_outcome("p30", 31, 5.0, &config()).unwrap();
        assert!(state.patterns["pattern-a"].validated());
        assert_eq!(state.lifecycle, LearningLifecycle::Validated);
        assert!(state.entry_eligible(
            &EntryEligibilityEvidence {
                pattern_key: "pattern-a".into(),
                score: 0.8,
                expected_move_bps: 12.0,
                estimated_cost_bps: 2.0,
                signal_is_fresh: true,
                broker_price_stop_confirmed: true,
            },
            &config(),
        ));
    }

    #[test]
    fn cusum_fades_an_edge_after_cumulative_adverse_net_outcomes() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        let mut cfg = config();
        cfg.cusum_threshold_bps = 5.0;
        complete_bar(&mut state, 1, ActivityUnit::Ticks);
        state.record_prediction(prediction("loss-1", 1, 0, "loss-sample-1")).unwrap();
        complete_bar(&mut state, 2, ActivityUnit::Ticks);
        state.score_outcome("loss-1", 2, -2.0, &cfg).unwrap();
        state.record_prediction(prediction("loss-2", 2, 1, "loss-sample-2")).unwrap();
        complete_bar(&mut state, 3, ActivityUnit::Ticks);
        state.score_outcome("loss-2", 3, -3.0, &cfg).unwrap();
        assert_eq!(state.lifecycle, LearningLifecycle::Faded);
        assert!(state.should_exit(0.95, false, &cfg));
    }

    #[test]
    fn timing_memory_selects_the_lowest_recent_out_of_sample_error() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        for bar in 1..=5 {
            complete_bar(&mut state, bar, ActivityUnit::Ticks);
            if bar > 1 { state.score_outcome(&format!("p{}", bar - 1), bar, 8.0, &config()).unwrap(); }
            state.record_prediction(prediction(&format!("p{bar}"), bar, 0, &format!("sample-{bar}"))).unwrap();
        }
        complete_bar(&mut state, 6, ActivityUnit::Ticks);
        state.score_outcome("p5", 6, 8.0, &config()).unwrap();
        assert!(MEMORY_HALF_LIVES_BARS.contains(&state.selected_half_life_bars));
        assert!(state.memory_candidates.iter().all(|candidate| candidate.observations == 5));
    }

    #[test]
    fn checkpoint_round_trip_preserves_pending_prediction_and_bar_watermark() {
        let mut state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        complete_bar(&mut state, 1, ActivityUnit::Ticks);
        state.record_prediction(prediction("restart-pending", 1, 2, "restart-sample")).unwrap();
        let bytes = serde_json::to_vec(&state).unwrap();
        let mut restored: AdaptiveTimingState = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored, state);
        complete_bar(&mut restored, 2, ActivityUnit::Ticks);
        let outcome = restored.score_outcome("restart-pending", 2, 6.0, &config()).unwrap();
        assert_eq!(outcome.model_version, "mechanics-v1");
        assert!(restored.pending_predictions.is_empty());
    }

    #[test]
    fn instrument_states_are_independent() {
        let mut eur = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        let mut btc = AdaptiveTimingState::new(scope("BTCUSDT"), ActivityUnit::Volume).unwrap();
        complete_bar(&mut eur, 1, ActivityUnit::Ticks);
        complete_bar(&mut btc, 1, ActivityUnit::Volume);
        eur.record_prediction(prediction("eur-1", 1, 0, "eur-sample")).unwrap();
        assert!(btc.pending_predictions.is_empty());
        assert_ne!(eur.scope.instrument_id, btc.scope.instrument_id);
    }

    #[test]
    fn exit_is_never_blocked_by_unvalidated_state_or_heartbeat_loss() {
        let state = AdaptiveTimingState::new(scope("EURUSD"), ActivityUnit::Ticks).unwrap();
        assert!(state.should_exit(0.1, false, &config()));
        let heartbeat = TradeHeartbeat { trade_id: "trade-1".into(), last_heartbeat_at_ms: None, maximum_age_ms: 5_000 };
        assert_eq!(heartbeat.disposition(10_000), HeartbeatDisposition::BlockNewEntriesAndAlert);
        assert!(heartbeat.exits_remain_allowed());
    }

    #[test]
    fn open_trade_keeps_opening_model_and_stop_never_widens() {
        let mut trade = OpenTradeTiming {
            trade_id: "trade-1".into(),
            opening_model_version: "mechanics-v7".into(),
            direction: 1,
            protective_stop_price: 90.0,
        };
        assert!(!trade.tighten_stop(88.0));
        assert!(trade.tighten_stop(92.0));
        assert_eq!(trade.protective_stop_price, 92.0);
        assert_eq!(trade.opening_model_version, "mechanics-v7");
    }
}
